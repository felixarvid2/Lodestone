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

/// The rounded mean of the `2 r + 1` bytes in a box, from their sum.
#[derive(Clone, Copy, Debug)]
pub struct BoxMean {
    n: u32,
    /// `2^32 / n`, rounded up; 0 when `n` is too large for the product to be exact.
    inverse: u64,
}

impl BoxMean {
    #[must_use]
    pub fn new(r: usize) -> BoxMean {
        let n = (2 * r + 1) as u32;
        // `sum + n / 2` is below `256 n`, and the rounding adds less than `n / 2^32` of it: below
        // the distance to the next quotient, `1 / n`, as long as `256 n^2` is below `2^32`.
        let exact = n < 4096;
        BoxMean {
            n,
            inverse: if exact {
                (1u64 << 32).div_ceil(u64::from(n))
            } else {
                0
            },
        }
    }

    #[must_use]
    pub fn of(self, sum: u32) -> u8 {
        let sum = sum + self.n / 2;
        if self.inverse == 0 {
            return (sum / self.n) as u8;
        }
        ((u64::from(sum) * self.inverse) >> 32) as u8
    }

    /// The mean of each of `sums`.
    pub fn row(self, sums: &[u32], out: &mut [u8]) {
        if self.inverse == 0 {
            for (o, &sum) in out.iter_mut().zip(sums) {
                *o = self.of(sum);
            }
            return;
        }
        // Without the test, so that several go at once.
        let (half, inverse) = (self.n / 2, self.inverse);
        for (o, &sum) in out.iter_mut().zip(sums) {
            *o = ((u64::from(sum + half) * inverse) >> 32) as u8;
        }
    }
}

/// One horizontal box blur of radius `r` over `w` x `h` bytes (zero beyond the edges).
pub fn box_blur_h(src: &[u8], dst: &mut [u8], w: usize, h: usize, r: usize) {
    let mean = BoxMean::new(r);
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
            out[x] = mean.of(sum);
        }
    }
}

/// One vertical box blur of radius `r`, the column-wise counterpart of [`box_blur_h`].
pub fn box_blur_v(src: &[u8], dst: &mut [u8], w: usize, h: usize, r: usize) {
    let mean = BoxMean::new(r);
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
        mean.row(&sums, &mut dst[y * w..(y + 1) * w]);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_mean_is_the_rounded_quotient() {
        for r in (0..200).chain([1000, 2046, 2047, 2048, 5000]) {
            let (mean, n) = (BoxMean::new(r), (2 * r + 1) as u32);
            // Around every step of the quotient.
            for step in 0..=255 {
                for sum in
                    (step * n).saturating_sub(n / 2 + 2)..=(step * n).saturating_sub(n / 2) + 2
                {
                    let sum = sum.min(255 * n);
                    let want = ((sum + n / 2) / n) as u8;
                    assert_eq!(mean.of(sum), want, "{sum} / {n}");
                    let mut out = [0];
                    mean.row(&[sum], &mut out);
                    assert_eq!(out[0], want);
                }
            }
        }
    }
}
