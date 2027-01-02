//! `clip-path` shapes (CSS Masking 1 §5, CSS Shapes 1 §3): a computed [`lode_css::ClipPath`]
//! resolved against the box it clips, the shape's geometry for painting (an anti-aliased
//! coverage mask) and for hit testing.
//!
//! Deviations: a `<geometry-box>` alone clips to that box's rectangle, with the rounded
//! corners of `border-radius` only for `border-box` (the other boxes are not rounded);
//! `inset()` whose opposite offsets sum to more than the box is the empty shape (everything
//! is clipped away). Coordinates and radii are capped at [`MAX_COORD`] px.

use lode_css::{BasicShape, ClipPath, GeometryBox, LengthPercentage, ShapeRadius};
use lode_layout::{Dimensions, Point, Rect};
use tiny_skia::{FillRule, Mask, Path, PathBuilder, Pixmap, Transform};

use crate::{CornerRadii, in_rounded, polygon, rect_contains, rounded_rect_path};

/// Resolved coordinates and radii are clamped to `±MAX_COORD` px so that any input stays finite.
const MAX_COORD: f32 = 1e7;

/// A `clip-path` shape resolved to document px.
#[derive(Clone, Debug, PartialEq)]
pub enum ClipShape {
    /// A rectangle (from `inset()` or a `<geometry-box>`), rounded by `radii`.
    Rect { rect: Rect, radii: CornerRadii },
    /// The ellipse centred at `(cx, cy)` with radii `rx` and `ry`.
    Ellipse { cx: f32, cy: f32, rx: f32, ry: f32 },
    /// A polygon with the nonzero or the even-odd fill rule.
    Polygon { points: Vec<Point>, evenodd: bool },
    /// Flattened `shape()` subpaths with the nonzero or the even-odd fill rule.
    Path {
        subpaths: Vec<Vec<Point>>,
        evenodd: bool,
    },
    /// The glyphs of text runs (`background-clip: text`, CSS Backgrounds 4 §3.8). Never part of
    /// hit testing: the box keeps its whole border box as hit area.
    Text { runs: Vec<TextRun> },
}

/// One shaped run of a [`ClipShape::Text`]: the glyph outlines placed like those of a
/// [`crate::DisplayItem::Text`] (`origin` is the baseline pen start in document px).
#[derive(Clone, Debug, PartialEq)]
pub struct TextRun {
    pub origin: Point,
    pub font_size: f32,
    pub glyphs: std::sync::Arc<[crate::ShapedGlyph]>,
    /// The synthetic oblique of the text (see [`crate::DisplayItem::Text`]).
    pub skew: f32,
}

fn clamp(v: f32) -> f32 {
    if v.is_nan() {
        0.0
    } else {
        v.clamp(-MAX_COORD, MAX_COORD)
    }
}

fn lp(v: &LengthPercentage, basis: f32) -> f32 {
    clamp(match *v {
        LengthPercentage::Px(p) => p,
        LengthPercentage::Percent(p) => p / 100.0 * basis,
        LengthPercentage::Calc(ref c) => c.resolve(basis),
    })
}

/// The reference box of `clip` for a box with these `dimensions`.
fn reference_box(b: GeometryBox, d: &Dimensions) -> Rect {
    match b {
        GeometryBox::MarginBox => d.margin_box(),
        GeometryBox::BorderBox => d.border_box(),
        GeometryBox::PaddingBox => d.padding_box(),
        GeometryBox::ContentBox => d.content,
    }
}

/// One `circle()` / `ellipse()` radius along an axis: `lo` and `hi` are the distances from the
/// centre to the two sides of the box on that axis, `basis` the percentage basis.
fn axis_radius(r: &ShapeRadius, lo: f32, hi: f32, basis: f32) -> f32 {
    let (lo, hi) = (lo.abs(), hi.abs());
    clamp(match r {
        ShapeRadius::Length(l) => lp(l, basis),
        ShapeRadius::ClosestSide => lo.min(hi),
        ShapeRadius::FarthestSide => lo.max(hi),
    })
    .max(0.0)
}

