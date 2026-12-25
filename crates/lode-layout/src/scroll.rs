//! Scroll containers (CSS Overflow 3 §2, §3): the scrollable overflow area of a box and the
//! content translation for a scroll offset.
//!
//! A box is a scroll container when `overflow-x` or `overflow-y` is `hidden`, `scroll` or `auto`
//! (`clip` and `visible` are not). Layout is done for scroll offset zero; [`scroll_containers`]
//! reports, per container, the scrollport (the padding box reduced by the reserved scrollbar
//! gutter) and the scrollable overflow area, and [`apply_scroll`] returns a copy of the tree with
//! the content of each scrolled container moved by its offset, so painting (inside the
//! container's existing clip) and hit testing work on ordinary geometry, like
//! [`crate::apply_sticky`]. Scrollbars are overlays; `scrollbar-gutter: stable` reserves a
//! gutter of the bar's width at inline end in horizontal writing (`both-edges`: both edges) of a scroll
//! container, and on the root element's viewport, whether or not the content overflows. The
//! gutter is reserved inside the padding box: the box keeps its border box, its content width
//! shrinks by the gutter, and the scrollport excludes it. A `scrollbar-width: none` box reserves
//! none. Vertical writing retains the physical right edge or both sides.
//!
//! The scrollable overflow area is the padding box united with the border boxes of the
//! descendants (text lines through their fragments and inline boxes), extended at the end edges
//! by the container's end padding when the content reaches past the padding box (as browsers
//! do). Content that overflows to the start (negative offsets) is not scrollable. A nested box
//! that clips on both axes contributes its border box only; boxes are not followed through
//! transforms (the untransformed box counts), and out-of-flow boxes count where layout put
//! them. Everything is iterative and linear in the size of the tree.

use lode_css::{ComputedStyle, Overflow, ScrollbarGutter, ScrollbarWidth};
use lode_dom::{NodeId, NodeMap, NodeSet};

use crate::coords::{shift_children, shift_own_content};
use crate::edits::{Edits, Slot, inside};
use crate::text_system::{finite, non_negative};
use crate::{LayoutBox, LayoutTree, Point, Rect, content_origin, placed};

/// Width of a reserved scrollbar gutter with `scrollbar-width: auto`, in CSS px (the width
/// of an overlay scrollbar track in the embedding engine).
pub const SCROLLBAR_GUTTER: f32 = 8.0;
/// Width of a reserved scrollbar gutter with `scrollbar-width: thin`, in CSS px.
pub const THIN_SCROLLBAR_GUTTER: f32 = 4.0;

/// The scrollbar gutter reserved on the physical left and right edges of a box styled by
/// `style`: `(left, right)` in CSS px. `stable` reserves the gutter whether or not the box
/// overflows (`both-edges`: on both sides); `auto` reserves none, and `scrollbar-width: none`
/// reserves none. The caller only applies it to a scroll container (or, on the root element,
/// the viewport).
pub fn scrollbar_gutter(style: &ComputedStyle) -> (f32, f32) {
    let [l, r, _, _] = scrollbar_gutters(style);
    (l, r)
}

/// Reserved left, right, top and bottom scrollbar space in physical CSS pixels.
/// A stable gutter belongs to the inline axis, including in the initial containing block.
pub fn scrollbar_gutters(style: &ComputedStyle) -> [f32; 4] {
    let (a, b) = inline_gutters(style);
    if style.writing_mode.is_vertical() {
        [0., 0., a, b]
    } else {
        [a, b, 0., 0.]
    }
}

fn inline_gutters(style: &ComputedStyle) -> (f32, f32) {
    let ScrollbarGutter::Stable { both_edges } = style.scrollbar_gutter else {
        return (0.0, 0.0);
    };
    let thickness = match style.scrollbar_width {
        ScrollbarWidth::Auto => SCROLLBAR_GUTTER,
        ScrollbarWidth::Thin => THIN_SCROLLBAR_GUTTER,
        ScrollbarWidth::None => return (0.0, 0.0),
    };
    if both_edges {
        (thickness, thickness)
    } else if style.direction == lode_css::Direction::Rtl {
        (thickness, 0.0)
    } else {
        (0.0, thickness)
    }
}

