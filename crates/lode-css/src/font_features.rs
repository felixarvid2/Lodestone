//! `font-feature-settings`, `font-variant-ligatures`, `font-variant-numeric`,
//! `font-variant-east-asian`, `font-variant-position`, `font-kerning` (CSS Fonts 4 §6.3, §6.4,
//! §6.6, §6.7, §6.8 and §7.1), `font-variant-emoji` (CSS Fonts 4 §9.3) and `font-size-adjust`
//! (CSS Fonts 5 §7): parsing, the OpenType feature list they make together and, for emoji, the
//! variation selector shaping adds (in `lode-text`). `font-variant-alternates` and
//! `@font-feature-values` (CSS Fonts 4 §6.8–6.9) are in `font_feature_values.rs`; their
//! resolved features join the list too.
//!
//! They are inherited. Layout hands [`ComputedStyle::font_features`] to the shaper, which
//! applies the features to the whole text of a run, or to an inclusive Unicode code point range
//! when a `font-feature-settings` entry gives one (`"tag" [<value>] <start> <end>`). Missing
//! position features fall back to synthesizing a shifted run when the corresponding synthesis
//! longhand allows it.
//! `font-size-adjust` scales the used `font-size` (in layout, not here).
//! `font-variant-emoji: text | emoji` makes layout append VS15 / VS16 to emoji presentation
//! participating code points before font fallback. The cascade resolves `from-font` before
//! inheritance so a fallback family preserves the ratio of the first face.

use crate::tokenizer::Token;

/// Most a `font-size-adjust` value may be; a larger number is clamped (so the used size stays
/// finite). Documented in `docs/SECURITY_MODEL.md`.
pub const MAX_SIZE_ADJUST: f32 = 1000.0;

/// `font-kerning` (CSS Fonts 4 §6.3): whether the shaper applies the `kern` OpenType feature.
#[derive(Copy, Clone, Debug, PartialEq, Eq, Default)]
pub enum FontKerning {
    /// The initial value: the font's own default, which is normally kerning on.
    #[default]
    Auto,
    /// Turn `kern` on.
    Normal,
    /// Turn `kern` off.
    None,
}

/// The reference metric in CSS Fonts 5 §7.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum FontAspect {
    ExHeight,
    CapHeight,
    ChWidth,
    IcWidth,
    IcHeight,
}
impl FontAspect {
    pub(crate) fn prefix(self) -> &'static str {
        match self {
            Self::ExHeight => "",
            Self::CapHeight => "cap-height ",
            Self::ChWidth => "ch-width ",
            Self::IcWidth => "ic-width ",
            Self::IcHeight => "ic-height ",
        }
    }
    pub(crate) fn with_ratio(self, r: f32) -> FontSizeAdjust {
        if self == Self::ExHeight {
            FontSizeAdjust::ExHeight(r)
        } else {
            FontSizeAdjust::Metric(self, r)
        }
    }
}

/// `font-size-adjust` scales the used size to preserve a chosen aspect ratio.
#[derive(Copy, Clone, Debug, PartialEq, Default)]
pub enum FontSizeAdjust {
    /// The initial value: use the specified `font-size` as is.
    #[default]
    None,
    /// The x-height as a fraction of the used size (`<number>` and `ex-height <number>`):
    /// layout scales the specified size so that the face's x-height is this fraction of it.
    ExHeight(f32),
    Metric(FontAspect, f32),
    /// Specified only. The computed value contains the ratio.
    FromFont(FontAspect),
}

/// `font-variant-emoji` (CSS Fonts 4 §9.3): the default presentation of Emoji Presentation
/// Participating Code Points (Unicode `emoji-variation-sequences.txt`). Inherited.
///
/// `Text` and `Emoji` make layout append U+FE0E (VS15) or U+FE0F (VS16) after every such code
/// point that no variation selector already follows, before font fallback, so a face with one
/// presentation is chosen over a face with the other. `Normal` (the initial value, the engine's
/// choice) and `Unicode` add no selector: the text is rendered in the font's default
/// presentation, and a variation selector in the text always wins. The value is not an
/// OpenType feature; see [`ComputedStyle::font_features`].
#[derive(Copy, Clone, Debug, PartialEq, Eq, Default)]
pub enum FontVariantEmoji {
    #[default]
    Normal,
    Text,
    Emoji,
    Unicode,
}

