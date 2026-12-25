//! Transform matrices (CSS Transforms 1, 2): composition of the computed `transform` list of
//! a box and `transform-origin` into a matrix in document coordinates. A matrix whose
//! perspective row is not `0 0 0 1` (or a box under the `perspective` property of its
//! parent) projects its plane through a homography (`Homography`).
//!
//! Deliberate limits: `transform-origin`'s z component is ignored; 3D rendering contexts
//! (`transform-style: preserve-3d`) are not depth sorted, and an animated or transitioned box
//! that establishes one stays on the CPU. A box with a corner on or behind the viewer plane
//! (`w <= 0`) paints nothing.

use crate::Rect;
use lode_css::{ComputedStyle, LengthPercentage, TransformFunction, TransformOrigin};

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

/// The matrix of one transform function for a border box of `w` x `h` px.
pub fn function_matrix(f: &TransformFunction, w: f32, h: f32) -> Matrix {
    match *f {
        TransformFunction::Matrix(m) => Matrix::from_f32(m),
        TransformFunction::Translate(ref x, ref y) => {
            Matrix::translate(resolve(x, w), resolve(y, h))
        }
        TransformFunction::Scale(x, y) => Matrix::scale(f64::from(x), f64::from(y)),
        TransformFunction::Rotate(a) => Matrix::rotate(f64::from(a)),
        TransformFunction::Skew(x, y) => Matrix::skew(f64::from(x), f64::from(y)),
        // Orthographic projection (z dropped) of this function alone; lists with 3D
        // functions are composed in 4x4 by `matrix4` instead.
        TransformFunction::Matrix3d(m) => project(&m.map(f64::from)),
    }
}

/// A column-major 4x4 (the `matrix3d()` order) as the 2D matrix of its xy projection.
fn project(m: &[f64; 16]) -> Matrix {
    Matrix {
        a: m[0],
        b: m[1],
        c: m[4],
        d: m[5],
        e: m[12],
        f: m[13],
    }
}

fn lift(m: Matrix) -> [f64; 16] {
    [
        m.a, m.b, 0.0, 0.0, m.c, m.d, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, m.e, m.f, 0.0, 1.0,
    ]
}

/// A column-major 4x4 matrix (the CSS `matrix3d()` order): `p' = M * p` for column vectors.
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

    fn translate(x: f64, y: f64, z: f64) -> Matrix4 {
        let mut m = Matrix4::IDENTITY;
        (m.m[12], m.m[13], m.m[14]) = (x, y, z);
        m
    }

    /// `self * o`: `o` applies first.
    pub fn compose(self, o: Matrix4) -> Matrix4 {
        let mut r = [0.0; 16];
        for c in 0..4 {
            for row in 0..4 {
                r[c * 4 + row] = (0..4).map(|k| self.m[k * 4 + row] * o.m[c * 4 + k]).sum();
            }
        }
        Matrix4 { m: r }
    }

    fn is_finite(&self) -> bool {
        self.m.iter().all(|v| v.is_finite())
    }

    /// The z component of the normal of the plane transformed by this matrix (the
    /// inverse-transpose applied to `(0, 0, 1, 0)`): the cofactor `C[2][2]`, the determinant
    /// of the rows and columns 0, 1 and 3. Negative when the front face points away.
    fn normal_z(&self) -> f64 {
        let a = |r: usize, c: usize| self.m[c * 4 + r];
        let m = [
            a(0, 0),
            a(0, 1),
            a(0, 3),
            a(1, 0),
            a(1, 1),
            a(1, 3),
            a(3, 0),
            a(3, 1),
            a(3, 3),
        ];
        m[0] * (m[4] * m[8] - m[5] * m[7]) - m[1] * (m[3] * m[8] - m[5] * m[6])
            + m[2] * (m[3] * m[7] - m[4] * m[6])
    }
}

