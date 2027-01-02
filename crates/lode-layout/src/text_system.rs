//! The text services layout needs, behind a small trait so that unit tests can
//! use deterministic fake metrics. Production code uses [`FontContext`].

use lode_css::{
    ComputedStyle, FontFeatureSetting, FontSizeAdjust, FontStyle, FontVariantEmoji, GenericFamily,
    MAX_FONT_SIZE,
};
use lode_text::{
    BreakOpportunity, DecorationMetrics, EmojiVariant, Family, FontContext, FontId, FontMetrics,
    FontQuery, IdeographicMetrics, ShapedRun,
};

pub(crate) trait TextSystem {
    /// Whether the primary face advertises this GSUB feature.
    fn has_substitution(&self, _font: FontId, _tag: [u8; 4]) -> bool {
        false
    }

    /// Whether the face has half-width forms of its fullwidth punctuation (test text systems do).
    fn has_spacing_halves(&self, _font: FontId, _vertical: bool) -> bool {
        true
    }

    fn select(&self, query: &FontQuery) -> FontId;
    /// As `select`, synthesizing a bold for families without one when `synthesize_bold`. The
    /// default (test text systems) never synthesizes.
    fn select_with(&self, query: &FontQuery, synthesize_bold: bool) -> FontId {
        let _ = synthesize_bold;
        self.select(query)
    }
    /// As `select_with`, trying the named `font-family` entries of the style first (system
    /// fonts). The default ignores the names (text systems without system fonts).
    fn select_named_with(
        &self,
        query: &FontQuery,
        names: &[String],
        synthesize_bold: bool,
    ) -> FontId {
        let _ = names;
        self.select_with(query, synthesize_bold)
    }
    fn select_named_width(
        &self,
        query: &FontQuery,
        names: &[String],
        synthesize_bold: bool,
        _width: f32,
    ) -> FontId {
        self.select_named_with(query, names, synthesize_bold)
    }
    /// As `select_named_width`, with the weight, width and slant for variable faces.
    fn select_styled(
        &self,
        query: &FontQuery,
        names: &[String],
        style: &lode_text::FaceStyle,
    ) -> FontId {
        self.select_named_width(query, names, style.synthesize_bold, style.width)
    }
    /// Applies user-space variation `settings` (`tag`, value) to `font` and returns the font id
    /// to use for shaping, metrics and outlines. The default (test text systems) ignores them.
    fn vary_font(&self, font: FontId, settings: &[([u8; 4], f32)]) -> FontId {
        let _ = settings;
        font
    }
    fn metrics(&self, font: FontId, size_px: f32) -> FontMetrics;
    /// Whether [`Self::metrics`] are whole pixels. The leading above a line is then too, so
    /// that the text of a box at a whole pixel stands on one.
    fn whole_pixels(&self) -> bool {
        false
    }
    /// The average and the greatest width of a character, in px (see
    /// [`FontContext::field_chars`]). The default measures a `0` (test text systems).
    fn field_chars(&self, font: FontId, size_px: f32) -> (f32, f32) {
        let zero = self.shape(font, size_px, "0").width;
        (zero, zero)
    }
    /// The x-height of `font` at `size_px`, in px, when the text system can measure it (for
    /// `font-size-adjust`). The default cannot (test text systems without outlines), so
    /// `font-size-adjust` leaves their used size alone.
    fn x_height(&self, font: FontId, size_px: f32) -> Option<f32> {
        let _ = (font, size_px);
        None
    }
    /// The cap height of `font` at `size_px`, in px (see `lode_text::FontContext::cap_height`).
    /// The default cannot measure it (test text systems without outlines) and layout falls back
    /// to 0.7 em.
    fn cap_height(&self, font: FontId, size_px: f32) -> Option<f32> {
        let _ = (font, size_px);
        None
    }
    /// The ideographic em-box and ink edges of `font` at `size_px` (CSS Inline Layout 3 §3.2),
    /// for `text-box-edge` and `line-fit-edge`. The default is `None` (test text systems have
    /// no font table), and layout uses the ascent and descent as the em-box fallback.
    fn ideographic_metrics(&self, _font: FontId, _size_px: f32) -> Option<IdeographicMetrics> {
        None
    }
    fn ideographic_advance(&self, _font: FontId, size: f32, _vertical: bool) -> f32 {
        size
    }
    fn decoration_metrics(&self, font: FontId, size_px: f32) -> DecorationMetrics;
    /// The first and last x where the outline of `glyph_id` at `size_px` crosses the band
    /// between two heights, in px relative to the glyph's pen position on the baseline (x
    /// right, y down), used to interrupt decoration lines (`text-decoration-skip-ink`). The
    /// default is `None` (test text systems have no outlines), so their decorations are never
    /// interrupted.
    fn glyph_ink(
        &self,
        font: FontId,
        glyph_id: u16,
        size_px: f32,
        band: (f32, f32),
    ) -> Option<(f32, f32)> {
        let _ = (font, glyph_id, size_px, band);
        None
    }
    /// The bounds `(left, top, right, bottom)` of the outline of `glyph_id` at `size_px`, in px
    /// relative to the pen position on the baseline (y down), for the exclusion area of an
    /// `initial-letter` drop cap (CSS Inline Layout 3 §7.5.5). The default is `None` (test text
    /// systems have no outlines), so the exclusion uses the lines the cap spans.
    fn glyph_bounds(
        &self,
        font: FontId,
        glyph_id: u16,
        size_px: f32,
    ) -> Option<(f32, f32, f32, f32)> {
        let _ = (font, glyph_id, size_px);
        None
    }
    fn shape(&self, font: FontId, size_px: f32, text: &str) -> ShapedRun;
    /// Shapes one bidi run, right to left when `rtl` (glyphs in visual order). The default
    /// ignores the direction (for text systems without bidi support).
    fn shape_dir(&self, font: FontId, size_px: f32, text: &str, rtl: bool) -> ShapedRun {
        let _ = rtl;
        self.shape(font, size_px, text)
    }
    /// Shapes one bidi run with OpenType `features` (tag, value) applied to all of it, later
    /// entries overriding earlier ones. The default ignores the features (for text systems
    /// without OpenType support).
    fn shape_features(
        &self,
        font: FontId,
        size_px: f32,
        text: &str,
        rtl: bool,
        features: &[([u8; 4], u32)],
    ) -> ShapedRun {
        let _ = features;
        self.shape_dir(font, size_px, text, rtl)
    }
    /// As `shape_features`, with `font-variant-emoji`'s `emoji` applied before font fallback.
    /// The default (test text systems) ignores it.
    fn shape_features_emoji(
        &self,
        font: FontId,
        size_px: f32,
        text: &str,
        rtl: bool,
        features: &[([u8; 4], u32)],
        emoji: EmojiVariant,
    ) -> ShapedRun {
        let _ = emoji;
        self.shape_features(font, size_px, text, rtl, features)
    }
    /// Shapes one bidi run with OpenType `features` that may carry inclusive Unicode code point
    /// ranges. The default flattens the ranges and calls [`Self::shape_features_emoji`].
    fn shape_features_ranged(
        &self,
        font: FontId,
        size_px: f32,
        text: &str,
        rtl: bool,
        features: &[FontFeatureSetting],
        emoji: EmojiVariant,
    ) -> ShapedRun {
        let flat: Vec<([u8; 4], u32)> = features.iter().map(|f| (f.tag, f.value)).collect();
        self.shape_features_emoji(font, size_px, text, rtl, &flat, emoji)
    }
    fn break_opportunities(&self, text: &str) -> Vec<BreakOpportunity>;
    /// Opportunities under `word-break: break-all` (letters and digits break like ideographs).
    fn break_opportunities_break_all(&self, text: &str) -> Vec<BreakOpportunity> {
        lode_text::break_opportunities_break_all(text)
    }
    /// Grapheme cluster boundaries inside `text` (`line-break: anywhere`).
    fn grapheme_boundaries(&self, text: &str) -> Vec<usize> {
        lode_text::grapheme_boundaries(text)
    }
}