/// `font-optical-sizing` (CSS Fonts 4 §5.3): whether an `opsz` axis follows the used font size.
#[derive(Copy, Clone, Debug, PartialEq, Eq, Default)]
pub enum FontOpticalSizing {
    #[default]
    Auto,
    None,
}

/// One `"tag" <number>` entry of `font-variation-settings` (CSS Fonts 4 §5.4).
#[derive(Copy, Clone, Debug, PartialEq)]
pub struct FontVariationSetting {
    /// The four printable ASCII characters of the OpenType variation axis tag.
    pub tag: [u8; 4],
    /// The axis value in user coordinates (finite, clamped to `±MAX_FONT_VARIATION_VALUE`).
    pub value: f32,
}

/// Largest magnitude a `font-variation-settings` value may take; larger numbers are clamped so
/// the value stays finite (documented in `docs/SECURITY_MODEL.md`).
pub const MAX_FONT_VARIATION_VALUE: f32 = 1_000_000.0;

/// Most settings one `font-variation-settings` value may list; more makes the declaration invalid.
pub const MAX_FONT_VARIATIONS: usize = 32;

/// Most settings one `font-feature-settings` value may list; more makes the declaration invalid
/// (documented in `docs/SECURITY_MODEL.md`).
pub const MAX_FONT_FEATURES: usize = 32;

/// One `<string> [<integer> | on | off]? [<start> <end>]?` entry of `font-feature-settings`.
#[derive(Copy, Clone, Debug, PartialEq, Eq, Hash)]
pub struct FontFeatureSetting {
    /// The four printable ASCII characters of the OpenType feature tag.
    pub tag: [u8; 4],
    /// 0 turns the feature off, 1 (the default, also `on`) on; larger values pick an alternate
    /// where the feature has several.
    pub value: u32,
    /// Inclusive Unicode code point range the feature applies to (`None`: all text). Both
    /// endpoints are Unicode scalar values (`0..=0x10FFFF`) with `start <= end`.
    pub range: Option<(u32, u32)>,
}

/// The largest Unicode code point a `font-feature-settings` range endpoint may name.
pub const MAX_UNICODE_CODE_POINT: u32 = 0x10FFFF;

/// `font-variant-ligatures`: `None` means the group is not set (`normal`: the font's default).
/// The keyword `none` sets every group to `Some(false)`.
#[derive(Copy, Clone, Debug, PartialEq, Eq, Default)]
pub struct FontVariantLigatures {
    /// `common-ligatures` / `no-common-ligatures`: `liga` and `clig`.
    pub common: Option<bool>,
    /// `discretionary-ligatures` / `no-discretionary-ligatures`: `dlig`.
    pub discretionary: Option<bool>,
    /// `historical-ligatures` / `no-historical-ligatures`: `hlig`.
    pub historical: Option<bool>,
    /// `contextual` / `no-contextual`: `calt`.
    pub contextual: Option<bool>,
}

/// `lining-nums | oldstyle-nums`.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum NumericFigure {
    Lining,
    Oldstyle,
}

/// `proportional-nums | tabular-nums`.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum NumericSpacing {
    Proportional,
    Tabular,
}

/// `diagonal-fractions | stacked-fractions`.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum NumericFraction {
    Diagonal,
    Stacked,
}

/// `font-variant-numeric`; the all-`None`/`false` default is `normal`.
#[derive(Copy, Clone, Debug, PartialEq, Eq, Default)]
pub struct FontVariantNumeric {
    pub figure: Option<NumericFigure>,
    pub spacing: Option<NumericSpacing>,
    pub fraction: Option<NumericFraction>,
    pub ordinal: bool,
    pub slashed_zero: bool,
}

/// `<east-asian-variant-values>` of `font-variant-east-asian`: at most one.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum EastAsianVariant {
    Jis78,
    Jis83,
    Jis90,
    Jis04,
    Simplified,
    Traditional,
}

