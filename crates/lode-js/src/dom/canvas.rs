//! The bitmap and its origin-clean bit stay in the DOM. Only checked read
//! operations can copy pixels to script. No borrow is held across coercion.
pub(super) mod bitmap;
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

const LIMITS: ImageLimits = ImageLimits {
    max_side: 16384,
    ..ImageLimits::DEFAULT
};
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
/// colour as a canvas serializes it. A third argument is the canvas element, or null for one that is
/// not in a document: then a colour that depends on the element is returned as the one it has now.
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
    if let Some(canvas) = args.get(2)
        && let text = s.to_std_string_lossy().to_ascii_lowercase()
        && ["currentcolor", "light-dark"]
            .iter()
            .any(|w| text.contains(w))
    {
        let style = |name: &str| super::cssom::computed_text(canvas, name).unwrap_or_default();
        let current = lode_css::canvas_color(&style("color")).unwrap_or(lode_css::Color::BLACK);
        let dark = style("color-scheme") == "dark";
        let color = lode_css::canvas_color_in(&text, current, dark);
        return Ok(color.map_or(JsValue::from(false), |c| {
            JsString::from(lode_css::color_text(c)).into()
        }));
    }
    let valid = s.len() <= 1024
        && if args.get(1).is_some_and(JsValue::to_boolean) {
            lode_css::canvas_filter(&s.to_std_string_lossy(), 10.).is_some()
        } else {
            kit(ctx).color(&s).is_some()
        };
    Ok(valid.into())
}

/// `font(text, canvas)`: the serialization of a `font`, or undefined if it is none. A relative size
/// is of the font of the canvas element, if there is one.
fn font(_: &JsValue, args: &[JsValue], ctx: &mut Context) -> JsResult<JsValue> {
    let Some(text) = args.first().and_then(JsValue::as_string) else {
        return Ok(JsValue::undefined());
    };
    if text.len() > 1024 {
        return Ok(JsValue::undefined());
    }
    let text = text.to_std_string_lossy();
    let relative = |t: &str| {
        let t = t.to_ascii_lowercase();
        let units = [
            "em", "ex", "ch", "%", "ic", "cap", "lh", "larger", "smaller",
        ];
        units.iter().any(|u| t.contains(u))
    };
    if let Some(canvas) = args.get(1).filter(|v| v.is_object())
        && relative(&text)
    {
        let size = |of: &JsValue| {
            let size = super::cssom::computed_text(of, "font-size").ok()?;
            size.strip_suffix("px")?.parse::<f32>().ok()
        };
        let own = size(canvas).unwrap_or(10.);
        let (_, s) = this_element(canvas)?;
        let root = s.doc()?.document_element();
        let root = match root {
            Some(root) => size(&super::wrap(&s, root)?).unwrap_or(16.),
            None => 16.,
        };
        let font = lode_css::canvas_font_in(&text, own, root);
        return Ok(font.map_or_else(JsValue::undefined, |f| JsString::from(f.to_string()).into()));
    }
    let font = kit(ctx).font(&text);
    Ok(font.map_or_else(JsValue::undefined, |f| JsString::from(f.to_string()).into()))
}

