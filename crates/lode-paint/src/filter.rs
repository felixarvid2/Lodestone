//! The pixel maths of the CSS `filter` property (Filter Effects 1): the colour-matrix functions
//! (§12 matrices, applied in sRGB to unpremultiplied colour), the Gaussian blur (three box
//! passes, as for `box-shadow`) and `drop-shadow()`.
//!
//! A filter group is painted untouched into an offscreen surface; [`apply`] then runs the chain
//! over that surface before it is composited. Filters never move content, except
//! `drop-shadow()`, whose offset and blur (and `blur()`) make the result larger than the
//! source: [`filter_bounds`] gives the grown area so the display list and the surface cover it.

use lode_css::{Color, FilterFunction};
use tiny_skia::Pixmap;

use super::Rect;
use lode_image::blur::{box_blur_h, box_blur_radii, box_blur_v};

/// Largest `blur()` / `drop-shadow()` standard deviation applied, in CSS px; larger values are
/// treated as this.
pub const MAX_FILTER_BLUR: f32 = 100.0;

/// Largest `drop-shadow()` offset applied on each axis, in CSS px.
pub const MAX_FILTER_OFFSET: f32 = 10_000.0;

/// Most `blur()` and `drop-shadow()` functions of one chain that are applied; later ones are
/// ignored. Each costs several passes over the whole surface, so this bounds the work a
/// hostile 32-function chain can cause.
pub const MAX_FILTER_BLURS: usize = 8;

/// Upper bound on the pixels of the offscreen surface of one filter group (64 MiB of RGBA); a
/// group that needs more paints nothing. The surface only covers the part of the group that can
/// reach the visible region (plus the blur reach), so ordinary content stays far below it.
pub const MAX_FILTER_PIXELS: u64 = 1 << 24;

/// Upper bound on the filter work of one frame, in pixel passes: every filter group costs its
/// surface's pixels times the passes its chain makes over them ([`passes`]). A group that would
/// exceed what is left paints nothing, like one too large for [`MAX_FILTER_PIXELS`]. Without it,
/// nested groups (up to the layer depth limit, each up to [`MAX_FILTER_PIXELS`]) and many
/// sibling groups multiply the blur work without bound.
pub const MAX_FILTER_WORK: u64 = 1 << 27;

/// Passes `apply` makes over a surface for `filters`: six per applied `blur()` or
/// `drop-shadow()` (three box blurs, each horizontal and vertical), one per other function, and
/// one for compositing the result.
pub(crate) fn passes(filters: &[FilterFunction]) -> u64 {
    let mut blurs = 0;
    let mut n = 1u64;
    for f in filters {
        match f {
            FilterFunction::Blur(_) | FilterFunction::DropShadow { .. } => {
                if blurs < MAX_FILTER_BLURS {
                    blurs += 1;
                    n += 6;
                }
            }
            _ => n += 1,
        }
    }
    n
}

fn clean(v: f32) -> f32 {
    if v.is_finite() { v } else { 0.0 }
}

fn blur_sd(v: f32) -> f32 {
    clean(v).clamp(0.0, MAX_FILTER_BLUR)
}

fn offset(v: f32) -> f32 {
    clean(v).clamp(-MAX_FILTER_OFFSET, MAX_FILTER_OFFSET)
}

/// Distance, in CSS px, that a blur of standard deviation `sd` can reach (three box passes
/// spread by about three standard deviations).
fn blur_reach(sd: f32) -> f32 {
    let sd = blur_sd(sd);
    if sd > 0.0 { 3.0 * sd + 4.0 } else { 0.0 }
}