/// A projective map of the plane `z = 0` (3x3, row-major): `(x, y)` maps to
/// `((a*x + b*y + c) / w, (d*x + e*y + f) / w)` with `w = g*x + h*y + i`. Points with
/// `w <= 0` are on or behind the viewer plane and paint nothing.
#[derive(Copy, Clone, Debug, PartialEq)]
pub struct Homography {
    pub m: [f64; 9],
}

impl Homography {
    pub const IDENTITY: Homography = Homography {
        m: [1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0],
    };

    pub fn from_f32(m: [f32; 9]) -> Homography {
        Homography {
            m: m.map(f64::from),
        }
    }

    pub fn to_f32(self) -> [f32; 9] {
        self.m.map(|v| v as f32)
    }

    fn from_matrix4(m: &Matrix4) -> Homography {
        // Columns 0, 1 and 3 of the 4x4: the plane `z = 0` (column 2 is multiplied by 0).
        let a = |row: usize, col: usize| m.m[col * 4 + row];
        Homography {
            m: [
                a(0, 0),
                a(0, 1),
                a(0, 3),
                a(1, 0),
                a(1, 1),
                a(1, 3),
                a(3, 0),
                a(3, 1),
                a(3, 3),
            ],
        }
    }

    /// `self * o`: `o` applies first.
    pub fn compose(self, o: Homography) -> Homography {
        let mut r = [0.0; 9];
        for row in 0..3 {
            for c in 0..3 {
                r[row * 3 + c] = (0..3).map(|k| self.m[row * 3 + k] * o.m[k * 3 + c]).sum();
            }
        }
        Homography { m: r }
    }

    pub fn invert(self) -> Option<Homography> {
        let m = self.m;
        let det = m[0] * (m[4] * m[8] - m[5] * m[7]) - m[1] * (m[3] * m[8] - m[5] * m[6])
            + m[2] * (m[3] * m[7] - m[4] * m[6]);
        if !det.is_finite() || det.abs() < 1e-12 {
            return None;
        }
        let inv = Homography {
            m: [
                (m[4] * m[8] - m[5] * m[7]) / det,
                (m[2] * m[7] - m[1] * m[8]) / det,
                (m[1] * m[5] - m[2] * m[4]) / det,
                (m[5] * m[6] - m[3] * m[8]) / det,
                (m[0] * m[8] - m[2] * m[6]) / det,
                (m[2] * m[3] - m[0] * m[5]) / det,
                (m[3] * m[7] - m[4] * m[6]) / det,
                (m[1] * m[6] - m[0] * m[7]) / det,
                (m[0] * m[4] - m[1] * m[3]) / det,
            ],
        };
        inv.m.iter().all(|v| v.is_finite()).then_some(inv)
    }

    pub fn is_identity(self) -> bool {
        self.m == Homography::IDENTITY.m
    }

    /// Whether entries are finite and bounded and the homography is invertible.
    pub fn is_paintable(self) -> bool {
        let m = self.m;
        m.iter().all(|v| v.is_finite())
            && [m[0], m[1], m[3], m[4], m[6], m[7]]
                .iter()
                .all(|v| v.abs() <= MAX_LINEAR)
            && [m[2], m[5]].iter().all(|v| v.abs() <= MAX_TRANSLATION)
            && self.invert().is_some()
    }

    /// Maps `(x, y)` with `w > 0`; `None` on or behind the viewer plane or not finite.
    pub fn project(self, x: f64, y: f64) -> Option<(f64, f64)> {
        let m = self.m;
        let w = m[6] * x + m[7] * y + m[8];
        if w <= 0.0 || !w.is_finite() {
            return None;
        }
        let px = (m[0] * x + m[1] * y + m[2]) / w;
        let py = (m[3] * x + m[4] * y + m[5]) / w;
        (px.is_finite() && py.is_finite()).then_some((px, py))
    }