/// `<east-asian-width-values>` of `font-variant-east-asian`: at most one.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum EastAsianWidth {
    FullWidth,
    ProportionalWidth,
}

/// `font-variant-east-asian` (CSS Fonts 4 §6.6); the all-`None`/`false` default is `normal`.
#[derive(Copy, Clone, Debug, PartialEq, Eq, Default)]
pub struct FontVariantEastAsian {
    pub variant: Option<EastAsianVariant>,
    pub width: Option<EastAsianWidth>,
    pub ruby: bool,
}

/// `font-variant-position` (CSS Fonts 4 §6.7): `normal | sub | super`.
#[derive(Copy, Clone, Debug, PartialEq, Eq, Default)]
pub enum FontVariantPosition {
    #[default]
    Normal,
    Sub,
    Super,
}

/// Sets `slot` to `v` once; a second keyword of the same group makes the value invalid.
fn set_once<T>(slot: &mut Option<T>, v: T) -> Option<()> {
    if slot.is_some() {
        return None;
    }
    *slot = Some(v);
    Some(())
}

/// One feature value token: an integer in `0..=u32::MAX` (saturating) or `on` / `off`.
fn feature_value(tok: &Token) -> Option<u32> {
    match tok {
        Token::Number { value, is_int } if *is_int && *value >= 0.0 => {
            if *value >= f64::from(u32::MAX) {
                Some(u32::MAX)
            } else {
                Some(*value as u32)
            }
        }
        Token::Ident(k) if k.eq_ignore_ascii_case("on") => Some(1),
        Token::Ident(k) if k.eq_ignore_ascii_case("off") => Some(0),
        _ => None,
    }
}

/// One Unicode code point endpoint: a non-negative integer no larger than U+10FFFF.
fn feature_range_endpoint(tok: &Token) -> Option<u32> {
    let Token::Number { value, is_int } = tok else {
        return None;
    };
    if !*is_int || *value < 0.0 || *value > f64::from(MAX_UNICODE_CODE_POINT) {
        return None;
    }
    Some(*value as u32)
}

/// `normal | <feature-tag-value>#` (at most [`MAX_FONT_FEATURES`]).
/// `<feature-tag-value> = <string> [<integer [0,∞]> | on | off]? [<start> <end>]?`, where
/// `<start>` and `<end>` are inclusive Unicode code point endpoints (`start <= end`).
pub(crate) fn parse_feature_settings(toks: &[Token]) -> Option<Vec<FontFeatureSetting>> {
    parse_feature_settings_allowing_ranges(toks, true)
}

/// As [`parse_feature_settings`], but when `ranges` is false an entry with a range makes the
/// value invalid (the `@font-face` descriptor does not apply ranges yet).
pub(crate) fn parse_feature_settings_allowing_ranges(
    toks: &[Token],
    ranges: bool,
) -> Option<Vec<FontFeatureSetting>> {
    if let [Token::Ident(k)] = toks
        && k.eq_ignore_ascii_case("normal")
    {
        return Some(Vec::new());
    }
    let mut out = Vec::new();
    for part in toks.split(|t| matches!(t, Token::Comma)) {
        let (Token::String(tag), rest) = part.split_first()? else {
            return None;
        };
        let tag: [u8; 4] = tag
            .as_bytes()
            .try_into()
            .ok()
            .filter(|t: &[u8; 4]| t.iter().all(|b| (0x20..=0x7e).contains(b)))?;
        let (value, range) = match rest {
            [] => (1, None),
            [one] => (feature_value(one)?, None),
            [a, b] => (
                1,
                Some((feature_range_endpoint(a)?, feature_range_endpoint(b)?)),
            ),
            [v, a, b] => (
                feature_value(v)?,
                Some((feature_range_endpoint(a)?, feature_range_endpoint(b)?)),
            ),
            _ => return None,
        };
        if let Some((start, end)) = range
            && (!ranges || start > end)
        {
            return None;
        }
        if out.len() >= MAX_FONT_FEATURES {
            return None;
        }
        out.push(FontFeatureSetting { tag, value, range });
    }
    Some(out)
}