/// How far the chain can paint beyond its source on each side (left, top, right, bottom), in
/// CSS px. Never negative.
pub fn filter_growth(filters: &[FilterFunction]) -> [f32; 4] {
    let mut g = [0.0f32; 4];
    let mut blurs = 0;
    for f in filters {
        match *f {
            FilterFunction::Blur(sd) if blurs < MAX_FILTER_BLURS => {
                blurs += 1;
                let r = blur_reach(sd);
                g.iter_mut().for_each(|v| *v += r);
            }
            FilterFunction::DropShadow {
                offset_x,
                offset_y,
                blur,
                ..
            } if blurs < MAX_FILTER_BLURS => {
                blurs += 1;
                let r = blur_reach(blur);
                let (dx, dy) = (offset(offset_x), offset(offset_y));
                g[0] += (r - dx).max(0.0);
                g[1] += (r - dy).max(0.0);
                g[2] += (r + dx).max(0.0);
                g[3] += (r + dy).max(0.0);
            }
            _ => {}
        }
    }
    g
}

/// The area a filter group whose content covers `rect` can paint, in document px: `rect`
/// grown by the blur and drop-shadow reach of `filters`. Used for the group's bounds, so
/// culling and clipping see the blur.
pub fn filter_bounds(rect: Rect, filters: &[FilterFunction]) -> Rect {
    let [l, t, r, b] = filter_growth(filters);
    Rect {
        x: rect.x - l,
        y: rect.y - t,
        width: rect.width + l + r,
        height: rect.height + t + b,
    }
}

/// Runs the chain over `pm` (premultiplied RGBA). `scale` is device px per CSS px.
pub(crate) fn apply(pm: &mut Pixmap, filters: &[FilterFunction], scale: f32) {
    apply_with(pm, filters, scale, None);
}

/// Runs the chain over a backdrop image `pm` (Filter Effects 2 §3), where spatial functions
/// sample the image with the mirror edge mode at the border box. `mirror` gives the border
/// box's pixel bounds on the x and y axes, relative to `pm`'s top-left (`lo <= 0` and
/// `hi >= width` / `height`; an outer clip can make the image a smaller span inside it).
pub(crate) fn apply_backdrop(
    pm: &mut Pixmap,
    filters: &[FilterFunction],
    scale: f32,
    mirror: [(i64, i64); 2],
) {
    apply_with(
        pm,
        filters,
        scale,
        Some([
            (i128::from(mirror[0].0), i128::from(mirror[0].1)),
            (i128::from(mirror[1].0), i128::from(mirror[1].1)),
        ]),
    );
}

fn apply_with(
    pm: &mut Pixmap,
    filters: &[FilterFunction],
    scale: f32,
    mirror: Option<[(i128, i128); 2]>,
) {
    let mut blurs = 0;
    for f in filters {
        match *f {
            FilterFunction::Blur(sd) => {
                if blurs < MAX_FILTER_BLURS {
                    blurs += 1;
                    let sigma = blur_sd(sd) * scale;
                    match mirror {
                        Some(m) => blur_mirror(pm, sigma, m),
                        None => blur(pm, sigma),
                    }
                }
            }
            FilterFunction::DropShadow {
                offset_x,
                offset_y,
                blur,
                color,
            } => {
                if blurs < MAX_FILTER_BLURS {
                    blurs += 1;
                    let (dx, dy) = (
                        (offset(offset_x) * scale).round() as i32,
                        (offset(offset_y) * scale).round() as i32,
                    );
                    let sigma = blur_sd(blur) * scale;
                    let color = color.unwrap_or(Color::rgb(0, 0, 0));
                    match mirror {
                        Some(m) => drop_shadow_mirror(pm, dx, dy, sigma, color, m),
                        None => drop_shadow(pm, dx, dy, sigma, color),
                    }
                }
            }
            other => color_function(pm, other),
        }
    }
}

/// A per-pixel colour operation on unpremultiplied components in `0..=1`.
#[derive(Copy, Clone)]
enum ColorOp {
    /// `c' = slope * c + intercept` on each colour channel.
    Linear { slope: f32, intercept: f32 },
    /// A 3x3 matrix on (r, g, b), row-major.
    Matrix([f32; 9]),
    /// Multiplies alpha.
    Alpha(f32),
}

