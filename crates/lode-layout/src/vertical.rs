//! Vertical block flow, step 1 (CSS Writing Modes 4 §3 and §7.3): a block container with
//! `writing-mode: vertical-rl | vertical-lr` whose whole subtree is block boxes with block-level
//! children only.
//!
//! The box is an *orthogonal flow root*. Its subtree is laid out by the ordinary block algorithm
//! in logical axes (inline size = physical height, block size = physical width): a transposed
//! copy of the subtree is built (`width` and `height`, the min/max sizes, and the margin, padding
//! and border edges swapped through the writing mode), laid out as an independent formatting
//! context, and the finished boxes are mapped back to physical coordinates. Block-level children
//! stack right to left (`vertical-rl`) or left to right (`vertical-lr`); a child's inline size
//! is its height (`auto` fills the container's height) and its block size is its width (`auto`
//! wraps its contents).
//!
//! The root itself is placed by the parent's (horizontal) rules: the box's own writing mode does
//! not move it. Its physical top and bottom margins collapse with its siblings' as any block's
//! do (an `auto` one is 0); its left and right margins are resolved as CSS 2.1 §10.3.3 does for
//! the parent's width (an `auto` margin centres a box with a specified `width`; with `width:
//! auto` the width is the content's and `auto` margins are 0). Its margins never collapse with
//! its children's and it is never collapsed through. Its inline size when `height` is `auto` is
//! the containing block's height when that is definite, the initial containing block's otherwise
//! (§7.3.1 simplified); percentages of its `height` need a definite containing block height.
//!
//! Not supported (the box is then laid out as a horizontal one, as before): inline content in
//! the subtree (step 2), floats, tables, flex, grid, multicol, list items, replaced boxes,
//! out-of-flow, positioned, transformed or size-contained boxes, intrinsic size keywords,
//! `direction: rtl`, a mixed writing mode in the subtree, a vertical box laid out as a flex or
//! grid item, float or `inline-block`, a vertical `<html>` root, a vertical box beside floats,
//! and more than [`MAX_VERTICAL_BOXES`] boxes in one subtree. The shrink-to-fit width of a
//! horizontal ancestor does not measure a vertical child (its intrinsic widths are the
//! horizontal ones).

use lode_css::{
    ComputedStyle, ContainerType, ContentVisibility, Direction, Display, Edges, Float,
    LengthPercentageAuto, Position, SharedStyle, SizeKeyword, WritingMode,
};

use crate::block::{
    BlockLayout, BlockResult, CollapsedMargin, ContainingBlock, Flow, resolve_margin, resolve_size,
    solve_width,
};
use crate::box_gen::{BoxContent, BoxNode, MAX_DEPTH};
use crate::text_system::{TextSystem, finite, non_negative};
use crate::{BoxKind, EdgeSizes, LayoutBox, Rect};

/// Most boxes in the subtree of one vertical box handled by this module (the subtree is copied
/// once, and laid out once); a larger one is laid out horizontally (docs/SECURITY_MODEL.md).
pub(crate) const MAX_VERTICAL_BOXES: usize = 10_000;

/// Edges in physical order to the logical order of a block-level box (`top` = block-start,
/// `bottom` = block-end, `left` = inline-start, `right` = inline-end) in `mode` (`ltr`).
fn to_logical<T: Clone>(e: &Edges<T>, mode: WritingMode) -> Edges<T> {
    let (start, end) = if mode == WritingMode::VerticalRl {
        (e.right.clone(), e.left.clone())
    } else {
        (e.left.clone(), e.right.clone())
    };
    Edges {
        top: start,
        bottom: end,
        left: e.top.clone(),
        right: e.bottom.clone(),
    }
}

/// The inverse of [`to_logical`] for used sizes.
fn to_physical(e: EdgeSizes, mode: WritingMode) -> EdgeSizes {
    let (left, right) = if mode == WritingMode::VerticalRl {
        (e.bottom, e.top)
    } else {
        (e.top, e.bottom)
    };
    EdgeSizes {
        top: e.left,
        bottom: e.right,
        left,
        right,
    }
}

