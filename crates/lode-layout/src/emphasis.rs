//! `text-emphasis-*` marks (CSS Text Decoration 3 §4): where the marks of one text fragment go,
//! and how much room they take on the line.
//!
//! A mark is the style's character ([`lode_css::TextEmphasisStyle::mark`]) shaped at half the
//! font size with the fragment's font family (font fallback applies when the face lacks the
//! glyph). There is one mark per cluster of glyphs whose first character is a typographic
//! character: white space, control characters (Cc) and punctuation (P*) get none. The marks of
//! a fragment are one glyph run (so one painted text item). The line box grows by the mark's
//! height above (`over`) or below (`under`) the text's ascent / descent when the leading does
//! not already have room (see [`mark_extent`]).
//!
//! In vertical text (laid out transposed, see [`crate::vertical`]) the marks are upright beside
//! the characters: [`marks_vertical`] prepares them so that the painter's upright vertical run
//! advances them down the column on the side `text-emphasis-position`'s `left` / `right` selects
//! (`left` is the physical left; the transposed style stores it in `under`, the transposed
//! bottom, which maps to the physical left).
//!
//! Deviations: horizontal text ignores `left` / `right`; marks are not covered by `text-shadow`;
//! a ligature or other multi-character cluster gets one mark.

use crate::Point;
use crate::text_system::{TextSystem, finite, non_negative, select_font, used_font_size};
use lode_css::{Color, ComputedStyle};
use lode_text::{FontId, ShapedGlyph};

/// Most marks one text fragment carries; later characters get none (documented in
/// `docs/SECURITY_MODEL.md`).
pub const MAX_EMPHASIS_MARKS: usize = 4096;

/// The emphasis marks of one [`crate::TextFragment`], as one glyph run: glyph positions
/// accumulate `x_advance` from `origin` like the glyphs of a fragment (the advance of the last
/// glyph of a mark carries the pen to the next mark).
#[derive(Clone, Debug, PartialEq)]
pub struct EmphasisMarks {
    /// Pen start of the first mark on the mark baseline, relative to the content-box origin of
    /// the box that holds the line (like [`crate::TextFragment::origin`]).
    pub origin: Point,
    pub font: FontId,
    /// Half the fragment's font size.
    pub font_size: f32,
    /// `text-emphasis-color`, `currentcolor` resolved.
    pub color: Color,
    pub glyphs: Vec<ShapedGlyph>,
    /// Number of marks (one or more glyphs each).
    pub count: usize,
}

/// The room the marks of `style` need above and below the text's ascent and descent:
/// `(over, under)`, one of them the mark's height (ascent + descent at half the font size) and
/// the other 0; `(0, 0)` without marks.
#[inline(never)]
pub(crate) fn mark_extent<T: TextSystem>(text: &T, style: &ComputedStyle) -> (f32, f32) {
    if style.text_emphasis_style.mark().is_none() {
        return (0.0, 0.0);
    }
    let (_, ascent, descent) = mark_metrics(text, style);
    let h = finite(ascent + descent);
    if style.text_emphasis_position.under {
        (0.0, h)
    } else {
        (h, 0.0)
    }
}

/// Mark font, and its ascent and descent at half the font size of `style`.
fn mark_metrics<T: TextSystem>(text: &T, style: &ComputedStyle) -> (FontId, f32, f32) {
    let font = select_font(text, style);
    let m = text.metrics(font, used_font_size(text, font, style) / 2.0);
    (font, non_negative(m.ascent), non_negative(m.descent))
}