/// Resolves `clip` for a box with the given `dimensions`, `border_radius` and `corner_shape`.
pub(crate) fn resolve(
    clip: &ClipPath,
    border_radius: &lode_css::BorderRadius,
    corner_shape: &lode_css::CornerShapes,
    d: &Dimensions,
) -> ClipShape {
    let r = reference_box(clip.geometry_box, d);
    let (w, h) = (r.width, r.height);
    let (left, top) = (r.x, r.y);
    let (right, bottom) = (r.x + w, r.y + h);
    let finite = [left, top, w, h].iter().all(|v| v.is_finite());
    let empty = ClipShape::Rect {
        rect: Rect::default(),
        radii: CornerRadii::ZERO,
    };
    if !finite {
        return empty;
    }
    match &clip.shape {
        None => {
            let radii = if clip.geometry_box == GeometryBox::BorderBox {
                CornerRadii::resolve_shaped(border_radius, corner_shape, w, h)
            } else {
                CornerRadii::ZERO
            };
            ClipShape::Rect { rect: r, radii }
        }
        Some(BasicShape::Inset {
            top: t,
            right: rt,
            bottom: bt,
            left: lt,
            radius,
        }) => {
            let x0 = left + lp(lt, w);
            let y0 = top + lp(t, h);
            let x1 = right - lp(rt, w);
            let y1 = bottom - lp(bt, h);
            if !(x1 > x0 && y1 > y0) {
                return empty;
            }
            let rect = Rect {
                x: x0,
                y: y0,
                width: x1 - x0,
                height: y1 - y0,
            };
            ClipShape::Rect {
                rect,
                radii: CornerRadii::resolve(radius, rect.width, rect.height),
            }
        }
        Some(BasicShape::Circle { radius, x, y }) => {
            let (cx, cy) = (left + lp(x, w), top + lp(y, h));
            // Percentages of a circle radius are of sqrt(w^2 + h^2) / sqrt(2) (Shapes 1 §3.1).
            let basis = ((f64::from(w).powi(2) + f64::from(h).powi(2)) / 2.0).sqrt() as f32;
            let sides = [cx - left, right - cx, cy - top, bottom - cy].map(f32::abs);
            let rad = match radius {
                ShapeRadius::Length(l) => lp(l, basis).max(0.0),
                ShapeRadius::ClosestSide => sides.iter().copied().fold(f32::MAX, f32::min),
                ShapeRadius::FarthestSide => sides.iter().copied().fold(0.0, f32::max),
            };
            ClipShape::Ellipse {
                cx,
                cy,
                rx: rad,
                ry: rad,
            }
        }
        Some(BasicShape::Ellipse { rx, ry, x, y }) => {
            let (cx, cy) = (left + lp(x, w), top + lp(y, h));
            ClipShape::Ellipse {
                cx,
                cy,
                rx: axis_radius(rx, cx - left, right - cx, w),
                ry: axis_radius(ry, cy - top, bottom - cy, h),
            }
        }
        Some(BasicShape::Polygon { evenodd, points }) => ClipShape::Polygon {
            points: points
                .iter()
                .map(|(px, py)| Point {
                    x: left + lp(px, w),
                    y: top + lp(py, h),
                })
                .collect(),
            evenodd: *evenodd,
        },
        Some(BasicShape::Shape {
            evenodd,
            from,
            commands,
        }) => ClipShape::Path {
            subpaths: lode_layout::flatten_shape(from, commands, left, top, w, h),
            evenodd: *evenodd,
        },
    }
}

impl ClipShape {
    /// The bounding box in document px, or `None` when the shape has no area (the clip hides
    /// everything).
    pub fn bounds(&self) -> Option<Rect> {
        let (x0, y0, x1, y1) = match self {
            ClipShape::Rect { rect, .. } => {
                (rect.x, rect.y, rect.x + rect.width, rect.y + rect.height)
            }
            ClipShape::Ellipse { cx, cy, rx, ry } => (cx - rx, cy - ry, cx + rx, cy + ry),
            ClipShape::Polygon { points, .. } => points.iter().fold(
                (f32::MAX, f32::MAX, f32::MIN, f32::MIN),
                |(a, b, c, d), p| (a.min(p.x), b.min(p.y), c.max(p.x), d.max(p.y)),
            ),
            ClipShape::Path { subpaths, .. } => subpaths.iter().flatten().fold(
                (f32::MAX, f32::MAX, f32::MIN, f32::MIN),
                |(a, b, c, d), p| (a.min(p.x), b.min(p.y), c.max(p.x), d.max(p.y)),
            ),
            ClipShape::Text { runs } => return runs_bounds(runs),
        };
        (x1 > x0 && y1 > y0 && [x0, y0, x1, y1].iter().all(|v| v.is_finite())).then_some(Rect {
            x: x0,
            y: y0,
            width: x1 - x0,
            height: y1 - y0,
        })
    }

