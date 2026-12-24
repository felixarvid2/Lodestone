//! The constrained directional enhancement filter (specification section 7.15).

use crate::frame::{Frame, PlaneBuf};
use crate::headers::FrameHeader;

const DIRECTIONS: [[(isize, isize); 2]; 8] = [
    [(-1, 1), (-2, 2)],
    [(0, 1), (-1, 2)],
    [(0, 1), (0, 2)],
    [(0, 1), (1, 2)],
    [(1, 1), (2, 2)],
    [(1, 0), (2, 1)],
    [(1, 0), (2, 0)],
    [(1, 0), (2, -1)],
];
const UV_DIR: [[[usize; 8]; 2]; 2] = [
    [[0, 1, 2, 3, 4, 5, 6, 7], [1, 2, 2, 2, 3, 4, 6, 0]],
    [[7, 0, 2, 4, 5, 6, 6, 6], [0, 1, 2, 3, 4, 5, 6, 7]],
];

/// The working block: the 8x8 (or smaller) samples with two more around them, in rows of
/// `STRIDE`. Samples outside the frame are marked.
const PAD: usize = 2;
const STRIDE: usize = 16;
const WORK: usize = STRIDE * (8 + 2 * PAD + 1);
/// No sample is this large.
const OUTSIDE: i16 = i16::MAX;

pub(crate) fn cdef(frame: &mut Frame, hdr: &FrameHeader, bit_depth: u32) {
    let used = 1usize << hdr.cdef_bits;
    let nothing = |i: usize| {
        hdr.cdef_y_pri[i] == 0
            && hdr.cdef_y_sec[i] == 0
            && hdr.cdef_uv_pri[i] == 0
            && hdr.cdef_uv_sec[i] == 0
    };
    if (0..used).all(nothing) {
        return;
    }
    // The filter reads the unfiltered frame.
    let source: [PlaneBuf; 3] = frame.planes.clone();
    let coeff_shift = bit_depth - 8;
    let cols = hdr.mi_cols;
    for r in (0..hdr.mi_rows).step_by(2) {
        for c in (0..hdr.mi_cols).step_by(2) {
            let idx = frame.cdef_idx[(r / 16) * frame.cdef_cols + c / 16];
            if idx < 0 {
                continue;
            }
            let idx = idx as usize & 7;
            let skip =
                |r: usize, c: usize| frame.mi[r.min(hdr.mi_rows - 1) * cols + c.min(cols - 1)].skip;
            if skip(r, c) && skip(r + 1, c) && skip(r, c + 1) && skip(r + 1, c + 1) {
                continue;
            }
            let (dir, var) = direction(&source[0], c * 4, r * 4, coeff_shift);
            for (plane, source) in source.iter().enumerate().take(frame.num_planes) {
                let (sx, sy) = if plane == 0 {
                    (0, 0)
                } else {
                    (frame.ss_x, frame.ss_y)
                };
                let (mut pri, sec, damping, dir) = if plane == 0 {
                    let mut pri = i32::from(hdr.cdef_y_pri[idx]) << coeff_shift;
                    let dir = if pri == 0 { 0 } else { dir };
                    let strength = if var >> 6 != 0 {
                        (31 - (var >> 6).leading_zeros() as i32).min(12)
                    } else {
                        0
                    };
                    pri = if var != 0 {
                        (pri * (4 + strength) + 8) >> 4
                    } else {
                        0
                    };
                    (
                        pri,
                        i32::from(hdr.cdef_y_sec[idx]) << coeff_shift,
                        hdr.cdef_damping + coeff_shift,
                        dir,
                    )
                } else {
                    let pri = i32::from(hdr.cdef_uv_pri[idx]) << coeff_shift;
                    let dir = if pri == 0 { 0 } else { UV_DIR[sx][sy][dir] };
                    (
                        pri,
                        i32::from(hdr.cdef_uv_sec[idx]) << coeff_shift,
                        hdr.cdef_damping + coeff_shift - 1,
                        dir,
                    )
                };
                pri = pri.max(0);
                if pri == 0 && sec == 0 {
                    continue;
                }
                let block = Block {
                    x: (c * 4) >> sx,
                    y: (r * 4) >> sy,
                    w: 8 >> sx,
                    h: 8 >> sy,
                    max_x: (hdr.mi_cols * 4) >> sx,
                    max_y: (hdr.mi_rows * 4) >> sy,
                };
                let taps = Taps {
                    pri,
                    sec,
                    damping: damping as i32,
                    dir,
                    odd: ((pri >> coeff_shift) & 1) as usize,
                };
                if block.w == 8 {
                    filter::<8>(source, &mut frame.planes[plane], &block, taps);
                } else {
                    filter::<4>(source, &mut frame.planes[plane], &block, taps);
                }
            }
        }
    }
}

