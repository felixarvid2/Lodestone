//! Vertical block and inline flow (CSS Writing Modes 4 §3, §5.1 and §7.3): a block container
//! with `writing-mode: vertical-rl | vertical-lr` whose subtree is block boxes, with block-level
//! children (vertical ones or horizontal ones) and inline content (text, inline elements and
//! forced breaks).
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
//! A horizontal box (`writing-mode: horizontal-tb`) inside a vertical one is an orthogonal flow
//! root of its own: a horizontal copy of its subtree is laid out in the horizontal axes as a
//! block formatting context (its own `height: auto` wraps its content and its lines stay
//! horizontal), and the result is placed in the transposed flow by its physical size and
//! margins. Its available inline size for `auto` and percentage `width` is the vertical
//! parent's block content size when that is definite, the initial containing block's width
//! otherwise (the fallback available size of §7.3.1, simplified as above). Its physical
//! top/bottom margins are the inline-axis margins in the parent's flow (`auto` centres a box
//! with a specified height) and its physical left/right margins are its block-axis margins;
//! the parent's block flow stacks it and collapses its margins with its siblings'. A vertical
//! box inside that horizontal one is handled recursively (at most [`MAX_ORTHOGONAL_DEPTH`]
//! nested orthogonal flows; a deeper one is laid out horizontally).
//!
//! Inline content: line boxes are vertical columns stacked along the block axis; the horizontal
//! inline algorithm runs on transposed styles, breaking lines along the physical height and
//! laying the lines out along the physical width. Each line is mapped to a physical column.
//! Text is painted by [`crate::VerticalText`]: rotated 90° clockwise for `text-orientation:
//! sideways` and for `mixed` characters without an upright orientation, and upright per
//! character for `upright` and `mixed` upright characters ([`is_upright`], a small table of the
//! Unicode Vertical_Orientation property's `U` / `Tu` ranges). A glyph advances along the inline
//! axis by its horizontal advance in both orientations (the fonts' vertical metrics are not
//! used), and upright glyphs are centred in the column. `text-decoration` lines are drawn along
//! the vertical line on the line-relative side (CSS Writing Modes 4 §6.4: the over side is the
//! right and the under side the left in both vertical modes, so overlines are on the right and
//! underlines on the left; `text-underline-position: left | right` picks the physical side of
//! the underline, and moves the overline to the under side when it lands on the over side).
//! `text-emphasis` marks are
//! upright beside the characters, on the right unless `text-emphasis-position` says `left`
//! (`over` / `under` apply to horizontal text only). Clamps and overflow markers
//! are placed before transposition. `initial-letter` drop caps on the first line work in the
//! transposed layout too: the cap spans columns along the block axis (to the left in
//! `vertical-rl`, to the right in `vertical-lr`), the following columns are excluded beside it,
//! and the cap is aligned to the first line's baseline and shifted `sink - 1` containing-block
//! line heights toward the block end. The cap's glyph is oriented like ordinary vertical text.
//! `::first-line`, `position: relative` on inline content, selection and find highlights (which
//! stay horizontal) are not supported in vertical inline content: the subtree is then laid out
//! horizontally, as before.
//!
//! `inline-block` boxes on a vertical line are atomic inlines. One with the container's writing
//! mode is laid out in the transposed axes like the line (`width` is its block size, `height` its
//! inline size, its baseline the baseline of its own lines); an orthogonal (horizontal) one is
//! laid out in its own horizontal axes as a formatting context whose width is shrink-to-fit
//! against the fallback available width (the vertical container's block size when definite, the
//! initial containing block's width otherwise) and is placed on the line by its physical height,
//! width and margins, with its block-end margin edge on the line's baseline (like an inline-block
//! without lines in a horizontal line).
//!
//! Floats (`float: left | right | inline-start | inline-end`) of the same writing mode are laid
//! out in the transposed axes: the float sides are line-relative (`left` and `inline-start` the
//! line-left side, the physical top in both vertical modes; `right` and `inline-end` the physical
//! bottom), the floats shorten the vertical lines they intersect and the lines continue beside
//! them; `clear` follows the same sides. Floats inside an `inline-block` work the same. An
//! orthogonal (horizontal) box, a replaced box and the vertical root itself do not float.
//!
//! A block-level box of the other writing mode (a horizontal one, or the other vertical one)
//! is laid out in its own axes; block-level boxes follow the effective `justify-self` in the
//! container's inline axis (`stretch` fills it, another non-auto value or `justify-items` shrinks
//! an auto inline size to fit and places it, with auto margins first and `safe` / `unsafe`
//! overflow per CSS Box Alignment 3 §6.1.1). At the [`MAX_ORTHOGONAL_DEPTH`] nesting cap a child
//! of another writing mode is transposed in the enclosing mode's axes instead of adding a level.
//! A vertical `inline-block` in a horizontal parent uses this module through the atomic-inline
//! path.
//!
//! Not supported (the box is then laid out as a horizontal one, as before): tables,
//! flex, grid, multicol, list items, replaced boxes, nested positioned containers, transformed or
//! size-contained boxes, intrinsic size keywords, an orthogonal (horizontal) child
//! that floats, a vertical box laid out as a flex or grid item, a vertical `<html>` root, a
//! vertical box beside floats, and more than
//! [`MAX_VERTICAL_BOXES`] boxes,
//! [`MAX_VERTICAL_ITEMS`] inline items or [`MAX_VERTICAL_TEXT`] bytes of text in one subtree.
//! A horizontal box inside a vertical one is itself supported only when it has no extra content
//! (replaced boxes, list markers, collapsed table borders) and no out-of-flow boxes in its
//! subtree (a horizontal box that has them is laid out horizontally with its parent). The
//! shrink-to-fit width of a horizontal ancestor does not measure a vertical child (its
//! intrinsic widths are the horizontal ones).

use std::collections::HashMap;

use lode_css::{
    AlignItems, BoxSizing, ComputedStyle, ContainerType, ContentVisibility, Direction, Display,
    Edges, Float, LengthPercentage, LengthPercentageAuto, Position, SharedStyle, SizeKeyword,
    TextOrientation, WritingMode,
};
use lode_dom::{Document, NodeData};
use lode_text::ShapedGlyph;

use crate::block::{
    BlockLayout, BlockResult, CollapsedMargin, ContainingBlock, Flow, content_size, lp_to_lpa,
    resolve_lp, resolve_margin, resolve_size, solve_width,
};
use crate::box_gen::{
    AtomicItem, BoxContent, BoxExtra, BoxNode, FirstLine, InlineItem, MAX_DEPTH, OpenItem,
};
use crate::inline::{PlacedAtomic, atomic_width, place_atomic};
use crate::text_system::{TextSystem, finite, non_negative};
use crate::{BoxKind, EdgeSizes, LayoutBox, LineBox, Point, Rect, translate};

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

/// Style of an inline item that can be transposed (no features that assume
/// horizontal coordinates, or positioning; decorations and emphasis marks are mapped to the
/// physical axes, see [`Mapper::map_line`]).
fn inline_style_ok(s: &ComputedStyle, mode: WritingMode) -> bool {
    s.writing_mode == mode
        && s.position == Position::Static
        && !s.has_transform()
        && s.filter.is_empty()
        && s.backdrop_filter.is_empty()
        && s.perspective.is_none()
        && s.will_change.is_empty()
}

/// Whether one inline item can be laid out in the transposed subtree.
fn eligible_item(
    item: &InlineItem,
    mode: WritingMode,
    doc: &Document,
    b: &mut Budget,
    depth: usize,
) -> bool {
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
            (o.abs.is_none() || depth == 0)
                && o.first_line.is_none()
                && inline_style_ok(&o.style, mode)
        }
        InlineItem::Close | InlineItem::LineBreak(_) => true,
        InlineItem::Atomic(a) => eligible_atomic(&a.node, mode, doc, b, depth),
    }
}

