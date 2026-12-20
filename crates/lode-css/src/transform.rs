//! `transform` and `transform-origin` (CSS Transforms 2): parsing of the specified values.
//! The computed forms ([`crate::TransformFunction`], [`crate::TransformOrigin`]) live in the
//! crate root; the matrix maths is in `lode-paint`.
//!
//! Deliberate limits: the individual `translate`/`rotate`/`scale` properties are not supported
//! (the declaration is invalid); `transform-origin` accepts a third value (a length, the z
//! offset) and ignores it, so 3D transforms are rotated around the z = 0 plane.

use crate::gradient::{parse_angle, split_commas};
use crate::tokenizer::Token;
use crate::values::{
    Length, Lp, components, finite, parse_calc_lp, parse_calc_number, parse_length, parse_lp,
};

/// A `transform` list longer than this is invalid (the declaration is dropped).
pub const MAX_TRANSFORM_FUNCTIONS: usize = 32;

/// One specified transform function; lengths are not yet resolved.
#[derive(Clone, Debug, PartialEq)]
pub(crate) enum SpecFn {
    Matrix([f32; 6]),
    Matrix3d([f32; 16]),
    Translate(Lp, Lp),
    /// x, y, and z (a length, not a percentage).
    Translate3d(Lp, Lp, Lp),
    Scale(f32, f32),
    Scale3d(f32, f32, f32),
    /// Degrees.
    Rotate(f32),
    /// Axis (x, y, z) and degrees.
    Rotate3d(f32, f32, f32, f32),
    /// Degrees (x, y).
    Skew(f32, f32),
    /// Viewing distance (a non-negative length, not a percentage).
    Perspective(Lp),
}

fn number(arg: &[Token]) -> Option<f32> {
    match arg {
        [Token::Number { value, .. }] => Some(finite(*value as f32)),
        [] => None,
        _ => parse_calc_number(arg),
    }
}

fn angle(arg: &[Token]) -> Option<f32> {
    match arg {
        [t] => parse_angle(t),
        _ => None,
    }
}

fn zero() -> Lp {
    Lp::Len(Length::Px(0.0))
}

/// A length (not a percentage), as `translateZ()`, `translate3d()`'s z and `perspective()`
/// take it.
fn length(arg: &[Token]) -> Option<Lp> {
    if let [t] = arg
        && let Some(l) = parse_length(t)
    {
        return Some(Lp::Len(l));
    }
    match parse_calc_lp(arg, false)? {
        Lp::Percent(_) => None,
        l => Some(l),
    }
}

/// A non-negative length: a negative px value is invalid.
fn non_negative(arg: &[Token]) -> Option<Lp> {
    let l = length(arg)?;
    if let Lp::Len(Length::Px(v)) = l
        && v < 0.0
    {
        return None;
    }
    Some(l)
}

