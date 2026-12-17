//! Vertical block flow: `writing-mode: vertical-rl | vertical-lr` on a block container.
//!
//! Step 1 of vertical layout: a vertical block container whose whole subtree is block boxes
//! holding block-level children only (no inline content, floats, tables, flex, grid, multicol,
//! out-of-flow or relatively positioned boxes, replaced content, intrinsic size keywords or
//! aspect-ratio). The subtree is mapped onto a horizontal block flow by swapping the logical
//! axes (logical inline = physical height, logical block = physical width) and mapping the
//! physical margins, borders, padding and sizes through the writing mode:
//!
//! - in vertical-rl the block axis runs right to left (mapped to top to bottom and mirrored
//!   back), in vertical-lr left to right;
//! - the inline axis runs top to bottom under `direction: ltr` and bottom to top under `rtl`
//!   (the mapped horizontal flow keeps the element's `direction`);
//! - a child's inline size is its physical height (auto fills the container's inline size)
//!   and its block size is its physical width (auto wraps its content);
//! - the layout result is mapped back to physical coordinates and the original styles are
//!   restored on the [`crate::LayoutBox`] tree.
//!
//! A vertical box in a horizontal parent (an orthogonal flow root) establishes an independent
//! formatting context (CSS Writing Modes 4 §3.1), so its block-axis margins do not collapse
//! with its children's. It is placed horizontally by the parent's rules (CSS 2.1 §10.3.3 in
//! the parent's writing mode: it starts at the parent's inline-start and auto left/right
//! margins centre it or absorb the over-constraint). Its vertical content is laid out in the
//! same mapped way; an auto physical height (its inline size) fills the parent's block size
//! when that is definite and the viewport height otherwise (the spec's fallback available
//! size comes with step 3).
//!
//! Not supported (the box falls back to horizontal layout): horizontal descendants inside a
//! vertical block container, inline content (vertical inline flow is step 2), orthogonal
//! sizing under the fallback available size (step 3), floats, tables, flex, grid, multicol,
//! out-of-flow boxes, relative/sticky positioning, `size_keywords`, `aspect-ratio`, `line-clamp`,
//! `content-visibility: hidden`, and scrolling overflow.

use lode_css::{
    BoxSizing, ComputedStyle, Display, Edges, Float, LengthPercentage, LengthPercentageAuto,
    Overflow, Position, SharedStyle, SizeKeyword, WritingMode,
};

use crate::block::{
    Adjoin, BlockLayout, BlockResult, CollapsedMargin, Flow, OuterGeometry, outer_horizontal,
};
use crate::box_gen::{BoxContent, BoxNode};
use crate::text_system::{TextSystem, finite};
use crate::{BoxKind, ContainingBlock, Dimensions, EdgeSizes, LayoutBox, Rect};

/// The depth limit of the mapped box tree (the box generator's own limit).
const MAX_DEPTH: usize = crate::box_gen::MAX_DEPTH;

/// Whether `o` keeps a vertical box in the supported normal flow (it may clip but not scroll,
/// since vertical scrolling is not implemented yet).
fn overflow_supported(o: Overflow) -> bool {
    matches!(o, Overflow::Visible | Overflow::Clip | Overflow::Hidden)
}

/// Whether `b` is a supported vertical block box. Its children are checked by [`map_node`].
fn supported(b: &BoxNode) -> bool {
    let s = &b.style;
    b.kind == BoxKind::Block
        && b.extra.is_none()
        && b.abs.is_empty()
        && b.inline_relative.is_none()
        && b.first_line.is_none()
        && s.writing_mode.is_vertical()
        && matches!(s.display, Display::Block | Display::FlowRoot)
        && s.position == Position::Static
        && s.float == Float::None
        && s.aspect_ratio.is_none()
        && !s.is_multicol()
        && s.effective_line_clamp().is_none()
        && s.content_visibility == lode_css::ContentVisibility::Visible
        && s.size_keywords.width == SizeKeyword::None
        && s.size_keywords.min_width == SizeKeyword::None
        && s.size_keywords.max_width == SizeKeyword::None
        && s.size_keywords.height == SizeKeyword::None
        && s.size_keywords.min_height == SizeKeyword::None
        && s.size_keywords.max_height == SizeKeyword::None
        && overflow_supported(s.overflow_x)
        && overflow_supported(s.overflow_y)
        && match &b.content {
            BoxContent::Blocks(_) => true,
            // An empty block container has no inline items (box generation gives it an
            // empty inline list).
            BoxContent::Inline(items) => items.is_empty(),
        }
}