/// [`scrollbar_gutter`] for a box that reserves one only when it is a scroll container:
/// `(left, right)` in CSS px, `(0, 0)` for `overflow` of `visible` or `clip` on both axes.
pub fn container_gutter(style: &ComputedStyle) -> (f32, f32) {
    let [l, r, _, _] = container_gutters(style);
    (l, r)
}

/// Like [`scrollbar_gutters`], restricted to scroll containers.
pub fn container_gutters(style: &ComputedStyle) -> [f32; 4] {
    if !scrolls(style.overflow_x) && !scrolls(style.overflow_y) {
        return [0.; 4];
    }
    scrollbar_gutters(style)
}

/// A box that scrolls (or could be scrolled by script): its geometry for scroll offset zero.
#[derive(Copy, Clone, Debug, PartialEq)]
pub struct ScrollContainer {
    /// The generating element.
    pub node: NodeId,
    /// The scrollport, in document px (the padding box reduced by the reserved scrollbar
    /// gutter: the visible window onto the content).
    pub port: Rect,
    /// The scrollable overflow area, in document px; it contains `port`.
    pub area: Rect,
    /// `overflow-x` is `hidden`, `scroll` or `auto`: the box can be scrolled horizontally.
    pub scrolls_x: bool,
    /// `overflow-y` is `hidden`, `scroll` or `auto`.
    pub scrolls_y: bool,
    /// `overflow-x` is `scroll` or `auto`: user input (wheel, keys) may scroll horizontally.
    /// A `hidden` axis is scrollable by script only.
    pub user_x: bool,
    /// `overflow-y` is `scroll` or `auto`.
    pub user_y: bool,
    /// `overflow-x` is `scroll`: its scrollbar is always shown (`auto` only when it overflows).
    pub always_x: bool,
    /// `overflow-y` is `scroll`.
    pub always_y: bool,
}

impl ScrollContainer {
    /// The largest horizontal scroll offset (0 when the axis does not scroll or has no overflow).
    /// Overflow under [`MIN_OVERFLOW`] is rounding, not overflow.
    pub fn max_x(&self) -> f32 {
        if self.scrolls_x {
            overflow(self.area.x + self.area.width - (self.port.x + self.port.width))
        } else {
            0.0
        }
    }

    /// The largest vertical scroll offset.
    pub fn max_y(&self) -> f32 {
        if self.scrolls_y {
            overflow(self.area.y + self.area.height - (self.port.y + self.port.height))
        } else {
            0.0
        }
    }

    /// `(x, y)` clamped to `0..=max` on each axis; non-finite values count as 0.
    pub fn clamp(&self, (x, y): (f32, f32)) -> (f32, f32) {
        (
            finite(x).clamp(0.0, self.max_x()),
            finite(y).clamp(0.0, self.max_y()),
        )
    }
}

/// The smallest overflow a scroll container scrolls by, in CSS px: 1/64 px, the layout unit of
/// engines that lay out in fixed point. Less is the error of adding up `f32` lengths far down a
/// page (a code block 4000 px down comes out 0.0001 px taller than its port), and a box that
/// counted it would take a wheel step to scroll by it and show a bar for it.
pub const MIN_OVERFLOW: f32 = 1.0 / 64.0;

fn overflow(by: f32) -> f32 {
    let by = finite(by);
    if by < MIN_OVERFLOW { 0.0 } else { by }
}

fn scrolls(o: Overflow) -> bool {
    matches!(o, Overflow::Hidden | Overflow::Scroll | Overflow::Auto)
}

fn user_scrolls(o: Overflow) -> bool {
    matches!(o, Overflow::Scroll | Overflow::Auto)
}

