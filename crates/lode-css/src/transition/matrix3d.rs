//! CSS Transforms 2 §13. Decompose column-major matrices into perspective,
//! translation, rotation, skew and scale. Use double precision internally
//! and reject a singular endpoint or an unrepresentable result.

use super::{TransformFunction, to_matrix};

type Vec3 = [f64; 3];
type Quaternion = [f64; 4];
type Matrix = [f32; 16];

struct Parts {
    perspective: [f64; 4],
    translation: Vec3,
    rotation: Quaternion,
    skew: Vec3,
    scale: Vec3,
}

fn dot<const N: usize>(a: [f64; N], b: [f64; N]) -> f64 {
    a.into_iter().zip(b).map(|(x, y)| x * y).sum()
}

fn mix<const N: usize>(a: [f64; N], b: [f64; N], p: f64) -> [f64; N] {
    std::array::from_fn(|i| a[i] + (b[i] - a[i]) * p)
}

fn cross([a, b, c]: Vec3, [x, y, z]: Vec3) -> Vec3 {
    [b * z - c * y, c * x - a * z, a * y - b * x]
}

fn add(a: Vec3, b: Vec3, factor: f64) -> Vec3 {
    std::array::from_fn(|i| a[i] + b[i] * factor)
}

fn unit<const N: usize>(v: [f64; N]) -> Option<([f64; N], f64)> {
    let len = dot(v, v).sqrt();
    (len > 0.0 && len.is_finite()).then(|| (v.map(|x| x / len), len))
}

// Select the largest component to avoid cancellation near a half turn.
fn quaternion(m: [Vec3; 3]) -> Option<Quaternion> {
    let [a, b, c] = [m[0][0], m[1][1], m[2][2]];
    let mut q = [0.0; 4];
    if a + b + c > 0.0 {
        q = [
            m[1][2] - m[2][1],
            m[2][0] - m[0][2],
            m[0][1] - m[1][0],
            1.0 + a + b + c,
        ];
    } else {
        let i = if a >= b && a >= c {
            0
        } else if b >= c {
            1
        } else {
            2
        };
        let j = (i + 1) % 3;
        let k = (i + 2) % 3;
        q[i] = 1.0 + m[i][i] - m[j][j] - m[k][k];
        q[j] = m[i][j] + m[j][i];
        q[k] = m[i][k] + m[k][i];
        q[3] = m[j][k] - m[k][j];
    }
    Some(unit(q)?.0)
}

fn slerp(a: Quaternion, mut b: Quaternion, p: f64) -> Option<Quaternion> {
    let mut cos = dot(a, b);
    if cos < 0.0 {
        b = b.map(|v| -v);
        cos = -cos;
    }
    let q = if cos > 0.999999 {
        mix(a, b, p)
    } else {
        let theta = cos.acos();
        let x = ((1.0 - p) * theta).sin();
        let y = (p * theta).sin();
        std::array::from_fn(|i| a[i] * x + b[i] * y)
    };
    Some(unit(q)?.0)
}

fn decompose(m: Matrix) -> Option<Parts> {
    if m[15] == 0.0 || !m.iter().all(|v| v.is_finite()) {
        return None;
    }
    let v = m.map(|x| f64::from(x) / f64::from(m[15]));
    let col = |i: usize| [v[i], v[i + 1], v[i + 2]];
    let (a, b, c, t) = (col(0), col(4), col(8), col(12));
    let det = dot(a, cross(b, c));
    if det == 0.0 || !det.is_finite() {
        return None;
    }
    // Solve P * affine = normalized matrix for the perspective row.
    let r = add(
        add(cross(b, c).map(|x| x * v[3]), cross(c, a), v[7]),
        cross(a, b),
        v[11],
    )
    .map(|x| x / det);
    let perspective = [r[0], r[1], r[2], 1.0 - dot(r, t)];
    let (x, sx) = unit(a)?;
    let xy = dot(x, b);
    let (y, sy) = unit(add(b, x, -xy))?;
    let xz = dot(x, c);
    let c = add(c, x, -xz);
    let yz = dot(y, c);
    let (z, sz) = unit(add(c, y, -yz))?;
    let sign = det.signum();
    let rotation = quaternion([x, y, z].map(|u| u.map(|n| n * sign)))?;
    Some(Parts {
        perspective,
        translation: t,
        rotation,
        skew: [xy / sy, xz / sz, yz / sz],
        scale: [sx, sy, sz].map(|n| n * sign),
    })
}