impl TextSystem for FontContext {
    fn has_substitution(&self, font: FontId, tag: [u8; 4]) -> bool {
        FontContext::has_substitution(self, font, tag)
    }
    fn has_spacing_halves(&self, font: FontId, vertical: bool) -> bool {
        let tags = if vertical {
            [*b"vhal", *b"vchw"]
        } else {
            [*b"halt", *b"chws"]
        };
        tags.into_iter().any(|t| self.has_positioning(font, t))
    }

    fn select(&self, query: &FontQuery) -> FontId {
        FontContext::select(self, query)
    }
    fn select_with(&self, query: &FontQuery, synthesize_bold: bool) -> FontId {
        FontContext::select_with(self, query, synthesize_bold)
    }
    fn select_named_with(
        &self,
        query: &FontQuery,
        names: &[String],
        synthesize_bold: bool,
    ) -> FontId {
        FontContext::select_named_with(self, query, names, synthesize_bold)
    }
    fn select_named_width(
        &self,
        query: &FontQuery,
        names: &[String],
        synthesize_bold: bool,
        width: f32,
    ) -> FontId {
        FontContext::select_named_width(self, query, names, synthesize_bold, width)
    }
    fn select_styled(
        &self,
        query: &FontQuery,
        names: &[String],
        style: &lode_text::FaceStyle,
    ) -> FontId {
        FontContext::select_styled(self, query, names, style)
    }
    fn vary_font(&self, font: FontId, settings: &[([u8; 4], f32)]) -> FontId {
        FontContext::vary_font(self, font, settings)
    }
    /// The ascent, descent and line gap of the font rounded to whole px, as browsers do: boxes
    /// whose height comes from `line-height: normal` (and the lines under them) then sit on
    /// whole pixels, so their edges do not paint as anti-aliased fringes.
    fn whole_pixels(&self) -> bool {
        true
    }

