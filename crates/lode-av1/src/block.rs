//! Prediction and reconstruction of a block, transform block by transform block
//! (`residual()` and `transform_block()` of section 5.11).

use crate::consts::*;
use crate::itx;
use crate::predict::{self, DC_PRED, Intra, SMOOTH_H_PRED, SMOOTH_PRED};
use crate::tables::*;
use crate::tile::Tile;

impl Tile<'_, '_> {
    /// `get_tx_size()`.
    fn plane_tx_size(&self, plane: usize) -> usize {
        if plane == 0 {
            return self.b.tx_size;
        }
        let size = self.plane_residual_size(self.b.size, plane);
        let uv = usize::from(MAX_TX_SIZE_RECT[size.min(21)]);
        if TX_WIDTH[uv] == 64 || TX_HEIGHT[uv] == 64 {
            if TX_WIDTH[uv] == 16 {
                TX_16X32
            } else if TX_HEIGHT[uv] == 16 {
                TX_32X16
            } else {
                TX_32X32
            }
        } else {
            uv
        }
    }

    pub(crate) fn residual(&mut self) {
        let b = self.b;
        let width_chunks = 1.max(b.bw4 / 16);
        let height_chunks = 1.max(b.bh4 / 16);
        let chunk_size = if width_chunks > 1 || height_chunks > 1 {
            BLOCK_64X64
        } else {
            b.size
        };
        for chunk_y in 0..height_chunks {
            for chunk_x in 0..width_chunks {
                let mi_row = b.row + chunk_y * 16;
                let mi_col = b.col + chunk_x * 16;
                for plane in 0..1 + 2 * usize::from(b.has_chroma) {
                    let tx = if b.lossless {
                        TX_4X4
                    } else {
                        self.plane_tx_size(plane)
                    };
                    let step_x = usize::from(TX_WIDTH[tx]) / 4;
                    let step_y = usize::from(TX_HEIGHT[tx]) / 4;
                    let size = self.plane_residual_size(chunk_size, plane).min(21);
                    let w4 = usize::from(NUM_4X4_BLOCKS_WIDE[size]);
                    let h4 = usize::from(NUM_4X4_BLOCKS_HIGH[size]);
                    let (sx, sy) = self.subsampling(plane);
                    if b.intrabc && !b.lossless && plane == 0 {
                        self.transform_tree((mi_col * 4) >> sx, (mi_row * 4) >> sy, w4 * 4, h4 * 4);
                        continue;
                    }
                    let base_x = (b.col >> sx) * 4;
                    let base_y = (b.row >> sy) * 4;
                    for y in (0..h4).step_by(step_y) {
                        for x in (0..w4).step_by(step_x) {
                            self.transform_block(
                                plane,
                                base_x,
                                base_y,
                                tx,
                                x + ((chunk_x * 16) >> sx),
                                y + ((chunk_y * 16) >> sy),
                            );
                        }
                    }
                }
            }
        }
    }

    fn transform_tree(&mut self, x: usize, y: usize, w: usize, h: usize) {
        if x >= self.hdr.mi_cols * 4 || y >= self.hdr.mi_rows * 4 {
            return;
        }
        let luma = usize::from(self.mi(y / 4, x / 4).inter_tx_size);
        let fits = w <= usize::from(TX_WIDTH[luma]) && h <= usize::from(TX_HEIGHT[luma]);
        if fits || (w <= 4 && h <= 4) {
            if let Some(tx) = (0..19)
                .find(|&t| usize::from(TX_WIDTH[t]) == w && usize::from(TX_HEIGHT[t]) == h)
            {
                self.transform_block(0, x, y, tx, 0, 0);
            }
        } else if w > h {
            self.transform_tree(x, y, w / 2, h);
            self.transform_tree(x + w / 2, y, w / 2, h);
        } else if w < h {
            self.transform_tree(x, y, w, h / 2);
            self.transform_tree(x, y + h / 2, w, h / 2);
        } else {
            self.transform_tree(x, y, w / 2, h / 2);
            self.transform_tree(x + w / 2, y, w / 2, h / 2);
            self.transform_tree(x, y + h / 2, w / 2, h / 2);
            self.transform_tree(x + w / 2, y + h / 2, w / 2, h / 2);
        }
    }

