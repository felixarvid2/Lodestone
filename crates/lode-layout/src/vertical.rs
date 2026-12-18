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
//! (the fallback available size of §7.3.1, simplified: the nearest scrollport is the viewport
//! and the ancestors' `max-height` is not consulted); `auto` and percentages of its `height`,
//! `min-height` and `max-height` resolve against that size.
//!
//! A horizontal (`writing-mode: horizontal-tb`) block-level box inside a vertical block container
//! (the reverse orthogonal flow) is laid out as its own formatting context in horizontal
//! physical coordinates, with the vertical parent's block size (its content width) as the
//! available inline size for `auto` and percentage `width` (the initial containing block's
//! width as the fallback when the parent's width is indefinite); its physical width and height
//! are the block size it takes in the vertical flow and its physical margins map through the
//! parent's writing mode. Its lines are horizontal and its nested vertical boxes are laid out as
//! orthogonal flows again by the ordinary vertical path, up to [`MAX_VERTICAL_DEPTH`]
//! alternating levels.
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
//! `<html>` root, a vertical box beside floats, more than [`MAX_VERTICAL_DEPTH`] alternating
//! orthogonal levels, and more than [`MAX_VERTICAL_BOXES`] boxes, [`MAX_VERTICAL_ITEMS`] inline
//! items or [`MAX_VERTICAL_TEXT`] bytes of text in one subtree.
//! The shrink-to-fit width of a horizontal ancestor does not measure a vertical child (its
//! intrinsic widths are the horizontal ones).

use lode_css::{
    ComputedStyle, ContainerType, ContentVisibility, Direction, Display, Edges, Float,
    InitialLetter, LengthPercentage, LengthPercentageAuto, Position, SharedStyle, SizeKeyword,
    TextEmphasisStyle, TextOrientation, TextOverflow, UnicodeBidi, WritingMode,
};
use lode_dom::{Document, NodeData};
use lode_text::ShapedGlyph;

use crate::block::{
    BlockLayout, BlockResult, CollapsedMargin, ContainingBlock, Flow, horizontal, resolve_lp,
    resolve_margin, resolve_size, solve_width,
};
use crate::box_gen::{BoxContent, BoxNode, InlineItem, MAX_DEPTH, OpenItem};
use crate::text_system::{TextSystem, finite, non_negative};
use crate::{BoxKind, Dimensions, EdgeSizes, LayoutBox, LineBox, Point, Rect};

/// Most boxes in the subtree of one vertical box handled by this module (the subtree is copied
/// once, and laid out once); a larger one is laid out horizontally (docs/SECURITY_MODEL.md).
pub(crate) const MAX_VERTICAL_BOXES: usize = 10_000;

/// Most inline items in one vertical subtree (each is copied once).
pub(crate) const MAX_VERTICAL_ITEMS: usize = 20_000;

/// Most bytes of text in one vertical subtree (each text is shaped and painted vertically).
pub(crate) const MAX_VERTICAL_TEXT: usize = 100_000;

/// Most nested orthogonal writing-mode changes in one vertical subtree (each level transposes
/// and lays out its own copied subtree, so alternating horizontal and vertical boxes are
/// bounded; docs/SECURITY_MODEL.md).
pub(crate) const MAX_VERTICAL_DEPTH: usize = 16;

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

