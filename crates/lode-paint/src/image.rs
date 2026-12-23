//! Drawing a decoded image ([`crate::DisplayItem::Image`], [`crate::DisplayItem::ImageView`])
//! with tiny-skia.
//!
//! `rect` is the element's content box, which clips; `dest` is where the (scaled) image sits
//! inside it, from `object-fit` and `object-position` ([`placement`]). The image is a pattern
//! stretched over `dest` (edges padded so the border pixels do not fade) and filled through the
//! box's rounded content edge, so `border-radius` clips it with anti-aliased corners; a `dest`
//! that does not cover `rect` (`contain`, `none`, `scale-down`) or sticks out of it (`cover`,
//! `none`) is intersected with it. The layer opacity of the flat layer it is in (`flat`) is the
//! pattern's opacity.
//!
//! `object-view-box` (CSS Images 5 §5.1): when a view rectangle (in image pixels) is given,
//! only the image pixels inside it are sampled, and they are mapped onto `dest` (which places
//! the view box, not the whole image). The part of the view box outside the image is
//! transparent: when the view box misses the image nothing is drawn, and when it extends past
//! the image only the pixels that exist are painted, so the content box shows through around
//! them. The view box's pixels are copied once per draw (at most the image's own pixels).
//!
//! Smoothing: `image-rendering: auto` is bilinear, and when the image is shown at less than
//! half its size it is first reduced by a 2x2 box filter once per level (a mip chain computed
//! per draw, no cache; the work is linear in the image's pixels, which are capped by the
//! decoder's limits) so a photo shrunk a lot is averaged, not sampled. `pixelated` and
//! `crisp-edges` use nearest-neighbour sampling of the full image. Pixels are premultiplied
//! RGBA8, what tiny-skia reads directly, so nothing is copied unless the image is reduced (or
//! cropped to a view box).

use lode_css::{GradientPoint, ImageRendering, ObjectFit};
use lode_image::DecodedImage;
use tiny_skia::{
    FillRule, FilterQuality, Mask, Paint, PathBuilder, Pattern, Pixmap, PixmapRef, SpreadMode,
    Transform,
};

use crate::{CornerRadii, Rect, rounded_rect_path};

/// The most 2x2 reductions of one draw (each halves both sides; 2^12 is far beyond any image).
const MAX_MIP_LEVELS: u32 = 12;

/// Tolerance of the "the painted region covers the content box" test, in document px, so that
/// rounding in the view box's arithmetic does not force an anti-aliased mask over a full fill.
const COVER_EPSILON: f32 = 1e-3;

/// Where an image of `natural` (w, h) px is drawn inside the content box `rect` for `fit` and
/// `position` (CSS Images 3 §5.5, §5.6): its size from the fit, then `percent * (box - image) +
/// px` on each axis. Not clipped; may be larger than `rect`. Non-finite or degenerate input gives
/// `rect` itself.
pub(crate) fn placement(
    rect: Rect,
    natural: (f32, f32),
    fit: ObjectFit,
    position: GradientPoint,
) -> Rect {
    let (nw, nh) = natural;
    if nw <= 0.0 || nh <= 0.0 || rect.width <= 0.0 || rect.height <= 0.0 {
        return rect;
    }
    let contain = (rect.width / nw).min(rect.height / nh);
    let (w, h) = match fit {
        ObjectFit::Fill => (rect.width, rect.height),
        ObjectFit::Contain => (nw * contain, nh * contain),
        ObjectFit::Cover => {
            let k = (rect.width / nw).max(rect.height / nh);
            (nw * k, nh * k)
        }
        ObjectFit::None => (nw, nh),
        ObjectFit::ScaleDown => {
            let k = contain.min(1.0);
            (nw * k, nh * k)
        }
    };
    let x = rect.x + position.x_percent / 100.0 * (rect.width - w) + position.x_px;
    let y = rect.y + position.y_percent / 100.0 * (rect.height - h) + position.y_px;
    if [x, y, w, h].iter().all(|v| v.is_finite()) {
        Rect {
            x,
            y,
            width: w,
            height: h,
        }
    } else {
        rect
    }
}

/// One 2x2 box-filter reduction of premultiplied RGBA8 (an odd last row or column averages the
/// pixels that exist).
fn halve(w: usize, h: usize, px: &[u8]) -> (usize, usize, Vec<u8>) {
    let (nw, nh) = (w.div_ceil(2), h.div_ceil(2));
    let mut out = vec![0u8; nw * nh * 4];
    for y in 0..nh {
        for x in 0..nw {
            let mut sum = [0u32; 4];
            let mut n = 0u32;
            for dy in 0..2 {
                for dx in 0..2 {
                    let (sx, sy) = (x * 2 + dx, y * 2 + dy);
                    if sx < w && sy < h {
                        let i = (sy * w + sx) * 4;
                        for c in 0..4 {
                            sum[c] += u32::from(px[i + c]);
                        }
                        n += 1;
                    }
                }
            }
            let o = (y * nw + x) * 4;
            for c in 0..4 {
                out[o + c] = ((sum[c] + n / 2) / n) as u8;
            }
        }
    }
    (nw, nh, out)
}

