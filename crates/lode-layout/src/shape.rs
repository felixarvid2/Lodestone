//! `shape-outside` and `shape-margin` on floats (CSS Shapes 1 §3, §4): the float area is a
//! basic shape resolved against its reference box (`margin-box` by default), clipped to the
//! reference box and expanded by `shape-margin` (a percentage is of the containing block's
//! width). Line boxes do not overlap the float area.
//!
//! Supported shapes: `inset()` (with an optional rounded corner), `circle()` and `ellipse()`,
//! and a reference box without a shape. Image shapes (`url()`) and `polygon()` are not
//! supported (invalid values; `polygon()` is a later task). Deviations: the expansion of a
//! shape that is clipped by its reference box is approximated by the clipped shape's bounds
//! grown by the margin; the margin does not round the corners of a clipped box. Coordinates
//! and radii are capped at `MAX_SHAPE_COORD` px so hostile values stay finite.

use lode_css::Float;
use lode_css::{
    BasicShape, BorderRadius, GeometryBox, LengthPercentage, ShapeOutside, ShapeRadius,
};

use crate::text_system::finite;
use crate::{Dimensions, Rect};

/// Coordinates and radii are clamped to `±MAX_SHAPE_COORD` px.
const MAX_SHAPE_COORD: f32 = 1e7;

/// A resolved corner radius (horizontal, vertical) in px.
#[derive(Copy, Clone, Debug, PartialEq)]
struct Corner {
    x: f32,
    y: f32,
}

impl Corner {
    const ZERO: Corner = Corner { x: 0.0, y: 0.0 };
}

/// The resolved basic shape in document px, before it is clipped to the reference box and
/// expanded by `shape-margin`.
#[derive(Copy, Clone, Debug, PartialEq)]
enum Kind {
    /// `inset()` or a reference box: the rectangle and its rounded corners (TL, TR, BR, BL).
    Rect {
        x0: f32,
        y0: f32,
        x1: f32,
        y1: f32,
        radii: [Corner; 4],
    },
    /// `circle()` or `ellipse()`.
    Ellipse { cx: f32, cy: f32, rx: f32, ry: f32 },
}

/// A float area shape in document px. `y0` and `y1` are the vertical bounds of the shape;
/// `margin` is the part of `shape-margin` not yet applied to `kind` (non-zero only when the
/// shape is clipped by the reference box, where the clip is applied before the margin).
#[derive(Copy, Clone, Debug, PartialEq)]
pub(crate) struct FloatShape {
    kind: Kind,
    clip: Rect,
    /// Whether `kind` is clipped to `clip` (a shape that fits inside its reference box is
    /// expanded by the margin directly and not clipped).
    clipped: bool,
    y0: f32,
    y1: f32,
    margin: f32,
    /// An empty shape (`shape-outside` is set but the shape has no area): shortens nothing.
    empty: bool,
}

fn clamp(v: f32) -> f32 {
    if v.is_nan() {
        0.0
    } else {
        finite(v).clamp(-MAX_SHAPE_COORD, MAX_SHAPE_COORD)
    }
}

fn lp(v: &LengthPercentage, basis: f32) -> f32 {
    clamp(match *v {
        LengthPercentage::Px(p) => p,
        LengthPercentage::Percent(p) => p / 100.0 * basis,
        LengthPercentage::Calc(ref c) => c.resolve(basis),
    })
}

fn reference_box(b: GeometryBox, d: &Dimensions) -> Rect {
    match b {
        GeometryBox::MarginBox => d.margin_box(),
        GeometryBox::BorderBox => d.border_box(),
        GeometryBox::PaddingBox => d.padding_box(),
        GeometryBox::ContentBox => d.content,
    }
}

fn axis_radius(r: &ShapeRadius, lo: f32, hi: f32, basis: f32) -> f32 {
    let (lo, hi) = (lo.abs(), hi.abs());
    clamp(match r {
        ShapeRadius::Length(l) => lp(l, basis),
        ShapeRadius::ClosestSide => lo.min(hi),
        ShapeRadius::FarthestSide => lo.max(hi),
    })
    .max(0.0)
}

