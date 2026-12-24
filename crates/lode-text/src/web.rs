//! Web fonts (`@font-face`): parsing and validating downloaded font data, the WOFF 1.0 container,
//! and the per-context registry of loaded faces with CSS Fonts 4 §5.2 matching.
//!
//! Font data comes from the page and is untrusted. [`WebFont::parse`] never panics: it accepts
//! TrueType and OpenType (`sfnt`) data, WOFF 1.0 (zlib compressed tables, rebuilt into an
//! `sfnt`) and WOFF2 (Brotli, with the glyf/loca/hmtx transforms undone, see [`crate::woff2`]), bounded by [`MAX_WEB_FONT_BYTES`] for the decoded font and
//! [`MAX_WOFF_TABLES`] tables. A font the parser (skrifa) rejects, that has no usable character map
//! or no vertical metrics, or whose WOFF container is inconsistent is an error: the caller treats
//! the load as failed. Font collections (`ttcf`), also as WOFF2, are not supported.
//!
//! Matching: among the faces registered under a family name (ASCII case-insensitive), faces are
//! ordered by width, then by style (for an italic or oblique request: italic, oblique, normal; for a normal
//! request: normal, oblique, italic), then by weight following CSS Fonts 4 §5.2 (a range that
//! contains the weight first; for a weight in 400..=500 the weights up to 500 above it, then
//! those below, then those above 500; below 400 the lighter ones then the heavier ones; above 500
//! the heavier ones then the lighter ones), and among equal faces the one declared last wins.
//! Variable axes are applied through the variation-instance
//! registry shared by the contexts of one page (see [`crate::stack`]): each distinct normalized
//! location gets its own id and `skrifa::Font` instance, at most [`MAX_VARIATION_INSTANCES`] per
//! page (past the cap the default instance is used). The metric overrides (`ascent-override`, `descent-override`,
//! `line-gap-override`) replace the face's vertical metrics in [`FontContext::metrics`], and the
//! `size-adjust` multiplier scales the face's outlines, advances and all its metrics (the
//! overrides included) in every measurement and glyph outline.

use std::collections::HashMap;
use std::io::Read;
use std::sync::Arc;

use crate::{Face, FontId};

/// Largest decoded web font (the `sfnt` after a WOFF container is unpacked), in bytes.
pub const MAX_WEB_FONT_BYTES: usize = 64 * 1024 * 1024;
/// Most tables a WOFF container may declare.
pub const MAX_WOFF_TABLES: usize = 64;
/// Most web faces one [`FontContext`](crate::FontContext) holds.
pub const MAX_WEB_FACES: usize = 256;
/// Most variation instances one page (and its frames) can create; past it the default instance
/// is used (documented in `docs/SECURITY_MODEL.md`).
pub const MAX_VARIATION_INSTANCES: usize = 4096;
/// Largest `size-adjust` multiplier (`1000%` of the font size); larger values are clamped
/// (documented in `docs/SECURITY_MODEL.md`).
pub const MAX_SIZE_ADJUST_DESCRIPTOR: f32 = 10.0;
/// Most `font-variation-settings` entries a web face keeps; later entries are dropped
/// (the CSS parser rejects a descriptor with more than 32).
pub const MAX_WEB_VARIATION_SETTINGS: usize = 32;
/// Largest magnitude of a web face's variation setting; larger values are clamped.
pub const MAX_WEB_VARIATION_VALUE: f32 = 1_000_000.0;
/// First [`FontId`](crate::FontId) of the variation instances (the free gap between system ids
/// `14..` and [`WEB_FONT_ID_BASE`]).
pub(crate) const VARIATION_ID_BASE: u16 = 0x1000;
/// The first [`FontId`](crate::FontId) of the web faces.
pub(crate) const WEB_FONT_ID_BASE: u16 = 0x4000;
/// Id ranges of [`MAX_WEB_FACES`] ids each that fit above [`WEB_FONT_ID_BASE`]: range 0 is the
/// page's context, the others go to the contexts of its frames' documents
/// ([`FontContext::fork_linked`](crate::FontContext::fork_linked)).
pub(crate) const ID_RANGES: usize = (0x1_0000 - WEB_FONT_ID_BASE as usize) / MAX_WEB_FACES;