fn color_op(f: FilterFunction) -> Option<ColorOp> {
    let amount = |v: f32| clean(v).max(0.0);
    let unit = |v: f32| amount(v).min(1.0);
    Some(match f {
        FilterFunction::Brightness(b) => ColorOp::Linear {
            slope: amount(b),
            intercept: 0.0,
        },
        FilterFunction::Contrast(c) => {
            let c = amount(c);
            ColorOp::Linear {
                slope: c,
                intercept: 0.5 - 0.5 * c,
            }
        }
        // The table function of §12 with values `[a, 1 - a]`.
        FilterFunction::Invert(a) => {
            let a = unit(a);
            ColorOp::Linear {
                slope: 1.0 - 2.0 * a,
                intercept: a,
            }
        }
        FilterFunction::Opacity(a) => ColorOp::Alpha(unit(a)),
        FilterFunction::Grayscale(a) => {
            let k = 1.0 - unit(a);
            ColorOp::Matrix([
                0.2126 + 0.7874 * k,
                0.7152 - 0.7152 * k,
                0.0722 - 0.0722 * k,
                0.2126 - 0.2126 * k,
                0.7152 + 0.2848 * k,
                0.0722 - 0.0722 * k,
                0.2126 - 0.2126 * k,
                0.7152 - 0.7152 * k,
                0.0722 + 0.9278 * k,
            ])
        }
        FilterFunction::Sepia(a) => {
            let k = 1.0 - unit(a);
            ColorOp::Matrix([
                0.393 + 0.607 * k,
                0.769 - 0.769 * k,
                0.189 - 0.189 * k,
                0.349 - 0.349 * k,
                0.686 + 0.314 * k,
                0.168 - 0.168 * k,
                0.272 - 0.272 * k,
                0.534 - 0.534 * k,
                0.131 + 0.869 * k,
            ])
        }
        FilterFunction::Saturate(s) => {
            let s = amount(s);
            ColorOp::Matrix([
                0.213 + 0.787 * s,
                0.715 - 0.715 * s,
                0.072 - 0.072 * s,
                0.213 - 0.213 * s,
                0.715 + 0.285 * s,
                0.072 - 0.072 * s,
                0.213 - 0.213 * s,
                0.715 - 0.715 * s,
                0.072 + 0.928 * s,
            ])
        }
        FilterFunction::HueRotate(deg) => {
            // Reduce first so huge angles keep their precision.
            let rad = (f64::from(clean(deg)) % 360.0).to_radians() as f32;
            let (sin, cos) = rad.sin_cos();
            ColorOp::Matrix([
                0.213 + cos * 0.787 - sin * 0.213,
                0.715 - cos * 0.715 - sin * 0.715,
                0.072 - cos * 0.072 + sin * 0.928,
                0.213 - cos * 0.213 + sin * 0.143,
                0.715 + cos * 0.285 + sin * 0.140,
                0.072 - cos * 0.072 - sin * 0.283,
                0.213 - cos * 0.213 - sin * 0.787,
                0.715 - cos * 0.715 + sin * 0.715,
                0.072 + cos * 0.928 + sin * 0.072,
            ])
        }
        FilterFunction::Blur(_) | FilterFunction::DropShadow { .. } => return None,
    })
}

/// Three rows on premultiplied RGBA plus the alpha multiplier for one
/// pointwise filter. Offsets scale with source alpha, preserving transparent
/// pixels. Spatial filters need neighbouring texels and stay on the CPU.
pub fn filter_matrix(f: FilterFunction) -> Option<([[f32; 4]; 3], f32)> {
    let identity = |k, b| [[k, 0., 0., b], [0., k, 0., b], [0., 0., k, b]];
    Some(match color_op(f)? {
        ColorOp::Linear { slope, intercept } => (identity(slope, intercept), 1.),
        ColorOp::Matrix(m) => (
            std::array::from_fn(|i| [m[i * 3], m[i * 3 + 1], m[i * 3 + 2], 0.]),
            1.,
        ),
        ColorOp::Alpha(a) => (identity(1., 0.), a),
    })
}

