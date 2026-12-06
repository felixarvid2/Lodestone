//! Pointer input (M3.9): hover, cursor, link activation and new-view requests.
//!
//! The embedder sends [`InputEvent::PointerMove`], [`InputEvent::PointerDown`],
//! [`InputEvent::PointerUp`] and [`InputEvent::PointerLeave`] in CSS px relative to the viewport
//! (the same space as [`View::hit_test`]; the scroll offset is added here). The view answers with
//! events:
//!
//! - [`ViewEvent::CursorChanged`] when the cursor under the pointer changes (never `Auto`: `auto`
//!   resolves to `Text` over text and `Default` elsewhere; the user-agent sheet gives links
//!   `cursor: pointer`).
//! - [`ViewEvent::HoveredLinkChanged`] with the resolved URL of the link under the pointer.
//! - A primary press and release on the same followable link navigates with
//!   [`NavigationCause::LinkClick`] through the delegate's `navigation_request` (which may deny
//!   it). Ctrl or Meta + click, a middle click and `target="_blank"` emit
//!   [`ViewEvent::OpenInNewViewRequested`] instead. A press and release on different links, or a
//!   release outside the pressed link, does nothing; so does a secondary button.
//! - A secondary-button press emits [`ViewEvent::ContextMenuRequested`] (on press, once per
//!   press, only when the point is inside the viewport and not on a scrollbar) and does nothing
//!   else: it never activates a link, toggles or submits a control, moves focus, or starts,
//!   extends or clears a text selection (so a right click outside the selection keeps it, which
//!   is also what browsers do for a right click on the selection). The release is ignored. What
//!   is under the point is answered by [`View::context_info`] (the `context` module).
//! - `:hover` and `:active` restyle through the document's mutation log (the same path as a DOM
//!   edit); a document without a rule that mentions them is not restyled when the pointer moves.
//!
//! Followable links: `http`, `https` and `file` (the engine configuration and the delegate still
//! decide whether the navigation runs). `javascript:`, `data:` (design D10: only the embedder may
//! navigate to a `data:` URL; the exception is a link with a `download` attribute, which starts a
//! download, see the `download` module), `about:` and everything else are ignored: no click, no
//! `HoveredLinkChanged`. The `href` is resolved against the document URL (`<base>` is not
//! supported). Keyboard focus and activation are in the `keyboard` module; a pointer press focuses
//! the nearest focusable element or clears focus. Not done: `target` names other than
//! `_blank`, `rel`, downloads, drag, touch. Presses on overlay scrollbars belong to the
//! `scrollbar` module and never reach the content.

use lode_dom::NodeId;
use lode_net::Origin;

use crate::{HistoryEntry, NavTarget, NavigationCause, Page, Source, Url, View, ViewEvent};

/// Keyboard modifiers held during a pointer event.
#[derive(Copy, Clone, Debug, Default, PartialEq, Eq)]
pub struct Modifiers {
    pub ctrl: bool,
    pub shift: bool,
    pub alt: bool,
    /// Command on macOS, the Windows key elsewhere; treated like `ctrl` for link activation.
    pub meta: bool,
}

/// The button of a pointer event.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum PointerButton {
    Primary,
    Middle,
    Secondary,
}

/// Where the embedder should show a link the page asked to open in another view.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum OpenDisposition {
    /// `target="_blank"`: a new view the user is taken to.
    NewForegroundView,
    /// Ctrl, Meta or middle click: a new view behind the current one.
    NewBackgroundView,
}

/// The cursor shape [`ViewEvent::CursorChanged`] reports: the computed `cursor` value, with
/// `auto` resolved to [`Cursor::Text`] over text and [`Cursor::Default`] elsewhere.
pub use lode_css::Cursor;

/// What the pointer is over, resolved against the current layout.
struct Target {
    /// The innermost element (the parent of a text node).
    element: NodeId,
    /// The nearest `a[href]` ancestor-or-self whose URL may be followed.
    link: Option<(NodeId, Url)>,
    cursor: Cursor,
}

/// The view's pointer bookkeeping.
#[derive(Default)]
pub(crate) struct PointerState {
    /// The element under the pointer and the one being pressed, kept here so that they can be
    /// applied to the document when a stylesheet that needs them appears.
    pub(crate) hover: Option<NodeId>,
    pub(crate) active: Option<NodeId>,
    cursor: Option<Cursor>,
    link: Option<Url>,
    /// The press in progress: button and the link it started on.
    pub(crate) press: Option<(PointerButton, Option<NodeId>)>,
    /// The checkbox or radio a primary press started on (see the `forms` module).
    pub(crate) control_press: Option<NodeId>,
    /// The `details` a primary press started on the summary of (see the `details` module).
    pub(crate) details_press: Option<NodeId>,
    /// The element a primary press hit, for the click of an image document.
    pub(crate) image_press: Option<NodeId>,
    /// The range slider a primary press started on; moving sets its value (see `forms`).
    pub(crate) range_drag: Option<NodeId>,
    /// The text field or textarea a primary press put the caret in; moving selects (see `forms`).
    pub(crate) field_drag: Option<NodeId>,
    /// The scrollbar thumb being dragged (see the `scrollbar` module).
    pub(crate) bar_drag: Option<crate::scrollbar::BarDrag>,
}