    /// Maps a point through the inverse without requiring the forward denominator's sign
    /// (for hit testing: the caller checks the sign of the inverse denominator).
    pub fn project_inverse(self, x: f64, y: f64) -> Option<(f64, f64)> {
        let inv = self.invert()?;
        let m = inv.m;
        let w = m[6] * x + m[7] * y + m[8];
        if w <= 0.0 || !w.is_finite() {
            return None;
        }
        let px = (m[0] * x + m[1] * y + m[2]) / w;
        let py = (m[3] * x + m[4] * y + m[5]) / w;
        (px.is_finite() && py.is_finite()).then_some((px, py))
    }

    /// The bounding box `(x0, y0, x1, y1)` of the image of a rectangle, `None` when any
    /// corner is on or behind the viewer plane (`w <= 0`), not finite or absurdly far.
    pub fn bounds_of(self, x0: f64, y0: f64, x1: f64, y1: f64) -> Option<(f64, f64, f64, f64)> {
        let corners = [(x0, y0), (x1, y0), (x1, y1), (x0, y1)];
        let mut out: Option<(f64, f64, f64, f64)> = None;
        for (x, y) in corners {
            let (px, py) = self.project(x, y)?;
            out = Some(match out {
                None => (px, py, px, py),
                Some((a, b, c, d)) => (a.min(px), b.min(py), c.max(px), d.max(py)),
            });
        }
        let (a, b, c, d) = out?;
        (c.abs() <= MAX_TRANSLATION * 10.0
            && d.abs() <= MAX_TRANSLATION * 10.0
            && a.abs() <= MAX_TRANSLATION * 10.0
            && b.abs() <= MAX_TRANSLATION * 10.0)
            .then_some(out?)
    }

    /// The bounding box of the image of `rect`.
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

    /// The bounding box of the part of `rect` (source coordinates) whose image is inside
    /// `dest` (x0, y0, x1, y1) and has `w > 0`: a convex polygon clipped by five linear
    /// half-planes. `None` when it is empty or not finite.
    pub fn preimage_bounds(
        self,
        rect: Rect,
        dest: (f64, f64, f64, f64),
    ) -> Option<(f64, f64, f64, f64)> {
        let (x0, y0) = (f64::from(rect.x), f64::from(rect.y));
        let (x1, y1) = (x0 + f64::from(rect.width), y0 + f64::from(rect.height));
        self.preimage_bounds_f64(x0, y0, x1, y1, dest)
    }

    /// [`Homography::preimage_bounds`] with source coordinates as f64.
    pub fn preimage_bounds_f64(
        self,
        x0: f64,
        y0: f64,
        x1: f64,
        y1: f64,
        dest: (f64, f64, f64, f64),
    ) -> Option<(f64, f64, f64, f64)> {
        let (dx0, dy0, dx1, dy1) = dest;
        if ![dx0, dy0, dx1, dy1].iter().all(|v| v.is_finite()) {
            return None;
        }
        if ![x0, y0, x1, y1].iter().all(|v| v.is_finite()) || x1 <= x0 || y1 <= y0 {
            return None;
        }
        let m = self.m;
        let mut pts = vec![(x0, y0), (x1, y0), (x1, y1), (x0, y1)];
        let planes = [
            (m[6], m[7], m[8]),
            (m[0] - dx0 * m[6], m[1] - dx0 * m[7], m[2] - dx0 * m[8]),
            (dx1 * m[6] - m[0], dx1 * m[7] - m[1], dx1 * m[8] - m[2]),
            (m[3] - dy0 * m[6], m[4] - dy0 * m[7], m[5] - dy0 * m[8]),
            (dy1 * m[6] - m[3], dy1 * m[7] - m[4], dy1 * m[8] - m[5]),
        ];
        for plane in planes {
            pts = clip_polygon(pts, plane);
            if pts.is_empty() {
                return None;
            }
        }
        if pts.len() < 3 {
            return None;
        }
        let (mut a, mut b, mut c, mut d) = (pts[0].0, pts[0].1, pts[0].0, pts[0].1);
        for (x, y) in &pts[1..] {
            (a, b, c, d) = (a.min(*x), b.min(*y), c.max(*x), d.max(*y));
        }
        [a, b, c, d]
            .iter()
            .all(|v| v.is_finite())
            .then_some((a, b, c, d))
    }
}

