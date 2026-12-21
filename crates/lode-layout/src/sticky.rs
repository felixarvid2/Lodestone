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
use lode_dom::NodeId;

use crate::block::resolve_inset;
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
    any_box(tree, is_sticky)
}

/// Whether scrolling the viewport can move boxes or change which subtrees paint.
pub fn has_viewport_effects(tree: &LayoutTree) -> bool {
    any_box(tree, |b| is_sticky(b) || is_auto(b))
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

fn any_box(tree: &LayoutTree, matches: impl Fn(&LayoutBox) -> bool) -> bool {
    let mut stack: Vec<&LayoutBox> = tree.root.iter().collect();
    while let Some(b) = stack.pop() {
        if matches(b) {
            return true;
        }
        stack.extend(b.children.iter());
        stack.extend(
            b.lines
                .iter()
                .flat_map(|l| l.atomics.iter().map(|a| &a.layout)),
        );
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
    project(tree, scroll, false, None)
}

/// Project after scroll container offsets. Keep the original layout for geometry,
/// document sizing, fragment lookup and search. Only paint and hit tests see
/// the copy with skipped contents removed.
pub fn viewport_for_paint(tree: &LayoutTree, scroll: Point) -> LayoutTree {
    project(tree, scroll, true, None)
}

/// How a sticky box whose scrollport is the viewport moves down with the viewport's vertical
/// scroll: the vertical part of [`apply_sticky`]'s offset as a function of the scroll offset,
/// for a painter that places the box when it rasterizes (see [`viewport_for_compositor`]). All
/// values are CSS px relative to the box's place in flow.
#[derive(Clone, Copy, Debug, PartialEq)]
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
}

impl StickyShift {
    /// How far down the box is for the viewport scrolled to `scroll_y` (CSS px; non-finite
    /// counts as 0). Always finite, and within `lo..=hi` when `lo <= hi`.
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
) -> Option<(LayoutTree, HashMap<NodeId, StickyShift>)> {
    if !compositor_sticky(tree, placed_outside) {
        return None;
    }
    let mut shifts = HashMap::new();
    let out = project(tree, scroll, false, Some(&mut shifts));
    Some((out, shifts))
}

/// Whether [`viewport_for_compositor`] can paint `tree`: every sticky box that moves with the
/// viewport's vertical scroll is an element box (one
/// box per element), not the root, and outside other such boxes and outside transformed,
/// filtered and fixed boxes (which would move it in a space of their own). Nor may one hold a
/// box the embedder places by the tree apart from the box's paint, which `placed_outside` names
/// (the box of a scrollbar it paints after the page, a wheel region, an `<iframe>`).
pub fn compositor_sticky(tree: &LayoutTree, placed_outside: &dyn Fn(NodeId) -> bool) -> bool {
    let mut seen = std::collections::HashSet::new();
    // (box, scrollport is the viewport, inside a box that stops deferral, inside a deferred
    // box, is the root)
    let mut stack: Vec<(&LayoutBox, bool, bool, bool, bool)> = tree
        .root
        .iter()
        .map(|r| (r, true, false, false, true))
        .collect();
    while let Some((b, on_viewport, blocked, inside, root)) = stack.pop() {
        let defers = is_sticky(b) && on_viewport && has_vertical_inset(b);
        if defers && (blocked || root || !b.node.is_some_and(|n| seen.insert(n))) {
            return false;
        }
        let inside = inside || defers;
        if inside && b.node.is_some_and(placed_outside) {
            return false;
        }
        let on_viewport = on_viewport && !is_scroll_container(b);
        let blocked = blocked || defers || blocks_deferral(b);
        stack.extend(
            b.children
                .iter()
                .map(|c| (c, on_viewport, blocked, inside, false)),
        );
        stack.extend(
            b.lines
                .iter()
                .flat_map(|l| l.atomics.iter())
                .map(|a| (&a.layout, on_viewport, blocked, inside, false)),
        );
    }
    true
}

fn has_vertical_inset(b: &LayoutBox) -> bool {
    b.style.inset.top != LengthPercentageAuto::Auto
        || b.style.inset.bottom != LengthPercentageAuto::Auto
}

/// A box whose descendants are not placed in the page's own space (a transform or filter
/// group, or a fixed group, paints them in one of its own).
fn blocks_deferral(b: &LayoutBox) -> bool {
    !b.style.transform.is_empty()
        || !b.style.filter.is_empty()
        || !b.style.backdrop_filter.is_empty()
        || b.style.perspective.is_some()
        || b.style.will_change_containing_block()
        || b.style.position == Position::Fixed
}

fn project(
    tree: &LayoutTree,
    scroll: Point,
    paint: bool,
    mut defer: Option<&mut HashMap<NodeId, StickyShift>>,
) -> LayoutTree {
    let mut out = tree.clone();
    let viewport = Rect {
        x: finite(scroll.x),
        y: finite(scroll.y),
        width: tree.viewport.width,
        height: tree.viewport.height,
    };
    // (box, containing block content box, scrollport, document position of the parent's
    // content-box origin, after the moves above it, and whether the scrollport is the
    // viewport); all in document px.
    let mut stack: Vec<(&mut LayoutBox, Rect, Rect, Point, bool)> = Vec::new();
    if let Some(root) = out.root.as_mut() {
        stack.push((root, viewport, viewport, Point::default(), true));
    }
    while let Some((b, cb, port, frame, on_viewport)) = stack.pop() {
        if is_sticky(b) {
            let d = placed(b, frame);
            let insets = insets_of(b, port);
            let (border, margin) = (d.border_box(), sticky_margin_box(b, d));
            let (dx, mut dy) = sticky_offset(port, insets, border, margin, cb);
            if let Some(shifts) = defer.as_deref_mut()
                && on_viewport
                && has_vertical_inset(b)
                && let Some(node) = b.node
            {
                // The vertical offset is left to the painter (the scrollport moves with the
                // scroll; its height and the containing block do not).
                shifts.insert(
                    node,
                    StickyShift {
                        top: insets.top.map(|t| finite(t) - border.y),
                        bottom: insets
                            .bottom
                            .map(|e| finite(port.height) - finite(e) - (border.y + border.height)),
                        lo: (cb.y - margin.y).min(0.0),
                        hi: ((cb.y + cb.height) - (margin.y + margin.height)).max(0.0),
                    },
                );
                dy = 0.0;
            }
            if dx != 0.0 || dy != 0.0 {
                // Only the box's own offset changes: its content moves with it.
                b.dimensions.content.x = finite(b.dimensions.content.x + dx);
                b.dimensions.content.y = finite(b.dimensions.content.y + dy);
            }
        }
        if paint && skips_auto_contents(b, frame, viewport) {
            b.children.clear();
            b.lines = Default::default();
            b.replaced = None;
            b.marker = None;
            continue;
        }
        let content = placed(b, frame).content;
        let own = content_origin(b, frame);
        let scroller = is_scroll_container(b);
        let port = if scroller {
            placed(b, frame).padding_box()
        } else {
            port
        };
        let on_viewport = on_viewport && !scroller;
        let LayoutBox {
            children, lines, ..
        } = b;
        for c in children.iter_mut() {
            stack.push((c, content, port, own, on_viewport));
        }
        for a in lines.atomics_mut() {
            stack.push((&mut a.layout, content, port, own, on_viewport));
        }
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
        };
        assert!(bad.at(f32::NAN).is_finite());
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