impl PointerState {
    /// A new document: nothing is hovered or pressed, the cursor is the default one.
    pub(crate) fn reset(&mut self) {
        *self = PointerState::default();
    }
}

/// Whether a link to `url` may be followed (see the module documentation).
fn followable(url: &Url) -> bool {
    matches!(url.scheme(), "http" | "https" | "file")
}

impl Page {
    /// The nearest `a[href]` from `node` up, with its resolved URL if it may be followed.
    pub(crate) fn link_of(&self, node: NodeId) -> Option<(NodeId, Url)> {
        let doc = &self.document;
        let mut cur = Some(node);
        while let Some(n) = cur {
            if let Some(el) = doc.element(n)
                && el.name == "a"
                && let Some(href) = el.attr("href")
            {
                // The nearest anchor decides, even when its URL cannot be followed. A `data:`
                // URL can only be followed as a download (`<a download>`).
                let download = el.attr("download").is_some();
                let url = self
                    .base
                    .join(href.trim())
                    .ok()
                    .filter(|u| followable(u) || (download && u.scheme() == "data"))?;
                return Some((n, url));
            }
            cur = doc.node(n).parent();
        }
        None
    }
}

impl View {
    /// What is under the viewport point `(x, y)`; `None` outside the viewport or without a
    /// document.
    fn pointer_target(&self, x: f32, y: f32) -> Option<Target> {
        let page = self.page.as_ref()?;
        let (element, _, text) = self.locate(x, y)?;
        let link = page.link_of(element);
        let cursor = match page.styles.get(element).map_or(Cursor::Auto, |s| s.cursor) {
            Cursor::Auto if text => Cursor::Text,
            Cursor::Auto => Cursor::Default,
            c => c,
        };
        Some(Target {
            element,
            link,
            cursor,
        })
    }

    pub(crate) fn pointer_input(&mut self, event: crate::InputEvent) {
        use crate::InputEvent as E;
        match event {
            E::PointerMove { x, y } => self.pointer_move(x, y),
            E::PointerLeave => self.pointer_move(f32::NAN, f32::NAN),
            E::PointerDown {
                x,
                y,
                button,
                modifiers: _,
            } => self.pointer_down(x, y, button),
            E::PointerUp {
                x,
                y,
                button,
                modifiers,
            } => self.pointer_up(x, y, button, modifiers),
            _ => {}
        }
    }

    fn pointer_move(&mut self, x: f32, y: f32) {
        if self.scrollbar_dragging() {
            self.scrollbar_drag(x, y);
            return;
        }
        if self.over_scrollbar(x, y) {
            // A scrollbar is no link or text: the default cursor, nothing hovered.
            self.set_hover(None);
            self.report_pointer(None);
            return;
        }
        self.selection_drag(x, y);
        self.forms_drag(x, y);
        let target = self.pointer_target(x, y);
        self.set_hover(target.as_ref().map(|t| t.element));
        self.report_pointer(target.as_ref());
    }

    fn pointer_down(&mut self, x: f32, y: f32, button: PointerButton) {
        // A scrollbar is above the content: the press is its own, whatever is under it.
        if self.scrollbar_press(x, y, button == PointerButton::Primary) {
            self.pointer.press = None;
            self.report_pointer(None);
            return;
        }
        let target = self.pointer_target(x, y);
        self.set_hover(target.as_ref().map(|t| t.element));
        if button == PointerButton::Secondary {
            // The context menu is the embedder's: no selection change, focus, `:active`, form or
            // link handling. Sent on press (the Linux convention); the release does nothing.
            self.pointer.press = None;
            if target.is_some() {
                self.events
                    .push_back(ViewEvent::ContextMenuRequested { x, y });
            }
            self.report_pointer(target.as_ref());
            return;
        }
        self.selection_press(x, y, button);
        self.focus_for_press(target.as_ref().map(|t| t.element));
        if button == PointerButton::Primary {
            self.set_active(target.as_ref().map(|t| t.element));
            self.forms_press(target.as_ref().map(|t| t.element), x, y);
            self.details_press(x, y);
            self.pointer.image_press = target.as_ref().map(|t| t.element);
        }
        self.pointer.press = target
            .as_ref()
            .map(|t| (button, t.link.as_ref().map(|(n, _)| *n)));
        self.report_pointer(target.as_ref());
    }