/// What the contexts of one page (the page's and its frames') share: which id ranges are taken
/// and the frames' contexts, so that the page's context can find the face behind any id of the
/// display list it paints.
pub(crate) struct Linked {
    pub(crate) used: std::sync::Mutex<[bool; ID_RANGES]>,
    pub(crate) children: std::sync::RwLock<Vec<std::sync::Weak<crate::FontContext>>>,
    pub(crate) variations: std::sync::Mutex<VariationRegistry>,
}

/// One varied instance of a face, or a stack of faces: the base face id (for web metadata and
/// metric overrides) and the `skrifa::Font` at its normalized variation location.
pub(crate) struct VariationEntry {
    pub(crate) base: FontId,
    /// `None`: the base face as it is.
    pub(crate) face: Option<Arc<Face>>,
    /// The face id its glyphs carry, for a stack (see [`crate::stack`]).
    pub(crate) glyphs: Option<FontId>,
    /// Its outlines are emboldened.
    pub(crate) bold: bool,
    /// The `slnt` axis leans its outlines.
    pub(crate) slanted: bool,
    /// What a stack was made for.
    pub(crate) request: Option<Arc<crate::stack::Request>>,
}

/// Variation instances and stacks shared by the contexts of one page.
#[derive(Default)]
pub(crate) struct VariationRegistry {
    pub(crate) entries: Vec<VariationEntry>,
    pub(crate) map: HashMap<crate::stack::Key, u16>,
}

impl std::fmt::Debug for Linked {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Linked").finish_non_exhaustive()
    }
}

impl Linked {
    pub(crate) fn new() -> Linked {
        let mut used = [false; ID_RANGES];
        used[0] = true;
        Linked {
            used: std::sync::Mutex::new(used),
            children: std::sync::RwLock::default(),
            variations: std::sync::Mutex::default(),
        }
    }
}

/// Why a web font was refused.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum WebFontError {
    /// The data is not a font the parser accepts, or lacks a character map or metrics.
    Invalid,
    /// A WOFF container that is truncated, inconsistent or over a limit.
    BadContainer,
    /// Font collections (`ttcf`).
    UnsupportedFormat,
    /// The decoded font is over [`MAX_WEB_FONT_BYTES`].
    TooLarge,
    /// The registry holds [`MAX_WEB_FACES`] faces already.
    TooMany,
}

/// A validated web font, ready to be registered with
/// [`FontContext::add_web_face`](crate::FontContext::add_web_face). `Send + Sync`, so a worker
/// thread can parse it.
#[derive(Clone, Debug)]
pub struct WebFont {
    face: Arc<Face>,
}

impl WebFont {
    /// Parses `data`: `sfnt` (TrueType, OpenType), WOFF 1.0 or WOFF2.
    pub fn parse(data: Vec<u8>) -> Result<WebFont, WebFontError> {
        let sfnt = match data.get(..4) {
            Some(b"wOFF") => decode_woff(&data)?,
            Some(b"wOF2") => crate::woff2::decode_woff2(&data)?,
            Some(b"ttcf") => return Err(WebFontError::UnsupportedFormat),
            Some(_) if data.len() <= MAX_WEB_FONT_BYTES => data,
            Some(_) => return Err(WebFontError::TooLarge),
            None => return Err(WebFontError::Invalid),
        };
        let face = Face::from_source(sfnt, 0)
            .ok_or(WebFontError::Invalid)?
            .untrusted();
        // A font is only usable with a character map that maps something, and vertical metrics
        // (the line box needs them).
        let maps_something = face.font.charmap().unicodes().any(|(_, g)| g.to_u32() != 0);
        if !maps_something || face.font.metrics().hhea_line.is_none() {
            return Err(WebFontError::Invalid);
        }
        Ok(WebFont {
            face: Arc::new(face),
        })
    }
}

fn be32(d: &[u8], at: usize) -> Option<u32> {
    Some(u32::from_be_bytes(
        d.get(at..at.checked_add(4)?)?.try_into().ok()?,
    ))
}

fn be16(d: &[u8], at: usize) -> Option<u16> {
    Some(u16::from_be_bytes(
        d.get(at..at.checked_add(2)?)?.try_into().ok()?,
    ))
}

