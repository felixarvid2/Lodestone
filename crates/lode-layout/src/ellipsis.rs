//! Ellipsis and strings for a finished line: `text-overflow` (see [`apply_ellipsis`]) and the
//! last line of a clamped block (`line-clamp`, see [`crate::line_clamp`]).

use std::borrow::Cow;
use std::sync::Arc;

use lode_css::{ComputedStyle, TextOverflow, TextOverflowSide};
use lode_dom::NodeId;
use lode_text::{FontId, ShapedGlyph};

use crate::text_system::{TextSystem, finite, non_negative, select_font, used_font_size};
use crate::{AtomicInline, InlineBoxFragment, Point, TextFragment};

/// Tolerance when testing whether content fits on a line.
const FIT_EPSILON: f32 = 1e-3;

/// What [`apply_ellipsis`] needs besides the line: the text system, the block's style and
/// direction, the node a marker on a line without text is attributed to, and `force` (put
/// U+2026 on the line's end edge even if its content fits, for `line-clamp`).
pub(crate) struct Ellipsis<'a, T> {
    pub(crate) text: &'a T,
    pub(crate) style: &'a ComputedStyle,
    pub(crate) rtl: bool,
    pub(crate) forced_marker: Option<&'a TextOverflowSide>,
    pub(crate) fallback: Option<NodeId>,
}

/// One edge's `text-overflow` value.
#[derive(Copy, Clone)]
enum Side<'a> {
    Clip,
    Ellipsis,
    Text(&'a str),
}

impl<'a> Side<'a> {
    fn of(v: &'a TextOverflowSide) -> Side<'a> {
        match v {
            TextOverflowSide::Clip => Side::Clip,
            TextOverflowSide::Ellipsis => Side::Ellipsis,
            TextOverflowSide::String(s) => Side::Text(s),
        }
    }
    /// The text painted at this edge (`None` for `clip`): U+2026 for `ellipsis`, and the
    /// `<string>` with its forced line breaks collapsed (CSS Overflow 4 §4.1, CSS Text 3
    /// §4.1.3).
    fn text(self) -> Option<Cow<'a, str>> {
        match self {
            Side::Clip => None,
            Side::Ellipsis => Some(Cow::Borrowed("\u{2026}")),
            Side::Text(s) => Some(Cow::Owned(collapse_breaks(s))),
        }
    }
}

/// A shaped marker (ellipsis or string) for one edge.
struct Marker {
    text: Arc<str>,
    glyphs: Arc<[ShapedGlyph]>,
    width: f32,
    font: FontId,
    size: f32,
}