/// Whether an `inline-block` on a line (or in inline content) of the vertical subtree can be
/// laid out: its own box with the container's writing mode or the horizontal one, no replaced
/// content, no features that assume horizontal coordinates, and an eligible subtree.
fn eligible_atomic(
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
    let no_keywords = stretch_only(k);
    let plain = b.kind == BoxKind::InlineBlock
        && s.display == Display::InlineBlock
        && (s.writing_mode == mode || s.writing_mode == WritingMode::HorizontalTb)
        && s.position == Position::Static
        && s.float == Float::None
        && s.column_span == lode_css::ColumnSpan::None
        && !s.has_transform()
        && s.filter.is_empty()
        && s.backdrop_filter.is_empty()
        && s.perspective.is_none()
        && s.will_change.is_empty()
        && s.content_visibility == ContentVisibility::Visible
        && !s.container_type.has_size_query()
        && s.contain.is_none()
        && crate::block::size_containment(s) == (false, false)
        && !s.is_multicol()
        && s.aspect_ratio.is_none()
        && no_keywords
        && matches!(b.extra.as_deref(), None | Some(BoxExtra::Ruby { .. }))
        && b.first_line.is_none()
        && b.inline_relative.is_none()
        && b.abs.is_empty();
    if !plain {
        return false;
    }
    let horizontal = s.writing_mode == WritingMode::HorizontalTb;
    match &b.content {
        BoxContent::Blocks(children) => children.iter().all(|c| {
            if horizontal {
                eligible_orthogonal(c, doc, budget, depth + 1)
            } else {
                eligible(c, mode, doc, budget, depth + 1)
            }
        }),
        BoxContent::Inline(items) => items.iter().all(|i| {
            if horizontal {
                eligible_orthogonal_item(i, doc, budget, depth)
            } else {
                eligible_item(i, mode, doc, budget, depth)
            }
        }),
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
    let no_keywords = stretch_only(k);
    // An anonymous block keeps the inherited default style, whose `display` is `inline`.
    let plain = matches!(
        b.kind,
        BoxKind::Block | BoxKind::AnonymousBlock | BoxKind::InlineBlock
    ) && (matches!(s.display, Display::Block | Display::FlowRoot)
        || b.kind == BoxKind::AnonymousBlock && s.display == Display::Inline
        || b.kind == BoxKind::InlineBlock && s.display == Display::InlineBlock)
        && (s.position == Position::Static || (depth == 0 && s.position == Position::Relative))
        && (s.float == Float::None || s.writing_mode == mode)
        && s.column_span == lode_css::ColumnSpan::None
        && !s.has_transform()
        && s.filter.is_empty()
        && s.backdrop_filter.is_empty()
        && s.perspective.is_none()
        && s.will_change.is_empty()
        && s.content_visibility == ContentVisibility::Visible
        && !s.is_multicol()
        && s.aspect_ratio.is_none()
        && no_keywords
        && (b.extra.is_none()
            || depth == 0 && matches!(b.extra.as_deref(), Some(BoxExtra::Orthogonal)))
        && b.first_line.is_none()
        && b.inline_relative.is_none()
        && (b.abs.is_empty() || (depth == 0 && b.abs.len() <= MAX_VERTICAL_BOXES));
    if !plain {
        return false;
    }
    // A box of another writing mode inside a vertical one is an orthogonal flow root of its
    // own: laid out in its own axes and placed in the transposed flow by its physical size
    // and margins. A horizontal box inside a vertical one is cloned as is; the other vertical
    // writing mode is itself a vertical subtree.
    if s.writing_mode != mode {
        if s.writing_mode == WritingMode::HorizontalTb {
            return match &b.content {
                BoxContent::Blocks(children) => children
                    .iter()
                    .all(|c| eligible_orthogonal(c, doc, budget, depth + 1)),
                BoxContent::Inline(items) => items
                    .iter()
                    .all(|i| eligible_orthogonal_item(i, doc, budget, depth)),
            };
        }
        let own = s.writing_mode;
        return match &b.content {
            BoxContent::Blocks(children) => children
                .iter()
                .all(|c| eligible(c, own, doc, budget, depth + 1)),
            BoxContent::Inline(items) => items
                .iter()
                .all(|i| eligible_item(i, own, doc, budget, depth)),
        };
    }
    match &b.content {
        BoxContent::Blocks(children) => children
            .iter()
            .all(|c| eligible(c, mode, doc, budget, depth + 1)),
        BoxContent::Inline(items) => items
            .iter()
            .all(|i| eligible_item(i, mode, doc, budget, depth)),
    }
}

/// Whether the subtree of a horizontal box inside a vertical one can be cloned and laid out
/// in the horizontal axes: no out-of-flow boxes (which borrow the box tree) and no extra
/// content (replaced boxes, markers or collapsed borders).
fn eligible_orthogonal(b: &BoxNode, doc: &Document, budget: &mut Budget, depth: usize) -> bool {
    budget.boxes += 1;
    if budget.boxes > MAX_VERTICAL_BOXES || depth > MAX_DEPTH {
        return false;
    }
    if b.extra.is_some() || !b.abs.is_empty() {
        return false;
    }
    match &b.content {
        BoxContent::Blocks(children) => children
            .iter()
            .all(|c| eligible_orthogonal(c, doc, budget, depth + 1)),
        BoxContent::Inline(items) => items
            .iter()
            .all(|i| eligible_orthogonal_item(i, doc, budget, depth)),
    }
}

/// Whether one inline item of a horizontal box inside a vertical one can be cloned.
fn eligible_orthogonal_item(
    item: &InlineItem,
    doc: &Document,
    budget: &mut Budget,
    depth: usize,
) -> bool {
    budget.items = budget.items.saturating_add(1);
    if budget.items > MAX_VERTICAL_ITEMS {
        return false;
    }
    match item {
        InlineItem::Text {
            node, generated, ..
        } => {
            let len = match generated.as_deref() {
                Some(g) => g.len(),
                None => match doc.data(*node) {
                    NodeData::Text(t) => t.len(),
                    _ => return false,
                },
            };
            b_text(budget, len)
        }
        InlineItem::Open(o) => o.abs.is_none(),
        InlineItem::Close | InlineItem::LineBreak(_) => true,
        InlineItem::Atomic(a) => eligible_orthogonal(&a.node, doc, budget, depth),
    }
}

/// Charges `len` bytes to the text budget.
fn b_text(budget: &mut Budget, len: usize) -> bool {
    budget.text = budget.text.saturating_add(len);
    budget.text <= MAX_VERTICAL_TEXT
}

/// Whether `k` only holds `stretch` / `stretch()` keywords (and no intrinsic keyword): vertical
/// subtrees lay out in transposed axes, so their physical size keywords are mapped through the
/// writing mode (see [`transposed_style`]); the other keywords still fall back to horizontal
/// layout.
fn stretch_only(k: &lode_css::SizeKeywords) -> bool {
    [
        &k.width,
        &k.min_width,
        &k.max_width,
        &k.height,
        &k.min_height,
        &k.max_height,
    ]
    .iter()
    .all(|k| {
        matches!(
            k,
            SizeKeyword::None | SizeKeyword::Stretch | SizeKeyword::StretchLp(_)
        )
    })
}

/// The size value of a stretch keyword on a vertical root's physical axis, in the property's
/// `box_sizing` terms: the argument (a percentage of `base`), or `base` for `stretch`, less
/// `margins` and `edges` (floored at zero). `None` for a non-stretch keyword or an indefinite
/// base.
fn root_stretch_value(
    kw: &SizeKeyword,
    base: Option<f32>,
    margins: f32,
    edges: f32,
    sizing: BoxSizing,
) -> Option<LengthPercentageAuto> {
    let size = match *kw {
        SizeKeyword::Stretch => base?,
        SizeKeyword::StretchLp(ref l) => {
            content_size(&lp_to_lpa(l), base, 0.0, BoxSizing::ContentBox)?
        }
        _ => return None,
    };
    let content = non_negative(finite(size - margins - edges));
    let border = finite(content + edges);
    Some(LengthPercentageAuto::Px(match sizing {
        BoxSizing::ContentBox => content,
        BoxSizing::BorderBox => border,
    }))
}

/// The root's size resolution bases: the containing block's inline size (percentage margins and
/// padding), its definite inline size for the root's own inline size (the fallback available
/// size included), and its physical width when definite (percentage widths).
#[derive(Copy, Clone)]
struct RootBasis {
    inline_base: f32,
    available: f32,
    block_base: Option<f32>,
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
    (s.overflow_x, s.overflow_y) = (src.overflow_y, src.overflow_x);
    // Keep logical trim-start/end. The horizontal pass trims its block
    // dimension before the inverse mapping turns that dimension into width.
    // `text-emphasis-position`'s `left` / `right` pick the physical side in vertical text; in
    // the transposed frame the physical left is the `under` (bottom) side and the right the
    // `over` (top) side. `over` / `under` are for horizontal text only.
    s.text_emphasis_position.under = src.text_emphasis_position.left;
    s.padding = to_logical(&src.padding, mode);
    s.border_width = to_logical(&src.border_width, mode);
    s.border_style = to_logical(&src.border_style, mode);
    s.border_color = to_logical(&src.border_color, mode);
    // The physical size keywords map to the logical axes through the writing mode: width and
    // height swap (and the minimums and maximums with them), so `stretch` on the block or inline
    // axis of a vertical box resolves in the axis it names.
    let kw = &src.size_keywords;
    let swapped = lode_css::SizeKeywords {
        width: kw.height.clone(),
        min_width: kw.min_height.clone(),
        max_width: kw.max_height.clone(),
        height: kw.width.clone(),
        min_height: kw.min_width.clone(),
        max_height: kw.max_width.clone(),
    };
    match root {
        None => {
            s.margin = to_logical(&src.margin, mode);
            s.width = src.height.clone();
            s.height = src.width.clone();
            s.min_width = src.min_height.clone();
            s.min_height = src.min_width.clone();
            s.max_width = src.max_height.clone();
            s.max_height = src.max_width.clone();
            s.size_keywords = swapped.into();
        }
        Some(r) => {
            let m = |v: &LengthPercentageAuto| {
                LengthPercentageAuto::Px(resolve_margin(v, r.inline_base).unwrap_or(0.0))
            };
            s.margin = Edges {
                top: LengthPercentageAuto::Px(0.0),
                bottom: LengthPercentageAuto::Px(0.0),
                left: m(&src.margin.top),
                right: m(&src.margin.bottom),
            };
            // Padding percentages use the containing block's inline size, not the transposed
            // inline size.
            let pad = Edges {
                top: LengthPercentage::Px(resolve_lp(&src.padding.top, r.inline_base)),
                bottom: LengthPercentage::Px(resolve_lp(&src.padding.bottom, r.inline_base)),
                left: LengthPercentage::Px(resolve_lp(&src.padding.left, r.inline_base)),
                right: LengthPercentage::Px(resolve_lp(&src.padding.right, r.inline_base)),
            };
            s.padding = to_logical(&pad, mode);
            // Margins and edges of the root's physical axes, resolved against the containing
            // block's inline size (percentage margins and padding use the inline size).
            let m_lr = resolve_margin(&src.margin.left, r.inline_base).unwrap_or(0.0)
                + resolve_margin(&src.margin.right, r.inline_base).unwrap_or(0.0);
            let m_tb = resolve_margin(&src.margin.top, r.inline_base).unwrap_or(0.0)
                + resolve_margin(&src.margin.bottom, r.inline_base).unwrap_or(0.0);
            let edges = |a: &LengthPercentage, b: &LengthPercentage, ba: f32, bb: f32| {
                resolve_lp(a, r.inline_base)
                    + resolve_lp(b, r.inline_base)
                    + non_negative(ba)
                    + non_negative(bb)
            };
            let edges_lr = edges(
                &src.padding.left,
                &src.padding.right,
                src.border_width.left,
                src.border_width.right,
            );
            let edges_tb = edges(
                &src.padding.top,
                &src.padding.bottom,
                src.border_width.top,
                src.border_width.bottom,
            );
            // A stretch keyword on the physical axes is resolved here: the logical axes pull
            // their margins and edges from the transposed style, which does not carry the
            // root's physical block margins (`left` / `right`).
            let width_value = |kw: &SizeKeyword, lp: &LengthPercentageAuto| {
                root_stretch_value(kw, r.block_base, m_lr, edges_lr, src.box_sizing)
                    .unwrap_or_else(|| px(lp, r.block_base))
            };
            let height_value = |kw: &SizeKeyword, lp: &LengthPercentageAuto| {
                root_stretch_value(kw, Some(r.available), m_tb, edges_tb, src.box_sizing)
                    .unwrap_or_else(|| px(lp, Some(r.available)))
            };
            s.height = width_value(&kw.width, &src.width);
            s.min_height = width_value(&kw.min_width, &src.min_width);
            s.max_height = width_value(&kw.max_width, &src.max_width);
            s.width = height_value(&kw.height, &src.height);
            s.min_width = height_value(&kw.min_height, &src.min_height);
            s.max_width = height_value(&kw.max_height, &src.max_height);
            s.size_keywords = Default::default();
        }
    }
    SharedStyle::new(s)
}

/// The transposed copy of one inline item.
fn transpose_item(
    item: &InlineItem,
    mode: WritingMode,
    allow_orthogonal: bool,
) -> Option<InlineItem> {
    Some(match item {
        InlineItem::Text {
            node,
            style,
            generated,
            marker,
            ..
        } => InlineItem::Text {
            node: *node,
            style: transposed_style(style, mode, None),
            generated: generated.clone(),
            first_line: None,
            option_selected: false,
            marker: *marker,
        },
        InlineItem::Open(o) => InlineItem::Open(Box::new(OpenItem {
            node: o.node,
            style: transposed_style(&o.style, mode, None),
            alpha: o.alpha,
            first_line: None,
            abs: None,
        })),
        InlineItem::Close => InlineItem::Close,
        InlineItem::LineBreak(c) => InlineItem::LineBreak(*c),
        InlineItem::Atomic(a) => {
            let node = if allow_orthogonal && a.node.style.writing_mode == WritingMode::HorizontalTb
            {
                // An orthogonal (horizontal) inline-block: it is laid out in its own horizontal
                // axes and placed into the transposed flow by its physical size (see
                // `layout_orthogonal_atomic`); the transposed copy keeps the physical subtree
                // and is marked like an orthogonal block child.
                clone_physical(&a.node, true)?
            } else {
                transpose(&a.node, mode, None, allow_orthogonal)?
            };
            InlineItem::Atomic(Box::new(AtomicItem {
                node,
                wrap: a.wrap,
                intrinsic: std::cell::Cell::new(a.intrinsic.get()),
            }))
        }
    })
}

/// The transposed copy of the subtree of `b` (checked by [`eligible`], so depth is bounded).
/// When `allow_orthogonal` is false (at the nesting cap) a box of another writing mode is
/// transposed in the enclosing mode's axes instead of being marked as an orthogonal child,
/// so the subtree still lays out without another transposed level.
fn transpose(
    b: &BoxNode,
    mode: WritingMode,
    root: Option<RootBasis>,
    allow_orthogonal: bool,
) -> Option<BoxNode> {
    let orthogonal = b.style.writing_mode != mode;
    if orthogonal {
        if root.is_some() {
            return None;
        }
        if allow_orthogonal {
            return clone_physical(b, true);
        }
    }
    let content = match &b.content {
        BoxContent::Blocks(children) => {
            let mut out = Vec::with_capacity(children.len());
            for c in children {
                out.push(transpose(c, mode, None, allow_orthogonal)?);
            }
            BoxContent::Blocks(out)
        }
        BoxContent::Inline(items) => {
            let mut out = Vec::with_capacity(items.len());
            // The empty open/close pair for an out-of-flow child must
            // not generate a column of its own. Its physical position is
            // resolved after mapping.
            let mut input = items.iter();
            while let Some(i) = input.next() {
                if matches!(i,InlineItem::Open(o) if o.abs.is_some()) {
                    if !matches!(input.next(), Some(InlineItem::Close)) {
                        return None;
                    }
                    continue;
                }
                out.push(transpose_item(i, mode, allow_orthogonal)?);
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
        extra: match b.extra.as_deref() {
            Some(BoxExtra::Ruby { annotation, align }) => Some(Box::new(BoxExtra::Ruby {
                annotation: *annotation,
                align: *align,
            })),
            _ => None,
        },
        abs: Vec::new(),
        inline_relative: None,
        whole: Default::default(),
        mark: Default::default(),
        first_line: None,
    })
}

/// The horizontal copy of the subtree of `b`, with its physical styles: `mark` marks the
/// root as an orthogonal box in the transposed flow (checked by [`eligible_orthogonal`]).
fn clone_physical(b: &BoxNode, mark: bool) -> Option<BoxNode> {
    let content = match &b.content {
        BoxContent::Blocks(children) => {
            let mut out = Vec::with_capacity(children.len());
            for c in children {
                out.push(clone_physical(c, false)?);
            }
            BoxContent::Blocks(out)
        }
        BoxContent::Inline(items) => {
            let mut out = Vec::with_capacity(items.len());
            for i in items {
                out.push(clone_physical_item(i)?);
            }
            BoxContent::Inline(out)
        }
    };
    Some(BoxNode {
        whole: Default::default(),
        mark: Default::default(),
        kind: b.kind,
        node: b.node,
        order: b.order,
        style: b.style.clone(),
        content,
        extra: mark.then(|| Box::new(BoxExtra::Orthogonal)),
        abs: Vec::new(),
        inline_relative: b
            .inline_relative
            .as_ref()
            .map(|e| e.to_vec().into_boxed_slice()),
        first_line: b.first_line.as_ref().map(|f| {
            Box::new(FirstLine {
                node: f.node,
                style: f.style.clone(),
            })
        }),
    })
}

/// The horizontal copy of one inline item (checked by [`eligible_orthogonal_item`]).
fn clone_physical_item(item: &InlineItem) -> Option<InlineItem> {
    Some(match item {
        InlineItem::Text {
            node,
            style,
            generated,
            first_line,
            option_selected,
            marker,
        } => InlineItem::Text {
            node: *node,
            style: style.clone(),
            generated: generated.clone(),
            first_line: first_line.clone(),
            option_selected: *option_selected,
            marker: *marker,
        },
        InlineItem::Open(o) => InlineItem::Open(Box::new(OpenItem {
            node: o.node,
            style: o.style.clone(),
            alpha: o.alpha,
            first_line: o.first_line.clone(),
            abs: o.abs,
        })),
        InlineItem::Close => InlineItem::Close,
        InlineItem::LineBreak(c) => InlineItem::LineBreak(*c),
        InlineItem::Atomic(a) => InlineItem::Atomic(Box::new(AtomicItem {
            node: clone_physical(&a.node, false)?,
            wrap: a.wrap,
            intrinsic: std::cell::Cell::new(a.intrinsic.get()),
        })),
    })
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
    /// The horizontal boxes' physical layouts, by the address of their transposed box.
    orthogonal: HashMap<usize, LayoutBox>,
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
    /// `vertical-lr` the column order stays left to right). The atomic inline boxes on the line
    /// are mapped separately (see [`Mapper::map`]).
    fn map_line(&self, line: &mut LineBox, orientation: TextOrientation) -> bool {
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
            // Decorations: a transposed horizontal segment becomes a physical vertical one.
            // `x` stays the offset along the line from the fragment origin; `y` becomes the
            // absolute physical x of the line's left edge (the same transposed y mapped like
            // the baseline), `width` the length along the line and `thickness` its width.
            for d in &mut f.decorations {
                d.y = finite(left + slot - (d.y + d.thickness - logical.y));
            }
            // Emphasis marks: the transposed mark band centre becomes the column centre
            // (`x`) and the transposed start of the first mark the physical start (`y`); the
            // glyph advances are already upright slots for the vertical run.
            if let Some(m) = &mut f.emphasis {
                m.origin = Point {
                    x: finite(left + slot - (m.origin.x - logical.y)),
                    y: finite(self.origin_y + m.origin.y - self.root_x),
                };
            }
            // Markers are created after inline shaping and have no orientation yet.
            let center = finite(left + slot / 2.);
            if let Some(v) = &mut f.vertical {
                v.center = center;
            } else {
                f.vertical = Some(crate::VerticalText {
                    upright: upright_glyphs(&f.text, &f.glyphs, orientation),
                    center,
                    combined: None,
                    combined_cell: (0.0, 0.0),
                });
            }
        }
        for ib in &mut line.inline_boxes {
            ib.rect = self.map_rect(ib.rect);
            ib.border = to_physical(ib.border, self.mode);
            if let Some(look) = &mut ib.look {
                look.padding = to_physical(look.padding, self.mode);
                look.slice = None;
            }
        }
        true
    }

    /// Places the horizontal box `tr` in physical coordinates, replacing its placeholder
    /// `l` with the physical layout made in its own axes; `orig` is the box in the real tree.
    fn map_orthogonal(&mut self, l: &mut LayoutBox, orig: &BoxNode, tr: &BoxNode) -> bool {
        let key = std::ptr::from_ref(tr) as usize;
        let Some(mut phys) = self.orthogonal.remove(&key) else {
            return false;
        };
        let target = self.map_rect(l.dimensions.border_box());
        let local = phys.dimensions.border_box();
        translate(
            &mut phys,
            finite(target.x - local.x),
            finite(target.y - local.y),
        );
        phys.dimensions.margin = to_physical(l.dimensions.margin, self.mode);
        phys.style = orig.style.clone();
        *l = phys;
        true
    }

    /// Maps `l` and its descendants in place, restoring the styles of `orig`; `tr` is the
    /// node of the transposed copy. False when the layout does not have the shape of the
    /// box tree.
    fn map(&mut self, l: &mut LayoutBox, orig: &BoxNode, tr: &BoxNode) -> bool {
        if matches!(tr.extra.as_deref(), Some(BoxExtra::Orthogonal)) {
            return self.map_orthogonal(l, orig, tr);
        }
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
                let BoxContent::Blocks(tchildren) = &tr.content else {
                    return false;
                };
                l.children.len() == children.len()
                    && children.len() == tchildren.len()
                    && l.children
                        .iter_mut()
                        .zip(children)
                        .zip(tchildren)
                        .all(|((child, node), tnode)| self.map(child, node, tnode))
            }
            BoxContent::Inline(items) => {
                let BoxContent::Inline(titems) = &tr.content else {
                    return false;
                };
                if !l.children.is_empty() {
                    return false;
                }
                let orig_atomics = atomic_nodes(items);
                let tr_atomics = atomic_nodes(titems);
                let mut k = 0;
                for line in &mut l.lines {
                    for ai in &mut line.atomics {
                        let (Some(o), Some(t)) = (orig_atomics.get(k), tr_atomics.get(k)) else {
                            return false;
                        };
                        k += 1;
                        if !self.map(&mut ai.layout, o, t) {
                            return false;
                        }
                    }
                    if !self.map_line(line, orig.style.text_orientation) {
                        return false;
                    }
                }
                k == orig_atomics.len() && k == tr_atomics.len()
            }
        }
    }
}

