//! Keyboard input (M3.10): scrolling keys, focus and Tab navigation, Enter on links.
//!
//! The embedder sends [`InputEvent::Key`] (only presses act; a release is ignored). Keys with
//! Ctrl, Alt or Meta held are left to the embedder, except Ctrl or Meta + Enter on a focused link.
//!
//! - **Scrolling** (unless a focused form control consumes the key, see the `forms` module): ArrowUp / ArrowDown move by
//!   [`LINE_PX`] CSS px; PageDown, PageUp, Space and Shift+Space by the viewport height minus
//!   10%; Home and End go to the top and bottom. The offset is clamped like wheel scrolling.
//!   With a focused element inside a user-scrollable container (`overflow: auto | scroll`) the
//!   innermost such container scrolls instead (page size from its height; chaining to the
//!   ancestors and the page for the relative keys), see the `scroll` module.
//! - **Focus**: `a[href]` and elements with a `tabindex` attribute holding an integer are
//!   focusable by a pointer press (the nearest focusable ancestor-or-self of the target gets
//!   focus, a press elsewhere clears it; a press inside an `<iframe>`'s document focuses the
//!   nearest focusable element there and clears the page's and the other frames' focus, see the
//!   `frames` module). Tab and Shift+Tab visit those whose `tabindex` is not negative across
//!   the page and every frame's document in document tree order (a frame's focusables sit at
//!   its `<iframe>`): positive values first (ascending, ties in that order), then `0` and links
//!   without `tabindex`, in that order, wrapping around. Elements with `display: none`, a
//!   `visibility` other than `visible` (on the element itself) or no box with an area are
//!   skipped. Tab from a focused element that is not in that sequence (a negative `tabindex`)
//!   starts at the first (Shift+Tab: last) element. Keyboard focus scrolls the element into
//!   view with the least movement — through its frame's scroll containers and the frame, then
//!   each enclosing frame's, then the page's around the outermost `<iframe>` and the page (a
//!   documented simplification: the page aligns that iframe, not the exact element inside it) —
//!   and makes it match `:focus-visible`; pointer focus does so for what takes text only, and
//!   any key without Ctrl, Alt or Meta makes the focused element match it.
//! - The first `summary` of a `details` is focusable too; Enter and Space on it toggle it (see the
//!   `details` module).
//! - **Autofocus**: after a load, if no element of the page or of a frame's document has focus,
//!   the first focusable element in the page document's tree order with an `autofocus`
//!   attribute that is shown and has a box takes focus, once per page. A closed `<dialog>` hides
//!   its contents, so its `autofocus` element waits until the dialog is shown later (the dialog
//!   bindings focus its first `autofocus` descendant on `show()` and `showModal()`). A frame
//!   document's own `autofocus` elements are not processed.
//! - **Access keys**: Alt + key (`Ctrl+Alt` + key on macOS, where Option types characters), or
//!   Alt+Shift + key, on the page document finds the first element in tree order that is not
//!   inert or in template contents and whose `accesskey` attribute has the key as a
//!   space-separated token (case-insensitive). It takes
//!   focus if it is focusable, then runs a synthetic primary `click`: a listener can cancel it,
//!   else the element activates (a link follows, a label or button activates its control or
//!   form, a checkbox or radio toggles, a summary toggles its `details`). Other modifiers and
//!   plain keys are ignored, and frame documents are not searched.
//! - **Enter** on a focused `a[href]` activates it like a click (same followable schemes,
//!   delegate and policy path; Ctrl or Meta gives [`crate::ViewEvent::OpenInNewViewRequested`]).
//!   In a frame's document the same goes through the frame's link rules and `target` (see the
//!   `frames` module).
//! - With a frame's document focused (see part 3c in the `frames` module) the scroll keys act
//!   there: the frame's user-scrollable containers and its own scroll on both axes
//!   (ArrowLeft / ArrowRight and the horizontal containers for `scroll_x`), without chaining
//!   for Home and End; what the relative keys do not take chains to the page's scroll
//!   containers around the `<iframe>` and finally the page itself.
//!
//! The ring is the user-agent rule `:focus-visible { outline: 2px auto #1A73E8; outline-offset:
//! 1px }`, painted by `outline-style: auto` as two pixels in the UA focus colour
//! (`lode_css::FOCUS_RING_COLOR`) following `border-radius`. No
//! `FocusChanged` event: the design does not name one; [`View::focused_id`] reports the state.
//! Form controls (`input`, `textarea`, `select`, `button`) are focusable too. Not done:
//! focus following a removed element, `tabindex` on scroll containers (as focus targets),
//! arrow-key navigation between focusable elements, `autofocus` and `accesskey` in a frame's
//! document, and selection in a frame's document (Ctrl or Meta + A selects all of it, + C
//! copies it).

