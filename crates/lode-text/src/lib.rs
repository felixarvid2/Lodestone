//! Lodestone text: bundled fonts, font selection, shaping, metrics, glyph
//! outlines and line-break opportunities.
//!
//! CONTRACT (shared with lode-layout / lode-paint): the public types and
//! function signatures in this file must not change without the architect's
//! agreement. All units are CSS px; outlines are y-down with the origin on the
//! baseline at the glyph's pen position.
//!
//! Limitations (by design for now):
//! - Shaping takes one bidi run at a time (`shape_dir`); reordering is done by the layout.
//! - Glyph fallback across the bundled faces (CSS Fonts 4 §5) is per grapheme cluster, see
//!   [`FontContext::shape`] and [`FALLBACK_ORDER_NOTE`]; characters no bundled face has render
//!   as the `.notdef` glyph of the selected face. DejaVu covers Latin, Greek, Cyrillic and
//!   much more, the monospace face less.
//! - Colour glyphs: COLR v0 glyphs draw their layers with the CPAL palette a text run selects
//!   ([`FontContext::color_layers`], [`FontContext::color_palette`]; CSS Fonts 4 §7.4). Embedded
//!   colour bitmaps (CBDT/CBLC, sbix PNG) are exposed by [`FontContext::with_glyph_bitmap`], and
//!   emoji presentation clusters (UTS #51) prefer a face with colour glyphs. COLR v1,
//!   SVG and bitmap colour glyphs are not supported and draw with the monochrome outline.
//! - The generic `sans-serif` and `serif` are Liberation Sans and Liberation Serif, with real
//!   bolds and italics, as Open Sans has. Monospace has one face. [`FontContext::select_with`]
//!   can ask for a synthetic bold of it ([`SYNTHETIC_BOLD_MONO`]; [`SYNTHETIC_BOLD_SERIF`] is
//!   the fallback of the bold serif): the regular outlines grown by [`synthetic_bold_extra`] and the advances widened by the same
//!   amount. [`FontContext::select`] never synthesizes, it returns the regular face. A synthetic
//!   oblique is applied by the painter with [`GlyphOutline::skewed`].

use std::cell::RefCell;
use std::path::PathBuf;
use std::sync::{Arc, Mutex, OnceLock, RwLock};
use unicode_segmentation::UnicodeSegmentation;

/// The most face runs one [`FontContext::shape`] call splits a text into. Once a text would need
/// more, the rest of it is shaped with the requested face (tofu for what it lacks). Bounds the
/// shaping calls a hostile string that alternates faces every character can cause.
pub const MAX_FALLBACK_RUNS: usize = 64;

/// The most OpenType features [`FontContext::shape_features`] passes to the shaper (the ones past
/// it are dropped). Style computation caps `font-feature-settings` at 32 and the variants and
/// alternates add at most 31 more.
pub const MAX_SHAPE_FEATURES: usize = 64;

/// The most shaping runs [`FontContext::shape_features_ranged`] splits one text into when
/// features carry character ranges: past it, the rest of the text is shaped with the features
/// active for the last run. Bounds the shaping calls a hostile alternating text can cause.
pub const MAX_RANGE_RUNS: usize = 4096;

/// One OpenType feature setting for shaping, optionally limited to an inclusive Unicode code
/// point range (`range`) rather than the whole text.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub struct ShapingFeature {
    /// The four-byte OpenType feature tag.
    pub tag: [u8; 4],
    /// 0 turns the feature off; larger values enable it or select an alternate.
    pub value: u32,
    /// Inclusive Unicode code point range the feature applies to; `None` for all text.
    pub range: Option<(u32, u32)>,
}

/// Bitmask of the ranged features of `features` (at most [`MAX_SHAPE_FEATURES`] entries, so 64
/// bits) whose inclusive Unicode range contains `c`.
fn range_mask(c: char, features: &[ShapingFeature]) -> u64 {
    let cp = c as u32;
    let mut mask = 0u64;
    for (i, f) in features.iter().enumerate() {
        if let Some((start, end)) = f.range
            && start <= cp
            && cp <= end
        {
            mask |= 1u64 << i;
        }
    }
    mask
}

/// The flat feature list for a run whose ranged features are exactly those in `mask` (global
/// features are always kept, in the original order).
fn active_features(features: &[ShapingFeature], mask: u64) -> Vec<([u8; 4], u32)> {
    features
        .iter()
        .enumerate()
        .filter(|&(i, f)| f.range.is_none() || (mask & (1u64 << i)) != 0)
        .map(|(_, f)| (f.tag, f.value))
        .collect()
}

/// Joins shaped sub-runs in logical order (reversed for right-to-left text, so the logically
/// first sub-run ends up rightmost).
fn join_runs(mut parts: Vec<ShapedRun>, rtl: bool) -> ShapedRun {
    if rtl {
        parts.reverse();
    }
    let mut out = ShapedRun {
        glyphs: Vec::new(),
        width: 0.0,
    };
    for part in parts {
        out.width += part.width;
        out.glyphs.extend(part.glyphs);
    }
    out
}

/// The face's default feature list with the style's features appended (the style wins for a
/// tag), capped at [`MAX_SHAPE_FEATURES`]: the earliest face entries are dropped first.
fn merge_face_features(
    face: &[([u8; 4], u32)],
    style: &[harfrust::Feature],
) -> Vec<harfrust::Feature> {
    let room = MAX_SHAPE_FEATURES.saturating_sub(style.len());
    let skip = face.len().saturating_sub(room);
    face[skip..]
        .iter()
        .map(|&(tag, value)| harfrust::Feature::new(harfrust::Tag::new(&tag), value, ..))
        .chain(style.iter().copied())
        .collect()
}

/// Byte runs of `text` with a constant feature mask, at most [`MAX_RANGE_RUNS`]; past the cap
/// the rest of the text joins the last run. `mask_of` gets each character's byte offset and the
/// character.
fn feature_segments(
    text: &str,
    mut mask_of: impl FnMut(usize, char) -> u64,
) -> Vec<(usize, usize, u64)> {
    let mut out: Vec<(usize, usize, u64)> = Vec::new();
    let mut cur: Option<(usize, usize, u64)> = None;
    for (i, c) in text.char_indices() {
        let mask = mask_of(i, c);
        let end = i + c.len_utf8();
        match &mut cur {
            Some((_, e, m)) if *m == mask => *e = end,
            Some(seg) => {
                if out.len() + 2 > MAX_RANGE_RUNS {
                    seg.1 = text.len();
                    out.push(*seg);
                    cur = None;
                    break;
                }
                out.push(*seg);
                cur = Some((i, end, mask));
            }
            None => cur = Some((i, end, mask)),
        }
    }
    if let Some(seg) = cur {
        out.push(seg);
    }
    out
}

/// As [`feature_segments`], for emoji-expanded `text`, mapping each expanded character back to
/// its original character's segment mask through `map`.
fn feature_segments_expanded(
    text: &str,
    map: &[(u32, u32)],
    orig: &[(usize, usize, u64)],
) -> Vec<(usize, usize, u64)> {
    let mask_at = |orig_byte: u32| -> u64 {
        let i = orig.partition_point(|&(start, _, _)| start <= orig_byte as usize);
        i.checked_sub(1)
            .and_then(|k| orig.get(k))
            .map_or(0, |&(_, _, mask)| mask)
    };
    let mut out: Vec<(usize, usize, u64)> = Vec::new();
    let mut cur: Option<(usize, usize, u64)> = None;
    let mut mi = 0usize;
    for (i, c) in text.char_indices() {
        while mi + 1 < map.len() && map[mi + 1].0 <= i as u32 {
            mi += 1;
        }
        let orig_byte = map.get(mi).map_or(i as u32, |&(_, o)| o);
        let mask = mask_at(orig_byte);
        let end = i + c.len_utf8();
        match &mut cur {
            Some((_, e, m)) if *m == mask => *e = end,
            Some(seg) => {
                if out.len() + 2 > MAX_RANGE_RUNS {
                    seg.1 = text.len();
                    out.push(*seg);
                    cur = None;
                    break;
                }
                out.push(*seg);
                cur = Some((i, end, mask));
            }
            None => cur = Some((i, end, mask)),
        }
    }
    if let Some(seg) = cur {
        out.push(seg);
    }
    out
}

/// How fallback faces are ordered, for documentation: the requested face first, for a
/// Liberation face the DejaVu face of its kind and weight, then the other DejaVu faces in id
/// order (sans, sans bold, serif, monospace).
pub const FALLBACK_ORDER_NOTE: &str =
    "requested face, then DejaVu sans, sans bold, serif, monospace (skipping the requested one)";

mod asked;
mod bitmap;
pub use bitmap::GlyphBitmap;
#[cfg(test)]
mod bitmap_tests;
mod emoji;
pub use asked::FaceRule;
pub use emoji::{EmojiVariant, emoji_variation};
#[cfg(test)]
mod color_tests;
mod stack;
mod system;
#[cfg(test)]
mod system_tests;
mod web;
#[cfg(test)]
mod web_tests;
mod woff2;
#[cfg(test)]
mod woff2_tests;
pub use stack::FaceStyle;
use system::SystemFonts;
pub use system::{MAX_FONT_DATA_BYTES, MAX_FONT_FILE_BYTES, MAX_SYSTEM_FACES};
use web::{ID_RANGES, Linked, VARIATION_ID_BASE, WEB_FONT_ID_BASE, WebFonts};
pub use web::{
    MAX_COLLECTION_FACES, MAX_SIZE_ADJUST_DESCRIPTOR, MAX_VARIATION_INSTANCES,
    MAX_WEB_COLLECTION_BYTES, MAX_WEB_FACES, MAX_WEB_FONT_BYTES, MAX_WEB_VARIATION_SETTINGS,
    MAX_WEB_VARIATION_VALUE, MAX_WOFF_TABLES, WebFaceDesc, WebFont, WebFontError, WebStyle,
};
pub use woff2::{MAX_WOFF2_GLYPH_POINTS, MAX_WOFF2_GLYPHS, decode_woff2};

/// Generic font family. (Mirrors `lode_css::GenericFamily`; this crate does not depend on CSS.)
#[derive(Copy, Clone, Debug, PartialEq, Eq, Hash)]
pub enum Family {
    SansSerif,
    Serif,
    Monospace,
}

#[derive(Copy, Clone, Debug, PartialEq, Eq, Hash)]
pub struct FontQuery {
    pub family: Family,
    /// 100..=900; >= 600 selects a bold face when one is bundled.
    pub weight: u16,
    pub italic: bool,
}

/// A face inside a [`FontContext`].
#[derive(Copy, Clone, Debug, PartialEq, Eq, Hash)]
pub struct FontId(pub u16);
impl FontId {
    /// A face from the opt-in platform or explicit local collection.
    pub fn is_system_face(self) -> bool {
        (FIRST_DYNAMIC_FONT_ID..FIRST_DYNAMIC_FONT_ID + MAX_SYSTEM_FACES as u16).contains(&self.0)
    }
}

/// The synthetic bold of the DejaVu serif face, for what the bold serif face lacks. Metrics,
/// coverage and fallback are those of the regular face; only the outlines and advances differ.
pub const SYNTHETIC_BOLD_SERIF: FontId = FontId(4);
/// The synthetic bold of the monospace face.
pub const SYNTHETIC_BOLD_MONO: FontId = FontId(5);

const LIBERATION_SANS: FontId = FontId(6);
const LIBERATION_SANS_BOLD: FontId = FontId(7);
const OPEN_SANS: FontId = FontId(8);
const OPEN_SANS_BOLD: FontId = FontId(9);
const NOTO_SANS: FontId = FontId(10);
const NOTO_SANS_BOLD: FontId = FontId(11);
const OPEN_SANS_ITALIC: FontId = FontId(12);
const OPEN_SANS_BOLD_ITALIC: FontId = FontId(13);
const LIBERATION_SANS_ITALIC: FontId = FontId(14);
const LIBERATION_SANS_BOLD_ITALIC: FontId = FontId(15);
const LIBERATION_SERIF: FontId = FontId(16);
const LIBERATION_SERIF_BOLD: FontId = FontId(17);
const LIBERATION_SERIF_ITALIC: FontId = FontId(18);
const LIBERATION_SERIF_BOLD_ITALIC: FontId = FontId(19);

impl FontId {
    /// These bundled outlines already lean. Check each glyph, as upright
    /// fallback glyphs in the same run may still need a synthetic oblique.
    pub fn is_bundled_italic(self) -> bool {
        matches!(
            self,
            OPEN_SANS_ITALIC
                | OPEN_SANS_BOLD_ITALIC
                | LIBERATION_SANS_ITALIC
                | LIBERATION_SANS_BOLD_ITALIC
                | LIBERATION_SERIF_ITALIC
                | LIBERATION_SERIF_BOLD_ITALIC
        )
    }
}

/// The first [`FontId`] that is not built in. Ids below it are the bundled faces and the
/// synthetic bolds; system faces are allocated from here on, in load order. The only place that
/// knows how many built-in ids exist.
pub(crate) const FIRST_DYNAMIC_FONT_ID: u16 = LIBERATION_SERIF_BOLD_ITALIC.0 + 1;
// One parallel id per system face. The remaining ids below 0x1000 are unused.
const SYSTEM_BOLD_OFFSET: u16 = 0x100;
fn system_base_id(id: u16) -> u16 {
    if (FIRST_DYNAMIC_FONT_ID + SYSTEM_BOLD_OFFSET
        ..FIRST_DYNAMIC_FONT_ID + SYSTEM_BOLD_OFFSET + MAX_SYSTEM_FACES as u16)
        .contains(&id)
    {
        id - SYSTEM_BOLD_OFFSET
    } else {
        id
    }
}

/// The Liberation Sans face for the weight and style of `query`.
fn liberation_sans(query: &FontQuery) -> FontId {
    match (query.weight >= 600, query.italic) {
        (false, false) => LIBERATION_SANS,
        (true, false) => LIBERATION_SANS_BOLD,
        (false, true) => LIBERATION_SANS_ITALIC,
        (true, true) => LIBERATION_SANS_BOLD_ITALIC,
    }
}

/// The Liberation Serif face for the weight and style of `query`.
fn liberation_serif(query: &FontQuery) -> FontId {
    match (query.weight >= 600, query.italic) {
        (false, false) => LIBERATION_SERIF,
        (true, false) => LIBERATION_SERIF_BOLD,
        (false, true) => LIBERATION_SERIF_ITALIC,
        (true, true) => LIBERATION_SERIF_BOLD_ITALIC,
    }
}

/// How much a synthetic bold widens each glyph at `size_px`, in px: the total stroke width, as
/// Skia's fake bold uses it (`size / 24` up to 9 px text, `size / 32` from 36 px on, interpolated
/// between). The outline grows by half of it on every side and the advance by all of it.
pub fn synthetic_bold_extra(size_px: f32) -> f32 {
    let size = sanitize_size(size_px);
    let t = ((size - 9.0) / 27.0).clamp(0.0, 1.0);
    size * (1.0 / 24.0 + (1.0 / 32.0 - 1.0 / 24.0) * t)
}

/// Vertical metrics scaled to a font size, in px. `descent` is positive (below the baseline).
#[derive(Copy, Clone, Debug, PartialEq)]
pub struct FontMetrics {
    pub ascent: f32,
    pub descent: f32,
    pub line_gap: f32,
}

/// The ideographic metrics of a font at a size, in px above and below the alphabetic baseline
/// (CSS Inline Layout 3 §3.2): the ideographic em-box edges (`ideographic-over` /
/// `ideographic-under`, OpenType BASE `idtp` / `ideo`) and the face ink edges
/// (`ideographic-ink-over` / `ideographic-ink-under`, BASE `icft` / `icfb`).
#[derive(Copy, Clone, Debug, PartialEq)]
pub struct IdeographicMetrics {
    pub over: f32,
    pub under: f32,
    pub ink_over: f32,
    pub ink_under: f32,
}

impl IdeographicMetrics {
    /// Zero metrics, used for an invalid face or size.
    pub const ZERO: IdeographicMetrics = IdeographicMetrics {
        over: 0.0,
        under: 0.0,
        ink_over: 0.0,
        ink_under: 0.0,
    };
}

/// Where and how thick the underline is that a font asks for at a size, in px. The offset is
/// the distance of the line's TOP edge below the baseline (y-down; negative means above it).
#[derive(Copy, Clone, Debug, PartialEq)]
pub struct DecorationMetrics {
    pub underline_offset: f32,
    pub underline_thickness: f32,
}

impl DecorationMetrics {
    /// Em-based values used when a font has no (usable) `post` / `OS/2` data.
    pub fn fallback(size_px: f32) -> DecorationMetrics {
        let size = sanitize_size(size_px);
        DecorationMetrics {
            underline_offset: 0.1 * size,
            underline_thickness: 0.05 * size,
        }
    }
}

#[derive(Copy, Clone, Debug, PartialEq)]
pub struct ShapedGlyph {
    /// The face `glyph_id` belongs to: the face asked for, or the fallback face that has the
    /// character (see [`FontContext::shape`]). Outlines must be fetched with this id.
    pub font: FontId,
    pub glyph_id: u16,
    /// Byte offset into the shaped text of the cluster this glyph belongs to.
    pub cluster: u32,
    pub x_advance: f32,
    pub x_offset: f32,
    /// Vertical offset in px as produced by the shaper: y-UP, i.e. positive
    /// moves the glyph up (opposite of the y-down outline/layout space).
    pub y_offset: f32,
}

#[derive(Clone, Debug, PartialEq)]
pub struct ShapedRun {
    pub glyphs: Vec<ShapedGlyph>,
    /// Sum of advances, px.
    pub width: f32,
}

#[derive(Copy, Clone, Debug, PartialEq)]
pub enum PathCmd {
    MoveTo(f32, f32),
    LineTo(f32, f32),
    QuadTo(f32, f32, f32, f32),
    CurveTo(f32, f32, f32, f32, f32, f32),
    Close,
}

/// The lines a curve counts as in [`GlyphOutline::crossing`].
const CURVE_STEPS: usize = 8;

/// A glyph outline at a given size (px, y-down, origin at pen position on the baseline).
#[derive(Clone, Debug, PartialEq)]
pub struct GlyphOutline {
    pub commands: Vec<PathCmd>,
}

impl GlyphOutline {
    /// The outline grown by `amount` px on every side (FreeType-style: every point, control
    /// points included, moves along the bisector of its two edges, with a limited miter). Ink
    /// is taken to lie on the side the largest contour's winding says; holes shrink. A negative
    /// or non-finite `amount` returns the outline unchanged.
    pub fn emboldened(&self, amount: f32) -> GlyphOutline {
        if !(amount.is_finite() && amount > 0.0) {
            return self.clone();
        }
        // Every point in order, with the range of each contour.
        let mut pts: Vec<(f32, f32)> = Vec::new();
        let mut contours: Vec<(usize, usize)> = Vec::new();
        let mut start = 0;
        for c in &self.commands {
            match *c {
                PathCmd::MoveTo(x, y) => {
                    if pts.len() > start {
                        contours.push((start, pts.len()));
                    }
                    start = pts.len();
                    pts.push((x, y));
                }
                PathCmd::LineTo(x, y) => pts.push((x, y)),
                PathCmd::QuadTo(a, b, x, y) => pts.extend([(a, b), (x, y)]),
                PathCmd::CurveTo(a, b, c, d, x, y) => pts.extend([(a, b), (c, d), (x, y)]),
                PathCmd::Close => {}
            }
        }
        if pts.len() > start {
            contours.push((start, pts.len()));
        }
        let area = |r: &(usize, usize)| -> f32 {
            let p = &pts[r.0..r.1];
            (0..p.len())
                .map(|i| {
                    let (a, b) = (p[i], p[(i + 1) % p.len()]);
                    a.0 * b.1 - b.0 * a.1
                })
                .sum::<f32>()
        };
        let reference = contours
            .iter()
            .map(area)
            .fold(0.0f32, |m, a| if a.abs() > m.abs() { a } else { m });
        let k = if reference >= 0.0 { 1.0 } else { -1.0 };
        let mut moved = pts.clone();
        for &(lo, hi) in &contours {
            let p = &pts[lo..hi];
            // The closing point may repeat the first one.
            let n = if p.len() > 1 && p[p.len() - 1] == p[0] {
                p.len() - 1
            } else {
                p.len()
            };
            if n < 3 {
                continue;
            }
            // Unit direction of the edge from point `a` to the next distinct point (`step` 1) or
            // from the previous distinct point to `a` (`step` -1).
            let dir = |a: usize, step: isize| -> Option<(f32, f32)> {
                for j in 1..n {
                    let b = (a as isize + step * j as isize).rem_euclid(n as isize) as usize;
                    let (dx, dy) = (p[b].0 - p[a].0, p[b].1 - p[a].1);
                    let len = dx.hypot(dy);
                    if len > 1e-6 {
                        let sign = step as f32;
                        return Some((dx / len * sign, dy / len * sign));
                    }
                }
                None
            };
            for i in 0..n {
                let (Some(d0), Some(d1)) = (dir(i, -1), dir(i, 1)) else {
                    continue;
                };
                // Normals of the incoming and outgoing edge, on the expanding side.
                let n0 = (k * d0.1, -k * d0.0);
                let n1 = (k * d1.1, -k * d1.0);
                let m = (n0.0 + n1.0, n0.1 + n1.1);
                let d = 1.0 + n0.0 * n1.0 + n0.1 * n1.1;
                let ml = m.0.hypot(m.1);
                if ml < 1e-6 {
                    continue;
                }
                let scale = if d >= 0.5 {
                    amount / d
                } else {
                    2.0 * amount / ml
                };
                moved[lo + i] = (p[i].0 + m.0 * scale, p[i].1 + m.1 * scale);
                if i == 0 && n < p.len() {
                    moved[hi - 1] = moved[lo];
                }
            }
        }
        let mut it = moved.into_iter();
        let mut next = || it.next().unwrap_or((0.0, 0.0));
        let commands = self
            .commands
            .iter()
            .map(|c| match *c {
                PathCmd::MoveTo(..) => {
                    let (x, y) = next();
                    PathCmd::MoveTo(x, y)
                }
                PathCmd::LineTo(..) => {
                    let (x, y) = next();
                    PathCmd::LineTo(x, y)
                }
                PathCmd::QuadTo(..) => {
                    let (a, b) = next();
                    let (x, y) = next();
                    PathCmd::QuadTo(a, b, x, y)
                }
                PathCmd::CurveTo(..) => {
                    let (a, b) = next();
                    let (c, d) = next();
                    let (x, y) = next();
                    PathCmd::CurveTo(a, b, c, d, x, y)
                }
                PathCmd::Close => PathCmd::Close,
            })
            .collect();
        GlyphOutline { commands }
    }

