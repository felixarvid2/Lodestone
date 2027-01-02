//! CSS typed `attr()` (CSS Values and Units Level 5 §8.7): syntax, attribute types and the
//! conversion of an attribute's text into CSS tokens.
//!
//! # Model
//!
//! - `attr( <attr-name> <attr-type>? [, <fallback>]? )` is a substitution function like
//!   `var()` and `env()`, substituted at computed-value time against the attributes of the
//!   element the style applies to (the originating element for pseudo-elements). It works in
//!   any property and in custom properties, inside `calc()` and inside `var()`, `env()` and
//!   `attr()` fallbacks. In `content` the untyped `attr(name)` of CSS Generated Content keeps
//!   its own handling; typed forms and fallbacks use computed substitution.
//! - `<attr-name>` is `[ns|]?attr`, `*|attr` or `|attr` with no whitespace inside: `ns` is a
//!   prefix declared by the stylesheet's `@namespace` rules (resolved at parse time through
//!   the same map as selectors), `*` matches any namespaced attribute (not one in no
//!   namespace, so `attr(*|bar type(*))` stays missing for a plain HTML attribute), and `|` or
//!   no prefix matches attributes in no namespace. An undeclared prefix makes the attribute
//!   missing (the fallback applies).
//!   Local names match ASCII case-insensitively (as in attribute selectors).
//! - `<attr-type>` is omitted or `raw-string` (the attribute's literal value becomes a CSS
//!   `<string>`), `number` (a `<number>` token), a `<attr-unit>` (a number with that unit, or
//!   `%`; an unknown unit fails), or `type(<syntax>)`: `*`, a keyword identifier, or `|`
//!   alternatives of `<length>`, `<number>`, `<integer>`, `<percentage>`, `<length-percentage>`,
//!   `<color>`, `<angle>`, `<time>`, `<resolution>`, `<custom-ident>`, `<string>`, `<url>` and
//!   the engine's URL-free `<image>` forms. The matched attribute tokens are substituted as
//!   they are, so units resolve in the property's own context (`em`, `%`, ...). Multipliers
//!   (`+`, `#`) work on the alternatives; other syntax components fail and the fallback
//!   applies. A `<url>`
//!   accepts the same `url(...)` forms as `@property` (no modifiers, at most
//!   [`crate::background::MAX_URL_LEN`] bytes) and, like any `attr()` value, is tainted: using
//!   it as a URL makes the declaration invalid at computed-value time.
//! - A missing attribute or a value that does not parse as the type uses the fallback (a
//!   `<declaration-value>`, substituted with the usual rules). With no fallback the declaration
//!   is invalid at computed-value time, except `attr(name)` with no type, which gives an empty
//!   string.
//! - Attribute values are plain text: CSS inside them is not substituted (no nested `var()`,
//!   `env()` or `attr()`).
//! - Security (CSS Values 5 §8.7.2): every token an `attr()` contributes is tainted; using a
//!   tainted value as or in a `<url>` (a `url` token, or a string inside `url()`, `image()`,
//!   `image-set()`, `-webkit-image-set()`, `src()`, `cross-fade()` or `element()`) makes the
//!   declaration invalid at computed-value time. Taint follows values through custom properties
//!   (inherited ones too) and registered properties.
//! - Caps: attribute values longer than [`MAX_ATTR_VALUE_BYTES`] fail (the fallback applies);
//!   token count and budgets are those of `var()`; substitution nesting shares
//!   [`crate::custom::MAX_VAR_NESTING`] with `var()` and `env()`.
//!
//! # Not supported
//!
//! - `<url>` modifiers (`cross-origin`), and URL-taking image functions other than the
//!   URL-free `<image>` forms (an image alternative rejects any tainted URL).
//! - Substitution inside attribute values (see above).
//! - Typed `attr()` in `@property` `initial-value` (the rule is dropped).

use std::sync::Arc;

use crate::selector::{Namespaces, NsConstraint};
use crate::tokenizer::Token;

/// Longest attribute value (in bytes) that `attr()` reads. Longer values fail the type parse,
/// so the fallback applies.
pub(crate) const MAX_ATTR_VALUE_BYTES: usize = 65_536;

/// The `<attr-type>` of an `attr()` function.
#[derive(Clone, Debug, PartialEq)]
pub(crate) enum AttrType {
    /// No `<attr-type>` given: a CSS string; a missing attribute gives an empty string.
    Omitted,
    /// `raw-string`: a CSS string; a missing attribute is the guaranteed-invalid value.
    RawString,
    /// `number`: a `<number>` token.
    Number,
    /// `<attr-unit>`: the lowercased unit name, or `%`.
    Unit(Arc<str>),
    /// `type(<syntax>)`.
    Syntax(AttrSyntax),
}