/// `text-overflow` (CSS Overflow 3 §5.1, CSS Overflow 4 §4.1): what the edges of a line in a
/// block with `overflow` other than `visible` show where the line overflows its content box.
/// A single value applies only to the inline-end edge (line-right in a left-to-right block,
/// line-left in a right-to-left one); two values give the line-left edge and the line-right
/// edge (left and right in horizontal writing mode, whatever the direction). Each non-`clip`
/// edge hides whole shaping clusters (and atomic inlines that do not fit entirely) from that
/// visual edge until its U+2026 or string fits, then places the marker immediately adjacent
/// to the remaining inline content. Inline element boxes end where the remaining content
/// ends (their edge goes with the removed content); an element after the cut loses its box.
/// If not even the marker fits, it is placed at the line start and clipped. A right-to-left
/// block aligns an overflowing line to its right edge, so its content overflows line-left.
/// Markers use the block’s decorations. Clusters are the shaper's (ligature parts
/// may separate). A marker is a separate bidi paragraph. Linear in the line's glyphs.
pub(crate) fn apply_ellipsis<T: TextSystem>(
    cx: &Ellipsis<'_, T>,
    line: (f32, f32, f32),
    fragments: &mut Vec<TextFragment>,
    atomics: &mut Vec<AtomicInline>,
    boxes: &mut [InlineBoxFragment],
) {
    let Ellipsis {
        text,
        style,
        rtl,
        forced_marker,
        fallback,
    } = *cx;
    let (left, avail, baseline) = line;
    let limit = finite(left + avail);
    let force = forced_marker.is_some();
    let (left_side, right_side) = if let Some(marker) = forced_marker {
        if matches!(marker, TextOverflowSide::Clip) {
            return;
        }
        let side = Side::of(marker);
        if rtl {
            (side, Side::Clip)
        } else {
            (Side::Clip, side)
        }
    } else {
        match &*style.text_overflow {
            TextOverflow::Clip => (Side::Clip, Side::Clip),
            TextOverflow::Ellipsis => {
                if rtl {
                    (Side::Ellipsis, Side::Clip)
                } else {
                    (Side::Clip, Side::Ellipsis)
                }
            }
            TextOverflow::String(s) => {
                if rtl {
                    (Side::Text(s), Side::Clip)
                } else {
                    (Side::Clip, Side::Text(s))
                }
            }
            TextOverflow::Pair { left, right } => (Side::of(left), Side::of(right)),
        }
    };
    if matches!(left_side, Side::Clip) && matches!(right_side, Side::Clip) {
        return;
    }
    let (raw_start, raw_end) = extents(fragments, atomics);
    let left_overflow = raw_start.is_finite() && raw_start < left - FIT_EPSILON;
    let right_overflow = raw_end.is_finite() && raw_end > limit + FIT_EPSILON;
    let left_needed = !matches!(left_side, Side::Clip)
        && if rtl {
            force || left_overflow
        } else {
            left_overflow
        };
    let right_needed = !matches!(right_side, Side::Clip)
        && if rtl {
            right_overflow
        } else {
            force || right_overflow
        };
    if !left_needed && !right_needed {
        return;
    }
    let left_node = fragments.first().map(|f| f.node).or(fallback);
    let right_node = fragments.last().map(|f| f.node).or(fallback);
    if (left_needed && left_node.is_none()) || (right_needed && right_node.is_none()) {
        return;
    }
    let left_marker = left_needed
        .then(|| shape_marker(text, style, left_side))
        .flatten();
    let right_marker = right_needed
        .then(|| shape_marker(text, style, right_side))
        .flatten();
    let left_w = left_marker.as_ref().map_or(0.0, |m| m.width);
    let right_w = right_marker.as_ref().map_or(0.0, |m| m.width);
    if left_marker.is_some() {
        let budget = finite(left + left_w);
        trim_left(fragments, atomics, boxes, budget, limit);
    }
    if right_marker.is_some() {
        let budget = finite(limit - right_w);
        trim_right(fragments, atomics, boxes, budget, left);
    }
    let (rem_start, rem_end) = extents(fragments, atomics);
    let has_content = rem_start.is_finite();
    let start_x = |w: f32| {
        if rtl { finite(limit - w) } else { finite(left) }
    };
    let left_frag = left_marker.as_ref().and_then(|m| {
        let node = left_node?;
        if m.text.is_empty() {
            return None;
        }
        let x = if has_content {
            finite(rem_start - m.width)
        } else {
            start_x(m.width)
        };
        Some(marker_fragment(text, style, node, m, x, baseline))
    });
    let right_frag = right_marker.as_ref().and_then(|m| {
        let node = right_node?;
        if m.text.is_empty() {
            return None;
        }
        let x = if has_content {
            finite(rem_end)
        } else {
            start_x(m.width)
        };
        Some(marker_fragment(text, style, node, m, x, baseline))
    });
    let insert_left = left_frag.is_some() && !rtl;
    let insert_right = right_frag.is_some() && rtl;
    if insert_left {
        if let Some(f) = left_frag {
            fragments.insert(0, f);
        }
        shift_before_fragment(boxes, atomics, fragments.len());
        if let Some(f) = right_frag {
            fragments.push(f);
        }
    } else if insert_right {
        if let Some(f) = right_frag {
            fragments.insert(0, f);
        }
        shift_before_fragment(boxes, atomics, fragments.len());
        if let Some(f) = left_frag {
            fragments.push(f);
        }
    } else {
        if let Some(f) = left_frag {
            fragments.push(f);
        }
        if let Some(f) = right_frag {
            fragments.push(f);
        }
    }
}

/// The visual start and end (`x`, `x + width`) of the content of a line.
fn extents(fragments: &[TextFragment], atomics: &[AtomicInline]) -> (f32, f32) {
    let mut start = f32::INFINITY;
    let mut end = f32::NEG_INFINITY;
    for f in fragments {
        let x = finite(f.origin.x);
        start = start.min(x);
        end = end.max(finite(x + f.width));
    }
    for a in atomics {
        let m = a.layout.dimensions.margin_box();
        let x = finite(m.x);
        start = start.min(x);
        end = end.max(finite(x + m.width));
    }
    (start, end)
}

