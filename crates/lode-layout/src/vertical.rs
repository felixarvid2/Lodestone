//! Vertical block and inline flow (CSS Writing Modes 4 §3, §5.1 and §7.3): a block container
//! with `writing-mode: vertical-rl | vertical-lr` whose subtree is block boxes, with block-level
//! children and inline content (text, inline elements and forced breaks).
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
//! Inline content: line boxes are vertical columns stacked along the block axis; the horizontal
//! inline algorithm runs on transposed styles, breaking lines along the physical height and
//! laying the lines out along the physical width. Each line is mapped to a physical column.
//! Text is painted by [`crate::VerticalText`]: rotated 90° clockwise for `text-orientation:
//! sideways` and for `mixed` characters without an upright orientation, and upright per
//! character for `upright` and `mixed` upright characters ([`is_upright`], a small table of the
//! Unicode Vertical_Orientation property's `U` / `Tu` ranges). A glyph advances along the inline
//! axis by its horizontal advance in both orientations (the fonts' vertical metrics are not
//! used), and upright glyphs are centred in the column. `text-decoration`, `text-emphasis`,
//! `text-shadow`, `text-overflow: ellipsis`, `line-clamp`, `::first-line`, `initial-letter`,
//! `unicode-bidi`, `position: relative` on inline content, selection and find highlights (which
//! stay horizontal) are not supported in vertical inline content: the subtree is then laid out
//! horizontally, as before.
//!
//! Not supported (the box is then laid out as a horizontal one, as before): floats, tables,
//! flex, grid, multicol, list items, replaced boxes, out-of-flow, positioned, transformed or
//! size-contained boxes, intrinsic size keywords, `direction: rtl`, a mixed writing mode in the
//! subtree, a vertical box laid out as a flex or grid item, float or `inline-block`, a vertical
//! `<html>` root, a vertical box beside floats, and more than [`MAX_VERTICAL_BOXES`] boxes,
//! [`MAX_VERTICAL_ITEMS`] inline items or [`MAX_VERTICAL_TEXT`] bytes of text in one subtree.
//! The shrink-to-fit width of a horizontal ancestor does not measure a vertical child (its
//! intrinsic widths are the horizontal ones).

use lode_css::{
    BoxSizing, ComputedStyle, ContainerType, ContentVisibility, Direction, Display, Edges, Float,
    InitialLetter, LengthPercentageAuto, Position, SharedStyle, SizeKeyword, TextEmphasisStyle,
    TextOrientation, TextOverflow, UnicodeBidi, WritingMode,
};
use lode_dom::{Document, NodeData};
use lode_text::ShapedGlyph;

use crate::block::{
    BlockLayout, BlockResult, CollapsedMargin, ContainingBlock, Fallback, Flow, content_min_size,
    content_size, resolve_lp, resolve_margin, resolve_size, solve_width,
};
use crate::box_gen::{BoxContent, BoxExtra, BoxNode, InlineItem, MAX_DEPTH, OpenItem};
use crate::text_system::{MAX_COORD, TextSystem, finite, non_negative};
use crate::{BoxKind, EdgeSizes, LayoutBox, LineBox, Point, Rect};

/// Most boxes in the subtree of one vertical box handled by this module (the subtree is copied
/// once, and laid out once); a larger one is laid out horizontally (docs/SECURITY_MODEL.md).
pub(crate) const MAX_VERTICAL_BOXES: usize = 10_000;

/// Most inline items in one vertical subtree (each is copied once).
pub(crate) const MAX_VERTICAL_ITEMS: usize = 20_000;

/// Most bytes of text in one vertical subtree (each text is shaped and painted vertically).
pub(crate) const MAX_VERTICAL_TEXT: usize = 100_000;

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

/// Budget of one subtree check (bounded work on adversarial input, docs/SECURITY_MODEL.md).
struct Budget {
    boxes: usize,
    items: usize,
    text: usize,
}

/// Style of an inline item that can be transposed (no decorations, features that assume
/// horizontal coordinates, or positioning).
fn inline_style_ok(s: &ComputedStyle, mode: WritingMode) -> bool {
    s.writing_mode == mode
        && s.direction == Direction::Ltr
        && s.position == Position::Static
        && s.unicode_bidi == UnicodeBidi::Normal
        && s.text_shadow.is_empty()
        && s.text_decorations.is_empty()
        && s.text_emphasis_style == TextEmphasisStyle::None
        && s.initial_letter == InitialLetter::Normal
        && s.transform.is_empty()
        && s.filter.is_empty()
        && s.text_overflow == TextOverflow::Clip
}

