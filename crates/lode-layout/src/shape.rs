//! `shape-outside` and `shape-margin` on floats (CSS Shapes 1 §3, §4): the float area is a
//! basic shape resolved against its reference box (`margin-box` by default), clipped to the
//! reference box and expanded by `shape-margin` (a percentage is of the containing block's
//! width). Line boxes do not overlap the float area.
//!
//! Supported shapes: `inset()` (with an optional rounded corner), `circle()`, `ellipse()`,
//! `polygon()` (nonzero or even-odd, at most `MAX_SHAPE_POINTS` vertices) and `shape()` contours,
//! a reference box without a shape, and an `<image>` (a `url()` or a gradient, CSS Shapes 1 §4):
//! the image is sized to the float's content box and its alpha channel above
//! `shape-image-threshold` is sampled on a bounded grid into row extents (`MAX_SHAPE_IMAGE_SIDE`
//! cells per side, `MAX_SHAPE_IMAGE_CELLS` cells in total). For a polygon the fill rule does not
//! change its outer horizontal extent, which is what line shortening uses. `shape-margin` expands
//! a shape by the Minkowski sum with a circle of its radius (round corners); a polygon inside its
//! reference box is expanded exactly, while a shape clipped by its reference box is approximated
//! by growing its clipped horizontal extent by the margin. An image shape's margin is clipped to
//! the float's margin box (CSS Shapes 1 §6.3). Coordinates and radii are capped at
//! `MAX_SHAPE_COORD` px so hostile values stay finite.

use lode_css::Float;
use lode_css::{
    BasicShape, BorderRadius, GeometryBox, Gradient, GradientDirection, GradientItem, GradientKind,
    GradientPosition, LengthPercentage, RadialExtent, RadialSize, ShapeOutside, ShapeOutsideImage,
    ShapeRadius,
};

use crate::replaced::ImageMap;
use crate::text_system::finite;
use crate::{Dimensions, Point, Rect};

/// Coordinates and radii are clamped to `±MAX_SHAPE_COORD` px.
const MAX_SHAPE_COORD: f32 = 1e7;

/// A polygon accepted from CSS has at most `MAX_CLIP_PATH_POINTS` vertices (the parser cap).
const MAX_SHAPE_POINTS: usize = lode_css::MAX_CLIP_PATH_POINTS;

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
#[derive(Clone, Debug, PartialEq)]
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
    /// `polygon()`: the vertices in document px and the margin (Minkowski radius) applied
    /// to the shape when it fits inside its reference box.
    Polygon {
        points: Vec<Vec<(f32, f32)>>,
        margin: f32,
    },
    /// An image shape: one row extent per sampled grid row with at least one inside pixel,
    /// in document px.
    Image { rows: Vec<RowExtent> },
}

/// One sampled row of an image shape: the cell band `top .. bottom` and the outer left and
/// right edges of the cells above `shape-image-threshold` in document px.
#[derive(Copy, Clone, Debug, PartialEq)]
struct RowExtent {
    top: f32,
    bottom: f32,
    left: f32,
    right: f32,
}

/// Most cells an image shape samples along either side of its content box.
const MAX_SHAPE_IMAGE_SIDE: usize = 256;
/// Most cells an image shape samples in total (`256 x 256`).
const MAX_SHAPE_IMAGE_CELLS: usize = MAX_SHAPE_IMAGE_SIDE * MAX_SHAPE_IMAGE_SIDE;

/// A float area shape in document px. `y0` and `y1` are the vertical bounds of the shape;
/// `margin` is the part of `shape-margin` not yet applied to `kind` (non-zero only when the
/// shape is clipped by the reference box, where the clip is applied before the margin).
#[derive(Clone, Debug, PartialEq)]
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

/// Resolves `outside` for a float with these `dimensions` (in document coordinates), a
/// resolved non-negative `margin`, the computed `shape-image-threshold` and the loaded images
/// of the layout. Returns `None` when the shape has no area (it shortens no line).
pub(crate) fn resolve(
    outside: &ShapeOutside,
    margin: f32,
    threshold: f32,
    d: &Dimensions,
    images: &ImageMap,
) -> Option<FloatShape> {
    if let Some(image) = &outside.image {
        return resolve_image(image, margin, threshold, d, images);
    }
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
        Some(BasicShape::Polygon { points: sp, .. }) => {
            if sp.len() > MAX_SHAPE_POINTS {
                return None;
            }
            // Polygon coordinates are `<length-percentage>` from the reference box's top-left.
            let points = sp
                .iter()
                .map(|(x, y)| (clamp(left + lp(x, rw)), clamp(top + lp(y, rh))))
                .collect::<Vec<_>>();
            Kind::Polygon {
                points: vec![points],
                margin: 0.0,
            }
        }
        Some(BasicShape::Shape { from, commands, .. }) => {
            // Each line probes all the edges. Keep the polygon work limit across
            // all contours, and never connect a move to the preceding contour.
            let paths = flatten_shape(from, commands, left, top, rw, rh);
            if paths.iter().map(Vec::len).sum::<usize>() > MAX_SHAPE_POINTS {
                return None;
            }
            let points = paths
                .into_iter()
                .map(|path| path.into_iter().map(|p| (p.x, p.y)).collect::<Vec<_>>())
                .filter(|path| polygon_has_area(path))
                .collect();
            Kind::Polygon {
                points,
                margin: 0.0,
            }
        }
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

/// The alpha picture of an image shape: raster pixels or a gradient's stops.
enum ImageSampler<'a> {
    Pixels {
        rgba: &'a [u8],
        width: usize,
        height: usize,
    },
    Gradient(GradientMask),
}