/// What the 2D contexts of a script context share.
#[derive(Default)]
struct Kit {
    /// For the text of a canvas without a document that has fonts: a worker's.
    fonts: RefCell<Option<Arc<lode_text::FontContext>>>,
    /// The `font` of the text that was measured or drawn last.
    font: RefCell<Option<(String, Arc<lode_css::CanvasFont>)>>,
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

impl Kit {
    fn font(&self, text: &str) -> Option<Arc<lode_css::CanvasFont>> {
        let mut last = self.font.borrow_mut();
        if let Some((known, font)) = &*last
            && known == text
        {
            return Some(font.clone());
        }
        let font = Arc::new(lode_css::canvas_font(text)?);
        *last = Some((text.to_owned(), font.clone()));
        Some(font)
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

/// The pixels of an image and whether they may be read. `None` is one that has none yet: drawing it
/// does nothing. One that cannot be used at all is an error.
fn image(o: &JsValue, shared: &Rc<Shared>) -> JsResult<Option<(Arc<DecodedImage>, bool)>> {
    if let Some(obj) = o.as_object()
        && let Some(bitmap) = obj.downcast_ref::<bitmap::Bitmap>()
    {
        return bitmap
            .source()
            .map(Some)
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
        if w == 0 || h == 0 {
            return Err(invalid());
        }
        let len = size(w, h, &s)?;
        let bitmap = d.canvas(id);
        let pixels = bitmap.map_or_else(|| vec![0; len], |b| b.pixels.clone());
        let img = DecodedImage::from_premultiplied(w, h, pixels).ok_or_else(invalid)?;
        return Ok(Some((Arc::new(img), !bitmap.is_some_and(|b| b.tainted))));
    }
    // Films and the images inside an SVG have no pixels here yet.
    if d.is_element(id, "video") || d.is_element(id, "image") {
        return Ok(None);
    }
    if !d.is_element(id, "img") {
        return Err(illegal());
    }
    drop(d);
    let found = query(&s, |host, doc| host.canvas_image(doc, id))?;
    match query(&s, |host, doc| host.image_status(doc, id))? {
        Some((url, 0, 0, true)) if found.is_none() && !url.is_empty() => Err(invalid()),
        // An image without an area draws nothing.
        Some((_, w, h, true)) if w == 0 || h == 0 => Ok(None),
        _ => Ok(found),
    }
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

/// The direction of the text in the options. That of the canvas comes from its nearest `dir`
/// attribute: drawing a label must not wait for a style update.
fn rtl(v: &serde_json::Value, id: lode_dom::NodeId, s: &Shared) -> JsResult<bool> {
    let own = v["direction"].as_str().unwrap_or("");
    if own != "inherit" {
        return Ok(own == "rtl");
    }
    let d = s.doc()?;
    let given = std::iter::once(id).chain(d.ancestors(id)).find_map(|n| {
        let dir = d.element(n)?.attr("dir")?;
        let rtl = dir.eq_ignore_ascii_case("rtl");
        (rtl || dir.eq_ignore_ascii_case("ltr")).then_some(rtl)
    });
    Ok(given.unwrap_or(false))
}

/// The metrics of the text in the options, or its outline to draw with `matrix`.
fn text(
    v: &serde_json::Value,
    matrix: Option<tiny_skia::Transform>,
    (id, s): (lode_dom::NodeId, &Shared),
    ctx: &mut Context,
) -> JsResult<([f32; 7], Option<tiny_skia::Path>)> {
    if v["text"].as_str().is_some_and(|t| t.len() > 16384) {
        return Err(s.exc("QuotaExceededError", "Canvas text limit"));
    }
    let kit = kit(ctx);
    let fonts = super::fonts::context(ctx).unwrap_or_else(|| {
        let mut own = kit.fonts.borrow_mut();
        own.get_or_insert_with(|| Arc::new(lode_text::FontContext::with_bundled_fonts()))
            .clone()
    });
    let font = kit
        .font(v["font"].as_str().unwrap_or(""))
        .ok_or_else(illegal)?;
    Ok(draw::text(&fonts, &font, (v, rtl(v, id, s)?), matrix))
}

/// `measure(canvas, options)`: width, ascent, descent, the four sides of the ink and whether the
/// text goes from right to left.
fn measure(_: &JsValue, args: &[JsValue], ctx: &mut Context) -> JsResult<JsValue> {
    let (id, s) = this_element(args.first().ok_or_else(illegal)?)?;
    let v = options(args.get(1), &s)?;
    let (metrics, _) = text(&v, None, (id, &s), ctx)?;
    let mut metrics = Vec::from(metrics.map(|n| JsValue::from(f64::from(n))));
    metrics.push(rtl(&v, id, &s)?.into());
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
        op.path = text(&more, Some(matrix), (id, &s), ctx)?.1.map(Rc::new);
    }
    let source = args
        .get(18)
        .filter(|v| !v.is_undefined())
        .map(|o| image(o, &s))
        .transpose()?;
    let source = match source {
        Some(None) => return Ok(JsValue::undefined()),
        source => source.flatten(),
    };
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
        font,
        crate::event_loop::later,
    ],
};

pub(super) fn install(
    ctx: &mut Context,
    lazy: &super::lazy::Lazy,
    canvas: &JsObject,
) -> JsResult<()> {
    super::svg::install(ctx, lazy)?;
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
    super::navigation::lend(ctx, lazy.record(), "canvas", ensure)
}
