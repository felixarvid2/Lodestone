//! `filter` (Filter Effects 1 §5): parsing of the specified value. The computed form
//! ([`crate::FilterFunction`]) lives in the crate root; the pixel maths is in `lode-paint`.
//!
//! Supported: `none | <filter-function>+` with `blur()`, `brightness()`, `contrast()`,
//! `drop-shadow()`, `grayscale()`, `hue-rotate()`, `invert()`, `opacity()`, `saturate()` and
//! `sepia()`. Deliberate limits: `url()` references to SVG filters are invalid (there is no SVG),
//! and `calc()` is accepted for numbers and lengths but not for percentages or angles.

use crate::FilterFunction;
use crate::gradient::parse_angle;
use crate::properties::{ShadowSpec, parse_shadow_layer};
use crate::tokenizer::Token;
use crate::values::{
    ColorValue, Length, Lp, SpecNumber, components, finite, parse_calc_lp, parse_length,
};

/// A `filter` list longer than this is invalid (the declaration is dropped).
pub const MAX_FILTER_FUNCTIONS: usize = 32;

/// Largest amount kept for `brightness()`, `contrast()` and `saturate()`; larger values are
/// clamped to it (the result saturates long before).
const MAX_AMOUNT: f32 = 1e6;

/// A filter function whose amount is resolved at computed-value time.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum AmountKind {
    Brightness,
    Contrast,
    Grayscale,
    Invert,
    Opacity,
    Saturate,
    Sepia,
}

impl AmountKind {
    pub(crate) fn make(self, v: f32) -> FilterFunction {
        use FilterFunction as F;
        match self {
            AmountKind::Brightness => F::Brightness(v),
            AmountKind::Contrast => F::Contrast(v),
            AmountKind::Grayscale => F::Grayscale(v),
            AmountKind::Invert => F::Invert(v),
            AmountKind::Opacity => F::Opacity(v),
            AmountKind::Saturate => F::Saturate(v),
            AmountKind::Sepia => F::Sepia(v),
        }
    }
}

/// One specified filter function; lengths are not yet resolved.
#[derive(Clone, Debug, PartialEq)]
pub(crate) enum SpecFilter {
    Blur(Lp),
    /// Every function without lengths, already in its computed form.
    Plain(FilterFunction),
    /// A function whose amount is a math function over relative units, resolved at
    /// computed-value time; the result is clamped to `0..=max`.
    Amount {
        kind: AmountKind,
        max: f32,
        value: SpecNumber,
    },
    DropShadow {
        color: ColorValue,
        x: Lp,
        y: Lp,
        blur: Lp,
    },
}

/// `<number> | <percentage>`, no negatives; no argument is `None` (the caller's default).
fn amount(arg: &[Token]) -> Option<Option<SpecNumber>> {
    let v = match arg {
        [] => return Some(None),
        [Token::Number { value, .. }] => {
            let v = finite(*value as f32);
            return (v >= 0.0).then_some(Some(SpecNumber::Known(f64::from(v.min(MAX_AMOUNT)))));
        }
        [Token::Percentage(p)] => {
            let v = finite((*p / 100.0) as f32);
            return (v >= 0.0).then_some(Some(SpecNumber::Known(f64::from(v.min(MAX_AMOUNT)))));
        }
        _ => SpecNumber::from_math(arg)?,
    };
    Some(Some(v))
}

fn blur_length(arg: &[Token]) -> Option<Lp> {
    match arg {
        [] => Some(Lp::Len(Length::Px(0.0))),
        [t] => parse_length(t).filter(|l| !l.is_negative()).map(Lp::Len),
        _ => parse_calc_lp(arg, false),
    }
}

fn parse_function(name: &str, inner: &[Token]) -> Option<SpecFilter> {
    use FilterFunction as F;
    // The functions that take one optional amount, with their default.
    let plain = |kind: AmountKind, default: f32, max: f32| {
        Some(match amount(inner)? {
            None => SpecFilter::Plain(kind.make(default.min(max))),
            Some(SpecNumber::Known(v)) => {
                let v = finite(v as f32).max(0.0).min(max.min(MAX_AMOUNT));
                SpecFilter::Plain(kind.make(v))
            }
            Some(d) => SpecFilter::Amount {
                kind,
                max,
                value: d,
            },
        })
    };
    match name {
        "blur" => Some(SpecFilter::Blur(blur_length(inner)?)),
        "brightness" => plain(AmountKind::Brightness, 1.0, MAX_AMOUNT),
        "contrast" => plain(AmountKind::Contrast, 1.0, MAX_AMOUNT),
        "grayscale" => plain(AmountKind::Grayscale, 1.0, 1.0),
        "invert" => plain(AmountKind::Invert, 1.0, 1.0),
        "opacity" => plain(AmountKind::Opacity, 1.0, 1.0),
        "saturate" => plain(AmountKind::Saturate, 1.0, MAX_AMOUNT),
        "sepia" => plain(AmountKind::Sepia, 1.0, 1.0),
        "hue-rotate" => {
            let a = match inner {
                [] => 0.0,
                [t] => parse_angle(t)?,
                _ => return None,
            };
            Some(SpecFilter::Plain(F::HueRotate(a)))
        }
        "drop-shadow" => {
            let parts = components(inner)?;
            let ShadowSpec {
                color, x, y, blur, ..
            } = parse_shadow_layer(&parts, true)?;
            Some(SpecFilter::DropShadow { color, x, y, blur })
        }
        _ => None,
    }
}

/// `filter: none | <filter-function>+`. `none` is the empty list.
pub(crate) fn parse_filter(toks: &[Token]) -> Option<Vec<SpecFilter>> {
    if let [Token::Ident(i)] = toks
        && i.eq_ignore_ascii_case("none")
    {
        return Some(Vec::new());
    }
    let parts = components(toks)?;
    if parts.is_empty() || parts.len() > MAX_FILTER_FUNCTIONS {
        return None;
    }
    parts
        .into_iter()
        .map(|part| {
            let [Token::Function(name), inner @ .., Token::RParen] = part else {
                return None;
            };
            parse_function(&name.to_ascii_lowercase(), inner)
        })
        .collect()
}

/// `backdrop-filter: none | <filter-function>+` (Filter Effects 2 §3), with the same
/// functions and limits as `filter` (`url()` is invalid; `blur()` and `drop-shadow()` are the
/// spatial functions and sample the backdrop with the mirror edge mode). `none` is the empty
/// list.
pub(crate) fn parse_backdrop_filter(toks: &[Token]) -> Option<Vec<SpecFilter>> {
    parse_filter(toks)
}