/// The `inline-block` nodes of an inline item list, in item order.
fn atomic_nodes(items: &[InlineItem]) -> Vec<&BoxNode> {
    items
        .iter()
        .filter_map(|i| match i {
            InlineItem::Atomic(a) => Some(&a.node),
            _ => None,
        })
        .collect()
}

/// Most nested orthogonal flows laid out in one another (each level transposes its subtree).
pub(crate) const MAX_ORTHOGONAL_DEPTH: u32 = 8;

/// Resolved physical edges (padding or border sizes) to the logical edges of a vertical box.
fn sizes_to_logical(e: EdgeSizes, mode: WritingMode) -> Edges<f32> {
    let (start, end) = if mode == WritingMode::VerticalRl {
        (e.right, e.left)
    } else {
        (e.left, e.right)
    };
    Edges {
        top: start,
        bottom: end,
        left: e.top,
        right: e.bottom,
    }
}

impl<T: TextSystem> BlockLayout<'_, T> {
    /// Lays out a box `b` of another writing mode inside a vertical block container (see the
    /// module comment): in its own axes as a formatting context, and places the result into
    /// the transposed flow `cb` by its physical size and margins.
    pub(crate) fn layout_orthogonal<'b>(
        &self,
        b: &'b BoxNode,
        mode: WritingMode,
        cb: ContainingBlock,
        y: f32,
        incoming: CollapsedMargin,
    ) -> Option<Box<BlockResult<'b>>> {
        if self.vertical_depth.get() >= MAX_ORTHOGONAL_DEPTH {
            return None;
        }
        if b.style.writing_mode != WritingMode::HorizontalTb {
            return self.layout_orthogonal_vertical(b, mode, cb, y, incoming);
        }
        let available = non_negative(cb.height.unwrap_or(self.icb_width));
        let phys_cb = ContainingBlock {
            x: 0.0,
            width: available,
            height: Some(non_negative(cb.width)),
            rtl: false,
            justify_items: AlignItems::Stretch,
            trim_start: false,
            trim_end: false,
        };
        // `justify-self: stretch` stretches an auto block size in the container's inline axis
        // (here the physical height) to fill the room its margins leave (CSS Box Alignment 3
        // §6.1.1). Auto margins take precedence over the alignment.
        let height_auto = matches!(b.style.height, LengthPercentageAuto::Auto)
            && b.style.size_keywords.height == SizeKeyword::None;
        let margins_auto = matches!(b.style.margin.top, LengthPercentageAuto::Auto)
            || matches!(b.style.margin.bottom, LengthPercentageAuto::Auto);
        let forced =
            (height_auto && !margins_auto && b.style.justify_self == Some(AlignItems::Stretch))
                .then(|| {
                    let mt = resolve_margin(&b.style.margin.top, phys_cb.width).unwrap_or(0.0);
                    let mb = resolve_margin(&b.style.margin.bottom, phys_cb.width).unwrap_or(0.0);
                    let target = non_negative(cb.width - mt - mb);
                    let vedges = resolve_lp(&b.style.padding.top, phys_cb.width)
                        + resolve_lp(&b.style.padding.bottom, phys_cb.width)
                        + non_negative(b.style.border_width.top)
                        + non_negative(b.style.border_width.bottom);
                    let mut s = (*b.style).clone();
                    s.height = LengthPercentageAuto::Px(if s.box_sizing == BoxSizing::BorderBox {
                        target
                    } else {
                        non_negative(target - vedges)
                    });
                    s.size_keywords.height = SizeKeyword::None;
                    SharedStyle::new(s)
                });
        let previous = self.vertical_mode.replace(None);
        if let Some(style) = &forced {
            let key = b as *const BoxNode as usize;
            self.style_overrides.borrow_mut().push((key, style.clone()));
        }
        let phys = self.layout_block(b, phys_cb, 0.0, CollapsedMargin::default(), Flow::Root);
        if forced.is_some() {
            self.style_overrides.borrow_mut().pop();
        }
        self.vertical_mode.set(previous);
        if !phys.abs.is_empty() {
            return None;
        }
        let phys_layout = phys.layout;

        // A leaf in the transposed flow with the physical box's size and edges.
        let mut s = (*b.style).clone();
        s.display = Display::Block;
        s.writing_mode = WritingMode::HorizontalTb;
        s.direction = Direction::Ltr;
        s.position = Position::Static;
        s.float = Float::None;
        s.column_span = lode_css::ColumnSpan::None;
        s.box_sizing = BoxSizing::ContentBox;
        s.width = LengthPercentageAuto::Px(non_negative(phys_layout.dimensions.content.height));
        s.height = LengthPercentageAuto::Px(non_negative(phys_layout.dimensions.content.width));
        s.min_width = LengthPercentageAuto::Auto;
        s.max_width = LengthPercentageAuto::Auto;
        s.min_height = LengthPercentageAuto::Auto;
        s.max_height = LengthPercentageAuto::Auto;
        s.size_keywords = Default::default();
        s.aspect_ratio = None;
        s.line_clamp = None;
        s.line_clamp_auto = false;
        s.text_overflow = Default::default();
        s.content_visibility = ContentVisibility::Visible;
        s.container_type = ContainerType::Normal;
        s.contain = lode_css::Contain::NONE;
        let padding = sizes_to_logical(phys_layout.dimensions.padding, mode);
        s.padding = Edges {
            top: LengthPercentage::Px(padding.top),
            bottom: LengthPercentage::Px(padding.bottom),
            left: LengthPercentage::Px(padding.left),
            right: LengthPercentage::Px(padding.right),
        };
        let border = sizes_to_logical(phys_layout.dimensions.border, mode);
        s.border_width = Edges {
            top: non_negative(border.top),
            bottom: non_negative(border.bottom),
            left: non_negative(border.left),
            right: non_negative(border.right),
        };
        s.margin = to_logical(&b.style.margin, mode);
        let synthetic = BoxNode {
            kind: b.kind,
            node: b.node,
            order: b.order,
            style: SharedStyle::new(s),
            content: BoxContent::Blocks(Vec::new()),
            extra: None,
            abs: Vec::new(),
            inline_relative: None,
            whole: Default::default(),
            mark: Default::default(),
            first_line: None,
        };
        let mut laid = *self.layout_block(&synthetic, cb, y, incoming, Flow::Root);
        laid.layout.style = b.style.clone();
        let key = std::ptr::from_ref(b) as usize;
        let mut stack = self.vertical_orthogonal.borrow_mut();
        let top = stack.last_mut()?;
        top.insert(key, phys_layout);
        drop(stack);
        Some(Box::new(BlockResult {
            layout: laid.layout,
            baseline: laid.baseline,
            margin_out: laid.margin_out,
            collapsed_through: laid.collapsed_through,
            first_baseline: laid.first_baseline,
            last_baseline: laid.last_baseline,
            abs: Vec::new(),
        }))
    }

    /// Lays out a vertical box `b` of the other vertical writing mode inside a vertical block
    /// container: in its own vertical axes, and places it into the transposed flow `cb` by its
    /// physical size and margins. Like [`Self::layout_orthogonal`], a non-stretch `justify-self`
    /// makes an auto inline size fit its content, while `stretch` fills the container's inline
    /// size.
    #[inline(never)]
    fn layout_orthogonal_vertical<'b>(
        &self,
        b: &'b BoxNode,
        parent_mode: WritingMode,
        cb: ContainingBlock,
        y: f32,
        incoming: CollapsedMargin,
    ) -> Option<Box<BlockResult<'b>>> {
        let mode = b.style.writing_mode;
        let mut budget = Budget {
            boxes: 0,
            items: 0,
            text: 0,
        };
        if !eligible(b, mode, self.doc, &mut budget, 0) {
            return None;
        }
        let inline_base = cb.width;
        let basis = RootBasis {
            inline_base,
            available: inline_base,
            block_base: cb.height,
        };
        let height_auto = matches!(b.style.height, LengthPercentageAuto::Auto)
            && b.style.size_keywords.height == SizeKeyword::None;
        let align = crate::block::block_justify(&b.style, cb);
        let forced_inline = if height_auto && align != AlignItems::Stretch {
            let intr = self.vertical_inline_intrinsic(b)?;
            let edges = resolve_lp(&b.style.padding.top, inline_base)
                + resolve_lp(&b.style.padding.bottom, inline_base)
                + non_negative(b.style.border_width.top)
                + non_negative(b.style.border_width.bottom);
            let mt = resolve_margin(&b.style.margin.top, inline_base).unwrap_or(0.0);
            let mb = resolve_margin(&b.style.margin.bottom, inline_base).unwrap_or(0.0);
            let avail = non_negative(inline_base - edges - mt - mb);
            Some(intr.max.min(intr.min.max(avail)))
        } else {
            None
        };
        let allow_orthogonal = self.vertical_depth.get() + 1 < MAX_ORTHOGONAL_DEPTH;
        let mut transposed = transpose(b, mode, Some(basis), allow_orthogonal)?;
        if let Some(fit) = forced_inline {
            set_forced_inline(&mut transposed.style, fit, basis.inline_base);
        }
        let phys_layout =
            self.layout_vertical_transposed(b, mode, transposed, basis, cb.rtl, cb.justify_items)?;
        let mut s = (*b.style).clone();
        s.display = Display::Block;
        s.writing_mode = WritingMode::HorizontalTb;
        s.direction = b.style.direction;
        s.position = Position::Static;
        s.float = Float::None;
        s.column_span = lode_css::ColumnSpan::None;
        s.box_sizing = BoxSizing::ContentBox;
        s.width = LengthPercentageAuto::Px(non_negative(phys_layout.dimensions.content.height));
        s.height = LengthPercentageAuto::Px(non_negative(phys_layout.dimensions.content.width));
        s.min_width = LengthPercentageAuto::Auto;
        s.max_width = LengthPercentageAuto::Auto;
        s.min_height = LengthPercentageAuto::Auto;
        s.max_height = LengthPercentageAuto::Auto;
        s.size_keywords = Default::default();
        s.aspect_ratio = None;
        s.line_clamp = None;
        s.line_clamp_auto = false;
        s.text_overflow = Default::default();
        s.content_visibility = ContentVisibility::Visible;
        s.container_type = ContainerType::Normal;
        s.contain = lode_css::Contain::NONE;
        let padding = sizes_to_logical(phys_layout.dimensions.padding, parent_mode);
        s.padding = Edges {
            top: LengthPercentage::Px(padding.top),
            bottom: LengthPercentage::Px(padding.bottom),
            left: LengthPercentage::Px(padding.left),
            right: LengthPercentage::Px(padding.right),
        };
        let border = sizes_to_logical(phys_layout.dimensions.border, parent_mode);
        s.border_width = Edges {
            top: non_negative(border.top),
            bottom: non_negative(border.bottom),
            left: non_negative(border.left),
            right: non_negative(border.right),
        };
        s.margin = to_logical(&b.style.margin, parent_mode);
        let synthetic = BoxNode {
            kind: BoxKind::Block,
            node: b.node,
            order: b.order,
            style: SharedStyle::new(s),
            content: BoxContent::Blocks(Vec::new()),
            extra: None,
            abs: Vec::new(),
            inline_relative: None,
            whole: Default::default(),
            mark: Default::default(),
            first_line: None,
        };
        let mut laid = *self.layout_block(&synthetic, cb, y, incoming, Flow::Root);
        laid.layout.style = b.style.clone();
        let key = std::ptr::from_ref(b) as usize;
        let mut stack = self.vertical_orthogonal.borrow_mut();
        let top = stack.last_mut()?;
        top.insert(key, phys_layout);
        drop(stack);
        Some(Box::new(BlockResult {
            layout: laid.layout,
            baseline: laid.baseline,
            margin_out: laid.margin_out,
            collapsed_through: laid.collapsed_through,
            first_baseline: laid.first_baseline,
            last_baseline: laid.last_baseline,
            abs: Vec::new(),
        }))
    }

    /// Lays out an already transposed vertical copy of `b` and maps the result back to
    /// physical coordinates with the root's border box at (0, 0).
    #[inline(never)]
    fn layout_vertical_transposed(
        &self,
        b: &BoxNode,
        mode: WritingMode,
        transposed: BoxNode,
        basis: RootBasis,
        rtl: bool,
        justify_items: AlignItems,
    ) -> Option<LayoutBox> {
        let logical_cb = ContainingBlock {
            x: 0.0,
            width: basis.available,
            height: basis.block_base,
            rtl,
            justify_items,
            trim_start: false,
            trim_end: false,
        };
        let depth = self.vertical_depth.replace(self.vertical_depth.get() + 1);
        let previous = self.vertical_mode.replace(Some(mode));
        self.vertical_orthogonal.borrow_mut().push(HashMap::new());
        let laid_out = self.layout_block(
            &transposed,
            logical_cb,
            0.0,
            CollapsedMargin::default(),
            Flow::Root,
        );
        let orthogonal = self
            .vertical_orthogonal
            .borrow_mut()
            .pop()
            .unwrap_or_default();
        self.vertical_mode.set(previous);
        self.vertical_depth.set(depth);
        let mut layout = laid_out.layout;
        let root = layout.dimensions.border_box();
        let width = root.height;
        let mut mapper = Mapper {
            mode,
            root_x: root.x,
            width,
            origin_x: 0.0,
            origin_y: 0.0,
            orthogonal,
        };
        if !mapper.map(&mut layout, b, &transposed) {
            return None;
        }
        Some(layout)
    }

    /// Lays out an orthogonal (horizontal) `inline-block` on a line of a vertical block
    /// container (see the module comment): in its own horizontal axes as a formatting context
    /// whose width is shrink-to-fit against the fallback available width (the vertical
    /// container's block size `cb_height` when definite, the initial containing block's width
    /// otherwise), and returns its placeholder on the transposed line by its physical height,
    /// width and margins. The physical layout is kept in `vertical_orthogonal` under the pointer
    /// of the transposed node `a.node`; the mapper puts it in place of the placeholder.
    pub(crate) fn layout_orthogonal_atomic(
        &self,
        a: &AtomicItem,
        cbw: f32,
        cb_height: Option<f32>,
    ) -> Option<Box<PlacedAtomic>> {
        let mode = self.vertical_mode.get()?;
        if self.vertical_depth.get() >= MAX_ORTHOGONAL_DEPTH {
            return None;
        }
        let available = non_negative(cb_height.unwrap_or(self.icb_width));
        let previous = self.vertical_mode.replace(None);
        let width = atomic_width(self, a, available, Some(cbw));
        let phys_cb = ContainingBlock {
            x: 0.0,
            width: available,
            height: Some(non_negative(cbw)),
            rtl: false,
            justify_items: lode_css::AlignItems::Stretch,
            trim_start: false,
            trim_end: false,
        };
        let phys = self.layout_block(
            &a.node,
            phys_cb,
            0.0,
            CollapsedMargin::default(),
            Flow::Atomic {
                width,
                claims: true,
            },
        );
        self.vertical_mode.set(previous);
        let phys_layout = phys.layout;
        let pd = phys_layout.dimensions;
        // The placeholder in the transposed axes: logical width = physical height, logical
        // height = physical width, the edges mapped through the writing mode (as for an
        // orthogonal block child).
        let mut s = (*a.node.style).clone();
        s.writing_mode = WritingMode::HorizontalTb;
        s.direction = Direction::Ltr;
        s.position = Position::Static;
        s.float = Float::None;
        s.column_span = lode_css::ColumnSpan::None;
        s.display = Display::InlineBlock;
        s.box_sizing = BoxSizing::ContentBox;
        s.width = LengthPercentageAuto::Px(non_negative(pd.content.height));
        s.height = LengthPercentageAuto::Px(non_negative(pd.content.width));
        s.min_width = LengthPercentageAuto::Auto;
        s.max_width = LengthPercentageAuto::Auto;
        s.min_height = LengthPercentageAuto::Auto;
        s.max_height = LengthPercentageAuto::Auto;
        s.size_keywords = Default::default();
        s.aspect_ratio = None;
        s.line_clamp = None;
        s.line_clamp_auto = false;
        s.text_overflow = Default::default();
        s.content_visibility = ContentVisibility::Visible;
        s.container_type = ContainerType::Normal;
        s.contain = lode_css::Contain::NONE;
        let pad = sizes_to_logical(pd.padding, mode);
        s.padding = Edges {
            top: LengthPercentage::Px(pad.top),
            bottom: LengthPercentage::Px(pad.bottom),
            left: LengthPercentage::Px(pad.left),
            right: LengthPercentage::Px(pad.right),
        };
        let border = sizes_to_logical(pd.border, mode);
        s.border_width = Edges {
            top: non_negative(border.top),
            bottom: non_negative(border.bottom),
            left: non_negative(border.left),
            right: non_negative(border.right),
        };
        s.margin = to_logical(&a.node.style.margin, mode);
        let synthetic = BoxNode {
            kind: BoxKind::InlineBlock,
            node: a.node.node,
            order: a.node.order,
            style: SharedStyle::new(s),
            content: BoxContent::Blocks(Vec::new()),
            extra: None,
            abs: Vec::new(),
            inline_relative: None,
            whole: Default::default(),
            mark: Default::default(),
            first_line: None,
        };
        let logical_cb = ContainingBlock {
            x: 0.0,
            width: cbw,
            height: cb_height,
            rtl: false,
            justify_items: lode_css::AlignItems::Stretch,
            trim_start: false,
            trim_end: false,
        };
        let placeholder = self.layout_block(
            &synthetic,
            logical_cb,
            0.0,
            CollapsedMargin::default(),
            Flow::Atomic {
                width: non_negative(pd.content.height),
                claims: true,
            },
        );
        let placed = place_atomic(&synthetic.style, placeholder, None);
        let key = std::ptr::from_ref(&a.node) as usize;
        let mut stack = self.vertical_orthogonal.borrow_mut();
        let top = stack.last_mut()?;
        top.insert(key, phys_layout);
        drop(stack);
        Some(placed)
    }

    /// Whether `b` is a vertical box this module can lay out (see [`eligible`]), so an
    /// orthogonal grid item's transposed copy has a meaningful intrinsic inline size.
    pub(crate) fn vertical_item_eligible(&self, b: &BoxNode) -> bool {
        let mode = b.style.writing_mode;
        if !mode.is_vertical() {
            return false;
        }
        let mut budget = Budget {
            boxes: 0,
            items: 0,
            text: 0,
        };
        eligible(b, mode, self.doc, &mut budget, 0)
    }

    /// The min-content and max-content sizes of the inline axis of the vertical box `b` (its
    /// physical height), measured by laying its transposed copy out in the horizontal axes.
    /// Used as the row-axis contribution of an orthogonal grid item. `None` outside a vertical
    /// writing mode or when the subtree cannot be transposed.
    pub(crate) fn vertical_inline_intrinsic(
        &self,
        b: &BoxNode,
    ) -> Option<crate::intrinsic::Intrinsic> {
        let mode = b.style.writing_mode;
        if !mode.is_vertical() {
            return None;
        }
        let transposed = transpose(b, mode, None, true)?;
        Some(self.measure_intrinsic(&transposed, true))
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
        flow: Flow,
    ) -> Option<Box<BlockResult<'b>>> {
        let mode = b.style.writing_mode;
        if b.style.float != Float::None
            || !self.floats.borrow().is_empty()
            || self.vertical_depth.get() >= MAX_ORTHOGONAL_DEPTH
        {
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
        let style = &*b.style;
        let atomic = matches!(flow, Flow::Atomic { .. });
        // The available inline size (CSS Writing Modes 4 §7.3.1): the containing block's height
        // when definite, else the fallback available size, the initial containing block's height.
        // `auto` and percentages of the box's inline size (its `height`, min and max) resolve
        // against it.
        let available = non_negative(cb.height.unwrap_or(self.icb_height));
        let basis = RootBasis {
            inline_base: cb.width,
            available,
            block_base: Some(cb.width),
        };
        let width_auto = matches!(style.width, LengthPercentageAuto::Auto)
            && style.size_keywords.width == SizeKeyword::None;
        let height_auto = matches!(style.height, LengthPercentageAuto::Auto)
            && style.size_keywords.height == SizeKeyword::None;
        let left_opt = resolve_margin(&style.margin.left, cb.width);
        let right_opt = resolve_margin(&style.margin.right, cb.width);
        let top = resolve_margin(&style.margin.top, cb.width).unwrap_or(0.0);
        let bottom = resolve_margin(&style.margin.bottom, cb.width).unwrap_or(0.0);
        let mut forced_inline = None;
        let mut forced_block = None;
        if atomic && height_auto {
            // An inline-block in an orthogonal flow shrink-fits its auto inline size (CSS
            // Writing Modes 4 §7.3.2).
            let intr = self.vertical_inline_intrinsic(b)?;
            let edges = resolve_lp(&style.padding.top, cb.width)
                + resolve_lp(&style.padding.bottom, cb.width)
                + non_negative(style.border_width.top)
                + non_negative(style.border_width.bottom);
            let mt = resolve_margin(&style.margin.top, cb.width).unwrap_or(0.0);
            let mb = resolve_margin(&style.margin.bottom, cb.width).unwrap_or(0.0);
            let avail = non_negative(available - edges - mt - mb);
            forced_inline = Some(intr.max.min(intr.min.max(avail)));
        } else if !atomic && width_auto && style.justify_self == Some(AlignItems::Stretch) {
            // `justify-self: stretch` fills the containing block's inline size with an auto
            // block size (CSS Box Alignment 3 §6.1.1), subtracting the physical side margins
            // (auto ones count as zero when the width is auto).
            let target =
                non_negative(cb.width - left_opt.unwrap_or(0.0) - right_opt.unwrap_or(0.0));
            forced_block = Some(target);
        }
        let allow_orthogonal = self.vertical_depth.get() + 1 < MAX_ORTHOGONAL_DEPTH;
        let mut transposed = transpose(b, mode, Some(basis), allow_orthogonal)?;
        if let Some(fit) = forced_inline {
            set_forced_inline(&mut transposed.style, fit, basis.inline_base);
        }
        if let Some(target) = forced_block {
            set_forced_block(&mut transposed.style, target, basis.inline_base);
        }
        let mut layout =
            self.layout_vertical_transposed(b, mode, transposed, basis, cb.rtl, cb.justify_items)?;

        // The box's own margins: placed by the parent's rules (CSS 2.1 §10.3.3, §8.3.1) and
        // `justify-self` (CSS Box Alignment 3 §6.1.1). Auto margins take precedence over it.
        let block_extent = layout.dimensions.border_box().width;
        let (left, right) = if atomic {
            (left_opt.unwrap_or(0.0), right_opt.unwrap_or(0.0))
        } else if width_auto {
            let (l, r) = (left_opt.unwrap_or(0.0), right_opt.unwrap_or(0.0));
            match (left_opt, right_opt) {
                (Some(ml), Some(mr)) => {
                    if let Some(at) = vertical_justify(style, cb, cb.width - block_extent - ml - mr)
                    {
                        let free = cb.width - block_extent - ml - mr;
                        let before = finite(free * at);
                        (finite(ml + before), finite(mr + free - before))
                    } else {
                        (l, r)
                    }
                }
                _ => (l, r),
            }
        } else {
            let (_, mut l, mut r) = solve_width(
                cb.width,
                0.0,
                Some(block_extent),
                left_opt,
                right_opt,
                cb.rtl,
            );
            if let (Some(ml), Some(mr)) = (left_opt, right_opt)
                && let Some(at) = vertical_justify(style, cb, cb.width - block_extent - ml - mr)
            {
                let free = cb.width - block_extent - ml - mr;
                let before = finite(free * at);
                l = finite(ml + before);
                r = finite(mr + free - before);
            }
            (l, r)
        };
        let border_x = finite(cb.x + left);
        let border_y = finite(y + incoming.join(top).resolve());
        if border_x != 0.0 || border_y != 0.0 {
            crate::translate(&mut layout, border_x, border_y);
        }
        layout.dimensions.margin = EdgeSizes {
            top,
            right,
            bottom,
            left,
        };
        // Insets and the containing block are physical. Resolve the original
        // boxes only after the logical lines have been mapped, so pending
        // descendants can outlive the transposed tree. Fixed boxes continue
        // to the nearest fixed containing block or viewport as usual.
        let abs = if b.abs.is_empty() {
            Vec::new()
        } else {
            let d = self.vertical_depth.get();
            self.vertical_depth.set(d + 1);
            let pending = self.vertical_positioned(b, &mut layout);
            self.vertical_depth.set(d);
            pending
        };
        Some(Box::new(BlockResult {
            layout,
            baseline: None,
            margin_out: CollapsedMargin::new(bottom),
            collapsed_through: false,
            first_baseline: None,
            last_baseline: None,
            abs,
        }))
    }
    #[inline(never)]
    fn vertical_positioned<'b>(
        &self,
        b: &'b BoxNode,
        layout: &mut LayoutBox,
    ) -> Vec<crate::block::PendingAbs<'b>> {
        use crate::block::{ClaimTarget, PendingAbs, StaticAlign};
        let c = layout.dimensions.content;
        let rl = b.style.writing_mode == WritingMode::VerticalRl;
        let rtl = b.style.direction == Direction::Rtl;
        let mut pending = Vec::with_capacity(b.abs.len());
        for a in &b.abs {
            let before = a.anchor.checked_sub(1).and_then(|i| match &b.content {
                BoxContent::Blocks(_) => layout
                    .children
                    .get(i)
                    .map(|child| child.dimensions.margin_box()),
                BoxContent::Inline(_) => layout.lines.last().map(|line| line.rect),
            });
            let x = before.map_or(if rl { c.x + c.width } else { c.x }, |r| {
                if rl { r.x } else { r.x + r.width }
            });
            let y = if rtl { c.y + c.height } else { c.y };
            let mut item = PendingAbs::new(&a.node, x, y);
            item.aligned(StaticAlign {
                rect: Rect {
                    x,
                    y,
                    width: 0.,
                    height: 0.,
                },
                x: if rl { 1. } else { 0. },
                y: if rtl { 1. } else { 0. },
            });
            pending.push(item);
        }
        if b.style.position == Position::Relative {
            self.claim(
                pending,
                layout.dimensions.padding_box(),
                b.node,
                ClaimTarget::Box(layout),
                false,
            )
        } else {
            pending
        }
    }
}

