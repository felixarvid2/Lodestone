//! `position: sticky` (CSS Positioned Layout 3 §3.4).
//!
//! Layout places a sticky box in flow like a `relative` box without an offset. The offset
//! depends on the scroll position, so it is applied afterwards, to a copy of the tree, by
//! [`apply_sticky`]: the painter and the hit test then work on ordinary geometry and cannot
//! disagree. Boxes are visited outermost first, so a sticky box inside another sticky box (or
//! inside a box one moved) starts from its final containing block.
//!
//! The scrollport of a box is the padding box of its nearest element ancestor with `overflow` of
//! `hidden`, `scroll` or `auto` (such a box never scrolls here, so its scroll offset is zero),
//! else the viewport at the given scroll offset. Anonymous boxes that layout makes clip (the
//! column boxes of a multicol container) are not scrollports. Only block-level boxes move (like `relative`,
//! an `inline-block` or an inline element does not). The containing block is the content box
//! of the parent box.

use std::collections::HashMap;

use lode_css::{LengthPercentageAuto, Position};
use lode_dom::{NodeId, NodeMap};

use crate::block::resolve_inset;
use crate::edits::{Edits, Slot, inside, inside_with};
use crate::marks;
use crate::scroll::apply_scroll;
use crate::text_system::finite;
use crate::{BoxKind, Dimensions, LayoutBox, LayoutTree, Point, Rect, content_origin, placed};

/// The resolved `top`/`right`/`bottom`/`left` of a sticky box; `None` is `auto` (no constraint).
#[derive(Copy, Clone, Debug, PartialEq, Default)]
pub(crate) struct Insets {
    pub top: Option<f32>,
    pub right: Option<f32>,
    pub bottom: Option<f32>,
    pub left: Option<f32>,
}

/// One axis of the sticky offset. The `(start, end)` pairs are the box's border box, the
/// scrollport, the margin box and the containing block's content box. The box is pushed inside
/// the scrollport inset by `inset_start`/`inset_end`, the start inset winning when both cannot
/// hold (top, and left in `ltr`), and then limited so that its margin box stays inside the
/// containing block. The limit never moves the box against the direction a constraint pushes: a
/// box that overflows its containing block stays where it is. Non-finite inputs count as 0.
fn axis_offset(
    (start, end): (f32, f32),
    (port_start, port_end): (f32, f32),
    (inset_start, inset_end): (Option<f32>, Option<f32>),
    (m_start, m_end): (f32, f32),
    (cb_start, cb_end): (f32, f32),
) -> f32 {
    let mut off = 0.0f32;
    if let Some(e) = inset_end {
        let limit = finite(port_end) - finite(e);
        if end > limit {
            off = limit - end;
        }
    }
    if let Some(s) = inset_start {
        let limit = finite(port_start) + finite(s);
        if start + off < limit {
            off = limit - start;
        }
    }
    let lo = (cb_start - m_start).min(0.0);
    let hi = (cb_end - m_end).max(0.0);
    finite(off.clamp(lo, hi))
}

/// The `(dx, dy)` a sticky box with border box `border`, margin box `margin` and containing
/// block content box `cb` moves by for the scrollport `port` (all in document px).
pub(crate) fn sticky_offset(
    port: Rect,
    insets: Insets,
    border: Rect,
    margin: Rect,
    cb: Rect,
) -> (f32, f32) {
    let dx = axis_offset(
        (border.x, border.x + border.width),
        (port.x, port.x + port.width),
        (insets.left, insets.right),
        (margin.x, margin.x + margin.width),
        (cb.x, cb.x + cb.width),
    );
    let dy = axis_offset(
        (border.y, border.y + border.height),
        (port.y, port.y + port.height),
        (insets.top, insets.bottom),
        (margin.y, margin.y + margin.height),
        (cb.y, cb.y + cb.height),
    );
    (dx, dy)
}

fn insets_of(b: &LayoutBox, port: Rect) -> Insets {
    let i = &b.style.inset;
    let r = |v: &LengthPercentageAuto, base: f32| resolve_inset(v, Some(base));
    Insets {
        top: r(&i.top.clone(), port.height),
        right: r(&i.right.clone(), port.width),
        bottom: r(&i.bottom.clone(), port.height),
        left: r(&i.left.clone(), port.width),
    }
}

/// The margin box of `b` (`d` at its frame) for the containing-block limit: an `auto` margin
/// takes no space, since it only distributes free space (WPT `position-sticky-margins-002`).
fn sticky_margin_box(b: &LayoutBox, d: Dimensions) -> Rect {
    let border = d.border_box();
    let used = &d.margin;
    let m = &b.style.margin;
    let auto = |v: LengthPercentageAuto| v == LengthPercentageAuto::Auto;
    let left = if auto(m.left.clone()) { 0.0 } else { used.left };
    let right = if auto(m.right.clone()) {
        0.0
    } else {
        used.right
    };
    let top = if auto(m.top.clone()) { 0.0 } else { used.top };
    let bottom = if auto(m.bottom.clone()) {
        0.0
    } else {
        used.bottom
    };
    Rect {
        x: finite(border.x - left),
        y: finite(border.y - top),
        width: finite(border.width + left + right),
        height: finite(border.height + top + bottom),
    }
}