/// Shapes the marker for `side` in the block's own font and size.
fn shape_marker<T: TextSystem>(text: &T, style: &ComputedStyle, side: Side<'_>) -> Option<Marker> {
    let s = side.text()?;
    let font = select_font(text, style);
    let size = used_font_size(text, font, style);
    // Treat the bounded marker string as an isolated paragraph. Keep the
    // original byte clusters even when the visual runs change order.
    let mut glyphs = Vec::new();
    let mut width = 0.;
    let bidi = unicode_bidi::BidiInfo::new(&s, None);
    for para in &bidi.paragraphs {
        let (levels, runs) = bidi.visual_runs(para, para.range.clone());
        for range in runs {
            if range.is_empty() {
                continue;
            }
            let mut run =
                text.shape_dir(font, size, &s[range.clone()], levels[range.start].is_rtl());
            width += run.width;
            for g in &mut run.glyphs {
                g.cluster = g.cluster.saturating_add(range.start as u32);
            }
            glyphs.extend(run.glyphs);
        }
    }
    let width = non_negative(finite(width));
    Some(Marker {
        text: Arc::from(s.as_ref()),
        glyphs: glyphs.into(),
        width,
        font,
        size,
    })
}

/// The fragment of a marker at `x` on `baseline`.
fn marker_fragment<T: TextSystem>(
    text: &T,
    style: &ComputedStyle,
    node: NodeId,
    m: &Marker,
    x: f32,
    baseline: f32,
) -> TextFragment {
    let (stroke_width, stroke_color) = style.used_text_stroke();
    TextFragment {
        node,
        text: m.text.clone(),
        font: m.font,
        font_size: m.size,
        color: style.text_fill_color(),
        stroke_width,
        stroke_color,
        paint_order: style.paint_order,
        font_palette: style.font_palette_resolved.clone(),
        origin: Point { x, y: baseline },
        glyphs: m.glyphs.clone(),
        width: m.width,
        decorations: crate::inline::InkCache::new(text).decoration_lines(
            &style.text_decorations,
            (m.font, m.size),
            baseline,
            &m.glyphs,
            (m.size, m.width),
            None,
        ),
        shadows: crate::fragment_shadows(style),
        opacity: 1.0,
        visible: style.visibility == lode_css::Visibility::Visible,
        hittable: style.pointer_events.hits(),
        skew: style.font_style.skew(),
        emphasis: None,
        selection: None,
        find: Vec::new(),
        custom: None,
        option_selected: false,
        option_hovered: false,
        vertical: None,
    }
}

/// Moves the indices of `boxes` and `atomics` when a marker is inserted at the start of the
/// line's fragments.
fn shift_before_fragment(
    boxes: &mut [InlineBoxFragment],
    atomics: &mut [AtomicInline],
    fragments: usize,
) {
    for b in boxes.iter_mut() {
        b.before_fragment = b.before_fragment.saturating_add(1).min(fragments);
    }
    for a in atomics.iter_mut() {
        a.before_fragment = a.before_fragment.saturating_add(1).min(fragments);
    }
}

