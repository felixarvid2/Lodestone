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
//!   ancestors and the page for the relative keys), see the `scroll` module. With a frame's
//!   document focused its own containers and its own scroll come first, and what nobody there
//!   takes chains to the page's containers around the `<iframe>` and the page (see the
//!   `frames` module); Home and End jump the frame's innermost container, or the frame
//!   itself, without chaining.
//! - **Focus**: `a[href]` and elements with a `tabindex` attribute holding an integer are
//!   focusable by a pointer press (the nearest focusable ancestor-or-self of the target gets
//!   focus, a press elsewhere clears it; a press inside an `<iframe>`'s document focuses the
//!   nearest focusable element there and clears the page's and the other frames' focus, see the
//!   `frames` module). Tab and Shift+Tab visit those whose `tabindex` is not
//!   negative: positive values first (ascending, ties in tree order), then `0` and links without
//!   `tabindex` in tree order, wrapping around. Elements with `display: none`, a `visibility`
//!   other than `visible` (on the element itself) or no box with an area are skipped. Tab from a
//!   focused element that is not in that sequence (a negative `tabindex`) starts at the first
//!   (Shift+Tab: last) element. The sequence is the page's and every frame's focusables in
//!   document tree order (a frame's at its `<iframe>` element), positive `tabindex` values
//!   first (ascending across the page and its frames), then that order; a frame's element is
//!   scrolled into view by its frames and then the page scrolls the outermost `<iframe>`'s
//!   content box into view (a documented simplification: the page does not align the exact
//!   element inside a frame). Keyboard focus scrolls the element into view (through its scroll containers, then the page) with the least
//!   movement and makes it match `:focus-visible`; pointer focus does not.
//! - The first `summary` of a `details` is focusable too; Enter and Space on it toggle it (see the
//!   `details` module).
//! - **Enter** on a focused `a[href]` activates it like a click (same followable schemes,
//!   delegate and policy path; Ctrl or Meta gives [`crate::ViewEvent::OpenInNewViewRequested`]).
//!   In a frame's document it activates that link as a click there does, with the same
//!   `target` rules (see the `frames` module).
//!
//! The ring is the user-agent rule `:focus-visible { outline: 2px solid #1A73E8 }`. No
//! `FocusChanged` event: the design does not name one; [`View::focused_id`] reports the state.
//! Form controls (`input`, `textarea`, `select`, `button`) are focusable too. Not done: `accesskey`, `autofocus`, focus following a removed element, `tabindex`
//! on scroll containers (as focus targets), arrow-key navigation between focusable elements,
//! typed text and form controls in a frame's document.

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
pub(crate) fn collect_rects(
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

    /// The elements Tab visits, in order: the page's and each frame's in document tree
    /// order (a frame's at its `<iframe>` element, its own frames before the next sibling),
    /// positive `tabindex` values first (ascending) and the rest in that order.
    fn tab_sequence(&self) -> Vec<TabStop> {
        let mut out = Vec::new();
        collect_stops(
            &self.document,
            &self.styles,
            self.layout.root.as_ref(),
            &mut Vec::new(),
            None,
            &self.subframes,
            &mut out,
        );
        // A stable sort keeps tree order within one tabindex; zero goes last.
        out.sort_by_key(|s| {
            if s.tabindex == 0 {
                i64::MAX
            } else {
                i64::from(s.tabindex)
            }
        });
        out
    }
}

/// A Tab stop: the element and the iframes from the page down to the element's document
/// (empty for the page), with the boxes to scroll it into view.
pub(crate) struct TabStop {
    pub path: Vec<NodeId>,
    pub node: NodeId,
    /// The `tabindex` key (0 for links without one).
    pub tabindex: i32,
    /// The element's box in its own document's unscrolled layout coordinates.
    pub rect: Rect,
    /// The outermost `<iframe>`'s content box in the page's coordinates (the frame's
    /// viewport), to scroll into view there; `None` for the page.
    pub frame: Option<Rect>,
}

