//! One tile: the partition tree and the mode information of its blocks (specification
//! section 5.11, with the context selection of section 8.3).

use crate::Error;
use crate::cdf::Cdfs;
use crate::consts::*;
use crate::frame::{Frame, LrUnit, Mi};
use crate::headers::*;
use crate::msac::Msac;
use crate::predict::{DC_PRED, V_PRED};
use crate::tables::*;

/// The block being decoded.
#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct Block {
    pub row: usize,
    pub col: usize,
    pub size: usize,
    pub bw4: usize,
    pub bh4: usize,
    pub has_chroma: bool,
    pub avail_u: bool,
    pub avail_l: bool,
    pub avail_u_chroma: bool,
    pub avail_l_chroma: bool,
    pub skip: bool,
    pub segment_id: usize,
    pub lossless: bool,
    pub intrabc: bool,
    pub mv: [i32; 2],
    pub y_mode: u8,
    pub uv_mode: u8,
    pub angle_delta_y: i32,
    pub angle_delta_uv: i32,
    pub cfl_alpha: [i32; 2],
    pub palette_y: usize,
    pub palette_uv: usize,
    pub colors: [[u16; 8]; 3],
    pub filter_mode: Option<u8>,
    pub tx_size: usize,
}

/// The working state of one tile.
pub(crate) struct Tile<'f, 'd> {
    pub seq: &'f SequenceHeader,
    pub hdr: &'f FrameHeader,
    pub frame: &'f mut Frame,
    pub msac: Msac<'d>,
    pub cdf: Box<Cdfs>,
    pub row_start: usize,
    pub row_end: usize,
    pub col_start: usize,
    pub col_end: usize,
    pub b: Block,

    current_qindex: i32,
    delta_lf: [i8; 4],
    read_deltas: bool,
    ref_wiener: [[[i8; 3]; 2]; 3],
    ref_sgr: [[i8; 2]; 3],

    /// Coefficient contexts: per column of each plane, and per row within the superblock.
    pub above_level: [Vec<u8>; 3],
    pub above_dc: [Vec<u8>; 3],
    pub left_level: [[u8; 32]; 3],
    pub left_dc: [[u8; 32]; 3],
    /// `BlockDecoded`, offset by one row and one column.
    pub decoded: [[bool; 34 * 34]; 3],
    /// Luma transform types within the superblock.
    pub tx_types: [u8; 32 * 32],
    pub color_map: [Box<[u8; 64 * 64]>; 2],
    /// The extent of the luma transform block(s) chroma-from-luma may read.
    pub max_luma_w: usize,
    pub max_luma_h: usize,
    pub levels: Box<[u8; 36 * 36]>,
    pub coeffs: Box<[i32; 1024]>,
    pub scratch: Box<[i32; 4096]>,
}

impl<'f, 'd> Tile<'f, 'd> {
    #[allow(clippy::too_many_arguments)]
    pub fn new(
        seq: &'f SequenceHeader,
        hdr: &'f FrameHeader,
        frame: &'f mut Frame,
        data: &'d [u8],
        cdf: &Cdfs,
        row: usize,
        col: usize,
    ) -> Self {
        let cols = hdr.mi_cols + 32;
        Tile {
            seq,
            hdr,
            frame,
            msac: Msac::new(data, hdr.disable_cdf_update),
            cdf: Box::new(cdf.clone()),
            row_start: hdr.mi_row_starts[row],
            row_end: hdr.mi_row_starts[row + 1],
            col_start: hdr.mi_col_starts[col],
            col_end: hdr.mi_col_starts[col + 1],
            b: Block::default(),
            current_qindex: hdr.base_q_idx,
            delta_lf: [0; 4],
            read_deltas: false,
            ref_wiener: [[[3, -7, 15]; 2]; 3],
            ref_sgr: [[-32, 31]; 3],
            above_level: std::array::from_fn(|_| vec![0; cols]),
            above_dc: std::array::from_fn(|_| vec![0; cols]),
            left_level: [[0; 32]; 3],
            left_dc: [[0; 32]; 3],
            decoded: [[false; 34 * 34]; 3],
            tx_types: [0; 32 * 32],
            color_map: [Box::new([0; 64 * 64]), Box::new([0; 64 * 64])],
            max_luma_w: 0,
            max_luma_h: 0,
            levels: Box::new([0; 36 * 36]),
            coeffs: Box::new([0; 1024]),
            scratch: Box::new([0; 4096]),
        }
    }

    pub fn sb_size4(&self) -> usize {
        if self.seq.use_128x128_superblock {
            32
        } else {
            16
        }
    }

    pub fn sb_size(&self) -> usize {
        if self.seq.use_128x128_superblock {
            BLOCK_128X128
        } else {
            BLOCK_64X64
        }
    }