    fn fill_rule(&self) -> FillRule {
        match self {
            ClipShape::Polygon { evenodd: true, .. } | ClipShape::Path { evenodd: true, .. } => {
                FillRule::EvenOdd
            }
            _ => FillRule::Winding,
        }
    }

    /// The outline as a path in document px. A text shape has none here: its glyph outlines
    /// need the fonts, so the rasterizer builds them (see [`outline`]).
    fn path(&self) -> Option<Path> {
        match self {
            ClipShape::Text { .. } => None,
            ClipShape::Rect { rect, radii } => {
                if radii.is_zero() {
                    Some(PathBuilder::from_rect(tiny_skia::Rect::from_xywh(
                        rect.x,
                        rect.y,
                        rect.width,
                        rect.height,
                    )?))
                } else {
                    rounded_rect_path(*rect, radii)
                }
            }
            ClipShape::Ellipse { cx, cy, rx, ry } => PathBuilder::from_oval(
                tiny_skia::Rect::from_ltrb(cx - rx, cy - ry, cx + rx, cy + ry)?,
            ),
            ClipShape::Polygon { points, .. } => {
                let pts: Vec<(f32, f32)> = points.iter().map(|p| (p.x, p.y)).collect();
                polygon(&pts)
            }
            ClipShape::Path { subpaths, .. } => {
                let mut pb = PathBuilder::new();
                let mut any = false;
                for sub in subpaths {
                    let Some((first, rest)) = sub.split_first() else {
                        continue;
                    };
                    pb.move_to(first.x, first.y);
                    for p in rest {
                        pb.line_to(p.x, p.y);
                    }
                    pb.close();
                    any = true;
                }
                any.then(|| pb.finish()).flatten()
            }
        }
    }

    /// Whether the document point `(x, y)` is inside the shape (the outline counts as inside).
    pub fn contains(&self, x: f32, y: f32) -> bool {
        match self {
            ClipShape::Rect { rect, radii } => {
                rect_contains(*rect, x, y) && in_rounded(*rect, radii, x, y)
            }
            ClipShape::Ellipse { cx, cy, rx, ry } => {
                if !(*rx > 0.0 && *ry > 0.0) {
                    return false;
                }
                let (dx, dy) = (
                    (f64::from(x) - f64::from(*cx)) / f64::from(*rx),
                    (f64::from(y) - f64::from(*cy)) / f64::from(*ry),
                );
                dx * dx + dy * dy <= 1.0
            }
            ClipShape::Polygon { points, evenodd } => polygon_contains(points, *evenodd, x, y),
            ClipShape::Path { subpaths, evenodd } => subpaths_contain(subpaths, *evenodd, x, y),
            ClipShape::Text { .. } => self.bounds().is_some_and(|b| rect_contains(b, x, y)),
        }
    }

    /// Multiplies every pixel of `pm` by the shape's anti-aliased coverage. `ts` maps document
    /// px to the pixels of `pm`. A shape that cannot be rasterized clears the pixmap (nothing
    /// is painted outside the shape).
    /// `outline` are the glyph outlines of a text shape (see [`outline`]).
    pub(crate) fn apply(&self, pm: &mut Pixmap, ts: Transform, outline: &[Path]) {
        let mask = Mask::new(pm.width(), pm.height()).and_then(|mut mask| {
            if matches!(self, ClipShape::Text { .. }) {
                for path in outline {
                    mask.fill_path(path, FillRule::Winding, true, ts);
                }
            } else {
                mask.fill_path(&self.path()?, self.fill_rule(), true, ts);
            }
            Some(mask)
        });
        let Some(mask) = mask else {
            pm.fill(tiny_skia::Color::TRANSPARENT);
            return;
        };
        // Premultiplied channels scale together, rounded to nearest. Glyph edges are floored,
        // which is what filling the glyphs with the same colour gives (so text painted over its
        // own clipped background does not change a pixel).
        let bias = if matches!(self, ClipShape::Text { .. }) {
            0
        } else {
            127
        };
        for (px, &m) in pm.data_mut().chunks_exact_mut(4).zip(mask.data()) {
            match m {
                255 => {}
                0 => px.copy_from_slice(&[0; 4]),
                m => {
                    for c in px.iter_mut() {
                        *c = ((u32::from(*c) * u32::from(m) + bias) / 255) as u8;
                    }
                }
            }
        }
    }
}