fn is_sticky(b: &LayoutBox) -> bool {
    b.style.position == Position::Sticky && b.kind != BoxKind::InlineBlock
}

/// Whether the tree has a `position: sticky` box that [`apply_sticky`] can move.
pub fn has_sticky(tree: &LayoutTree) -> bool {
    any_box(tree, marks::STICKY, is_sticky)
}

/// The elements of the tree's `position: sticky` boxes that [`apply_sticky`] can move.
pub fn sticky_nodes(tree: &LayoutTree) -> Vec<NodeId> {
    let mut out = Vec::new();
    let mut stack: Vec<&LayoutBox> = marks::root(tree, marks::STICKY).into_iter().collect();
    while let Some(b) = stack.pop() {
        if is_sticky(b) {
            out.extend(b.node);
        }
        stack.extend(marks::children(b, marks::STICKY));
        stack.extend(marks::atomics(b, marks::STICKY));
    }
    out
}

/// Whether the tree has a sticky box with a `left` or `right` inset (placed for a horizontal
/// scroll offset).
pub fn sideways_sticky(tree: &LayoutTree) -> bool {
    any_box(tree, marks::STICKY, |b| {
        is_sticky(b)
            && (b.style.inset.left != LengthPercentageAuto::Auto
                || b.style.inset.right != LengthPercentageAuto::Auto)
    })
}

/// Whether scrolling the viewport can move boxes or change which subtrees paint.
pub fn has_viewport_effects(tree: &LayoutTree) -> bool {
    any_box(tree, marks::STICKY | marks::AUTO, |b| {
        is_sticky(b) || is_auto(b)
    })
}

fn is_auto(b: &LayoutBox) -> bool {
    b.node.is_some() && b.style.content_visibility == lode_css::ContentVisibility::Auto
}

/// The same prepaint window for the paint tree and checkVisibility. Use one
/// viewport of overscan on every edge to avoid toggling at the scroll boundary.
pub fn skips_auto_contents(b: &LayoutBox, frame: Point, viewport: Rect) -> bool {
    if !is_auto(b) || b.style.position == Position::Fixed {
        return false;
    }
    let r = placed(b, frame).border_box();
    r.y + r.height < viewport.y - viewport.height
        || r.y > viewport.y + 2.0 * viewport.height
        || r.x + r.width < viewport.x - viewport.width
        || r.x > viewport.x + 2.0 * viewport.width
}

/// Whether a box of `tree` matches; `matches` is only asked where a box has one of `marks`.
fn any_box(tree: &LayoutTree, marks: u8, matches: impl Fn(&LayoutBox) -> bool) -> bool {
    let mut stack: Vec<&LayoutBox> = marks::root(tree, marks).into_iter().collect();
    while let Some(b) = stack.pop() {
        if matches(b) {
            return true;
        }
        stack.extend(marks::children(b, marks));
        stack.extend(marks::atomics(b, marks));
    }
    false
}

/// Whether `b` is the scrollport of its descendants: an element box with `overflow` of `hidden`,
/// `scroll` or `auto` (the rule of the `scroll` module). Anonymous boxes never are: layout gives
/// some of them `overflow: hidden` only to clip, like the column boxes of a multicol container
/// (CSS Multicol 1 §2: anonymous fragmentation containers, with no `overflow` of their own, so
/// not scroll containers), and treating one as the scrollport would push a sticky box at the top
/// of its column down by its `top` inset even unscrolled.
fn is_scroll_container(b: &LayoutBox) -> bool {
    b.node.is_some() && (b.style.overflow_x.is_scrollable() || b.style.overflow_y.is_scrollable())
}

/// A copy of `tree` with every sticky box moved for the viewport scrolled to `scroll` (CSS px;
/// non-finite components count as 0). The document height is unchanged.
pub fn apply_sticky(tree: &LayoutTree, scroll: Point) -> LayoutTree {
    project(tree, scroll, false, None, &|_| false, None)
}

/// The physical edges each sticky box is shifted toward for the scroll offset `scroll` and the
/// scroll container offsets `offsets` (the `tree` is the unscrolled layout): `top` when shifted
/// down, `right` when shifted left, `bottom` when shifted up and `left` when shifted right (the
/// [`lode_css::ScrollState`] edge bits). Non-finite inputs count as 0. Iterative.
pub fn stuck_states(
    tree: &LayoutTree,
    scroll: Point,
    offsets: &NodeMap<(f32, f32)>,
) -> HashMap<NodeId, u8> {
    let scrolled = (!offsets.is_empty()).then(|| apply_scroll(tree, offsets));
    let t = scrolled.as_ref().unwrap_or(tree);
    let mut out = HashMap::new();
    project_with_stuck(t, scroll, &mut out);
    out
}

