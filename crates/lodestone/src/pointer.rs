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
//! the nearest focusable element or clears focus. A followable link inside a frame is followed
//! too (see the `frames` module): it navigates the frame, the page (`target="_parent"` /
//! `_top`) or a named frame, and the cursor over it is `pointer`; a link with `download`
//! inside a frame does nothing. Not done: `rel`, downloads, drag, touch. Presses on overlay
//! scrollbars belong to the `scrollbar` module and never reach the content.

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
    /// The nearest followable `a[href]` ancestor-or-self, in this document or in a frame.
    link: Option<LinkTarget>,
    cursor: Cursor,
}

/// The followable link a press and release activates.
#[derive(Clone)]
pub(crate) enum LinkTarget {
    /// A link of the page's document.
    Page { node: NodeId, url: Url },
    /// A link of a frame's document (see the `frames` module).
    Frame(crate::frames::FrameLink),
}

impl LinkTarget {
    fn url(&self) -> &Url {
        match self {
            LinkTarget::Page { url, .. } => url,
            LinkTarget::Frame(link) => &link.url,
        }
    }

    /// Whether two hits are the same link (a press and a release on it).
    fn same(&self, other: &LinkTarget) -> bool {
        match (self, other) {
            (LinkTarget::Page { node: a, .. }, LinkTarget::Page { node: b, .. }) => a == b,
            (LinkTarget::Frame(a), LinkTarget::Frame(b)) => a.same(b),
            _ => false,
        }
    }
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
    pub(crate) press: Option<(PointerButton, Option<LinkTarget>)>,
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

    /// The link node of the page's document a press started on, kept alive until the release.
    pub(crate) fn pressed_node(&self) -> Option<NodeId> {
        match &self.press {
            Some((_, Some(LinkTarget::Page { node, .. }))) => Some(*node),
            _ => None,
        }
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
        let (element, local, text) = self.locate(x, y)?;
        let link = page
            .link_of(element)
            .map(|(node, url)| LinkTarget::Page { node, url })
            .or_else(|| {
                page.subframes
                    .link_at(element, local)
                    .map(LinkTarget::Frame)
            });
        let cursor = match page.styles.get(element).map_or(Cursor::Auto, |s| s.cursor) {
            Cursor::Auto if matches!(link, Some(LinkTarget::Frame(_))) => Cursor::Pointer,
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
        self.pointer.press = target.as_ref().map(|t| (button, t.link.clone()));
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
        let press = match self.pointer.press.take() {
            Some((b, link)) if b == button => link,
            _ => None,
        };
        self.report_pointer(target.as_ref());
        // Released over the link it was pressed on: a click.
        if let (Some(pressed), Some(link)) = (press, target.and_then(|t| t.link))
            && pressed.same(&link)
        {
            self.activate(link, button, modifiers);
        }
    }

    fn activate(&mut self, link: LinkTarget, button: PointerButton, modifiers: Modifiers) {
        match link {
            LinkTarget::Page { node, url } => self.activate_link(node, url, button, modifiers),
            LinkTarget::Frame(link) => self.activate_frame_link(link, button, modifiers),
        }
    }

    /// Follows a link inside a frame: navigates that frame (or the page for `_parent` and
    /// `_top`), or asks the embedder for a new view (see the `frames` module).
    fn activate_frame_link(
        &mut self,
        link: crate::frames::FrameLink,
        button: PointerButton,
        mods: Modifiers,
    ) {
        if button == PointerButton::Secondary || link.download {
            return;
        }
        let background = button == PointerButton::Middle || mods.ctrl || mods.meta;
        let target = link.target.as_deref().map(str::trim).unwrap_or("");
        if background || target.eq_ignore_ascii_case("_blank") {
            self.open_new_view(&link.url, background);
            return;
        }
        let path = {
            let Some(page) = self.page.as_ref() else {
                return;
            };
            if target.is_empty() || target.eq_ignore_ascii_case("_self") {
                Some(link.path.clone())
            } else if target.eq_ignore_ascii_case("_parent") {
                Some(link.path[..link.path.len() - 1].to_vec())
            } else if target.eq_ignore_ascii_case("_top") {
                Some(Vec::new())
            } else {
                page.subframes.find_named(&page.document, target)
            }
        };
        match path {
            // A name that matches no frame opens a new view, like `_blank`.
            None => self.open_new_view(&link.url, background),
            Some(path) if path.is_empty() => {
                let mut entry = HistoryEntry::new(link.url.clone(), Source::Url);
                entry.referrer = link.referrer.clone();
                self.request(NavigationCause::LinkClick, NavTarget::Push(entry));
            }
            Some(path) => {
                let Some(page) = self.page.as_mut() else {
                    return;
                };
                let chain = [crate::frames::without_fragment(&page.url)];
                let owner = crate::frames::Owner {
                    origin_url: &page.url,
                    base: &page.base,
                    csp: &page.csp,
                    policy: page.policy.as_ref(),
                    referrer_policy: page.referrer_policy,
                    chain: &chain,
                    depth: 0,
                };
                let mut cx = crate::frames::SyncCx::new(&page.frame_env, &page.fonts.ctx);
                let changed = page.subframes.navigate(
                    &path,
                    &link.url,
                    link.referrer_policy,
                    &owner,
                    &mut cx,
                );
                if changed {
                    self.offsets_changed();
                }
            }
        }
    }

    /// Asks the embedder for a new view for `url`.
    fn open_new_view(&mut self, url: &Url, background: bool) {
        let disposition = if background {
            OpenDisposition::NewBackgroundView
        } else {
            OpenDisposition::NewForegroundView
        };
        self.events.push_back(ViewEvent::OpenInNewViewRequested {
            url: url.clone(),
            disposition,
        });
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
            self.open_new_view(&url, background);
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
        let link = target.and_then(|t| t.link.as_ref().map(|l| l.url().clone()));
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
