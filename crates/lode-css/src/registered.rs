//! `@property` registered custom properties, following CSS Properties and Values API Level 1
//! §2 (the `@property` rule) and §3 (computed values of registered properties).
//!
//! # Model
//!
//! - `@property --name { syntax: "..."; inherits: true | false; initial-value: ... }` registers
//!   a custom property. The rule is invalid (and dropped, with a diagnostic) when the name is
//!   not a custom property name, when `syntax` or `inherits` is missing or invalid, when
//!   `initial-value` is missing and the syntax is not `"*"`, or when `initial-value` is not
//!   computationally independent (relative units, `var()`) or does not match the syntax.
//!   Unknown descriptors are ignored; a repeated descriptor is overridden by the later one.
//!   The internal descriptor `-lodestone-initial-value: guaranteed-invalid` records that a
//!   rule has no initial value even for a non-universal syntax; `register_property()` writes
//!   it when `initialValue` is omitted (CSS Properties and Values API 1 §4), while an authored
//!   `@property` rule still requires `initial-value` unless the syntax is `"*"`.
//! - Syntax strings: `"*"` (universal), or `|`-separated alternatives of `<length>`,
//!   `<number>`, `<percentage>`, `<length-percentage>`, `<color>`, `<integer>`, `<angle>`,
//!   `<time>`, `<resolution>`, `<string>`, `<custom-ident>`, `<url>`, `<image>`,
//!   `<transform-function>`, `<transform-list>` and literal keyword components (an `<ident>`
//!   that is not a CSS-wide keyword or `default`), each optionally followed by `+`
//!   (space-separated list) or `#` (comma-separated list). Keywords match identifiers ASCII
//!   case-insensitively and compute to the lowercase keyword. Anything else (`<foo>`, ...) makes
//!   the rule invalid: it is never accepted and ignored.
//! - The registry of a document is built from all sheets in order (user agent first) and
//!   skips rules in `@media` blocks that do not match; `@supports` and `@layer` are
//!   transparent. The last rule for a name wins.
//! - A registered property that is not set has its initial value, and `var()` resolves to it;
//!   a non-inheriting one is reset to its initial value on every element that does not set it.
//! - A declared value is substituted (`var()`) and matched against the syntax when the
//!   element's custom properties are computed (see `custom.rs`). A match gives the computed
//!   value, as tokens: lengths in `px` (`em`, `rem`, viewport units and `calc()` are resolved
//!   against the element), percentages and angles folded to a single token (`calc(10% + 20%)`
//!   is `30%`, angle units become `deg`), times in `s`, resolutions in `dppx`, strings kept
//!   as written, integers rounded per CSS Values 4 §10.12, colours
//!   as `#rrggbbaa` (`currentcolor` stays), URLs as a quoted `url("...")` token (the absolute
//!   URL a stylesheet parser resolved a relative `url()` to against the sheet's base URL;
//!   a URL with no base stays as written), a list per component. A `<transform-function>` is
//!   one transform function parsed by the `transform` parser; `<transform-list>` is a list of
//!   one or more functions (at most `MAX_TRANSFORM_FUNCTIONS`, 32). Functions compute the way
//!   `transform` does (lengths resolved to px, angles to degrees, aliases to their two-axis
//!   forms, 3D functions to `matrix3d()`, percentages kept) and are serialized as the
//!   canonical function list; `none` is not part of either component (write `none | ...` to
//!   accept it). An `<image>` is one of the engine's supported images: a `url()` (the same
//!   canonical `url("...")` token as `<url>`), a gradient (`linear-`, `radial-`, `conic-` and
//!   their `repeating-` forms, computed the way a background gradient is: lengths resolved to
//!   px, angles to degrees, `currentcolor` kept, canonical colours, at most
//!   `MAX_GRADIENT_STOPS` stops) or an `image-set()` (URLs as canonical `url("...")` tokens,
//!   resolutions in `dppx` as `x`, at most `MAX_IMAGE_SET_OPTIONS` options). Image URLs are at
//!   most `MAX_URL_LEN` bytes. `none` is not part of `<image>` (write `none | <image>` to accept
//!   it), and unsupported image functions (`image()`, `cross-fade()`, `element()`, `paint()`,
//!   `src()`) are invalid. A
//!   `<length-percentage>`
//!   `calc()` keeps its canonical calculation when it mixes px and percentages
//!   (`calc(50% + 16px)`), with relative units resolved. A value that does not match is invalid
//!   at computed-value time: it behaves as `unset` (inherited for `inherits: true`, the
//!   initial value otherwise). Initial values may use math functions over absolute units only
//!   (CSS Values 4 §10); `calc()` limits are those of `calc.rs` (`MAX_DEPTH`, `MAX_TERMS`,
//!   `MAX_PARTS`). A `<url>` initial value may be relative: a stylesheet parser resolves it
//!   against its base URL (for `CSS.registerProperty()`, the document base URL).
//!
//! # Caps (all page input is hostile)
//!
//! | Cap | Value | Effect when exceeded |
//! |---|---|---|
//! | [`MAX_PROPERTY_RULES`] | 256 per stylesheet | further `@property` rules are dropped |
//! | [`MAX_REGISTRATIONS`] | 256 per document | rules naming a further property are ignored |
//! | [`MAX_SYNTAX_BYTES`] | 256 | the rule is invalid |
//! | [`MAX_INITIAL_TOKENS`] | 1024 | the rule is invalid |
//! | [`MAX_PROPERTY_NAME_BYTES`] | 256 | `registerProperty` rejects the name (`SyntaxError`) |
//! | [`MAX_INITIAL_BYTES`] | 64 KiB | `registerProperty` rejects the initial value (`SyntaxError`) |
//! | [`MAX_REGISTERED_SOURCE_BYTES`] | 256 KiB per document | `registerProperty` throws `QuotaExceededError` |
//!
//! Typed computation is charged to the `var()` substitution budgets (one unit per token).
//!
//! # Not supported
//!
//! - Syntax components other than those above, and `<url>` modifiers
//!   (`url("..." cross-origin)`). `<string>` is one `<string>` token; `<time>` and
//!   `<resolution>` math functions use the existing `calc()` grammar and caps.
//! - `<image>` accepts only the engine's supported images (`url()`, gradients and their
//!   `repeating-` forms, `image-set()`); `image()`, `cross-fade()`, `element()`, `paint()`,
//!   `src()`, SVG image functions and gradient options of `image-set()` are not supported and
//!   make the value invalid. A gradient initial value must use absolute lengths or percentages
//!   (no relative length units).
//! - `<transform-function>` and `<transform-list>` use the engine's `transform` parser, so
//!   their function forms and caps are those of `transform`; `none` is not a value of either
//!   component, and initial values must use absolute length units (percentages stay
//!   percentages in the computed value).
//! - `ch` / `ex` in a registered property use the parent's font family.
//! - A registered property in `em` that the element's own `font-size` depends on makes the
//!   `font-size` invalid, as it should be, but keeps a value of its own (in the parent's `em`).

use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use crate::calc::{CalcValue, Kind, Lin, SCalc, parse_math};
use crate::cascade::{Resolved, clamp_length, resolve_calc, resolve_lp};
use crate::computed_value::transform_functions;
use crate::custom::{contains_substitution, is_custom_property_name, trim_whitespace};
use crate::parser::{find_semicolon, opens_block};
use crate::tokenizer::{Token, tokenize};
use crate::transform::{MAX_TRANSFORM_FUNCTIONS, SpecFn, parse_transform};
use crate::values::{
    ColorValue, Ctx, Length, Lp, components, parse_calc_lp, parse_length, parse_single_color,
};
use crate::varmap::{Slot, VarValue};
use crate::{LengthPercentage, Stylesheet, TransformFunction, Viewport};

/// Most `@property` rules kept per stylesheet.
pub const MAX_PROPERTY_RULES: usize = 256;
/// Most distinct registered properties in one document.
pub const MAX_REGISTRATIONS: usize = 256;
/// Longest `syntax` string in bytes.
pub const MAX_SYNTAX_BYTES: usize = 256;
/// Most tokens in an `initial-value`.
pub const MAX_INITIAL_TOKENS: usize = 1024;
/// Longest `name` accepted by [`register_property`] in bytes.
pub const MAX_PROPERTY_NAME_BYTES: usize = 256;
/// Longest `initialValue` accepted by [`register_property`] in bytes.
pub const MAX_INITIAL_BYTES: usize = 64 * 1024;
/// Most bytes of `@property` source that script registrations may add to one document.
pub const MAX_REGISTERED_SOURCE_BYTES: usize = 262_144;

/// Why [`register_property`] rejected a descriptor (CSS Properties and Values API 1 §4).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RegistrationError {
    /// `name` is not a custom property name.
    Name,
    /// `syntax` is not a syntax definition this engine supports.
    Syntax,
    /// `initialValue` does not parse, is not computationally independent, does not match the
    /// syntax, or is over a cap.
    InitialValue,
}

impl std::fmt::Display for RegistrationError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Self::Name => "the name is not a valid custom property name",
            Self::Syntax => "the syntax is not a supported syntax definition",
            Self::InitialValue => {
                "initialValue is not computationally independent or does not match the syntax"
            }
        })
    }
}

impl std::error::Error for RegistrationError {}

/// A validated `CSS.registerProperty()` descriptor.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RegisteredProperty {
    /// The custom property name with CSS escapes resolved.
    pub name: String,
    /// The canonical syntax definition.
    pub syntax: String,
    /// Whether the property inherits.
    pub inherits: bool,
    /// The initial value as canonical CSS text, if there is one.
    pub initial_value: Option<String>,
    /// The equivalent `@property` rule for a document's stylesheet list.
    pub source: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Type {
    Length,
    Number,
    Percentage,
    LengthPercentage,
    Color,
    Integer,
    Angle,
    Time,
    Resolution,
    String,
    CustomIdent,
    Url,
    /// One of the engine's supported images (`url()`, a gradient or `image-set()`).
    Image,
    /// One transform function (the engine's `transform` syntax).
    TransformFunction,
    /// One or more transform functions (the engine's `transform` syntax).
    TransformList,
    /// A literal keyword component, stored lowercase so matching canonicalizes the value.
    Keyword(Arc<str>),
}

#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub(crate) enum Mult {
    One,
    /// `+`: a space-separated list.
    Space,
    /// `#`: a comma-separated list.
    Comma,
}

/// A parsed syntax string.
#[derive(Clone, Debug, PartialEq)]
pub(crate) enum Syntax {
    Universal,
    Alts(Vec<(Type, Mult)>),
}

/// Parses a syntax string (the content of the `syntax` descriptor's string).
pub(crate) fn parse_syntax(s: &str) -> Result<Syntax, String> {
    if s.len() > MAX_SYNTAX_BYTES {
        return Err(format!("syntax longer than {MAX_SYNTAX_BYTES} bytes"));
    }
    let s = s.trim_matches(|c: char| c.is_ascii_whitespace());
    if s == "*" {
        return Ok(Syntax::Universal);
    }
    let mut alts = Vec::new();
    for part in s.split('|') {
        let part = part.trim_matches(|c: char| c.is_ascii_whitespace());
        alts.push(parse_component(part)?);
    }
    Ok(Syntax::Alts(alts))
}

/// Parses one `|`-separated syntax component: a `<type>` or a literal keyword, optionally
/// followed by `+` or `#` (CSS Properties and Values API 1 §2.1).
fn parse_component(part: &str) -> Result<(Type, Mult), String> {
    if let Some(rest) = part.strip_prefix('<') {
        let Some((name, tail)) = rest.split_once('>') else {
            return Err(format!("unsupported syntax component `{part}`"));
        };
        let ty = match name {
            "length" => Type::Length,
            "number" => Type::Number,
            "percentage" => Type::Percentage,
            "length-percentage" => Type::LengthPercentage,
            "color" => Type::Color,
            "integer" => Type::Integer,
            "angle" => Type::Angle,
            "time" => Type::Time,
            "resolution" => Type::Resolution,
            "string" => Type::String,
            "custom-ident" => Type::CustomIdent,
            "url" => Type::Url,
            "image" => Type::Image,
            "transform-function" => Type::TransformFunction,
            "transform-list" => Type::TransformList,
            _ => return Err(format!("unsupported syntax type `<{name}>`")),
        };
        let mult = match tail {
            "" => Mult::One,
            "+" => Mult::Space,
            "#" => Mult::Comma,
            _ => return Err(format!("invalid syntax component `{part}`")),
        };
        return Ok((ty, mult));
    }
    let toks = tokenize(part);
    let (keyword, mult) = match toks.as_slice() {
        [Token::Ident(k)] => (k.as_str(), Mult::One),
        [Token::Ident(k), Token::Delim(op @ ('+' | '#'))] => (
            k.as_str(),
            if *op == '+' { Mult::Space } else { Mult::Comma },
        ),
        _ => return Err(format!("unsupported syntax component `{part}`")),
    };
    if [
        "initial",
        "inherit",
        "unset",
        "revert",
        "revert-layer",
        "default",
    ]
    .iter()
    .any(|k| keyword.eq_ignore_ascii_case(k))
    {
        return Err(format!(
            "syntax keyword `{keyword}` must not be a CSS-wide keyword or `default`"
        ));
    }
    Ok((Type::Keyword(Arc::from(keyword.to_ascii_lowercase())), mult))
}