    fn metrics(&self, font: FontId, size_px: f32) -> FontMetrics {
        let m = FontContext::metrics(self, font, size_px);
        FontMetrics {
            ascent: m.ascent.round(),
            descent: m.descent.round(),
            line_gap: m.line_gap.round(),
        }
    }
    fn field_chars(&self, font: FontId, size_px: f32) -> (f32, f32) {
        FontContext::field_chars(self, font, size_px)
    }
    fn x_height(&self, font: FontId, size_px: f32) -> Option<f32> {
        Some(FontContext::x_height(self, font, size_px))
    }
    fn cap_height(&self, font: FontId, size_px: f32) -> Option<f32> {
        Some(FontContext::cap_height(self, font, size_px))
    }
    fn ideographic_metrics(&self, font: FontId, size_px: f32) -> Option<IdeographicMetrics> {
        Some(FontContext::ideographic_metrics(self, font, size_px))
    }
    fn ideographic_advance(&self, font: FontId, size: f32, vertical: bool) -> f32 {
        FontContext::ideographic_advance(self, font, size, vertical)
    }
    fn decoration_metrics(&self, font: FontId, size_px: f32) -> DecorationMetrics {
        FontContext::decoration_metrics(self, font, size_px)
    }
    fn glyph_ink(
        &self,
        font: FontId,
        glyph_id: u16,
        size_px: f32,
        band: (f32, f32),
    ) -> Option<(f32, f32)> {
        FontContext::glyph_outline(self, font, glyph_id, size_px)?.crossing(band)
    }
    fn glyph_bounds(
        &self,
        font: FontId,
        glyph_id: u16,
        size_px: f32,
    ) -> Option<(f32, f32, f32, f32)> {
        FontContext::glyph_outline(self, font, glyph_id, size_px)?.bounds()
    }
    fn shape(&self, font: FontId, size_px: f32, text: &str) -> ShapedRun {
        FontContext::shape(self, font, size_px, text)
    }
    fn shape_dir(&self, font: FontId, size_px: f32, text: &str, rtl: bool) -> ShapedRun {
        FontContext::shape_dir(self, font, size_px, text, rtl)
    }
    fn shape_features(
        &self,
        font: FontId,
        size_px: f32,
        text: &str,
        rtl: bool,
        features: &[([u8; 4], u32)],
    ) -> ShapedRun {
        FontContext::shape_features(self, font, size_px, text, rtl, features)
    }
    fn shape_features_emoji(
        &self,
        font: FontId,
        size_px: f32,
        text: &str,
        rtl: bool,
        features: &[([u8; 4], u32)],
        emoji: EmojiVariant,
    ) -> ShapedRun {
        FontContext::shape_features_emoji(self, font, size_px, text, rtl, features, emoji)
    }
    fn shape_features_ranged(
        &self,
        font: FontId,
        size_px: f32,
        text: &str,
        rtl: bool,
        features: &[FontFeatureSetting],
        emoji: EmojiVariant,
    ) -> ShapedRun {
        let ranged: Vec<lode_text::ShapingFeature> = features
            .iter()
            .map(|f| lode_text::ShapingFeature {
                tag: f.tag,
                value: f.value,
                range: f.range,
            })
            .collect();
        FontContext::shape_features_ranged(self, font, size_px, text, rtl, &ranged, emoji)
    }
    fn break_opportunities(&self, text: &str) -> Vec<BreakOpportunity> {
        lode_text::break_opportunities(text)
    }
}

