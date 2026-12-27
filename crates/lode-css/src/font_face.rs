//! CSS Fonts 4 §4: the `@font-face` rule.
//!
//! Parsed descriptors: `font-family` (required; one name, a string or identifiers), `src` (a
//! comma separated list of `url(...) [format(...)]? [tech(...)]?` and `local(<family-name>)`;
//! an entry that does not parse is dropped, a rule left without entries is dropped),
//! `font-weight` (`normal`, `bold`, `auto`, or one or two numbers in 1..=1000), `font-style`
//! (`normal`, `italic`, `auto`, `oblique` with an optional angle range), `font-stretch` (a
//! keyword or one or two percentages; parsed and validated but not used for matching),
//! `unicode-range` (a list of `U+` ranges), `font-display` (parsed; the engine always draws
//! the fallback until the face arrives, which is what `swap` does), the metric overrides
//! `ascent-override`, `descent-override` and `line-gap-override` (`normal | <percentage>`,
//! clamped to [`MAX_METRIC_OVERRIDE`] times the font size) and `size-adjust` (a non-negative
//! percentage, `100%` by default, clamped to [`MAX_SIZE_ADJUST_DESCRIPTOR`]): it scales the
//! face's outlines, advances and all its metrics, the metric overrides included),
//! `font-feature-settings` and `font-variation-settings` (the properties' values, used as
//! defaults for the face unless an element property sets the same feature or axis; CSS Fonts 4
//! §7.2; ranged `font-feature-settings` entries apply their default only to the code points in
//! their inclusive range). Other descriptors are dropped with a diagnostic.
//!
//! A descriptor with an invalid value is dropped and the default stays, except `font-family`
//! and `src`, which make the rule invalid. `@font-face` follows `@media` and `@supports` (the
//! latter evaluated at parse time) and may sit in `@layer`; layer order is ignored (source order
//! decides). Inside `@container` it is dropped.
//!
//! Limits (see `docs/SECURITY_MODEL.md`): [`MAX_FONT_FACE_RULES`] per stylesheet,
//! [`MAX_FONT_FACE_SOURCES`] `src` entries and [`MAX_UNICODE_RANGES`] `unicode-range` ranges
//! per rule, family names and `local()` names up to [`MAX_FONT_NAME_BYTES`].

use std::sync::Arc;

use crate::parser::{find_semicolon, opens_block, skip_block};
use crate::tokenizer::Token;

/// `@font-face` rules kept per stylesheet; later ones are dropped with one diagnostic.
pub const MAX_FONT_FACE_RULES: usize = 2048;
/// `src` entries kept per rule (the rest is dropped).
pub const MAX_FONT_FACE_SOURCES: usize = 16;
/// Ranges kept in a `unicode-range` descriptor (a longer list makes the descriptor invalid).
pub const MAX_UNICODE_RANGES: usize = 256;
/// Longest family name or `local()` name, in bytes; a longer one is invalid.
pub const MAX_FONT_NAME_BYTES: usize = 256;
/// Largest metric override ratio (`1000%` of the font size); larger percentages are clamped
/// (documented in `docs/SECURITY_MODEL.md`).
pub const MAX_METRIC_OVERRIDE: f32 = 10.0;
/// Largest `size-adjust` multiplier (`1000%` of the font size); larger percentages are clamped
/// (documented in `docs/SECURITY_MODEL.md`).
pub const MAX_SIZE_ADJUST_DESCRIPTOR: f32 = 10.0;

/// One `src` entry.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum FontSource {
    /// `url(...)`: as written in the sheet, or absolute when the sheet was parsed with a base
    /// URL (see [`crate::parse_stylesheet_with_base`]). `format` is the lowercase `format()`
    /// hint; `tech` the lowercase `tech()` list.
    Url {
        url: String,
        format: Option<String>,
        tech: Vec<String>,
    },
    /// `local(<family-name>)`: an installed face by full name or family name.
    Local(String),
}

impl FontSource {
    /// Whether the engine can use this entry: a `url()` whose `format()` is `truetype`,
    /// `opentype`, `woff` or `woff2`, or one of those with `-variations` (or absent: the bytes are
    /// sniffed) and whose `tech()` requirements are all supported by the font backend.
    /// Entries with any other format are skipped and a later fallback in the list is used. `local()`
    /// entries are usable (the loader decides whether the face exists).
    pub fn is_supported(&self) -> bool {
        match self {
            FontSource::Local(_) => true,
            FontSource::Url { format, tech, .. } => {
                format.as_deref().is_none_or(supports_format)
                    && tech.iter().all(|t| supports_tech(t))
            }
        }
    }
}

/// The `font-style` descriptor.
#[derive(Copy, Clone, Debug, PartialEq)]
pub enum FontFaceStyle {
    Normal,
    Italic,
    /// `oblique` with its angle range in degrees (`14deg` by default, `-90..=90`).
    Oblique(f32, f32),
}

/// `font-display` (CSS Fonts 4 §4.9). Parsed; every value behaves as `swap` here.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum FontDisplay {
    Auto,
    Block,
    Swap,
    Fallback,
    Optional,
}

/// Which of `font-weight`, `font-style` and `font-stretch` an `@font-face` rule leaves to the font.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub struct AutoDescriptors {
    pub weight: bool,
    pub style: bool,
    pub stretch: bool,
}