/// Point in polygon by the crossing rule; `evenodd` or nonzero winding.
fn polygon_contains(points: &[Point], evenodd: bool, x: f32, y: f32) -> bool {
    let (px, py) = (f64::from(x), f64::from(y));
    let mut winding = 0i32;
    let mut crossings = 0u32;
    let n = points.len();
    for i in 0..n {
        let a = points[i];
        let b = points[(i + 1) % n];
        let (ax, ay, bx, by) = (
            f64::from(a.x),
            f64::from(a.y),
            f64::from(b.x),
            f64::from(b.y),
        );
        if (ay <= py) == (by <= py) {
            continue;
        }
        let t = (py - ay) / (by - ay);
        if ax + t * (bx - ax) > px {
            crossings += 1;
            winding += if by > ay { 1 } else { -1 };
        }
    }
    if evenodd {
        crossings % 2 == 1
    } else {
        winding != 0
    }
}

/// Point in a set of closed subpaths by the crossing rule; `evenodd` or nonzero winding.
fn subpaths_contain(subpaths: &[Vec<Point>], evenodd: bool, x: f32, y: f32) -> bool {
    let (px, py) = (f64::from(x), f64::from(y));
    let mut winding = 0i32;
    let mut crossings = 0u32;
    for points in subpaths {
        let n = points.len();
        if n < 2 {
            continue;
        }
        for i in 0..n {
            let a = points[i];
            let b = points[(i + 1) % n];
            let (ax, ay, bx, by) = (
                f64::from(a.x),
                f64::from(a.y),
                f64::from(b.x),
                f64::from(b.y),
            );
            if (ay <= py) == (by <= py) {
                continue;
            }
            let t = (py - ay) / (by - ay);
            if ax + t * (bx - ax) > px {
                crossings += 1;
                winding += if by > ay { 1 } else { -1 };
            }
        }
    }
    if evenodd {
        crossings % 2 == 1
    } else {
        winding != 0
    }
}

/// The glyph outlines of `runs`, one path per glyph in document px. `glyph` gives the outline
/// of one glyph of a run (at the origin; it is cached by the caller). They are filled one by one
/// (glyphs that touch combine like painted ones, not as a union).
pub(crate) fn outline(
    runs: &[TextRun],
    mut glyph: impl FnMut(&crate::ShapedGlyph, f32, f32) -> Option<Path>,
) -> Vec<Path> {
    let mut paths = Vec::new();
    for r in runs {
        let mut pen = 0.0f32;
        for g in r.glyphs.iter() {
            if let Some(path) = glyph(g, r.font_size, r.skew)
                && let Some(moved) = path.transform(Transform::from_translate(
                    r.origin.x + pen + g.x_offset,
                    r.origin.y - g.y_offset,
                ))
            {
                paths.push(moved);
            }
            pen += g.x_advance;
        }
    }
    paths
}

/// The bounding box of `runs` in document px: the generous extent a [`crate::DisplayItem::Text`]
/// of each run has. `None` for no runs.
pub(crate) fn runs_bounds(runs: &[TextRun]) -> Option<Rect> {
    let (x0, y0, x1, y1) = runs.iter().fold(
        (f32::MAX, f32::MAX, f32::MIN, f32::MIN),
        |(a, b, c, d), r| {
            let advance: f32 = r.glyphs.iter().map(|g| g.x_advance).sum();
            let lean = crate::skew_reach(r.skew, r.font_size);
            (
                a.min(r.origin.x - 0.5 * r.font_size - lean),
                b.min(r.origin.y - 1.5 * r.font_size),
                c.max(r.origin.x + advance + 0.5 * r.font_size + lean),
                d.max(r.origin.y + 0.75 * r.font_size),
            )
        },
    );
    (x1 > x0 && y1 > y0 && [x0, y0, x1, y1].iter().all(|v| v.is_finite())).then_some(Rect {
        x: x0,
        y: y0,
        width: x1 - x0,
        height: y1 - y0,
    })
}