/// The `<syntax>` of `type(...)`.
#[derive(Clone, Debug, PartialEq)]
pub(crate) enum AttrSyntax {
    /// `*`: any valid token sequence.
    Universal,
    /// `|`-separated alternatives; the first match is used.
    Alts(Vec<AttrAlt>),
    /// Invalid, `<url>` or an unsupported component: parsing always fails (the fallback applies).
    Never,
}

/// One alternative of a `type(<syntax>)` argument.
#[derive(Clone, Debug, PartialEq)]
pub(crate) enum AttrAlt {
    Image,
    Transform,
    TransformList,
    List {
        item: Box<AttrAlt>,
        comma: bool,
    },
    Length,
    Number,
    Integer,
    Percentage,
    LengthPercentage,
    Color,
    Angle,
    Time,
    Resolution,
    CustomIdent,
    String,
    Url,
    /// A literal keyword, matched ASCII case-insensitively.
    Keyword(Arc<str>),
}

/// The header of an `attr()` call (see [`parse_attr_header`]).
pub(crate) struct AttrHeader {
    pub(crate) name: Arc<str>,
    /// The attribute's namespace. `None` when the prefix is not declared in the stylesheet:
    /// the attribute is then treated as missing (CSS Values 5 §8.7.1's failure path).
    pub(crate) namespace: Option<NsConstraint>,
    pub(crate) ty: AttrType,
    /// Whether a comma follows: the fallback `<declaration-value>` starts after it.
    pub(crate) has_fallback: bool,
    /// Index just past the comma, the `)` or the end of the input.
    pub(crate) next: usize,
}

fn is_css_ws(c: char) -> bool {
    matches!(c, ' ' | '\t' | '\n' | '\r' | '\x0C')
}

fn is_reserved(lower: &str) -> bool {
    matches!(
        lower,
        "initial" | "inherit" | "unset" | "default" | "revert" | "revert-layer"
    )
}

/// Parses the header of an `attr()` call at `toks[i]` (a `Function` token named `attr`):
/// `<attr-name> <attr-type>?` followed by `,` or `)`. The fallback itself is not consumed.
/// Namespace prefixes resolve through `ns` (the stylesheet's `@namespace` map).
pub(crate) fn parse_attr_header(
    toks: &[Token],
    i: usize,
    ns: &Namespaces,
) -> Result<AttrHeader, String> {
    let mut j = i + 1;
    while toks.get(j) == Some(&Token::Whitespace) {
        j += 1;
    }
    // `<attr-name>` has no whitespace between its components.
    let namespace = match toks.get(j) {
        Some(Token::Delim('|')) => {
            j += 1;
            Some(NsConstraint::None)
        }
        Some(Token::Delim('*')) if toks.get(j + 1) == Some(&Token::Delim('|')) => {
            j += 2;
            Some(NsConstraint::Any)
        }
        Some(Token::Ident(prefix)) if toks.get(j + 1) == Some(&Token::Delim('|')) => {
            let resolved = ns.prefixed(prefix.as_str()).ok();
            j += 2;
            resolved
        }
        Some(Token::Ident(_)) => Some(NsConstraint::None),
        _ => return Err("`attr()` needs an attribute name".into()),
    };
    let name: Arc<str> = match toks.get(j) {
        Some(Token::Ident(n)) => Arc::from(n.as_str()),
        _ => return Err("`attr()` needs an attribute name".into()),
    };
    j += 1;
    while toks.get(j) == Some(&Token::Whitespace) {
        j += 1;
    }
    let ty = match toks.get(j) {
        None | Some(Token::RParen) | Some(Token::Comma) => AttrType::Omitted,
        Some(Token::Function(f)) if f.eq_ignore_ascii_case("type") => {
            let (end, closed) = crate::parser::skip_block(toks, j);
            if !closed || end > toks.len() {
                return Err("`attr()`: unclosed `type()`".into());
            }
            let inner = &toks[j + 1..end - 1];
            j = end;
            AttrType::Syntax(parse_type_syntax(inner))
        }
        Some(Token::Ident(k)) => {
            let lower = k.to_ascii_lowercase();
            j += 1;
            match lower.as_str() {
                "raw-string" => AttrType::RawString,
                "number" => AttrType::Number,
                _ if is_reserved(&lower) => {
                    return Err("`attr()`: expected a type, `,` or `)`".into());
                }
                _ => AttrType::Unit(Arc::from(lower.as_str())),
            }
        }
        Some(Token::Delim('%')) => {
            j += 1;
            AttrType::Unit(Arc::from("%"))
        }
        Some(_) => return Err("`attr()`: expected a type, `,` or `)`".into()),
    };
    while toks.get(j) == Some(&Token::Whitespace) {
        j += 1;
    }
    match toks.get(j) {
        None => Ok(AttrHeader {
            name,
            namespace,
            ty,
            has_fallback: false,
            next: toks.len(),
        }),
        Some(Token::RParen) => Ok(AttrHeader {
            name,
            namespace,
            ty,
            has_fallback: false,
            next: j + 1,
        }),
        Some(Token::Comma) => Ok(AttrHeader {
            name,
            namespace,
            ty,
            has_fallback: true,
            next: j + 1,
        }),
        Some(_) => {
            Err("`attr()`: expected `,` or `)` after the attribute name and its type".into())
        }
    }
}