    /// `decode_tile()`.
    pub fn decode(&mut self) -> Result<(), Error> {
        let sb4 = self.sb_size4();
        let mut r = self.row_start;
        while r < self.row_end {
            self.left_level = [[0; 32]; 3];
            self.left_dc = [[0; 32]; 3];
            let mut c = self.col_start;
            while c < self.col_end {
                self.read_deltas = self.hdr.delta_q_present;
                self.clear_cdef(r, c);
                self.clear_block_decoded(r, c);
                self.read_lr(r, c);
                self.decode_partition(r, c, self.sb_size())?;
                if self.msac.overrun() {
                    return Err(Error::Truncated);
                }
                c += sb4;
            }
            r += sb4;
        }
        Ok(())
    }

    fn clear_cdef(&mut self, r: usize, c: usize) {
        let n = if self.seq.use_128x128_superblock {
            2
        } else {
            1
        };
        let cols = self.frame.cdef_cols;
        for y in 0..n {
            for x in 0..n {
                let (row, col) = (r / 16 + y, c / 16 + x);
                if col < cols
                    && let Some(v) = self.frame.cdef_idx.get_mut(row * cols + col)
                {
                    *v = -1;
                }
            }
        }
    }

    fn clear_block_decoded(&mut self, r: usize, c: usize) {
        let sb4 = self.sb_size4() as isize;
        for plane in 0..self.frame.num_planes {
            let (sx, sy) = self.subsampling(plane);
            let width = ((self.col_end - c) >> sx) as isize;
            let height = ((self.row_end - r) >> sy) as isize;
            for y in -1..=(sb4 >> sy) {
                for x in -1..=(sb4 >> sx) {
                    let v = (y < 0 && x < width) || (x < 0 && y < height);
                    self.decoded[plane][((y + 1) * 34 + x + 1) as usize] = v;
                }
            }
            self.decoded[plane][(((sb4 >> sy) + 1) * 34) as usize] = false;
        }
    }

    #[inline]
    pub fn subsampling(&self, plane: usize) -> (usize, usize) {
        if plane == 0 {
            (0, 0)
        } else {
            (self.frame.ss_x, self.frame.ss_y)
        }
    }

    pub fn is_inside(&self, r: isize, c: isize) -> bool {
        c >= self.col_start as isize
            && c < self.col_end as isize
            && r >= self.row_start as isize
            && r < self.row_end as isize
    }

    /// The information of the block at a 4x4 position of the frame.
    pub fn mi(&self, r: usize, c: usize) -> &Mi {
        &self.frame.mi[r * self.hdr.mi_cols + c]
    }