fn project_with_stuck(tree: &LayoutTree, scroll: Point, out: &mut HashMap<NodeId, u8>) {
    let _ = project(tree, scroll, false, None, &|_| false, Some(out));
}

/// Project after scroll container offsets. Keep the original layout for geometry,
/// document sizing, fragment lookup and search. Only paint and hit tests see
/// the copy with skipped contents removed.
pub fn viewport_for_paint(tree: &LayoutTree, scroll: Point) -> LayoutTree {
    project(tree, scroll, true, None, &|_| false, None)
}

/// The most sticky boxes that move with the viewport a box may be inside of (itself included)
/// for [`viewport_for_compositor`]; deeper nesting is placed for one offset.
pub const MAX_STICKY_DEPTH: usize = 4;

/// How one sticky box moves relative to the sticky boxes around it (see [`StickyShift`]): CSS
/// px relative to its place in flow, for the viewport scrolled by `s` less what those boxes
/// moved.
#[derive(Clone, Copy, Debug, PartialEq, Default)]
pub struct StickyStep {
    /// The `top` inset less the border box's top: the box is at least `scroll + top` down.
    pub top: Option<f32>,
    /// The viewport height less the `bottom` inset and the border box's bottom: the box is at
    /// most `scroll + bottom` (and 0) down.
    pub bottom: Option<f32>,
    /// The least offset the containing block allows (0 or less).
    pub lo: f32,
    /// The greatest offset the containing block allows (0 or more).
    pub hi: f32,
}

impl StickyStep {
    /// The step with every length multiplied by `k` (CSS px to device px, say).
    pub fn scaled(&self, k: f32) -> StickyStep {
        StickyStep {
            top: self.top.map(|v| v * k),
            bottom: self.bottom.map(|v| v * k),
            lo: self.lo * k,
            hi: self.hi * k,
        }
    }

    /// How far down the box is for the viewport scrolled to `scroll_y` (CSS px; non-finite
    /// counts as 0), relative to the boxes around it. Always finite, and within `lo..=hi`
    /// when `lo <= hi`.
    pub fn at(&self, scroll_y: f32) -> f32 {
        let s = finite(scroll_y);
        let mut off = 0.0f32;
        if let Some(a) = self.bottom {
            off = off.min(s + finite(a));
        }
        if let Some(b) = self.top {
            off = off.max(s + finite(b));
        }
        finite(off.max(finite(self.lo)).min(finite(self.hi)))
    }
}

/// How a sticky box whose scrollport is the viewport moves down with the viewport's vertical
/// scroll: the vertical part of [`apply_sticky`]'s offset as a function of the scroll offset,
/// for a painter that places the box when it rasterizes (see [`viewport_for_compositor`]). All
/// values are CSS px relative to the box's place in flow.
///
/// A box inside other such boxes moves with them: its containing block and its place move by
/// their offset `o`, so its own offset is its step at `scroll - o` ([`StickyShift::at`] adds
/// them up). `outer` holds their steps, outermost first.
#[derive(Clone, Copy, Debug, PartialEq, Default)]
pub struct StickyShift {
    /// The `top` inset less the border box's top: the box is at least `scroll + top` down.
    pub top: Option<f32>,
    /// The viewport height less the `bottom` inset and the border box's bottom: the box is at
    /// most `scroll + bottom` (and 0) down.
    pub bottom: Option<f32>,
    /// The least offset the containing block allows (0 or less).
    pub lo: f32,
    /// The greatest offset the containing block allows (0 or more).
    pub hi: f32,
    /// The steps of the sticky boxes around this one that move with the viewport, outermost
    /// first; the rest are `None`.
    pub outer: [Option<StickyStep>; MAX_STICKY_DEPTH - 1],
}

impl StickyShift {
    /// The box's own step.
    pub fn step(&self) -> StickyStep {
        StickyStep {
            top: self.top,
            bottom: self.bottom,
            lo: self.lo,
            hi: self.hi,
        }
    }

    /// The box's own move, relative to the sticky boxes around it: what a painter that has
    /// moved those already applies.
    pub fn own(&self) -> StickyShift {
        StickyShift {
            outer: Default::default(),
            ..*self
        }
    }

    /// The shift with every length multiplied by `k` (CSS px to device px, say).
    pub fn scaled(&self, k: f32) -> StickyShift {
        let own = self.step().scaled(k);
        StickyShift {
            top: own.top,
            bottom: own.bottom,
            lo: own.lo,
            hi: own.hi,
            outer: self.outer.map(|o| o.map(|step| step.scaled(k))),
        }
    }