    /// The outline moved right by `dx` px.
    pub fn shifted(&self, dx: f32) -> GlyphOutline {
        let commands = self
            .commands
            .iter()
            .map(|c| match *c {
                PathCmd::MoveTo(x, y) => PathCmd::MoveTo(x + dx, y),
                PathCmd::LineTo(x, y) => PathCmd::LineTo(x + dx, y),
                PathCmd::QuadTo(a, b, x, y) => PathCmd::QuadTo(a + dx, b, x + dx, y),
                PathCmd::CurveTo(a, b, c, d, x, y) => {
                    PathCmd::CurveTo(a + dx, b, c + dx, d, x + dx, y)
                }
                PathCmd::Close => PathCmd::Close,
            })
            .collect();
        GlyphOutline { commands }
    }

    /// The bounds `(left, top, right, bottom)` of the outline in px (y-down, relative to the
    /// pen position on the baseline), or `None` when no point of it is finite. The control
    /// points of curves count, so the bounds hold the ink (they can reach a fraction of a
    /// pixel further than the curves themselves).
    pub fn bounds(&self) -> Option<(f32, f32, f32, f32)> {
        let mut bounds: Option<(f32, f32, f32, f32)> = None;
        let mut add = |x: f32, y: f32| {
            if !(x.is_finite() && y.is_finite()) {
                return;
            }
            bounds = Some(match bounds {
                None => (x, y, x, y),
                Some((l, t, r, b)) => (l.min(x), t.min(y), r.max(x), b.max(y)),
            });
        };
        for c in &self.commands {
            match *c {
                PathCmd::MoveTo(x, y) | PathCmd::LineTo(x, y) => add(x, y),
                PathCmd::QuadTo(a, b, x, y) => {
                    add(a, b);
                    add(x, y);
                }
                PathCmd::CurveTo(a, b, c, d, x, y) => {
                    add(a, b);
                    add(c, d);
                    add(x, y);
                }
                PathCmd::Close => {}
            }
        }
        bounds
    }

    /// The first and last x (px, as the outline) between the heights `top` and `bottom` (y-down)
    /// that the outline passes; `None` when it is all above or all below. Curves count as
    /// [`CURVE_STEPS`] lines each.
    pub fn crossing(&self, (top, bottom): (f32, f32)) -> Option<(f32, f32)> {
        let (_, y0, _, y1) = self.bounds()?;
        if !(top.is_finite() && bottom.is_finite()) || y1 <= top || y0 >= bottom {
            return None;
        }
        let mut found: Option<(f32, f32)> = None;
        let mut line = |a: (f32, f32), b: (f32, f32)| {
            let (low, high) = if a.1 <= b.1 { (a, b) } else { (b, a) };
            let sane = [a.0, a.1, b.0, b.1].iter().all(|v| v.is_finite());
            if !sane || high.1 <= top || low.1 >= bottom {
                return;
            }
            // The line where it enters and leaves the band.
            let at = |y: f32| {
                let t = (y - low.1) / (high.1 - low.1);
                low.0 + (high.0 - low.0) * t.clamp(0.0, 1.0)
            };
            let ends = if high.1 > low.1 {
                [at(top.max(low.1)), at(bottom.min(high.1))]
            } else {
                [low.0, high.0]
            };
            for x in ends {
                found = Some(found.map_or((x, x), |(l, r)| (l.min(x), r.max(x))));
            }
        };
        let (mut start, mut pen) = ((0.0, 0.0), (0.0, 0.0));
        for c in &self.commands {
            let from = pen;
            let mut curve = |end: (f32, f32), at: &dyn Fn(f32) -> (f32, f32)| {
                let mut last = from;
                for i in 1..CURVE_STEPS {
                    let next = at(i as f32 / CURVE_STEPS as f32);
                    line(last, next);
                    last = next;
                }
                line(last, end);
                pen = end;
            };
            match *c {
                PathCmd::MoveTo(x, y) => {
                    line(pen, start);
                    (start, pen) = ((x, y), (x, y));
                }
                PathCmd::LineTo(x, y) => {
                    line(pen, (x, y));
                    pen = (x, y);
                }
                PathCmd::QuadTo(a, b, x, y) => curve((x, y), &|t| {
                    let (u, v, w) = ((1.0 - t) * (1.0 - t), 2.0 * t * (1.0 - t), t * t);
                    (u * from.0 + v * a + w * x, u * from.1 + v * b + w * y)
                }),
                PathCmd::CurveTo(a, b, c, d, x, y) => curve((x, y), &|t| {
                    let s = 1.0 - t;
                    let (k0, k1, k2, k3) = (s * s * s, 3.0 * s * s * t, 3.0 * s * t * t, t * t * t);
                    (
                        k0 * from.0 + k1 * a + k2 * c + k3 * x,
                        k0 * from.1 + k1 * b + k2 * d + k3 * y,
                    )
                }),
                PathCmd::Close => {
                    line(pen, start);
                    pen = start;
                }
            }
        }
        line(pen, start);
        found
    }

    /// The outline sheared for a synthetic oblique: every point moves right by `skew` times its
    /// height above the baseline (`x' = x - skew * y` in the y-down outline space), so points
    /// on the baseline stay put. Advances are not part of an outline and stay unchanged. A
    /// non-finite `skew` is treated as 0.
    pub fn skewed(&self, skew: f32) -> GlyphOutline {
        let k = if skew.is_finite() { skew } else { 0.0 };
        let sx = |x: f32, y: f32| x - k * y;
        let commands = self
            .commands
            .iter()
            .map(|c| match *c {
                PathCmd::MoveTo(x, y) => PathCmd::MoveTo(sx(x, y), y),
                PathCmd::LineTo(x, y) => PathCmd::LineTo(sx(x, y), y),
                PathCmd::QuadTo(a, b, x, y) => PathCmd::QuadTo(sx(a, b), b, sx(x, y), y),
                PathCmd::CurveTo(a, b, c, d, x, y) => {
                    PathCmd::CurveTo(sx(a, b), b, sx(c, d), d, sx(x, y), y)
                }
                PathCmd::Close => PathCmd::Close,
            })
            .collect();
        GlyphOutline { commands }
    }
}

/// Most layers one COLR v0 colour glyph may have; a glyph with more layers is drawn with its
/// monochrome outline instead (bounded work on hostile fonts).
pub const MAX_COLOR_LAYERS: usize = 256;

/// Most palette entries one CPAL palette may have; entries past it are ignored (bounded work on
/// hostile fonts).
pub const MAX_COLOR_PALETTE_ENTRIES: usize = 4096;

/// One layer of a COLR v0 colour glyph: a glyph drawn in one CPAL colour.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub struct ColorLayer {
    /// The layer's glyph id (draw its outline).
    pub glyph_id: u16,
    /// The CPAL palette entry of the layer; `0xFFFF` is the text colour (`currentcolor`).
    pub palette_index: u16,
}

/// Which CPAL palette of a face a colour glyph uses (CSS Fonts 4 §7.4).
#[derive(Copy, Clone, Debug, PartialEq, Eq, Default)]
pub enum PaletteBase {
    /// `normal` (or a named palette with no base): palette 0.
    #[default]
    Default,
    /// `light`: the first palette typed for light backgrounds, else palette 0.
    Light,
    /// `dark`: the first palette typed for dark backgrounds, else palette 0.
    Dark,
    /// Palette `n`; an index past the last palette is palette 0.
    Index(u32),
}

/// The colours of one CPAL palette of a face as straight-alpha RGBA, after `override-colors`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ColorPalette {
    entries: Vec<[u8; 4]>,
}

impl ColorPalette {
    /// The RGBA colour of palette entry `index`; `None` past the last entry or for `0xFFFF`
    /// (which is the text colour, not a palette entry).
    pub fn color(&self, index: u16) -> Option<[u8; 4]> {
        if index == 0xFFFF {
            return None;
        }
        self.entries.get(usize::from(index)).copied()
    }

    /// The number of palette entries (at most [`MAX_COLOR_PALETTE_ENTRIES`]).
    pub fn len(&self) -> usize {
        self.entries.len()
    }

    /// Whether the palette has no entries.
    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }
}

/// Collects the layer glyphs of a COLR v0 glyph from a paint sink.
struct LayerSink {
    layers: Vec<ColorLayer>,
    /// More layers than [`MAX_COLOR_LAYERS`] (or a layer glyph id out of range): the glyph
    /// falls back to its monochrome outline.
    too_many: bool,
}

impl skrifa::font::glyph::color::PaintSink for LayerSink {
    fn push_transform(&mut self, _: skrifa::raw::types::Matrix<f32>) {}
    fn pop_transform(&mut self) {}
    fn push_clip_glyph(&mut self, _: skrifa::GlyphId) {}
    fn push_clip_box(&mut self, _: skrifa::raw::types::BoundingBox<f32>) {}
    fn pop_clip(&mut self) {}
    fn fill(&mut self, _: skrifa::font::glyph::color::Brush<'_>) {}
    fn fill_glyph(
        &mut self,
        glyph: skrifa::GlyphId,
        _: Option<skrifa::raw::types::Matrix<f32>>,
        brush: skrifa::font::glyph::color::Brush<'_>,
    ) {
        // COLR v0 glyphs only fill layer glyphs with solid palette colours.
        let skrifa::font::glyph::color::Brush::Solid { palette_index, .. } = brush else {
            return;
        };
        if self.layers.len() >= MAX_COLOR_LAYERS {
            self.too_many = true;
            return;
        }
        match u16::try_from(glyph.to_u32()) {
            Ok(glyph_id) => self.layers.push(ColorLayer {
                glyph_id,
                palette_index,
            }),
            Err(_) => self.too_many = true,
        }
    }
    fn push_layer(&mut self, _: skrifa::font::glyph::color::CompositeMode) {}
}

#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub struct BreakOpportunity {
    /// Byte offset: a line may break before this offset.
    pub offset: usize,
    /// A forced break (e.g. after `\n`).
    pub mandatory: bool,
}

const SANS: &[u8] = include_bytes!("../fonts/DejaVuSans.ttf");
const SANS_BOLD: &[u8] = include_bytes!("../fonts/DejaVuSans-Bold.ttf");
const SERIF: &[u8] = include_bytes!("../fonts/DejaVuSerif.ttf");
const MONO: &[u8] = include_bytes!("../fonts/DejaVuSansMono.ttf");

// Slots 0..4 are the fallback chain. Of the others the Liberation faces are also the generic
// `sans-serif` and `serif`. Public ids 4 and 5 belong to synthetic bolds.
const BUNDLED: [(FontId, &[u8]); 18] = [
    (FontId(0), SANS),
    (FontId(1), SANS_BOLD),
    (FontId(2), SERIF),
    (FontId(3), MONO),
    (
        LIBERATION_SANS,
        include_bytes!("../fonts/LiberationSans-Regular.ttf"),
    ),
    (
        LIBERATION_SANS_BOLD,
        include_bytes!("../fonts/LiberationSans-Bold.ttf"),
    ),
    (OPEN_SANS, include_bytes!("../fonts/OpenSans-Regular.ttf")),
    (OPEN_SANS_BOLD, include_bytes!("../fonts/OpenSans-Bold.ttf")),
    (NOTO_SANS, include_bytes!("../fonts/NotoSans-Regular.ttf")),
    (NOTO_SANS_BOLD, include_bytes!("../fonts/NotoSans-Bold.ttf")),
    (
        OPEN_SANS_ITALIC,
        include_bytes!("../fonts/OpenSans-Italic.ttf"),
    ),
    (
        OPEN_SANS_BOLD_ITALIC,
        include_bytes!("../fonts/OpenSans-BoldItalic.ttf"),
    ),
    (
        LIBERATION_SANS_ITALIC,
        include_bytes!("../fonts/LiberationSans-Italic.ttf"),
    ),
    (
        LIBERATION_SANS_BOLD_ITALIC,
        include_bytes!("../fonts/LiberationSans-BoldItalic.ttf"),
    ),
    (
        LIBERATION_SERIF,
        include_bytes!("../fonts/LiberationSerif-Regular.ttf"),
    ),
    (
        LIBERATION_SERIF_BOLD,
        include_bytes!("../fonts/LiberationSerif-Bold.ttf"),
    ),
    (
        LIBERATION_SERIF_ITALIC,
        include_bytes!("../fonts/LiberationSerif-Italic.ttf"),
    ),
    (
        LIBERATION_SERIF_BOLD_ITALIC,
        include_bytes!("../fonts/LiberationSerif-BoldItalic.ttf"),
    ),
];

struct Face {
    font: skrifa::Font,
    units_per_em: f32,
    /// Coverage cache: sorted, merged, inclusive codepoint ranges that map to a real glyph.
    /// Built on first use (the ASCII fast path never needs it).
    coverage: OnceLock<Vec<(u32, u32)>>,
    /// Whether the face has colour glyphs, found on first use.
    color: OnceLock<bool>,
    /// Unique per parsed face, for caches of decoded glyphs.
    serial: u64,
    /// Shaping plans built for this face (see [`Face::plan`]), most recently used first, at
    /// most [`MAX_SHAPE_PLANS`].
    plans: Mutex<Vec<Arc<harfrust::ShapePlan>>>,
    /// Whether plans are kept. Only for the bundled and system fonts: a plan's size follows the
    /// font's lookup lists, which a web font controls (one listing every lookup in every
    /// feature makes each plan megabytes), and the number of kept plans is all the cap bounds.
    keep_plans: bool,
}

/// Most shaping plans kept per face. A plan depends on the direction, script, language and
/// features of a run, so a page has a handful per face; `font-feature-settings` lets a page ask
/// for more. The least recently used plan makes room, so runs that keep asking for other
/// features (from any page: the bundled and system faces are shared) cannot take every place
/// for good.
const MAX_SHAPE_PLANS: usize = 32;

/// Most text (bytes) and glyphs of a run after which the thread's shaping buffer is kept for the
/// next run (see [`SHAPE_BUFFER`]); after a longer run it is freed. A kept buffer is sized by
/// bundled or system faces shaping at most this much (40 bytes an item, about 640 KiB).
const MAX_KEPT_BUFFER_ITEMS: usize = 16 * 1024;

thread_local! {
    /// The harfrust buffer shaping on this thread reuses, so a run does not allocate, grow and
    /// free its own. Only runs of bundled and system faces use it: a web font can make shaping
    /// grow the buffer far beyond its text and shrink it back, so its runs take a buffer of
    /// their own, freed after the run. Every use starts with [`harfrust::Buffer::reset`], which
    /// puts back everything a run sets (contents, direction, script, language, flags, cluster
    /// level, invisible and not-found glyphs, context, shaping limits), so no run sees another's
    /// state. Boxed, so taking it out and putting it back moves a pointer, not the struct.
    static SHAPE_BUFFER: RefCell<Option<Box<harfrust::Buffer>>> = const { RefCell::new(None) };
}

impl Face {
    fn parse(data: &'static [u8]) -> Option<Face> {
        Face::from_source(data, 0)
    }

    fn from_source(source: impl Into<skrifa::font::Source>, index: u32) -> Option<Face> {
        let font = skrifa::Font::new(source, index)?;
        let upem = f32::from(font.units_per_em());
        Some(Face {
            font,
            units_per_em: if upem > 0.0 { upem } else { 1000.0 },
            coverage: OnceLock::new(),
            color: OnceLock::new(),
            serial: bitmap::next_face_serial(),
            plans: Mutex::new(Vec::new()),
            keep_plans: true,
        })
    }

    /// The face of an untrusted (web) font: its shaping plans are built per run and not kept
    /// (see [`Face::keep_plans`]).
    pub(crate) fn untrusted(mut self) -> Face {
        self.keep_plans = false;
        self
    }

    /// A copy of this face using the already built instance `font`.
    fn varied(&self, font: skrifa::Font) -> Face {
        Face {
            font,
            units_per_em: self.units_per_em,
            coverage: OnceLock::new(),
            color: OnceLock::new(),
            serial: bitmap::next_face_serial(),
            plans: Mutex::new(Vec::new()),
            keep_plans: self.keep_plans,
        }
    }

    /// The shaping plan for a run with these properties: building one compiles the font's
    /// feature lookups, which costs more than shaping a short run, so plans are kept. A plan is
    /// used only where harfrust's own [`harfrust::ShapePlanKey`] says it matches, so the glyphs
    /// are the ones a fresh plan gives.
    fn plan(
        &self,
        direction: harfrust::Direction,
        script: Option<harfrust::Script>,
        language: Option<&harfrust::Language>,
        features: &[harfrust::Feature],
    ) -> Arc<harfrust::ShapePlan> {
        let build = || {
            Arc::new(harfrust::ShapePlan::new(
                &self.font, direction, script, language, features,
            ))
        };
        if !self.keep_plans {
            return build();
        }
        let key = harfrust::ShapePlanKey::new(&self.font, script, direction)
            .language(language)
            .features(features);
        if let Ok(mut plans) = self.plans.lock()
            && let Some(i) = plans.iter().position(|p| key.matches(p))
        {
            // Most recently used first.
            plans[..=i].rotate_right(1);
            return Arc::clone(&plans[0]);
        }
        // Built without the lock held.
        let plan = build();
        if let Ok(mut plans) = self.plans.lock() {
            plans.truncate(MAX_SHAPE_PLANS - 1);
            plans.insert(0, Arc::clone(&plan));
        }
        plan
    }

    /// Whether the face has a glyph (other than `.notdef`) for `c`.
    fn covers(&self, c: char) -> bool {
        let ranges = self.coverage.get_or_init(|| {
            let mut points: Vec<u32> = self
                .font
                .charmap()
                .unicodes()
                .filter(|(_, g)| g.to_u32() != 0)
                .map(|(c, _)| c)
                .collect();
            points.sort_unstable();
            points.dedup();
            let mut ranges: Vec<(u32, u32)> = Vec::new();
            for p in points {
                match ranges.last_mut() {
                    Some(last) if last.1 + 1 == p => last.1 = p,
                    _ => ranges.push((p, p)),
                }
            }
            ranges
        });
        let c = c as u32;
        let i = ranges.partition_point(|r| r.1 < c);
        ranges.get(i).is_some_and(|r| r.0 <= c)
    }
}

impl std::fmt::Debug for Face {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Face")
            .field("units_per_em", &self.units_per_em)
            .finish()
    }
}

/// Non-finite or negative sizes are treated as 0.
fn sanitize_size(size_px: f32) -> f32 {
    if size_px.is_finite() && size_px > 0.0 {
        size_px
    } else {
        0.0
    }
}

/// The set of loaded faces. Must be `Send + Sync` (faces are parsed from `'static` bytes).
///
/// The real face slots are independent of public ids. Synthetic ids 4 and 5
/// continue to use their original serif and monospace slots.
#[derive(Debug)]
pub struct FontContext {
    faces: Arc<Vec<Face>>,
    /// Opt-in system faces, loaded lazily; ids from `FIRST_DYNAMIC_FONT_ID` on.
    system: Option<Arc<SystemFonts>>,
    /// `@font-face` faces added with [`FontContext::add_web_face`]; ids from 0x4000 on (from the
    /// base of the context's range, see [`FontContext::fork_linked`]).
    web: RwLock<WebFonts>,
    asked: asked::Asked,
    /// The contexts of one page, for finding the face behind an id of another context.
    linked: Arc<Linked>,
    /// The id range this context returns to `linked` when it is dropped (`None`: the page's
    /// context, or a context that got none).
    range: Option<RangeGuard>,
}

/// Gives an id range back to the page's [`Linked`] when its context is dropped.
struct RangeGuard {
    linked: Arc<Linked>,
    range: usize,
}

impl std::fmt::Debug for RangeGuard {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "RangeGuard({})", self.range)
    }
}

impl Drop for RangeGuard {
    fn drop(&mut self) {
        if let Ok(mut used) = self.linked.used.lock() {
            used[self.range] = false;
        }
    }
}

impl std::fmt::Debug for WebFonts {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("WebFonts")
            .field("faces", &self.faces.len())
            .finish()
    }
}

/// A face borrowed from the bundled set or shared out of the system set.
enum FaceRef<'a> {
    Bundled(&'a Face),
    System(Arc<Face>),
}

impl std::ops::Deref for FaceRef<'_> {
    type Target = Face;
    fn deref(&self) -> &Face {
        match self {
            FaceRef::Bundled(f) => f,
            FaceRef::System(f) => f,
        }
    }
}

impl FontContext {
    /// Loads the bundled DejaVu, Liberation, Open Sans and UI faces (`fonts/`, embedded with
    /// `include_bytes!`).
    pub fn with_bundled_fonts() -> FontContext {
        // The files are fixed at compile time and verified by tests. Stop on a
        // parse failure so later faces never shift into another face's slot.
        let faces = BUNDLED
            .into_iter()
            .map_while(|(_, data)| Face::parse(data))
            .collect();
        FontContext {
            faces: Arc::new(faces),
            system: None,
            web: RwLock::default(),
            asked: Default::default(),
            linked: Arc::new(Linked::new()),
            range: None,
        }
    }

    /// The bundled faces plus the operating system's fonts, which are discovered and loaded
    /// lazily when a query names a family (see [`FontContext::select_named`]) or no loaded face
    /// has a character. Local machine fonts make output machine dependent: use
    /// [`FontContext::with_bundled_fonts`] wherever output must be deterministic. At most
    /// [`MAX_SYSTEM_FACES`] system faces are loaded, none from a file over
    /// [`MAX_FONT_FILE_BYTES`].
    pub fn with_system_fonts() -> FontContext {
        FontContext {
            system: Some(Arc::new(SystemFonts::system(
                MAX_SYSTEM_FACES,
                MAX_FONT_FILE_BYTES,
            ))),
            ..FontContext::with_bundled_fonts()
        }
    }

    /// Bundle plus an explicit snapshot. Never consults the system font
    /// database. The whole snapshot uses at most [`MAX_FONT_DATA_BYTES`]
    /// and [`MAX_SYSTEM_FACES`], including faces inside collections.
    pub fn with_font_data(files: Vec<Vec<u8>>) -> FontContext {
        FontContext {
            system: Some(Arc::new(SystemFonts::from_memory(files))),
            ..FontContext::with_bundled_fonts()
        }
    }

