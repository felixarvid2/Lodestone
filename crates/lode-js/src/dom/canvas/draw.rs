//! Rasterize bounded Canvas commands with the same premultiplied pixel
//! convention as the image loader and the page painter.
use lode_text::{Family, FontContext, FontQuery, PathCmd};
use serde_json::Value;
use tiny_skia::{
    self as sk, FillRule, Mask, Paint, Path, PathBuilder, PixmapMut, Point, Transform,
};

pub(super) fn number(v: &Value) -> f32 {
    v.as_f64().unwrap_or(0.).clamp(-1e7, 1e7) as f32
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
fn path(v: &Value) -> Option<Path> {
    let list = v.as_array()?;
    if list.len() > 8192 {
        return None;
    }
    let mut b = PathBuilder::new();
    for a in list {
        let f = |i: usize| number(&a[i]);
        match a[0].as_u64()? {
            0 => b.move_to(f(1), f(2)),
            1 => b.line_to(f(1), f(2)),
            2 => b.quad_to(f(1), f(2), f(3), f(4)),
            3 => b.cubic_to(f(1), f(2), f(3), f(4), f(5), f(6)),
            4 => b.close(),
            _ => return None,
        }
    }
    b.finish()
}
fn color(v: &Value, alpha: f32) -> Option<sk::Color> {
    let c = lode_css::canvas_color(v.as_str()?)?;
    Some(sk::Color::from_rgba8(
        c.r,
        c.g,
        c.b,
        (alpha * f32::from(c.a)).round() as u8,
    ))
}
fn shader(v: &Value, alpha: f32) -> Option<sk::Shader<'static>> {
    if v.is_string() {
        return Some(sk::Shader::SolidColor(color(v, alpha)?));
    }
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
fn rule(v: &Value) -> FillRule {
    if v == "evenodd" {
        FillRule::EvenOdd
    } else {
        FillRule::Winding
    }
}
fn clip(width: u32, height: u32, a: &Value) -> Option<Mask> {
    let clips = a.as_array()?;
    if clips.is_empty() {
        return None;
    }
    let mut mask = Mask::new(width, height)?;
    for (i, clip) in clips.iter().take(32).enumerate() {
        let Some(p) = path(&clip[0]) else {
            mask.clear();
            return Some(mask);
        };
        if i == 0 {
            mask.fill_path(&p, rule(&clip[1]), true, Transform::identity())
        } else {
            mask.intersect_path(&p, rule(&clip[1]), true, Transform::identity())
        }
    }
    Some(mask)
}

pub(super) fn text(fonts: &FontContext, v: &Value, measure: bool) -> ([f32; 7], Option<Path>) {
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
    if measure {
        if let Some(p) = path {
            let bounds = p.compute_tight_bounds().unwrap_or_else(|| p.bounds());
            metrics[3..].copy_from_slice(&[
                bounds.left(),
                bounds.right(),
                bounds.top(),
                bounds.bottom(),
            ]);
        }
        (metrics, None)
    } else {
        (
            metrics,
            path.and_then(|p| p.transform(transform(&v["matrix"]))),
        )
    }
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
pub(super) fn paint(
    canvas: &mut lode_dom::canvas::Canvas,
    v: &Value,
    text: Option<Path>,
    source: Option<&lode_image::DecodedImage>,
) {
    let (w, h) = (canvas.width, canvas.height);
    let mut filters = Vec::new();
    if v["op"] != "clear" {
        if let Some(css) = v["filter"].as_str().filter(|s| *s != "none") {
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
        raster(canvas, v, text, source, true);
        return;
    }
    let mut layer = lode_dom::canvas::Canvas {
        width: w,
        height: h,
        pixels: vec![0; canvas.pixels.len()],
        tainted: false,
    };
    raster(&mut layer, v, text, source, false);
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
            clip(w, h, &v["clips"]).as_ref(),
        );
    }
}

fn raster(
    canvas: &mut lode_dom::canvas::Canvas,
    v: &Value,
    text: Option<Path>,
    source: Option<&lode_image::DecodedImage>,
    clipped: bool,
) {
    let mut mask = if clipped {
        clip(canvas.width, canvas.height, &v["clips"])
    } else {
        None
    };
    let tile;
    let Some(mut pix) = PixmapMut::from_bytes(&mut canvas.pixels, canvas.width, canvas.height)
    else {
        return;
    };
    let alpha = number(&v["alpha"]).clamp(0., 1.);
    let matrix = transform(&v["matrix"]);
    if let Some(src) = source.filter(|_| v["op"] == "image") {
        let args = &v["image"];
        let mut a: Vec<_> = args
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
        if sw == 0. || sh == 0. {
            return;
        }
        let Some(rect) = sk::Rect::from_xywh(dx, dy, dw, dh) else {
            return;
        };
        let crop = PathBuilder::from_rect(rect);
        if let Some(m) = mask.as_mut() {
            m.intersect_path(&crop, FillRule::Winding, false, matrix)
        } else {
            let Some(mut m) = Mask::new(canvas.width, canvas.height) else {
                return;
            };
            m.fill_path(&crop, FillRule::Winding, false, matrix);
            mask = Some(m);
        }
        let Some(src) = sk::PixmapRef::from_bytes(src.rgba(), src.width(), src.height()) else {
            return;
        };
        let tr = matrix
            .pre_translate(dx, dy)
            .pre_scale(dw / sw, dh / sh)
            .pre_translate(-sx, -sy);
        let pp = sk::PixmapPaint {
            opacity: alpha,
            ..Default::default()
        };
        pix.draw_pixmap(0, 0, src, &pp, tr, mask.as_ref());
        return;
    }
    let Some(p) = text.or_else(|| path(&v["path"])) else {
        return;
    };
    let mut paint = Paint::default();
    if v["op"] == "clear" {
        paint.blend_mode = sk::BlendMode::Clear
    } else if let Some(src) = source {
        let tr = matrix.pre_concat(transform(&v["pattern"]));
        let Some(inv) = tr.invert() else { return };
        let Some(tile) = sk::PixmapRef::from_bytes(src.rgba(), src.width(), src.height()) else {
            return;
        };
        let repeat = v["repeat"].as_str().unwrap_or_default();
        if repeat != "repeat" {
            if mask.is_none() {
                let Some(mut m) = Mask::new(canvas.width, canvas.height) else {
                    return;
                };
                m.data_mut().fill(255);
                mask = Some(m);
            }
            if let Some(m) = mask.as_mut() {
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
            }
        }
        paint.shader = sk::Pattern::new(
            tile,
            sk::SpreadMode::Repeat,
            sk::FilterQuality::Nearest,
            alpha,
            tr,
        );
    } else if v["style"]["args"].as_array().is_some_and(|a| a.len() == 3) {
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
    if v["op"] == "stroke" {
        let stroke = stroke(v, matrix);
        pix.stroke_path(&p, &paint, &stroke, Transform::identity(), mask.as_ref());
    } else {
        pix.fill_path(
            &p,
            &paint,
            rule(&v["rule"]),
            Transform::identity(),
            mask.as_ref(),
        );
    }
}

fn stroke(v: &Value, matrix: Transform) -> sk::Stroke {
    let scale = matrix.sx.hypot(matrix.ky).clamp(0.0001, 10000.);
    let mut stroke = sk::Stroke {
        width: (number(&v["lineWidth"]) * scale).clamp(0.0001, 16384.),
        line_cap: match v["lineCap"].as_str() {
            Some("square") => sk::LineCap::Square,
            Some("round") => sk::LineCap::Round,
            _ => sk::LineCap::Butt,
        },
        line_join: match v["lineJoin"].as_str() {
            Some("round") => sk::LineJoin::Round,
            Some("bevel") => sk::LineJoin::Bevel,
            _ => sk::LineJoin::Miter,
        },
        miter_limit: number(&v["miterLimit"]).clamp(1., 10000.),
        ..Default::default()
    };
    if let Some(d) = v["dash"]
        .as_array()
        .filter(|v| !v.is_empty() && v.len() <= 256)
    {
        stroke.dash = sk::StrokeDash::new(
            d.iter().map(|x| number(x) * scale).collect(),
            number(&v["lineDashOffset"]) * scale,
        );
    }

    stroke
}

/// Probe the same fill rule or stroked path at a pixel centered on the query.
/// A canvas clip and paint transparency do not participate in geometry tests.
pub(super) fn hit(v: &Value) -> bool {
    let Some(p) = path(&v["path"]) else {
        return false;
    };
    let offset = Transform::from_translate(0.5 - number(&v["hit"][0]), 0.5 - number(&v["hit"][1]));
    let Some(mut pix) = sk::Pixmap::new(1, 1) else {
        return false;
    };
    let paint = Paint {
        anti_alias: false,
        ..Default::default()
    };
    if v["op"] == "stroke" {
        pix.stroke_path(
            &p,
            &paint,
            &stroke(v, transform(&v["matrix"])),
            offset,
            None,
        )
    } else {
        pix.fill_path(&p, &paint, rule(&v["rule"]), offset, None)
    }
    pix.data()[3] != 0
}