/// Whether the user can scroll the viewport on each axis, `(x, y)`: not where the `overflow` that
/// belongs to it, the root element's or else the HTML `<body>`'s (CSS Overflow 3 §3.3), is
/// `hidden` or `clip`, as a page has it under an open dialog. Scripts, fragments and focus scroll it
/// all the same.
pub fn viewport_user_scrolls(
    doc: &lode_dom::Document,
    styles: &lode_css::StyledDocument,
) -> (bool, bool) {
    let Some(root) = doc.document_element() else {
        return (true, true);
    };
    let of = |n| styles.get(n).map(|s| (s.overflow_x, s.overflow_y));
    let set = |o: &(Overflow, Overflow)| o.0.clips() || o.1.clips();
    let (x, y) = of(root)
        .filter(set)
        .or_else(|| {
            let body = doc.is_element(root, "html").then(|| doc.body()).flatten()?;
            of(body)
        })
        .unwrap_or_default();
    let user = |o| !matches!(o, Overflow::Hidden | Overflow::Clip);
    (user(x), user(y))
}

/// Whether `b` is a scroll container: [`scrollable_area`] measures what is in it.
pub fn is_container(b: &LayoutBox) -> bool {
    b.node.is_some() && (scrolls(b.style.overflow_x) || scrolls(b.style.overflow_y))
}

/// Far edges in document coordinates. The viewport includes visible in-flow
/// overflow below the root, while a container also scrolls its positioned content.
pub(crate) struct Extent {
    pub right: f32,
    bottom: f32,
    pub flow_bottom: f32,
}

/// Visit each descendant once. A clipped or out-of-flow subtree still contributes
/// to the existing horizontal and container measurements, but cannot extend
/// document height. The clipping box's own border still counts. A fixed box whose containing
/// block is the viewport does not scroll, so nothing scrolls to it or to what is in it.
pub(crate) fn content_extent(root: &LayoutBox, own: Point) -> Option<Extent> {
    let mut acc: Option<Extent> = None;
    let mut add = |r: Rect, flow: bool| {
        if !(r.x.is_finite() && r.y.is_finite() && r.width.is_finite() && r.height.is_finite()) {
            return;
        }
        let (right, bottom) = (r.x + r.width, r.y + r.height);
        let edges = acc.get_or_insert(Extent {
            right,
            bottom,
            flow_bottom: 0.,
        });
        edges.right = edges.right.max(right);
        edges.bottom = edges.bottom.max(bottom);
        if flow {
            edges.flow_bottom = edges.flow_bottom.max(bottom);
        }
    };
    let mut stack = vec![(root, own, true, crate::sticky::holds_fixed(root))];
    while let Some((b, own, flow, held)) = stack.pop() {
        for line in &b.lines {
            for f in &line.fragments {
                add(
                    if line.vertical {
                        Rect {
                            x: own.x + line.rect.x,
                            y: own.y + f.origin.y,
                            width: line.rect.width,
                            height: f.width,
                        }
                    } else {
                        Rect {
                            x: own.x + f.origin.x,
                            y: own.y + line.rect.y,
                            width: f.width,
                            height: line.rect.height,
                        }
                    },
                    flow,
                );
            }
            for ib in line.inline_boxes.iter().filter(|ib| !ib.silent) {
                add(
                    Rect {
                        x: own.x + ib.rect.x,
                        y: own.y + ib.rect.y,
                        ..ib.rect
                    },
                    flow,
                );
            }
        }
        let atomics = b
            .lines
            .iter()
            .flat_map(|line| line.atomics.iter().map(|a| &a.layout));
        for child in b.children.iter().chain(atomics) {
            if !held && child.style.position == lode_css::Position::Fixed {
                continue;
            }
            let in_flow = flow && !crate::box_gen::is_out_of_flow(&child.style);
            add(placed(child, own).border_box(), in_flow);
            let paint = child.style.has_paint_containment();
            let clip_x = child.style.overflow_x.clips() || paint;
            let clip_y = child.style.overflow_y.clips() || paint;
            if !(clip_x && clip_y) {
                let held = held || crate::sticky::holds_fixed(child);
                stack.push((child, content_origin(child, own), in_flow && !clip_y, held));
            }
        }
    }
    acc
}

/// The container `b` is, if it is one; `frame` is the document position of the content-box
/// origin of its parent.
fn container_of(b: &LayoutBox, frame: Point) -> Option<ScrollContainer> {
    container_of_shifted(b, frame, (0.0, 0.0))
}

