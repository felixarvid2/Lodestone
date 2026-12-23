//! `transform` and `transform-origin` (CSS Transforms 1, 2D subset): parsing of the specified
//! values. The computed forms ([`crate::TransformFunction`], [`crate::TransformOrigin`]) live
//! in the crate root; the matrix maths is in `lode-paint`.
//!
//! The 3D functions (CSS Transforms 2 §13: `translateZ()`, `translate3d()`, `scaleZ()`,
//! `scale3d()`, `rotateX()`, `rotateY()`, `rotateZ()`, `rotate3d()`, `matrix3d()`) are parsed;
//! all but `translate3d()`'s x/y and `rotateZ()` compute to a 4x4 `matrix3d()`.
//!
//! `perspective()` and `perspective-origin` (CSS Transforms 2 §10, §13) are parsed too; a
//! `matrix3d()` may have a perspective row.
//!
//! The `translate`, `rotate` and `scale` properties are in [`crate::individual`].
//!
//! Deliberate limits: `transform-origin` accepts a third value (a length, the z
//! offset) and ignores it; no `transform-style: preserve-3d`.

use crate::gradient::{parse_angle, split_commas};
use crate::tokenizer::Token;
use crate::values::{
    Length, Lp, components, finite, parse_calc_lp, parse_calc_number, parse_length,
    parse_length_only, parse_lp,
};

/// A `transform` list longer than this is invalid (the declaration is dropped).
pub const MAX_TRANSFORM_FUNCTIONS: usize = 32;

/// One specified transform function; lengths are not yet resolved.
#[derive(Clone, Debug, PartialEq)]
pub(crate) enum SpecFn {
    Matrix([f32; 6]),
    Translate(Lp, Lp),
    Scale(f32, f32),
    /// Degrees.
    Rotate(f32),
    /// Degrees (x, y).
    Skew(f32, f32),
    /// A 4x4 matrix in `matrix3d()` (column-major) order.
    Matrix3d([f32; 16]),
    /// `translateZ()` / the z of `translate3d()`; resolved to a `Matrix3d` at compute time.
    TranslateZ(Length),
    /// `perspective()`; resolved to a `Matrix3d` at compute time (clamped to at least 1px).
    Perspective(Length),
}

/// `rotate3d(x, y, z, a)` as a `matrix3d()` (CSS Transforms 2 §13.2). A direction that cannot
/// be normalised (zero or not finite) means no rotation.
pub(crate) fn rotate3d(x: f32, y: f32, z: f32, deg: f32) -> [f32; 16] {
    let (x, y, z) = (f64::from(x), f64::from(y), f64::from(z));
    let len = (x * x + y * y + z * z).sqrt();
    if !len.is_finite() || len < 1e-12 {
        return IDENTITY_4;
    }
    let (x, y, z) = (x / len, y / len, z / len);
    let half = f64::from(deg).rem_euclid(360.0).to_radians() / 2.0;
    let (sin, cos) = half.sin_cos();
    let (sc, sq) = (sin * cos, sin * sin);
    [
        1.0 - 2.0 * (y * y + z * z) * sq,
        2.0 * (x * y * sq + z * sc),
        2.0 * (x * z * sq - y * sc),
        0.0,
        2.0 * (x * y * sq - z * sc),
        1.0 - 2.0 * (x * x + z * z) * sq,
        2.0 * (y * z * sq + x * sc),
        0.0,
        2.0 * (x * z * sq + y * sc),
        2.0 * (y * z * sq - x * sc),
        1.0 - 2.0 * (x * x + y * y) * sq,
        0.0,
        0.0,
        0.0,
        0.0,
        1.0,
    ]
    .map(|v| v as f32)
}

const IDENTITY_4: [f32; 16] = [
    1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0,
];

/// The 4x4 matrix of `translate(0, 0, z)`.
pub(crate) fn translate_z_matrix(z: f32) -> [f32; 16] {
    let mut m = IDENTITY_4;
    m[14] = z;
    m
}

/// The 4x4 perspective matrix of `perspective(d)`: `m[11] = -1 / d` in column-major order.
/// The distance is clamped to at least 1px (CSS Transforms 2 §10, §13).
pub(crate) fn perspective_matrix(d: f32) -> [f32; 16] {
    let mut m = IDENTITY_4;
    let d = if d.is_finite() { d.max(1.0) } else { 1.0 };
    m[11] = -1.0 / d;
    m
}

pub(crate) fn number(arg: &[Token]) -> Option<f32> {
    match arg {
        [Token::Number { value, .. }] => Some(finite(*value as f32)),
        [] => None,
        _ => parse_calc_number(arg),
    }
}