/// Parses the tokens inside `type( ... )` as a `<syntax>` (see the module documentation).
pub(crate) fn parse_type_syntax(toks: &[Token]) -> AttrSyntax {
    let toks = trim_ws(toks);
    if toks.is_empty() {
        return AttrSyntax::Never;
    }
    if let [Token::Delim('*')] = toks {
        return AttrSyntax::Universal;
    }
    let mut alts = Vec::new();
    let mut i = 0;
    loop {
        let start = i;
        while i < toks.len() && toks[i] != Token::Delim('|') {
            i += 1;
        }
        match parse_alt(trim_ws(&toks[start..i])) {
            Some(a) => alts.push(a),
            None => return AttrSyntax::Never,
        }
        if i >= toks.len() {
            break;
        }
        i += 1;
        if i >= toks.len() {
            return AttrSyntax::Never;
        }
    }
    AttrSyntax::Alts(alts)
}

fn parse_alt(part: &[Token]) -> Option<AttrAlt> {
    if let [base @ .., Token::Delim(op @ ('+' | '#'))] = part {
        let item = parse_atom(base)?;
        return Some(AttrAlt::List {
            item: Box::new(item),
            comma: *op == '#',
        });
    }
    parse_atom(part)
}

fn parse_atom(part: &[Token]) -> Option<AttrAlt> {
    match part {
        [Token::Delim('<'), Token::Ident(name), Token::Delim('>')] => {
            match name.to_ascii_lowercase().as_str() {
                "image" => Some(AttrAlt::Image),
                "transform-function" => Some(AttrAlt::Transform),
                "transform-list" => Some(AttrAlt::TransformList),
                "length" => Some(AttrAlt::Length),
                "number" => Some(AttrAlt::Number),
                "integer" => Some(AttrAlt::Integer),
                "percentage" => Some(AttrAlt::Percentage),
                "length-percentage" => Some(AttrAlt::LengthPercentage),
                "color" => Some(AttrAlt::Color),
                "angle" => Some(AttrAlt::Angle),
                "time" => Some(AttrAlt::Time),
                "resolution" => Some(AttrAlt::Resolution),
                "custom-ident" => Some(AttrAlt::CustomIdent),
                "string" => Some(AttrAlt::String),
                "url" => Some(AttrAlt::Url),
                _ => None,
            }
        }
        [Token::Ident(k)] => Some(AttrAlt::Keyword(Arc::from(k.as_str()))),
        _ => None,
    }
}

fn trim_ws(mut toks: &[Token]) -> &[Token] {
    while let [Token::Whitespace, rest @ ..] = toks {
        toks = rest;
    }
    while let [rest @ .., Token::Whitespace] = toks {
        toks = rest;
    }
    toks
}

/// True when `unit` (lowercase) is a unit the property parsers know.
fn is_unit(unit: &str) -> bool {
    matches!(
        unit,
        "px" | "em"
            | "rem"
            | "vw"
            | "vh"
            | "vmin"
            | "vmax"
            | "vi"
            | "vb"
            | "svw"
            | "svh"
            | "svi"
            | "svb"
            | "svmin"
            | "svmax"
            | "lvw"
            | "lvh"
            | "lvi"
            | "lvb"
            | "lvmin"
            | "lvmax"
            | "dvw"
            | "dvh"
            | "dvi"
            | "dvb"
            | "dvmin"
            | "dvmax"
            | "cqw"
            | "cqi"
            | "cqh"
            | "cqb"
            | "cqmin"
            | "cqmax"
            | "ch"
            | "ex"
            | "lh"
            | "rlh"
            | "pt"
            | "pc"
            | "in"
            | "cm"
            | "mm"
            | "q"
            | "deg"
            | "rad"
            | "grad"
            | "turn"
            | "s"
            | "ms"
            | "dpi"
            | "dpcm"
            | "dppx"
            | "x"
    )
}

pub(crate) fn is_math(name: &str) -> bool {
    matches!(
        name.to_ascii_lowercase().as_str(),
        "calc" | "min" | "max" | "clamp" | "round" | "mod" | "rem" | "abs" | "sign"
    )
}

/// Splits CSS text into tokens with the leading and trailing whitespace removed. `None` for
/// empty text, text that is too long, or a bad string or URL.
fn value_tokens(text: &str) -> Option<Vec<Token>> {
    if text.len() > MAX_ATTR_VALUE_BYTES {
        return None;
    }
    let toks = crate::tokenizer::tokenize(text);
    let start = toks.iter().position(|t| *t != Token::Whitespace)?;
    let end = toks.iter().rposition(|t| *t != Token::Whitespace)? + 1;
    let toks = toks[start..end].to_vec();
    if toks
        .iter()
        .any(|t| matches!(t, Token::BadString | Token::BadUrl))
    {
        return None;
    }
    Some(toks)
}

