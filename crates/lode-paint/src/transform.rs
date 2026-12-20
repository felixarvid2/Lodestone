//! Transform matrices (CSS Transforms 2): composition of the computed `transform` list of a
//! box and `transform-origin` into one matrix in document coordinates. 2D transforms and 3D
//! transforms that stay in the z = 0 plane produce an affine [`Matrix`]; the others a
//! [`Matrix4`] whose projection to the screen is a homography ([`Homography`]).

use lode_css::{ComputedStyle, LengthPercentage, TransformFunction};
use lode_layout::Rect;

/// Matrix entries `a`..`d` larger than this make the transform invalid (the box paints
/// nothing), as do `e` and `f` beyond [`MAX_TRANSLATION`]. This keeps every coordinate far
/// inside what `f32` rasterization handles and turns `skewX(90deg)` (an infinite tangent) into
/// a non-invertible, invisible box as in other engines.
const MAX_LINEAR: f64 = 1.0e7;
const MAX_TRANSLATION: f64 = 1.0e9;

/// An affine transform `x' = a*x + c*y + e`, `y' = b*x + d*y + f` (the CSS `matrix()` layout).
#[derive(Copy, Clone, Debug, PartialEq)]
pub struct Matrix {
    pub a: f64,
    pub b: f64,
    pub c: f64,
    pub d: f64,
    pub e: f64,
    pub f: f64,
}

impl Matrix {
    pub const IDENTITY: Matrix = Matrix {
        a: 1.0,
        b: 0.0,
        c: 0.0,
        d: 1.0,
        e: 0.0,
        f: 0.0,
    };

    pub fn translate(x: f64, y: f64) -> Matrix {
        Matrix {
            e: x,
            f: y,
            ..Matrix::IDENTITY
        }
    }

    pub fn scale(x: f64, y: f64) -> Matrix {
        Matrix {
            a: x,
            d: y,
            ..Matrix::IDENTITY
        }
    }

    /// A clockwise rotation (CSS `rotate()`, y axis down) by `degrees`.
    pub fn rotate(degrees: f64) -> Matrix {
        // Reduced first so huge angles keep their precision.
        let (sin, cos) = degrees.rem_euclid(360.0).to_radians().sin_cos();
        Matrix {
            a: cos,
            b: sin,
            c: -sin,
            d: cos,
            e: 0.0,
            f: 0.0,
        }
    }

    pub fn skew(x_degrees: f64, y_degrees: f64) -> Matrix {
        Matrix {
            c: x_degrees.rem_euclid(360.0).to_radians().tan(),
            b: y_degrees.rem_euclid(360.0).to_radians().tan(),
            ..Matrix::IDENTITY
        }
    }

    pub fn from_f32(m: [f32; 6]) -> Matrix {
        Matrix {
            a: f64::from(m[0]),
            b: f64::from(m[1]),
            c: f64::from(m[2]),
            d: f64::from(m[3]),
            e: f64::from(m[4]),
            f: f64::from(m[5]),
        }
    }

    pub fn to_f32(self) -> [f32; 6] {
        [
            self.a as f32,
            self.b as f32,
            self.c as f32,
            self.d as f32,
            self.e as f32,
            self.f as f32,
        ]
    }

    /// `self * o`: the transform that applies `o` first, then `self` (so `A B C` in a CSS
    /// transform list is `A.compose(B).compose(C)`).
    pub fn compose(self, o: Matrix) -> Matrix {
        Matrix {
            a: self.a * o.a + self.c * o.b,
            b: self.b * o.a + self.d * o.b,
            c: self.a * o.c + self.c * o.d,
            d: self.b * o.c + self.d * o.d,
            e: self.a * o.e + self.c * o.f + self.e,
            f: self.b * o.e + self.d * o.f + self.f,
        }
    }

    pub fn apply(self, x: f64, y: f64) -> (f64, f64) {
        (
            self.a * x + self.c * y + self.e,
            self.b * x + self.d * y + self.f,
        )
    }

    pub fn determinant(self) -> f64 {
        self.a * self.d - self.b * self.c
    }

