//! The text of a specified value, as CSSOM gives it ("serialize a CSS value"): one spelling for
//! what can be written in many. Keywords, functions and units are in lower case, numbers in
//! their shortest form, a length of zero has its unit, sRGB colours are `rgb()`, and there is
//! one space where one can be. A value with `var()` and a custom property stay as written.
use super::shorthand;
use crate::{
    attr::is_math,
    computed_value::{color, ident, number, string},
    parser,
    tokenizer::{self, Token},
    values::{ColorValue, parse_single_color},
};

// Keep small nonzero values and avoid expanding e.g. 1e300 to 301 digits.
pub(super) fn numeric(v: f64) -> String {
    if v == 0.0 {
        return "0".into();
    }
    if (1e-6..1e21).contains(&v.abs()) {
        return v.to_string();
    }
    let exp = format!("{v:e}");
    let (a, b) = exp.split_once('e').unwrap_or((&exp, "0"));
    format!("{a}e{:+03}", b.parse::<i32>().unwrap_or(0))
}

/// Writes the name `v`, most of which need no escape.
fn push_ident(out: &mut String, v: &str) {
    let plain = |b: u8| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_');
    if v.starts_with(|c: char| c.is_ascii_alphabetic()) && v.bytes().all(plain) {
        out.push_str(v);
    } else {
        out.push_str(&ident(v));
    }
}

pub(crate) fn push_number(out: &mut String, v: f64) {
    use std::fmt::Write;
    // Most are whole, and those are shorter to write as such. The rest is as `numeric` has it.
    let whole = v as i32;
    let _ = match f64::from(whole) == v {
        true => write!(out, "{whole}"),
        false => out.write_str(&numeric(v)),
    };
}

/// `v` in lower case.
fn lower(v: &str) -> std::borrow::Cow<'_, str> {
    match v.bytes().any(|b| b.is_ascii_uppercase()) {
        true => v.to_ascii_lowercase().into(),
        false => v.into(),
    }
}

pub(super) fn token_text(out: &mut String, t: &Token, units: bool) {
    use Token::*;
    match t {
        Ident(v) => push_ident(out, v),
        Function(v) => {
            push_ident(out, v);
            out.push('(');
        }
        String(v) => out.push_str(&string(v)),
        Url(v) => {
            out.push_str("url(");
            out.push_str(&string(v));
            out.push(')');
        }
        Number { value, .. } => push_number(out, *value),
        Percentage(v) => {
            push_number(out, *v);
            out.push('%');
        }
        Dimension { value, unit, .. } => {
            push_number(out, *value);
            match units {
                true => push_ident(out, &lower(unit)),
                false => push_ident(out, unit),
            }
        }
        Delim(c) => out.push(*c),
        _ => out.push_str(&crate::computed_value::tokens_text(std::slice::from_ref(t))),
    }
}

/// Whether a number that is not in a function is a length there, so that it is zero.
fn length(name: &str) -> bool {
    matches!(
        name,
        "width"
            | "min-width"
            | "max-width"
            | "height"
            | "min-height"
            | "max-height"
            | "left"
            | "right"
            | "top"
            | "bottom"
            | "inline-size"
            | "block-size"
            | "min-inline-size"
            | "max-inline-size"
            | "min-block-size"
            | "max-block-size"
            | "flex-basis"
            | "font-size"
            | "text-indent"
            | "letter-spacing"
            | "word-spacing"
            | "outline"
            | "outline-width"
            | "outline-offset"
            | "gap"
            | "row-gap"
            | "column-gap"
            | "column-width"
            | "margin"
            | "size"
            | "bleed"
            | "padding"
            | "inset"
            | "border"
            | "border-top"
            | "border-right"
            | "border-bottom"
            | "border-left"
            | "border-width"
            | "border-spacing"
            | "border-radius"
            | "box-shadow"
            | "text-shadow"
            | "background-position"
            | "background-position-x"
            | "background-position-y"
            | "background-size"
            | "object-position"
            | "perspective"
            | "perspective-origin"
            | "transform-origin"
            | "translate"
    ) || name.starts_with("margin-")
        || name.starts_with("padding-")
        || name.starts_with("inset-")
        || name.starts_with("scroll-margin")
        || name.starts_with("scroll-padding")
        || name.starts_with("border-") && (name.ends_with("-width") || name.ends_with("-radius"))
        || name == "corner"
        || name.starts_with("corner-")
}

