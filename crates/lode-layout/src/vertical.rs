//! Vertical block layout for `writing-mode: vertical-rl | vertical-lr` (CSS Writing Modes 3).
//!
//! A vertical block container stacks its block-level children along the horizontal axis (`vertical-rl`
//! from right to left, `vertical-lr` from left to right). An inline formatting context is still
//! broken into lines by [`crate::inline`] with the container's content height as the available
//! width; each line then becomes one vertical column (a line box whose height is the line's advance
//! and whose width is the line height). Text fragments keep their horizontal glyph advances and are
//! marked by the writing mode at paint time: `sideways` rotates them 90 degrees clockwise,
//! `upright` stands each character unrotated, and `mixed` stands characters in the upright scripts
//! (`lode_text::upright_in_mixed`). The columns are placed from the block-start edge.
//!
//! Sizing: the inline size (`height`) resolves as usual, and `auto` fills the containing block's
//! inline size; the block size (`width`) resolves as usual, and `auto` is the content's block size
//! (the sum of the columns / child margin boxes, clamped by `min-width` / `max-width`). An
//! orthogonal box (a vertical box in a horizontal parent) takes its containing block's block size as
//! its available inline size; when that is indefinite the fallback available size is the viewport's
//! height (CSS Writing Modes 3 §7.3.1), and its block size is the fit-content content size.
//!
//! Deviations (documented): block-axis margins of adjacent siblings collapse (as in horizontal
//! block layout), but parent and first/last child margins do not, and `auto` margins are 0.
//! Percentages for `width` resolve against the containing block's block size (0 when it is
//! indefinite); percentages for margins and padding resolve against the containing block's inline
//! size. Inline-block boxes, floats, tables, flex and grid containers, replaced elements,
//! out-of-flow boxes, text decoration lines, emphasis marks, text shadows, selection highlighting
//! and horizontal block-level descendants are not laid out in vertical modes (horizontal children
//! are laid out in the parent's vertical mode; floats and out-of-flow boxes stay in flow).
//! List markers use the horizontal orientation. Inline element boxes are rotated with their
//! border sides swapped; their `border-radius`, outline and text decorations are not.

use lode_css::{
    BoxSizing, ComputedStyle, LengthPercentageAuto, Overflow, TextOrientation, WritingMode,
};
use lode_text::upright_in_mixed;

use crate::block::{
    BlockLayout, BlockResult, CollapsedMargin, ContainingBlock, Flow, clamp_size, resolve_lp,
    resolve_margin, resolve_size,
};
use crate::box_gen::{BoxContent, BoxNode};
use crate::inline::layout_inline;
use crate::text_system::{MAX_COORD, TextSystem, finite, non_negative};
use crate::{Dimensions, EdgeSizes, LayoutBox, LineBox, Rect, TextFragment};

/// A laid out vertical box in absolute coordinates, with its resolved physical margins.
struct Built {
    layout: LayoutBox,
    margin: EdgeSizes,
}

/// The physical padding, border and margin of `style`; `base` resolves percentages.
fn edges(style: &ComputedStyle, base: f32) -> (EdgeSizes, EdgeSizes, EdgeSizes) {
    let padding = EdgeSizes {
        top: resolve_lp(&style.padding.top, base),
        right: resolve_lp(&style.padding.right, base),
        bottom: resolve_lp(&style.padding.bottom, base),
        left: resolve_lp(&style.padding.left, base),
    };
    let border = EdgeSizes {
        top: non_negative(style.border_width.top),
        right: non_negative(style.border_width.right),
        bottom: non_negative(style.border_width.bottom),
        left: non_negative(style.border_width.left),
    };
    let margin = EdgeSizes {
        top: resolve_margin(&style.margin.top, base).unwrap_or(0.0),
        right: resolve_margin(&style.margin.right, base).unwrap_or(0.0),
        bottom: resolve_margin(&style.margin.bottom, base).unwrap_or(0.0),
        left: resolve_margin(&style.margin.left, base).unwrap_or(0.0),
    };
    (padding, border, margin)
}

fn vertical_edges(e: &EdgeSizes) -> f32 {
    e.top + e.bottom
}

fn block_edges(e: &EdgeSizes) -> f32 {
    e.left + e.right
}

/// A length-percentage size as the content-box size of an inline or block axis: `border-box`
/// sizes lose the padding and border of that axis. `None` is `auto`.
fn content_size(
    v: &LengthPercentageAuto,
    base: Option<f32>,
    edges: f32,
    border_box: bool,
) -> Option<f32> {
    resolve_size(v, base).map(|s| {
        let s = if border_box { s - edges } else { s };
        non_negative(s)
    })
}

