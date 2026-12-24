//! The value quirks of documents in quirks mode (<https://quirks.spec.whatwg.org/>): lengths
//! without a unit (§3.2) and colours without a `#` (§3.1).
//!
//! A sheet is parsed without knowing the mode of the documents that use it. A declaration that
//! is valid only with a quirk is kept and marked ([`crate::Declaration`]'s `quirk`), and the
//! cascade leaves it out unless the document is in quirks mode.

use crate::tokenizer::Token;

/// In front of a property in the user agent sheet: the declaration is for quirks mode only.
pub(crate) const PREFIX: &str = "-internal-quirk-";

/// The properties whose lengths can lack a unit.
fn takes_bare_lengths(name: &str) -> bool {
    matches!(
        name,
        "background-position"
            | "border-spacing"
            | "border-top-width"
            | "border-right-width"
            | "border-bottom-width"
            | "border-left-width"
            | "border-width"
            | "bottom"
            | "clip"
            | "font-size"
            | "height"
            | "left"
            | "letter-spacing"
            | "margin"
            | "margin-top"
            | "margin-right"
            | "margin-bottom"
            | "margin-left"
            | "max-height"
            | "max-width"
            | "min-height"
            | "min-width"
            | "padding"
            | "padding-top"
            | "padding-right"
            | "padding-bottom"
            | "padding-left"
            | "right"
            | "text-indent"
            | "top"
            | "vertical-align"
            | "width"
            | "word-spacing"
    )
}

/// The properties whose colours can lack the `#`.
fn takes_bare_colors(name: &str) -> bool {
    matches!(
        name,
        "background-color"
            | "border-color"
            | "border-top-color"
            | "border-right-color"
            | "border-bottom-color"
            | "border-left-color"
            | "color"
    )
}

/// The colour `t` is without a `#`, if any (§3.1): three or six hexadecimal digits. What starts
/// with a digit is filled up to six with zeros in front, as in browsers (`123` is `#000123`).
fn bare_color(t: &Token) -> Option<Token> {
    let (digits, filled) = match t {
        Token::Ident(s) => (s.clone(), false),
        Token::Number {
            value,
            is_int: true,
        } if (0.0..1e6).contains(value) => (format!("{value:.0}"), true),
        Token::Dimension {
            value,
            is_int: true,
            unit,
        } if (0.0..1e6).contains(value) => (format!("{value:.0}{unit}"), true),
        _ => return None,
    };
    let value = match digits.len() {
        n if filled && n < 6 => format!("{digits:0>6}"),
        3 | 6 => digits,
        _ => return None,
    };
    value
        .bytes()
        .all(|b| b.is_ascii_hexdigit())
        .then_some(Token::Hash {
            value,
            is_id: false,
        })
}

/// The value `toks` of the property `name` as it would be written without quirks, or `None` when
/// no quirk of the property applies. White space is already gone.
pub(crate) fn plain_value(name: &str, toks: &[Token]) -> Option<Vec<Token>> {
    let (lengths, colors) = (takes_bare_lengths(name), takes_bare_colors(name));
    if !lengths && !colors {
        return None;
    }
    let mut changed = false;
    let mut depth = 0usize;
    let mut out = Vec::with_capacity(toks.len());
    for t in toks {
        match t {
            // `rect()` is the one function whose lengths can lack a unit.
            Token::Function(n) if !(name == "clip" && n.eq_ignore_ascii_case("rect")) => depth += 1,
            Token::LParen => depth += 1,
            Token::RParen => depth = depth.saturating_sub(1),
            _ => {}
        }
        let plain = if depth > 0 {
            None
        } else if colors {
            bare_color(t)
        } else if let Token::Number { value, is_int } = t {
            Some(Token::Dimension {
                value: *value,
                is_int: *is_int,
                unit: "px".into(),
            })
        } else {
            None
        };
        changed |= plain.is_some();
        out.push(plain.unwrap_or_else(|| t.clone()));
    }
    changed.then_some(out)
}

/// The text of the value `toks` of the property `name` as it would be written without quirks.
pub(crate) fn plain_text(name: &str, toks: &[Token]) -> Option<String> {
    let toks: Vec<Token> = (toks.iter())
        .filter(|t| **t != Token::Whitespace)
        .cloned()
        .collect();
    let parts: Option<Vec<String>> = plain_value(name, &toks)?
        .iter()
        .map(|t| match t {
            Token::Ident(s) => Some(s.clone()),
            Token::Hash { value, .. } => Some(format!("#{value}")),
            Token::Number { value, .. } => Some(value.to_string()),
            Token::Percentage(value) => Some(format!("{value}%")),
            Token::Dimension { value, unit, .. } => Some(format!("{value}{unit}")),
            _ => None,
        })
        .collect();
    Some(parts?.join(" "))
}

/// Which of the margins that `ua` says are the user agent's are quirky: they do not count at the
/// start and the end of a table cell, nor at the start of the `body`. This is what browsers do;
/// no standard describes it.
pub(crate) fn quirky_margins(name: &str, ua: (bool, bool)) -> (bool, bool) {
    let both = matches!(name, "p" | "pre" | "listing" | "plaintext" | "xmp");
    let top = both
        || matches!(
            name,
            "h1" | "h2"
                | "h3"
                | "h4"
                | "h5"
                | "h6"
                | "ul"
                | "ol"
                | "menu"
                | "dir"
                | "dl"
                | "blockquote"
        );
    (ua.0 && top, ua.1 && both)
}
