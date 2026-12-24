//! Intra block copy: the prediction of the block vector from the neighbours (the motion vector
//! prediction process of section 7.10.2, reduced to what intra frames use), its reading, and
//! the copy itself.

use crate::Error;
use crate::tables::*;
use crate::tile::Tile;

const MAX_STACK: usize = 8;

/// The candidate block vectors and their weights.
#[derive(Default)]
struct Stack {
    mv: [[i32; 2]; MAX_STACK],
    weight: [u32; MAX_STACK],
    len: usize,
}

impl Tile<'_, '_> {
    fn add_candidate(&self, stack: &mut Stack, r: usize, c: usize, weight: u32) {
        let m = self.mi(r, c);
        if !m.intrabc {
            return;
        }
        // Whole samples only.
        let round = |v: i16| {
            let v = i32::from(v);
            let a = ((v.abs() + 3) >> 3) << 3;
            if v > 0 { a } else { -a }
        };
        let mv = [round(m.mv[0]), round(m.mv[1])];
        if let Some(i) = stack.mv[..stack.len].iter().position(|&s| s == mv) {
            stack.weight[i] += weight;
        } else if stack.len < MAX_STACK {
            stack.mv[stack.len] = mv;
            stack.weight[stack.len] = weight;
            stack.len += 1;
        }
    }

    fn scan_row(&self, stack: &mut Stack, delta_row: isize) {
        let b = &self.b;
        let end = b.bw4.min(self.hdr.mi_cols - b.col).min(16);
        let mut delta_row = delta_row;
        let mut delta_col = 0;
        let far = delta_row.abs() > 1;
        if far {
            delta_row += (b.row & 1) as isize;
            delta_col = 1 - (b.col & 1) as isize;
        }
        let mut i = 0;
        while i < end {
            let r = b.row as isize + delta_row;
            let c = b.col as isize + delta_col + i as isize;
            if !self.is_inside(r, c) {
                break;
            }
            let (r, c) = (r as usize, c as usize);
            let size = usize::from(self.mi(r, c).mi_size);
            let mut len = b.bw4.min(usize::from(NUM_4X4_BLOCKS_WIDE[size]));
            if far {
                len = len.max(2);
            }
            if b.bw4 >= 16 {
                len = len.max(4);
            }
            self.add_candidate(stack, r, c, len as u32 * 2);
            i += len;
        }
    }

    fn scan_col(&self, stack: &mut Stack, delta_col: isize) {
        let b = &self.b;
        let end = b.bh4.min(self.hdr.mi_rows - b.row).min(16);
        let mut delta_col = delta_col;
        let mut delta_row = 0;
        let far = delta_col.abs() > 1;
        if far {
            delta_row = 1 - (b.row & 1) as isize;
            delta_col += (b.col & 1) as isize;
        }
        let mut i = 0;
        while i < end {
            let r = b.row as isize + delta_row + i as isize;
            let c = b.col as isize + delta_col;
            if !self.is_inside(r, c) {
                break;
            }
            let (r, c) = (r as usize, c as usize);
            let size = usize::from(self.mi(r, c).mi_size);
            let mut len = b.bh4.min(usize::from(NUM_4X4_BLOCKS_HIGH[size]));
            if far {
                len = len.max(2);
            }
            if b.bh4 >= 16 {
                len = len.max(4);
            }
            self.add_candidate(stack, r, c, len as u32 * 2);
            i += len;
        }
    }

    fn scan_point(&self, stack: &mut Stack, delta_row: isize, delta_col: isize) {
        let r = self.b.row as isize + delta_row;
        let c = self.b.col as isize + delta_col;
        if self.is_inside(r, c) && self.mi(r as usize, c as usize).written {
            self.add_candidate(stack, r as usize, c as usize, 4);
        }
    }