use std::collections::{HashMap, HashSet};

use lode_dom::{Document, FocusBy, NodeId};
use lode_layout::{LayoutBox, Point, Rect};

use crate::frames::TabStop;
use crate::pointer::{Modifiers, PointerButton};
use crate::{Page, View};

/// Distance of an arrow-key scroll, in CSS px.
pub const LINE_PX: f32 = 40.0;

/// Most focusable elements Tab navigation looks at in one document (further ones are ignored).
pub(crate) const MAX_FOCUSABLE: usize = 10_000;

/// A key of an [`InputEvent::Key`].
/// Which scroll keys a focused element takes for itself instead of scrolling
/// ([`crate::PaintSnapshot::keys_taken`]): a text field takes the arrows, Space, Home and End,
/// a slider the arrows, PageUp / PageDown, Home and End, and so on.
#[derive(Copy, Clone, Debug, Default, PartialEq, Eq)]
pub struct ScrollKeys {
    /// ArrowUp and ArrowDown.
    pub arrows: bool,
    /// PageUp and PageDown.
    pub pages: bool,
    /// Space and Shift + Space.
    pub space: bool,
    /// Home and End.
    pub ends: bool,
}

#[derive(Copy, Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum Key {
    Tab,
    Enter,
    Space,
    ArrowUp,
    ArrowDown,
    ArrowLeft,
    ArrowRight,
    PageUp,
    PageDown,
    Home,
    End,
    Escape,
    Backspace,
    Delete,
    /// A character key (not acted on; typed text is sent as [`crate::InputEvent::Text`]).
    Char(char),
}

/// The `tabindex` attribute as an integer (`None` when absent or not an integer).
pub(crate) fn tabindex(doc: &Document, node: NodeId) -> Option<i32> {
    let v = doc.element(node)?.attr("tabindex")?.trim();
    v.strip_prefix('+').unwrap_or(v).parse().ok()
}

/// Whether `node` is an element that can take focus.
pub(crate) fn focusable(doc: &Document, node: NodeId) -> bool {
    focusable_in(doc, node, false)
}

pub(crate) fn focusable_in(doc: &Document, node: NodeId, remote: bool) -> bool {
    if doc.inert(node)
        || doc.in_template_contents(node)
        || doc.delegates_focus(node)
        || lode_dom::forms::is_disabled(doc, node)
        || doc.element(node).is_some_and(|e| {
            lode_dom::forms::input_type(e) == Some(lode_dom::forms::InputType::Hidden)
        })
        || std::iter::once(node)
            .chain(doc.flat_ancestors(node))
            .any(|n| doc.element(n).is_some_and(|e| e.attr("hidden").is_some()))
    {
        return false;
    }
    remote
        || doc.element(node).is_some_and(|e| {
            (matches!(e.name.as_str(), "a" | "area") && e.attr("href").is_some())
                || tabindex(doc, node).is_some()
        })
        || doc.edit_host(node) == Some(node)
        || doc.is_associated(node)
        || crate::forms::focusable_control(doc, node)
        || crate::details::disclosure_for_key(doc, node).is_some()
}

/// Whether the styles let `node` take the focus: it is rendered, and visible itself.
pub(crate) fn shown(doc: &Document, styles: &lode_css::StyledDocument, node: NodeId) -> bool {
    use lode_css::{ContentVisibility, Display, Visibility};
    let own = styles.get(node);
    if !own.is_some_and(|s| {
        s.visibility == Visibility::Visible
            && !matches!(s.display, Display::None | Display::Contents)
    }) {
        return false;
    }
    let mut below = node;
    for n in doc.flat_ancestors(node) {
        if n == doc.root() {
            return true;
        }
        if let Some(e) = doc.element(n) {
            let closed = doc.is_details(n)
                && e.attr("open").is_none()
                && doc.first_summary(n) != Some(below);
            if closed
                || styles.get(n).is_none_or(|s| {
                    s.display == Display::None
                        || s.content_visibility == ContentVisibility::Hidden
                            && !matches!(s.display, Display::Inline | Display::Contents)
                })
            {
                return false;
            }
        }
        below = n;
    }
    false
}