    /// The inverse, or `None` for a matrix that is not finite or (nearly) singular.
    pub fn invert(self) -> Option<Matrix> {
        let det = self.determinant();
        if !det.is_finite() || det.abs() < 1.0e-12 {
            return None;
        }
        let (a, b, c, d) = (self.d / det, -self.b / det, -self.c / det, self.a / det);
        let m = Matrix {
            a,
            b,
            c,
            d,
            e: -(a * self.e + c * self.f),
            f: -(b * self.e + d * self.f),
        };
        [m.a, m.b, m.c, m.d, m.e, m.f]
            .iter()
            .all(|v| v.is_finite())
            .then_some(m)
    }

    pub fn is_identity(self) -> bool {
        self == Matrix::IDENTITY
    }

    /// Whether all entries are finite, the linear part and translation are within sane
    /// bounds and the matrix is invertible: the only matrices that are painted.
    pub fn is_paintable(self) -> bool {
        [self.a, self.b, self.c, self.d]
            .iter()
            .all(|v| v.abs() <= MAX_LINEAR)
            && [self.e, self.f].iter().all(|v| v.abs() <= MAX_TRANSLATION)
            && self.invert().is_some()
    }

    /// The axis-aligned bounding box `(x0, y0, x1, y1)` of the image of the rectangle.
    pub fn bounds_of(self, x0: f64, y0: f64, x1: f64, y1: f64) -> (f64, f64, f64, f64) {
        let pts = [
            self.apply(x0, y0),
            self.apply(x1, y0),
            self.apply(x1, y1),
            self.apply(x0, y1),
        ];
        let mut r = (pts[0].0, pts[0].1, pts[0].0, pts[0].1);
        for p in &pts[1..] {
            r = (r.0.min(p.0), r.1.min(p.1), r.2.max(p.0), r.3.max(p.1));
        }
        r
    }

    /// The bounding rectangle (document px) of `rect` under this transform; `None` if it is
    /// not finite.
    pub fn bounds_rect(self, rect: Rect) -> Option<Rect> {
        let (x0, y0, x1, y1) = self.bounds_of(
            f64::from(rect.x),
            f64::from(rect.y),
            f64::from(rect.x) + f64::from(rect.width),
            f64::from(rect.y) + f64::from(rect.height),
        );
        let r = Rect {
            x: x0 as f32,
            y: y0 as f32,
            width: (x1 - x0) as f32,
            height: (y1 - y0) as f32,
        };
        [r.x, r.y, r.width, r.height]
            .iter()
            .all(|v| v.is_finite())
            .then_some(r)
    }
}

fn resolve(lp: &LengthPercentage, base: f32) -> f64 {
    f64::from(match *lp {
        LengthPercentage::Px(v) => v,
        LengthPercentage::Percent(p) => p / 100.0 * base,
        LengthPercentage::Calc(ref c) => c.resolve(base),
    })
}

/// The matrix of one 2D transform function for a border box of `w` x `h` px.
pub fn function_matrix(f: &TransformFunction, w: f32, h: f32) -> Matrix {
    match *f {
        TransformFunction::Matrix(m) => Matrix::from_f32(m),
        TransformFunction::Translate(ref x, ref y) => {
            Matrix::translate(resolve(x, w), resolve(y, h))
        }
        TransformFunction::Scale(x, y) => Matrix::scale(f64::from(x), f64::from(y)),
        TransformFunction::Rotate(a) => Matrix::rotate(f64::from(a)),
        TransformFunction::Skew(x, y) => Matrix::skew(f64::from(x), f64::from(y)),
        _ => Matrix::IDENTITY,
    }
}

/// Whether `style.transform` has a 3D function.
pub fn has_3d_transform(style: &ComputedStyle) -> bool {
    style.transform.iter().any(|f| {
        matches!(
            f,
            TransformFunction::Matrix3d(_)
                | TransformFunction::Translate3d(..)
                | TransformFunction::Scale3d(..)
                | TransformFunction::Rotate3d(..)
                | TransformFunction::Perspective(_)
        )
    })
}