    fn transform_block(
        &mut self,
        plane: usize,
        base_x: usize,
        base_y: usize,
        tx: usize,
        x: usize,
        y: usize,
    ) {
        let start_x = base_x + 4 * x;
        let start_y = base_y + 4 * y;
        let (sx, sy) = self.subsampling(plane);
        let row = (start_y << sy) >> 2;
        let col = (start_x << sx) >> 2;
        let sb_mask = self.sb_size4() - 1;
        let sub_row = (row & sb_mask) >> sy;
        let sub_col = (col & sb_mask) >> sx;
        let w = usize::from(TX_WIDTH[tx]);
        let h = usize::from(TX_HEIGHT[tx]);
        let step_x = w / 4;
        let step_y = h / 4;
        let max_x = (self.hdr.mi_cols * 4) >> sx;
        let max_y = (self.hdr.mi_rows * 4) >> sy;
        if start_x >= max_x || start_y >= max_y {
            return;
        }
        let b = self.b;
        if !b.intrabc {
            let palette = if plane == 0 {
                b.palette_y
            } else {
                b.palette_uv
            };
            if palette != 0 {
                self.predict_palette(plane, start_x, start_y, x, y, w, h);
            } else {
                let cfl = plane > 0 && b.uv_mode == UV_CFL_PRED;
                let mode = match plane {
                    0 => b.y_mode,
                    _ if cfl => DC_PRED,
                    _ => b.uv_mode,
                };
                let at = |r: usize, c: usize| (r + 1) * 34 + c + 1;
                let decoded = &self.decoded[plane];
                let have_above_right = decoded
                    .get((sub_row * 34 + sub_col + step_x + 1).min(34 * 34 - 1))
                    .is_some_and(|&v| v);
                let have_below_left = decoded
                    .get((at(sub_row + step_y, sub_col) - 1).min(34 * 34 - 1))
                    .is_some_and(|&v| v);
                let (left, above) = if plane == 0 {
                    (b.avail_l, b.avail_u)
                } else {
                    (b.avail_l_chroma, b.avail_u_chroma)
                };
                let params = Intra {
                    x: start_x,
                    y: start_y,
                    log2w: u32::from(TX_WIDTH_LOG2[tx]),
                    log2h: u32::from(TX_HEIGHT_LOG2[tx]),
                    mode,
                    have_left: left || x > 0,
                    have_above: above || y > 0,
                    have_above_right,
                    have_below_left,
                    max_x: max_x - 1,
                    max_y: max_y - 1,
                    angle_delta: if plane == 0 {
                        b.angle_delta_y
                    } else {
                        b.angle_delta_uv
                    },
                    smooth_neighbor: self.smooth_neighbor(plane),
                    edge_filter: self.seq.enable_intra_edge_filter,
                    filter_mode: if plane == 0 { b.filter_mode } else { None },
                    bit_depth: self.seq.color.bit_depth,
                };
                let buf = &mut self.frame.planes[plane];
                predict::predict(&params, &mut buf.data, buf.stride);
                if cfl {
                    self.predict_cfl(plane, start_x, start_y, tx);
                }
            }
            if plane == 0 {
                self.max_luma_w = start_x + w;
                self.max_luma_h = start_y + h;
            }
        }
        if !b.skip {
            let c = self.coefficients(plane, tx, start_x / 4, start_y / 4);
            if c.eob > 0 {
                let block = itx::Block {
                    tx_size: tx,
                    tx_type: c.tx_type,
                    lossless: b.lossless,
                    bit_depth: self.seq.color.bit_depth,
                    rows: c.rows,
                    dc_only: c.eob == 1,
                };
                let buf = &mut self.frame.planes[plane];
                let stride = buf.stride;
                itx::inverse_add(
                    &block,
                    &self.coeffs[..],
                    &mut self.scratch,
                    &mut buf.data[start_y * stride + start_x..],
                    stride,
                );
            }
        }
        let cols = self.hdr.mi_cols >> sx;
        let rows = self.hdr.mi_rows >> sy;
        let (r4, c4) = (start_y / 4, start_x / 4);
        for i in r4..(r4 + step_y).min(rows) {
            self.frame.lf_tx[plane][i * cols + c4..i * cols + (c4 + step_x).min(cols)]
                .fill(tx as u8);
        }
        for i in 0..step_y {
            let from = (sub_row + i + 1) * 34 + sub_col + 1;
            if let Some(row) = self.decoded[plane].get_mut(from..from + step_x) {
                row.fill(true);
            }
        }
    }

