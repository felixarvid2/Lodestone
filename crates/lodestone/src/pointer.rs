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
//! - A primary press and release on the same followable link (`http(s)`, `file:`; a `blob:`
//!   link only into a frame its `target` names, see the `frames` module) navigates with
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
//!   Inside an `<iframe>`'s document they apply to the element under the point (and to the
//!   `<iframe>` element of each document on the way), restyle that frame at the next rendering
//!   update only when one of its author sheets mentions them, and a press focuses the nearest
//!   focusable element of the innermost frame (clearing the page's and every other frame's focus;
//!   see the `frames` and `keyboard` modules). The DOM events of a point inside a frame go to
//!   that frame's document only (see the `dom_events` module).
//!
//! Followable links: `http`, `https` and `file` (the engine configuration and the delegate still
//! decide whether the navigation runs). A `javascript:` link navigates nowhere: it runs its script
//! after its `click` (see `ScriptNavigation::click_link_script`). `data:` (design D10: only the embedder may
//! navigate to a `data:` URL; the exception is a link with a `download` attribute, which starts a
//! download, see the `download` module), `about:` and everything else are ignored: no click, no
//! `HoveredLinkChanged`. The `href` is resolved against the document URL (`<base>` is not
//! supported). Keyboard focus and activation are in the `keyboard` module; a pointer press focuses
//! the nearest focusable element or clears focus. A link inside an `<iframe>`'s document is
//! followed the same way (hover, cursor and click; the `frames` module has the `target` rules);
//! a `target` on a link of the page (else the document's `<base target>`) that names an
//! `<iframe>` navigates that frame. A press and release on a submit button inside a frame's
//! document submits its form (see the `submit` module). Not done:
//! `target` names other than `_blank` and the names of the page's frames, `rel`, downloads,
//! drag, touch. Presses on overlay scrollbars belong to the
//! `scrollbar` module and never reach the content.

use std::time::Instant;

use lode_dom::NodeId;
use lode_net::Origin;

use crate::frames::{FrameLink, FrameNavigation, FramePoint, PointerKind};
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

/// A cursor image for a native host. The hotspot is clamped to its bounds.
#[derive(Debug, Clone)]
pub struct CursorBitmap {
    pub width: u16,
    pub height: u16,
    pub hotspot: (u16, u16),
    pub rgba: Vec<u8>,
}

#[derive(Clone)]
struct CursorHandle {
    image: std::sync::Arc<lode_image::DecodedImage>,
    hotspot: (u16, u16),
}
impl PartialEq for CursorHandle {
    fn eq(&self, other: &Self) -> bool {
        self.hotspot == other.hotspot && std::sync::Arc::ptr_eq(&self.image, &other.image)
    }
}

/// What the pointer is over, resolved against the current layout.
pub(crate) struct Target {
    /// The innermost element (the parent of a text node).
    pub(crate) element: NodeId,
    /// The point relative to the border box of `element`.
    pub(crate) local: (f32, f32),
    link: Option<(NodeId, Url)>,
    /// The point is inside an `<iframe>`'s document: the element under it there (the page's
    /// own `link` is then `None`).
    pub(crate) frame: Option<FramePoint>,
    /// The link inside that frame, if any.
    frame_link: Option<FrameLink>,
    /// The point is inside the content box of an `<iframe>` with a document: the page's DOM
    /// events never see it.
    in_frame: bool,
    cursor: Cursor,
    bitmap: Option<CursorHandle>,
}

impl Target {
    /// Where the DOM events of a pointer event at the viewport point `(x, y)` go: the iframes
    /// from the page down to the document (empty for the page), the element, and the point in
    /// that document's viewport. `None` for a point in a frame with no element under it.
    pub(crate) fn dom_target(&self, x: f32, y: f32) -> Option<(Vec<NodeId>, NodeId, (f32, f32))> {
        match &self.frame {
            Some(f) => Some((f.path.clone(), f.node, f.client)),
            None if self.in_frame => None,
            None => Some((Vec::new(), self.element, (x, y))),
        }
    }
}

/// What a navigation from a frame document reaches, see `View::frame_destination`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum FrameDest {
    /// The frame at this path (the iframes from the page down).
    Frame(Vec<NodeId>),
    /// The view.
    View,
    /// A new view (`_blank`, or a background open).
    NewView,
}

