//! 2D transform matrices (CSS Transforms 1): composition of the computed `transform` list of a
//! box and `transform-origin` into one matrix in document coordinates.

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
        // functions are composed in 4x4 by `compose_4x4` instead.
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

/// `a * b` for column-major 4x4 matrices: `b` applies first.
fn mul4(a: &[f64; 16], b: &[f64; 16]) -> [f64; 16] {
    let mut r = [0.0; 16];
    for col in 0..4 {
        for row in 0..4 {
            r[col * 4 + row] = (0..4).map(|k| a[k * 4 + row] * b[col * 4 + k]).sum();
        }
    }
    r
}

fn lift(m: Matrix) -> [f64; 16] {
    [
        m.a, m.b, 0.0, 0.0, m.c, m.d, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, m.e, m.f, 0.0, 1.0,
    ]
}

/// The 4x4 composition of a transform list (2D functions lifted), for a `w` x `h` border box.
fn compose_4x4(functions: &[TransformFunction], w: f32, h: f32) -> [f64; 16] {
    let mut m = lift(Matrix::IDENTITY);
    for f in functions {
        let g = match f {
            TransformFunction::Matrix3d(g) => g.map(f64::from),
            f => lift(function_matrix(f, w, h)),
        };
        m = mul4(&m, &g);
    }
    m
}

/// Whether the box's own transform turns its front face away from the viewer (CSS Transforms 2
/// §11.1, `backface-visibility: hidden`): the z component of the transformed normal is
/// negative, which for the orthographic projection used here is a negative determinant of the
/// xy block of the composed 4x4 (so `rotateY(180deg)` and `scaleX(-1)` both face away). A
/// degenerate (zero-determinant, edge-on) box faces the viewer.
pub fn faces_away(style: &ComputedStyle) -> bool {
    let m = compose_4x4(&style.transform, 0.0, 0.0);
    m[0] * m[5] - m[1] * m[4] < 0.0
}

/// The transform of a box with border box `border_box` in document coordinates: the functions
/// of `style.transform` composed left to right, applied around the point `transform-origin`
/// names in the border box (CSS Transforms 1 §6, `transform-box: border-box`). `None` when the
/// result is not invertible, not finite or absurdly large; such a box paints nothing.
pub fn box_matrix(style: &ComputedStyle, border_box: Rect) -> Option<Matrix> {
    layer_matrix(&style.transform, &style.transform_origin, border_box)
}
/// Motion layers and CPU painting use the same local coordinates and pivot.
pub fn layer_matrix(
    functions: &[TransformFunction],
    origin: &lode_css::TransformOrigin,
    border_box: Rect,
) -> Option<Matrix> {
    let (w, h) = (border_box.width, border_box.height);
    let mut m = Matrix::IDENTITY;
    if functions
        .iter()
        .any(|f| matches!(f, TransformFunction::Matrix3d(_)))
    {
        // z cannot be dropped per function: `rotateY() rotateX()` mixes it into x and y.
        m = project(&compose_4x4(functions, w, h));
    } else {
        for f in functions {
            m = m.compose(function_matrix(f, w, h));
        }
    }
    let ox = f64::from(border_box.x) + resolve(&origin.x, w);
    let oy = f64::from(border_box.y) + resolve(&origin.y, h);
    let full = Matrix::translate(ox, oy)
        .compose(m)
        .compose(Matrix::translate(-ox, -oy));
    full.is_paintable().then_some(full)
}