/// The physical edges mapped onto the horizontal logical axes of `mode`: mapped left/right
/// are the physical top/bottom edges (the inline axis), mapped top/bottom are the physical
/// block-start/end edges (right/left under vertical-rl, left/right under vertical-lr).
fn mapped_edges<T: Clone>(e: &Edges<T>, mode: WritingMode) -> Edges<T> {
    let (top, bottom) = match mode {
        WritingMode::VerticalRl => (e.right.clone(), e.left.clone()),
        _ => (e.left.clone(), e.right.clone()),
    };
    Edges {
        top,
        bottom,
        left: e.top.clone(),
        right: e.bottom.clone(),
    }
}

/// The inverse of [`mapped_edges`].
fn physical_edges(e: EdgeSizes, mode: WritingMode) -> EdgeSizes {
    let (left, right) = match mode {
        WritingMode::VerticalRl => (e.bottom, e.top),
        _ => (e.top, e.bottom),
    };
    EdgeSizes {
        top: e.left,
        right,
        bottom: e.right,
        left,
    }
}

/// Maps `s` (a vertical style) onto the horizontal logical axes. `writing-mode` becomes
/// `horizontal-tb`; `direction` stays, because the mapped horizontal inline axis is the
/// vertical inline axis (left-to-right is top-to-bottom under `ltr`, right-to-left under
/// `rtl`).
fn map_style(s: &ComputedStyle) -> ComputedStyle {
    let mode = s.writing_mode;
    let mut m = s.clone();
    m.writing_mode = WritingMode::HorizontalTb;
    // Physical height is the vertical inline size (mapped width); physical width is the
    // vertical block size (mapped height).
    m.width = s.height.clone();
    m.min_width = s.min_height.clone();
    m.max_width = s.max_height.clone();
    m.height = s.width.clone();
    m.min_height = s.min_width.clone();
    m.max_height = s.max_width.clone();
    let k = &s.size_keywords;
    m.size_keywords = lode_css::SizeKeywords {
        width: k.height.clone(),
        min_width: k.min_height.clone(),
        max_width: k.max_height.clone(),
        height: k.width.clone(),
        min_height: k.min_width.clone(),
        max_height: k.max_width.clone(),
    };
    m.padding = mapped_edges(&s.padding, mode);
    m.margin = mapped_edges(&s.margin, mode);
    m.border_width = mapped_edges(&s.border_width, mode);
    m.border_style = mapped_edges(&s.border_style, mode);
    m.border_color = mapped_edges(&s.border_color, mode);
    m.inset = mapped_edges(&s.inset, mode);
    // The vertical inline axis is the physical vertical axis (overflow-y in horizontal mode)
    // and the block axis is the physical horizontal axis (overflow-x).
    std::mem::swap(&mut m.overflow_x, &mut m.overflow_y);
    std::mem::swap(
        &mut m.contain_intrinsic_width,
        &mut m.contain_intrinsic_height,
    );
    m
}

/// Maps the supported vertical subtree rooted at `b` into horizontal logical axes, or `None`
/// when some box is not supported (the caller falls back to horizontal layout).
fn map_node(b: &BoxNode, depth: usize) -> Option<BoxNode> {
    if depth > MAX_DEPTH || !supported(b) {
        return None;
    }
    let mut mapped = Vec::new();
    match &b.content {
        BoxContent::Blocks(children) => {
            mapped.reserve(children.len());
            for child in children {
                mapped.push(map_node(child, depth + 1)?);
            }
        }
        BoxContent::Inline(items) if items.is_empty() => {}
        BoxContent::Inline(_) => return None,
    }
    Some(BoxNode {
        kind: b.kind,
        node: b.node,
        order: b.order,
        style: SharedStyle::new(map_style(&b.style)),
        content: BoxContent::Blocks(mapped),
        extra: None,
        abs: Vec::new(),
        inline_relative: None,
        first_line: None,
    })
}