impl ImageSampler<'_> {
    /// Whether the sample at `(x, y)` (document px inside the content box `c`) has alpha above
    /// `threshold`. Both the pixel alpha and a gradient's alpha are compared as 8-bit alpha
    /// values over 255, like the rendered image.
    fn inside(&self, x: f32, y: f32, threshold: f32, c: Rect) -> bool {
        let u = ((x - c.x) / c.width).clamp(0.0, 1.0);
        let v = ((y - c.y) / c.height).clamp(0.0, 1.0);
        let alpha = match self {
            ImageSampler::Pixels {
                rgba,
                width,
                height,
            } => {
                let sx = ((u * *width as f32) as usize).min(*width - 1);
                let sy = ((v * *height as f32) as usize).min(*height - 1);
                let i = (sy * width + sx) * 4 + 3;
                f32::from(rgba.get(i).copied().unwrap_or(0)) / 255.0
            }
            ImageSampler::Gradient(mask) => {
                let a = mask.alpha(u * c.width, v * c.height).clamp(0.0, 1.0);
                (a * 255.0).round() / 255.0
            }
        };
        alpha > threshold
    }
}

/// Resolves an image shape (CSS Shapes 1 §4): the image is sized to the float's used content
/// box, its first frame (or gradient) is sampled onto a bounded grid of cells, and each grid row
/// with a pixel above `threshold` gives the row's outer left and right edges. `shape-margin`
/// expands the sampled shape up to the float's margin box (CSS Shapes 1 §6.3).
fn resolve_image(
    image: &ShapeOutsideImage,
    margin: f32,
    threshold: f32,
    d: &Dimensions,
    images: &ImageMap,
) -> Option<FloatShape> {
    let c = d.content;
    let mb = d.margin_box();
    let (cw, ch) = (c.width, c.height);
    if ![c.x, c.y, cw, ch, mb.x, mb.y, mb.width, mb.height]
        .iter()
        .all(|v| v.is_finite())
        || !(cw > 0.0 && ch > 0.0)
        || !(mb.width > 0.0 && mb.height > 0.0)
    {
        return None;
    }
    let clip = Rect {
        x: clamp(mb.x),
        y: clamp(mb.y),
        width: clamp(mb.width),
        height: clamp(mb.height),
    };
    let margin = clamp(finite(margin)).max(0.0);
    let threshold = if threshold.is_nan() {
        0.0
    } else {
        threshold.clamp(0.0, 1.0)
    };
    // At most MAX_SHAPE_IMAGE_SIDE cells per side and MAX_SHAPE_IMAGE_CELLS cells in total.
    let mut cols = (cw.ceil().max(1.0) as usize).min(MAX_SHAPE_IMAGE_SIDE);
    let mut rows = (ch.ceil().max(1.0) as usize).min(MAX_SHAPE_IMAGE_SIDE);
    if cols.saturating_mul(rows) > MAX_SHAPE_IMAGE_CELLS {
        let f = ((cols as f32 * rows as f32) / MAX_SHAPE_IMAGE_CELLS as f32)
            .sqrt()
            .ceil()
            .max(1.0);
        cols = ((cols as f32 / f).ceil() as usize).max(1);
        rows = ((rows as f32 / f).ceil() as usize).max(1);
    }
    let step_x = cw / cols as f32;
    let step_y = ch / rows as f32;
    let sampler = match image {
        ShapeOutsideImage::Url(url) => {
            let img = images.shapes.get(url)?;
            let (width, height) = (img.width() as usize, img.height() as usize);
            if width == 0 || height == 0 {
                return None;
            }
            let rgba = img.first_frame_rgba();
            if rgba.len() < width.saturating_mul(height).saturating_mul(4) {
                return None;
            }
            ImageSampler::Pixels {
                rgba,
                width,
                height,
            }
        }
        ShapeOutsideImage::Gradient(g) => ImageSampler::Gradient(GradientMask::new(g, cw, ch)?),
    };
    let mut out_rows = Vec::new();
    for j in 0..rows {
        let y = c.y + (j as f32 + 0.5) * step_y;
        let mut left = f32::INFINITY;
        let mut right = f32::NEG_INFINITY;
        for i in 0..cols {
            let x = c.x + (i as f32 + 0.5) * step_x;
            if sampler.inside(x, y, threshold, c) {
                left = left.min(c.x + i as f32 * step_x);
                right = right.max(c.x + (i + 1) as f32 * step_x);
            }
        }
        if right > left {
            out_rows.push(RowExtent {
                top: clamp(c.y + j as f32 * step_y),
                bottom: clamp(c.y + (j + 1) as f32 * step_y),
                left: clamp(left),
                right: clamp(right),
            });
        }
    }
    let y0 = out_rows.first()?.top;
    let y1 = out_rows.last()?.bottom;
    if y1 <= y0 {
        return None;
    }
    Some(FloatShape {
        kind: Kind::Image { rows: out_rows },
        clip,
        clipped: true,
        y0,
        y1,
        margin,
        empty: false,
    })
}

/// The geometry and alpha stops of a gradient shape, resolved once per float.
struct GradientMask {
    kind: MaskKind,
    stops: Vec<MaskStop>,
    repeating: bool,
    p0: f32,
    period: f32,
    average: f32,
    min_period: f32,
}

#[derive(Copy, Clone, Debug)]
enum MaskKind {
    Linear {
        sx: f32,
        sy: f32,
        dx: f32,
        dy: f32,
        len: f32,
    },
    Radial {
        cx: f32,
        cy: f32,
        rx: f32,
        ry: f32,
    },
    Conic {
        cx: f32,
        cy: f32,
        from: f32,
    },
}

#[derive(Copy, Clone, Debug)]
struct MaskStop {
    pos: f32,
    alpha: f32,
    hint: Option<f32>,
}