fn direction(luma: &PlaneBuf, x0: usize, y0: usize, coeff_shift: u32) -> (usize, i32) {
    const DIV: [i32; 9] = [0, 840, 420, 280, 210, 168, 140, 120, 105];
    let mut partial = [[0i32; 15]; 8];
    for i in 0..8 {
        let row = &luma.data[(y0 + i) * luma.stride + x0..][..8];
        for (j, &s) in row.iter().enumerate() {
            let x = i32::from(s >> coeff_shift) - 128;
            partial[0][i + j] += x;
            partial[1][i + j / 2] += x;
            partial[2][i] += x;
            partial[3][3 + i - j / 2] += x;
            partial[4][7 + i - j] += x;
            partial[5][3 - i / 2 + j] += x;
            partial[6][j] += x;
            partial[7][i / 2 + j] += x;
        }
    }
    let mut cost = [0i32; 8];
    let square = |v: i32| v.wrapping_mul(v);
    for (&across, &down) in partial[2].iter().zip(&partial[6]).take(8) {
        cost[2] = cost[2].wrapping_add(square(across));
        cost[6] = cost[6].wrapping_add(square(down));
    }
    cost[2] = cost[2].wrapping_mul(DIV[8]);
    cost[6] = cost[6].wrapping_mul(DIV[8]);
    for i in 0..7 {
        for d in [0, 4] {
            let v = square(partial[d][i]).wrapping_add(square(partial[d][14 - i]));
            cost[d] = cost[d].wrapping_add(v.wrapping_mul(DIV[i + 1]));
        }
    }
    cost[0] = cost[0].wrapping_add(square(partial[0][7]).wrapping_mul(DIV[8]));
    cost[4] = cost[4].wrapping_add(square(partial[4][7]).wrapping_mul(DIV[8]));
    for i in (1..8).step_by(2) {
        for j in 0..5 {
            cost[i] = cost[i].wrapping_add(square(partial[i][3 + j]));
        }
        cost[i] = cost[i].wrapping_mul(DIV[8]);
        for j in 0..3 {
            let v = square(partial[i][j]).wrapping_add(square(partial[i][10 - j]));
            cost[i] = cost[i].wrapping_add(v.wrapping_mul(DIV[2 * j + 2]));
        }
    }
    let mut best = 0;
    let mut dir = 0;
    for (i, &c) in cost.iter().enumerate() {
        if c > best {
            best = c;
            dir = i;
        }
    }
    (dir, best.wrapping_sub(cost[(dir + 4) & 7]) >> 10)
}

struct Block {
    x: usize,
    y: usize,
    w: usize,
    h: usize,
    /// The size of the decoded area of the plane.
    max_x: usize,
    max_y: usize,
}

struct Taps {
    pri: i32,
    sec: i32,
    damping: i32,
    dir: usize,
    odd: usize,
}

/// Filters the block of width `N`, a row of samples at a time.
fn filter<const N: usize>(source: &PlaneBuf, dest: &mut PlaneBuf, b: &Block, t: Taps) {
    let mut work = [OUTSIDE; WORK];
    let left = if b.x >= PAD { PAD } else { 0 };
    let width = (b.x + N + PAD).min(b.max_x) - (b.x - left);
    for i in 0..b.h + 2 * PAD {
        let Some(y) = (b.y + i).checked_sub(PAD).filter(|&y| y < b.max_y) else {
            continue;
        };
        let from = &source.data[y * source.stride + b.x - left..][..width];
        let to = &mut work[i * STRIDE + PAD - left..][..width];
        for (to, &v) in to.iter_mut().zip(from) {
            *to = v as i16;
        }
    }
    let adjust = |strength: i32| {
        if strength == 0 {
            0
        } else {
            (t.damping - (31 - strength.leading_zeros() as i32)).max(0)
        }
    };
    let pri_taps: [i16; 2] = [[4, 2], [3, 3]][t.odd];
    let sec_taps: [i16; 2] = [2, 1];
    let offset = |dir: usize, k: usize| {
        let (dy, dx) = DIRECTIONS[dir][k];
        dy * STRIDE as isize + dx
    };
    // (offset, strength, shift, weight) of each tap pair.
    let mut taps = [(0isize, 0i16, 0i32, 0i16); 6];
    let mut n = 0;
    for k in 0..2 {
        if t.pri != 0 {
            taps[n] = (offset(t.dir, k), t.pri as i16, adjust(t.pri), pri_taps[k]);
            n += 1;
        }
        // Secondary taps also bound the result when they weigh nothing.
        for turn in [6, 2] {
            taps[n] = (
                offset((t.dir + turn) & 7, k),
                t.sec as i16,
                adjust(t.sec),
                sec_taps[k],
            );
            n += 1;
        }
    }
    if t.pri == 0 {
        // The primary taps still widen the range the result is clamped to.
        for k in 0..2 {
            taps[n] = (offset(t.dir, k), 0, 0, 0);
            n += 1;
        }
    }
    for i in 0..b.h {
        let at = (i + PAD) * STRIDE + PAD;
        let x: [i16; N] = std::array::from_fn(|j| work[at + j]);
        let mut sum = [0i16; N];
        let mut low = x;
        let mut high = x;
        for &(offset, strength, shift, weight) in &taps[..n] {
            for from in [
                at.wrapping_add_signed(offset),
                at.wrapping_add_signed(-offset),
            ] {
                let samples: &[i16; N] = work[from..from + N].try_into().unwrap_or(&x);
                for j in 0..N {
                    let p = samples[j];
                    let p = if p == OUTSIDE { x[j] } else { p };
                    low[j] = low[j].min(p);
                    high[j] = high[j].max(p);
                    let diff = p - x[j];
                    let a = diff.abs();
                    let v = (strength - (a >> shift)).max(0).min(a);
                    let v = if diff < 0 { -v } else { v };
                    sum[j] += weight * v;
                }
            }
        }
        let out = &mut dest.data[(b.y + i) * dest.stride + b.x..][..N];
        for j in 0..N {
            let v = x[j] + ((8 + sum[j] - i16::from(sum[j] < 0)) >> 4);
            out[j] = v.clamp(low[j], high[j]) as u16;
        }
    }
}
