//! The coefficients of one transform block: `coeffs()` of section 5.11.39 with its contexts,
//! and the dequantization of section 7.12.3.

use crate::consts::*;
use crate::tables::*;
use crate::tile::Tile;

/// The levels of the block being read, with a margin of zeros for the contexts.
const LEVELS_STRIDE: usize = 36;

/// What [`Tile::coefficients`] found.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Coefficients {
    pub eob: usize,
    pub tx_type: usize,
    /// Rows from the top that hold a nonzero coefficient.
    pub rows: usize,
}

const TX_TYPE_INTRA_INV_SET1: [usize; 7] = [
    IDTX, DCT_DCT, V_DCT, H_DCT, 3, // ADST_ADST
    1, // ADST_DCT
    2, // DCT_ADST
];
const TX_TYPE_INTRA_INV_SET2: [usize; 5] = [IDTX, DCT_DCT, 3, 1, 2];
const TX_TYPE_INTER_INV_SET1: [usize; 16] = [
    IDTX, V_DCT, H_DCT, V_ADST, H_ADST, V_FLIPADST, H_FLIPADST, 0, 1, 2, 4, 5, 3, 6, 7, 8,
];
const TX_TYPE_INTER_INV_SET2: [usize; 12] = [IDTX, V_DCT, H_DCT, 0, 1, 2, 4, 5, 3, 6, 7, 8];

/// The transform sets; the values order them by size.
#[derive(Clone, Copy, PartialEq, Eq)]
enum TxSet {
    DctOnly,
    Intra1,
    Intra2,
    Inter1,
    Inter2,
    Inter3,
}

/// The types of a set, as a bit mask.
fn set_mask(set: TxSet) -> u16 {
    match set {
        TxSet::DctOnly => 1,
        TxSet::Intra1 => 0x0e0f,
        TxSet::Intra2 => 0x020f,
        TxSet::Inter1 => 0xffff,
        TxSet::Inter2 => 0x0fff,
        TxSet::Inter3 => 0x0201,
    }
}

/// The transform classes of section 8.3: two-dimensional, horizontal only, vertical only.
fn tx_class(tx_type: usize) -> usize {
    match tx_type {
        V_DCT | V_ADST | V_FLIPADST => 2,
        H_DCT | H_ADST | H_FLIPADST => 1,
        _ => 0,
    }
}

fn scan(tx: usize, tx_type: usize) -> &'static [u16] {
    let sizes = match tx {
        TX_16X64 => return &DEFAULT_SCAN_16X32,
        TX_64X16 => return &DEFAULT_SCAN_32X16,
        _ if usize::from(TX_SIZE_SQR_UP[tx]) == TX_64X64 => return &DEFAULT_SCAN_32X32,
        _ => (usize::from(TX_WIDTH[tx]), usize::from(TX_HEIGHT[tx])),
    };
    // IDTX uses the default scan; V_* the row scan, H_* the column scan.
    let kind = if tx_type == IDTX { 0 } else { tx_class(tx_type) };
    macro_rules! three {
        ($d:ident, $m:ident, $c:ident) => {
            match kind {
                0 => &$d,
                2 => &$m,
                _ => &$c,
            }
        };
    }
    match sizes {
        (4, 4) => three!(DEFAULT_SCAN_4X4, MROW_SCAN_4X4, MCOL_SCAN_4X4),
        (4, 8) => three!(DEFAULT_SCAN_4X8, MROW_SCAN_4X8, MCOL_SCAN_4X8),
        (8, 4) => three!(DEFAULT_SCAN_8X4, MROW_SCAN_8X4, MCOL_SCAN_8X4),
        (8, 8) => three!(DEFAULT_SCAN_8X8, MROW_SCAN_8X8, MCOL_SCAN_8X8),
        (8, 16) => three!(DEFAULT_SCAN_8X16, MROW_SCAN_8X16, MCOL_SCAN_8X16),
        (16, 8) => three!(DEFAULT_SCAN_16X8, MROW_SCAN_16X8, MCOL_SCAN_16X8),
        (16, 16) => three!(DEFAULT_SCAN_16X16, MROW_SCAN_16X16, MCOL_SCAN_16X16),
        (4, 16) => three!(DEFAULT_SCAN_4X16, MROW_SCAN_4X16, MCOL_SCAN_4X16),
        (16, 4) => three!(DEFAULT_SCAN_16X4, MROW_SCAN_16X4, MCOL_SCAN_16X4),
        (16, 32) => &DEFAULT_SCAN_16X32,
        (32, 16) => &DEFAULT_SCAN_32X16,
        (8, 32) => &DEFAULT_SCAN_8X32,
        (32, 8) => &DEFAULT_SCAN_32X8,
        _ => &DEFAULT_SCAN_32X32,
    }
}