/// The view's pointer bookkeeping.
#[derive(Default)]
pub(crate) struct PointerState {
    pub(crate) drag: Option<crate::interaction::Drag>,
    pub(crate) drag_canceled: bool,
    pub(crate) pending_paste: bool,
    pub(crate) boundary: crate::boundary::Boundary,
    pub(crate) last_point: Option<(f32, f32)>,
    /// The element under the pointer and the one being pressed, kept here so that they can be
    /// applied to the document when a stylesheet that needs them appears.
    pub(crate) hover: Option<NodeId>,
    pub(crate) active: Option<NodeId>,
    cursor: Option<Cursor>,
    bitmap: Option<CursorHandle>,
    link: Option<Url>,
    /// The press in progress: button and the link it started on.
    pub(crate) press: Option<(PointerButton, Option<NodeId>)>,
    /// The element a primary press hit and the iframes down to its document (empty for the
    /// page): where the `click` event of the release is rooted.
    down_element: Option<(Vec<NodeId>, NodeId)>,
    pub(crate) last_click: Option<(Vec<NodeId>, NodeId)>,
    /// A canceled pointerdown suppresses compatibility mouse events until release.
    pub(crate) suppress_mouse: bool,
    /// A press is in progress: the iframes down to the document its `mousedown` went to (empty
    /// for the page; `None` when it went to no document). Until the release, no other document
    /// gets a `mousemove` or the `mouseup`, so a document never learns of a press in another.
    press_doc: Option<Option<Vec<NodeId>>>,
    /// The link inside a frame the press started on: the iframes down to its frame, and the `<a>`.
    frame_press: Option<(Vec<NodeId>, NodeId)>,
    /// The button inside a frame a primary press started on: the iframes down to its frame, and
    /// the button (see the `submit` module).
    frame_button_press: Option<(Vec<NodeId>, NodeId)>,
    /// The checkbox or radio a primary press started on (see the `forms` module).
    pub(crate) control_press: Option<NodeId>,
    /// The `details` a primary press started on the summary of (see the `details` module).
    pub(crate) details_press: Option<NodeId>,
    /// The element a primary press hit, for the click of an image document.
    pub(crate) image_press: Option<NodeId>,
    /// The range slider a primary press started on; moving sets its value (see `forms`).
    pub(crate) range_drag: Option<NodeId>,
    /// The text field or textarea a primary press put the caret in; moving selects (see `forms`).
    pub(crate) field_drag: Option<FieldDrag>,
    /// The scrollbar thumb being dragged (see the `scrollbar` module).
    pub(crate) bar_drag: Option<crate::scrollbar::BarDrag>,
}

/// A primary drag that started in a text field or textarea (see the `forms` module).
#[derive(Clone, Debug)]
pub(crate) struct FieldDrag {
    /// The iframes down to the frame document (empty for the page).
    pub(crate) path: Vec<NodeId>,
    /// The text control.
    pub(crate) node: NodeId,
    /// The page viewport point of the frame's client origin (`0, 0` for the page).
    pub(crate) frame_origin: (f32, f32),
    /// The pointer outside the field's content box that requests auto-scroll.
    pub(crate) auto: Option<FieldAutoScroll>,
}

/// A pending auto-scroll of a field's scroll container toward the pointer.
#[derive(Copy, Clone, Debug)]
pub(crate) struct FieldAutoScroll {
    /// The pointer in viewport coordinates.
    pub(crate) x: f32,
    pub(crate) y: f32,
    /// The next frame at which a step may run; `None` until the first pump of the edge.
    pub(crate) due: Option<Instant>,
}

impl PointerState {
    /// A new document: nothing is hovered or pressed, the cursor is the default one.
    pub(crate) fn reset(&mut self) {
        *self = PointerState::default();
    }

    /// Ends the field drag and its auto-scroll.
    pub(crate) fn clear_field_drag(&mut self) {
        self.field_drag = None;
    }

    /// Stops the field auto-scroll but keeps the drag (hide, pointer leave).
    pub(crate) fn pause_field_scroll(&mut self) {
        if let Some(drag) = self.field_drag.as_mut() {
            drag.auto = None;
        }
    }
}

/// Whether a link to `url` may be followed (see the module documentation).
fn followable(url: &Url) -> bool {
    matches!(url.scheme(), "http" | "https" | "file")
}

impl Page {
    pub(crate) fn map_area(&self, image: NodeId, local: (f32, f32)) -> Option<NodeId> {
        crate::image_map::area_at(&self.document, &self.layout, &self.boxes, image, local)
    }

    /// Resolve the nearest anchor or image map area under the same URL policy.
    pub(crate) fn link_of(&self, node: NodeId) -> Option<(NodeId, Url)> {
        let doc = &self.document;
        let mut cur = Some(node);
        while let Some(n) = cur {
            if let Some(el) = doc.element(n)
                && (el.name == "a" || (el.name == "area" && doc.is_html_element(n)))
                && let Some(href) = el.attr("href")
            {
                // The nearest anchor decides, even when its URL cannot be followed. A `data:`
                // URL can only be followed as a download (`<a download>`), a `blob:` URL only
                // into a frame (see `View::activate_link`).
                let download = el.attr("download").is_some();
                let url = crate::charset::join(&self.base, href.trim(), doc).filter(|u| {
                    followable(u) || (download && u.scheme() == "data") || u.scheme() == "blob"
                })?;
                return Some((n, url));
            }
            if doc.is_element(n, "area") && doc.is_html_element(n) {
                return None;
            }
            cur = doc.flat_parent(n);
        }
        None
    }
}

