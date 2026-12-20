//! CSS Fonts 4 palette selection and named palettes. The cascade resolves the computed
//! `font-palette` against the matching `@font-palette-values` rule into a
//! [`ResolvedFontPalette`], which layout and paint carry to the colour glyph renderer.
use crate::{
    Color,
    custom::trim_whitespace,
    font_face::family_name,
    parser::{find_semicolon, skip_at_rule},
    tokenizer::Token,
    values::{ColorValue, parse_color},
};
use std::sync::Arc;

pub const MAX_FONT_PALETTE_RULES: usize = 256;
const MAX_OVERRIDES: usize = 1024;
const MAX_NAME: usize = 1024;

/// The inherited computed value of font-palette.
#[derive(Clone, Debug, PartialEq, Eq, Default)]
pub enum FontPalette {
    #[default]
    Normal,
    Light,
    Dark,
    Named(Arc<str>),
}
impl FontPalette {
    pub fn as_str(&self) -> &str {
        match self {
            Self::Normal => "normal",
            Self::Light => "light",
            Self::Dark => "dark",
            Self::Named(s) => s,
        }
    }
    pub(crate) fn parse(t: &Token) -> Option<Self> {
        let Token::Ident(s) = t else { return None };
        if s.len() > MAX_NAME {
            return None;
        }
        match s.to_ascii_lowercase().as_str() {
            "normal" => Some(Self::Normal),
            "light" => Some(Self::Light),
            "dark" => Some(Self::Dark),
            _ if s.starts_with("--") && s.len() > 2 => Some(Self::Named(s.as_str().into())),
            _ => None,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BasePalette {
    Light,
    Dark,
    Index(u32),
}

/// The palette that applies to an element's text (CSS Fonts 4 §7.4): the computed
/// `font-palette` resolved against the `@font-palette-values` rules for its `font-family`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ResolvedFontPalette {
    /// The base palette: `Index(0)` for `normal`, `Light`/`Dark` for those keywords (and for a
    /// named rule with `base-palette: light | dark`), else the rule's palette index.
    pub base: BasePalette,
    /// The rule's `override-colors` pairs `(palette entry index, colour)`, in declaration
    /// order. Shared, so an inherited value is cheap.
    pub overrides: Arc<[(u32, Color)]>,
}

impl Default for ResolvedFontPalette {
    fn default() -> Self {
        ResolvedFontPalette {
            base: BasePalette::Index(0),
            overrides: Arc::from([]),
        }
    }
}

impl ResolvedFontPalette {
    /// `true` when this is the `normal` palette with no overrides (the palette of every text
    /// run outside a `font-palette` rule).
    pub fn is_default(&self) -> bool {
        self.base == BasePalette::Index(0) && self.overrides.is_empty()
    }
}

/// Whether a rule's `font-family` descriptor names one of the element's families (ASCII
/// case-insensitive, as family matching is).
fn rule_matches_families(rule: &FontPaletteValues, families: &[String]) -> bool {
    rule.families
        .iter()
        .any(|r| families.iter().any(|f| r.eq_ignore_ascii_case(f)))
}

/// Resolves a computed `font-palette` for an element with the named families `families` against
/// the `@font-palette-values` rules `rules` that apply to the element (in source order).
///
/// `normal` and `light`/`dark` need no rule. A named palette uses the last rule with that name
/// whose `font-family` descriptor includes one of `families`; with no such rule it falls back to
/// `normal`, as a missing named palette does in CSS Fonts 4 §7.4.
pub fn resolve(
    palette: &FontPalette,
    families: &[String],
    rules: &[FontPaletteValues],
) -> ResolvedFontPalette {
    match palette {
        FontPalette::Normal => ResolvedFontPalette::default(),
        FontPalette::Light => ResolvedFontPalette {
            base: BasePalette::Light,
            overrides: Arc::from([]),
        },
        FontPalette::Dark => ResolvedFontPalette {
            base: BasePalette::Dark,
            overrides: Arc::from([]),
        },
        FontPalette::Named(name) => rules
            .iter()
            .rev()
            .find(|r| r.name == *name && rule_matches_families(r, families))
            .map(|r| ResolvedFontPalette {
                base: r.base,
                overrides: r.overrides.as_slice().into(),
            })
            .unwrap_or_default(),
    }
}

#[derive(Clone, Debug)]
pub struct FontPaletteValues {
    pub name: Arc<str>,
    pub families: Vec<String>,
    pub base: BasePalette,
    /// Entries are in declaration order. The last occurrence of an index wins.
    pub overrides: Vec<(u32, Color)>,
    pub(crate) media: Option<usize>,
}

fn index(t: &Token) -> Option<u32> {
    match t {
        Token::Number {
            value,
            is_int: true,
        } if (0.0..=f64::from(u32::MAX)).contains(value) => Some(*value as u32),
        _ => None,
    }
}

fn overrides(mut v: &[Token]) -> Option<Vec<(u32, Color)>> {
    let mut out = Vec::new();
    loop {
        if out.len() >= MAX_OVERRIDES {
            return None;
        }
        let (first, rest) = v.split_first()?;
        let i = index(first)?;
        let (ColorValue::Color(c), n) = parse_color(rest)? else {
            return None;
        };
        out.push((i, c));
        match &rest[n..] {
            [] => return Some(out),
            [Token::Comma, tail @ ..] => v = tail,
            _ => return None,
        }
    }
}

pub(crate) fn parse(
    prelude: &[Token],
    t: &[Token],
    media: Option<usize>,
) -> Option<FontPaletteValues> {
    let [id] = trim_whitespace(prelude) else {
        return None;
    };
    let FontPalette::Named(name) = FontPalette::parse(id)? else {
        return None;
    };
    let mut rule = FontPaletteValues {
        name,
        families: Vec::new(),
        base: BasePalette::Index(0),
        overrides: Vec::new(),
        media,
    };
    let mut i = 0;
    while i < t.len() {
        if matches!(t[i], Token::Whitespace | Token::Semicolon) {
            i += 1;
            continue;
        }
        if matches!(t[i], Token::AtKeyword(_)) {
            i = skip_at_rule(t, i);
            continue;
        }
        let end = find_semicolon(t, i);
        let tokens: Vec<_> = t[i..end]
            .iter()
            .filter(|x| **x != Token::Whitespace)
            .cloned()
            .collect();
        i = end + 1;
        let [Token::Ident(prop), Token::Colon, values @ ..] = tokens.as_slice() else {
            continue;
        };
        match prop.to_ascii_lowercase().as_str() {
            "font-family" => {
                let families: Option<Vec<_>> = values
                    .split(|t| *t == Token::Comma)
                    .map(family_name)
                    .collect();
                if let Some(f) = families
                    && f.len() <= 64
                {
                    rule.families = f;
                }
            }
            "base-palette" => match values {
                [Token::Ident(s)] if s.eq_ignore_ascii_case("light") => {
                    rule.base = BasePalette::Light
                }
                [Token::Ident(s)] if s.eq_ignore_ascii_case("dark") => {
                    rule.base = BasePalette::Dark
                }
                [t] => {
                    if let Some(n) = index(t) {
                        rule.base = BasePalette::Index(n)
                    }
                }
                _ => {}
            },
            "override-colors" => {
                if let Some(colors) = overrides(values) {
                    rule.overrides = colors;
                }
            }
            _ => {}
        }
    }
    (!rule.families.is_empty()).then_some(rule)
}
