//! Drawing a [`crate::DisplayItem::BackgroundImage`] (a `background-image: url()` layer) with
//! tiny-skia.
//!
//! The image is a bilinear-filtered pattern stretched to the tile (`background-size`), painted
//! only inside the painting area `rect`, through its rounded edge when `border-radius` applies
//! (an anti-aliased mask, like gradient layers). The painting area and each tile's area snap to
//! whole device pixels when the caller passes `tile_snap` (see "Pixel snapping" in the crate
//! docs), so that the layer's edge does not blend into what is beneath it; the tile's place and
//! the distance between tiles stay as laid out, so the number of tiles does not change.
//! - `repeat` and `round` (the tiles touch) are one `SpreadMode::Repeat` pattern over the whole
//!   area, so the number of tiles does not matter; an image that is scaled or between device
//!   pixels (and that has at most 64 tiles per axis) is painted tile by tile instead, so that
//!   filtering does not blend the opposite edge of the image into the tile's edge pixels; an axis with `no-repeat` limits the painted
//!   region to that one tile on that axis (so, with a fractional tile edge, bilinear filtering
//!   blends a half pixel of the opposite edge there: a known, tiny deviation).
//! - `space` leaves gaps, so the tiles are painted one by one, each a clamped pattern, at most
//!   `max_tiles` (`MAX_BACKGROUND_IMAGE_TILES` for backgrounds, `MAX_MASK_TILES` for masks); a
//!   layer that needs more paints only its first tile.

use lode_image::DecodedImage;
use tiny_skia::{FilterQuality, Paint, Pattern, Pixmap, PixmapRef, SpreadMode, Transform};

use crate::{CornerRadii, Rect, Snap, Tiling, rounded_rect_path};