/// Applies one colour-matrix function (clamping the result, as each filter primitive does).
fn color_function(pm: &mut Pixmap, f: FilterFunction) {
    let Some(op) = color_op(f) else {
        return;
    };
    for px in pm.data_mut().chunks_exact_mut(4) {
        let a = px[3];
        if a == 0 {
            continue;
        }
        if let ColorOp::Alpha(k) = op {
            // Premultiplied components scale with alpha.
            for v in px.iter_mut() {
                *v = (f32::from(*v) * k).round() as u8;
            }
            continue;
        }
        let af = f32::from(a);
        let c = [
            (f32::from(px[0]) / af).min(1.0),
            (f32::from(px[1]) / af).min(1.0),
            (f32::from(px[2]) / af).min(1.0),
        ];
        let out = match op {
            ColorOp::Linear { slope, intercept } => c.map(|v| slope * v + intercept),
            ColorOp::Matrix(m) => [
                m[0] * c[0] + m[1] * c[1] + m[2] * c[2],
                m[3] * c[0] + m[4] * c[1] + m[5] * c[2],
                m[6] * c[0] + m[7] * c[1] + m[8] * c[2],
            ],
            ColorOp::Alpha(_) => c,
        };
        for (v, o) in px.iter_mut().zip(out) {
            *v = (o.clamp(0.0, 1.0) * af).round() as u8;
        }
    }
}

/// Blurs one 8-bit plane of `w` x `h` bytes by a Gaussian of standard deviation `sigma` (device
/// px), with transparent beyond the edges.
fn blur_plane(plane: &mut [u8], tmp: &mut [u8], w: usize, h: usize, sigma: f32) {
    for r in box_blur_radii(sigma).into_iter().filter(|&r| r > 0) {
        box_blur_h(plane, tmp, w, h, r);
        box_blur_v(tmp, plane, w, h, r);
    }
}

/// `blur()`: blurs the four premultiplied channels alike (which keeps them premultiplied).
fn blur(pm: &mut Pixmap, sigma: f32) {
    if box_blur_radii(sigma).iter().all(|&r| r == 0) {
        return;
    }
    let (w, h) = (pm.width() as usize, pm.height() as usize);
    let mut plane = vec![0u8; w * h];
    let mut tmp = vec![0u8; w * h];
    for ch in 0..4 {
        for (p, px) in plane.iter_mut().zip(pm.data().chunks_exact(4)) {
            *p = px[ch];
        }
        blur_plane(&mut plane, &mut tmp, w, h, sigma);
        for (p, px) in plane.iter().zip(pm.data_mut().chunks_exact_mut(4)) {
            px[ch] = *p;
        }
    }
}

/// The destination columns and rows that have a source pixel offset by `d`.
fn shifted_span(d: i32, n: usize) -> std::ops::Range<usize> {
    let lo = i64::from(d).clamp(0, n as i64) as usize;
    let hi = (n as i64 + i64::from(d).min(0)).clamp(0, n as i64) as usize;
    lo..hi
}

/// Tints an alpha `shadow` with `color` and paints it below `pm`'s content (source-over,
/// where the content is not opaque).
fn composite_shadow(pm: &mut Pixmap, shadow: &[u8], color: Color) {
    let ca = u32::from(color.a);
    let tint = [color.r, color.g, color.b];
    for (px, &s) in pm.data_mut().chunks_exact_mut(4).zip(shadow) {
        let sa = u32::from(s) * ca / 255;
        if sa == 0 {
            continue;
        }
        // The shadow shows through where the content is not opaque.
        let behind = (255 - u32::from(px[3])) * sa / 255;
        for (v, t) in px.iter_mut().zip(tint) {
            *v = (u32::from(*v) + u32::from(t) * behind / 255).min(255) as u8;
        }
        px[3] = (u32::from(px[3]) + behind).min(255) as u8;
    }
}

/// Mirrors coordinate `i` about the border box `[lo, hi)` of an axis of `len` pixels and
/// clamps it into the image `0..len` (whole-sample mirror: `-1` samples `lo`). `lo <= 0` and
/// `hi >= len`; the missing part of the border box falls back to the image's edge pixel.
fn mirror_index(i: i128, lo: i128, hi: i128, len: usize) -> usize {
    let n = hi - lo;
    if n <= 0 || len == 0 {
        return 0;
    }
    let p = 2 * n;
    let y = (i - lo).rem_euclid(p);
    let m = lo + if y < n { y } else { p - 1 - y };
    m.clamp(0, len as i128 - 1) as usize
}