/// Maps `mapped` back to physical coordinates: `phys` is the physical content box of the
/// box and `parent_mode` is the original writing mode of the box (used to place its
/// children: block offsets run right to left under vertical-rl, left to right under
/// vertical-lr). Restores every original style from `orig`.
fn unmap_box(mapped: &mut LayoutBox, orig: &BoxNode, phys: Rect, parent_mode: WritingMode) {
    let mapped_x = mapped.dimensions.content.x;
    let mapped_y = mapped.dimensions.content.y;
    let children: &[BoxNode] = match &orig.content {
        BoxContent::Blocks(children) => children,
        BoxContent::Inline(items) if items.is_empty() => &[],
        _ => return,
    };
    for (child_m, child_o) in mapped.children.iter_mut().zip(children) {
        let dx = finite(child_m.dimensions.content.x - mapped_x);
        let dy = finite(child_m.dimensions.content.y - mapped_y);
        let child_w = finite(child_m.dimensions.content.height); // physical width
        let child_h = finite(child_m.dimensions.content.width); // physical height
        let x = match parent_mode {
            WritingMode::VerticalRl => finite(phys.x + phys.width - dy - child_w),
            _ => finite(phys.x + dy),
        };
        let y = finite(phys.y + dx);
        let child_phys = Rect {
            x,
            y,
            width: child_w,
            height: child_h,
        };
        let mode = child_o.style.writing_mode;
        unmap_box(child_m, child_o, child_phys, mode);
    }
    let padding = physical_edges(mapped.dimensions.padding, orig.style.writing_mode);
    let border = physical_edges(mapped.dimensions.border, orig.style.writing_mode);
    let margin = physical_edges(mapped.dimensions.margin, orig.style.writing_mode);
    mapped.dimensions = Dimensions {
        content: phys,
        padding,
        border,
        margin,
    };
    mapped.style = orig.style.clone();
    debug_assert_eq!(mapped.children.len(), children.len());
}

/// The mapped layout result of `mapped`, with its boxes back in physical coordinates and
/// their original styles restored. `phys` is the physical content box of the mapped root.
fn unmap(mut mapped: LayoutBox, orig: &BoxNode, phys: Rect) -> LayoutBox {
    let mode = orig.style.writing_mode;
    unmap_box(&mut mapped, orig, phys, mode);
    mapped
}

