//! The bitmap and its origin-clean bit stay in the DOM. Only checked read
//! operations can copy pixels to script. No borrow is held across coercion.
mod bitmap;
mod draw;
mod path;
use super::{Shared, cssom::query, illegal, this_element};
use base64::{Engine, prelude::BASE64_STANDARD};
use boa_engine::{
    Context, JsObject, JsResult, JsString, JsValue,
    object::builtins::{JsArray, JsArrayBuffer, JsTypedArray, JsUint8ClampedArray},
};
use lode_image::{DecodedImage, ImageLimits};
use std::{
    cell::{Cell, RefCell},
    rc::Rc,
    sync::Arc,
};

const LIMITS: ImageLimits = ImageLimits::DEFAULT;
fn size(w: u32, h: u32, s: &Shared) -> JsResult<usize> {
    let area = u64::from(w) * u64::from(h);
    if area > LIMITS.max_pixels || w > LIMITS.max_side || h > LIMITS.max_side {
        return Err(s.exc("QuotaExceededError", "Canvas area limit"));
    }
    Ok(area as usize * 4)
}
fn meta(_: &JsValue, args: &[JsValue], ctx: &mut Context) -> JsResult<JsValue> {
    let (id, s) = this_element(args.first().ok_or_else(illegal)?)?;
    let d = s.doc()?;
    if !d.is_element(id, "canvas") {
        return Err(illegal());
    }
    let (w, h) = d.canvas_size(id);
    let epoch = d.canvas_epoch(id);
    drop(d);
    Ok(JsArray::from_iter([w.into(), h.into(), epoch.into()], ctx).into())
}

/// `epoch(canvas)`: how often the bitmap has been reset.
fn epoch(_: &JsValue, args: &[JsValue], _: &mut Context) -> JsResult<JsValue> {
    let (id, s) = this_element(args.first().ok_or_else(illegal)?)?;
    let epoch = s.doc()?.canvas_epoch(id);
    Ok(epoch.into())
}

/// Whether the first argument is a colour (or, with `true`, a filter list). With `"text"`, the
/// colour as a canvas serializes it.
fn valid(_: &JsValue, args: &[JsValue], ctx: &mut Context) -> JsResult<JsValue> {
    let Some(s) = args.first().and_then(JsValue::as_string) else {
        return Ok(false.into());
    };
    if args.get(1).is_some_and(JsValue::is_string) {
        let Some(c) = kit(ctx).color(&s) else {
            return Ok(s.into());
        };
        return Ok(JsString::from(if c.a == 255 {
            format!("#{:02x}{:02x}{:02x}", c.r, c.g, c.b)
        } else {
            lode_css::color_text(c)
        })
        .into());
    }
    let valid = s.len() <= 1024
        && if args.get(1).is_some_and(JsValue::to_boolean) {
            lode_css::canvas_filter(&s.to_std_string_lossy(), 10.).is_some()
        } else {
            kit(ctx).color(&s).is_some()
        };
    Ok(valid.into())
}

/// What the 2D contexts of a script context share.
#[derive(Default)]
struct Kit {
    fonts: RefCell<Option<lode_text::FontContext>>,
    /// The colours that were parsed last: a chart draws a series in one, with
    /// others for its lines and labels.
    colors: RefCell<Vec<(JsString, Option<lode_css::Color>)>>,
    mask: RefCell<Option<draw::LastMask>>,
    /// What the paths and clips hold together, see `path.rs`.
    used: Rc<Cell<usize>>,
}

impl Kit {
    fn color(&self, text: &JsString) -> Option<lode_css::Color> {
        const KEPT: usize = 8;
        let mut last = self.colors.borrow_mut();
        if let Some(at) = last.iter().position(|(known, _)| known == text) {
            let color = last[at].1;
            last[..=at].rotate_right(1);
            return color;
        }
        let color = lode_css::canvas_color(&text.to_std_string_lossy());
        last.truncate(KEPT - 1);
        last.insert(0, (text.clone(), color));
        color
    }
}