    /// The bundled faces plus the fonts found in `paths` (directories or font files), loaded as
    /// [`FontContext::with_system_fonts`] loads them, with the operating system's fonts left
    /// out. For embedders that ship their own fonts, and for tests. `max_faces` and
    /// `max_file_bytes` lower the system caps ([`MAX_SYSTEM_FACES`], [`MAX_FONT_FILE_BYTES`]);
    /// they cannot raise them.
    pub fn with_font_paths(
        paths: &[PathBuf],
        max_faces: usize,
        max_file_bytes: u64,
    ) -> FontContext {
        FontContext {
            system: Some(Arc::new(SystemFonts::from_paths(
                paths,
                max_faces.min(MAX_SYSTEM_FACES),
                max_file_bytes.min(MAX_FONT_FILE_BYTES),
            ))),
            ..FontContext::with_bundled_fonts()
        }
    }

    /// A context that shares this one's bundled and system faces but has its own, empty set of
    /// web faces. One per page: `@font-face` faces of a page never reach another page.
    pub fn fork(&self) -> FontContext {
        FontContext {
            faces: Arc::clone(&self.faces),
            system: self.system.clone(),
            web: RwLock::default(),
            asked: Default::default(),
            linked: Arc::new(Linked::new()),
            range: None,
        }
    }

    /// Like [`FontContext::fork`] (empty web faces of its own, so the faces never match text of
    /// another document), for a nested document of the same page: the faces get ids of a range
    /// no other context of the page uses, and `self` (the page's context, which paints the
    /// frame's display list) finds them by id. The range goes back when the returned context is
    /// dropped. With every range taken (more nested documents alive than ranges, 191) the
    /// context accepts no web face: `add_web_face` fails with [`WebFontError::TooMany`].
    pub fn fork_linked(&self) -> Arc<FontContext> {
        let range = self.linked.used.lock().ok().and_then(|mut used| {
            let r = (1..ID_RANGES).find(|&r| !used[r])?;
            used[r] = true;
            Some(r)
        });
        let web = match range {
            Some(r) => WebFonts::with_range(
                // `r` < `ID_RANGES`, so the base fits in a `u16`.
                u16::try_from(usize::from(WEB_FONT_ID_BASE) + r * MAX_WEB_FACES)
                    .unwrap_or(WEB_FONT_ID_BASE),
                MAX_WEB_FACES,
            ),
            None => WebFonts::with_range(WEB_FONT_ID_BASE, 0),
        };
        let child = Arc::new(FontContext {
            faces: Arc::clone(&self.faces),
            system: self.system.clone(),
            web: RwLock::new(web),
            asked: Default::default(),
            linked: Arc::clone(&self.linked),
            range: range.map(|range| RangeGuard {
                linked: Arc::clone(&self.linked),
                range,
            }),
        });
        if child.range.is_some()
            && let Ok(mut children) = self.linked.children.write()
        {
            children.retain(|w| w.strong_count() > 0);
            children.push(Arc::downgrade(&child));
        }
        child
    }

    /// The face behind a web face id of this context or of another context of the page (see
    /// [`FontContext::fork_linked`]).
    fn web_face(&self, id: u16) -> Option<Arc<Face>> {
        self.with_web(id, |f| f.face.clone())
    }

    /// Whether the web face `id` (of this context or a linked one) is used for `c`.
    fn web_covers(&self, id: u16, c: char) -> bool {
        let id = self.variation_base(FontId(id)).map_or(id, |base| base.0);
        self.with_web(id, |f| f.covers(c)).unwrap_or(false)
    }

    /// Registers a validated web font under `desc` (CSS Fonts 4 §4: the face is found by
    /// [`FontContext::select_named`] for its family name, and used for the characters of its
    /// `unicode-range`). Faces are tried before system and bundled faces for a family list that
    /// names the family. Adding a face changes what [`FontContext::select_named_with`] returns
    /// for that family, so a caller that cached shaping must drop its cache.
    /// `desc.size_adjust` scales the face's outlines, advances and every metric (the metric
    /// overrides included) in shaping, outlines and measurements.
    pub fn add_web_face(&self, desc: WebFaceDesc, font: &WebFont) -> Result<(), WebFontError> {
        let mut web = self.web.write().map_err(|_| WebFontError::Invalid)?;
        web.add(desc, font).map(|_| ())
    }

    /// Exclude a detached face from family matching without recycling its
    /// font id. Existing display lists may still refer to that id.
    pub fn enable_web_face(&self, order: u32, enabled: bool) {
        if let Ok(mut web) = self.web.write()
            && let Some(f) = web.faces.iter_mut().find(|f| f.order == order)
        {
            f.enabled = enabled;
        }
    }

    /// How many web faces are registered.
    pub fn web_faces_loaded(&self) -> usize {
        self.web.read().map_or(0, |w| w.faces.len())
    }

    /// Whether a web face is registered under the family `name`.
    pub fn has_web_family(&self, name: &str) -> bool {
        self.web.read().is_ok_and(|w| w.has_family(name))
    }

    /// Whether `font` is a web face (including a variation instance of one).
    pub fn is_web(&self, font: FontId) -> bool {
        if font.0 >= WEB_FONT_ID_BASE {
            return true;
        }
        self.variation_base(font)
            .is_some_and(|base| base.0 >= WEB_FONT_ID_BASE)
    }

    /// Whether the file of `font` has the variation axis `tag`.
    pub fn has_axis(&self, font: FontId, tag: [u8; 4]) -> bool {
        let base = self.variation_base(font).unwrap_or(font);
        (self.face(base))
            .is_some_and(|f| f.font.axes().get_by_tag(skrifa::Tag::new(&tag)).is_some())
    }

    /// The normalized variation coordinates active for `font` (empty for a non-variable face or
    /// the default instance). Used for diagnostics and tests of `font-variation-settings` and
    /// `font-optical-sizing`.
    pub fn variation_coords(&self, font: FontId) -> Vec<f32> {
        let Some(face) = self.face(font) else {
            return Vec::new();
        };
        face.font
            .normalized_coords()
            .iter()
            .map(|c| c.to_f32())
            .collect()
    }

    /// Whether this context loads system (or extra path) fonts.
    pub fn has_system_fonts(&self) -> bool {
        self.system.is_some()
    }

    /// How many system faces are loaded so far (never more than [`MAX_SYSTEM_FACES`]).
    pub fn system_faces_loaded(&self) -> usize {
        self.system.as_ref().map_or(0, |s| s.len())
    }

    /// Whether `font` is one of the bundled faces (as opposed to a system face).
    pub fn is_bundled(&self, font: FontId) -> bool {
        let font = self.variation_base(font).unwrap_or(font);
        font.0 < FIRST_DYNAMIC_FONT_ID
    }

