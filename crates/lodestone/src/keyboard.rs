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
//!   `frames` module). Tab and Shift+Tab visit those whose `tabindex` is not
//!   negative: positive values first (ascending, ties in tree order), then `0` and links without
//!   `tabindex` in tree order, wrapping around. Elements with `display: none`, a `visibility`
//!   other than `visible` (on the element itself) or no box with an area are skipped. Tab from a
//!   focused element that is not in that sequence (a negative `tabindex`) starts at the first
//!   (Shift+Tab: last) element. Keyboard focus scrolls the element into view (through its scroll containers, then the page) with the least
//!   movement and makes it match `:focus-visible`; pointer focus does not.
//! - The first `summary` of a `details` is focusable too; Enter and Space on it toggle it (see the
//!   `details` module).
//! - **Enter** on a focused `a[href]` activates it like a click (same followable schemes,
//!   delegate and policy path; Ctrl or Meta gives [`crate::ViewEvent::OpenInNewViewRequested`]).
//!
//! The ring is the user-agent rule `:focus-visible { outline: 2px solid #1A73E8 }`. No
//! `FocusChanged` event: the design does not name one; [`View::focused_id`] reports the state.
//! Form controls (`input`, `textarea`, `select`, `button`) are focusable too. Not done: `accesskey`, `autofocus`, focus following a removed element, `tabindex`
//! on scroll containers (as focus targets), arrow-key navigation between focusable elements,
//! Tab and keyboard activation inside a frame (its focusables are not in the page's sequence
//! yet, see part 3c).

use std::collections::{HashMap, HashSet};

use lode_dom::{Document, NodeId};
use lode_layout::{LayoutBox, Point, Rect};

use crate::pointer::{Modifiers, PointerButton};
use crate::{Page, View};

/// Distance of an arrow-key scroll, in CSS px.
pub const LINE_PX: f32 = 40.0;

/// Most focusable elements Tab navigation looks at in one document (further ones are ignored).
const MAX_FOCUSABLE: usize = 10_000;

/// A key of an [`InputEvent::Key`].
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
fn tabindex(doc: &Document, node: NodeId) -> Option<i32> {
    let v = doc.element(node)?.attr("tabindex")?.trim();
    v.strip_prefix('+').unwrap_or(v).parse().ok()
}

/// Whether `node` is an element that can take focus.
fn focusable(doc: &Document, node: NodeId) -> bool {
    doc.element(node).is_some_and(|e| {
        (e.name == "a" && e.attr("href").is_some()) || tabindex(doc, node).is_some()
    }) || crate::forms::focusable_control(doc, node)
        || crate::details::is_summary_widget(doc, node)
}