/// Whether `node`, which has the focus, can keep it: script can hide or disable it. One that was
/// taken out of the document still has it when it is put back.
pub(crate) fn keeps_focus(doc: &Document, styles: &lode_css::StyledDocument, node: NodeId) -> bool {
    !doc.is_inclusive_ancestor(doc.root(), node)
        || !doc.inert(node) && !lode_dom::forms::is_disabled(doc, node) && shown(doc, styles, node)
}

/// The nearest focusable element from `node` up, or the one that a shadow host on the way
/// delegates its focus to.
pub(crate) fn focus_target(doc: &Document, node: NodeId) -> Option<NodeId> {
    let mut cur = Some(node);
    while let Some(n) = cur {
        if focusable(doc, n) {
            return Some(n);
        }
        if doc.delegates_focus(n)
            && let Some(inner) = doc.focus_delegate(n, &|n| focusable(doc, n))
        {
            return Some(inner);
        }
        cur = doc.flat_parent(n);
    }
    None
}

fn union(a: Rect, b: Rect) -> Rect {
    let (x0, y0) = (a.x.min(b.x), a.y.min(b.y));
    let (x1, y1) = (
        (a.x + a.width).max(b.x + b.width),
        (a.y + a.height).max(b.y + b.height),
    );
    Rect {
        x: x0,
        y: y0,
        width: x1 - x0,
        height: y1 - y0,
    }
}

/// Adds `rect` to `node` and every ancestor that is in `wanted`.
fn add_rect(
    doc: &Document,
    wanted: &HashSet<NodeId>,
    out: &mut HashMap<NodeId, Rect>,
    node: NodeId,
    rect: Rect,
) {
    if !(rect.width > 0.0 && rect.height > 0.0) {
        return;
    }
    let mut cur = Some(node);
    while let Some(n) = cur {
        if wanted.contains(&n) {
            out.entry(n)
                .and_modify(|r| *r = union(*r, rect))
                .or_insert(rect);
        }
        cur = doc.flat_parent(n);
    }
}

/// The document-px rects of the boxes, fragments and inline fragments of the tree (layout
/// coordinates are parent-relative: the walk accumulates the offsets of the boxes above). The
/// rects of one node are unioned, so the visiting order does not matter.
fn collect_rects(
    doc: &Document,
    wanted: &HashSet<NodeId>,
    out: &mut HashMap<NodeId, Rect>,
    root: &LayoutBox,
) {
    // (box, document position of its parent's content-box origin)
    let mut stack: Vec<(&LayoutBox, Point)> = vec![(root, Point::default())];
    while let Some((b, frame)) = stack.pop() {
        let own = lode_layout::content_origin(b, frame);
        if let Some(n) = b.node {
            add_rect(
                doc,
                wanted,
                out,
                n,
                lode_layout::placed(b, frame).border_box(),
            );
        }
        for line in &b.lines {
            for f in &line.fragments {
                let r = Rect {
                    x: own.x + f.origin.x,
                    y: own.y + line.rect.y,
                    width: f.width,
                    height: line.rect.height,
                };
                add_rect(doc, wanted, out, f.node, r);
            }
            for ib in &line.inline_boxes {
                let r = Rect {
                    x: own.x + ib.rect.x,
                    y: own.y + ib.rect.y,
                    ..ib.rect
                };
                add_rect(doc, wanted, out, ib.node, r);
            }
            stack.extend(line.atomics.iter().map(|a| (&a.layout, own)));
        }
        stack.extend(b.children.iter().map(|c| (c, own)));
    }
}