    /// Face for an id; an invalid id falls back to face 0. `None` only if no face loaded.
    fn face(&self, font: FontId) -> Option<FaceRef<'_>> {
        if let Some(face) = self.variation_face(font) {
            return Some(FaceRef::System(face));
        }
        let font = self.variation_base(font).unwrap_or(font);
        if font.0 >= WEB_FONT_ID_BASE {
            return Some(FaceRef::System(self.web_face(font.0)?));
        }
        if font.0 >= FIRST_DYNAMIC_FONT_ID
            && let Some(face) = self
                .system
                .as_ref()
                .and_then(|s| s.face(system_base_id(font.0)))
        {
            return Some(FaceRef::System(face));
        }
        self.faces.get(self.face_index(font)).map(FaceRef::Bundled)
    }
    /// Script and script-script percentages in the OpenType MATH constants.
    /// Ignore invalid ratios and let callers use the MathML fallback.
    pub fn math_script_percentages(&self, font: FontId) -> Option<(u8, u8)> {
        use skrifa::raw::TableProvider;
        let face = self.face(font)?;
        let math = face.font.tables().math().ok()?;
        let constants = math.math_constants().ok()?;
        let first = constants.script_percent_scale_down();
        let second = constants.script_script_percent_scale_down();
        ((1..=100).contains(&first) && (1..=100).contains(&second))
            .then_some((first as u8, second as u8))
    }
    /// The OpenType feature records are sorted by tag. Binary search keeps even a large
    /// downloaded GSUB table logarithmic per query. Malformed or absent tables give no match.
    pub fn has_substitution(&self, font: FontId, tag: [u8; 4]) -> bool {
        use skrifa::raw::TableProvider;
        let Some(face) = self.face(font) else {
            return false;
        };
        let Ok(features) = face.font.tables().gsub().and_then(|g| g.feature_list()) else {
            return false;
        };
        features
            .feature_records()
            .binary_search_by_key(&skrifa::Tag::new(&tag), |record| record.feature_tag())
            .is_ok()
    }

    /// Whether the face advertises this GPOS feature.
    pub fn has_positioning(&self, font: FontId, tag: [u8; 4]) -> bool {
        use skrifa::raw::TableProvider;
        let Some(face) = self.face(font) else {
            return false;
        };
        let gpos = face.font.tables().gpos().and_then(|g| g.feature_list());
        gpos.is_ok_and(|features| {
            let tag = skrifa::Tag::new(&tag);
            (features.feature_records().iter()).any(|record| record.feature_tag() == tag)
        })
    }

    /// The regular face a synthetic bold id is made from.
    fn synthetic_base(&self, font: FontId) -> Option<usize> {
        match font {
            SYNTHETIC_BOLD_SERIF => Some(2),
            SYNTHETIC_BOLD_MONO => Some(3),
            FontId(id) if system_base_id(id) != id => Some(usize::from(system_base_id(id))),
            _ => None,
        }
    }

    /// Best face for the query; never fails (falls back to the regular sans face).
    ///
    /// Monospace has one face, also for bold and italic (no synthetic bold; an oblique is the
    /// painter's job, see [`GlyphOutline::skewed`]).
    pub fn select(&self, query: &FontQuery) -> FontId {
        self.select_with(query, false)
    }

    /// As [`FontContext::select`]; with `synthesize_bold` a bold request (weight >= 600) for
    /// monospace, which has no bold face, gets [`SYNTHETIC_BOLD_MONO`] instead of the regular
    /// face (`font-synthesis-weight: auto`).
    pub fn select_with(&self, query: &FontQuery, synthesize_bold: bool) -> FontId {
        let bold = query.weight >= 600;
        let id = match query.family {
            Family::SansSerif => liberation_sans(query),
            Family::Serif => liberation_serif(query),
            Family::Monospace if bold && synthesize_bold => SYNTHETIC_BOLD_MONO,
            Family::Monospace => FontId(3),
        };
        if self.face(id).is_some() {
            id
        } else {
            FontId(0)
        }
    }

    /// Try the named families in CSS order before the generic fallback. Within a family,
    /// prefer a web face, then an opt-in system face, then a bundled substitute.
    pub fn select_named<S: AsRef<str>>(&self, query: &FontQuery, names: &[S]) -> FontId {
        self.select_named_with(query, names, false)
    }

    /// As [`FontContext::select_named`], and [`FontContext::select_with`] when no name matches.
    /// A matched system family answers a bold request with its own bold face when it has one;
    /// a static regular system face can be emboldened when synthesis is enabled.
    pub fn select_named_with<S: AsRef<str>>(
        &self,
        query: &FontQuery,
        names: &[S],
        synthesize_bold: bool,
    ) -> FontId {
        self.select_named_width(query, names, synthesize_bold, 100.)
    }

    /// Match a named system font using CSS width percentages. Bundled
    /// aliases and web fonts retain their own selection policy.
    pub fn select_named_width<S: AsRef<str>>(
        &self,
        query: &FontQuery,
        names: &[S],
        synthesize_bold: bool,
        width: f32,
    ) -> FontId {
        let width = if width.is_finite() && width >= 0.0 {
            width
        } else {
            100.
        };
        let Some(id) = self.named_face(query, names, false, width) else {
            return self.select_with(query, synthesize_bold);
        };
        if synthesize_bold && query.weight >= 600 {
            match id {
                FontId(2) => return SYNTHETIC_BOLD_SERIF,
                FontId(3) => return SYNTHETIC_BOLD_MONO,
                _ => {}
            }
        }
        if synthesize_bold && query.weight >= 600 && self.can_embolden(id) {
            return FontId(id.0 + SYSTEM_BOLD_OFFSET);
        }
        id
    }

    /// Whether `id` is a system face of one regular weight with outlines, of which there is a
    /// synthetic bold.
    fn can_embolden(&self, id: FontId) -> bool {
        use skrifa::raw::TableProvider;
        id.is_system_face()
            && self.face(id).is_some_and(|face| {
                face.font.axes().is_empty()
                    && !face.is_color()
                    && (face.font.tables().os2()).is_ok_and(|t| t.us_weight_class() < 600)
            })
    }

    /// Whether the text of `id`, a face or a synthetic bold, is bold.
    fn is_bold_face(&self, id: FontId) -> bool {
        self.synthetic_base(id).is_some() || self.face(id).is_some_and(|f| stack::is_bold_file(&f))
    }

    /// The first available named face for `ex` and `ch` (CSS Fonts 3 §5.1). A web face
    /// with a unicode-range excluding space cannot provide these metrics. Return `None`
    /// for the generic fallback so the cascade can use its existing unit ratios.
    pub fn first_available_face<S: AsRef<str>>(
        &self,
        query: &FontQuery,
        names: &[S],
    ) -> Option<FontId> {
        self.named_face(query, names, true, 100.)
    }

    fn named_face<S: AsRef<str>>(
        &self,
        query: &FontQuery,
        names: &[S],
        require_space: bool,
        width: f32,
    ) -> Option<FontId> {
        if names.is_empty() {
            return None;
        }
        self.asked.selection(query, names, width);
        self.match_named(query, names, require_space, width)
    }

    fn match_named<S: AsRef<str>>(
        &self,
        query: &FontQuery,
        names: &[S],
        require_space: bool,
        width: f32,
    ) -> Option<FontId> {
        let web = self.web.read().ok().filter(|w| !w.faces.is_empty());
        for name in names {
            let name = name.as_ref();
            if let Some(web) = &web {
                for i in web.ordered(
                    &name.to_ascii_lowercase(),
                    query.weight,
                    query.italic,
                    width,
                ) {
                    if !require_space || web.faces[i].range_has(' ') {
                        return Some(FontId(web.id_of(i)?));
                    }
                }
            }
            if let Some(system) = &self.system
                && let Some(id) = system.select_named(query, &[name], width)
            {
                return Some(id);
            }
            // Use one private UI default on all platforms. It does not expose
            // the host's UI family or make system font discovery mandatory. The names that mean it
            // on a Mac (`-apple-system`, `BlinkMacSystemFont`) are passed over, as Chromium does
            // elsewhere: sites name a font for other systems after them.
            let is = |aliases: &[&str]| aliases.iter().any(|a| name.eq_ignore_ascii_case(a));
            let bold = query.weight >= 600;
            let id = if is(&["system-ui"]) {
                if bold { NOTO_SANS_BOLD } else { NOTO_SANS }
            } else if is(&["Open Sans"]) {
                match (bold, query.italic) {
                    (false, false) => OPEN_SANS,
                    (true, false) => OPEN_SANS_BOLD,
                    (false, true) => OPEN_SANS_ITALIC,
                    (true, true) => OPEN_SANS_BOLD_ITALIC,
                }
            } else if is(&["Arial", "Helvetica", "Liberation Sans"]) {
                liberation_sans(query)
            } else if is(&["Times New Roman", "Times", "Liberation Serif"]) {
                liberation_serif(query)
            } else if is(&["DejaVu Sans"]) {
                FontId(u16::from(bold))
            } else if is(&["DejaVu Serif"]) {
                FontId(2)
            } else if is(&["DejaVu Sans Mono"]) {
                FontId(3)
            } else {
                continue;
            };
            if self.face(id).is_some() {
                return Some(id);
            }
        }
        None
    }

    pub fn metrics(&self, font: FontId, size_px: f32) -> FontMetrics {
        let size = self.adjusted_size(font, size_px);
        let Some(face) = self.face(font) else {
            return FontMetrics {
                ascent: 0.0,
                descent: 0.0,
                line_gap: 0.0,
            };
        };
        let scale = size / face.units_per_em;
        // In font units: the line of hhea, or that of OS/2 when the font asks for it
        // (`USE_TYPO_METRICS`) or has an empty one in hhea.
        let Some(line) = face.font.metrics().h_line() else {
            return FontMetrics {
                ascent: 0.0,
                descent: 0.0,
                line_gap: 0.0,
            };
        };
        let (ascent_override, descent_override, line_gap_override) =
            self.web_metric_overrides(font.0);
        FontMetrics {
            ascent: ascent_override.map_or(line.ascender.to_f32() * scale, |ratio| ratio * size),
            descent: descent_override
                .map_or(-line.descender.to_f32() * scale, |ratio| ratio * size),
            line_gap: line_gap_override
                // A negative gap counts as none, as in the other browsers.
                .map_or(line.line_gap.to_f32().max(0.0) * scale, |ratio| {
                    ratio * size
                }),
        }
    }

    /// The `@font-face` metric overrides of the web face behind `id` (this context or a linked
    /// frame context; a variation instance uses its base face's overrides).
    fn web_metric_overrides(&self, id: u16) -> (Option<f32>, Option<f32>, Option<f32>) {
        let id = self.variation_base(FontId(id)).map_or(id, |base| base.0);
        self.with_web(id, |f| {
            (f.ascent_override, f.descent_override, f.line_gap_override)
        })
        .unwrap_or((None, None, None))
    }

    /// The `@font-face` `size-adjust` multiplier of the web face behind `id` (this context or
    /// a linked frame context; a variation instance uses its base face's). 1 for other faces.
    fn web_size_adjust(&self, id: u16) -> f32 {
        // Bundled and system faces are below the variation ids: no registry or web lookup.
        if id < VARIATION_ID_BASE {
            return 1.0;
        }
        let base = if id >= WEB_FONT_ID_BASE {
            id
        } else {
            match self.variation_base(FontId(id)) {
                Some(base) if base.0 >= WEB_FONT_ID_BASE => base.0,
                _ => return 1.0,
            }
        };
        self.with_web(base, |f| f.size_adjust).unwrap_or(1.0)
    }

    /// `size_px` (sanitized) scaled by the face's `size-adjust`: the size its outlines,
    /// advances and metrics are computed at. The product is kept finite.
    fn adjusted_size(&self, font: FontId, size_px: f32) -> f32 {
        let size = sanitize_size(size_px) * self.web_size_adjust(font.0);
        if size.is_finite() { size } else { 0.0 }
    }

    /// Whether the face itself has a glyph for `ch`. The glyphs of a run do not tell: a font that
    /// stands for a list of families gives them the id of the face they come from.
    fn has_char(&self, font: FontId, ch: char) -> bool {
        (self.face(font))
            .and_then(|face| face.font.charmap().map_unicode(ch))
            .is_some_and(|id| id.to_u32() != 0)
    }

    /// The x-height at `size_px`, in px: the height of the lowercase `x` outline above the
    /// baseline (the bundled faces carry no usable `OS/2` `sxHeight`). A face without
    /// the glyph (an icon font) has its ascent, like Chromium: `vertical-align: middle` of its
    /// icons depends on it, and the fallback face says nothing about them.
    pub fn x_height(&self, font: FontId, size_px: f32) -> f32 {
        let specified = sanitize_size(size_px);
        // The unemboldened face: `ex` does not change with a synthetic bold.
        let font = self
            .synthetic_base(font)
            .map_or(font, |i| FontId(u16::try_from(i).unwrap_or(0)));
        let size = self.adjusted_size(font, size_px);
        let top = self
            .shape(font, specified, "x")
            .glyphs
            .first()
            .filter(|_| self.has_char(font, 'x'))
            .and_then(|g| self.glyph_outline(g.font, g.glyph_id, specified))
            .and_then(|o| {
                // y-down: the highest point has the smallest y.
                o.commands
                    .iter()
                    .flat_map(|c| match *c {
                        PathCmd::MoveTo(_, y) | PathCmd::LineTo(_, y) => [Some(y), None, None],
                        PathCmd::QuadTo(_, y1, _, y) => [Some(y1), Some(y), None],
                        PathCmd::CurveTo(_, y1, _, y2, _, y) => [Some(y1), Some(y2), Some(y)],
                        PathCmd::Close => [None; 3],
                    })
                    .flatten()
                    .reduce(f32::min)
            });
        match top {
            Some(y) if y.is_finite() && y < 0.0 => -y,
            _ => self.missing_letter_height(font, size),
        }
    }

    /// The cap height at `size_px`, in px: the height of a capital letter above the baseline.
    /// Uses the font's `OS/2` `sCapHeight` when it is usable (positive, finite and at most
    /// 2 em), otherwise measures the height of the uppercase `H` outline (like
    /// [`FontContext::x_height`] measures `x`). Falls back to the ascent when the face has no such
    /// glyph or an unusable value.
    pub fn cap_height(&self, font: FontId, size_px: f32) -> f32 {
        let specified = sanitize_size(size_px);
        // The unemboldened face: trimming reads the font metrics, not the synthetic stroke.
        let font = self
            .synthetic_base(font)
            .map_or(font, |i| FontId(u16::try_from(i).unwrap_or(0)));
        let size = self.adjusted_size(font, size_px);
        if let Some(face) = self.face(font)
            && let Some(cap) = face.font.metrics().cap_height
        {
            let v = cap.to_f32() * size / face.units_per_em;
            if v.is_finite() && v > 0.0 && v <= 2.0 * size {
                return v;
            }
        }
        let top = self
            .shape(font, specified, "H")
            .glyphs
            .first()
            .filter(|_| self.has_char(font, 'H'))
            .and_then(|g| self.glyph_outline(g.font, g.glyph_id, specified))
            .and_then(|o| {
                // y-down: the highest point has the smallest y.
                o.commands
                    .iter()
                    .flat_map(|c| match *c {
                        PathCmd::MoveTo(_, y) | PathCmd::LineTo(_, y) => [Some(y), None, None],
                        PathCmd::QuadTo(_, y1, _, y) => [Some(y1), Some(y), None],
                        PathCmd::CurveTo(_, y1, _, y2, _, y) => [Some(y1), Some(y2), Some(y)],
                        PathCmd::Close => [None; 3],
                    })
                    .flatten()
                    .reduce(f32::min)
            });
        match top {
            Some(y) if y.is_finite() && y < 0.0 && -y <= 2.0 * size => -y,
            _ => self.missing_letter_height(font, size),
        }
    }

    /// The ideographic em-box and ink metrics at `size_px` (CSS Inline Layout 3 §3.2 and
    /// Appendix A.2), in px above and below the alphabetic baseline.
    ///
    /// The em-box edges come from OpenType BASE `idtp` / `ideo` on the horizontal axis (falling
    /// back through the default and Latin script entries); when one is missing the other is
    /// placed one em away, and when both are missing (or unusable) the font's ascent and
    /// descent stand in, as §A.2 suggests for CJK fonts. The ink edges come from BASE `icft` /
    /// `icfb`, else the bounding box of U+6C38 永 (also §A.2), else the em-box edges. Values
    /// outside 0..=2 em are ignored so a hostile font cannot trim a line to nonsense.
    /// Synthetic bold reads the unemboldened face, like [`FontContext::x_height`].
    pub fn ideographic_metrics(&self, font: FontId, size_px: f32) -> IdeographicMetrics {
        let specified = sanitize_size(size_px);
        let base = self
            .synthetic_base(font)
            .map_or(font, |i| FontId(u16::try_from(i).unwrap_or(0)));
        let size = self.adjusted_size(base, size_px);
        if !(size.is_finite() && size > 0.0) {
            return IdeographicMetrics::ZERO;
        }
        let fallback_metrics = self.metrics(base, size_px);
        let sane = |v: f32| {
            if v.is_finite() && v > 0.0 && v <= 2.0 * size {
                v
            } else {
                0.0
            }
        };
        let fallback_over = sane(fallback_metrics.ascent);
        let fallback_under = sane(fallback_metrics.descent);
        let fallback = IdeographicMetrics {
            over: fallback_over,
            under: fallback_under,
            ink_over: fallback_over,
            ink_under: fallback_under,
        };
        let Some(face) = self.face(base) else {
            return fallback;
        };
        let coord = |tag: skrifa::Tag| -> Option<f32> {
            use skrifa::raw::TableProvider;
            use skrifa::raw::tables::base::{BaseAxis, BaseInstance};
            let table = face.font.tables().base().ok()?;
            let instance = BaseInstance::new(table);
            for script in [*b"hani", *b"latn"] {
                if let Some(value) =
                    instance.baseline(tag, BaseAxis::Horizontal, skrifa::Tag::new(&script))
                {
                    let value = value.to_f32();
                    if value.is_finite() {
                        return Some(value * size / face.units_per_em);
                    }
                }
            }
            None
        };
        let top = |tag: skrifa::Tag| coord(tag).filter(|v| *v >= 0.0 && *v <= 2.0 * size);
        let bottom = |tag: skrifa::Tag| {
            coord(tag)
                .filter(|v| *v <= 0.0 && *v >= -2.0 * size)
                .map(|v| -v)
        };
        use skrifa::raw::tables::base::baseline_tags;
        let over_top = top(baseline_tags::IDEO_EMBOX_TOP_OR_RIGHT);
        let under_bottom = bottom(baseline_tags::IDEO_EMBOX_BOTTOM_OR_LEFT);
        // §A.2: the ideographic-over and ideographic-under baselines are 1em apart, so one
        // determines the other; with neither, the ascent and descent stand in.
        let (over, under) = match (over_top, under_bottom) {
            (Some(o), Some(u)) => (o, u),
            (Some(o), None) if o <= size => (o, size - o),
            (None, Some(u)) if u <= size => (size - u, u),
            _ => (fallback_over, fallback_under),
        };
        // §A.2: the ink edges come from icft/icfb, else the 永 outline, else the em box.
        let mut ink_over = top(baseline_tags::IDEO_FACE_TOP_OR_RIGHT);
        let mut ink_under = bottom(baseline_tags::IDEO_FACE_BOTTOM_OR_LEFT);
        if (ink_over.is_none() || ink_under.is_none())
            && let Some((measured_over, measured_under)) =
                self.measured_ideographic_ink(base, specified, size)
        {
            ink_over = ink_over.or(Some(measured_over));
            ink_under = ink_under.or(Some(measured_under));
        }
        IdeographicMetrics {
            over,
            under,
            ink_over: ink_over.unwrap_or(over),
            ink_under: ink_under.unwrap_or(under),
        }
    }

    /// The ink edges of the ideographic reference glyph U+6C38 永 at `size_px`, as distances
    /// above and below the baseline, when the face has the glyph and its outline is usable.
    fn measured_ideographic_ink(
        &self,
        font: FontId,
        specified_size: f32,
        size: f32,
    ) -> Option<(f32, f32)> {
        if !self.has_char(font, '\u{6C38}') {
            return None;
        }
        let run = self.shape(font, specified_size, "\u{6C38}");
        let glyph = run.glyphs.first()?;
        if glyph.font != font {
            return None;
        }
        let outline = self.glyph_outline(font, glyph.glyph_id, specified_size)?;
        let (min_y, max_y) = outline_y_bounds(&outline.commands)?;
        let over = (-min_y).max(0.0);
        let under = max_y.max(0.0);
        if over.is_finite()
            && over > 0.0
            && over <= 2.0 * size
            && under.is_finite()
            && under <= 2.0 * size
        {
            Some((over, under))
        } else {
            None
        }
    }

    /// What stands for the height of `x` or `H` in a face without it: the font's own ascent.
    fn missing_letter_height(&self, font: FontId, size: f32) -> f32 {
        let ascent = self.face(font).map_or(0.0, |face| {
            let line = face.font.metrics().h_line();
            line.map_or(0.0, |l| l.ascender.to_f32() * size / face.units_per_em)
        });
        if ascent.is_finite() && ascent > 0.0 {
            ascent.min(2.0 * size)
        } else {
            0.5 * size
        }
    }

    /// The CSS ideographic advance of U+6C34, falling back to one em.
    pub fn ideographic_advance(&self, font: FontId, size_px: f32, vertical: bool) -> f32 {
        let size = self.adjusted_size(font, size_px);
        let Some(face) = self.face(font) else {
            return size;
        };
        let Some(id) = face
            .font
            .charmap()
            .map_unicode('水')
            .filter(|id| id.to_u32() != 0)
        else {
            return size;
        };
        let metrics = face.font.glyph_metrics();
        let advance = if vertical {
            metrics.v_advance(id).abs()
        } else {
            metrics.h_advance(id)
        };
        if advance.is_finite() && advance > 0. {
            size * advance / face.units_per_em
        } else {
            size
        }
    }

    /// Advance of the character "0" at `size_px`, in px (the CSS `ch` unit).
    pub fn zero_advance(&self, font: FontId, size_px: f32) -> f32 {
        self.shape(font, size_px, "0").width
    }

    /// What browsers size text fields by, in px at `size_px`: the average width of a character
    /// (`OS/2` `xAvgCharWidth`, never less than the nearest whole pixel; the advance of `x`
    /// without one) and the widest one (the width of the font's bounding box, in whole pixels).
    pub fn field_chars(&self, font: FontId, size_px: f32) -> (f32, f32) {
        use skrifa::raw::TableProvider;
        let specified = sanitize_size(size_px);
        let base = self
            .synthetic_base(font)
            .map_or(font, |i| FontId(u16::try_from(i).unwrap_or(0)));
        let size = self.adjusted_size(base, size_px);
        let sane = |v: f32| (v.is_finite() && v > 0.0 && v <= 8.0 * size).then_some(v);
        let face = self.face(base);
        let average = face
            .as_ref()
            .and_then(|f| {
                let os2 = f.font.tables().os2().ok()?;
                sane(f32::from(os2.x_avg_char_width()) * size / f.units_per_em)
            })
            .unwrap_or_else(|| self.shape(base, specified, "x").width);
        let average = average.max(average.round());
        let widest = face
            .and_then(|f| {
                let head = f.font.tables().head().ok()?;
                let width = f32::from(head.x_max()) - f32::from(head.x_min());
                sane((width * size / f.units_per_em).round())
            })
            .unwrap_or(average);
        (average, widest)
    }

    /// Underline position and thickness from the font's `post` table, scaled to `size_px`. Missing, zero or implausible values (thickness outside
    /// `0..=0.5 em`, positions outside `+-2 em`) fall back to em-based defaults per line.
    pub fn decoration_metrics(&self, font: FontId, size_px: f32) -> DecorationMetrics {
        let size = self.adjusted_size(font, size_px);
        let fallback = DecorationMetrics::fallback(size);
        let Some(face) = self.face(font) else {
            return fallback;
        };
        let style = face.font.style_metrics();
        let style = style.scaled_f32(size);
        let sane = |pos: f32, thick: f32| {
            pos.is_finite()
                && thick.is_finite()
                && thick > 0.0
                && thick <= 0.5 * size
                && pos.abs() <= 2.0 * size
        };
        let (underline_offset, underline_thickness) = match style.underline() {
            // Font positions are y-up; ours are y-down.
            Some(d) if sane(d.position, d.thickness) => (-d.position, d.thickness),
            _ => (fallback.underline_offset, fallback.underline_thickness),
        };
        DecorationMetrics {
            underline_offset,
            underline_thickness,
        }
    }

    /// Shapes `text` (one line, no line breaking) at `size_px`, left to right.
    ///
    /// Font fallback (CSS Fonts 4 §5): the text is cut into grapheme clusters (a base with its
    /// combining marks, a variation selector or a ZWJ sequence stays together) and each cluster
    /// is drawn with the first face of [`FALLBACK_ORDER_NOTE`] that has glyphs for all its
    /// non-ignorable characters; failing that, the first face that has its base character; failing
    /// that, `font` itself (its `.notdef`). A cluster of only white space, controls or invisible
    /// format characters stays on the face of the cluster before it. Consecutive clusters on one
    /// face are shaped together, each [`ShapedGlyph::font`] names its face, and `cluster` is the
    /// byte offset into the whole `text`. Kerning and ligatures do not cross a face boundary.
    /// Pure ASCII text, and any text the requested face covers completely, is shaped as one run
    /// with no further work. At most [`MAX_FALLBACK_RUNS`] runs are made; the rest of the text
    /// then uses `font`.
    pub fn shape(&self, font: FontId, size_px: f32, text: &str) -> ShapedRun {
        self.shape_dir(font, size_px, text, false)
    }

    /// Shapes `text` as [`FontContext::shape`] does, right to left when `rtl`: the glyphs come
    /// in visual (left to right) order, so their clusters descend, and mirrored characters
    /// (brackets) get their mirrored glyphs (UAX #9 L4). `text` must be one bidi run (one level).
    /// With font fallback, the face sub-runs are placed right to left as well.
    pub fn shape_dir(&self, font: FontId, size_px: f32, text: &str, rtl: bool) -> ShapedRun {
        self.shape_features(font, size_px, text, rtl, &[])
    }

    /// Shapes `text` as [`FontContext::shape_dir`] does, with OpenType `features` (tag, value)
    /// applied to all of it, in order: when a tag is listed twice the later value wins. A feature
    /// the face does not have has no effect. At most [`MAX_SHAPE_FEATURES`] are used.
    pub fn shape_features(
        &self,
        font: FontId,
        size_px: f32,
        text: &str,
        rtl: bool,
        features: &[([u8; 4], u32)],
    ) -> ShapedRun {
        let features: Vec<harfrust::Feature> = features
            .iter()
            .take(MAX_SHAPE_FEATURES)
            .map(|&(tag, value)| harfrust::Feature::new(harfrust::Tag::new(&tag), value, ..))
            .collect();
        let empty = ShapedRun {
            glyphs: Vec::new(),
            width: 0.0,
        };
        if text.is_empty() || self.face(font).is_none() {
            return empty;
        }
        self.asked.text(text);
        // A web face may have a `unicode-range`, so even ASCII text needs the per-character check.
        let runs = if text.is_ascii() && !self.is_web(font) && self.stack_request(font).is_none() {
            Vec::new()
        } else {
            self.face_runs(font, text)
        };
        if runs.len() <= 1 {
            let face = runs.first().map_or(font, |r| r.1);
            return self.shape_with(face, size_px, text, 0, rtl, &features);
        }
        let parts: Vec<ShapedRun> = runs
            .iter()
            .enumerate()
            .map(|(i, &(start, face))| {
                let end = runs.get(i + 1).map_or(text.len(), |r| r.0);
                self.shape_with(face, size_px, &text[start..end], start, rtl, &features)
            })
            .collect();
        join_runs(parts, rtl)
    }

    /// Shapes `text` as [`FontContext::shape_features`] does, with `font-variant-emoji`'s
    /// `variant` applied first: [`EmojiVariant::Text`] and [`EmojiVariant::Emoji`] append
    /// U+FE0E (VS15) or U+FE0F (VS16) after every Emoji Presentation Participating Code Point
    /// that no variation selector already follows ([`emoji_variation`]) before font fallback.
    /// A face that has the base and the selector is preferred over one that has only the base;
    /// when no face has both, the selector is ignored and the first face with the base is used.
    /// A glyph's `cluster` stays a byte offset into `text`, and the work is linear in the
    /// length of `text` (at most 4 times the input is shaped).
    pub fn shape_features_emoji(
        &self,
        font: FontId,
        size_px: f32,
        text: &str,
        rtl: bool,
        features: &[([u8; 4], u32)],
        emoji: EmojiVariant,
    ) -> ShapedRun {
        let Some(vs) = emoji.variation() else {
            return self.shape_features(font, size_px, text, rtl, features);
        };
        let Some((expanded, map)) = emoji::expand(text, vs) else {
            return self.shape_features(font, size_px, text, rtl, features);
        };
        let mut run = self.shape_features(font, size_px, &expanded, rtl, features);
        emoji::remap_clusters(&mut run, &map);
        run
    }

    /// Shapes `text` as [`FontContext::shape_features_emoji`] does, with each feature in
    /// `features` applied only to characters whose Unicode code point is in its inclusive
    /// `range` (`None`: all text). Text is split at range boundaries and each run is shaped
    /// separately, so features whose ranges differ do not apply across a boundary; glyph
    /// clusters remain byte offsets into `text`. At most [`MAX_SHAPE_FEATURES`] features are
    /// used and at most [`MAX_RANGE_RUNS`] shaping runs are made (the rest of the text shares
    /// the last run's features).
    pub fn shape_features_ranged(
        &self,
        font: FontId,
        size_px: f32,
        text: &str,
        rtl: bool,
        features: &[ShapingFeature],
        emoji: EmojiVariant,
    ) -> ShapedRun {
        let empty = ShapedRun {
            glyphs: Vec::new(),
            width: 0.0,
        };
        if text.is_empty() || self.face(font).is_none() {
            return empty;
        }
        let features = &features[..features.len().min(MAX_SHAPE_FEATURES)];
        if !features.iter().any(|f| f.range.is_some()) {
            let flat: Vec<([u8; 4], u32)> = features.iter().map(|f| (f.tag, f.value)).collect();
            return self.shape_features_emoji(font, size_px, text, rtl, &flat, emoji);
        }
        // Expand emoji presentation selectors first, keeping each expanded character's range
        // membership tied to the original character it came from (an appended selector shares
        // its base's range).
        let expanded = emoji.variation().and_then(|vs| emoji::expand(text, vs));
        let (shaping_text, map) = match &expanded {
            Some((s, map)) => (s.as_str(), Some(map.as_slice())),
            None => (text, None),
        };
        let orig_segments = if map.is_some() {
            feature_segments(text, |_, c| range_mask(c, features))
        } else {
            Vec::new()
        };
        let segments = match map {
            None => feature_segments(shaping_text, |_, c| range_mask(c, features)),
            Some(map) => feature_segments_expanded(shaping_text, map, &orig_segments),
        };
        let parts: Vec<ShapedRun> = segments
            .iter()
            .map(|&(start, end, mask)| {
                let seg_features = active_features(features, mask);
                let base = u32::try_from(start).unwrap_or(u32::MAX);
                let mut run = self.shape_features(
                    font,
                    size_px,
                    &shaping_text[start..end],
                    rtl,
                    &seg_features,
                );
                for g in &mut run.glyphs {
                    g.cluster = g.cluster.saturating_add(base);
                }
                run
            })
            .collect();
        let mut out = join_runs(parts, rtl);
        if let Some(map) = map {
            emoji::remap_clusters(&mut out, map);
        }
        out
    }

    /// The id a lookup of `font` ends up using: itself when it names a loaded face, else 0.
    fn resolve(&self, font: FontId) -> FontId {
        if font.0 < FIRST_DYNAMIC_FONT_ID
            || self.variation_base(font).is_some()
            || (font.0 >= WEB_FONT_ID_BASE && self.face(font).is_some())
            || (font.0 < WEB_FONT_ID_BASE
                && self
                    .system
                    .as_ref()
                    .is_some_and(|s| s.face(system_base_id(font.0)).is_some()))
        {
            font
        } else {
            FontId(0)
        }
    }

    fn face_index(&self, font: FontId) -> usize {
        if let Some(base) = self.synthetic_base(font) {
            return base;
        }
        match font {
            FontId(i) if (LIBERATION_SANS.0..FIRST_DYNAMIC_FONT_ID).contains(&i) => {
                usize::from(i - 2)
            }
            FontId(i @ 0..=3) => usize::from(i),
            _ => 0,
        }
    }

    /// `(byte offset, face)` runs of `text`. Empty or one entry on `font` when no fallback is
    /// needed; the first run always starts at 0.
    fn face_runs(&self, font: FontId, text: &str) -> Vec<(usize, FontId)> {
        let font = self.resolve(font);
        // The requested face (a synthetic bold stays synthetic), the system faces matched by name,
        // the real bundled faces, then system
        // faces loaded as script fallbacks; failing all of them a new fallback is looked up.
        let mut order: Vec<FontId> = vec![font];
        // The other faces of a web face's family (same family, other subsets or weights), best
        // match for the requested face first.
        let stack = self.stack_request(font);
        let web_id = self.variation_base(font).map_or(font.0, |base| base.0);
        if let Some(request) = &stack {
            order = self.stack_faces(request);
        } else if self.is_web(font)
            && let Ok(web) = self.web.read()
            && let Some((family, weight, italic, width)) = web.query_of(web_id)
        {
            order.extend(
                web.ordered(&family, weight, italic, width)
                    .into_iter()
                    .filter_map(|i| web.id_of(i))
                    .map(FontId),
            );
        }
        // The real faces in id order, without the one a synthetic bold is made from.
        let own = self.glyph_font(font);
        let skip = self.synthetic_base(own);
        // What Liberation lacks comes from the DejaVu face of its kind and weight.
        let cousins: &[u16] = match own {
            LIBERATION_SANS_BOLD | LIBERATION_SANS_BOLD_ITALIC => &[1],
            LIBERATION_SERIF | LIBERATION_SERIF_ITALIC => &[2],
            LIBERATION_SERIF_BOLD | LIBERATION_SERIF_BOLD_ITALIC => &[SYNTHETIC_BOLD_SERIF.0, 1],
            _ => &[],
        };
        let bundled = (0..4usize)
            .filter(move |&i| Some(i) != skip)
            .filter_map(|i| u16::try_from(i).ok());
        let bundled = cousins.iter().copied().chain(bundled);
        match &self.system {
            Some(system) => order.extend(
                system
                    .named_ids()
                    .into_iter()
                    .chain(bundled)
                    .chain(system.fallback_ids())
                    .map(FontId),
            ),
            None => order.extend(bundled.map(FontId)),
        }
        let mut seen = std::collections::HashSet::new();
        order.retain(|id| seen.insert(id.0));
        let covers = |id: FontId, c: char| {
            if self.is_web(id) {
                return self.web_covers(id.0, c);
            }
            self.face(id).is_some_and(|f| f.covers(c))
        };
        // A regular face of the system that stands in for a bold one is emboldened.
        let bold = match &stack {
            Some(request) => request.wants_synthetic_bold(),
            None => self.is_bold_face(own),
        };
        let embolden = |id: FontId| {
            if bold && id != own && self.can_embolden(id) {
                FontId(id.0 + SYSTEM_BOLD_OFFSET)
            } else {
                id
            }
        };
        // The faces of a stack as its style wants them, made when a character needs one.
        let mut styled: Vec<(FontId, FontId)> = Vec::new();
        let mut style = |id: FontId| match &stack {
            Some(request) if id.0 >= WEB_FONT_ID_BASE => {
                if let Some(&(_, face)) = styled.iter().find(|(from, _)| *from == id) {
                    return face;
                }
                let face = self.instance(id, request);
                styled.push((id, face));
                face
            }
            _ => embolden(id),
        };
        let mut runs: Vec<(usize, FontId)> = Vec::new();
        // White space before any text is that of the first face with a space.
        let mut current = order
            .iter()
            .copied()
            .find(|&id| covers(id, ' '))
            .map_or(own, &mut style);
        for (start, cluster) in text.grapheme_indices(true) {
            // VS15 / VS16 on an emoji presentation participating base decide the face too: the
            // face must have the selector as well, else the `or_else` below ignores it.
            let base = cluster.chars().find(|&c| !is_neutral(c));
            let vs_decides = base.is_some_and(emoji::is_emoji_presentation_participating);
            let required = || {
                cluster.chars().filter(move |&c| {
                    !is_neutral(c) || (vs_decides && matches!(c, '\u{fe0e}' | '\u{fe0f}'))
                })
            };
            // Emoji presentation prefers a colour face. A web face listed before any colour
            // face still wins: the page chose it.
            let color = emoji::wants_emoji_presentation(cluster)
                .then(|| {
                    let plain = || cluster.chars().filter(|&c| !is_neutral(c));
                    let base = plain().next()?;
                    if let Some(id) = order.iter().copied().find(|&id| {
                        (self.is_web(id) || self.is_color_face(id))
                            && plain().all(|c| covers(id, c))
                    }) {
                        return Some(id);
                    }
                    let found = self.system.as_ref()?.emoji_fallback(base)?;
                    if !order.contains(&found) {
                        order.push(found);
                    }
                    Some(found)
                })
                .flatten();
            let face = if let Some(id) = color {
                style(id)
            } else if required().next().is_none() {
                // White space stays with the text before it where that face is for it at all;
                // the wide space of an emoji face is not used after an emoji.
                let space = cluster.chars().next().filter(|c| c.is_whitespace());
                match space {
                    Some(c)
                        if (self.is_web(current) && !covers(current, c))
                            || (current != own && self.is_color_face(current)) =>
                    {
                        order
                            .iter()
                            .copied()
                            .find(|&id| covers(id, c))
                            .map_or(current, &mut style)
                    }
                    _ => current,
                }
            } else {
                order
                    .iter()
                    .copied()
                    .find(|&id| required().all(|c| covers(id, c)))
                    .or_else(|| {
                        let base = required().next()?;
                        order.iter().copied().find(|&id| covers(id, base))
                    })
                    .map(|id| {
                        // Loaded for another script: a better face may have this one.
                        let Some(system) = &self.system else {
                            return id;
                        };
                        let better = (required().next())
                            .filter(|&c| system::is_east_asian(c) && !covers(id, system::HAN))
                            .filter(|_| system.fallback_ids().contains(&id.0))
                            .and_then(|c| self.system_fallback(c))
                            .filter(|&other| required().all(|c| covers(other, c)));
                        let face = better.unwrap_or(id);
                        if !order.contains(&face) {
                            order.push(face);
                        }
                        face
                    })
                    .or_else(|| {
                        // No loaded face has the base character: ask the system's fallback.
                        let base = required().next()?;
                        let found = self.system_fallback(base)?;
                        if !order.contains(&found) {
                            order.push(found);
                        }
                        Some(found)
                    })
                    .map_or(own, &mut style)
            };
            match runs.last() {
                None => runs.push((0, face)),
                Some(&(_, last)) if last != face => {
                    if runs.len() + 1 >= MAX_FALLBACK_RUNS {
                        // Cap reached: the rest uses the requested face.
                        if last != own {
                            runs.push((start, own));
                        }
                        break;
                    }
                    runs.push((start, face));
                }
                Some(_) => {}
            }
            current = face;
        }
        runs
    }

    /// Whether `font` has colour glyphs (embedded colour bitmaps or COLR v0).
    fn is_color_face(&self, font: FontId) -> bool {
        self.face(font).is_some_and(|f| f.is_color())
    }

    /// A system face with a glyph for `c` (script-based fallback), loading it on first use.
    fn system_fallback(&self, c: char) -> Option<FontId> {
        let query = FontQuery {
            family: Family::SansSerif,
            weight: 400,
            italic: false,
        };
        self.system.as_ref()?.fallback_for(c, &query)
    }

    /// Shapes `text` with one face, right to left when `rtl`; clusters are offset by `base` bytes.
    /// The face's `@font-face` `font-feature-settings` defaults come first (those of the style
    /// win for a tag); a ranged default applies only to the characters in its range, splitting
    /// the run at range boundaries under [`MAX_RANGE_RUNS`].
    fn shape_with(
        &self,
        font: FontId,
        size_px: f32,
        text: &str,
        base: usize,
        rtl: bool,
        features: &[harfrust::Feature],
    ) -> ShapedRun {
        let base_id = self.variation_base(font).unwrap_or(font).0;
        let face_features: Vec<ShapingFeature> = if base_id >= WEB_FONT_ID_BASE {
            self.with_web(base_id, |f| {
                (!f.features.is_empty()).then(|| f.features.clone())
            })
            .flatten()
            .unwrap_or_default()
        } else {
            Vec::new()
        };
        // The style's entry wins for a tag: the face's default for that tag is not used at
        // all, including its range boundaries.
        let face_features: Vec<ShapingFeature> = face_features
            .into_iter()
            .filter(|f| {
                let tag = harfrust::Tag::new(&f.tag);
                !features.iter().any(|s| s.tag == tag)
            })
            .collect();
        if face_features.is_empty() {
            return self.shape_with_flat(font, size_px, text, base, rtl, features);
        }
        if !face_features.iter().any(|f| f.range.is_some()) {
            let flat: Vec<([u8; 4], u32)> =
                face_features.iter().map(|f| (f.tag, f.value)).collect();
            let merged = merge_face_features(&flat, features);
            return self.shape_with_flat(font, size_px, text, base, rtl, &merged);
        }
        let face_features = &face_features[..face_features.len().min(MAX_SHAPE_FEATURES)];
        // An emoji variation selector added by `font-variant-emoji` shares its base's mask.
        let mut prev_mask = 0u64;
        let segments = feature_segments(text, |_, c| {
            let mask = if matches!(c, '\u{fe0e}' | '\u{fe0f}') {
                prev_mask
            } else {
                range_mask(c, face_features)
            };
            prev_mask = mask;
            mask
        });
        let parts: Vec<ShapedRun> = segments
            .into_iter()
            .map(|(start, end, mask)| {
                let active = active_features(face_features, mask);
                let merged = merge_face_features(&active, features);
                self.shape_with_flat(
                    font,
                    size_px,
                    &text[start..end],
                    base.saturating_add(start),
                    rtl,
                    &merged,
                )
            })
            .collect();
        join_runs(parts, rtl)
    }

    /// Shapes `text` with one face and the final flat feature list.
    fn shape_with_flat(
        &self,
        font: FontId,
        size_px: f32,
        text: &str,
        base: usize,
        rtl: bool,
        features: &[harfrust::Feature],
    ) -> ShapedRun {
        let empty = ShapedRun {
            glyphs: Vec::new(),
            width: 0.0,
        };
        let Some(face) = self.face(font) else {
            return empty;
        };
        let size = self.adjusted_size(font, size_px);
        let scale = size / face.units_per_em;
        // Taken out of the cell (not borrowed), so a panic or an early return just frees it.
        let reuse = face.keep_plans;
        let mut buffer = reuse
            .then(|| SHAPE_BUFFER.with(|cell| cell.borrow_mut().take()))
            .flatten()
            .unwrap_or_default();
        buffer.reset();
        buffer.push_str(text);
        buffer.guess_segment_properties();
        buffer.set_direction(if rtl {
            harfrust::Direction::RightToLeft
        } else {
            harfrust::Direction::LeftToRight
        });
        // Shaping runs in font units; advances and offsets are scaled below.
        let shaper_font = harfrust::ShaperFont::new(&face.font);
        let plan = face.plan(
            buffer.direction(),
            buffer.script(),
            buffer.language(),
            features,
        );
        if harfrust::shape(
            &shaper_font,
            &mut buffer,
            harfrust::ShapeOptions::new()
                .features(features)
                .plan(Some(&plan)),
        )
        .is_err()
        {
            return empty;
        }
        let base = u32::try_from(base).unwrap_or(u32::MAX);
        let mut width = 0.0;
        let extra = if self.synthetic_base(font).is_some() {
            synthetic_bold_extra(size)
        } else {
            0.0
        };
        let glyphs: Vec<ShapedGlyph> = buffer
            .glyph_infos()
            .iter()
            .zip(buffer.glyph_positions())
            .map(|(info, pos)| {
                let mut x_advance = pos.x_advance as f32 * scale;
                // Combining marks and other zero-width glyphs stay zero-width.
                if x_advance > 0.0 {
                    x_advance += extra;
                }
                width += x_advance;
                ShapedGlyph {
                    font,
                    // Glyph ids are 16-bit in TrueType fonts.
                    glyph_id: u16::try_from(info.glyph_id).unwrap_or(0),
                    cluster: info.cluster.saturating_add(base),
                    x_advance,
                    x_offset: pos.x_offset as f32 * scale,
                    y_offset: pos.y_offset as f32 * scale,
                }
            })
            .collect();
        if reuse && text.len() <= MAX_KEPT_BUFFER_ITEMS && buffer.len() <= MAX_KEPT_BUFFER_ITEMS {
            buffer.reset();
            SHAPE_BUFFER.with(|cell| *cell.borrow_mut() = Some(buffer));
        }
        ShapedRun { glyphs, width }
    }

    /// Outline of a glyph at `size_px`; `None` for empty glyphs (e.g. space).
    pub fn glyph_outline(&self, font: FontId, glyph_id: u16, size_px: f32) -> Option<GlyphOutline> {
        let font = self.glyph_font(font);
        let face = self.face(font)?;
        let size = self.adjusted_size(font, size_px);
        let scale = size / face.units_per_em;
        let outline = match &face {
            FaceRef::Bundled(f) => f.bundled_outline(self.face_index(font), glyph_id, scale),
            FaceRef::System(f) => f.draw_outline(glyph_id, scale),
        }?;
        if self.synthetic_base(font).is_some() {
            // Grow by half the stroke on every side and move right by it, so the ink stays inside
            // the (widened) advance box.
            let e = synthetic_bold_extra(size) / 2.0;
            return Some(outline.emboldened(e).shifted(e));
        }
        if self.emboldens(font) {
            return Some(outline.emboldened(synthetic_bold_extra(size) / 2.0));
        }
        Some(outline)
    }

    /// The COLR v0 layers of `glyph_id` in paint order (at most [`MAX_COLOR_LAYERS`]), or `None`
    /// when the face has no COLR v0 colour glyph for it (no COLR table, a COLR v1 glyph, a
    /// malformed table, or more layers than the cap): the glyph is drawn with its monochrome
    /// outline then.
    pub fn color_layers(&self, font: FontId, glyph_id: u16) -> Option<Vec<ColorLayer>> {
        let face = self.face(font)?;
        let glyph = face.font.color_glyphs().get_with_version(
            skrifa::GlyphId::new(u32::from(glyph_id)),
            skrifa::font::glyph::color::ColorVersion::V0,
        )?;
        let mut sink = LayerSink {
            layers: Vec::new(),
            too_many: false,
        };
        glyph.paint(&mut sink).ok()?;
        if sink.too_many || sink.layers.is_empty() {
            return None;
        }
        Some(sink.layers)
    }

    /// Resolves the CPAL palette of `font` for a text run: the palette `base` picks (`Default`
    /// is palette 0; `Light`/`Dark` the first palette typed for light/dark backgrounds, else
    /// palette 0; `Index(n)` palette `n`, else palette 0), then each `(index, rgba)` override
    /// replaces the colour of that palette entry (an index past the last entry is ignored).
    /// `None` when the face has no usable CPAL table, so colour glyphs stay monochrome.
    pub fn color_palette(
        &self,
        font: FontId,
        base: PaletteBase,
        overrides: &[(u32, [u8; 4])],
    ) -> Option<ColorPalette> {
        let face = self.face(font)?;
        let palettes = face.font.palettes();
        if palettes.is_empty() {
            return None;
        }
        let count = palettes.len();
        let index = match base {
            PaletteBase::Default => 0,
            PaletteBase::Index(n) => {
                if n < count {
                    n
                } else {
                    0
                }
            }
            PaletteBase::Light | PaletteBase::Dark => {
                use skrifa::font::glyph::color::PaletteType;
                let flag = match base {
                    PaletteBase::Light => PaletteType::USABLE_WITH_LIGHT_BACKGROUND,
                    _ => PaletteType::USABLE_WITH_DARK_BACKGROUND,
                };
                (0..count)
                    .find(|&i| {
                        palettes
                            .get(i)
                            .and_then(|p| p.palette_type())
                            .is_some_and(|t| t.contains(flag))
                    })
                    .unwrap_or(0)
            }
        };
        let palette = palettes.get(index)?;
        let mut entries: Vec<[u8; 4]> = palette
            .colors()
            .iter()
            .take(MAX_COLOR_PALETTE_ENTRIES)
            .map(|c| [c.red, c.green, c.blue, c.alpha])
            .collect();
        for &(i, rgba) in overrides {
            if let Some(slot) = usize::try_from(i).ok().and_then(|i| entries.get_mut(i)) {
                *slot = rgba;
            }
        }
        (!entries.is_empty()).then_some(ColorPalette { entries })
    }
}