/// Sets the transposed width of a vertical root (its physical inline content size) to `content`
/// px, in the root style's box-sizing terms.
fn set_forced_inline(style: &mut SharedStyle, content: f32, base: f32) {
    let mut s = (**style).clone();
    let edges = resolve_lp(&s.padding.left, base)
        + resolve_lp(&s.padding.right, base)
        + non_negative(s.border_width.left)
        + non_negative(s.border_width.right);
    s.width = LengthPercentageAuto::Px(match s.box_sizing {
        BoxSizing::ContentBox => content,
        BoxSizing::BorderBox => finite(content + edges),
    });
    s.size_keywords.width = SizeKeyword::None;
    *style = SharedStyle::new(s);
}

/// Sets the transposed height of a vertical root (its physical width) to a `target` border-box
/// size, in the root style's box-sizing terms.
fn set_forced_block(style: &mut SharedStyle, target: f32, base: f32) {
    let mut s = (**style).clone();
    let edges = resolve_lp(&s.padding.top, base)
        + resolve_lp(&s.padding.bottom, base)
        + non_negative(s.border_width.top)
        + non_negative(s.border_width.bottom);
    s.height = LengthPercentageAuto::Px(match s.box_sizing {
        BoxSizing::ContentBox => non_negative(target - edges),
        BoxSizing::BorderBox => target,
    });
    s.size_keywords.height = SizeKeyword::None;
    *style = SharedStyle::new(s);
}