    /// The predicted block vector: `find_mv_stack()` and the start of `assign_mv()`.
    fn predicted_mv(&self) -> [i32; 2] {
        let b = &self.b;
        let mut stack = Stack::default();
        self.scan_row(&mut stack, -1);
        self.scan_col(&mut stack, -1);
        if b.bw4.max(b.bh4) <= 16 {
            self.scan_point(&mut stack, -1, b.bw4 as isize);
        }
        let nearest = stack.len;
        for w in &mut stack.weight[..nearest] {
            *w += 640;
        }
        self.scan_point(&mut stack, -1, -1);
        self.scan_row(&mut stack, -3);
        self.scan_col(&mut stack, -3);
        if b.bh4 > 1 {
            self.scan_row(&mut stack, -5);
        }
        if b.bw4 > 1 {
            self.scan_col(&mut stack, -5);
        }
        // A stable sort by weight, the two groups apart.
        for (start, end) in [(0, nearest), (nearest, stack.len)] {
            let mut end = end;
            while end > start {
                let mut new_end = start;
                for i in start + 1..end {
                    if stack.weight[i - 1] < stack.weight[i] {
                        stack.weight.swap(i - 1, i);
                        stack.mv.swap(i - 1, i);
                        new_end = i;
                    }
                }
                end = new_end;
            }
        }
        for v in &mut stack.mv[stack.len.min(2)..2] {
            *v = [0, 0];
        }
        // Clamp the candidates to near the frame.
        let count = stack.len;
        let clamp = |v: i32, pos: usize, size: usize, total: usize| {
            let low = -((pos * 32) as i32);
            let high = (total as i32 - size as i32 - pos as i32) * 32;
            let border = 128 + size as i32 * 32;
            v.clamp(low - border, high + border)
        };
        for mv in &mut stack.mv[..count] {
            mv[0] = clamp(mv[0], b.row, b.bh4, self.hdr.mi_rows);
            mv[1] = clamp(mv[1], b.col, b.bw4, self.hdr.mi_cols);
        }
        let mut pred = stack.mv[0];
        if pred == [0, 0] {
            pred = stack.mv[1];
        }
        if pred == [0, 0] {
            let sb4 = self.sb_size4();
            pred = if b.row < self.row_start + sb4 {
                [0, -((sb4 * 4 + 256) as i32) * 8]
            } else {
                [-((sb4 * 4 * 8) as i32), 0]
            };
        }
        pred
    }

    fn mv_component(&mut self, comp: usize) -> i32 {
        let negative = self.msac.flag(&mut self.cdf.mv_sign[comp]);
        let class = self.msac.symbol(&mut self.cdf.mv_class[comp]);
        // Block vectors are whole samples: the fraction bits are all ones.
        let magnitude = if class == 0 {
            let bit = i32::from(self.msac.flag(&mut self.cdf.mv_class0_bit[comp]));
            (bit + 1) * 8
        } else {
            let mut d = 0;
            for i in 0..class.min(10) {
                d |= i32::from(self.msac.flag(&mut self.cdf.mv_bit[comp][i])) << i;
            }
            (2 << (class + 2)) + (d + 1) * 8
        };
        if negative { -magnitude } else { magnitude }
    }

    /// The mode information of an intra block copy block.
    pub(crate) fn intrabc_mv(&mut self) -> Result<(), Error> {
        let mut mv = self.predicted_mv();
        let joint = self.msac.symbol(&mut self.cdf.mv_joint);
        if joint == 2 || joint == 3 {
            mv[0] += self.mv_component(0);
        }
        if joint == 1 || joint == 3 {
            mv[1] += self.mv_component(1);
        }
        self.b.mv = mv;
        if !self.mv_valid() {
            return Err(Error::Invalid("block vector"));
        }
        Ok(())
    }