/// `auto | normal | none`.
pub(crate) fn parse_kerning(toks: &[Token]) -> Option<FontKerning> {
    let [Token::Ident(k)] = toks else {
        return None;
    };
    match k.to_ascii_lowercase().as_str() {
        "auto" => Some(FontKerning::Auto),
        "normal" => Some(FontKerning::Normal),
        "none" => Some(FontKerning::None),
        _ => None,
    }
}

/// `normal | text | emoji | unicode`.
pub(crate) fn parse_variant_emoji(toks: &[Token]) -> Option<FontVariantEmoji> {
    let [Token::Ident(k)] = toks else {
        return None;
    };
    match k.to_ascii_lowercase().as_str() {
        "normal" => Some(FontVariantEmoji::Normal),
        "text" => Some(FontVariantEmoji::Text),
        "emoji" => Some(FontVariantEmoji::Emoji),
        "unicode" => Some(FontVariantEmoji::Unicode),
        _ => None,
    }
}

/// `auto | none`.
pub(crate) fn parse_optical_sizing(toks: &[Token]) -> Option<FontOpticalSizing> {
    let [Token::Ident(k)] = toks else {
        return None;
    };
    match k.to_ascii_lowercase().as_str() {
        "auto" => Some(FontOpticalSizing::Auto),
        "none" => Some(FontOpticalSizing::None),
        _ => None,
    }
}

/// `normal | [ <string> <number> ]#` (at most [`MAX_FONT_VARIATIONS`]). The string is exactly four
/// printable ASCII characters; values are finite and clamped to `±MAX_FONT_VARIATION_VALUE`.
pub(crate) fn parse_variation_settings(toks: &[Token]) -> Option<Vec<FontVariationSetting>> {
    if let [Token::Ident(k)] = toks
        && k.eq_ignore_ascii_case("normal")
    {
        return Some(Vec::new());
    }
    let mut out = Vec::new();
    for part in toks.split(|t| matches!(t, Token::Comma)) {
        let [Token::String(tag), Token::Number { value, .. }] = part else {
            return None;
        };
        let tag: [u8; 4] = tag
            .as_bytes()
            .try_into()
            .ok()
            .filter(|t: &[u8; 4]| t.iter().all(|b| (0x20..=0x7e).contains(b)))?;
        if !value.is_finite() || out.len() >= MAX_FONT_VARIATIONS {
            return None;
        }
        out.push(FontVariationSetting {
            tag,
            value: (*value as f32).clamp(-MAX_FONT_VARIATION_VALUE, MAX_FONT_VARIATION_VALUE),
        });
    }
    Some(out)
}

/// Parse an optional metric followed by a nonnegative number or `from-font`.
pub(crate) fn parse_size_adjust(toks: &[Token]) -> Option<FontSizeAdjust> {
    use FontAspect::*;
    let (metric, parts) = match toks {
        [Token::Ident(k)] if k.eq_ignore_ascii_case("none") => return Some(FontSizeAdjust::None),
        [Token::Ident(k), rest @ ..] if !rest.is_empty() => (
            match k.to_ascii_lowercase().as_str() {
                "ex-height" => ExHeight,
                "cap-height" => CapHeight,
                "ch-width" => ChWidth,
                "ic-width" => IcWidth,
                "ic-height" => IcHeight,
                _ => return None,
            },
            rest,
        ),
        _ => (ExHeight, toks),
    };
    if matches!(parts,[Token::Ident(v)] if v.eq_ignore_ascii_case("from-font")) {
        return Some(FontSizeAdjust::FromFont(metric));
    }
    let ratio = match parts {
        [Token::Number { value, .. }] if value.is_finite() && *value >= 0.0 => *value as f32,
        [Token::Function(_), ..] => crate::values::parse_calc_number(parts)?.max(0.0),
        _ => return None,
    };
    Some(metric.with_ratio(ratio.min(MAX_SIZE_ADJUST)))
}