/// A valid `@font-face` rule.
#[derive(Clone, Debug, PartialEq)]
pub struct FontFaceRule {
    /// The family name the face is registered under (as written; matching ignores ASCII case).
    pub family: Arc<str>,
    /// The entries in order of preference (at least one).
    pub sources: Vec<FontSource>,
    /// The weight range the face covers; `(400, 400)` when unspecified.
    pub weight: (u16, u16),
    pub style: FontFaceStyle,
    /// `font-stretch` range in percent (`100..=100` when unspecified).
    pub stretch: (f32, f32),
    /// The descriptors that are missing or `auto`: a variable font answers with its own ranges.
    pub auto: AutoDescriptors,
    /// `font-feature-settings`: defaults for the face, overridden by the element's features.
    pub features: Vec<crate::FontFeatureSetting>,
    /// `font-variation-settings`: default axis values for the face, overridden by the
    /// element's variation settings or `font-optical-sizing`.
    pub variations: Vec<crate::FontVariationSetting>,
    /// Inclusive code point ranges; empty means every character (the default
    /// `U+0-10FFFF`).
    pub unicode_range: Vec<(u32, u32)>,
    pub display: FontDisplay,
    /// `ascent-override` as a ratio of the font size; `None` is `normal`.
    pub ascent_override: Option<f32>,
    /// `descent-override` as a ratio of the font size; `None` is `normal`.
    pub descent_override: Option<f32>,
    /// `line-gap-override` as a ratio of the font size; `None` is `normal`.
    pub line_gap_override: Option<f32>,
    /// `size-adjust` as a multiplier of the font size (`1.0` when unspecified, clamped to
    /// [`MAX_SIZE_ADJUST_DESCRIPTOR`]): scales outlines, advances and metrics.
    pub size_adjust: f32,
}

/// A rule of a stylesheet and the `@media` block it sits in.
#[derive(Clone, Debug)]
pub(crate) struct SheetFontFace {
    pub rule: FontFaceRule,
    pub media: Option<usize>,
}

fn name_ok(s: &str) -> bool {
    !s.is_empty() && s.len() <= MAX_FONT_NAME_BYTES
}

/// A family name: one string, or identifiers joined by single spaces.
pub(crate) fn family_name(v: &[Token]) -> Option<String> {
    let name = match v {
        [Token::String(s)] => s.clone(),
        [] => return None,
        idents => {
            let mut words = Vec::new();
            for t in idents {
                let Token::Ident(w) = t else { return None };
                words.push(w.as_str());
            }
            words.join(" ")
        }
    };
    name_ok(&name).then_some(name)
}

/// The text of a `format()` argument or `tech()` argument list entry.
fn word(t: &Token) -> Option<String> {
    match t {
        Token::String(s) | Token::Ident(s) => Some(s.to_ascii_lowercase()),
        _ => None,
    }
}

/// The arguments of the function starting at `toks[i]` (a `Token::Function`): the tokens up to
/// its matching `)` (whitespace removed) and the index after it.
fn function_args(toks: &[Token], i: usize) -> Option<(Vec<&Token>, usize)> {
    let (end, closed) = skip_block(toks, i);
    if !closed {
        return None;
    }
    let args = toks[i + 1..end - 1]
        .iter()
        .filter(|t| **t != Token::Whitespace)
        .collect();
    Some((args, end))
}

/// One `src` entry (tokens without the separating comma).
fn parse_source(entry: &[Token]) -> Option<FontSource> {
    let toks: Vec<Token> = {
        // Trim surrounding white space only; arguments are filtered per function.
        let a = entry.iter().position(|t| *t != Token::Whitespace)?;
        let b = entry.iter().rposition(|t| *t != Token::Whitespace)?;
        entry[a..=b].to_vec()
    };
    let (mut source, mut i) = match toks.first()? {
        Token::Url(u) if !u.is_empty() => (
            FontSource::Url {
                url: u.clone(),
                format: None,
                tech: Vec::new(),
            },
            1,
        ),
        Token::Function(f) if f.eq_ignore_ascii_case("url") => {
            let (args, end) = function_args(&toks, 0)?;
            let [Token::String(u)] = args.as_slice() else {
                return None;
            };
            if u.is_empty() {
                return None;
            }
            (
                FontSource::Url {
                    url: u.clone(),
                    format: None,
                    tech: Vec::new(),
                },
                end,
            )
        }
        Token::Function(f) if f.eq_ignore_ascii_case("local") => {
            let (end, closed) = skip_block(&toks, 0);
            if !closed || end != toks.len() {
                return None;
            }
            let args: Vec<Token> = toks[1..end - 1]
                .iter()
                .filter(|t| **t != Token::Whitespace)
                .cloned()
                .collect();
            return family_name(&args).map(FontSource::Local);
        }
        _ => return None,
    };
    let FontSource::Url { format, tech, .. } = &mut source else {
        return None;
    };
    let (mut saw_format, mut saw_tech) = (false, false);
    while i < toks.len() {
        match &toks[i] {
            Token::Whitespace => i += 1,
            Token::Function(f) if f.eq_ignore_ascii_case("format") && !saw_format && !saw_tech => {
                let (args, end) = function_args(&toks, i)?;
                let [t] = args.as_slice() else { return None };
                *format = Some(word(t)?);
                saw_format = true;
                i = end;
            }
            Token::Function(f) if f.eq_ignore_ascii_case("tech") && !saw_tech => {
                let (args, end) = function_args(&toks, i)?;
                if args.is_empty() || args.len() > 16 {
                    return None;
                }
                // `tech(a, b)` and `tech(a b)` are both accepted.
                for t in args.iter().filter(|t| ***t != Token::Comma) {
                    tech.push(word(t)?);
                }
                saw_tech = true;
                i = end;
            }
            _ => return None,
        }
    }
    Some(source)
}