/// Resolves a `<border-radius>` against a `w` x `h` rect and scales it to fit (CSS
/// Backgrounds 3 §5.5), like the paint stage's `CornerRadii::resolve`.
fn corner_radii(style: &BorderRadius, w: f32, h: f32) -> [Corner; 4] {
    if !(w.is_finite() && w > 0.0 && h.is_finite() && h > 0.0) {
        return [Corner::ZERO; 4];
    }
    let one = |v: &LengthPercentage, basis: f32| lp(v, basis).max(0.0);
    let corner = |c: &lode_css::CornerRadius| Corner {
        x: one(&c.horizontal, w),
        y: one(&c.vertical, h),
    };
    scale_to_fit(
        [
            corner(&style.top_left),
            corner(&style.top_right),
            corner(&style.bottom_right),
            corner(&style.bottom_left),
        ],
        w,
        h,
    )
}

/// Scales `r` down uniformly when adjacent radii exceed a side of a `w` x `h` box.
fn scale_to_fit(mut r: [Corner; 4], w: f32, h: f32) -> [Corner; 4] {
    if !(w.is_finite() && w > 0.0 && h.is_finite() && h > 0.0) {
        return [Corner::ZERO; 4];
    }
    let mut f = 1.0f32;
    let mut fit = |sum: f32, side: f32| {
        if sum > 0.0 {
            f = f.min(side / sum);
        }
    };
    fit(r[0].x + r[1].x, w);
    fit(r[3].x + r[2].x, w);
    fit(r[0].y + r[3].y, h);
    fit(r[1].y + r[2].y, h);
    if f < 1.0 {
        for c in &mut r {
            c.x = clamp(c.x * f);
            c.y = clamp(c.y * f);
        }
    }
    r
}

/// Resolves a computed `shape-margin` against the containing block's width: non-negative and
/// finite, capped at `MAX_SHAPE_COORD`.
pub(crate) fn resolve_margin(v: &LengthPercentage, cb_width: f32) -> f32 {
    clamp(lp(v, cb_width)).max(0.0)
}