/// The document-space union of the boxes, line fragments and text of each element of `wanted`
/// (and of its descendants) in `doc`, laid out by `root`; elements without any are absent.
pub(crate) fn element_rects(
    doc: &Document,
    wanted: &HashSet<NodeId>,
    root: &LayoutBox,
) -> HashMap<NodeId, Rect> {
    let mut out = HashMap::new();
    collect_rects(doc, wanted, &mut out, root);
    out
}

/// Records `node` as a Tab stop in `out` if it is focusable, its `tabindex` is not negative,
/// and its style shows it (hidden and `display: none` elements are skipped).
pub(crate) fn tab_candidate(
    doc: &Document,
    styles: &lode_css::StyledDocument,
    node: NodeId,
    path: &[NodeId],
    out: &mut Vec<(Vec<NodeId>, NodeId, i32)>,
    remote: bool,
) {
    if out.len() >= MAX_FOCUSABLE || !focusable_in(doc, node, remote) {
        return;
    }
    let ti = tabindex(doc, node).unwrap_or(0);
    if ti < 0 {
        return;
    }
    let shown = styles.get(node).is_none_or(|s| {
        s.display != lode_css::Display::None && s.visibility == lode_css::Visibility::Visible
    });
    if shown {
        out.push((path.to_vec(), node, ti));
    }
}

impl Page {
    /// The document-space union of the boxes, line fragments and text of each element of
    /// `wanted` (and of its descendants); elements without any are absent.
    pub(crate) fn element_rects(&self, wanted: &HashSet<NodeId>) -> HashMap<NodeId, Rect> {
        match &self.layout.root {
            Some(root) => element_rects(&self.document, wanted, root),
            None => HashMap::new(),
        }
    }
}

impl View {
    /// Send a physical key with its UI Events location (0 standard, 1 left,
    /// 2 right, 3 numeric keypad). Other values fall back to standard.
    pub fn send_key_at(&mut self, key: Key, modifiers: Modifiers, pressed: bool, location: u32) {
        let location = if location <= 3 { location } else { 0 };
        if self.page.is_none() {
            return;
        }
        if pressed && !(modifiers.ctrl || modifiers.alt || modifiers.meta) {
            self.focus_key();
        }
        // Script sees the key first (`keydown`, `keyup`); a canceled `keydown` is the whole key.
        let allowed = self.dom_key(key, modifiers, pressed, location);
        if let Some(page) = self.page.as_mut() {
            page.text_suppressed = pressed && !allowed;
        }
        if !allowed || !pressed {
            return;
        }
        // A frame's document focused by the keyboard takes the keys (part 3c); only one
        // document has focus. Selection keys act on the document that has a selection or the
        // focus (Ctrl or Meta + A and + C), then the frame takes the rest.
        if let Some((path, node)) = self.frame_key_target() {
            if self.frame_control_key(&path, node, key, modifiers) {
                return;
            }
            if self.selection_key(key, modifiers) {
                return;
            }
            self.frame_key(&path, key, modifiers);
            return;
        }
        if let Key::Char(c) = key
            && modifiers.alt
            && !modifiers.meta
            && modifiers.ctrl == cfg!(target_os = "macos")
            && self.access_key(c, modifiers)
        {
            return;
        }
        if key == Key::Escape && self.end_drag(true, None, (0., 0.)) {
            return;
        }
        if self.clipboard_key(key, modifiers) || self.edit_key(key, modifiers) {
            return;
        }
        // A focused form control takes its editing and toggling keys first (`forms` module).
        if self.forms_key(key, modifiers) {
            return;
        }
        if matches!(key, Key::Enter | Key::Space)
            && !(modifiers.ctrl || modifiers.alt || modifiers.meta || modifiers.shift)
            && self.details_key()
        {
            return;
        }
        if key == Key::Enter {
            self.activate_focused(modifiers);
            return;
        }
        if self.selection_key(key, modifiers) {
            return;
        }
        if modifiers.ctrl || modifiers.alt || modifiers.meta {
            return;
        }
        if key == Key::Tab {
            self.move_focus(!modifiers.shift);
            return;
        }
        // Scroll keys act on the innermost scroll container around the focused element.
        let chain = self.key_scroll_chain();
        let page = self.key_page_px(&chain);
        match key {
            Key::ArrowRight => self.key_scroll_by_xy(&chain, LINE_PX, 0.),
            Key::ArrowLeft => self.key_scroll_by_xy(&chain, -LINE_PX, 0.),
            Key::ArrowDown => self.key_scroll_by(&chain, LINE_PX),
            Key::ArrowUp => self.key_scroll_by(&chain, -LINE_PX),
            Key::PageDown => self.key_scroll_by(&chain, page),
            Key::PageUp => self.key_scroll_by(&chain, -page),
            Key::Space => self.key_scroll_by(&chain, if modifiers.shift { -page } else { page }),
            Key::Home => self.key_scroll_edge(&chain, false),
            Key::End => self.key_scroll_edge(&chain, true),
            _ => {}
        }
    }

