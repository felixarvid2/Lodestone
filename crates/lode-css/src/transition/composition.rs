//! Composite each explicit endpoint with the underlying value before interpolation.
//! An implicit endpoint already has the underlying value.
use super::*;
use crate::animation::{Composite, Effect, Track};

pub(super) fn endpoint(
    e: &Effect,
    t: &Track,
    i: usize,
    base: Option<&AnimValue>,
    value: &AnimValue,
) -> Option<AnimValue> {
    if (i == 0 && t.implicit_start) || (i + 1 == t.points.len() && t.implicit_end) {
        return None;
    }
    let op = e
        .composition
        .iter()
        .rev()
        .find(|(offset, _)| *offset == t.points[i].0)
        .map_or(e.composite, |(_, op)| *op);
    if op == Composite::Replace {
        return None;
    }
    let base = base.or(t.base.as_deref())?;
    combine(op, base, value)
}

// Accumulate the final keyframe of each completed iteration, including when
// seeking directly to a later iteration. Never loop once per elapsed iteration.
pub(super) fn previous(e: &Effect, t: &Track, iteration: f64) -> Option<AnimValue> {
    if !e.control.as_ref()?.iteration_accumulate || iteration < 1. || t.implicit_end {
        return None;
    }
    let mut count = iteration as u32;
    let mut add = t.points.last()?.1.clone();
    let mut sum = None;
    while count != 0 {
        if count & 1 != 0 {
            sum = Some(match sum {
                Some(v) => combine(Composite::Accumulate, &v, &add)?,
                None => add.clone(),
            });
        }
        count >>= 1;
        if count != 0 {
            add = combine(Composite::Accumulate, &add, &add)?;
        }
    }
    sum
}

pub(super) fn iteration_value(previous: &AnimValue, value: &AnimValue) -> Option<AnimValue> {
    combine(Composite::Accumulate, previous, value)
}

fn combine(op: Composite, base: &AnimValue, value: &AnimValue) -> Option<AnimValue> {
    use AnimValue as V;
    Some(match (base, value) {
        (V::Number(x), V::Number(y)) => V::Number(x + y),
        (V::Integer(x), V::Integer(y)) => V::Integer(x.saturating_add(*y)),
        (V::ZIndex(Some(x)), V::ZIndex(Some(y))) => V::ZIndex(Some(x.saturating_add(*y))),
        (V::Lp(x), V::Lp(y)) => V::Lp(sum_lp(x, y)?),
        (V::Lpa(x), V::Lpa(y)) => V::Lpa(sum_lpa(x, y)?),
        (V::Size(AnimSize::Length(x)), V::Size(AnimSize::Length(y))) => {
            V::Size(AnimSize::Length(sum_lpa(x, y)?))
        }
        (V::Color(x), V::Color(y)) => V::Color(Color {
            r: x.r.saturating_add(y.r),
            g: x.g.saturating_add(y.g),
            b: x.b.saturating_add(y.b),
            a: x.a.saturating_add(y.a),
        }),
        (V::Transform(x), V::Transform(y)) if x.len() + y.len() <= 256 => {
            let accumulated = if op == Composite::Accumulate && x.len() == y.len() {
                x.iter()
                    .zip(y)
                    .map(|(a, b)| accumulate(a, b))
                    .collect::<Option<Vec<_>>>()
            } else {
                None
            };
            let accumulated = accumulated.or_else(|| {
                let m = (op == Composite::Accumulate).then(|| accumulate_matrices(x, y))??;
                Some(vec![TransformFunction::Matrix(m)])
            });
            V::Transform(accumulated.unwrap_or_else(|| x.iter().chain(y).cloned().collect()))
        }
        (V::Translate(x), V::Translate(y)) => V::Translate(match (x, y) {
            (Some(x), Some(y)) => Some(crate::Translate {
                x: sum_lp(&x.x, &y.x)?,
                y: sum_lp(&x.y, &y.y)?,
                z: x.z + y.z,
            }),
            (x, y) => x.clone().or_else(|| y.clone()),
        }),
        (V::Rotate(x), V::Rotate(y)) => V::Rotate(match (x, y) {
            (Some(x), Some(y)) => Some(crate::individual::add_rotate(*x, *y)),
            (x, y) => x.or(*y),
        }),
        (V::Scale(x), V::Scale(y)) => V::Scale(match (x, y) {
            (Some(x), Some(y)) => Some(std::array::from_fn(|i| {
                if op == Composite::Accumulate {
                    x[i] + y[i] - 1.
                } else {
                    x[i] * y[i]
                }
            })),
            (x, y) => x.or(*y),
        }),
        _ => return None,
    })
}
fn sum(a: (Linear, bool), b: (Linear, bool)) -> (Linear, u8) {
    let mut v = lerp_linear(a, b, 0.5);
    v.0.px *= 2.;
    v.0.percent *= 2.;
    v
}
pub(crate) fn sum_lp(x: &LengthPercentage, y: &LengthPercentage) -> Option<LengthPercentage> {
    let (v, kind) = sum(linear_of_lp(x)?, linear_of_lp(y)?);
    Some(match kind {
        0 => LengthPercentage::Px(v.px),
        1 => LengthPercentage::Percent(v.percent),
        _ => LengthPercentage::calc(calc_of(v)),
    })
}
fn sum_lpa(x: &LengthPercentageAuto, y: &LengthPercentageAuto) -> Option<LengthPercentageAuto> {
    let (v, kind) = sum(linear_of_lpa(x)?, linear_of_lpa(y)?);
    Some(match kind {
        0 => LengthPercentageAuto::Px(v.px),
        1 => LengthPercentageAuto::Percent(v.percent),
        _ => LengthPercentageAuto::calc(calc_of(v)),
    })
}
fn accumulate(x: &TransformFunction, y: &TransformFunction) -> Option<TransformFunction> {
    use TransformFunction as F;
    Some(match (x, y) {
        (F::Translate(a, b), F::Translate(c, d)) => F::Translate(sum_lp(a, c)?, sum_lp(b, d)?),
        (F::Scale(a, b), F::Scale(c, d)) => F::Scale(a + c - 1., b + d - 1.),
        (F::Rotate(a), F::Rotate(b)) => F::Rotate(a + b),
        (F::Skew(a, b), F::Skew(c, d)) => F::Skew(a + c, b + d),
        _ => return None,
    })
}