pub(super) fn interpolate(a: Matrix, b: Matrix, progress: f32) -> Option<Matrix> {
    let p = f64::from(progress);
    let (a, b) = (decompose(a)?, decompose(b)?);
    let perspective = mix(a.perspective, b.perspective, p);
    let translation = mix(a.translation, b.translation, p);
    let scale = mix(a.scale, b.scale, p);
    let [xy, xz, yz] = mix(a.skew, b.skew, p);
    let [x, y, z, w] = slerp(a.rotation, b.rotation, p)?;
    let u = [
        1.0 - 2.0 * (y * y + z * z),
        2.0 * (x * y + z * w),
        2.0 * (x * z - y * w),
    ];
    let v = [
        2.0 * (x * y - z * w),
        1.0 - 2.0 * (x * x + z * z),
        2.0 * (y * z + x * w),
    ];
    let r = [
        2.0 * (x * z + y * w),
        2.0 * (y * z - x * w),
        1.0 - 2.0 * (x * x + y * y),
    ];
    let cols = [u, add(v, u, xy), add(add(r, u, xz), v, yz), translation];
    let mut out = [0.0; 16];
    for (i, col) in cols.into_iter().enumerate() {
        let [a, b, c] = col.map(|n| n * scale.get(i).copied().unwrap_or(1.0));
        let d = dot(perspective, [a, b, c, if i == 3 { 1.0 } else { 0.0 }]);
        out[i * 4..i * 4 + 4].copy_from_slice(&[a, b, c, d].map(|n| n as f32));
    }
    out.iter().all(|v| v.is_finite()).then_some(out)
}

pub(super) fn flatten(list: &[TransformFunction]) -> Option<Matrix> {
    let mut m = crate::transform::translate_z_matrix(0.0);
    for f in list {
        let n = if let TransformFunction::Matrix3d(n) = f {
            *n
        } else {
            let [a, b, c, d, x, y] = to_matrix(std::slice::from_ref(f))?;
            [a, b, 0., 0., c, d, 0., 0., 0., 0., 1., 0., x, y, 0., 1.]
        };
        m = std::array::from_fn(|i| (0..4).map(|j| m[i % 4 + 4 * j] * n[i / 4 * 4 + j]).sum());
    }
    Some(m)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::transform::{perspective_matrix, translate_z_matrix};
    use TransformFunction as F;

    #[test]
    fn halfway_rotation_preserves_length_and_translation() {
        let a = translate_z_matrix(10.);
        let b = [
            0., 0., -1., 0., 0., 1., 0., 0., 1., 0., 0., 0., 0., 0., 50., 1.,
        ];
        let m = interpolate(a, b, 0.5).unwrap();
        assert!((m[0] - std::f32::consts::FRAC_1_SQRT_2).abs() < 1e-6);
        assert!((m[2] + m[0]).abs() < 1e-6);
        assert_eq!(m[14], 30.);
        assert!(interpolate(a, [0.; 16], 0.5).is_none());
    }

    #[test]
    fn skew_reflection_perspective_and_mixed_lists() {
        let mut m = translate_z_matrix(0.);
        m[0] = -2.;
        m[4] = 0.2;
        m[8] = 0.3;
        m[9] = 0.7;
        m[12] = 13.;
        let a = flatten(&[F::Matrix3d(perspective_matrix(250.)), F::Matrix3d(m)]).unwrap();
        let same = interpolate(a, a, 0.33).unwrap();
        for (u, v) in same.into_iter().zip(a) {
            assert!((u - v).abs() < 1e-5);
        }
        let result = super::super::interpolate_transform(
            &[F::Scale(2., 2.)],
            &[F::Matrix3d(translate_z_matrix(20.))],
            0.5,
        )
        .unwrap();
        let F::Matrix3d(mid) = result[0] else {
            panic!()
        };
        assert_eq!((mid[0], mid[5], mid[14]), (1.5, 1.5, 10.));
    }
}