/// The `font-variant-emoji` variant of `style` for the text system.
pub(crate) fn emoji_variant(style: &ComputedStyle) -> EmojiVariant {
    match style.font_variant_emoji {
        FontVariantEmoji::Normal => EmojiVariant::Normal,
        FontVariantEmoji::Text => EmojiVariant::Text,
        FontVariantEmoji::Emoji => EmojiVariant::Emoji,
        FontVariantEmoji::Unicode => EmojiVariant::Unicode,
    }
}

/// A byte that tells the `font-variant-emoji` variants apart in the shaping cache key.
pub(crate) fn emoji_code(emoji: EmojiVariant) -> u8 {
    match emoji {
        EmojiVariant::Normal => 0,
        EmojiVariant::Text => 1,
        EmojiVariant::Emoji => 2,
        EmojiVariant::Unicode => 3,
    }
}

/// The face for a computed style: its named families first (system fonts), then `font_query`,
/// with a synthetic bold unless `font-synthesis-weight` is `none`, and the variation axes from
/// `font-variation-settings` plus, for `font-optical-sizing: auto` without an explicit `opsz`,
/// the used font size in CSS px.
pub(crate) fn select_font<T: TextSystem + ?Sized>(text: &T, style: &ComputedStyle) -> FontId {
    let base = text.select_styled(
        &font_query(style),
        &style.font_family_names,
        &lode_text::FaceStyle {
            weight: style.font_weight,
            width: style.font_stretch,
            slant: style.font_style.slant(),
            synthesize_bold: style.font_synthesis_weight,
        },
    );
    let mut variations: Vec<([u8; 4], f32)> = style
        .font_variation_settings
        .iter()
        .map(|v| (v.tag, v.value))
        .collect();
    if base.is_system_face() {
        for (tag, value) in [
            (*b"wdth", style.font_stretch),
            (*b"wght", f32::from(font_query(style).weight)),
        ] {
            if !variations.iter().any(|(t, _)| *t == tag) {
                variations.push((tag, value));
            }
        }
    }
    if style.font_optical_sizing == lode_css::FontOpticalSizing::Auto
        && !variations.iter().any(|(tag, _)| tag == b"opsz")
    {
        let used = used_font_size(text, base, style);
        variations.push((*b"opsz", used));
    }
    if variations.is_empty() {
        base
    } else {
        text.vary_font(base, &variations)
    }
}

/// The font query for a computed style.
pub(crate) fn font_query(style: &ComputedStyle) -> FontQuery {
    FontQuery {
        family: match style.font_family {
            GenericFamily::SansSerif => Family::SansSerif,
            GenericFamily::Serif => Family::Serif,
            GenericFamily::Monospace => Family::Monospace,
        },
        weight: style.font_weight.clamp(100, 900),
        italic: style.font_style != FontStyle::Normal,
    }
}