struct SharedKit(Rc<Kit>);

fn kit(ctx: &mut Context) -> Rc<Kit> {
    if let Some(kit) = ctx.get_data::<SharedKit>() {
        return kit.0.clone();
    }
    let kit = Rc::new(Kit::default());
    ctx.insert_data(SharedKit(kit.clone()));
    kit
}

fn image(o: &JsValue, shared: &Rc<Shared>) -> JsResult<(Arc<DecodedImage>, bool)> {
    if let Some(obj) = o.as_object()
        && let Some(bitmap) = obj.downcast_ref::<bitmap::Bitmap>()
    {
        return bitmap
            .source()
            .ok_or_else(|| shared.exc("InvalidStateError", "Closed ImageBitmap"));
    }
    let (id, s) = this_element(o)?;
    if !Rc::ptr_eq(shared, &s) {
        return Err(illegal());
    }
    let invalid = || s.exc("InvalidStateError", "Image unavailable");
    let d = s.doc()?;
    if d.is_element(id, "canvas") {
        let (w, h) = d.canvas_size(id);
        let len = size(w, h, &s)?;
        let bitmap = d.canvas(id);
        let pixels = bitmap.map_or_else(|| vec![0; len], |b| b.pixels.clone());
        let img = DecodedImage::from_premultiplied(w, h, pixels).ok_or_else(invalid)?;
        return Ok((Arc::new(img), !bitmap.is_some_and(|b| b.tainted)));
    }
    if !d.is_element(id, "img") {
        return Err(illegal());
    }
    drop(d);
    query(&s, |host, doc| host.canvas_image(doc, id))?.ok_or_else(invalid)
}

/// The options of a draw command that most have none of, as JSON.
fn options(v: Option<&JsValue>, s: &Shared) -> JsResult<serde_json::Value> {
    let Some(json) = v.and_then(JsValue::as_string) else {
        return Ok(serde_json::Value::Null);
    };
    if json.len() > 1048576 {
        return Err(s.exc("QuotaExceededError", "Canvas command limit"));
    }
    serde_json::from_str(&json.to_std_string_lossy()).map_err(|_| illegal())
}

/// The metrics of the text in the options, or its outline to draw with `matrix`.
fn text(
    v: &serde_json::Value,
    matrix: Option<tiny_skia::Transform>,
    s: &Shared,
    ctx: &mut Context,
) -> JsResult<([f32; 7], Option<tiny_skia::Path>)> {
    if v["text"].as_str().is_some_and(|t| t.len() > 16384) {
        return Err(s.exc("QuotaExceededError", "Canvas text limit"));
    }
    let kit = kit(ctx);
    let mut fonts = kit.fonts.borrow_mut();
    let fonts = fonts.get_or_insert_with(lode_text::FontContext::with_bundled_fonts);
    Ok(draw::text(fonts, v, matrix))
}

/// `measure(canvas, options)`: width, ascent, descent and the four sides of the ink.
fn measure(_: &JsValue, args: &[JsValue], ctx: &mut Context) -> JsResult<JsValue> {
    let (_, s) = this_element(args.first().ok_or_else(illegal)?)?;
    let v = options(args.get(1), &s)?;
    let (metrics, _) = text(&v, None, &s, ctx)?;
    let metrics = metrics.map(|n| JsValue::from(f64::from(n)));
    Ok(JsArray::from_iter(metrics, ctx).into())
}