impl Syntax {
    /// The canonical syntax definition string.
    fn text(&self) -> String {
        match self {
            Syntax::Universal => "*".to_string(),
            Syntax::Alts(alts) => alts
                .iter()
                .map(|(ty, mult)| {
                    let mut one = match ty {
                        Type::Length => "<length>".to_string(),
                        Type::Number => "<number>".to_string(),
                        Type::Percentage => "<percentage>".to_string(),
                        Type::LengthPercentage => "<length-percentage>".to_string(),
                        Type::Color => "<color>".to_string(),
                        Type::Integer => "<integer>".to_string(),
                        Type::Angle => "<angle>".to_string(),
                        Type::Time => "<time>".to_string(),
                        Type::Resolution => "<resolution>".to_string(),
                        Type::String => "<string>".to_string(),
                        Type::CustomIdent => "<custom-ident>".to_string(),
                        Type::Url => "<url>".to_string(),
                        Type::Image => "<image>".to_string(),
                        Type::TransformFunction => "<transform-function>".to_string(),
                        Type::TransformList => "<transform-list>".to_string(),
                        Type::Keyword(k) => ident_text(k),
                    };
                    match mult {
                        Mult::One => {}
                        Mult::Space => one.push('+'),
                        Mult::Comma => one.push('#'),
                    }
                    one
                })
                .collect::<Vec<_>>()
                .join(" | "),
        }
    }
}

/// Whether `s` can be written as a CSS identifier without escapes.
fn is_ident_safe(s: &str) -> bool {
    let mut chars = s.chars();
    let Some(first) = chars.next() else {
        return false;
    };
    let second = chars.clone().next();
    let start = match first {
        'a'..='z' | 'A'..='Z' | '_' => true,
        c if (c as u32) >= 0x80 => true,
        '-' => match second {
            Some('-' | '_') => true,
            Some(c) if c.is_ascii_alphabetic() || (c as u32) >= 0x80 => true,
            _ => false,
        },
        _ => false,
    };
    start
        && s.chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '-') || (c as u32) >= 0x80)
}

/// Writes `s` as one CSS identifier that tokenizes back to `s`: unchanged when it is already a
/// plain identifier, otherwise every character as a CSS hex escape.
pub(crate) fn ident_text(s: &str) -> String {
    if is_ident_safe(s) {
        return s.to_string();
    }
    const HEX: &[u8; 16] = b"0123456789abcdef";
    let mut out = String::with_capacity(s.len() * 8);
    for c in s.chars() {
        let v = c as u32;
        out.push('\\');
        for shift in [20, 16, 12, 8, 4, 0] {
            out.push(char::from(HEX[((v >> shift) & 0xf) as usize]));
        }
        out.push(' ');
    }
    out
}

/// Quotes and escapes `s` as a CSS string.
fn string_text(s: &str) -> String {
    let mut out = String::with_capacity(s.len() + 2);
    out.push('"');
    for c in s.chars() {
        if c == '"' || c == '\\' || (c as u32) < 0x20 || c == '\u{7f}' {
            out.push_str(&ident_text(&c.to_string()));
        } else {
            out.push(c);
        }
    }
    out.push('"');
    out
}

/// Serializes a `url()` token so its value tokenizes back unchanged.
fn url_text(s: &str) -> String {
    let mut out = String::from("url(");
    for c in s.chars() {
        if matches!(c, '"' | '\'' | '(' | ')' | '\\' | ' ' | '\t' | '\u{7f}') || (c as u32) < 0x20 {
            out.push_str(&ident_text(&c.to_string()));
        } else {
            out.push(c);
        }
    }
    out.push(')');
    out
}

/// Formats a numeric token so that tokenizing it gives the same value and integer flag.
fn serialize_number(value: f64, is_int: bool) -> String {
    if !value.is_finite() {
        return if is_int { "0".into() } else { "0.0".into() };
    }
    if is_int {
        return format!("{value:.0}");
    }
    let mut s = value.to_string();
    if !s.contains(['.', 'e', 'E']) {
        s.push_str(".0");
    }
    s
}

/// A `<url>` value in the canonical token form `url("<url>")` (CSS Values 4 §4.5.1).
fn url_tokens(u: &str) -> Vec<Token> {
    vec![
        Token::Function("url".into()),
        Token::String(u.to_string()),
        Token::RParen,
    ]
}

/// A `<url>` component: the unquoted `url(a.png)` token, or `url(` with one string and `)`.
/// URL modifiers are not supported and make the component invalid (CSS Values 4 §4.5.1).
pub(crate) fn url_value(c: &[Token]) -> Option<&str> {
    match c {
        [Token::Url(u)] => Some(u.as_str()),
        [Token::Function(name), Token::String(u), Token::RParen]
            if name.eq_ignore_ascii_case("url") =>
        {
            Some(u.as_str())
        }
        _ => None,
    }
}

/// An `<image>` component: a `url()`, a gradient or an `image-set()`, as canonical tokens.
/// Unsupported image functions (`image()`, `cross-fade()`, `element()`, `paint()`, `src()`)
/// make the value invalid (CSS Values 4 §4.4).
fn image_tokens(c: &[Token], ctx: Option<&Ctx>) -> Option<Vec<Token>> {
    if let Some(u) = url_value(c) {
        if u.len() > crate::background::MAX_URL_LEN {
            return None;
        }
        return Some(url_tokens(u));
    }
    let Token::Function(name) = c.first()? else {
        return None;
    };
    if crate::gradient::is_gradient_function(name) {
        let (gradient, end) = crate::gradient::parse_gradient_call(c, 0)?;
        return (end == c.len())
            .then(|| gradient.canonical_tokens(ctx))
            .flatten();
    }
    if crate::image_set::is_image_set_function(name) {
        let set = crate::image_set::parse_image_set(c)?;
        return Some(tokenize(&crate::computed_value::images::image_set(&set)));
    }
    None
}

/// Serializes tokens so that the stylesheet tokenizer reads the same tokens back.
fn serialize_tokens(tokens: &[Token]) -> String {
    let mut s = String::new();
    for t in tokens {
        match t {
            Token::Ident(v) => s.push_str(&ident_text(v)),
            Token::Function(v) => {
                s.push_str(&ident_text(v));
                s.push('(');
            }
            Token::AtKeyword(v) => {
                s.push('@');
                s.push_str(&ident_text(v));
            }
            Token::Hash { value, .. } => {
                s.push('#');
                s.push_str(&ident_text(value));
            }
            Token::String(v) => s.push_str(&string_text(v)),
            Token::Url(v) => s.push_str(&url_text(v)),
            Token::BadString | Token::BadUrl => {}
            Token::Delim(c) => {
                if *c == '\\' {
                    s.push_str("\\\n");
                } else {
                    s.push(*c);
                }
            }
            Token::Number { value, is_int } => s.push_str(&serialize_number(*value, *is_int)),
            Token::Percentage(v) => {
                s.push_str(&serialize_number(*v, v.fract() == 0.0));
                s.push('%');
            }
            Token::Dimension {
                value,
                is_int,
                unit,
            } => {
                s.push_str(&serialize_number(*value, *is_int));
                s.push_str(&ident_text(unit));
            }
            Token::Whitespace => s.push(' '),
            Token::Cdo => s.push_str("<!--"),
            Token::Cdc => s.push_str("-->"),
            Token::Colon => s.push(':'),
            Token::Semicolon => s.push(';'),
            Token::Comma => s.push(','),
            Token::LBracket => s.push('['),
            Token::RBracket => s.push(']'),
            Token::LParen => s.push('('),
            Token::RParen => s.push(')'),
            Token::LBrace => s.push('{'),
            Token::RBrace => s.push('}'),
        }
    }
    s
}

/// Resolves a `CSS.registerProperty()` name to its custom property name, rejecting names that
/// are not one identifier, do not start with `--`, or are over [`MAX_PROPERTY_NAME_BYTES`].
pub fn canonical_property_name(name: &str) -> Result<String, RegistrationError> {
    if name.len() > MAX_PROPERTY_NAME_BYTES {
        return Err(RegistrationError::Name);
    }
    match tokenize(name).as_slice() {
        [Token::Ident(n)] if is_custom_property_name(n) => Ok(n.clone()),
        _ => Err(RegistrationError::Name),
    }
}

/// Validates a `CSS.registerProperty()` definition (CSS Properties and Values API 1 §4).
///
/// The returned [`RegisteredProperty::source`] is an equivalent `@property` rule with every
/// descriptor safely serialized, for the document's stylesheet list. `name` must be a single
/// custom property identifier of at most [`MAX_PROPERTY_NAME_BYTES`] bytes; `syntax` follows
/// [`parse_syntax`]; `initial` is parsed as a CSS value and must be computationally independent,
/// match the syntax, and have at most [`MAX_INITIAL_TOKENS`] tokens and
/// [`MAX_INITIAL_BYTES`] bytes. Without an initial value the initial value is the
/// guaranteed-invalid value for any syntax (CSS Properties and Values API 1 §4, current draft).
pub fn register_property(
    name: &str,
    syntax: &str,
    inherits: bool,
    initial: Option<&str>,
) -> Result<RegisteredProperty, RegistrationError> {
    let canonical_name = canonical_property_name(name)?;
    let syn = parse_syntax(syntax).map_err(|_| RegistrationError::Syntax)?;
    let initial_value = match initial {
        None => None,
        Some(text) => {
            if text.len() > MAX_INITIAL_BYTES {
                return Err(RegistrationError::InitialValue);
            }
            let toks = tokenize(text);
            let v = trim_whitespace(&toks);
            if v.len() > MAX_INITIAL_TOKENS
                || contains_substitution(v)
                || !matches!(crate::custom::parse_template(v), Ok(None))
            {
                return Err(RegistrationError::InitialValue);
            }
            if syn != Syntax::Universal {
                let stripped: Vec<Token> = v
                    .iter()
                    .filter(|t| **t != Token::Whitespace)
                    .cloned()
                    .collect();
                if compute(&syn, &stripped, None).is_none() {
                    return Err(RegistrationError::InitialValue);
                }
            }
            Some(serialize_tokens(v))
        }
    };
    let syntax_text = syn.text();
    let mut body = String::from("syntax:");
    body.push_str(&string_text(&syntax_text));
    body.push_str(";inherits:");
    body.push_str(if inherits { "true" } else { "false" });
    if let Some(v) = &initial_value {
        body.push_str(";initial-value:");
        body.push_str(v);
    } else if syn != Syntax::Universal {
        body.push_str(";-lodestone-initial-value:guaranteed-invalid");
    }
    body.push(';');
    // The rule that later stylesheet collections parse must be valid and register the same
    // property, whatever escapes the descriptor strings held.
    let parsed = parse_property_rule(
        &[Token::Ident(canonical_name.clone())],
        &tokenize(&body),
        &mut Vec::new(),
    );
    let valid = matches!(
        parsed,
        Some((ref n, ref reg))
            if **n == *canonical_name
                && reg.inherits == inherits
                && reg.syntax == syn
                && reg.initial.is_none() == initial_value.is_none()
    );
    if !valid {
        return Err(RegistrationError::InitialValue);
    }
    let mut source = String::from("@property ");
    source.push_str(&ident_text(&canonical_name));
    source.push('{');
    source.push_str(&body);
    source.push('}');
    Ok(RegisteredProperty {
        name: canonical_name,
        syntax: syntax_text,
        inherits,
        initial_value,
        source,
    })
}

/// What a set of stylesheets registers, for `CSS.registerProperty()` duplicate and cap checks.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct PropertyRegistrations {
    /// The queried name is registered by a valid `@property` rule within the document cap.
    pub registered: bool,
    /// Distinct registered names, capped at [`MAX_REGISTRATIONS`].
    pub count: usize,
}