/// Adds one `font-variant-ligatures` keyword `k` (lower-case) to `v`: `none` (turning all
/// four off; it is only valid alone, so it fails if any group is already set or set
/// later) or one of the eight longhand keywords. `None` for an unknown keyword or a group
/// that is already set. The `font-variant` shorthand handles `none` separately, since it
/// must be the only token there.
pub(crate) fn push_ligature(v: &mut FontVariantLigatures, k: &str) -> Option<()> {
    match k {
        "none" => {
            if v.common.is_some()
                || v.discretionary.is_some()
                || v.historical.is_some()
                || v.contextual.is_some()
            {
                return None;
            }
            *v = FontVariantLigatures {
                common: Some(false),
                discretionary: Some(false),
                historical: Some(false),
                contextual: Some(false),
            };
        }
        "common-ligatures" => set_once(&mut v.common, true)?,
        "no-common-ligatures" => set_once(&mut v.common, false)?,
        "discretionary-ligatures" => set_once(&mut v.discretionary, true)?,
        "no-discretionary-ligatures" => set_once(&mut v.discretionary, false)?,
        "historical-ligatures" => set_once(&mut v.historical, true)?,
        "no-historical-ligatures" => set_once(&mut v.historical, false)?,
        "contextual" => set_once(&mut v.contextual, true)?,
        "no-contextual" => set_once(&mut v.contextual, false)?,
        _ => return None,
    }
    Some(())
}

/// `normal | none | [ <common-lig-values> || <discretionary-lig-values> || <historical-lig-values>
/// || <contextual-alt-values> ]`.
pub(crate) fn parse_variant_ligatures(toks: &[Token]) -> Option<FontVariantLigatures> {
    let mut v = FontVariantLigatures::default();
    if let [Token::Ident(k)] = toks
        && k.eq_ignore_ascii_case("normal")
    {
        return Some(v);
    }
    if toks.is_empty() {
        return None;
    }
    for t in toks {
        let Token::Ident(k) = t else { return None };
        push_ligature(&mut v, &k.to_ascii_lowercase())?;
    }
    Some(v)
}

/// Adds one `font-variant-numeric` keyword `k` (lower-case) to `v`. `None` for an unknown
/// keyword or a group that is already set.
pub(crate) fn push_numeric(v: &mut FontVariantNumeric, k: &str) -> Option<()> {
    match k {
        "lining-nums" => set_once(&mut v.figure, NumericFigure::Lining)?,
        "oldstyle-nums" => set_once(&mut v.figure, NumericFigure::Oldstyle)?,
        "proportional-nums" => set_once(&mut v.spacing, NumericSpacing::Proportional)?,
        "tabular-nums" => set_once(&mut v.spacing, NumericSpacing::Tabular)?,
        "diagonal-fractions" => set_once(&mut v.fraction, NumericFraction::Diagonal)?,
        "stacked-fractions" => set_once(&mut v.fraction, NumericFraction::Stacked)?,
        "ordinal" => {
            if std::mem::replace(&mut v.ordinal, true) {
                return None;
            }
        }
        "slashed-zero" => {
            if std::mem::replace(&mut v.slashed_zero, true) {
                return None;
            }
        }
        _ => return None,
    }
    Some(())
}

/// `normal | [ <numeric-figure-values> || <numeric-spacing-values> || <numeric-fraction-values>
/// || ordinal || slashed-zero ]`.
pub(crate) fn parse_variant_numeric(toks: &[Token]) -> Option<FontVariantNumeric> {
    let mut v = FontVariantNumeric::default();
    if let [Token::Ident(k)] = toks
        && k.eq_ignore_ascii_case("normal")
    {
        return Some(v);
    }
    if toks.is_empty() {
        return None;
    }
    for t in toks {
        let Token::Ident(k) = t else { return None };
        push_numeric(&mut v, &k.to_ascii_lowercase())?;
    }
    Some(v)
}