/// Whether a character gets no mark: white space and other separators (Z*), control characters
/// (Cc) and punctuation (P*). The punctuation table covers ASCII, Latin-1, General Punctuation
/// and the CJK and fullwidth forms.
pub(crate) fn is_unmarked(c: char) -> bool {
    c.is_whitespace()
        || c.is_control()
        || matches!(
            c,
            '\u{A0}' | '\u{1680}' | '\u{2000}'..='\u{200A}' | '\u{2028}' | '\u{2029}' | '\u{202F}'
                | '\u{205F}' | '\u{3000}'
                // ASCII punctuation (P*; `$ + < = > ^ ` | ~` are symbols and get marks).
                | '!' | '"' | '#' | '%' | '&' | '\'' | '(' | ')' | '*' | ',' | '-' | '.' | '/'
                | ':' | ';' | '?' | '@' | '[' | '\\' | ']' | '_' | '{' | '}'
                // Latin-1.
                | '\u{A1}' | '\u{A7}' | '\u{AB}' | '\u{B6}' | '\u{B7}' | '\u{BB}' | '\u{BF}'
                // General Punctuation (minus the math symbols U+2044, U+2052).
                | '\u{2010}'..='\u{2027}' | '\u{2030}'..='\u{2043}' | '\u{2045}'..='\u{2051}'
                | '\u{2053}'..='\u{205E}'
                // CJK Symbols and Punctuation, katakana middle dot.
                | '\u{3001}'..='\u{3003}' | '\u{3008}'..='\u{3011}' | '\u{3014}'..='\u{301F}'
                | '\u{3030}' | '\u{303D}' | '\u{30A0}' | '\u{30FB}'
                // Fullwidth and halfwidth forms.
                | '\u{FF01}'..='\u{FF03}' | '\u{FF05}'..='\u{FF0A}' | '\u{FF0C}'..='\u{FF0F}'
                | '\u{FF1A}' | '\u{FF1B}' | '\u{FF1F}' | '\u{FF20}' | '\u{FF3B}'..='\u{FF3D}'
                | '\u{FF3F}' | '\u{FF5B}' | '\u{FF5D}' | '\u{FF5F}'..='\u{FF65}'
        )
}

/// The centre of each marked cluster along the line, relative to the fragment's pen start, in
/// glyph order. At most [`MAX_EMPHASIS_MARKS`] centres.
fn cluster_centres(text: &str, glyphs: &[ShapedGlyph]) -> Vec<f32> {
    let mut centres: Vec<f32> = Vec::new();
    let (mut pen, mut i) = (0.0f32, 0);
    while i < glyphs.len() && centres.len() < MAX_EMPHASIS_MARKS {
        let cluster = glyphs[i].cluster;
        let start = pen;
        let mut advance = 0.0;
        while i < glyphs.len() && glyphs[i].cluster == cluster {
            advance += glyphs[i].x_advance;
            i += 1;
        }
        pen = finite(pen + advance);
        let first = text.get(cluster as usize..).and_then(|t| t.chars().next());
        if first.is_some_and(|c| !is_unmarked(c)) && advance > 0.0 {
            centres.push(finite(start + advance / 2.0));
        }
    }
    centres
}

/// The marks of the fragment of `text` shaped to `glyphs`, with its pen start `origin`
/// (baseline) and `(font size, ascent, descent)`. `None` without a mark style or when no
/// character takes a mark.
#[inline(never)]
pub(crate) fn marks<T: TextSystem>(
    sys: &T,
    style: &ComputedStyle,
    text: &str,
    glyphs: &[ShapedGlyph],
    origin: Point,
    (size, ascent, descent): (f32, f32, f32),
) -> Option<EmphasisMarks> {
    let mark = style.text_emphasis_style.mark()?;
    let msize = non_negative(size) / 2.0;
    if msize <= 0.0 {
        return None;
    }
    let (font, m_ascent, m_descent) = mark_metrics(sys, style);
    let run = shape_mark(sys, font, msize, &mark);
    // No face (not even the fallback) has the mark: glyph 0 is the "missing" box, which is not
    // drawn as a mark.
    if run.glyphs.is_empty() || run.glyphs.iter().any(|g| g.glyph_id == 0) {
        return None;
    }
    let mark_w = finite(run.width);
    let y = if style.text_emphasis_position.under {
        origin.y + descent + m_ascent
    } else {
        origin.y - ascent - m_descent
    };
    // Cluster centres relative to the fragment origin.
    let centres = cluster_centres(text, glyphs);
    let first = *centres.first()?;
    let mut out: Vec<ShapedGlyph> = Vec::with_capacity(centres.len() * run.glyphs.len());
    // The pen of the mark run relative to the left edge of the first mark.
    let mut at = 0.0f32;
    for &c in &centres {
        let want = finite(c - first);
        if let Some(last) = out.last_mut() {
            last.x_advance = finite(last.x_advance + (want - at));
        }
        out.extend(run.glyphs.iter().copied());
        at = finite(want + mark_w);
    }
    Some(EmphasisMarks {
        origin: Point {
            x: finite(origin.x + first - mark_w / 2.0),
            y: finite(y),
        },
        font,
        font_size: msize,
        color: style.text_emphasis_color.unwrap_or(style.color),
        glyphs: out,
        count: centres.len(),
    })
}