/// A link to follow, as it was when it was clicked.
pub(crate) struct Link {
    pub(crate) url: Url,
    /// Its `target`, else that of `<base>`.
    pub(crate) target: Option<String>,
    /// The suggested name when the link is a download.
    pub(crate) download: Option<String>,
    pub(crate) referrer: Option<Box<crate::referrer::NavReferrer>>,
}

/// The browsing context name the link `node` gives.
pub(crate) fn link_target(doc: &lode_dom::Document, node: NodeId) -> Option<String> {
    doc.element(node)
        .and_then(|e| e.attr("target"))
        .map(|t| t.trim_matches(|c: char| c.is_ascii_whitespace()).to_owned())
        .or_else(|| crate::submit::base_target(doc))
}

/// The file-name hint of an `<a download>` link that may start a download: the link has a
/// `download` attribute and `url` is same-origin with the document or a `data:` URL (the
/// HTML Standard lets a cross-origin link navigate instead). The hint is the attribute
/// value, trimmed (empty when there is none).
pub(crate) fn download_hint(
    doc: &lode_dom::Document,
    node: NodeId,
    url: &Url,
    same_origin: impl FnOnce(&Url) -> bool,
) -> Option<String> {
    let hint = doc.element(node)?.attr("download")?;
    let allowed = match url.scheme() {
        "data" => true,
        "http" | "https" => same_origin(url),
        _ => false,
    };
    allowed.then(|| hint.trim().to_string())
}

impl View {
    /// What is under the viewport point `(x, y)`; `None` outside the viewport or without a
    /// document.
    pub(crate) fn pointer_target(&self, x: f32, y: f32) -> Option<Target> {
        let page = self.page.as_ref()?;
        if x.is_finite()
            && y.is_finite()
            && let Some(element) = page
                .script
                .as_ref()
                .and_then(|s| s.el.as_ref())
                .and_then(|el| el.js().pointer_override(1))
                .filter(|&n| page.document.is_inclusive_ancestor(page.document.root(), n))
        {
            return Some(Target {
                element,
                local: (x, y),
                link: None,
                frame: None,
                frame_link: None,
                in_frame: false,
                cursor: Cursor::Default,
                bitmap: None,
            });
        }
        if x.is_finite()
            && y.is_finite()
            && let Some((element, node)) = self.embedded_capture()
        {
            return Some(Target {
                element,
                local: (x, y),
                link: None,
                frame: Some(FramePoint {
                    path: vec![element],
                    node,
                    client: (x, y),
                }),
                frame_link: None,
                in_frame: true,
                cursor: Cursor::Default,
                bitmap: None,
            });
        }
        let (element, local, text) = self.locate(x, y)?;
        let area = page.map_area(element, local);
        let element = area.unwrap_or(element);
        // A point in a frame belongs to the frame's document, never to a link around the iframe.
        let inside = page.subframes.inside(element, local);
        let link = if inside { None } else { page.link_of(element) };
        let mut path = Vec::new();
        let mut client = (0.0, 0.0);
        let frame = inside
            .then(|| {
                page.subframes
                    .element_at(element, local, &mut path, &mut client)
            })
            .flatten()
            .map(|node| FramePoint { path, node, client });
        let frame_link = inside
            .then(|| page.subframes.link_at(element, local, &mut Vec::new()))
            .flatten();
        let cursor = match page.styles.get(element).map_or(Cursor::Auto, |s| s.cursor) {
            _ if frame_link.is_some() => Cursor::Pointer,
            Cursor::Auto if area.is_some() && link.is_some() => Cursor::Pointer,
            Cursor::Auto if text => Cursor::Text,
            Cursor::Auto => Cursor::Default,
            c => c,
        };
        // The normal image loader has already applied its request,
        // CSP and decode policy. Never fetch while handling pointer input.
        let bitmap = page.styles.get(element).filter(|_| !inside).and_then(|st| {
            st.cursor_images.iter().find_map(|source| {
                let image = page.images.backgrounds.get(&source.url)?;
                let (w, h) = (image.width(), image.height());
                if !(1..=128).contains(&w) || !(1..=128).contains(&h) {
                    return None;
                }
                let (x, y) = source.hotspot.unwrap_or_default();
                let limit = |v: f32, n: u32| v.round().clamp(0., (n - 1) as f32) as u16;
                Some(CursorHandle {
                    image: image.clone(),
                    hotspot: (limit(x, w), limit(y, h)),
                })
            })
        });
        Some(Target {
            element,
            bitmap,
            local,
            link,
            frame,
            frame_link,
            in_frame: inside,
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
                modifiers,
            } => self.pointer_down(x, y, button, modifiers),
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
            self.sel_input.pause_scroll();
            self.pointer.pause_field_scroll();
            self.scrollbar_drag(x, y);
            return;
        }
        if self.over_scrollbar(x, y) {
            self.sel_input.pause_scroll();
            self.pointer.pause_field_scroll();
            self.update_boundaries(None, (x, y));
            // A scrollbar is no link or text: the default cursor, nothing hovered.
            self.set_hover(None);
            self.set_frame_pointer(PointerKind::Hover, None);
            self.report_pointer(None);
            return;
        }
        if self.pointer.drag.is_some() {
            let hit = self
                .pointer_target(x, y)
                .and_then(|t| t.dom_target(x, y))
                .filter(|(p, _, _)| p.is_empty())
                .map(|(_, n, _)| n);
            if self.move_drag(hit, (x, y)) {
                self.selection_release(PointerButton::Primary);
                return;
            }
        }
        self.selection_drag(x, y);
        if matches!(self.pointer.press, Some((PointerButton::Primary, _))) {
            self.edit_place(x, y, true)
        }
        self.forms_drag(x, y);
        let target = self.pointer_target(x, y);
        self.update_boundaries(target.as_ref(), (x, y));
        self.set_hover(target.as_ref().map(|t| t.element));
        self.set_frame_pointer(
            PointerKind::Hover,
            target.as_ref().and_then(|t| t.frame.as_ref()),
        );
        if let Some((path, node, point)) = target.as_ref().and_then(|t| t.dom_target(x, y))
            && self.press_allows(&path)
        {
            self.dom_mouse_at(
                &path,
                "mousemove",
                node,
                point,
                PointerButton::Primary,
                Modifiers::default(),
            );
        }
        self.report_pointer(target.as_ref());
    }