/// Where a scroll container is in a (possibly scrolled or sticky-shifted) tree, for painting
/// its scrollbars: see [`scroll_frames`].
#[derive(Copy, Clone, Debug, PartialEq)]
pub struct ScrollFrame {
    /// The padding box in the tree's coordinates (document px).
    pub port: Rect,
    /// The intersection of the clips of the ancestors (per axis, their padding boxes), `None`
    /// when no ancestor clips.
    pub clip: Option<Rect>,
    /// The box or an ancestor has a `transform`: its coordinates are not document ones, so no
    /// scrollbar is painted for it.
    pub transformed: bool,
}

fn intersect(a: Option<Rect>, b: Rect) -> Rect {
    let Some(a) = a else { return b };
    let (x0, y0) = (a.x.max(b.x), a.y.max(b.y));
    let (x1, y1) = (
        (a.x + a.width).min(b.x + b.width),
        (a.y + a.height).min(b.y + b.height),
    );
    Rect {
        x: x0,
        y: y0,
        width: (x1 - x0).max(0.0),
        height: (y1 - y0).max(0.0),
    }
}

/// The [`ScrollFrame`] of every scroll container of `tree`, which may be a scrolled
/// ([`apply_scroll`]) or sticky-shifted copy of the layout: ports follow the content that moved
/// them. Ancestor clips are the padding boxes of the ancestors that clip (`overflow` other than
/// `visible`) on the respective axis; `overflow-clip-margin`, `border-radius` and `clip-path` of
/// the ancestors are not taken into account.
pub fn scroll_frames(tree: &LayoutTree) -> NodeMap<ScrollFrame> {
    frames_where(tree, |b, frame| {
        b.node
            .filter(|_| is_container(b))
            .map(|n| (n, placed(b, frame).padding_box()))
    })
}

/// Where the boxes of the elements `nodes` are in `tree`, as for [`scroll_frames`] but with the
/// border box as the `port` (for an element with several boxes, the last in tree order).
pub fn box_frames(tree: &LayoutTree, nodes: &NodeSet) -> NodeMap<ScrollFrame> {
    frames_where(tree, |b, frame| {
        b.node
            .filter(|n| nodes.contains(n))
            .map(|n| (n, placed(b, frame).border_box()))
    })
}

/// A [`ScrollFrame`] for each box `pick` names (an element and a rectangle, given the box and
/// the document position of its parent's content-box origin).
fn frames_where(
    tree: &LayoutTree,
    pick: impl Fn(&LayoutBox, Point) -> Option<(NodeId, Rect)>,
) -> NodeMap<ScrollFrame> {
    const BIG: f32 = 1.0e9;
    let mut out = NodeMap::default();
    // (box, clip, transformed, document position of its parent's content-box origin)
    let mut stack: Vec<(&LayoutBox, Option<Rect>, bool, Point)> = tree
        .root
        .iter()
        .map(|b| (b, None, false, Point::default()))
        .collect();
    while let Some((b, clip, transformed, frame)) = stack.pop() {
        let transformed = transformed || b.style.has_transform() || b.style.perspective.is_some();
        if let Some((node, port)) = pick(b, frame) {
            out.insert(
                node,
                ScrollFrame {
                    port,
                    clip,
                    transformed,
                },
            );
        }
        let paint = b.style.has_paint_containment();
        let (cx, cy) = (
            b.style.overflow_x.clips() || paint,
            b.style.overflow_y.clips() || paint,
        );
        let inner = if cx || cy {
            let p = placed(b, frame).padding_box();
            let r = Rect {
                x: if cx { p.x } else { -BIG },
                y: if cy { p.y } else { -BIG },
                width: if cx { p.width } else { 2.0 * BIG },
                height: if cy { p.height } else { 2.0 * BIG },
            };
            Some(intersect(clip, r))
        } else {
            clip
        };
        let own = content_origin(b, frame);
        stack.extend(b.children.iter().map(|c| (c, inner, transformed, own)));
        for l in &b.lines {
            stack.extend(
                l.atomics
                    .iter()
                    .map(|a| (&a.layout, inner, transformed, own)),
            );
        }
    }
    out
}

