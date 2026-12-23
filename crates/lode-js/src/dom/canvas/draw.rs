//! Rasterize bounded Canvas commands with the same premultiplied pixel
//! convention as the image loader and the page painter.
use std::rc::Rc;

use super::path::Clip;
use lode_text::{Family, FontContext, FontQuery, PathCmd};
use serde_json::Value;
use tiny_skia::{
    self as sk, FillRule, Mask, Paint, Path, PathBuilder, PixmapMut, Point, Transform,
};

pub(super) fn clamped(v: f64) -> f32 {
    match v.is_nan() {
        true => 0.,
        false => v.clamp(-1e7, 1e7) as f32,
    }
}
fn number(v: &Value) -> f32 {
    clamped(v.as_f64().unwrap_or(0.))
}
fn transform(a: &Value) -> Transform {
    Transform::from_row(
        number(&a[0]),
        number(&a[1]),
        number(&a[2]),
        number(&a[3]),
        number(&a[4]),
        number(&a[5]),
    )
}

#[derive(Clone, Copy, PartialEq)]
pub(super) enum Kind {
    Fill,
    Stroke,
    Clear,
    Image,
}

/// How a line is drawn: `cap` is 0 for butt, 1 round and 2 square; `join` 0 for miter, 1 round and
/// 2 bevel.
pub(super) struct Line {
    pub width: f32,
    pub cap: u8,
    pub join: u8,
    pub miter: f32,
}

/// One draw command.
pub(super) struct Op<'a> {
    pub kind: Kind,
    /// `None` draws nothing.
    pub path: Option<Rc<Path>>,
    pub rule: FillRule,
    /// What the clips let through, if they hide anything.
    pub mask: Option<Rc<Mask>>,
    /// The solid colour. Without one the style is in `more`, or there is none.
    pub color: Option<lode_css::Color>,
    pub alpha: f32,
    pub matrix: Transform,
    pub line: Line,
    /// Gradient, pattern, dashes, shadow, filter; `null` for most commands.
    pub more: &'a Value,
    pub source: Option<&'a lode_image::DecodedImage>,
}

impl Op<'_> {
    /// Whether the command needs a surface of its own, or a conic gradient's.
    pub(super) fn needs_layer(&self) -> bool {
        let v = self.more;
        v["filter"].is_string()
            || is_conic(&v["style"])
            || ["sx", "sy", "blur"].iter().any(|k| number(&v[*k]) != 0.)
    }
}

fn is_conic(style: &Value) -> bool {
    style["args"].as_array().is_some_and(|a| a.len() == 3)
}

/// The mask of the clip that was drawn with last. The commands between two changes of the clip
/// share it.
pub(super) struct LastMask {
    clip: Rc<Clip>,
    size: (u32, u32),
    mask: Option<Rc<Mask>>,
}

/// What `clip` lets through on a canvas of this size; `None` if that is everything.
pub(super) fn mask(
    last: &mut Option<LastMask>,
    w: u32,
    h: u32,
    clip: Rc<Clip>,
) -> Option<Rc<Mask>> {
    if let Some(last) = last
        && last.size == (w, h)
        && Rc::ptr_eq(&last.clip, &clip)
    {
        return last.mask.clone();
    }
    let mask = clip_mask(w, h, &clip)
        .filter(|m| m.data().iter().any(|&v| v != 255))
        .map(Rc::new);
    *last = Some(LastMask {
        clip,
        size: (w, h),
        mask: mask.clone(),
    });
    mask
}
fn solid(c: lode_css::Color, alpha: f32) -> sk::Color {
    sk::Color::from_rgba8(c.r, c.g, c.b, (alpha * f32::from(c.a)).round() as u8)
}
fn color(v: &Value, alpha: f32) -> Option<sk::Color> {
    Some(solid(lode_css::canvas_color(v.as_str()?)?, alpha))
}
fn shader(v: &Value, alpha: f32) -> Option<sk::Shader<'static>> {
    let mut stops = vec![];
    for stop in v["stops"].as_array()?.iter().take(256) {
        stops.push(sk::GradientStop::new(
            number(&stop[0]),
            color(&stop[1], alpha)?,
        ));
    }
    let a = &v["args"];
    let p = |i: usize| Point::from_xy(number(&a[i]), number(&a[i + 1]));
    let tr = transform(&v["matrix"]);
    if a.as_array()?.len() == 4 {
        sk::LinearGradient::new(p(0), p(2), stops, sk::SpreadMode::Pad, tr)
    } else {
        sk::RadialGradient::new(
            p(0),
            number(&a[2]),
            p(3),
            number(&a[5]),
            stops,
            sk::SpreadMode::Pad,
            tr,
        )
    }
}
fn clip_mask(w: u32, h: u32, clip: &Clip) -> Option<Mask> {
    let mut mask = Mask::new(w, h)?;
    let mut all: Vec<&Clip> = std::iter::successors(Some(clip), |c| c.before.as_deref()).collect();
    all.reverse();
    for (i, clip) in all.into_iter().enumerate() {
        let Some(p) = &clip.path else {
            mask.clear();
            return Some(mask);
        };
        if i == 0 {
            mask.fill_path(p, clip.rule, true, Transform::identity())
        } else {
            mask.intersect_path(p, clip.rule, true, Transform::identity())
        }
    }
    Some(mask)
}