impl Tile<'_, '_> {
    fn tx_set(&self, tx: usize) -> TxSet {
        let sqr = usize::from(TX_SIZE_SQR[tx]);
        let up = usize::from(TX_SIZE_SQR_UP[tx]);
        if up > TX_32X32 {
            return TxSet::DctOnly;
        }
        if self.b.intrabc {
            if self.hdr.reduced_tx_set || up == TX_32X32 {
                TxSet::Inter3
            } else if sqr == TX_16X16 {
                TxSet::Inter2
            } else {
                TxSet::Inter1
            }
        } else if up == TX_32X32 {
            TxSet::DctOnly
        } else if self.hdr.reduced_tx_set || sqr == TX_16X16 {
            TxSet::Intra2
        } else {
            TxSet::Intra1
        }
    }

    /// `transform_type()`: the luma type, which is also remembered for the chroma planes of
    /// intra block copy.
    fn read_tx_type(&mut self, x4: usize, y4: usize, tx: usize) -> usize {
        let set = self.tx_set(tx);
        let qindex = if self.hdr.segmentation_enabled {
            self.hdr
                .seg_qindex(self.b.segment_id, self.hdr.base_q_idx)
        } else {
            self.hdr.base_q_idx
        };
        let tx_type = if set != TxSet::DctOnly && qindex > 0 {
            let sqr = usize::from(TX_SIZE_SQR[tx]);
            let cdf = &mut self.cdf;
            match set {
                TxSet::Inter1 => {
                    let s = self.msac.symbol(&mut cdf.inter_tx_type_set1[sqr.min(1)]);
                    TX_TYPE_INTER_INV_SET1[s]
                }
                TxSet::Inter2 => {
                    let s = self.msac.symbol(&mut cdf.inter_tx_type_set2);
                    TX_TYPE_INTER_INV_SET2[s]
                }
                TxSet::Inter3 => usize::from(
                    !self.msac.flag(&mut cdf.inter_tx_type_set3[sqr.min(3)]),
                ) * IDTX,
                _ => {
                    // The modes whose direction the filter-intra modes stand for.
                    let dir = match self.b.filter_mode {
                        Some(m) => [0, 1, 2, 6, 0][usize::from(m)],
                        None => usize::from(self.b.y_mode),
                    };
                    if set == TxSet::Intra1 {
                        let s = self
                            .msac
                            .symbol(&mut cdf.intra_tx_type_set1[sqr.min(1)][dir]);
                        TX_TYPE_INTRA_INV_SET1[s]
                    } else {
                        let s = self
                            .msac
                            .symbol(&mut cdf.intra_tx_type_set2[sqr.min(2)][dir]);
                        TX_TYPE_INTRA_INV_SET2[s]
                    }
                }
            }
        } else {
            DCT_DCT
        };
        for j in 0..usize::from(TX_HEIGHT[tx]) / 4 {
            for i in 0..usize::from(TX_WIDTH[tx]) / 4 {
                self.tx_types[((y4 + j) & 31) * 32 + ((x4 + i) & 31)] = tx_type as u8;
            }
        }
        tx_type
    }

    /// `compute_tx_type()` for a chroma plane; `x4`, `y4` in units of the plane.
    fn chroma_tx_type(&self, tx: usize, x4: usize, y4: usize) -> usize {
        if self.b.lossless || usize::from(TX_SIZE_SQR_UP[tx]) > TX_32X32 {
            return DCT_DCT;
        }
        let set = self.tx_set(tx);
        let tx_type = if self.b.intrabc {
            let x = self.b.col.max(x4 << self.frame.ss_x);
            let y = self.b.row.max(y4 << self.frame.ss_y);
            usize::from(self.tx_types[(y & 31) * 32 + (x & 31)])
        } else {
            // Mode_To_Txfm
            usize::from(MODE_TO_TXFM[usize::from(self.b.uv_mode)])
        };
        if set_mask(set) >> tx_type & 1 != 0 {
            tx_type
        } else {
            DCT_DCT
        }
    }