/// Prefix sum of the mirrored, clamped sequence starting at `lo`: the sum of the first `t`
/// positions of the period, where `t` can be negative (the sequence extends both ways with
/// period `2 * (hi - lo)`). `prefix[k]` is the sum of the image's first `k` pixels.
fn mirror_g(t: i128, prefix: &[u32], len: usize, lo: i128, hi: i128) -> i128 {
    let w = len as i128;
    let n = hi - lo;
    if n <= 0 || w <= 0 {
        return 0;
    }
    let p = 2 * n;
    let q = t.div_euclid(p);
    let rem = t.rem_euclid(p);
    let slack_l = (-lo).max(0);
    let slack_r = (hi - w).max(0);
    let first = i128::from(prefix[1] - prefix[0]);
    let last = i128::from(prefix[len] - prefix[len - 1]);
    let total = i128::from(prefix[len]);
    let pref_a = |t: i128| -> i128 {
        if t <= 0 {
            0
        } else if t <= slack_l {
            t * first
        } else if t <= slack_l + w {
            slack_l * first + i128::from(prefix[(t - slack_l) as usize])
        } else {
            slack_l * first + total + (t - slack_l - w) * last
        }
    };
    let f = if rem <= n {
        pref_a(rem)
    } else {
        2 * pref_a(n) - pref_a(p - rem)
    };
    let period_sum = 2 * (total + slack_l * first + slack_r * last);
    q * period_sum + f
}

/// Sum of the mirrored, clamped sequence over `[a, b]` (inclusive image pixel coordinates).
fn mirror_range_sum(prefix: &[u32], len: usize, lo: i128, hi: i128, a: i128, b: i128) -> i128 {
    mirror_g(b + 1 - lo, prefix, len, lo, hi) - mirror_g(a - lo, prefix, len, lo, hi)
}

fn box_blur_h_mirror(src: &[u8], dst: &mut [u8], w: usize, h: usize, r: usize, lo: i128, hi: i128) {
    let n = 2 * r as i128 + 1;
    let r = r as i128;
    let mut prefix = vec![0u32; w + 1];
    for y in 0..h {
        let row = &src[y * w..(y + 1) * w];
        let mut acc = 0u32;
        for (p, &v) in prefix.iter_mut().skip(1).zip(row) {
            acc += u32::from(v);
            *p = acc;
        }
        let out = &mut dst[y * w..(y + 1) * w];
        let mut sum = mirror_range_sum(&prefix, w, lo, hi, -r, r);
        for (x, slot) in out.iter_mut().enumerate() {
            *slot = ((sum + n / 2) / n).clamp(0, 255) as u8;
            if x + 1 < w {
                let xi = x as i128;
                sum -= i128::from(row[mirror_index(xi - r, lo, hi, w)]);
                sum += i128::from(row[mirror_index(xi + r + 1, lo, hi, w)]);
            }
        }
    }
}

fn box_blur_v_mirror(src: &[u8], dst: &mut [u8], w: usize, h: usize, r: usize, lo: i128, hi: i128) {
    let n = 2 * r as i128 + 1;
    let r = r as i128;
    let mut prefix = vec![0u32; h + 1];
    for x in 0..w {
        let mut acc = 0u32;
        for y in 0..h {
            acc += u32::from(src[y * w + x]);
            prefix[y + 1] = acc;
        }
        let mut sum = mirror_range_sum(&prefix, h, lo, hi, -r, r);
        for y in 0..h {
            dst[y * w + x] = ((sum + n / 2) / n).clamp(0, 255) as u8;
            if y + 1 < h {
                let yi = y as i128;
                sum -= i128::from(src[mirror_index(yi - r, lo, hi, h) * w + x]);
                sum += i128::from(src[mirror_index(yi + r + 1, lo, hi, h) * w + x]);
            }
        }
    }
}