/// The transform of a box with border box `border_box` in document coordinates: the functions
/// of `style.transform` composed left to right, applied around the point `transform-origin`
/// names in the border box (CSS Transforms 2 §6, `transform-box: border-box`). `None` when the
/// result is not invertible, not finite or absurdly large; such a box paints nothing. The
/// transform-origin z is taken as 0.
pub fn box_matrix(style: &ComputedStyle, border_box: Rect) -> Option<Matrix> {
    let (w, h) = (border_box.width, border_box.height);
    let mut m = Matrix::IDENTITY;
    for f in &style.transform {
        m = m.compose(function_matrix(f, w, h));
    }
    let ox = f64::from(border_box.x) + resolve(&style.transform_origin.x, w);
    let oy = f64::from(border_box.y) + resolve(&style.transform_origin.y, h);
    let full = Matrix::translate(ox, oy)
        .compose(m)
        .compose(Matrix::translate(-ox, -oy));
    full.is_paintable().then_some(full)
}

/// A 4x4 transform matrix in row-major order (`m[row * 4 + col]`), in the CSS coordinate
/// system (x right, y down, z toward the viewer). A point `(x, y, z, 1)` maps to
/// `M * (x, y, z, 1)`; the projected point is the first two coordinates divided by the
/// fourth.
#[derive(Copy, Clone, Debug, PartialEq)]
pub struct Matrix4 {
    pub m: [f64; 16],
}

impl Matrix4 {
    pub const IDENTITY: Matrix4 = Matrix4 {
        m: [
            1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0,
        ],
    };

    /// A CSS `matrix3d()`, whose 16 arguments are in column-major order.
    pub fn from_css(v: [f32; 16]) -> Matrix4 {
        let mut m = [0.0f64; 16];
        for row in 0..4 {
            for col in 0..4 {
                m[row * 4 + col] = f64::from(v[col * 4 + row]);
            }
        }
        Matrix4 { m }
    }

    pub fn from_affine(a: Matrix) -> Matrix4 {
        Matrix4 {
            m: [
                a.a, a.c, 0.0, a.e, a.b, a.d, 0.0, a.f, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0,
            ],
        }
    }

    pub fn translate(x: f64, y: f64, z: f64) -> Matrix4 {
        Matrix4 {
            m: [
                1.0, 0.0, 0.0, x, 0.0, 1.0, 0.0, y, 0.0, 0.0, 1.0, z, 0.0, 0.0, 0.0, 1.0,
            ],
        }
    }

    pub fn scale(x: f64, y: f64, z: f64) -> Matrix4 {
        Matrix4 {
            m: [
                x, 0.0, 0.0, 0.0, 0.0, y, 0.0, 0.0, 0.0, 0.0, z, 0.0, 0.0, 0.0, 0.0, 1.0,
            ],
        }
    }

    /// A rotation around the axis `(x, y, z)` by `degrees` (CSS Transforms 2 §10). A zero
    /// axis is the identity (the parser rejects it).
    pub fn rotate3d(x: f64, y: f64, z: f64, degrees: f64) -> Matrix4 {
        let n = (x * x + y * y + z * z).sqrt();
        if !(n > 0.0 && n.is_finite()) {
            return Matrix4::IDENTITY;
        }
        let (x, y, z) = (x / n, y / n, z / n);
        let (sin, cos) = degrees.rem_euclid(360.0).to_radians().sin_cos();
        let t = 1.0 - cos;
        Matrix4 {
            m: [
                cos + x * x * t,
                x * y * t - z * sin,
                x * z * t + y * sin,
                0.0,
                y * x * t + z * sin,
                cos + y * y * t,
                y * z * t - x * sin,
                0.0,
                z * x * t - y * sin,
                z * y * t + x * sin,
                cos + z * z * t,
                0.0,
                0.0,
                0.0,
                0.0,
                1.0,
            ],
        }
    }

    /// `perspective(d)`: `w' = 1 - z / d`.
    pub fn perspective(d: f64) -> Matrix4 {
        let mut m = Matrix4::IDENTITY.m;
        m[14] = -1.0 / d;
        Matrix4 { m }
    }

