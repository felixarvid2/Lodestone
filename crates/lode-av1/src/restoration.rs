//! Loop restoration (specification section 7.17): Wiener and self-guided filters.

use crate::frame::{Frame, LrUnit, PlaneBuf};
use crate::headers::{FrameHeader, RESTORE_NONE, RESTORE_SGRPROJ, RESTORE_WIENER};
use crate::tables::SGR_PARAMS;

/// Samples around a block that the filters read.
const PAD: usize = 3;

/// `output` starts as a copy of `cdef`; `deblocked` is the frame before CDEF, which supplies the
/// rows just outside each stripe. Both are already upscaled.
pub(crate) fn restore(
    frame: &Frame,
    deblocked: &[PlaneBuf; 3],
    cdef: &[PlaneBuf; 3],
    output: &mut [PlaneBuf; 3],
    hdr: &FrameHeader,
    bit_depth: u32,
) {
    let mut work = Work::default();
    for plane in 0..frame.num_planes {
        if hdr.lr_type[plane] == RESTORE_NONE {
            continue;
        }
        let (sx, sy) = if plane == 0 {
            (0, 0)
        } else {
            (frame.ss_x, frame.ss_y)
        };
        let width = (hdr.upscaled_width as usize + sx) >> sx;
        let height = (hdr.frame_height as usize + sy) >> sy;
        let unit = hdr.lr_size[plane];
        let lr = &frame.lr[plane];
        let stripe_height = 64 >> sy;
        let offset = 8 >> sy;
        let mut y = 0;
        while y < height {
            let stripe = (y + offset) / stripe_height;
            let unit_row = ((y + offset) / unit).min(lr.unit_rows - 1);
            let stripe_end = (stripe + 1) * stripe_height - offset;
            // The last row of units takes the rest of the plane.
            let unit_end = if unit_row + 1 == lr.unit_rows {
                height
            } else {
                (unit_row + 1) * unit - offset
            };
            let next = stripe_end.min(unit_end).min(height);
            let mut x = 0;
            for unit_col in 0..lr.unit_cols {
                let end = if unit_col + 1 == lr.unit_cols {
                    width
                } else {
                    ((unit_col + 1) * unit).min(width)
                };
                if end <= x {
                    break;
                }
                let info = lr.units[unit_row * lr.unit_cols + unit_col];
                if info.kind != RESTORE_NONE {
                    let rect = Rect {
                        x,
                        y,
                        w: end - x,
                        h: next - y,
                    };
                    let stripe_start = (stripe * stripe_height) as isize - offset as isize;
                    work.load(
                        &deblocked[plane],
                        &cdef[plane],
                        &rect,
                        (width, height),
                        (stripe_start, stripe_start + stripe_height as isize - 1),
                    );
                    match info.kind {
                        RESTORE_WIENER => work.wiener(&info, &rect, &mut output[plane], bit_depth),
                        RESTORE_SGRPROJ => {
                            work.self_guided(&info, &rect, &mut output[plane], bit_depth)
                        }
                        _ => {}
                    }
                }
                x = end;
            }
            y = next;
        }
    }
}

struct Rect {
    x: usize,
    y: usize,
    w: usize,
    h: usize,
}

#[derive(Default)]
struct Work {
    /// The block with `PAD` samples around it.
    source: Vec<i32>,
    stride: usize,
    temp: Vec<i32>,
    flt: [Vec<i32>; 2],
    a: Vec<i32>,
    b: Vec<i32>,
    sum: Vec<u32>,
    sum_sq: Vec<u32>,
}

