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
//! The scrollable overflow area (CSS Overflow 3 §2.2) is the padding box united with the border
//! boxes of the descendants (text lines through their fragments and inline boxes) that are not
//! empty, and, for a scroll container, with the margin boxes of its in-flow children and floats
//! extended at the end edges by its padding. Content that overflows to the start (negative
//! offsets) is not scrollable. A nested box
//! that clips on both axes contributes its border box only. A box with a transform counts where
//! that shows it, and out-of-flow boxes count where layout put them. Everything is iterative and linear in the size of the tree.

use lode_css::{ComputedStyle, Overflow, ScrollbarGutter, ScrollbarWidth};
use lode_dom::{NodeId, NodeMap, NodeSet};

use crate::coords::{shift_children, shift_own_content};
use crate::edits::{BoxPath, Edits, Slot, inside};
use crate::marks;
use crate::text_system::{finite, non_negative};
use crate::transform::{BoxTransform, placed_transform};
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
            scroll_range(self.area.x - self.port.x + self.area.width, self.port.width)
        } else {
            0.0
        }
    }

    /// The largest vertical scroll offset.
    pub fn max_y(&self) -> f32 {
        if self.scrolls_y {
            scroll_range(
                self.area.y - self.port.y + self.area.height,
                self.port.height,
            )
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

/// How far content of the length `content` scrolls in a view of the length `port`. Script reads
/// both as whole numbers (`scrollHeight`, `clientHeight`), and pages take the end for reached
/// when the offset and the view add up to the content, so the range is the difference of those.
pub fn scroll_range(content: f32, port: f32) -> f32 {
    let whole = |v: f32| (finite(v) + 0.5).floor();
    if finite(content - port) < MIN_OVERFLOW {
        0.0
    } else {
        (whole(content) - whole(port)).max(0.0)
    }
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

/// Where what [`content_extent`] visits is: in the boxes with a transform around it.
#[derive(Default)]
struct Reach {
    /// The far edges so far, without a transform around them.
    far: Option<Point>,
    /// Every transform met. Number `n` is `spaces[n - 1]`; 0 is the space without one.
    spaces: Vec<Space>,
}

struct Space {
    /// The transform into the space around, number `outer`.
    transform: BoxTransform,
    outer: usize,
    /// The far edges of the clips around the box in that space.
    limit: Point,
}

const NO_LIMIT: Point = Point {
    x: f32::INFINITY,
    y: f32::INFINITY,
};

impl Reach {
    /// Adds `r`, given in the space `at` with the clips `limit` in it.
    fn add(&mut self, mut r: Rect, mut limit: Point, mut at: usize) {
        loop {
            r.width = r.width.min(limit.x - r.x);
            r.height = r.height.min(limit.y - r.y);
            if !(r.width > 0. && r.height > 0.) {
                return;
            }
            let Some(space) = at.checked_sub(1).map(|i| &self.spaces[i]) else {
                break;
            };
            let Some(shown) = space.transform.bounds_rect(r) else {
                return;
            };
            (r, limit, at) = (shown, space.limit, space.outer);
        }
        let (x, y) = (r.x + r.width, r.y + r.height);
        if x.is_finite() && y.is_finite() {
            let far = self.far.get_or_insert(Point { x, y });
            (far.x, far.y) = (far.x.max(x), far.y.max(y));
        }
    }

    /// The space of a box with `transform` in the space `outer` and the clips `limit` in it.
    fn enter(&mut self, transform: BoxTransform, limit: Point, outer: usize) -> usize {
        let mut new = Space {
            transform,
            outer,
            limit,
        };
        // Two in one, so that many of them inside each other cost no more than one.
        if limit == NO_LIMIT
            && let Some(around) = outer.checked_sub(1).map(|i| &self.spaces[i])
            && let (BoxTransform::Affine(a), BoxTransform::Affine(b)) =
                (around.transform, transform)
        {
            new = Space {
                transform: BoxTransform::Affine(a.compose(b)),
                ..*around
            };
        }
        self.spaces.push(new);
        self.spaces.len()
    }
}

/// The far edges of what a box scrolls to besides its own flow (see [`flow_extent`]): the border
/// boxes, lines and inline boxes in it that are not empty, where their transforms show them (CSS
/// Overflow 3 §2.2). `own` is the document position of the origin of its content box. A box that
/// clips counts itself but, on the axes it clips, not what is in it. A fixed box whose containing
/// block is the viewport does not scroll, so nothing scrolls to it or to what is in it. Visits
/// each box once.
pub(crate) fn content_extent(root: &LayoutBox, own: Point) -> Option<Point> {
    let mut reach = Reach::default();
    let holds = crate::sticky::holds_fixed(root);
    let mut stack = vec![(root, own, holds, NO_LIMIT, 0)];
    while let Some((b, own, held, limit, space)) = stack.pop() {
        for line in &b.lines {
            reach.add(line_area(line, own), limit, space);
            for ib in line.inline_boxes.iter().filter(|ib| !ib.silent) {
                let r = Rect {
                    x: own.x + ib.rect.x,
                    y: own.y + ib.rect.y,
                    ..ib.rect
                };
                reach.add(r, limit, space);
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
            let (d, s) = (placed(child, own), &child.style);
            let border = d.border_box();
            let (mut limit, mut space) = (limit, space);
            if s.has_transform() {
                let mut around = b.dimensions;
                (around.content.x, around.content.y) = (own.x, own.y);
                let around = (&*b.style, around.border_box());
                let Some(t) = placed_transform(s, border, around) else {
                    continue;
                };
                space = reach.enter(t, limit, space);
                limit = NO_LIMIT;
            }
            reach.add(border, limit, space);
            let paint = s.has_paint_containment();
            let clip_x = s.overflow_x.clips() || paint;
            let clip_y = s.overflow_y.clips() || paint;
            if clip_x && clip_y {
                continue;
            }
            let p = d.padding_box();
            if clip_x {
                limit.x = limit.x.min(p.x + p.width);
            }
            if clip_y {
                limit.y = limit.y.min(p.y + p.height);
            }
            let held = held || crate::sticky::holds_fixed(child);
            stack.push((child, content_origin(child, own), held, limit, space));
        }
    }
    reach.far
}

/// What is on `line`, its atomic boxes with their margins, as tall as the line; `own` is the
/// origin of the content box that holds it. Empty when nothing on it has a width.
fn line_area(line: &crate::LineBox, own: Point) -> Rect {
    let r = line.rect;
    if line.vertical {
        let (mut top, mut bottom) = (f32::INFINITY, f32::NEG_INFINITY);
        for f in &line.fragments {
            top = top.min(f.origin.y);
            bottom = bottom.max(f.origin.y + f.width);
        }
        for a in &line.atomics {
            let m = a.layout.dimensions.margin_box();
            top = top.min(m.y);
            bottom = bottom.max(m.y + m.height);
        }
        return Rect {
            x: own.x + r.x,
            y: own.y + top.min(bottom),
            width: r.width,
            height: non_negative(bottom - top),
        };
    }
    let (mut left, mut right) = (f32::INFINITY, f32::NEG_INFINITY);
    for f in &line.fragments {
        left = left.min(f.origin.x);
        right = right.max(f.origin.x + f.width);
    }
    for a in &line.atomics {
        let m = a.layout.dimensions.margin_box();
        left = left.min(m.x);
        right = right.max(m.x + m.width);
    }
    for ib in &line.inline_boxes {
        left = left.min(ib.rect.x);
        right = right.max(ib.rect.x + ib.rect.width);
    }
    Rect {
        x: own.x + left.min(right),
        y: own.y + r.y,
        width: non_negative(right - left),
        height: r.height,
    }
}

/// The far edges `(right, bottom)` of the margin boxes of the in-flow children and floats of `b`
/// where they are without `position: relative`, and of its lines: what the end padding of a
/// scroll container comes after (CSS Overflow 3 §2.2). `own` is the origin of its content box.
/// The margins at the end of a block container collapse as in a box as tall as its content.
fn flow_extent(b: &LayoutBox, own: Point) -> Option<(f32, f32)> {
    let c = b.dimensions.content;
    let cb = crate::block::ContainingBlock {
        x: 0.,
        width: c.width,
        height: Some(c.height),
        rtl: false,
        justify_items: lode_css::AlignItems::Stretch,
        trim_start: false,
        trim_end: false,
    };
    let mut far: Option<(f32, f32)> = None;
    let mut add = |right: f32, bottom: f32| {
        if right.is_finite() && bottom.is_finite() {
            let (r, b) = far.unwrap_or((right, bottom));
            far = Some((r.max(right), b.max(bottom)));
        }
    };
    for line in &b.lines {
        let r = line_area(line, own);
        let end = own.y + line.rect.y + line.rect.height;
        if line.vertical {
            add(own.x + line.rect.x + line.rect.width, r.y + r.height);
        } else if r.width > 0. {
            add(r.x + r.width, end);
        } else {
            add(own.x, end);
        }
    }
    let block = crate::block::holds_blocks(&b.style);
    for child in &b.children {
        let s = &child.style;
        if crate::box_gen::is_out_of_flow(s) {
            continue;
        }
        let (dx, dy) = if s.position == lode_css::Position::Relative {
            crate::block::relative_offset(s, cb)
        } else {
            (0., 0.)
        };
        let (d, m) = (placed(child, own), child.dimensions.margin);
        let border = d.border_box();
        let (right, bottom) = (border.x + border.width - dx, border.y + border.height - dy);
        if !block || s.float != lode_css::Float::None {
            add(right + m.right, bottom + m.bottom);
            continue;
        }
        let margin = crate::block::resolve_margin(&s.margin.right, c.width).unwrap_or(0.);
        add(right + margin, bottom + m.bottom.min(0.));
    }
    if block && b.lines.is_empty() {
        let (margins, after) = crate::block::end_margins(b);
        let bottom = after.map_or(0., |c| {
            let r = c.dimensions.border_box();
            let up = (c.style.position == lode_css::Position::Relative)
                .then(|| crate::block::relative_offset(&c.style, cb).1);
            r.y + r.height - up.unwrap_or(0.)
        });
        add(own.x, own.y + bottom + margins.resolve());
    }
    far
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
    let mut stack: Vec<(&LayoutBox, Point)> = (marks::root(tree, marks::SCROLLS)
        .map(|b| (b, Point::default())))
    .into_iter()
    .collect();
    while let Some((b, frame)) = stack.pop() {
        out.extend(container_of(b, frame));
        let own = content_origin(b, frame);
        stack.extend(marks::atomics(b, marks::SCROLLS).map(|c| (c, own)));
        stack.extend(marks::children(b, marks::SCROLLS).rev().map(|c| (c, own)));
    }
    out
}

/// The [`scroll_containers`] that another transform of the boxes at `paths` can give another area.
pub fn scroll_containers_around(tree: &LayoutTree, paths: &[&BoxPath]) -> Vec<ScrollContainer> {
    let mut out: Vec<ScrollContainer> = Vec::new();
    for path in paths {
        let mut way: Vec<_> = path.framed(tree).collect();
        // It has the place of its own area, and holds the fixed boxes in it as before.
        way.pop();
        while let Some((b, frame)) = way.pop() {
            if b.node.is_some_and(|n| out.iter().all(|c| c.node != n)) {
                out.extend(container_of(b, frame));
            }
            if keeps_overflow(b) {
                break;
            }
        }
    }
    out
}

/// Whether nothing around `b` scrolls to what is in it.
fn keeps_overflow(b: &LayoutBox) -> bool {
    let s = &b.style;
    s.has_paint_containment() || (s.overflow_x.clips() && s.overflow_y.clips())
}

/// Whether the box at `path` is one that [`content_extent`] of the root box comes to.
pub(crate) fn reaches_document(tree: &LayoutTree, path: &BoxPath) -> bool {
    let way: Vec<_> = path.boxes(tree).collect();
    // The root and the box itself have no part in it.
    !way.iter().skip(1).rev().skip(1).any(|b| keeps_overflow(b))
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
    let own = content_origin(b, frame);
    if let Some(far) = content_extent(b, own) {
        x1 = x1.max(far.x + offset.0);
        y1 = y1.max(far.y + offset.1);
    }
    if (scrolls(b.style.overflow_x) || scrolls(b.style.overflow_y))
        && let Some((right, bottom)) = flow_extent(b, own)
    {
        // The gutter is not end padding: only the padding right of the content extends it.
        x1 = x1.max(right + offset.0 + non_negative(finite(d.padding.right - gr)));
        y1 = y1.max(bottom + offset.1 + non_negative(d.padding.bottom - gb));
    }

    Rect {
        x: finite(x0),
        y: finite(y0),
        width: finite(x1 - x0),
        height: finite(y1 - y0),
    }
}

/// The physical direction bits (the [`lode_css::ScrollState`] edge bits) of a relative scroll
/// that moved a scroll container's offset from `before` to `after`: `EDGE_TOP` when the offset
/// decreased (scrolled upwards), `EDGE_BOTTOM` when it increased (downwards), `EDGE_LEFT` /
/// `EDGE_RIGHT` likewise on the horizontal axis. `0` when nothing moved. Non-finite components
/// count as 0.
pub fn scrolled_direction(before: (f32, f32), after: (f32, f32)) -> u8 {
    let (bx, by) = (finite(before.0), finite(before.1));
    let (ax, ay) = (finite(after.0), finite(after.1));
    let mut bits = 0u8;
    if ay < by {
        bits |= lode_css::ScrollState::EDGE_TOP;
    } else if ay > by {
        bits |= lode_css::ScrollState::EDGE_BOTTOM;
    }
    if ax < bx {
        bits |= lode_css::ScrollState::EDGE_LEFT;
    } else if ax > bx {
        bits |= lode_css::ScrollState::EDGE_RIGHT;
    }
    bits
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
    fn relative_scroll_direction_follows_the_offset_change() {
        use lode_css::ScrollState;
        let edge = |b, a| scrolled_direction(b, a);
        assert_eq!(edge((0.0, 0.0), (0.0, 0.0)), 0);
        assert_eq!(edge((0.0, 0.0), (0.0, 10.0)), ScrollState::EDGE_BOTTOM);
        assert_eq!(edge((0.0, 10.0), (0.0, 0.0)), ScrollState::EDGE_TOP);
        assert_eq!(edge((0.0, 0.0), (10.0, 0.0)), ScrollState::EDGE_RIGHT);
        assert_eq!(edge((10.0, 0.0), (0.0, 0.0)), ScrollState::EDGE_LEFT);
        assert_eq!(
            edge((10.0, 10.0), (0.0, 0.0)),
            ScrollState::EDGE_TOP | ScrollState::EDGE_LEFT
        );
        // Non-finite inputs count as 0.
        assert_eq!(
            edge((f32::NAN, 5.0), (1.0, f32::INFINITY)),
            ScrollState::EDGE_TOP | ScrollState::EDGE_RIGHT
        );
        assert_eq!(edge((0.0, 0.0), (f32::NAN, 0.0)), 0);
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
        assert_eq!(c.max_y(), 1.0);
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