/// One `<transform-function>` from its lowercased name and comma-separated arguments.
fn parse_function(name: &str, args: &[&[Token]]) -> Option<SpecFn> {
    let n = |i: usize| args.get(i).and_then(|a| number(a));
    let a = |i: usize| args.get(i).and_then(|a| angle(a));
    let l = |i: usize| args.get(i).and_then(|a| parse_lp(a, true));
    let z = |i: usize| args.get(i).and_then(|a| length(a));
    Some(match (name, args.len()) {
        ("matrix", 6) => SpecFn::Matrix([n(0)?, n(1)?, n(2)?, n(3)?, n(4)?, n(5)?]),
        ("matrix3d", 16) => {
            let mut m = [0.0f32; 16];
            for (i, v) in m.iter_mut().enumerate() {
                *v = n(i)?;
            }
            SpecFn::Matrix3d(m)
        }
        ("translate", 1) | ("translatex", 1) => SpecFn::Translate(l(0)?, zero()),
        ("translate", 2) => SpecFn::Translate(l(0)?, l(1)?),
        ("translatey", 1) => SpecFn::Translate(zero(), l(0)?),
        ("translatez", 1) => SpecFn::Translate3d(zero(), zero(), z(0)?),
        ("translate3d", 3) => SpecFn::Translate3d(l(0)?, l(1)?, z(2)?),
        ("scale", 1) => SpecFn::Scale(n(0)?, n(0)?),
        ("scale", 2) => SpecFn::Scale(n(0)?, n(1)?),
        ("scalex", 1) => SpecFn::Scale(n(0)?, 1.0),
        ("scaley", 1) => SpecFn::Scale(1.0, n(0)?),
        ("scalez", 1) => SpecFn::Scale3d(1.0, 1.0, n(0)?),
        ("scale3d", 3) => SpecFn::Scale3d(n(0)?, n(1)?, n(2)?),
        ("rotate", 1) => SpecFn::Rotate(a(0)?),
        ("rotatex", 1) => SpecFn::Rotate3d(1.0, 0.0, 0.0, a(0)?),
        ("rotatey", 1) => SpecFn::Rotate3d(0.0, 1.0, 0.0, a(0)?),
        ("rotatez", 1) => SpecFn::Rotate3d(0.0, 0.0, 1.0, a(0)?),
        ("rotate3d", 4) => {
            let (x, y, z, a) = (n(0)?, n(1)?, n(2)?, a(3)?);
            if x == 0.0 && y == 0.0 && z == 0.0 {
                return None;
            }
            SpecFn::Rotate3d(x, y, z, a)
        }
        ("skew", 1) | ("skewx", 1) => SpecFn::Skew(a(0)?, 0.0),
        ("skew", 2) => SpecFn::Skew(a(0)?, a(1)?),
        ("skewy", 1) => SpecFn::Skew(0.0, a(0)?),
        ("perspective", 1) => SpecFn::Perspective(non_negative(args[0])?),
        _ => return None,
    })
}

/// `transform: none | <transform-function>+`. `none` is the empty list.
pub(crate) fn parse_transform(toks: &[Token]) -> Option<Vec<SpecFn>> {
    if let [Token::Ident(i)] = toks
        && i.eq_ignore_ascii_case("none")
    {
        return Some(Vec::new());
    }
    let parts = components(toks)?;
    if parts.is_empty() || parts.len() > MAX_TRANSFORM_FUNCTIONS {
        return None;
    }
    let mut out = Vec::with_capacity(parts.len());
    for part in parts {
        let [Token::Function(name), inner @ .., Token::RParen] = part else {
            return None;
        };
        let args = split_commas(inner);
        out.push(parse_function(&name.to_ascii_lowercase(), &args)?);
    }
    Some(out)
}

/// A position keyword.
#[derive(Copy, Clone, PartialEq)]
enum Part {
    /// `left` / `right` (0% / 100%).
    H(f32),
    /// `top` / `bottom`.
    V(f32),
    Center,
}

fn keyword(toks: &[Token]) -> Option<Part> {
    let [Token::Ident(i)] = toks else {
        return None;
    };
    Some(match i.to_ascii_lowercase().as_str() {
        "left" => Part::H(0.0),
        "right" => Part::H(100.0),
        "top" => Part::V(0.0),
        "bottom" => Part::V(100.0),
        "center" => Part::Center,
        _ => return None,
    })
}

/// One position component: a keyword or a length-percentage.
#[derive(Clone)]
enum Comp {
    Key(Part),
    Len(Lp),
}

fn comp(toks: &[Token]) -> Option<Comp> {
    match keyword(toks) {
        Some(k) => Some(Comp::Key(k)),
        None => parse_lp(toks, true).map(Comp::Len),
    }
}

fn as_x(c: &Comp) -> Option<Lp> {
    match c {
        Comp::Key(Part::H(v)) => Some(Lp::Percent(*v)),
        Comp::Key(Part::Center) => Some(Lp::Percent(50.0)),
        Comp::Key(Part::V(_)) => None,
        Comp::Len(lp) => Some(lp.clone()),
    }
}

fn as_y(c: &Comp) -> Option<Lp> {
    match c {
        Comp::Key(Part::V(v)) => Some(Lp::Percent(*v)),
        Comp::Key(Part::Center) => Some(Lp::Percent(50.0)),
        Comp::Key(Part::H(_)) => None,
        Comp::Len(lp) => Some(lp.clone()),
    }
}