/// Combined transform lists for a registered custom property: `add` concatenates the lists
/// (CSS Transforms 2 addition); `accumulate` adds matching functions or falls back to matrices,
/// and to concatenation when neither works.
pub(crate) fn combine_transform_lists(
    op: Composite,
    x: &[TransformFunction],
    y: &[TransformFunction],
) -> Option<Vec<TransformFunction>> {
    let accumulated = if op == Composite::Accumulate && x.len() == y.len() {
        x.iter()
            .zip(y)
            .map(|(a, b)| accumulate(a, b))
            .collect::<Option<Vec<_>>>()
    } else {
        None
    };
    let accumulated = accumulated.or_else(|| {
        let m = (op == Composite::Accumulate).then(|| accumulate_matrices(x, y))??;
        Some(vec![TransformFunction::Matrix(m)])
    });
    Some(accumulated.unwrap_or_else(|| x.iter().chain(y).cloned().collect()))
}

/// One `<transform-function>` combined with another: addition sums translate/rotate/skew
/// parameters and multiplies scales; accumulation sums and subtracts one from scale factors.
pub(crate) fn combine_transform_function(
    op: Composite,
    x: &TransformFunction,
    y: &TransformFunction,
) -> Option<TransformFunction> {
    use TransformFunction as F;
    Some(match (x, y) {
        (F::Translate(a, b), F::Translate(c, d)) => F::Translate(sum_lp(a, c)?, sum_lp(b, d)?),
        (F::Scale(a, b), F::Scale(c, d)) => match op {
            Composite::Accumulate => F::Scale(a + c - 1., b + d - 1.),
            _ => F::Scale(a * c, b * d),
        },
        (F::Rotate(a), F::Rotate(b)) => F::Rotate(a + b),
        (F::Skew(a, b), F::Skew(c, d)) => F::Skew(a + c, b + d),
        _ => return None,
    })
}

/// The identity transform function of the same form as `f`, for additive implicit keyframes.
pub(crate) fn identity_transform_like(f: &TransformFunction) -> TransformFunction {
    identity_like(f)
}
