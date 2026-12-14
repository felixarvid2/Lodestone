//! CSS Fonts 4 palette selection and named palettes. Glyph rasterization
//! currently has no COLR layer renderer.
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