fn clip_polygon(pts: Vec<(f64, f64)>, (a, b, c): (f64, f64, f64)) -> Vec<(f64, f64)> {
    if pts.is_empty() {
        return pts;
    }
    let mut out = Vec::with_capacity(pts.len() + 2);
    for i in 0..pts.len() {
        let p = pts[i];
        let q = pts[(i + 1) % pts.len()];
        let (dp, dq) = (a * p.0 + b * p.1 + c, a * q.0 + b * q.1 + c);
        if dp >= 0.0 {
            out.push(p);
        }
        if (dp >= 0.0) != (dq >= 0.0) {
            let denom = dp - dq;
            if denom != 0.0 {
                let t = dp / denom;
                out.push((p.0 + t * (q.0 - p.0), p.1 + t * (q.1 - p.1)));
            }
        }
    }
    out
}

/// The projection of a box's composed transform: an affine 2D matrix when the bottom row
/// is `0 0 0 1`, else a homography.
#[derive(Copy, Clone, Debug, PartialEq)]
pub enum BoxTransform {
    Affine(Matrix),
    Projective(Homography),
}

impl BoxTransform {
    pub fn is_identity(self) -> bool {
        match self {
            BoxTransform::Affine(m) => m.is_identity(),
            BoxTransform::Projective(h) => h.is_identity(),
        }
    }

    pub fn bounds_rect(self, rect: Rect) -> Option<Rect> {
        match self {
            BoxTransform::Affine(m) => m.bounds_rect(rect),
            BoxTransform::Projective(h) => h.bounds_rect(rect),
        }
    }
}

/// The 4x4 matrix of a transform list applied around `origin` in `border_box`.
pub fn matrix4(
    functions: &[TransformFunction],
    origin: &TransformOrigin,
    border_box: Rect,
) -> Option<Matrix4> {
    if functions.is_empty() {
        return Some(Matrix4::IDENTITY);
    }
    let (w, h) = (border_box.width, border_box.height);
    let mut m = Matrix4::IDENTITY;
    for f in functions {
        let g = match f {
            TransformFunction::Matrix3d(v) => Matrix4 {
                m: v.map(f64::from),
            },
            f => Matrix4 {
                m: lift(function_matrix(f, w, h)),
            },
        };
        m = m.compose(g);
    }
    let ox = f64::from(border_box.x) + resolve(&origin.x, w);
    let oy = f64::from(border_box.y) + resolve(&origin.y, h);
    if ![ox, oy].iter().all(|v| v.is_finite()) {
        return None;
    }
    let full = Matrix4::translate(ox, oy, 0.0)
        .compose(m)
        .compose(Matrix4::translate(-ox, -oy, 0.0));
    full.is_finite().then_some(full)
}

/// The 4x4 matrix of the `perspective` property of a box with `border_box` (CSS
/// Transforms 2 §10): `T(origin) * perspective(d) * T(-origin)`, or `None` when the
/// property is `none`.
pub fn perspective_matrix4(style: &ComputedStyle, border_box: Rect) -> Option<Matrix4> {
    let d = style.perspective?;
    let (w, h) = (border_box.width, border_box.height);
    let ox = f64::from(border_box.x) + resolve(&style.perspective_origin.x, w);
    let oy = f64::from(border_box.y) + resolve(&style.perspective_origin.y, h);
    if ![ox, oy].iter().all(|v| v.is_finite()) {
        return None;
    }
    let d = f64::from(if d.is_finite() { d.max(1.0) } else { 1.0 });
    let mut p = Matrix4::IDENTITY;
    p.m[11] = -1.0 / d;
    let full = Matrix4::translate(ox, oy, 0.0)
        .compose(p)
        .compose(Matrix4::translate(-ox, -oy, 0.0));
    full.is_finite().then_some(full)
}

