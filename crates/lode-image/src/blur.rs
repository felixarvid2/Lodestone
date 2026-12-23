//! The Gaussian blur of shadows and filters as three box blurs over planes of bytes.

/// Box widths of three successive box blurs approximating a Gaussian of standard deviation
/// `sigma` (device px), as radii (half widths): the classic "boxes for Gaussian" construction.
#[must_use]
pub fn box_blur_radii(sigma: f32) -> [usize; 3] {
    if !(sigma.is_finite() && sigma > 0.0) {
        return [0; 3];
    }
    let s2 = f64::from(sigma) * f64::from(sigma);
    let ideal = (12.0 * s2 / 3.0 + 1.0).sqrt();
    let mut wl = ideal.floor() as i64;
    if wl % 2 == 0 {
        wl -= 1;
    }
    let wl = wl.max(1);
    let wu = wl + 2;
    let wlf = wl as f64;
    let m = ((12.0 * s2 - 3.0 * wlf * wlf - 12.0 * wlf - 9.0) / (-4.0 * wlf - 4.0)).round() as i64;
    let w = |i: i64| if i < m { wl } else { wu };
    [0, 1, 2].map(|i| ((w(i) - 1) / 2) as usize)
}

/// One horizontal box blur of radius `r` over `w` x `h` bytes (zero beyond the edges).
pub fn box_blur_h(src: &[u8], dst: &mut [u8], w: usize, h: usize, r: usize) {
    let n = (2 * r + 1) as u32;
    for y in 0..h {
        let row = &src[y * w..(y + 1) * w];
        let out = &mut dst[y * w..(y + 1) * w];
        let mut sum: u32 = row.iter().take(r).map(|&v| u32::from(v)).sum();
        for x in 0..w {
            if x + r < w {
                sum += u32::from(row[x + r]);
            }
            if x > r {
                sum -= u32::from(row[x - r - 1]);
            }
            out[x] = ((sum + n / 2) / n) as u8;
        }
    }
}

/// One vertical box blur of radius `r`, the column-wise counterpart of [`box_blur_h`].
pub fn box_blur_v(src: &[u8], dst: &mut [u8], w: usize, h: usize, r: usize) {
    let n = (2 * r + 1) as u32;
    let mut sums = vec![0u32; w];
    for y in 0..r.min(h) {
        for (s, &v) in sums.iter_mut().zip(&src[y * w..(y + 1) * w]) {
            *s += u32::from(v);
        }
    }
    for y in 0..h {
        if y + r < h {
            for (s, &v) in sums.iter_mut().zip(&src[(y + r) * w..(y + r + 1) * w]) {
                *s += u32::from(v);
            }
        }
        if y > r {
            for (s, &v) in sums.iter_mut().zip(&src[(y - r - 1) * w..(y - r) * w]) {
                *s -= u32::from(v);
            }
        }
        for (o, &s) in dst[y * w..(y + 1) * w].iter_mut().zip(&sums) {
            *o = ((s + n / 2) / n) as u8;
        }
    }
}
