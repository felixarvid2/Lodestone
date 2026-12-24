//! The deblocking loop filter (specification section 7.14). Every block here is intra, so each
//! transform edge is filtered.

use crate::frame::Frame;
use crate::headers::{FrameHeader, SEG_LVL_ALT_LF_Y_V};
use crate::tables::*;

pub(crate) fn deblock(frame: &mut Frame, hdr: &FrameHeader, bit_depth: u32) {
    let levels = hdr.loop_filter_level;
    if levels[0] == 0 && levels[1] == 0 {
        return;
    }
    for plane in 0..frame.num_planes {
        if plane > 0 && levels[1 + plane] == 0 {
            continue;
        }
        let (sx, sy) = if plane == 0 {
            (0, 0)
        } else {
            (frame.ss_x, frame.ss_y)
        };
        // The size of the plane in 4x4 units, as far as it is shown.
        let cols = (hdr.frame_width as usize).div_ceil(4 << sx);
        let rows = (hdr.frame_height as usize).div_ceil(4 << sy);
        let tx_cols = hdr.mi_cols >> sx;
        for pass in 0..2 {
            let level_index = if plane == 0 { pass } else { plane + 1 };
            let stride = frame.planes[plane].stride;
            // Across the edge and along it.
            let (across, along) = if pass == 0 {
                (1, stride)
            } else {
                (stride, 1)
            };
            for row in 0..rows {
                if pass == 1 && row == 0 {
                    continue;
                }
                for col in usize::from(pass == 0)..cols {
                    let tx = usize::from(frame.lf_tx[plane][row * tx_cols + col]);
                    let size = if pass == 0 {
                        TX_WIDTH[tx]
                    } else {
                        TX_HEIGHT[tx]
                    };
                    let pos = 4 * if pass == 0 { col } else { row };
                    if pos % usize::from(size) != 0 {
                        continue;
                    }
                    let (prow, pcol) = if pass == 0 {
                        (row, col - 1)
                    } else {
                        (row - 1, col)
                    };
                    let prev_tx = usize::from(frame.lf_tx[plane][prow * tx_cols + pcol]);
                    let prev_size = if pass == 0 {
                        TX_WIDTH[prev_tx]
                    } else {
                        TX_HEIGHT[prev_tx]
                    };
                    let filter_size = usize::from(size.min(prev_size)).min(if plane == 0 {
                        16
                    } else {
                        8
                    });
                    let level = |r: usize, c: usize| {
                        let mi_row = ((r << sy) | sy).min(hdr.mi_rows - 1);
                        let mi_col = ((c << sx) | sx).min(hdr.mi_cols - 1);
                        let m = &frame.mi[mi_row * hdr.mi_cols + mi_col];
                        filter_level(hdr, usize::from(m.segment_id), &m.delta_lf, level_index)
                    };
                    let mut lvl = level(row, col);
                    if lvl == 0 {
                        lvl = level(prow, pcol);
                    }
                    if lvl == 0 {
                        continue;
                    }
                    let start = (row * 4) * stride + col * 4;
                    let strength = Strength::new(lvl, hdr.loop_filter_sharpness, bit_depth);
                    let data = &mut frame.planes[plane].data;
                    for i in 0..4 {
                        filter_line(
                            data,
                            start + i * along,
                            across,
                            filter_size,
                            plane,
                            &strength,
                            bit_depth,
                        );
                    }
                }
            }
        }
    }
}

fn filter_level(hdr: &FrameHeader, segment: usize, delta_lf: &[i8; 4], i: usize) -> i32 {
    let delta = i32::from(delta_lf[if hdr.delta_lf_multi { i } else { 0 }]);
    let delta = if hdr.delta_lf_present { delta } else { 0 };
    let mut level = (delta + i32::from(hdr.loop_filter_level[i])).clamp(0, 63);
    let feature = SEG_LVL_ALT_LF_Y_V + i;
    if hdr.segmentation_enabled && hdr.feature_enabled[segment][feature] {
        level = (level + hdr.feature_data[segment][feature]).clamp(0, 63);
    }
    if hdr.loop_filter_delta_enabled {
        let scaled = hdr.loop_filter_ref_deltas[0] * (1 << (level >> 5));
        level = (level + scaled).clamp(0, 63);
    }
    level
}

struct Strength {
    limit: i32,
    blimit: i32,
    thresh: i32,
}