/// Splits `toks` at top-level commas.
fn split_commas(toks: &[Token]) -> Vec<&[Token]> {
    let mut out = Vec::new();
    let (mut start, mut i) = (0, 0);
    while i < toks.len() {
        if toks[i] == Token::Comma {
            out.push(&toks[start..i]);
            start = i + 1;
            i += 1;
        } else if opens_block(&toks[i]) {
            i = skip_block(toks, i).0;
        } else {
            i += 1;
        }
    }
    out.push(&toks[start..]);
    out
}

fn parse_src(v: &[Token], diags: &mut Vec<String>) -> Option<Vec<FontSource>> {
    let mut out = Vec::new();
    for entry in split_commas(v) {
        match parse_source(entry) {
            Some(s) if out.len() < MAX_FONT_FACE_SOURCES => out.push(s),
            Some(_) => diags.push(format!(
                "@font-face src entries beyond {MAX_FONT_FACE_SOURCES} dropped"
            )),
            None => diags.push("invalid src entry in @font-face dropped".into()),
        }
    }
    (!out.is_empty()).then_some(out)
}

fn number(t: &Token) -> Option<f64> {
    match t {
        Token::Number { value, .. } if value.is_finite() => Some(*value),
        _ => None,
    }
}

/// `font-weight`: `auto | normal | bold | <number [1,1000]>{1,2}`; `auto` is `normal`.
fn parse_weight(v: &[Token]) -> Option<(u16, u16)> {
    let one = |t: &Token| -> Option<u16> {
        match t {
            Token::Ident(k) if k.eq_ignore_ascii_case("normal") => Some(400),
            Token::Ident(k) if k.eq_ignore_ascii_case("bold") => Some(700),
            t => {
                let n = number(t)?;
                (1.0..=1000.0).contains(&n).then_some(n.round() as u16)
            }
        }
    };
    match v {
        [Token::Ident(k)] if k.eq_ignore_ascii_case("auto") => Some((400, 400)),
        [a] => one(a).map(|w| (w, w)),
        // A range with a keyword is not allowed; the lower bound may not exceed the upper.
        [a @ Token::Number { .. }, b @ Token::Number { .. }] => {
            let (lo, hi) = (one(a)?, one(b)?);
            (lo <= hi).then_some((lo, hi))
        }
        _ => None,
    }
}

fn is_auto(v: &[Token]) -> bool {
    matches!(v, [Token::Ident(k)] if k.eq_ignore_ascii_case("auto"))
}

fn angle(t: &Token) -> Option<f32> {
    let Token::Dimension { value, unit, .. } = t else {
        return None;
    };
    let deg = match unit.to_ascii_lowercase().as_str() {
        "deg" => *value,
        "grad" => *value * 0.9,
        "rad" => value.to_degrees(),
        "turn" => *value * 360.0,
        _ => return None,
    };
    (deg.is_finite() && (-90.0..=90.0).contains(&deg)).then_some(deg as f32)
}

/// `font-style`: `auto | normal | italic | oblique <angle>{0,2}`.
fn parse_style(v: &[Token]) -> Option<FontFaceStyle> {
    let Token::Ident(k) = v.first()? else {
        return None;
    };
    match (k.to_ascii_lowercase().as_str(), &v[1..]) {
        ("auto" | "normal", []) => Some(FontFaceStyle::Normal),
        ("italic", []) => Some(FontFaceStyle::Italic),
        ("oblique", []) => Some(FontFaceStyle::Oblique(14.0, 14.0)),
        ("oblique", [a]) => angle(a).map(|a| FontFaceStyle::Oblique(a, a)),
        ("oblique", [a, b]) => {
            let (a, b) = (angle(a)?, angle(b)?);
            (a <= b).then_some(FontFaceStyle::Oblique(a, b))
        }
        _ => None,
    }
}

/// `font-stretch`: a keyword, or one or two percentages (>= 0).
pub(crate) fn parse_stretch(v: &[Token]) -> Option<(f32, f32)> {
    let kw = |k: &str| -> Option<f32> {
        Some(match k {
            "ultra-condensed" => 50.0,
            "extra-condensed" => 62.5,
            "condensed" => 75.0,
            "semi-condensed" => 87.5,
            "normal" => 100.0,
            "semi-expanded" => 112.5,
            "expanded" => 125.0,
            "extra-expanded" => 150.0,
            "ultra-expanded" => 200.0,
            _ => return None,
        })
    };
    let pct = |t: &Token| match t {
        Token::Percentage(p) if p.is_finite() && *p >= 0.0 => Some(*p as f32),
        _ => None,
    };
    match v {
        [Token::Ident(k)] if k.eq_ignore_ascii_case("auto") => Some((100.0, 100.0)),
        [Token::Ident(k)] => kw(&k.to_ascii_lowercase()).map(|s| (s, s)),
        [a] => pct(a).map(|s| (s, s)),
        [a, b] => {
            let (a, b) = (pct(a)?, pct(b)?);
            (a <= b).then_some((a, b))
        }
        _ => None,
    }
}

/// One `<urange>` as the tokenizer produced it (`U+25`, `U+0-7F`, `U+4??`): the inclusive range
/// of code points, or `None` when it is malformed or beyond U+10FFFF.
fn parse_urange(text: &str) -> Option<(u32, u32)> {
    let body = text.get(2..)?;
    let hex = |s: &str| u32::from_str_radix(s, 16).ok();
    let (lo, hi) = if body.contains('?') {
        let first = body.find('?')?;
        if !body[first..].bytes().all(|b| b == b'?') || body.contains('-') {
            return None;
        }
        let digits = &body[..first];
        let lo = hex(&format!("{digits}{}", "0".repeat(body.len() - first)))?;
        let hi = hex(&format!("{digits}{}", "F".repeat(body.len() - first)))?;
        (lo, hi)
    } else if let Some((a, b)) = body.split_once('-') {
        (hex(a)?, hex(b)?)
    } else {
        let v = hex(body)?;
        (v, v)
    };
    (hi <= 0x10_FFFF && lo <= hi).then_some((lo, hi))
}