/// Resolves `outside` for a float with these `dimensions` (in document coordinates) and a
/// resolved non-negative `margin`. Returns `None` when the shape has no area (it shortens no
/// line).
pub(crate) fn resolve(outside: &ShapeOutside, margin: f32, d: &Dimensions) -> Option<FloatShape> {
    let r = reference_box(outside.reference_box, d);
    let (rx, ry, rw, rh) = (r.x, r.y, r.width, r.height);
    if ![rx, ry, rw, rh].iter().all(|v| v.is_finite()) || !(rw > 0.0 && rh > 0.0) {
        return None;
    }
    let clip = Rect {
        x: clamp(rx),
        y: clamp(ry),
        width: clamp(rw),
        height: clamp(rh),
    };
    let (left, top) = (clip.x, clip.y);
    let (right, bottom) = (clip.x + clip.width, clip.y + clip.height);
    let margin = clamp(finite(margin)).max(0.0);
    let kind = match &outside.shape {
        None => Kind::Rect {
            x0: left,
            y0: top,
            x1: right,
            y1: bottom,
            radii: [Corner::ZERO; 4],
        },
        Some(BasicShape::Inset {
            top: t,
            right: rt,
            bottom: bt,
            left: lt,
            radius,
        }) => {
            let x0 = clamp(left + lp(lt, rw));
            let y0 = clamp(top + lp(t, rh));
            let x1 = clamp(right - lp(rt, rw));
            let y1 = clamp(bottom - lp(bt, rh));
            if !(x1 > x0 && y1 > y0) {
                return None;
            }
            Kind::Rect {
                x0,
                y0,
                x1,
                y1,
                radii: corner_radii(radius, x1 - x0, y1 - y0),
            }
        }
        Some(BasicShape::Circle { radius, x, y }) => {
            let cx = clamp(left + lp(x, rw));
            let cy = clamp(top + lp(y, rh));
            // A circle radius percentage is of sqrt(w^2 + h^2) / sqrt(2) (Shapes 1 §3.1).
            let basis = ((f64::from(rw).powi(2) + f64::from(rh).powi(2)) / 2.0).sqrt() as f32;
            let sides = [cx - left, right - cx, cy - top, bottom - cy].map(f32::abs);
            let rad = match radius {
                ShapeRadius::Length(l) => lp(l, basis).max(0.0),
                ShapeRadius::ClosestSide => sides.iter().copied().fold(f32::MAX, f32::min),
                ShapeRadius::FarthestSide => sides.iter().copied().fold(0.0, f32::max),
            };
            Kind::Ellipse {
                cx,
                cy,
                rx: clamp(rad).max(0.0),
                ry: clamp(rad).max(0.0),
            }
        }
        Some(BasicShape::Ellipse { rx, ry, x, y }) => {
            let cx = clamp(left + lp(x, rw));
            let cy = clamp(top + lp(y, rh));
            Kind::Ellipse {
                cx,
                cy,
                rx: axis_radius(rx, cx - left, right - cx, rw),
                ry: axis_radius(ry, cy - top, bottom - cy, rh),
            }
        }
        // `polygon()` is rejected by the parser for `shape-outside` in this task; treat any
        // other shape as having no area.
        Some(BasicShape::Polygon { .. }) => return None,
    };
    if !kind_has_area(&kind) {
        return None;
    }
    let (ky0, ky1) = kind_vertical(&kind);
    // A shape that does not overlap the reference box has no area.
    if !kind_bounds_overlap_x(&kind, &clip) {
        return None;
    }
    if !(ky1 > top && ky0 < bottom) {
        return None;
    }
    // When the shape fits inside its reference box, clipping does nothing and the margin is
    // part of the shape's geometry (radius or offsets grown by the margin). Otherwise clip
    // first and grow the clipped shape's edges by the margin.
    let inside = kind_inside(&kind, &clip);
    if inside {
        let kind = kind.expanded(margin);
        let (y0, y1) = kind_vertical(&kind);
        if !(y1 > y0 && [y0, y1].iter().all(|v| v.is_finite())) {
            return None;
        }
        return Some(FloatShape {
            kind,
            clip,
            clipped: false,
            y0,
            y1,
            margin: 0.0,
            empty: false,
        });
    }
    let y0 = ky0.max(top);
    let y1 = ky1.min(bottom);
    if !(y0.is_finite() && y1.is_finite()) || y1 <= y0 {
        return None;
    }
    Some(FloatShape {
        kind,
        clip,
        clipped: true,
        y0,
        y1,
        margin,
        empty: false,
    })
}

impl FloatShape {
    /// A shape with no area: it shortens no line.
    pub(crate) fn empty() -> FloatShape {
        FloatShape {
            kind: Kind::Rect {
                x0: 0.0,
                y0: 0.0,
                x1: 0.0,
                y1: 0.0,
                radii: [Corner::ZERO; 4],
            },
            clip: Rect::default(),
            clipped: true,
            y0: 0.0,
            y1: 0.0,
            margin: 0.0,
            empty: true,
        }
    }
}

fn kind_inside(kind: &Kind, clip: &Rect) -> bool {
    let (x0, y0, x1, y1) = match kind {
        Kind::Rect { x0, y0, x1, y1, .. } => (*x0, *y0, *x1, *y1),
        Kind::Ellipse { cx, cy, rx, ry } => (cx - rx, cy - ry, cx + rx, cy + ry),
    };
    x0 >= clip.x && x1 <= clip.x + clip.width && y0 >= clip.y && y1 <= clip.y + clip.height
}