impl Work {
    fn load(
        &mut self,
        deblocked: &PlaneBuf,
        cdef: &PlaneBuf,
        r: &Rect,
        (width, height): (usize, usize),
        (start, end): (isize, isize),
    ) {
        self.stride = r.w + 2 * PAD;
        self.source.clear();
        self.source.resize(self.stride * (r.h + 2 * PAD), 0);
        for (i, row) in self.source.chunks_mut(self.stride).enumerate() {
            let y = (r.y as isize + i as isize - PAD as isize).clamp(0, height as isize - 1);
            let (plane, y) = if y < start {
                (deblocked, y.max(start - 2))
            } else if y > end {
                (deblocked, y.min(end + 2))
            } else {
                (cdef, y)
            };
            let from = &plane.data[y as usize * plane.stride..][..width];
            for (j, v) in row.iter_mut().enumerate() {
                let x = (r.x + j).saturating_sub(PAD).min(width - 1);
                *v = i32::from(from[x]);
            }
        }
    }

    fn wiener(&mut self, unit: &LrUnit, r: &Rect, output: &mut PlaneBuf, bit_depth: u32) {
        let taps = |c: [i8; 3]| {
            let [a, b, d] = c.map(i32::from);
            [a, b, d, 128 - 2 * (a + b + d), d, b, a]
        };
        let vertical = taps(unit.wiener[0]);
        let horizontal = taps(unit.wiener[1]);
        let (round0, round1) = if bit_depth == 12 { (5, 9) } else { (3, 11) };
        let offset = 1 << (bit_depth + 7 - round0 - 1);
        let limit = (1 << (bit_depth + 1 + 7 - round0)) - 1;
        let max = (1 << bit_depth) - 1;
        self.temp.clear();
        for row in self.source.chunks(self.stride).take(r.h + 6) {
            for window in row.windows(7).take(r.w) {
                let sum: i32 = window.iter().zip(&horizontal).map(|(&s, &t)| s * t).sum();
                let v = (sum + (1 << (round0 - 1))) >> round0;
                self.temp.push(v.clamp(-offset, limit - offset));
            }
        }
        for i in 0..r.h {
            let out = &mut output.data[(r.y + i) * output.stride + r.x..][..r.w];
            for (j, out) in out.iter_mut().enumerate() {
                let mut sum = 0;
                for (k, &t) in vertical.iter().enumerate() {
                    sum += self.temp[(i + k) * r.w + j] * t;
                }
                *out = ((sum + (1 << (round1 - 1))) >> round1).clamp(0, max) as u16;
            }
        }
    }

    fn self_guided(&mut self, unit: &LrUnit, r: &Rect, output: &mut PlaneBuf, bit_depth: u32) {
        // Integral images of the samples and their squares. Box sums fit in 32 bits, so the
        // totals may wrap.
        let stride = self.stride + 1;
        let rows = r.h + 2 * PAD + 1;
        self.sum.clear();
        self.sum.resize(stride * rows, 0);
        self.sum_sq.clear();
        self.sum_sq.resize(stride * rows, 0);
        for (i, row) in self.source.chunks(self.stride).enumerate() {
            let (mut s, mut q) = (0u32, 0u32);
            for (j, &v) in row.iter().enumerate() {
                let v = v as u32;
                s = s.wrapping_add(v);
                q = q.wrapping_add(v * v);
                let at = (i + 1) * stride + j + 1;
                self.sum[at] = self.sum[at - stride].wrapping_add(s);
                self.sum_sq[at] = self.sum_sq[at - stride].wrapping_add(q);
            }
        }
        let set = usize::from(unit.sgr_set);
        let mut used = [false; 2];
        for pass in 0..2 {
            let radius = usize::from(SGR_PARAMS[set][pass * 2]);
            if radius == 0 {
                continue;
            }
            used[pass] = true;
            self.guided_pass(
                pass,
                radius,
                u64::from(SGR_PARAMS[set][pass * 2 + 1]),
                r,
                bit_depth,
            );
        }
        let w0 = i64::from(unit.sgr_xqd[0]);
        let w1 = i64::from(unit.sgr_xqd[1]);
        let w2 = (1 << 7) - w0 - w1;
        let max = (1i64 << bit_depth) - 1;
        for i in 0..r.h {
            let source = &self.source[(i + PAD) * self.stride + PAD..][..r.w];
            let out = &mut output.data[(r.y + i) * output.stride + r.x..][..r.w];
            for (j, (out, &s)) in out.iter_mut().zip(source).enumerate() {
                let u = i64::from(s) << 4;
                let filtered = |pass: usize| {
                    if used[pass] {
                        i64::from(self.flt[pass][i * r.w + j])
                    } else {
                        u
                    }
                };
                let v = w1 * u + w0 * filtered(0) + w2 * filtered(1);
                *out = ((v + (1 << 10)) >> 11).clamp(0, max) as u16;
            }
        }
    }