/// Summarizes the valid `@property` rules of `sheets` for `name` (CSS Properties and Values
/// API 1 §4). Rules in `@media` blocks count whether or not the media matches.
pub fn property_registrations<'a, I>(sheets: I, name: &str) -> PropertyRegistrations
where
    I: IntoIterator<Item = &'a Stylesheet>,
{
    let mut names: HashSet<&str> = HashSet::new();
    let mut registered = false;
    for sheet in sheets {
        for n in sheet.property_names() {
            if names.len() >= MAX_REGISTRATIONS && !names.contains(n) {
                continue;
            }
            names.insert(n);
            if n == name {
                registered = true;
            }
        }
    }
    PropertyRegistrations {
        registered,
        count: names.len(),
    }
}

/// A registered custom property.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Registration {
    pub(crate) syntax: Syntax,
    pub(crate) inherits: bool,
    /// The computed initial value; `None` is the guaranteed-invalid value (universal syntax
    /// without `initial-value`, or a script registration without `initialValue`).
    pub(crate) initial: Slot,
}

/// A valid `@property` rule of a stylesheet, with the `@media` block it sits in.
#[derive(Clone, Debug)]
pub(crate) struct SheetProperty {
    pub(crate) name: Arc<str>,
    pub(crate) reg: Registration,
    pub(crate) media: Option<usize>,
}

/// Parses `@property <prelude> { body }`; `None` (with a diagnostic) for an invalid rule.
pub(crate) fn parse_property_rule(
    prelude: &[Token],
    body: &[Token],
    diags: &mut Vec<String>,
) -> Option<(Arc<str>, Registration)> {
    let prelude = trim_whitespace(prelude);
    let name = match prelude {
        [Token::Ident(n)] if is_custom_property_name(n) => n.as_str(),
        _ => {
            diags.push("@property needs a custom property name; rule dropped".into());
            return None;
        }
    };
    // The `initial-value` descriptor seen so far.
    enum InitialDesc<'t> {
        Missing,
        Value(&'t [Token]),
        // Written by `register_property()` for a missing `initialValue`.
        GuaranteedInvalid,
    }
    let mut syntax: Option<Syntax> = None;
    let mut inherits: Option<bool> = None;
    let mut initial = InitialDesc::Missing;
    let mut i = 0;
    while i < body.len() {
        let end = find_semicolon(body, i);
        let decl = trim_whitespace(&body[i..end]);
        i = end + 1;
        let Some((Token::Ident(d), rest)) = decl.split_first() else {
            continue;
        };
        let rest = trim_whitespace(rest);
        let Some((Token::Colon, value)) = rest.split_first() else {
            continue;
        };
        let value = trim_whitespace(value);
        match d.to_ascii_lowercase().as_str() {
            "syntax" => {
                syntax = match value {
                    [Token::String(s)] => match parse_syntax(s) {
                        Ok(s) => Some(s),
                        Err(e) => {
                            diags.push(format!("@property `{name}`: {e}"));
                            None
                        }
                    },
                    _ => None,
                };
            }
            "inherits" => {
                inherits = match value {
                    [Token::Ident(v)] if v.eq_ignore_ascii_case("true") => Some(true),
                    [Token::Ident(v)] if v.eq_ignore_ascii_case("false") => Some(false),
                    _ => None,
                };
            }
            "initial-value" => initial = InitialDesc::Value(value),
            // Internal descriptor emitted by `register_property()`: a missing `initialValue`
            // is the guaranteed-invalid value for any syntax, while an authored `@property`
            // rule still requires `initial-value` unless the syntax is `*`.
            "-lodestone-initial-value" => {
                if matches!(value, [Token::Ident(v)] if v.eq_ignore_ascii_case("guaranteed-invalid"))
                {
                    initial = InitialDesc::GuaranteedInvalid;
                }
            }
            _ => {}
        }
    }
    let (Some(syntax), Some(inherits)) = (syntax, inherits) else {
        diags.push(format!(
            "@property `{name}` dropped: it needs a valid `syntax` and `inherits`"
        ));
        return None;
    };
    let initial: Slot = match (&syntax, initial) {
        (_, InitialDesc::GuaranteedInvalid) => None,
        (Syntax::Universal, InitialDesc::Missing) => None,
        (_, InitialDesc::Missing) => {
            diags.push(format!(
                "@property `{name}` dropped: `initial-value` is required unless the syntax is `*`"
            ));
            return None;
        }
        (syn, InitialDesc::Value(v)) => {
            let ok = v.len() <= MAX_INITIAL_TOKENS
                && !contains_substitution(v)
                && matches!(crate::custom::parse_template(v), Ok(None));
            let computed = if !ok {
                None
            } else if *syn == Syntax::Universal {
                Some(v.to_vec())
            } else {
                let stripped: Vec<Token> = v
                    .iter()
                    .filter(|t| **t != Token::Whitespace)
                    .cloned()
                    .collect();
                compute(syn, &stripped, None)
            };
            match computed {
                Some(c) => Some(Arc::new(VarValue {
                    tokens: Arc::from(c),
                    tainted: false,
                })),
                None => {
                    diags.push(format!(
                        "@property `{name}` dropped: `initial-value` is not computationally independent or does not match the syntax"
                    ));
                    return None;
                }
            }
        }
    };
    Some((
        Arc::from(name),
        Registration {
            syntax,
            inherits,
            initial,
        },
    ))
}

/// The registered properties of a document.
#[derive(Clone, Debug, Default)]
pub(crate) struct Registry {
    pub(crate) names: Vec<Arc<str>>,
    map: HashMap<Arc<str>, Registration>,
    /// The names with `inherits: false`.
    non_inheriting: Vec<Arc<str>>,
}

impl Registry {
    /// The registry of `sheets` (UA first, then author, in order): a later rule for a name
    /// replaces an earlier one. Rules in an `@media` block that does not match do not count.
    pub(crate) fn from_sheets(
        sheets: &[&Stylesheet],
        viewport: Viewport,
        env: &crate::Environment,
    ) -> Registry {
        let mut map: HashMap<Arc<str>, Registration> = HashMap::new();
        for sheet in sheets {
            if sheet.properties.is_empty() {
                continue;
            }
            let active = sheet.active_media_with_env(viewport, env);
            for p in &sheet.properties {
                if p.media
                    .is_some_and(|m| !active.get(m).copied().unwrap_or(false))
                {
                    continue;
                }
                if map.len() >= MAX_REGISTRATIONS && !map.contains_key(&p.name) {
                    continue;
                }
                map.insert(p.name.clone(), p.reg.clone());
            }
        }
        let mut non_inheriting: Vec<Arc<str>> = map
            .iter()
            .filter(|(_, r)| !r.inherits)
            .map(|(n, _)| n.clone())
            .collect();
        non_inheriting.sort();
        let mut names: Vec<_> = map.keys().cloned().collect();
        names.sort();
        Registry {
            names,
            map,
            non_inheriting,
        }
    }

    pub(crate) fn is_empty(&self) -> bool {
        self.map.is_empty()
    }

    /// The names that are registered in another way in `other`, or in one of the two.
    pub(crate) fn differing<'r>(&'r self, other: &'r Registry) -> Vec<&'r str> {
        let gone = other.names.iter().filter(|n| !self.map.contains_key(*n));
        let names = self.names.iter().chain(gone);
        names
            .filter(|n| self.map.get(*n) != other.map.get(*n))
            .map(|n| &**n)
            .collect()
    }

    pub(crate) fn get(&self, name: &str) -> Option<&Registration> {
        self.map.get(name)
    }

    pub(crate) fn non_inheriting(&self) -> &[Arc<str>] {
        &self.non_inheriting
    }
}

/// Matches `toks` (whitespace tokens removed) against `syntax` and returns the computed value
/// as tokens. `ctx` resolves relative lengths; `None` accepts absolute lengths only.
pub(crate) fn compute(syntax: &Syntax, toks: &[Token], ctx: Option<&Ctx>) -> Option<Vec<Token>> {
    let Syntax::Alts(alts) = syntax else {
        return Some(toks.to_vec());
    };
    let comps = components(toks)?;
    for (ty, mult) in alts {
        let value = match ty {
            Type::TransformFunction | Type::TransformList => match_transform(ty, *mult, toks, ctx),
            _ => match_alt(ty, *mult, &comps, ctx),
        };
        if let Some(v) = value {
            return Some(v);
        }
    }
    None
}

/// Matches a `<transform-function>` or `<transform-list>` component, including its `+` and
/// `#` multipliers. A transform function (or list) is parsed by the `transform` parser and
/// computed to canonical tokens; total functions are capped at [`MAX_TRANSFORM_FUNCTIONS`].
fn match_transform(ty: &Type, mult: Mult, toks: &[Token], ctx: Option<&Ctx>) -> Option<Vec<Token>> {
    let list = matches!(ty, Type::TransformList);
    match mult {
        Mult::One => transform_value(toks, ctx, list).map(|(v, _)| v),
        // A space-separated list of `<transform-function>` or `<transform-list>` items is just
        // a longer transform list, since whitespace separates the functions top-level anyway.
        Mult::Space => transform_value(toks, ctx, true).map(|(v, _)| v),
        Mult::Comma => {
            if toks.is_empty() {
                return None;
            }
            let mut out = Vec::new();
            let mut count = 0usize;
            let mut items = 0usize;
            let mut start = 0usize;
            let mut depth = 0usize;
            for i in 0..=toks.len() {
                let at_end = i == toks.len();
                if !at_end {
                    let t = &toks[i];
                    if opens_block(t) {
                        depth += 1;
                    } else if matches!(t, Token::RParen | Token::RBrace | Token::RBracket) {
                        depth = depth.saturating_sub(1);
                    }
                }
                if at_end || (depth == 0 && toks[i] == Token::Comma) {
                    let item = &toks[start..i];
                    if item.is_empty() {
                        return None;
                    }
                    let (value, n) = transform_value(item, ctx, list)?;
                    count = count.checked_add(n)?;
                    if count > MAX_TRANSFORM_FUNCTIONS {
                        return None;
                    }
                    if items > 0 {
                        out.push(Token::Comma);
                        out.push(Token::Whitespace);
                    }
                    out.extend(value);
                    items += 1;
                    start = i + 1;
                }
            }
            (items > 0).then_some(out)
        }
    }
}

/// Parses a computed transform list (the canonical token form produced by this module) back
/// into its transform functions. Percentages stay percentages and lengths are already px.
pub(crate) fn computed_transform_functions(toks: &[Token]) -> Option<Vec<TransformFunction>> {
    let stripped: Vec<Token> = toks
        .iter()
        .filter(|t| **t != Token::Whitespace)
        .cloned()
        .collect();
    let specs = parse_transform(&stripped)?;
    if specs.is_empty() || specs.len() > MAX_TRANSFORM_FUNCTIONS {
        return None;
    }
    let zero = Ctx::new(0.0, 0.0, Viewport::default());
    specs
        .iter()
        .map(|spec| resolve_transform(spec, Some(&zero)))
        .collect()
}

/// Computes one transform function or list (`list` allows more than one function, always
/// capped at [`MAX_TRANSFORM_FUNCTIONS`]) to its canonical token form and number of functions.
/// `none` parses as an empty list and does not match either component.
fn transform_value(toks: &[Token], ctx: Option<&Ctx>, list: bool) -> Option<(Vec<Token>, usize)> {
    let specs = parse_transform(toks)?;
    if specs.is_empty() || specs.len() > MAX_TRANSFORM_FUNCTIONS || (!list && specs.len() != 1) {
        return None;
    }
    let count = specs.len();
    let mut functions = Vec::with_capacity(count);
    for spec in &specs {
        functions.push(resolve_transform(spec, ctx)?);
    }
    let text = transform_functions(&functions);
    Some((tokenize(&text), count))
}

/// A `transform` length-percentage: resolved against the element with `ctx`; for an initial
/// value (`ctx` is `None`) only absolute lengths and percentages are accepted.
fn transform_lp(v: &Lp, ctx: Option<&Ctx>) -> Option<LengthPercentage> {
    match ctx {
        Some(ctx) => Some(resolve_lp(v, ctx)),
        None => {
            match v {
                Lp::Len(Length::Px(_)) | Lp::Percent(_) => {}
                Lp::Len(_) => return None,
                Lp::Calc(c) if is_absolute(c) => {}
                Lp::Calc(_) => return None,
            }
            let zero = Ctx::new(0.0, 0.0, Viewport::default());
            Some(resolve_lp(v, &zero))
        }
    }
}