    fn pointer_down(&mut self, x: f32, y: f32, button: PointerButton, modifiers: Modifiers) {
        // Retire any interrupted selection gesture, even if a scrollbar
        // or a canceled mousedown takes this new primary press.
        self.selection_release(button);
        if button == PointerButton::Primary {
            self.pointer.clear_field_drag();
        }
        // A scrollbar is above the content: the press is its own, whatever is under it.
        if self.scrollbar_press(x, y, button == PointerButton::Primary) {
            self.pointer.press = None;
            self.pointer.frame_press = None;
            self.report_pointer(None);
            return;
        }
        let target = self.pointer_target(x, y);
        self.update_boundaries(target.as_ref(), (x, y));
        self.set_hover(target.as_ref().map(|t| t.element));
        self.set_frame_pointer(
            PointerKind::Hover,
            target.as_ref().and_then(|t| t.frame.as_ref()),
        );
        // Script sees the press first; canceling it keeps the press from moving focus or
        // starting a selection (the context menu below is not affected).
        let dom_target = target.as_ref().and_then(|t| t.dom_target(x, y));
        if button == PointerButton::Primary {
            self.count_press(x, y);
        }
        self.pointer.suppress_mouse = false;
        let pressed = match &dom_target {
            Some((path, node, point)) => {
                self.dom_mouse_at(path, "mousedown", *node, *point, button, modifiers)
            }
            None => true,
        };
        self.pointer.press_doc = Some(dom_target.as_ref().map(|(path, _, _)| path.clone()));
        if button == PointerButton::Secondary {
            // The context menu is the embedder's: no selection change, focus, `:active`, form or
            // link handling. Sent on press (the Linux convention); the release does nothing.
            self.pointer.press = None;
            self.pointer.frame_press = None;
            let allowed = dom_target.as_ref().is_none_or(|(path, node, point)| {
                self.dom_mouse_at(path, "contextmenu", *node, *point, button, modifiers)
            });
            if target.is_some() && allowed {
                self.events
                    .push_back(ViewEvent::ContextMenuRequested { x, y });
            }
            self.report_pointer(target.as_ref());
            return;
        }
        // Shift + click in a text control extends the selection only when that control already
        // has focus (a press that moves focus is a plain click there).
        let field_was_focused = match (button, target.as_ref()) {
            (PointerButton::Primary, Some(t)) => match &t.frame {
                Some(f) => self
                    .page
                    .as_ref()
                    .and_then(|p| p.subframes.frame_at(&f.path))
                    .is_some_and(|frame| frame.document().focus() == Some(f.node)),
                None => self
                    .page
                    .as_ref()
                    .is_some_and(|p| p.document.focus() == Some(t.element)),
            },
            _ => false,
        };
        if pressed {
            let extend = modifiers.shift
                && target
                    .as_ref()
                    .is_some_and(|t| t.link.is_none() && t.frame_link.is_none());
            self.selection_press(x, y, button, target.as_ref(), extend);
            self.focus_for_press(
                target.as_ref().map(|t| t.element),
                target.as_ref().and_then(|t| t.frame.as_ref()),
            );
        }
        self.pointer.drag_canceled = false;
        self.drag_candidate(
            dom_target
                .as_ref()
                .filter(|(p, _, _)| pressed && button == PointerButton::Primary && p.is_empty())
                .map(|(_, n, _)| *n),
            (x, y),
        );
        self.pointer.down_element = dom_target.map(|(path, node, _)| (path, node));
        if button == PointerButton::Primary {
            self.set_active(target.as_ref().map(|t| t.element));
            self.set_frame_pointer(
                PointerKind::Active,
                target.as_ref().and_then(|t| t.frame.as_ref()),
            );
            if pressed {
                if let Some(point) = target.as_ref().and_then(|t| t.frame.as_ref()) {
                    self.frame_field_press(point, modifiers, field_was_focused, x, y);
                } else {
                    self.edit_place(x, y, false);
                }
            }
            self.forms_press(
                target.as_ref().map(|t| t.element),
                x,
                y,
                modifiers,
                field_was_focused,
            );
            self.pointer.frame_button_press = self.frame_button_at(target.as_ref());
            self.details_press(x, y);
            self.pointer.image_press = target.as_ref().map(|t| t.element);
        }
        self.pointer.press = target
            .as_ref()
            .map(|t| (button, t.link.as_ref().map(|(n, _)| *n)));
        self.pointer.frame_press = target
            .as_ref()
            .and_then(|t| t.frame_link.as_ref())
            .map(|l| (l.path.clone(), l.node));
        self.report_pointer(target.as_ref());
    }