    fn pointer_up(&mut self, x: f32, y: f32, button: PointerButton, modifiers: Modifiers) {
        if button == PointerButton::Primary && self.scrollbar_release() {
            return;
        }
        self.selection_release(button);
        let target = self.pointer_target(x, y);
        self.set_hover(target.as_ref().map(|t| t.element));
        if button == PointerButton::Primary {
            self.set_active(None);
            self.forms_release(target.as_ref().map(|t| t.element));
            self.details_release(x, y);
            let pressed = self.pointer.image_press.take();
            if let Some(t) = &target {
                self.image_document_click(pressed, t.element);
            }
        }
        let press = match self.pointer.press {
            Some((b, link)) if b == button => {
                self.pointer.press = None;
                link
            }
            _ => None,
        };
        self.report_pointer(target.as_ref());
        // Released over the link it was pressed on: a click.
        if let (Some(pressed), Some((node, url))) = (press, target.and_then(|t| t.link))
            && pressed == node
        {
            self.activate_link(node, url, button, modifiers);
        }
    }

    pub(crate) fn activate_link(
        &mut self,
        node: NodeId,
        url: Url,
        button: PointerButton,
        mods: Modifiers,
    ) {
        if button == PointerButton::Secondary {
            return;
        }
        if let Some(hint) = self.download_hint(node, &url) {
            let mut entry = HistoryEntry::new(url, Source::Url);
            entry.download = Some(hint);
            self.request(NavigationCause::LinkClick, NavTarget::Push(entry));
            return;
        }
        let blank = self
            .page
            .as_ref()
            .and_then(|p| p.document.element(node))
            .and_then(|e| e.attr("target"))
            .is_some_and(|t| t.trim().eq_ignore_ascii_case("_blank"));
        let background = button == PointerButton::Middle || mods.ctrl || mods.meta;
        if background || blank {
            let disposition = if background {
                OpenDisposition::NewBackgroundView
            } else {
                OpenDisposition::NewForegroundView
            };
            self.events
                .push_back(ViewEvent::OpenInNewViewRequested { url, disposition });
            return;
        }
        let mut entry = HistoryEntry::new(url, Source::Url);
        if let Some(page) = &self.page {
            entry.referrer = crate::referrer::navigation_referrer(
                &page.document,
                node,
                &page.url,
                page.referrer_policy,
            );
        }
        self.request(NavigationCause::LinkClick, NavTarget::Push(entry));
    }

    /// The file-name hint of an `<a download>` link that may start a download: the link has a
    /// `download` attribute and `url` is same-origin with the document or a `data:` URL (the
    /// HTML Standard lets a cross-origin link navigate instead). The hint is the attribute
    /// value, trimmed (empty when there is none).
    fn download_hint(&self, node: NodeId, url: &Url) -> Option<String> {
        let page = self.page.as_ref()?;
        let el = page.document.element(node)?;
        let hint = el.attr("download")?;
        let allowed = match url.scheme() {
            "data" => true,
            "http" | "https" => page.origin.same_origin(&Origin::of(url)),
            _ => false,
        };
        allowed.then(|| hint.trim().to_string())
    }

    /// Moves `:hover` to `element` (or off the document); restyles only when a rule needs it.
    fn set_hover(&mut self, element: Option<NodeId>) {
        let Some(page) = self.page.as_mut() else {
            return;
        };
        self.pointer.hover = element;
        if page.pointer_rules && page.document.set_hover(element) {
            self.frame_wanted = true;
            self.events.push_back(ViewEvent::FrameInvalidated);
        }
    }

    fn set_active(&mut self, element: Option<NodeId>) {
        let Some(page) = self.page.as_mut() else {
            return;
        };
        self.pointer.active = element;
        if page.pointer_rules && page.document.set_active(element) {
            self.frame_wanted = true;
            self.events.push_back(ViewEvent::FrameInvalidated);
        }
    }

    /// Emits `CursorChanged` and `HoveredLinkChanged` for what the pointer is over now.
    fn report_pointer(&mut self, target: Option<&Target>) {
        let cursor = target.map_or(Cursor::Default, |t| t.cursor);
        let link = target.and_then(|t| t.link.as_ref().map(|(_, u)| u.clone()));
        if self.pointer.link != link {
            self.pointer.link = link.clone();
            self.events
                .push_back(ViewEvent::HoveredLinkChanged { url: link });
        }
        // The first report compares against the default cursor, so a page that never leaves it
        // emits nothing.
        if self.pointer.cursor.unwrap_or(Cursor::Default) != cursor {
            self.events.push_back(ViewEvent::CursorChanged { cursor });
        }
        self.pointer.cursor = Some(cursor);
    }
}