    fn decode_partition(&mut self, r: usize, c: usize, size: usize) -> Result<(), Error> {
        if r >= self.hdr.mi_rows || c >= self.hdr.mi_cols {
            return Ok(());
        }
        let avail_u = self.is_inside(r as isize - 1, c as isize);
        let avail_l = self.is_inside(r as isize, c as isize - 1);
        let num4 = usize::from(NUM_4X4_BLOCKS_WIDE[size]);
        let half = num4 >> 1;
        let quarter = half >> 1;
        let has_rows = r + half < self.hdr.mi_rows;
        let has_cols = c + half < self.hdr.mi_cols;
        let partition = if size < BLOCK_8X8 {
            PARTITION_NONE
        } else {
            let bsl = MI_WIDTH_LOG2[size];
            let above = avail_u && MI_WIDTH_LOG2[usize::from(self.mi(r - 1, c).mi_size)] < bsl;
            let left = avail_l && MI_HEIGHT_LOG2[usize::from(self.mi(r, c - 1).mi_size)] < bsl;
            let ctx = usize::from(left) * 2 + usize::from(above);
            if has_rows && has_cols {
                let cdf = &mut self.cdf;
                match bsl {
                    1 => self.msac.symbol(&mut cdf.partition_w8[ctx]),
                    2 => self.msac.symbol(&mut cdf.partition_w16[ctx]),
                    3 => self.msac.symbol(&mut cdf.partition_w32[ctx]),
                    4 => self.msac.symbol(&mut cdf.partition_w64[ctx]),
                    _ => self.msac.symbol(&mut cdf.partition_w128[ctx]),
                }
            } else if has_cols || has_rows {
                let cdf: &[u16] = match bsl {
                    2 => &self.cdf.partition_w16[ctx],
                    3 => &self.cdf.partition_w32[ctx],
                    4 => &self.cdf.partition_w64[ctx],
                    _ => &self.cdf.partition_w128[ctx],
                };
                // The probability of one symbol: the stored values count down from 32768.
                // The last element of the array is the adaptation counter; the last symbol's
                // value is zero.
                let value = |s: usize| {
                    if s + 1 < cdf.len() {
                        u32::from(cdf[s])
                    } else {
                        0
                    }
                };
                let p = |s: usize| value(s - 1) - value(s);
                let big = size != BLOCK_128X128;
                let sum = if has_cols {
                    p(PARTITION_VERT)
                        + p(PARTITION_SPLIT)
                        + p(PARTITION_HORZ_A)
                        + p(PARTITION_VERT_A)
                        + p(PARTITION_VERT_B)
                        + if big { p(PARTITION_HORZ_4 + 1) } else { 0 }
                } else {
                    p(PARTITION_HORZ)
                        + p(PARTITION_SPLIT)
                        + p(PARTITION_HORZ_A)
                        + p(PARTITION_HORZ_B)
                        + p(PARTITION_VERT_A)
                        + if big { p(PARTITION_HORZ_4) } else { 0 }
                };
                let split = self.msac.flag_static(sum as u16);
                match (split, has_cols) {
                    (true, _) => PARTITION_SPLIT,
                    (false, true) => PARTITION_HORZ,
                    (false, false) => PARTITION_VERT,
                }
            } else {
                PARTITION_SPLIT
            }
        };
        let sub = usize::from(PARTITION_SUBSIZE[partition][size]);
        let split = usize::from(PARTITION_SUBSIZE[PARTITION_SPLIT][size]);
        // Sizes the tables do not have cannot be coded by a valid stream.
        if sub >= 22 {
            return Err(Error::Invalid("partition"));
        }
        match partition {
            PARTITION_NONE => self.decode_block(r, c, sub)?,
            PARTITION_HORZ => {
                self.decode_block(r, c, sub)?;
                if has_rows {
                    self.decode_block(r + half, c, sub)?;
                }
            }
            PARTITION_VERT => {
                self.decode_block(r, c, sub)?;
                if has_cols {
                    self.decode_block(r, c + half, sub)?;
                }
            }
            PARTITION_SPLIT => {
                self.decode_partition(r, c, sub)?;
                self.decode_partition(r, c + half, sub)?;
                self.decode_partition(r + half, c, sub)?;
                self.decode_partition(r + half, c + half, sub)?;
            }
            PARTITION_HORZ_A => {
                self.decode_block(r, c, split)?;
                self.decode_block(r, c + half, split)?;
                self.decode_block(r + half, c, sub)?;
            }
            PARTITION_HORZ_B => {
                self.decode_block(r, c, sub)?;
                self.decode_block(r + half, c, split)?;
                self.decode_block(r + half, c + half, split)?;
            }
            PARTITION_VERT_A => {
                self.decode_block(r, c, split)?;
                self.decode_block(r + half, c, split)?;
                self.decode_block(r, c + half, sub)?;
            }
            PARTITION_VERT_B => {
                self.decode_block(r, c, sub)?;
                self.decode_block(r, c + half, split)?;
                self.decode_block(r + half, c + half, split)?;
            }
            PARTITION_HORZ_4 => {
                for i in 0..4 {
                    if i < 3 || r + quarter * 3 < self.hdr.mi_rows {
                        self.decode_block(r + quarter * i, c, sub)?;
                    }
                }
            }
            _ => {
                for i in 0..4 {
                    if i < 3 || c + quarter * 3 < self.hdr.mi_cols {
                        self.decode_block(r, c + quarter * i, sub)?;
                    }
                }
            }
        }
        Ok(())
    }