/// A stop position as a fraction of the gradient line (the paint stage's convention).
fn mask_offset(p: GradientPosition, length: f32) -> f32 {
    let v = match p {
        GradientPosition::Px(px) => px / length,
        GradientPosition::Calc(p, px) => p / 100.0 + px / length,
        GradientPosition::Percent(pc) => pc / 100.0,
    };
    if v.is_nan() { 0.0 } else { v.clamp(-1e6, 1e6) }
}

/// The colour-stop positions of CSS Images 3 §3.4.3 (first at 0, last at 1, non-decreasing,
/// unpositioned runs spread evenly) with the alpha channel of each stop and its transition hint.
fn mask_stops(items: &[GradientItem], length: f32) -> Vec<MaskStop> {
    let mut pos: Vec<Option<f32>> = Vec::new();
    let mut alphas: Vec<f32> = Vec::new();
    let mut hints: Vec<Option<f32>> = Vec::new();
    let mut pending = None;
    for item in items {
        match *item {
            GradientItem::Stop { color, position } => {
                pos.push(position.map(|p| mask_offset(p, length)));
                alphas.push(f32::from(color.a) / 255.0);
                hints.push(pending.take());
            }
            GradientItem::Hint(p) => pending = Some(mask_offset(p, length)),
        }
    }
    let n = pos.len();
    if n == 0 {
        return Vec::new();
    }
    pos[0].get_or_insert(0.0);
    pos[n - 1].get_or_insert(1.0);
    let mut max = f32::NEG_INFINITY;
    for p in pos.iter_mut().flatten() {
        max = max.max(*p);
        *p = max;
    }
    let mut out: Vec<f32> = vec![0.0; n];
    let mut i = 0;
    while i < n {
        if let Some(p) = pos[i] {
            out[i] = p;
            i += 1;
            continue;
        }
        let a = out[i - 1];
        let end = (i..n).find(|&j| pos[j].is_some()).unwrap_or(n - 1);
        let b = pos[end].unwrap_or(a);
        let count = (end - i + 1) as f32;
        for (k, slot) in out[i..end].iter_mut().enumerate() {
            *slot = a + (b - a) * (k + 1) as f32 / count;
        }
        i = end;
    }
    (0..n)
        .map(|i| MaskStop {
            pos: out[i],
            alpha: alphas[i],
            hint: hints[i]
                .filter(|_| i > 0)
                .map(|h| h.clamp(out[i - 1], out[i])),
        })
        .collect()
}

fn mask_center(c: lode_css::GradientPoint, w: f32, h: f32) -> (f32, f32) {
    let sane = |v: f32| {
        if v.is_nan() { 0.0 } else { v.clamp(-1e7, 1e7) }
    };
    (
        sane(c.x_percent / 100.0 * w + c.x_px),
        sane(c.y_percent / 100.0 * h + c.y_px),
    )
}

fn mask_radial_radii(size: RadialSize, cx: f32, cy: f32, w: f32, h: f32) -> (f32, f32) {
    let (dl, dr, dt, db) = (cx.abs(), (w - cx).abs(), cy.abs(), (h - cy).abs());
    let (near_x, near_y) = (dl.min(dr), dt.min(db));
    let (far_x, far_y) = (dl.max(dr), dt.max(db));
    let (rx, ry) = match size {
        RadialSize::Extent { circle, extent } => {
            let (sx, sy) = match extent {
                RadialExtent::ClosestSide | RadialExtent::ClosestCorner => (near_x, near_y),
                RadialExtent::FarthestSide | RadialExtent::FarthestCorner => (far_x, far_y),
            };
            let corner = matches!(
                extent,
                RadialExtent::ClosestCorner | RadialExtent::FarthestCorner
            );
            match (circle, corner) {
                (true, false) => {
                    let r = if extent == RadialExtent::ClosestSide {
                        sx.min(sy)
                    } else {
                        sx.max(sy)
                    };
                    (r, r)
                }
                (true, true) => {
                    let r = sx.hypot(sy);
                    (r, r)
                }
                (false, true) => (sx * std::f32::consts::SQRT_2, sy * std::f32::consts::SQRT_2),
                (false, false) => (sx, sy),
            }
        }
        RadialSize::Circle(r) => (r, r),
        RadialSize::Ellipse(a, b) => {
            let len = |p: GradientPosition, of: f32| match p {
                GradientPosition::Px(px) => px,
                GradientPosition::Calc(p, px) => p / 100.0 * of + px,
                GradientPosition::Percent(pc) => pc / 100.0 * of,
            };
            (len(a, w), len(b, h))
        }
    };
    let fix = |r: f32| {
        if r.is_nan() { 0.0 } else { r.clamp(0.0, 1e7) }
    };
    (fix(rx).max(1e-3), fix(ry).max(1e-3))
}