/// Whether one inline item can be laid out in the transposed subtree.
fn eligible_item(item: &InlineItem, mode: WritingMode, doc: &Document, b: &mut Budget) -> bool {
    b.items = b.items.saturating_add(1);
    if b.items > MAX_VERTICAL_ITEMS {
        return false;
    }
    match item {
        InlineItem::Text {
            node,
            style,
            generated,
            first_line,
        } => {
            if first_line.is_some() || !inline_style_ok(style, mode) {
                return false;
            }
            let len = match generated.as_deref() {
                Some(g) => g.len(),
                None => match doc.data(*node) {
                    NodeData::Text(t) => t.len(),
                    _ => return false,
                },
            };
            b.text = b.text.saturating_add(len);
            b.text <= MAX_VERTICAL_TEXT
        }
        InlineItem::Open(o) => {
            o.abs.is_none() && o.first_line.is_none() && inline_style_ok(&o.style, mode)
        }
        InlineItem::Close | InlineItem::LineBreak => true,
        // An `inline-block` is not supported in a vertical flow.
        InlineItem::Atomic(_) => false,
    }
}

/// Whether `b` and its whole subtree can be laid out by this module (see the module comment).
fn eligible(
    b: &BoxNode,
    mode: WritingMode,
    doc: &Document,
    budget: &mut Budget,
    depth: usize,
) -> bool {
    budget.boxes += 1;
    if budget.boxes > MAX_VERTICAL_BOXES || depth > MAX_DEPTH {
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
    let ok_mode = s.writing_mode == mode
        || s.writing_mode == WritingMode::HorizontalTb
        || mode == WritingMode::HorizontalTb;
    let next_mode = if mode == WritingMode::HorizontalTb {
        WritingMode::HorizontalTb
    } else {
        s.writing_mode
    };
    let plain = matches!(b.kind, BoxKind::Block | BoxKind::AnonymousBlock)
        && s.display == Display::Block
        && ok_mode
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
        && s.line_clamp.is_none()
        && s.text_overflow == TextOverflow::Clip
        && no_keywords
        && b.extra.is_none()
        && b.first_line.is_none()
        && b.inline_relative.is_none()
        && b.abs.is_empty();
    if !plain {
        return false;
    }
    match &b.content {
        BoxContent::Blocks(children) => children
            .iter()
            .all(|c| eligible(c, next_mode, doc, budget, depth + 1)),
        BoxContent::Inline(items) => items
            .iter()
            .all(|i| eligible_item(i, s.writing_mode, doc, budget)),
    }
}

/// The root's size properties resolved against its containing block (the parent's width, and its
/// height when definite): the root's own properties are placed by the parent's rules.
#[derive(Copy, Clone)]
struct RootBasis {
    width: f32,
    height: f32,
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
    s.writing_mode = src.writing_mode;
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
            s.width = px(&src.height, Some(r.height));
            s.height = px(&src.width, Some(r.width));
            s.min_width = px(&src.min_height, Some(r.height));
            s.min_height = px(&src.min_width, Some(r.width));
            s.max_width = px(&src.max_height, Some(r.height));
            s.max_height = px(&src.max_width, Some(r.width));
        }
    }
    SharedStyle::new(s)
}

/// The transposed copy of one inline item.
fn transpose_item(item: &InlineItem, mode: WritingMode) -> Option<InlineItem> {
    Some(match item {
        InlineItem::Text {
            node,
            style,
            generated,
            ..
        } => InlineItem::Text {
            node: *node,
            style: transposed_style(style, mode, None),
            generated: generated.clone(),
            first_line: None,
        },
        InlineItem::Open(o) => InlineItem::Open(Box::new(OpenItem {
            node: o.node,
            style: transposed_style(&o.style, mode, None),
            alpha: o.alpha,
            first_line: None,
            abs: None,
        })),
        InlineItem::Close => InlineItem::Close,
        InlineItem::LineBreak => InlineItem::LineBreak,
        InlineItem::Atomic(_) => return None,
    })
}