    fn pointer_up(&mut self, x: f32, y: f32, button: PointerButton, modifiers: Modifiers) {
        if button == PointerButton::Primary {
            self.pointer.clear_field_drag();
        }
        if button == PointerButton::Primary && self.scrollbar_release() {
            return;
        }
        self.selection_release(button);
        let target = self.pointer_target(x, y);
        self.update_boundaries(target.as_ref(), (x, y));
        self.set_hover(target.as_ref().map(|t| t.element));
        self.set_frame_pointer(
            PointerKind::Hover,
            target.as_ref().and_then(|t| t.frame.as_ref()),
        );
        // Script sees `mouseup`, then the `click`; a canceled click keeps every default action
        // of the click (toggle, button, details, image document, link) from running.
        let dom_target = target
            .as_ref()
            .and_then(|t| t.dom_target(x, y))
            .filter(|(path, _, _)| self.press_allows(path));
        self.pointer.press_doc = None;
        let mut clicked = button != PointerButton::Primary
            || !self.end_drag(
                false,
                dom_target
                    .as_ref()
                    .filter(|(p, _, _)| p.is_empty())
                    .map(|(_, n, _)| *n),
                (x, y),
            );
        if clicked && let Some((path, node, point)) = dom_target {
            self.dom_mouse_at(&path, "mouseup", node, point, button, modifiers);
            if self.pointer.press.is_some_and(|(b, _)| b == button) {
                let down = self.pointer.down_element.take();
                clicked = self.dom_click(down, &path, node, point, modifiers, button);
            }
        }
        self.pointer.suppress_mouse = false;
        if button == PointerButton::Primary {
            self.pointer.down_element = None;
            self.set_active(None);
            self.set_frame_pointer(PointerKind::Active, None);
            let frame_button = self.pointer.frame_button_press.take();
            if clicked {
                self.forms_release(target.as_ref().map(|t| t.element));
                // Pressed and released on the same button of a frame's document: a click.
                if let Some((path, node)) = frame_button
                    && self.frame_button_at(target.as_ref()) == Some((path.clone(), node))
                {
                    self.activate_frame_control(&path, node);
                }
                self.details_release(x, y);
                let pressed = self.pointer.image_press.take();
                if let Some(t) = &target {
                    self.image_document_click(pressed, t.element);
                }
            } else {
                // Forget the press without acting on it.
                self.forms_release(None);
                self.pointer.details_press = None;
                self.pointer.image_press = None;
            }
        }
        let (press, frame_press) = match self.pointer.press {
            Some((b, link)) if b == button => {
                self.pointer.press = None;
                (link, self.pointer.frame_press.take())
            }
            _ => (None, None),
        };
        self.report_pointer(target.as_ref());
        let (link, frame_link) = target.map_or((None, None), |t| (t.link, t.frame_link));
        // Released over the link it was pressed on: a click.
        if !clicked {
            // The page canceled the click.
        } else if let (Some(pressed), Some((node, url))) = (press, link)
            && pressed == node
        {
            self.activate_link(node, url, button, modifiers);
        } else if let (Some(pressed), Some(link)) = (frame_press, frame_link)
            && pressed == (link.path.clone(), link.node)
        {
            self.activate_frame_link(link, button, modifiers);
        }
    }