/// The pixels to sample for source pixels of `w0` x `h0` shown at `scale` (device px per source
/// px): `src` itself, or a box-filtered reduction of it. Returns `(width, height, owned
/// pixels)`; `None` pixels mean `src`.
fn reduced(w0: usize, h0: usize, src: &[u8], scale: f32) -> (usize, usize, Option<Vec<u8>>) {
    let (mut w, mut h) = (w0, h0);
    let mut data: Option<Vec<u8>> = None;
    let mut s = scale;
    let mut level = 0;
    while s < 0.5 && level < MAX_MIP_LEVELS && (w > 1 || h > 1) {
        let (nw, nh, out) = halve(w, h, data.as_deref().unwrap_or(src));
        (w, h, data) = (nw, nh, Some(out));
        s *= 2.0;
        level += 1;
    }
    (w, h, data)
}

/// Device px per px of each axis under `ts`.
pub(crate) fn device_scale(ts: Transform) -> (f32, f32) {
    (ts.sx.hypot(ts.ky), ts.kx.hypot(ts.sy))
}

/// `r` with its edges on whole device pixels under `ts`, if that only scales and moves.
fn on_pixels(r: Rect, ts: Transform) -> Rect {
    if ts.kx != 0.0 || ts.ky != 0.0 || !(ts.sx > 0.0 && ts.sy > 0.0) {
        return r;
    }
    let edge = |v: f32, k: f32, t: f32| ((v * k + t).round() - t) / k;
    let (x0, x1) = (edge(r.x, ts.sx, ts.tx), edge(r.x + r.width, ts.sx, ts.tx));
    let (y0, y1) = (edge(r.y, ts.sy, ts.ty), edge(r.y + r.height, ts.sy, ts.ty));
    let snapped = Rect {
        x: x0,
        y: y0,
        width: x1 - x0,
        height: y1 - y0,
    };
    // Less than half a pixel stays what it is.
    let ok = snapped.width > 0.0 && snapped.height > 0.0;
    if ok { snapped } else { r }
}