/// Adds the east-asian keyword `k` to `v`; `None` if `k` is not one of its keywords or repeats
/// a group.
pub(crate) fn push_east_asian(v: &mut FontVariantEastAsian, k: &str) -> Option<()> {
    match k {
        "jis78" => set_once(&mut v.variant, EastAsianVariant::Jis78)?,
        "jis83" => set_once(&mut v.variant, EastAsianVariant::Jis83)?,
        "jis90" => set_once(&mut v.variant, EastAsianVariant::Jis90)?,
        "jis04" => set_once(&mut v.variant, EastAsianVariant::Jis04)?,
        "simplified" => set_once(&mut v.variant, EastAsianVariant::Simplified)?,
        "traditional" => set_once(&mut v.variant, EastAsianVariant::Traditional)?,
        "full-width" => set_once(&mut v.width, EastAsianWidth::FullWidth)?,
        "proportional-width" => set_once(&mut v.width, EastAsianWidth::ProportionalWidth)?,
        "ruby" => {
            if std::mem::replace(&mut v.ruby, true) {
                return None;
            }
        }
        _ => return None,
    }
    Some(())
}

/// `normal | [ <east-asian-variant-values> || <east-asian-width-values> || ruby ]`.
pub(crate) fn parse_variant_east_asian(toks: &[Token]) -> Option<FontVariantEastAsian> {
    let mut v = FontVariantEastAsian::default();
    if let [Token::Ident(k)] = toks
        && k.eq_ignore_ascii_case("normal")
    {
        return Some(v);
    }
    if toks.is_empty() {
        return None;
    }
    for t in toks {
        let Token::Ident(k) = t else { return None };
        push_east_asian(&mut v, &k.to_ascii_lowercase())?;
    }
    Some(v)
}

/// `normal | sub | super`.
pub(crate) fn parse_variant_position(toks: &[Token]) -> Option<FontVariantPosition> {
    let [Token::Ident(k)] = toks else {
        return None;
    };
    match k.to_ascii_lowercase().as_str() {
        "normal" => Some(FontVariantPosition::Normal),
        "sub" => Some(FontVariantPosition::Sub),
        "super" => Some(FontVariantPosition::Super),
        _ => None,
    }
}

impl crate::ComputedStyle {
    /// The OpenType features this style asks the shaper for, in the order they apply: `kern`
    /// from `font-kerning`, the `font-variant-ligatures` ones, the `font-variant-numeric`
    /// ones, the `font-variant-east-asian` ones, the `font-variant-position` one, the ones
    /// `font-variant-alternates` resolves to through `@font-feature-values`, then
    /// `font-feature-settings` (so it wins over the others for the same tag). Empty for the
    /// initial values.
    pub fn font_features(&self) -> Vec<FontFeatureSetting> {
        let mut out: Vec<FontFeatureSetting> = Vec::new();
        let mut push = |tag: &[u8; 4], on: bool| {
            out.push(FontFeatureSetting {
                tag: *tag,
                value: u32::from(on),
                range: None,
            })
        };
        match self.font_kerning {
            FontKerning::Auto => {}
            FontKerning::Normal => push(b"kern", true),
            FontKerning::None => push(b"kern", false),
        }
        use crate::FontVariantCaps as Caps;
        match self.native_caps.unwrap_or(self.font_variant_caps) {
            Caps::PetiteCaps => push(b"pcap", true),
            Caps::AllPetiteCaps => {
                push(b"pcap", true);
                push(b"c2pc", true);
            }
            Caps::Unicase => push(b"unic", true),
            Caps::TitlingCaps => push(b"titl", true),
            Caps::SmallCaps | Caps::AllSmallCaps if self.native_caps.is_some() => {
                push(b"smcp", true);
                if self.native_caps == Some(Caps::AllSmallCaps) {
                    push(b"c2sc", true);
                }
            }
            Caps::Normal | Caps::SmallCaps | Caps::AllSmallCaps => {}
        }
        let l = self.font_variant_ligatures;
        if let Some(on) = l.common {
            push(b"liga", on);
            push(b"clig", on);
        }
        if let Some(on) = l.discretionary {
            push(b"dlig", on);
        }
        if let Some(on) = l.historical {
            push(b"hlig", on);
        }
        if let Some(on) = l.contextual {
            push(b"calt", on);
        }
        let n = self.font_variant_numeric;
        match n.figure {
            Some(NumericFigure::Lining) => push(b"lnum", true),
            Some(NumericFigure::Oldstyle) => push(b"onum", true),
            None => {}
        }
        match n.spacing {
            Some(NumericSpacing::Proportional) => push(b"pnum", true),
            Some(NumericSpacing::Tabular) => push(b"tnum", true),
            None => {}
        }
        match n.fraction {
            Some(NumericFraction::Diagonal) => push(b"frac", true),
            Some(NumericFraction::Stacked) => push(b"afrc", true),
            None => {}
        }
        if n.ordinal {
            push(b"ordn", true);
        }
        if n.slashed_zero {
            push(b"zero", true);
        }
        let e = self.font_variant_east_asian;
        match e.variant {
            Some(EastAsianVariant::Jis78) => push(b"jp78", true),
            Some(EastAsianVariant::Jis83) => push(b"jp83", true),
            Some(EastAsianVariant::Jis90) => push(b"jp90", true),
            Some(EastAsianVariant::Jis04) => push(b"jp04", true),
            Some(EastAsianVariant::Simplified) => push(b"smpl", true),
            Some(EastAsianVariant::Traditional) => push(b"trad", true),
            None => {}
        }
        match e.width {
            Some(EastAsianWidth::FullWidth) => push(b"fwid", true),
            Some(EastAsianWidth::ProportionalWidth) => push(b"pwid", true),
            None => {}
        }
        if e.ruby {
            push(b"ruby", true);
        }
        match self.font_variant_position {
            FontVariantPosition::Normal => {}
            FontVariantPosition::Sub => push(b"subs", true),
            FontVariantPosition::Super => push(b"sups", true),
        }
        out.extend(
            self.font_variant_alternates_resolved
                .iter()
                .map(|&(tag, value)| FontFeatureSetting {
                    tag,
                    value,
                    range: None,
                }),
        );
        out.extend(self.font_feature_settings.iter().copied());
        out
    }
}