/// A min/max content-box limit (`None` when indefinite: 0 for a min, unlimited for a max).
fn content_limit(
    v: &LengthPercentageAuto,
    base: Option<f32>,
    edges: f32,
    border_box: bool,
    min: bool,
) -> f32 {
    let s = match resolve_size(v, base) {
        Some(s) => {
            let s = if border_box { s - edges } else { s };
            non_negative(s)
        }
        None if min => 0.0,
        None => MAX_COORD,
    };
    if min { s } else { s.max(0.0) }
}

/// Entry from the horizontal block flow for a vertical block-level box (an orthogonal box in a
/// horizontal parent, or the vertical root). `cb` is the horizontal containing block: its `height`
/// is the available inline size (the viewport height as the fallback when indefinite).
pub(crate) fn layout_vertical_block<'b, T: TextSystem>(
    engine: &BlockLayout<'_, T>,
    b: &'b BoxNode,
    cb: ContainingBlock,
    y: f32,
    incoming: CollapsedMargin,
    _flow: Flow,
) -> Box<BlockResult<'b>> {
    let mode = b.style.writing_mode;
    let inline_avail = non_negative(cb.height.unwrap_or(engine.viewport.height));
    // In a horizontal parent the physical margins of the vertical box resolve against the
    // horizontal containing block's inline size (its width).
    let mt = resolve_margin(&b.style.margin.top, cb.width).unwrap_or(0.0);
    let mb = resolve_margin(&b.style.margin.bottom, cb.width).unwrap_or(0.0);
    let ml = resolve_margin(&b.style.margin.left, cb.width).unwrap_or(0.0);
    let mr = resolve_margin(&b.style.margin.right, cb.width).unwrap_or(0.0);
    let top_set = incoming.join(mt);
    let border_y = finite(y + top_set.resolve());
    let mut built = build(
        engine,
        b,
        cb.x + ml,
        Some(border_y),
        0.0,
        inline_avail,
        Some(cb.width),
        cb.width,
        mode,
    );
    if cb.rtl {
        let bbw = built.layout.dimensions.border_box().width;
        let x = finite(cb.x + cb.width - mr - bbw);
        let dx = finite(x - built.layout.dimensions.border_box().x);
        if dx != 0.0 {
            crate::translate(&mut built.layout, dx, 0.0);
        }
    }
    built.layout.dimensions.margin = EdgeSizes {
        top: mt,
        right: mr,
        bottom: mb,
        left: ml,
    };
    Box::new(BlockResult {
        layout: built.layout,
        baseline: None,
        margin_out: CollapsedMargin::new(mb),
        collapsed_through: false,
        first_baseline: None,
        abs: Vec::new(),
    })
}