impl Kind {
    fn expanded(&self, m: f32) -> Kind {
        match *self {
            Kind::Rect {
                x0,
                y0,
                x1,
                y1,
                radii,
            } => {
                let x0 = clamp(x0 - m);
                let y0 = clamp(y0 - m);
                let x1 = clamp(x1 + m);
                let y1 = clamp(y1 + m);
                let radii = radii.map(|c| Corner {
                    x: clamp(c.x + m),
                    y: clamp(c.y + m),
                });
                Kind::Rect {
                    x0,
                    y0,
                    x1,
                    y1,
                    radii: scale_to_fit(radii, x1 - x0, y1 - y0),
                }
            }
            Kind::Ellipse { cx, cy, rx, ry } => Kind::Ellipse {
                cx,
                cy,
                rx: clamp(rx + m).max(0.0),
                ry: clamp(ry + m).max(0.0),
            },
        }
    }
}

fn kind_has_area(kind: &Kind) -> bool {
    match kind {
        Kind::Rect { x0, y0, x1, y1, .. } => x1 > x0 && y1 > y0,
        Kind::Ellipse { rx, ry, .. } => *rx > 0.0 && *ry > 0.0,
    }
}

fn kind_vertical(kind: &Kind) -> (f32, f32) {
    match kind {
        Kind::Rect { y0, y1, .. } => (*y0, *y1),
        Kind::Ellipse { cy, ry, .. } => (cy - ry, cy + ry),
    }
}

fn kind_bounds_overlap_x(kind: &Kind, clip: &Rect) -> bool {
    let (x0, x1) = match kind {
        Kind::Rect { x0, x1, .. } => (*x0, *x1),
        Kind::Ellipse { cx, rx, .. } => (cx - rx, cx + rx),
    };
    x1 > clip.x && x0 < clip.x + clip.width
}

impl Kind {
    /// The horizontal range `(left, right)` of the shape at `y` (its own bounds, before
    /// clipping), or `None` outside the shape's vertical extent.
    fn x_at(&self, y: f32) -> Option<(f32, f32)> {
        match self {
            Kind::Rect {
                x0,
                y0,
                x1,
                y1,
                radii,
            } => {
                let (x0, y0, x1, y1) = (*x0, *y0, *x1, *y1);
                if !(y >= y0 && y <= y1) {
                    return None;
                }
                let curve = |r: Corner, base: f32, y_start: f32, y_end: f32| -> f32 {
                    if r.y <= 0.0
                        || r.y.is_nan()
                        || y_end == y_start
                        || y_end.is_nan()
                        || y_start.is_nan()
                    {
                        return base;
                    }
                    let t = ((y - y_start) / (y_end - y_start)).clamp(0.0, 1.0);
                    // Radius curve: 1 at the outer corner, 0 at the inner end of the arc.
                    let inside = (1.0 - (1.0 - t) * (1.0 - t)).max(0.0).sqrt();
                    r.x * (1.0 - inside)
                };
                let [tl, tr, br, bl] = *radii;
                let left = if y < y0 + tl.y {
                    x0 + curve(tl, 0.0, y0, y0 + tl.y)
                } else if y > y1 - bl.y {
                    x0 + curve(bl, 0.0, y1, y1 - bl.y)
                } else {
                    x0
                };
                let right = if y < y0 + tr.y {
                    x1 - curve(tr, 0.0, y0, y0 + tr.y)
                } else if y > y1 - br.y {
                    x1 - curve(br, 0.0, y1, y1 - br.y)
                } else {
                    x1
                };
                if right >= left {
                    Some((left, right))
                } else {
                    None
                }
            }
            Kind::Ellipse { cx, cy, rx, ry } => {
                let t = (y - cy) / ry;
                if !(-1.0..=1.0).contains(&t) {
                    return None;
                }
                let half = rx * (1.0 - t * t).max(0.0).sqrt();
                Some((cx - half, cx + half))
            }
        }
    }
}