    /// The control or label of a frame's document at the pointer target (the element or an ancestor,
    /// as for the page's buttons), with the iframes down to its frame.
    fn frame_button_at(&self, target: Option<&Target>) -> Option<(Vec<NodeId>, NodeId)> {
        let point = target?.frame.as_ref()?;
        let doc = self
            .page
            .as_ref()?
            .subframes
            .frame_at(&point.path)?
            .document();
        let node = crate::forms::click_target(doc, point.node)?;
        Some((point.path.clone(), node))
    }

    /// Whether a `mousemove` or `mouseup` may go to the document at `path`: no press is in
    /// progress, or the press's `mousedown` went to that document.
    pub(crate) fn press_allows(&self, path: &[NodeId]) -> bool {
        match &self.pointer.press_doc {
            Some(doc) => doc.as_deref() == Some(path),
            None => true,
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
        let Some(page) = &self.page else {
            return;
        };
        let link = Link {
            download: download_hint(&page.document, node, &url, |url| {
                page.origin.same_origin(&Origin::of(url))
            }),
            target: link_target(&page.document, node),
            referrer: crate::referrer::navigation_referrer(
                &page.document,
                node,
                &page.url,
                page.referrer_policy,
            ),
            url,
        };
        let background = button == PointerButton::Middle || mods.ctrl || mods.meta;
        self.follow_link(link, background, NavigationCause::LinkClick);
    }

    /// Follows a link of the page for the user (`LinkClick`) or for a script that clicked it.
    pub(crate) fn follow_link(&mut self, link: Link, background: bool, cause: NavigationCause) {
        let Link {
            url,
            target,
            download,
            referrer,
        } = link;
        // A `blob:` link navigates only a frame its `target` names (see `navigate_frame`):
        // never the view, a new view or a download.
        let blob = url.scheme() == "blob";
        if let Some(hint) = download {
            let mut entry = HistoryEntry::new(url, Source::Url);
            entry.download = Some(hint);
            self.request(cause, NavTarget::Push(entry));
            return;
        }
        let blank = target
            .as_deref()
            .is_some_and(|t| t.eq_ignore_ascii_case("_blank"));
        if (background || blank) && blob {
            return;
        }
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
        // A `target` that names an `<iframe>` of the page navigates that frame.
        if let Some(name) = target.as_deref()
            && let Some(page) = self.page.as_mut()
        {
            let mut path = Vec::new();
            if page.subframes.find_named(&page.document, name, &mut path) {
                let referrer = referrer.map(|b| *b);
                self.navigate_frame((&[], &path), url, referrer, false, None);
                return;
            }
        }
        if blob {
            return;
        }
        let mut entry = HistoryEntry::new(url, Source::Url);
        entry.referrer = referrer;
        self.request(cause, NavTarget::Push(entry));
    }

    /// A click on a link inside an `<iframe>`'s document. `target` picks what navigates (see the
    /// `frames` module): the frame itself (none, `_self`, an unknown name), the frame that holds
    /// it (`_parent`), the view (`_top`, or `_parent` of a frame of the page), a frame named by
    /// an `<iframe name>` of the page, or a new view (`_blank`, Ctrl, Meta or a middle click).
    /// Navigating the view goes through the same path as a click on the page's own link.
    /// A sandboxed frame (HTML "allowed by sandboxing to navigate") reaches only itself and its
    /// descendants, the view only with `allow-top-navigation(-by-user-activation)` and a new
    /// view only with `allow-popups` and `allow-popups-to-escape-sandbox`; any other navigation
    /// of it does nothing. A name that finds a frame the link's document is not familiar with
    /// (another origin, not an ancestor or descendant) does nothing.
    pub(crate) fn activate_frame_link(
        &mut self,
        link: FrameLink,
        button: PointerButton,
        mods: Modifiers,
    ) {
        if button == PointerButton::Secondary {
            return;
        }
        let FrameLink {
            path,
            url,
            target,
            referrer,
            fragment_only,
            ..
        } = link;
        let background = button == PointerButton::Middle || mods.ctrl || mods.meta;
        let dest = self.frame_destination(&path, target.as_deref(), background);
        // A `blob:` link navigates only a frame (see `navigate_frame`), never a view.
        if url.scheme() == "blob" && !matches!(dest, Some(FrameDest::Frame(_))) {
            return;
        }
        match dest {
            Some(FrameDest::NewView) => {
                let disposition = if background {
                    OpenDisposition::NewBackgroundView
                } else {
                    OpenDisposition::NewForegroundView
                };
                self.events
                    .push_back(ViewEvent::OpenInNewViewRequested { url, disposition });
            }
            Some(FrameDest::Frame(dest)) => {
                let in_document = fragment_only && dest == path;
                if dest != path || !self.scroll_frame(&path, &url) {
                    self.navigate_frame((&path, &dest), url, referrer, in_document, None);
                }
            }
            Some(FrameDest::View) => {
                let mut entry = HistoryEntry::new(url, Source::Url);
                entry.referrer = referrer.map(Box::new);
                self.request(NavigationCause::LinkClick, NavTarget::Push(entry));
            }
            None => {}
        }
    }

    /// What a navigation from the frame document at `path` with `target` reaches (HTML
    /// "choose a navigable" with "allowed by sandboxing to navigate"); shared by its links and
    /// forms. `new_view` (or `_blank`) asks for a new view, which a sandboxed frame gets only
    /// with `allow-popups` and `allow-popups-to-escape-sandbox`. None, `_self`, an empty or an
    /// unknown name is the frame itself; `_parent` the frame that holds it (the view for a
    /// frame of the page); `_top` the view; another name the first `<iframe name>` of the page
    /// if the document is familiar with it (the frame itself, an ancestor or a descendant, or
    /// a same-origin frame), else nothing. An ancestor frame (by `_parent` or by name, not the
    /// view) is reached only when its document is same-origin with the source's. A sandboxed frame reaches only itself and its
    /// descendants, and the view only with `allow-top-navigation(-by-user-activation)`.
    /// `None`: nothing navigates (refused, or the frame went away).
    pub(crate) fn frame_destination(
        &self,
        path: &[NodeId],
        target: Option<&str>,
        new_view: bool,
    ) -> Option<FrameDest> {
        let page = self.page.as_ref()?;
        let sandbox = page.subframes.frame_at(path)?.sandbox();
        let keyword = target.map(str::to_ascii_lowercase);
        if new_view || keyword.as_deref() == Some("_blank") {
            return sandbox.allows_popups().then_some(FrameDest::NewView);
        }
        // `None`: the view itself.
        let dest: Option<Vec<NodeId>> = match keyword.as_deref() {
            Some("_top") => None,
            // The page around it can be the inert one of a frame in another process.
            Some("_parent")
                if path.len() <= 1
                    && (page.frame_env.outer_origins.as_ref()).is_some_and(|o| !o.is_empty()) =>
            {
                return None;
            }
            Some("_parent") if path.len() <= 1 => None,
            Some("_parent") => Some(path[..path.len() - 1].to_vec()),
            Some("_self" | "") | None => Some(path.to_vec()),
            Some(_) => {
                let mut found = Vec::new();
                let named = target.unwrap_or("");
                if !page.subframes.find_named(&page.document, named, &mut found) {
                    // An unknown name: the frame itself.
                    Some(path.to_vec())
                } else if found.starts_with(path)
                    || path.starts_with(&found)
                    || page
                        .subframes
                        .frame_at(path)
                        .zip(page.subframes.frame_at(&found))
                        .is_some_and(|(a, b)| a.origin().same_origin(b.origin()))
                {
                    // HTML "familiar with": the frame itself, its ancestors and descendants,
                    // and frames whose document is same-origin with the source's.
                    Some(found)
                } else {
                    // A frame of another origin elsewhere in the page: nothing happens.
                    return None;
                }
            }
        };
        // An ancestor frame (not the view) only when its document is same-origin with the
        // source's (stricter than Chrome's `CanNavigate`, which also accepts a same-origin
        // ancestor of the target): a cross-origin frame cannot navigate the frame that embeds
        // it, by `_parent` or by name.
        if let Some(dest) = &dest
            && path.starts_with(dest)
            && dest.as_slice() != path
            && !page
                .subframes
                .frame_at(path)
                .zip(page.subframes.frame_at(dest))
                .is_some_and(|(a, b)| a.origin().same_origin(b.origin()))
        {
            return None;
        }
        match dest {
            None => sandbox.allows_top_navigation().then_some(FrameDest::View),
            // The sandboxed navigation flag: only the frame itself and its descendants.
            Some(dest) => {
                (!sandbox.active || dest.starts_with(path)).then_some(FrameDest::Frame(dest))
            }
        }
    }

    /// The iframes down to the frame of the page that `target` names (see
    /// `FrameSet::find_named`). `None` for the keywords (`_self`, `_parent`, `_top`,
    /// `_blank`), an empty name and a name no frame of the page has.
    pub(crate) fn named_frame(&self, target: &str) -> Option<Vec<NodeId>> {
        if target.is_empty()
            || ["_self", "_parent", "_top", "_blank"]
                .iter()
                .any(|k| target.eq_ignore_ascii_case(k))
        {
            return None;
        }
        let page = self.page.as_ref()?;
        let mut path = Vec::new();
        page.subframes
            .find_named(&page.document, target, &mut path)
            .then_some(path)
    }

    /// Navigates the iframe at `path` and schedules the rendering update that loads it. `form`
    /// is a form submission's request (its body for a `POST`, see `FrameSet::navigate`).
    /// `source` is the document that started the navigation: the page (empty) or the frame
    /// document at that path. A `blob:` URL is resolved now in that document's own store and
    /// checked against its policy in force (see `frames::BlobNav::start`); the frame document
    /// then inherits from it.
    pub(crate) fn navigate_frame(
        &mut self,
        (source, path): (&[NodeId], &[NodeId]),
        url: Url,
        referrer: Option<crate::referrer::NavReferrer>,
        in_document: bool,
        form: Option<crate::frames::FrameForm>,
    ) {
        let Some(page) = self.page.as_mut() else {
            return;
        };
        let blob = if url.scheme() != "blob" {
            None
        } else if source.is_empty() {
            let creator = crate::frames::BlobCreator {
                origin: page.origin.clone(),
                origin_url: page.url.clone(),
                base: page.base.clone(),
                csp: page.csp_in_force(),
                referrer_policy: page.referrer_policy,
            };
            Some(crate::frames::BlobNav::start(
                &url,
                creator,
                page.policy.as_ref(),
                page.blobs.as_ref(),
            ))
        } else {
            // The frame that started it went away: nothing navigates.
            let Some(blob) = page.subframes.blob_navigation(source, &url) else {
                return;
            };
            Some(blob)
        };
        if page
            .subframes
            .navigate(path, url, referrer, in_document, (form, blob))
            == FrameNavigation::Missing
        {
            return;
        }
        // The frames are synchronised with the layout: ask for one.
        page.dirty.relayout(&page.document);
        self.frame_wanted = true;
        self.events.push_back(ViewEvent::FrameInvalidated);
    }

    /// Moves `:hover` or `:active` into the innermost frame under the pointer (or off every
    /// frame); restyles the frames whose documents change at the next rendering update.
    fn set_frame_pointer(&mut self, state: PointerKind, point: Option<&FramePoint>) {
        let mut changed = false;
        if let Some(page) = self.page.as_mut() {
            let mut set = std::mem::take(&mut page.subframes);
            changed = match point {
                Some(p) => set.set_pointer(state, &p.path, Some(p.node)),
                None => set.set_pointer(state, &[], None),
            };
            page.subframes = set;
            if changed {
                page.paint_stale = true;
            }
        }
        if changed {
            self.invalidate_frame();
        }
    }

    /// Moves `:hover` to `element` (or off the document); restyles only when a rule needs it.
    /// A list-box option row always takes the hover highlight, so its change repaints.
    fn set_hover(&mut self, element: Option<NodeId>) {
        let Some(page) = self.page.as_mut() else {
            return;
        };
        self.pointer.hover = element;
        let row = element.filter(|&n| crate::forms::is_list_box_option(&page.document, n));
        let row_changed = page.hover_option != row;
        if row_changed {
            page.hover_option = row;
            page.paint_stale = true;
        }
        let restyled = page.pointer_rules && page.document.set_hover(element);
        if row_changed || restyled {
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
        let link = target.and_then(|t| {
            t.link
                .as_ref()
                .map(|(_, u)| u.clone())
                .or_else(|| t.frame_link.as_ref().map(|l| l.url.clone()))
        });
        if self.pointer.link != link {
            self.pointer.link = link.clone();
            self.events
                .push_back(ViewEvent::HoveredLinkChanged { url: link });
        }
        // The first report compares against the default cursor, so a page that never leaves it
        // emits nothing.
        let bitmap = target.and_then(|t| t.bitmap.clone());
        if self.pointer.cursor.unwrap_or(Cursor::Default) != cursor || self.pointer.bitmap != bitmap
        {
            self.pointer.bitmap = bitmap;
            self.events.push_back(ViewEvent::CursorChanged { cursor });
        }
        self.pointer.cursor = Some(cursor);
    }
}

impl View {
    /// Current CSS cursor bitmap after a CursorChanged event. Otherwise
    /// the host should use the event's fallback keyword.
    pub fn cursor_image(&self) -> Option<CursorBitmap> {
        let c = self.pointer.bitmap.as_ref()?;
        Some(CursorBitmap {
            width: c.image.width() as u16,
            height: c.image.height() as u16,
            hotspot: c.hotspot,
            rgba: c.image.rgba().to_vec(),
        })
    }
}