    fn decode_block(&mut self, r: usize, c: usize, size: usize) -> Result<(), Error> {
        // A block past the frame's edge is not coded.
        if r >= self.hdr.mi_rows || c >= self.hdr.mi_cols {
            return Ok(());
        }
        let bw4 = usize::from(NUM_4X4_BLOCKS_WIDE[size]);
        let bh4 = usize::from(NUM_4X4_BLOCKS_HIGH[size]);
        let (ss_x, ss_y) = (self.frame.ss_x, self.frame.ss_y);
        let has_chroma = self.frame.num_planes > 1
            && !(bh4 == 1 && ss_y != 0 && r & 1 == 0)
            && !(bw4 == 1 && ss_x != 0 && c & 1 == 0);
        let (ri, ci) = (r as isize, c as isize);
        let avail_u = self.is_inside(ri - 1, ci);
        let avail_l = self.is_inside(ri, ci - 1);
        let (mut avail_u_chroma, mut avail_l_chroma) = (false, false);
        if has_chroma {
            avail_u_chroma = if ss_y != 0 && bh4 == 1 {
                self.is_inside(ri - 2, ci)
            } else {
                avail_u
            };
            avail_l_chroma = if ss_x != 0 && bw4 == 1 {
                self.is_inside(ri, ci - 2)
            } else {
                avail_l
            };
        }
        self.b = Block {
            row: r,
            col: c,
            size,
            bw4,
            bh4,
            has_chroma,
            avail_u,
            avail_l,
            avail_u_chroma,
            avail_l_chroma,
            y_mode: DC_PRED,
            uv_mode: DC_PRED,
            ..Block::default()
        };
        // 4:2:2 has no chroma size for some tall blocks; a valid stream does not use them.
        if has_chroma && self.plane_residual_size(size, 1) >= 22 {
            return Err(Error::Invalid("block size for the subsampling"));
        }
        self.mode_info()?;
        self.palette_tokens();
        let inter_tx = self.read_block_tx_size();
        if self.b.skip {
            self.reset_block_context();
        }

        let mut palette = 0;
        if self.b.palette_y != 0 || self.b.palette_uv != 0 {
            palette = self.frame.palettes.len() as u32;
            self.frame.palettes.push(self.b.colors);
        }
        let b = &self.b;
        let info = Mi {
            mi_size: size as u8,
            y_mode: b.y_mode,
            uv_mode: b.uv_mode,
            skip: b.skip,
            intrabc: b.intrabc,
            inter_tx_size: b.tx_size as u8,
            segment_id: b.segment_id as u8,
            palette_y: b.palette_y as u8,
            palette_uv: b.palette_uv as u8,
            delta_lf: self.delta_lf,
            mv: [b.mv[0] as i16, b.mv[1] as i16],
            palette,
            written: true,
        };
        let cols = self.hdr.mi_cols;
        let x_end = (c + bw4).min(cols);
        for y in r..(r + bh4).min(self.hdr.mi_rows) {
            let row = &mut self.frame.mi[y * cols + c..y * cols + x_end];
            row.fill(info);
        }
        if let Some(sizes) = inter_tx {
            for y in r..(r + bh4).min(self.hdr.mi_rows) {
                for x in c..x_end {
                    self.frame.mi[y * cols + x].inter_tx_size = sizes[(y - r) * 32 + (x - c)];
                }
            }
        }
        if self.b.intrabc {
            self.predict_intrabc();
        }
        self.residual();
        Ok(())
    }

    fn reset_block_context(&mut self) {
        let b = self.b;
        for plane in 0..1 + 2 * usize::from(b.has_chroma) {
            let (sx, sy) = self.subsampling(plane);
            let cols = b.col >> sx..(b.col + b.bw4) >> sx;
            self.above_level[plane][cols.clone()].fill(0);
            self.above_dc[plane][cols].fill(0);
            for i in b.row >> sy..(b.row + b.bh4) >> sy {
                self.left_level[plane][i & 31] = 0;
                self.left_dc[plane][i & 31] = 0;
            }
        }
    }

    /// `intra_frame_mode_info()`.
    fn mode_info(&mut self) -> Result<(), Error> {
        let hdr = self.hdr;
        if hdr.seg_id_pre_skip {
            self.intra_segment_id();
        }
        self.read_skip();
        if !hdr.seg_id_pre_skip {
            self.intra_segment_id();
        }
        self.read_cdef();
        self.read_delta_qindex();
        self.read_delta_lf();
        self.read_deltas = false;
        if hdr.allow_intrabc {
            self.b.intrabc = self.msac.flag(&mut self.cdf.intrabc);
        }
        if self.b.intrabc {
            return self.intrabc_mv();
        }
        let b = self.b;
        const MODE_CTX: [usize; 13] = [0, 1, 2, 3, 4, 4, 4, 4, 3, 0, 1, 2, 0];
        let above = if b.avail_u {
            self.mi(b.row - 1, b.col).y_mode
        } else {
            DC_PRED
        };
        let left = if b.avail_l {
            self.mi(b.row, b.col - 1).y_mode
        } else {
            DC_PRED
        };
        let cdf = &mut self.cdf.intra_frame_y_mode[MODE_CTX[usize::from(above)]]
            [MODE_CTX[usize::from(left)]];
        self.b.y_mode = self.msac.symbol(cdf) as u8;
        self.b.angle_delta_y = self.read_angle_delta(self.b.y_mode);
        if b.has_chroma {
            let uv_size = self.plane_residual_size(b.size, 1);
            let max_side = 4 * b.bw4.max(b.bh4);
            let cfl_allowed = if self.b.lossless {
                uv_size == BLOCK_4X4
            } else {
                max_side <= 32
            };
            let y_mode = usize::from(self.b.y_mode);
            self.b.uv_mode = if cfl_allowed {
                self.msac.symbol(&mut self.cdf.uv_mode_cfl_allowed[y_mode]) as u8
            } else {
                self.msac
                    .symbol(&mut self.cdf.uv_mode_cfl_not_allowed[y_mode]) as u8
            };
            if self.b.uv_mode == UV_CFL_PRED {
                self.read_cfl_alphas();
            }
            self.b.angle_delta_uv = self.read_angle_delta(self.b.uv_mode);
        }
        if b.size >= BLOCK_8X8 && b.bw4 <= 16 && b.bh4 <= 16 && hdr.allow_screen_content_tools {
            self.palette_mode_info();
        }
        if self.seq.enable_filter_intra
            && self.b.y_mode == DC_PRED
            && self.b.palette_y == 0
            && b.bw4.max(b.bh4) <= 8
            && self.msac.flag(&mut self.cdf.filter_intra[b.size])
        {
            self.b.filter_mode = Some(self.msac.symbol(&mut self.cdf.filter_intra_mode) as u8);
        }
        Ok(())
    }

