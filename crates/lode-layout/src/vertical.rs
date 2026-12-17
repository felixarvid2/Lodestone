//! Vertical block flow (CSS Writing Modes 4 §3.1, §6): `writing-mode: vertical-rl | vertical-lr`
//! on a block container whose contents are block-level boxes only.
//!
//! Step 1 supports a block container with block-level children only (no floats, tables, flex,
//! grid, replaced boxes, list markers, multicol or out-of-flow boxes, and no inline content:
//! inline content in a vertical block is step 2). The container's block axis is horizontal (its
//! width) and its inline axis is vertical (its height). Children stack along the block axis, right
//! to left under `vertical-rl` and left to right under `vertical-lr`; a child's inline size (its
//! height) fills the container's inline size and its block size (its width) follows its contents
//! or its `width`. `width` and `height`, the margins, borders and padding map through the
//! writing mode: physical `height` is the inline size, physical `width` the block size, physical
//! top/bottom are the inline edges and physical left/right the block edges (swapped under
//! `vertical-rl` so that the block start is on the right). Margins collapse along the block axis
//! and the block size, margins, borders and padding are clamped as in a horizontal block
//! container.
//!
//! Implementation: the qualifying subtree is rebuilt with its styles mapped to horizontal
//! logical axes (inline = logical x = physical y, block = logical y = physical x), laid out by
//! [`crate::block`], then mapped back to physical coordinates. Nested vertical blocks are laid
//! out by the same pass (their styles were mapped too), so margins collapse and fixed/auto
//! sizes work at every depth. Physical boxes report physical content rectangles and physical
//! margins, borders and padding. Logical properties still resolve as horizontal (their task
//! is separate), `direction: rtl` is not supported in a vertical box, and a box kind outside
//! the supported subset is laid out horizontally as before.

use lode_css::{
    ComputedStyle, Direction, Display, Edges, Float, LengthPercentage, LengthPercentageAuto,
    Position, SharedStyle, SizeKeyword, WritingMode,
};

use crate::block::{BlockLayout, BlockResult, CollapsedMargin, ContainingBlock, Flow};
use crate::box_gen::{BoxContent, BoxNode};
use crate::text_system::{TextSystem, finite};
use crate::{Dimensions, EdgeSizes, LayoutBox, Rect};

/// Whether `b` and its whole subtree fit step 1 of vertical block flow: `writing-mode`
/// `vertical-rl` or `vertical-lr` throughout, block-level boxes with block children (or no
/// content) only. Iterative, bounded by the box tree's depth.
pub(crate) fn eligible(b: &BoxNode) -> bool {
    let mode = b.style.writing_mode;
    if !mode.is_vertical() {
        return false;
    }
    let mut stack: Vec<(&BoxNode, usize)> = vec![(b, 0)];
    while let Some((b, depth)) = stack.pop() {
        if depth > crate::MAX_DEPTH || !box_eligible(b, mode) {
            return false;
        }
        match &b.content {
            BoxContent::Blocks(children) => {
                stack.extend(children.iter().rev().map(|c| (c, depth + 1)));
            }
            BoxContent::Inline(items) => {
                if !items.is_empty() {
                    return false;
                }
            }
        }
    }
    true
}

fn box_eligible(b: &BoxNode, mode: WritingMode) -> bool {
    let s = &b.style;
    matches!(
        b.kind,
        crate::BoxKind::Block | crate::BoxKind::AnonymousBlock
    ) && matches!(s.display, Display::Block | Display::FlowRoot)
        && s.writing_mode == mode
        && s.direction == Direction::Ltr
        && s.float == Float::None
        && matches!(s.position, Position::Static | Position::Relative)
        && !s.is_multicol()
        && s.content_visibility == lode_css::ContentVisibility::Visible
        && s.container_type == lode_css::ContainerType::Normal
        && s.aspect_ratio.is_none()
        && !size_keyword_any(&s.size_keywords)
        && b.extra.is_none()
        && b.abs.is_empty()
        && b.inline_relative.is_none()
        && b.first_line.is_none()
}