    /// The context of `all_zero`.
    fn skip_context(&self, plane: usize, tx: usize, x4: usize, y4: usize) -> usize {
        let (sx, sy) = self.subsampling(plane);
        let max_x4 = self.hdr.mi_cols >> sx;
        let max_y4 = self.hdr.mi_rows >> sy;
        let w = usize::from(TX_WIDTH[tx]);
        let h = usize::from(TX_HEIGHT[tx]);
        let size = self.plane_residual_size(self.b.size, plane);
        let bw = 4 * usize::from(NUM_4X4_BLOCKS_WIDE[size]);
        let bh = 4 * usize::from(NUM_4X4_BLOCKS_HIGH[size]);
        let nx = (w / 4).min(max_x4.saturating_sub(x4));
        let ny = (h / 4).min(max_y4.saturating_sub(y4));
        let above = &self.above_level[plane][x4..x4 + nx];
        let y = y4 & 31;
        let left = &self.left_level[plane][y..(y + ny).min(32)];
        if plane == 0 {
            if bw == w && bh == h {
                return 0;
            }
            let top = above.iter().copied().max().unwrap_or(0);
            let left = left.iter().copied().max().unwrap_or(0);
            match (top, left) {
                (0, 0) => 1,
                (0, v) | (v, 0) => 2 + usize::from(v > 3),
                _ if top.max(left) <= 3 => 4,
                _ if top.min(left) <= 3 => 5,
                _ => 6,
            }
        } else {
            let above_dc = &self.above_dc[plane][x4..x4 + nx];
            let left_dc = &self.left_dc[plane][y..(y + ny).min(32)];
            let a = above.iter().chain(above_dc).any(|&v| v != 0);
            let l = left.iter().chain(left_dc).any(|&v| v != 0);
            7 + usize::from(a) + usize::from(l) + if bw * bh > w * h { 3 } else { 0 }
        }
    }

    fn set_coeff_context(&mut self, plane: usize, tx: usize, x4: usize, y4: usize, v: (u8, u8)) {
        let w4 = usize::from(TX_WIDTH[tx]) / 4;
        let h4 = usize::from(TX_HEIGHT[tx]) / 4;
        self.above_level[plane][x4..x4 + w4].fill(v.0);
        self.above_dc[plane][x4..x4 + w4].fill(v.1);
        let y = y4 & 31;
        let end = (y + h4).min(32);
        self.left_level[plane][y..end].fill(v.0);
        self.left_dc[plane][y..end].fill(v.1);
    }

    fn dc_sign_context(&self, plane: usize, tx: usize, x4: usize, y4: usize) -> usize {
        let (sx, sy) = self.subsampling(plane);
        let max_x4 = self.hdr.mi_cols >> sx;
        let max_y4 = self.hdr.mi_rows >> sy;
        let nx = (usize::from(TX_WIDTH[tx]) / 4).min(max_x4.saturating_sub(x4));
        let ny = (usize::from(TX_HEIGHT[tx]) / 4).min(max_y4.saturating_sub(y4));
        let y = y4 & 31;
        let sign = |&v: &u8| match v {
            1 => -1i32,
            2 => 1,
            _ => 0,
        };
        let sum: i32 = self.above_dc[plane][x4..x4 + nx]
            .iter()
            .map(sign)
            .chain(self.left_dc[plane][y..(y + ny).min(32)].iter().map(sign))
            .sum();
        match sum {
            0 => 0,
            i32::MIN..0 => 1,
            _ => 2,
        }
    }

