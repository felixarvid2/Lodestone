//! CSS Environment Variables (`env()`), following CSS Environment Variables Module Level 1.
//!
//! # Model
//!
//! - The user-agent variables `safe-area-inset-top`, `-right`, `-bottom`, `-left` and
//!   `safe-area-max-inset-top`, `-right`, `-bottom`, `-left` are always defined. They are 0 by
//!   default; the embedder sets them through [`Environment`] (an engine view setting). Negative
//!   or non-finite values count as 0. None of them takes integer indices.
//! - `titlebar-area-x`, `titlebar-area-y`, `titlebar-area-width`, `titlebar-area-height` and
//!   `keyboard-inset-top`, `-right`, `-bottom`, `-left`, `-width`, `-height` are undefined: an
//!   `env()` that names one uses its fallback, or is invalid at computed-value time without one.
//! - Names are matched ASCII case-insensitively. An `env()` with integer index tokens after the
//!   name never matches a user-agent variable (none defines indices), so its fallback applies.
//! - `env()` is a substitution function like `var()`: it works in any property value, inside
//!   `calc()` and inside custom properties, and is substituted at computed-value time to a
//!   `<length>` in px. The declaration's `env()` syntax is checked at parse time, the rest of the
//!   value after substitution. The nesting cap is [`crate::custom::MAX_VAR_NESTING`] (shared
//!   with `var()` fallbacks).
//! - `env()` is valid in the values of `@media` queries (and in the conditions of stylesheets
//!   gated by `<link media>` / `@import`). Size queries also substitute `env()` in length math
//!   at evaluation time. Container conditions do not have viewport insets.
//!
//! # Not supported
//!
//! - User-defined environment variables (the spec leaves them to the UA), and the embedder
//!   setting for `titlebar-area-*` / `keyboard-inset-*` (always undefined).

use std::sync::Arc;

use crate::tokenizer::Token;

/// Values of the user-agent CSS environment variables that the embedder can set, in CSS px
/// (see the module documentation). Negative or non-finite values count as 0.
#[derive(Copy, Clone, Debug, Default, PartialEq)]
pub struct Environment {
    /// Whether this document was parsed with scripting enabled. Read by media queries only.
    pub scripting: bool,
    pub safe_area_inset_top: f32,
    pub safe_area_inset_right: f32,
    pub safe_area_inset_bottom: f32,
    pub safe_area_inset_left: f32,
    pub safe_area_max_inset_top: f32,
    pub safe_area_max_inset_right: f32,
    pub safe_area_max_inset_bottom: f32,
    pub safe_area_max_inset_left: f32,
}

/// A negative, non-finite or huge value counts as 0 / the largest finite value.
fn sane_px(v: f32) -> f32 {
    if v.is_finite() && v > 0.0 { v } else { 0.0 }
}

impl Environment {
    /// This environment with every inset finite and not negative.
    pub(crate) fn sane(self) -> Environment {
        Environment {
            scripting: self.scripting,
            safe_area_inset_top: sane_px(self.safe_area_inset_top),
            safe_area_inset_right: sane_px(self.safe_area_inset_right),
            safe_area_inset_bottom: sane_px(self.safe_area_inset_bottom),
            safe_area_inset_left: sane_px(self.safe_area_inset_left),
            safe_area_max_inset_top: sane_px(self.safe_area_max_inset_top),
            safe_area_max_inset_right: sane_px(self.safe_area_max_inset_right),
            safe_area_max_inset_bottom: sane_px(self.safe_area_max_inset_bottom),
            safe_area_max_inset_left: sane_px(self.safe_area_max_inset_left),
        }
    }

    /// The value in px of the user-agent environment variable `name` (`None`: undefined, or
    /// `indices`: integer index tokens followed the name, which no user-agent variable takes).
    pub(crate) fn lookup(&self, name: &str, indices: bool) -> Option<f32> {
        if indices || !name.is_ascii() {
            return None;
        }
        let e = self.sane();
        Some(match name.to_ascii_lowercase().as_str() {
            "safe-area-inset-top" => e.safe_area_inset_top,
            "safe-area-inset-right" => e.safe_area_inset_right,
            "safe-area-inset-bottom" => e.safe_area_inset_bottom,
            "safe-area-inset-left" => e.safe_area_inset_left,
            "safe-area-max-inset-top" => e.safe_area_max_inset_top,
            "safe-area-max-inset-right" => e.safe_area_max_inset_right,
            "safe-area-max-inset-bottom" => e.safe_area_max_inset_bottom,
            "safe-area-max-inset-left" => e.safe_area_max_inset_left,
            // `titlebar-area-*` and `keyboard-inset-*` are undefined (fallback applies).
            _ => return None,
        })
    }
}