/// Whether a serialized part of a corner value is a `<corner-shape-value>`.
fn is_corner_shape(part: &str) -> bool {
    let lower = part.to_ascii_lowercase();
    matches!(
        lower.as_str(),
        "round" | "bevel" | "squircle" | "scoop" | "square" | "notch"
    ) || lower.starts_with("superellipse(")
}

/// The corner shorthand kind of `property`: shape-only and number of corners.
fn corner_kind(property: &str) -> Option<(bool, usize)> {
    Some(match property {
        "corner-shape" => (true, 4),
        "corner-top-shape"
        | "corner-right-shape"
        | "corner-bottom-shape"
        | "corner-left-shape"
        | "corner-block-start-shape"
        | "corner-block-end-shape"
        | "corner-inline-start-shape"
        | "corner-inline-end-shape" => (true, 2),
        "corner" => (false, 4),
        "corner-top"
        | "corner-right"
        | "corner-bottom"
        | "corner-left"
        | "corner-block-start"
        | "corner-block-end"
        | "corner-inline-start"
        | "corner-inline-end" => (false, 2),
        "corner-top-left"
        | "corner-top-right"
        | "corner-bottom-right"
        | "corner-bottom-left"
        | "corner-start-start"
        | "corner-start-end"
        | "corner-end-start"
        | "corner-end-end" => (false, 1),
        _ => return None,
    })
}

fn collapse_corner(parts: &[&str]) -> String {
    let mut v = parts.to_vec();
    if v.len() == 4 && v[1] == v[3] {
        v.pop();
    }
    if v.len() == 3 && v[0] == v[2] {
        v.pop();
    }
    if v.len() == 2 && v[0] == v[1] {
        v.pop();
    }
    v.join(" ")
}

fn expand_corner_parts(parts: &[&str], n: usize) -> Option<Vec<String>> {
    Some(match (n, parts) {
        (1, [a]) => vec![(*a).to_owned()],
        (2, [a]) => vec![(*a).to_owned(), (*a).to_owned()],
        (2, [a, b]) => vec![(*a).to_owned(), (*b).to_owned()],
        (4, [a]) => vec![(*a).to_owned(); 4],
        (4, [a, b]) => vec![
            (*a).to_owned(),
            (*b).to_owned(),
            (*a).to_owned(),
            (*b).to_owned(),
        ],
        (4, [a, b, c]) => vec![
            (*a).to_owned(),
            (*b).to_owned(),
            (*c).to_owned(),
            (*b).to_owned(),
        ],
        (4, [a, b, c, d]) => vec![
            (*a).to_owned(),
            (*b).to_owned(),
            (*c).to_owned(),
            (*d).to_owned(),
        ],
        _ => return None,
    })
}

