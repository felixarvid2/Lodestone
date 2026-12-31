//! `aspect-ratio` (CSS Box Sizing 4 §7): parsing of the specified value. The computed value is
//! [`crate::ComputedStyle::aspect_ratio`]; the sizing maths is in `lode-layout`.
//!
//! Grammar: `auto || <ratio>` with `<ratio> = <number> [ / <number> ]?` (so `auto`, `16 / 9`,
//! `1.5`, `auto 4/3` and `4/3 auto`). Deliberate deviations: both numbers must be positive and
//! finite (the spec also admits `0` and infinity as degenerate ratios; here only `0 / 0` is
//! accepted, as `auto`, and every other zero part is invalid), and the computed ratio is clamped
//! to [`MIN_ASPECT_RATIO`]..=[`MAX_ASPECT_RATIO`] so that hostile values like `1e30 / 1e-30`
//! cannot overflow later arithmetic. `auto` next to a ratio is kept as a flag
//! ([`crate::ComputedStyle::aspect_ratio_auto`]): the ratio then applies to the content box (as a
//! natural ratio does) whatever `box-sizing` is, and a replaced element prefers its natural
//! ratio. A math function in a number is resolved at computed-value time.

use crate::tokenizer::Token;
use crate::values::{Ctx, SpecNumber, components, finite};

/// Smallest width / height kept (a documented cap, see docs/SECURITY_MODEL.md).
pub const MIN_ASPECT_RATIO: f32 = 1e-6;
/// Largest width / height kept.
pub const MAX_ASPECT_RATIO: f32 = 1e6;

/// The computed `<ratio>`: a scalar for sizing and both terms for CSSOM.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Ratio {
    pub value: f32,
    pub terms: [f32; 2],
}

/// A specified `<ratio>`: its two numbers may need the element's units.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct SpecRatio {
    pub w: SpecNumber,
    pub h: SpecNumber,
}

/// The computed ratio of resolved terms `w` and `h`; `None` for an invalid ratio (`0` with a
/// non-zero part, a negative part or a non-finite part). The degenerate `0 / 0` is `None` too:
/// it computes to `auto`.
pub(crate) fn make_ratio(w: f64, h: f64) -> Option<Ratio> {
    let w = f64::from(finite(w as f32));
    let h = f64::from(finite(h as f32));
    if w < 0.0 || h < 0.0 || w == 0.0 || h == 0.0 {
        return None;
    }
    let r = (w / h).clamp(f64::from(MIN_ASPECT_RATIO), f64::from(MAX_ASPECT_RATIO));
    let value = r as f32;
    let mut terms = [w as f32, h as f32];
    if !(terms[0].is_finite()
        && terms[1].is_finite()
        && terms[0] / terms[1] == value
        && terms[0] >= 1e-6
        && terms[1] >= 1e-6)
    {
        terms = [value, 1.0];
    }
    Some(Ratio { value, terms })
}

fn number(c: &[Token]) -> Option<SpecNumber> {
    match c {
        [Token::Number { value, .. }] if value.is_finite() => Some(SpecNumber::Known(*value)),
        [Token::Function(_), ..] => SpecNumber::from_math(c),
        _ => None,
    }
}

/// `<ratio>` from components (whitespace-free): `Some(None)` is the degenerate `0 / 0`.
fn parse_ratio(comps: &[&[Token]]) -> Option<Option<SpecRatio>> {
    let (w, h) = match comps {
        [w] => (number(w)?, SpecNumber::Known(1.0)),
        [w, [Token::Delim('/')], h] => (number(w)?, number(h)?),
        _ => return None,
    };
    let (wv, hv) = match (&w, &h) {
        (SpecNumber::Known(w), SpecNumber::Known(h)) => (Some(*w), Some(*h)),
        (SpecNumber::Known(w), _) => (Some(*w), None),
        (_, SpecNumber::Known(h)) => (None, Some(*h)),
        _ => (None, None),
    };
    if wv.is_some_and(|v| v < 0.0) || hv.is_some_and(|v| v < 0.0) {
        return None;
    }
    if let (Some(w), Some(h)) = (wv, hv) {
        if w == 0.0 && h == 0.0 {
            return Some(None);
        }
        if w == 0.0 || h == 0.0 {
            return None;
        }
    }
    Some(Some(SpecRatio { w, h }))
}

/// The specified `aspect-ratio`: the outer `None` is invalid, the inner one is the ratio
/// (`None` for `auto` or the degenerate `0 / 0`); the flag says that `auto` came with a ratio.
pub(crate) fn parse_aspect_ratio(toks: &[Token]) -> Option<(Option<SpecRatio>, bool)> {
    let clean: Vec<Token> = toks
        .iter()
        .filter(|t| **t != Token::Whitespace)
        .cloned()
        .collect();
    if clean.is_empty() {
        return None;
    }
    let comps = components(&clean)?;
    let is_auto = |c: &[Token]| matches!(c, [Token::Ident(s)] if s.eq_ignore_ascii_case("auto"));
    match comps.as_slice() {
        [] => None,
        [a] if is_auto(a) => Some((None, false)),
        [a, rest @ ..] if is_auto(a) => parse_ratio(rest).map(|r| (r.clone(), r.is_some())),
        [rest @ .., a] if is_auto(a) => parse_ratio(rest).map(|r| (r.clone(), r.is_some())),
        all => parse_ratio(all).map(|r| (r, false)),
    }
}

/// Resolves a specified ratio with `ctx`; `None` for a ratio that is invalid at
/// computed-value time (which behaves as `auto`).
pub(crate) fn resolve_ratio(r: &SpecRatio, ctx: &Ctx) -> Option<Ratio> {
    let w = r.w.resolve_f64(ctx).unwrap_or(f64::NAN);
    let h = r.h.resolve_f64(ctx).unwrap_or(f64::NAN);
    if w.is_nan() || h.is_nan() {
        return None;
    }
    make_ratio(w, h)
}
