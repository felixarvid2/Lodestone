//! CSS Paged Media syntax. These rules never enter the screen rule index.
use crate::{
    Declaration,
    custom::trim_whitespace,
    parser::{find_semicolon, parse_one_declaration_with, skip_at_rule, skip_block},
    selector::Namespaces,
    tokenizer::Token,
    values::parse_length,
};

mod cssom;
pub use cssom::PageStyle;

/// At most this many page rules per sheet.
pub const MAX_PAGE_RULES: usize = 256;
const MAX_SELECTORS: usize = 256;
pub const MAX_BOXES: usize = 64;
const MAX_DECLARATIONS: usize = 1024;

/// A named or anonymous page and its pseudo-classes in source order.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PageSelector {
    pub name: Option<String>,
    pub pseudos: Vec<PagePseudo>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PagePseudo {
    First,
    Left,
    Right,
    Blank,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PageOrientation {
    Portrait,
    Landscape,
}

/// A size descriptor before units are resolved by a print layout.
#[derive(Clone, Debug, PartialEq)]
pub enum PageSize {
    Auto,
    Paper {
        name: Option<String>,
        orientation: Option<PageOrientation>,
    },
    Dimensions {
        width: PageLength,
        height: PageLength,
    },
}

#[derive(Clone, Debug, PartialEq)]
pub struct PageLength {
    pub value: f64,
    pub unit: String,
}

/// One of the sixteen margin boxes. Its declarations use the normal CSS parser.
#[derive(Clone, Debug)]
pub struct MarginBox {
    pub name: String,
    pub declarations: Vec<Declaration>,
}

/// Rotation of the laid-out page, independent of the requested paper size.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PageRotation {
    Upright,
    RotateLeft,
    RotateRight,
}

