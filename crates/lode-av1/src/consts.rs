//! Block and transform sizes (specification section 3).

pub(crate) const BLOCK_4X4: usize = 0;
pub(crate) const BLOCK_8X8: usize = 3;
pub(crate) const BLOCK_64X64: usize = 12;
pub(crate) const BLOCK_128X128: usize = 15;

pub(crate) const PARTITION_NONE: usize = 0;
pub(crate) const PARTITION_HORZ: usize = 1;
pub(crate) const PARTITION_VERT: usize = 2;
pub(crate) const PARTITION_SPLIT: usize = 3;
pub(crate) const PARTITION_HORZ_A: usize = 4;
pub(crate) const PARTITION_HORZ_B: usize = 5;
pub(crate) const PARTITION_VERT_A: usize = 6;
pub(crate) const PARTITION_VERT_B: usize = 7;
pub(crate) const PARTITION_HORZ_4: usize = 8;

pub(crate) const TX_4X4: usize = 0;
pub(crate) const TX_16X16: usize = 2;
pub(crate) const TX_32X32: usize = 3;
pub(crate) const TX_64X64: usize = 4;
pub(crate) const TX_16X32: usize = 9;
pub(crate) const TX_32X16: usize = 10;
pub(crate) const TX_32X64: usize = 11;
pub(crate) const TX_64X32: usize = 12;
pub(crate) const TX_16X64: usize = 17;
pub(crate) const TX_64X16: usize = 18;

pub(crate) const UV_CFL_PRED: u8 = 13;

pub(crate) const DCT_DCT: usize = 0;
pub(crate) const IDTX: usize = 9;
pub(crate) const V_DCT: usize = 10;
pub(crate) const H_DCT: usize = 11;
pub(crate) const V_ADST: usize = 12;
pub(crate) const H_ADST: usize = 13;
pub(crate) const V_FLIPADST: usize = 14;
pub(crate) const H_FLIPADST: usize = 15;