/// A `<length>` argument of `translateZ()` or `perspective()`, in px (clamped to
/// `±MAX_LENGTH`). For an initial value only absolute units are accepted.
fn transform_length_px(v: &Lp, ctx: Option<&Ctx>) -> Option<f32> {
    let zero = Ctx::new(0.0, 0.0, Viewport::default());
    let ctx = match ctx {
        Some(ctx) => ctx,
        None => {
            match v {
                Lp::Len(Length::Px(_)) => {}
                Lp::Len(_) => return None,
                Lp::Percent(p) if p.is_finite() => {}
                Lp::Percent(_) => return None,
                Lp::Calc(c) if is_absolute(c) => {}
                Lp::Calc(_) => return None,
            }
            &zero
        }
    };
    let px = match v {
        Lp::Len(l) => l.resolve(ctx),
        Lp::Percent(p) => *p,
        Lp::Calc(c) => crate::cascade::calc_px(c, ctx, 0.0),
    };
    Some(clamp_length(px))
}

/// One specified transform function computed to the engine's [`TransformFunction`].
pub(crate) fn resolve_transform(spec: &SpecFn, ctx: Option<&Ctx>) -> Option<TransformFunction> {
    Some(match spec {
        SpecFn::Matrix(m) => TransformFunction::Matrix(*m),
        SpecFn::Translate(x, y) => {
            TransformFunction::Translate(transform_lp(x, ctx)?, transform_lp(y, ctx)?)
        }
        SpecFn::Scale(x, y) => TransformFunction::Scale(*x, *y),
        SpecFn::Rotate(a) => TransformFunction::Rotate(*a),
        SpecFn::Skew(x, y) => TransformFunction::Skew(*x, *y),
        SpecFn::Matrix3d(m) => TransformFunction::Matrix3d(*m),
        SpecFn::TranslateZ(z) => TransformFunction::Matrix3d(crate::transform::translate_z_matrix(
            transform_length_px(z, ctx)?,
        )),
        SpecFn::Perspective(d) => TransformFunction::Matrix3d(
            crate::transform::perspective_matrix(transform_length_px(d, ctx)?),
        ),
    })
}

fn match_alt(ty: &Type, mult: Mult, comps: &[&[Token]], ctx: Option<&Ctx>) -> Option<Vec<Token>> {
    match mult {
        Mult::One => match comps {
            [c] => compute_one(ty, c, ctx),
            _ => None,
        },
        Mult::Space => {
            if comps.is_empty() {
                return None;
            }
            let mut out = Vec::new();
            for (i, c) in comps.iter().enumerate() {
                if i > 0 {
                    out.push(Token::Whitespace);
                }
                out.extend(compute_one(ty, c, ctx)?);
            }
            Some(out)
        }
        Mult::Comma => {
            if comps.is_empty() {
                return None;
            }
            let mut out = Vec::new();
            for (i, c) in comps.iter().enumerate() {
                if i % 2 == 1 {
                    if **c != [Token::Comma] {
                        return None;
                    }
                    out.push(Token::Comma);
                    out.push(Token::Whitespace);
                } else {
                    out.extend(compute_one(ty, c, ctx)?);
                }
            }
            // A list ends with an item, not a comma.
            (comps.len() % 2 == 1).then_some(out)
        }
    }
}

fn px(v: f32) -> Vec<Token> {
    let v = if v.is_finite() { v } else { 0.0 };
    vec![Token::Dimension {
        value: f64::from(v),
        is_int: false,
        unit: "px".into(),
    }]
}

/// A `<length>` component in px.
fn length_px(c: &[Token], ctx: Option<&Ctx>) -> Option<f32> {
    let lp = match c {
        [t] => Lp::Len(parse_length(t)?),
        _ => parse_calc_lp(c, false)?,
    };
    match lp {
        Lp::Len(Length::Px(v)) => Some(v),
        Lp::Len(l) => ctx.map(|ctx| l.resolve(ctx)),
        Lp::Calc(calc) => match resolve_calc(&calc, ctx?) {
            Resolved::Px(p) => Some(p),
            _ => None,
        },
        Lp::Percent(_) => None,
    }
}

/// Whether a linear expression is a percentage with no length, size or anchor unit.
fn pure_percent_lin(l: &Lin) -> bool {
    l.px == 0.0
        && l.em == 0.0
        && l.rem == 0.0
        && l.vw == 0.0
        && l.vh == 0.0
        && l.vmin == 0.0
        && l.vmax == 0.0
        && l.ch == 0.0
        && l.ex == 0.0
        && l.lh == 0.0
        && l.rlh == 0.0
        && l.cqw == 0.0
        && l.cqh == 0.0
        && l.cqmin == 0.0
        && l.cqmax == 0.0
        && l.cqi == 0.0
        && l.cqb == 0.0
        && l.sz == 0.0
        && !l.has_anchor()
}

/// Whether an expression only has percentage (and number) terms.
fn pure_percentage(c: &SCalc) -> bool {
    c.anchors.is_empty()
        && pure_percent_lin(&c.value)
        && c.lo.iter().all(pure_percent_lin)
        && c.hi.iter().all(pure_percent_lin)
        && c.nl
            .as_ref()
            .is_none_or(|n| pure_percent_lin(&n.a) && pure_percent_lin(&n.b))
        && c.hypot
            .as_ref()
            .is_none_or(|h| h.args.iter().all(pure_percent_lin))
        && c.term
            .as_ref()
            .is_none_or(|t| t.args.iter().all(pure_percentage))
}

/// Whether a linear expression uses no relative length unit (only px and percentages).
fn absolute_lin(l: &Lin) -> bool {
    l.em == 0.0
        && l.rem == 0.0
        && l.vw == 0.0
        && l.vh == 0.0
        && l.vmin == 0.0
        && l.vmax == 0.0
        && l.ch == 0.0
        && l.ex == 0.0
        && l.lh == 0.0
        && l.rlh == 0.0
        && l.cqw == 0.0
        && l.cqh == 0.0
        && l.cqmin == 0.0
        && l.cqmax == 0.0
        && l.cqi == 0.0
        && l.cqb == 0.0
        && l.sz == 0.0
        && !l.has_anchor()
}

/// Whether an expression is computationally independent (CSS Properties and Values API 1
/// §2.1): it uses no relative unit, so it computes without an element.
pub(crate) fn is_absolute(c: &SCalc) -> bool {
    c.anchors.is_empty()
        && absolute_lin(&c.value)
        && c.lo.iter().all(absolute_lin)
        && c.hi.iter().all(absolute_lin)
        && c.nl
            .as_ref()
            .is_none_or(|n| absolute_lin(&n.a) && absolute_lin(&n.b))
        && c.hypot
            .as_ref()
            .is_none_or(|h| h.args.iter().all(absolute_lin))
        && c.term
            .as_ref()
            .is_none_or(|t| t.args.iter().all(is_absolute))
}

/// A canonical math function over a `<percentage>`: its value folded to one percentage token
/// (CSS Values 4 §10).
fn percentage_calc(c: &[Token]) -> Option<Vec<Token>> {
    let CalcValue::Dim(scalc) = parse_math(c)? else {
        return None;
    };
    if !scalc.has_percent() || !pure_percentage(&scalc) {
        return None;
    }
    // The expression has only percentage terms: a 100px basis turns `pct / 100 * basis` back
    // into the percentage value, evaluating bounds and terms like `round()`.
    let p = scalc.eval(Some(100.0), 0.0)?;
    p.is_finite().then(|| vec![Token::Percentage(f64::from(p))])
}

/// Appends `value` as one term of a canonical `calc()` token stream: the first term carries
/// its sign in the token, later ones after a `+` or `-` delimiter and whitespace.
fn push_signed(
    out: &mut Vec<Token>,
    first: &mut bool,
    value: f64,
    token: impl FnOnce(f64) -> Token,
) {
    if value == 0.0 {
        return;
    }
    let negative = value < 0.0;
    let mag = value.abs();
    if *first {
        *first = false;
        out.push(token(if negative { -mag } else { mag }));
    } else {
        out.push(Token::Whitespace);
        out.push(Token::Delim(if negative { '-' } else { '+' }));
        out.push(Token::Whitespace);
        out.push(token(mag));
    }
}

/// The canonical tokens of a computed `<length-percentage>` calculation.
pub(crate) fn calc_lp_tokens(c: &crate::Calc) -> Vec<Token> {
    if c.is_linear() {
        let mut out = vec![Token::Function("calc".into())];
        let mut first = true;
        push_signed(&mut out, &mut first, f64::from(c.value.percent), |v| {
            Token::Percentage(v)
        });
        push_signed(&mut out, &mut first, f64::from(c.value.px), |v| {
            Token::Dimension {
                value: v,
                is_int: false,
                unit: "px".into(),
            }
        });
        if first {
            out.push(Token::Percentage(0.0));
        }
        out.push(Token::RParen);
        return out;
    }
    let text = crate::computed_value::lp(crate::LengthPercentage::Calc(Arc::new(c.clone())));
    tokenize(&text)
}

/// A `<length-percentage>` math function: a length in px, a percentage, or a canonical
/// calculation keeping both. Without `ctx` (an initial value) only absolute units are valid.
fn lp_calc(c: &[Token], ctx: Option<&Ctx>) -> Option<Vec<Token>> {
    let CalcValue::Dim(scalc) = parse_math(c)? else {
        return None;
    };
    let resolved = match ctx {
        Some(ctx) => resolve_calc(&scalc, ctx),
        None => {
            if !is_absolute(&scalc) {
                return None;
            }
            let zero = Ctx::new(0.0, 0.0, Viewport::default());
            resolve_calc(&scalc, &zero)
        }
    };
    Some(match resolved {
        Resolved::Px(p) => px(p),
        Resolved::Percent(p) => vec![Token::Percentage(f64::from(p))],
        Resolved::Calc(c) => calc_lp_tokens(&c),
    })
}

/// A finite degrees value: NaN becomes 0 and an infinity saturates to the largest finite
/// angle.
fn finite_angle(deg: f64) -> Option<f64> {
    let max = f64::from(f32::MAX);
    Some(if deg.is_nan() {
        0.0
    } else if deg.is_infinite() {
        if deg > 0.0 { max } else { -max }
    } else {
        deg.clamp(-max, max)
    })
}

/// An `<angle>` component in degrees: a single unit token or a math function.
fn angle_deg(c: &[Token], ctx: Option<&Ctx>) -> Option<f64> {
    if let [t] = c {
        let Token::Dimension { value, unit, .. } = t else {
            return None;
        };
        if !value.is_finite() {
            return None;
        }
        let deg = match unit.to_ascii_lowercase().as_str() {
            "deg" => *value,
            "grad" => *value * 0.9,
            "rad" => value.to_degrees(),
            "turn" => *value * 360.0,
            _ => return None,
        };
        return finite_angle(deg);
    }
    match parse_math(c)? {
        CalcValue::Angle(d) => finite_angle(d),
        CalcValue::Later(scalc, Kind::Angle) => match resolve_calc(&scalc, ctx?) {
            Resolved::Px(p) => finite_angle(f64::from(p)),
            _ => None,
        },
        _ => None,
    }
}

/// A `<time>` component in seconds: a single `s`/`ms` dimension or a math function over
/// times. NaN becomes 0 and an infinity saturates to the largest finite time.
fn time_seconds(c: &[Token]) -> Option<f64> {
    let secs = if let [Token::Dimension { value, unit, .. }] = c {
        if !value.is_finite() {
            return None;
        }
        match unit.to_ascii_lowercase().as_str() {
            "s" => *value,
            "ms" => *value / 1000.0,
            _ => return None,
        }
    } else {
        crate::fold::seconds(c)?
    };
    let max = f64::from(f32::MAX);
    Some(if secs.is_nan() {
        0.0
    } else if secs.is_infinite() {
        if secs > 0.0 { max } else { -max }
    } else {
        secs.clamp(-max, max)
    })
}

/// The factor from `unit` to `dppx` for a resolution unit.
fn resolution_factor(unit: &str) -> Option<f64> {
    match unit.to_ascii_lowercase().as_str() {
        "dppx" | "x" => Some(1.0),
        "dpi" => Some(1.0 / 96.0),
        "dpcm" => Some(2.54 / 96.0),
        _ => None,
    }
}

/// A positive finite resolution in `dppx`, saturated at the largest finite `f32`.
fn finite_resolution(v: f64) -> Option<f64> {
    if v.is_nan() {
        return None;
    }
    let max = f64::from(f32::MAX);
    let v = if v.is_infinite() {
        if v > 0.0 {
            max
        } else {
            return None;
        }
    } else {
        v.clamp(-max, max)
    };
    (v > 0.0).then_some(v)
}