    /// The steps of the boxes around this one, outermost first, then its own.
    pub fn steps(&self) -> impl Iterator<Item = StickyStep> + '_ {
        self.outer.iter().flatten().copied().chain([self.step()])
    }

    /// The shift of a box inside this one with its own move `inner`, or `None` when that
    /// nests deeper than [`MAX_STICKY_DEPTH`].
    pub fn nest(&self, inner: StickyShift) -> Option<StickyShift> {
        let mut outer: [Option<StickyStep>; MAX_STICKY_DEPTH - 1] = Default::default();
        for (slot, step) in outer.iter_mut().zip(self.steps()) {
            *slot = Some(step);
        }
        (self.steps().count() < MAX_STICKY_DEPTH).then_some(StickyShift {
            outer,
            ..inner.own()
        })
    }

    /// How far down the box is for the viewport scrolled to `scroll_y` (CSS px; non-finite
    /// counts as 0), with the boxes around it. Always finite.
    pub fn at(&self, scroll_y: f32) -> f32 {
        let s = finite(scroll_y);
        let mut o = 0.0f32;
        for step in self.steps() {
            o = finite(o + step.at(s - o));
        }
        o
    }
}

/// A copy of `tree` for a painter that moves sticky boxes when it rasterizes, and the vertical
/// [`StickyShift`] of each such box by its node. Every sticky box whose scrollport is the
/// viewport and that has a `top` or `bottom` inset keeps its place in flow vertically (its
/// horizontal offset is applied for `scroll`); other sticky boxes are moved as
/// [`apply_sticky`] moves them, for `scroll`, which they do not depend on. The contents of
/// `content-visibility: auto` boxes are kept wherever the box is ([`viewport_for_paint`] leaves
/// out those far from the viewport): skipping them only saves paint, since they are laid out
/// all the same, so the list then holds at every offset. `None` when the tree cannot be painted
/// that way (see [`compositor_sticky`]).
pub fn viewport_for_compositor(
    tree: &LayoutTree,
    scroll: Point,
    placed_outside: &dyn Fn(NodeId) -> bool,
) -> Option<(LayoutTree, NodeMap<StickyShift>)> {
    if !compositor_sticky(tree, placed_outside) {
        return None;
    }
    viewport_for_compositor_in(tree, scroll, placed_outside, &|_| false)
}

/// [`viewport_for_compositor`] for a tree whose scroll containers that `layered` names are
/// unscrolled (their content is painted in scroll groups the rasterizer moves): a sticky box
/// with a `top` or `bottom` inset whose scrollport is one of them keeps its place in flow
/// vertically too, and its [`StickyShift`] is taken at that container's vertical offset (the
/// rasterizer's base inside its scroll group). The caller makes sure such boxes can be moved
/// that way ([`scroller_stickies`]).
pub fn viewport_for_compositor_in(
    tree: &LayoutTree,
    scroll: Point,
    placed_outside: &dyn Fn(NodeId) -> bool,
    layered: &dyn Fn(NodeId) -> bool,
) -> Option<(LayoutTree, NodeMap<StickyShift>)> {
    if !compositor_sticky(tree, placed_outside) {
        return None;
    }
    let mut shifts = NodeMap::default();
    let out = project(tree, scroll, false, Some(&mut shifts), layered, None);
    Some((out, shifts))
}

/// A sticky box inside a scroll container ([`scroller_stickies`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ScrollerSticky {
    /// The sticky box's element.
    pub node: NodeId,
    /// The innermost scroll container around it, its scrollport.
    pub scroller: NodeId,
    /// Whether [`viewport_for_compositor_in`] can leave it to the rasterizer when `scroller` is
    /// layered: an element box (one per element) with a `top` or `bottom` inset or none at
    /// all, inside at most [`MAX_STICKY_DEPTH`] such boxes of that container (itself included)
    /// and no transformed, filtered or fixed box below the container.
    pub movable: bool,
    /// Whether it has a `left` or `right` inset: placed for the container's horizontal offset.
    pub sideways: bool,
}

/// The sticky boxes of the tree that are inside a scroll container.
pub fn scroller_stickies(tree: &LayoutTree) -> Vec<ScrollerSticky> {
    let mut out = Vec::new();
    let mut seen = std::collections::HashSet::new();
    // (box, innermost scroller, blocked below it, sticky boxes of it around)
    let mut stack: Vec<(&LayoutBox, Option<NodeId>, bool, usize)> =
        (marks::root(tree, marks::STICKY).map(|r| (r, None, false, 0)))
            .into_iter()
            .collect();
    while let Some((b, scroller, blocked, depth)) = stack.pop() {
        let mut depth = depth;
        if is_sticky(b)
            && let Some(sc) = scroller
        {
            let i = &b.style.inset;
            let sideways =
                i.left != LengthPercentageAuto::Auto || i.right != LengthPercentageAuto::Auto;
            depth += usize::from(has_vertical_inset(b));
            let movable =
                !blocked && depth <= MAX_STICKY_DEPTH && b.node.is_some_and(|n| seen.insert(n));
            if let Some(node) = b.node {
                out.push(ScrollerSticky {
                    node,
                    scroller: sc,
                    movable,
                    sideways,
                });
            }
        }
        let (scroller, blocked, depth) = if is_scroll_container(b) {
            (b.node, false, 0)
        } else {
            let fixed = b.style.position == Position::Fixed;
            (scroller, blocked || fixed || blocks_deferral(b), depth)
        };
        let inside = marks::children(b, marks::STICKY).chain(marks::atomics(b, marks::STICKY));
        stack.extend(inside.map(|c| (c, scroller, blocked, depth)));
    }
    out
}