/// Blurs one 8-bit plane by a Gaussian of standard deviation `sigma` (device px), sampling
/// with the mirror edge mode at the border box `x` / `y` bounds.
fn blur_plane_mirror(
    plane: &mut [u8],
    tmp: &mut [u8],
    w: usize,
    h: usize,
    sigma: f32,
    x: (i128, i128),
    y: (i128, i128),
) {
    for r in box_blur_radii(sigma).into_iter().filter(|&r| r > 0) {
        box_blur_h_mirror(plane, tmp, w, h, r, x.0, x.1);
        box_blur_v_mirror(tmp, plane, w, h, r, y.0, y.1);
    }
}

/// `blur()` on a backdrop image: blurs the four premultiplied channels alike, mirroring at
/// the border box `mirror`.
fn blur_mirror(pm: &mut Pixmap, sigma: f32, mirror: [(i128, i128); 2]) {
    if box_blur_radii(sigma).iter().all(|&r| r == 0) {
        return;
    }
    let (w, h) = (pm.width() as usize, pm.height() as usize);
    let mut plane = vec![0u8; w * h];
    let mut tmp = vec![0u8; w * h];
    for ch in 0..4 {
        for (p, px) in plane.iter_mut().zip(pm.data().chunks_exact(4)) {
            *p = px[ch];
        }
        blur_plane_mirror(&mut plane, &mut tmp, w, h, sigma, mirror[0], mirror[1]);
        for (p, px) in plane.iter().zip(pm.data_mut().chunks_exact_mut(4)) {
            px[ch] = *p;
        }
    }
}

/// `drop-shadow()`: the alpha of `pm` moved by (`dx`, `dy`) device px, blurred (Filter
/// Effects 1: transparent beyond the image), tinted with `color` and painted below the
/// content.
fn drop_shadow(pm: &mut Pixmap, dx: i32, dy: i32, sigma: f32, color: Color) {
    let (w, h) = (pm.width() as usize, pm.height() as usize);
    let mut shadow = vec![0u8; w * h];
    let (xs, ys) = (shifted_span(dx, w), shifted_span(dy, h));
    for y in ys {
        let sy = (y as i64 - i64::from(dy)) as usize;
        for x in xs.clone() {
            let sx = (x as i64 - i64::from(dx)) as usize;
            shadow[y * w + x] = pm.data()[(sy * w + sx) * 4 + 3];
        }
    }
    let mut tmp = vec![0u8; w * h];
    blur_plane(&mut shadow, &mut tmp, w, h, sigma);
    composite_shadow(pm, &shadow, color);
}

/// `drop-shadow()` on a backdrop image (Filter Effects 2 §3): the alpha of `pm` blurred with
/// the mirror edge mode at the border box `mirror`, then moved by (`dx`, `dy`) device px,
/// tinted and painted below the backdrop image.
fn drop_shadow_mirror(
    pm: &mut Pixmap,
    dx: i32,
    dy: i32,
    sigma: f32,
    color: Color,
    mirror: [(i128, i128); 2],
) {
    let (w, h) = (pm.width() as usize, pm.height() as usize);
    let mut alpha = vec![0u8; w * h];
    for (a, px) in alpha.iter_mut().zip(pm.data().chunks_exact(4)) {
        *a = px[3];
    }
    if box_blur_radii(sigma).iter().any(|&r| r > 0) {
        let mut tmp = vec![0u8; w * h];
        blur_plane_mirror(&mut alpha, &mut tmp, w, h, sigma, mirror[0], mirror[1]);
    }
    let mut shadow = vec![0u8; w * h];
    let (xs, ys) = (shifted_span(dx, w), shifted_span(dy, h));
    for y in ys {
        let sy = (y as i64 - i64::from(dy)) as usize;
        for x in xs.clone() {
            let sx = (x as i64 - i64::from(dx)) as usize;
            shadow[y * w + x] = alpha[sy * w + sx];
        }
    }
    composite_shadow(pm, &shadow, color);
}