impl crate::ComputedStyle {
    /// Choose a fallback per face. Keep the requested value intact for inheritance and CSSOM.
    pub(crate) fn resolve_variant_fallbacks(&mut self, fonts: &dyn crate::FontMetricsSource) {
        use crate::FontVariantCaps::*;
        let has = |tag: &[u8; 4]| {
            crate::values::note_font_unit();
            fonts.has_substitution(self, *tag)
        };
        let native = match self.font_variant_caps {
            PetiteCaps if has(b"pcap") => Some(PetiteCaps),
            AllPetiteCaps if has(b"pcap") && has(b"c2pc") => Some(AllPetiteCaps),
            SmallCaps | PetiteCaps if has(b"smcp") => Some(SmallCaps),
            AllSmallCaps | AllPetiteCaps if has(b"smcp") && has(b"c2sc") => Some(AllSmallCaps),
            _ => None,
        };
        self.native_caps = native;
    }
}

#[test]
fn petite_caps_selects_a_complete_native_pair_before_synthesis() {
    use crate::{ComputedStyle, FontVariantCaps::*};
    struct Features(Vec<[u8; 4]>);
    impl crate::FontMetricsSource for Features {
        fn has_substitution(&self, _: &ComputedStyle, tag: [u8; 4]) -> bool {
            self.0.contains(&tag)
        }
        fn unit_ratios(
            &self,
            _: crate::GenericFamily,
            _: &[String],
            _: u16,
            _: bool,
        ) -> Option<crate::FontUnitRatios> {
            None
        }
    }
    let mut s = ComputedStyle {
        font_variant_caps: AllPetiteCaps,
        ..ComputedStyle::default()
    };
    s.resolve_variant_fallbacks(&Features(vec![*b"pcap", *b"smcp", *b"c2sc"]));
    assert_eq!(s.native_caps, Some(AllSmallCaps));
    assert_eq!(
        s.font_features()
            .iter()
            .map(|f| (f.tag, f.value))
            .collect::<Vec<_>>(),
        vec![(*b"smcp", 1), (*b"c2sc", 1)]
    );
    assert_eq!(s.font_variant_caps, AllPetiteCaps);
    s.resolve_variant_fallbacks(&Features(vec![*b"pcap", *b"c2pc"]));
    assert_eq!(s.native_caps, Some(AllPetiteCaps));
    s.resolve_variant_fallbacks(&Features(vec![*b"pcap"]));
    assert!(s.native_caps.is_none());
}