/// Whether [`viewport_for_compositor`] can paint `tree`: every sticky box that moves with the
/// viewport's vertical scroll is an element box (one box per element), not the root, inside at
/// most [`MAX_STICKY_DEPTH`] such boxes (itself included) and outside transformed and filtered
/// boxes (which would move it in a space of their own). One in a box fixed to the viewport stays
/// where it is with that box. Nor may one hold a box the
/// embedder places by the tree apart from the box's paint, which `placed_outside` names (the box
/// of a scrollbar it paints after the page, a wheel region, an `<iframe>`).
pub fn compositor_sticky(tree: &LayoutTree, placed_outside: &dyn Fn(NodeId) -> bool) -> bool {
    /// Whether the scrollport is the viewport, a box around stops deferral, and one holds the
    /// fixed boxes in it.
    type Around = (bool, bool, bool);
    let mut seen = std::collections::HashSet::new();
    // (box, what is around it, deferred boxes it is inside of, is the root)
    let mut stack: Vec<(&LayoutBox, Around, usize, bool)> = tree
        .root
        .iter()
        .map(|r| (r, (true, false, false), 0, true))
        .collect();
    while let Some((b, (on_viewport, blocked, held), depth, root)) = stack.pop() {
        let defers = is_sticky(b) && on_viewport && has_vertical_inset(b);
        if defers
            && (blocked
                || root
                || depth >= MAX_STICKY_DEPTH
                || !b.node.is_some_and(|n| seen.insert(n)))
        {
            return false;
        }
        let depth = depth + usize::from(defers);
        if depth > 0 && b.node.is_some_and(placed_outside) {
            return false;
        }
        let fixed = b.style.position == Position::Fixed && !held;
        let on_viewport = on_viewport && !is_scroll_container(b) && !fixed;
        let flags = (
            on_viewport,
            blocked || blocks_deferral(b),
            held || holds_fixed(b),
        );
        // In a sticky box each box matters.
        let marks = if depth > 0 {
            marks::KNOWN
        } else {
            marks::STICKY
        };
        let inside = marks::children(b, marks).chain(marks::atomics(b, marks));
        stack.extend(inside.map(|c| (c, flags, depth, false)));
    }
    true
}

fn has_vertical_inset(b: &LayoutBox) -> bool {
    b.style.inset.top != LengthPercentageAuto::Auto
        || b.style.inset.bottom != LengthPercentageAuto::Auto
}

/// A box whose descendants are not placed in the page's own space (a transform or filter
/// group paints them in one of its own).
fn blocks_deferral(b: &LayoutBox) -> bool {
    b.style.has_transform()
        || !b.style.filter.is_empty()
        || !b.style.backdrop_filter.is_empty()
        || b.style.perspective.is_some()
}

/// Whether `b` is the containing block of the fixed boxes in it, so that they move with it.
pub fn holds_fixed(b: &LayoutBox) -> bool {
    b.style.has_transform()
        || !b.style.filter.is_empty()
        || !b.style.backdrop_filter.is_empty()
        || b.style.perspective.is_some()
        || b.style.has_layout_containment()
        || b.style.will_change_containing_block()
}

/// The containing block a scroll container gives the sticky boxes it holds: its scrollable
/// overflow less its padding (no less than its content box), where its content is scrolled to
/// in `tree` (`LayoutTree::scroll_offsets`), so that a sticky box directly in it sticks all the
/// way through its scroll, as in browsers.
fn scroller_block(b: &LayoutBox, frame: Point, tree: &LayoutTree) -> Rect {
    let d = placed(b, frame);
    let offset = b
        .node
        .and_then(|n| tree.scroll_offsets.get(&n).copied())
        .unwrap_or_default();
    let Some(area) = crate::scrollable_area(b, frame, offset) else {
        return d.content;
    };
    let p = d.padding;
    let (x, y) = (finite(area.x + p.left), finite(area.y + p.top));
    Rect {
        x,
        y,
        width: finite(area.width - p.left - p.right).max(d.content.width),
        height: finite(area.height - p.top - p.bottom).max(d.content.height),
    }
}

/// Whether how far sticky boxes in `b` can move depends on what its content overflows it by, which
/// the transforms in it are a part of.
pub fn sticks_in_overflow(b: &LayoutBox) -> bool {
    is_scroll_container(b) && inside(b).any(|(_, c)| is_sticky(c))
}

