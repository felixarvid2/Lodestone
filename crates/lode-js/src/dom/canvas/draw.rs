//! Rasterize bounded Canvas commands with the same premultiplied pixel
//! convention as the image loader and the page painter.
use std::{borrow::Cow, rc::Rc};

use super::path::Clip;
use lode_css::{CanvasFont, FontStyle, GenericFamily};
use lode_text::{FaceStyle, Family, FontContext, FontQuery, PathCmd};
use serde_json::Value;
use tiny_skia::{
    self as sk, BlendMode, FillRule, Mask, Paint, Path, PathBuilder, PixmapMut, Point, Transform,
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
    /// `globalCompositeOperation`.
    fn blend(&self) -> BlendMode {
        use BlendMode as B;
        match self.more["op"].as_str().unwrap_or_default() {
            "source-in" => B::SourceIn,
            "source-out" => B::SourceOut,
            "source-atop" => B::SourceAtop,
            "destination-over" => B::DestinationOver,
            "destination-in" => B::DestinationIn,
            "destination-out" => B::DestinationOut,
            "destination-atop" => B::DestinationAtop,
            "lighter" => B::Plus,
            "copy" => B::Source,
            "clear" => B::Clear,
            "xor" => B::Xor,
            "multiply" => B::Multiply,
            "screen" => B::Screen,
            "overlay" => B::Overlay,
            "darken" => B::Darken,
            "lighten" => B::Lighten,
            "color-dodge" => B::ColorDodge,
            "color-burn" => B::ColorBurn,
            "hard-light" => B::HardLight,
            "soft-light" => B::SoftLight,
            "difference" => B::Difference,
            "exclusion" => B::Exclusion,
            "hue" => B::Hue,
            "saturation" => B::Saturation,
            "color" => B::Color,
            "luminosity" => B::Luminosity,
            _ => B::SourceOver,
        }
    }

    /// Whether the operation changes the canvas outside what is drawn too: what is there goes
    /// where the drawing is transparent.
    fn unbounded(&self) -> bool {
        use BlendMode as B;
        let blend = self.blend();
        [
            B::SourceIn,
            B::SourceOut,
            B::DestinationIn,
            B::DestinationAtop,
            B::Source,
            B::Clear,
        ]
        .contains(&blend)
    }

    /// Whether the command needs a surface of its own, or a conic gradient's.
    pub(super) fn needs_layer(&self) -> bool {
        let v = self.more;
        self.unbounded()
            || v["filter"].is_string()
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
/// The gradient `v` of a drawing with the matrix `tr`. `None` paints nothing.
fn shader(v: &Value, alpha: f32, tr: Transform) -> Option<sk::Shader<'static>> {
    let mut stops = vec![];
    for stop in v["stops"].as_array()?.iter().take(256) {
        stops.push(sk::GradientStop::new(
            number(&stop[0]),
            color(&stop[1], alpha)?,
        ));
    }
    let a = &v["args"];
    let p = |i: usize| Point::from_xy(number(&a[i]), number(&a[i + 1]));
    if a.as_array()?.len() == 4 {
        if p(0) == p(2) {
            return None;
        }
        sk::LinearGradient::new(p(0), p(2), stops, sk::SpreadMode::Pad, tr)
    } else {
        if p(0) == p(3) && number(&a[2]) == number(&a[5]) {
            return None;
        }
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
    style: &CanvasFont,
    (v, rtl): (&Value, bool),
    matrix: Option<Transform>,
) -> ([f32; 7], Option<Path>) {
    let size = style.size.clamp(0.1, 1024.);
    let query = FontQuery {
        family: match style.family {
            GenericFamily::Monospace => Family::Monospace,
            GenericFamily::Serif => Family::Serif,
            GenericFamily::SansSerif => Family::SansSerif,
        },
        weight: style.weight.clamp(100, 900),
        italic: style.style != FontStyle::Normal,
    };
    let face = FaceStyle {
        weight: style.weight,
        width: style.stretch,
        slant: style.style.slant(),
        synthesize_bold: true,
    };
    let font = fonts.select_styled(&query, &style.names, &face);
    let input = v["text"].as_str().unwrap_or("");
    let input = &*if input.contains(['\t', '\n', '\x0c', '\r', '\0']) {
        let spaced = input.replace(['\t', '\n', '\x0c', '\r'], " ");
        Cow::Owned(spaced.replace('\0', ""))
    } else {
        Cow::Borrowed(input)
    };
    let mut features = Vec::new();
    if v["kerning"] == "none" || (v["kerning"] == "auto" && v["render"] == "optimizeSpeed") {
        features.push((*b"kern", 0))
    }
    let caps = match v["caps"].as_str().unwrap_or("") {
        "" | "normal" if style.small_caps => "small-caps",
        caps => caps,
    };
    let tag = match caps {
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
    let run = fonts.shape_features(font, size, input, rtl, &features);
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
    // `maxWidth` makes the text narrower where it starts.
    let fit = v["fit"].as_f64().map_or(1., |k| k as f32);
    let place = Transform::from_translate(number(&v["x"]), 0.)
        .pre_scale(fit, 1.)
        .pre_translate(-number(&v["x"]), 0.)
        .pre_scale(stretch, 1.);
    let path = path.finish().and_then(|p| p.transform(place));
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

fn conic(v: &Value, (w, h): (u32, u32), alpha: f32, matrix: Transform) -> Option<sk::Pixmap> {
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
    let inv = matrix.invert()?;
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
/// The shadow that the state asks for: its colour, offset and blur.
fn shadow(v: &Value) -> Option<(lode_css::Color, f32, f32, f32)> {
    let (x, y, blur) = (number(&v["sx"]), number(&v["sy"]), number(&v["blur"]));
    let color = lode_css::canvas_color(v["shadow"].as_str()?).filter(|c| c.a != 0)?;
    (x != 0. || y != 0. || blur > 0.).then_some((color, x, y, blur))
}

/// Pixels to draw on before they go to the canvas, and where on it they belong.
struct Layer {
    left: i32,
    top: i32,
    pixels: sk::Pixmap,
}

impl Layer {
    fn new(left: i32, top: i32, w: u32, h: u32) -> Option<Layer> {
        let fits = u64::from(w) * u64::from(h) <= lode_paint::MAX_FILTER_PIXELS;
        let pixels = sk::Pixmap::new(w, h).filter(|_| fits)?;
        Some(Layer { left, top, pixels })
    }
}

/// Where on the canvas `op` may draw, moved by `x` and `y`: left, top, right and bottom.
fn reach(op: &Op, x: f32, y: f32) -> Option<[f32; 4]> {
    let mut grow = 1.;
    let bounds = if op.kind == Kind::Image {
        let area = op.source.and_then(|src| Placed::new(op, src))?;
        area.to.transform(op.matrix)?
    } else {
        if op.kind == Kind::Stroke {
            let m = op.matrix;
            let scale = m.sx.hypot(m.ky).max(m.kx.hypot(m.sy)) * 2.;
            let miter = if op.line.join == 0 {
                op.line.miter
            } else {
                1.5
            };
            grow += op.line.width * scale * miter.max(1.5);
        }
        op.path.as_ref()?.bounds()
    };
    Some([
        bounds.left() - grow + x,
        bounds.top() - grow + y,
        bounds.right() + grow + x,
        bounds.bottom() + grow + y,
    ])
}

/// Draws `op` into a layer of its own, moved by `x` and `y`. The layer has what comes within `margin`
/// pixels of the canvas, which a blur may bring there.
fn drawn(canvas: (u32, u32), op: &Op, x: f32, y: f32, margin: f32) -> Option<Layer> {
    let side = |low: f32, high: f32, size: u32| {
        let low = (low - margin).floor().max(-margin);
        let high = (high + margin).ceil().min(size as f32 + margin);
        (low < high).then_some((low as i32, (high - low) as u32))
    };
    let [left, top, right, bottom] = reach(op, x, y)?;
    let (left, w) = side(left, right, canvas.0)?;
    let (top, h) = side(top, bottom, canvas.1)?;
    let mut layer = Layer::new(left, top, w, h)?;
    let by = Transform::from_translate(x - left as f32, y - top as f32);
    let moved = Op {
        path: match &op.path {
            Some(p) => Some(Rc::new((**p).clone().transform(by)?)),
            None => None,
        },
        matrix: op.matrix.post_concat(by),
        mask: None,
        line: Line { ..op.line },
        ..*op
    };
    raster(
        &mut layer.pixels.as_mut(),
        &moved,
        None,
        BlendMode::SourceOver,
    );
    Some(layer)
}

pub(super) fn paint(canvas: &mut lode_dom::canvas::Canvas, op: &Op) {
    let v = op.more;
    let (w, h) = (canvas.width, canvas.height);
    if op.kind == Kind::Clear {
        if let Some(mut pix) = PixmapMut::from_bytes(&mut canvas.pixels, w, h) {
            raster(&mut pix, op, op.mask.as_deref(), BlendMode::Clear);
        }
        return;
    }
    let filters = v["filter"].as_str().map_or_else(Vec::new, |css| {
        lode_css::canvas_filter(css, number(&v["size"])).unwrap_or_default()
    });
    // A filter changes the drawing first, and may move it: then the layer is the whole canvas.
    let source = if filters.is_empty() {
        None
    } else {
        let whole = || {
            let mut layer = Layer::new(0, 0, w, h)?;
            raster(&mut layer.pixels.as_mut(), op, None, BlendMode::SourceOver);
            lode_paint::filter_canvas(&mut layer.pixels, &filters).then_some(layer)
        };
        let Some(layer) = whole() else { return };
        Some(layer)
    };
    if let Some((color, x, y, blur)) = shadow(v) {
        // Three box blurs reach no further than three times the deviation, which is half the blur.
        let margin = (blur * 1.5).ceil().min(512.);
        let layer = match &source {
            Some(from) => moved(from, x, y, margin),
            None => drawn((w, h), op, x, y, margin),
        };
        if let Some(mut layer) = layer {
            for pixel in layer.pixels.pixels_mut() {
                let alpha = (u32::from(pixel.alpha()) * u32::from(color.a) + 127) / 255;
                *pixel =
                    sk::ColorU8::from_rgba(color.r, color.g, color.b, alpha as u8).premultiply();
            }
            let blur = lode_css::FilterFunction::Blur(blur * 0.5);
            if margin == 0. || lode_paint::filter_canvas(&mut layer.pixels, &[blur]) {
                compose(canvas, &layer, op);
            }
        } else if op.unbounded() {
            clear(canvas, op);
        }
    }
    match source {
        Some(layer) => compose(canvas, &layer, op),
        None if op.unbounded() => match drawn((w, h), op, 0., 0., 0.) {
            Some(layer) => compose(canvas, &layer, op),
            None => clear(canvas, op),
        },
        None => {
            if let Some(mut pix) = PixmapMut::from_bytes(&mut canvas.pixels, w, h) {
                raster(&mut pix, op, op.mask.as_deref(), op.blend());
            }
        }
    }
}

/// What is in `from`, moved by `x` and `y`, with `margin` pixels around the canvas.
fn moved(from: &Layer, x: f32, y: f32, margin: f32) -> Option<Layer> {
    let (w, h) = (from.pixels.width(), from.pixels.height());
    let (edge, more) = (margin as i32, 2 * margin as u32);
    let mut layer = Layer::new(-edge, -edge, w + more, h + more)?;
    layer.pixels.draw_pixmap(
        0,
        0,
        from.pixels.as_ref(),
        &sk::PixmapPaint {
            quality: if x.fract() == 0. && y.fract() == 0. {
                sk::FilterQuality::Nearest
            } else {
                sk::FilterQuality::Bilinear
            },
            ..Default::default()
        },
        Transform::from_translate(x + margin, y + margin),
        None,
    );
    Some(layer)
}

/// An operation that changes the canvas outside of what is drawn, with nothing drawn.
fn clear(canvas: &mut lode_dom::canvas::Canvas, op: &Op) {
    if let Some(nothing) = Layer::new(0, 0, 1, 1) {
        compose(canvas, &nothing, op);
    }
}

/// Puts a layer on the canvas, with the operation and the clip of `op`.
fn compose(canvas: &mut lode_dom::canvas::Canvas, layer: &Layer, op: &Op) {
    let (w, h) = (canvas.width, canvas.height);
    let whole = (layer.left, layer.top) == (0, 0)
        && (layer.pixels.width(), layer.pixels.height()) == (w, h);
    let grown;
    let layer = if op.unbounded() && !whole {
        // The operation is for each pixel of the canvas.
        let Some(mut all) = Layer::new(0, 0, w, h) else {
            return;
        };
        all.pixels.draw_pixmap(
            layer.left,
            layer.top,
            layer.pixels.as_ref(),
            &sk::PixmapPaint::default(),
            Transform::identity(),
            None,
        );
        grown = all;
        &grown
    } else {
        layer
    };
    // A mask thins the source out, which is not what a clip means for an operation that also
    // changes what the source leaves transparent: then the clip chooses between before and after.
    let mask = op.mask.as_deref();
    let before = mask
        .filter(|_| op.unbounded())
        .map(|m| (m, canvas.pixels.clone()));
    if let Some(mut dest) = PixmapMut::from_bytes(&mut canvas.pixels, w, h) {
        dest.draw_pixmap(
            layer.left,
            layer.top,
            layer.pixels.as_ref(),
            &sk::PixmapPaint {
                blend_mode: op.blend(),
                ..Default::default()
            },
            Transform::identity(),
            mask.filter(|_| before.is_none()),
        );
    }
    if let Some((mask, before)) = before {
        let pixels = canvas
            .pixels
            .chunks_exact_mut(4)
            .zip(before.chunks_exact(4));
        for ((after, before), &m) in pixels.zip(mask.data()) {
            for (a, b) in after.iter_mut().zip(before) {
                let sum = u32::from(*a) * u32::from(m) + u32::from(*b) * u32::from(255 - m);
                *a = ((sum + 127) / 255) as u8;
            }
        }
    }
}

/// Whether pixels drawn with `t` fall on pixels.
fn is_whole(t: &Transform) -> bool {
    t.sx == 1. && t.sy == 1. && t.kx == 0. && t.ky == 0. && t.tx.fract() == 0. && t.ty.fract() == 0.
}

/// The pixels `part` of an image, halved as long as `t` draws them at half their size or less:
/// reading four pixels for each that is drawn would skip most of the others. Returns them with
/// the transform that draws them where `t` draws the image.
fn reduced(src: sk::PixmapRef, part: sk::Rect, t: Transform) -> Option<(sk::Pixmap, Transform)> {
    let (left, top) = (part.left().floor(), part.top().floor());
    let mut w = (part.right().ceil() - left) as usize;
    let mut h = (part.bottom().ceil() - top) as usize;
    let stride = src.width() as usize;
    let mut data = Vec::with_capacity(w * h * 4);
    for y in 0..h {
        let start = ((top as usize + y) * stride + left as usize) * 4;
        data.extend_from_slice(src.data().get(start..start + w * 4)?);
    }
    let mut t = t.pre_translate(left, top);
    while w > 1 && t.sx.hypot(t.ky) <= 0.5 {
        let half = w.div_ceil(2);
        let mut next = Vec::with_capacity(half * h * 4);
        for row in data.chunks_exact(w * 4) {
            for pair in row.chunks(8) {
                for c in 0..4 {
                    let (a, b) = (pair[c], pair.get(4 + c).copied().unwrap_or(pair[c]));
                    next.push((u16::from(a) + u16::from(b)).div_ceil(2) as u8);
                }
            }
        }
        (data, w, t) = (next, half, t.pre_scale(2., 1.));
    }
    while h > 1 && t.kx.hypot(t.sy) <= 0.5 {
        let half = h.div_ceil(2);
        let mut next = Vec::with_capacity(w * half * 4);
        for rows in data.chunks(w * 8) {
            let (a, b) = rows.split_at(w * 4);
            let b = if b.is_empty() { a } else { b };
            let sums = a.iter().zip(b).map(|(a, b)| u16::from(*a) + u16::from(*b));
            next.extend(sums.map(|s| (s / 2) as u8));
        }
        (data, h, t) = (next, half, t.pre_scale(1., 2.));
    }
    let size = sk::IntSize::from_wh(w as u32, h as u32)?;
    Some((sk::Pixmap::from_vec(data, size)?, t))
}

/// The part of an image that a command draws, and where it goes before the matrix.
struct Placed {
    from: [f32; 4],
    to: sk::Rect,
}

impl Placed {
    /// `None` draws nothing.
    fn new(op: &Op, src: &lode_image::DecodedImage) -> Option<Placed> {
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
        let [mut sx, mut sy, sw, sh, dx, dy, dw, dh] = a[..] else {
            return None;
        };
        if sw == 0. || sh == 0. || dw == 0. || dh == 0. {
            return None;
        }
        // A negative size names the same area from its other corner and turns nothing around.
        (sx, sy) = (sx.min(sx + sw), sy.min(sy + sh));
        Some(Placed {
            from: [sx, sy, sw.abs(), sh.abs()],
            to: sk::Rect::from_ltrb(
                dx.min(dx + dw),
                dy.min(dy + dh),
                dx.max(dx + dw),
                dy.max(dy + dh),
            )?,
        })
    }
}

/// Draws the part of an image that the command names.
fn image(
    pix: &mut PixmapMut,
    op: &Op,
    src: &lode_image::DecodedImage,
    mask: Option<&Mask>,
    blend_mode: BlendMode,
) {
    let Some(Placed {
        from: [sx, sy, sw, sh],
        to,
    }) = Placed::new(op, src)
    else {
        return;
    };
    // The named part, in the image's own pixels, and no more than there are.
    let part = sk::Rect::from_ltrb(
        sx.max(0.),
        sy.max(0.),
        (sx + sw).min(src.width() as f32),
        (sy + sh).min(src.height() as f32),
    );
    let (Some(part), Some(pixels)) = (
        part,
        sk::PixmapRef::from_bytes(src.rgba(), src.width(), src.height()),
    ) else {
        return;
    };
    let tr = op
        .matrix
        .pre_translate(to.left(), to.top())
        .pre_scale(to.width() / sw, to.height() / sh)
        .pre_translate(-sx, -sy);
    let smooth = op.more["sharp"] != true && !is_whole(&tr);
    let small = if smooth {
        let Some(small) = reduced(pixels, part, tr) else {
            return;
        };
        Some(small)
    } else {
        None
    };
    let (pixels, quality, local) = match &small {
        // The shader is in the coordinates of the image, which the rectangle is in.
        Some((small, t)) => {
            let Some(back) = tr.invert() else { return };
            (
                small.as_ref(),
                sk::FilterQuality::Bilinear,
                back.pre_concat(*t),
            )
        }
        None => (pixels, sk::FilterQuality::Nearest, Transform::identity()),
    };
    let paint = Paint {
        shader: sk::Pattern::new(pixels, sk::SpreadMode::Pad, quality, op.alpha, local),
        anti_alias: smooth,
        blend_mode,
        ..Default::default()
    };
    pix.fill_rect(part, &paint, tr, mask);
}

fn raster(pix: &mut PixmapMut, op: &Op, mask: Option<&Mask>, blend_mode: BlendMode) {
    let v = op.more;
    let (tile, own);
    let mut mask = mask;
    let (width, height) = (pix.width(), pix.height());
    let (alpha, matrix) = (op.alpha, op.matrix);
    if op.kind == Kind::Image {
        if let Some(src) = op.source {
            image(pix, op, src, mask, blend_mode);
        }
        return;
    }
    let Some(p) = &op.path else {
        return;
    };
    let mut paint = Paint {
        blend_mode,
        ..Default::default()
    };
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
                    let Some(mut m) = Mask::new(width, height) else {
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
                    (i % width as usize) as f32 + 0.5,
                    (i / width as usize) as f32 + 0.5,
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
            if v["sharp"] == true || is_whole(&tr) {
                sk::FilterQuality::Nearest
            } else {
                sk::FilterQuality::Bilinear
            },
            alpha,
            tr,
        );
    } else if let Some(color) = op.color {
        paint.set_color(solid(color, alpha));
    } else if is_conic(&v["style"]) {
        let Some(pm) = conic(&v["style"], (width, height), alpha, matrix) else {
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
    } else if let Some(shader) = shader(&v["style"], alpha, matrix) {
        paint.shader = shader
    } else {
        return;
    }
    if op.kind != Kind::Stroke {
        pix.fill_path(p, &paint, op.rule, Transform::identity(), mask);
        return;
    }
    let Some(p) = lines(p) else { return };
    if even(&matrix) {
        pix.stroke_path(&p, &paint, &stroke(op), Transform::identity(), mask);
    } else if let Some(area) = outline(&p, op) {
        pix.fill_path(
            &area,
            &paint,
            FillRule::Winding,
            Transform::identity(),
            mask,
        );
    }
}

/// Whether `m` keeps the shape of a pen: it only moves, turns, mirrors and scales it.
fn even(m: &Transform) -> bool {
    let near = |a: f32, b: f32| (a - b).abs() <= 1e-4 * (a.abs() + b.abs()).max(1e-6);
    (near(m.sx, m.sy) && near(m.kx, -m.ky)) || (near(m.sx, -m.sy) && near(m.kx, m.ky))
}

/// `path` without what a stroke leaves out: lines and curves that go nowhere, and subpaths without a
/// line.
fn lines(path: &Rc<Path>) -> Option<Rc<Path>> {
    use sk::PathSegment as P;
    let empty = |at: Point, s: &P| match s {
        P::LineTo(p) => *p == at,
        P::QuadTo(p, q) => *p == at && *q == at,
        P::CubicTo(p, q, r) => *p == at && *q == at && *r == at,
        P::MoveTo(_) | P::Close => false,
    };
    let end = |s: &P| match s {
        P::MoveTo(p) | P::LineTo(p) | P::QuadTo(_, p) | P::CubicTo(_, _, p) => Some(*p),
        P::Close => None,
    };
    let (mut first, mut at, mut any, mut clean) = (Point::zero(), Point::zero(), true, true);
    for s in path.segments() {
        match s {
            P::MoveTo(_) | P::Close => {
                clean &= any;
                any = s == P::Close;
            }
            _ if empty(at, &s) => clean = false,
            _ => any = true,
        }
        if let P::MoveTo(p) = s {
            first = p;
        }
        at = end(&s).unwrap_or(first);
    }
    if clean && any {
        return Some(path.clone());
    }
    let mut out = PathBuilder::new();
    (first, at, any) = (Point::zero(), Point::zero(), false);
    for s in path.segments() {
        match s {
            P::MoveTo(p) => (first, any) = (p, false),
            P::Close => {
                if any {
                    out.close();
                }
                any = false;
            }
            _ if empty(at, &s) => {}
            _ => {
                if !any {
                    out.move_to(at.x, at.y);
                    any = true;
                }
                match s {
                    P::LineTo(p) => out.line_to(p.x, p.y),
                    P::QuadTo(p, q) => out.quad_to(p.x, p.y, q.x, q.y),
                    P::CubicTo(p, q, r) => out.cubic_to(p.x, p.y, q.x, q.y, r.x, r.y),
                    P::MoveTo(_) | P::Close => {}
                }
            }
        }
        at = end(&s).unwrap_or(first);
    }
    out.finish().map(Rc::new)
}

/// The area that a stroke of `path` covers. The pen has its shape before the matrix.
fn outline(path: &Path, op: &Op) -> Option<Path> {
    let back = op.matrix.invert()?;
    let m = op.matrix;
    let scale = m.sx.hypot(m.ky).max(m.kx.hypot(m.sy)).clamp(0.0001, 10000.);
    let mut stroke = pen(op, 1.);
    let mut path = path.clone().transform(back)?;
    if let Some(dash) = stroke.dash.take() {
        path = path.dash(&dash, scale)?;
    }
    path.stroke(&stroke, scale)?.transform(op.matrix)
}

fn stroke(op: &Op) -> sk::Stroke {
    pen(op, op.matrix.sx.hypot(op.matrix.ky).clamp(0.0001, 10000.))
}

fn pen(op: &Op, scale: f32) -> sk::Stroke {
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

/// Whether a point is inside of the path or its stroke, or on its edge. The clip and what the paint
/// lets through do not matter.
pub(super) fn hit(op: &Op) -> bool {
    let Some(path) = &op.path else {
        return false;
    };
    let at = &op.more["hit"];
    let at = Point::from_xy(number(&at[0]), number(&at[1]));
    let m = op.matrix;
    if m.sx * m.sy == m.kx * m.ky {
        return false;
    }
    if op.kind != Kind::Stroke {
        return inside(path, op.rule, at);
    }
    lines(path)
        .and_then(|p| outline(&p, op))
        .is_some_and(|area| inside(&area, FillRule::Winding, at))
}

fn inside(path: &Path, rule: FillRule, at: Point) -> bool {
    use sk::PathSegment as P;
    /// How close to an edge is on it.
    const NEAR: f64 = 1e-3;
    let (px, py) = (f64::from(at.x), f64::from(at.y));
    let point = |p: Point| [f64::from(p.x), f64::from(p.y)];
    let (mut winding, mut edge) = (0i32, false);
    let mut line = |a: [f64; 2], b: [f64; 2]| {
        let (dx, dy) = (b[0] - a[0], b[1] - a[1]);
        let long = dx * dx + dy * dy;
        let t = ((px - a[0]) * dx + (py - a[1]) * dy) / long;
        let t = if long == 0. { 0. } else { t.clamp(0., 1.) };
        edge |= (a[0] + t * dx - px).hypot(a[1] + t * dy - py) <= NEAR;
        let side = dx * (py - a[1]) - dy * (px - a[0]);
        if a[1] <= py && b[1] > py && side > 0. {
            winding += 1;
        } else if a[1] > py && b[1] <= py && side < 0. {
            winding -= 1;
        }
    };
    let (mut first, mut from) = ([0.; 2], [0.; 2]);
    for segment in path.segments() {
        let to = match segment {
            P::MoveTo(p) => {
                line(from, first);
                first = point(p);
                first
            }
            P::LineTo(p) => {
                line(from, point(p));
                point(p)
            }
            P::QuadTo(..) | P::CubicTo(..) => {
                let curve = match segment {
                    P::QuadTo(p, q) => {
                        let (p, q) = (point(p), point(q));
                        let third = |a: f64, b: f64| a + (b - a) * 2. / 3.;
                        [
                            from,
                            std::array::from_fn(|i| third(from[i], p[i])),
                            std::array::from_fn(|i| third(q[i], p[i])),
                            q,
                        ]
                    }
                    P::CubicTo(p, q, r) => [from, point(p), point(q), point(r)],
                    _ => [from; 4],
                };
                let size = curve
                    .windows(2)
                    .map(|w| (w[1][0] - w[0][0]).hypot(w[1][1] - w[0][1]))
                    .sum::<f64>();
                let steps = (size.sqrt() * 4.).ceil().clamp(4., 256.) as u32;
                let mut last = from;
                for i in 1..=steps {
                    let t = f64::from(i) / f64::from(steps);
                    let u = 1. - t;
                    let next = std::array::from_fn(|k| {
                        u * u * u * curve[0][k]
                            + 3. * u * u * t * curve[1][k]
                            + 3. * u * t * t * curve[2][k]
                            + t * t * t * curve[3][k]
                    });
                    line(last, next);
                    last = next;
                }
                curve[3]
            }
            P::Close => {
                line(from, first);
                first
            }
        };
        from = to;
    }
    line(from, first);
    edge || match rule {
        FillRule::Winding => winding != 0,
        FillRule::EvenOdd => winding % 2 != 0,
    }
}
