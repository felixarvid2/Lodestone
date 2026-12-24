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

/// The working block: the 8x8 (or smaller) samples with two more around them. Samples outside
/// the frame are marked.
const PAD: usize = 2;
const W: usize = 8 + 2 * PAD;
const OUTSIDE: i32 = i32::MIN;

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
            let skip = |r: usize, c: usize| {
                frame.mi[r.min(hdr.mi_rows - 1) * cols + c.min(cols - 1)].skip
            };
            if skip(r, c) && skip(r + 1, c) && skip(r, c + 1) && skip(r + 1, c + 1) {
                continue;
            }
            let (dir, var) = direction(&source[0], c * 4, r * 4, coeff_shift);
            for plane in 0..frame.num_planes {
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
                filter(
                    &source[plane],
                    &mut frame.planes[plane],
                    &block,
                    Taps {
                        pri,
                        sec,
                        damping: damping as i32,
                        dir,
                        odd: ((pri >> coeff_shift) & 1) as usize,
                    },
                );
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
    for i in 0..8 {
        cost[2] = cost[2].wrapping_add(square(partial[2][i]));
        cost[6] = cost[6].wrapping_add(square(partial[6][i]));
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

fn filter(source: &PlaneBuf, dest: &mut PlaneBuf, b: &Block, t: Taps) {
    let mut work = [OUTSIDE; W * W];
    for i in 0..b.h + 2 * PAD {
        let Some(y) = (b.y + i).checked_sub(PAD).filter(|&y| y < b.max_y) else {
            continue;
        };
        let row = &source.data[y * source.stride..][..b.max_x];
        for j in 0..b.w + 2 * PAD {
            if let Some(x) = (b.x + j).checked_sub(PAD).filter(|&x| x < b.max_x) {
                work[i * W + j] = i32::from(row[x]);
            }
        }
    }
    let adjust = |strength: i32| {
        if strength == 0 {
            0
        } else {
            (t.damping - (31 - strength.leading_zeros() as i32)).max(0)
        }
    };
    let (pri_shift, sec_shift) = (adjust(t.pri), adjust(t.sec));
    let constrain = |diff: i32, strength: i32, shift: i32| {
        if strength == 0 {
            return 0;
        }
        let a = diff.abs();
        let v = (strength - (a >> shift)).clamp(0, a);
        if diff < 0 { -v } else { v }
    };
    let pri_taps = [[4, 2], [3, 3]][t.odd];
    let sec_taps = [2, 1];
    let offset = |dir: usize, k: usize| {
        let (dy, dx) = DIRECTIONS[dir][k];
        dy * W as isize + dx
    };
    let primary = [offset(t.dir, 0), offset(t.dir, 1)];
    let secondary = [
        [offset((t.dir + 6) & 7, 0), offset((t.dir + 6) & 7, 1)],
        [offset((t.dir + 2) & 7, 0), offset((t.dir + 2) & 7, 1)],
    ];
    for i in 0..b.h {
        let out = &mut dest.data[(b.y + i) * dest.stride + b.x..][..b.w];
        for (j, out) in out.iter_mut().enumerate() {
            let at = ((i + PAD) * W + j + PAD) as isize;
            let x = work[at as usize];
            let mut sum = 0;
            let (mut max, mut min) = (x, x);
            for k in 0..2 {
                for sign in [-1, 1] {
                    let p = work[(at + sign * primary[k]) as usize];
                    if p != OUTSIDE {
                        sum += pri_taps[k] * constrain(p - x, t.pri, pri_shift);
                        max = max.max(p);
                        min = min.min(p);
                    }
                    for offsets in &secondary {
                        let s = work[(at + sign * offsets[k]) as usize];
                        if s != OUTSIDE {
                            sum += sec_taps[k] * constrain(s - x, t.sec, sec_shift);
                            max = max.max(s);
                            min = min.min(s);
                        }
                    }
                }
            }
            *out = (x + ((8 + sum - i32::from(sum < 0)) >> 4)).clamp(min, max) as u16;
        }
    }
}