impl Strength {
    fn new(level: i32, sharpness: u8, bit_depth: u32) -> Self {
        let shift = match sharpness {
            0 => 0,
            1..=4 => 1,
            _ => 2,
        };
        let limit = if sharpness > 0 {
            (level >> shift).clamp(1, 9 - i32::from(sharpness))
        } else {
            (level >> shift).max(1)
        };
        let scale = bit_depth - 8;
        Strength {
            limit: limit << scale,
            blimit: (2 * (level + 2) + limit) << scale,
            thresh: (level >> 4) << scale,
        }
    }
}

/// Filters across the edge at `q0` of one line; `step` goes from the edge into the block.
fn filter_line(
    data: &mut [u16],
    q0: usize,
    step: usize,
    size: usize,
    plane: usize,
    s: &Strength,
    bit_depth: u32,
) {
    // Taps each side that the masks look at.
    let len = match (size, plane) {
        (4, _) => 4,
        (_, 1..) => 6,
        (8, _) => 8,
        _ => 16,
    };
    let half: usize = match len {
        4 => 2,
        6 => 3,
        8 => 4,
        _ => 7,
    };
    let Some(first) = q0.checked_sub(half * step) else {
        return;
    };
    if first + (2 * half - 1) * step >= data.len() {
        return;
    }
    // v[7 + i] is q_i, v[6 - i] is p_i.
    let mut v = [0i32; 14];
    for i in 0..2 * half {
        v[7 - half + i] = i32::from(data[first + i * step]);
    }
    let p = |i: usize| v[6 - i];
    let q = |i: usize| v[7 + i];
    let (p0, p1, q0v, q1) = (p(0), p(1), q(0), q(1));

    let mut over = (p1 - p0).abs() > s.limit
        || (q1 - q0v).abs() > s.limit
        || (p0 - q0v).abs() * 2 + (p1 - q1).abs() / 2 > s.blimit;
    if len >= 6 {
        over |= (p(2) - p1).abs() > s.limit || (q(2) - q1).abs() > s.limit;
    }
    if len >= 8 {
        over |= (p(3) - p(2)).abs() > s.limit || (q(3) - q(2)).abs() > s.limit;
    }
    if over {
        return;
    }
    let one = 1i32 << (bit_depth - 8);
    let mut flat = false;
    if size >= 8 {
        flat = (p1 - p0).abs() <= one
            && (q1 - q0v).abs() <= one
            && (p(2) - p0).abs() <= one
            && (q(2) - q0v).abs() <= one;
        if len >= 8 {
            flat &= (p(3) - p0).abs() <= one && (q(3) - q0v).abs() <= one;
        }
    }
    if !flat {
        let hev = (p1 - p0).abs() > s.thresh || (q1 - q0v).abs() > s.thresh;
        let (lo, hi) = (-(1 << (bit_depth - 1)), (1 << (bit_depth - 1)) - 1);
        let clamp = |x: i32| x.clamp(lo, hi);
        let mid = 0x80 << (bit_depth - 8);
        let (ps1, ps0, qs0, qs1) = (p1 - mid, p0 - mid, q0v - mid, q1 - mid);
        let mut f = if hev { clamp(ps1 - qs1) } else { 0 };
        f = clamp(f + 3 * (qs0 - ps0));
        let f1 = clamp(f + 4) >> 3;
        let f2 = clamp(f + 3) >> 3;
        let at = first + half * step;
        data[at] = (clamp(qs0 - f1) + mid) as u16;
        data[at - step] = (clamp(ps0 + f2) + mid) as u16;
        if !hev {
            let f = (f1 + 1) >> 1;
            data[at + step] = (clamp(qs1 - f) + mid) as u16;
            data[at - 2 * step] = (clamp(ps1 + f) + mid) as u16;
        }
        return;
    }
    let flat2 = size >= 16
        && (4..7).all(|i| (p(i) - p0).abs() <= one && (q(i) - q0v).abs() <= one);
    let log2 = if size >= 16 && flat2 { 4 } else { 3 };
    // Taps changed each side, and how many of the middle taps weigh double.
    let n: i32 = if log2 == 4 {
        6
    } else if plane == 0 {
        3
    } else {
        2
    };
    let n2 = i32::from(!(log2 == 3 && plane == 0));
    let at = first + half * step;
    let mut out = [0u16; 12];
    for i in -n..n {
        let mut t = 0;
        for j in -n..=n {
            let k = (i + j).clamp(-(n + 1), n);
            let weight = if j.abs() <= n2 { 2 } else { 1 };
            t += v[(7 + k) as usize] * weight;
        }
        out[(i + n) as usize] = ((t + (1 << (log2 - 1))) >> log2) as u16;
    }
    for i in 0..2 * n as usize {
        data[at - n as usize * step + i * step] = out[i];
    }
}