#[derive(Clone, Debug, PartialEq)]
pub enum PageBleed {
    Auto,
    Length(PageLength),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PageMarks {
    pub crop: bool,
    pub cross: bool,
}

/// Last valid value at the winning importance level in this rule.
#[derive(Clone, Debug, PartialEq)]
pub struct PageDescriptor<T> {
    pub value: T,
    pub important: bool,
}

fn assign<T>(field: &mut Option<PageDescriptor<T>>, value: T, important: bool) {
    if important || !field.as_ref().is_some_and(|d| d.important) {
        *field = Some(PageDescriptor { value, important });
    }
}

fn marks(t: &[Token]) -> Option<PageMarks> {
    if t.is_empty() || t.len() > 2 {
        return None;
    }
    let mut m = PageMarks {
        crop: false,
        cross: false,
    };
    for token in t {
        let Token::Ident(s) = token else { return None };
        match s.to_ascii_lowercase().as_str() {
            "crop" if !m.crop => m.crop = true,
            "cross" if !m.cross => m.cross = true,
            "none" if t.len() == 1 => {}
            _ => return None,
        }
    }
    Some(m)
}

#[derive(Clone, Debug)]
pub struct PageRule {
    /// An empty list selects every page.
    pub selectors: Vec<PageSelector>,
    pub size: Option<PageSize>,
    pub size_important: bool,
    pub orientation: Option<PageDescriptor<PageRotation>>,
    pub bleed: Option<PageDescriptor<PageBleed>>,
    pub marks: Option<PageDescriptor<PageMarks>>,
    /// Margin longhands, including expanded shorthands, in source order.
    pub margins: Vec<Declaration>,
    pub boxes: Vec<MarginBox>,
    pub(crate) media: Option<usize>,
}

fn selector(tokens: &[Token]) -> Option<PageSelector> {
    let mut tokens = trim_whitespace(tokens);
    if tokens.is_empty() {
        return None;
    }
    let mut name = None;
    if let [Token::Ident(id), tail @ ..] = tokens {
        if matches!(
            id.to_ascii_lowercase().as_str(),
            "auto" | "default" | "inherit" | "unset" | "initial" | "revert" | "revert-layer"
        ) {
            return None;
        }
        name = Some(id.clone());
        tokens = tail;
    }
    let mut pseudos = Vec::new();
    while let [Token::Colon, Token::Ident(id), tail @ ..] = tokens {
        pseudos.push(match id.to_ascii_lowercase().as_str() {
            "first" => PagePseudo::First,
            "left" => PagePseudo::Left,
            "right" => PagePseudo::Right,
            "blank" => PagePseudo::Blank,
            _ => return None,
        });
        tokens = tail;
    }
    tokens.is_empty().then_some(PageSelector { name, pseudos })
}

fn length(t: &Token) -> Option<PageLength> {
    parse_length(t)?;
    match t {
        Token::Dimension { value, unit, .. } if *value >= 0.0 => Some(PageLength {
            value: *value,
            unit: unit.to_ascii_lowercase(),
        }),
        Token::Number { value, .. } if *value == 0.0 => Some(PageLength {
            value: 0.0,
            unit: "px".into(),
        }),
        _ => None,
    }
}

fn size(t: &[Token]) -> Option<PageSize> {
    if t.is_empty() || t.len() > 2 {
        return None;
    }
    if let Some(width) = length(&t[0]) {
        let height = if t.len() == 1 {
            width.clone()
        } else {
            length(&t[1])?
        };
        return Some(PageSize::Dimensions { width, height });
    }
    let mut name = None;
    let mut orientation = None;
    for tok in t {
        let Token::Ident(id) = tok else { return None };
        let lower = id.to_ascii_lowercase();
        match lower.as_str() {
            "auto" if t.len() == 1 => return Some(PageSize::Auto),
            "landscape" if orientation.is_none() => orientation = Some(PageOrientation::Landscape),
            "portrait" if orientation.is_none() => orientation = Some(PageOrientation::Portrait),
            "a5" | "a4" | "a3" | "b5" | "b4" | "jis-b5" | "jis-b4" | "letter" | "legal"
            | "ledger"
                if name.is_none() =>
            {
                name = Some(lower)
            }
            _ => return None,
        }
    }
    Some(PageSize::Paper { name, orientation })
}

pub fn margin_box(name: &str) -> bool {
    matches!(
        name,
        "top-left-corner"
            | "top-left"
            | "top-center"
            | "top-right"
            | "top-right-corner"
            | "bottom-left-corner"
            | "bottom-left"
            | "bottom-center"
            | "bottom-right"
            | "bottom-right-corner"
            | "left-top"
            | "left-middle"
            | "left-bottom"
            | "right-top"
            | "right-middle"
            | "right-bottom"
    )
}

fn declarations(t: &[Token], d: &mut Vec<String>, ns: &Namespaces) -> Vec<Declaration> {
    let mut out = Vec::new();
    let mut i = 0;
    while i < t.len() && out.len() < MAX_DECLARATIONS {
        match &t[i] {
            Token::Whitespace | Token::Semicolon => i += 1,
            Token::AtKeyword(_) => i = skip_at_rule(t, i),
            _ => {
                let end = find_semicolon(t, i);
                parse_one_declaration_with(&t[i..end], d, &mut out, ns);
                i = end + 1;
            }
        }
    }
    out
}

pub(crate) fn parse(
    prelude: &[Token],
    t: &[Token],
    media: Option<usize>,
    ns: &Namespaces,
    d: &mut Vec<String>,
) -> Option<PageRule> {
    let mut selectors = Vec::new();
    if !trim_whitespace(prelude).is_empty() {
        for s in prelude.split(|t| *t == Token::Comma) {
            if selectors.len() >= MAX_SELECTORS {
                return None;
            }
            selectors.push(selector(s)?);
        }
    }
    let mut rule = PageRule {
        selectors,
        size: None,
        size_important: false,
        orientation: None,
        bleed: None,
        marks: None,
        margins: Vec::new(),
        boxes: Vec::new(),
        media,
    };
    let mut i = 0;
    while i < t.len() {
        match &t[i] {
            Token::Whitespace | Token::Semicolon => i += 1,
            Token::AtKeyword(name) => {
                let name = name.to_ascii_lowercase();
                let mut j = i + 1;
                while t.get(j) == Some(&Token::Whitespace) {
                    j += 1
                }
                if margin_box(&name)
                    && t.get(j) == Some(&Token::LBrace)
                    && rule.boxes.len() < MAX_BOXES
                {
                    let (end, closed) = skip_block(t, j);
                    rule.boxes.push(MarginBox {
                        name,
                        declarations: declarations(&t[j + 1..end - usize::from(closed)], d, ns),
                    });
                    i = end;
                } else {
                    i = skip_at_rule(t, i)
                }
            }
            tok => {
                let end = find_semicolon(t, i);
                let decl = &t[i..end];
                i = end + 1;
                let Token::Ident(name) = tok else { continue };
                match name.to_ascii_lowercase().as_str() {
                    prop @ ("size" | "bleed" | "marks" | "page-orientation") => {
                        let v: Vec<_> = decl[1..]
                            .iter()
                            .filter(|t| **t != Token::Whitespace)
                            .cloned()
                            .collect();
                        let [Token::Colon, rest @ ..] = v.as_slice() else {
                            continue;
                        };
                        let important = matches!(rest,[..,Token::Delim('!'),Token::Ident(s)] if s.eq_ignore_ascii_case("important"));
                        let tokens = &rest[..rest.len() - 2 * usize::from(important)];
                        let parsed = match prop {
                            "size" => size(tokens).map(|sz| {
                                if important || !rule.size_important {
                                    rule.size = Some(sz);
                                    rule.size_important = important;
                                }
                            }),
                            "marks" => marks(tokens).map(|m| assign(&mut rule.marks, m, important)),
                            "bleed" => match tokens {
                                [Token::Ident(id)] if id.eq_ignore_ascii_case("auto") => {
                                    Some(PageBleed::Auto)
                                }
                                [one] => length(one).map(PageBleed::Length),
                                _ => None,
                            }
                            .map(|b| assign(&mut rule.bleed, b, important)),
                            _ => match tokens {
                                [Token::Ident(id)] => match id.to_ascii_lowercase().as_str() {
                                    "upright" => Some(PageRotation::Upright),
                                    "rotate-left" => Some(PageRotation::RotateLeft),
                                    "rotate-right" => Some(PageRotation::RotateRight),
                                    _ => None,
                                },
                                _ => None,
                            }
                            .map(|o| assign(&mut rule.orientation, o, important)),
                        };
                        if parsed.is_none() {
                            d.push(format!("invalid @page {prop}"));
                        }
                    }
                    "margin" | "margin-top" | "margin-right" | "margin-bottom" | "margin-left"
                        if rule.margins.len() < MAX_DECLARATIONS =>
                    {
                        parse_one_declaration_with(decl, d, &mut rule.margins, ns)
                    }
                    _ => {}
                }
            }
        }
    }
    Some(rule)
}

/// CSSOM accepts the same page selectors and margin names as the
/// print metadata parser. A margin box cannot take a prelude.
pub fn page_prelude(source: &str, margin: bool) -> bool {
    let t = crate::tokenizer::tokenize(source);
    let [Token::AtKeyword(at), tail @ ..] = t.as_slice() else {
        return false;
    };
    if margin {
        return margin_box(&at.to_ascii_lowercase()) && trim_whitespace(tail).is_empty();
    }
    at.eq_ignore_ascii_case("page")
        && parse(tail, &[], None, &Namespaces::default(), &mut Vec::new()).is_some()
}