/// Paints the layer; `flat` is the opacity of the flat layer it is in, and `max_tiles` the most
/// tiles one layer may paint (more paints only its first tile). Skips anything that is not
/// finite or has no area (tiny-skia's rasterizer can panic on it).
#[allow(clippy::too_many_arguments)]
pub(crate) fn draw(
    pm: &mut Pixmap,
    ts: Transform,
    rect: Rect,
    tile: Rect,
    tiling: Tiling,
    image: &DecodedImage,
    radii: &CornerRadii,
    flat: f32,
    // Whole-device-pixel snapping of each tile's area (the rasterizer passes the frame's).
    tile_snap: Option<Snap>,
    max_tiles: usize,
) {
    let finite = [
        rect.x,
        rect.y,
        rect.width,
        rect.height,
        tile.x,
        tile.y,
        tile.width,
        tile.height,
        tiling.step_x,
        tiling.step_y,
        flat,
    ]
    .iter()
    .all(|v| v.is_finite());
    if !finite
        || !(rect.width > 0.0 && rect.height > 0.0 && tile.width > 0.0 && tile.height > 0.0)
        || !(tiling.step_x > 0.0 && tiling.step_y > 0.0)
        || flat <= 0.0
    {
        return;
    }
    let drawn = image.is_drawing().then(|| {
        let k = crate::image::device_scale(ts);
        image.drawn_at(
            (tile.width, tile.height),
            (tile.width * k.0, tile.height * k.1),
        )
    });
    let drawn = drawn.flatten();
    let image = drawn.as_deref().unwrap_or(image);
    // Shown much smaller it is averaged, as an `<img>` is.
    let k = crate::image::device_scale(ts);
    let small = crate::image::shrunk(
        image,
        (tile.width * k.0 / image.width() as f32).max(tile.height * k.1 / image.height() as f32),
    );
    let (bytes, image_w, image_h) = match &small {
        Some(r) => (r.rgba.as_slice(), r.width as u32, r.height as u32),
        None => (image.rgba(), image.width(), image.height()),
    };
    let Some(src) = PixmapRef::from_bytes(bytes, image_w, image_h) else {
        return;
    };
    // A scaled, repeating image sampled as one `Repeat` pattern blends the opposite edge into the
    // first and last pixels of every tile (bilinear filtering wraps around); painted tile by tile
    // with padded edges it does not. The tiles are separate fills, so this is only done when
    // their edges fall on device pixels, by themselves or snapped (no seams), and there are few
    // enough of them.
    let on_pixel = |v: f32, k: f32| ((v * k) - (v * k).round()).abs() < 1e-3;
    let (kx, ky) = (ts.sx.abs(), ts.sy.abs());
    let scaled =
        (tile.width - image_w as f32).abs() > 1e-3 || (tile.height - image_h as f32).abs() > 1e-3;
    let exact = [
        tile.x,
        tile.y,
        tile.width,
        tile.height,
        tiling.step_x,
        tiling.step_y,
    ]
    .iter()
    .zip([kx, ky, kx, ky, kx, ky])
    .all(|(&v, k)| on_pixel(v, k));
    let by_tile = (scaled || !exact)
        && (tiling.repeat_x || tiling.repeat_y)
        && ts.kx == 0.0
        && ts.ky == 0.0
        && (exact || (tile_snap.is_some() && tile.width * kx >= 2.0 && tile.height * ky >= 2.0))
        && (!tiling.repeat_x || (rect.width / tiling.step_x).ceil() + 1.0 <= 64.0)
        && (!tiling.repeat_y || (rect.height / tiling.step_y).ceil() + 1.0 <= 64.0);
    // Values that are on device pixels up to float noise are made exact: the sampled colours
    // then do not depend on the noise.
    let snap = |v: f32, k: f32| if exact { (v * k).round() / k } else { v };
    let tile = Rect {
        x: snap(tile.x, kx),
        y: snap(tile.y, ky),
        width: snap(tile.width, kx),
        height: snap(tile.height, ky),
    };
    let tiling = Tiling {
        step_x: snap(tiling.step_x, kx),
        step_y: snap(tiling.step_y, ky),
        ..tiling
    };
    let mask = if radii.is_zero() {
        None
    } else {
        let Some(path) = rounded_rect_path(rect, radii) else {
            return;
        };
        let Some(mut m) = tiny_skia::Mask::new(pm.width(), pm.height()) else {
            return;
        };
        m.fill_path(&path, tiny_skia::FillRule::Winding, true, ts);
        Some(m)
    };
    let local = |origin_x: f32, origin_y: f32| {
        Transform::from_row(
            tile.width / image_w as f32,
            0.0,
            0.0,
            tile.height / image_h as f32,
            origin_x,
            origin_y,
        )
    };
    // Each tile's area snaps to whole device pixels, except where the painting area (already
    // snapped by the caller) bounds it: the layer's edge does not blend into what is beneath it.
    let edges = |(x0, y0, x1, y1): (f32, f32, f32, f32)| match tile_snap {
        Some(snap) => {
            let part = Rect {
                x: x0,
                y: y0,
                width: x1 - x0,
                height: y1 - y0,
            };
            // A tile narrower than half a device pixel grows to one: it is kept inside the
            // painting area.
            let a = snap.tile_part(part, tile)?;
            Some((
                a.x.max(rect.x),
                a.y.max(rect.y),
                (a.x + a.width).min(rect.x + rect.width),
                (a.y + a.height).min(rect.y + rect.height),
            ))
        }
        None => Some((x0, y0, x1, y1)),
    };
    let fill =
        |pm: &mut Pixmap, region: (f32, f32, f32, f32), spread: SpreadMode, at: Transform| {
            let Some((x0, y0, x1, y1)) = edges(region) else {
                return;
            };
            let Some(area) = tiny_skia::Rect::from_ltrb(x0, y0, x1, y1) else {
                return;
            };
            let paint = Paint {
                shader: Pattern::new(src, spread, FilterQuality::Bilinear, flat.min(1.0), at),
                anti_alias: true,
                ..Paint::default()
            };
            pm.fill_rect(area, &paint, ts, mask.as_ref());
        };
    let (right, bottom) = (rect.x + rect.width, rect.y + rect.height);
    // `space` is the only mode where the step exceeds the tile.
    let gap = |step: f32, size: f32, repeat: bool| repeat && step > size * (1.0 + 1e-6);
    if !by_tile
        && !gap(tiling.step_x, tile.width, tiling.repeat_x)
        && !gap(tiling.step_y, tile.height, tiling.repeat_y)
    {
        let (x0, x1) = if tiling.repeat_x {
            (rect.x, right)
        } else {
            (rect.x.max(tile.x), right.min(tile.x + tile.width))
        };
        let (y0, y1) = if tiling.repeat_y {
            (rect.y, bottom)
        } else {
            (rect.y.max(tile.y), bottom.min(tile.y + tile.height))
        };
        let spread = if tiling.repeat_x || tiling.repeat_y {
            SpreadMode::Repeat
        } else {
            SpreadMode::Pad
        };
        fill(pm, (x0, y0, x1, y1), spread, local(tile.x, tile.y));
        return;
    }
    // Tile by tile. Indices of the tiles that overlap the area on one axis.
    let span = |origin: f32, size: f32, step: f32, repeat: bool, lo: f32, hi: f32| {
        if !repeat {
            return (0.0, 1.0);
        }
        let a = ((lo - origin - size) / step).floor() + 1.0;
        let b = ((hi - origin) / step).ceil();
        (a, b.max(a + 1.0))
    };
    let (c0, c1) = span(
        tile.x,
        tile.width,
        tiling.step_x,
        tiling.repeat_x,
        rect.x,
        right,
    );
    let (r0, r1) = span(
        tile.y,
        tile.height,
        tiling.step_y,
        tiling.repeat_y,
        rect.y,
        bottom,
    );
    let (cols, rows) = if (c1 - c0) * (r1 - r0) <= max_tiles as f32 {
        ((c0, c1), (r0, r1))
    } else {
        ((0.0, 1.0), (0.0, 1.0))
    };
    let mut c = cols.0;
    while c < cols.1 {
        let mut r = rows.0;
        while r < rows.1 {
            let (tx, ty) = (tile.x + c * tiling.step_x, tile.y + r * tiling.step_y);
            r += 1.0;
            let region = (
                tx.max(rect.x),
                ty.max(rect.y),
                (tx + tile.width).min(right),
                (ty + tile.height).min(bottom),
            );
            fill(pm, region, SpreadMode::Pad, local(tx, ty));
        }
        c += 1.0;
    }
}
