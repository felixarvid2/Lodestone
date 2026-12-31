//! The `translate`, `rotate` and `scale` properties (CSS Transforms 2 §5). A value other than
//! `none` transforms the box as a function before those of `transform` does, also when it moves
//! nothing: it still makes a stacking context and a containing block.
use std::borrow::Cow;
use std::sync::Arc;

use crate::tokenizer::Token;
use crate::transform::{angle, number, rotate3d, translate_z_matrix};
use crate::values::{Length, Lp, SpecNumber, components, parse_lp};
use crate::{ComputedStyle, LengthPercentage, TransformFunction};

/// A computed `translate`.
#[derive(Clone, Debug, PartialEq)]
pub struct Translate {
    pub x: LengthPercentage,
    pub y: LengthPercentage,
    /// In px.
    pub z: f32,
}

/// A computed `rotate`. An axis of the coordinate system is a unit vector.
#[derive(Copy, Clone, Debug, PartialEq)]
pub struct Rotate {
    pub axis: [f32; 3],
    /// Degrees.
    pub angle: f32,
}

/// The computed `translate`, `rotate` and `scale`, each `None` for `none`.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct IndividualTransforms {
    pub translate: Option<Translate>,
    pub rotate: Option<Rotate>,
    pub scale: Option<[f32; 3]>,
}

/// A specified `translate`.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct SpecTranslate(pub Lp, pub Lp, pub Length);

impl ComputedStyle {
    /// Whether the box is transformed, by any of the four properties.
    pub fn has_transform(&self) -> bool {
        !self.transform.is_empty() || self.individual_transforms.is_some()
    }

    /// All the transform functions of the box: those of `translate`, `rotate` and `scale`, then
    /// those of `transform`. Not empty when [`Self::has_transform`].
    pub fn transform_list(&self) -> Cow<'_, [TransformFunction]> {
        use TransformFunction as F;
        let Some(own) = &self.individual_transforms else {
            return Cow::Borrowed(&self.transform);
        };
        let mut list = Vec::with_capacity(self.transform.len() + 4);
        if let Some(t) = &own.translate {
            list.push(F::Translate(t.x.clone(), t.y.clone()));
            if t.z != 0.0 {
                list.push(F::Matrix3d(translate_z_matrix(t.z)));
            }
        }
        if let Some(Rotate { axis, angle }) = own.rotate {
            list.push(match axis {
                [0.0, 0.0, 1.0] => F::Rotate(angle),
                [x, y, z] => F::Matrix3d(rotate3d(x, y, z, angle)),
            });
        }
        if let Some([x, y, z]) = own.scale {
            list.push(F::Scale(x, y));
            if z != 1.0 {
                let mut m = translate_z_matrix(0.0);
                m[10] = z;
                list.push(F::Matrix3d(m));
            }
        }
        list.extend_from_slice(&self.transform);
        Cow::Owned(list)
    }

    pub(crate) fn translate(&self) -> Option<&Translate> {
        self.individual_transforms.as_ref()?.translate.as_ref()
    }
    pub(crate) fn rotate(&self) -> Option<Rotate> {
        self.individual_transforms.as_ref()?.rotate
    }
    pub(crate) fn scale(&self) -> Option<[f32; 3]> {
        self.individual_transforms.as_ref()?.scale
    }

    /// Changes `translate`, `rotate` and `scale`.
    pub(crate) fn set_individual(&mut self, change: impl FnOnce(&mut IndividualTransforms)) {
        let mut own = self.individual_transforms.take().unwrap_or_default();
        change(Arc::make_mut(&mut own));
        self.individual_transforms = Some(own).filter(|o| **o != IndividualTransforms::default());
    }
}

fn is_none(toks: &[Token]) -> bool {
    matches!(toks, [Token::Ident(i)] if i.eq_ignore_ascii_case("none"))
}

/// `translate: none | <length-percentage> [ <length-percentage> <length>? ]?`.
pub(crate) fn parse_translate(toks: &[Token]) -> Option<Option<SpecTranslate>> {
    if is_none(toks) {
        return Some(None);
    }
    let parts = components(toks)?;
    if parts.is_empty() || parts.len() > 3 {
        return None;
    }
    let zero = Length::Px(0.0);
    let y = match parts.get(1) {
        Some(p) => parse_lp(p, true)?,
        None => Lp::Len(zero),
    };
    let z = match parts.get(2) {
        Some(p) => match parse_lp(p, true)? {
            Lp::Len(z) => z,
            _ => return None,
        },
        None => zero,
    };
    Some(Some(SpecTranslate(parse_lp(parts[0], true)?, y, z)))
}