impl GradientMask {
    fn new(g: &Gradient, w: f32, h: f32) -> Option<GradientMask> {
        if !(w.is_finite() && w > 0.0 && h.is_finite() && h > 0.0) {
            return None;
        }
        let (kind, length, min_period) = match g.kind {
            GradientKind::Linear(dir) => {
                let (dx, dy) = match dir {
                    GradientDirection::Angle(deg) => {
                        let a = deg.to_radians();
                        (a.sin(), -a.cos())
                    }
                    GradientDirection::Corner { right, bottom } => {
                        let sx = if right { 1.0 } else { -1.0 };
                        let sy = if bottom { 1.0 } else { -1.0 };
                        let (x, y) = (sx * h, sy * w);
                        let n = x.hypot(y);
                        (x / n, y / n)
                    }
                    GradientDirection::Diagonal { right, bottom } => {
                        let sx = if right { 1.0 } else { -1.0 };
                        let sy = if bottom { 1.0 } else { -1.0 };
                        let (x, y) = (sx * w, sy * h);
                        let n = x.hypot(y);
                        (x / n, y / n)
                    }
                };
                let len = (w * dx).abs() + (h * dy).abs();
                if !(len.is_finite() && len > 0.0) {
                    return None;
                }
                let (sx, sy) = (w / 2.0 - dx * len / 2.0, h / 2.0 - dy * len / 2.0);
                (
                    MaskKind::Linear {
                        sx,
                        sy,
                        dx,
                        dy,
                        len,
                    },
                    len,
                    0.01 / len,
                )
            }
            GradientKind::Radial { size, center } => {
                let (cx, cy) = mask_center(center, w, h);
                let (rx, ry) = mask_radial_radii(size, cx, cy, w, h);
                (MaskKind::Radial { cx, cy, rx, ry }, rx, 0.01 / rx)
            }
            GradientKind::Conic { from, center } => {
                let (cx, cy) = mask_center(center, w, h);
                let from = if from.is_finite() { from % 360.0 } else { 0.0 };
                (MaskKind::Conic { cx, cy, from }, 1.0, 1e-4)
            }
        };
        let stops = mask_stops(&g.items, length);
        let first = stops.first()?;
        let last = stops.last()?;
        let n = stops.len().max(1) as f32;
        let average = stops.iter().map(|s| s.alpha).sum::<f32>() / n;
        Some(GradientMask {
            kind,
            p0: first.pos,
            period: last.pos - first.pos,
            stops,
            repeating: g.repeating,
            average,
            min_period,
        })
    }

    /// The gradient's alpha at `(x, y)` relative to the content box's top-left corner.
    fn alpha(&self, x: f32, y: f32) -> f32 {
        let t = match self.kind {
            MaskKind::Linear {
                sx,
                sy,
                dx,
                dy,
                len,
            } => ((x - sx) * dx + (y - sy) * dy) / len,
            MaskKind::Radial { cx, cy, rx, ry } => {
                (((x - cx) / rx).powi(2) + ((y - cy) / ry).powi(2)).sqrt()
            }
            MaskKind::Conic { cx, cy, from } => {
                ((x - cx).atan2(cy - y) / std::f32::consts::TAU - from / 360.0).rem_euclid(1.0)
            }
        };
        if self.repeating {
            if !(self.period.is_finite() && self.period >= self.min_period) {
                return self.average;
            }
            let u = self.p0 + (t - self.p0).rem_euclid(self.period);
            self.at_stops(u)
        } else {
            self.at_stops(t.clamp(0.0, 1.0))
        }
    }

    fn at_stops(&self, t: f32) -> f32 {
        let Some(first) = self.stops.first() else {
            return 0.0;
        };
        let k = self.stops.partition_point(|s| s.pos <= t);
        if k == 0 {
            return first.alpha;
        }
        if k >= self.stops.len() {
            return self.stops[self.stops.len() - 1].alpha;
        }
        let lo = self.stops[k - 1];
        let hi = self.stops[k];
        let span = hi.pos - lo.pos;
        if span.is_nan() || span <= 0.0 {
            return hi.alpha;
        }
        let dt = ((t - lo.pos) / span).clamp(0.0, 1.0);
        let w = match hi.hint {
            Some(h) => {
                let hn = (h - lo.pos) / span;
                if hn <= 0.0 {
                    return hi.alpha;
                }
                if hn >= 1.0 {
                    return lo.alpha;
                }
                dt.powf(0.5f32.ln() / hn.ln())
            }
            None => dt,
        };
        lo.alpha + (hi.alpha - lo.alpha) * w
    }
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
        Kind::Polygon { points, .. } => match polygon_bounds(points) {
            Some(b) => b,
            None => return false,
        },
        Kind::Image { rows } => match (rows.first(), rows.last()) {
            (Some(first), Some(last)) => (
                rows.iter().map(|r| r.left).fold(f32::INFINITY, f32::min),
                first.top,
                rows.iter()
                    .map(|r| r.right)
                    .fold(f32::NEG_INFINITY, f32::max),
                last.bottom,
            ),
            _ => return false,
        },
    };
    x0 >= clip.x && x1 <= clip.x + clip.width && y0 >= clip.y && y1 <= clip.y + clip.height
}

/// The bounding box `(min_x, min_y, max_x, max_y)` of `points`, or `None` when empty.
fn polygon_bounds(points: &[Vec<(f32, f32)>]) -> Option<(f32, f32, f32, f32)> {
    let mut it = points.iter().flatten();
    let &(x0, y0) = it.next()?;
    let (mut min_x, mut max_x, mut min_y, mut max_y) = (x0, x0, y0, y0);
    for &(x, y) in it {
        min_x = min_x.min(x);
        max_x = max_x.max(x);
        min_y = min_y.min(y);
        max_y = max_y.max(y);
    }
    Some((min_x, min_y, max_x, max_y))
}

/// Whether `points` enclose some area (at least three non-collinear vertices).
fn polygon_has_area(points: &[(f32, f32)]) -> bool {
    if points.len() < 3 || points.len() > MAX_SHAPE_POINTS {
        return false;
    }
    let (x0, y0) = (f64::from(points[0].0), f64::from(points[0].1));
    let Some(&(x1, y1)) = points[1..]
        .iter()
        .find(|&&(x, y)| f64::from(x) != x0 || f64::from(y) != y0)
    else {
        return false;
    };
    let (dx, dy) = (f64::from(x1) - x0, f64::from(y1) - y0);
    points.iter().any(|&(x, y)| {
        let (x, y) = (f64::from(x), f64::from(y));
        ((x - x0) * dy - (y - y0) * dx).is_finite() && (x - x0) * dy != (y - y0) * dx
    })
}

