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
            let (across, along) = if pass == 0 { (1, stride) } else { (stride, 1) };
            let uniform = (!hdr.delta_lf_present && !hdr.segmentation_enabled)
                .then(|| filter_level(hdr, 0, &[0; 4], level_index));
            if uniform == Some(0) {
                continue;
            }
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
                    let filter_size =
                        usize::from(size.min(prev_size)).min(if plane == 0 { 16 } else { 8 });
                    let level = |r: usize, c: usize| {
                        if let Some(level) = uniform {
                            return level;
                        }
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
                    filter_edge(
                        &mut frame.planes[plane].data,
                        start,
                        across,
                        along,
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

/// One value for each of the four lines along an edge.
type Lanes = [i32; 4];

#[inline(always)]
fn zip(a: Lanes, b: Lanes, f: impl Fn(i32, i32) -> i32) -> Lanes {
    [f(a[0], b[0]), f(a[1], b[1]), f(a[2], b[2]), f(a[3], b[3])]
}

#[inline(always)]
fn map(a: Lanes, f: impl Fn(i32) -> i32) -> Lanes {
    [f(a[0]), f(a[1]), f(a[2]), f(a[3])]
}

/// The largest difference between the pairs, lane by lane.
#[inline(always)]
fn spread<const N: usize>(pairs: [(Lanes, Lanes); N]) -> Lanes {
    let mut max = [0; 4];
    for (a, b) in pairs {
        max = zip(max, zip(a, b, |a, b| (a - b).abs()), i32::max);
    }
    max
}

/// Filters the four lines across an edge. `q0` is the first sample past the edge of the first
/// line, `step` goes across the edge and `along` from line to line.
#[allow(clippy::too_many_arguments)]
fn filter_edge(
    data: &mut [u16],
    q0: usize,
    step: usize,
    along: usize,
    size: usize,
    plane: usize,
    s: &Strength,
    bit_depth: u32,
) {
    // Taps each side that the masks look at.
    let half: usize = match (size, plane) {
        (4, _) => 2,
        (_, 1..) => 3,
        (8, _) => 4,
        _ => 7,
    };
    let Some(first) = q0.checked_sub(half * step) else {
        return;
    };
    if first + (2 * half - 1) * step + 3 * along >= data.len() {
        return;
    }
    // v[7 + i] is q_i, v[6 - i] is p_i.
    let mut v = [[0i32; 4]; 14];
    for i in 0..2 * half {
        let at = first + i * step;
        v[7 - half + i] = if along == 1 {
            let row = &data[at..at + 4];
            [row[0], row[1], row[2], row[3]].map(i32::from)
        } else {
            [0, 1, 2, 3].map(|l| i32::from(data[at + l * along]))
        };
    }
    let p = |i: usize| v[6 - i];
    let q = |i: usize| v[7 + i];
    let (p0, p1, q0v, q1) = (p(0), p(1), q(0), q(1));

    // How far the samples near the edge are from each other; the masks of the lines.
    let mut near = spread([(p1, p0), (q1, q0v)]);
    if half >= 3 {
        near = zip(near, spread([(p(2), p1), (q(2), q1)]), i32::max);
    }
    if half >= 4 {
        near = zip(near, spread([(p(3), p(2)), (q(3), q(2))]), i32::max);
    }
    let edge = zip(
        map(zip(p0, q0v, |a, b| (a - b).abs()), |v| v * 2),
        map(zip(p1, q1, |a, b| (a - b).abs()), |v| v / 2),
        |a, b| a + b,
    );
    let on: [bool; 4] = [0, 1, 2, 3].map(|l| near[l] <= s.limit && edge[l] <= s.blimit);
    if on == [false; 4] {
        return;
    }
    let one = 1i32 << (bit_depth - 8);
    let mut flat = [false; 4];
    if size >= 8 {
        let mut d = spread([(p1, p0), (q1, q0v), (p(2), p0), (q(2), q0v)]);
        if half >= 4 {
            d = zip(d, spread([(p(3), p0), (q(3), q0v)]), i32::max);
        }
        flat = d.map(|d| d <= one);
    }
    let mut out = v;
    // The narrow filter, for the lines that are not flat.
    if (0..4).any(|l| on[l] && !flat[l]) {
        let hev = spread([(p1, p0), (q1, q0v)]).map(|d| d > s.thresh);
        let (lo, hi) = (-(1 << (bit_depth - 1)), (1 << (bit_depth - 1)) - 1);
        let clamp = |x: i32| x.clamp(lo, hi);
        let mid = 0x80 << (bit_depth - 8);
        for l in 0..4 {
            let (ps1, ps0) = (p1[l] - mid, p0[l] - mid);
            let (qs0, qs1) = (q0v[l] - mid, q1[l] - mid);
            let f = if hev[l] { clamp(ps1 - qs1) } else { 0 };
            let f = clamp(f + 3 * (qs0 - ps0));
            let f1 = clamp(f + 4) >> 3;
            let f2 = clamp(f + 3) >> 3;
            out[7][l] = clamp(qs0 - f1) + mid;
            out[6][l] = clamp(ps0 + f2) + mid;
            if !hev[l] {
                let f = (f1 + 1) >> 1;
                out[8][l] = clamp(qs1 - f) + mid;
                out[5][l] = clamp(ps1 + f) + mid;
            }
        }
    }
    // The wide filters, for the flat ones.
    if (0..4).any(|l| on[l] && flat[l]) {
        let flat2 = if size >= 16 {
            spread([
                (p(4), p0),
                (q(4), q0v),
                (p(5), p0),
                (q(5), q0v),
                (p(6), p0),
                (q(6), q0v),
            ])
            .map(|d| d <= one)
        } else {
            [false; 4]
        };
        let narrow = out;
        for (wide, log2) in [(false, 3), (true, 4)] {
            if !(0..4).any(|l| on[l] && flat[l] && flat2[l] == wide) {
                continue;
            }
            // Taps changed each side, and how many of the middle taps weigh double.
            let n: i32 = if wide {
                6
            } else if plane == 0 {
                3
            } else {
                2
            };
            let n2 = i32::from(!(log2 == 3 && plane == 0));
            for i in -n..n {
                let mut t = [1 << (log2 - 1); 4];
                for j in -n..=n {
                    let k = (i + j).clamp(-(n + 1), n);
                    let weight = if j.abs() <= n2 { 2 } else { 1 };
                    t = zip(t, v[(7 + k) as usize], |t, s| t + s * weight);
                }
                let at = (7 + i) as usize;
                for l in 0..4 {
                    if flat[l] && flat2[l] == wide {
                        out[at][l] = t[l] >> log2;
                    }
                }
            }
        }
        // The narrow results of the other lines stand.
        for (out, narrow) in out.iter_mut().zip(narrow) {
            for l in 0..4 {
                if !flat[l] {
                    out[l] = narrow[l];
                }
            }
        }
    }
    // Only these taps can have changed.
    let changed = if size >= 16 { 6 } else { 3 }.min(half);
    for i in half - changed..half + changed {
        let at = first + i * step;
        let row = &out[7 - half + i];
        for l in 0..4 {
            if on[l] {
                data[at + l * along] = row[l] as u16;
            }
        }
    }
}