/// The nearest focusable element from `node` up.
pub(crate) fn focus_target(doc: &Document, node: NodeId) -> Option<NodeId> {
    let mut cur = Some(node);
    while let Some(n) = cur {
        if focusable(doc, n) {
            return Some(n);
        }
        cur = doc.node(n).parent();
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
        cur = doc.node(n).parent();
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

impl Page {
    /// The document-space union of the boxes, line fragments and text of each element of
    /// `wanted` (and of its descendants); elements without any are absent.
    pub(crate) fn element_rects(&self, wanted: &HashSet<NodeId>) -> HashMap<NodeId, Rect> {
        let mut out = HashMap::new();
        if let Some(root) = &self.layout.root {
            collect_rects(&self.document, wanted, &mut out, root);
        }
        out
    }

    /// The elements Tab visits, in order, with their rects.
    fn tab_sequence(&self) -> Vec<(NodeId, Rect)> {
        let doc = &self.document;
        let mut cands: Vec<(NodeId, i32)> = Vec::new();
        for n in doc.descendants(doc.root()) {
            if cands.len() >= MAX_FOCUSABLE {
                break;
            }
            if !focusable(doc, n) {
                continue;
            }
            let ti = tabindex(doc, n).unwrap_or(0);
            if ti < 0 {
                continue;
            }
            let shown = self.styles.get(n).is_none_or(|s| {
                s.display != lode_css::Display::None
                    && s.visibility == lode_css::Visibility::Visible
            });
            if shown {
                cands.push((n, ti));
            }
        }
        let wanted: HashSet<NodeId> = cands.iter().map(|c| c.0).collect();
        let rects = self.element_rects(&wanted);
        // A stable sort keeps tree order within one tabindex; zero goes last.
        cands.sort_by_key(|&(_, ti)| if ti == 0 { i64::MAX } else { i64::from(ti) });
        cands
            .into_iter()
            .filter_map(|(n, _)| rects.get(&n).map(|r| (n, *r)))
            .collect()
    }
}

impl View {
    pub(crate) fn key_input(&mut self, key: Key, modifiers: Modifiers, pressed: bool) {
        if !pressed || self.page.is_none() {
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

    /// Enter on a focused `a[href]`: a click.
    fn activate_focused(&mut self, modifiers: Modifiers) {
        let Some(page) = self.page.as_ref() else {
            return;
        };
        let Some(node) = page.document.focus() else {
            return;
        };
        let is_link = page
            .document
            .element(node)
            .is_some_and(|e| e.name == "a" && e.attr("href").is_some());
        if !is_link {
            return;
        }
        if let Some((n, url)) = page.link_of(node) {
            self.activate_link(n, url, PointerButton::Primary, modifiers);
        }
    }

    fn move_focus(&mut self, forward: bool) {
        let Some(page) = self.page.as_ref() else {
            return;
        };
        let seq = page.tab_sequence();
        if seq.is_empty() {
            return;
        }
        let len = seq.len();
        let at = page
            .document
            .focus()
            .and_then(|f| seq.iter().position(|(n, _)| *n == f));
        let next = match (at, forward) {
            (Some(i), true) => (i + 1) % len,
            (Some(i), false) => (i + len - 1) % len,
            (None, true) => 0,
            (None, false) => len - 1,
        };
        let (node, rect) = seq[next];
        self.set_focus(Some(node), true);
        let rect = self.reveal_in_containers(node, rect, false);
        self.scroll_into_view(rect);
    }

    /// Scrolls the least that brings `rect` (document space) into the viewport (inset by the
    /// root element's `scroll-padding`); a rect taller than that region is aligned to its top.
    fn scroll_into_view(&mut self, rect: Rect) {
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
    }

    /// A pointer press at the page element `target` or inside the frame at `frame`: focuses the
    /// nearest focusable ancestor-or-self there (without `:focus-visible`) or clears focus, and
    /// clears the focus of the page or the other frames (only one document has focus).
    pub(crate) fn focus_for_press(
        &mut self,
        target: Option<NodeId>,
        frame: Option<&crate::frames::FramePoint>,
    ) {
        let Some(page) = self.page.as_mut() else {
            return;
        };
        // A press in a frame's document never focuses that frame's `<iframe>` element.
        let node = match frame {
            Some(_) => None,
            None => target.and_then(|t| focus_target(&page.document, t)),
        };
        let page_changed = page.document.set_focus(node, false);
        let mut set = std::mem::take(&mut page.subframes);
        let frame_changed = match frame {
            Some(p) => set.focus_in(&p.path, p.node),
            None => set.clear_focus(),
        };
        page.subframes = set;
        if frame_changed {
            page.frames_stale = true;
        }
        if page_changed || frame_changed {
            self.invalidate_frame();
        }
    }

    pub(crate) fn set_focus(&mut self, node: Option<NodeId>, visible: bool) {
        let Some(page) = self.page.as_mut() else {
            return;
        };
        let mut changed = page.document.set_focus(node, visible);
        // Only one document has focus: focus on the page clears every frame's.
        let mut set = std::mem::take(&mut page.subframes);
        let frames_changed = set.clear_focus();
        page.subframes = set;
        if frames_changed {
            page.frames_stale = true;
        }
        changed |= frames_changed;
        if changed {
            self.invalidate_frame();
        }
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