/// What a pass over one document collects: a Tab stop or an `<iframe>` to walk into.
enum Stop {
    Element(NodeId, i32),
    Frame(NodeId),
}

/// Appends the Tab stops of `doc`'s document and of its frames in tree order. `path` holds
/// the iframes down to `doc`'s document; `frame` is the outermost `<iframe>`'s content box
/// in the page's coordinates (`None` for the page).
fn collect_stops(
    doc: &Document,
    styles: &lode_css::StyledDocument,
    root: Option<&lode_layout::LayoutBox>,
    path: &mut Vec<NodeId>,
    frame: Option<Rect>,
    frames: &crate::frames::FrameSet,
    out: &mut Vec<TabStop>,
) {
    let mut items: Vec<Stop> = Vec::new();
    let mut wanted: HashSet<NodeId> = HashSet::new();
    let mut count = 0;
    for n in doc.descendants(doc.root()) {
        if count < MAX_FOCUSABLE && focusable(doc, n) {
            let ti = tabindex(doc, n).unwrap_or(0);
            let shown = styles.get(n).is_none_or(|s| {
                s.display != lode_css::Display::None
                    && s.visibility == lode_css::Visibility::Visible
            });
            if ti >= 0 && shown {
                count += 1;
                wanted.insert(n);
                items.push(Stop::Element(n, ti));
            }
        }
        if frames.tab_frame(n).is_some() {
            // Its border box is needed even though an `<iframe>` is not a Tab stop.
            wanted.insert(n);
            items.push(Stop::Frame(n));
        }
    }
    let mut rects = HashMap::new();
    if let Some(root) = root {
        collect_rects(doc, &wanted, &mut rects, root);
    }
    for item in items {
        match item {
            Stop::Element(n, ti) => {
                if let Some(rect) = rects.get(&n) {
                    out.push(TabStop {
                        path: path.clone(),
                        node: n,
                        tabindex: ti,
                        rect: *rect,
                        frame,
                    });
                }
            }
            Stop::Frame(n) => {
                let Some(child) = frames.tab_frame(n) else {
                    continue;
                };
                // The page scrolls the outermost `<iframe>`'s content box into view (the
                // frames on the way scroll it in their own document).
                let inner = match frame {
                    Some(f) => Some(f),
                    None => rects.get(&n).map(|border| Rect {
                        x: border.x + child.inset.0,
                        y: border.y + child.inset.1,
                        ..*border
                    }),
                };
                path.push(n);
                collect_stops(
                    child.document,
                    child.styles,
                    child.root,
                    path,
                    inner,
                    child.frames,
                    out,
                );
                path.pop();
            }
        }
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
        // Scroll keys act on the focused document: a frame's containers and its own scroll
        // first, then the page's containers around the `<iframe>` and the page.
        if let Some((path, node)) = self.focused_frame() {
            self.frame_key_scroll(&path, node, key, modifiers);
            return;
        }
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

    /// The frame document that has focus, if any: the iframes down to it and the focused
    /// element.
    fn focused_frame(&self) -> Option<(Vec<NodeId>, NodeId)> {
        self.page.as_ref()?.subframes.focused_node()
    }

    /// A scroll key with the focus inside a frame: its containers and its own scroll first,
    /// then the page's containers around the `<iframe>` and the page. Home and End jump the
    /// innermost frame container (or the frame itself) without chaining.
    fn frame_key_scroll(&mut self, path: &[NodeId], node: NodeId, key: Key, modifiers: Modifiers) {
        let Some(page) = self.page.as_mut() else {
            return;
        };
        let mut set = std::mem::take(&mut page.subframes);
        let chain = set.key_chain(path, node);
        let px = set.key_page_px(path, &chain);
        let (rest, changed) = match key {
            Key::ArrowDown => set.key_scroll_by(path, &chain, LINE_PX),
            Key::ArrowUp => set.key_scroll_by(path, &chain, -LINE_PX),
            Key::PageDown => set.key_scroll_by(path, &chain, px),
            Key::PageUp => set.key_scroll_by(path, &chain, -px),
            Key::Space => set.key_scroll_by(path, &chain, if modifiers.shift { -px } else { px }),
            Key::Home => (0.0, set.key_scroll_edge(path, &chain, false)),
            Key::End => (0.0, set.key_scroll_edge(path, &chain, true)),
            _ => (0.0, false),
        };
        page.subframes = set;
        if changed {
            self.offsets_changed();
        }
        if rest == 0.0 {
            return;
        }
        // What the frame did not take chains to the page's containers around the `<iframe>`
        // and the page.
        let chain = match path.last() {
            Some(&iframe) => self
                .page
                .as_ref()
                .map(|p| p.container_chain(iframe, false))
                .unwrap_or_default(),
            None => Vec::new(),
        };
        let (_, rest) = self.scroll_chain(&chain, 0.0, rest);
        if rest != 0.0 {
            self.scroll_page_by(rest);
        }
    }

    /// Enter on a focused `a[href]`: a click (of the page or of a frame's document, with the
    /// same `target` rules).
    fn activate_focused(&mut self, modifiers: Modifiers) {
        if let Some((path, node)) = self.focused_frame() {
            let link = self
                .page
                .as_ref()
                .and_then(|p| p.subframes.focused_link(&path, node));
            if let Some(link) = link {
                self.activate_frame_link(link, PointerButton::Primary, modifiers);
            }
            return;
        }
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
        let at = self.focus_position(&seq);
        let next = match (at, forward) {
            (Some(i), true) => (i + 1) % len,
            (Some(i), false) => (i + len - 1) % len,
            (None, true) => 0,
            (None, false) => len - 1,
        };
        let (path, node, rect, frame) = {
            let s = &seq[next];
            (s.path.clone(), s.node, s.rect, s.frame)
        };
        self.focus_stop(&path, node);
        self.scroll_stop(&path, node, rect, frame);
    }

    /// The position of the focused element in `seq` (`None` when it is not one).
    fn focus_position(&self, seq: &[TabStop]) -> Option<usize> {
        let page = self.page.as_ref()?;
        if let Some(n) = page.document.focus() {
            return seq.iter().position(|s| s.path.is_empty() && s.node == n);
        }
        let (path, node) = page.subframes.focused_node()?;
        seq.iter().position(|s| s.path == path && s.node == node)
    }

    /// Focuses `node` of the page's document (or of the frame at `path`) as Tab does, matching
    /// `:focus-visible`, and clears the focus of every other document.
    fn focus_stop(&mut self, path: &[NodeId], node: NodeId) {
        let Some(page) = self.page.as_mut() else {
            return;
        };
        let mut set = std::mem::take(&mut page.subframes);
        let (page_changed, frame_changed) = if path.is_empty() {
            (page.document.set_focus(Some(node), true), set.clear_focus())
        } else {
            (
                page.document.set_focus(None, true),
                set.focus_in(path, node, true),
            )
        };
        page.subframes = set;
        if frame_changed {
            page.frames_stale = true;
        }
        if page_changed || frame_changed {
            self.invalidate_frame();
        }
    }

    /// Scrolls a new Tab stop into view: the frames on the way scroll it (or the nested
    /// `<iframe>`) into their own viewport, then the page scrolls the outermost `<iframe>`'s
    /// content box.
    fn scroll_stop(&mut self, path: &[NodeId], node: NodeId, rect: Rect, frame: Option<Rect>) {
        let Some(f) = frame else {
            let rect = self.reveal_in_containers(node, rect, false);
            self.scroll_into_view(rect);
            return;
        };
        if let Some(page) = self.page.as_mut() {
            let mut set = std::mem::take(&mut page.subframes);
            let changed = set.reveal(path, node, rect);
            page.subframes = set;
            if changed {
                self.offsets_changed();
            }
        }
        self.scroll_into_view(f);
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
            Some(p) => set.focus_in(&p.path, p.node, false),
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