/// A font size safe to hand to the text system (finite, non-negative).
pub(crate) fn font_size(style: &ComputedStyle) -> f32 {
    non_negative(style.font_size)
}

/// A font with a native position feature keeps its original size. The last explicit
/// setting wins, including an explicit request to disable the variant.
pub(crate) fn position_shift<T: TextSystem + ?Sized>(
    text: &T,
    font: FontId,
    style: &ComputedStyle,
) -> Option<f32> {
    if !style.font_synthesis_position {
        return None;
    }
    use lode_css::FontVariantPosition::*;
    let (tag, shift) = match style.font_variant_position {
        Normal => return None,
        Super => (*b"sups", -0.35),
        Sub => (*b"subs", 0.2),
    };
    if style
        .font_feature_settings
        .iter()
        .rev()
        .find(|f| f.tag == tag && f.range.is_none())
        .is_some_and(|f| f.value == 0)
        || text.has_substitution(font, tag)
    {
        return None;
    }
    Some(finite(shift * style.font_size))
}

/// The used `font-size` of `style` for `font`, i.e. its specified size scaled by
/// `font-size-adjust` (CSS Fonts 5 §7): the size whose x-height is `ratio` times it, so a
/// face with a small x-height is enlarged. The specified size when `font-size-adjust` is `none`,
/// when the size or the face's x-height is zero, or when the text system cannot measure the
/// x-height; capped at [`MAX_FONT_SIZE`] like any computed font size.
pub(crate) fn used_font_size<T: TextSystem + ?Sized>(
    text: &T,
    font: FontId,
    style: &ComputedStyle,
) -> f32 {
    let size = font_size(style)
        * if position_shift(text, font, style).is_some() {
            0.7
        } else {
            1.0
        };
    use lode_css::FontAspect::*;
    if size <= 0. {
        return size;
    }
    let (metric, ratio) = match style.font_size_adjust {
        FontSizeAdjust::None | FontSizeAdjust::FromFont(_) => return size,
        FontSizeAdjust::ExHeight(ratio) => (ExHeight, ratio),
        FontSizeAdjust::Metric(metric, ratio) => (metric, ratio),
    };
    let measured = match metric {
        ExHeight => text.x_height(font, size),
        CapHeight => text.cap_height(font, size),
        ChWidth => Some(text.shape(font, size, "0").width),
        IcWidth | IcHeight => Some(text.ideographic_advance(font, size, metric == IcHeight)),
    };
    let Some(value) = measured.filter(|v| v.is_finite() && *v > 0.) else {
        return size;
    };
    let used = size * ratio / (value / size);
    if used.is_finite() {
        used.clamp(0.0, MAX_FONT_SIZE)
    } else {
        size
    }
}

/// Largest magnitude any layout coordinate or length may take (px). Keeps sums
/// of many such values far from `f32::MAX`, so they never overflow to infinity.
pub(crate) const MAX_COORD: f32 = 1e9;

/// `v` if it is finite and positive, clamped to `MAX_COORD`, else 0.
pub(crate) fn non_negative(v: f32) -> f32 {
    if v.is_finite() && v > 0.0 {
        v.min(MAX_COORD)
    } else {
        0.0
    }
}

/// `v` clamped to ±`MAX_COORD`, or 0 if not finite (negative values allowed, e.g. margins).
pub(crate) fn finite(v: f32) -> f32 {
    if v.is_finite() {
        v.clamp(-MAX_COORD, MAX_COORD)
    } else {
        0.0
    }
}

/// Whether `c` is a word-separator character for `word-spacing` (CSS Text 3 §8.1): U+0020, U+00A0,
/// Ethiopic word space U+1361, Aegean word separators U+10100 and U+10101, Ugaritic word divider
/// U+1039F and Phoenician word separator U+1091F.
pub(crate) fn is_spacing_separator(c: char) -> bool {
    matches!(
        c,
        ' ' | '\u{a0}' | '\u{1361}' | '\u{10100}' | '\u{10101}' | '\u{1039f}' | '\u{1091f}'
    )
}