    /// `get_filter_type`: whether the block above or to the left is smooth.
    fn smooth_neighbor(&self, plane: usize) -> bool {
        let b = &self.b;
        let smooth = |r: usize, c: usize| {
            let m = self.mi(r, c);
            let mode = if plane == 0 { m.y_mode } else { m.uv_mode };
            (SMOOTH_PRED..=SMOOTH_H_PRED).contains(&mode)
        };
        let (ss_x, ss_y) = (self.frame.ss_x, self.frame.ss_y);
        let (above, left) = if plane == 0 {
            (b.avail_u, b.avail_l)
        } else {
            (b.avail_u_chroma, b.avail_l_chroma)
        };
        let mut result = false;
        if above {
            let (mut r, mut c) = (b.row - 1, b.col);
            if plane > 0 {
                if ss_x != 0 && b.col & 1 == 0 {
                    c += 1;
                }
                if ss_y != 0 && b.row & 1 != 0 {
                    r -= 1;
                }
            }
            result |= smooth(r, c.min(self.hdr.mi_cols - 1));
        }
        if left {
            let (mut r, mut c) = (b.row, b.col - 1);
            if plane > 0 {
                if ss_x != 0 && b.col & 1 != 0 {
                    c -= 1;
                }
                if ss_y != 0 && b.row & 1 == 0 {
                    r += 1;
                }
            }
            result |= smooth(r.min(self.hdr.mi_rows - 1), c);
        }
        result
    }

    #[allow(clippy::too_many_arguments)]
    fn predict_palette(
        &mut self,
        plane: usize,
        start_x: usize,
        start_y: usize,
        x: usize,
        y: usize,
        w: usize,
        h: usize,
    ) {
        let colors = &self.b.colors[plane];
        let map = &self.color_map[usize::from(plane > 0)];
        let buf = &mut self.frame.planes[plane];
        for i in 0..h {
            let from = ((y * 4 + i) & 63) * 64 + ((x * 4) & 63);
            let row = &mut buf.data[(start_y + i) * buf.stride + start_x..][..w];
            for (d, &index) in row.iter_mut().zip(&map[from..]) {
                *d = colors[usize::from(index & 7)];
            }
        }
    }

    /// Chroma from luma: adds the scaled luma detail to the DC prediction.
    fn predict_cfl(&mut self, plane: usize, start_x: usize, start_y: usize, tx: usize) {
        let w = usize::from(TX_WIDTH[tx]);
        let h = usize::from(TX_HEIGHT[tx]);
        let (sx, sy) = (self.frame.ss_x, self.frame.ss_y);
        let alpha = self.b.cfl_alpha[plane - 1];
        let max = (1i32 << self.seq.color.bit_depth) - 1;
        let mut l = [0i32; 32 * 32];
        let mut sum = 0i32;
        let luma = &self.frame.planes[0];
        for i in 0..h {
            let y = ((start_y + i) << sy).min(self.max_luma_h.saturating_sub(1 << sy));
            let row = &luma.data[y * luma.stride..];
            let below = &luma.data[(y + sy) * luma.stride..];
            for j in 0..w {
                let x = ((start_x + j) << sx).min(self.max_luma_w.saturating_sub(1 << sx));
                let mut t = i32::from(row[x]);
                if sx != 0 {
                    t += i32::from(row[x + 1]);
                }
                if sy != 0 {
                    t += i32::from(below[x]);
                    if sx != 0 {
                        t += i32::from(below[x + 1]);
                    }
                }
                let v = t << (3 - sx - sy);
                l[i * 32 + j] = v;
                sum += v;
            }
        }
        let shift = u32::from(TX_WIDTH_LOG2[tx] + TX_HEIGHT_LOG2[tx]);
        let average = (sum + (1 << (shift - 1))) >> shift;
        let buf = &mut self.frame.planes[plane];
        for i in 0..h {
            let row = &mut buf.data[(start_y + i) * buf.stride + start_x..][..w];
            for (d, &v) in row.iter_mut().zip(&l[i * 32..i * 32 + w]) {
                let scaled = alpha * (v - average);
                let scaled = if scaled >= 0 {
                    (scaled + 32) >> 6
                } else {
                    -((-scaled + 32) >> 6)
                };
                *d = (i32::from(*d) + scaled).clamp(0, max) as u16;
            }
        }
    }
}