    /// A key with a frame's document focused (see the `frames` module). Scroll keys act on
    /// the frame's containers and its own scroll first; what the frame does not take chains
    /// to the page's containers around the `<iframe>` and then the page (Home and End never
    /// chain). Enter activates the frame's focused link like a click there; Tab visits the
    /// page's and every frame's focusables in one sequence.
    fn frame_key(&mut self, path: &[NodeId], key: Key, modifiers: Modifiers) {
        if !modifiers.ctrl
            && !modifiers.alt
            && !modifiers.meta
            && self.frame_form_key(key, modifiers)
        {
            return;
        }
        if key == Key::Enter {
            self.activate_focused(modifiers);
            return;
        }
        if modifiers.ctrl || modifiers.alt || modifiers.meta {
            return;
        }
        if key == Key::Tab {
            self.move_focus(!modifiers.shift);
            return;
        }
        let Some(page) = self.page.as_ref() else {
            return;
        };
        let page_px = page.subframes.key_page_px(path).unwrap_or(0.0);
        match key {
            Key::ArrowDown => self.frame_scroll_by(path, LINE_PX),
            Key::ArrowUp => self.frame_scroll_by(path, -LINE_PX),
            Key::ArrowRight => self.frame_scroll_by_x(path, LINE_PX),
            Key::ArrowLeft => self.frame_scroll_by_x(path, -LINE_PX),
            Key::PageDown => self.frame_scroll_by(path, page_px),
            Key::PageUp => self.frame_scroll_by(path, -page_px),
            Key::Space => {
                self.frame_scroll_by(path, if modifiers.shift { -page_px } else { page_px })
            }
            Key::Home => self.frame_scroll_edge(path, false),
            Key::End => self.frame_scroll_edge(path, true),
            _ => {}
        }
    }

    /// Scrolls the focused frame by `dy`; what is left after the frame's containers and its
    /// own scroll chains to the page's containers around the `<iframe>` and then the page.
    fn frame_scroll_by(&mut self, path: &[NodeId], dy: f32) {
        let (rest, changed, iframe) = {
            let Some(page) = self.page.as_mut() else {
                return;
            };
            let Some((rest, changed)) = page.subframes.key_scroll_by(path, dy) else {
                return;
            };
            if changed {
                page.paint_stale = true;
            }
            (rest, changed, path.first().copied())
        };
        if changed {
            self.invalidate_frame();
        }
        if rest != 0.0 {
            let chain = match (self.page.as_ref(), iframe) {
                (Some(page), Some(node)) => page.container_chain(node, false),
                _ => Vec::new(),
            };
            self.key_scroll_by(&chain, rest);
        }
    }

    /// Scrolls the focused frame by `dx`; what is left after the frame's horizontal
    /// containers and its own `scroll_x` goes to the page's containers around the
    /// `<iframe>` and then to the page.
    fn frame_scroll_by_x(&mut self, path: &[NodeId], dx: f32) {
        let (rest, changed, iframe) = {
            let Some(page) = self.page.as_mut() else {
                return;
            };
            let Some((rest, changed)) = page.subframes.key_scroll_by_x(path, dx) else {
                return;
            };
            if changed {
                page.paint_stale = true;
            }
            (rest, changed, path.first().copied())
        };
        if changed {
            self.invalidate_frame();
        }
        if rest != 0.0 {
            let chain = match (self.page.as_ref(), iframe) {
                (Some(page), Some(node)) => page.container_chain(node, false),
                _ => Vec::new(),
            };
            self.key_scroll_by_xy(&chain, rest, 0.0);
        }
    }