    /// `self * o`: the transform that applies `o` first, then `self`.
    pub fn compose(self, o: Matrix4) -> Matrix4 {
        let mut r = [0.0f64; 16];
        for row in 0..4 {
            for col in 0..4 {
                let mut v = 0.0;
                for k in 0..4 {
                    v += self.m[row * 4 + k] * o.m[k * 4 + col];
                }
                r[row * 4 + col] = v;
            }
        }
        Matrix4 { m: r }
    }

    pub fn apply(self, x: f64, y: f64, z: f64, w: f64) -> [f64; 4] {
        let m = &self.m;
        [
            m[0] * x + m[1] * y + m[2] * z + m[3] * w,
            m[4] * x + m[5] * y + m[6] * z + m[7] * w,
            m[8] * x + m[9] * y + m[10] * z + m[11] * w,
            m[12] * x + m[13] * y + m[14] * z + m[15] * w,
        ]
    }

    /// The z component of the image of the normal `(0, 0, 1)`: negative when the box faces
    /// away from the viewer (`backface-visibility`).
    pub fn normal_z(self) -> f64 {
        self.m[10]
    }

    /// The affine matrix on the z = 0 plane, or `None` when the transform is projective
    /// inside the viewport (a nonzero w row) or not finite.
    pub fn to_affine(self) -> Option<Matrix> {
        let m = &self.m;
        if !m.iter().all(|v| v.is_finite()) || m[12] != 0.0 || m[13] != 0.0 {
            return None;
        }
        let s = if m[15] != 0.0 { m[15] } else { return None };
        let a = Matrix {
            a: m[0] / s,
            b: m[4] / s,
            c: m[1] / s,
            d: m[5] / s,
            e: m[3] / s,
            f: m[7] / s,
        };
        [a.a, a.b, a.c, a.d, a.e, a.f]
            .iter()
            .all(|v| v.is_finite())
            .then_some(a)
    }

    /// The inverse, or `None` for a singular or non-finite matrix.
    #[allow(clippy::needless_range_loop)]
    pub fn invert(self) -> Option<Matrix4> {
        let mut a = [[0.0f64; 8]; 4];
        for row in 0..4 {
            for col in 0..4 {
                a[row][col] = self.m[row * 4 + col];
                a[row][4 + col] = if row == col { 1.0 } else { 0.0 };
            }
        }
        for col in 0..4 {
            let mut pivot = col;
            for row in col + 1..4 {
                if a[row][col].abs() > a[pivot][col].abs() {
                    pivot = row;
                }
            }
            let pivot_value = a[pivot][col].abs();
            if pivot_value.is_nan() || pivot_value <= 1.0e-12 {
                return None;
            }
            a.swap(col, pivot);
            let p = a[col][col];
            for v in &mut a[col] {
                *v /= p;
                if !v.is_finite() {
                    return None;
                }
            }
            for row in 0..4 {
                if row == col {
                    continue;
                }
                let f = a[row][col];
                if f == 0.0 {
                    continue;
                }
                let pivot_row = a[col];
                for (x, y) in a[row].iter_mut().zip(pivot_row.iter()) {
                    *x -= f * *y;
                }
            }
        }
        let mut m = [0.0f64; 16];
        for row in 0..4 {
            for col in 0..4 {
                m[row * 4 + col] = a[row][4 + col];
                if !m[row * 4 + col].is_finite() {
                    return None;
                }
            }
        }
        Some(Matrix4 { m })
    }

    /// Whether all entries are finite, the linear part and translation are within sane bounds
    /// and the matrix is invertible: the only matrices that are painted.
    pub fn is_paintable(self) -> bool {
        let m = &self.m;
        let linear = [0, 1, 2, 4, 5, 6, 8, 9, 10];
        linear.iter().all(|&i| m[i].abs() <= MAX_LINEAR)
            && [3, 7, 11].iter().all(|&i| m[i].abs() <= MAX_TRANSLATION)
            && [12, 13, 14, 15]
                .iter()
                .all(|&i| m[i].abs() <= MAX_TRANSLATION)
            && self.invert().is_some()
    }