fn size_keyword_any(k: &lode_css::SizeKeywords) -> bool {
    k.width != SizeKeyword::None
        || k.min_width != SizeKeyword::None
        || k.max_width != SizeKeyword::None
        || k.height != SizeKeyword::None
        || k.min_height != SizeKeyword::None
        || k.max_height != SizeKeyword::None
}

/// The style mapped to horizontal logical axes for `mode`: logical x (inline) is physical y,
/// logical y (block) is physical x, increasing from the block-start side (physical left under
/// `vertical-lr`, physical right under `vertical-rl`, reflected when mapped back).
fn transform_style(style: &ComputedStyle, mode: WritingMode) -> ComputedStyle {
    let mut s = style.clone();
    let lr = mode == WritingMode::VerticalLr;
    // Inline size = physical height; block size = physical width.
    core::mem::swap(&mut s.width, &mut s.height);
    core::mem::swap(&mut s.min_width, &mut s.min_height);
    core::mem::swap(&mut s.max_width, &mut s.max_height);
    let k = &style.size_keywords;
    s.size_keywords = lode_css::SizeKeywords {
        width: k.height.clone(),
        min_width: k.min_height.clone(),
        max_width: k.max_height.clone(),
        height: k.width.clone(),
        min_height: k.min_width.clone(),
        max_height: k.max_width.clone(),
    };
    // Inline edges (logical left/right) = physical top/bottom.
    // Block edges (logical top/bottom) = physical left/right (reversed under rl).
    let map_edges = |e: &Edges<LengthPercentageAuto>| Edges {
        left: e.top.clone(),
        right: e.bottom.clone(),
        top: if lr { e.left.clone() } else { e.right.clone() },
        bottom: if lr { e.right.clone() } else { e.left.clone() },
    };
    s.margin = map_edges(&style.margin);
    s.inset = map_edges(&style.inset);
    s.padding = map_lp_edges(&style.padding, lr);
    s.border_width = map_f_edges(&style.border_width, lr);
    // Overflow: physical vertical is the inline axis, physical horizontal the block axis.
    core::mem::swap(&mut s.overflow_x, &mut s.overflow_y);
    s.writing_mode = WritingMode::HorizontalTb;
    s
}

/// Rebuilds `b`'s subtree with [`transform_style`], dropping (already rejected by
/// [`eligible`]) extra data. Depth is bounded by the box tree's depth.
fn map_lp_edges(e: &Edges<LengthPercentage>, lr: bool) -> Edges<LengthPercentage> {
    Edges {
        left: e.top.clone(),
        right: e.bottom.clone(),
        top: if lr { e.left.clone() } else { e.right.clone() },
        bottom: if lr { e.right.clone() } else { e.left.clone() },
    }
}

fn map_f_edges(e: &Edges<f32>, lr: bool) -> Edges<f32> {
    Edges {
        left: e.top,
        right: e.bottom,
        top: if lr { e.left } else { e.right },
        bottom: if lr { e.right } else { e.left },
    }
}

fn transform_box(b: &BoxNode, mode: WritingMode) -> BoxNode {
    let style = SharedStyle::new(transform_style(&b.style, mode));
    let content = match &b.content {
        BoxContent::Blocks(children) => {
            BoxContent::Blocks(children.iter().map(|c| transform_box(c, mode)).collect())
        }
        BoxContent::Inline(_) => BoxContent::Inline(Vec::new()),
    };
    BoxNode {
        kind: b.kind,
        node: b.node,
        order: b.order,
        style,
        content,
        extra: None,
        abs: Vec::new(),
        inline_relative: None,
        first_line: None,
    }
}

fn collect_styles(b: &BoxNode) -> Vec<SharedStyle> {
    let mut out = Vec::new();
    let mut stack: Vec<&BoxNode> = vec![b];
    while let Some(b) = stack.pop() {
        out.push(b.style.clone());
        if let BoxContent::Blocks(children) = &b.content {
            stack.extend(children.iter().rev());
        }
    }
    out
}