    fn read_angle_delta(&mut self, mode: u8) -> i32 {
        if self.b.size >= BLOCK_8X8 && (V_PRED..=crate::predict::D67_PRED).contains(&mode) {
            let cdf = &mut self.cdf.angle_delta[usize::from(mode - V_PRED)];
            self.msac.symbol(cdf) as i32 - 3
        } else {
            0
        }
    }

    fn read_cfl_alphas(&mut self) {
        let signs = self.msac.symbol(&mut self.cdf.cfl_sign);
        let (u, v) = ((signs + 1) / 3, (signs + 1) % 3);
        // Sign 0 is zero, 1 negative, 2 positive.
        for (plane, (sign, other)) in [(u, v), (v, u)].into_iter().enumerate() {
            if sign != 0 {
                let cdf = &mut self.cdf.cfl_alpha[(sign - 1) * 3 + other];
                let alpha = 1 + self.msac.symbol(cdf) as i32;
                self.b.cfl_alpha[plane] = if sign == 1 { -alpha } else { alpha };
            }
        }
    }

    fn intra_segment_id(&mut self) {
        let hdr = self.hdr;
        if hdr.segmentation_enabled {
            let b = self.b;
            let prev = |avail: bool, r: usize, c: usize| {
                avail.then(|| i32::from(self.mi(r, c).segment_id))
            };
            let ul = prev(
                b.avail_u && b.avail_l,
                b.row.wrapping_sub(1),
                b.col.wrapping_sub(1),
            );
            let u = prev(b.avail_u, b.row.wrapping_sub(1), b.col);
            let l = prev(b.avail_l, b.row, b.col.wrapping_sub(1));
            let pred = match (u, l) {
                (None, l) => l.unwrap_or(0),
                (Some(u), None) => u,
                (Some(u), Some(l)) => {
                    if ul == Some(u) {
                        u
                    } else {
                        l
                    }
                }
            };
            let id = if b.skip {
                pred
            } else {
                let ctx = match (ul, u, l) {
                    (Some(ul), Some(u), Some(l)) => {
                        if ul == u && ul == l {
                            2
                        } else if ul == u || ul == l || u == l {
                            1
                        } else {
                            0
                        }
                    }
                    _ => 0,
                };
                let diff = self.msac.symbol(&mut self.cdf.segment_id[ctx]) as i32;
                neg_deinterleave(diff, pred, hdr.last_active_seg_id as i32 + 1)
            };
            // Out of range is not a valid stream.
            self.b.segment_id = id.clamp(0, 7) as usize;
        }
        self.b.lossless = hdr.lossless[self.b.segment_id];
    }

    fn seg_feature(&self, feature: usize) -> bool {
        self.hdr.segmentation_enabled && self.hdr.feature_enabled[self.b.segment_id][feature]
    }

    fn read_skip(&mut self) {
        if self.hdr.seg_id_pre_skip && self.seg_feature(SEG_LVL_SKIP) {
            self.b.skip = true;
            return;
        }
        let b = self.b;
        let mut ctx = 0;
        if b.avail_u {
            ctx += usize::from(self.mi(b.row - 1, b.col).skip);
        }
        if b.avail_l {
            ctx += usize::from(self.mi(b.row, b.col - 1).skip);
        }
        self.b.skip = self.msac.flag(&mut self.cdf.skip[ctx]);
    }

    fn read_cdef(&mut self) {
        let hdr = self.hdr;
        let b = self.b;
        if b.skip || hdr.coded_lossless || !self.seq.enable_cdef || hdr.allow_intrabc {
            return;
        }
        let cols = self.frame.cdef_cols;
        let (r, c) = (b.row / 16, b.col / 16);
        if self.frame.cdef_idx[r * cols + c] == -1 {
            let idx = self.msac.literal(hdr.cdef_bits) as i8;
            for y in r..(b.row + b.bh4).min(hdr.mi_rows).div_ceil(16) {
                for x in c..(b.col + b.bw4).min(hdr.mi_cols).div_ceil(16) {
                    self.frame.cdef_idx[y * cols + x] = idx;
                }
            }
            // A superblock-sized block of which only the first part is in the frame.
            self.frame.cdef_idx[r * cols + c] = idx;
        }
    }