    /// Home / End in a frame: its innermost user-scrollable container jumps, or its own
    /// scroll; never the page.
    fn frame_scroll_edge(&mut self, path: &[NodeId], end: bool) {
        let changed = match self.page.as_mut() {
            Some(page) => page.subframes.key_scroll_edge(path, end).unwrap_or(false),
            None => false,
        };
        if changed {
            if let Some(page) = self.page.as_mut() {
                page.paint_stale = true;
            }
            self.invalidate_frame();
        }
    }

    /// Enter on a focused `a[href]` or `area[href]`: a click (in the page or in a frame's document).
    fn activate_focused(&mut self, modifiers: Modifiers) {
        let Some(page) = self.page.as_ref() else {
            return;
        };
        if let Some(node) = page.document.focus() {
            let is_link = page.document.element(node).is_some_and(|e| {
                matches!(e.name.as_str(), "a" | "area") && e.attr("href").is_some()
            });
            if !is_link {
                return;
            }
            let link = page.link_of(node);
            // Enter on a link is a click for script; canceled, the link is not followed.
            if !self.dom_mouse("click", node, (0.0, 0.0), PointerButton::Primary, modifiers) {
                return;
            }
            if let Some((n, url)) = link {
                self.activate_link(n, url, PointerButton::Primary, modifiers);
            } else {
                self.click_link_script(&[], node, modifiers);
            }
            return;
        }
        if let Some(link) = page.subframes.focused_link() {
            // A click in the frame's context first; canceled, the link is not followed.
            let (path, node) = (link.path.clone(), link.node);
            if !self.dom_mouse_at(
                &path,
                "click",
                node,
                (0.0, 0.0),
                PointerButton::Primary,
                modifiers,
            ) {
                return;
            }
            self.activate_frame_link(link, PointerButton::Primary, modifiers);
        } else if let Some((path, node)) = page.subframes.focused_position()
            && let Some(doc) = page.subframes.frame_at(&path).map(|f| f.document())
            && doc.element(node).is_some_and(|e| {
                matches!(e.name.as_str(), "a" | "area") && e.attr("href").is_some()
            })
            && self.dom_mouse_at(
                &path,
                "click",
                node,
                (0.0, 0.0),
                PointerButton::Primary,
                modifiers,
            )
        {
            self.click_link_script(&path, node, modifiers);
        }
    }

    /// Enter or Space on a focused button of a frame's document is a click on it (a submit
    /// button submits, see the `submit` module); Enter in a one-line field, checkbox or radio
    /// button there is implicit submission. Returns whether the key was taken.
    fn frame_form_key(&mut self, key: Key, modifiers: Modifiers) -> bool {
        if !matches!(key, Key::Enter | Key::Space) {
            return false;
        }
        let Some((path, node)) = self
            .page
            .as_ref()
            .and_then(|p| p.subframes.focused_position())
        else {
            return false;
        };
        // The key is the user's, but the focus may be a frame script's `focus()`: only an
        // element the user focused (press or Tab) makes it a user-activated submission.
        let activated = self
            .page
            .as_ref()
            .is_some_and(|p| p.user_frame_focus.as_ref() == Some(&(path.clone(), node)));
        let Some(doc) = self
            .page
            .as_ref()
            .and_then(|p| p.subframes.frame_at(&path))
            .map(|f| f.document())
        else {
            return false;
        };
        if crate::submit::button_kind(doc, node).is_some() {
            // A click in the frame's context first; canceled, the button does nothing.
            if self.dom_mouse_at(
                &path,
                "click",
                node,
                (0.0, 0.0),
                PointerButton::Primary,
                modifiers,
            ) {
                self.activate_frame_button(&path, node, activated);
            }
            return true;
        }
        let field = doc
            .element(node)
            .filter(|e| e.namespace == lode_dom::Namespace::Html && e.name == "input")
            .and_then(lode_dom::forms::input_type)
            .is_some_and(|t| {
                t.is_text_field()
                    || matches!(
                        t,
                        lode_dom::forms::InputType::Checkbox | lode_dom::forms::InputType::Radio
                    )
            });
        if key == Key::Enter && field {
            self.commit_frame_edit(&path, node);
            self.frame_implicit_submit(&path, node, activated);
            return true;
        }
        false
    }