fn map_x(y: f32, block_size: f32, mode: WritingMode, base_x: f32, base_right: f32) -> f32 {
    match mode {
        WritingMode::VerticalRl => finite(base_right - y - block_size),
        _ => finite(base_x + y),
    }
}

fn map_edges(e: EdgeSizes, lr: bool) -> EdgeSizes {
    EdgeSizes {
        top: e.left,
        bottom: e.right,
        left: if lr { e.top } else { e.bottom },
        right: if lr { e.bottom } else { e.top },
    }
}

fn map_dims(
    d: Dimensions,
    mode: WritingMode,
    base_x: f32,
    base_right: f32,
    base_y: f32,
) -> Dimensions {
    let lr = mode != WritingMode::VerticalRl;
    Dimensions {
        content: Rect {
            x: map_x(d.content.y, d.content.height, mode, base_x, base_right),
            y: finite(base_y + d.content.x),
            width: d.content.height,
            height: d.content.width,
        },
        padding: map_edges(d.padding, lr),
        border: map_edges(d.border, lr),
        margin: map_edges(d.margin, lr),
    }
}

/// Lays out an eligible vertical block container `b` (the root or a block-level box in a
/// horizontal parent; nested vertical boxes are part of `b`'s subtree), returning its physical
/// box in document coordinates.
pub(crate) fn layout_outer<'b, T: TextSystem>(
    engine: &BlockLayout<'_, T>,
    b: &'b BoxNode,
    cb: ContainingBlock,
    y: f32,
    incoming: CollapsedMargin,
    flow: Flow,
) -> Box<BlockResult<'b>> {
    let mode = b.style.writing_mode;
    let inline_base = cb.height.unwrap_or(engine.viewport.height);
    // Logical x (inline) fills the containing block's inline size (physical height); logical y
    // (block) grows with content or takes the specified physical width, whose percentages
    // resolve against the containing block's width.
    let logical_cb = ContainingBlock {
        x: 0.0,
        width: inline_base,
        height: Some(cb.width),
        rtl: false,
    };
    let original_styles = collect_styles(b);
    let temp = transform_box(b, mode);
    let logical_flow = match flow {
        Flow::Root => Flow::Root,
        _ => Flow::Normal,
    };
    let result = engine.layout_block(
        &temp,
        logical_cb,
        0.0,
        CollapsedMargin::default(),
        logical_flow,
    );
    let baseline = result.baseline;
    let first_baseline = result.first_baseline;
    let collapsed_through = result.collapsed_through;
    let mut root_layout = result.layout;
    // Used physical top margin (logical left margin) before the mapping.
    let mt_used = root_layout.dimensions.margin.left;
    let base_y = finite(y + incoming.join(mt_used).resolve() - mt_used);
    let (base_x, base_right) = match flow {
        Flow::Root => (cb.x, finite(cb.x + cb.width)),
        _ => {
            if mode == WritingMode::VerticalRl {
                (0.0, finite(cb.x + cb.width))
            } else {
                (cb.x, 0.0)
            }
        }
    };
    let count = {
        let mut stack: Vec<&mut LayoutBox> = vec![&mut root_layout];
        let mut i = 0usize;
        while let Some(b) = stack.pop() {
            b.dimensions = map_dims(b.dimensions, mode, base_x, base_right, base_y);
            if let Some(s) = original_styles.get(i) {
                b.style = s.clone();
            }
            i += 1;
            for c in b.children.iter_mut().rev() {
                stack.push(c);
            }
        }
        i
    };
    debug_assert_eq!(count, original_styles.len());
    let margin_out = if matches!(flow, Flow::Root) {
        CollapsedMargin::default()
    } else {
        CollapsedMargin::new(root_layout.dimensions.margin.bottom)
    };
    let collapsed = if matches!(flow, Flow::Root) {
        collapsed_through
    } else {
        let bb = root_layout.dimensions.border_box();
        collapsed_through && bb.height == 0.0 && root_layout.children.is_empty()
    };
    Box::new(BlockResult {
        layout: root_layout,
        baseline,
        margin_out,
        collapsed_through: collapsed,
        first_baseline,
        abs: Vec::new(),
    })
}