/// `paint(canvas, op, path, evenodd, clip, colour, alpha, ...matrix, lineWidth, lineCap,
/// lineJoin, miterLimit, options, source)`. `op` is 0 to fill, 1 to stroke, 2 to clear and 3 to
/// draw the image `source`. The options are JSON text, if the command has any: a gradient, a
/// pattern, dashes, text, shadows and filters. With `hit` it only tells whether the point is
/// inside what would be drawn.
fn paint(_: &JsValue, args: &[JsValue], ctx: &mut Context) -> JsResult<JsValue> {
    let (id, s) = this_element(args.first().ok_or_else(illegal)?)?;
    let n = |i: usize| draw::clamped(path::number(args, i));
    let more = options(args.get(17), &s)?;
    let [a, b, c, d, e, f] = path::matrix(args, 7).map(draw::clamped);
    let matrix = tiny_skia::Transform::from_row(a, b, c, d, e, f);
    let mut op = draw::Op {
        kind: match path::number(args, 1) as u8 {
            0 => draw::Kind::Fill,
            1 => draw::Kind::Stroke,
            2 => draw::Kind::Clear,
            _ => draw::Kind::Image,
        },
        path: args.get(2).and_then(path::built),
        rule: path::rule(args.get(3)),
        mask: None,
        color: None,
        alpha: n(6).clamp(0., 1.),
        matrix,
        line: draw::Line {
            width: n(13),
            cap: n(14) as u8,
            join: n(15) as u8,
            miter: n(16),
        },
        more: &more,
        source: None,
    };
    if more["hit"].is_array() {
        return Ok(draw::hit(&op).into());
    }
    if more["text"].is_string() {
        op.path = text(&more, Some(matrix), &s, ctx)?.1.map(Rc::new);
    }
    let source = args
        .get(18)
        .filter(|v| !v.is_undefined())
        .map(|o| image(o, &s))
        .transpose()?;
    let kit = kit(ctx);
    if let Some(text) = args.get(5).and_then(JsValue::as_string) {
        op.color = kit.color(&text);
    }
    let mut d = s.doc_mut()?;
    if !d.is_element(id, "canvas") {
        return Err(illegal());
    }
    let (w, h) = d.canvas_size(id);
    if w == 0 || h == 0 {
        return Ok(JsValue::undefined());
    }
    if op.needs_layer() && u64::from(w) * u64::from(h) > lode_paint::MAX_FILTER_PIXELS {
        return Err(s.exc("QuotaExceededError", "Canvas effect limit"));
    }
    let bitmap = d
        .draw_canvas(id, LIMITS.max_side, LIMITS.max_pixels)
        .ok_or_else(|| s.exc("QuotaExceededError", "Canvas backing store limit"))?;
    if let Some((_, false)) = &source {
        bitmap.tainted = true
    }
    op.source = source.as_ref().map(|p| p.0.as_ref());
    if let Some(clip) = args.get(4).and_then(path::clip_of) {
        op.mask = draw::mask(&mut kit.mask.borrow_mut(), w, h, clip);
    }
    draw::paint(bitmap, &op);
    Ok(JsValue::undefined())
}