    /// `coeffs()`: reads the block at (`x4`, `y4`) of `plane` and leaves the dequantized
    /// coefficients in `self.coeffs`, `min(w, 32)` to a row.
    pub(crate) fn coefficients(
        &mut self,
        plane: usize,
        tx: usize,
        x4: usize,
        y4: usize,
    ) -> Coefficients {
        let tx_ctx = (usize::from(TX_SIZE_SQR[tx]) + usize::from(TX_SIZE_SQR_UP[tx]) + 1) >> 1;
        let ptype = usize::from(plane > 0);
        let skip_ctx = self.skip_context(plane, tx, x4, y4);
        if self.msac.flag(&mut self.cdf.txb_skip[tx_ctx][skip_ctx]) {
            self.set_coeff_context(plane, tx, x4, y4, (0, 0));
            if plane == 0 {
                for j in 0..usize::from(TX_HEIGHT[tx]) / 4 {
                    for i in 0..usize::from(TX_WIDTH[tx]) / 4 {
                        self.tx_types[((y4 + j) & 31) * 32 + ((x4 + i) & 31)] = DCT_DCT as u8;
                    }
                }
            }
            return Coefficients {
                eob: 0,
                tx_type: DCT_DCT,
                rows: 0,
            };
        }
        let tx_type = if plane == 0 {
            let t = self.read_tx_type(x4, y4, tx);
            if self.b.lossless || usize::from(TX_SIZE_SQR_UP[tx]) > TX_32X32 {
                DCT_DCT
            } else {
                t
            }
        } else {
            self.chroma_tx_type(tx, x4, y4)
        };
        let scan = scan(tx, tx_type);
        let class = tx_class(tx_type);

        let adj = usize::from(ADJUSTED_TX_SIZE[tx]);
        let bwl = usize::from(TX_WIDTH_LOG2[adj]);
        let width = 1usize << bwl;
        let height = usize::from(TX_HEIGHT[adj]);
        let area = width * height;

        // The position of the last nonzero coefficient.
        let multi = usize::from(TX_WIDTH_LOG2[tx].min(5) + TX_HEIGHT_LOG2[tx].min(5)) - 4;
        let ctx = usize::from(class != 0);
        let cdf = &mut self.cdf;
        let eob_pt = 1 + match multi {
            0 => self.msac.symbol(&mut cdf.eob_pt_16[ptype][ctx]),
            1 => self.msac.symbol(&mut cdf.eob_pt_32[ptype][ctx]),
            2 => self.msac.symbol(&mut cdf.eob_pt_64[ptype][ctx]),
            3 => self.msac.symbol(&mut cdf.eob_pt_128[ptype][ctx]),
            4 => self.msac.symbol(&mut cdf.eob_pt_256[ptype][ctx]),
            5 => self.msac.symbol(&mut cdf.eob_pt_512[ptype]),
            _ => self.msac.symbol(&mut cdf.eob_pt_1024[ptype]),
        };
        let mut eob = if eob_pt < 2 {
            eob_pt
        } else {
            (1 << (eob_pt - 2)) + 1
        };
        if eob_pt >= 3 {
            let mut shift = eob_pt - 3;
            if self
                .msac
                .flag(&mut self.cdf.eob_extra[tx_ctx][ptype][eob_pt - 3])
            {
                eob += 1 << shift;
            }
            while shift > 0 {
                shift -= 1;
                if self.msac.bool() {
                    eob += 1 << shift;
                }
            }
        }
        let eob = eob.min(area);

        // The base levels, from the last to the first.
        let br_ctx_size = tx_ctx.min(TX_32X32);
        let offsets = &COEFF_BASE_CTX_OFFSET[tx];
        let sig = &SIG_REF_DIFF_OFFSET[class];
        let sig_offsets: [usize; 5] =
            std::array::from_fn(|i| usize::from(sig[i][0]) * LEVELS_STRIDE + usize::from(sig[i][1]));
        let br_far = [LEVELS_STRIDE + 1, 2, 2 * LEVELS_STRIDE][class];
        for c in (0..eob).rev() {
            let pos = usize::from(scan[c]) & (area - 1);
            let row = pos >> bwl;
            let col = pos & (width - 1);
            let at = row * LEVELS_STRIDE + col;
            let mut level = if c == eob - 1 {
                let ctx = if c == 0 {
                    0
                } else if c <= area / 8 {
                    1
                } else if c <= area / 4 {
                    2
                } else {
                    3
                };
                1 + self
                    .msac
                    .symbol(&mut self.cdf.coeff_base_eob[tx_ctx][ptype][ctx]) as u32
            } else {
                let levels = &self.levels[at..at + 4 * LEVELS_STRIDE + 2];
                let mag: u32 = sig_offsets
                    .iter()
                    .map(|&o| u32::from(levels[o].min(3)))
                    .sum();
                let mag = mag.div_ceil(2).min(4) as usize;
                let ctx = if class == 0 {
                    if pos == 0 {
                        0
                    } else {
                        mag + usize::from(offsets[row.min(4)][col.min(4)])
                    }
                } else {
                    let idx = if class == 2 { row } else { col };
                    mag + 26 + 5 * idx.min(2)
                };
                self.msac
                    .symbol(&mut self.cdf.coeff_base[tx_ctx][ptype][ctx]) as u32
            };
            if level > 2 {
                let mag = u32::from(self.levels[at + 1])
                    + u32::from(self.levels[at + LEVELS_STRIDE])
                    + u32::from(self.levels[at + br_far]);
                let mag = mag.div_ceil(2).min(6) as usize;
                let near = match class {
                    0 => row < 2 && col < 2,
                    1 => col == 0,
                    _ => row == 0,
                };
                let ctx = mag
                    + if pos == 0 {
                        0
                    } else if near {
                        7
                    } else {
                        14
                    };
                let cdf = &mut self.cdf.coeff_br[br_ctx_size][ptype][ctx];
                for _ in 0..4 {
                    let br = self.msac.symbol(cdf) as u32;
                    level += br;
                    if br < 3 {
                        break;
                    }
                }
            }
            self.levels[at] = level as u8;
        }

        // Signs, the long levels, and dequantization.
        let dc_q = self.dc_quant(plane);
        let ac_q = self.ac_quant(plane);
        let denom = match tx {
            TX_32X32 | TX_16X32 | TX_32X16 | TX_16X64 | TX_64X16 => 2,
            TX_64X64 | TX_32X64 | TX_64X32 => 4,
            _ => 1,
        };
        let qm = self.quantizer_matrix(plane, tx, tx_type, area);
        let bit_depth = self.seq.color.bit_depth;
        let limit = 1i64 << (7 + bit_depth);
        self.coeffs[..area].fill(0);
        let mut cul_level = 0u32;
        let mut dc_category = 0u8;
        let mut last_row = 0;
        for c in 0..eob {
            let pos = usize::from(scan[c]) & (area - 1);
            let row = pos >> bwl;
            let at = row * LEVELS_STRIDE + (pos & (width - 1));
            let mut level = u32::from(self.levels[at]);
            self.levels[at] = 0;
            if level == 0 {
                continue;
            }
            let sign = if c == 0 {
                let ctx = self.dc_sign_context(plane, tx, x4, y4);
                self.msac.flag(&mut self.cdf.dc_sign[ptype][ctx])
            } else {
                self.msac.bool()
            };
            if level > 14 {
                let mut length = 0;
                while length < 32 {
                    length += 1;
                    if self.msac.bool() {
                        break;
                    }
                }
                let mut x = 1u32;
                for _ in 0..length - 1 {
                    x = x.wrapping_shl(1) | u32::from(self.msac.bool());
                }
                level = x.wrapping_add(14);
            }
            if pos == 0 {
                dc_category = if sign { 1 } else { 2 };
            }
            level &= 0xf_ffff;
            cul_level += level.min(64);
            last_row = last_row.max(row);
            let mut q = if pos == 0 { dc_q } else { ac_q };
            if let Some(m) = qm {
                q = (q * i64::from(m[pos]) + 16) >> 5;
            }
            let value = ((i64::from(level) * q) & 0xff_ffff) / denom;
            let value = if sign { -value } else { value };
            self.coeffs[pos] = value.clamp(-limit, limit - 1) as i32;
        }
        self.set_coeff_context(
            plane,
            tx,
            x4,
            y4,
            (cul_level.min(63) as u8, dc_category),
        );
        Coefficients {
            eob,
            tx_type,
            rows: last_row + 1,
        }
    }