    /// The axis-aligned bounding box `(x0, y0, x1, y1)` of the projection of the z = 0
    /// rectangle; `None` when a corner is behind the viewer or not finite.
    pub fn bounds_of(self, x0: f64, y0: f64, x1: f64, y1: f64) -> Option<(f64, f64, f64, f64)> {
        let h = Homography::from_matrix4(&self);
        h.bounds_of(x0, y0, x1, y1)
    }

    /// The bounding rectangle (document px) of `rect` under this transform; `None` if it is
    /// not finite or reaches behind the viewer.
    pub fn bounds_rect(self, rect: Rect) -> Option<Rect> {
        let (x0, y0, x1, y1) = self.bounds_of(
            f64::from(rect.x),
            f64::from(rect.y),
            f64::from(rect.x) + f64::from(rect.width),
            f64::from(rect.y) + f64::from(rect.height),
        )?;
        let r = Rect {
            x: x0 as f32,
            y: y0 as f32,
            width: (x1 - x0) as f32,
            height: (y1 - y0) as f32,
        };
        [r.x, r.y, r.width, r.height]
            .iter()
            .all(|v| v.is_finite())
            .then_some(r)
    }
}

/// A 3x3 homography in row-major order (`m[row * 3 + col]`): the projection of the z = 0
/// plane under a [`Matrix4`] (or any 2D affine transform).
#[derive(Copy, Clone, Debug, PartialEq)]
pub struct Homography {
    pub m: [f64; 9],
}

impl Homography {
    pub const IDENTITY: Homography = Homography {
        m: [1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0],
    };

    /// The projection of the z = 0 plane under `m`: `(x, y, 1)` maps to
    /// `(m00 x + m01 y + m03, m10 x + m11 y + m13, m30 x + m31 y + m33)`, divided by the
    /// third component.
    pub fn from_matrix4(m: &Matrix4) -> Homography {
        let a = &m.m;
        Homography {
            m: [a[0], a[1], a[3], a[4], a[5], a[7], a[12], a[13], a[15]],
        }
    }

    /// A 2D affine transform `x' = a x + c y + e`, `y' = b x + d y + f`.
    pub fn from_affine(a: f64, b: f64, c: f64, d: f64, e: f64, f: f64) -> Homography {
        Homography {
            m: [a, c, e, b, d, f, 0.0, 0.0, 1.0],
        }
    }

    pub fn translate(x: f64, y: f64) -> Homography {
        Homography::from_affine(1.0, 0.0, 0.0, 1.0, x, y)
    }

    /// `self * o`: applies `o` first, then `self`.
    pub fn compose(self, o: Homography) -> Homography {
        let mut r = [0.0f64; 9];
        for row in 0..3 {
            for col in 0..3 {
                let mut v = 0.0;
                for k in 0..3 {
                    v += self.m[row * 3 + k] * o.m[k * 3 + col];
                }
                r[row * 3 + col] = v;
            }
        }
        Homography { m: r }
    }

    /// Projects `(x, y)`; `None` when it lies on or behind the horizon or is not finite.
    pub fn project(self, x: f64, y: f64) -> Option<(f64, f64)> {
        let m = &self.m;
        let w = m[6] * x + m[7] * y + m[8];
        if !w.is_finite() || w <= 1.0e-9 {
            return None;
        }
        let px = (m[0] * x + m[1] * y + m[2]) / w;
        let py = (m[3] * x + m[4] * y + m[5]) / w;
        (px.is_finite() && py.is_finite()).then_some((px, py))
    }