/// The attribute's value as a single `<number-token>` after trimming ASCII whitespace.
fn number_token(text: &str) -> Option<(f64, bool)> {
    let trimmed = text.trim_matches(is_css_ws);
    if trimmed.is_empty() {
        return None;
    }
    let toks: Vec<Token> = crate::tokenizer::tokenize(trimmed)
        .into_iter()
        .filter(|t| *t != Token::Whitespace)
        .collect();
    match toks.as_slice() {
        [Token::Number { value, is_int }] if value.is_finite() => Some((*value, *is_int)),
        _ => None,
    }
}

/// The tokens the attribute value `text` gives for type `ty`, or `None` when it does not parse
/// as that type (the fallback applies).
pub(crate) fn attr_value_tokens(text: &str, ty: &AttrType) -> Option<Vec<Token>> {
    if text.len() > MAX_ATTR_VALUE_BYTES {
        return None;
    }
    match ty {
        AttrType::Omitted | AttrType::RawString => Some(vec![Token::String(text.to_string())]),
        AttrType::Number => {
            let (value, is_int) = number_token(text)?;
            Some(vec![Token::Number { value, is_int }])
        }
        AttrType::Unit(unit) => {
            let (value, _) = number_token(text)?;
            if &**unit == "%" {
                Some(vec![Token::Percentage(value)])
            } else if is_unit(unit) {
                Some(vec![Token::Dimension {
                    value,
                    is_int: false,
                    unit: unit.to_string(),
                }])
            } else {
                None
            }
        }
        AttrType::Syntax(syn) => syntax_tokens(text, syn),
    }
}

fn syntax_tokens(text: &str, syn: &AttrSyntax) -> Option<Vec<Token>> {
    if matches!(syn, AttrSyntax::Never) {
        return None;
    }
    let toks = value_tokens(text)?;
    if !balanced(&toks) {
        return None;
    }
    let stripped: Vec<Token> = toks
        .iter()
        .filter(|t| **t != Token::Whitespace)
        .cloned()
        .collect();
    match syn {
        AttrSyntax::Never => None,
        AttrSyntax::Universal => (!stripped.is_empty()).then_some(toks),
        AttrSyntax::Alts(alts) => alts
            .iter()
            .any(|a| match a {
                AttrAlt::List { item, comma } => matches_list(item, &toks, *comma),
                _ => alt_matches(a, &stripped),
            })
            .then_some(toks),
    }
}

/// True when the brackets, parentheses and functions of `toks` nest and close correctly.
fn balanced(toks: &[Token]) -> bool {
    let mut stack: Vec<u8> = Vec::new();
    for t in toks {
        match t {
            Token::Function(_) | Token::LParen => stack.push(b')'),
            Token::LBracket => stack.push(b']'),
            Token::LBrace => stack.push(b'}'),
            Token::RParen | Token::RBracket | Token::RBrace => {
                let c = match t {
                    Token::RParen => b')',
                    Token::RBracket => b']',
                    _ => b'}',
                };
                if stack.pop() != Some(c) {
                    return false;
                }
            }
            _ => {}
        }
    }
    stack.is_empty()
}

/// Split only at the top level, preserving commas and spaces nested in
/// color, gradient, transform and math functions. No nested multipliers.
fn matches_list(item: &AttrAlt, tokens: &[Token], comma: bool) -> bool {
    let mut group = Vec::new();
    let mut depth = 0usize;
    for t in trim_ws(tokens) {
        if depth == 0
            && (if comma {
                *t == Token::Comma
            } else {
                *t == Token::Whitespace
            })
        {
            if group.is_empty() || !alt_matches(item, &group) {
                return false;
            }
            group.clear();
            continue;
        }
        if crate::parser::opens_block(t) {
            depth += 1;
        }
        if matches!(t, Token::RParen | Token::RBrace | Token::RBracket) {
            depth = depth.saturating_sub(1);
        }
        if *t != Token::Whitespace {
            group.push(t.clone());
        }
    }
    !group.is_empty() && alt_matches(item, &group)
}