/// The metrics of a text, and its outline mapped by `matrix` if there is one.
pub(super) fn text(
    fonts: &FontContext,
    v: &Value,
    matrix: Option<Transform>,
) -> ([f32; 7], Option<Path>) {
    let size = number(&v["size"]).clamp(0.1, 1024.);
    let family = v["family"].as_str().unwrap_or("sans-serif");
    let query = FontQuery {
        family: match family {
            "monospace" => Family::Monospace,
            "serif" => Family::Serif,
            _ => Family::SansSerif,
        },
        weight: if v["bold"] == true { 700 } else { 400 },
        italic: v["italic"] == true,
    };
    let font = fonts.select_named(&query, &[family]);
    let input = v["text"].as_str().unwrap_or("");
    let mut features = Vec::new();
    if v["kerning"] == "none" || (v["kerning"] == "auto" && v["render"] == "optimizeSpeed") {
        features.push((*b"kern", 0))
    }
    let tag = match v["caps"].as_str().unwrap_or("") {
        "small-caps" | "all-small-caps" => Some(*b"smcp"),
        "petite-caps" | "all-petite-caps" => Some(*b"pcap"),
        "titling-caps" => Some(*b"titl"),
        "unicase" => Some(*b"unic"),
        _ => None,
    };
    if let Some(t) = tag {
        features.push((t, 1))
    }
    if v["caps"] == "all-small-caps" {
        features.push((*b"c2sc", 1))
    }
    if v["caps"] == "all-petite-caps" {
        features.push((*b"c2pc", 1))
    }
    let stretch = match v["stretch"].as_str().unwrap_or("") {
        "ultra-condensed" => 0.5,
        "extra-condensed" => 0.625,
        "condensed" => 0.75,
        "semi-condensed" => 0.875,
        "semi-expanded" => 1.125,
        "expanded" => 1.25,
        "extra-expanded" => 1.5,
        "ultra-expanded" => 2.,
        _ => 1.,
    };
    let run = fonts.shape_features(font, size, input, v["rtl"] == true, &features);
    let fm = fonts.metrics(font, size);
    let spacing = |g: &lode_text::ShapedGlyph| {
        let word = if input.as_bytes().get(g.cluster as usize) == Some(&b' ') {
            number(&v["word"])
        } else {
            0.
        };
        g.x_advance * stretch + number(&v["letter"]) + word
    };
    let width = run.glyphs.iter().map(spacing).sum::<f32>();
    let mut pen = number(&v["x"]);
    let baseline = number(&v["y"]);
    let mut path = PathBuilder::new();
    let mut budget = 65536usize;
    for g in run.glyphs {
        if let Some(outline) = fonts.glyph_outline(g.font, g.glyph_id, size) {
            if budget < outline.commands.len() {
                break;
            }
            budget -= outline.commands.len();
            let (x, y) = (pen / stretch + g.x_offset, baseline - g.y_offset);
            for cmd in outline.commands {
                match cmd {
                    PathCmd::MoveTo(a, b) => path.move_to(x + a, y + b),
                    PathCmd::LineTo(a, b) => path.line_to(x + a, y + b),
                    PathCmd::QuadTo(a, b, c, d) => path.quad_to(x + a, y + b, x + c, y + d),
                    PathCmd::CurveTo(a, b, c, d, e, f) => {
                        path.cubic_to(x + a, y + b, x + c, y + d, x + e, y + f)
                    }
                    PathCmd::Close => path.close(),
                }
            }
        }
        pen += spacing(&g);
    }
    let path = path
        .finish()
        .and_then(|p| p.transform(Transform::from_scale(stretch, 1.)));
    let mut metrics = [width, fm.ascent, fm.descent, 0., 0., 0., 0.];
    let Some(matrix) = matrix else {
        if let Some(p) = path {
            let bounds = p.compute_tight_bounds().unwrap_or_else(|| p.bounds());
            metrics[3..].copy_from_slice(&[
                bounds.left(),
                bounds.right(),
                bounds.top(),
                bounds.bottom(),
            ]);
        }
        return (metrics, None);
    };
    (metrics, path.and_then(|p| p.transform(matrix)))
}