/// `rotate: none | <angle> | [ x | y | z | <number>{3} ] && <angle>`.
pub(crate) fn parse_rotate(toks: &[Token]) -> Option<Option<Rotate>> {
    if is_none(toks) {
        return Some(None);
    }
    let parts = components(toks)?;
    // Unlike in `rotate()` a zero needs its unit, or it would be a number of the axis.
    let angle = |p: &[Token]| match p {
        [Token::Number { .. }] => None,
        p => angle(p),
    };
    let (turn, axis) = match parts.as_slice() {
        [a] => (angle(a)?, &[][..]),
        // The angle is first or last.
        [first, rest @ ..] => match (angle(first), rest.split_last()) {
            (Some(a), _) => (a, rest),
            (None, Some((last, _))) => (angle(last)?, &parts[..parts.len() - 1]),
            (None, None) => return None,
        },
        [] => return None,
    };
    let axis = match axis {
        [] => [0.0, 0.0, 1.0],
        [[Token::Ident(i)]] => match i.to_ascii_lowercase().as_str() {
            "x" => [1.0, 0.0, 0.0],
            "y" => [0.0, 1.0, 0.0],
            "z" => [0.0, 0.0, 1.0],
            _ => return None,
        },
        [x, y, z] => [number(x)?, number(y)?, number(z)?],
        _ => return None,
    };
    Some(Some(along(axis, turn)))
}

/// The rotation with the unit vector for an axis of the coordinate system.
fn along(axis: [f32; 3], angle: f32) -> Rotate {
    let mut set = (0..3).filter(|&i| axis[i] != 0.0);
    match (set.next(), set.next()) {
        (Some(i), None) => {
            let mut unit = [0.0; 3];
            unit[i] = 1.0;
            Rotate {
                axis: unit,
                angle: if axis[i] < 0.0 { -angle } else { angle },
            }
        }
        _ => Rotate { axis, angle },
    }
}

/// `scale: none | [ <number> | <percentage> ]{1,3}`. A math function is resolved at
/// computed-value time.
pub(crate) fn parse_scale(toks: &[Token]) -> Option<Option<[SpecNumber; 3]>> {
    if is_none(toks) {
        return Some(None);
    }
    let parts = components(toks)?;
    let one = |p: &[Token]| match p {
        [Token::Percentage(v)] => Some(SpecNumber::Known(*v / 100.0)),
        [] => None,
        [Token::Number { value, .. }] => Some(SpecNumber::Known(*value)),
        _ => crate::values::parse_number_percent_spec(p),
    };
    Some(Some(match parts.as_slice() {
        [a] => [one(a)?, one(a)?, SpecNumber::Known(1.0)],
        [a, b] => [one(a)?, one(b)?, SpecNumber::Known(1.0)],
        [a, b, c] => [one(a)?, one(b)?, one(c)?],
        _ => return None,
    }))
}

type Quaternion = [f64; 4];

fn quaternion(r: Rotate) -> Quaternion {
    let [x, y, z] = r.axis.map(f64::from);
    let len = (x * x + y * y + z * z).sqrt();
    if !len.is_finite() || len < 1e-12 {
        return [0.0, 0.0, 0.0, 1.0];
    }
    let (sin, cos) = (f64::from(r.angle).to_radians() / 2.0).sin_cos();
    [x / len * sin, y / len * sin, z / len * sin, cos]
}

fn from_quaternion([x, y, z, w]: Quaternion) -> Rotate {
    let sin = (x * x + y * y + z * z).sqrt();
    if sin < 1e-9 {
        return Rotate {
            axis: [0.0, 0.0, 1.0],
            angle: 0.0,
        };
    }
    let angle = 2.0 * sin.atan2(w).to_degrees();
    along([x / sin, y / sin, z / sin].map(|v| v as f32), angle as f32)
}

/// The two rotations about one axis, when they have the same or one of them does not turn.
fn same_axis(a: Rotate, b: Rotate) -> Option<[f32; 3]> {
    if a.axis == b.axis || a.angle == 0.0 {
        Some(b.axis)
    } else {
        (b.angle == 0.0).then_some(a.axis)
    }
}

/// `rotate` between two values (CSS Transforms 2 §12.2): about one axis the angle changes, else
/// it is the shortest way.
pub(crate) fn mix_rotate(a: Rotate, b: Rotate, p: f32) -> Rotate {
    if let Some(axis) = same_axis(a, b) {
        return Rotate {
            axis,
            angle: a.angle + (b.angle - a.angle) * p,
        };
    }
    let (from, mut to) = (quaternion(a), quaternion(b));
    let mut cos: f64 = (0..4).map(|i| from[i] * to[i]).sum();
    if cos < 0.0 {
        (cos, to) = (-cos, to.map(|v| -v));
    }
    if cos > 1.0 - 1e-9 {
        return if p < 0.5 { a } else { b };
    }
    let turn = cos.acos();
    let p = f64::from(p);
    let (s, t) = (
        ((1.0 - p) * turn).sin() / turn.sin(),
        (p * turn).sin() / turn.sin(),
    );
    from_quaternion(std::array::from_fn(|i| from[i] * s + to[i] * t))
}

/// `a`, then `b` (an additive animation).
pub(crate) fn add_rotate(a: Rotate, b: Rotate) -> Rotate {
    if let Some(axis) = same_axis(a, b) {
        return Rotate {
            axis,
            angle: a.angle + b.angle,
        };
    }
    let ([ax, ay, az, aw], [bx, by, bz, bw]) = (quaternion(a), quaternion(b));
    from_quaternion([
        aw * bx + ax * bw + ay * bz - az * by,
        aw * by - ax * bz + ay * bw + az * bx,
        aw * bz + ax * by - ay * bx + az * bw,
        aw * bw - ax * bx - ay * by - az * bz,
    ])
}