/// Lays out the vertical box `b` with its border-box left edge at `border_x`, its border-box top
/// edge at `border_y` when given (otherwise at `inline_origin` plus its top margin), `inline_avail`
/// as the containing block's inline size, `width_base` as the containing block's block size for
/// `width` percentages and `base` for margin/padding percentages.
#[allow(clippy::too_many_arguments)]
fn build<T: TextSystem>(
    engine: &BlockLayout<'_, T>,
    b: &BoxNode,
    border_x: f32,
    border_y: Option<f32>,
    inline_origin: f32,
    inline_avail: f32,
    width_base: Option<f32>,
    base: f32,
    mode: WritingMode,
) -> Built {
    let style = &b.style;
    let border_box = style.box_sizing == BoxSizing::BorderBox;
    let (padding, border, margin) = edges(style, base);
    let pad_v = vertical_edges(&padding);
    let bor_v = vertical_edges(&border);
    let edges_v = pad_v + bor_v;
    let edges_w = block_edges(&padding) + block_edges(&border);

    // The inline size (physical height). `auto` fills the containing block's inline size.
    let min_h = content_limit(
        &style.min_height,
        Some(inline_avail),
        edges_v,
        border_box,
        true,
    );
    let max_h = content_limit(
        &style.max_height,
        Some(inline_avail),
        edges_v,
        border_box,
        false,
    );
    let content_h = match content_size(&style.height, Some(inline_avail), edges_v, border_box) {
        Some(h) => clamp_size(h, (min_h, max_h)),
        None => {
            let h = non_negative(
                inline_avail
                    - margin.top
                    - margin.bottom
                    - padding.top
                    - padding.bottom
                    - border.top
                    - border.bottom,
            );
            clamp_size(h, (min_h, max_h))
        }
    };

    // The block size (physical width): `auto` is the content's block size.
    let min_w = content_limit(&style.min_width, width_base, edges_w, border_box, true);
    let max_w = content_limit(&style.max_width, width_base, edges_w, border_box, false);
    let width_spec = content_size(&style.width, width_base, edges_w, border_box)
        .map(|w| clamp_size(w, (min_w, max_w)));

    let border_top = match border_y {
        Some(y) => finite(y),
        None => finite(inline_origin + margin.top),
    };
    let content_x = finite(border_x + border.left + padding.left);
    let content_y = finite(border_top + border.top + padding.top);

    let mut children = Vec::new();
    let mut lines: Vec<LineBox> = Vec::new();
    let content_w;
    match &b.content {
        BoxContent::Inline(items) => {
            let ellipsis = style.text_overflow == lode_css::TextOverflow::Ellipsis
                && (style.overflow_x != Overflow::Visible
                    || b.kind == crate::BoxKind::AnonymousBlock);
            let (raw, _statics) = layout_inline(
                items,
                style,
                b.first_line.as_deref(),
                ellipsis,
                engine,
                (0.0, 0.0, content_h),
                Some(content_h),
            );
            let block_extent = raw.last().map_or(0.0, |l| finite(l.rect.y + l.rect.height));
            content_w =
                width_spec.unwrap_or_else(|| clamp_size(block_extent.max(0.0), (min_w, max_w)));
            lines = rotate_lines(engine, style, raw, mode, content_x, content_y, content_w);
        }
        BoxContent::Blocks(boxes) => {
            // Lay the vertical children out first; their block-axis positions need the final
            // content width (for `vertical-rl`), so they are placed afterwards.
            let mut placed: Vec<(Built, f32, f32)> = Vec::with_capacity(boxes.len());
            let child_width_base = width_spec;
            for child in boxes {
                let child_mode = if child.style.writing_mode.is_vertical() {
                    child.style.writing_mode
                } else {
                    mode
                };
                let c = build(
                    engine,
                    child,
                    0.0,
                    None,
                    content_y,
                    content_h,
                    child_width_base,
                    content_h,
                    child_mode,
                );
                let (start_m, end_m) = if child_mode == WritingMode::VerticalRl {
                    (c.margin.right, c.margin.left)
                } else {
                    (c.margin.left, c.margin.right)
                };
                placed.push((c, start_m, end_m));
            }
            // Stack the children along the block axis, collapsing adjoining sibling margins.
            let mut offsets = Vec::with_capacity(placed.len());
            let mut cursor = 0.0f32;
            let mut pending = CollapsedMargin::default();
            for (i, (c, start_m, end_m)) in placed.iter().enumerate() {
                let _ = i;
                let top = finite(cursor + pending.join(*start_m).resolve());
                offsets.push(top);
                let bbw = c.layout.dimensions.border_box().width;
                cursor = finite(top + bbw);
                pending = CollapsedMargin::new(*end_m);
            }
            let content_block = finite(cursor + pending.resolve());
            content_w =
                width_spec.unwrap_or_else(|| clamp_size(content_block.max(0.0), (min_w, max_w)));
            for ((c, start_m, end_m), top) in placed.into_iter().zip(offsets) {
                let _ = (start_m, end_m);
                let bbw = c.layout.dimensions.border_box().width;
                let x = match mode {
                    WritingMode::VerticalRl => finite(content_x + content_w - (top + bbw)),
                    _ => finite(content_x + top),
                };
                let mut child = c.layout;
                let dx = finite(x - child.dimensions.border_box().x);
                if dx != 0.0 {
                    crate::translate(&mut child, dx, 0.0);
                }
                children.push(child);
            }
        }
    }

    let layout = LayoutBox {
        kind: b.kind,
        node: b.node,
        order: b.order,
        style: b.style.clone(),
        dimensions: Dimensions {
            content: Rect {
                x: content_x,
                y: content_y,
                width: content_w,
                height: content_h,
            },
            padding,
            border,
            margin,
        },
        children,
        lines: lines.into(),
        marker: None,
        replaced: b.paint_content(),
    };
    Built { layout, margin }
}