fn alt_matches(alt: &AttrAlt, toks: &[Token]) -> bool {
    match alt {
        AttrAlt::List { .. } => false,
        AttrAlt::Transform | AttrAlt::TransformList => crate::transform::parse_transform(toks)
            .is_some_and(|v| !v.is_empty() && (v.len() == 1 || *alt == AttrAlt::TransformList)),
        AttrAlt::Image => {
            !has_tainted_url(toks, &vec![true; toks.len()])
                && crate::background::parse_bg_image(toks)
                    .is_some_and(|v| matches!(v.as_slice(), [Some(_)]))
        }
        AttrAlt::Length => crate::values::parse_length_only(toks, true).is_some(),
        AttrAlt::LengthPercentage => crate::values::parse_lp(toks, true).is_some(),
        AttrAlt::Percentage => matches!(
            crate::values::parse_lp(toks, true),
            Some(crate::values::Lp::Percent(_))
        ),
        AttrAlt::Number => match toks {
            [Token::Number { .. }] => true,
            [Token::Function(f), ..] if is_math(f) => {
                crate::values::parse_calc_number(toks).is_some()
            }
            _ => false,
        },
        AttrAlt::Integer => matches!(
            toks,
            [Token::Number {
                is_int: true,
                value,
                ..
            }] if value.is_finite()
        ),
        AttrAlt::Color => crate::values::parse_single_color(toks).is_some(),
        AttrAlt::Angle => unit_or_zero(toks, &["deg", "rad", "grad", "turn"]),
        AttrAlt::Time => unit_or_zero(toks, &["s", "ms"]),
        AttrAlt::Resolution => match toks {
            [Token::Dimension { value, unit, .. }] => {
                *value > 0.0
                    && value.is_finite()
                    && matches!(
                        unit.to_ascii_lowercase().as_str(),
                        "dpi" | "dpcm" | "dppx" | "x"
                    )
            }
            _ => false,
        },
        AttrAlt::CustomIdent => {
            matches!(toks, [Token::Ident(s)] if !is_reserved(&s.to_ascii_lowercase()))
        }
        AttrAlt::String => matches!(toks, [Token::String(_)]),
        AttrAlt::Url => crate::registered::url_value(toks)
            .is_some_and(|u| u.len() <= crate::background::MAX_URL_LEN),
        AttrAlt::Keyword(k) => matches!(toks, [Token::Ident(s)] if s.eq_ignore_ascii_case(k)),
    }
}

fn unit_or_zero(toks: &[Token], units: &[&str]) -> bool {
    match toks {
        [Token::Dimension { value, unit, .. }] => {
            value.is_finite() && units.iter().any(|u| unit.eq_ignore_ascii_case(u))
        }
        [Token::Number { value, .. }] => *value == 0.0,
        _ => false,
    }
}

/// Functions whose arguments can become a `<url>` (CSS Values 5 §8.7.2).
fn is_url_function(name: &str) -> bool {
    matches!(
        name.to_ascii_lowercase().as_str(),
        "url" | "src" | "image" | "image-set" | "-webkit-image-set" | "cross-fade" | "element"
    )
}