/// Projects a box's 4x4 transform to the plane `z = 0`, `None` when the result is not
/// finite, not invertible or absurdly large.
pub fn project_matrix(m: &Matrix4) -> Option<BoxTransform> {
    let v = m.m;
    if !v.iter().all(|x| x.is_finite()) {
        return None;
    }
    let affine = v[3].abs() < 1e-12
        && v[7].abs() < 1e-12
        && v[11].abs() < 1e-12
        && (v[15] - 1.0).abs() < 1e-12;
    if affine {
        let m = Matrix {
            a: v[0],
            b: v[1],
            c: v[4],
            d: v[5],
            e: v[12],
            f: v[13],
        };
        m.is_paintable().then_some(BoxTransform::Affine(m))
    } else {
        let h = Homography::from_matrix4(m);
        h.is_paintable().then_some(BoxTransform::Projective(h))
    }
}

/// The transform of a box with `border_box` in a box with `parent` (its style and border box),
/// whose `perspective` counts: `None` when nothing of the box has an area.
pub(crate) fn placed_transform(
    style: &ComputedStyle,
    border_box: Rect,
    parent: (&ComputedStyle, Rect),
) -> Option<BoxTransform> {
    let own = matrix4(&style.transform_list(), &style.transform_origin, border_box)?;
    project_matrix(&match perspective_matrix4(parent.0, parent.1) {
        Some(p) => p.compose(own),
        None => own,
    })
}

/// Whether `m` turns the front face away (the z component of the transformed normal is
/// negative; the inverse-transpose of the full 4x4 handles a perspective row).
pub fn matrix4_faces_away(m: &Matrix4) -> bool {
    if !m.is_finite() {
        return false;
    }
    let z = m.normal_z();
    z < 0.0 && z.abs() > 1e-12
}

/// Whether the box's own transform turns its front face away from the viewer (CSS Transforms
/// 2 §11.1, `backface-visibility: hidden`). A degenerate (zero-determinant, edge-on) box
/// faces the viewer.
pub fn faces_away(style: &ComputedStyle) -> bool {
    if !style.has_transform() {
        return false;
    }
    match matrix4(
        &style.transform_list(),
        &TransformOrigin::CENTER,
        Rect {
            x: 0.0,
            y: 0.0,
            width: 0.0,
            height: 0.0,
        },
    ) {
        Some(m) => matrix4_faces_away(&m),
        None => false,
    }
}

/// The affine projection of a box's transform, or `None` when it is projective or not
/// paintable.
pub fn box_matrix(style: &ComputedStyle, border_box: Rect) -> Option<Matrix> {
    layer_matrix(&style.transform_list(), &style.transform_origin, border_box)
}

/// As [`box_matrix`], but also for a transform that leaves the box without an area
/// (`scale(0)`): nothing of it is painted, but it is somewhere, and scripts measure it.
pub fn measured_matrix(style: &ComputedStyle, border_box: Rect) -> Option<Matrix> {
    box_matrix(style, border_box).or_else(|| {
        let v = matrix4(&style.transform_list(), &style.transform_origin, border_box)?.m;
        let flat = [v[3], v[7], v[11], v[15] - 1.0]
            .iter()
            .all(|x| x.abs() < 1e-12);
        let [a, b, c, d, e, f] = [v[0], v[1], v[4], v[5], v[12], v[13]];
        // Too large a matrix is not painted either; that one stays out.
        (flat && (a * d - b * c).abs() < 1.0).then_some(Matrix { a, b, c, d, e, f })
    })
}

/// Motion layers and CPU painting use the same local coordinates and pivot; only affine
/// projections are returned (a projective group paints on the CPU).
pub fn layer_matrix(
    functions: &[TransformFunction],
    origin: &TransformOrigin,
    border_box: Rect,
) -> Option<Matrix> {
    let m = matrix4(functions, origin, border_box)?;
    match project_matrix(&m)? {
        BoxTransform::Affine(m) => Some(m),
        BoxTransform::Projective(_) => None,
    }
}
