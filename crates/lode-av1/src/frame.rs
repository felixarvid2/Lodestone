//! What is known about the frame being decoded: its planes and, per 4x4 block, what later
//! blocks and the loop filters need.

use crate::Error;
use crate::headers::{FrameHeader, RESTORE_NONE, SequenceHeader};

/// One plane of samples. It covers whole superblocks, so it is usually a little larger than the
/// picture.
#[derive(Clone, Debug, Default)]
pub(crate) struct PlaneBuf {
    pub data: Vec<u16>,
    pub stride: usize,
    pub height: usize,
}

impl PlaneBuf {
    pub fn new(width: usize, height: usize) -> Self {
        PlaneBuf {
            data: vec![0; width * height],
            stride: width,
            height,
        }
    }
}

/// The decoded properties of the block covering a 4x4 position.
#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct Mi {
    pub mi_size: u8,
    pub y_mode: u8,
    pub uv_mode: u8,
    pub skip: bool,
    pub intrabc: bool,
    pub inter_tx_size: u8,
    pub segment_id: u8,
    pub palette_y: u8,
    pub palette_uv: u8,
    pub delta_lf: [i8; 4],
    /// The block vector of intra block copy, (row, column) in 1/8 samples.
    pub mv: [i16; 2],
    /// Index into the palettes of the frame, when either palette size is not zero.
    pub palette: u32,
    /// Set once the block has been decoded.
    pub written: bool,
}

/// The restoration parameters of one unit.
#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct LrUnit {
    pub kind: u8,
    /// Wiener taps of the two passes (vertical, horizontal).
    pub wiener: [[i8; 3]; 2],
    pub sgr_set: u8,
    pub sgr_xqd: [i8; 2],
}

#[derive(Clone, Debug, Default)]
pub(crate) struct LrPlane {
    pub unit_rows: usize,
    pub unit_cols: usize,
    pub units: Vec<LrUnit>,
}

#[derive(Debug)]
pub(crate) struct Frame {
    pub num_planes: usize,
    pub ss_x: usize,
    pub ss_y: usize,
    pub planes: [PlaneBuf; 3],
    pub mi: Vec<Mi>,
    /// The transform size at each 4x4 position of each plane, for the deblocking filter.
    pub lf_tx: [Vec<u8>; 3],
    /// The CDEF strength index of each 64x64 area, or -1.
    pub cdef_idx: Vec<i8>,
    pub cdef_cols: usize,
    pub lr: [LrPlane; 3],
    /// Y and U colours, then V colours, of the palette blocks.
    pub palettes: Vec<[[u16; 8]; 3]>,
}

impl Frame {
    pub fn new(seq: &SequenceHeader, hdr: &FrameHeader, max_alloc: u64) -> Result<Self, Error> {
        let color = &seq.color;
        let num_planes = if color.mono_chrome { 1 } else { 3 };
        let (ss_x, ss_y) = (color.subsampling_x as usize, color.subsampling_y as usize);
        // Superres widens the frame after decoding, up to the upscaled width.
        let width = (hdr.mi_cols * 4)
            .max(hdr.upscaled_width as usize)
            .next_multiple_of(128);
        let height = (hdr.mi_rows * 4).next_multiple_of(128);
        let mi_count = hdr.mi_cols * hdr.mi_rows;
        // Filtering copies the planes: once for CDEF, two times more for loop restoration. The
        // block information comes on top.
        let samples = (width * height) as u64
            + 2 * u64::from(num_planes == 3) * ((width >> ss_x) * (height >> ss_y)) as u64;
        let restores = hdr.lr_type.iter().any(|&t| t != RESTORE_NONE);
        let copies = if restores { 4 } else { 2 };
        let needed = samples * 2 * copies + (mi_count * (size_of::<Mi>() + 8)) as u64;
        if needed > max_alloc {
            return Err(Error::TooLarge(hdr.upscaled_width, hdr.frame_height));
        }
        let mut planes: [PlaneBuf; 3] = Default::default();
        let mut lf_tx: [Vec<u8>; 3] = Default::default();
        for p in 0..num_planes {
            let (sx, sy) = if p == 0 { (0, 0) } else { (ss_x, ss_y) };
            planes[p] = PlaneBuf::new(width >> sx, height >> sy);
            lf_tx[p] = vec![0; (hdr.mi_cols >> sx) * (hdr.mi_rows >> sy)];
        }
        let cdef_cols = hdr.mi_cols.div_ceil(16);
        Ok(Frame {
            num_planes,
            ss_x,
            ss_y,
            planes,
            mi: vec![Mi::default(); mi_count],
            lf_tx,
            cdef_idx: vec![-1; cdef_cols * hdr.mi_rows.div_ceil(16)],
            cdef_cols,
            lr: Default::default(),
            palettes: Vec::new(),
        })
    }
}