    pub(crate) fn move_focus(&mut self, forward: bool) {
        let Some(page) = self.page.as_ref() else {
            return;
        };
        let seq = page.tab_stops();
        let len = seq.len();
        let at = self
            .focused_position()
            .and_then(|(path, node)| seq.iter().position(|s| s.path == path && s.node == node));
        if self.outer_origins.is_some()
            && (len == 0 || at.is_some_and(|i| if forward { i + 1 == len } else { i == 0 }))
        {
            self.set_focus(None, FocusBy::Keyboard);
            self.focus_exit = true;
            return;
        }
        if len == 0 {
            return;
        }
        let next = match (at, forward) {
            (Some(i), true) => (i + 1) % len,
            (Some(i), false) => (i + len - 1) % len,
            (None, true) => 0,
            (None, false) => len - 1,
        };
        let stop = seq[next].clone();
        self.focus_stop(&stop);
        self.reveal_stop(&stop);
    }

    /// The focused element and the iframes from the page down to its document.
    pub(crate) fn focused_position(&self) -> Option<(Vec<NodeId>, NodeId)> {
        let page = self.page.as_ref()?;
        if let Some(node) = page.document.focus() {
            return Some((Vec::new(), node));
        }
        page.subframes.focused_position()
    }

    /// Focuses a Tab stop, matching `:focus-visible`; a frame's document clears the page's
    /// and every other frame's focus.
    pub(crate) fn focus_stop(&mut self, stop: &TabStop) {
        if stop.path.is_empty() {
            self.set_focus(Some(stop.node), FocusBy::Keyboard);
            return;
        }
        let before = self.focused_position();
        let Some(page) = self.page.as_mut() else {
            return;
        };
        let mut changed = page.document.focus_by(None, FocusBy::Keyboard);
        page.focused_frame = Some(stop.path.clone());
        let mut set = std::mem::take(&mut page.subframes);
        changed |= set.focus_in(&stop.path, stop.node, FocusBy::Keyboard);
        page.subframes = set;
        page.user_frame_focus = page.subframes.focused_position();
        if changed {
            page.paint_stale = true;
            self.invalidate_frame();
        }
        let after = self.focused_position();
        self.dom_focus_changed(before, after);
    }

    /// Brings a Tab stop into view: through its frame's containers and scroll, then each
    /// enclosing frame's (for the nested `<iframe>`), then the page's around the outermost
    /// `<iframe>` and the page itself (a documented simplification: the page aligns that
    /// iframe, not the exact element inside it).
    pub(crate) fn reveal_stop(&mut self, stop: &TabStop) {
        if stop.path.is_empty() {
            let rect = self.reveal_in_containers(stop.node, stop.rect, false);
            // The page's scroll does not move a fixed box.
            if !(self.page.as_ref()).is_some_and(|p| p.in_fixed(stop.node)) {
                self.scroll_into_view(rect);
            }
            return;
        }
        let outer = stop.path[0];
        let rect = {
            let Some(page) = self.page.as_mut() else {
                return;
            };
            if !page.subframes.reveal(&stop.path, stop.node, stop.rect) {
                return;
            }
            page.paint_stale = true;
            page.element_rects(&HashSet::from([outer]))
                .get(&outer)
                .copied()
                .map(|rect| page.subframes.content_rect(outer, rect))
        };
        // The frame's own scroll may have changed even when the iframe has no area.
        self.invalidate_frame();
        if let Some(rect) = rect {
            let rect = self.reveal_in_containers(outer, rect, false);
            if !(self.page.as_ref()).is_some_and(|p| p.in_fixed(outer)) {
                self.scroll_into_view(rect);
            }
        }
    }