/// Turns the horizontal lines from [`layout_inline`] into vertical columns at (`content_x`,
/// `content_y`) in `content_w` wide content, splitting `mixed` fragments by orientation and
/// positioning upright glyphs.
fn rotate_lines<T: TextSystem>(
    engine: &BlockLayout<'_, T>,
    style: &ComputedStyle,
    lines: Vec<LineBox>,
    mode: WritingMode,
    content_x: f32,
    content_y: f32,
    content_w: f32,
) -> Vec<LineBox> {
    let rtl = mode == WritingMode::VerticalRl;
    let mut out = Vec::with_capacity(lines.len());
    for mut line in lines {
        let lx = line.rect.x;
        let ly = line.rect.y;
        let lw = line.rect.width;
        let lh = line.rect.height;
        let phys = if rtl {
            Rect {
                x: finite(content_x + content_w - (ly + lh)),
                y: finite(content_y + lx),
                width: non_negative(lh),
                height: non_negative(lw),
            }
        } else {
            Rect {
                x: finite(content_x + ly),
                y: finite(content_y + lx),
                width: non_negative(lh),
                height: non_negative(lw),
            }
        };
        let baseline = if rtl {
            finite(content_w - line.baseline)
        } else {
            finite(line.baseline)
        };
        let mut fragments = Vec::with_capacity(line.fragments.len());
        for f in line.fragments {
            split_fragment(
                engine,
                style,
                &f,
                mode,
                content_x,
                content_y,
                content_w,
                phys,
                &mut fragments,
            );
        }
        let mut inline_boxes = std::mem::take(&mut line.inline_boxes);
        rotate_inline_boxes(&mut inline_boxes, mode, content_x, content_y, content_w);
        line.rect = phys;
        line.baseline = baseline;
        line.fragments = fragments;
        line.atomics.clear();
        line.inline_boxes = inline_boxes;
        out.push(line);
    }
    out
}

/// Splits `f` into sideways runs and upright glyph runs (one fragment per character cluster)
/// in physical coordinates.
#[allow(clippy::too_many_arguments)]
fn split_fragment<T: TextSystem>(
    engine: &BlockLayout<'_, T>,
    style: &ComputedStyle,
    f: &TextFragment,
    mode: WritingMode,
    content_x: f32,
    content_y: f32,
    content_w: f32,
    column: Rect,
    out: &mut Vec<TextFragment>,
) {
    if f.glyphs.is_empty() {
        return;
    }
    let orientation = style.text_orientation;
    let rtl = mode == WritingMode::VerticalRl;
    let text: &str = f.text.as_ref();
    let upright_of = |g: &lode_text::ShapedGlyph| -> bool {
        match orientation {
            TextOrientation::Upright => true,
            TextOrientation::Sideways => false,
            TextOrientation::Mixed => char_at(text, g.cluster)
                .map(upright_in_mixed)
                .unwrap_or(false),
        }
    };
    // Groups of consecutive glyphs with the same orientation.
    let mut groups: Vec<(bool, usize, usize)> = Vec::new();
    for (i, g) in f.glyphs.iter().enumerate() {
        let up = upright_of(g);
        match groups.last_mut() {
            Some(last) if last.0 == up => last.2 = i + 1,
            _ => groups.push((up, i, i + 1)),
        }
    }
    let mut prefix = 0.0f32;
    for (up, start, end) in groups {
        let glyphs = &f.glyphs[start..end];
        let advance: f32 = glyphs.iter().map(|g| g.x_advance).sum();
        let group_prefix = prefix;
        prefix = finite(prefix + advance);
        let text_start = usize::try_from(glyphs[0].cluster).unwrap_or(0);
        let text_end = f
            .glyphs
            .get(end)
            .and_then(|g| usize::try_from(g.cluster).ok())
            .unwrap_or(text.len());
        let (s, e) = floor_char_boundary(text, text_start, text_end);
        let sub_text: std::sync::Arc<str> = std::sync::Arc::from(&text[s..e]);
        let clean = |mut g: TextFragment| -> TextFragment {
            g.decorations.clear();
            g.shadows.clear();
            g.emphasis = None;
            g.selection = None;
            g.find.clear();
            g.custom = None;
            g
        };
        if up {
            // One fragment per cluster, standing unrotated and centred in the column.
            let mut i = start;
            while i < end {
                let cluster = f.glyphs[i].cluster;
                let mut j = i + 1;
                while j < end && f.glyphs[j].cluster == cluster {
                    j += 1;
                }
                let sub = &f.glyphs[i..j];
                let adv: f32 = sub.iter().map(|g| g.x_advance).sum();
                let c_start = usize::try_from(sub[0].cluster).unwrap_or(0);
                let c_end = f
                    .glyphs
                    .get(j)
                    .and_then(|g| usize::try_from(g.cluster).ok())
                    .unwrap_or(text.len());
                let (cs, ce) = floor_char_boundary(text, c_start, c_end);
                let ctext: std::sync::Arc<str> = std::sync::Arc::from(&text[cs..ce]);
                let m = engine.text.metrics(f.font, f.font_size);
                let pen = finite(group_prefix + c_start_advance(f, start, i));
                let center = finite(column.x + column.width * 0.5);
                let baseline_y =
                    finite(content_y + f.origin.x + pen + (adv + m.ascent - m.descent) * 0.5);
                let mut g = clean(f.clone());
                g.text = ctext;
                g.glyphs = std::sync::Arc::from(sub.to_vec());
                g.width = non_negative(adv);
                g.origin = crate::Point {
                    x: finite(center - adv * 0.5 - sub[0].x_offset),
                    y: finite(baseline_y + sub[0].y_offset),
                };
                out.push(g);
                i = j;
            }
        } else {
            let pseudo_x = finite(f.origin.x + group_prefix);
            let origin = if rtl {
                crate::Point {
                    x: finite(content_x + content_w - f.origin.y),
                    y: finite(content_y + pseudo_x),
                }
            } else {
                crate::Point {
                    x: finite(content_x + f.origin.y),
                    y: finite(content_y + pseudo_x),
                }
            };
            let mut g = clean(f.clone());
            g.text = sub_text;
            g.glyphs = std::sync::Arc::from(glyphs.to_vec());
            g.width = non_negative(advance);
            g.origin = origin;
            out.push(g);
        }
    }
}