/// Unpacks a WOFF 1.0 file into an `sfnt` (W3C WOFF 1.0 §3 and §5): the 44-byte header, a table
/// directory of 20-byte entries, and per table either the stored bytes (`compLength ==
/// origLength`) or a zlib stream that must inflate to exactly `origLength` bytes.
fn decode_woff(d: &[u8]) -> Result<Vec<u8>, WebFontError> {
    let bad = WebFontError::BadContainer;
    let flavor = be32(d, 4).ok_or(bad)?;
    let length = be32(d, 8).ok_or(bad)? as usize;
    let num_tables = usize::from(be16(d, 12).ok_or(bad)?);
    let total_sfnt = be32(d, 16).ok_or(bad)? as usize;
    if length != d.len() || num_tables == 0 || num_tables > MAX_WOFF_TABLES {
        return Err(bad);
    }
    if total_sfnt > MAX_WEB_FONT_BYTES {
        return Err(WebFontError::TooLarge);
    }
    struct Entry {
        tag: [u8; 4],
        data: Vec<u8>,
        checksum: u32,
    }
    let mut entries: Vec<Entry> = Vec::with_capacity(num_tables);
    let mut decoded_total = 0usize;
    for i in 0..num_tables {
        let at = 44 + i * 20;
        let tag: [u8; 4] = d
            .get(at..at + 4)
            .and_then(|t| t.try_into().ok())
            .ok_or(bad)?;
        let offset = be32(d, at + 4).ok_or(bad)? as usize;
        let comp = be32(d, at + 8).ok_or(bad)? as usize;
        let orig = be32(d, at + 12).ok_or(bad)? as usize;
        let checksum = be32(d, at + 16).ok_or(bad)?;
        // Tables are sorted by tag, without duplicates.
        if entries.last().is_some_and(|e| e.tag >= tag) || comp > orig {
            return Err(bad);
        }
        decoded_total = decoded_total.checked_add(orig).ok_or(bad)?;
        if decoded_total > MAX_WEB_FONT_BYTES {
            return Err(WebFontError::TooLarge);
        }
        let stored = d
            .get(offset..offset.checked_add(comp).ok_or(bad)?)
            .ok_or(bad)?;
        let data = if comp == orig {
            stored.to_vec()
        } else {
            let mut out = Vec::with_capacity(orig);
            let mut z = flate2::read::ZlibDecoder::new(stored).take(orig as u64 + 1);
            z.read_to_end(&mut out).map_err(|_| bad)?;
            if out.len() != orig {
                return Err(bad);
            }
            out
        };
        entries.push(Entry {
            tag,
            data,
            checksum,
        });
    }
    // Rebuild the sfnt: offset table, directory, then the tables on 4-byte boundaries.
    let n = num_tables as u16;
    let mut entry_selector = 0u16;
    while (1u32 << (entry_selector + 1)) <= u32::from(n) {
        entry_selector += 1;
    }
    let search_range = (1u16 << entry_selector) * 16;
    let range_shift = n * 16 - search_range;
    let mut out = Vec::with_capacity(total_sfnt.max(12 + 16 * num_tables));
    out.extend_from_slice(&flavor.to_be_bytes());
    out.extend_from_slice(&n.to_be_bytes());
    out.extend_from_slice(&search_range.to_be_bytes());
    out.extend_from_slice(&entry_selector.to_be_bytes());
    out.extend_from_slice(&range_shift.to_be_bytes());
    let mut offset = 12 + 16 * num_tables;
    for e in &entries {
        out.extend_from_slice(&e.tag);
        out.extend_from_slice(&e.checksum.to_be_bytes());
        out.extend_from_slice(&u32::try_from(offset).map_err(|_| bad)?.to_be_bytes());
        out.extend_from_slice(&u32::try_from(e.data.len()).map_err(|_| bad)?.to_be_bytes());
        offset = offset
            .checked_add(e.data.len().div_ceil(4) * 4)
            .ok_or(bad)?;
        if offset > MAX_WEB_FONT_BYTES + 12 + 16 * MAX_WOFF_TABLES + 4 * MAX_WOFF_TABLES {
            return Err(WebFontError::TooLarge);
        }
    }
    for e in &entries {
        out.extend_from_slice(&e.data);
        out.resize(out.len().div_ceil(4) * 4, 0);
    }
    Ok(out)
}