    fn guided_pass(&mut self, pass: usize, radius: usize, eps: u64, r: &Rect, bit_depth: u32) {
        let n = ((2 * radius + 1) * (2 * radius + 1)) as u64;
        let n2e = n * n * eps;
        let scale = ((1u64 << 20) + n2e / 2) / n2e.max(1);
        let one_over_n = ((1u64 << 12) + n / 2) / n;
        let stride = self.stride + 1;
        // A and B for the block and one sample around it.
        let width = r.w + 2;
        self.a.clear();
        self.b.clear();
        for i in 0..r.h + 2 {
            // Top of the box in the integral image.
            let top = (i + PAD - 1 - radius) * stride;
            let bottom = top + (2 * radius + 1) * stride;
            for j in 0..width {
                let left = j + PAD - 1 - radius;
                let right = left + 2 * radius + 1;
                let boxed = |t: &[u32]| {
                    t[bottom + right]
                        .wrapping_sub(t[bottom + left])
                        .wrapping_sub(t[top + right])
                        .wrapping_add(t[top + left])
                };
                let mut a = u64::from(boxed(&self.sum_sq));
                let b = u64::from(boxed(&self.sum));
                let shift = bit_depth - 8;
                a = (a + ((1 << (2 * shift)) >> 1)) >> (2 * shift);
                let d = (b + ((1 << shift) >> 1)) >> shift;
                let p = (a * n).saturating_sub(d * d);
                let z = (p * scale + (1 << 19)) >> 20;
                let a2 = if z >= 255 {
                    256
                } else if z == 0 {
                    1
                } else {
                    ((z << 8) + z / 2) / (z + 1)
                };
                self.a.push(a2 as i32);
                self.b
                    .push((((256 - a2) * b * one_over_n + (1 << 11)) >> 12) as i32);
            }
        }
        let out = &mut self.flt[pass];
        out.clear();
        for i in 0..r.h {
            let shift = if pass == 0 && i & 1 != 0 { 4 } else { 5 };
            let source = &self.source[(i + PAD) * self.stride + PAD..][..r.w];
            // Rows of A and B above, at and below this one, from one column to the left.
            let above = i * width;
            let at = above + width;
            let below = at + width;
            let weighted = |t: &[i32], j: usize| -> i64 {
                let row = |start: usize| -> [i64; 3] {
                    std::array::from_fn(|k| i64::from(t[start + j + k]))
                };
                let (u, m, d) = (row(above), row(at), row(below));
                if pass == 1 {
                    4 * (m[0] + m[1] + m[2] + u[1] + d[1]) + 3 * (u[0] + u[2] + d[0] + d[2])
                } else if i & 1 == 0 {
                    6 * (u[1] + d[1]) + 5 * (u[0] + u[2] + d[0] + d[2])
                } else {
                    6 * m[1] + 5 * (m[0] + m[2])
                }
            };
            for (j, &s) in source.iter().enumerate() {
                let v = weighted(&self.a, j) * i64::from(s) + weighted(&self.b, j);
                let bits = 8 + shift - 4;
                out.push(((v + (1 << (bits - 1))) >> bits) as i32);
            }
        }
    }
}