/// Hides the content visually left of `budget` (`x` at or left of it): drops whole fragments
/// and atomics there, cuts the fragment crossing it by whole clusters, and shortens inline
/// element boxes to the new content start. `limit` is the line's right edge. Linear in the
/// line's fragments and glyphs.
fn trim_left(
    fragments: &mut Vec<TextFragment>,
    atomics: &mut Vec<AtomicInline>,
    boxes: &mut [InlineBoxFragment],
    budget: f32,
    limit: f32,
) {
    let left_of = |a: &AtomicInline| finite(a.layout.dimensions.margin_box().x);
    let mut map = Vec::with_capacity(fragments.len() + 1);
    let mut kept = Vec::with_capacity(fragments.len());
    for mut f in std::mem::take(fragments) {
        map.push(kept.len());
        let origin = finite(f.origin.x);
        if origin >= budget {
            kept.push(f);
            continue;
        }
        if finite(origin + f.width) <= budget {
            continue;
        }
        // Drop the leading clusters that start left of the budget.
        let mut x = origin;
        let mut n = 0;
        while let Some(first) = f.glyphs.get(n) {
            if x >= budget {
                break;
            }
            let cluster = first.cluster;
            let group = f.glyphs[n..]
                .iter()
                .take_while(|g| g.cluster == cluster)
                .count();
            x = finite(
                x + f.glyphs[n..n + group]
                    .iter()
                    .map(|g| g.x_advance)
                    .sum::<f32>(),
            );
            n += group;
        }
        if n >= f.glyphs.len() {
            continue;
        }
        let descending =
            f.glyphs.len() > 1 && f.glyphs[0].cluster > f.glyphs[f.glyphs.len() - 1].cluster;
        if n > 0 {
            if descending {
                // A right-to-left run: the glyphs on the left are the end of the text.
                let mut cut = (f.glyphs[n - 1].cluster as usize).min(f.text.len());
                while !f.text.is_char_boundary(cut) {
                    cut -= 1;
                }
                f.text = f.text[..cut].into();
                f.glyphs = f.glyphs[n..].into();
            } else {
                let mut cut = (f.glyphs[n].cluster as usize).min(f.text.len());
                while !f.text.is_char_boundary(cut) {
                    cut -= 1;
                }
                f.text = f.text[cut..].into();
                let cut = u32::try_from(cut).unwrap_or(u32::MAX);
                f.glyphs = f.glyphs[n..]
                    .iter()
                    .map(|g| {
                        let mut g = *g;
                        g.cluster = g.cluster.saturating_sub(cut);
                        g
                    })
                    .collect();
            }
            f.width = non_negative(finite(f.origin.x + f.width - x));
            f.origin.x = x;
        }
        kept.push(f);
    }
    map.push(kept.len());
    *fragments = kept;
    atomics.retain(|a| left_of(a) >= budget);
    let start = fragments
        .iter()
        .map(|f| finite(f.origin.x))
        .chain(atomics.iter().map(left_of))
        .fold(limit, f32::min);
    for b in boxes.iter_mut() {
        if b.rect.x < start {
            b.rect.width = non_negative(finite(b.rect.x + b.rect.width - start));
            b.rect.x = start;
            b.border.left = 0.0;
        }
        b.before_fragment = map[b.before_fragment.min(map.len() - 1)];
    }
    for a in atomics.iter_mut() {
        a.before_fragment = map[a.before_fragment.min(map.len() - 1)];
    }
}

/// Hides the content visually right of `budget` (`x + width` at or right of it): drops whole
/// fragments and atomics there, cuts the fragment crossing it by whole clusters, and shortens
/// inline element boxes to the new content end. `left` is the line's left edge. Linear in
/// the line's fragments and glyphs.
fn trim_right(
    fragments: &mut Vec<TextFragment>,
    atomics: &mut Vec<AtomicInline>,
    boxes: &mut [InlineBoxFragment],
    budget: f32,
    left: f32,
) {
    let right_of = |a: &AtomicInline| {
        let m = a.layout.dimensions.margin_box();
        finite(m.x + m.width)
    };
    let mut map = Vec::with_capacity(fragments.len() + 1);
    let mut kept = Vec::with_capacity(fragments.len());
    for mut f in std::mem::take(fragments) {
        map.push(kept.len());
        let origin = finite(f.origin.x);
        if origin >= budget {
            continue;
        }
        if finite(origin + f.width) <= budget {
            kept.push(f);
            continue;
        }
        let room = non_negative(finite(budget - origin));
        // Keep the visual prefix of clusters that fits in the room.
        let mut width = 0.0f32;
        let mut n = 0usize;
        let mut cut_at = None;
        while let Some(first) = f.glyphs.get(n) {
            let cluster = first.cluster;
            let group = f.glyphs[n..]
                .iter()
                .take_while(|g| g.cluster == cluster)
                .count();
            let advance: f32 = f.glyphs[n..n + group].iter().map(|g| g.x_advance).sum();
            if width + advance > room {
                cut_at = Some((n, cluster));
                break;
            }
            width += advance;
            n += group;
        }
        if let Some((n, cluster)) = cut_at {
            if n == 0 {
                continue;
            }
            let descending =
                f.glyphs.len() > 1 && f.glyphs[0].cluster > f.glyphs[f.glyphs.len() - 1].cluster;
            if descending {
                // A right-to-left run: the kept visual prefix is the logical suffix.
                let mut cut = (f.glyphs[n - 1].cluster as usize).min(f.text.len());
                while !f.text.is_char_boundary(cut) {
                    cut -= 1;
                }
                f.text = f.text[cut..].into();
                let cut = u32::try_from(cut).unwrap_or(u32::MAX);
                f.glyphs = f.glyphs[..n]
                    .iter()
                    .map(|g| {
                        let mut g = *g;
                        g.cluster = g.cluster.saturating_sub(cut);
                        g
                    })
                    .collect();
            } else {
                let mut cut = (cluster as usize).min(f.text.len());
                while !f.text.is_char_boundary(cut) {
                    cut -= 1;
                }
                f.text = f.text[..cut].into();
                f.glyphs = f.glyphs[..n].into();
            }
        }
        f.width = non_negative(finite(width));
        kept.push(f);
    }
    map.push(kept.len());
    *fragments = kept;
    atomics.retain(|a| right_of(a) <= budget);
    let end = fragments
        .iter()
        .map(|f| finite(f.origin.x + f.width))
        .chain(atomics.iter().map(right_of))
        .fold(left, f32::max);
    for b in boxes.iter_mut() {
        if b.rect.x + b.rect.width > end {
            b.rect.width = non_negative(finite(end - b.rect.x));
            b.border.right = 0.0;
        }
        b.before_fragment = map[b.before_fragment.min(map.len() - 1)];
    }
    for a in atomics.iter_mut() {
        a.before_fragment = map[a.before_fragment.min(map.len() - 1)];
    }
}