    pub fn invert(self) -> Option<Homography> {
        let m = &self.m;
        let c00 = m[4] * m[8] - m[5] * m[7];
        let c01 = m[5] * m[6] - m[3] * m[8];
        let c02 = m[3] * m[7] - m[4] * m[6];
        let det = m[0] * c00 + m[1] * c01 + m[2] * c02;
        if !det.is_finite() || det.abs() < 1.0e-12 {
            return None;
        }
        let inv = [
            c00 / det,
            (m[2] * m[7] - m[1] * m[8]) / det,
            (m[1] * m[5] - m[2] * m[4]) / det,
            c01 / det,
            (m[0] * m[8] - m[2] * m[6]) / det,
            (m[2] * m[3] - m[0] * m[5]) / det,
            c02 / det,
            (m[1] * m[6] - m[0] * m[7]) / det,
            (m[0] * m[4] - m[1] * m[3]) / det,
        ];
        inv.iter()
            .all(|v| v.is_finite())
            .then_some(Homography { m: inv })
    }

    /// The bounding box `(x0, y0, x1, y1)` of the projection of the rectangle; `None` when a
    /// corner is on or behind the horizon or not finite.
    pub fn bounds_of(self, x0: f64, y0: f64, x1: f64, y1: f64) -> Option<(f64, f64, f64, f64)> {
        let (a, b) = (self.project(x0, y0)?, self.project(x1, y0)?);
        let (c, d) = (self.project(x1, y1)?, self.project(x0, y1)?);
        let minx = a.0.min(b.0).min(c.0).min(d.0);
        let maxx = a.0.max(b.0).max(c.0).max(d.0);
        let miny = a.1.min(b.1).min(c.1).min(d.1);
        let maxy = a.1.max(b.1).max(c.1).max(d.1);
        [minx, miny, maxx, maxy]
            .iter()
            .all(|v| v.is_finite())
            .then_some((minx, miny, maxx, maxy))
    }
}

/// The matrix of one transform function for a border box of `w` x `h` px in 4x4 form.
pub fn function_matrix4(f: &TransformFunction, w: f32, h: f32) -> Matrix4 {
    match *f {
        TransformFunction::Matrix(m) => Matrix4::from_affine(Matrix::from_f32(m)),
        TransformFunction::Matrix3d(m) => Matrix4::from_css(m),
        TransformFunction::Translate(ref x, ref y) => {
            Matrix4::translate(resolve(x, w), resolve(y, h), 0.0)
        }
        TransformFunction::Translate3d(ref x, ref y, z) => {
            Matrix4::translate(resolve(x, w), resolve(y, h), f64::from(z))
        }
        TransformFunction::Scale(x, y) => Matrix4::scale(f64::from(x), f64::from(y), 1.0),
        TransformFunction::Scale3d(x, y, z) => {
            Matrix4::scale(f64::from(x), f64::from(y), f64::from(z))
        }
        TransformFunction::Rotate(a) => Matrix4::rotate3d(0.0, 0.0, 1.0, f64::from(a)),
        TransformFunction::Rotate3d(x, y, z, a) => {
            Matrix4::rotate3d(f64::from(x), f64::from(y), f64::from(z), f64::from(a))
        }
        TransformFunction::Skew(x, y) => {
            let mut m = Matrix4::IDENTITY.m;
            m[1] = f64::from(x).rem_euclid(360.0).to_radians().tan();
            m[4] = f64::from(y).rem_euclid(360.0).to_radians().tan();
            Matrix4 { m }
        }
        TransformFunction::Perspective(d) => Matrix4::perspective(f64::from(d).max(1.0)),
    }
}

/// The transform of a box as a 4x4 matrix, in document coordinates with `transform-origin`
/// folded in. `None` when the matrix is not paintable. Only meaningful when
/// [`has_3d_transform`] is true.
pub fn box_matrix4(style: &ComputedStyle, border_box: Rect) -> Option<Matrix4> {
    let (w, h) = (border_box.width, border_box.height);
    let mut m = Matrix4::IDENTITY;
    for f in &style.transform {
        m = m.compose(function_matrix4(f, w, h));
    }
    let ox = f64::from(border_box.x) + resolve(&style.transform_origin.x, w);
    let oy = f64::from(border_box.y) + resolve(&style.transform_origin.y, h);
    let full = Matrix4::translate(ox, oy, 0.0)
        .compose(m)
        .compose(Matrix4::translate(-ox, -oy, 0.0));
    full.is_paintable().then_some(full)
}