/// Every scroll container of `tree` that has a generating element, in tree order (outer before
/// inner). Anonymous boxes cannot be scroll containers. The geometry is that of `tree`, which
/// must be the unscrolled layout.
pub fn scroll_containers(tree: &LayoutTree) -> Vec<ScrollContainer> {
    let mut out = Vec::new();
    let mut stack: Vec<(&LayoutBox, Point)> =
        tree.root.iter().map(|b| (b, Point::default())).collect();
    while let Some((b, frame)) = stack.pop() {
        out.extend(container_of(b, frame));
        let own = content_origin(b, frame);
        stack.extend(
            b.lines
                .iter()
                .flat_map(|l| l.atomics.iter().map(|a| (&a.layout, own))),
        );
        stack.extend(b.children.iter().rev().map(|c| (c, own)));
    }
    out
}

/// The scrollable overflow area of `b` if it is a scroll container, in the coordinates of the
/// (scrolled) tree `b` is in: `frame` is the document position of its parent's content-box
/// origin as for [`placed`], and `offset` the scroll offset the tree was scrolled by
/// ([`LayoutTree::scroll_offsets`]; `(0, 0)` for an unscrolled tree). The area moves with the
/// content, so for a scrolled container it starts above and left of the padding box. `None` for a
/// box that is not a scroll container.
pub fn scrollable_area(b: &LayoutBox, frame: Point, offset: (f32, f32)) -> Option<Rect> {
    // The extent is measured on the shifted content: add the offset back, then move the whole
    // area by it again.
    let (dx, dy) = (finite(offset.0), finite(offset.1));
    let mut c = container_of_shifted(b, frame, (dx, dy))?;
    c.area.x -= dx;
    c.area.y -= dy;
    Some(c.area)
}

/// Like `container_of` for a box whose content was moved by `-offset`: the area is the one of the
/// unscrolled box.
fn container_of_shifted(
    b: &LayoutBox,
    frame: Point,
    offset: (f32, f32),
) -> Option<ScrollContainer> {
    let node = b.node?;
    if !is_container(b) {
        return None;
    }
    let p = placed(b, frame).padding_box();
    let [gl, gr, gt, gb] = container_gutters(&b.style);
    let port = Rect {
        x: finite(p.x + gl),
        y: finite(p.y + gt),
        width: non_negative(finite(p.width - gl - gr)),
        height: non_negative(finite(p.height - gt - gb)),
    };
    Some(ScrollContainer {
        node,
        port,
        area: shifted_area(b, frame, offset),
        scrolls_x: scrolls(b.style.overflow_x),
        scrolls_y: scrolls(b.style.overflow_y),
        user_x: user_scrolls(b.style.overflow_x),
        user_y: user_scrolls(b.style.overflow_y),
        always_x: b.style.overflow_x == Overflow::Scroll,
        always_y: b.style.overflow_y == Overflow::Scroll,
    })
}

/// The overflow extent of a box in an unscrolled layout. CSSOM exposes the
/// size even for visible overflow, which cannot be scrolled.
pub fn overflow_area(b: &LayoutBox, frame: Point) -> Rect {
    shifted_area(b, frame, (0., 0.))
}

fn shifted_area(b: &LayoutBox, frame: Point, offset: (f32, f32)) -> Rect {
    let d = placed(b, frame);
    let p = d.padding_box();
    let [gl, gr, gt, gb] = container_gutters(&b.style);
    let (x0, y0) = (finite(p.x + gl), finite(p.y + gt));
    let (mut x1, mut y1) = (
        non_negative(finite(p.width - gl - gr)) + x0,
        y0 + non_negative(finite(p.height - gt - gb)),
    );
    if let Some(edges) = content_extent(b, content_origin(b, frame)) {
        // The gutter is not end padding: only the padding right of the content extends it.
        let pr = non_negative(finite(d.padding.right - gr));
        x1 = x1.max(edges.right + offset.0 + pr);
        y1 = y1.max(edges.bottom + offset.1 + non_negative(d.padding.bottom - gb));
    }

    Rect {
        x: finite(x0),
        y: finite(y0),
        width: finite(x1 - x0),
        height: finite(y1 - y0),
    }
}