/// Lays out the vertical block container `b` in the horizontal mapped flow and maps the
/// result back. `flow` is `Flow::Root` for the root element or `Flow::Normal` for a vertical
/// box in a horizontal parent; returns `None` when the subtree is not supported.
pub(crate) fn layout<'b, T: TextSystem>(
    engine: &BlockLayout<'_, T>,
    b: &'b BoxNode,
    cb: ContainingBlock,
    y: f32,
    incoming: CollapsedMargin,
    flow: Flow,
    _adjoin: Adjoin,
) -> Option<Box<BlockResult<'b>>> {
    let mode = b.style.writing_mode;
    let mut mapped = map_node(b, 0)?;

    let mut outer: Option<OuterGeometry> = None;
    let root_phys;
    let mapped_cb;
    if matches!(flow, Flow::Root) {
        // Mapped containing block: inline size = physical height, block size = physical
        // width. The initial containing block direction is `ltr` (as for a horizontal root).
        let available_h = cb.height.unwrap_or(engine.viewport.height);
        mapped_cb = ContainingBlock {
            x: 0.0,
            width: available_h,
            height: Some(cb.width),
            rtl: false,
        };
        root_phys = Rect::default();
    } else {
        // Orthogonal flow root in a horizontal block container: the parent's rules place
        // its physical width and horizontal position (CSS 2.1 §10.3.3 in the parent's
        // writing mode), and its physical top margin still participates in the parent's
        // block flow.
        let o = outer_horizontal(&b.style, cb, Flow::Normal, Adjoin::default());
        let pw = o.width;
        let top_set = incoming.join(o.mt);
        let content_y = finite(y + top_set.resolve() + o.bt + o.pt);
        root_phys = Rect {
            x: o.content_x,
            y: content_y,
            width: pw,
            height: 0.0,
        };

        // The mapped horizontal flow keeps the parent's resolved edges so that its content
        // block size is exactly `pw` and its inline size uses the parent's resolved
        // physical top/bottom edges.
        let (map_pt, map_pb) = match mode {
            WritingMode::VerticalRl => (o.padding.1, o.padding.0),
            _ => (o.padding.0, o.padding.1),
        };
        let (map_bt, map_bb) = match mode {
            WritingMode::VerticalRl => (o.border.1, o.border.0),
            _ => (o.border.0, o.border.1),
        };
        let (map_mt, map_mb) = match mode {
            WritingMode::VerticalRl => (o.margin.1, o.margin.0),
            _ => (o.margin.0, o.margin.1),
        };
        let block_edges = map_pt + map_pb + map_bt + map_bb;
        let mut s = (*mapped.style).clone();
        // An orthogonal flow root establishes an independent formatting context
        // (CSS Writing Modes 4 §3.1): its block-axis margins stay out of its children.
        s.display = Display::FlowRoot;
        s.padding.top = LengthPercentage::Px(map_pt);
        s.padding.bottom = LengthPercentage::Px(map_pb);
        s.padding.left = LengthPercentage::Px(o.pt);
        s.padding.right = LengthPercentage::Px(o.pb);
        s.border_width.top = map_bt;
        s.border_width.bottom = map_bb;
        s.border_width.left = o.bt;
        s.border_width.right = o.bb;
        s.margin.top = LengthPercentageAuto::Px(map_mt);
        s.margin.bottom = LengthPercentageAuto::Px(map_mb);
        s.margin.left = LengthPercentageAuto::Px(o.mt);
        s.margin.right = LengthPercentageAuto::Px(o.mb);
        s.height = LengthPercentageAuto::Px(match s.box_sizing {
            BoxSizing::ContentBox => pw,
            BoxSizing::BorderBox => finite(pw + block_edges),
        });
        s.min_height = LengthPercentageAuto::Auto;
        s.max_height = LengthPercentageAuto::Auto;
        s.size_keywords.height = SizeKeyword::None;
        s.size_keywords.min_height = SizeKeyword::None;
        s.size_keywords.max_height = SizeKeyword::None;
        mapped.style = SharedStyle::new(s);

        let available_h = cb.height.unwrap_or(engine.viewport.height);
        mapped_cb = ContainingBlock {
            x: 0.0,
            width: available_h,
            height: Some(cb.width),
            rtl: false,
        };
        outer = Some(o);
    }

    let prev = engine.vertical_depth.get();
    engine.vertical_depth.set(prev.saturating_add(1));
    let mapped_flow = if matches!(flow, Flow::Root) {
        Flow::Root
    } else {
        Flow::Normal
    };
    let result = engine.layout_block_adjoining(
        &mapped,
        mapped_cb,
        0.0,
        CollapsedMargin::default(),
        mapped_flow,
        Adjoin::default(),
    );
    engine.vertical_depth.set(prev);

    let BlockResult {
        layout: mapped_layout,
        baseline,
        margin_out,
        collapsed_through,
        first_baseline,
        abs,
    } = *result;
    // No out-of-flow boxes are supported in the mapped subtree.
    debug_assert!(abs.is_empty());
    drop(abs);

    let mc = mapped_layout.dimensions.content;
    let root_phys = if let Some(o) = outer {
        Rect {
            x: finite(o.content_x),
            y: root_phys.y,
            width: finite(o.width),
            height: finite(mc.width),
        }
    } else {
        let pw = finite(mc.height); // physical width
        let ph = finite(mc.width); // physical height
        let x = match mode {
            WritingMode::VerticalRl => finite(cb.x + cb.width - mc.y - pw),
            _ => finite(cb.x + mc.y),
        };
        Rect {
            x,
            y: finite(mc.x),
            width: pw,
            height: ph,
        }
    };

    let mut layout = unmap(mapped_layout, b, root_phys);

    // For an orthogonal root the parent's horizontal rules decided its physical x, width,
    // top/bottom margins and edges; restore those on the root so the parent flow sees
    // exactly what it placed.
    if let Some(o) = outer {
        layout.dimensions.padding = EdgeSizes {
            top: o.pt,
            right: o.padding.1,
            bottom: o.pb,
            left: o.padding.0,
        };
        layout.dimensions.border = EdgeSizes {
            top: o.bt,
            right: o.border.1,
            bottom: o.bb,
            left: o.border.0,
        };
        layout.dimensions.margin = EdgeSizes {
            top: o.mt,
            right: o.margin.1,
            bottom: o.mb,
            left: o.margin.0,
        };
        layout.dimensions.content = Rect {
            x: finite(o.content_x),
            y: root_phys.y,
            width: finite(o.width),
            height: root_phys.height,
        };
    }

    let (baseline, first_baseline) = if outer.is_some() {
        // A block-level orthogonal box has no line boxes of its own: the parent flow
        // does not take a baseline from it.
        (None, None)
    } else {
        (baseline, first_baseline)
    };
    let margin_out = match outer {
        Some(o) => CollapsedMargin::new(o.mb),
        None => margin_out,
    };
    let collapsed_through = if outer.is_some() {
        // An orthogonal flow root establishes an independent formatting context and never
        // collapses through.
        false
    } else {
        collapsed_through
    };
    Some(Box::new(BlockResult {
        layout,
        baseline,
        margin_out,
        collapsed_through,
        first_baseline,
        abs: Vec::new(),
    }))
}
