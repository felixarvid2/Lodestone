//! Palette blocks: the colours, the map of indices and the context of each index.

use crate::consts::BLOCK_8X8;
use crate::predict::DC_PRED;
use crate::tables::*;
use crate::tile::Tile;

impl Tile<'_, '_> {
    /// `palette_mode_info()`.
    pub(crate) fn palette_mode_info(&mut self) {
        let b = self.b;
        let bsize_ctx = usize::from(MI_WIDTH_LOG2[b.size] + MI_HEIGHT_LOG2[b.size]) - 2;
        debug_assert!(b.size >= BLOCK_8X8);
        let bit_depth = self.seq.color.bit_depth;
        if b.y_mode == DC_PRED {
            let mut ctx = 0;
            if b.avail_u && self.mi(b.row - 1, b.col).palette_y > 0 {
                ctx += 1;
            }
            if b.avail_l && self.mi(b.row, b.col - 1).palette_y > 0 {
                ctx += 1;
            }
            if self
                .msac
                .flag(&mut self.cdf.palette_y_mode[bsize_ctx][ctx])
            {
                let n = self.msac.symbol(&mut self.cdf.palette_y_size[bsize_ctx]) + 2;
                self.b.palette_y = n;
                self.b.colors[0] = self.palette_colors(0, n, true);
            }
        }
        if b.has_chroma && b.uv_mode == DC_PRED {
            let ctx = usize::from(self.b.palette_y > 0);
            if self.msac.flag(&mut self.cdf.palette_uv_mode[ctx]) {
                let n = self.msac.symbol(&mut self.cdf.palette_uv_size[bsize_ctx]) + 2;
                self.b.palette_uv = n;
                self.b.colors[1] = self.palette_colors(1, n, false);
                let max = 1i32 << bit_depth;
                let mut v = [0u16; 8];
                if self.msac.bool() {
                    let bits = bit_depth - 4 + self.msac.literal(2);
                    v[0] = self.msac.literal(bit_depth) as u16;
                    for i in 1..n {
                        let mut delta = self.msac.literal(bits) as i32;
                        if delta != 0 && self.msac.bool() {
                            delta = -delta;
                        }
                        let mut value = i32::from(v[i - 1]) + delta;
                        if value < 0 {
                            value += max;
                        }
                        if value >= max {
                            value -= max;
                        }
                        v[i] = value.clamp(0, max - 1) as u16;
                    }
                } else {
                    for v in &mut v[..n] {
                        *v = self.msac.literal(bit_depth) as u16;
                    }
                }
                self.b.colors[2] = v;
            }
        }
    }

    /// The sorted colours of the Y (`plane` 0) or U palette.
    fn palette_colors(&mut self, plane: usize, n: usize, luma: bool) -> [u16; 8] {
        let bit_depth = self.seq.color.bit_depth;
        let (cache, cache_n) = self.palette_cache(plane);
        let mut colors = [0u16; 8];
        let mut idx = 0;
        for &c in &cache[..cache_n] {
            if idx >= n {
                break;
            }
            if self.msac.bool() {
                colors[idx] = c;
                idx += 1;
            }
        }
        if idx < n {
            colors[idx] = self.msac.literal(bit_depth) as u16;
            idx += 1;
        }
        if idx < n {
            let mut bits = bit_depth - 3 + self.msac.literal(2);
            let max = (1u32 << bit_depth) - 1;
            while idx < n {
                let mut delta = self.msac.literal(bits);
                // Luma colours are distinct, so their difference is at least one.
                if luma {
                    delta += 1;
                }
                let value = (u32::from(colors[idx - 1]) + delta).min(max);
                colors[idx] = value as u16;
                let range = (1u32 << bit_depth) - value - u32::from(luma);
                let ceil_log2 = 32 - range.saturating_sub(1).leading_zeros();
                bits = bits.min(ceil_log2);
                idx += 1;
            }
        }
        colors[..n].sort_unstable();
        colors
    }

    /// The colours of the blocks above and to the left, merged and without duplicates.
    fn palette_cache(&self, plane: usize) -> ([u16; 16], usize) {
        let b = self.b;
        let mut all = [0u16; 16];
        let mut n = 0;
        let mut add = |r: usize, c: usize| {
            let m = self.mi(r, c);
            let count = usize::from(if plane == 0 {
                m.palette_y
            } else {
                m.palette_uv
            });
            if count > 0
                && let Some(p) = self.frame.palettes.get(m.palette as usize)
            {
                all[n..n + count].copy_from_slice(&p[plane][..count]);
                n += count;
            }
        };
        // Not across a 64x64 boundary above.
        if (b.row * 4) % 64 != 0 {
            add(b.row - 1, b.col);
        }
        if b.avail_l {
            add(b.row, b.col - 1);
        }
        all[..n].sort_unstable();
        let mut kept = 0;
        for i in 0..n {
            if kept == 0 || all[i] != all[kept - 1] {
                all[kept] = all[i];
                kept += 1;
            }
        }
        (all, kept)
    }