fn conic(v: &Value, w: u32, h: u32, alpha: f32) -> Option<sk::Pixmap> {
    let a = &v["args"];
    let mut stops = Vec::new();
    for stop in v["stops"].as_array()?.iter().take(256) {
        let c = color(&stop[1], alpha)?.to_color_u8();
        stops.push((
            number(&stop[0]),
            [c.red(), c.green(), c.blue(), c.alpha()].map(f32::from),
        ));
    }
    stops.sort_by(|a, b| a.0.total_cmp(&b.0));
    let inv = transform(&v["matrix"]).invert()?;
    let (angle, x, y) = (number(&a[0]), number(&a[1]), number(&a[2]));
    let mut tile = sk::Pixmap::new(w, h)?;
    for (i, pixel) in tile.pixels_mut().iter_mut().enumerate() {
        let mut p = Point::from_xy((i % w as usize) as f32 + 0.5, (i / w as usize) as f32 + 0.5);
        inv.map_point(&mut p);
        let t = (((p.y - y).atan2(p.x - x) - angle) / std::f32::consts::TAU).rem_euclid(1.);
        *pixel = lode_paint::canvas_conic_pixel(&stops, t);
    }
    Some(tile)
}
pub(super) fn paint(canvas: &mut lode_dom::canvas::Canvas, op: &Op) {
    let v = op.more;
    let (w, h) = (canvas.width, canvas.height);
    let mut filters = Vec::new();
    if op.kind != Kind::Clear {
        if let Some(css) = v["filter"].as_str() {
            filters = lode_css::canvas_filter(css, number(&v["size"])).unwrap_or_default();
        }
        let (x, y, b) = (number(&v["sx"]), number(&v["sy"]), number(&v["blur"]));
        if (x != 0. || y != 0. || b > 0.)
            && let Some(c) = v["shadow"]
                .as_str()
                .and_then(lode_css::canvas_color)
                .filter(|c| c.a != 0)
        {
            filters.push(lode_css::FilterFunction::DropShadow {
                offset_x: x,
                offset_y: y,
                blur: b * 0.5,
                color: Some(c),
            });
        }
    }
    if filters.is_empty() {
        raster(canvas, op, op.mask.as_deref());
        return;
    }
    let mut layer = lode_dom::canvas::Canvas {
        width: w,
        height: h,
        pixels: vec![0; canvas.pixels.len()],
        tainted: false,
    };
    raster(&mut layer, op, None);
    let Some(size) = sk::IntSize::from_wh(w, h) else {
        return;
    };
    let Some(mut layer) = sk::Pixmap::from_vec(layer.pixels, size) else {
        return;
    };
    if !lode_paint::filter_canvas(&mut layer, &filters) {
        return;
    }
    if let Some(mut dest) = PixmapMut::from_bytes(&mut canvas.pixels, w, h) {
        dest.draw_pixmap(
            0,
            0,
            layer.as_ref(),
            &sk::PixmapPaint::default(),
            Transform::identity(),
            op.mask.as_deref(),
        );
    }
}

/// Draws the part of an image that the command names.
fn image(pix: &mut PixmapMut, op: &Op, src: &lode_image::DecodedImage, mask: Option<&Mask>) {
    let mut a: Vec<_> = op.more["image"]
        .as_array()
        .into_iter()
        .flatten()
        .take(8)
        .map(number)
        .collect();
    let (w, h) = (src.width() as f32, src.height() as f32);
    if a.len() == 2 {
        a.extend([w, h]);
    }
    if a.len() == 4 {
        a.splice(0..0, [0., 0., w, h]);
    }
    let [sx, sy, sw, sh, dx, dy, dw, dh] = a[..] else {
        return;
    };
    if sw == 0. || sh == 0. || sk::Rect::from_xywh(dx, dy, dw, dh).is_none() {
        return;
    }
    // The named part, in the image's own pixels, and no more than there are.
    let part = sk::Rect::from_ltrb(
        sx.min(sx + sw).max(0.),
        sy.min(sy + sh).max(0.),
        sx.max(sx + sw).min(w),
        sy.max(sy + sh).min(h),
    );
    let (Some(part), Some(pixels)) = (
        part,
        sk::PixmapRef::from_bytes(src.rgba(), src.width(), src.height()),
    ) else {
        return;
    };
    let tr = op
        .matrix
        .pre_translate(dx, dy)
        .pre_scale(dw / sw, dh / sh)
        .pre_translate(-sx, -sy);
    let paint = Paint {
        shader: sk::Pattern::new(
            pixels,
            sk::SpreadMode::Pad,
            sk::FilterQuality::Nearest,
            op.alpha,
            Transform::identity(),
        ),
        anti_alias: false,
        ..Default::default()
    };
    pix.fill_rect(part, &paint, tr, mask);
}

