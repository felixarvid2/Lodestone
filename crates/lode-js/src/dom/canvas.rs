//! The bitmap and its origin-clean bit stay in the DOM. Only checked read
//! operations can copy pixels to script. No borrow is held across coercion.
mod bitmap;
mod draw;
use super::{Shared, cssom::query, illegal, this_element};
use base64::{Engine, prelude::BASE64_STANDARD};
use boa_engine::{
    Context, JsObject, JsResult, JsString, JsValue,
    object::builtins::{JsArray, JsArrayBuffer, JsTypedArray, JsUint8ClampedArray},
};
use lode_image::{DecodedImage, ImageLimits};
use std::{rc::Rc, sync::Arc};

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

fn valid(_: &JsValue, args: &[JsValue], _: &mut Context) -> JsResult<JsValue> {
    Ok(args
        .first()
        .and_then(JsValue::as_string)
        .is_some_and(|s| {
            s.len() <= 1024
                && if args.get(1).is_some_and(JsValue::to_boolean) {
                    lode_css::canvas_filter(&s.to_std_string_lossy(), 10.).is_some()
                } else {
                    lode_css::canvas_color(&s.to_std_string_lossy()).is_some()
                }
        })
        .into())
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

struct Fonts(lode_text::FontContext);
fn paint(_: &JsValue, args: &[JsValue], ctx: &mut Context) -> JsResult<JsValue> {
    let (id, s) = this_element(args.first().ok_or_else(illegal)?)?;
    let json = args
        .get(1)
        .and_then(JsValue::as_string)
        .ok_or_else(illegal)?;
    if json.len() > 1048576 {
        return Err(s.exc("QuotaExceededError", "Canvas command limit"));
    }
    let v: serde_json::Value =
        serde_json::from_str(&json.to_std_string_lossy()).map_err(|_| illegal())?;
    if v["hit"].is_array() {
        return Ok(draw::hit(&v).into());
    }
    let mut path = None;
    if let Some(value) = v["text"].as_str() {
        if value.len() > 16384 {
            return Err(s.exc("QuotaExceededError", "Canvas text limit"));
        }
        let measure = v["op"] == "measure";
        if ctx.get_data::<Fonts>().is_none() {
            ctx.insert_data(Fonts(lode_text::FontContext::with_bundled_fonts()));
        }
        let (metrics, p) = draw::text(&ctx.get_data::<Fonts>().ok_or_else(illegal)?.0, &v, measure);
        if measure {
            return Ok(JsArray::from_iter(
                metrics.into_iter().map(|n| JsValue::from(f64::from(n))),
                ctx,
            )
            .into());
        }
        path = p;
    }
    let source = args
        .get(2)
        .filter(|v| !v.is_undefined())
        .map(|o| image(o, &s))
        .transpose()?;
    let mut d = s.doc_mut()?;
    if !d.is_element(id, "canvas") {
        return Err(illegal());
    }
    let (w, h) = d.canvas_size(id);
    if w == 0 || h == 0 {
        return Ok(JsValue::undefined());
    }
    if (v["filter"].as_str().is_some_and(|s| s != "none")
        || v["style"]["args"].as_array().is_some_and(|a| a.len() == 3)
        || ["sx", "sy", "blur"]
            .iter()
            .any(|k| draw::number(&v[*k]) != 0.))
        && u64::from(w) * u64::from(h) > lode_paint::MAX_FILTER_PIXELS
    {
        return Err(s.exc("QuotaExceededError", "Canvas effect limit"));
    }
    let bitmap = d
        .draw_canvas(id, LIMITS.max_side, LIMITS.max_pixels)
        .ok_or_else(|| s.exc("QuotaExceededError", "Canvas backing store limit"))?;
    if let Some((_, false)) = &source {
        bitmap.tainted = true
    }
    draw::paint(bitmap, &v, path, source.as_ref().map(|p| p.0.as_ref()));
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
        let bytes = buf.data().ok_or_else(illegal)?;
        let b = bytes.get(offset..offset + len).ok_or_else(illegal)?;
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
            if data.len() > 1 << 20 {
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
    let buf = JsArrayBuffer::new(len, ctx)?;
    buf.data_mut().ok_or_else(illegal)?.copy_from_slice(&bytes);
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
    let mut budget = 65536;
    let bounds = lode_svg::inline::source(&doc, id, true, &mut budget)
        .and_then(|xml| lode_svg::shape_bounds(&xml, (300., 150.)))
        .unwrap_or_default();
    drop(doc);
    Ok(JsArray::from_iter(bounds.map(|v| JsValue::from(f64::from(v))), ctx).into())
}

/// Installed lazily (see `lazy.rs`): nothing else reads these names while it installs, and Rust
/// never calls into the binding.
pub(super) static BINDING: super::lazy::Binding = super::lazy::Binding {
    source: include_str!("canvas.js"),
    hooks: &[meta, valid, paint, pixels, bitmap::path, bitmap::create],
};

pub(super) fn install(
    ctx: &mut Context,
    lazy: &super::lazy::Lazy,
    canvas: &JsObject,
) -> JsResult<()> {
    super::platform::factory(
        ctx,
        include_str!("svg.js"),
        &[bbox, super::reflection::receiver, owner_svg],
    )?;
    bitmap::install(ctx);
    let global = ctx.global_object();
    lazy.defer(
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
    Ok(())
}