/// The sum of the advances of the glyphs `start..end` of `f`.
fn c_start_advance(f: &TextFragment, start: usize, end: usize) -> f32 {
    f.glyphs[start..end].iter().map(|g| g.x_advance).sum()
}

fn char_at(text: &str, cluster: u32) -> Option<char> {
    let i = usize::try_from(cluster).ok()?;
    text.get(i..)?.chars().next()
}

/// A byte range clamped to char boundaries of `text` (the glyph clusters map the shaped text).
fn floor_char_boundary(text: &str, start: usize, end: usize) -> (usize, usize) {
    let mut s = start.min(text.len());
    while s > 0 && !text.is_char_boundary(s) {
        s -= 1;
    }
    let mut e = end.clamp(s, text.len());
    while e < text.len() && !text.is_char_boundary(e) {
        e += 1;
    }
    (s, e)
}

/// Rotates inline element fragments with their border sides swapped.
fn rotate_inline_boxes(
    boxes: &mut [crate::InlineBoxFragment],
    mode: WritingMode,
    content_x: f32,
    content_y: f32,
    content_w: f32,
) {
    let rtl = mode == WritingMode::VerticalRl;
    for b in boxes {
        let r = b.rect;
        b.rect = if rtl {
            Rect {
                x: finite(content_x + content_w - (r.y + r.height)),
                y: finite(content_y + r.x),
                width: non_negative(r.height),
                height: non_negative(r.width),
            }
        } else {
            Rect {
                x: finite(content_x + r.y),
                y: finite(content_y + r.x),
                width: non_negative(r.height),
                height: non_negative(r.width),
            }
        };
        let border = b.border;
        let colors = b.border_color;
        let styles = b.border_style;
        if rtl {
            b.border = EdgeSizes {
                top: border.left,
                right: border.top,
                bottom: border.right,
                left: border.bottom,
            };
            b.border_color = lode_css::Edges {
                top: colors.left,
                right: colors.top,
                bottom: colors.right,
                left: colors.bottom,
            };
            b.border_style = lode_css::Edges {
                top: styles.left,
                right: styles.top,
                bottom: styles.right,
                left: styles.bottom,
            };
        } else {
            b.border = EdgeSizes {
                top: border.left,
                right: border.bottom,
                bottom: border.right,
                left: border.top,
            };
            b.border_color = lode_css::Edges {
                top: colors.left,
                right: colors.bottom,
                bottom: colors.right,
                left: colors.top,
            };
            b.border_style = lode_css::Edges {
                top: styles.left,
                right: styles.bottom,
                bottom: styles.right,
                left: styles.top,
            };
        }
    }
}