/// What [`project`] does to a box.
enum Edit {
    Move(f32, f32),
    /// Leaves out what is in it (`content-visibility: auto`).
    Skip,
}

fn project(
    tree: &LayoutTree,
    scroll: Point,
    paint: bool,
    mut defer: Option<&mut NodeMap<StickyShift>>,
    layered: &dyn Fn(NodeId) -> bool,
    mut stuck: Option<&mut HashMap<NodeId, u8>>,
) -> LayoutTree {
    let mut out = tree.clone();
    let viewport = Rect {
        x: finite(scroll.x),
        y: finite(scroll.y),
        width: tree.viewport.width,
        height: tree.viewport.height,
    };
    let still = Rect {
        x: 0.0,
        y: 0.0,
        ..viewport
    };
    // (box, containing block content box, scrollport, document position of the parent's
    // content-box origin, after the moves above it, whether the scrollport is the viewport or
    // a layered container's and whether a box holds the fixed ones in it, and the shift of the
    // innermost deferred sticky box around it in that scrollport); all in document px, or in
    // viewport px in a box fixed to the viewport. The number of the box is with it.
    type Entry<'a> = (
        (&'a LayoutBox, u32),
        Rect,
        Rect,
        Point,
        (bool, bool, Option<bool>),
        Option<StickyShift>,
    );
    // The others stay where they are in their parents.
    let marks = marks::STICKY | if paint { marks::AUTO } else { 0 };
    let mut edits = Edits::new();
    let mut stack: Vec<Entry<'_>> = Vec::new();
    if let Some(root) = marks::root(tree, marks) {
        stack.push((
            (root, edits.enter(0, Slot::Root)),
            viewport,
            viewport,
            Point::default(),
            (true, false, Some(false)),
            None,
        ));
    }
    while let Some(((b, at), cb, port, mut frame, flags, mut around)) = stack.pop() {
        let (on_viewport, in_layer, held) = flags;
        // A box fixed to the viewport is laid out where it is in it, and no scroll moves what
        // is in it.
        let (held, port) = match held {
            Some(false) if b.style.position == Position::Fixed => (None, still),
            _ => (held, port),
        };
        let on_viewport = on_viewport && held.is_some();
        let seen = if held.is_none() { still } else { viewport };
        if is_sticky(b) {
            let d = placed(b, frame);
            let insets = insets_of(b, port);
            let (border, margin) = (d.border_box(), sticky_margin_box(b, d));
            let (dx, mut dy) = sticky_offset(port, insets, border, margin, cb);
            if let Some(map) = stuck.as_deref_mut()
                && let Some(node) = b.node
            {
                let mut bits = 0u8;
                if dy > 0.0 {
                    bits |= lode_css::ScrollState::EDGE_TOP;
                } else if dy < 0.0 {
                    bits |= lode_css::ScrollState::EDGE_BOTTOM;
                }
                if dx > 0.0 {
                    bits |= lode_css::ScrollState::EDGE_LEFT;
                } else if dx < 0.0 {
                    bits |= lode_css::ScrollState::EDGE_RIGHT;
                }
                if bits != 0 {
                    *map.entry(node).or_insert(0) |= bits;
                }
            }
            if let Some(shifts) = defer.as_deref_mut()
                && (on_viewport || in_layer)
                && has_vertical_inset(b)
                && let Some(node) = b.node
            {
                // The vertical offset is left to the painter (the scrollport moves with the
                // scroll; its height and the containing block do not). Inside another such box
                // it is relative to that box's place in flow, where this box is here too. The
                // viewport's scrollport is at the scroll offset; a layered container's is its
                // unscrolled padding box moved by its offset.
                let base = if on_viewport { 0.0 } else { finite(port.y) };
                let own = StickyShift {
                    top: insets.top.map(|t| base + finite(t) - border.y),
                    bottom: insets.bottom.map(|e| {
                        base + finite(port.height) - finite(e) - (border.y + border.height)
                    }),
                    lo: (cb.y - margin.y).min(0.0),
                    hi: ((cb.y + cb.height) - (margin.y + margin.height)).max(0.0),
                    outer: Default::default(),
                };
                // `compositor_sticky` bounds the depth.
                let shift = around.and_then(|a| a.nest(own)).unwrap_or(own);
                shifts.insert(node, shift);
                around = Some(shift);
                dy = 0.0;
            }
            if dx != 0.0 || dy != 0.0 {
                // The box moves, and what is in it with it: from here on it is placed as if
                // its parent had moved.
                edits.to(at, Edit::Move(dx, dy));
                (frame.x, frame.y) = (finite(frame.x + dx), finite(frame.y + dy));
            }
        }
        if paint && skips_auto_contents(b, frame, seen) {
            edits.to(at, Edit::Skip);
            continue;
        }
        let scroller = is_scroll_container(b);
        // Only a sticky box asks for its containing block, and all in the scroller is measured
        // for this one.
        let content = if sticks_in_overflow(b) {
            scroller_block(b, frame, tree)
        } else {
            placed(b, frame).content
        };
        let own = content_origin(b, frame);
        let port = if scroller {
            placed(b, frame).padding_box()
        } else {
            port
        };
        let on_viewport = on_viewport && !scroller;
        // A layered container's sticky boxes are placed for its offset, from its scroll group.
        let (in_layer, around) = match scroller {
            true => (b.node.is_some_and(layered), None),
            false => (in_layer, around),
        };
        let flags = (on_viewport, in_layer, held.map(|h| h || holds_fixed(b)));
        for (slot, c) in inside_with(b, marks) {
            let c = (c, edits.enter(at, slot));
            stack.push((c, content, port, own, flags, around));
        }
    }
    if let Some(root) = &mut out.root {
        edits.apply(root, |b, edit| match edit {
            // Only the box's own offset changes: its content moves with it.
            Edit::Move(dx, dy) => {
                b.dimensions.content.x = finite(b.dimensions.content.x + dx);
                b.dimensions.content.y = finite(b.dimensions.content.y + dy);
            }
            Edit::Skip => {
                b.children = Default::default();
                b.lines = Default::default();
                b.replaced = None;
                b.marker = None;
            }
        });
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn r(x: f32, y: f32, w: f32, h: f32) -> Rect {
        Rect {
            x,
            y,
            width: w,
            height: h,
        }
    }

    /// A 100x20 box at `y` in a 0..500 containing block, scrollport at `scroll` (100 high).
    fn dy(insets: Insets, y: f32, scroll: f32) -> f32 {
        let b = r(0.0, y, 100.0, 20.0);
        let cb = r(0.0, 0.0, 100.0, 500.0);
        sticky_offset(r(0.0, scroll, 100.0, 100.0), insets, b, b, cb).1
    }

    #[test]
    fn top_sticks_after_scrolling_past() {
        let top = Insets {
            top: Some(10.0),
            ..Insets::default()
        };
        assert_eq!(dy(top, 50.0, 0.0), 0.0);
        assert_eq!(dy(top, 50.0, 40.0), 0.0);
        assert_eq!(dy(top, 50.0, 100.0), 60.0);
        // A positive inset at the very top pushes the box down even unscrolled.
        assert_eq!(dy(top, 0.0, 0.0), 10.0);
    }

    #[test]
    fn bottom_sticks_while_below_the_scrollport() {
        let bottom = Insets {
            bottom: Some(5.0),
            ..Insets::default()
        };
        // Box bottom edge 270 vs view bottom 95 at scroll 0.
        assert_eq!(dy(bottom, 250.0, 0.0), 95.0 - 270.0);
        assert_eq!(dy(bottom, 250.0, 200.0), 0.0);
        assert_eq!(dy(bottom, 50.0, 0.0), 0.0);
    }

    #[test]
    fn both_edges_let_the_start_inset_win_when_overconstrained() {
        let both = Insets {
            top: Some(0.0),
            bottom: Some(0.0),
            ..Insets::default()
        };
        assert_eq!(dy(both, 30.0, 0.0), 0.0);
        let tall = r(0.0, 10.0, 100.0, 300.0);
        let cb = r(0.0, 0.0, 100.0, 1000.0);
        let off = sticky_offset(r(0.0, 50.0, 100.0, 100.0), both, tall, tall, cb);
        assert_eq!(off.1, 40.0);
    }

    #[test]
    fn auto_means_no_constraint() {
        assert_eq!(dy(Insets::default(), 50.0, 400.0), 0.0);
    }

    #[test]
    fn the_containing_block_limits_the_offset() {
        let top = Insets {
            top: Some(0.0),
            ..Insets::default()
        };
        let b = r(0.0, 50.0, 100.0, 20.0);
        let cb = r(0.0, 40.0, 100.0, 100.0); // ends at 140
        let off = |scroll| sticky_offset(r(0.0, scroll, 100.0, 100.0), top, b, b, cb).1;
        assert_eq!(off(60.0), 10.0);
        assert_eq!(off(1000.0), 140.0 - 70.0);
        // The margin box counts: a 5 px bottom margin stops it 5 px earlier.
        let m = r(0.0, 50.0, 100.0, 25.0);
        let port = r(0.0, 1000.0, 100.0, 100.0);
        assert_eq!(sticky_offset(port, top, b, m, cb).1, 140.0 - 75.0);
        // A box that overflows its containing block never moves backwards.
        let small = r(0.0, 40.0, 100.0, 10.0);
        assert_eq!(sticky_offset(port, top, b, b, small).1, 0.0);
    }

    #[test]
    fn horizontal_axis_works_like_the_vertical_one() {
        let left = Insets {
            left: Some(8.0),
            ..Insets::default()
        };
        let b = r(20.0, 0.0, 50.0, 10.0);
        let cb = r(0.0, 0.0, 400.0, 10.0);
        let dx = |sx| sticky_offset(r(sx, 0.0, 100.0, 100.0), left, b, b, cb).0;
        assert_eq!(dx(0.0), 0.0);
        assert_eq!(dx(100.0), 88.0);
        let right = Insets {
            right: Some(0.0),
            ..Insets::default()
        };
        let off = sticky_offset(r(0.0, 0.0, 60.0, 100.0), right, b, b, cb).0;
        assert_eq!(off, -10.0);
        // The containing block (starting at 0, box at 20) limits it to -20.
        assert_eq!(
            sticky_offset(r(0.0, 0.0, 10.0, 100.0), right, b, b, cb).0,
            -20.0
        );
    }

    #[test]
    fn a_sticky_shift_is_the_vertical_offset_at_every_scroll() {
        // The shift the painter applies agrees with `sticky_offset` for a viewport scrollport.
        let cb = r(0.0, 40.0, 100.0, 600.0);
        let insets = [
            (Some(10.0), None),
            (None, Some(5.0)),
            (Some(0.0), Some(0.0)),
            (Some(-20.0), Some(30.0)),
        ];
        for (top, bottom) in insets {
            for (y, h) in [(50.0, 20.0), (300.0, 40.0), (40.0, 600.0), (620.0, 30.0)] {
                let b = r(0.0, y, 100.0, h);
                let m = r(0.0, y - 3.0, 100.0, h + 8.0);
                let shift = StickyShift {
                    top: top.map(|t: f32| t - b.y),
                    bottom: bottom.map(|e: f32| 100.0 - e - (b.y + b.height)),
                    lo: (cb.y - m.y).min(0.0),
                    hi: ((cb.y + cb.height) - (m.y + m.height)).max(0.0),
                    outer: Default::default(),
                };
                let i = Insets {
                    top,
                    bottom,
                    ..Insets::default()
                };
                for s in (-50..900).step_by(7).map(|s| s as f32) {
                    let port = r(0.0, s, 100.0, 100.0);
                    let want = sticky_offset(port, i, b, m, cb).1;
                    let got = shift.at(s);
                    assert!(
                        (want - got).abs() < 1e-3,
                        "{top:?} {bottom:?} {y} {s}: {want} {got}"
                    );
                }
            }
        }
        // Bad values stay finite and in range.
        let bad = StickyShift {
            top: Some(f32::NAN),
            bottom: Some(f32::INFINITY),
            lo: 5.0,
            hi: -5.0,
            outer: Default::default(),
        };
        assert!(bad.at(f32::NAN).is_finite());
    }

    #[test]
    fn a_nested_shift_moves_by_the_outer_offset_and_then_its_own_step() {
        // The outer box scrolls up 150 px before it sticks, and stops 400 px down; the inner
        // one is 20 px down in it, sticks 10 px from the top and moves at most 120 px in it.
        let outer = StickyShift {
            top: Some(-150.0),
            hi: 400.0,
            ..Default::default()
        };
        let inner = StickyShift {
            top: Some(10.0 - 20.0),
            hi: 120.0,
            ..Default::default()
        };
        let nested = outer.nest(inner).expect("two levels nest");
        assert_eq!(nested.own(), inner);
        assert_eq!(
            nested.steps().collect::<Vec<_>>(),
            [outer.step(), inner.step()]
        );
        for s in (-40..700).step_by(13).map(|s| s as f32) {
            let o = (s - 150.0).clamp(0.0, 400.0);
            // In the outer box at `o`, the inner box's place is `o + 20` down the page.
            let want = o + ((s + 10.0) - (o + 20.0)).clamp(0.0, 120.0);
            assert!((nested.at(s) - want).abs() < 1e-3, "{s}: {}", nested.at(s));
        }
        // Scaled, every level scales.
        let k = nested.scaled(2.0);
        assert!((k.at(600.0) - 2.0 * nested.at(300.0)).abs() < 1e-3);
        // The deepest box the compositor composes, and no deeper.
        let mut deep = inner;
        for _ in 1..MAX_STICKY_DEPTH {
            deep = deep.nest(inner).expect("within the depth");
        }
        assert_eq!(deep.steps().count(), MAX_STICKY_DEPTH);
        assert!(deep.nest(inner).is_none());
    }

    #[test]
    fn nan_and_huge_values_stay_finite() {
        let b = r(0.0, 50.0, 100.0, 20.0);
        let cb = r(0.0, 0.0, 100.0, 500.0);
        for v in [f32::NAN, f32::INFINITY, f32::NEG_INFINITY, 1e30, -1e30] {
            let i = Insets {
                top: Some(v),
                bottom: Some(v),
                left: Some(v),
                right: Some(v),
            };
            for port in [r(0.0, 0.0, 100.0, 100.0), r(v, v, v, v)] {
                let (dx, dy) = sticky_offset(port, i, b, b, cb);
                assert!(dx.is_finite() && dy.is_finite(), "{v}");
            }
        }
    }
}