/// `font-style` of a registered face.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum WebStyle {
    Normal,
    Italic,
    Oblique,
}

/// How a web face is registered (the `@font-face` descriptors).
#[derive(Clone, Debug, PartialEq)]
pub struct WebFaceDesc {
    /// The family name; matching ignores ASCII case.
    pub family: String,
    /// Inclusive weight range, `1..=1000`.
    pub weight: (u16, u16),
    pub style: WebStyle,
    /// The rule has no `font-weight`: a variable font answers for the whole range of its axis.
    pub auto_weight: bool,
    /// Inclusive `font-stretch` range in percent; `None` without the descriptor.
    pub width: Option<(f32, f32)>,
    /// Inclusive range of slants in degrees (`font-style`); `None` without the descriptor.
    pub slant: Option<(f32, f32)>,
    /// `font-feature-settings` of the rule.
    pub features: Vec<([u8; 4], u32)>,
    /// `font-variation-settings` of the rule: default axis values (tag, value), finite and
    /// clamped to ±[`MAX_WEB_VARIATION_VALUE`], at most [`MAX_WEB_VARIATION_SETTINGS`].
    pub variations: Vec<([u8; 4], f32)>,
    /// Inclusive code point ranges the face is used for; empty means all characters.
    pub unicode_ranges: Vec<(u32, u32)>,
    /// Declaration order (the index of the `@font-face` rule): among faces that match equally,
    /// the one with the higher value wins, as the later rule does in CSS. Equal values fall back
    /// to registration order.
    pub order: u32,
    /// `ascent-override` as a ratio of the font size (`None`: the face's own metric).
    pub ascent_override: Option<f32>,
    /// `descent-override` as a ratio of the font size.
    pub descent_override: Option<f32>,
    /// `line-gap-override` as a ratio of the font size.
    pub line_gap_override: Option<f32>,
    /// `size-adjust` as a multiplier of the font size (`1.0` when unspecified): scales the
    /// face's outlines, advances and all its metrics, including the overrides.
    pub size_adjust: f32,
}

pub(crate) struct WebFace {
    pub(crate) enabled: bool,
    pub(crate) family: String,
    pub(crate) weight: (u16, u16),
    pub(crate) style: WebStyle,
    pub(crate) auto_weight: bool,
    pub(crate) width: Option<(f32, f32)>,
    pub(crate) slant: Option<(f32, f32)>,
    pub(crate) features: Vec<([u8; 4], u32)>,
    pub(crate) variations: Vec<([u8; 4], f32)>,
    ranges: Vec<(u32, u32)>,
    pub(crate) order: u32,
    pub(crate) ascent_override: Option<f32>,
    pub(crate) descent_override: Option<f32>,
    pub(crate) line_gap_override: Option<f32>,
    pub(crate) size_adjust: f32,
    pub(crate) face: Arc<Face>,
}

impl WebFace {
    /// Whether `c` is inside the face's `unicode-range` (any character without one).
    pub(crate) fn range_has(&self, c: char) -> bool {
        let u = c as u32;
        self.ranges.is_empty() || self.ranges.iter().any(|&(lo, hi)| lo <= u && u <= hi)
    }

    /// Whether the face is used for `c`: inside its `unicode-range` and mapped by the font.
    pub(crate) fn covers(&self, c: char) -> bool {
        let u = c as u32;
        (self.ranges.is_empty() || self.ranges.iter().any(|&(lo, hi)| lo <= u && u <= hi))
            && self.face.covers(c)
    }
}

/// The faces registered with one context, in declaration order. Their ids are `base` plus the
/// index, at most `cap` of them (0 for a context that got no id range).
pub(crate) struct WebFonts {
    pub(crate) faces: Vec<WebFace>,
    pub(crate) base: u16,
    cap: usize,
}

impl Default for WebFonts {
    fn default() -> WebFonts {
        WebFonts::with_range(WEB_FONT_ID_BASE, MAX_WEB_FACES)
    }
}

impl WebFonts {
    pub(crate) fn with_range(base: u16, cap: usize) -> WebFonts {
        WebFonts {
            faces: Vec::new(),
            base,
            cap,
        }
    }