/// True when a tainted token of `tokens` (parallel to `tainted`) is used as or in a `<url>`:
/// a `url` token itself, a URL-taking function, or a string inside a URL-taking function.
pub(crate) fn has_tainted_url(tokens: &[Token], tainted: &[bool]) -> bool {
    let mut stack: Vec<bool> = Vec::new();
    for (i, t) in tokens.iter().enumerate() {
        let tainted_here = tainted.get(i).copied().unwrap_or(false);
        match t {
            Token::Function(name) => {
                let url = is_url_function(name);
                if tainted_here && url {
                    return true;
                }
                stack.push(url);
            }
            Token::LParen | Token::LBracket | Token::LBrace => stack.push(false),
            Token::RParen | Token::RBracket | Token::RBrace => {
                stack.pop();
            }
            _ if tainted_here => match t {
                Token::Url(_) | Token::BadUrl => return true,
                Token::String(_) if stack.iter().any(|&b| b) => return true,
                _ => {}
            },
            _ => {}
        }
    }
    false
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tokenizer::tokenize;

    fn header_with(src: &str, ns: &Namespaces) -> Result<AttrHeader, String> {
        let toks = tokenize(src);
        let i = toks
            .iter()
            .position(|t| matches!(t, Token::Function(n) if n.eq_ignore_ascii_case("attr")))
            .unwrap();
        parse_attr_header(&toks, i, ns)
    }

    fn header(src: &str) -> Result<AttrHeader, String> {
        header_with(src, &Namespaces::default())
    }

    fn declared() -> Namespaces {
        let mut ns = Namespaces::default();
        ns.declare(Some("p"), "urn:p").unwrap();
        ns.declare(Some("q"), "urn:q").unwrap();
        ns
    }

    #[test]
    fn header_grammar() {
        let h = header("attr(data-w px)").unwrap();
        assert_eq!(&*h.name, "data-w");
        assert_eq!(h.ty, AttrType::Unit(Arc::from("px")));
        assert!(!h.has_fallback);

        let h = header("attr(w, 1px)").unwrap();
        assert_eq!(h.ty, AttrType::Omitted);
        assert!(h.has_fallback);

        let h = header("attr(x raw-string)").unwrap();
        assert_eq!(h.ty, AttrType::RawString);

        let h = header("attr(x NUMBER)").unwrap();
        assert_eq!(h.ty, AttrType::Number);

        let h = header("attr(x %)").unwrap();
        assert_eq!(h.ty, AttrType::Unit(Arc::from("%")));

        let h = header("attr(x PX)").unwrap();
        assert_eq!(h.ty, AttrType::Unit(Arc::from("px")));

        let h = header("attr(x type(<length> | <percentage>), 3px)").unwrap();
        assert_eq!(
            h.ty,
            AttrType::Syntax(AttrSyntax::Alts(vec![AttrAlt::Length, AttrAlt::Percentage]))
        );
        assert!(h.has_fallback);

        let h = header("attr(x type(*))").unwrap();
        assert_eq!(h.ty, AttrType::Syntax(AttrSyntax::Universal));

        let h = header("attr(x type(<url>))").unwrap();
        assert_eq!(h.ty, AttrType::Syntax(AttrSyntax::Alts(vec![AttrAlt::Url])));
        for src in [
            "attr(x type())",
            "attr(x type(<length> |))",
            "attr(x type(<bogus>))",
            "attr(x type(<length> # <color>))",
        ] {
            let h = header(src).unwrap();
            assert_eq!(h.ty, AttrType::Syntax(AttrSyntax::Never), "{src}");
        }
        // A single keyword alternative and a universal syntax are valid.
        let h = header("attr(x type(auto))").unwrap();
        assert_eq!(
            h.ty,
            AttrType::Syntax(AttrSyntax::Alts(vec![AttrAlt::Keyword(Arc::from("auto"))]))
        );
    }

    #[test]
    fn header_errors() {
        for bad in [
            "attr()",
            "attr(1px)",
            "attr(x px y)",
            "attr(x inherit)",
            "attr(x initial)",
            "attr(x default)",
            "attr(|)",
            "attr(*|)",
            "attr(p|)",
            "attr(p||x)",
            "attr(p|* type(*))",
            "attr(*|* type(*))",
            "attr(p |x)",
            "attr(p| x)",
            "attr(* |x)",
            "attr(*| x)",
            "attr(x type(<length>) y)",
            "attr(x 2)",
            "attr(x \"y\")",
        ] {
            assert!(header(bad).is_err(), "{bad}");
        }
        // Unclosed at the end of the input: no fallback, closed implicitly.
        let h = header("attr(x px").unwrap();
        assert_eq!(h.ty, AttrType::Unit(Arc::from("px")));
        assert!(!h.has_fallback);
    }

    #[test]
    fn header_namespaces() {
        let ns = declared();
        let h = header_with("attr(p|x px)", &ns).unwrap();
        assert_eq!(&*h.name, "x");
        assert_eq!(h.namespace, Some(NsConstraint::Uri(Arc::from("urn:p"))));
        assert_eq!(h.ty, AttrType::Unit(Arc::from("px")));
        let h = header_with("attr(q|x)", &ns).unwrap();
        assert_eq!(h.namespace, Some(NsConstraint::Uri(Arc::from("urn:q"))));
        assert_eq!(h.ty, AttrType::Omitted);
        let h = header_with("attr(*|x px)", &ns).unwrap();
        assert_eq!(h.namespace, Some(NsConstraint::Any));
        assert_eq!(&*h.name, "x");
        let h = header_with("attr(|x px)", &ns).unwrap();
        assert_eq!(h.namespace, Some(NsConstraint::None));
        let h = header_with("attr(x px)", &ns).unwrap();
        assert_eq!(h.namespace, Some(NsConstraint::None));
        // Prefixes are case-sensitive, and an undeclared prefix still parses as a header whose
        // attribute lookup fails (so the fallback applies).
        let h = header_with("attr(P|x)", &ns).unwrap();
        assert_eq!(h.namespace, None);
        let h = header_with("attr(missing|x px, 3px)", &ns).unwrap();
        assert_eq!(h.namespace, None);
        assert!(h.has_fallback);
        // No whitespace is allowed inside the name, and the type still follows it.
        let h = header_with("attr(p|x type(<length>), 1px)", &ns).unwrap();
        assert_eq!(h.namespace, Some(NsConstraint::Uri(Arc::from("urn:p"))));
        assert!(h.has_fallback);
    }

    #[test]
    fn units_and_numbers() {
        let px = AttrType::Unit(Arc::from("px"));
        assert_eq!(
            attr_value_tokens(" 12 ", &px),
            Some(vec![Token::Dimension {
                value: 12.0,
                is_int: false,
                unit: "px".into()
            }])
        );
        assert_eq!(
            attr_value_tokens("1.5e2", &AttrType::Unit(Arc::from("%"))),
            Some(vec![Token::Percentage(150.0)])
        );
        assert_eq!(
            attr_value_tokens(" 7 ", &AttrType::Number),
            Some(vec![Token::Number {
                value: 7.0,
                is_int: true
            }])
        );
        for bad in ["", "12px", "12 13", "abc", "calc(1 + 2)", "1,5"] {
            assert_eq!(attr_value_tokens(bad, &px), None, "{bad}");
            assert_eq!(attr_value_tokens(bad, &AttrType::Number), None, "{bad}");
        }
        // An unknown unit fails: the fallback applies.
        assert_eq!(
            attr_value_tokens("12", &AttrType::Unit(Arc::from("bogus"))),
            None
        );
        assert!(attr_value_tokens("12", &AttrType::Unit(Arc::from("rem"))).is_some());
    }

    #[test]
    fn typed_values() {
        let syn = |src: &str| match header(&format!("attr(x {src})")).unwrap().ty {
            AttrType::Syntax(s) => s,
            _ => panic!("not a type()"),
        };
        assert!(attr_value_tokens("2em", &AttrType::Syntax(syn("type(<length>)"))).is_some());
        assert!(attr_value_tokens("50%", &AttrType::Syntax(syn("type(<length>)"))).is_none());
        assert!(
            attr_value_tokens("calc(1px + 2em)", &AttrType::Syntax(syn("type(<length>)")))
                .is_some()
        );
        assert!(attr_value_tokens("50%", &AttrType::Syntax(syn("type(<percentage>)"))).is_some());
        assert!(
            attr_value_tokens(
                "50%",
                &AttrType::Syntax(syn("type(<length> | <percentage>)"))
            )
            .is_some()
        );
        assert!(
            attr_value_tokens("3", &AttrType::Syntax(syn("type(<length> | <percentage>)")))
                .is_none()
        );
        assert!(attr_value_tokens("red", &AttrType::Syntax(syn("type(<color>)"))).is_some());
        assert!(
            attr_value_tokens("rgb(1, 2, 3)", &AttrType::Syntax(syn("type(<color>)"))).is_some()
        );
        assert!(attr_value_tokens("nope", &AttrType::Syntax(syn("type(<color>)"))).is_none());
        assert!(attr_value_tokens("3", &AttrType::Syntax(syn("type(<integer>)"))).is_some());
        assert!(attr_value_tokens("3.5", &AttrType::Syntax(syn("type(<integer>)"))).is_none());
        assert!(attr_value_tokens("3.5", &AttrType::Syntax(syn("type(<number>)"))).is_some());
        assert!(attr_value_tokens("45deg", &AttrType::Syntax(syn("type(<angle>)"))).is_some());
        assert!(attr_value_tokens("45px", &AttrType::Syntax(syn("type(<angle>)"))).is_none());
        assert!(attr_value_tokens("2s", &AttrType::Syntax(syn("type(<time>)"))).is_some());
        assert!(attr_value_tokens("2dppx", &AttrType::Syntax(syn("type(<resolution>)"))).is_some());
        assert!(
            attr_value_tokens("Arial", &AttrType::Syntax(syn("type(<custom-ident>)"))).is_some()
        );
        assert!(
            attr_value_tokens("inherit", &AttrType::Syntax(syn("type(<custom-ident>)"))).is_none()
        );
        assert!(attr_value_tokens("\"x\"", &AttrType::Syntax(syn("type(<string>)"))).is_some());
        assert!(attr_value_tokens("x", &AttrType::Syntax(syn("type(<string>)"))).is_none());
        assert!(attr_value_tokens("AUTO", &AttrType::Syntax(syn("type(auto)"))).is_some());
        assert!(attr_value_tokens("auto!", &AttrType::Syntax(syn("type(auto)"))).is_none());
        // `type(*)` accepts any valid token sequence, but not a bad token or a stray `)`.
        let any = AttrType::Syntax(syn("type(*)"));
        assert!(attr_value_tokens("1px solid red", &any).is_some());
        assert!(attr_value_tokens("   ", &any).is_none());
        assert!(attr_value_tokens("(1", &any).is_some());
        assert!(attr_value_tokens("1)", &any).is_none());
        assert!(
            attr_value_tokens("url(x)", &any).is_some(),
            "taint is checked later"
        );
        assert!(attr_value_tokens("\"unterminated\n", &any).is_none());
        for (src, ok, bad) in [
            ("type(<length>+)", "1px calc(2px + 3px)", "1px, 2px"),
            ("type(<color>#)", "red, rgb(1, 2, 3)", "red,,blue"),
            ("type(<image>)", "linear-gradient(red, blue)", "url(x)"),
            (
                "type(<transform-function>)",
                "scale(2)",
                "scale(2) rotate(90deg)",
            ),
            (
                "type(<transform-list>)",
                "scale(2) translate(2px, 3px)",
                "none",
            ),
        ] {
            let ty = AttrType::Syntax(syn(src));
            assert!(attr_value_tokens(ok, &ty).is_some(), "{src} {ok}");
            assert!(attr_value_tokens(bad, &ty).is_none(), "{src} {bad}");
        }
        // URL consumption remains forbidden for attribute-derived images.
        let never = AttrType::Syntax(syn("type(<image>)"));
        assert!(attr_value_tokens("url(x)", &never).is_none());
        // `<url>` accepts the same component as `@property`: a url token or url(<string>),
        // without modifiers and within the URL cap.
        let url = AttrType::Syntax(syn("type(<url>)"));
        for ok in ["url(a.png)", "url(\"a.png\")", "URL('a.png')", "url()"] {
            assert!(attr_value_tokens(ok, &url).is_some(), "{ok}");
        }
        for bad in [
            "red",
            "\"a.png\"",
            "url(\"a\" cross-origin)",
            "url(a b)",
            "url(a) url(b)",
            "url(\"unterminated\n",
        ] {
            assert!(attr_value_tokens(bad, &url).is_none(), "{bad}");
        }
        let long = format!("url({})", "a".repeat(crate::background::MAX_URL_LEN + 1));
        assert!(attr_value_tokens(&long, &url).is_none());
        let at_cap = format!("url({})", "a".repeat(crate::background::MAX_URL_LEN));
        assert!(attr_value_tokens(&at_cap, &url).is_some());
        let url_list = AttrType::Syntax(syn("type(<url>+)"));
        assert!(attr_value_tokens("url(a) url(b)", &url_list).is_some());
        assert!(attr_value_tokens("url(a), url(b)", &url_list).is_none());
        let url_comma = AttrType::Syntax(syn("type(<url>#)"));
        assert!(attr_value_tokens("url(a), url(b)", &url_comma).is_some());
        assert!(attr_value_tokens("url(a) url(b)", &url_comma).is_none());
        let either = AttrType::Syntax(syn("type(<url> | <length>)"));
        assert!(attr_value_tokens("url(a)", &either).is_some());
        assert!(attr_value_tokens("2px", &either).is_some());
    }

    #[test]
    fn taint_detection() {
        let check = |src: &str, tainted_at: &[usize]| {
            let toks: Vec<Token> = tokenize(src)
                .into_iter()
                .filter(|t| *t != Token::Whitespace)
                .collect();
            let flags: Vec<bool> = (0..toks.len()).map(|i| tainted_at.contains(&i)).collect();
            has_tainted_url(&toks, &flags)
        };
        // `url(a)` is one Url token.
        assert!(check("url(a) 1", &[0]), "tainted url token");
        assert!(!check("url(a) 1", &[1]), "literal url token stays fine");
        // `image-set("a.png" 1x)` is Function, String, Dimension.
        assert!(
            check("image-set(\"a.png\" 1x)", &[1]),
            "tainted string in image-set"
        );
        assert!(
            !check("image-set(\"a.png\" 1x)", &[2]),
            "tainted resolution is fine"
        );
        assert!(
            check("image(\"a.png\", 1)", &[1]),
            "tainted string in image"
        );
        assert!(check("url(\"a.png\")", &[1]), "tainted string in url()");
        assert!(
            !check("rgb(1, 2, 3)", &[1, 2, 3]),
            "tainted numbers outside a url are fine"
        );
        assert!(
            check("image-set(\"a.png\" 1x) image(\"b\")", &[0]),
            "tainted url function"
        );
    }

    #[test]
    fn caps_and_adversarial_values() {
        let long = "1".repeat(MAX_ATTR_VALUE_BYTES + 1);
        assert_eq!(
            attr_value_tokens(&long, &AttrType::Unit(Arc::from("px"))),
            None
        );
        assert_eq!(attr_value_tokens(&long, &AttrType::Omitted), None);
        // Deeply nested calc text does not recurse without bound in validation.
        let deep = "calc(".repeat(5000) + "1px" + &")".repeat(5000);
        let syn = match header("attr(x type(<length>))").unwrap().ty {
            AttrType::Syntax(s) => AttrType::Syntax(s),
            _ => unreachable!(),
        };
        assert_eq!(attr_value_tokens(&deep, &syn), None);
        let deep_star = match header("attr(x type(*))").unwrap().ty {
            AttrType::Syntax(s) => AttrType::Syntax(s),
            _ => unreachable!(),
        };
        assert!(attr_value_tokens(&("(".repeat(2000) + &")".repeat(2000)), &deep_star).is_some());
        assert!(!balanced(&tokenize("(])")));
        // Hostile namespaced names and URL values never panic; malformed ones fail cleanly.
        let ns = declared();
        let long_prefix = "p".repeat(10_000);
        for src in [
            "attr(p|",
            "attr(*|",
            "attr(|",
            "attr(p|||x)",
            "attr(*||x)",
            "attr(||||)",
            "attr(p\u{0}|x)",
            "attr(p|x type(<url>))",
            "attr(missing|x px, 1px)",
            format!("attr({long_prefix}|x px)").as_str(),
            "attr(x type(<url>))",
        ] {
            let _ = header_with(src, &ns);
        }
        let url = AttrType::Syntax(parse_type_syntax(&tokenize("type(<url>)")));
        for v in [
            "url(",
            "url(a b)",
            "url(a\n)",
            "url(\"a\" \"b\")",
            "url(a) url(",
            "url(())",
            "url(\"\\0\\7f\")",
            &format!("url(\"{}\"", "a".repeat(MAX_ATTR_VALUE_BYTES + 1)),
        ] {
            let _ = attr_value_tokens(v, &url);
        }
    }
}