    /// Scrolls the least that brings `rect` (document space) into the viewport (inset by the
    /// root element's `scroll-padding`); a rect taller than that region is aligned to its top.
    fn scroll_into_view(&mut self, rect: Rect) {
        self.reveal_viewport_x(rect);
        let pad = self.viewport_padding();
        let p_top = self.scroll_y + pad.top;
        let p_bottom = self.scroll_y + self.viewport.css_size().height - pad.bottom;
        let h = (p_bottom - p_top).max(0.0);
        let (top, bottom) = (rect.y, rect.y + rect.height);
        let dy = if top < p_top || rect.height > h {
            top - p_top
        } else if bottom > p_bottom {
            bottom - p_bottom
        } else {
            0.0
        };
        if dy != 0.0 {
            self.scroll_page_by(dy);
        }
        self.snap_viewport_nearest();
    }

    /// A pointer press at the page element `target` or inside the frame at `frame`: focuses the
    /// nearest focusable ancestor-or-self there or clears focus, and
    /// clears the focus of the page or the other frames (only one document has focus).
    pub(crate) fn focus_for_press(
        &mut self,
        target: Option<NodeId>,
        frame: Option<&crate::frames::FramePoint>,
    ) {
        let before = self.focused_position();
        let Some(page) = self.page.as_mut() else {
            return;
        };
        // A press in a frame's document never focuses that frame's `<iframe>` element.
        let node = match frame {
            Some(_) => None,
            None => target.and_then(|t| focus_target(&page.document, t)),
        };
        let page_changed = page.document.focus_by(node, FocusBy::Pointer);
        page.focused_frame = frame.map(|p| p.path.clone());
        let mut set = std::mem::take(&mut page.subframes);
        let frame_changed = match frame {
            Some(p) => set.focus_in(&p.path, p.node, FocusBy::Pointer),
            None => set.clear_focus(),
        };
        page.subframes = set;
        page.user_frame_focus = page.subframes.focused_position();
        if frame_changed {
            page.paint_stale = true;
        }
        if page_changed || frame_changed {
            self.invalidate_frame();
        }
        let after = self.focused_position();
        self.dom_focus_changed(before, after);
    }

    /// A key was pressed: what has the focus shows it.
    fn focus_key(&mut self) {
        let frame = self.focused_position().map(|(path, _)| path);
        let Some(page) = self.page.as_mut() else {
            return;
        };
        let mut changed = page.document.focus_key();
        if let Some(path) = frame.filter(|p| !p.is_empty())
            && page.subframes.focus_key(&path)
        {
            page.paint_stale = true;
            changed = true;
        }
        if changed {
            self.invalidate_frame();
        }
    }

    pub(crate) fn set_focus(&mut self, node: Option<NodeId>, by: FocusBy) {
        let before = self.focused_position();
        let Some(page) = self.page.as_mut() else {
            return;
        };
        let mut changed = page.document.focus_by(node, by);
        page.focused_frame = None;
        page.user_frame_focus = None;
        // Only one document has focus: focus on the page clears every frame's.
        let mut set = std::mem::take(&mut page.subframes);
        let frames_changed = set.clear_focus();
        page.subframes = set;
        if frames_changed {
            page.paint_stale = true;
        }
        changed |= frames_changed;
        if changed {
            self.invalidate_frame();
        }
        let after = self.focused_position();
        self.dom_focus_changed(before, after);
    }

    /// Takes the focus from an element that the rendering update hid (HTML §6.6.3, "focus
    /// fixup"); `blur` and `focusout` are fired at it, as in Chromium.
    pub(crate) fn fix_focus(&mut self) -> bool {
        let Some(page) = self.page.as_ref().filter(|p| p.dirty.is_clean()) else {
            return false;
        };
        let lost = match page.document.focus() {
            Some(n) => !keeps_focus(&page.document, &page.styles, n),
            None => page.subframes.hides_focus(),
        };
        if lost {
            self.set_focus(None, FocusBy::Script(None));
        }
        lost
    }

    /// The `id` attribute of the focused element (`None` without focus or without an `id`), in
    /// the page or in a frame's document.
    pub fn focused_id(&self) -> Option<String> {
        let page = self.page.as_ref()?;
        if let Some(n) = page.document.focus() {
            return page.document.element(n)?.id().map(str::to_owned);
        }
        page.subframes.focused_id()
    }

    /// Whether an element has focus, in the page or in a frame's document.
    pub fn has_focus(&self) -> bool {
        self.page
            .as_ref()
            .is_some_and(|p| p.document.focus().is_some() || p.subframes.has_focus())
    }
}