/// The substituted token of a defined environment variable: `<value>px`.
pub(crate) fn px_token(value: f32) -> Token {
    Token::Dimension {
        value: f64::from(sane_px(value)),
        is_int: false,
        unit: "px".to_string(),
    }
}

/// True when `name` is a valid `<custom-ident>` for an environment variable name: CSS-wide
/// keywords and `default` are reserved and make the `env()` invalid at parse time.
pub(crate) fn is_valid_name(name: &str) -> bool {
    !name.is_empty()
        && !matches!(
            name.to_ascii_lowercase().as_str(),
            "initial" | "inherit" | "unset" | "default" | "revert" | "revert-layer"
        )
}

/// A parsed `env()` call: the variable name, whether integer indices follow it, the fallback
/// tokens and the index just past the closing `)` (see [`parse_env_call`]).
pub(crate) type EnvCall<'a> = (Arc<str>, bool, Option<&'a [Token]>, usize);

/// Parses a complete `env( <custom-ident> <integer>* [, <fallback>]? )` call starting at
/// `toks[0]` (a `Function` token named `env`). `toks` holds no whitespace (the media query
/// parser strips it). Returns the name, whether integer indices follow it, the fallback tokens
/// (`None` when there is no comma; `Some(&[])` for an empty fallback) and the index just past
/// the closing `)`. `None` when the call is malformed or unclosed.
pub(crate) fn parse_env_call(toks: &[Token]) -> Option<EnvCall<'_>> {
    let Some(Token::Function(n)) = toks.first() else {
        return None;
    };
    if !n.eq_ignore_ascii_case("env") {
        return None;
    }
    let (end, closed) = crate::parser::skip_block(toks, 0);
    if !closed || end > toks.len() {
        return None;
    }
    let inner = &toks[1..end - 1];
    let name = match inner.first()? {
        Token::Ident(s) if is_valid_name(s) => Arc::from(s.as_str()),
        _ => return None,
    };
    let mut i = 1;
    let mut indices = false;
    while let Some(Token::Number { is_int: true, .. }) = inner.get(i) {
        indices = true;
        i += 1;
    }
    let fallback = match inner.get(i) {
        None => None,
        Some(Token::Comma) => Some(&inner[i + 1..]),
        Some(_) => return None,
    };
    Some((name, indices, fallback, end))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lookup_and_sanity() {
        let e = Environment {
            safe_area_inset_top: 10.0,
            safe_area_inset_right: -5.0,
            safe_area_inset_bottom: f32::NAN,
            safe_area_inset_left: f32::INFINITY,
            safe_area_max_inset_top: 24.0,
            ..Environment::default()
        };
        let e = e.sane();
        assert_eq!(e.safe_area_inset_top, 10.0);
        assert_eq!(e.safe_area_inset_right, 0.0);
        assert_eq!(e.safe_area_inset_bottom, 0.0);
        assert_eq!(e.safe_area_inset_left, 0.0);
        assert_eq!(e.lookup("safe-area-inset-top", false), Some(10.0));
        assert_eq!(e.lookup("SAFE-AREA-MAX-INSET-TOP", false), Some(24.0));
        assert_eq!(e.lookup("safe-area-inset-top", true), None);
        assert_eq!(e.lookup("titlebar-area-x", false), None);
        assert_eq!(e.lookup("keyboard-inset-width", false), None);
        assert_eq!(e.lookup("safe-area-inset-top\u{e9}", false), None);
    }

    #[test]
    fn env_call_grammar() {
        let toks = crate::tokenizer::tokenize("env(safe-area-inset-top)");
        let toks: Vec<Token> = toks
            .into_iter()
            .filter(|t| *t != Token::Whitespace)
            .collect();
        let (name, indices, fallback, end) = parse_env_call(&toks).unwrap();
        assert_eq!(&*name, "safe-area-inset-top");
        assert!(!indices);
        assert_eq!(fallback, None);
        assert_eq!(end, toks.len());
        for bad in [
            "env()",
            "env(1px)",
            "env(inherit)",
            "env(safe-area-inset-top x)",
            "env(safe-area-inset-top",
        ] {
            let toks: Vec<Token> = crate::tokenizer::tokenize(bad)
                .into_iter()
                .filter(|t| *t != Token::Whitespace)
                .collect();
            assert!(parse_env_call(&toks).is_none(), "{bad}");
        }
    }
}