    fn dc_quant(&self, plane: usize) -> i64 {
        let delta = [
            self.hdr.delta_q_y_dc,
            self.hdr.delta_q_u_dc,
            self.hdr.delta_q_v_dc,
        ][plane];
        let table = &DC_QLOOKUP[(self.seq.color.bit_depth as usize - 8) / 2];
        i64::from(table[(self.qindex() + delta).clamp(0, 255) as usize])
    }

    fn ac_quant(&self, plane: usize) -> i64 {
        let delta = [0, self.hdr.delta_q_u_ac, self.hdr.delta_q_v_ac][plane];
        let table = &AC_QLOOKUP[(self.seq.color.bit_depth as usize - 8) / 2];
        i64::from(table[(self.qindex() + delta).clamp(0, 255) as usize])
    }

    fn quantizer_matrix(
        &self,
        plane: usize,
        tx: usize,
        tx_type: usize,
        area: usize,
    ) -> Option<&'static [u8]> {
        static MATRICES: &[u8] = include_bytes!("qmatrix.bin");
        const TOTAL: usize = 3344;
        let level = usize::from(self.hdr.seg_qm_level[plane][self.b.segment_id]);
        if !self.hdr.using_qmatrix || tx_type >= IDTX || level >= 15 {
            return None;
        }
        let start = (level * 2 + usize::from(plane > 0)) * TOTAL + usize::from(QM_OFFSET[tx]);
        MATRICES.get(start..start + area)
    }
}