/// The marks of a vertical text fragment, laid out in the transposed coordinate system (see
/// [`crate::vertical`]): `origin` is the fragment's pen start (`x` along the transposed line,
/// `y` the transposed baseline), `(size, ascent, descent)` its font size, ascent and descent in
/// the transposed frame. `None` without a mark style or when no character takes a mark.
///
/// The result is meant for the painter's upright vertical run and is still in the transposed
/// frame (`crate::vertical`'s mapper moves it to physical coordinates):
/// - `origin.x` is the transposed cross coordinate of the mark band's centre, the physical x of
///   the mark column once mapped;
/// - `origin.y` is the transposed x where the first mark starts, the physical y of the first
///   mark's start once mapped;
/// - each glyph's `x_advance` is a slot whose centre (for an upright glyph, `origin.y` plus the
///   pen before it plus half the slot) is the glyph's target position along the line relative to
///   `origin.y`, and `x_offset` keeps the glyph centred sideways on the mark column.
#[inline(never)]
pub(crate) fn marks_vertical<T: TextSystem>(
    sys: &T,
    style: &ComputedStyle,
    text: &str,
    glyphs: &[ShapedGlyph],
    origin: Point,
    (size, ascent, descent): (f32, f32, f32),
) -> Option<EmphasisMarks> {
    let mark = style.text_emphasis_style.mark()?;
    let msize = non_negative(size) / 2.0;
    if msize <= 0.0 {
        return None;
    }
    let (font, m_ascent, m_descent) = mark_metrics(sys, style);
    let run = shape_mark(sys, font, msize, &mark);
    if run.glyphs.is_empty() || run.glyphs.iter().any(|g| g.glyph_id == 0) {
        return None;
    }
    let mark_w = finite(run.width);
    let centres = cluster_centres(text, glyphs);
    let first = *centres.first()?;
    let h = finite(non_negative(m_ascent) + non_negative(m_descent));
    // `under` in the transposed style is the physical left side: the transposed style swaps
    // `text-emphasis-position`'s `left` into it (`vertical::transposed_style`).
    let y = if style.text_emphasis_position.under {
        finite(origin.y + non_negative(descent) + h / 2.0)
    } else {
        finite(origin.y - non_negative(ascent) - h / 2.0)
    };
    let start = finite(origin.x + first - mark_w / 2.0);
    let mut out: Vec<ShapedGlyph> = Vec::with_capacity(centres.len() * run.glyphs.len());
    let mut pen = 0.0f32;
    for &c in &centres {
        let mut at = 0.0f32;
        for g in &run.glyphs {
            let a = finite(g.x_advance);
            let target = finite(finite(c - first) + at + a / 2.0);
            let slot = finite(2.0 * (target - pen));
            out.push(ShapedGlyph {
                font: g.font,
                glyph_id: g.glyph_id,
                cluster: g.cluster,
                x_advance: slot,
                x_offset: finite(0.5 * (slot - a) + finite(g.x_offset)),
                y_offset: 0.0,
            });
            pen = finite(pen + slot);
            at = finite(at + a);
        }
    }
    Some(EmphasisMarks {
        origin: Point { x: y, y: start },
        font,
        font_size: msize,
        color: style.text_emphasis_color.unwrap_or(style.color),
        glyphs: out,
        count: centres.len(),
    })
}

/// Prefer the actual sesame glyph. With a Latin-only font, approximate
/// its open/filled outline with a small diamond instead of drawing .notdef.
fn shape_mark<T: TextSystem>(
    sys: &T,
    font: lode_text::FontId,
    size: f32,
    mark: &str,
) -> lode_text::ShapedRun {
    let run = sys.shape(font, size, mark);
    if run.glyphs.is_empty() || run.glyphs.iter().any(|g| g.glyph_id == 0) {
        match mark {
            "﹅" => return sys.shape(font, size, "◆"),
            "﹆" => return sys.shape(font, size, "◇"),
            _ => {}
        }
    }
    run
}