/// Whether `c` is a segment break for collapsing a `text-overflow` string (CSS Text 3
/// §4.1.3): line feed, carriage return, form feed, U+2028 and U+2029.
fn is_segment_break(c: char) -> bool {
    matches!(c, '\n' | '\r' | '\x0C' | '\u{2028}' | '\u{2029}')
}

/// Whether `c` is an East Asian wide or full-width character for the segment break
/// transformation rules (a documented approximation of the Unicode East_Asian_Width data:
/// Hangul, CJK, kana, full-width forms and emoji).
fn is_east_asian_wide(c: Option<char>) -> bool {
    let Some(c) = c else { return false };
    matches!(
        c as u32,
        0x1100..=0x115F
            | 0x2E80..=0x303E
            | 0x3040..=0x33FF
            | 0x3400..=0x4DBF
            | 0x4E00..=0x9FFF
            | 0xA000..=0xA4CF
            | 0xAC00..=0xD7A3
            | 0xF900..=0xFAFF
            | 0xFE30..=0xFE4F
            | 0xFF01..=0xFF60
            | 0xFFE0..=0xFFE6
            | 0x1F300..=0x1FAFF
            | 0x20000..=0x3FFFD
    )
}

/// Collapses the forced line breaks of a `text-overflow` string (CSS Overflow 4 §4.1, CSS
/// Text 3 §4.1.3): CRLF and CR become one segment break, consecutive segment breaks and
/// the spaces and tabs around them collapse to one, and each remaining break becomes a
/// space, or nothing between two East Asian wide or full-width characters. The string is
/// bounded by [`lode_css::MAX_TEXT_OVERFLOW_BYTES`], so one pass and its scratch are
/// bounded. Linear in the string.
fn collapse_breaks(s: &str) -> String {
    let chars: Vec<char> = s.chars().collect();
    let mut out = String::with_capacity(s.len());
    let mut i = 0;
    while i < chars.len() {
        let c = chars[i];
        if is_segment_break(c) {
            i += 1;
            if c == '\r' && chars.get(i) == Some(&'\n') {
                i += 1;
            }
            while out.ends_with(' ') || out.ends_with('\t') {
                out.pop();
            }
            while let Some(&d) = chars.get(i) {
                if is_segment_break(d) {
                    i += 1;
                    if d == '\r' && chars.get(i) == Some(&'\n') {
                        i += 1;
                    }
                } else if d == ' ' || d == '\t' {
                    i += 1;
                } else {
                    break;
                }
            }
            let next = chars.get(i).copied();
            let prev = out.chars().next_back();
            if !(is_east_asian_wide(prev) && is_east_asian_wide(next)) {
                out.push(' ');
            }
            continue;
        }
        if c == ' ' || c == '\t' {
            if !out.ends_with(' ') {
                out.push(' ');
            }
            i += 1;
            while chars.get(i).is_some_and(|d| *d == ' ' || *d == '\t') {
                i += 1;
            }
            continue;
        }
        out.push(c);
        i += 1;
    }
    out
}