fn pixels(_: &JsValue, args: &[JsValue], ctx: &mut Context) -> JsResult<JsValue> {
    let (id, s) = this_element(args.first().ok_or_else(illegal)?)?;
    let d = s.doc()?;
    if !d.is_element(id, "canvas") {
        return Err(illegal());
    }
    let n = |i: usize| args.get(i).and_then(JsValue::as_number).unwrap_or_default() as i32;
    let (w, h) = d.canvas_size(id);
    let blob = args.len() == 2;
    let png = args.len() == 1 || blob;
    let (x, y, ow, oh) = if png {
        (0, 0, w, h)
    } else {
        (n(1), n(2), n(3) as u32, n(4) as u32)
    };
    if png && (w == 0 || h == 0) {
        return Ok(if blob {
            JsValue::null()
        } else {
            JsString::from("data:,").into()
        });
    }
    let len = size(ow, oh, &s)?;
    if let Some(value) = args.get(5) {
        drop(d);
        let a = JsTypedArray::from_object(value.as_object().ok_or_else(illegal)?)?;
        if a.byte_length(ctx)? != len {
            return Err(illegal());
        }
        let buf = JsArrayBuffer::from_object(a.buffer(ctx)?.as_object().ok_or_else(illegal)?)?;
        let offset = a.byte_offset(ctx)?;
        let bytes = buf.read(offset, len, ctx).ok_or_else(illegal)?;
        let b = bytes.as_slice();
        if w == 0 || h == 0 {
            return Ok(JsValue::undefined());
        }
        let mut doc = s.doc_mut()?;
        let canvas = doc
            .draw_canvas(id, LIMITS.max_side, LIMITS.max_pixels)
            .ok_or_else(|| s.exc("QuotaExceededError", "Canvas limit"))?;
        let (left, top, right, bottom) = if args.len() >= 10 {
            (n(6) as u32, n(7) as u32, n(8) as u32, n(9) as u32)
        } else {
            (0, 0, ow, oh)
        };
        for row in top..bottom.min(oh) {
            for col in left..right.min(ow) {
                let i = (row * ow + col) as usize;
                if let Some(at) = index(i, ow, x, y, w, h) {
                    let p = &b[i * 4..][..4];
                    for j in 0..3 {
                        canvas.pixels[at + j] =
                            ((u16::from(p[j]) * u16::from(p[3]) + 127) / 255) as u8
                    }
                    canvas.pixels[at + 3] = p[3];
                }
            }
        }
        return Ok(JsValue::undefined());
    }
    let src = d.canvas(id);
    if src.is_some_and(|b| b.tainted) {
        return Err(s.exc("SecurityError", "Canvas is not origin-clean"));
    }
    let mut bytes = vec![0; len];
    if let Some(b) = src {
        for (i, p) in bytes.chunks_exact_mut(4).enumerate() {
            if let Some(at) = index(i, ow, x, y, w, h) {
                let q = &b.pixels[at..at + 4];
                let a = u32::from(q[3]);
                for j in 0..3 {
                    p[j] = (u32::from(q[j]) * 255 + a / 2)
                        .checked_div(a)
                        .unwrap_or_default()
                        .min(255) as u8;
                }
                p[3] = q[3];
            }
        }
    }
    drop(d);
    if png {
        let data = lode_paint::encode_png_rgba(w, h, &bytes);
        if blob {
            if data.len() > 16 << 20 {
                return Ok(JsValue::null());
            }
            return Ok(boa_engine::object::builtins::JsUint8Array::from_iter(data, ctx)?.into());
        }
        return Ok(JsString::from(format!(
            "data:image/png;base64,{}",
            BASE64_STANDARD.encode(data)
        ))
        .into());
    }
    let buf = JsArrayBuffer::from_bytes(&bytes, ctx)?;
    Ok(JsUint8ClampedArray::from_array_buffer(buf, ctx)?.into())
}
fn index(i: usize, stride: u32, x: i32, y: i32, w: u32, h: u32) -> Option<usize> {
    let px = x.saturating_add((i as u32 % stride) as i32) as u32;
    let py = y.saturating_add((i as u32 / stride) as i32) as u32;
    (px < w && py < h).then(|| (py as usize * w as usize + px as usize) * 4)
}

fn owner_svg(_: &JsValue, args: &[JsValue], _: &mut Context) -> JsResult<JsValue> {
    let (id, s) = this_element(args.first().ok_or_else(illegal)?)?;
    let owner = {
        let doc = s.doc()?;
        doc.ancestors(id).find(|&node| {
            doc.is_element(node, "svg")
                && doc
                    .element(node)
                    .is_some_and(|el| el.namespace == lode_dom::Namespace::Svg)
        })
    };
    match owner {
        Some(node) => super::wrap(&s, node),
        None => Ok(JsValue::null()),
    }
}