    /// `palette_tokens()`.
    pub(crate) fn palette_tokens(&mut self) {
        let b = self.b;
        let block_w = 4 * b.bw4;
        let block_h = 4 * b.bh4;
        let on_w = block_w.min((self.hdr.mi_cols - b.col) * 4);
        let on_h = block_h.min((self.hdr.mi_rows - b.row) * 4);
        if b.palette_y != 0 {
            self.color_map(0, b.palette_y, block_w, block_h, on_w, on_h);
        }
        if b.palette_uv != 0 {
            let (sx, sy) = (self.frame.ss_x, self.frame.ss_y);
            let (mut w, mut h) = (block_w >> sx, block_h >> sy);
            let (mut ow, mut oh) = (on_w >> sx, on_h >> sy);
            if w < 4 {
                w += 2;
                ow += 2;
            }
            if h < 4 {
                h += 2;
                oh += 2;
            }
            self.color_map(1, b.palette_uv, w, h, ow, oh);
        }
    }

    fn color_map(&mut self, plane: usize, n: usize, w: usize, h: usize, on_w: usize, on_h: usize) {
        let map = &mut self.color_map[plane];
        map[0] = self.msac.ns(n as u32) as u8;
        for i in 1..on_h + on_w - 1 {
            let last = i.min(on_w - 1);
            let first = i.saturating_sub(on_h - 1);
            for j in (first..=last).rev() {
                let (order, ctx) = color_context(map, i - j, j, n);
                let cdf = &mut self.cdf;
                let idx = match (n, plane) {
                    (2, 0) => self.msac.symbol(&mut cdf.palette_size_2_y_color[ctx]),
                    (3, 0) => self.msac.symbol(&mut cdf.palette_size_3_y_color[ctx]),
                    (4, 0) => self.msac.symbol(&mut cdf.palette_size_4_y_color[ctx]),
                    (5, 0) => self.msac.symbol(&mut cdf.palette_size_5_y_color[ctx]),
                    (6, 0) => self.msac.symbol(&mut cdf.palette_size_6_y_color[ctx]),
                    (7, 0) => self.msac.symbol(&mut cdf.palette_size_7_y_color[ctx]),
                    (_, 0) => self.msac.symbol(&mut cdf.palette_size_8_y_color[ctx]),
                    (2, _) => self.msac.symbol(&mut cdf.palette_size_2_uv_color[ctx]),
                    (3, _) => self.msac.symbol(&mut cdf.palette_size_3_uv_color[ctx]),
                    (4, _) => self.msac.symbol(&mut cdf.palette_size_4_uv_color[ctx]),
                    (5, _) => self.msac.symbol(&mut cdf.palette_size_5_uv_color[ctx]),
                    (6, _) => self.msac.symbol(&mut cdf.palette_size_6_uv_color[ctx]),
                    (7, _) => self.msac.symbol(&mut cdf.palette_size_7_uv_color[ctx]),
                    _ => self.msac.symbol(&mut cdf.palette_size_8_uv_color[ctx]),
                };
                map[(i - j) * 64 + j] = order[idx & 7];
            }
        }
        // Repeat the last column and row over the part outside the frame.
        for row in map.chunks_mut(64).take(on_h) {
            let last = row[on_w - 1];
            row[on_w..w].fill(last);
        }
        for i in on_h..h {
            map.copy_within((on_h - 1) * 64..(on_h - 1) * 64 + w, i * 64);
        }
    }
}

/// `get_palette_color_context`: the colour order and the context of the index at (`r`, `c`).
fn color_context(map: &[u8; 64 * 64], r: usize, c: usize, n: usize) -> ([u8; 8], usize) {
    let mut scores = [0u8; 8];
    let mut order = [0u8, 1, 2, 3, 4, 5, 6, 7];
    if c > 0 {
        scores[usize::from(map[r * 64 + c - 1] & 7)] += 2;
    }
    if r > 0 && c > 0 {
        scores[usize::from(map[(r - 1) * 64 + c - 1] & 7)] += 1;
    }
    if r > 0 {
        scores[usize::from(map[(r - 1) * 64 + c] & 7)] += 2;
    }
    for i in 0..3 {
        let mut max = scores[i];
        let mut at = i;
        for (j, &s) in scores.iter().enumerate().take(n).skip(i + 1) {
            if s > max {
                max = s;
                at = j;
            }
        }
        if at != i {
            let color = order[at];
            scores.copy_within(i..at, i + 1);
            order.copy_within(i..at, i + 1);
            scores[i] = max;
            order[i] = color;
        }
    }
    let hash = usize::from(scores[0]) + 2 * usize::from(scores[1]) + 2 * usize::from(scores[2]);
    let ctx = PALETTE_COLOR_CONTEXT[hash.min(8)].max(0) as usize;
    (order, ctx)
}