/// Whether `b` and its whole subtree can be laid out by this module (see the module comment).
fn eligible(b: &BoxNode, mode: WritingMode, count: &mut usize, depth: usize) -> bool {
    *count += 1;
    if *count > MAX_VERTICAL_BOXES || depth > MAX_DEPTH {
        return false;
    }
    let s = &b.style;
    let k = &s.size_keywords;
    let no_keywords = [
        &k.width,
        &k.min_width,
        &k.max_width,
        &k.height,
        &k.min_height,
        &k.max_height,
    ]
    .iter()
    .all(|k| **k == SizeKeyword::None);
    let plain = b.kind == BoxKind::Block
        && s.display == Display::Block
        && s.writing_mode == mode
        && s.direction == Direction::Ltr
        && s.position == Position::Static
        && s.float == Float::None
        && s.column_span == lode_css::ColumnSpan::None
        && s.transform.is_empty()
        && s.filter.is_empty()
        && s.content_visibility == ContentVisibility::Visible
        && s.container_type == ContainerType::Normal
        && crate::block::size_containment(s) == (false, false)
        && !s.is_multicol()
        && s.aspect_ratio.is_none()
        && no_keywords
        && b.extra.is_none()
        && b.first_line.is_none()
        && b.inline_relative.is_none()
        && b.abs.is_empty();
    if !plain {
        return false;
    }
    match &b.content {
        BoxContent::Blocks(children) => {
            children.iter().all(|c| eligible(c, mode, count, depth + 1))
        }
        BoxContent::Inline(items) => items.is_empty(),
    }
}

/// The root's size properties resolved against its containing block (the parent's width, and its
/// height when definite): the root's own properties are placed by the parent's rules.
#[derive(Copy, Clone)]
struct RootBasis {
    width: f32,
    height: Option<f32>,
}

/// A size as a pixel length, `auto` when it does not resolve.
fn px(v: &LengthPercentageAuto, base: Option<f32>) -> LengthPercentageAuto {
    resolve_size(v, base).map_or(LengthPercentageAuto::Auto, LengthPercentageAuto::Px)
}

/// The style of the transposed copy of a box: horizontal, with the physical properties swapped to
/// the logical axes. The root's margins and sizes are resolved to pixels (see [`RootBasis`]); its
/// block-axis margins are 0 here, the caller places the box.
fn transposed_style(
    src: &ComputedStyle,
    mode: WritingMode,
    root: Option<RootBasis>,
) -> SharedStyle {
    let mut s = src.clone();
    s.writing_mode = WritingMode::HorizontalTb;
    s.padding = to_logical(&src.padding, mode);
    s.border_width = to_logical(&src.border_width, mode);
    s.border_style = to_logical(&src.border_style, mode);
    s.border_color = to_logical(&src.border_color, mode);
    match root {
        None => {
            s.margin = to_logical(&src.margin, mode);
            s.width = src.height.clone();
            s.height = src.width.clone();
            s.min_width = src.min_height.clone();
            s.min_height = src.min_width.clone();
            s.max_width = src.max_height.clone();
            s.max_height = src.max_width.clone();
        }
        Some(r) => {
            let m = |v: &LengthPercentageAuto| {
                LengthPercentageAuto::Px(resolve_margin(v, r.width).unwrap_or(0.0))
            };
            s.margin = Edges {
                top: LengthPercentageAuto::Px(0.0),
                bottom: LengthPercentageAuto::Px(0.0),
                left: m(&src.margin.top),
                right: m(&src.margin.bottom),
            };
            s.width = px(&src.height, r.height);
            s.height = px(&src.width, Some(r.width));
            s.min_width = px(&src.min_height, r.height);
            s.min_height = px(&src.min_width, Some(r.width));
            s.max_width = px(&src.max_height, r.height);
            s.max_height = px(&src.max_width, Some(r.width));
        }
    }
    SharedStyle::new(s)
}

/// The transposed copy of the subtree of `b` (checked by [`eligible`], so depth is bounded).
fn transpose(b: &BoxNode, mode: WritingMode, root: Option<RootBasis>) -> BoxNode {
    let content = match &b.content {
        BoxContent::Blocks(children) => {
            BoxContent::Blocks(children.iter().map(|c| transpose(c, mode, None)).collect())
        }
        BoxContent::Inline(_) => BoxContent::Inline(Vec::new()),
    };
    BoxNode {
        kind: b.kind,
        node: b.node,
        order: b.order,
        style: transposed_style(&b.style, mode, root),
        content,
        extra: None,
        abs: Vec::new(),
        inline_relative: None,
        first_line: None,
    }
}

/// Maps the logical layout of a transposed subtree to physical coordinates.
struct Mapper {
    mode: WritingMode,
    /// The logical x of the root's border box (its inline-start margin).
    root_x: f32,
    /// The root's physical width (its logical border-box height).
    width: f32,
    /// The physical position of the root's border box.
    origin_x: f32,
    origin_y: f32,
}