/// The inverse of [`to_logical`] for style edges: `e` in the logical order of a box in `mode`
/// to its physical order (`top` = block-start, `bottom` = block-end, `left` = inline-start,
/// `right` = inline-end).
fn from_logical<T: Clone>(e: &Edges<T>, mode: WritingMode) -> Edges<T> {
    if mode == WritingMode::VerticalRl {
        Edges {
            top: e.left.clone(),
            bottom: e.right.clone(),
            left: e.bottom.clone(),
            right: e.top.clone(),
        }
    } else {
        Edges {
            top: e.left.clone(),
            bottom: e.right.clone(),
            left: e.top.clone(),
            right: e.bottom.clone(),
        }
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

/// Style of an inline item that can be laid out in a flow of writing mode `mode`: no
/// positioning, `rtl` direction, or (in vertical text) decorations and features that assume
/// horizontal coordinates.
fn inline_style_ok(s: &ComputedStyle, mode: WritingMode) -> bool {
    if s.writing_mode != mode || s.direction != Direction::Ltr || s.position != Position::Static {
        return false;
    }
    if !mode.is_vertical() {
        return true;
    }
    s.unicode_bidi == UnicodeBidi::Normal
        && s.text_shadow.is_empty()
        && s.text_decorations.is_empty()
        && s.text_emphasis_style == TextEmphasisStyle::None
        && s.initial_letter == InitialLetter::Normal
        && s.transform.is_empty()
        && s.filter.is_empty()
        && s.text_overflow == TextOverflow::Clip
}

/// Whether one inline item can be laid out in the subtree of a box of writing mode `mode`.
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
            ..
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
/// `parent` is the writing mode of the surrounding flow (the box has the same mode or an
/// orthogonal one), and `nesting` counts the orthogonal writing-mode changes so far.
fn eligible(
    b: &BoxNode,
    parent: Option<WritingMode>,
    doc: &Document,
    budget: &mut Budget,
    depth: usize,
    nesting: usize,
) -> bool {
    budget.boxes += 1;
    if budget.boxes > MAX_VERTICAL_BOXES || depth > MAX_DEPTH {
        return false;
    }
    let s = &b.style;
    let own = s.writing_mode;
    let mut nesting = nesting;
    if let Some(p) = parent
        && own != p
    {
        // An orthogonal change swaps a horizontal mode and a vertical one; two different
        // vertical modes in one subtree are not supported.
        if own.is_vertical() == p.is_vertical() {
            return false;
        }
        nesting += 1;
        if nesting > MAX_VERTICAL_DEPTH {
            return false;
        }
    }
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
    let plain = matches!(b.kind, BoxKind::Block | BoxKind::AnonymousBlock)
        && s.display == Display::Block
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
            .all(|c| eligible(c, Some(own), doc, budget, depth + 1, nesting)),
        BoxContent::Inline(items) => items.iter().all(|i| eligible_item(i, own, doc, budget)),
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
fn transposed_computed(
    src: &ComputedStyle,
    mode: WritingMode,
    root: Option<RootBasis>,
) -> ComputedStyle {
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
    s
}

/// [`transposed_computed`] as a shared style.
fn transposed_style(
    src: &ComputedStyle,
    mode: WritingMode,
    root: Option<RootBasis>,
) -> SharedStyle {
    SharedStyle::new(transposed_computed(src, mode, root))
}

/// The T-copy style of an orthogonal horizontal child inside a vertical flow: the physical
/// properties swapped into the transposed axes, marked with a vertical writing mode so that the
/// transposed layout dispatches it to [`BlockLayout::layout_orthogonal_in_vertical`].
fn orthogonal_style(src: &ComputedStyle, outer: WritingMode) -> SharedStyle {
    let mut s = transposed_computed(src, outer, None);
    s.writing_mode = WritingMode::VerticalLr;
    SharedStyle::new(s)
}

/// The original physical style of a horizontal child from its T-copy style (`transposed_style`
/// with the same `mode`): the inverse of the swap.
fn untransposed_style(src: &ComputedStyle, mode: WritingMode) -> ComputedStyle {
    let mut s = src.clone();
    s.writing_mode = WritingMode::HorizontalTb;
    s.padding = from_logical(&src.padding, mode);
    s.border_width = from_logical(&src.border_width, mode);
    s.border_style = from_logical(&src.border_style, mode);
    s.border_color = from_logical(&src.border_color, mode);
    s.margin = from_logical(&src.margin, mode);
    s.width = src.height.clone();
    s.height = src.width.clone();
    s.min_width = src.min_height.clone();
    s.min_height = src.min_width.clone();
    s.max_width = src.max_height.clone();
    s.max_height = src.max_width.clone();
    s
}

/// The copy of one inline item with its original styles (for the subtree of an orthogonal
/// horizontal child laid out in physical coordinates).
fn keep_item(item: &InlineItem) -> Option<InlineItem> {
    Some(match item {
        InlineItem::Text {
            node,
            style,
            generated,
            first_line,
            option_selected,
        } => {
            if first_line.is_some() {
                return None;
            }
            InlineItem::Text {
                node: *node,
                style: style.clone(),
                generated: generated.clone(),
                first_line: None,
                option_selected: *option_selected,
            }
        }
        InlineItem::Open(o) => {
            if o.first_line.is_some() || o.abs.is_some() {
                return None;
            }
            InlineItem::Open(Box::new(OpenItem {
                node: o.node,
                style: o.style.clone(),
                alpha: o.alpha,
                first_line: None,
                abs: None,
            }))
        }
        InlineItem::Close => InlineItem::Close,
        InlineItem::LineBreak => InlineItem::LineBreak,
        InlineItem::Atomic(_) => return None,
    })
}

/// The copy of `content` with its original styles.
fn keep_content(content: &BoxContent) -> Option<BoxContent> {
    Some(match content {
        BoxContent::Blocks(children) => {
            let mut out = Vec::with_capacity(children.len());
            for child in children {
                out.push(keep_box(child)?);
            }
            BoxContent::Blocks(out)
        }
        BoxContent::Inline(items) => {
            let mut out = Vec::with_capacity(items.len());
            for item in items {
                out.push(keep_item(item)?);
            }
            BoxContent::Inline(out)
        }
    })
}

/// The copy of `b` with its original styles.
fn keep_box(b: &BoxNode) -> Option<BoxNode> {
    if b.extra.is_some()
        || !b.abs.is_empty()
        || b.inline_relative.is_some()
        || b.first_line.is_some()
    {
        return None;
    }
    Some(BoxNode {
        kind: b.kind,
        node: b.node,
        order: b.order,
        style: b.style.clone(),
        content: keep_content(&b.content)?,
        extra: None,
        abs: Vec::new(),
        inline_relative: None,
        first_line: None,
    })
}

/// The T-copy of an orthogonal horizontal child `c` inside a vertical flow of `outer`: its
/// style in transposed axes (marked vertical for dispatch) and its subtree with its original
/// styles, laid out in physical coordinates by the reverse handler.
fn orthogonal_copy(c: &BoxNode, outer: WritingMode) -> Option<BoxNode> {
    if c.extra.is_some()
        || !c.abs.is_empty()
        || c.inline_relative.is_some()
        || c.first_line.is_some()
    {
        return None;
    }
    Some(BoxNode {
        kind: c.kind,
        node: c.node,
        order: c.order,
        style: orthogonal_style(&c.style, outer),
        content: keep_content(&c.content)?,
        extra: None,
        abs: Vec::new(),
        inline_relative: None,
        first_line: None,
    })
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
            option_selected: false,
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
/// Children of the same writing mode are transposed; orthogonal horizontal children are kept
/// with their original styles and marked for the reverse handler (see [`orthogonal_copy`]).
fn transpose(b: &BoxNode, mode: WritingMode, root: Option<RootBasis>) -> Option<BoxNode> {
    let content = match &b.content {
        BoxContent::Blocks(children) => {
            let mut out = Vec::with_capacity(children.len());
            for c in children {
                if c.style.writing_mode == mode {
                    out.push(transpose(c, mode, None)?);
                } else if c.style.writing_mode == WritingMode::HorizontalTb && mode.is_vertical() {
                    out.push(orthogonal_copy(c, mode)?);
                } else {
                    return None;
                }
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

/// Moves `b` and everything it holds (its lines, fragments, inline boxes and descendants) by
/// `(dx, dy)`. The child boxes of an orthogonal horizontal child are kept relative to its
/// border-box origin in the transposed layout, then placed by [`Mapper::map_orthogonal`].
fn translate_box(b: &mut LayoutBox, dx: f32, dy: f32) {
    b.dimensions.content.x = finite(b.dimensions.content.x + dx);
    b.dimensions.content.y = finite(b.dimensions.content.y + dy);
    translate_contents(b, dx, dy);
}

/// Moves what `b` holds in its own frame (lines, fragments, inline boxes, marker) and its
/// children, not its own content rectangle.
fn translate_contents(b: &mut LayoutBox, dx: f32, dy: f32) {
    crate::coords::shift_own_content(b, dx, dy, true);
    for a in b.lines.atomics_mut() {
        translate_box(&mut a.layout, dx, dy);
    }
    for c in &mut b.children {
        translate_box(c, dx, dy);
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

    /// Maps an orthogonal horizontal child `l` (laid out in physical coordinates and kept
    /// relative to its border-box origin) into physical coordinates, restoring its style. Its
    /// lines and descendants are only moved to its final position.
    fn map_orthogonal(&self, l: &mut LayoutBox, orig: &BoxNode) -> bool {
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
        translate_contents(l, border_box.x, border_box.y);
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
                    && l.children.iter_mut().zip(children).all(|(child, node)| {
                        if node.style.writing_mode == self.mode {
                            self.map(child, node)
                        } else {
                            self.map_orthogonal(child, node)
                        }
                    })
            }
            BoxContent::Inline(_) => {
                l.children.is_empty() && l.lines.iter_mut().all(|line| self.map_line(line))
            }
        }
    }
}

impl<T: TextSystem> BlockLayout<'_, T> {
    /// Lays out a horizontal block child `b` whose T-copy was marked vertical inside the
    /// transposed layout of the vertical block of mode `outer` (the reverse orthogonal flow,
    /// see the module comment): `cb`, `y` and `incoming` are in the transposed axes. The child
    /// is laid out in physical coordinates with the parent's block size as the available
    /// inline size, and its result is mapped back into the transposed axes.
    fn layout_orthogonal_in_vertical<'b>(
        &self,
        b: &'b BoxNode,
        outer: WritingMode,
        cb: ContainingBlock,
        y: f32,
        incoming: CollapsedMargin,
    ) -> Option<Box<BlockResult<'b>>> {
        if !self.floats.borrow().is_empty() {
            return None;
        }
        // The child's transposed geometry: its inline margins (physical top and bottom) are
        // solved by the transposed amount, and its block margins (physical left and right)
        // resolve against the transposed containing block width.
        let h = horizontal(&b.style, cb, Flow::Normal, None);
        let mt = resolve_margin(&b.style.margin.top, cb.width).unwrap_or(0.0);
        let mb = resolve_margin(&b.style.margin.bottom, cb.width).unwrap_or(0.0);
        let padding = EdgeSizes {
            top: resolve_lp(&b.style.padding.top, cb.width),
            right: h.padding.1,
            bottom: resolve_lp(&b.style.padding.bottom, cb.width),
            left: h.padding.0,
        };
        let border = EdgeSizes {
            top: non_negative(b.style.border_width.top),
            right: h.border.1,
            bottom: non_negative(b.style.border_width.bottom),
            left: h.border.0,
        };
        let margin = EdgeSizes {
            top: mt,
            right: h.margin.1,
            bottom: mb,
            left: h.margin.0,
        };
        // The original physical style with its edges resolved (all percentages of margins
        // and padding resolve against the containing block's inline size, the parent's
        // physical height, which is the transposed containing block's width).
        let mut style = untransposed_style(&b.style, outer);
        let physical_padding = to_physical(padding, outer);
        let physical_border = to_physical(border, outer);
        let physical_margin = to_physical(margin, outer);
        style.padding = Edges {
            top: LengthPercentage::Px(physical_padding.top),
            right: LengthPercentage::Px(physical_padding.right),
            bottom: LengthPercentage::Px(physical_padding.bottom),
            left: LengthPercentage::Px(physical_padding.left),
        };
        style.margin = Edges {
            top: LengthPercentageAuto::Px(physical_margin.top),
            right: LengthPercentageAuto::Px(physical_margin.right),
            bottom: LengthPercentageAuto::Px(physical_margin.bottom),
            left: LengthPercentageAuto::Px(physical_margin.left),
        };
        style.border_width = Edges {
            top: physical_border.top,
            right: physical_border.right,
            bottom: physical_border.bottom,
            left: physical_border.left,
        };
        let orig = BoxNode {
            kind: b.kind,
            node: b.node,
            order: b.order,
            style: SharedStyle::new(style),
            content: keep_content(&b.content)?,
            extra: None,
            abs: Vec::new(),
            inline_relative: None,
            first_line: None,
        };
        // The available inline size: the containing block's block size (the vertical
        // parent's content width), or the initial containing block's width when indefinite
        // (CSS Writing Modes 4 §7.3.1).
        let available = non_negative(cb.height.unwrap_or(self.icb_width));
        let physical_cb = ContainingBlock {
            x: 0.0,
            width: available,
            height: Some(non_negative(cb.width)),
            rtl: false,
        };
        let previous = self.vertical_mode.replace(None);
        let laid = self.layout_block(
            &orig,
            physical_cb,
            0.0,
            CollapsedMargin::default(),
            Flow::Root,
        );
        self.vertical_mode.set(previous);
        if !laid.abs.is_empty() {
            return None;
        }
        let mut layout = laid.layout;
        // Keep the child's lines and descendants relative to its border-box origin until the
        // outer mapper places the child at its physical position.
        let pb = layout.dimensions.border_box();
        translate_contents(&mut layout, -pb.x, -pb.y);
        // The child's box in the transposed axes: its block size in the vertical flow is
        // its physical width (its inline size), and its inline size is its physical height.
        let tx = finite(cb.x + h.margin.0);
        let ty = finite(y + incoming.join(mt).resolve());
        let border_box = Rect {
            x: tx,
            y: ty,
            width: pb.height,
            height: pb.width,
        };
        let inset = |a: f32, b: f32| (a + b).max(0.0);
        let content = Rect {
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
        layout.dimensions = Dimensions {
            content,
            padding,
            border,
            margin,
        };
        Some(Box::new(BlockResult {
            layout,
            baseline: None,
            margin_out: CollapsedMargin::new(mb),
            collapsed_through: false,
            first_baseline: None,
            abs: Vec::new(),
        }))
    }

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
        if let Some(outer) = self.vertical_mode.get() {
            return self.layout_orthogonal_in_vertical(b, outer, cb, y, incoming);
        }
        if !self.floats.borrow().is_empty() {
            return None;
        }
        if self.vertical_depth.get() as usize >= MAX_VERTICAL_DEPTH {
            return None;
        }
        let mut budget = Budget {
            boxes: 0,
            items: 0,
            text: 0,
        };
        if !eligible(b, None, self.doc, &mut budget, 0, 0) {
            return None;
        }
        // The available inline size (CSS Writing Modes 4 §7.3.1): the containing block's height
        // when definite, else the fallback available size, the initial containing block's height.
        // `auto` and percentages of the box's inline size (its `height`, min and max) resolve
        // against it.
        let available = non_negative(cb.height.unwrap_or(self.icb_height));
        let basis = RootBasis {
            width: cb.width,
            height: Some(available),
        };
        let transposed = transpose(b, mode, Some(basis))?;
        let logical_cb = ContainingBlock {
            x: 0.0,
            width: available,
            height: Some(cb.width),
            rtl: false,
        };
        let depth = self.vertical_depth.replace(self.vertical_depth.get() + 1);
        let previous = self.vertical_mode.replace(Some(mode));
        let laid_out = self.layout_block(
            &transposed,
            logical_cb,
            0.0,
            CollapsedMargin::default(),
            Flow::Root,
        );
        self.vertical_mode.set(previous);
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