/// Canonical text of a corner sizing or shaping shorthand (CSS Borders 4 §3.8, §3.9): the
/// shape block first, then the radius block. Initial components are omitted; both omitted is
/// `0px`.
fn whole_corner(property: &str, parts: &[&str]) -> Option<String> {
    let (shape_only, n) = corner_kind(property)?;
    let mut shapes: Vec<&str> = Vec::new();
    let mut h: Vec<&str> = Vec::new();
    let mut v: Vec<&str> = Vec::new();
    let mut slash = false;
    // Each component kind: 1 = shape, 2 = radius or slash.
    let mut blocks: Vec<u8> = Vec::new();
    for &part in parts {
        let kind = if part == "/" || !is_corner_shape(part) {
            2
        } else {
            1
        };
        if blocks.last() != Some(&kind) {
            blocks.push(kind);
        }
        if part == "/" {
            if slash || h.is_empty() {
                return None;
            }
            slash = true;
        } else if kind == 1 {
            shapes.push(part);
        } else if slash {
            v.push(part);
        } else {
            h.push(part);
        }
    }
    if blocks.len() > 2 || (slash && (h.is_empty() || v.is_empty())) {
        return None;
    }
    let shape = if shapes.is_empty() || shapes.iter().all(|s| s.eq_ignore_ascii_case("round")) {
        None
    } else {
        let vals = expand_corner_parts(&shapes, n)?;
        Some(collapse_corner(
            &vals.iter().map(String::as_str).collect::<Vec<_>>(),
        ))
    };
    if shape_only {
        if shapes.is_empty() {
            return None;
        }
        let vals = expand_corner_parts(&shapes, n)?;
        return Some(collapse_corner(
            &vals.iter().map(String::as_str).collect::<Vec<_>>(),
        ));
    }
    let zero = |s: &str| s == "0px" || s == "0";
    let radius = if (h.is_empty() && v.is_empty())
        || (h.iter().all(|s| zero(s)) && v.iter().all(|s| zero(s)))
    {
        None
    } else if n == 1 {
        if slash {
            if h.len() != 1 || v.len() != 1 {
                return None;
            }
            let (a, b) = (h[0], v[0]);
            Some(if a == b {
                a.to_owned()
            } else {
                format!("{a} {b}")
            })
        } else {
            match h.as_slice() {
                [a] => Some((*a).to_owned()),
                [a, b] => Some(if a == b {
                    (*a).to_owned()
                } else {
                    format!("{a} {b}")
                }),
                _ => return None,
            }
        }
    } else {
        let hs = expand_corner_parts(&h, n)?;
        let vs = if slash {
            expand_corner_parts(&v, n)?
        } else {
            hs.clone()
        };
        let ht = collapse_corner(&hs.iter().map(String::as_str).collect::<Vec<_>>());
        let vt = collapse_corner(&vs.iter().map(String::as_str).collect::<Vec<_>>());
        Some(if ht == vt { ht } else { format!("{ht} / {vt}") })
    };
    match (shape, radius) {
        (Some(s), Some(r)) => Some(format!("{s} {r}")),
        (Some(s), None) => Some(s),
        (None, Some(r)) => Some(r),
        (None, None) => Some("0px".into()),
    }
}

/// The unit that a zero has among the arguments of `function`.
fn unit_in(function: &str) -> &'static str {
    match function {
        "translate" | "translateX" | "translateY" | "translateZ" | "translate3d"
        | "perspective" | "blur" | "drop-shadow" | "inset" | "polygon" => "px",
        "rotate" | "rotateX" | "rotateY" | "rotateZ" | "skew" | "skewX" | "skewY"
        | "hue-rotate" => "deg",
        _ => "",
    }
}

/// The name of a function: in lower case, but for the transforms along one axis.
fn function(name: &str) -> String {
    let lower = name.to_ascii_lowercase();
    match lower.strip_suffix(['x', 'y', 'z']) {
        Some(stem @ ("translate" | "scale" | "rotate" | "skew")) => {
            format!("{stem}{}", lower[stem.len()..].to_ascii_uppercase())
        }
        _ => lower,
    }
}

/// Whether the names in the value are those of the author, which keep their case.
fn names(property: &str) -> bool {
    matches!(
        property,
        "font"
            | "font-family"
            | "font-palette"
            | "font-variant-alternates"
            | "animation"
            | "animation-name"
            | "animation-timeline"
            | "will-change"
            | "transition"
            | "transition-property"
            | "content"
            | "page"
            | "anchor-name"
            | "anchor-scope"
            | "position-anchor"
            | "position-area"
            | "position-try"
            | "position-try-fallbacks"
            | "quotes"
            | "timeline-scope"
            | "view-transition-name"
            | "view-transition-class"
    ) || [
        "grid",
        "counter-",
        "container",
        "list-style",
        "scroll-timeline",
        "view-timeline",
    ]
    .iter()
    .any(|p| property.starts_with(p))
}