/// Whether `c` can kern with a neighbour in another element: a letter, digit or mark of
/// punctuation of a script that is written left to right and whose letters do not join.
fn kerns(c: char) -> bool {
    match c {
        '\u{300}'..='\u{36f}' | '\u{483}'..='\u{489}' => false,
        '!'..='~' | '\u{a1}'..='\u{58f}' => c != '\u{ad}',
        '\u{2010}'..='\u{2027}' | '\u{2030}'..='\u{205e}' => true,
        '\u{1e00}'..='\u{1fff}' | '\u{20a0}'..='\u{20bf}' => true,
        _ => false,
    }
}

/// What kerning adds between the last character of `before` and the first of `after`, which are
/// shaped apart because they are in different elements with the same font (CSS Text 3 §7.3: such
/// a boundary does not break shaping).
pub(crate) fn seam_kern<T: TextSystem>(
    text: &T,
    (font, size): (FontId, f32),
    features: &[FontFeatureSetting],
    emoji: EmojiVariant,
    (before, after): (&str, &str),
) -> f32 {
    let (Some(a), Some(b)) = (before.chars().next_back(), after.chars().next()) else {
        return 0.0;
    };
    if !kerns(a) || !kerns(b) {
        return 0.0;
    }
    let mut buf = [0u8; 8];
    let first = a.encode_utf8(&mut buf).len();
    let len = first + b.encode_utf8(&mut buf[first..]).len();
    let Ok(pair) = std::str::from_utf8(&buf[..len]) else {
        return 0.0;
    };
    let shape = |s| shape_spaced(text, font, size, s, (0.0, 0.0), false, features, emoji);
    let both = shape(pair);
    // Two glyphs of one face: neither a ligature nor another face for one of them.
    if both.glyphs.len() != 2 || both.glyphs[0].font != both.glyphs[1].font {
        return 0.0;
    }
    finite(both.width - shape(&pair[..first]).width - shape(&pair[first..]).width)
}

/// Shapes `s` and adds `spacing` px (`letter-spacing`) after every cluster, i.e. to the advance of
/// the last glyph of each run of glyphs sharing a cluster, and to the run's width. Painted glyph
/// positions accumulate those advances, so measured and painted text agree. Spacing is added
/// after the last character of a run too, as browsers do. `spacing` is `(letter, word)`: the
/// `word-spacing` px are added on top to the cluster of every word separator. `features` are
/// the OpenType features of the style (`ComputedStyle::font_features`).
#[allow(clippy::too_many_arguments)]
pub(crate) fn shape_spaced<T: TextSystem>(
    text: &T,
    font: FontId,
    size_px: f32,
    s: &str,
    spacing: (f32, f32),
    rtl: bool,
    features: &[FontFeatureSetting],
    emoji: EmojiVariant,
) -> ShapedRun {
    let mut run = {
        let _t = crate::timing::scope(crate::timing::Stage::Shaping);
        if features.is_empty() && !matches!(emoji, EmojiVariant::Text | EmojiVariant::Emoji) {
            text.shape_dir(font, size_px, s, rtl)
        } else {
            text.shape_features_ranged(font, size_px, s, rtl, features, emoji)
        }
    };
    let (spacing, word) = (finite(spacing.0), finite(spacing.1));
    if spacing == 0.0 && word == 0.0 {
        return run;
    }
    let mut total = 0.0f32;
    for i in 0..run.glyphs.len() {
        let ends_cluster = run
            .glyphs
            .get(i + 1)
            .is_none_or(|next| next.cluster != run.glyphs[i].cluster);
        if ends_cluster {
            let start = usize::try_from(run.glyphs[i].cluster).unwrap_or(usize::MAX);
            let separator = s
                .get(start..)
                .and_then(|r| r.chars().next())
                .is_some_and(is_spacing_separator);
            let extra = if separator { spacing + word } else { spacing };
            run.glyphs[i].x_advance = finite(run.glyphs[i].x_advance + extra);
            total += extra;
        }
    }
    run.width = finite(run.width + total);
    run
}