    fn read_delta_qindex(&mut self) {
        if self.b.size == self.sb_size() && self.b.skip || !self.read_deltas {
            return;
        }
        let mut abs = self.msac.symbol(&mut self.cdf.delta_q) as i32;
        if abs == 3 {
            let bits = self.msac.literal(3) + 1;
            abs = self.msac.literal(bits) as i32 + (1 << bits) + 1;
        }
        if abs != 0 {
            let value = if self.msac.bool() { -abs } else { abs };
            self.current_qindex =
                (self.current_qindex + (value << self.hdr.delta_q_res)).clamp(1, 255);
        }
    }

    fn read_delta_lf(&mut self) {
        if self.b.size == self.sb_size() && self.b.skip
            || !(self.read_deltas && self.hdr.delta_lf_present)
        {
            return;
        }
        let count = match (self.hdr.delta_lf_multi, self.frame.num_planes > 1) {
            (false, _) => 1,
            (true, true) => 4,
            (true, false) => 2,
        };
        for i in 0..count {
            let cdf = if self.hdr.delta_lf_multi {
                &mut self.cdf.delta_lf_multi[i]
            } else {
                &mut self.cdf.delta_lf
            };
            let mut abs = self.msac.symbol(cdf) as i32;
            if abs == 3 {
                let n = self.msac.literal(3) + 1;
                abs = self.msac.literal(n) as i32 + (1 << n) + 1;
            }
            if abs != 0 {
                let value = if self.msac.bool() { -abs } else { abs };
                let next = i32::from(self.delta_lf[i]) + (value << self.hdr.delta_lf_res);
                self.delta_lf[i] = next.clamp(-63, 63) as i8;
            }
        }
    }

    /// The quantizer index of the current block (`get_qindex( 0, segment_id )`).
    pub fn qindex(&self) -> i32 {
        let hdr = self.hdr;
        let base = if hdr.delta_q_present {
            self.current_qindex
        } else {
            hdr.base_q_idx
        };
        hdr.seg_qindex(self.b.segment_id, base)
    }

    /// `read_block_tx_size()`. For intra block copy the sizes of the transform tree are
    /// returned, 32 to a row.
    fn read_block_tx_size(&mut self) -> Option<Box<[u8; 32 * 32]>> {
        let b = self.b;
        let max_rect = usize::from(MAX_TX_SIZE_RECT[b.size]);
        if self.hdr.tx_mode_select && b.size > BLOCK_4X4 && b.intrabc && !b.skip && !b.lossless {
            let w4 = usize::from(TX_WIDTH[max_rect]) / 4;
            let h4 = usize::from(TX_HEIGHT[max_rect]) / 4;
            let mut sizes = Box::new([max_rect as u8; 32 * 32]);
            for row in (b.row..b.row + b.bh4).step_by(h4) {
                for col in (b.col..b.col + b.bw4).step_by(w4) {
                    self.read_var_tx(row, col, max_rect, 0, &mut sizes);
                }
            }
            return Some(sizes);
        }
        if b.lossless {
            self.b.tx_size = TX_4X4;
            return None;
        }
        self.b.tx_size = max_rect;
        // An intra block copy block is inter: its size is only read when it has residual.
        let allow_select = !b.skip || !b.intrabc;
        if b.size > BLOCK_4X4 && allow_select && self.hdr.tx_mode_select {
            let max_depth = [
                0, 1, 1, 1, 2, 2, 2, 3, 3, 3, 4, 4, 4, 4, 4, 4, 2, 2, 3, 3, 4, 4,
            ][b.size] as usize;
            let max_w = usize::from(TX_WIDTH[max_rect]);
            let max_h = usize::from(TX_HEIGHT[max_rect]);
            let above_w = if !b.avail_u {
                0
            } else {
                let m = self.mi(b.row - 1, b.col);
                if m.intrabc {
                    4 * usize::from(NUM_4X4_BLOCKS_WIDE[usize::from(m.mi_size)])
                } else {
                    self.above_tx_width(b.row, b.col)
                }
            };
            let left_h = if !b.avail_l {
                0
            } else {
                let m = self.mi(b.row, b.col - 1);
                if m.intrabc {
                    4 * usize::from(NUM_4X4_BLOCKS_HIGH[usize::from(m.mi_size)])
                } else {
                    self.left_tx_height(b.row, b.col)
                }
            };
            let ctx = usize::from(above_w >= max_w) + usize::from(left_h >= max_h);
            let cdf = &mut self.cdf;
            let depth = match max_depth {
                4 => self.msac.symbol(&mut cdf.tx_64x64[ctx]),
                3 => self.msac.symbol(&mut cdf.tx_32x32[ctx]),
                2 => self.msac.symbol(&mut cdf.tx_16x16[ctx]),
                _ => self.msac.symbol(&mut cdf.tx_8x8[ctx]),
            };
            for _ in 0..depth {
                self.b.tx_size = usize::from(SPLIT_TX_SIZE[self.b.tx_size]);
            }
        }
        None
    }