    /// The id of the face at index `i`.
    pub(crate) fn id_of(&self, i: usize) -> Option<u16> {
        self.base.checked_add(u16::try_from(i).ok()?)
    }

    pub(crate) fn add(&mut self, desc: WebFaceDesc, font: &WebFont) -> Result<u16, WebFontError> {
        if self.faces.len() >= self.cap.min(MAX_WEB_FACES) {
            return Err(WebFontError::TooMany);
        }
        let id = self.id_of(self.faces.len()).ok_or(WebFontError::TooMany)?;
        let size_adjust = if desc.size_adjust.is_finite() && desc.size_adjust >= 0.0 {
            desc.size_adjust.min(MAX_SIZE_ADJUST_DESCRIPTOR)
        } else {
            1.0
        };
        let variations = desc
            .variations
            .into_iter()
            .filter(|&(tag, value)| {
                value.is_finite() && tag.iter().all(|b| (0x20..=0x7e).contains(b))
            })
            .take(MAX_WEB_VARIATION_SETTINGS)
            .map(|(tag, value)| {
                (
                    tag,
                    value.clamp(-MAX_WEB_VARIATION_VALUE, MAX_WEB_VARIATION_VALUE),
                )
            })
            .collect();
        self.faces.push(WebFace {
            enabled: true,
            family: desc.family.to_ascii_lowercase(),
            weight: (desc.weight.0.clamp(1, 1000), desc.weight.1.clamp(1, 1000)),
            style: desc.style,
            auto_weight: desc.auto_weight,
            width: desc.width,
            slant: desc.slant,
            features: desc.features,
            variations,
            ranges: desc.unicode_ranges,
            order: desc.order,
            ascent_override: desc.ascent_override,
            descent_override: desc.descent_override,
            line_gap_override: desc.line_gap_override,
            size_adjust,
            face: Arc::clone(&font.face),
        });
        Ok(id)
    }

    pub(crate) fn get(&self, id: u16) -> Option<&WebFace> {
        self.faces.get(usize::from(id.checked_sub(self.base)?))
    }

    pub(crate) fn has_family(&self, name: &str) -> bool {
        self.faces
            .iter()
            .any(|f| f.enabled && f.family.eq_ignore_ascii_case(name))
    }

    /// The faces of `family` (lowercase) best first for a request of `width` (percent), `weight`
    /// and `italic`. Indices into [`WebFonts::faces`].
    pub(crate) fn ordered(
        &self,
        family: &str,
        weight: u16,
        italic: bool,
        width: f32,
    ) -> Vec<usize> {
        type Key = (Rank, std::cmp::Reverse<(u32, usize)>, usize);
        let mut keyed: Vec<Key> = self
            .faces
            .iter()
            .enumerate()
            .filter(|(_, f)| f.enabled && f.family == family)
            .map(|(i, f)| {
                (
                    rank((weight, italic, width), (f.weight, f.style, f.width)),
                    std::cmp::Reverse((f.order, i)),
                    i,
                )
            })
            .collect();
        keyed.sort();
        keyed.into_iter().map(|k| k.2).collect()
    }

    /// The style a face of a registered id was declared with, as a query: the lowest weight of
    /// its range, whether it is not normal, and its lowest width.
    pub(crate) fn query_of(&self, id: u16) -> Option<(String, u16, bool, f32)> {
        let f = self.get(id)?;
        Some((
            f.family.clone(),
            f.weight.0,
            f.style != WebStyle::Normal,
            f.width.map_or(100.0, |w| w.0),
        ))
    }
}

pub(crate) type Rank = (u8, u32, u8, u8, u32);

/// How well a face with the descriptors `face` (weight, style, width) answers a request for a
/// weight, an italic and a width: smaller is better.
pub(crate) fn rank(
    (weight, italic, width): (u16, bool, f32),
    face: ((u16, u16), WebStyle, Option<(f32, f32)>),
) -> Rank {
    let style = match (italic, face.1) {
        (true, WebStyle::Italic) | (false, WebStyle::Normal) => 0,
        (_, WebStyle::Oblique) => 1,
        _ => 2,
    };
    let (group, dist) = weight_rank(weight, face.0);
    let (side, off) = width_rank(width, face.2.unwrap_or((100.0, 100.0)));
    (side, off, style, group, dist)
}