/// The lowest and highest y (y-down, in px) of a glyph outline, or `None` when it has none.
fn outline_y_bounds(commands: &[PathCmd]) -> Option<(f32, f32)> {
    let mut min = f32::INFINITY;
    let mut max = f32::NEG_INFINITY;
    for command in commands {
        let ys = match *command {
            PathCmd::MoveTo(_, y) | PathCmd::LineTo(_, y) => [Some(y), None, None],
            PathCmd::QuadTo(_, y1, _, y) => [Some(y1), Some(y), None],
            PathCmd::CurveTo(_, y1, _, y2, _, y) => [Some(y1), Some(y2), Some(y)],
            PathCmd::Close => [None; 3],
        };
        for y in ys.into_iter().flatten() {
            if y.is_finite() {
                min = min.min(y);
                max = max.max(y);
            }
        }
    }
    (min <= max).then_some((min, max))
}

/// Whether `c` is a variation selector (U+FE00..U+FE0F, U+E0100..U+E01EF): these never decide
/// the face of a cluster except VS15 / VS16 on an emoji presentation participating base, which
/// `face_runs` requires of the face too.
fn is_variation_selector(c: char) -> bool {
    matches!(c, '\u{fe00}'..='\u{fe0f}' | '\u{e0100}'..='\u{e01ef}')
}

/// Characters that never decide the face of a cluster: white space, controls and invisible
/// format characters (soft hyphen, zero-width space and joiners, direction marks, word joiner,
/// invisible operators, variation selectors, BOM).
fn is_neutral(c: char) -> bool {
    c.is_whitespace()
        || c.is_control()
        || matches!(
            c,
            '\u{ad}'
                | '\u{200b}'..='\u{200f}'
                | '\u{202a}'..='\u{202e}'
                | '\u{2060}'..='\u{2064}'
                | '\u{fe00}'..='\u{fe0f}'
                | '\u{feff}'
                | '\u{e0100}'..='\u{e01ef}'
        )
}

// These slots are shared only by the immutable faces in with_bundled_fonts.
// The first 128 glyphs cover the ASCII repertoire of each bundled face. Cache
// y-down coordinates in font units so neither size nor synthetic weight adds keys.
const BUNDLED_GLYPHS: usize = 128;
const MAX_CACHED_COMMANDS: usize = 64;
type OutlineSlot = OnceLock<Option<Box<[PathCmd]>>>;
static OUTLINES: [[OutlineSlot; BUNDLED_GLYPHS]; BUNDLED.len()] =
    [const { [const { OnceLock::new() }; BUNDLED_GLYPHS] }; BUNDLED.len()];

impl Face {
    fn draw_outline(&self, glyph_id: u16, scale: f32) -> Option<GlyphOutline> {
        let mut builder = OutlineSink {
            scale,
            commands: Vec::new(),
        };
        let scaler = skrifa::ScalerFont::unhinted(self.font.clone(), None);
        let outline = scaler.outline(skrifa::GlyphId::new(u32::from(glyph_id)))?;
        outline
            .draw(skrifa::DrawMemory::Scratch, &mut builder)
            .ok()?;
        (!builder.commands.is_empty()).then_some(GlyphOutline {
            commands: builder.commands,
        })
    }

    fn bundled_outline(&self, index: usize, glyph_id: u16, scale: f32) -> Option<GlyphOutline> {
        let Some(slot) = OUTLINES
            .get(index)
            .and_then(|row| row.get(usize::from(glyph_id)))
        else {
            return self.draw_outline(glyph_id, scale);
        };
        // An empty slice represents a glyph without ink. None leaves an
        // oversized outline on the uncached path even on subsequent calls.
        let Some(path) = slot.get_or_init(|| {
            let path = self
                .draw_outline(glyph_id, 1.0)
                .map(|o| o.commands)
                .unwrap_or_default();
            (path.len() <= MAX_CACHED_COMMANDS).then(|| path.into_boxed_slice())
        }) else {
            return self.draw_outline(glyph_id, scale);
        };
        if path.is_empty() {
            return None;
        }
        let commands = path
            .iter()
            .map(|cmd| match *cmd {
                PathCmd::MoveTo(x, y) => PathCmd::MoveTo(x * scale, y * scale),
                PathCmd::LineTo(x, y) => PathCmd::LineTo(x * scale, y * scale),
                PathCmd::QuadTo(a, b, x, y) => {
                    PathCmd::QuadTo(a * scale, b * scale, x * scale, y * scale)
                }
                PathCmd::CurveTo(a, b, c, d, x, y) => PathCmd::CurveTo(
                    a * scale,
                    b * scale,
                    c * scale,
                    d * scale,
                    x * scale,
                    y * scale,
                ),
                PathCmd::Close => PathCmd::Close,
            })
            .collect();
        Some(GlyphOutline { commands })
    }
}

/// Scales font units to px and flips y (font space is y-up, output is y-down).
struct OutlineSink {
    scale: f32,
    commands: Vec<PathCmd>,
}

impl OutlineSink {
    fn x(&self, v: f32) -> f32 {
        v * self.scale
    }
    fn y(&self, v: f32) -> f32 {
        -v * self.scale
    }
}

impl skrifa::PathSink for OutlineSink {
    fn move_to(&mut self, x: f32, y: f32) {
        self.commands.push(PathCmd::MoveTo(self.x(x), self.y(y)));
    }
    fn line_to(&mut self, x: f32, y: f32) {
        self.commands.push(PathCmd::LineTo(self.x(x), self.y(y)));
    }
    fn quad_to(&mut self, x1: f32, y1: f32, x: f32, y: f32) {
        self.commands.push(PathCmd::QuadTo(
            self.x(x1),
            self.y(y1),
            self.x(x),
            self.y(y),
        ));
    }
    fn curve_to(&mut self, x1: f32, y1: f32, x2: f32, y2: f32, x: f32, y: f32) {
        self.commands.push(PathCmd::CurveTo(
            self.x(x1),
            self.y(y1),
            self.x(x2),
            self.y(y2),
            self.x(x),
            self.y(y),
        ));
    }
    fn close(&mut self) {
        self.commands.push(PathCmd::Close);
    }
}

/// Line-break opportunities per UAX #14, in increasing offset order, but between two visible ASCII
/// characters those of browsers (see [`ascii_break`]).
///
/// Offset 0 and the end of the text are not reported (end of text is implicit).
pub fn break_opportunities(text: &str) -> Vec<BreakOpportunity> {
    if let Some(simple) = simple_breaks(text) {
        return simple;
    }
    let bytes = text.as_bytes();
    let ascii = |i: usize| {
        let (a, b) = (*bytes.get(i.checked_sub(1)?)?, *bytes.get(i)?);
        let before = i.checked_sub(2).and_then(|i| bytes.get(i)).copied();
        (a.is_ascii_graphic() && b.is_ascii_graphic()).then(|| ascii_break(before, a, b))
    };
    let mut out: Vec<BreakOpportunity> = unicode_linebreak::linebreaks(text)
        .filter(|&(offset, _)| offset > 0 && offset < text.len() && ascii(offset).is_none())
        .map(|(offset, op)| BreakOpportunity {
            offset,
            mandatory: op == unicode_linebreak::BreakOpportunity::Mandatory,
        })
        .collect();
    let found = out.len();
    out.extend(
        (1..bytes.len())
            .filter(|&i| ascii(i) == Some(true))
            .map(|offset| BreakOpportunity {
                offset,
                mandatory: false,
            }),
    );
    if found < out.len() {
        out.sort_unstable_by_key(|b| b.offset);
    }
    out
}

/// Whether a line may break between the visible ASCII characters `a` and `b`, with `before` in
/// front of them. Browsers have a table of their own for these, which older pages rely on, and
/// UAX #14 differs from it: it breaks after `/` and `!` and in `}a`, and not in `)(`. The rules here
/// give what Chromium does for every pair: a break after `-` and `?`, though not before a
/// closing character and not in what may be a negative number, and one before an opening bracket
/// that follows anything but a letter, a digit or one of ``$'(/<@[^_`{``.
fn ascii_break(before: Option<u8>, a: u8, b: u8) -> bool {
    match a {
        b'-' if b.is_ascii_digit() => before.is_some_and(|c| c.is_ascii_alphanumeric()),
        b'-' => !matches!(
            b,
            b'!' | b')' | b',' | b'.' | b'/' | b':' | b';' | b'?' | b']' | b'}'
        ),
        b'?' => !matches!(
            b,
            b'!' | b'"' | b'\'' | b')' | b',' | b'.' | b'/' | b':' | b';' | b'?' | b']' | b'}'
        ),
        b'$' | b'\'' | b'(' | b'/' | b'<' | b'@' | b'[' | b'^' | b'_' | b'`' | b'{' => false,
        _ => !a.is_ascii_alphanumeric() && matches!(b, b'(' | b'<' | b'[' | b'{'),
    }
}

/// The class of each ASCII byte for [`simple_breaks`]: 0 for a character it does not handle, 1
/// for a space (SP), 2 for a letter (AL), digit (NU) or `'` `"` (QU), which a space is broken
/// before, and 3 for `,` `.` `:` `;` (IS) and `)` (CP), which nothing is broken before.
const SIMPLE_BREAK_CLASS: [u8; 128] = {
    let mut table = [0u8; 128];
    let mut b = 0u8;
    while b < 128 {
        table[b as usize] = match b {
            b' ' => 1,
            b'\'' | b'"' => 2,
            b',' | b'.' | b':' | b';' | b')' => 3,
            _ if b.is_ascii_alphanumeric() => 2,
            _ => 0,
        };
        b += 1;
    }
    table
};

/// [`SIMPLE_BREAK_CLASS`] of `b`, 0 beyond ASCII.
fn simple_break_class(b: u8) -> u8 {
    SIMPLE_BREAK_CLASS.get(usize::from(b)).copied().unwrap_or(0)
}

/// Whether `b` is one of the ASCII characters [`simple_breaks`] handles: a letter (UAX #14 class
/// AL), a digit (NU), a space (SP), `,` `.` `:` `;` (IS), `'` `"` (QU) or `)` (CP).
#[cfg(test)]
fn is_simple_break_byte(b: u8) -> bool {
    simple_break_class(b) != 0
}

/// [`break_opportunities`] of text made only of the characters [`SIMPLE_BREAK_CLASS`] handles
/// (most running text in Latin script), without the general UAX #14 state machine; `None` for
/// any other text. Among these classes the only break is the one of LB18, after spaces, and only
/// before a letter, digit or quote: IS and CP are never broken before, even after a space
/// (LB13), AL, NU, IS, QU and CP never break between each other (LB19, LB23, LB25, LB28, LB29,
/// LB30) nor before a space (LB7), and nothing here is mandatory. Checked against
/// `unicode_linebreak` for every string of these characters up to a length, and for random
/// longer ones (see the tests).
fn simple_breaks(text: &str) -> Option<Vec<BreakOpportunity>> {
    let bytes = text.as_bytes();
    // About one break per word: room for words of five letters and a space.
    let mut out = Vec::with_capacity(bytes.len() / 6);
    let mut after_space = false;
    for (i, &b) in bytes.iter().enumerate() {
        match simple_break_class(b) {
            0 => return None,
            1 => {
                after_space = true;
                continue;
            }
            2 if after_space => out.push(BreakOpportunity {
                offset: i,
                mandatory: false,
            }),
            _ => {}
        }
        after_space = false;
    }
    Some(out)
}

/// Whether there is no soft wrap opportunity between an atomic inline and the adjacent character
/// (CSS Text 3 §5.1): an atomic inline has opportunities on both sides even next to characters
/// that normally suppress them, including U+00A0, except next to a character of the UAX #14
/// classes GL (glue, such as U+0F12 or U+202F), WJ (word joiner) or ZWJ. Pass `None` for the
/// side that is the atomic inline.
pub fn object_break_forbidden(before: Option<char>, after: Option<char>) -> bool {
    use unicode_linebreak::BreakClass as C;
    let glued = |c: char| {
        c != '\u{A0}'
            && matches!(
                unicode_linebreak::break_property(c as u32),
                C::WordJoiner | C::NonBreakingGlue | C::ZeroWidthJoiner
            )
    };
    before.is_some_and(glued) || after.is_some_and(glued)
}