/// The physical block-start (or block-end) side of a vertical box in a horizontal containing
/// block, as a fraction of free space from physical left (0) to right (1).
fn vertical_self_side(style: &ComputedStyle, start: bool) -> f32 {
    let at = match style.writing_mode {
        WritingMode::VerticalLr => 0.0,
        WritingMode::VerticalRl => 1.0,
        WritingMode::HorizontalTb => {
            if style.direction == Direction::Rtl {
                1.0
            } else {
                0.0
            }
        }
    };
    if start { at } else { 1.0 - at }
}

/// The physical left-to-right fraction of the free space for a vertical block-level box's
/// effective `justify-self` in a horizontal containing block (CSS Box Alignment 3 §6.1.1), with
/// `safe` overflow falling back to the container's start. `None` when it stretches.
fn vertical_justify(style: &ComputedStyle, cb: ContainingBlock, free: f32) -> Option<f32> {
    let align = style.justify_self.unwrap_or(cb.justify_items);
    if align == AlignItems::Stretch {
        return None;
    }
    // Container start / end as physical fractions.
    let start = if cb.rtl { 1.0 } else { 0.0 };
    let end = 1.0 - start;
    // `safe` alignment falls back to the container's start when the box overflows.
    let safe = |wanted: f32| if free < 0.0 { start } else { wanted };
    Some(match align.with_room(free) {
        AlignItems::AnchorCenter | AlignItems::Center => 0.5,
        AlignItems::SafeCenter => safe(0.5),
        AlignItems::Start
        | AlignItems::FlexStart
        | AlignItems::FlowStart
        | AlignItems::Baseline
        | AlignItems::LastBaseline => start,
        AlignItems::End | AlignItems::FlexEnd | AlignItems::FlowEnd => end,
        AlignItems::SafeEnd | AlignItems::SafeFlexEnd => safe(end),
        AlignItems::SelfStart => vertical_self_side(style, true),
        AlignItems::SelfEnd => vertical_self_side(style, false),
        AlignItems::Left => 0.0,
        AlignItems::Right => 1.0,
        AlignItems::Stretch => return None,
    })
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