/// CSS Fonts 4 §5.2 width preference of a face with the width range `range`: `(group, distance)`,
/// smaller is better. Up to 100 % the narrower faces come first, above it the wider ones.
fn width_rank(desired: f32, range: (f32, f32)) -> (u8, u32) {
    let d = if desired.is_finite() { desired } else { 100.0 };
    let off = |v: f32| (v * 100.0) as u32;
    if d < range.0 {
        (if d <= 100.0 { 2 } else { 1 }, off(range.0 - d))
    } else if d > range.1 {
        (if d <= 100.0 { 1 } else { 2 }, off(d - range.1))
    } else {
        (0, 0)
    }
}

/// CSS Fonts 4 §5.2 weight preference of a face with weight range `range` for the desired
/// weight: `(group, distance)`, smaller is better.
fn weight_rank(desired: u16, range: (u16, u16)) -> (u8, u32) {
    let (lo, hi) = (u32::from(range.0), u32::from(range.1));
    let d = u32::from(desired);
    if lo <= d && d <= hi {
        return (0, 0);
    }
    let above = lo > d;
    let dist = if above { lo - d } else { d - hi };
    let group = if (400..=500).contains(&d) {
        match (above, lo <= 500) {
            (true, true) => 1,
            (false, _) => 2,
            (true, false) => 3,
        }
    } else if d < 400 {
        if above { 2 } else { 1 }
    } else if above {
        1
    } else {
        2
    };
    (group, dist)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn weight_preference_follows_css_fonts_4() {
        let order = |d: u16, faces: &[(u16, u16)]| -> Vec<usize> {
            let mut v: Vec<(usize, (u8, u32))> = faces
                .iter()
                .enumerate()
                .map(|(i, &r)| (i, weight_rank(d, r)))
                .collect();
            v.sort_by_key(|&(_, k)| k);
            v.into_iter().map(|x| x.0).collect()
        };
        let f = [
            (100, 100),
            (300, 300),
            (400, 400),
            (500, 500),
            (700, 700),
            (900, 900),
        ];
        // 400: itself, then 500, then lighter descending, then heavier.
        assert_eq!(order(400, &f), [2, 3, 1, 0, 4, 5]);
        // 450: heavier up to 500, then lighter descending, then above 500.
        assert_eq!(order(450, &f), [3, 2, 1, 0, 4, 5]);
        // 200: lighter descending, then heavier ascending.
        assert_eq!(order(200, &f), [0, 1, 2, 3, 4, 5]);
        // 600: heavier ascending, then lighter descending.
        assert_eq!(order(600, &f), [4, 5, 3, 2, 1, 0]);
        // A range containing the weight wins.
        assert_eq!(order(650, &[(400, 400), (600, 800), (900, 900)])[0], 1);
    }

    #[test]
    fn junk_is_an_error_not_a_panic() {
        for data in [
            vec![],
            vec![0],
            b"wOFF".to_vec(),
            b"wOF2....".to_vec(),
            b"ttcf....".to_vec(),
            b"OTTO\0\0\0\0\0\0\0\0\0\0\0\0".to_vec(),
            vec![0u8; 1000],
            (0..=255u8).cycle().take(5000).collect(),
        ] {
            assert!(WebFont::parse(data).is_err());
        }
    }

    #[test]
    fn web_fonts_keep_no_shaping_plans() {
        // A plan's size follows the font's lookup lists, which a web font controls: its plans are
        // built per run and dropped. The bundled faces keep theirs.
        let web = WebFont::parse(crate::SANS.to_vec()).unwrap();
        let features = [harfrust::Feature::new(harfrust::Tag::new(b"liga"), 1, ..)];
        for _ in 0..3 {
            web.face
                .plan(harfrust::Direction::LeftToRight, None, None, &features);
        }
        assert!(web.face.plans.lock().unwrap().is_empty());
        let bundled = Face::parse(crate::SANS).unwrap();
        bundled.plan(harfrust::Direction::LeftToRight, None, None, &features);
        assert_eq!(bundled.plans.lock().unwrap().len(), 1);
    }
}