    fn above_tx_width(&self, row: usize, col: usize) -> usize {
        if row == self.b.row {
            if !self.b.avail_u {
                return 64;
            }
            let m = self.mi(row - 1, col);
            if m.skip && m.intrabc {
                return 4 * usize::from(NUM_4X4_BLOCKS_WIDE[usize::from(m.mi_size)]);
            }
        }
        usize::from(TX_WIDTH[usize::from(self.mi(row - 1, col).inter_tx_size)])
    }

    fn left_tx_height(&self, row: usize, col: usize) -> usize {
        if col == self.b.col {
            if !self.b.avail_l {
                return 64;
            }
            let m = self.mi(row, col - 1);
            if m.skip && m.intrabc {
                return 4 * usize::from(NUM_4X4_BLOCKS_HIGH[usize::from(m.mi_size)]);
            }
        }
        usize::from(TX_HEIGHT[usize::from(self.mi(row, col - 1).inter_tx_size)])
    }

    fn read_var_tx(
        &mut self,
        row: usize,
        col: usize,
        tx: usize,
        depth: u32,
        sizes: &mut [u8; 32 * 32],
    ) {
        let b = self.b;
        if row >= self.hdr.mi_rows || col >= self.hdr.mi_cols {
            return;
        }
        let split = if tx == TX_4X4 || depth == 2 {
            false
        } else {
            // The sizes chosen so far for this block are read through the frame's array.
            let cols = self.hdr.mi_cols;
            let above = if row == b.row {
                self.above_tx_width(row, col)
            } else {
                usize::from(TX_WIDTH[usize::from(sizes[(row - b.row - 1) * 32 + col - b.col])])
            };
            let left = if col == b.col {
                self.left_tx_height(row, col)
            } else {
                usize::from(TX_HEIGHT[usize::from(sizes[(row - b.row) * 32 + col - b.col - 1])])
            };
            debug_assert!(cols > 0);
            let size = (4 * b.bw4.max(b.bh4)).min(64);
            // The square transform size of that side.
            let max_sqr = size.trailing_zeros() as usize - 2;
            let ctx = usize::from(usize::from(TX_SIZE_SQR_UP[tx]) != max_sqr) * 3
                + (TX_64X64 - max_sqr) * 6
                + usize::from(above < usize::from(TX_WIDTH[tx]))
                + usize::from(left < usize::from(TX_HEIGHT[tx]));
            self.msac.flag(&mut self.cdf.txfm_split[ctx.min(20)])
        };
        let w4 = usize::from(TX_WIDTH[tx]) / 4;
        let h4 = usize::from(TX_HEIGHT[tx]) / 4;
        if split {
            let sub = usize::from(SPLIT_TX_SIZE[tx]);
            let step_w = usize::from(TX_WIDTH[sub]) / 4;
            let step_h = usize::from(TX_HEIGHT[sub]) / 4;
            for i in (0..h4).step_by(step_h) {
                for j in (0..w4).step_by(step_w) {
                    self.read_var_tx(row + i, col + j, sub, depth + 1, sizes);
                }
            }
        } else {
            for i in 0..h4 {
                for j in 0..w4 {
                    let (y, x) = (row - b.row + i, col - b.col + j);
                    if y < 32 && x < 32 {
                        sizes[y * 32 + x] = tx as u8;
                    }
                }
            }
            self.b.tx_size = tx;
        }
    }

    pub fn plane_residual_size(&self, size: usize, plane: usize) -> usize {
        let (sx, sy) = self.subsampling(plane);
        usize::from(SUBSAMPLED_SIZE[size][sx][sy])
    }

    /// `read_lr()` for the superblock at (`r`, `c`).
    fn read_lr(&mut self, r: usize, c: usize) {
        let hdr = self.hdr;
        if hdr.allow_intrabc {
            return;
        }
        let w = self.sb_size4();
        for plane in 0..self.frame.num_planes {
            if hdr.lr_type[plane] == RESTORE_NONE {
                continue;
            }
            let (sx, sy) = self.subsampling(plane);
            let unit = hdr.lr_size[plane];
            let lr = &self.frame.lr[plane];
            let (rows, cols) = (lr.unit_rows, lr.unit_cols);
            let row_start = (r * (4 >> sy)).div_ceil(unit);
            let row_end = rows.min(((r + w) * (4 >> sy)).div_ceil(unit));
            let (num, den) = if hdr.use_superres {
                ((4 >> sx) * hdr.superres_denom as usize, unit * 8)
            } else {
                (4 >> sx, unit)
            };
            let col_start = (c * num).div_ceil(den);
            let col_end = cols.min(((c + w) * num).div_ceil(den));
            for row in row_start..row_end {
                for col in col_start..col_end {
                    let unit = self.read_lr_unit(plane);
                    self.frame.lr[plane].units[row * cols + col] = unit;
                }
            }
        }
    }

