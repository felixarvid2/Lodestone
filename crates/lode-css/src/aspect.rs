//! `aspect-ratio` (CSS Box Sizing 4 §7): parsing of the specified value. The computed value is
//! [`crate::ComputedStyle::aspect_ratio`]; the sizing maths is in `lode-layout`.
//!
//! Grammar: `auto || <ratio>` with `<ratio> = <number> [ / <number> ]?` (so `auto`, `16 / 9`,
//! `1.5`, `auto 4/3` and `4/3 auto`). Deliberate deviations: both numbers must be positive and
//! finite (the spec also admits `0` and infinity as degenerate ratios; here only `0 / 0` is
//! accepted, as `auto`, and every other zero part is invalid), `calc()` is not accepted, and the
//! computed ratio is clamped to [`MIN_ASPECT_RATIO`]..=[`MAX_ASPECT_RATIO`] so that hostile
//! values like `1e30 / 1e-30` cannot overflow later arithmetic. `auto` next to a ratio is kept
//! as a flag ([`crate::ComputedStyle::aspect_ratio_auto`]): the ratio then applies to the content
//! box (as a natural ratio does) whatever `box-sizing` is, and a replaced element prefers its
//! natural ratio.

use crate::tokenizer::Token;

/// Smallest width / height kept (a documented cap, see docs/SECURITY_MODEL.md).
pub const MIN_ASPECT_RATIO: f32 = 1e-6;
/// Largest width / height kept.
pub const MAX_ASPECT_RATIO: f32 = 1e6;

fn number(t: &Token) -> Option<f64> {
    match t {
        Token::Number { value, .. } if value.is_finite() => Some(*value),
        _ => None,
    }
}

/// `<ratio>` from `toks` (no whitespace): `Some(None)` is the degenerate `0 / 0`.
/// Keep both terms for CSSOM, independently of the scalar used for sizing.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Ratio {
    pub value: f32,
    pub terms: [f32; 2],
}
fn parse_ratio(toks: &[&Token]) -> Option<Option<Ratio>> {
    let (w, h) = match toks {
        [w] => (number(w)?, 1.0),
        [w, Token::Delim('/'), h] => (number(w)?, number(h)?),
        _ => return None,
    };
    if w < 0.0 || h < 0.0 {
        return None;
    }
    if w == 0.0 && h == 0.0 {
        return Some(None);
    }
    if w == 0.0 || h == 0.0 {
        return None;
    }
    let r = (w / h).clamp(f64::from(MIN_ASPECT_RATIO), f64::from(MAX_ASPECT_RATIO));
    let value = r as f32;
    let terms = [w as f32, h as f32];
    let terms = if terms[0].is_finite()
        && terms[1].is_finite()
        && terms[0] / terms[1] == value
        && terms[0] >= 1e-6
        && terms[1] >= 1e-6
    {
        terms
    } else {
        [value, 1.0]
    };
    Some(Some(Ratio { value, terms }))
}

/// The specified `aspect-ratio`: the outer `None` is invalid, the inner one is `auto`; the flag
/// says that `auto` came with a ratio (`auto && <ratio>`).
pub(crate) fn parse_aspect_ratio(toks: &[Token]) -> Option<(Option<Ratio>, bool)> {
    let toks: Vec<&Token> = toks.iter().filter(|t| **t != Token::Whitespace).collect();
    let is_auto = |t: &Token| matches!(t, Token::Ident(s) if s.eq_ignore_ascii_case("auto"));
    match toks.as_slice() {
        [] => None,
        [a] if is_auto(a) => Some((None, false)),
        [a, rest @ ..] if is_auto(a) => parse_ratio(rest).map(|r| (r, r.is_some())),
        [rest @ .., a] if is_auto(a) => parse_ratio(rest).map(|r| (r, r.is_some())),
        all => parse_ratio(all).map(|r| (r, false)),
    }
}