fn wide(keyword: &str) -> bool {
    ["inherit", "initial", "unset", "revert", "revert-layer"]
        .iter()
        .any(|w| keyword.eq_ignore_ascii_case(w))
}

/// The sRGB colour written at the start of `tokens`, and how many of them it takes. A keyword
/// is none of them: it stays one.
fn srgb(tokens: &[Token]) -> Option<(String, usize)> {
    let end = match &tokens[0] {
        Token::Hash { .. } => 1,
        Token::Function(f)
            if ["rgb", "rgba", "hsl", "hsla", "hwb"]
                .iter()
                .any(|n| f.eq_ignore_ascii_case(n)) =>
        {
            parser::skip_block(tokens, 0).0
        }
        _ => return None,
    };
    // The parsers of colours take no spaces.
    let own = tokens[..end].iter().filter(|t| **t != Token::Whitespace);
    match parse_single_color(&own.cloned().collect::<Vec<_>>())? {
        ColorValue::Color(c) => Some((color(c), end)),
        _ => None,
    }
}

/// A family name of one word needs no quotes, unless it means something else without them.
fn family(name: &str) -> String {
    const GENERIC: [&str; 14] = [
        "serif",
        "sans-serif",
        "monospace",
        "cursive",
        "fantasy",
        "system-ui",
        "ui-serif",
        "ui-sans-serif",
        "ui-monospace",
        "ui-rounded",
        "math",
        "emoji",
        "fangsong",
        "default",
    ];
    let plain = name.starts_with(|c: char| c.is_ascii_alphabetic())
        && name
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_'))
        && !wide(name)
        && !GENERIC.iter().any(|g| name.eq_ignore_ascii_case(g));
    match plain {
        true => name.to_owned(),
        false => string(name),
    }
}

/// Most nested anchor functions the specified-value serializer follows.
const MAX_ANCHOR_TEXT_DEPTH: usize = 16;

/// The top-level components of an anchor function's argument: single tokens or whole
/// `(...)` / `function(...)` groups, without whitespace between them.
fn anchor_components(toks: &[Token]) -> Option<Vec<&[Token]>> {
    let mut out = Vec::new();
    let mut i = 0;
    while i < toks.len() {
        if toks[i] == Token::Whitespace {
            i += 1;
            continue;
        }
        let end = match toks[i] {
            Token::Function(_) | Token::LParen => {
                let (end, closed) = crate::parser::skip_block(toks, i);
                if !closed {
                    return None;
                }
                end
            }
            _ => i + 1,
        };
        out.push(&toks[i..end]);
        i = end;
    }
    Some(out)
}

/// The `<dashed-ident>` anchor name of a component, if it is one.
fn anchor_name(comp: &[Token]) -> Option<&str> {
    match comp {
        [Token::Ident(v)] if v.starts_with("--") && v.len() > 2 => Some(v),
        _ => None,
    }
}

/// The canonical `<anchor-size>` keyword of a component, if it is one.
fn anchor_size_keyword(comp: &[Token]) -> Option<&'static str> {
    let [Token::Ident(v)] = comp else {
        return None;
    };
    match v.to_ascii_lowercase().as_str() {
        "width" => Some("width"),
        "height" => Some("height"),
        "block" => Some("block"),
        "inline" => Some("inline"),
        "self-block" => Some("self-block"),
        "self-inline" => Some("self-inline"),
        _ => None,
    }
}

/// The canonical text of an `<anchor-side>` component of `anchor()`: a keyword, a
/// `<percentage>` (a math function keeps its function form) or a percentage math function.
fn anchor_side_text(comp: &[Token], limit: usize) -> Option<String> {
    match comp {
        [Token::Percentage(p)] => {
            if !p.is_finite() {
                return None;
            }
            let mut out = String::new();
            push_number(&mut out, *p);
            out.push('%');
            (out.len() <= limit).then_some(out)
        }
        [Token::Ident(v)] => {
            let low = v.to_ascii_lowercase();
            matches!(
                low.as_str(),
                "inside"
                    | "outside"
                    | "left"
                    | "right"
                    | "top"
                    | "bottom"
                    | "start"
                    | "end"
                    | "self-start"
                    | "self-end"
                    | "center"
            )
            .then_some(low)
        }
        [Token::Function(f), ..] if crate::fold::is_math(f) => {
            let (text, used) = crate::fold::serialize_math_anchored(comp, limit, 0)?;
            (used == comp.len()).then_some(text)
        }
        _ => None,
    }
}