fn raster(canvas: &mut lode_dom::canvas::Canvas, op: &Op, mask: Option<&Mask>) {
    let v = op.more;
    let (tile, own);
    let mut mask = mask;
    let Some(mut pix) = PixmapMut::from_bytes(&mut canvas.pixels, canvas.width, canvas.height)
    else {
        return;
    };
    let (alpha, matrix) = (op.alpha, op.matrix);
    if op.kind == Kind::Image {
        if let Some(src) = op.source {
            image(&mut pix, op, src, mask);
        }
        return;
    }
    let Some(p) = &op.path else {
        return;
    };
    let mut paint = Paint::default();
    if op.kind == Kind::Clear {
        paint.blend_mode = sk::BlendMode::Clear
    } else if let Some(src) = op.source {
        let tr = matrix.pre_concat(transform(&v["pattern"]));
        let Some(inv) = tr.invert() else { return };
        let Some(tile) = sk::PixmapRef::from_bytes(src.rgba(), src.width(), src.height()) else {
            return;
        };
        let repeat = v["repeat"].as_str().unwrap_or_default();
        if repeat != "repeat" {
            let mut m = match mask {
                Some(m) => m.clone(),
                None => {
                    let Some(mut m) = Mask::new(canvas.width, canvas.height) else {
                        return;
                    };
                    m.data_mut().fill(255);
                    m
                }
            };
            for (i, pixel) in m.data_mut().iter_mut().enumerate() {
                if *pixel == 0 {
                    continue;
                }
                let mut q = Point::from_xy(
                    (i % canvas.width as usize) as f32 + 0.5,
                    (i / canvas.width as usize) as f32 + 0.5,
                );
                inv.map_point(&mut q);
                if (repeat != "repeat-x" && !(0.0..src.width() as f32).contains(&q.x))
                    || (repeat != "repeat-y" && !(0.0..src.height() as f32).contains(&q.y))
                {
                    *pixel = 0
                }
            }
            own = m;
            mask = Some(&own);
        }
        paint.shader = sk::Pattern::new(
            tile,
            sk::SpreadMode::Repeat,
            sk::FilterQuality::Nearest,
            alpha,
            tr,
        );
    } else if let Some(color) = op.color {
        paint.set_color(solid(color, alpha));
    } else if is_conic(&v["style"]) {
        let Some(pm) = conic(&v["style"], canvas.width, canvas.height, alpha) else {
            return;
        };
        tile = pm;
        paint.shader = sk::Pattern::new(
            tile.as_ref(),
            sk::SpreadMode::Pad,
            sk::FilterQuality::Nearest,
            1.,
            Transform::identity(),
        );
    } else if let Some(shader) = shader(&v["style"], alpha) {
        paint.shader = shader
    } else {
        return;
    }
    if op.kind == Kind::Stroke {
        pix.stroke_path(p, &paint, &stroke(op), Transform::identity(), mask);
    } else {
        pix.fill_path(p, &paint, op.rule, Transform::identity(), mask);
    }
}

fn stroke(op: &Op) -> sk::Stroke {
    let scale = op.matrix.sx.hypot(op.matrix.ky).clamp(0.0001, 10000.);
    let mut stroke = sk::Stroke {
        width: (op.line.width * scale).clamp(0.0001, 16384.),
        line_cap: match op.line.cap {
            1 => sk::LineCap::Round,
            2 => sk::LineCap::Square,
            _ => sk::LineCap::Butt,
        },
        line_join: match op.line.join {
            1 => sk::LineJoin::Round,
            2 => sk::LineJoin::Bevel,
            _ => sk::LineJoin::Miter,
        },
        miter_limit: op.line.miter.clamp(1., 10000.),
        ..Default::default()
    };
    if let Some(d) = op.more["dash"]
        .as_array()
        .filter(|v| !v.is_empty() && v.len() <= 256)
    {
        stroke.dash = sk::StrokeDash::new(
            d.iter().map(|x| number(x) * scale).collect(),
            number(&op.more["lineDashOffset"]) * scale,
        );
    }
    stroke
}

/// Probe the same fill rule or stroked path at a pixel centered on the query.
/// A canvas clip and paint transparency do not participate in geometry tests.
pub(super) fn hit(op: &Op) -> bool {
    let Some(p) = &op.path else {
        return false;
    };
    let at = &op.more["hit"];
    let offset = Transform::from_translate(0.5 - number(&at[0]), 0.5 - number(&at[1]));
    let Some(mut pix) = sk::Pixmap::new(1, 1) else {
        return false;
    };
    let paint = Paint {
        anti_alias: false,
        ..Default::default()
    };
    if op.kind == Kind::Stroke {
        pix.stroke_path(p, &paint, &stroke(op), offset, None)
    } else {
        pix.fill_path(p, &paint, op.rule, offset, None)
    }
    pix.data()[3] != 0
}