/// The greatest of `fx * x + sqrt(m^2 - d(p.y, [a, b])^2)` over the polygon boundary, where
/// `d` is the distance to the interval `[a, b]`; `fx` is `1` for the right edge and `-1` for
/// the left edge (the caller negates the result). This is the outer edge of the polygon
/// dilated by `m` (its Minkowski sum with a circle of radius `m`) over the rows `a..=b`.
fn max_extent(paths: &[Vec<(f32, f32)>], a: f32, b: f32, m: f32, fx: f32) -> Option<f32> {
    paths
        .iter()
        .filter_map(|path| contour_extent(path, a, b, m, fx))
        .reduce(f32::max)
}
fn contour_extent(points: &[(f32, f32)], a: f32, b: f32, m: f32, fx: f32) -> Option<f32> {
    if points.is_empty() || !(a.is_finite() && b.is_finite() && m.is_finite()) {
        return None;
    }
    let (a, b) = if a <= b { (a, b) } else { (b, a) };
    let (a, b, m, fx) = (
        f64::from(a),
        f64::from(b),
        f64::from(m.max(0.0)),
        f64::from(fx),
    );
    let mut best: Option<f64> = None;
    let mut consider = |val: f64| {
        if val.is_finite() {
            best = Some(best.map_or(val, |b: f64| b.max(val)));
        }
    };
    let sqrt_term = |d: f64| -> Option<f64> {
        let rem = m * m - d * d;
        if rem >= 0.0 { Some(rem.sqrt()) } else { None }
    };
    let n = points.len();
    for i in 0..n {
        let (x0, y0) = points[i];
        let (x1, y1) = points[(i + 1) % n];
        let (x0, y0, x1, y1) = (f64::from(x0), f64::from(y0), f64::from(x1), f64::from(y1));
        if y0 == y1 {
            // A horizontal edge (or a single point): every x in the segment is at the same y.
            let d = if y0 < a {
                a - y0
            } else if y0 > b {
                y0 - b
            } else {
                0.0
            };
            if let Some(rt) = sqrt_term(d) {
                let x = if fx >= 0.0 {
                    fx * x0.max(x1)
                } else {
                    fx * x0.min(x1)
                };
                consider(x + rt);
            }
            continue;
        }
        let (lo_y, hi_y, lo_x, hi_x) = if y0 < y1 {
            (y0, y1, x0, x1)
        } else {
            (y1, y0, x1, x0)
        };
        let slope = (hi_x - lo_x) / (hi_y - lo_y);
        let x_at = |y: f64| lo_x + slope * (y - lo_y);
        // Rows `a ..= b`: the distance is 0, so the term is linear and its maximum is at an
        // endpoint of the edge clipped to the interval.
        let (p, q) = (lo_y.max(a), hi_y.min(b));
        if p <= q {
            for y in [p, q] {
                consider(fx * x_at(y) + m);
            }
        }
        if m <= 0.0 {
            continue;
        }
        // Rows above `a` (within `m`): d = a - y. The term is linear plus a concave square
        // root; evaluate the endpoints and the stationary point when it lies in the segment.
        let (p, q) = (lo_y.max(a - m), hi_y.min(a));
        if p <= q {
            let k = fx * slope;
            let denom = (1.0 + k * k).sqrt();
            let s = -m * k / denom;
            let ystar = a - s;
            for y in [p, q] {
                if let Some(rt) = sqrt_term(a - y) {
                    consider(fx * x_at(y) + rt);
                }
            }
            if ystar >= p
                && ystar <= q
                && let Some(rt) = sqrt_term(a - ystar)
            {
                consider(fx * x_at(ystar) + rt);
            }
        }
        // Rows below `b` (within `m`): d = y - b.
        let (p, q) = (lo_y.max(b), hi_y.min(b + m));
        if p <= q {
            let k = fx * slope;
            let denom = (1.0 + k * k).sqrt();
            let s = m * k / denom;
            let ystar = b + s;
            for y in [p, q] {
                if let Some(rt) = sqrt_term(y - b) {
                    consider(fx * x_at(y) + rt);
                }
            }
            if ystar >= p
                && ystar <= q
                && let Some(rt) = sqrt_term(ystar - b)
            {
                consider(fx * x_at(ystar) + rt);
            }
        }
    }
    best.map(|v| clamp(v as f32))
}

impl Kind {
    fn expanded(&self, m: f32) -> Kind {
        match self {
            Kind::Rect {
                x0,
                y0,
                x1,
                y1,
                radii,
            } => {
                let x0 = clamp(*x0 - m);
                let y0 = clamp(*y0 - m);
                let x1 = clamp(*x1 + m);
                let y1 = clamp(*y1 + m);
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
                cx: *cx,
                cy: *cy,
                rx: clamp(*rx + m).max(0.0),
                ry: clamp(*ry + m).max(0.0),
            },
            Kind::Polygon { points, margin } => Kind::Polygon {
                points: points.clone(),
                margin: clamp(*margin + m).max(0.0),
            },
            Kind::Image { rows } => Kind::Image { rows: rows.clone() },
        }
    }
}

fn kind_has_area(kind: &Kind) -> bool {
    match kind {
        Kind::Rect { x0, y0, x1, y1, .. } => x1 > x0 && y1 > y0,
        Kind::Ellipse { rx, ry, .. } => *rx > 0.0 && *ry > 0.0,
        Kind::Polygon { points, .. } => points.iter().any(|path| polygon_has_area(path)),
        Kind::Image { rows } => !rows.is_empty(),
    }
}