/// A copy of `tree` with the content of every container in `offsets` moved up and left by its
/// offset (CSS px, used as given after clamping to `0..=max` of the container; unknown nodes
/// are ignored). The container's own box, border, background and clip stay where they are.
/// The document height and width are unchanged.
pub fn apply_scroll(tree: &LayoutTree, offsets: &NodeMap<(f32, f32)>) -> LayoutTree {
    let mut out = tree.clone();
    let Some(root) = tree.root.as_ref().filter(|_| !offsets.is_empty()) else {
        return out;
    };
    let mut edits = Edits::new();
    // (box, its number, document position of its parent's content-box origin, after the shifts
    // above it)
    let mut stack = vec![(root, edits.enter(0, Slot::Root), Point::default())];
    while let Some((b, at, frame)) = stack.pop() {
        let mut own = content_origin(b, frame);
        if let Some(node) = b.node
            && let Some(&off) = offsets.get(&node)
            && let Some(c) = container_of(b, frame)
        {
            let (dx, dy) = c.clamp(off);
            if dx != 0.0 || dy != 0.0 {
                out.scroll_offsets.insert(node, (dx, dy));
                edits.to(at, (dx, dy));
                (own.x, own.y) = (finite(own.x - dx), finite(own.y - dy));
            }
        }
        for (slot, c) in inside(b) {
            stack.push((c, edits.enter(at, slot), own));
        }
    }
    if let Some(root) = &mut out.root {
        edits.apply(root, |b, (dx, dy)| {
            // The content moves by changing the offsets of the direct content: the descendants
            // follow. The box itself and its list marker stay.
            shift_own_content(b, -dx, -dy, false);
            shift_children(b, -dx, -dy);
        });
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn container(port: Rect, area: Rect, x: bool, y: bool) -> ScrollContainer {
        ScrollContainer {
            node: lode_dom::Document::new().root(),
            port,
            area,
            scrolls_x: x,
            scrolls_y: y,
            user_x: x,
            user_y: y,
            always_x: false,
            always_y: false,
        }
    }

    fn r(x: f32, y: f32, w: f32, h: f32) -> Rect {
        Rect {
            x,
            y,
            width: w,
            height: h,
        }
    }

    #[test]
    fn overflow_under_a_64th_of_a_pixel_is_none() {
        let c = container(
            r(0.0, 4000.0, 100.0, 81.6),
            r(0.0, 4000.0, 100.000_01, 81.600_12),
            true,
            true,
        );
        assert_eq!((c.max_x(), c.max_y()), (0.0, 0.0));
        let c = container(
            r(0.0, 0.0, 100.0, 100.0),
            r(0.0, 0.0, 100.0, 100.5),
            true,
            true,
        );
        assert_eq!(c.max_y(), 0.5);
    }

    #[test]
    fn maximum_is_the_overflow_beyond_the_padding_box() {
        let c = container(
            r(10.0, 20.0, 100.0, 100.0),
            r(10.0, 20.0, 150.0, 300.0),
            true,
            true,
        );
        assert_eq!((c.max_x(), c.max_y()), (50.0, 200.0));
        assert_eq!(c.clamp((70.0, -3.0)), (50.0, 0.0));
        assert_eq!(c.clamp((f32::NAN, f32::INFINITY)), (0.0, 0.0));
        // An axis that does not scroll never moves.
        let c = container(
            r(0.0, 0.0, 10.0, 10.0),
            r(0.0, 0.0, 50.0, 50.0),
            false,
            true,
        );
        assert_eq!((c.max_x(), c.max_y()), (0.0, 40.0));
    }

    #[test]
    fn content_that_fits_or_starts_before_the_box_has_no_range() {
        let c = container(
            r(0.0, 0.0, 100.0, 100.0),
            r(0.0, 0.0, 100.0, 100.0),
            true,
            true,
        );
        assert_eq!((c.max_x(), c.max_y()), (0.0, 0.0));
        let c = container(
            r(0.0, 0.0, 100.0, 100.0),
            r(-50.0, -50.0, 100.0, 100.0),
            true,
            true,
        );
        assert_eq!((c.max_x(), c.max_y()), (0.0, 0.0));
    }
}