fn parse_unicode_range(v: &[Token]) -> Option<Vec<(u32, u32)>> {
    let mut out = Vec::new();
    for entry in split_commas(v) {
        let parts: Vec<&Token> = entry.iter().filter(|t| **t != Token::Whitespace).collect();
        let [Token::Ident(text)] = parts.as_slice() else {
            return None;
        };
        if !text.starts_with(['u', 'U']) || out.len() >= MAX_UNICODE_RANGES {
            return None;
        }
        out.push(parse_urange(text)?);
    }
    (!out.is_empty()).then_some(out)
}

/// `size-adjust`: a non-negative percentage as a ratio, clamped to
/// [`MAX_SIZE_ADJUST_DESCRIPTOR`].
fn parse_size_adjust(v: &[Token]) -> Option<f32> {
    match v {
        [Token::Percentage(p)] if p.is_finite() && *p >= 0.0 => {
            Some(((*p as f32) / 100.0).min(MAX_SIZE_ADJUST_DESCRIPTOR))
        }
        _ => None,
    }
}

/// `normal | <percentage>` as a ratio of the font size, clamped to [`MAX_METRIC_OVERRIDE`].
fn parse_metric_override(v: &[Token]) -> Option<Option<f32>> {
    match v {
        [Token::Ident(k)] if k.eq_ignore_ascii_case("normal") => Some(None),
        [Token::Percentage(p)] if p.is_finite() && *p >= 0.0 => {
            Some(Some(((*p as f32) / 100.0).min(MAX_METRIC_OVERRIDE)))
        }
        _ => None,
    }
}

fn parse_display(v: &[Token]) -> Option<FontDisplay> {
    let [Token::Ident(k)] = v else { return None };
    Some(match k.to_ascii_lowercase().as_str() {
        "auto" => FontDisplay::Auto,
        "block" => FontDisplay::Block,
        "swap" => FontDisplay::Swap,
        "fallback" => FontDisplay::Fallback,
        "optional" => FontDisplay::Optional,
        _ => return None,
    })
}

/// Parses the body of an `@font-face` rule (the prelude must be empty). `None` for an invalid
/// rule: no valid `font-family`, or no usable `src`.
pub(crate) fn parse_font_face_rule(
    prelude: &[Token],
    body: &[Token],
    diags: &mut Vec<String>,
) -> Option<FontFaceRule> {
    if prelude.iter().any(|t| *t != Token::Whitespace) {
        diags.push("@font-face with a prelude dropped".into());
        return None;
    }
    let mut family: Option<String> = None;
    let mut sources: Option<Vec<FontSource>> = None;
    let mut rule = FontFaceRule {
        family: Arc::from(""),
        sources: Vec::new(),
        weight: (400, 400),
        style: FontFaceStyle::Normal,
        stretch: (100.0, 100.0),
        auto: AutoDescriptors {
            weight: true,
            style: true,
            stretch: true,
        },
        features: Vec::new(),
        variations: Vec::new(),
        unicode_range: Vec::new(),
        display: FontDisplay::Auto,
        ascent_override: None,
        descent_override: None,
        line_gap_override: None,
        size_adjust: 1.0,
    };
    let mut i = 0;
    while i < body.len() {
        let end = find_semicolon(body, i);
        let decl = &body[i..end];
        i = end + 1;
        let toks: Vec<Token> = {
            // Keep inner whitespace out: no descriptor needs it, `src` and the others are
            // separated by commas or are single tokens.
            decl.iter()
                .filter(|t| **t != Token::Whitespace)
                .cloned()
                .collect()
        };
        let [Token::Ident(d), Token::Colon, v @ ..] = toks.as_slice() else {
            if !toks.is_empty() {
                diags.push("invalid declaration in @font-face dropped".into());
            }
            continue;
        };
        let d = d.to_ascii_lowercase();
        // `src` needs the whitespace between `url()` and `format()`; take it from the source.
        let raw_value = || -> &[Token] {
            let colon = decl.iter().position(|t| *t == Token::Colon).unwrap_or(0);
            &decl[(colon + 1).min(decl.len())..]
        };
        let ok = match d.as_str() {
            "font-family" => family_name(v).map(|f| family = Some(f)).is_some(),
            "src" => parse_src(raw_value(), diags)
                .map(|s| sources = Some(s))
                .is_some(),
            "font-weight" => parse_weight(v)
                .map(|w| (rule.weight, rule.auto.weight) = (w, is_auto(v)))
                .is_some(),
            "font-style" => parse_style(v)
                .map(|s| (rule.style, rule.auto.style) = (s, is_auto(v)))
                .is_some(),
            "font-stretch" | "font-width" => parse_stretch(v)
                .map(|s| (rule.stretch, rule.auto.stretch) = (s, is_auto(v)))
                .is_some(),
            "font-feature-settings" => crate::font_features::parse_feature_settings(v)
                .map(|f| rule.features = f)
                .is_some(),
            "font-variation-settings" => crate::font_features::parse_variation_settings(v)
                .map(|f| rule.variations = f)
                .is_some(),
            "unicode-range" => parse_unicode_range(v)
                .map(|r| rule.unicode_range = r)
                .is_some(),
            "font-display" => parse_display(v).map(|f| rule.display = f).is_some(),
            "ascent-override" => parse_metric_override(v)
                .map(|o| rule.ascent_override = o)
                .is_some(),
            "descent-override" => parse_metric_override(v)
                .map(|o| rule.descent_override = o)
                .is_some(),
            "line-gap-override" => parse_metric_override(v)
                .map(|o| rule.line_gap_override = o)
                .is_some(),
            "size-adjust" => parse_size_adjust(v).map(|s| rule.size_adjust = s).is_some(),
            _ => {
                diags.push(format!("unsupported @font-face descriptor `{d}`"));
                continue;
            }
        };
        if !ok {
            diags.push(format!("invalid value for @font-face descriptor `{d}`"));
        }
    }
    let (Some(family), Some(sources)) = (family, sources) else {
        diags.push("@font-face dropped: it needs a valid font-family and src".into());
        return None;
    };
    rule.family = Arc::from(family.as_str());
    rule.sources = sources;
    Some(rule)
}

