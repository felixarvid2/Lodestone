//! Intra prediction of one transform block (specification section 7.11.2).

use crate::tables::*;

pub(crate) const DC_PRED: u8 = 0;
pub(crate) const V_PRED: u8 = 1;
pub(crate) const D67_PRED: u8 = 8;
pub(crate) const SMOOTH_PRED: u8 = 9;
pub(crate) const SMOOTH_V_PRED: u8 = 10;
pub(crate) const SMOOTH_H_PRED: u8 = 11;
pub(crate) const PAETH_PRED: u8 = 12;

/// Where index 0 of an edge array is; upsampling writes down to index -2.
const OFF: usize = 16;
type Edge = [u16; OFF + 288];

/// The block to predict and what is decoded around it.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Intra {
    pub x: usize,
    pub y: usize,
    pub log2w: u32,
    pub log2h: u32,
    pub mode: u8,
    pub have_left: bool,
    pub have_above: bool,
    pub have_above_right: bool,
    pub have_below_left: bool,
    /// The last column and row of the decoded area of the plane.
    pub max_x: usize,
    pub max_y: usize,
    pub angle_delta: i32,
    /// A neighbour used a smooth mode (`get_filter_type`).
    pub smooth_neighbor: bool,
    pub edge_filter: bool,
    pub filter_mode: Option<u8>,
    pub bit_depth: u32,
}