fn bbox(_: &JsValue, args: &[JsValue], ctx: &mut Context) -> JsResult<JsValue> {
    let (id, s) = this_element(args.first().ok_or_else(illegal)?)?;
    let doc = s.doc()?;
    if !doc
        .element(id)
        .is_some_and(|e| e.namespace == lode_dom::Namespace::Svg)
    {
        return Err(illegal());
    }
    // A shape has its box in its attributes, unless they depend on the viewport.
    let own = doc.element(id).is_some_and(|e| {
        let shape = "rect circle ellipse line polyline polygon path";
        shape.split(' ').any(|s| s == e.name) && !e.attrs.iter().any(|a| a.value.contains('%'))
    });
    let shape = |doc: &lode_dom::Document| {
        let mut budget = 65536;
        lode_svg::inline::source(doc, id, true, &mut budget)
            .and_then(|xml| lode_svg::shape_bounds(&xml, (300., 150.)))
    };
    let bounds = if own {
        shape(&doc)
    } else {
        drop(doc);
        super::cssom::query(&s, |host, doc| {
            Ok(host.shape_box(doc, id)?.or_else(|| shape(doc)))
        })?
    }
    .unwrap_or_default();
    Ok(JsArray::from_iter(bounds.map(|v| JsValue::from(f64::from(v))), ctx).into())
}

/// `getTotalLength()` of a shape, or with a distance the point there as `[x, y]`.
fn outline(_: &JsValue, args: &[JsValue], ctx: &mut Context) -> JsResult<JsValue> {
    let (id, s) = this_element(args.first().ok_or_else(illegal)?)?;
    let outline = {
        let mut budget = 65536;
        lode_svg::inline::source(&*s.doc()?, id, true, &mut budget)
            .and_then(|xml| lode_svg::bounds::Outline::of(&xml, (300., 150.)))
    };
    let Some(distance) = args.get(1).and_then(JsValue::as_number) else {
        return Ok(f64::from(outline.map_or(0., |o| o.length())).into());
    };
    let (x, y) = outline
        .and_then(|o| o.point(distance as f32))
        .unwrap_or_default();
    Ok(JsArray::from_iter([x, y].map(|v| JsValue::from(f64::from(v))), ctx).into())
}

/// Installed lazily (see `lazy.rs`): nothing else reads these names while it installs, and Rust
/// never calls into the binding.
pub(super) static BINDING: super::lazy::Binding = super::lazy::Binding {
    source: include_str!("canvas.js"),
    hooks: &[
        meta,
        epoch,
        valid,
        paint,
        measure,
        pixels,
        bitmap::create,
        path::create,
        path::step,
        path::append,
        path::svg,
        path::clip,
    ],
};

pub(super) fn install(
    ctx: &mut Context,
    lazy: &super::lazy::Lazy,
    canvas: &JsObject,
) -> JsResult<()> {
    super::platform::factory(
        ctx,
        include_str!("svg.js"),
        &[bbox, super::reflection::receiver, owner_svg, outline],
    )?;
    bitmap::install(ctx);
    let global = ctx.global_object();
    let ensure = lazy.defer(
        ctx,
        &BINDING,
        &[
            (canvas, "transferControlToOffscreen", super::lazy::METHOD),
            (canvas, "width", super::lazy::HIDDEN),
            (canvas, "height", super::lazy::HIDDEN),
            (&global, "OffscreenCanvas", super::lazy::HIDDEN),
            (
                &global,
                "OffscreenCanvasRenderingContext2D",
                super::lazy::HIDDEN,
            ),
            (canvas, "getContext", super::lazy::METHOD),
            (canvas, "toDataURL", super::lazy::METHOD),
            (canvas, "toBlob", super::lazy::METHOD),
            (&global, "CanvasRenderingContext2D", super::lazy::HIDDEN),
            (&global, "ImageData", super::lazy::HIDDEN),
            (&global, "CanvasGradient", super::lazy::HIDDEN),
            (&global, "Path2D", super::lazy::HIDDEN),
            (&global, "CanvasPattern", super::lazy::HIDDEN),
            (&global, "ImageBitmap", super::lazy::HIDDEN),
            (&global, "createImageBitmap", super::lazy::HIDDEN),
            (&global, "TextMetrics", super::lazy::HIDDEN),
        ],
    )?;
    super::navigation::clone_images(ctx, lazy.record(), ensure)
}