    fn read_lr_unit(&mut self, plane: usize) -> LrUnit {
        let kind = match self.hdr.lr_type[plane] {
            RESTORE_WIENER => u8::from(self.msac.flag(&mut self.cdf.use_wiener)) * RESTORE_WIENER,
            RESTORE_SGRPROJ => {
                u8::from(self.msac.flag(&mut self.cdf.use_sgrproj)) * RESTORE_SGRPROJ
            }
            _ => self.msac.symbol(&mut self.cdf.restoration_type) as u8,
        };
        let mut unit = LrUnit {
            kind,
            ..LrUnit::default()
        };
        if unit.kind == RESTORE_WIENER {
            const MIN: [i32; 3] = [-5, -23, -17];
            const MAX: [i32; 3] = [10, 8, 46];
            const K: [u32; 3] = [1, 2, 3];
            for pass in 0..2 {
                for j in usize::from(plane != 0)..3 {
                    let reference = i32::from(self.ref_wiener[plane][pass][j]);
                    let v = self.signed_subexp(MIN[j], MAX[j] + 1, K[j], reference);
                    unit.wiener[pass][j] = v as i8;
                    self.ref_wiener[plane][pass][j] = v as i8;
                }
            }
        } else if unit.kind == RESTORE_SGRPROJ {
            const MIN: [i32; 2] = [-96, -32];
            const MAX: [i32; 2] = [31, 95];
            unit.sgr_set = self.msac.literal(4) as u8;
            for i in 0..2 {
                let radius = SGR_PARAMS[usize::from(unit.sgr_set)][i * 2];
                let v = if radius != 0 {
                    let reference = i32::from(self.ref_sgr[plane][i]);
                    self.signed_subexp(MIN[i], MAX[i] + 1, 4, reference)
                } else if i == 1 {
                    ((1 << 7) - i32::from(self.ref_sgr[plane][0])).clamp(MIN[i], MAX[i])
                } else {
                    0
                };
                unit.sgr_xqd[i] = v as i8;
                self.ref_sgr[plane][i] = v as i8;
            }
        }
        unit
    }

    /// `decode_signed_subexp_with_ref_bool`.
    fn signed_subexp(&mut self, low: i32, high: i32, k: u32, reference: i32) -> i32 {
        let mx = high - low;
        let r = reference - low;
        let mut i = 0;
        let mut mk = 0i32;
        let v = loop {
            let b2 = if i != 0 { k + i - 1 } else { k };
            let a = 1 << b2;
            if mx <= mk + 3 * a {
                break self.msac.ns((mx - mk) as u32) as i32 + mk;
            }
            if self.msac.bool() {
                i += 1;
                mk += a;
            } else {
                break self.msac.literal(b2) as i32 + mk;
            }
        };
        let recenter = |r: i32, v: i32| {
            if v > 2 * r {
                v
            } else if v & 1 != 0 {
                r - ((v + 1) >> 1)
            } else {
                r + (v >> 1)
            }
        };
        let x = if (r << 1) <= mx {
            recenter(r, v)
        } else {
            mx - 1 - recenter(mx - 1 - r, v)
        };
        x + low
    }
}

fn neg_deinterleave(diff: i32, r: i32, max: i32) -> i32 {
    if r == 0 {
        return diff;
    }
    if r >= max - 1 {
        return max - diff - 1;
    }
    let near = 2 * r.min(max - r - 1);
    if diff <= near {
        if diff & 1 != 0 {
            r + ((diff + 1) >> 1)
        } else {
            r - (diff >> 1)
        }
    } else if 2 * r < max {
        diff
    } else {
        max - (diff + 1)
    }
}

/// `Subsampled_Size[ size ][ subX ][ subY ]`; 22 where there is none.
const SUBSAMPLED_SIZE: [[[u8; 2]; 2]; 22] = {
    const X: u8 = 22;
    [
        [[0, 0], [0, 0]],
        [[1, 0], [X, 0]],
        [[2, X], [0, 0]],
        [[3, 2], [1, 0]],
        [[4, 3], [X, 1]],
        [[5, X], [3, 2]],
        [[6, 5], [4, 3]],
        [[7, 6], [X, 4]],
        [[8, X], [6, 5]],
        [[9, 8], [7, 6]],
        [[10, 9], [X, 7]],
        [[11, X], [9, 8]],
        [[12, 11], [10, 9]],
        [[13, 12], [X, 10]],
        [[14, X], [12, 11]],
        [[15, 14], [13, 12]],
        [[16, 1], [X, 1]],
        [[17, X], [2, 2]],
        [[18, 4], [X, 16]],
        [[19, X], [5, 17]],
        [[20, 7], [X, 18]],
        [[21, X], [8, 19]],
    ]
};