    /// `is_mv_valid` for intra block copy: the source lies in the part of the tile that is
    /// decoded already.
    fn mv_valid(&self) -> bool {
        let b = &self.b;
        let [dr, dc] = b.mv;
        if dr.abs() >= 1 << 14 || dc.abs() >= 1 << 14 || dr & 7 != 0 || dc & 7 != 0 {
            return false;
        }
        let (bw, bh) = (4 * b.bw4 as i32, 4 * b.bh4 as i32);
        let mut top = b.row as i32 * 4 + (dr >> 3);
        let mut left = b.col as i32 * 4 + (dc >> 3);
        let bottom = top + bh;
        let right = left + bw;
        if b.has_chroma {
            if bw < 8 && self.frame.ss_x != 0 {
                left -= 4;
            }
            if bh < 8 && self.frame.ss_y != 0 {
                top -= 4;
            }
        }
        if top < self.row_start as i32 * 4
            || left < self.col_start as i32 * 4
            || bottom > self.row_end as i32 * 4
            || right > self.col_end as i32 * 4
        {
            return false;
        }
        let sb_h = 4 * self.sb_size4() as i32;
        let active_sb_row = (b.row as i32 * 4) / sb_h;
        let active_col64 = (b.col as i32 * 4) >> 6;
        let src_sb_row = (bottom - 1) / sb_h;
        let src_col64 = (right - 1) >> 6;
        let per_row = ((self.col_end as i32 - self.col_start as i32 - 1) >> 4) + 1;
        let active = active_sb_row * per_row + active_col64;
        let src = src_sb_row * per_row + src_col64;
        if src >= active - 4 {
            return false;
        }
        let gradient = 1 + 4 + i32::from(self.seq.use_128x128_superblock);
        let offset = gradient * (active_sb_row - src_sb_row);
        !(src_sb_row > active_sb_row || src_col64 >= active_col64 - 4 + offset)
    }

    /// The block copy of each plane, from the frame before any filtering.
    pub(crate) fn predict_intrabc(&mut self) {
        let b = self.b;
        for plane in 0..1 + 2 * usize::from(b.has_chroma) {
            let (sx, sy) = self.subsampling(plane);
            let size = self.plane_residual_size(b.size, plane).min(21);
            let w = 4 * usize::from(NUM_4X4_BLOCKS_WIDE[size]);
            let h = 4 * usize::from(NUM_4X4_BLOCKS_HIGH[size]);
            let x = (b.col >> sx) * 4;
            let y = (b.row >> sy) * 4;
            // A subsampled vector can point half way between two samples (bilinear filter).
            let (dx, fx) = (b.mv[1] >> (3 + sx), sx != 0 && b.mv[1] & 8 != 0);
            let (dy, fy) = (b.mv[0] >> (3 + sy), sy != 0 && b.mv[0] & 8 != 0);
            let last_x = ((self.hdr.mi_cols * 4) >> sx) - 1;
            let last_y = ((self.hdr.mi_rows * 4) >> sy) - 1;
            let bit_depth = self.seq.color.bit_depth;
            let (r0, r1) = if bit_depth == 12 { (5, 9) } else { (3, 11) };
            let buf = &mut self.frame.planes[plane];
            let stride = buf.stride;
            let clip = |v: i32, last: usize| v.clamp(0, last as i32) as usize;
            let max = (1u32 << bit_depth) - 1;
            let mut out = vec![0u16; w * h];
            for i in 0..h {
                let row0 = clip(y as i32 + dy + i as i32, last_y) * stride;
                let row1 = clip(y as i32 + dy + i as i32 + 1, last_y) * stride;
                for j in 0..w {
                    let c0 = clip(x as i32 + dx + j as i32, last_x);
                    let c1 = clip(x as i32 + dx + j as i32 + 1, last_x);
                    let across = |row: usize| {
                        let a = u32::from(buf.data[row + c0]);
                        let sum = if fx {
                            64 * (a + u32::from(buf.data[row + c1]))
                        } else {
                            128 * a
                        };
                        (sum + (1 << (r0 - 1))) >> r0
                    };
                    let a = across(row0);
                    let sum = if fy {
                        64 * (a + across(row1))
                    } else {
                        128 * a
                    };
                    out[i * w + j] = ((sum + (1 << (r1 - 1))) >> r1).min(max) as u16;
                }
            }
            for (i, row) in out.chunks(w).enumerate() {
                buf.data[(y + i) * stride + x..][..w].copy_from_slice(row);
            }
        }
    }
}