/// The transposed copy of the subtree of `b` (checked by [`eligible`], so depth is bounded).
fn transpose(b: &BoxNode, mode: WritingMode, root: Option<RootBasis>) -> Option<BoxNode> {
    if b.style.writing_mode != mode {
        // An orthogonal child (horizontal-tb inside a vertical subtree): the parent's block
        // flow gets its outer style in the vertical layout space, and its own subtree is
        // laid out in physical axes when it is reached.
        if b.style.writing_mode != WritingMode::HorizontalTb {
            return None;
        }
        let mut style = transposed_style(&b.style, mode, root);
        {
            let mut s = (*style).clone();
            s.writing_mode = b.style.writing_mode;
            style = SharedStyle::new(s);
        }
        return Some(BoxNode {
            kind: b.kind,
            node: b.node,
            order: b.order,
            style,
            content: BoxContent::Blocks(Vec::new()),
            extra: Some(Box::new(BoxExtra::Orthogonal(clone_tree(b)))),
            abs: Vec::new(),
            inline_relative: None,
            first_line: None,
        });
    }
    let content = match &b.content {
        BoxContent::Blocks(children) => {
            let mut out = Vec::with_capacity(children.len());
            for c in children {
                out.push(transpose(c, mode, None)?);
            }
            BoxContent::Blocks(out)
        }
        BoxContent::Inline(items) => {
            let mut out = Vec::with_capacity(items.len());
            for i in items {
                out.push(transpose_item(i, mode)?);
            }
            BoxContent::Inline(out)
        }
    };
    Some(BoxNode {
        kind: b.kind,
        node: b.node,
        order: b.order,
        style: transposed_style(&b.style, mode, root),
        content,
        extra: None,
        abs: Vec::new(),
        inline_relative: None,
        first_line: None,
    })
}

/// A copy of `b` with its styles unchanged (for an orthogonal child's physical subtree).
fn clone_tree(b: &BoxNode) -> BoxNode {
    let content = match &b.content {
        BoxContent::Blocks(children) => {
            BoxContent::Blocks(children.iter().map(clone_tree).collect())
        }
        BoxContent::Inline(items) => BoxContent::Inline(items.iter().map(clone_item).collect()),
    };
    BoxNode {
        kind: b.kind,
        node: b.node,
        order: b.order,
        style: b.style.clone(),
        content,
        extra: None,
        abs: Vec::new(),
        inline_relative: None,
        first_line: None,
    }
}

/// One inline item copied with its style unchanged.
fn clone_item(item: &InlineItem) -> InlineItem {
    match item {
        InlineItem::Text {
            node,
            style,
            generated,
            first_line,
        } => InlineItem::Text {
            node: *node,
            style: style.clone(),
            generated: generated.clone(),
            first_line: first_line.clone(),
        },
        InlineItem::Open(o) => InlineItem::Open(Box::new(OpenItem {
            node: o.node,
            style: o.style.clone(),
            alpha: o.alpha,
            first_line: o.first_line.clone(),
            abs: o.abs,
        })),
        InlineItem::Close => InlineItem::Close,
        InlineItem::LineBreak => InlineItem::LineBreak,
        InlineItem::Atomic(a) => InlineItem::Atomic(Box::new(crate::box_gen::AtomicItem {
            node: clone_tree(&a.node),
            wrap: a.wrap,
            intrinsic: std::cell::Cell::new(a.intrinsic.get()),
        })),
    }
}