/// An anchor function's fallback: a nested `anchor()` / `anchor-size()`, a math function
/// (which may hold anchor terms), or a `<length-percentage>` token with unitless zero as
/// `0px`.
fn anchor_fallback_text(toks: &[Token], limit: usize, depth: usize) -> Option<String> {
    let toks = crate::custom::trim_whitespace(toks);
    if let Some(Token::Function(name)) = toks.first() {
        if name.eq_ignore_ascii_case("anchor") || name.eq_ignore_ascii_case("anchor-size") {
            let (text, used) = anchor_function_text(toks, limit, depth + 1)?;
            return (used == toks.len()).then_some(text);
        }
        if crate::fold::is_math(name) {
            let (text, used) = crate::fold::serialize_math_anchored(toks, limit, depth)?;
            return (used == toks.len()).then_some(text);
        }
    }
    if let [Token::Number { value: 0.0, .. }] = toks {
        return Some("0px".into());
    }
    let [t] = toks else {
        return None;
    };
    let mut out = String::new();
    token_text(&mut out, t, true);
    (out.len() <= limit).then_some(out)
}

/// The canonical specified-value text of the `anchor()` or `anchor-size()` function at the
/// start of `toks` (CSS Anchor Positioning 1 §3.1, §5.1), and how many tokens it used.
/// The anchor name comes first (`anchor(--foo inside)`), the side or size keyword is in lower
/// case, and fallbacks keep their math functions and nested anchor functions.
pub(crate) fn anchor_function_text(
    toks: &[Token],
    limit: usize,
    depth: usize,
) -> Option<(String, usize)> {
    if depth > MAX_ANCHOR_TEXT_DEPTH || limit == 0 {
        return None;
    }
    let Some(Token::Function(name)) = toks.first() else {
        return None;
    };
    let is_anchor = name.eq_ignore_ascii_case("anchor");
    let is_size = name.eq_ignore_ascii_case("anchor-size");
    if !is_anchor && !is_size {
        return None;
    }
    let (end, closed) = crate::parser::skip_block(toks, 0);
    if !closed || end < 2 || end > toks.len() {
        return None;
    }
    let inner = &toks[1..end - 1];
    let args = crate::gradient::split_commas(inner);
    let mut out = String::new();
    if is_size && crate::custom::trim_whitespace(inner).is_empty() {
        out.push_str("anchor-size()");
        return (out.len() <= limit).then_some((out, end));
    }
    if args.is_empty() || args.len() > 2 {
        return None;
    }
    let first = crate::custom::trim_whitespace(args[0]);
    if first.is_empty() {
        return None;
    }
    let parts = anchor_components(first)?;
    if is_size {
        let mut anchor_name_part = None;
        let mut size = None;
        let mut is_first_args = !parts.is_empty();
        for comp in &parts {
            if let Some(n) = anchor_name(comp) {
                if anchor_name_part.is_some() {
                    is_first_args = false;
                    break;
                }
                anchor_name_part = Some(n);
            } else if let Some(k) = anchor_size_keyword(comp) {
                if size.is_some() {
                    is_first_args = false;
                    break;
                }
                size = Some(k);
            } else {
                is_first_args = false;
                break;
            }
        }
        if args.len() == 1 && (!is_first_args || (anchor_name_part.is_none() && size.is_none())) {
            // A lone `<length-percentage>` fallback: `anchor-size(10px)`.
            if parts.len() != 1 || anchor_name_part.is_some() || size.is_some() {
                return None;
            }
            let fallback = anchor_fallback_text(first, limit, depth)?;
            out.push_str("anchor-size(");
            out.push_str(&fallback);
            out.push(')');
            return (out.len() <= limit).then_some((out, end));
        }
        if !is_first_args || (anchor_name_part.is_none() && size.is_none()) {
            return None;
        }
        out.push_str("anchor-size(");
        let mut wrote = false;
        if let Some(n) = anchor_name_part {
            push_ident(&mut out, n);
            wrote = true;
        }
        if let Some(k) = size {
            if wrote {
                out.push(' ');
            }
            out.push_str(k);
        }
        if let Some(fb) = args.get(1) {
            out.push_str(", ");
            out.push_str(&anchor_fallback_text(
                crate::custom::trim_whitespace(fb),
                limit,
                depth,
            )?);
        }
        out.push(')');
    } else {
        let (name, side) = match parts.as_slice() {
            [a] => {
                if anchor_name(a).is_some() {
                    return None;
                }
                (None, anchor_side_text(a, limit)?)
            }
            [a, b] => match (anchor_name(a), anchor_name(b)) {
                (Some(n), None) => (Some(n), anchor_side_text(b, limit)?),
                (None, Some(n)) => (Some(n), anchor_side_text(a, limit)?),
                _ => return None,
            },
            _ => return None,
        };
        out.push_str("anchor(");
        if let Some(n) = name {
            push_ident(&mut out, n);
            out.push(' ');
        }
        out.push_str(&side);
        if let Some(fb) = args.get(1) {
            out.push_str(", ");
            out.push_str(&anchor_fallback_text(
                crate::custom::trim_whitespace(fb),
                limit,
                depth,
            )?);
        }
        out.push(')');
    }
    (out.len() <= limit).then_some((out, end))
}