pub(crate) fn predict(p: &Intra, plane: &mut [u16], stride: usize) {
    let (x, y) = (p.x, p.y);
    let (w, h) = (1usize << p.log2w, 1usize << p.log2h);
    let mut above: Edge = [0; OFF + 288];
    let mut left: Edge = [0; OFF + 288];
    let base = 1u16 << (p.bit_depth - 1);
    let n = w + h;

    if p.have_above {
        let limit = p
            .max_x
            .min(x + if p.have_above_right { 2 * w } else { w } - 1);
        let row = &plane[(y - 1) * stride..][..limit + 1];
        let take = (limit + 1 - x).min(n);
        above[OFF..OFF + take].copy_from_slice(&row[x..x + take]);
        above[OFF + take..OFF + n].fill(row[limit]);
    } else if p.have_left {
        above[OFF..OFF + n].fill(plane[y * stride + x - 1]);
    } else {
        above[OFF..OFF + n].fill(base - 1);
    }
    if p.have_left {
        let limit = p
            .max_y
            .min(y + if p.have_below_left { 2 * h } else { h } - 1);
        for i in 0..n {
            left[OFF + i] = plane[limit.min(y + i) * stride + x - 1];
        }
    } else if p.have_above {
        left[OFF..OFF + n].fill(plane[(y - 1) * stride + x]);
    } else {
        left[OFF..OFF + n].fill(base + 1);
    }
    let corner = match (p.have_above, p.have_left) {
        (true, true) => plane[(y - 1) * stride + x - 1],
        (true, false) => plane[(y - 1) * stride + x],
        (false, true) => plane[y * stride + x - 1],
        (false, false) => base,
    };
    above[OFF - 1] = corner;
    left[OFF - 1] = corner;

    let dst = &mut plane[y * stride + x..];
    if let Some(mode) = p.filter_mode {
        recursive(
            dst,
            stride,
            w,
            h,
            usize::from(mode),
            &above,
            &left,
            p.bit_depth,
        );
    } else if p.mode >= V_PRED && p.mode <= D67_PRED {
        directional(p, dst, stride, w, h, &mut above, &mut left);
    } else if p.mode >= SMOOTH_PRED && p.mode <= SMOOTH_H_PRED {
        smooth(p.mode, dst, stride, w, h, &above[OFF..], &left[OFF..]);
    } else if p.mode == DC_PRED {
        let sum = |e: &Edge, n: usize| e[OFF..OFF + n].iter().map(|&v| u32::from(v)).sum::<u32>();
        let value = match (p.have_left, p.have_above) {
            (true, true) => (sum(&left, h) + sum(&above, w) + (n as u32 >> 1)) / n as u32,
            (true, false) => (sum(&left, h) + (h as u32 >> 1)) >> p.log2h,
            (false, true) => (sum(&above, w) + (w as u32 >> 1)) >> p.log2w,
            (false, false) => u32::from(base),
        };
        for row in dst.chunks_mut(stride).take(h) {
            row[..w].fill(value as u16);
        }
    } else {
        debug_assert_eq!(p.mode, PAETH_PRED);
        let top_left = i32::from(corner);
        for (row, &l) in dst.chunks_mut(stride).zip(&left[OFF..OFF + h]) {
            let l = i32::from(l);
            for (d, &a) in row[..w].iter_mut().zip(&above[OFF..OFF + w]) {
                let a = i32::from(a);
                let b = a + l - top_left;
                let (pl, pt, ptl) = ((b - l).abs(), (b - a).abs(), (b - top_left).abs());
                *d = if pl <= pt && pl <= ptl {
                    l as u16
                } else if pt <= ptl {
                    a as u16
                } else {
                    top_left as u16
                };
            }
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn recursive(
    dst: &mut [u16],
    stride: usize,
    w: usize,
    h: usize,
    mode: usize,
    above: &Edge,
    left: &Edge,
    bit_depth: u32,
) {
    let max = (1i32 << bit_depth) - 1;
    let taps = &INTRA_FILTER_TAPS[mode];
    for i2 in 0..h / 2 {
        for j4 in 0..w / 4 {
            let mut p = [0i32; 7];
            for (i, p) in p.iter_mut().enumerate() {
                *p = i32::from(if i < 5 {
                    if i2 == 0 {
                        above[OFF + (j4 * 4) + i - 1]
                    } else if j4 == 0 && i == 0 {
                        left[OFF + i2 * 2 - 1]
                    } else {
                        dst[(i2 * 2 - 1) * stride + j4 * 4 + i - 1]
                    }
                } else if j4 == 0 {
                    left[OFF + i2 * 2 + i - 5]
                } else {
                    dst[(i2 * 2 + i - 5) * stride + j4 * 4 - 1]
                });
            }
            for (k, taps) in taps.iter().enumerate() {
                let pr: i32 = taps.iter().zip(p).map(|(&t, p)| i32::from(t) * p).sum();
                // Round2Signed( pr, 4 ), then Clip1.
                let v = if pr >= 0 {
                    (pr + 8) >> 4
                } else {
                    -((-pr + 8) >> 4)
                };
                dst[(i2 * 2 + (k >> 2)) * stride + j4 * 4 + (k & 3)] = v.clamp(0, max) as u16;
            }
        }
    }
}

fn smooth_weights(n: usize) -> &'static [u16] {
    match n {
        4 => &SM_WEIGHTS_TX_4X4,
        8 => &SM_WEIGHTS_TX_8X8,
        16 => &SM_WEIGHTS_TX_16X16,
        32 => &SM_WEIGHTS_TX_32X32,
        _ => &SM_WEIGHTS_TX_64X64,
    }
}

fn smooth(
    mode: u8,
    dst: &mut [u16],
    stride: usize,
    w: usize,
    h: usize,
    above: &[u16],
    left: &[u16],
) {
    let (wx, wy) = (smooth_weights(w), smooth_weights(h));
    let above = &above[..w];
    let right = u32::from(above[w - 1]);
    let bottom = u32::from(left[h - 1]);
    for (i, row) in dst.chunks_mut(stride).take(h).enumerate() {
        let row = &mut row[..w];
        let l = u32::from(left[i]);
        let y = u32::from(wy[i]);
        let below = (256 - y) * bottom;
        match mode {
            SMOOTH_PRED => {
                for ((d, &a), &x) in row.iter_mut().zip(above).zip(wx) {
                    let x = u32::from(x);
                    let v = y * u32::from(a) + below + x * l + (256 - x) * right;
                    *d = ((v + 256) >> 9) as u16;
                }
            }
            SMOOTH_V_PRED => {
                for (d, &a) in row.iter_mut().zip(above) {
                    *d = ((y * u32::from(a) + below + 128) >> 8) as u16;
                }
            }
            _ => {
                for (d, &x) in row.iter_mut().zip(wx) {
                    let x = u32::from(x);
                    *d = ((x * l + (256 - x) * right + 128) >> 8) as u16;
                }
            }
        }
    }
}

fn edge_strength(w: usize, h: usize, smooth: bool, delta: i32) -> usize {
    let d = delta.abs();
    let blk = w + h;
    let at = |steps: &[(i32, usize)]| {
        steps
            .iter()
            .rev()
            .find(|&&(t, _)| d >= t)
            .map_or(0, |&(_, s)| s)
    };
    if !smooth {
        match blk {
            ..=8 => at(&[(56, 1)]),
            9..=16 => at(&[(40, 1)]),
            17..=24 => at(&[(8, 1), (16, 2), (32, 3)]),
            25..=32 => at(&[(0, 1), (4, 2), (32, 3)]),
            _ => 3,
        }
    } else {
        match blk {
            ..=8 => at(&[(40, 1), (64, 2)]),
            9..=16 => at(&[(20, 1), (48, 2)]),
            17..=24 => at(&[(4, 3)]),
            _ => 3,
        }
    }
}

/// The intra edge filter over `edge[-1 .. size - 1]`.
fn filter_edge(edge: &mut Edge, size: usize, strength: usize) {
    if strength == 0 {
        return;
    }
    const KERNEL: [[u32; 5]; 3] = [[0, 4, 8, 4, 0], [0, 5, 6, 5, 0], [2, 4, 4, 4, 2]];
    let mut copy = [0u16; 160];
    copy[..size].copy_from_slice(&edge[OFF - 1..OFF - 1 + size]);
    for i in 1..size {
        let s: u32 = KERNEL[strength - 1]
            .iter()
            .enumerate()
            .map(|(j, &k)| k * u32::from(copy[(i + j).saturating_sub(2).min(size - 1)]))
            .sum();
        edge[OFF - 1 + i] = ((s + 8) >> 4) as u16;
    }
}

fn upsample(edge: &mut Edge, n: usize, bit_depth: u32) {
    let mut dup = [0u16; 160];
    dup[0] = edge[OFF - 1];
    dup[1..n + 2].copy_from_slice(&edge[OFF - 1..OFF + n]);
    dup[n + 2] = edge[OFF + n - 1];
    edge[OFF - 2] = dup[0];
    let max = (1i32 << bit_depth) - 1;
    for i in 0..n {
        let v = |k: usize| i32::from(dup[i + k]);
        let s = -v(0) + 9 * v(1) + 9 * v(2) - v(3);
        edge[OFF + 2 * i - 1] = ((s + 8) >> 4).clamp(0, max) as u16;
        edge[OFF + 2 * i] = dup[i + 2];
    }
}

fn directional(
    p: &Intra,
    dst: &mut [u16],
    stride: usize,
    w: usize,
    h: usize,
    above: &mut Edge,
    left: &mut Edge,
) {
    let angle = i32::from(MODE_TO_ANGLE[usize::from(p.mode)]) + p.angle_delta * 3;
    let (mut up_above, mut up_left) = (0u32, 0u32);
    if p.edge_filter && angle != 90 && angle != 180 {
        if angle > 90 && angle < 180 && w + h >= 24 {
            let s = u32::from(left[OFF]) * 5
                + u32::from(above[OFF - 1]) * 6
                + u32::from(above[OFF]) * 5;
            above[OFF - 1] = ((s + 8) >> 4) as u16;
            left[OFF - 1] = above[OFF - 1];
        }
        if p.have_above {
            let strength = edge_strength(w, h, p.smooth_neighbor, angle - 90);
            let px = w.min(p.max_x + 1 - p.x) + if angle < 90 { h } else { 0 } + 1;
            filter_edge(above, px, strength);
        }
        if p.have_left {
            let strength = edge_strength(w, h, p.smooth_neighbor, angle - 180);
            let px = h.min(p.max_y + 1 - p.y) + if angle > 180 { w } else { 0 } + 1;
            filter_edge(left, px, strength);
        }
        let limit = if p.smooth_neighbor { 8 } else { 16 };
        let use_up = |delta: i32| delta != 0 && delta.abs() < 40 && w + h <= limit;
        if use_up(angle - 90) {
            up_above = 1;
            upsample(above, w + if angle < 90 { h } else { 0 }, p.bit_depth);
        }
        if use_up(angle - 180) {
            up_left = 1;
            upsample(left, h + if angle > 180 { w } else { 0 }, p.bit_depth);
        }
    }
    let derivative = |a: i32| {
        DR_INTRA_DERIVATIVE
            .get(a as usize)
            .map_or(0, |&v| i32::from(v))
    };
    let mix = |e: &Edge, base: i32, shift: i32| {
        let i = (OFF as i32 + base) as usize & 511;
        let a = u32::from(e.get(i).copied().unwrap_or(0));
        let b = u32::from(e.get(i + 1).copied().unwrap_or(0));
        ((a * (32 - shift) as u32 + b * shift as u32 + 16) >> 5) as u16
    };
    if angle == 90 {
        for row in dst.chunks_mut(stride).take(h) {
            row[..w].copy_from_slice(&above[OFF..OFF + w]);
        }
    } else if angle == 180 {
        for (row, &l) in dst.chunks_mut(stride).zip(&left[OFF..OFF + h]) {
            row[..w].fill(l);
        }
    } else if angle < 90 {
        let dx = derivative(angle);
        let max_base = ((w + h - 1) << up_above) as i32;
        let end = above[OFF + max_base as usize];
        for (i, row) in dst.chunks_mut(stride).take(h).enumerate() {
            let idx = (i as i32 + 1) * dx;
            let start = idx >> (6 - up_above);
            let shift = ((idx << up_above) >> 1) & 0x1f;
            let row = &mut row[..w];
            // The columns whose base is inside the edge; the rest repeat its last sample.
            let inside = ((max_base - start).max(0) as usize)
                .div_ceil(1 << up_above)
                .min(w);
            if up_above == 0 && inside > 0 {
                let from = OFF + start as usize;
                let edge = &above[from..from + inside + 1];
                for (d, pair) in row.iter_mut().zip(edge.windows(2)) {
                    *d = ((u32::from(pair[0]) * (32 - shift) as u32
                        + u32::from(pair[1]) * shift as u32
                        + 16)
                        >> 5) as u16;
                }
            } else {
                for (j, d) in row[..inside].iter_mut().enumerate() {
                    *d = mix(above, start + ((j as i32) << up_above), shift);
                }
            }
            row[inside..].fill(end);
        }
    } else if angle < 180 {
        let dx = derivative(180 - angle);
        let dy = derivative(angle - 90);
        for (i, row) in dst.chunks_mut(stride).take(h).enumerate() {
            for (j, d) in row[..w].iter_mut().enumerate() {
                let idx = ((j as i32) << 6) - (i as i32 + 1) * dx;
                let base = idx >> (6 - up_above);
                *d = if base >= -(1 << up_above) {
                    mix(above, base, ((idx << up_above) >> 1) & 0x1f)
                } else {
                    let idx = ((i as i32) << 6) - (j as i32 + 1) * dy;
                    mix(left, idx >> (6 - up_left), ((idx << up_left) >> 1) & 0x1f)
                };
            }
        }
    } else {
        let dy = derivative(270 - angle);
        for (i, row) in dst.chunks_mut(stride).take(h).enumerate() {
            for (j, d) in row[..w].iter_mut().enumerate() {
                let idx = (j as i32 + 1) * dy;
                let base = (idx >> (6 - up_left)) + ((i as i32) << up_left);
                *d = mix(left, base, ((idx << up_left) >> 1) & 0x1f);
            }
        }
    }
}