/// `transform-origin: [left|center|right|top|bottom|<length-percentage>] |
/// [left|center|right|<lp>] [top|center|bottom|<lp>] <length>? |
/// [[center|left|right] && [center|top|bottom]] <length>?` (CSS Transforms 1 §6). The z
/// length is validated and ignored. Returns `(x, y)`.
pub(crate) fn parse_transform_origin(toks: &[Token]) -> Option<(Lp, Lp)> {
    let parts = components(toks)?;
    let (pos, z) = match parts.as_slice() {
        [_] => (&parts[..1], None),
        [_, _] => (&parts[..2], None),
        [_, _, z] => (&parts[..2], Some(*z)),
        _ => return None,
    };
    // The optional third value is a length (not a percentage) and only follows two positions.
    if let Some(z) = z {
        match z {
            [t] => parse_length(t).map(|_| ())?,
            _ => parse_calc_lp(z, false).map(|_| ())?,
        }
    }
    parse_position(pos)
}

/// One or two position components (`<position>` of CSS Values 4 §6.4.2 without the
/// edge-offset forms): returns `(x, y)`; a lone value is the x offset (or a vertical keyword).
pub(crate) fn parse_position(pos: &[&[Token]]) -> Option<(Lp, Lp)> {
    match pos {
        [a] => match comp(a)? {
            Comp::Key(Part::V(v)) => Some((Lp::Percent(50.0), Lp::Percent(v))),
            c => Some((as_x(&c)?, Lp::Percent(50.0))),
        },
        [a, b] => {
            let (a, b) = (comp(a)?, comp(b)?);
            if let (Some(x), Some(y)) = (as_x(&a), as_y(&b)) {
                return Some((x, y));
            }
            // Keywords in the other order (`top left`); a length cannot be swapped.
            if matches!((&a, &b), (Comp::Key(_), Comp::Key(_)))
                && let (Some(x), Some(y)) = (as_x(&b), as_y(&a))
            {
                return Some((x, y));
            }
            None
        }
        _ => None,
    }
}

/// Parse an absolute Geometry Interfaces transform list. Unlike style transforms
/// there is no element against which to resolve percentages or relative units.
pub fn geometry_transforms(source: &str) -> Option<Vec<(String, Vec<f64>)>> {
    if source.len() > 16384 {
        return None;
    }
    let source = source.trim();
    if source.is_empty() || source.eq_ignore_ascii_case("none") {
        return Some(vec![]);
    }
    let mut tokens = crate::tokenizer::tokenize(source);
    tokens.retain(|t| !matches!(t, Token::Whitespace));
    let parts = components(&tokens)?;
    if parts.is_empty() || parts.len() > MAX_TRANSFORM_FUNCTIONS {
        return None;
    }
    parts
        .into_iter()
        .map(|p| {
            let [Token::Function(f), inner @ .., Token::RParen] = p else {
                return None;
            };
            let f = f.to_ascii_lowercase();
            let args = split_commas(inner);
            let kinds = match f.as_str() {
                "matrix" => "nnnnnn",
                "matrix3d" => "nnnnnnnnnnnnnnnn",
                "translate" if args.len() == 2 => "ll",
                "translate" | "translatex" | "translatey" | "translatez" | "perspective" => "l",
                "translate3d" => "lll",
                "scale" if args.len() == 2 => "nn",
                "scale" | "scalex" | "scaley" | "scalez" => "n",
                "scale3d" => "nnn",
                "rotate3d" => "nnna",
                "skew" if args.len() == 2 => "aa",
                "rotate" | "rotatex" | "rotatey" | "rotatez" | "skew" | "skewx" | "skewy" => "a",
                _ => return None,
            };
            if kinds.len() != args.len() {
                return None;
            }
            let mut values = Vec::new();
            for (k, arg) in kinds.bytes().zip(args) {
                let v = match (k, arg) {
                    (b'l', [t]) => {
                        let Length::Px(px) = parse_length(t)? else {
                            return None;
                        };
                        f64::from(px)
                    }
                    (b'a', _) => f64::from(angle(arg)?),
                    (b'n', [Token::Number { value, .. }]) => *value,
                    (b'n', _) => f64::from(number(arg)?),
                    _ => return None,
                };
                if !v.is_finite() || (f == "perspective" && v < 0.) {
                    return None;
                }
                values.push(v);
            }
            Some((f, values))
        })
        .collect()
}