/// A `<resolution>` component in `dppx`: a single positive dimension or a math function over
/// resolutions (evaluated by substituting a synthetic angle in `dppx`).
fn resolution_dppx(c: &[Token]) -> Option<f64> {
    if let [Token::Dimension { value, unit, .. }] = c {
        let factor = resolution_factor(unit)?;
        if !value.is_finite() {
            return None;
        }
        return finite_resolution(*value * factor);
    }
    let mut any = false;
    let mut toks = Vec::with_capacity(c.len());
    for t in c {
        match t {
            Token::Dimension { value, unit, .. } => {
                let factor = resolution_factor(unit)?;
                let dppx = *value * factor;
                if !value.is_finite() || !dppx.is_finite() {
                    return None;
                }
                any = true;
                toks.push(Token::Dimension {
                    value: dppx,
                    is_int: false,
                    unit: "deg".into(),
                });
            }
            Token::Percentage(_) => return None,
            t => toks.push(t.clone()),
        }
    }
    if !any {
        return None;
    }
    match parse_math(&toks)? {
        CalcValue::Angle(v) => finite_resolution(v),
        _ => None,
    }
}

/// An `<integer>` component: a single integer token or a math function rounded to the
/// nearest integer, with ties toward +infinity (CSS Values 4 §10.12).
fn integer_value(c: &[Token], ctx: Option<&Ctx>) -> Option<f64> {
    if let [t] = c {
        return match t {
            Token::Number {
                value,
                is_int: true,
            } if value.is_finite() => Some(*value),
            _ => None,
        };
    }
    let n = match parse_math(c)? {
        CalcValue::Number(n) => n,
        CalcValue::Later(scalc, Kind::Length(0)) => match resolve_calc(&scalc, ctx?) {
            Resolved::Px(p) => f64::from(p),
            _ => return None,
        },
        _ => return None,
    };
    let max = f64::from(f32::MAX);
    let n = if n.is_nan() {
        0.0
    } else if n.is_infinite() {
        if n > 0.0 { max } else { -max }
    } else {
        n.clamp(-max, max)
    };
    let rounded = (n + 0.5).floor();
    rounded.is_finite().then_some(rounded)
}