/// A copy of `b` whose root style is `style` and whose descendants are unchanged.
fn clone_with_style(b: &BoxNode, style: SharedStyle) -> BoxNode {
    let content = match &b.content {
        BoxContent::Blocks(children) => {
            BoxContent::Blocks(children.iter().map(clone_tree).collect())
        }
        BoxContent::Inline(items) => BoxContent::Inline(items.iter().map(clone_item).collect()),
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
    /// Maps a logical rectangle (a box in transposed coordinates) to physical coordinates.
    fn map_rect(&self, r: Rect) -> Rect {
        let u = r.x - self.root_x;
        let v = r.y;
        let x = if self.mode == WritingMode::VerticalRl {
            self.width - v - r.height
        } else {
            v
        };
        Rect {
            x: finite(self.origin_x + x),
            y: finite(self.origin_y + u),
            width: r.height,
            height: r.width,
        }
    }

    /// Maps a vertical line box and its content (a vertical column) to physical coordinates.
    /// Glyphs are rotated 90° clockwise, so the cross axis of the text is reversed within the
    /// column in both writing modes (in `vertical-rl` this matches the global mapping; in
    /// `vertical-lr` the column order stays left to right).
    fn map_line(&self, line: &mut LineBox) -> bool {
        if !line.atomics.is_empty() {
            return false;
        }
        let logical = line.rect;
        let physical = self.map_rect(logical);
        let slot = logical.height;
        let left = physical.x;
        let baseline = finite(left + slot - (line.baseline - logical.y));
        line.rect = physical;
        line.baseline = baseline;
        line.vertical = true;
        for f in &mut line.fragments {
            let ox = f.origin.x;
            let oy = f.origin.y;
            let x = finite(left + slot - (oy - logical.y));
            let y = finite(self.origin_y + ox - self.root_x);
            f.origin = Point { x, y };
            // Decorations, emphasis marks, selection and find highlights are not supported in
            // vertical inline content (eligible rejects them), so only the origin moves.
            if let Some(v) = &mut f.vertical {
                v.center = finite(left + slot / 2.0);
            }
        }
        for ib in &mut line.inline_boxes {
            ib.rect = self.map_rect(ib.rect);
            ib.border = to_physical(ib.border, self.mode);
        }
        true
    }

    /// Maps `l` and its descendants in place, restoring the styles of `orig`. False when the
    /// layout does not have the shape of the box tree.
    fn map(&self, l: &mut LayoutBox, orig: &BoxNode) -> bool {
        if l.marker.is_some()
            || !l.lines.is_empty() && matches!(orig.content, BoxContent::Blocks(_))
        {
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
        match &orig.content {
            BoxContent::Blocks(children) => {
                l.children.len() == children.len()
                    && l.children
                        .iter_mut()
                        .zip(children)
                        .all(|(child, node)| self.map(child, node))
            }
            BoxContent::Inline(_) => {
                l.children.is_empty() && l.lines.iter_mut().all(|line| self.map_line(line))
            }
        }
    }
}

impl<T: TextSystem> BlockLayout<'_, T> {
    /// Lays out the orthogonal box `b` whose writing mode differs from the current layout
    /// space `from` (`None` for physical axes, `Some(mode)` inside a transposed vertical
    /// subtree). `None` when `b` is not supported here.
    pub(crate) fn layout_orthogonal<'b>(
        &self,
        b: &'b BoxNode,
        cb: ContainingBlock,
        y: f32,
        incoming: CollapsedMargin,
        from: Option<WritingMode>,
        to: Option<WritingMode>,
    ) -> Option<Box<BlockResult<'b>>> {
        match (from, to) {
            (None, Some(_)) => self.layout_vertical(b, cb, y, incoming),
            (Some(mode), None) => self.layout_reverse(b, cb, y, incoming, mode),
            _ => None,
        }
    }

    /// The used content inline size of an orthogonal block container whose inline size is
    /// `auto` and whose available inline space is indefinite (CSS Writing Modes 4 §7.3.2):
    /// `min(max-content, max(min-content, constraint))`, clamped by `min-*` / `max-*` of the
    /// box's inline axis.
    fn shrink_inline(&self, node: &BoxNode, available: f32) -> f32 {
        let s = &node.style;
        let edges = resolve_lp(&s.padding.left, available)
            + resolve_lp(&s.padding.right, available)
            + non_negative(s.border_width.left)
            + non_negative(s.border_width.right);
        let margins = resolve_margin(&s.margin.left, available).unwrap_or(0.0)
            + resolve_margin(&s.margin.right, available).unwrap_or(0.0);
        let constraint = non_negative(available - edges - margins);
        let intr = self.content_intrinsic(node);
        let content = non_negative(intr.max.min(intr.min.max(constraint)));
        let min =
            content_min_size(&s.min_width, Some(available), edges, s.box_sizing).unwrap_or(0.0);
        let max =
            content_size(&s.max_width, Some(available), edges, s.box_sizing).unwrap_or(MAX_COORD);
        non_negative(content.min(max).max(min))
    }

    /// Lays out each orthogonal child in the transposed subtree `node` once to learn its
    /// used block size (its inline size in the vertical layout space) and records it in its
    /// style's `width`, so that intrinsic sizing sees it (CSS Writing Modes 4 §7.3).
    fn measure_orthogonal(&self, node: &mut BoxNode, mode: WritingMode, cb: ContainingBlock) {
        if matches!(node.extra.as_deref(), Some(BoxExtra::Orthogonal(_))) {
            if let Some(r) = self.layout_reverse(node, cb, 0.0, CollapsedMargin::default(), mode) {
                let w = r.layout.dimensions.border_box().width;
                let mut s = (*node.style).clone();
                s.width = LengthPercentageAuto::Px(w);
                node.style = SharedStyle::new(s);
            }
            return;
        }
        if let BoxContent::Blocks(children) = &mut node.content {
            for c in children {
                self.measure_orthogonal(c, mode, cb);
            }
        }
    }

    /// Sets the inline size property of `style` to a content-box `content` (respecting
    /// `box-sizing`, with `edges` the inline padding and border).
    fn set_inline_size(style: &mut ComputedStyle, content: f32, edges: f32) {
        let prop = match style.box_sizing {
            BoxSizing::ContentBox => content,
            BoxSizing::BorderBox => non_negative(content + edges),
        };
        style.width = LengthPercentageAuto::Px(prop);
    }

    /// Lays out the vertical block container `b` in normal flow of a horizontal parent
    /// (physical axes) whose content box is `cb`, after content ending at `y` with
    /// `incoming` margins. `None` when `b` is not supported here.
    pub(crate) fn layout_vertical<'b>(
        &self,
        b: &'b BoxNode,
        cb: ContainingBlock,
        y: f32,
        incoming: CollapsedMargin,
    ) -> Option<Box<BlockResult<'b>>> {
        let mode = b.style.writing_mode;
        if !mode.is_vertical() || !self.floats.borrow().is_empty() {
            return None;
        }
        let mut budget = Budget {
            boxes: 0,
            items: 0,
            text: 0,
        };
        if !eligible(b, mode, self.doc, &mut budget, 0) {
            return None;
        }
        // The inline size of the container: the block size of its containing block when
        // definite, else the fallback available size (CSS Writing Modes 4 §7.3.1).
        let available = non_negative(cb.height.unwrap_or(cb.fallback.block));
        let basis = RootBasis {
            width: cb.width,
            height: available,
        };
        let mut transposed = transpose(b, mode, Some(basis))?;
        // `inline-size: auto` in an indefinite available inline space auto-sizes
        // (CSS Writing Modes 4 §7.3.2); with a definite space it fills it.
        if cb.height.is_none() && matches!(b.style.height, LengthPercentageAuto::Auto) {
            // An orthogonal child contributes its used block size to the parent's inline
            // size (CSS Writing Modes 4 §7.3): lay it out once to measure that size.
            let pseudo = ContainingBlock {
                x: 0.0,
                width: available,
                height: None,
                rtl: false,
                fallback: Fallback {
                    inline: cb.fallback.block,
                    block: cb.fallback.inline,
                },
                scroll: Fallback {
                    inline: cb.scroll.block,
                    block: cb.scroll.inline,
                },
            };
            self.measure_orthogonal(&mut transposed, mode, pseudo);
            let content = self.shrink_inline(&transposed, available);
            let edges = resolve_lp(&transposed.style.padding.left, available)
                + resolve_lp(&transposed.style.padding.right, available)
                + non_negative(transposed.style.border_width.left)
                + non_negative(transposed.style.border_width.right);
            let mut style = (*transposed.style).clone();
            Self::set_inline_size(&mut style, content, edges);
            transposed.style = SharedStyle::new(style);
        }
        let logical_cb = ContainingBlock {
            x: 0.0,
            width: available,
            height: Some(cb.width),
            rtl: false,
            fallback: Fallback {
                inline: cb.fallback.block,
                block: cb.fallback.inline,
            },
            scroll: Fallback {
                inline: cb.scroll.block,
                block: cb.scroll.inline,
            },
        };
        let depth = self.vertical_depth.replace(self.vertical_depth.get() + 1);
        let previous_mode = self.vertical_mode.replace(Some(mode));
        let previous_space = self.layout_space.replace(Some(mode));
        let laid_out = self.layout_block(
            &transposed,
            logical_cb,
            0.0,
            CollapsedMargin::default(),
            Flow::Root,
        );
        self.layout_space.set(previous_space);
        self.vertical_mode.set(previous_mode);
        self.vertical_depth.set(depth);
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

    /// Lays out an orthogonal child `b` of a vertical layout space `s_mode`: a horizontal
    /// physical box in a vertical parent (the reverse of [`Self::layout_vertical`]). `b`'s
    /// style is in the vertical layout space and its physical subtree is in `extra`.
    fn layout_reverse<'b>(
        &self,
        b: &'b BoxNode,
        cb: ContainingBlock,
        y: f32,
        incoming: CollapsedMargin,
        s_mode: WritingMode,
    ) -> Option<Box<BlockResult<'b>>> {
        if !matches!(b.style.writing_mode, WritingMode::HorizontalTb) {
            return None;
        }
        let source = match b.extra.as_deref() {
            Some(BoxExtra::Orthogonal(source)) => source,
            _ => return None,
        };
        let available = non_negative(cb.height.unwrap_or(cb.fallback.block));
        let top = resolve_margin(&b.style.margin.top, cb.width).unwrap_or(0.0);
        let bottom = resolve_margin(&b.style.margin.bottom, cb.width).unwrap_or(0.0);
        let left = resolve_margin(&b.style.margin.left, cb.width);
        let right = resolve_margin(&b.style.margin.right, cb.width);
        let mut style = (*source.style).clone();
        style.writing_mode = WritingMode::HorizontalTb;
        style.margin.top = LengthPercentageAuto::Px(0.0);
        style.margin.bottom = LengthPercentageAuto::Px(0.0);
        let (ml, mr) = if s_mode == WritingMode::VerticalRl {
            (bottom, top)
        } else {
            (top, bottom)
        };
        style.margin.left = LengthPercentageAuto::Px(ml);
        style.margin.right = LengthPercentageAuto::Px(mr);
        if cb.height.is_none() && matches!(source.style.width, LengthPercentageAuto::Auto) {
            let content = self.shrink_inline(source, available);
            let edges = resolve_lp(&source.style.padding.left, available)
                + resolve_lp(&source.style.padding.right, available)
                + non_negative(source.style.border_width.left)
                + non_negative(source.style.border_width.right);
            Self::set_inline_size(&mut style, content, edges);
        }
        let node = clone_with_style(source, SharedStyle::new(style));
        let m_cb = ContainingBlock {
            x: 0.0,
            width: available,
            height: Some(cb.width),
            rtl: false,
            fallback: Fallback {
                inline: cb.fallback.block,
                block: cb.fallback.inline,
            },
            scroll: Fallback {
                inline: cb.scroll.block,
                block: cb.scroll.inline,
            },
        };
        let depth = self.vertical_depth.replace(self.vertical_depth.get() + 1);
        let previous_mode = self.vertical_mode.replace(None);
        let previous_space = self.layout_space.replace(None);
        let laid_out = self.layout_block(&node, m_cb, 0.0, CollapsedMargin::default(), Flow::Root);
        self.layout_space.set(previous_space);
        self.vertical_mode.set(previous_mode);
        self.vertical_depth.set(depth);
        let mut layout = laid_out.layout;
        let root = layout.dimensions.border_box();
        let block_extent = root.height;
        let (left, right) = if matches!(b.style.width, LengthPercentageAuto::Auto) {
            (left.unwrap_or(0.0), right.unwrap_or(0.0))
        } else {
            let (_, l, r) = solve_width(cb.width, 0.0, Some(block_extent), left, right, cb.rtl);
            (l, r)
        };
        let border_y = finite(y + incoming.join(top).resolve());
        let origin_x = finite(cb.x + left);
        let mapper = ReverseMapper {
            mode: s_mode,
            root,
            origin_x,
            border_y,
        };
        if !mapper.map(&mut layout, source) {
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

/// Maps a physical layout (of a horizontal child in a vertical parent) to the vertical
/// layout space's coordinates.
struct ReverseMapper {
    mode: WritingMode,
    /// The child's physical border box (in its own layout coordinates).
    root: Rect,
    /// The vertical layout space inline position of the child's border box.
    origin_x: f32,
    /// The vertical layout space block position of the child's border box.
    border_y: f32,
}

impl ReverseMapper {
    fn rect(&self, r: Rect) -> Rect {
        let dx = r.x - self.root.x;
        let dy = r.y - self.root.y;
        let y = if self.mode == WritingMode::VerticalRl {
            finite(self.border_y + self.root.width - dx - r.width)
        } else {
            finite(self.border_y + dx)
        };
        Rect {
            x: finite(self.origin_x + dy),
            y,
            width: r.height,
            height: r.width,
        }
    }

    fn edges(&self, e: EdgeSizes) -> EdgeSizes {
        if self.mode == WritingMode::VerticalRl {
            EdgeSizes {
                top: e.right,
                right: e.bottom,
                bottom: e.left,
                left: e.top,
            }
        } else {
            EdgeSizes {
                top: e.left,
                right: e.bottom,
                bottom: e.right,
                left: e.top,
            }
        }
    }

    fn line(&self, line: &mut LineBox, root: Rect) {
        let lr = line.rect;
        let dx = lr.x - root.x;
        let dy = lr.y - root.y;
        let y = if self.mode == WritingMode::VerticalRl {
            finite(self.border_y + root.width - dx - lr.width)
        } else {
            finite(self.border_y + dx)
        };
        let lx = finite(self.origin_x + dy);
        line.rect = Rect {
            x: lx,
            y,
            width: lr.height,
            height: lr.width,
        };
        line.vertical = true;
        line.baseline = finite(y + lr.width);
        for f in &mut line.fragments {
            let fx = f.origin.x;
            let fy = f.origin.y;
            f.origin = Point {
                x: finite(self.origin_x + fy - root.y),
                y: finite(y + lr.width - (fx - lr.x)),
            };
        }
        for ib in &mut line.inline_boxes {
            ib.rect = self.rect(ib.rect);
            ib.border = self.edges(ib.border);
        }
    }

    fn map(&self, l: &mut LayoutBox, orig: &BoxNode) -> bool {
        let lb = l.dimensions.border_box();
        let dx = lb.x - self.root.x;
        let dy = lb.y - self.root.y;
        let y = if self.mode == WritingMode::VerticalRl {
            finite(self.border_y + self.root.width - dx - lb.width)
        } else {
            finite(self.border_y + dx)
        };
        let border_box = Rect {
            x: finite(self.origin_x + dy),
            y,
            width: lb.height,
            height: lb.width,
        };
        let padding = self.edges(l.dimensions.padding);
        let border = self.edges(l.dimensions.border);
        let inset = |a: f32, b: f32| (a + b).max(0.0);
        l.dimensions.content = Rect {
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
        l.dimensions.padding = padding;
        l.dimensions.border = border;
        l.dimensions.margin = self.edges(l.dimensions.margin);
        match &orig.content {
            BoxContent::Blocks(children) => {
                l.children.len() == children.len()
                    && l.children
                        .iter_mut()
                        .zip(children)
                        .all(|(child, node)| self.map(child, node))
            }
            BoxContent::Inline(_) => {
                l.children.is_empty()
                    && l.lines.iter_mut().all(|line| {
                        self.line(line, self.root);
                        true
                    })
            }
        }
    }
}

/// Whether `c` has an upright orientation in vertical text (Unicode Vertical_Orientation property
/// value `U` or `Tu`, the upright characters of `text-orientation: mixed`; CSS Writing Modes 4
/// §5.1). The table holds the main upright ranges: CJK ideographs, kana, Hangul, bopomofo, Yi,
/// CJK symbols and radicals, fullwidth forms, and the upright symbols and emoji.
fn is_upright(c: char) -> bool {
    static UPRIGHT: &[(char, char)] = &[
        ('\u{1100}', '\u{115F}'),
        ('\u{231A}', '\u{231B}'),
        ('\u{2329}', '\u{232A}'),
        ('\u{23E9}', '\u{23EC}'),
        ('\u{23F0}', '\u{23F0}'),
        ('\u{23F3}', '\u{23F3}'),
        ('\u{25FD}', '\u{25FE}'),
        ('\u{2614}', '\u{2615}'),
        ('\u{2648}', '\u{2653}'),
        ('\u{267F}', '\u{267F}'),
        ('\u{2693}', '\u{2693}'),
        ('\u{26A1}', '\u{26A1}'),
        ('\u{26AA}', '\u{26AB}'),
        ('\u{26BD}', '\u{26BE}'),
        ('\u{26C4}', '\u{26C5}'),
        ('\u{26CE}', '\u{26CE}'),
        ('\u{26D4}', '\u{26D4}'),
        ('\u{26EA}', '\u{26EA}'),
        ('\u{26F2}', '\u{26F3}'),
        ('\u{26F5}', '\u{26F5}'),
        ('\u{26FA}', '\u{26FA}'),
        ('\u{26FD}', '\u{26FD}'),
        ('\u{2705}', '\u{2705}'),
        ('\u{270A}', '\u{270B}'),
        ('\u{2728}', '\u{2728}'),
        ('\u{274C}', '\u{274C}'),
        ('\u{274E}', '\u{274E}'),
        ('\u{2753}', '\u{2755}'),
        ('\u{2757}', '\u{2757}'),
        ('\u{2795}', '\u{2797}'),
        ('\u{27B0}', '\u{27B0}'),
        ('\u{27BF}', '\u{27BF}'),
        ('\u{2B1B}', '\u{2B1C}'),
        ('\u{2B50}', '\u{2B50}'),
        ('\u{2B55}', '\u{2B55}'),
        ('\u{2E80}', '\u{2E99}'),
        ('\u{2E9B}', '\u{2EF3}'),
        ('\u{2F00}', '\u{2FD5}'),
        ('\u{2FF0}', '\u{2FFB}'),
        ('\u{3000}', '\u{303E}'),
        ('\u{3041}', '\u{3096}'),
        ('\u{309B}', '\u{30FF}'),
        ('\u{3105}', '\u{312F}'),
        ('\u{3131}', '\u{318E}'),
        ('\u{3190}', '\u{31E3}'),
        ('\u{31F0}', '\u{321E}'),
        ('\u{3220}', '\u{32FE}'),
        ('\u{3300}', '\u{4DBF}'),
        ('\u{4E00}', '\u{A48C}'),
        ('\u{A490}', '\u{A4C6}'),
        ('\u{A960}', '\u{A97C}'),
        ('\u{AC00}', '\u{D7A3}'),
        ('\u{F900}', '\u{FAFF}'),
        ('\u{FE10}', '\u{FE19}'),
        ('\u{FE30}', '\u{FE52}'),
        ('\u{FE54}', '\u{FE66}'),
        ('\u{FE68}', '\u{FE6B}'),
        ('\u{FF01}', '\u{FF60}'),
        ('\u{FFE0}', '\u{FFE6}'),
        ('\u{16FE0}', '\u{16FE4}'),
        ('\u{16FF0}', '\u{16FF1}'),
        ('\u{17000}', '\u{187F7}'),
        ('\u{18800}', '\u{18CD5}'),
        ('\u{18D00}', '\u{18D08}'),
        ('\u{1B000}', '\u{1B122}'),
        ('\u{1B132}', '\u{1B132}'),
        ('\u{1B150}', '\u{1B152}'),
        ('\u{1B155}', '\u{1B155}'),
        ('\u{1B164}', '\u{1B167}'),
        ('\u{1B170}', '\u{1B2FB}'),
        ('\u{1F004}', '\u{1F004}'),
        ('\u{1F0CF}', '\u{1F0CF}'),
        ('\u{1F18E}', '\u{1F18E}'),
        ('\u{1F191}', '\u{1F19A}'),
        ('\u{1F200}', '\u{1F202}'),
        ('\u{1F210}', '\u{1F23B}'),
        ('\u{1F240}', '\u{1F248}'),
        ('\u{1F250}', '\u{1F251}'),
        ('\u{1F260}', '\u{1F265}'),
        ('\u{1F300}', '\u{1F320}'),
        ('\u{1F32D}', '\u{1F335}'),
        ('\u{1F337}', '\u{1F37C}'),
        ('\u{1F37E}', '\u{1F393}'),
        ('\u{1F3A0}', '\u{1F3CA}'),
        ('\u{1F3CF}', '\u{1F3D3}'),
        ('\u{1F3E0}', '\u{1F3F0}'),
        ('\u{1F3F4}', '\u{1F3F4}'),
        ('\u{1F3F8}', '\u{1F43E}'),
        ('\u{1F440}', '\u{1F440}'),
        ('\u{1F442}', '\u{1F4FC}'),
        ('\u{1F4FF}', '\u{1F53D}'),
        ('\u{1F54B}', '\u{1F54E}'),
        ('\u{1F550}', '\u{1F567}'),
        ('\u{1F57A}', '\u{1F57A}'),
        ('\u{1F595}', '\u{1F596}'),
        ('\u{1F5A4}', '\u{1F5A4}'),
        ('\u{1F5FB}', '\u{1F64F}'),
        ('\u{1F680}', '\u{1F6C5}'),
        ('\u{1F6CC}', '\u{1F6CC}'),
        ('\u{1F6D0}', '\u{1F6D2}'),
        ('\u{1F6D5}', '\u{1F6D7}'),
        ('\u{1F6DC}', '\u{1F6DF}'),
        ('\u{1F6EB}', '\u{1F6EC}'),
        ('\u{1F6F4}', '\u{1F6FC}'),
        ('\u{1F7E0}', '\u{1F7EB}'),
        ('\u{1F7F0}', '\u{1F7F0}'),
        ('\u{1F90C}', '\u{1F93A}'),
        ('\u{1F93C}', '\u{1F945}'),
        ('\u{1F947}', '\u{1F9FF}'),
        ('\u{1FA70}', '\u{1FA7C}'),
        ('\u{1FA80}', '\u{1FA88}'),
        ('\u{1FA90}', '\u{1FABD}'),
        ('\u{1FABF}', '\u{1FAC5}'),
        ('\u{1FACE}', '\u{1FADB}'),
        ('\u{1FAE0}', '\u{1FAE8}'),
        ('\u{1FAF0}', '\u{1FAF8}'),
        ('\u{20000}', '\u{2FFFD}'),
        ('\u{30000}', '\u{3FFFD}'),
    ];
    UPRIGHT
        .binary_search_by(|&(lo, hi)| {
            if c < lo {
                std::cmp::Ordering::Greater
            } else if c > hi {
                std::cmp::Ordering::Less
            } else {
                std::cmp::Ordering::Equal
            }
        })
        .is_ok()
}

/// One upright flag per glyph of a text fragment shaped in a vertical writing mode: `true` when
/// the glyph is upright, `false` when it is rotated 90° clockwise.
pub(crate) fn upright_glyphs(
    text: &str,
    glyphs: &[ShapedGlyph],
    orientation: TextOrientation,
) -> std::sync::Arc<[bool]> {
    let flags: Vec<bool> = match orientation {
        TextOrientation::Sideways => vec![false; glyphs.len()],
        TextOrientation::Upright => vec![true; glyphs.len()],
        TextOrientation::Mixed => glyphs
            .iter()
            .map(|g| {
                text.get(g.cluster as usize..)
                    .and_then(|s| s.chars().next())
                    .is_some_and(is_upright)
            })
            .collect(),
    };
    flags.into()
}