pub(crate) fn angle(arg: &[Token]) -> Option<f32> {
    match arg {
        [t] => parse_angle(t),
        _ => match crate::calc::parse_math(arg)? {
            crate::calc::CalcValue::Angle(d) => Some(finite(d as f32)),
            _ => None,
        },
    }
}

fn zero() -> Lp {
    Lp::Len(Length::Px(0.0))
}

/// The argument of a scale function: a number or a percentage (CSS Transforms 2 §8).
fn factor(arg: &[Token]) -> Option<f32> {
    match arg {
        [Token::Percentage(p)] => Some(finite((*p / 100.0) as f32)),
        _ => number(arg),
    }
}

/// One `<transform-function>` from its lowercased name and comma-separated arguments.
fn parse_function(name: &str, args: &[&[Token]]) -> Option<SpecFn> {
    let n = |i: usize| args.get(i).and_then(|a| number(a));
    let f = |i: usize| args.get(i).and_then(|a| factor(a));
    let a = |i: usize| args.get(i).and_then(|a| angle(a));
    let l = |i: usize| args.get(i).and_then(|a| parse_lp(a, true));
    Some(match (name, args.len()) {
        ("matrix", 6) => SpecFn::Matrix([n(0)?, n(1)?, n(2)?, n(3)?, n(4)?, n(5)?]),
        ("translate", 1) | ("translatex", 1) => SpecFn::Translate(l(0)?, zero()),
        ("translate", 2) => SpecFn::Translate(l(0)?, l(1)?),
        ("translatey", 1) => SpecFn::Translate(zero(), l(0)?),
        ("scale", 1) => SpecFn::Scale(f(0)?, f(0)?),
        ("scale", 2) => SpecFn::Scale(f(0)?, f(1)?),
        ("scalex", 1) => SpecFn::Scale(f(0)?, 1.0),
        ("scaley", 1) => SpecFn::Scale(1.0, f(0)?),
        ("rotate", 1) => SpecFn::Rotate(a(0)?),
        ("skew", 1) | ("skewx", 1) => SpecFn::Skew(a(0)?, 0.0),
        ("skew", 2) => SpecFn::Skew(a(0)?, a(1)?),
        ("skewy", 1) => SpecFn::Skew(0.0, a(0)?),
        ("matrix3d", 16) => {
            let mut m = [0.0; 16];
            for (i, v) in m.iter_mut().enumerate() {
                *v = n(i)?;
            }
            SpecFn::Matrix3d(m)
        }
        ("translatez", 1) => match parse_lp(args[0], true)? {
            Lp::Len(len) => SpecFn::TranslateZ(len),
            _ => return None,
        },
        ("perspective", 1) => match parse_length_only(args[0], false)? {
            Lp::Len(len) => SpecFn::Perspective(len),
            _ => return None,
        },
        ("scalez", 1) => {
            let mut m = IDENTITY_4;
            m[10] = f(0)?;
            SpecFn::Matrix3d(m)
        }
        ("scale3d", 3) => {
            let mut m = IDENTITY_4;
            (m[0], m[5], m[10]) = (f(0)?, f(1)?, f(2)?);
            SpecFn::Matrix3d(m)
        }
        ("rotatex", 1) => SpecFn::Matrix3d(rotate3d(1.0, 0.0, 0.0, a(0)?)),
        ("rotatey", 1) => SpecFn::Matrix3d(rotate3d(0.0, 1.0, 0.0, a(0)?)),
        ("rotatez", 1) => SpecFn::Rotate(a(0)?),
        ("rotate3d", 4) => SpecFn::Matrix3d(rotate3d(n(0)?, n(1)?, n(2)?, a(3)?)),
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
        let name = name.to_ascii_lowercase();
        if name == "translate3d" && args.len() == 3 {
            // x and y keep their percentages; z is a plain length.
            let (x, y) = (parse_lp(args[0], true)?, parse_lp(args[1], true)?);
            let Lp::Len(z) = parse_lp(args[2], true)? else {
                return None;
            };
            out.push(SpecFn::Translate(x, y));
            out.push(SpecFn::TranslateZ(z));
            continue;
        }
        out.push(parse_function(&name, &args)?);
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

/// `perspective-origin: <position>` (CSS Transforms 2 §10): one or two position components.
pub(crate) fn parse_perspective_origin(toks: &[Token]) -> Option<(Lp, Lp)> {
    let parts = components(toks)?;
    if parts.is_empty() || parts.len() > 2 {
        return None;
    }
    parse_position(&parts)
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
                    (b'n', [Token::Percentage(p)]) if f.starts_with("scale") => *p / 100.0,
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
