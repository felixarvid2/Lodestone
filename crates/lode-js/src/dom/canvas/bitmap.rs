//! No pixel accessor is exposed on an ImageBitmap. Only the existing canvas
//! readback path can return pixels, after checking the final origin-clean bit.
use super::{Arc, DecodedImage, illegal, image};
use crate::dom::{events, web};
use boa_engine::{
    Context, JsData, JsObject, JsResult, JsString, JsValue,
    object::builtins::{JsArray, JsArrayBuffer, JsTypedArray},
};
use boa_gc::{Finalize, Trace};
use std::{
    cell::{Cell, RefCell},
    rc::Rc,
};
use tiny_skia::PathSegment;

const PIXELS: u64 = 4 * 1024 * 1024;
struct Usage(Rc<Cell<u64>>);
pub(super) fn install(ctx: &mut Context) {
    ctx.insert_data(Usage(Rc::default()));
}
#[derive(JsData, Trace)]
pub(super) struct Bitmap {
    #[unsafe_ignore_trace]
    data: RefCell<Option<Arc<DecodedImage>>>,
    clean: bool,
    #[unsafe_ignore_trace]
    usage: Rc<Cell<u64>>,
}
impl Bitmap {
    fn close(&self) {
        if let Some(img) = self.data.take() {
            self.usage.set(
                self.usage
                    .get()
                    .saturating_sub(area(img.width(), img.height())),
            )
        }
    }
    pub(super) fn source(&self) -> Option<(Arc<DecodedImage>, bool)> {
        Some((self.data.borrow().clone()?, self.clean))
    }
}
impl Finalize for Bitmap {
    fn finalize(&self) {
        self.close()
    }
}
fn area(w: u32, h: u32) -> u64 {
    u64::from(w) * u64::from(h)
}
pub(super) fn path(_: &JsValue, a: &[JsValue], ctx: &mut Context) -> JsResult<JsValue> {
    let s = events::shared_of(ctx)?;
    let d = a[0].as_string().ok_or_else(illegal)?;
    if d.len() > 65536 {
        return Err(s.exc("QuotaExceededError", "SVG path limit"));
    }
    let path = lode_svg::path_data(&d.to_std_string_lossy(), 8192)
        .ok_or_else(|| s.exc("SyntaxError", "Invalid SVG path"))?;
    let mut commands = Vec::new();
    for segment in path.segments() {
        if commands.len() >= 8192 {
            return Err(s.exc("QuotaExceededError", "Path limit"));
        }
        let cmd = match segment {
            PathSegment::MoveTo(p) => vec![0., p.x, p.y],
            PathSegment::LineTo(p) => vec![1., p.x, p.y],
            PathSegment::QuadTo(p, q) => vec![2., p.x, p.y, q.x, q.y],
            PathSegment::CubicTo(p, q, r) => vec![3., p.x, p.y, q.x, q.y, r.x, r.y],
            PathSegment::Close => vec![4.],
        };
        commands.push(cmd);
    }
    Ok(JsString::from(serde_json::to_string(&commands).map_err(|_| illegal())?).into())
}
pub(super) fn create(_: &JsValue, a: &[JsValue], ctx: &mut Context) -> JsResult<JsValue> {
    let s = events::shared_of(ctx)?;
    let bad = || s.exc("InvalidStateError", "Invalid bitmap");
    let limit = || s.exc("QuotaExceededError", "ImageBitmap budget");
    let kind = a[0].as_string().ok_or_else(illegal)?.to_std_string_lossy();
    let n = |i: usize| a.get(i).and_then(JsValue::as_number).unwrap_or_default() as i32;
    if kind == "close" {
        let obj = a[1].as_object().ok_or_else(illegal)?;
        obj.downcast_ref::<Bitmap>().ok_or_else(illegal)?.close();
        return Ok(JsValue::undefined());
    }
    let (source, clean) = match kind.as_str() {
        "pixels" => {
            let (w, h) = (n(2) as u32, n(3) as u32);
            if area(w, h) > PIXELS || w > 16384 || h > 16384 {
                return Err(limit());
            }
            let arr = JsTypedArray::from_object(a[1].as_object().ok_or_else(illegal)?)?;
            let buf =
                JsArrayBuffer::from_object(arr.buffer(ctx)?.as_object().ok_or_else(illegal)?)?;
            let offset = arr.byte_offset(ctx)?;
            let len = arr.byte_length(ctx)?;
            if len as u64 != area(w, h) * 4 {
                return Err(bad());
            }
            let mut bytes = buf
                .data()
                .ok_or_else(bad)?
                .get(offset..offset + len)
                .ok_or_else(bad)?
                .to_vec();
            for p in bytes.chunks_exact_mut(4) {
                for i in 0..3 {
                    p[i] = ((u16::from(p[i]) * u16::from(p[3]) + 127) / 255) as u8
                }
            }
            (
                Arc::new(DecodedImage::from_premultiplied(w, h, bytes).ok_or_else(bad)?),
                true,
            )
        }
        "blob" => {
            let bytes = web::byte_source(&a[1], ctx)?;
            let limits = lode_image::ImageLimits {
                max_pixels: PIXELS,
                max_alloc: 64 << 20,
                ..super::LIMITS
            };
            let decoded = if a[2]
                .as_string()
                .is_some_and(|s| s.to_std_string_lossy() == "image/svg+xml")
            {
                lode_svg::decode(&bytes, &limits)
            } else {
                lode_image::decode(&bytes, &limits)
            };
            (Arc::new(decoded.map_err(|_| bad())?), true)
        }
        _ => image(&a[1], &s)?,
    };
    let (mut x, mut y, mut w, mut h) = (0i64, 0i64, source.width() as i64, source.height() as i64);
    if a[4].to_boolean() {
        x = n(5) as i64;
        y = n(6) as i64;
        w = n(7) as i64;
        h = n(8) as i64;
        if w < 0 {
            x += w;
            w = -w
        }
        if h < 0 {
            y += h;
            h = -h
        }
    }
    if w == 0 || h == 0 {
        return Err(s.exc("IndexSizeError", "Empty crop"));
    }
    let (rw, rh) = (n(9), n(10));
    let (ow, oh) = match (rw, rh) {
        (0, 0) => (w, h),
        (0, h2) => (((h2 as i64) * w + h - 1).div_euclid(h), h2 as i64),
        (w2, 0) => (w2 as i64, ((w2 as i64) * h + w - 1).div_euclid(w)),
        _ => (rw as i64, rh as i64),
    };
    if ow <= 0 || oh <= 0 || ow > 16384 || oh > 16384 || ow * oh > PIXELS as i64 {
        return Err(limit());
    }
    let (ow, oh) = (ow as u32, oh as u32);
    let usage = ctx.get_data::<Usage>().ok_or_else(illegal)?.0.clone();
    let total = usage.get() + area(ow, oh);
    if total > 4 * PIXELS {
        return Err(limit());
    }
    let img = if x == 0
        && y == 0
        && w == ow as i64
        && h == oh as i64
        && source.width() == ow
        && source.height() == oh
    {
        source
    } else {
        let mut pixels = vec![0; area(ow, oh) as usize * 4];
        for j in 0..oh as i64 {
            let sy = y + (2 * j + 1) * h / (oh as i64 * 2);
            if !(0..source.height() as i64).contains(&sy) {
                continue;
            }
            for i in 0..ow as i64 {
                let sx = x + (2 * i + 1) * w / (ow as i64 * 2);
                if !(0..source.width() as i64).contains(&sx) {
                    continue;
                }
                let src = (sy * source.width() as i64 + sx) as usize * 4;
                let dst = (j * ow as i64 + i) as usize * 4;
                pixels[dst..dst + 4].copy_from_slice(&source.rgba()[src..src + 4]);
            }
        }
        Arc::new(DecodedImage::from_premultiplied(ow, oh, pixels).ok_or_else(bad)?)
    };
    usage.set(total);
    let obj = JsObject::from_proto_and_data(
        None,
        Bitmap {
            data: RefCell::new(Some(img)),
            clean,
            usage,
        },
    );
    Ok(JsArray::from_iter([obj.into(), ow.into(), oh.into()], ctx).into())
}