fn kind_vertical(kind: &Kind) -> (f32, f32) {
    match kind {
        Kind::Rect { y0, y1, .. } => (*y0, *y1),
        Kind::Ellipse { cy, ry, .. } => (cy - ry, cy + ry),
        Kind::Polygon { points, margin } => match polygon_bounds(points) {
            Some((_, min_y, _, max_y)) => (clamp(min_y - margin), clamp(max_y + margin)),
            None => (0.0, 0.0),
        },
        Kind::Image { rows } => match (rows.first(), rows.last()) {
            (Some(first), Some(last)) => (first.top, last.bottom),
            _ => (0.0, 0.0),
        },
    }
}

fn kind_bounds_overlap_x(kind: &Kind, clip: &Rect) -> bool {
    match kind {
        Kind::Rect { x0, x1, .. } => *x1 > clip.x && *x0 < clip.x + clip.width,
        Kind::Ellipse { cx, rx, .. } => cx + rx > clip.x && cx - rx < clip.x + clip.width,
        Kind::Polygon { points, margin } => match polygon_bounds(points) {
            Some((min_x, _, max_x, _)) => {
                clamp(max_x + margin) > clip.x && clamp(min_x - margin) < clip.x + clip.width
            }
            None => false,
        },
        Kind::Image { rows } => rows
            .iter()
            .any(|r| r.right > clip.x && r.left < clip.x + clip.width),
    }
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
            Kind::Polygon { points, margin } => {
                let right = max_extent(points, y, y, *margin, 1.0)?;
                let left = max_extent(points, y, y, *margin, -1.0)?;
                Some((clamp(-left), clamp(right)))
            }
            Kind::Image { .. } => None,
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
        let bottom_y = y + h.max(crate::block::FIT_EPSILON);
        if let Kind::Image { rows } = &self.kind {
            return self.image_edge(side, y, bottom_y, rows);
        }
        if let Kind::Polygon {
            points,
            margin: poly_margin,
        } = &self.kind
        {
            let (lo, hi) = (self.y0, self.y1);
            let (dlo, dhi) = (lo - self.margin, hi + self.margin);
            if !(dhi > y && dlo < bottom_y) {
                return None;
            }
            let a = y.max(lo);
            let b = bottom_y.min(hi);
            // The outer horizontal extent of the (dilated) polygon over the line's rows.
            let (l, r) = if b <= a || a.is_nan() || b.is_nan() {
                let row = if y < lo { lo } else { hi };
                let r = max_extent(points, row, row, *poly_margin, 1.0)?;
                let l = clamp(-max_extent(points, row, row, *poly_margin, -1.0)?);
                (l, r)
            } else {
                let r = max_extent(points, a, b, *poly_margin, 1.0)?;
                let l = clamp(-max_extent(points, a, b, *poly_margin, -1.0)?);
                (l, r)
            };
            let (mut l, mut r) = (l, r);
            if self.clipped {
                let (cl, cr) = (self.clip.x, self.clip.x + self.clip.width);
                l = l.max(cl);
                r = r.min(cr);
            }
            if r <= l || r.is_nan() || l.is_nan() {
                return None;
            }
            let m = self.margin;
            return Some(match side {
                Float::Right => clamp(l - m),
                _ => clamp(r + m),
            });
        }
        let (lo, hi) = (self.y0, self.y1);
        let (dlo, dhi) = (lo - self.margin, hi + self.margin);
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
            // Polygons return above; images return above too.
            Kind::Polygon { .. } | Kind::Image { .. } => {}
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

    /// The edge of an image shape over the line's vertical extent: the maximum right edge (a
    /// left float) or minimum left edge (a right float) of the dilated sampled rows that meet
    /// the line, clipped to the margin box.
    fn image_edge(&self, side: Float, y: f32, bottom_y: f32, rows: &[RowExtent]) -> Option<f32> {
        let (clip_top, clip_bottom) = (self.clip.y, self.clip.y + self.clip.height);
        let (clip_left, clip_right) = (self.clip.x, self.clip.x + self.clip.width);
        let a = y.max(clip_top);
        let b = bottom_y.min(clip_bottom);
        if b <= a || a.is_nan() || b.is_nan() {
            return None;
        }
        let m = f64::from(clamp(finite(self.margin)).max(0.0));
        let mut best: Option<f32> = None;
        for r in rows {
            let d = if r.bottom < a {
                a - r.bottom
            } else if r.top > b {
                r.top - b
            } else {
                0.0
            };
            let d = f64::from(d);
            if d > m {
                continue;
            }
            let grow = ((m * m - d * d).max(0.0).sqrt()) as f32;
            let cand = match side {
                Float::Right => clamp(r.left - grow).max(clip_left),
                _ => clamp(r.right + grow).min(clip_right),
            };
            best = Some(match best {
                None => cand,
                Some(prev) => match side {
                    Float::Right => prev.min(cand),
                    _ => prev.max(cand),
                },
            });
        }
        best.filter(|v| v.is_finite())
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

    /// The vertical extent of the expanded float area (an image shape is clipped to its
    /// margin box).
    fn vertical_bounds(&self) -> (f32, f32) {
        let (lo, hi) = (self.y0 - self.margin, self.y1 + self.margin);
        if matches!(self.kind, Kind::Image { .. }) {
            (lo.max(self.clip.y), hi.min(self.clip.y + self.clip.height))
        } else {
            (lo, hi)
        }
    }

    /// Whether the expanded float area intersects the vertical extent `y .. y + h`.
    pub(crate) fn intersects(&self, y: f32, h: f32) -> bool {
        if self.empty {
            return false;
        }
        let bottom_y = y + h.max(crate::block::FIT_EPSILON);
        let (lo, hi) = self.vertical_bounds();
        hi > y && lo < bottom_y
    }

    /// The bottom of the expanded float area: where a line that does not fit beside it moves.
    pub(crate) fn bottom(&self) -> f32 {
        if self.empty {
            return 0.0;
        }
        let (_, hi) = self.vertical_bounds();
        clamp(hi)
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
            Kind::Polygon { points, .. } => {
                for p in points.iter_mut().flatten() {
                    p.0 = clamp(p.0 + dx);
                    p.1 = clamp(p.1 + dy);
                }
            }
            Kind::Image { rows } => {
                for r in rows.iter_mut() {
                    r.left = clamp(r.left + dx);
                    r.right = clamp(r.right + dx);
                    r.top = clamp(r.top + dy);
                    r.bottom = clamp(r.bottom + dy);
                }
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

/// Most flattened points a `shape()` may produce; later commands add none.
const MAX_SHAPE_FLATTEN_POINTS: usize = 65536;

/// Resolve CSS shape commands for both exclusion layout and paint, keeping contours separate.
pub fn flatten_shape(
    from: &(LengthPercentage, LengthPercentage),
    commands: &[lode_css::ShapeCommand],
    left: f32,
    top: f32,
    w: f32,
    h: f32,
) -> Vec<Vec<Point>> {
    use lode_css::{ShapeCommand as C, ShapeControlFrom as F};
    let mut total = 1usize;
    let abs = |x: &LengthPercentage, y: &LengthPercentage| Point {
        x: left + lp(x, w),
        y: top + lp(y, h),
    };
    let off = |base: Point, x: &LengthPercentage, y: &LengthPercentage| Point {
        x: base.x + lp(x, w),
        y: base.y + lp(y, h),
    };
    let mut subpaths: Vec<Vec<Point>> = Vec::new();
    let mut origin = abs(&from.0, &from.1);
    origin.x = clamp(origin.x);
    origin.y = clamp(origin.y);
    let mut start = origin;
    let mut current = origin;
    let mut sub: Vec<Point> = vec![origin];
    let mut last_control: Option<Point> = None;
    let push = |sub: &mut Vec<Point>, p: Point, total: &mut usize| {
        if *total < MAX_SHAPE_FLATTEN_POINTS {
            sub.push(Point {
                x: clamp(p.x),
                y: clamp(p.y),
            });
            *total += 1;
        }
    };
    let finish = |sub: &mut Vec<Point>, subpaths: &mut Vec<Vec<Point>>| {
        if sub.len() >= 2 {
            subpaths.push(std::mem::take(sub));
        } else {
            sub.clear();
        }
    };
    for cmd in commands {
        if total >= MAX_SHAPE_FLATTEN_POINTS {
            break;
        }
        match cmd {
            C::Move { to, x, y } => {
                finish(&mut sub, &mut subpaths);
                let p = if *to { abs(x, y) } else { off(current, x, y) };
                start = p;
                current = p;
                sub.push(Point {
                    x: clamp(p.x),
                    y: clamp(p.y),
                });
                total += 1;
                last_control = None;
            }
            C::Line { to, x, y } => {
                let p = if *to { abs(x, y) } else { off(current, x, y) };
                push(&mut sub, p, &mut total);
                current = p;
                last_control = None;
            }
            C::HLine { to, x } => {
                let p = Point {
                    x: if *to {
                        left + lp(x, w)
                    } else {
                        current.x + lp(x, w)
                    },
                    y: current.y,
                };
                push(&mut sub, p, &mut total);
                current = p;
                last_control = None;
            }
            C::VLine { to, y } => {
                let p = Point {
                    x: current.x,
                    y: if *to {
                        top + lp(y, h)
                    } else {
                        current.y + lp(y, h)
                    },
                };
                push(&mut sub, p, &mut total);
                current = p;
                last_control = None;
            }
            C::Curve { to, x, y, controls } => {
                let end = if *to { abs(x, y) } else { off(current, x, y) };
                let ctrl = |c: &lode_css::ShapeControl| -> Point {
                    match c.from {
                        F::Absolute => abs(&c.x, &c.y),
                        F::FromStart => off(current, &c.x, &c.y),
                        F::FromOrigin => off(origin, &c.x, &c.y),
                        F::FromEnd => off(end, &c.x, &c.y),
                    }
                };
                match controls.as_slice() {
                    [c] => flatten_quad(current, ctrl(c), end, &mut sub, &mut total),
                    [c1, c2] => {
                        flatten_cubic(current, ctrl(c1), ctrl(c2), end, &mut sub, &mut total)
                    }
                    _ => {}
                }
                last_control = controls.last().map(ctrl);
                current = end;
            }
            C::Smooth { to, x, y, control } => {
                let end = if *to { abs(x, y) } else { off(current, x, y) };
                let reflected = last_control.map_or(current, |c| Point {
                    x: 2.0 * current.x - c.x,
                    y: 2.0 * current.y - c.y,
                });
                let ctrl = |c: &lode_css::ShapeControl| -> Point {
                    match c.from {
                        F::Absolute => abs(&c.x, &c.y),
                        F::FromStart => off(current, &c.x, &c.y),
                        F::FromOrigin => off(origin, &c.x, &c.y),
                        F::FromEnd => off(end, &c.x, &c.y),
                    }
                };
                if let Some(c) = control {
                    let c2 = ctrl(c);
                    flatten_cubic(current, reflected, c2, end, &mut sub, &mut total);
                    last_control = Some(c2);
                } else {
                    flatten_quad(current, reflected, end, &mut sub, &mut total);
                    last_control = Some(reflected);
                }
                current = end;
            }
            C::Arc {
                to,
                x,
                y,
                rx,
                ry,
                clockwise,
                large,
                rotate,
            } => {
                let end = if *to { abs(x, y) } else { off(current, x, y) };
                flatten_arc(
                    current,
                    end,
                    lp(rx, w),
                    lp(ry, h),
                    *rotate,
                    *large,
                    *clockwise,
                    &mut sub,
                    &mut total,
                );
                current = end;
                last_control = None;
            }
            C::Close => {
                push(&mut sub, start, &mut total);
                current = start;
                finish(&mut sub, &mut subpaths);
                push(&mut sub, start, &mut total);
                last_control = None;
            }
        }
    }
    finish(&mut sub, &mut subpaths);
    subpaths
}

fn flatten_quad(p0: Point, p1: Point, p2: Point, sub: &mut Vec<Point>, total: &mut usize) {
    let n = 24;
    for i in 1..=n {
        let t = i as f32 / n as f32;
        let mt = 1.0 - t;
        let x = mt * mt * p0.x + 2.0 * mt * t * p1.x + t * t * p2.x;
        let y = mt * mt * p0.y + 2.0 * mt * t * p1.y + t * t * p2.y;
        if *total < MAX_SHAPE_FLATTEN_POINTS {
            sub.push(Point {
                x: clamp(x),
                y: clamp(y),
            });
            *total += 1;
        }
    }
}

fn flatten_cubic(
    p0: Point,
    p1: Point,
    p2: Point,
    p3: Point,
    sub: &mut Vec<Point>,
    total: &mut usize,
) {
    let n = 32;
    for i in 1..=n {
        let t = i as f32 / n as f32;
        let mt = 1.0 - t;
        let x = mt * mt * mt * p0.x
            + 3.0 * mt * mt * t * p1.x
            + 3.0 * mt * t * t * p2.x
            + t * t * t * p3.x;
        let y = mt * mt * mt * p0.y
            + 3.0 * mt * mt * t * p1.y
            + 3.0 * mt * t * t * p2.y
            + t * t * t * p3.y;
        if *total < MAX_SHAPE_FLATTEN_POINTS {
            sub.push(Point {
                x: clamp(x),
                y: clamp(y),
            });
            *total += 1;
        }
    }
}

/// Appends the SVG elliptical arc from `p0` to `p1` to `sub` as line segments.
#[allow(clippy::too_many_arguments)]
fn flatten_arc(
    p0: Point,
    p1: Point,
    rx: f32,
    ry: f32,
    rotate_deg: f32,
    large: bool,
    clockwise: bool,
    sub: &mut Vec<Point>,
    total: &mut usize,
) {
    let push = |sub: &mut Vec<Point>, x: f32, y: f32, total: &mut usize| {
        if *total < MAX_SHAPE_FLATTEN_POINTS {
            sub.push(Point {
                x: clamp(x),
                y: clamp(y),
            });
            *total += 1;
        }
    };
    if (p0.x - p1.x).abs() < f32::EPSILON && (p0.y - p1.y).abs() < f32::EPSILON {
        return;
    }
    let (mut rx, mut ry) = (rx.abs(), ry.abs());
    if !(rx.is_finite() && ry.is_finite()) || rx == 0.0 || ry == 0.0 {
        push(sub, p1.x, p1.y, total);
        return;
    }
    let phi = rotate_deg.to_radians();
    let (sin_phi, cos_phi) = phi.sin_cos();
    let (dx, dy) = ((p0.x - p1.x) * 0.5, (p0.y - p1.y) * 0.5);
    let x1p = cos_phi * dx + sin_phi * dy;
    let y1p = -sin_phi * dx + cos_phi * dy;
    let lambda = (x1p * x1p) / (rx * rx) + (y1p * y1p) / (ry * ry);
    if lambda > 1.0 {
        let s = lambda.sqrt();
        rx *= s;
        ry *= s;
    }
    let num = (rx * rx * ry * ry - rx * rx * y1p * y1p - ry * ry * x1p * x1p).max(0.0);
    let den = rx * rx * y1p * y1p + ry * ry * x1p * x1p;
    let mut coef = if den > 0.0 { (num / den).sqrt() } else { 0.0 };
    // SVG sweep flag 1 (clockwise in y-down coordinates) uses the negative sign here.
    if large == clockwise {
        coef = -coef;
    }
    let cxp = coef * rx * y1p / ry;
    let cyp = -coef * ry * x1p / rx;
    let cx = cos_phi * cxp - sin_phi * cyp + (p0.x + p1.x) * 0.5;
    let cy = sin_phi * cxp + cos_phi * cyp + (p0.y + p1.y) * 0.5;
    let angle = |ux: f32, uy: f32, vx: f32, vy: f32| -> f32 {
        let dot = ux * vx + uy * vy;
        let cross = ux * vy - uy * vx;
        cross.atan2(dot)
    };
    let ux = (x1p - cxp) / rx;
    let uy = (y1p - cyp) / ry;
    let vx = (-x1p - cxp) / rx;
    let vy = (-y1p - cyp) / ry;
    let theta1 = angle(1.0, 0.0, ux, uy);
    let mut delta = angle(ux, uy, vx, vy);
    if clockwise {
        if delta < 0.0 {
            delta += std::f32::consts::TAU;
        }
    } else if delta > 0.0 {
        delta -= std::f32::consts::TAU;
    }
    let n = ((delta.abs() / (std::f32::consts::PI / 48.0)).ceil() as usize).clamp(1, 256);
    for i in 1..=n {
        let a = theta1 + delta * (i as f32 / n as f32);
        let (sin_a, cos_a) = a.sin_cos();
        let x = cx + rx * cos_a * cos_phi - ry * sin_a * sin_phi;
        let y = cy + rx * cos_a * sin_phi + ry * sin_a * cos_phi;
        push(sub, x, y, total);
    }
}