/// The text of `source` as the value of `property`, whose name is known and in lower case.
/// `tokens` are those of `source`. `None` when it is longer than `limit`.
pub(super) fn value(
    property: &str,
    source: &str,
    tokens: &[Token],
    limit: usize,
) -> Option<String> {
    if property.starts_with("--")
        || matches!(property, "initial-value" | "unicode-range")
        || tokens.iter().any(|t| {
            matches!(t, Token::Function(n)
                if ["var", "env", "attr"].iter().any(|f| n.eq_ignore_ascii_case(f)))
        })
    {
        return Some(source.to_owned());
    }
    // A system font keyword is a keyword, not a family name, so it serializes in lower case.
    if property == "font"
        && let [Token::Ident(v)] = tokens
        && let Some(keyword) = crate::properties::system_font_keyword(v)
    {
        return Some(keyword.to_owned());
    }
    // A descriptor of an at-rule has names of its own.
    let own_names = names(property)
        || !matches!(property, "size" | "inherits")
            && tokens
                .iter()
                .any(|t| matches!(t, Token::Ident(_) | Token::Function(_)))
            && crate::properties::longhands_of(property).is_none();
    let one = tokens.len() == 1;
    let zero = length(property);
    let families = matches!(property, "font" | "font-family");
    let mut out = String::with_capacity(source.len() + 8);
    // The functions and brackets around the token; the names in some of them are the author's.
    let mut around: Vec<(&'static str, bool, bool)> = Vec::new();
    // Where each part between spaces outside functions starts, and each comma.
    let mut parts = Vec::new();
    let mut space = false;
    let mut prev = &Token::Comma;
    let mut i = 0;
    while i < tokens.len() {
        use Token::*;
        let t = &tokens[i];
        i += 1;
        if t == &Whitespace {
            space = true;
            continue;
        }
        let &(unit, inner_names, math) = around.last().unwrap_or(&("", own_names, false));
        let slash = matches!(t, Delim('/')) || math && matches!(t, Delim('*'));
        let closed = matches!(prev, RParen | RBracket | Url(_) | String(_));
        if (space || slash || closed)
            && !out.is_empty()
            && !matches!(t, Comma | RParen | RBracket)
            && !out.ends_with(['(', '['])
        {
            out.push(' ');
            if around.is_empty() {
                parts.push(out.len());
            }
        }
        space = slash || t == &Comma;
        prev = t;
        if let Some((text, n)) = srgb(&tokens[i - 1..]) {
            out.push_str(&text);
            i += n - 1;
            prev = &RParen;
            continue;
        }
        match t {
            Ident(v) if !v.starts_with("--") && (!inner_names || one && wide(v)) => {
                push_ident(&mut out, &lower(v))
            }
            String(v) if families && around.is_empty() => out.push_str(&family(v)),
            Number { value: 0.0, .. } if around.is_empty() && zero => out.push_str("0px"),
            Number { value: 0.0, .. } => {
                out.push('0');
                out.push_str(unit);
            }
            Function(f) => {
                if f.eq_ignore_ascii_case("anchor") || f.eq_ignore_ascii_case("anchor-size") {
                    let start = i - 1;
                    if let Some((text, used)) =
                        anchor_function_text(&tokens[start..], limit.saturating_sub(out.len()), 1)
                    {
                        out.push_str(&text);
                        i = start + used;
                        prev = &tokens[i - 1];
                        if out.len() > limit {
                            return None;
                        }
                        continue;
                    }
                }
                if crate::fold::is_math(f) {
                    let start = i - 1;
                    if let Some((text, used)) = crate::fold::serialize_math(
                        &tokens[start..],
                        limit.saturating_sub(out.len()),
                    ) {
                        out.push_str(&text);
                        i = start + used;
                        prev = &tokens[i - 1];
                        if out.len() > limit {
                            return None;
                        }
                        continue;
                    }
                }
                let f = function(f);
                let math = math || is_math(&f);
                let names = own_names
                    || matches!(
                        f.as_str(),
                        "counter" | "counters" | "anchor" | "anchor-size"
                    );
                push_ident(&mut out, &f);
                out.push('(');
                around.push((unit_in(&f), names, math));
            }
            LParen | LBrace => {
                around.push(("", inner_names, math));
                token_text(&mut out, t, true);
            }
            LBracket => {
                around.push(("", true, false));
                out.push('[');
            }
            RParen | RBrace | RBracket => {
                around.pop();
                token_text(&mut out, t, true);
            }
            _ => token_text(&mut out, t, true),
        }
        if out.len() > limit {
            return None;
        }
    }
    if !has_parts(property) {
        return Some(out);
    }
    let end = out.len();
    let ends = parts.iter().chain([&end]);
    let list: Vec<&str> = [0]
        .iter()
        .chain(&parts)
        .zip(ends)
        .map(|(&from, &to)| out[from..to].trim_end())
        .collect();
    Some(whole(property, &list).unwrap_or(out))
}

/// Whether `part` is a length: what a border has as its width, and a shadow for its place.
fn is_length(part: &str) -> bool {
    part.starts_with(|c: char| c.is_ascii_digit() || matches!(c, '-' | '+' | '.'))
        || matches!(part, "thin" | "medium" | "thick")
        || part.split_once('(').is_some_and(|(f, _)| is_math(f))
}

/// Whether [`whole`] looks at the parts of a value of `property`.
fn has_parts(property: &str) -> bool {
    let first = property
        .split_once('-')
        .map_or(property, |(first, _)| first);
    matches!(
        first,
        "flex"
            | "opacity"
            | "fill"
            | "stroke"
            | "stop"
            | "flood"
            | "background"
            | "object"
            | "outline"
            | "border"
            | "box"
            | "text"
            | "margin"
            | "padding"
            | "inset"
            | "scroll"
            | "gap"
            | "overflow"
            | "overscroll"
            | "corner"
            | "initial"
            | "place"
            | "scale"
    )
}

/// The text of a value of these parts where that is not the parts as they are.
fn whole(property: &str, parts: &[&str]) -> Option<String> {
    if corner_kind(property).is_some() {
        return whole_corner(property, parts);
    }
    let simple = |parts: &[&str]| !parts.iter().any(|p| *p == "/" || p.ends_with(','));
    Some(match property {
        "flex" => match shorthand::longhands(property, &parts.join(" ")) {
            Some(all) if !wide(parts[0]) => {
                let zero = |v: &str| if v == "0" { "0px".into() } else { v.to_owned() };
                format!("{} {} {}", all[0].1, all[1].1, zero(&all[2].1))
            }
            _ => return None,
        },
        "opacity" | "fill-opacity" | "stroke-opacity" | "stop-opacity" | "flood-opacity" => {
            let percent: f64 = parts[0].strip_suffix('%')?.parse().ok()?;
            number(percent / 100.0)
        }
        "background-repeat" => match parts {
            ["repeat", "no-repeat"] => "repeat-x".into(),
            ["no-repeat", "repeat"] => "repeat-y".into(),
            [a, b] if a == b => (*a).into(),
            _ => return None,
        },
        "background-position" | "object-position" => match parts {
            ["top" | "bottom"] => format!("center {}", parts[0]),
            [one] if !wide(one) => format!("{one} center"),
            _ => return None,
        },
        "outline" | "border" | "border-top" | "border-right" | "border-bottom" | "border-left" => {
            const STYLES: [&str; 11] = [
                "none", "hidden", "dotted", "dashed", "solid", "double", "groove", "ridge",
                "inset", "outset", "auto",
            ];
            let place = |part: &&&str| match **part {
                p if is_length(p) => 0,
                p if STYLES.contains(&p) => 1,
                _ => 2,
            };
            if parts.is_sorted_by_key(|p| place(&p)) {
                return None;
            }
            let mut sorted: Vec<&&str> = parts.iter().collect();
            sorted.sort_by_key(place);
            sorted.into_iter().copied().collect::<Vec<_>>().join(" ")
        }
        "box-shadow" | "text-shadow" => {
            let place = |part: &&str| match part.trim_end_matches(',') {
                "inset" => 2,
                p if is_length(p) => 1,
                _ => 0,
            };
            let mut shadows = Vec::new();
            for shadow in parts.split_inclusive(|p| p.ends_with(',')) {
                let mut sorted = shadow.to_vec();
                sorted.sort_by_key(place);
                let sorted: Vec<&str> = sorted.iter().map(|p| p.trim_end_matches(',')).collect();
                shadows.push(sorted.join(" "));
            }
            shadows.join(", ")
        }
        "margin" | "padding" | "inset" | "border-width" | "border-style" | "border-color"
        | "border-radius" | "scroll-margin" | "scroll-padding"
            if simple(parts) =>
        {
            let mut parts = parts.to_vec();
            if parts.len() == 4 && parts[1] == parts[3] {
                parts.pop();
            }
            if parts.len() == 3 && parts[0] == parts[2] {
                parts.pop();
            }
            if parts.len() == 2 && parts[0] == parts[1] {
                parts.pop();
            }
            parts.join(" ")
        }
        "gap"
        | "overflow"
        | "overscroll-behavior"
        | "place-content"
        | "place-items"
        | "place-self"
        | "margin-block"
        | "margin-inline"
        | "padding-block"
        | "padding-inline"
        | "inset-block"
        | "inset-inline"
        | "scale" => match parts {
            [a, b] if a == b => (*a).into(),
            _ => return None,
        },
        // Canonical order is the number first (`drop 1.23` serializes as `1.23 drop`).
        "initial-letter" => match parts {
            [keyword, number] if matches!(*keyword, "drop" | "raise") => {
                format!("{number} {keyword}")
            }
            _ => return None,
        },
        _ => return None,
    })
}

/// [`value`] of a text that has no tokens yet.
pub(super) fn text(property: &str, source: &str, limit: usize) -> Option<String> {
    // A comment before the first token is outside the value. Keep comments that separate the
    // tokens of a custom property.
    let mut source = source;
    while let Some((_, tail)) = source.strip_prefix("/*").and_then(|s| s.split_once("*/")) {
        source = tail.trim_start_matches(|c: char| c.is_ascii_whitespace());
    }
    value(property, source, &tokenizer::tokenize(source), limit)
}