impl Mapper {
    /// Maps `l` and its descendants in place, restoring the styles of `orig`. False when the
    /// layout does not have the shape of the box tree.
    fn map(&self, l: &mut LayoutBox, orig: &BoxNode) -> bool {
        let children: &[BoxNode] = match &orig.content {
            BoxContent::Blocks(c) => c,
            BoxContent::Inline(_) => &[],
        };
        if l.children.len() != children.len() || l.marker.is_some() {
            return false;
        }
        l.style = orig.style.clone();
        let d = &mut l.dimensions;
        let lb = d.border_box();
        let u = lb.x - self.root_x;
        let v = lb.y;
        let x = if self.mode == WritingMode::VerticalRl {
            self.width - v - lb.height
        } else {
            v
        };
        let border_box = Rect {
            x: finite(self.origin_x + x),
            y: finite(self.origin_y + u),
            width: lb.height,
            height: lb.width,
        };
        let padding = to_physical(d.padding, self.mode);
        let border = to_physical(d.border, self.mode);
        let inset = |a: f32, b: f32| (a + b).max(0.0);
        d.content = Rect {
            x: finite(border_box.x + border.left + padding.left),
            y: finite(border_box.y + border.top + padding.top),
            width: non_negative(
                border_box.width
                    - inset(border.left, border.right)
                    - inset(padding.left, padding.right),
            ),
            height: non_negative(
                border_box.height
                    - inset(border.top, border.bottom)
                    - inset(padding.top, padding.bottom),
            ),
        };
        d.padding = padding;
        d.border = border;
        d.margin = to_physical(d.margin, self.mode);
        l.children
            .iter_mut()
            .zip(children)
            .all(|(child, node)| self.map(child, node))
    }
}

impl<T: TextSystem> BlockLayout<'_, T> {
    /// Lays out the vertical block container `b` (see the module comment) in normal flow of a
    /// horizontal parent whose content box is `cb`, after content ending at `y` with `incoming`
    /// margins. `None` when `b` is not supported here; the caller lays it out horizontally.
    pub(crate) fn layout_vertical<'b>(
        &self,
        b: &'b BoxNode,
        cb: ContainingBlock,
        y: f32,
        incoming: CollapsedMargin,
    ) -> Option<Box<BlockResult<'b>>> {
        let mode = b.style.writing_mode;
        if !self.floats.borrow().is_empty() || !eligible(b, mode, &mut 0, 0) {
            return None;
        }
        let basis = RootBasis {
            width: cb.width,
            height: cb.height,
        };
        let transposed = transpose(b, mode, Some(basis));
        // The inline size of the container: the height of its containing block.
        let available = non_negative(cb.height.unwrap_or(self.icb_height));
        let logical_cb = ContainingBlock {
            x: 0.0,
            width: available,
            height: Some(cb.width),
            rtl: false,
        };
        self.vertical_depth.set(self.vertical_depth.get() + 1);
        let laid_out = self.layout_block(
            &transposed,
            logical_cb,
            0.0,
            CollapsedMargin::default(),
            Flow::Root,
        );
        self.vertical_depth.set(self.vertical_depth.get() - 1);
        let mut layout = laid_out.layout;

        // The box's own margins: placed by the parent's rules (CSS 2.1 §10.3.3, §8.3.1).
        let top = resolve_margin(&b.style.margin.top, cb.width).unwrap_or(0.0);
        let bottom = resolve_margin(&b.style.margin.bottom, cb.width).unwrap_or(0.0);
        let root = layout.dimensions.border_box();
        let block_extent = root.height;
        let left = resolve_margin(&b.style.margin.left, cb.width);
        let right = resolve_margin(&b.style.margin.right, cb.width);
        let (left, right) = if matches!(b.style.width, LengthPercentageAuto::Auto) {
            (left.unwrap_or(0.0), right.unwrap_or(0.0))
        } else {
            let (_, l, r) = solve_width(cb.width, 0.0, Some(block_extent), left, right, cb.rtl);
            (l, r)
        };
        let border_y = finite(y + incoming.join(top).resolve());
        let mapper = Mapper {
            mode,
            root_x: root.x,
            width: block_extent,
            origin_x: finite(cb.x + left),
            origin_y: border_y,
        };
        if !mapper.map(&mut layout, b) {
            return None;
        }
        layout.dimensions.margin = EdgeSizes {
            top,
            right,
            bottom,
            left,
        };
        Some(Box::new(BlockResult {
            layout,
            baseline: None,
            margin_out: CollapsedMargin::new(bottom),
            collapsed_through: false,
            first_baseline: None,
            abs: Vec::new(),
        }))
    }
}