/// Line-break opportunities for `word-break: break-all` (CSS Text 3 §5.2): every letter or digit
/// is treated as an ideograph (UAX #14 class ID), so a break is allowed between any two of them
/// but still not before closing punctuation, inside a combining sequence or around no-break
/// characters. Offsets refer to `text`, as for [`break_opportunities`].
pub fn break_opportunities_break_all(text: &str) -> Vec<BreakOpportunity> {
    // U+4E00 is class ID and three bytes long, so offsets are mapped back through `starts`.
    let mut mapped = String::with_capacity(text.len());
    let mut starts: Vec<(usize, usize)> = Vec::with_capacity(text.len());
    for (offset, c) in text.char_indices() {
        starts.push((mapped.len(), offset));
        mapped.push(if c.is_alphanumeric() { '\u{4E00}' } else { c });
    }
    starts.push((mapped.len(), text.len()));
    break_opportunities(&mapped)
        .into_iter()
        .filter_map(|bo| {
            let i = starts.binary_search_by_key(&bo.offset, |s| s.0).ok()?;
            Some(BreakOpportunity {
                offset: starts[i].1,
                mandatory: bo.mandatory,
            })
        })
        .filter(|bo| bo.offset > 0 && bo.offset < text.len())
        .collect()
}

/// Byte offsets strictly inside `text` that are extended grapheme cluster boundaries (UAX #29),
/// ascending. Used for `line-break: anywhere`.
pub fn grapheme_boundaries(text: &str) -> Vec<usize> {
    text.grapheme_indices(true)
        .map(|(i, _)| i)
        .filter(|&i| i > 0)
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn q(family: Family, weight: u16, italic: bool) -> FontQuery {
        FontQuery {
            family,
            weight,
            italic,
        }
    }

    #[test]
    fn x_height_and_zero_advance_of_bundled_faces() {
        let ctx = FontContext::with_bundled_fonts();
        // DejaVu: 2048 units per em; x-height 1120 (1063 for serif), "0" advance 1303 (1425
        // bold sans, 1233 mono).
        let want = [
            (0, 1120.0, 1303.0),
            (1, 1120.0, 1425.0),
            (2, 1063.0, 1303.0),
            (3, 1120.0, 1233.0),
        ];
        for (id, x, zero) in want {
            let f = FontId(id);
            assert!((ctx.x_height(f, 2048.0) - x).abs() < 1.0, "face {id}");
            assert!(
                (ctx.zero_advance(f, 2048.0) - zero).abs() < 1.0,
                "face {id}"
            );
            // Scales linearly; hostile sizes give 0.
            assert!((ctx.x_height(f, 20.48) - x / 100.0).abs() < 0.01);
            assert_eq!(ctx.x_height(f, f32::NAN), 0.0);
            assert_eq!(ctx.zero_advance(f, -1.0), 0.0);
        }
    }

    #[test]
    fn kerning_is_an_optional_feature() {
        let ctx = FontContext::with_bundled_fonts();
        let f = ctx.select(&q(Family::SansSerif, 400, false));
        let size = 100.0;
        // The bundled sans kerns "AV" by default, and turning `kern` off makes it wider.
        let kerned = ctx.shape(f, size, "AV");
        let unkerned = ctx.shape_features(f, size, "AV", false, &[(*b"kern", 0)]);
        assert_eq!(kerned.glyphs.len(), unkerned.glyphs.len());
        assert!(
            unkerned.width > kerned.width + 1.0,
            "{} vs {}",
            unkerned.width,
            kerned.width
        );
        // Asking for `kern` (as `font-kerning: normal` does) is the default; the last value
        // of a tag wins, as in the shaper.
        let on = ctx.shape_features(f, size, "AV", false, &[(*b"kern", 1)]);
        assert!((on.width - kerned.width).abs() < 0.01, "{}", on.width);
        let off = ctx.shape_features(f, size, "AV", false, &[(*b"kern", 1), (*b"kern", 0)]);
        assert!((off.width - unkerned.width).abs() < 0.01, "{}", off.width);
    }

    #[test]
    fn decoration_metrics_are_sane_for_every_bundled_face() {
        let ctx = FontContext::with_bundled_fonts();
        for id in 0..4 {
            let m = ctx.decoration_metrics(FontId(id), 100.0);
            // Below the baseline, and thin.
            assert!(
                m.underline_offset > 0.0 && m.underline_offset < 30.0,
                "{m:?}"
            );
            let t = m.underline_thickness;
            assert!(t > 0.5 && t < 15.0, "{m:?}");
            // Scales linearly.
            let half = ctx.decoration_metrics(FontId(id), 50.0);
            assert!((half.underline_thickness * 2.0 - m.underline_thickness).abs() < 0.01);
        }
    }

    #[test]
    fn crossing_is_the_extent_of_the_outline_in_a_band() {
        use PathCmd::*;
        // A triangle with its point 10 below the baseline, then a curve that dips to 5.
        let o = GlyphOutline {
            commands: vec![
                MoveTo(0.0, -10.0),
                LineTo(20.0, -10.0),
                LineTo(10.0, 10.0),
                Close,
                MoveTo(30.0, 0.0),
                QuadTo(35.0, 10.0, 40.0, 0.0),
                Close,
            ],
        };
        let near = |band, want: (f32, f32)| {
            let (l, r) = o.crossing(band).unwrap();
            assert!(
                (l - want.0).abs() < 0.2 && (r - want.1).abs() < 0.2,
                "{band:?}: {l} {r}"
            );
        };
        near((6.0, 8.0), (8.0, 12.0));
        near((-10.0, -9.0), (0.0, 20.0));
        near((4.0, 5.5), (7.0, 37.2));
        assert_eq!(o.crossing((10.0, 12.0)), None);
        assert_eq!(o.crossing((-12.0, -10.0)), None);
        assert_eq!(o.crossing((f32::NAN, 1.0)), None);
        assert_eq!(GlyphOutline { commands: vec![] }.crossing((0.0, 1.0)), None);
    }

    #[test]
    fn decoration_metrics_degenerate_inputs() {
        let ctx = FontContext::with_bundled_fonts();
        for size in [0.0, -5.0, f32::NAN, f32::INFINITY] {
            let m = ctx.decoration_metrics(FontId(0), size);
            assert!(m.underline_offset.is_finite() && m.underline_thickness.is_finite());
        }
        let f = DecorationMetrics::fallback(20.0);
        assert_eq!(f.underline_offset, 2.0);
        // Unknown font id falls back to face 0.
        let m = ctx.decoration_metrics(FontId(99), 16.0);
        assert_eq!(m, ctx.decoration_metrics(FontId(0), 16.0));
    }

    #[test]
    fn shaping_plans_are_reused_and_capped() {
        // The same runs shaped by a context that kept its plans and by fresh contexts (which
        // build every plan anew) give the same glyphs, also past the cap on kept plans.
        let ctx = FontContext::with_bundled_fonts();
        let runs = |i: u32| {
            let features = [(*b"liga", i % 2), (*b"kern", (i / 2) % 2), (*b"ss01", i)];
            let text = [
                "office affluent",
                "AVATAR To.",
                "\u{5e9}\u{5dc}\u{5d5}\u{5dd} 12",
            ][i as usize % 3];
            (features, text, i % 3 == 2)
        };
        for round in 0..2 {
            for i in 0..(MAX_SHAPE_PLANS as u32 + 8) {
                let (features, text, rtl) = runs(i);
                let kept = ctx.shape_features(FontId(0), 16.0, text, rtl, &features);
                let fresh = FontContext::with_bundled_fonts().shape_features(
                    FontId(0),
                    16.0,
                    text,
                    rtl,
                    &features,
                );
                assert_eq!(kept, fresh, "run {i}, round {round}");
            }
        }
        let face = ctx.face(FontId(0)).unwrap();
        let kept = face.plans.lock().unwrap().len();
        assert_eq!(kept, MAX_SHAPE_PLANS);
        // The least recently used plan makes room: a plan in use survives a flood of others.
        let hot = [(*b"kern", 1)];
        let tag = |i: u32| {
            let n = i.to_be_bytes();
            [
                b'x',
                b'a' + n[2] % 26,
                b'a' + n[3] / 26 % 26,
                b'a' + n[3] % 26,
            ]
        };
        ctx.shape_features(FontId(0), 16.0, "hot", false, &hot);
        let hot_plan = Arc::clone(&face.plans.lock().unwrap()[0]);
        for i in 0..(4 * MAX_SHAPE_PLANS as u32) {
            ctx.shape_features(FontId(0), 16.0, "junk", false, &[(tag(i), 1)]);
            ctx.shape_features(FontId(0), 16.0, "hot", false, &hot);
        }
        let plans = face.plans.lock().unwrap();
        assert_eq!(plans.len(), MAX_SHAPE_PLANS);
        assert!(Arc::ptr_eq(&plans[0], &hot_plan));
        drop(plans);
        // Kerning on and off really are different plans with different glyphs.
        let on = ctx.shape_features(FontId(0), 16.0, "AVATAR", false, &[(*b"kern", 1)]);
        let off = ctx.shape_features(FontId(0), 16.0, "AVATAR", false, &[(*b"kern", 0)]);
        assert_ne!(on.width, off.width);
    }

    #[test]
    fn send_sync() {
        fn assert_send_sync<T: Send + Sync>() {}
        assert_send_sync::<FontContext>();
    }

    #[test]
    fn faces_load_and_select() {
        let ctx = FontContext::with_bundled_fonts();
        assert_eq!(ctx.faces.len(), BUNDLED.len());
        use Family::*;
        for (family, weight, italic, face) in [
            (SansSerif, 400, false, LIBERATION_SANS),
            (SansSerif, 599, false, LIBERATION_SANS),
            (SansSerif, 600, false, LIBERATION_SANS_BOLD),
            (SansSerif, 400, true, LIBERATION_SANS_ITALIC),
            (SansSerif, 700, true, LIBERATION_SANS_BOLD_ITALIC),
            (Serif, 400, false, LIBERATION_SERIF),
            (Serif, 700, false, LIBERATION_SERIF_BOLD),
            (Serif, 400, true, LIBERATION_SERIF_ITALIC),
            (Serif, 700, true, LIBERATION_SERIF_BOLD_ITALIC),
            (Monospace, 900, true, FontId(3)),
        ] {
            let query = q(family, weight, italic);
            assert_eq!(ctx.select(&query), face, "{query:?}");
            assert_eq!(
                face.is_bundled_italic(),
                italic && family != Monospace,
                "{query:?}"
            );
        }
        // The names of the bundled faces, and the generic a name stands for.
        let named = |name, weight| ctx.select_named(&q(SansSerif, weight, false), &[name]);
        assert_eq!(named("Times New Roman", 400), LIBERATION_SERIF);
        assert_eq!(named("times", 700), LIBERATION_SERIF_BOLD);
        assert_eq!(named("DejaVu Sans", 400), FontId(0));
        assert_eq!(named("DejaVu Sans", 700), FontId(1));
        assert_eq!(named("DejaVu Serif", 700), FontId(2));
        assert_eq!(named("DejaVu Sans Mono", 400), FontId(3));
    }

    #[test]
    fn what_liberation_lacks_comes_from_dejavu_of_the_same_kind_and_weight() {
        let ctx = FontContext::with_bundled_fonts();
        // A check mark, which DejaVu Serif lacks too, and an Armenian letter, which it has.
        for (font, check, armenian) in [
            (LIBERATION_SANS, FontId(0), FontId(0)),
            (LIBERATION_SANS_BOLD, FontId(1), FontId(1)),
            (LIBERATION_SERIF, FontId(0), FontId(2)),
            (LIBERATION_SERIF_BOLD, FontId(1), SYNTHETIC_BOLD_SERIF),
        ] {
            let run = ctx.shape(font, 16.0, "a\u{2713}\u{0531}");
            let faces: Vec<FontId> = run.glyphs.iter().map(|g| g.font).collect();
            assert_eq!(faces, [font, check, armenian]);
            assert!(run.glyphs.iter().all(|g| g.glyph_id != 0));
        }
    }

    #[test]
    fn metrics_sane_and_linear() {
        let ctx = FontContext::with_bundled_fonts();
        let m16 = ctx.metrics(FontId(0), 16.0);
        let m32 = ctx.metrics(FontId(0), 32.0);
        assert!(m16.ascent > 0.0 && m16.descent > 0.0);
        assert!((m32.ascent - 2.0 * m16.ascent).abs() < 1e-3);
        assert!((m32.descent - 2.0 * m16.descent).abs() < 1e-3);
        assert!(m16.ascent + m16.descent > 10.0 && m16.ascent + m16.descent < 30.0);
    }

    #[test]
    fn shape_hello() {
        let ctx = FontContext::with_bundled_fonts();
        let a = ctx.shape(FontId(0), 16.0, "Hello");
        let b = ctx.shape(FontId(0), 32.0, "Hello");
        assert_eq!(a.glyphs.len(), 5);
        assert!(a.width > 0.0);
        assert!((b.width - 2.0 * a.width).abs() < 1e-3);
        let sum: f32 = a.glyphs.iter().map(|g| g.x_advance).sum();
        assert!((sum - a.width).abs() < 1e-4);
    }

    #[test]
    fn clusters_are_byte_offsets() {
        let ctx = FontContext::with_bundled_fonts();
        let run = ctx.shape(FontId(0), 16.0, "Grüße");
        let clusters: Vec<u32> = run.glyphs.iter().map(|g| g.cluster).collect();
        // G r ü(2 bytes) ß(2 bytes) e
        assert_eq!(clusters, vec![0, 1, 2, 4, 6]);
    }

    #[test]
    fn bundled_paths_match_direct_drawing_at_every_cached_id_and_the_boundary() {
        let ctx = FontContext::with_bundled_fonts();
        for (index, face) in ctx.faces.iter().enumerate() {
            let id = BUNDLED[index].0;
            assert_eq!(ctx.face_index(id), index);
            for glyph in 0..=BUNDLED_GLYPHS as u16 {
                for size in [11.375, 0.0, 37.125, f32::NAN] {
                    let direct = face.draw_outline(glyph, sanitize_size(size) / face.units_per_em);
                    assert_eq!(
                        ctx.glyph_outline(id, glyph, size),
                        direct,
                        "{id:?} {glyph} {size}"
                    );
                }
            }
            for slot in &OUTLINES[index] {
                if let Some(path) = slot.get().unwrap() {
                    assert!(path.len() <= MAX_CACHED_COMMANDS);
                }
            }
        }
    }

    #[test]
    fn editing_an_outline_does_not_change_subsequent_draws() {
        let ctx = FontContext::with_bundled_fonts();
        let id = FontId(2);
        let glyph = ctx.shape(id, 17.0, "A").glyphs[0].glyph_id;
        let expected = ctx.glyph_outline(id, glyph, 17.0).unwrap();
        let mut changed = ctx.glyph_outline(id, glyph, 17.0).unwrap();
        changed.commands.clear();
        let fork = ctx.fork();
        assert_eq!(fork.glyph_outline(id, glyph, 17.0), Some(expected));
    }

    #[test]
    fn outlines() {
        let ctx = FontContext::with_bundled_fonts();
        let id = ctx.shape(FontId(0), 100.0, "A").glyphs[0].glyph_id;
        let o = ctx
            .glyph_outline(FontId(0), id, 100.0)
            .expect("A has an outline");
        assert!(!o.commands.is_empty());
        let (mut min_y, mut max_y, mut max_x) = (f32::MAX, f32::MIN, f32::MIN);
        for c in &o.commands {
            let pts: Vec<(f32, f32)> = match *c {
                PathCmd::MoveTo(x, y) | PathCmd::LineTo(x, y) => vec![(x, y)],
                PathCmd::QuadTo(a, b, x, y) => vec![(a, b), (x, y)],
                PathCmd::CurveTo(a, b, c2, d, x, y) => vec![(a, b), (c2, d), (x, y)],
                PathCmd::Close => vec![],
            };
            for (x, y) in pts {
                min_y = min_y.min(y);
                max_y = max_y.max(y);
                max_x = max_x.max(x);
            }
        }
        assert!(
            min_y < -50.0 && min_y > -120.0,
            "top above baseline: {min_y}"
        );
        assert!(max_y <= 1.0, "no descent below baseline: {max_y}");
        assert!(max_x > 30.0 && max_x < 120.0);

        let space = ctx.shape(FontId(0), 16.0, " ").glyphs[0].glyph_id;
        assert!(ctx.glyph_outline(FontId(0), space, 16.0).is_none());
    }

    #[test]
    fn skew_moves_points_by_height_and_keeps_the_baseline() {
        let o = GlyphOutline {
            commands: vec![
                PathCmd::MoveTo(10.0, 0.0),
                PathCmd::LineTo(10.0, -20.0),
                PathCmd::QuadTo(5.0, -10.0, 0.0, 0.0),
                PathCmd::CurveTo(1.0, -4.0, 2.0, -8.0, 3.0, 4.0),
                PathCmd::Close,
            ],
        };
        let s = o.skewed(0.25);
        assert_eq!(
            s.commands,
            vec![
                PathCmd::MoveTo(10.0, 0.0),
                PathCmd::LineTo(15.0, -20.0),
                PathCmd::QuadTo(7.5, -10.0, 0.0, 0.0),
                PathCmd::CurveTo(2.0, -4.0, 4.0, -8.0, 2.0, 4.0),
                PathCmd::Close,
            ]
        );
        assert_eq!(o.skewed(0.0), o);
        // Left lean and non-finite values.
        assert_eq!(o.skewed(-0.25).commands[1], PathCmd::LineTo(5.0, -20.0));
        assert_eq!(o.skewed(f32::NAN), o);
        assert_eq!(o.skewed(f32::INFINITY), o);
    }

    #[test]
    fn outline_bounds_hold_the_curves() {
        let o = GlyphOutline {
            commands: vec![
                PathCmd::MoveTo(10.0, 0.0),
                PathCmd::LineTo(10.0, -20.0),
                PathCmd::QuadTo(-5.0, -10.0, 0.0, 0.0),
                PathCmd::CurveTo(1.0, -4.0, 2.0, 8.0, 3.0, -2.0),
                PathCmd::Close,
            ],
        };
        assert_eq!(o.bounds(), Some((-5.0, -20.0, 10.0, 8.0)));
        assert_eq!(GlyphOutline { commands: vec![] }.bounds(), None);
        // Non-finite points never leak into the bounds.
        let bad = GlyphOutline {
            commands: vec![
                PathCmd::MoveTo(f32::NAN, 1.0),
                PathCmd::LineTo(2.0, f32::INFINITY),
                PathCmd::LineTo(3.0, 4.0),
            ],
        };
        assert_eq!(bad.bounds(), Some((3.0, 4.0, 3.0, 4.0)));
        assert_eq!(
            GlyphOutline {
                commands: vec![PathCmd::MoveTo(f32::NAN, f32::NAN), PathCmd::Close],
            }
            .bounds(),
            None
        );
    }

    #[test]
    fn grapheme_boundaries_keep_clusters_together() {
        assert_eq!(grapheme_boundaries("abc"), vec![1, 2]);
        assert_eq!(grapheme_boundaries("e\u{301}x"), vec![3]);
        assert_eq!(grapheme_boundaries("\r\n"), Vec::<usize>::new());
        assert!(grapheme_boundaries("").is_empty());
    }

    #[test]
    fn break_all_allows_breaks_between_letters_and_digits() {
        let offs = |t: &str| -> Vec<usize> {
            break_opportunities_break_all(t)
                .iter()
                .map(|b| b.offset)
                .collect()
        };
        assert_eq!(offs("abc"), vec![1, 2]);
        assert_eq!(offs("a1b"), vec![1, 2]);
        // Multi-byte letters: offsets refer to the original text.
        assert_eq!(offs("\u{e9}b\u{4e00}"), vec![2, 3]);
        // Still no break before closing punctuation, around no-break space, or inside a
        // combining sequence; spaces keep their normal opportunities.
        assert_eq!(offs("ab)c"), vec![1, 3]);
        assert_eq!(offs("a\u{a0}b"), Vec::<usize>::new());
        assert_eq!(offs("e\u{301}b"), vec![3]);
        assert_eq!(offs("ab cd"), vec![1, 3, 4]);
        // Mandatory breaks stay mandatory.
        let nl = break_opportunities_break_all("a\nb");
        assert_eq!(nl.len(), 1);
        assert!(nl[0].mandatory && nl[0].offset == 2);
        assert!(break_opportunities_break_all("").is_empty());
        assert!(break_opportunities_break_all("a").is_empty());
        // Never reports an offset outside the text or inside a character.
        let t = "\u{1F600}x\u{301}\u{0}\u{4e00}-";
        for b in break_opportunities_break_all(t) {
            assert!(b.offset > 0 && b.offset < t.len() && t.is_char_boundary(b.offset));
        }
    }

    /// The UAX #14 state machine's answer, without the fast path of `simple_breaks`.
    fn library_breaks(text: &str) -> Vec<BreakOpportunity> {
        unicode_linebreak::linebreaks(text)
            .filter(|&(offset, _)| offset > 0 && offset < text.len())
            .map(|(offset, op)| BreakOpportunity {
                offset,
                mandatory: op == unicode_linebreak::BreakOpportunity::Mandatory,
            })
            .collect()
    }

    /// Calls `f` with every string of `alphabet` of length `1..=max`.
    fn every_string(alphabet: &[u8], max: usize, f: &mut impl FnMut(&str)) {
        let mut buf = Vec::with_capacity(max);
        fn go(alphabet: &[u8], max: usize, buf: &mut Vec<u8>, f: &mut impl FnMut(&str)) {
            for &b in alphabet {
                buf.push(b);
                f(std::str::from_utf8(buf).unwrap());
                if buf.len() < max {
                    go(alphabet, max, buf, f);
                }
                buf.pop();
            }
        }
        go(alphabet, max, &mut buf, f);
    }

    #[test]
    fn simple_breaks_match_the_uax14_state_machine() {
        let handled: Vec<u8> = (0..128u8).filter(|&b| is_simple_break_byte(b)).collect();
        assert_eq!(handled.len(), 70);
        let mut check = |t: &str| {
            assert_eq!(simple_breaks(t), Some(library_breaks(t)), "{t:?}");
        };
        // Every handled character, up to three of them.
        every_string(&handled, 3, &mut check);
        // One character of each class (AL, NU, SP, IS, QU, QU, CP), up to seven of them, and
        // with all four IS characters, up to five.
        every_string(b"a5 ,'\")", 7, &mut check);
        every_string(b"aZ09 ,.:;'\")", 5, &mut check);
        // Longer random strings, biased to spaces as in running text.
        let mut seed = 0x9E37_79B9_7F4A_7C15u64;
        let mut next = move || {
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            seed
        };
        for _ in 0..20_000 {
            let len = (next() % 60) as usize;
            let t: String = (0..len)
                .map(|_| {
                    let r = next();
                    if r % 4 == 0 {
                        ' '
                    } else {
                        char::from(handled[(r >> 8) as usize % handled.len()])
                    }
                })
                .collect();
            check(&t);
        }
        // Anything else goes to the state machine.
        for t in [
            "a-b", "a(b", "a!b", "a\nb", "a\tb", "a\u{a0}b", "\u{e9}", "a/b", "a?",
        ] {
            assert_eq!(simple_breaks(t), None, "{t:?}");
            // Between two visible ASCII characters the rules are those of browsers.
            if !t.contains(['!', '/']) {
                assert_eq!(break_opportunities(t), library_breaks(t), "{t:?}");
            }
        }
        assert_eq!(simple_breaks(""), Some(Vec::new()));
    }

    /// Each `|` is where Chromium breaks, and nothing else is.
    #[test]
    fn ascii_breaks_are_those_of_browsers() {
        for marked in [
            "https://example.com/a/b/c?|q=1&r=2#top",
            "image/draw",
            "a!b!!c",
            "foo-|bar-|-|baz",
            "ABCD-|1234-|5678",
            "(-1) x=-1",
            "why?|because?!",
            "f(x)|(y)|[0]|{z}",
            "a(b)c <b>text</b>",
            "{a}b%c+d~e",
            "a&|<b",
            "50%|(half)",
        ] {
            let mut offsets = Vec::new();
            let mut text = String::new();
            for c in marked.chars() {
                if c == '|' {
                    offsets.push(text.len());
                } else {
                    text.push(c);
                }
            }
            let found: Vec<usize> = break_opportunities(&text)
                .iter()
                .map(|b| b.offset)
                .filter(|&o| !text[..o].ends_with(' '))
                .collect();
            assert_eq!(found, offsets, "{text}");
        }
    }

    #[test]
    fn breaks() {
        let offs =
            |t: &str| -> Vec<usize> { break_opportunities(t).iter().map(|b| b.offset).collect() };
        assert_eq!(offs("hello world"), vec![6]);
        let nl = break_opportunities("a\nb");
        assert_eq!(
            nl,
            vec![BreakOpportunity {
                offset: 2,
                mandatory: true
            }]
        );
        assert!(offs("foo-bar").contains(&4));
        assert!(break_opportunities("").is_empty());
        for t in ["hello world", "a\nb", "foo-bar", "x"] {
            for o in offs(t) {
                assert!(o > 0 && o < t.len());
            }
        }
    }

    #[test]
    fn no_panics_on_odd_input() {
        let ctx = FontContext::with_bundled_fonts();
        assert!(ctx.shape(FontId(0), 16.0, "").glyphs.is_empty());
        let bad = FontId(999);
        assert!(ctx.shape(bad, 16.0, "abc").width > 0.0);
        assert!(ctx.metrics(bad, 16.0).ascent > 0.0);
        let _ = ctx.glyph_outline(bad, 5, 16.0);
        let _ = ctx.glyph_outline(FontId(0), u16::MAX, 16.0);
        assert_eq!(ctx.shape(FontId(0), f32::NAN, "abc").width, 0.0);
        assert_eq!(ctx.metrics(FontId(0), f32::NAN,).ascent, 0.0);
        let _ = ctx.shape(FontId(0), 1e30, "abc");
        let _ = ctx.shape(FontId(0), f32::INFINITY, "a\u{0}\u{200d}\u{1F600}\r\n");
        let _ = ctx.glyph_outline(FontId(0), 5, f32::NAN);
        let _ = break_opportunities("\u{1F600}\r\n\u{0}");
    }

    /// First char in `range` that face `has` covers and face `lacks` does not.
    fn only_in(ctx: &FontContext, has: usize, lacks: usize, range: std::ops::Range<u32>) -> char {
        range
            .filter_map(char::from_u32)
            .find(|&c| ctx.faces[has].covers(c) && !ctx.faces[lacks].covers(c) && !is_neutral(c))
            .expect("bundled faces differ in coverage")
    }

    const MONO_ID: FontId = FontId(3);

    /// A run for [`reused_buffer_shapes_as_a_fresh_one`].
    #[derive(Clone, Debug)]
    struct Run {
        font: FontId,
        text: &'static str,
        rtl: bool,
        features: Vec<([u8; 4], u32)>,
    }

    fn shape_run(ctx: &FontContext, r: &Run) -> ShapedRun {
        ctx.shape_features(r.font, 18.0, r.text, r.rtl, &r.features)
    }

    #[test]
    fn reused_buffer_shapes_as_a_fresh_one() {
        let run = |font, text, rtl, features: &[([u8; 4], u32)]| Run {
            font,
            text,
            rtl,
            features: features.to_vec(),
        };
        let latin = run(FontId(0), "Office affiliation, AV Wa 0123", false, &[]);
        let runs = [
            latin.clone(),
            // Arabic: joining forms and lam-alef come from GSUB with the Arabic shaper.
            run(
                FontId(0),
                "\u{645}\u{631}\u{62d}\u{628}\u{627} \u{644}\u{627}",
                true,
                &[],
            ),
            run(
                FontId(0),
                "\u{5e9}\u{5dc}\u{5d5}\u{5dd} (\u{5e2}\u{5d5}\u{5dc}\u{5dd})",
                true,
                &[],
            ),
            // Mono lacks Coptic Shei: several face runs, Sans among them.
            run(MONO_ID, "ab\u{3e2}\u{3e2} \u{628}\u{627}cd", false, &[]),
            run(
                FontId(2),
                "Office AV",
                false,
                &[(*b"liga", 0), (*b"kern", 0)],
            ),
            run(FontId(1), "fi AV", false, &[(*b"liga", 1), (*b"kern", 1)]),
            latin,
        ];
        // A fresh buffer per run: each reference is shaped on a thread of its own, whose
        // thread-local buffer starts empty, with a context of its own.
        let fresh: Vec<ShapedRun> = runs
            .iter()
            .map(|r| {
                let r = r.clone();
                std::thread::spawn(move || {
                    SHAPE_BUFFER.with(|b| assert!(b.borrow().is_none()));
                    shape_run(&FontContext::with_bundled_fonts(), &r)
                })
                .join()
                .unwrap()
            })
            .collect();
        let ctx = FontContext::with_bundled_fonts();
        for (r, expected) in runs.iter().zip(&fresh) {
            let got = shape_run(&ctx, r);
            assert!(SHAPE_BUFFER.with(|b| b.borrow().is_some()), "{r:?}");
            assert!(!got.glyphs.is_empty() && got.glyphs.iter().all(|g| g.glyph_id != 0));
            assert_eq!(&got, expected, "{r:?}");
        }
        // The mixed run really is several face runs, and the features change the result.
        let fonts: Vec<FontId> = fresh[3].glyphs.iter().map(|g| g.font).collect();
        assert_eq!(fonts.first(), Some(&MONO_ID));
        assert!(fonts.contains(&FontId(0)));
        assert_eq!(fonts.last(), Some(&MONO_ID));
        assert_ne!(fresh[4], ctx.shape(FontId(2), 18.0, "Office AV"));
        // Arabic joins: the shaped glyphs are not the isolated forms of the characters.
        let isolated: Vec<u16> = "\u{645}\u{631}\u{62d}\u{628}\u{627}"
            .chars()
            .map(|c| ctx.shape(FontId(0), 18.0, &c.to_string()).glyphs[0].glyph_id)
            .collect();
        let joined: Vec<u16> = fresh[1].glyphs.iter().map(|g| g.glyph_id).collect();
        assert!(isolated.iter().any(|g| !joined.contains(g)));
    }

    #[test]
    fn a_long_run_frees_the_shaping_buffer() {
        let ctx = FontContext::with_bundled_fonts();
        let kept = || SHAPE_BUFFER.with(|b| b.borrow().is_some());
        ctx.shape(FontId(0), 16.0, "short");
        assert!(kept());
        let long = "a".repeat(MAX_KEPT_BUFFER_ITEMS + 1);
        let run = ctx.shape(FontId(0), 16.0, &long);
        assert_eq!(run.glyphs.len(), long.len());
        assert!(!kept());
        ctx.shape(FontId(0), 16.0, &long[..MAX_KEPT_BUFFER_ITEMS]);
        assert!(kept());
    }

    #[test]
    fn missing_glyph_falls_back_to_a_face_that_has_it() {
        let ctx = FontContext::with_bundled_fonts();
        // Sans has Arabic/Hebrew/etc. that Sans Mono lacks.
        // Coptic Shei (used by the lodestone pixel test) is in Sans only.
        assert!(ctx.faces[0].covers('\u{3e2}') && !ctx.faces[2].covers('\u{3e2}'));
        assert!(!ctx.faces[3].covers('\u{3e2}'));
        let c = only_in(&ctx, 0, 3, 0x0370..0x3000);
        let text = format!("a{c}b");
        let run = ctx.shape(MONO_ID, 20.0, &text);
        let fonts: Vec<FontId> = run.glyphs.iter().map(|g| g.font).collect();
        assert_eq!(fonts, vec![MONO_ID, FontId(0), MONO_ID], "{text:?}");
        assert!(run.glyphs.iter().all(|g| g.glyph_id != 0));
        // Clusters are byte offsets into the whole text; the width is the sum of the advances.
        let want = [0, 1, 1 + c.len_utf8() as u32];
        assert_eq!(
            run.glyphs.iter().map(|g| g.cluster).collect::<Vec<_>>(),
            want
        );
        let sum: f32 = run.glyphs.iter().map(|g| g.x_advance).sum();
        assert!((run.width - sum).abs() < 1e-3);
        // The glyph has an outline in its own face.
        assert!(
            ctx.glyph_outline(FontId(0), run.glyphs[1].glyph_id, 20.0)
                .is_some()
                || c.is_whitespace()
        );
        // Without fallback the requested face would give .notdef.
        assert_eq!(
            ctx.shape_with(MONO_ID, 20.0, &c.to_string(), 0, false, &[])
                .glyphs[0]
                .glyph_id,
            0
        );
    }

    #[test]
    fn rtl_fallback_places_face_runs_right_to_left() {
        let ctx = FontContext::with_bundled_fonts();
        // "a", then Coptic Shei (Sans only), then "b": three face runs, laid out visually from
        // the logical end, so the clusters descend and the faces mirror the LTR order.
        let text = "a\u{3e2}b";
        let run = ctx.shape_dir(MONO_ID, 20.0, text, true);
        let fonts: Vec<FontId> = run.glyphs.iter().map(|g| g.font).collect();
        assert_eq!(fonts, vec![MONO_ID, FontId(0), MONO_ID]);
        let clusters: Vec<u32> = run.glyphs.iter().map(|g| g.cluster).collect();
        assert_eq!(clusters, vec![3, 1, 0]);
        let ltr = ctx.shape(MONO_ID, 20.0, text);
        assert!((run.width - ltr.width).abs() < 1e-3);
    }

    #[test]
    fn a_character_no_face_has_is_tofu_of_the_requested_face() {
        let ctx = FontContext::with_bundled_fonts();
        let c = '\u{4e2d}';
        assert!((0..4).all(|i| !ctx.faces[i].covers(c)));
        for id in [0u16, 1, 2, 3] {
            let run = ctx.shape(FontId(id), 16.0, &format!("a{c}b"));
            assert_eq!(run.glyphs.len(), 3);
            assert!(run.glyphs.iter().all(|g| g.font == FontId(id)));
            assert_eq!(run.glyphs[1].glyph_id, 0);
        }
    }

    #[test]
    fn plain_ascii_and_covered_text_are_not_split() {
        let ctx = FontContext::with_bundled_fonts();
        for id in 0..4 {
            let run = ctx.shape(FontId(id), 16.0, "Hello, world! 0123 {}~\t");
            assert!(run.glyphs.iter().all(|g| g.font == FontId(id)));
        }
        // The ASCII fast path builds no coverage table.
        assert!(ctx.faces.iter().all(|f| f.coverage.get().is_none()));
        // Text the requested face covers completely is one run.
        assert_eq!(ctx.face_runs(MONO_ID, "caf\u{e9} \u{3b1}\u{3b2}").len(), 1);
        assert_eq!(ctx.face_runs(MONO_ID, "caf\u{e9}")[0], (0, MONO_ID));
        // Text another face covers completely is one run on that face.
        let c = only_in(&ctx, 0, 3, 0x0370..0x3000);
        let runs = ctx.face_runs(MONO_ID, &format!("{c}{c}"));
        assert_eq!(runs, vec![(0, FontId(0))]);
        let run = ctx.shape(MONO_ID, 16.0, &format!("{c}{c}"));
        assert!(
            run.glyphs
                .iter()
                .all(|g| g.font == FontId(0) && g.glyph_id != 0)
        );
    }

    #[test]
    fn spaces_stay_on_the_face_of_the_text_before_them() {
        let ctx = FontContext::with_bundled_fonts();
        let c = only_in(&ctx, 0, 3, 0x0370..0x3000);
        let runs = ctx.face_runs(MONO_ID, &format!("{c} {c} x"));
        // Sans for "c c ", then back to mono for "x" (the space before it stays on sans).
        assert_eq!(runs.len(), 2, "{runs:?}");
        assert_eq!(runs[0], (0, FontId(0)));
        assert_eq!(runs[1].1, MONO_ID);
    }

    #[test]
    fn alternating_clusters_stop_at_a_grapheme_boundary_on_the_requested_face() {
        let ctx = FontContext::with_bundled_fonts();
        let mark = only_in(&ctx, 0, 3, 0x0300..0x0370);
        let text = format!("a{mark}x").repeat(MAX_FALLBACK_RUNS);
        let runs = ctx.face_runs(MONO_ID, &text);
        assert_eq!(runs.len(), MAX_FALLBACK_RUNS);
        for ((start, face), (offset, cluster)) in runs.iter().zip(text.grapheme_indices(true)) {
            assert_eq!(*start, offset);
            assert_eq!(*face, if cluster == "x" { MONO_ID } else { FontId(0) });
        }
        assert_eq!(runs.last().unwrap().1, MONO_ID);
    }

    #[test]
    fn combining_marks_and_variation_selectors_stay_with_their_base() {
        let ctx = FontContext::with_bundled_fonts();
        // A mark Sans has and Mono lacks, on a base both have: the whole cluster moves.
        let mark = only_in(&ctx, 0, 3, 0x0300..0x0370);
        let text = format!("xa{mark}y");
        let run = ctx.shape(MONO_ID, 20.0, &text);
        let a = run
            .glyphs
            .iter()
            .filter(|g| (1..1 + 'a'.len_utf8() + mark.len_utf8()).contains(&(g.cluster as usize)));
        let cluster_fonts: Vec<FontId> = a.map(|g| g.font).collect();
        assert!(!cluster_fonts.is_empty());
        assert!(
            cluster_fonts.iter().all(|&f| f == FontId(0)),
            "{cluster_fonts:?}"
        );
        assert_eq!(run.glyphs.first().map(|g| g.font), Some(MONO_ID));
        assert_eq!(run.glyphs.last().map(|g| g.font), Some(MONO_ID));
        // Every glyph of the cluster is on one face, whatever the run split.
        let runs = ctx.face_runs(MONO_ID, &text);
        assert_eq!(runs.len(), 3, "{runs:?}");
        assert_eq!(runs[1], (1, FontId(0)));
        assert_eq!(runs[2].0, 1 + 1 + mark.len_utf8());
        // A variation selector follows its base, onto the fallback face too.
        let c = only_in(&ctx, 0, 3, 0x0370..0x3000);
        for vs in ['\u{fe0e}', '\u{fe0f}'] {
            let t = format!("a{c}{vs}b");
            let runs = ctx.face_runs(MONO_ID, &t);
            assert_eq!(
                runs.iter().map(|r| r.1).collect::<Vec<_>>(),
                vec![MONO_ID, FontId(0), MONO_ID],
                "{t:?}"
            );
            assert_eq!(runs[2].0, 1 + c.len_utf8() + vs.len_utf8());
        }
        // A ZWJ sequence is one cluster as well.
        let t = format!("{c}\u{200d}{c}");
        assert_eq!(ctx.face_runs(MONO_ID, &t), vec![(0, FontId(0))]);
    }

    #[test]
    fn alternating_faces_are_capped_and_fast() {
        let ctx = FontContext::with_bundled_fonts();
        let c = only_in(&ctx, 0, 3, 0x0370..0x3000);
        let n = 20_000;
        let text: String = (0..n).flat_map(|_| ['a', c]).collect();
        let runs = ctx.face_runs(MONO_ID, &text);
        assert!(runs.len() <= MAX_FALLBACK_RUNS, "{}", runs.len());
        // One short of the cap when the run before the cap already is on the requested face.
        assert!(runs.len() + 1 >= MAX_FALLBACK_RUNS);
        let start = std::time::Instant::now();
        let run = ctx.shape(MONO_ID, 16.0, &text);
        assert!(
            start.elapsed() < std::time::Duration::from_secs(10),
            "{:?}",
            start.elapsed()
        );
        // Everything is shaped, in order, and the tail is on the requested face.
        assert_eq!(run.glyphs.len(), text.chars().count());
        assert!(run.glyphs.windows(2).all(|w| w[0].cluster < w[1].cluster));
        assert_eq!(run.glyphs.last().map(|g| g.font), Some(MONO_ID));
        let mut changes = 0;
        for w in run.glyphs.windows(2) {
            changes += usize::from(w[0].font != w[1].font);
        }
        assert!(changes < MAX_FALLBACK_RUNS, "{changes}");
        // The tail has .notdef for the sans-only characters.
        assert_eq!(run.glyphs[run.glyphs.len() - 1].glyph_id, 0);
    }
    // ---- synthetic bold ----

    fn bold_q(family: Family) -> FontQuery {
        q(family, 700, false)
    }

    #[test]
    fn a_bold_is_synthesized_only_for_a_face_without_one() {
        let ctx = FontContext::with_bundled_fonts();
        // `select` never synthesizes.
        assert_eq!(ctx.select(&bold_q(Family::Monospace)), FontId(3));
        let serif = |weight, synthesize| {
            let query = q(Family::Serif, weight, false);
            ctx.select_named_with(&query, &["DejaVu Serif"], synthesize)
        };
        assert_eq!(serif(700, false), FontId(2));
        assert_eq!(serif(700, true), SYNTHETIC_BOLD_SERIF);
        assert_eq!(serif(599, true), FontId(2));
        assert_eq!(
            ctx.select_with(&bold_q(Family::Monospace), true),
            SYNTHETIC_BOLD_MONO
        );
        // The others have a real bold face; regular weights are never synthesized.
        assert_eq!(
            ctx.select_with(&bold_q(Family::SansSerif), true),
            LIBERATION_SANS_BOLD
        );
        assert_eq!(
            ctx.select_with(&bold_q(Family::Serif), true),
            LIBERATION_SERIF_BOLD
        );
        assert_eq!(
            ctx.select_with(&q(Family::Monospace, 400, true), true),
            FontId(3)
        );
    }

    #[test]
    fn synthetic_bold_widens_advances_by_the_extra_and_keeps_metrics() {
        let ctx = FontContext::with_bundled_fonts();
        for (reg, bold) in [
            (FontId(2), SYNTHETIC_BOLD_SERIF),
            (FontId(3), SYNTHETIC_BOLD_MONO),
        ] {
            for size in [8.0f32, 16.0, 40.0, 100.0] {
                let extra = synthetic_bold_extra(size);
                assert!(extra > size / 33.0 && extra < size / 23.0, "{size} {extra}");
                let (a, b) = (
                    ctx.shape(reg, size, "Hamburg"),
                    ctx.shape(bold, size, "Hamburg"),
                );
                assert_eq!(a.glyphs.len(), b.glyphs.len());
                for (x, y) in a.glyphs.iter().zip(&b.glyphs) {
                    assert_eq!(x.glyph_id, y.glyph_id);
                    assert!((y.x_advance - x.x_advance - extra).abs() < 1e-3);
                }
                assert!((b.width - a.width - 7.0 * extra).abs() < 1e-2);
                assert_eq!(ctx.metrics(reg, size), ctx.metrics(bold, size));
                assert_eq!(
                    ctx.decoration_metrics(reg, size),
                    ctx.decoration_metrics(bold, size)
                );
                assert_eq!(ctx.x_height(reg, size), ctx.x_height(bold, size));
            }
        }
        // Hostile sizes.
        assert_eq!(synthetic_bold_extra(f32::NAN), 0.0);
        assert_eq!(synthetic_bold_extra(-3.0), 0.0);
        assert!(synthetic_bold_extra(1e30).is_finite());
        assert_eq!(ctx.shape(SYNTHETIC_BOLD_SERIF, f32::NAN, "ab").width, 0.0);
    }

    #[test]
    fn synthetic_bold_outline_is_bigger_and_stays_in_the_advance() {
        let ctx = FontContext::with_bundled_fonts();
        let bounds = |o: &GlyphOutline| {
            let mut b = (f32::MAX, f32::MIN, f32::MAX, f32::MIN);
            for c in &o.commands {
                let pts: &[(f32, f32)] = match *c {
                    PathCmd::MoveTo(x, y) | PathCmd::LineTo(x, y) => &[(x, y)],
                    PathCmd::QuadTo(a, b2, x, y) => &[(a, b2), (x, y)],
                    PathCmd::CurveTo(a, b2, c2, d, x, y) => &[(a, b2), (c2, d), (x, y)],
                    PathCmd::Close => &[],
                };
                for &(x, y) in pts {
                    b = (b.0.min(x), b.1.max(x), b.2.min(y), b.3.max(y));
                }
            }
            b
        };
        let size = 100.0;
        let e = synthetic_bold_extra(size) / 2.0;
        for ch in ["H", "o", "l"] {
            let g = ctx.shape(FontId(2), size, ch).glyphs[0].glyph_id;
            let reg = ctx.glyph_outline(FontId(2), g, size).unwrap();
            let bold = ctx.glyph_outline(SYNTHETIC_BOLD_SERIF, g, size).unwrap();
            let (r, b) = (bounds(&reg), bounds(&bold));
            // Wider by 2e in x (and moved right by e), taller by 2e in y; miters may overshoot
            // a little at sharp corners.
            assert!((b.0 - (r.0)).abs() < 0.25 * e + 1e-3 + e, "{ch}");
            assert!(
                b.1 - b.0 > r.1 - r.0 + 1.6 * e && b.1 - b.0 < r.1 - r.0 + 3.0 * e,
                "{ch} {r:?} {b:?}"
            );
            assert!(
                b.3 - b.2 > r.3 - r.2 + 1.6 * e && b.3 - b.2 < r.3 - r.2 + 3.0 * e,
                "{ch}"
            );
            // The ink stays inside the widened advance box.
            let adv = ctx.shape(SYNTHETIC_BOLD_SERIF, size, ch).width;
            assert!(b.1 <= adv + 0.5 * e, "{ch} {b:?} {adv}");
            assert!(bold.commands.len() == reg.commands.len());
        }
        // Holes shrink: the counter of "o" is smaller after emboldening.
        let g = ctx.shape(FontId(2), size, "o").glyphs[0].glyph_id;
        let hole = |o: &GlyphOutline| {
            let mut contours: Vec<Vec<f32>> = Vec::new();
            for c in &o.commands {
                match *c {
                    PathCmd::MoveTo(x, _) => contours.push(vec![x]),
                    PathCmd::LineTo(x, _)
                    | PathCmd::QuadTo(_, _, x, _)
                    | PathCmd::CurveTo(_, _, _, _, x, _) => {
                        if let Some(c) = contours.last_mut() {
                            c.push(x);
                        }
                    }
                    PathCmd::Close => {}
                }
            }
            let w = |c: &Vec<f32>| {
                c.iter().cloned().fold(f32::MIN, f32::max)
                    - c.iter().cloned().fold(f32::MAX, f32::min)
            };
            contours.iter().map(w).fold(f32::MAX, f32::min)
        };
        let reg = ctx.glyph_outline(FontId(2), g, size).unwrap();
        let bold = ctx.glyph_outline(SYNTHETIC_BOLD_SERIF, g, size).unwrap();
        assert!(
            hole(&bold) < hole(&reg) - 1.2 * e,
            "{} {}",
            hole(&bold),
            hole(&reg)
        );
    }

    #[test]
    fn emboldening_is_safe_on_degenerate_outlines() {
        let o = GlyphOutline {
            commands: vec![
                PathCmd::MoveTo(0.0, 0.0),
                PathCmd::LineTo(0.0, 0.0),
                PathCmd::LineTo(0.0, 0.0),
                PathCmd::Close,
                PathCmd::MoveTo(1.0, 1.0),
                PathCmd::LineTo(2.0, 2.0),
                PathCmd::Close,
                PathCmd::MoveTo(f32::NAN, 1.0),
                PathCmd::QuadTo(1.0, f32::INFINITY, 3.0, 3.0),
                PathCmd::LineTo(5.0, 5.0),
                PathCmd::Close,
            ],
        };
        let e = o.emboldened(2.0);
        assert_eq!(e.commands.len(), o.commands.len());
        let clean = GlyphOutline {
            commands: o.commands[..3].to_vec(),
        };
        assert_eq!(clean.emboldened(0.0), clean);
        assert_eq!(clean.emboldened(f32::NAN), clean);
        assert_eq!(clean.emboldened(-1.0), clean);
        assert_eq!(
            GlyphOutline { commands: vec![] }
                .emboldened(1.0)
                .commands
                .len(),
            0
        );
    }

    #[test]
    fn synthetic_bold_keeps_fallback_and_zero_width_marks() {
        let ctx = FontContext::with_bundled_fonts();
        // A combining mark stays zero-width; a character the serif lacks falls back to a real face.
        let run = ctx.shape(SYNTHETIC_BOLD_SERIF, 40.0, "x\u{301}");
        assert!(run.glyphs.iter().any(|g| g.x_advance == 0.0));
        let c = only_in(&ctx, 0, 2, 0x0370..0x3000);
        let text = format!("a{c}a");
        let reg = ctx.shape(FontId(2), 20.0, &text);
        let bold = ctx.shape(SYNTHETIC_BOLD_SERIF, 20.0, &text);
        let fonts = |r: &ShapedRun| r.glyphs.iter().map(|g| g.font).collect::<Vec<_>>();
        assert_eq!(fonts(&reg), vec![FontId(2), FontId(0), FontId(2)]);
        assert_eq!(
            fonts(&bold),
            vec![SYNTHETIC_BOLD_SERIF, FontId(0), SYNTHETIC_BOLD_SERIF]
        );
        // Outlines of fallback glyphs are fetched from the real face.
        assert!(
            ctx.glyph_outline(bold.glyphs[1].font, bold.glyphs[1].glyph_id, 20.0)
                .is_some()
        );
    }

    fn glyph_count(features: &[([u8; 4], u32)], text: &str) -> usize {
        let ctx = FontContext::with_bundled_fonts();
        ctx.shape_features(FontId(0), 20.0, text, false, features)
            .glyphs
            .len()
    }

    #[test]
    fn liga_feature_controls_the_fi_ligature() {
        // DejaVu Sans ligates "fi" by default.
        assert_eq!(glyph_count(&[], "fi"), 1);
        assert_eq!(glyph_count(&[(*b"liga", 1)], "fi"), 1);
        assert_eq!(glyph_count(&[(*b"liga", 0)], "fi"), 2);
        // The later of two values for a tag wins.
        assert_eq!(glyph_count(&[(*b"liga", 0), (*b"liga", 1)], "fi"), 1);
        assert_eq!(glyph_count(&[(*b"liga", 1), (*b"liga", 0)], "fi"), 2);
        // `shape_dir` is `shape_features` without features.
        let ctx = FontContext::with_bundled_fonts();
        assert_eq!(
            ctx.shape_dir(FontId(0), 20.0, "fi", false).glyphs.len(),
            ctx.shape_features(FontId(0), 20.0, "fi", false, &[])
                .glyphs
                .len()
        );
    }

    type RangedTuple = ([u8; 4], u32, Option<(u32, u32)>);

    fn ranged(features: &[RangedTuple], text: &str) -> ShapedRun {
        let features: Vec<ShapingFeature> = features
            .iter()
            .map(|&(tag, value, range)| ShapingFeature { tag, value, range })
            .collect();
        FontContext::with_bundled_fonts().shape_features_ranged(
            FontId(0),
            20.0,
            text,
            false,
            &features,
            EmojiVariant::Normal,
        )
    }

    #[test]
    fn feature_ranges_apply_only_inside_their_code_point_range() {
        // DejaVu Sans ligates "fi" with `liga`; a ranged change on either character splits the
        // pair and prevents the ligature across the boundary.
        assert_eq!(ranged(&[], "fi").glyphs.len(), 1);
        assert_eq!(
            ranged(&[(*b"liga", 0, Some((0x66, 0x66)))], "fi")
                .glyphs
                .len(),
            2
        );
        assert_eq!(
            ranged(&[(*b"liga", 0, Some((0x69, 0x69)))], "fi")
                .glyphs
                .len(),
            2
        );
        assert_eq!(
            ranged(&[(*b"liga", 1, Some((0x66, 0x69)))], "fi")
                .glyphs
                .len(),
            1
        );
        // `dlig` enables "st" (in "fist") only where the range matches.
        assert_eq!(ranged(&[], "fist").glyphs.len(), 3);
        assert_eq!(ranged(&[(*b"dlig", 1, None)], "fist").glyphs.len(), 2);
        let only_st = ranged(
            &[(*b"dlig", 0, None), (*b"dlig", 1, Some((0x73, 0x74)))],
            "fist",
        );
        assert_eq!(only_st.glyphs.len(), 2);
        let outside = ranged(
            &[(*b"dlig", 1, None), (*b"dlig", 0, Some((0x41, 0x5A)))],
            "fist",
        );
        assert_eq!(outside.glyphs.len(), 2);
        let disabled = ranged(
            &[(*b"dlig", 1, None), (*b"dlig", 0, Some((0x73, 0x74)))],
            "fist",
        );
        assert_eq!(disabled.glyphs.len(), 3);
        // No range on any feature is the ordinary shaping path.
        let plain = FontContext::with_bundled_fonts().shape_features(
            FontId(0),
            20.0,
            "fist",
            false,
            &[(*b"dlig", 1)],
        );
        assert_eq!(ranged(&[(*b"dlig", 1, None)], "fist"), plain);
        // Clusters stay byte offsets into the whole text after splitting.
        let text = "fist";
        assert!(disabled.glyphs.iter().all(|g| {
            usize::try_from(g.cluster).is_ok_and(|c| c <= text.len() && text.is_char_boundary(c))
        }));
        assert!(disabled.glyphs.iter().any(|g| g.cluster == 2));
    }

    #[test]
    fn feature_ranges_match_when_disabled_and_cover_emoji_expansion() {
        // A range covering the whole text equals the flat feature list.
        let ctx = FontContext::with_bundled_fonts();
        let flat = ctx.shape_features(FontId(0), 20.0, "fi fi", false, &[(*b"liga", 0)]);
        let whole = ranged(&[(*b"liga", 0, Some((0, 0x10FFFF)))], "fi fi");
        assert_eq!(whole, flat);
        // Empty and out-of-range texts stay well-defined.
        assert!(
            ranged(&[(*b"liga", 0, Some((0x66, 0x69)))], "")
                .glyphs
                .is_empty()
        );
        assert_eq!(
            ranged(&[(*b"liga", 0, Some((0xF000, 0xF0FF)))], "fi")
                .glyphs
                .len(),
            1
        );
        // Emoji variation selectors and ranges share one byte-cluster mapping.
        let with_emoji = FontContext::with_bundled_fonts().shape_features_ranged(
            FontId(0),
            20.0,
            "a\u{2764}b",
            false,
            &[ShapingFeature {
                tag: *b"liga",
                value: 1,
                range: Some((0x2764, 0x2764)),
            }],
            EmojiVariant::Text,
        );
        assert!(with_emoji.glyphs.iter().all(|g| {
            usize::try_from(g.cluster).is_ok_and(|c| c <= 5 && "a\u{2764}b".is_char_boundary(c))
        }));
        // Many alternating ranges are bounded by `MAX_RANGE_RUNS` and stay fast.
        let long: String = std::iter::repeat_n("a1", 6000).collect();
        let run = ranged(
            &[
                (*b"tnum", 1, Some((0x30, 0x39))),
                (*b"liga", 0, Some((0x61, 0x61))),
            ],
            &long,
        );
        assert!(!run.glyphs.is_empty());
        // More than 64 features are cut at the cap without panicking.
        let many: Vec<RangedTuple> = (0..100)
            .map(|i| {
                let n = (i as u32).to_be_bytes();
                ([b'f', n[1], n[2], n[3]], 1, Some((0x61, 0x61)))
            })
            .collect();
        assert!(!ranged(&many, "abc").glyphs.is_empty());
    }

    #[test]
    fn dlig_is_off_until_asked_for() {
        assert_eq!(glyph_count(&[], "st"), 2);
        assert_eq!(glyph_count(&[(*b"dlig", 1)], "st"), 1);
    }

    #[test]
    fn features_the_face_lacks_have_no_effect() {
        // DejaVu Sans has no `tnum`, `onum` or `zero` (its numerals are tabular already).
        let ctx = FontContext::with_bundled_fonts();
        let plain = ctx.shape_features(FontId(0), 20.0, "0123456789", false, &[]);
        for tag in [*b"tnum", *b"onum", *b"zero", *b"ZZZZ", *b"    "] {
            let with = ctx.shape_features(FontId(0), 20.0, "0123456789", false, &[(tag, 1)]);
            assert_eq!(with.glyphs, plain.glyphs, "{tag:?}");
            assert_eq!(with.width, plain.width);
        }
    }

    #[test]
    fn features_are_capped_and_never_panic() {
        let many: Vec<([u8; 4], u32)> = (0..10_000).map(|i| (*b"liga", i % 2)).collect();
        // The cap drops the entries past it; the result is still a valid shaping.
        assert!(glyph_count(&many, "fi") >= 1);
        assert_eq!(glyph_count(&[(*b"liga", u32::MAX)], "fi"), 1);
    }

    #[test]
    fn atomic_inlines_wrap_next_to_everything_but_glue() {
        // Tibetan gru gram shad (GL), narrow no-break space (GL), word joiner and ZWJ stick.
        for c in ['\u{F12}', '\u{202F}', '\u{2060}', '\u{200D}'] {
            assert!(object_break_forbidden(None, Some(c)), "{c:?} after");
            assert!(object_break_forbidden(Some(c), None), "{c:?} before");
        }
        // U+00A0 is the exception; others (closing punctuation, hyphens, letters) allow it.
        for c in ['\u{A0}', ')', '-', 'a', ' ', '\u{3001}'] {
            assert!(!object_break_forbidden(None, Some(c)), "{c:?} after");
            assert!(!object_break_forbidden(Some(c), None), "{c:?} before");
        }
        assert!(!object_break_forbidden(None, None));
    }
    #[test]
    fn cap_height_of_bundled_faces_scales_and_ignores_synthetic_bold() {
        let ctx = FontContext::with_bundled_fonts();
        // DejaVu: 2048 units per em; the uppercase H outline is 1493 units high (the
        // bundled faces carry no usable OS/2 sCapHeight, so it is measured).
        for id in 0..4 {
            let f = FontId(id);
            assert!(
                (ctx.cap_height(f, 2048.0) - 1493.0).abs() < 1.0,
                "face {id}"
            );
            assert!((ctx.cap_height(f, 20.48) - 14.93).abs() < 0.01, "face {id}");
            assert!(ctx.cap_height(f, 20.48) > ctx.x_height(f, 20.48));
            assert_eq!(ctx.cap_height(f, f32::NAN), 0.0);
            assert_eq!(ctx.cap_height(f, -1.0), 0.0);
        }
        // A synthetic bold reads the unemboldened face's metrics (the growing stroke does
        // not change the cap height).
        let size = 20.0;
        assert_eq!(
            ctx.cap_height(SYNTHETIC_BOLD_SERIF, size),
            ctx.cap_height(FontId(2), size)
        );
        assert_eq!(
            ctx.cap_height(SYNTHETIC_BOLD_MONO, size),
            ctx.cap_height(FontId(3), size)
        );
    }

    #[test]
    fn bundled_faces_without_ideographic_metrics_fall_back_to_ascent_and_descent() {
        let ctx = FontContext::with_bundled_fonts();
        for id in 0..4 {
            let f = FontId(id);
            let size = 20.0;
            let m = ctx.metrics(f, size);
            let ideo = ctx.ideographic_metrics(f, size);
            assert!((ideo.over - m.ascent).abs() < 1e-4, "face {id}");
            assert!((ideo.under - m.descent).abs() < 1e-4, "face {id}");
            assert!((ideo.ink_over - m.ascent).abs() < 1e-4, "face {id}");
            assert!((ideo.ink_under - m.descent).abs() < 1e-4, "face {id}");
        }
        // Synthetic bold does not change the metrics; hostile sizes give zeros.
        assert_eq!(
            ctx.ideographic_metrics(SYNTHETIC_BOLD_SERIF, 20.0),
            ctx.ideographic_metrics(FontId(2), 20.0)
        );
        assert_eq!(
            ctx.ideographic_metrics(FontId(0), f32::NAN),
            IdeographicMetrics::ZERO
        );
        assert_eq!(
            ctx.ideographic_metrics(FontId(0), -1.0),
            IdeographicMetrics::ZERO
        );
        assert_eq!(
            ctx.ideographic_metrics(FontId(u16::MAX), 20.0),
            IdeographicMetrics::ZERO
        );
    }

    fn table_checksum(data: &[u8]) -> u32 {
        let mut sum = 0u32;
        for chunk in data.chunks(4) {
            let mut word = [0u8; 4];
            word[..chunk.len()].copy_from_slice(chunk);
            sum = sum.wrapping_add(u32::from_be_bytes(word));
        }
        sum
    }

    /// An sfnt with the table `tag` replaced by `data`, for tests of otherwise unused tables.
    fn with_table(font: &[u8], tag: &[u8; 4], data: &[u8]) -> Vec<u8> {
        let count = u16::from_be_bytes([font[4], font[5]]) as usize;
        let mut tables: Vec<([u8; 4], Vec<u8>)> = Vec::new();
        for i in 0..count {
            let e = 12 + i * 16;
            let t: [u8; 4] = font[e..e + 4].try_into().unwrap();
            if &t == tag {
                continue;
            }
            let off = u32::from_be_bytes(font[e + 8..e + 12].try_into().unwrap()) as usize;
            let len = u32::from_be_bytes(font[e + 12..e + 16].try_into().unwrap()) as usize;
            tables.push((t, font[off..off + len].to_vec()));
        }
        tables.push((*tag, data.to_vec()));
        tables.sort_by_key(|(t, _)| *t);
        let count = tables.len();
        let mut out = font[..4].to_vec();
        let mut pow = 1u16;
        let mut selector = 0u16;
        while pow * 2 <= count as u16 {
            pow *= 2;
            selector += 1;
        }
        out.extend_from_slice(&(count as u16).to_be_bytes());
        out.extend_from_slice(&(pow * 16).to_be_bytes());
        out.extend_from_slice(&selector.to_be_bytes());
        out.extend_from_slice(&((count as u16) * 16 - pow * 16).to_be_bytes());
        let mut offset = 12 + 16 * count;
        let mut records = Vec::new();
        let mut body = Vec::new();
        for (t, d) in &tables {
            records.push((*t, table_checksum(d), d.len()));
            body.extend_from_slice(d);
            while body.len() % 4 != 0 {
                body.push(0);
            }
        }
        for (t, sum, len) in records {
            out.extend_from_slice(&t);
            out.extend_from_slice(&sum.to_be_bytes());
            out.extend_from_slice(&(offset as u32).to_be_bytes());
            out.extend_from_slice(&(len as u32).to_be_bytes());
            offset += len.div_ceil(4) * 4;
        }
        out.extend_from_slice(&body);
        out
    }

    /// A BASE table with one `DFLT` script and the four ideographic baseline tags.
    fn ideographic_base(icfb: i16, icft: i16, ideo: i16, idtp: i16) -> Vec<u8> {
        let mut b = Vec::new();
        b.extend_from_slice(&[0, 1, 0, 0]); // version 1.0
        b.extend_from_slice(&8u16.to_be_bytes()); // horizontal axis at 8
        b.extend_from_slice(&0u16.to_be_bytes()); // no vertical axis
        // Axis (at 8): tag list at +4, script list at +4+18 = +22.
        b.extend_from_slice(&4u16.to_be_bytes());
        b.extend_from_slice(&22u16.to_be_bytes());
        // BaseTagList: sorted tags icfb, icft, ideo, idtp.
        b.extend_from_slice(&4u16.to_be_bytes());
        b.extend_from_slice(b"icfbicftideoidtp");
        // BaseScriptList: one DFLT record pointing at BaseScript at +8.
        b.extend_from_slice(&1u16.to_be_bytes());
        b.extend_from_slice(b"DFLT");
        b.extend_from_slice(&8u16.to_be_bytes());
        // BaseScript: BaseValues at +6, no min/max or language systems.
        b.extend_from_slice(&6u16.to_be_bytes());
        b.extend_from_slice(&0u16.to_be_bytes());
        b.extend_from_slice(&0u16.to_be_bytes());
        // BaseValues: default baseline 0, four coordinates starting at +12.
        b.extend_from_slice(&0u16.to_be_bytes());
        b.extend_from_slice(&4u16.to_be_bytes());
        for i in 0..4u16 {
            b.extend_from_slice(&(12 + i * 4).to_be_bytes());
        }
        for value in [icfb, icft, ideo, idtp] {
            b.extend_from_slice(&1u16.to_be_bytes());
            b.extend_from_slice(&value.to_be_bytes());
        }
        b
    }

    fn web_face(family: &str) -> WebFaceDesc {
        WebFaceDesc {
            family: family.into(),
            weight: (400, 400),
            style: WebStyle::Normal,
            auto_weight: false,
            width: None,
            slant: None,
            features: Vec::new(),
            variations: Vec::new(),
            unicode_ranges: Vec::new(),
            order: 0,
            ascent_override: None,
            descent_override: None,
            line_gap_override: None,
            size_adjust: 1.0,
        }
    }

    fn ideographic_metrics_of(base: &[u8]) -> IdeographicMetrics {
        let ctx = FontContext::with_bundled_fonts();
        let sfnt = with_table(SANS, b"BASE", base);
        let font = WebFont::parse(sfnt).expect("a font with BASE parses");
        ctx.add_web_face(web_face("IdeoTest"), &font).unwrap();
        let query = FontQuery {
            family: Family::SansSerif,
            weight: 400,
            italic: false,
        };
        let id = ctx.select_named(&query, &["IdeoTest"]);
        assert!(ctx.is_web(id));
        ctx.ideographic_metrics(id, 100.0)
    }

    #[test]
    fn base_ideographic_metrics_are_read_and_malformed_ones_fall_back() {
        let m = ideographic_metrics_of(&ideographic_base(-200, 1700, -300, 1800));
        // Design units of the 2048-upem DejaVu face scaled to 100px.
        let scale = 100.0 / 2048.0;
        assert!((m.ink_under - 200.0 * scale).abs() < 1e-3, "{m:?}");
        assert!((m.ink_over - 1700.0 * scale).abs() < 1e-3, "{m:?}");
        assert!((m.under - 300.0 * scale).abs() < 1e-3, "{m:?}");
        assert!((m.over - 1800.0 * scale).abs() < 1e-3, "{m:?}");
        // An out-of-range BASE offset falls back to the ascent/descent.
        let bad = ideographic_metrics_of(&[0, 1, 0, 0, 0xff, 0xff, 0, 0]);
        let ctx = FontContext::with_bundled_fonts();
        let reference = ctx.metrics(FontId(0), 100.0);
        assert!((bad.over - reference.ascent).abs() < 1e-3, "{bad:?}");
        assert!((bad.under - reference.descent).abs() < 1e-3, "{bad:?}");
        assert!((bad.ink_over - reference.ascent).abs() < 1e-3, "{bad:?}");
        assert!((bad.ink_under - reference.descent).abs() < 1e-3, "{bad:?}");
        // Truncated table data also falls back rather than panicking.
        let truncated = ideographic_metrics_of(&ideographic_base(-200, 1700, -300, 1800)[..10]);
        assert!(
            (truncated.over - reference.ascent).abs() < 1e-3,
            "{truncated:?}"
        );
        assert!(
            (truncated.under - reference.descent).abs() < 1e-3,
            "{truncated:?}"
        );
    }
}