/// Parse the individual FontFace constructor arguments with the same
/// descriptor grammar as @font-face. No argument can inject other rules.
pub fn script_font_face(
    family: &str,
    source: Option<&str>,
    descriptors: [&str; 5],
) -> Option<FontFaceRule> {
    use crate::tokenizer::tokenize;
    let tokens = |s: &str| {
        tokenize(s)
            .into_iter()
            .filter(|t| *t != Token::Whitespace)
            .collect::<Vec<_>>()
    };
    let [weight, style, stretch, range, display] = descriptors;
    let sources = match source {
        Some(src) => parse_src(&tokenize(src), &mut Vec::new())?,
        None => vec![],
    };
    // The defaults of a script's face are `normal`, not `auto`.
    let auto = |v: &str| v.trim().eq_ignore_ascii_case("auto");
    Some(FontFaceRule {
        family: family_name(&tokens(family))?.into(),
        sources,
        auto: AutoDescriptors {
            weight: auto(weight),
            style: auto(style),
            stretch: auto(stretch),
        },
        features: Vec::new(),
        variations: Vec::new(),
        weight: parse_weight(&tokens(weight))?,
        style: parse_style(&tokens(style))?,
        stretch: parse_stretch(&tokens(stretch))?,
        // Tokenization of U+ ranges is enabled only inside this descriptor.
        unicode_range: parse_unicode_range(tokens(&format!("unicode-range:{range}")).get(2..)?)?,
        display: parse_display(&tokens(display))?,
        ascent_override: None,
        descent_override: None,
        line_gap_override: None,
        size_adjust: 1.0,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Origin, Viewport, parse_stylesheet};

    fn rules(css: &str) -> Vec<FontFaceRule> {
        let sheet = parse_stylesheet(css, Origin::Author);
        sheet
            .font_faces(Viewport::default())
            .into_iter()
            .cloned()
            .collect()
    }

    #[test]
    fn a_full_rule_parses() {
        let r = rules(
            "@font-face { font-family: \"My Font\"; \
             src: local(Foo Bar), url(a.woff2) format(\"woff2\"), \
                  url(\"a.ttf\") format(truetype) tech(variations), url(b.otf); \
             font-weight: 300 600; font-style: oblique 10deg 20deg; \
             font-stretch: 75% 125%; unicode-range: U+0025-00FF, U+4??, u+26; \
             font-display: swap }",
        );
        assert_eq!(r.len(), 1);
        let r = &r[0];
        assert_eq!(&*r.family, "My Font");
        assert_eq!(r.sources.len(), 4);
        assert_eq!(r.sources[0], FontSource::Local("Foo Bar".into()));
        assert_eq!(
            r.sources[1],
            FontSource::Url {
                url: "a.woff2".into(),
                format: Some("woff2".into()),
                tech: vec![]
            }
        );
        assert_eq!(
            r.sources[2],
            FontSource::Url {
                url: "a.ttf".into(),
                format: Some("truetype".into()),
                tech: vec!["variations".into()]
            }
        );
        // WOFF2 is decoded; other formats are not.
        assert!(r.sources[1].is_supported());
        assert!(
            !FontSource::Url {
                url: "a.eot".into(),
                format: Some("embedded-opentype".into()),
                tech: vec![]
            }
            .is_supported()
        );
        assert!(r.sources[2].is_supported());
        assert!(r.sources[3].is_supported());
        assert_eq!(r.weight, (300, 600));
        assert_eq!(r.style, FontFaceStyle::Oblique(10.0, 20.0));
        assert_eq!(r.stretch, (75.0, 125.0));
        assert_eq!(
            r.unicode_range,
            vec![(0x25, 0xFF), (0x400, 0x4FF), (0x26, 0x26)]
        );
        assert_eq!(r.display, FontDisplay::Swap);
    }

    #[test]
    fn defaults() {
        let r = rules("@font-face{font-family:x;src:url(x.ttf)}");
        assert_eq!(r[0].weight, (400, 400));
        assert_eq!(r[0].style, FontFaceStyle::Normal);
        assert!(r[0].unicode_range.is_empty());
        assert_eq!(r[0].display, FontDisplay::Auto);
        let r =
            rules("@font-face{font-family:x;src:url(x.ttf);font-weight:bold;font-style:italic}");
        assert_eq!(
            (r[0].weight, r[0].style),
            ((700, 700), FontFaceStyle::Italic)
        );
        let r = rules("@font-face{font-family:x;src:url(x.ttf);font-style:oblique}");
        assert_eq!(r[0].style, FontFaceStyle::Oblique(14.0, 14.0));
    }

    #[test]
    fn invalid_rules_are_dropped() {
        // No family, no src, bad family, src without a usable entry, a prelude.
        assert!(rules("@font-face{src:url(x.ttf)}").is_empty());
        assert!(rules("@font-face{font-family:x}").is_empty());
        assert!(rules("@font-face{font-family:1;src:url(x.ttf)}").is_empty());
        assert!(rules("@font-face{font-family:x;src:bogus(1)}").is_empty());
        assert!(rules("@font-face{font-family:x;src:url()}").is_empty());
        assert!(rules("@font-face foo{font-family:x;src:url(x.ttf)}").is_empty());
        assert!(rules("@font-face{font-family:x;src:url(x.ttf) format(a b)}").is_empty());
        assert!(rules("@font-face{font-family:x;src:url(x.ttf) bogus}").is_empty());
        // An invalid descriptor is dropped, the rule stays.
        let r = rules(
            "@font-face{font-family:x;src:url(x.ttf);font-weight:2000;font-style:slanted;\
             unicode-range:U+110000;font-display:never;font-stretch:wide;bogus:1}",
        );
        assert_eq!(r.len(), 1);
        assert_eq!(r[0].weight, (400, 400));
        assert_eq!(r[0].style, FontFaceStyle::Normal);
        assert!(r[0].unicode_range.is_empty());
        // A bad entry among good ones is skipped.
        let r = rules("@font-face{font-family:x;src:bogus(1), url(a.ttf)}");
        assert_eq!(r[0].sources.len(), 1);
        // Weight range rules.
        assert_eq!(
            rules("@font-face{font-family:x;src:url(a);font-weight:600 300}")[0].weight,
            (400, 400)
        );
        assert_eq!(
            rules("@font-face{font-family:x;src:url(a);font-weight:normal bold}")[0].weight,
            (400, 400)
        );
        assert_eq!(
            rules("@font-face{font-family:x;src:url(a);font-weight:1 1000}")[0].weight,
            (1, 1000)
        );
    }

    #[test]
    fn media_supports_and_layer_apply() {
        let css = "@media (min-width: 2000px) { @font-face{font-family:big;src:url(a)} }\
                   @media (max-width: 2000px) { @font-face{font-family:small;src:url(a)} }\
                   @supports (display:grid) { @font-face{font-family:yes;src:url(a)} }\
                   @supports (bogus:1) { @font-face{font-family:no;src:url(a)} }\
                   @layer l { @font-face{font-family:layered;src:url(a)} }\
                   @container (width > 1px) { @font-face{font-family:cq;src:url(a)} }";
        let names: Vec<String> = rules(css).iter().map(|r| r.family.to_string()).collect();
        assert_eq!(names, ["small", "yes", "layered"]);
    }

    #[test]
    fn unicode_range_forms() {
        let ur = |s: &str| {
            rules(&format!(
                "@font-face{{font-family:x;src:url(a);unicode-range:{s}}}"
            ))[0]
                .unicode_range
                .clone()
        };
        assert_eq!(ur("U+26"), [(0x26, 0x26)]);
        assert_eq!(ur("U+0-7F"), [(0, 0x7F)]);
        assert_eq!(ur("U+4??"), [(0x400, 0x4FF)]);
        assert_eq!(ur("U+??"), [(0, 0xFF)]);
        assert_eq!(
            ur("u+0025-00ff,U+1F600"),
            [(0x25, 0xFF), (0x1F600, 0x1F600)]
        );
        assert_eq!(ur("U+10FFFF"), [(0x10FFFF, 0x10FFFF)]);
        // Invalid: reversed, too long, mixed `?` and `-`, not a range, trailing comma.
        for bad in ["U+7F-0", "U+1234567", "U+4?-5", "10", "U+26,", "U+", "U+zz"] {
            assert!(ur(bad).is_empty(), "{bad} should be invalid");
        }
        // `u+b` outside `unicode-range` is still a selector (`u + b`).
        let sheet = parse_stylesheet("u+b { color: red }", Origin::Author);
        assert_eq!(sheet.rule_count(), 1);
    }

    #[test]
    fn caps_hold() {
        let mut css = String::new();
        for i in 0..MAX_FONT_FACE_RULES + 10 {
            css.push_str(&format!("@font-face{{font-family:f{i};src:url(a)}}"));
        }
        let sheet = parse_stylesheet(&css, Origin::Author);
        assert_eq!(sheet.font_face_count(), MAX_FONT_FACE_RULES);
        assert!(sheet.diagnostics().iter().any(|d| d.contains("@font-face")));
        let srcs: Vec<String> = (0..MAX_FONT_FACE_SOURCES + 5)
            .map(|i| format!("url(f{i}.ttf)"))
            .collect();
        let r = rules(&format!(
            "@font-face{{font-family:x;src:{}}}",
            srcs.join(",")
        ));
        assert_eq!(r[0].sources.len(), MAX_FONT_FACE_SOURCES);
        let ranges: Vec<String> = (0..MAX_UNICODE_RANGES + 1)
            .map(|i| format!("U+{i:X}"))
            .collect();
        let r = rules(&format!(
            "@font-face{{font-family:x;src:url(a);unicode-range:{}}}",
            ranges.join(",")
        ));
        assert!(r[0].unicode_range.is_empty());
        let long = "a".repeat(MAX_FONT_NAME_BYTES + 1);
        assert!(rules(&format!("@font-face{{font-family:{long};src:url(a)}}")).is_empty());
    }

    #[test]
    fn feature_and_variation_descriptors_parse() {
        use crate::{FontFeatureSetting, FontVariationSetting, MAX_FONT_VARIATION_VALUE};
        let r = rules(
            "@font-face{font-family:x;src:url(a);\
             font-feature-settings:'liga' 0,'dlig' on;\
             font-variation-settings:'wght' 650,'opsz' 20.5}",
        );
        assert_eq!(
            r[0].features,
            [
                FontFeatureSetting {
                    tag: *b"liga",
                    value: 0,
                    range: None
                },
                FontFeatureSetting {
                    tag: *b"dlig",
                    value: 1,
                    range: None
                }
            ]
        );
        assert_eq!(
            r[0].variations,
            [
                FontVariationSetting {
                    tag: *b"wght",
                    value: 650.0
                },
                FontVariationSetting {
                    tag: *b"opsz",
                    value: 20.5
                }
            ]
        );
        // `normal` is the default; a later declaration replaces the earlier one.
        let r = rules("@font-face{font-family:x;src:url(a);font-feature-settings:'liga' 0}");
        assert_eq!(r[0].features.len(), 1);
        assert!(r[0].variations.is_empty());
        let r = rules(
            "@font-face{font-family:x;src:url(a);font-feature-settings:'liga' 0;\
             font-feature-settings:normal;font-variation-settings:'wght' 1;\
             font-variation-settings:normal}",
        );
        assert!(r[0].features.is_empty());
        assert!(r[0].variations.is_empty());
        // Values clamp to the documented bounds.
        let r = rules(
            "@font-face{font-family:x;src:url(a);\
             font-variation-settings:'wght' 1e300,'wdth' -1e300}",
        );
        assert_eq!(
            r[0].variations.iter().map(|v| v.value).collect::<Vec<_>>(),
            [MAX_FONT_VARIATION_VALUE, -MAX_FONT_VARIATION_VALUE]
        );
        // Inclusive code point ranges are accepted in the descriptor; the value defaults to 1.
        let r = rules(
            "@font-face{font-family:x;src:url(a);\
             font-feature-settings:'liga' 0 65 90,'dlig' 49 57,'smcp' 2 0 1114111}",
        );
        assert_eq!(
            r[0].features,
            [
                FontFeatureSetting {
                    tag: *b"liga",
                    value: 0,
                    range: Some((65, 90))
                },
                FontFeatureSetting {
                    tag: *b"dlig",
                    value: 1,
                    range: Some((49, 57))
                },
                FontFeatureSetting {
                    tag: *b"smcp",
                    value: 2,
                    range: Some((0, 0x10FFFF))
                }
            ]
        );
        // An invalid value drops only that descriptor and keeps the earlier one.
        for bad in [
            "",
            "normal 1",
            "'wght'",
            "'wght' on",
            "'w' 1",
            "'wght' auto",
            "'wght' 1px",
            "'wght' 1,",
            "1 1",
        ] {
            let r = rules(&format!(
                "@font-face{{font-family:x;src:url(a);\
                 font-variation-settings:'wght' 30;font-variation-settings:{bad}}}"
            ));
            assert_eq!(r.len(), 1, "{bad}");
            assert_eq!(r[0].variations.len(), 1, "{bad}");
            assert_eq!(r[0].variations[0].value, 30.0, "{bad}");
        }
        for bad in [
            "",
            "normal 1",
            "'liga' 1.5",
            "'ligas' 0",
            "'liga' -1",
            "1",
            "'liga' 90 65",
            "'liga' 0 1114112",
            "'liga' 1.5 65 90",
            "'liga' -1 5",
            "'liga' 1 2 3 4",
        ] {
            let r = rules(&format!(
                "@font-face{{font-family:x;src:url(a);\
                 font-feature-settings:'liga' 0;font-feature-settings:{bad}}}"
            ));
            assert_eq!(r.len(), 1, "{bad}");
            assert_eq!(r[0].features.len(), 1, "{bad}");
            assert_eq!(r[0].features[0].value, 0, "{bad}");
        }
        // Both descriptors cap at 32 entries; a longer value is invalid.
        let list = |n: usize, item: &str| (0..n).map(|_| item).collect::<Vec<_>>().join(",");
        let r = rules(&format!(
            "@font-face{{font-family:x;src:url(a);\
             font-feature-settings:{};font-variation-settings:{}}}",
            list(32, "'liga' 0"),
            list(32, "'wght' 10")
        ));
        assert_eq!(r[0].features.len(), 32);
        assert_eq!(r[0].variations.len(), 32);
        let r = rules(&format!(
            "@font-face{{font-family:x;src:url(a);font-feature-settings:{}}}",
            list(33, "'liga' 0")
        ));
        assert!(r[0].features.is_empty());
        // Ranged entries count toward the same 32-entry cap; a huge malformed list is bounded.
        let r = rules(&format!(
            "@font-face{{font-family:x;src:url(a);font-feature-settings:{}}}",
            list(32, "'liga' 0 65 90")
        ));
        assert_eq!(r[0].features.len(), 32);
        assert!(r[0].features.iter().all(|f| f.range == Some((65, 90))));
        let r = rules(&format!(
            "@font-face{{font-family:x;src:url(a);font-feature-settings:{}}}",
            list(33, "'liga' 0 65 90")
        ));
        assert!(r[0].features.is_empty());
        let r = rules(&format!(
            "@font-face{{font-family:x;src:url(a);font-feature-settings:{}}}",
            list(5000, "'liga' 0 65 90")
        ));
        assert!(r[0].features.is_empty());
        let r = rules(&format!(
            "@font-face{{font-family:x;src:url(a);font-variation-settings:{}}}",
            list(33, "'wght' 10")
        ));
        assert!(r[0].variations.is_empty());
        // A script face has neither descriptor.
        let r = script_font_face(
            "x",
            Some("url(a)"),
            ["normal", "normal", "normal", "U+0-10FFFF", "auto"],
        )
        .unwrap();
        assert!(r.features.is_empty());
        assert!(r.variations.is_empty());
    }

    #[test]
    fn metric_overrides_parse_and_clamp() {
        let r = rules(
            "@font-face{font-family:x;src:url(a);ascent-override:90%;\
             descent-override:20%;line-gap-override:25%}",
        );
        assert_eq!(
            (
                r[0].ascent_override,
                r[0].descent_override,
                r[0].line_gap_override
            ),
            (Some(0.9), Some(0.2), Some(0.25))
        );
        // `normal` is the default; invalid values keep the default and drop only the descriptor.
        let r = rules(
            "@font-face{font-family:x;src:url(a);ascent-override:normal;\
             descent-override:-10%;line-gap-override:0%}",
        );
        assert_eq!(r[0].ascent_override, None);
        assert_eq!(r[0].descent_override, None);
        assert_eq!(r[0].line_gap_override, Some(0.0));
        for bad in [
            "",
            "10px",
            "auto",
            "-1%",
            "calc(10%)",
            "10% 20%",
            "normal 10%",
        ] {
            let r = rules(&format!(
                "@font-face{{font-family:x;src:url(a);ascent-override:50%;ascent-override:{bad}}}"
            ));
            assert_eq!(r[0].ascent_override, Some(0.5), "{bad}");
        }
        // Extreme percentages are clamped to the documented cap.
        let r = rules(
            "@font-face{font-family:x;src:url(a);ascent-override:99999999%;line-gap-override:1000%}",
        );
        assert_eq!(r[0].ascent_override, Some(MAX_METRIC_OVERRIDE));
        assert_eq!(r[0].line_gap_override, Some(MAX_METRIC_OVERRIDE));
        // The rule still needs its family and src; a bad override does not drop it.
        assert_eq!(
            rules("@font-face{font-family:x;src:url(a);bogus:1}")[0].ascent_override,
            None
        );
    }

    #[test]
    fn size_adjust_parses_and_clamps() {
        let r = rules("@font-face{font-family:x;src:url(a);size-adjust:50%}");
        assert_eq!(r[0].size_adjust, 0.5);
        assert_eq!(
            rules("@font-face{font-family:x;src:url(a)}")[0].size_adjust,
            1.0
        );
        assert_eq!(
            rules("@font-face{font-family:x;src:url(a);size-adjust:0%}")[0].size_adjust,
            0.0
        );
        assert_eq!(
            rules("@font-face{font-family:x;src:url(a);size-adjust:125%}")[0].size_adjust,
            1.25
        );
        // Extreme percentages are clamped to the documented cap.
        let r = rules("@font-face{font-family:x;src:url(a);size-adjust:99999999%}");
        assert_eq!(r[0].size_adjust, MAX_SIZE_ADJUST_DESCRIPTOR);
        let r = rules("@font-face{font-family:x;src:url(a);size-adjust:1e300%}");
        assert_eq!(r[0].size_adjust, MAX_SIZE_ADJUST_DESCRIPTOR);
        // An invalid value drops only the descriptor; the earlier value stays.
        for bad in [
            "",
            "1",
            "1px",
            "normal",
            "auto",
            "-1%",
            "calc(50%)",
            "50% 50%",
            "50%,",
        ] {
            let r = rules(&format!(
                "@font-face{{font-family:x;src:url(a);size-adjust:50%;size-adjust:{bad}}}"
            ));
            assert_eq!(r[0].size_adjust, 0.5, "{bad}");
        }
        let r = rules("@font-face{font-family:x;src:url(a);size-adjust:-1%}");
        assert_eq!(r.len(), 1);
        assert_eq!(r[0].size_adjust, 1.0);
        // A script face has the default 100%.
        let r = script_font_face(
            "x",
            Some("url(a)"),
            ["normal", "normal", "normal", "U+0-10FFFF", "auto"],
        )
        .unwrap();
        assert_eq!(r.size_adjust, 1.0);
    }

    #[test]
    fn hostile_input_does_not_panic() {
        for css in [
            "@font-face",
            "@font-face{",
            "@font-face{src:",
            "@font-face{font-family:x;src:url(",
            "@font-face{font-family:x;src:local(",
            "@font-face{font-family:x;src:url(a) format(",
            "@font-face{font-family:x;src:,,,,}",
            "@font-face{font-family:x;src:url(a);unicode-range:U+",
            "@font-face{font-family:x;src:url(a);unicode-range:U+?????????",
            "@font-face{font-family:x;src:url(a);font-weight:1 2 3;font-style:oblique 1deg 2deg 3deg}",
        ] {
            let _ = rules(css);
        }
    }
}

/// Keep feature queries consistent with the URL source selection path.
pub(crate) fn supports_format(f: &str) -> bool {
    matches!(
        f,
        "truetype"
            | "opentype"
            | "woff"
            | "woff2"
            | "truetype-variations"
            | "opentype-variations"
            | "woff-variations"
            | "woff2-variations"
    )
}
pub(crate) fn supports_tech(t: &str) -> bool {
    matches!(
        t,
        "features-opentype" | "variations" | "color-colrv0" | "palettes"
    )
}

#[test]
fn palette_sources_and_feature_queries_agree() {
    for (name, expected) in [
        ("color-COLRv0", true),
        ("palettes", true),
        ("color-COLRv1", false),
        ("color-SVG", false),
    ] {
        let source = FontSource::Url {
            url: "example.woff2".into(),
            format: Some("woff2".into()),
            tech: vec!["variations".into(), name.to_ascii_lowercase()],
        };
        assert_eq!(source.is_supported(), expected);
        assert_eq!(
            crate::css_supports(&format!("font-tech({name})"), None),
            expected
        );
    }
    assert!(crate::css_supports("font-format(WOFF2)", None));
    assert!(!crate::css_supports("font-format(woff2, invalid)", None));
}