/// Draws `image` at `dest`, clipped to the content box `rect` (document px), on `pm` through
/// `ts`; `flat` is the opacity. `view` is the `object-view-box` source rectangle in image
/// pixels: only the image pixels inside it are drawn, mapped onto `dest`, and the rest of the
/// view box is transparent; `None` draws the whole image. Skips anything that is not finite or
/// has no area (tiny-skia's rasterizer can panic on it).
pub(crate) fn draw(
    pm: &mut Pixmap,
    ts: Transform,
    (rect, full_dest, view): (Rect, Rect, Option<Rect>),
    image: &DecodedImage,
    radii: &CornerRadii,
    rendering: ImageRendering,
    flat: f32,
) {
    let area = |r: &Rect| {
        [r.x, r.y, r.width, r.height].iter().all(|v| v.is_finite())
            && r.width > 0.0
            && r.height > 0.0
    };
    if !area(&rect) || !area(&full_dest) || !flat.is_finite() || flat <= 0.0 {
        return;
    }
    // On whole device pixels, as the boxes around it: between them each of its pixels would mix
    // with the next one and its edges with what is beneath.
    let dest = on_pixels(full_dest, ts);
    let rect = on_pixels(rect, ts);
    let (view, drawn) = if image.is_drawing() {
        // A drawing is made for the device pixels it covers.
        let (w, h) = (image.width() as f32, image.height() as f32);
        let whole = view.map_or((dest.width, dest.height), |v| {
            (dest.width * w / v.width, dest.height * h / v.height)
        });
        let k = device_scale(ts);
        let drawn = image.drawn_at(whole, (whole.0 * k.0, whole.1 * k.1));
        let view = view.map(|v| {
            let (dw, dh) = drawn
                .as_ref()
                .map_or((w, h), |d| (d.width() as f32, d.height() as f32));
            Rect {
                x: v.x * dw / w,
                y: v.y * dh / h,
                width: v.width * dw / w,
                height: v.height * dh / h,
            }
        });
        (view, drawn)
    } else {
        (view, None)
    };
    let image = drawn.as_deref().unwrap_or(image);
    let (img_w, img_h) = (image.width(), image.height());
    let v = view.unwrap_or(Rect {
        x: 0.0,
        y: 0.0,
        width: img_w as f32,
        height: img_h as f32,
    });
    if !area(&v) {
        return;
    }
    // The part of the view box that lies on the image, in image px. The rest of the view box
    // (outside the image) is transparent; a view box that misses the image draws nothing.
    let (ix0, iy0) = (v.x.max(0.0), v.y.max(0.0));
    let (ix1, iy1) = (
        (v.x + v.width).min(img_w as f32),
        (v.y + v.height).min(img_h as f32),
    );
    if ix1 <= ix0 || iy1 <= iy0 {
        return;
    }
    // With a view box, copy the image pixels it covers (bounded by the image) so the pattern
    // samples only real pixels; without one the whole image is the source.
    let (bx0, by0, base_w, base_h, owned): (usize, usize, usize, usize, Option<Vec<u8>>) =
        if view.is_some() {
            let bx0 = (ix0.floor() as usize).min(img_w as usize);
            let bx1 = (ix1.ceil() as usize).clamp(bx0, img_w as usize);
            let by0 = (iy0.floor() as usize).min(img_h as usize);
            let by1 = (iy1.ceil() as usize).clamp(by0, img_h as usize);
            let (cw, ch) = (bx1 - bx0, by1 - by0);
            if cw == 0 || ch == 0 {
                return;
            }
            let src = image.rgba();
            let stride = img_w as usize * 4;
            let mut crop = vec![0u8; cw * ch * 4];
            for row in 0..ch {
                let s = (by0 + row) * stride + bx0 * 4;
                let d = row * cw * 4;
                crop[d..d + cw * 4].copy_from_slice(&src[s..s + cw * 4]);
            }
            (bx0, by0, cw, ch, Some(crop))
        } else {
            (0, 0, img_w as usize, img_h as usize, None)
        };
    let base: &[u8] = match owned.as_deref() {
        Some(px) => px,
        None => image.rgba(),
    };
    // Device px per image px, the larger of the two axes' scales under `ts`.
    let (quality, w, h, data) = if rendering == ImageRendering::Auto {
        let sx = dest.width / v.width * ts.sx.hypot(ts.ky);
        let sy = dest.height / v.height * ts.kx.hypot(ts.sy);
        let (w, h, data) = reduced(base_w, base_h, base, sx.max(sy));
        (FilterQuality::Bilinear, w, h, data)
    } else {
        (FilterQuality::Nearest, base_w, base_h, None)
    };
    let bytes = data.as_deref().unwrap_or(base);
    let (Ok(w), Ok(h)) = (u32::try_from(w), u32::try_from(h)) else {
        return;
    };
    let Some(src) = PixmapRef::from_bytes(bytes, w, h) else {
        return;
    };
    // The pattern maps the source pixels onto `dest`: one image pixel spans `dest / v` user
    // units, and one (possibly reduced) source pixel spans `base / reduced` image pixels.
    let sx = dest.width / v.width;
    let sy = dest.height / v.height;
    let local = Transform::from_row(
        sx * base_w as f32 / w as f32,
        0.0,
        0.0,
        sy * base_h as f32 / h as f32,
        dest.x + (bx0 as f32 - v.x) * sx,
        dest.y + (by0 as f32 - v.y) * sy,
    );
    let paint = Paint {
        shader: Pattern::new(src, SpreadMode::Pad, quality, flat.min(1.0), local),
        anti_alias: true,
        ..Paint::default()
    };
    let path = if radii.is_zero() {
        tiny_skia::Rect::from_xywh(rect.x, rect.y, rect.width, rect.height)
            .map(PathBuilder::from_rect)
    } else {
        rounded_rect_path(rect, radii)
    };
    let Some(path) = path else {
        return;
    };
    // Where the image pixels exist inside the view box (user space). Without a view box this
    // is `dest` itself; with one it shrinks to the pixels that lie on the image, so the padded
    // pattern cannot show where the view box is empty.
    let region = match view {
        Some(_) => Rect {
            x: dest.x + (ix0 - v.x) * sx,
            y: dest.y + (iy0 - v.y) * sy,
            width: (ix1 - ix0) * sx,
            height: (iy1 - iy0) * sy,
        },
        None => dest,
    };
    // The image does not cover the whole box (or sticks out of it): the padded pattern must not
    // show outside `region`, so a mask of `region` limits the fill. A box inside `region` needs
    // none.
    let covers = region.x <= rect.x + COVER_EPSILON
        && region.y <= rect.y + COVER_EPSILON
        && region.x + region.width >= rect.x + rect.width - COVER_EPSILON
        && region.y + region.height >= rect.y + rect.height - COVER_EPSILON;
    if covers {
        pm.fill_path(&path, &paint, FillRule::Winding, ts, None);
        return;
    }
    let Some(mut mask) = Mask::new(pm.width(), pm.height()) else {
        return;
    };
    if let Some(r) = tiny_skia::Rect::from_xywh(region.x, region.y, region.width, region.height) {
        mask.fill_path(&PathBuilder::from_rect(r), FillRule::Winding, true, ts);
        pm.fill_path(&path, &paint, FillRule::Winding, ts, Some(&mask));
    }
}