/// The edge of the float area at `side` over a line box at `y` with height `h`: the
/// right edge for a left float and the left edge for a right float. `None` when the float
/// area does not intersect the line's vertical extent.
impl FloatShape {
    pub(crate) fn edge(&self, side: Float, y: f32, h: f32) -> Option<f32> {
        if self.empty {
            return None;
        }
        let (lo, hi) = (self.y0, self.y1);
        let (dlo, dhi) = (lo - self.margin, hi + self.margin);
        let bottom_y = y + h.max(crate::block::FIT_EPSILON);
        // Strict overlap with the expanded vertical bounds.
        if !(dhi > y && dlo < bottom_y) {
            return None;
        }
        // Evaluate on the shape's own rows within the line; in the margin band above or
        // below it, use the nearest row.
        let a = y.max(lo);
        let b = bottom_y.min(hi);
        if b <= a || a.is_nan() || b.is_nan() {
            let edge = if y < lo {
                self.raw_edge_at(side, lo)?
            } else {
                self.raw_edge_at(side, hi)?
            };
            return Some(edge);
        }
        // The edge extrema are at an endpoint of the line interval or at a corner breakpoint.
        let mut ys = [a, b, (a + b) * 0.5, a, a, a, a, a];
        let mut n = 3;
        let push = |v: f32, ys: &mut [f32; 8], n: &mut usize| {
            if *n < ys.len() && v > a && v < b {
                ys[*n] = v;
                *n += 1;
            }
        };
        match &self.kind {
            Kind::Ellipse { cy, .. } => {
                push(*cy, &mut ys, &mut n);
                // Also the top/bottom of the clipped range if the arc crosses them.
                push(self.clip.y, &mut ys, &mut n);
                push(self.clip.y + self.clip.height, &mut ys, &mut n);
            }
            Kind::Rect { y0, y1, radii, .. } => {
                push(y0 + radii[0].y, &mut ys, &mut n);
                push(y0 + radii[1].y, &mut ys, &mut n);
                push(y1 - radii[2].y, &mut ys, &mut n);
                push(y1 - radii[3].y, &mut ys, &mut n);
            }
        }
        let mut best: Option<f32> = None;
        for &yy in &ys[..n] {
            if let Some(e) = self.raw_edge_at(side, yy) {
                best = Some(match best {
                    None => e,
                    Some(b) => match side {
                        Float::Right => b.min(e),
                        _ => b.max(e),
                    },
                });
            }
        }
        best
    }

    /// The clipped edge at `y`, expanded by the margin.
    fn raw_edge_at(&self, side: Float, y: f32) -> Option<f32> {
        let (l, r) = self.kind.x_at(y)?;
        let (l, r) = if self.clipped {
            let (cl, cr) = (self.clip.x, self.clip.x + self.clip.width);
            (l.max(cl), r.min(cr))
        } else {
            (l, r)
        };
        if r <= l || r.is_nan() || l.is_nan() {
            return None;
        }
        Some(match side {
            Float::Right => clamp(l - self.margin),
            _ => clamp(r + self.margin),
        })
    }

    /// Whether the expanded float area intersects the vertical extent `y .. y + h`.
    pub(crate) fn intersects(&self, y: f32, h: f32) -> bool {
        if self.empty {
            return false;
        }
        let bottom_y = y + h.max(crate::block::FIT_EPSILON);
        (self.y1 + self.margin) > y && (self.y0 - self.margin) < bottom_y
    }

    /// The bottom of the expanded float area: where a line that does not fit beside it moves.
    pub(crate) fn bottom(&self) -> f32 {
        if self.empty {
            return 0.0;
        }
        clamp(self.y1 + self.margin)
    }

    /// Moves the shape by `(dx, dy)`.
    pub(crate) fn shift(&mut self, dx: f32, dy: f32) {
        let d = |v: &mut f32| *v = clamp(*v + dx);
        let e = |v: &mut f32| *v = clamp(*v + dy);
        match &mut self.kind {
            Kind::Rect { x0, x1, y0, y1, .. } => {
                d(x0);
                d(x1);
                e(y0);
                e(y1);
            }
            Kind::Ellipse { cx, cy, .. } => {
                d(cx);
                e(cy);
            }
        }
        d(&mut self.clip.x);
        self.clip.width = clamp(self.clip.width);
        e(&mut self.clip.y);
        self.clip.height = clamp(self.clip.height);
        e(&mut self.y0);
        e(&mut self.y1);
    }
}