fn compute_one(ty: &Type, c: &[Token], ctx: Option<&Ctx>) -> Option<Vec<Token>> {
    let single = match c {
        [t] => Some(t),
        _ => None,
    };
    match ty {
        Type::Length => length_px(c, ctx).map(px),
        Type::Percentage => match single {
            Some(t @ Token::Percentage(v)) if v.is_finite() => Some(vec![t.clone()]),
            _ => percentage_calc(c),
        },
        Type::LengthPercentage => match single {
            Some(t @ Token::Percentage(v)) if v.is_finite() => Some(vec![t.clone()]),
            Some(_) => length_px(c, ctx).map(px),
            None => lp_calc(c, ctx),
        },
        Type::Number => match single {
            Some(t @ Token::Number { value, .. }) if value.is_finite() => Some(vec![t.clone()]),
            Some(_) => None,
            None => {
                let n = match parse_math(c)? {
                    CalcValue::Number(n) => f64::from(crate::values::finite(n as f32)),
                    CalcValue::Later(scalc, Kind::Length(0)) => match resolve_calc(&scalc, ctx?) {
                        Resolved::Px(p) => f64::from(p),
                        Resolved::Percent(p) => f64::from(p),
                        Resolved::Calc(_) => return None,
                    },
                    _ => return None,
                };
                Some(vec![Token::Number {
                    value: n,
                    is_int: n.fract() == 0.0,
                }])
            }
        },
        Type::Integer => integer_value(c, ctx).map(|v| {
            vec![Token::Number {
                value: v,
                is_int: true,
            }]
        }),
        Type::Color => match parse_single_color(c)? {
            ColorValue::CurrentColor => Some(vec![Token::Ident("currentcolor".into())]),
            ColorValue::Deferred(toks) => Some(toks.to_vec()),
            // Canonical computed colour serialization (CSS Color 4 §15): rgb()/rgba().
            ColorValue::Color(col) => Some(tokenize(&crate::computed_value::color(col))),
        },
        Type::Angle => angle_deg(c, ctx).map(|deg| {
            vec![Token::Dimension {
                value: deg,
                is_int: false,
                unit: "deg".into(),
            }]
        }),
        Type::Time => time_seconds(c).map(|secs| {
            vec![Token::Dimension {
                value: secs,
                is_int: false,
                unit: "s".into(),
            }]
        }),
        Type::Resolution => resolution_dppx(c).map(|dppx| {
            vec![Token::Dimension {
                value: dppx,
                is_int: false,
                unit: "dppx".into(),
            }]
        }),
        Type::String => match single? {
            Token::String(s) => Some(vec![Token::String(s.clone())]),
            _ => None,
        },
        Type::Url => url_value(c).map(url_tokens),
        Type::Image => image_tokens(c, ctx),
        Type::TransformFunction => transform_value(c, ctx, false).map(|(v, _)| v),
        Type::TransformList => transform_value(c, ctx, true).map(|(v, _)| v),
        Type::CustomIdent => match single? {
            Token::Ident(i)
                if ![
                    "initial",
                    "inherit",
                    "unset",
                    "revert",
                    "revert-layer",
                    "default",
                ]
                .iter()
                .any(|k| i.eq_ignore_ascii_case(k)) =>
            {
                Some(vec![Token::Ident(i.clone())])
            }
            _ => None,
        },
        Type::Keyword(kw) => match single? {
            Token::Ident(i) if i.eq_ignore_ascii_case(kw) => {
                Some(vec![Token::Ident(kw.as_ref().to_string())])
            }
            _ => None,
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn syn(s: &str) -> Result<Syntax, String> {
        parse_syntax(s)
    }

    #[test]
    fn syntax_strings() {
        assert_eq!(syn("*"), Ok(Syntax::Universal));
        assert_eq!(syn(" * "), Ok(Syntax::Universal));
        assert_eq!(
            syn("<length>"),
            Ok(Syntax::Alts(vec![(Type::Length, Mult::One)]))
        );
        assert_eq!(
            syn("<length>+ | <color>#|<integer>"),
            Ok(Syntax::Alts(vec![
                (Type::Length, Mult::Space),
                (Type::Color, Mult::Comma),
                (Type::Integer, Mult::One),
            ]))
        );
        for ty in [
            "number",
            "percentage",
            "length-percentage",
            "angle",
            "time",
            "resolution",
            "string",
            "custom-ident",
            "url",
            "image",
            "transform-function",
            "transform-list",
        ] {
            assert!(syn(&format!("<{ty}>")).is_ok(), "{ty}");
        }
        assert_eq!(syn("<image># | none").unwrap().text(), "<image># | none");
        assert_eq!(
            syn("<transform-function>+ | none").unwrap().text(),
            "<transform-function>+ | none"
        );
        assert_eq!(syn("<transform-list>").unwrap().text(), "<transform-list>");
        let kw = |k: &str| Type::Keyword(Arc::from(k));
        assert_eq!(
            syn("auto | <length>"),
            Ok(Syntax::Alts(vec![
                (kw("auto"), Mult::One),
                (Type::Length, Mult::One),
            ]))
        );
        assert_eq!(
            syn("NONE | AUTO"),
            Ok(Syntax::Alts(vec![
                (kw("none"), Mult::One),
                (kw("auto"), Mult::One),
            ]))
        );
        assert_eq!(
            syn("foo+ | bar#"),
            Ok(Syntax::Alts(vec![
                (kw("foo"), Mult::Space),
                (kw("bar"), Mult::Comma),
            ]))
        );
    }

    #[test]
    fn unsupported_syntax_strings_are_rejected() {
        for s in [
            "",
            "<foo>",
            "<length",
            "* | <length>",
            "<length>++",
            "<length> +",
            "<length>#+",
            "<Length>",
            "<length> |",
            "| <length>",
            "<length> <color>",
            "auto auto",
            "auto +",
            "auto foo",
            "auto#+",
            "auto+baz",
            "123",
            "1foo",
            "\"x\"",
            "initial",
            "inherit",
            "unset",
            "revert",
            "revert-layer",
            "default",
            "initial | auto",
            "auto | default",
        ] {
            assert!(syn(s).is_err(), "{s:?} must be rejected");
        }
        assert!(syn(&format!("<length>{}", " ".repeat(MAX_SYNTAX_BYTES))).is_err());
    }

    fn rule(prelude: &str, body: &str) -> Option<(Arc<str>, Registration)> {
        parse_property_rule(&tokenize(prelude), &tokenize(body), &mut Vec::new())
    }

    fn val(syntax: &str, v: &str) -> Option<String> {
        let toks: Vec<Token> = tokenize(v)
            .into_iter()
            .filter(|t| *t != Token::Whitespace)
            .collect();
        let ctx = Ctx::new(10.0, 16.0, Viewport::default());
        compute(&syn(syntax).unwrap(), &toks, Some(&ctx)).map(|t| format!("{t:?}"))
    }

    #[test]
    fn valid_rules() {
        let (n, r) = rule(
            " --a ",
            "syntax: '<length>'; inherits: false; initial-value: 1in",
        )
        .unwrap();
        assert_eq!(&*n, "--a");
        assert!(!r.inherits);
        assert_eq!(
            r.initial,
            Some(Arc::new(VarValue {
                tokens: Arc::from(px(96.0)),
                tainted: false
            }))
        );
        let (_, r) = rule("--b", "syntax: \"*\"; inherits: TRUE").unwrap();
        assert!(r.inherits);
        assert_eq!(r.initial, None);
        let (_, r) = rule(
            "--c",
            "syntax: \"*\"; inherits: true; initial-value: 1px 2em",
        )
        .unwrap();
        assert_eq!(r.initial.map(|v| v.tokens.len()), Some(3));
        let (_, r) = rule(
            "--k",
            "syntax: 'AUTO | <length>'; inherits: false; initial-value: Auto",
        )
        .unwrap();
        assert_eq!(
            r.initial.map(|v| v.tokens.to_vec()),
            Some(vec![Token::Ident("auto".into())])
        );
        // The internal descriptor records a missing initial value for a typed syntax, and is
        // overridden by a later initial-value like any repeated descriptor.
        for body in [
            "syntax: '<length>'; inherits: false; -lodestone-initial-value: guaranteed-invalid",
            "syntax: '<length>'; inherits: false; -LODESTONE-INITIAL-VALUE: GUARANTEED-INVALID",
            "syntax: '<length>'; inherits: false; initial-value: 1px; -lodestone-initial-value: guaranteed-invalid",
        ] {
            let (_, r) = rule("--d", body).unwrap();
            assert_eq!(r.initial, None, "{body}");
        }
        let (_, r) = rule(
            "--d",
            "syntax: '<length>'; inherits: false; -lodestone-initial-value: guaranteed-invalid; initial-value: 1px",
        )
        .unwrap();
        assert_eq!(r.initial.map(|v| v.tokens.to_vec()), Some(px(1.0)));
    }

    #[test]
    fn invalid_rules() {
        let ok = "syntax: '<length>'; inherits: true; initial-value: 1px";
        assert!(rule("--a", ok).is_some());
        assert!(rule("a", ok).is_none(), "not a custom property name");
        assert!(rule("--", ok).is_none());
        assert!(rule("--a --b", ok).is_none());
        assert!(rule("", ok).is_none());
        assert!(rule("--a", "inherits: true; initial-value: 1px").is_none());
        assert!(rule("--a", "syntax: '<length>'; initial-value: 1px").is_none());
        assert!(
            rule("--a", "syntax: '<length>'; inherits: true").is_none(),
            "initial-value is required"
        );
        assert!(
            rule(
                "--a",
                "syntax: '<length>'; inherits: true; -lodestone-initial-value: yes"
            )
            .is_none(),
            "a malformed internal descriptor does not supply an initial value"
        );
        assert!(
            rule(
                "--a",
                "syntax: '*'; inherits: true; -lodestone-initial-value: yes"
            )
            .is_some(),
            "a malformed internal descriptor is ignored for the universal syntax"
        );
        assert!(rule("--a", "syntax: '*'; inherits: maybe").is_none());
        assert!(
            rule(
                "--a",
                "syntax: <length>; inherits: true; initial-value: 1px"
            )
            .is_none()
        );
        assert!(
            rule(
                "--a",
                "syntax: '<transform-list>'; inherits: true; initial-value: none"
            )
            .is_none()
        );
        for iv in [
            "1em",
            "1rem",
            "5vw",
            "var(--x)",
            "10%",
            "red",
            "calc(1em + 1px)",
            "",
        ] {
            let body = format!("syntax: '<length>'; inherits: true; initial-value: {iv}");
            assert!(rule("--a", &body).is_none(), "initial-value {iv:?}");
        }
        assert!(
            rule(
                "--a",
                "syntax: '*'; inherits: true; initial-value: var(--x)"
            )
            .is_none()
        );
        assert!(
            rule(
                "--a",
                "syntax: '<length-percentage>'; inherits: true; initial-value: 10%"
            )
            .is_some()
        );
        assert!(
            rule(
                "--a",
                "syntax: '<length>'; inherits: true; initial-value: calc(1in + 2px)"
            )
            .is_some()
        );
        assert!(
            rule(
                "--a",
                "syntax: 'auto auto'; inherits: true; initial-value: auto"
            )
            .is_none()
        );
        assert!(
            rule(
                "--a",
                "syntax: 'initial'; inherits: true; initial-value: initial"
            )
            .is_none(),
            "a CSS-wide keyword is not a keyword component"
        );
        assert!(
            rule(
                "--a",
                "syntax: 'default | auto'; inherits: true; initial-value: auto"
            )
            .is_none()
        );
        assert!(
            rule(
                "--a",
                "syntax: 'auto | <length>'; inherits: true; initial-value: none"
            )
            .is_none(),
            "the initial value must match the syntax"
        );
    }

    #[test]
    fn computed_values() {
        let d = |v: f64, u: &str| {
            format!(
                "{:?}",
                vec![Token::Dimension {
                    value: v,
                    is_int: false,
                    unit: u.into()
                }]
            )
        };
        assert_eq!(val("<length>", "2em"), Some(d(20.0, "px")));
        assert_eq!(val("<length>", "1rem"), Some(d(16.0, "px")));
        assert_eq!(val("<length>", "calc(1em + 2px)"), Some(d(12.0, "px")));
        assert_eq!(val("<length>", "5%"), None);
        assert_eq!(val("<length>", "5"), None);
        assert_eq!(val("<length>", "0"), Some(d(0.0, "px")));
        assert_eq!(val("<length> | <color>", "red"), val("<color>", "red"));
        assert_eq!(val("<length-percentage>", "5%"), val("<percentage>", "5%"));
        assert_eq!(val("<angle>", "0.5turn"), Some(d(180.0, "deg")));
        assert_eq!(val("<angle>", "0"), None);
        assert_eq!(val("<integer>", "2.5"), None);
        assert!(val("<integer>", "2").is_some());
        assert!(val("<number>", "2.5").is_some());
        assert!(val("<number>", "calc(1 + 2)").is_some());
        assert_eq!(val("<custom-ident>", "inherit"), None);
        assert!(val("<custom-ident>", "foo").is_some());
        assert!(
            val("<color>", "currentcolor")
                .unwrap()
                .contains("currentcolor")
        );
        assert!(val("<color>", "#f00").unwrap().contains("rgb"));
        assert!(val("<color>", "#f00").unwrap().contains("255.0"));
        assert!(val("<length>+", "1px 2em 3px").is_some());
        assert_eq!(val("<length>+", "1px, 2px"), None);
        assert!(val("<length>#", "1px, 2px").is_some());
        assert_eq!(val("<length>#", "1px 2px"), None);
        assert_eq!(val("<length>#", "1px,"), None);
        assert_eq!(val("<length>#", ""), None);
        assert_eq!(val("<length>", "1px 2px"), None);
        assert_eq!(
            val("auto | <length>", "auto"),
            Some(format!("{:?}", vec![Token::Ident("auto".to_string())]))
        );
        assert_eq!(
            val("AUTO", "Auto"),
            Some(format!("{:?}", vec![Token::Ident("auto".to_string())])),
            "keywords match ASCII case-insensitively and compute to the lowercase keyword"
        );
        assert_eq!(val("auto", "none"), None);
        assert_eq!(val("auto | <length>", "10px"), val("<length>", "10px"));
        assert_eq!(val("auto", "auto px"), None);
        assert_eq!(val("auto+", "auto px"), None);
        assert_eq!(val("auto+", ""), None);
        assert_eq!(val("auto#", "auto,"), None);
        assert_eq!(val("auto#", "auto auto"), None);
        assert!(val("auto+", "AUTO auto").is_some());
        assert!(val("auto#", "AUTO, auto").is_some());
        assert_eq!(val("none | auto", "initial"), None);
        assert!(val("*", "anything { goes }").is_some());
    }

    #[test]
    fn url_values_are_canonicalized() {
        let url = |syntax: &str, v: &str| {
            let toks: Vec<Token> = tokenize(v)
                .into_iter()
                .filter(|t| *t != Token::Whitespace)
                .collect();
            compute(
                &syn(syntax).unwrap(),
                &toks,
                Some(&Ctx::new(10.0, 16.0, Viewport::default())),
            )
            .map(|t| crate::computed_value::tokens_text(&t))
        };
        assert_eq!(
            url("<url>", "url(a.png)").as_deref(),
            Some(r#"url("a.png")"#)
        );
        assert_eq!(
            url("<url>", "url('a.png')").as_deref(),
            Some(r#"url("a.png")"#)
        );
        assert_eq!(
            url("<url>", "URL( https://x.test/a b )"),
            None,
            "a space in an unquoted url is a bad-url token"
        );
        assert_eq!(
            url("<url>", r#"url("https://x.test/a b.png")"#).as_deref(),
            Some(r#"url("https://x.test/a b.png")"#)
        );
        assert_eq!(
            url("<url>", r#"url("a\"b.png")"#).as_deref(),
            Some(r#"url("a\"b.png")"#),
            "quotes are escaped when serialized"
        );
        assert_eq!(url("<url>", "url()").as_deref(), Some(r#"url("")"#));
        assert_eq!(url("<url>", "url(a b)"), None, "bad url token");
        assert_eq!(url("<url>", r#"url("a" cross-origin)"#), None, "modifiers");
        assert_eq!(url("<url>", "red"), None);
        assert_eq!(url("<url>", r#""a.png""#), None);
        assert_eq!(url("<url>", "linear-gradient(red, blue)"), None);
        assert_eq!(url("<url>", "url(a) url(b)"), None);
        assert_eq!(
            url("<url>+", "url(a) url(b)").as_deref(),
            Some(r#"url("a") url("b")"#)
        );
        assert_eq!(
            url("<url>#", "url(a), url(b)").as_deref(),
            Some(r#"url("a"), url("b")"#)
        );
        assert_eq!(url("<url>#", "url(a) url(b)"), None);
        assert_eq!(
            url("none | <url>", "url(a)").as_deref(),
            Some(r#"url("a")"#)
        );
        assert_eq!(url("none | <url>", "none").as_deref(), Some("none"));
        // Relative URLs are accepted at computed-value time; a sheet's parser resolves them
        // against its base URL before the value is matched.
        assert_eq!(
            url("<url>", "url(img/a.png)").as_deref(),
            Some(r#"url("img/a.png")"#)
        );
        // A URL initial value may be relative.
        for init in ["url(a.png)", "url('a.png')", r#"url("a.png")"#] {
            let body = format!("syntax: '<url>'; inherits: true; initial-value: {init}");
            assert!(rule("--u", &body).is_some(), "{init:?}");
        }
        assert!(
            rule(
                "--u",
                "syntax: '<url>'; inherits: true; initial-value: none"
            )
            .is_none()
        );
    }

    #[test]
    fn url_robustness() {
        let long = format!("url({})", "a".repeat(20000));
        let hostile = [
            "url(",
            "url(a b)",
            "url(a\n)",
            r#"url("\0\7f")"#,
            r#"url("a" "b")"#,
            "url(a) url(",
            "url()",
            "url(())",
            "url(#frag)",
            "url(data:image/png;base64,AA==)",
            long.as_str(),
        ];
        for v in hostile {
            let _ = val("<url>", v);
            let _ = val("<url>+", v);
            let _ = val("<url>#", v);
            let _ = rule(
                "--u",
                &format!("syntax: '<url>'; inherits: true; initial-value: {v}"),
            );
        }
    }

    #[test]
    fn image_values_are_canonicalized() {
        let text = |syntax: &str, v: &str| {
            let toks: Vec<Token> = tokenize(v)
                .into_iter()
                .filter(|t| *t != Token::Whitespace)
                .collect();
            let ctx = Ctx::new(10.0, 16.0, Viewport::default());
            compute(&syn(syntax).unwrap(), &toks, Some(&ctx))
                .map(|t| crate::computed_value::tokens_text(&t))
        };
        // A url() image is the same canonical token as a <url>.
        assert_eq!(
            text("<image>", "url(a.png)").as_deref(),
            Some(r#"url("a.png")"#)
        );
        assert_eq!(
            text("<image>", r#"URL('a.png')"#).as_deref(),
            Some(r#"url("a.png")"#)
        );
        assert_eq!(text("<image>", "url()").as_deref(), Some(r#"url("")"#));
        // Gradients compute like computed background gradients: direction in degrees, colours
        // canonical, lengths resolved against the element, percentages kept.
        assert_eq!(
            text("<image>", "linear-gradient(red, blue)").as_deref(),
            Some("linear-gradient(rgb(255, 0, 0), rgb(0, 0, 255))")
        );
        assert_eq!(
            text("<image>", "linear-gradient(to right, red, blue)").as_deref(),
            Some("linear-gradient(90deg, rgb(255, 0, 0), rgb(0, 0, 255))")
        );
        assert_eq!(
            text(
                "<image>",
                "linear-gradient(90deg, red 1em, blue 50%, green 2px)"
            )
            .as_deref(),
            Some(
                "linear-gradient(90deg, rgb(255, 0, 0) 10px, rgb(0, 0, 255) 50%, rgb(0, 128, 0) 2px)"
            )
        );
        assert_eq!(
            text(
                "<image>",
                "radial-gradient(circle closest-side at 1em 20px, red, blue)"
            )
            .as_deref(),
            Some(
                "radial-gradient(circle closest-side at 10px 20px, rgb(255, 0, 0), rgb(0, 0, 255))"
            )
        );
        assert_eq!(
            text(
                "<image>",
                "conic-gradient(from 0.5turn at center, red, blue)"
            )
            .as_deref(),
            Some("conic-gradient(from 180deg, rgb(255, 0, 0), rgb(0, 0, 255))")
        );
        assert_eq!(
            text(
                "<image>",
                "repeating-linear-gradient(in oklab, currentcolor, red)"
            )
            .as_deref(),
            Some("repeating-linear-gradient(in oklab, currentcolor, rgb(255, 0, 0))")
        );
        // image-set(): URLs canonical, resolutions in dppx, type() kept.
        assert_eq!(
            text(
                "<image>",
                r#"image-set(url(a.png) 2x, "b.png" 96dpi, url(c.png) type("image/png"))"#
            )
            .as_deref(),
            Some(
                r#"image-set(url("a.png") 2x, url("b.png") 1x, url("c.png") 1x type("image/png"))"#
            )
        );
        assert_eq!(
            text("<image>", r#"-webkit-image-set(url(a.png) 1x)"#).as_deref(),
            Some(r#"image-set(url("a.png") 1x)"#)
        );
        // Multipliers and alternatives.
        assert_eq!(
            text("<image>+", "url(a.png) linear-gradient(red, blue)").as_deref(),
            Some(r#"url("a.png") linear-gradient(rgb(255, 0, 0), rgb(0, 0, 255))"#)
        );
        assert_eq!(
            text("<image>#", "url(a.png), url(b.png)").as_deref(),
            Some(r#"url("a.png"), url("b.png")"#)
        );
        assert_eq!(text("none | <image>", "NONE").as_deref(), Some("none"));
        assert_eq!(
            text("none | <image>", "url(a.png)").as_deref(),
            Some(r#"url("a.png")"#)
        );
        // Unsupported or invalid image values.
        let long = format!("url({})", "a".repeat(crate::background::MAX_URL_LEN + 1));
        assert_eq!(text("<image>", &long), None, "image URLs are capped");
        for bad in [
            "none",
            "red",
            r#""a.png""#,
            "10px",
            "url(a b)",
            r#"url("a" cross-origin)"#,
            "image(url(a.png))",
            "image-set(linear-gradient(red, blue) 1x)",
            "cross-fade(url(a), url(b), 50%)",
            "element(#a)",
            "paint(foo)",
            r#"src("a.png")"#,
            "linear-gradient(red)",
            "linear-gradient(red, blue, )",
            "radial-gradient()",
            "conic-gradient(red)",
            "linear-gradient(red, blue) url(a.png)",
            "url(a.png) url(b.png)",
            "image-set()",
            "image-set(url(a.png) 0x)",
            "image-set(url(a.png) 1x 2x)",
            "image-set(url(a.png) type(\"image/png\") type(\"image/png\"))",
            "image-set(url(a.png) type(\"x\")) extra",
            "linear-gradient(, red, blue)",
        ] {
            assert_eq!(text("<image>", bad), None, "{bad:?}");
        }
        // Initial values: absolute lengths and percentages are allowed; relative length units
        // are not computationally independent.
        let initial = |value: &str| {
            let body = format!("syntax: '<image>'; inherits: true; initial-value: {value}");
            rule("--i", &body).and_then(|(_, r)| {
                r.initial
                    .map(|v| crate::computed_value::tokens_text(&v.tokens))
            })
        };
        assert_eq!(
            initial("linear-gradient(red, blue)").as_deref(),
            Some("linear-gradient(rgb(255, 0, 0), rgb(0, 0, 255))")
        );
        assert_eq!(
            initial("linear-gradient(red 1in, blue 50%)").as_deref(),
            Some("linear-gradient(rgb(255, 0, 0) 96px, rgb(0, 0, 255) 50%)")
        );
        assert_eq!(initial("url(a.png)").as_deref(), Some(r#"url("a.png")"#));
        assert_eq!(
            initial("image-set(url(a.png) 2x)").as_deref(),
            Some(r#"image-set(url("a.png") 2x)"#)
        );
        assert_eq!(initial("linear-gradient(red 1em, blue)"), None);
        assert_eq!(
            initial("linear-gradient(calc(1em + 2px), blue)"),
            None,
            "a relative unit inside calc() is rejected"
        );
        assert_eq!(
            initial("linear-gradient(red calc(50% + 10px), blue)").as_deref(),
            Some("linear-gradient(rgb(255, 0, 0) calc(50% + 10px), rgb(0, 0, 255))")
        );
        assert_eq!(initial("none"), None);
        assert_eq!(initial("image(url(a.png))"), None);
        assert_eq!(initial("cross-fade(url(a), url(b), 50%)"), None);
        // A rule with syntax '<image>' needs an initial-value unless it is registered by script.
        assert!(rule("--i", "syntax: '<image>'; inherits: true").is_none());
        assert_eq!(
            register_property("--i", "<image>", true, Some("linear-gradient(red, blue)"))
                .unwrap()
                .syntax,
            "<image>"
        );
        assert_eq!(
            register_property("--i", "<image>", true, Some("none")),
            Err(RegistrationError::InitialValue)
        );
        assert_eq!(
            register_property(
                "--i",
                "<image>",
                true,
                Some("linear-gradient(red 1em, blue)")
            ),
            Err(RegistrationError::InitialValue)
        );
    }

    #[test]
    fn image_robustness() {
        let long = format!("url({})", "a".repeat(20000));
        let deep_grad = format!("linear-gradient(red {}px, blue)", "calc(".repeat(100));
        let many_stops = format!(
            "linear-gradient({})",
            (0..300)
                .map(|i| format!("rgb({i} 0 0)"))
                .collect::<Vec<_>>()
                .join(", ")
        );
        let many_options = format!(
            "image-set({})",
            (0..70)
                .map(|i| format!("url(a{i}.png) 1x"))
                .collect::<Vec<_>>()
                .join(", ")
        );
        let deep_set = format!("image-set({})", "(".repeat(200));
        let hostile = [
            "url(",
            "url(a b)",
            "url(())",
            r#"url("\0\7f")"#,
            long.as_str(),
            "image(",
            "image()",
            "image(url(a.png)",
            "image-set(",
            "image-set()",
            "image-set(,)",
            "image-set(url(a.png) 1x,)",
            "image-set(url(a.png) 1e400dppx)",
            "image-set(url(a.png) -1x)",
            "image-set(url(a.png) 1x type())",
            "image-set(url(a.png) 1x type(\"\\0\"))",
            "linear-gradient(",
            "linear-gradient()",
            "linear-gradient(red)",
            "linear-gradient(red,)",
            "linear-gradient(red 1e400px, blue)",
            "linear-gradient(1e400deg, red, blue)",
            "radial-gradient(circle at, red, blue)",
            "conic-gradient(from, red, blue)",
            deep_grad.as_str(),
            many_stops.as_str(),
            many_options.as_str(),
            deep_set.as_str(),
            "-webkit-gradient(linear, left top, right bottom, from(red))",
            "-webkit-gradient(radial, 0 0, 0, 0 0, 1e400, from(red), to(blue))",
        ];
        for v in hostile {
            let _ = val("<image>", v);
            let _ = val("<image>+", v);
            let _ = val("<image>#", v);
            let _ = rule(
                "--i",
                &format!("syntax: '<image>'; inherits: true; initial-value: {v}"),
            );
            let _ = register_property("--i", "<image>", true, Some(v));
        }
    }

    #[test]
    fn math_functions_in_typed_values() {
        let pct = |v: f64| format!("{:?}", vec![Token::Percentage(v)]);
        let deg = |v: f64| {
            format!(
                "{:?}",
                vec![Token::Dimension {
                    value: v,
                    is_int: false,
                    unit: "deg".into()
                }]
            )
        };
        let int = |v: f64| {
            format!(
                "{:?}",
                vec![Token::Number {
                    value: v,
                    is_int: true
                }]
            )
        };
        // `<percentage>`: only percentage math, folded to one percentage.
        assert_eq!(val("<percentage>", "calc(10% + 20%)"), Some(pct(30.0)));
        assert_eq!(val("<percentage>", "calc(50% * 2)"), Some(pct(100.0)));
        assert_eq!(val("<percentage>", "calc(100% - 40%)"), Some(pct(60.0)));
        assert_eq!(val("<percentage>", "min(70%, 30%)"), Some(pct(30.0)));
        assert_eq!(val("<percentage>", "max(70%, 30%)"), Some(pct(70.0)));
        assert_eq!(
            val("<percentage>", "clamp(0%, 120%, 100%)"),
            Some(pct(100.0))
        );
        assert_eq!(val("<percentage>", "round(up, 17%, 10%)"), Some(pct(20.0)));
        let third = f64::from(100.0_f32 / 3.0);
        assert_eq!(val("<percentage>", "calc(100% / 3)"), Some(pct(third)));
        assert_eq!(val("<percentage>", "calc(50% + 1px)"), None);
        assert_eq!(val("<percentage>", "calc(50% + 1em)"), None);
        assert_eq!(val("<percentage>", "calc(1 + 2)"), None);
        assert_eq!(val("<percentage>", "calc(1deg)"), None);
        assert_eq!(val("<percentage>", "calc(50% / 0)"), Some(pct(1e7)));
        assert_eq!(val("<percentage>", "calc(infinity * 1%)"), Some(pct(1e7)));

        // `<angle>`: folded to canonical degrees.
        assert_eq!(val("<angle>", "calc(0.5turn + 90deg)"), Some(deg(270.0)));
        assert_eq!(val("<angle>", "calc(30deg * 2)"), Some(deg(60.0)));
        assert_eq!(val("<angle>", "min(30deg, 60deg)"), Some(deg(30.0)));
        assert_eq!(
            val("<angle>", "calc(1rad)"),
            Some(deg(1.0_f64.to_degrees()))
        );
        assert_eq!(val("<angle>", "calc(100grad)"), Some(deg(90.0)));
        // 1em / 1px is 10 here, so the result is 300deg.
        assert_eq!(val("<angle>", "calc(1em / 1px * 30deg)"), Some(deg(300.0)));
        assert_eq!(val("<angle>", "calc(30deg + 1px)"), None);
        assert_eq!(val("<angle>", "calc(1 + 2)"), None);
        assert_eq!(val("<angle>", "calc(0)"), None);

        // `<integer>`: rounded (ties toward +infinity) per CSS Values 4 §10.12.
        assert_eq!(val("<integer>", "calc(2 * 3)"), Some(int(6.0)));
        assert_eq!(val("<integer>", "calc(2.5)"), Some(int(3.0)));
        assert_eq!(val("<integer>", "calc(-1.5)"), Some(int(-1.0)));
        assert_eq!(val("<integer>", "calc(1 / 2)"), Some(int(1.0)));
        assert_eq!(
            val("<integer>", "calc(1em / 1px)"),
            Some(int(10.0)),
            "relative units resolve at computed-value time"
        );
        assert_eq!(val("<integer>", "calc(1 + 2%)"), None);
        assert_eq!(val("<integer>", "calc(1deg)"), None);
        assert_eq!(val("<integer>", "calc(1px)"), None);

        // `<length-percentage>`: canonical calculations.
        let text = |syntax: &str, v: &str| {
            let toks: Vec<Token> = tokenize(v)
                .into_iter()
                .filter(|t| *t != Token::Whitespace)
                .collect();
            let ctx = Ctx::new(10.0, 16.0, Viewport::default());
            compute(&syn(syntax).unwrap(), &toks, Some(&ctx))
                .map(|t| crate::computed_value::tokens_text(&t))
        };
        assert_eq!(
            text("<length-percentage>", "calc(50% + 10px)").as_deref(),
            Some("calc(50% + 10px)")
        );
        assert_eq!(
            text("<length-percentage>", "calc(50% + 1em)").as_deref(),
            Some("calc(50% + 10px)"),
            "em resolves against the element"
        );
        assert_eq!(
            text("<length-percentage>", "calc(1in + 50%)").as_deref(),
            Some("calc(50% + 96px)")
        );
        assert_eq!(
            text("<length-percentage>", "calc(-10px - 20%)").as_deref(),
            Some("calc(-20% - 10px)")
        );
        assert_eq!(
            text("<length-percentage>", "calc(10% + 20%)").as_deref(),
            Some("30%")
        );
        assert_eq!(
            text("<length-percentage>", "calc(1em + 2px)").as_deref(),
            Some("12px")
        );
        assert_eq!(
            text("<length-percentage>", "calc(50% + 1px + 1%)").as_deref(),
            Some("calc(51% + 1px)")
        );
        assert_eq!(
            text("<length-percentage>", "min(50%, 100px)").as_deref(),
            Some("min(50%, 100px)")
        );
        assert_eq!(
            text("<length-percentage>", "calc(50% + 1vw)").as_deref(),
            Some("calc(50% + 8px)"),
            "viewport units resolve against the viewport"
        );
        // Nonlinear mixed calculations keep their computed form and tokenize back.
        let mixed = text("<length-percentage>", "round(up, 50%, 3px)").unwrap();
        assert!(mixed.starts_with("round("), "{mixed}");
        assert!(
            compute(
                &syn("<length-percentage>").unwrap(),
                &tokenize(&mixed)
                    .into_iter()
                    .filter(|t| *t != Token::Whitespace)
                    .collect::<Vec<_>>(),
                Some(&Ctx::new(10.0, 16.0, Viewport::default())),
            )
            .is_some()
        );
    }

    #[test]
    fn initial_values_with_math_functions() {
        let initial = |syntax: &str, value: &str| {
            let body = format!("syntax: '{syntax}'; inherits: true; initial-value: {value}");
            rule("--x", &body).and_then(|(_, r)| {
                r.initial
                    .map(|v| crate::computed_value::tokens_text(&v.tokens))
            })
        };
        assert_eq!(
            initial("<percentage>", "calc(10% + 5%)").as_deref(),
            Some("15%")
        );
        assert_eq!(
            initial("<percentage>", "max(10%, 20%)").as_deref(),
            Some("20%")
        );
        assert_eq!(initial("<percentage>", "calc(10% + 1px)"), None);
        assert_eq!(
            initial("<angle>", "calc(0.5turn + 10deg)").as_deref(),
            Some("190deg")
        );
        assert_eq!(initial("<angle>", "calc(1deg + 1em)"), None);
        assert_eq!(initial("<integer>", "calc(2 * 3)").as_deref(), Some("6"));
        assert_eq!(initial("<integer>", "calc(2.5)").as_deref(), Some("3"));
        assert_eq!(initial("<integer>", "calc(1em / 1px)"), None);
        assert_eq!(
            initial("<length-percentage>", "calc(50% + 10px)").as_deref(),
            Some("calc(50% + 10px)")
        );
        assert_eq!(
            initial("<length-percentage>", "calc(1in + 50%)").as_deref(),
            Some("calc(50% + 96px)")
        );
        assert_eq!(initial("<length-percentage>", "calc(50% + 1em)"), None);
        assert_eq!(
            initial("<length-percentage>", "min(50%, 100px)").as_deref(),
            Some("min(50%, 100px)")
        );
        assert_eq!(
            initial("<length-percentage>", "calc(100% / 0)").as_deref(),
            Some("10000000%")
        );
    }

    #[test]
    fn math_function_robustness() {
        let deep = format!("{}1{}", "calc(".repeat(100), ")".repeat(100));
        let many = format!("calc({})", vec!["1%"; 200].join(" + "));
        let hostile = [
            "calc(",
            "calc()",
            "calc(,)",
            "calc(50% + )",
            "min(",
            "min(50%,)",
            "clamp(1%, 2%)",
            "round(up, 50%, 0%)",
            "calc(1e400% + 1%)",
            "calc(-1e400% + 1%)",
            "calc(infinity * 1%)",
            "calc(NaN / 0)",
            "calc(10% / 0%)",
            "calc(10% % 2%)",
        ];
        for v in hostile
            .iter()
            .copied()
            .chain([deep.as_str(), many.as_str()])
        {
            for syntax in [
                "<percentage>",
                "<angle>",
                "<integer>",
                "<length-percentage>",
                "<time>",
                "<resolution>",
                "<string>",
            ] {
                let _ = val(syntax, v);
                let _ = rule(
                    "--x",
                    &format!("syntax: '{syntax}'; inherits: true; initial-value: {v}"),
                );
            }
        }
    }

    #[test]
    fn string_time_and_resolution_values() {
        let text = |syntax: &str, v: &str| {
            let toks: Vec<Token> = tokenize(v)
                .into_iter()
                .filter(|t| *t != Token::Whitespace)
                .collect();
            let ctx = Ctx::new(10.0, 16.0, Viewport::default());
            compute(&syn(syntax).unwrap(), &toks, Some(&ctx))
                .map(|t| crate::computed_value::tokens_text(&t))
        };
        // `<string>` is one string token, escapes resolved, other tokens rejected.
        assert_eq!(text("<string>", "\"hello\"").as_deref(), Some("\"hello\""));
        assert_eq!(
            text("<string>", "\"a b\"").as_deref(),
            Some("\"a b\""),
            "spaces inside a string stay"
        );
        assert_eq!(text("<string>", "hello"), None);
        assert_eq!(text("<string>", "'a' 'b'"), None);
        assert_eq!(text("<string>+", "'a' 'b'").as_deref(), Some("\"a\" \"b\""));
        assert_eq!(
            text("<string>", "\"unterminated").as_deref(),
            Some("\"unterminated\""),
            "EOF closes a string"
        );
        assert_eq!(
            text("<string>", "\"a\n"),
            None,
            "a newline makes a bad string"
        );
        // `<time>` computes to seconds, from a dimension or math.
        assert_eq!(text("<time>", "500ms").as_deref(), Some("0.5s"));
        assert_eq!(text("<time>", "2s").as_deref(), Some("2s"));
        assert_eq!(text("<time>", "calc(1s + 500ms)").as_deref(), Some("1.5s"));
        assert_eq!(text("<time>", "min(1s, 800ms)").as_deref(), Some("0.8s"));
        assert_eq!(text("<time>", "-1.5s").as_deref(), Some("-1.5s"));
        assert_eq!(text("<time>", "1deg"), None);
        assert_eq!(text("<time>", "1px"), None);
        assert_eq!(text("<time>", "1"), None);
        assert_eq!(text("<time>", "calc(1s + 1px)"), None);
        assert_eq!(
            text("<time>", "calc(1s / 0)").as_deref(),
            Some("340282346638528859811704183484516925440s")
        );
        // `<resolution>` computes to dppx, from a dimension or math.
        assert_eq!(text("<resolution>", "1x").as_deref(), Some("1dppx"));
        assert_eq!(text("<resolution>", "2dppx").as_deref(), Some("2dppx"));
        assert_eq!(text("<resolution>", "96dpi").as_deref(), Some("1dppx"));
        assert_eq!(
            text("<resolution>", "75.59055118110236dpcm").as_deref(),
            Some("2dppx")
        );
        assert_eq!(
            text("<resolution>", "calc(96dpi + 1x)").as_deref(),
            Some("2dppx")
        );
        assert_eq!(
            text("<resolution>", "min(2x, 3dppx)").as_deref(),
            Some("2dppx")
        );
        assert_eq!(text("<resolution>", "0x"), None);
        assert_eq!(text("<resolution>", "-1x"), None);
        assert_eq!(text("<resolution>", "2px"), None);
        assert_eq!(text("<resolution>", "1deg"), None);
        assert_eq!(text("<resolution>", "1"), None);
        assert_eq!(text("<resolution>", "calc(1x * 1px)"), None);
        assert_eq!(
            text("<resolution>", "calc(1x / 0)").as_deref(),
            Some("340282346638528859811704183484516925440dppx")
        );
        assert_eq!(text("<resolution>", "calc(1x - 1x)"), None);
    }

    #[test]
    fn string_time_and_resolution_initial_values() {
        let initial = |syntax: &str, value: &str| {
            let body = format!("syntax: '{syntax}'; inherits: true; initial-value: {value}");
            rule("--x", &body).and_then(|(_, r)| {
                r.initial
                    .map(|v| crate::computed_value::tokens_text(&v.tokens))
            })
        };
        assert_eq!(initial("<string>", "\"x\"").as_deref(), Some("\"x\""));
        assert_eq!(initial("<string>", "x"), None);
        assert_eq!(initial("<time>", "1s").as_deref(), Some("1s"));
        assert_eq!(
            initial("<time>", "calc(1s + 500ms)").as_deref(),
            Some("1.5s")
        );
        assert_eq!(initial("<time>", "1em"), None);
        assert_eq!(initial("<time>", "calc(1em + 1s)"), None);
        assert_eq!(initial("<resolution>", "2x").as_deref(), Some("2dppx"));
        assert_eq!(
            initial("<resolution>", "calc(96dpi + 1x)").as_deref(),
            Some("2dppx")
        );
        assert_eq!(initial("<resolution>", "0x"), None);
        assert_eq!(initial("<resolution>", "2px"), None);
    }

    #[test]
    fn transform_syntax_values() {
        let text = |syntax: &str, v: &str| {
            let toks: Vec<Token> = tokenize(v)
                .into_iter()
                .filter(|t| *t != Token::Whitespace)
                .collect();
            let ctx = Ctx::new(10.0, 16.0, Viewport::default());
            compute(&syn(syntax).unwrap(), &toks, Some(&ctx))
                .map(|t| crate::computed_value::tokens_text(&t))
        };
        assert_eq!(
            text("<transform-function>", "translate(1em, 2px)").as_deref(),
            Some("translate(10px, 2px)")
        );
        assert_eq!(
            text(
                "<transform-list>",
                "translate(1em) rotate(0.5turn) scaleX(2)"
            )
            .as_deref(),
            Some("translate(10px, 0px) rotate(180deg) scale(2, 1)")
        );
        assert_eq!(
            text("<transform-list>", "scale(2) TranslateX(3px)").as_deref(),
            Some("scale(2, 2) translate(3px, 0px)")
        );
        assert_eq!(text("<transform-function>", "scale(2) rotate(90deg)"), None);
        assert_eq!(text("<transform-function>", "none"), None);
        assert_eq!(text("<transform-list>", "none"), None);
        assert_eq!(text("<transform-list>", "bogus(1)"), None);
        assert_eq!(text("<transform-list>", "scale("), None);
        assert_eq!(
            text("none | <transform-list>", "NONE").as_deref(),
            Some("none")
        );
        assert_eq!(
            text("<transform-function>+", "scale(2) rotate(90deg)").as_deref(),
            Some("scale(2, 2) rotate(90deg)")
        );
        assert_eq!(
            text("<transform-function>#", "scale(2), rotate(90deg)").as_deref(),
            Some("scale(2, 2), rotate(90deg)")
        );
        assert_eq!(
            text(
                "<transform-list>#",
                "scale(2) rotate(90deg), translateX(1px)"
            )
            .as_deref(),
            Some("scale(2, 2) rotate(90deg), translate(1px, 0px)")
        );
        assert_eq!(
            text("<transform-function>#", "scale(2) rotate(90deg)"),
            None
        );
        assert_eq!(text("<transform-function>#", "scale(2),"), None);
        assert_eq!(text("<transform-function>#", ",scale(2)"), None);
        assert_eq!(
            text("<transform-function>#", "scale(2),,rotate(1deg)"),
            None
        );
        let ok = "rotate(1deg) ".repeat(MAX_TRANSFORM_FUNCTIONS);
        assert!(text("<transform-list>", &ok).is_some());
        let too_many = "rotate(1deg) ".repeat(MAX_TRANSFORM_FUNCTIONS + 1);
        assert_eq!(text("<transform-list>", &too_many), None);
        assert_eq!(text("<transform-function>+", &too_many), None);
        let many_commas = vec!["scale(2)"; MAX_TRANSFORM_FUNCTIONS + 1].join(",");
        assert_eq!(text("<transform-function>#", &many_commas), None);
        // 3D functions compute to matrix3d, as for the transform property.
        assert!(
            text("<transform-function>", "translateZ(10px)")
                .unwrap()
                .starts_with("matrix3d(")
        );
        assert!(
            text("<transform-function>", "perspective(100px)")
                .unwrap()
                .starts_with("matrix3d(")
        );
    }

    #[test]
    fn transform_initial_values() {
        let initial = |syntax: &str, value: &str| {
            let body = format!("syntax: '{syntax}'; inherits: true; initial-value: {value}");
            rule("--x", &body).and_then(|(_, r)| {
                r.initial
                    .map(|v| crate::computed_value::tokens_text(&v.tokens))
            })
        };
        assert_eq!(
            initial("<transform-list>", "translate(1in, 10%) rotate(0.5turn)").as_deref(),
            Some("translate(96px, 10%) rotate(180deg)")
        );
        assert_eq!(
            initial("<transform-function>", "scaleX(2)").as_deref(),
            Some("scale(2, 1)")
        );
        assert_eq!(
            initial("<transform-list>", "translate(calc(1in + 2px))").as_deref(),
            Some("translate(98px, 0px)")
        );
        assert_eq!(initial("<transform-function>", "scaleX(2) scaleY(3)"), None);
        assert_eq!(initial("<transform-list>", "none"), None);
        assert_eq!(initial("<transform-list>", "translate(1em)"), None);
        assert_eq!(initial("<transform-list>", "translate(1vw)"), None);
        assert_eq!(
            initial("<transform-list>", "translate(calc(1em + 2px))"),
            None
        );
        assert_eq!(initial("<transform-function>", "translateZ(1em)"), None);
        assert_eq!(initial("<transform-function>", "perspective(1em)"), None);
        assert!(
            initial("<transform-function>", "perspective(1in)")
                .unwrap()
                .starts_with("matrix3d(")
        );
        assert_eq!(initial("<transform-list>", "bogus(1)"), None);
        assert_eq!(
            initial("<transform-list>", "translate(1px, 2px, 3px)"),
            None
        );
        // The function cap applies to initial values too.
        let too_many = "rotate(1deg) ".repeat(MAX_TRANSFORM_FUNCTIONS + 1);
        assert_eq!(initial("<transform-list>", &too_many), None);
    }

    #[test]
    fn transform_robustness() {
        let deep = format!("{}1px{}", "calc(".repeat(100), ")".repeat(100));
        let many = "rotate(1deg) ".repeat(MAX_TRANSFORM_FUNCTIONS + 5);
        let commas = vec!["scale(2)"; MAX_TRANSFORM_FUNCTIONS + 5].join(",");
        let hostile = [
            "",
            "none",
            "()",
            "translate(",
            "translate(10px",
            "translate(10px))",
            "translate(10px, )",
            "translate(1px 2px)",
            "scale(1e999)",
            "translate(1e999px, -1e999px)",
            "rotate(1e999deg)",
            "translate(1px, 2px, 3px)",
            "matrix(1, 2, 3)",
            "foo(1)",
            "scale(2),",
            ",scale(2)",
            "scale(2),,scale(3)",
            "scale(2) none",
            "none scale(2)",
        ];
        let ctx = Ctx::new(10.0, 16.0, Viewport::default());
        for v in hostile
            .into_iter()
            .chain([deep.as_str(), many.as_str(), commas.as_str()])
        {
            let toks: Vec<Token> = tokenize(v)
                .into_iter()
                .filter(|t| *t != Token::Whitespace)
                .collect();
            for syntax in [
                "<transform-function>",
                "<transform-list>",
                "<transform-function>+",
                "<transform-function>#",
                "<transform-list>#",
            ] {
                let syn = syn(syntax).unwrap();
                let _ = compute(&syn, &toks, Some(&ctx));
                let _ = compute(&syn, &toks, None);
                let _ = rule(
                    "--x",
                    &format!("syntax: '{syntax}'; inherits: true; initial-value: {v}"),
                );
            }
        }
    }
}
