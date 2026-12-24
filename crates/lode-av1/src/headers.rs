//! Sequence and frame headers (specification sections 5.5 and 5.9), for intra frames.

use crate::Error;
use crate::bits::Bits;

pub(crate) const KEY_FRAME: u32 = 0;
pub(crate) const INTER_FRAME: u32 = 1;
pub(crate) const INTRA_ONLY_FRAME: u32 = 2;
pub(crate) const SWITCH_FRAME: u32 = 3;

#[derive(Clone, Debug, Default)]
pub(crate) struct SequenceHeader {
    pub still_picture: bool,
    pub reduced_still_picture_header: bool,
    pub decoder_model_info_present: bool,
    pub equal_picture_interval: bool,
    pub buffer_removal_time_length: u32,
    pub frame_presentation_time_length: u32,
    pub operating_point_idc: Vec<u32>,
    pub decoder_model_present_for_op: Vec<bool>,
    pub frame_width_bits: u32,
    pub frame_height_bits: u32,
    pub max_frame_width: u32,
    pub max_frame_height: u32,
    pub frame_id_numbers_present: bool,
    pub delta_frame_id_length: u32,
    pub additional_frame_id_length: u32,
    pub use_128x128_superblock: bool,
    pub enable_filter_intra: bool,
    pub enable_intra_edge_filter: bool,
    pub enable_order_hint: bool,
    pub seq_force_screen_content_tools: u32,
    pub seq_force_integer_mv: u32,
    pub order_hint_bits: u32,
    pub enable_superres: bool,
    pub enable_cdef: bool,
    pub enable_restoration: bool,
    pub color: ColorConfig,
    pub film_grain_params_present: bool,
}

#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct ColorConfig {
    pub bit_depth: u32,
    pub mono_chrome: bool,
    pub color_primaries: u32,
    pub transfer_characteristics: u32,
    pub matrix_coefficients: u32,
    pub full_range: bool,
    pub subsampling_x: u32,
    pub subsampling_y: u32,
    pub chroma_sample_position: u32,
    pub separate_uv_delta_q: bool,
}

pub(crate) fn sequence_header(data: &[u8]) -> Result<SequenceHeader, Error> {
    let b = &mut Bits::new(data);
    let mut s = SequenceHeader::default();
    let seq_profile = b.f(3)?;
    if seq_profile > 2 {
        return Err(Error::Unsupported("sequence profile"));
    }
    s.still_picture = b.flag()?;
    s.reduced_still_picture_header = b.flag()?;
    if s.reduced_still_picture_header {
        s.operating_point_idc = vec![0];
        s.decoder_model_present_for_op = vec![false];
        b.f(5)?;
    } else {
        let mut buffer_delay_length = 0;
        if b.flag()? {
            // timing_info
            b.f(32)?;
            b.f(32)?;
            s.equal_picture_interval = b.flag()?;
            if s.equal_picture_interval {
                b.uvlc()?;
            }
            s.decoder_model_info_present = b.flag()?;
            if s.decoder_model_info_present {
                buffer_delay_length = b.f(5)? + 1;
                b.f(32)?;
                s.buffer_removal_time_length = b.f(5)? + 1;
                s.frame_presentation_time_length = b.f(5)? + 1;
            }
        }
        let initial_display_delay_present = b.flag()?;
        let count = b.f(5)? + 1;
        for _ in 0..count {
            s.operating_point_idc.push(b.f(12)?);
            if b.f(5)? > 7 {
                b.f(1)?;
            }
            let mut model = false;
            if s.decoder_model_info_present {
                model = b.flag()?;
                if model {
                    b.f(buffer_delay_length)?;
                    b.f(buffer_delay_length)?;
                    b.f(1)?;
                }
            }
            s.decoder_model_present_for_op.push(model);
            if initial_display_delay_present && b.flag()? {
                b.f(4)?;
            }
        }
    }
    s.frame_width_bits = b.f(4)? + 1;
    s.frame_height_bits = b.f(4)? + 1;
    s.max_frame_width = b.f(s.frame_width_bits)? + 1;
    s.max_frame_height = b.f(s.frame_height_bits)? + 1;
    if !s.reduced_still_picture_header {
        s.frame_id_numbers_present = b.flag()?;
    }
    if s.frame_id_numbers_present {
        s.delta_frame_id_length = b.f(4)? + 2;
        s.additional_frame_id_length = b.f(3)? + 1;
    }
    s.use_128x128_superblock = b.flag()?;
    s.enable_filter_intra = b.flag()?;
    s.enable_intra_edge_filter = b.flag()?;
    s.seq_force_screen_content_tools = 2;
    s.seq_force_integer_mv = 2;
    if !s.reduced_still_picture_header {
        b.f(4)?;
        s.enable_order_hint = b.flag()?;
        if s.enable_order_hint {
            b.f(2)?;
        }
        if !b.flag()? {
            s.seq_force_screen_content_tools = b.f(1)?;
        }
        if s.seq_force_screen_content_tools > 0 && !b.flag()? {
            s.seq_force_integer_mv = b.f(1)?;
        }
        if s.enable_order_hint {
            s.order_hint_bits = b.f(3)? + 1;
        }
    }
    s.enable_superres = b.flag()?;
    s.enable_cdef = b.flag()?;
    s.enable_restoration = b.flag()?;
    s.color = color_config(b, seq_profile)?;
    s.film_grain_params_present = b.flag()?;
    Ok(s)
}

fn color_config(b: &mut Bits, seq_profile: u32) -> Result<ColorConfig, Error> {
    let mut c = ColorConfig::default();
    let high_bitdepth = b.flag()?;
    c.bit_depth = if seq_profile == 2 && high_bitdepth {
        if b.flag()? { 12 } else { 10 }
    } else if high_bitdepth {
        10
    } else {
        8
    };
    c.mono_chrome = seq_profile != 1 && b.flag()?;
    (c.color_primaries, c.transfer_characteristics, c.matrix_coefficients) = if b.flag()? {
        (b.f(8)?, b.f(8)?, b.f(8)?)
    } else {
        (2, 2, 2)
    };
    if c.mono_chrome {
        c.full_range = b.flag()?;
        c.subsampling_x = 1;
        c.subsampling_y = 1;
        return Ok(c);
    }
    if c.color_primaries == 1 && c.transfer_characteristics == 13 && c.matrix_coefficients == 0 {
        c.full_range = true;
    } else {
        c.full_range = b.flag()?;
        (c.subsampling_x, c.subsampling_y) = match seq_profile {
            0 => (1, 1),
            1 => (0, 0),
            _ if c.bit_depth == 12 => {
                let x = b.f(1)?;
                (x, if x != 0 { b.f(1)? } else { 0 })
            }
            _ => (1, 0),
        };
        if c.subsampling_x != 0 && c.subsampling_y != 0 {
            c.chroma_sample_position = b.f(2)?;
        }
    }
    c.separate_uv_delta_q = b.flag()?;
    Ok(c)
}

/// Segmentation features (`SEG_LVL_*`).
pub(crate) const SEG_LVL_ALT_Q: usize = 0;
pub(crate) const SEG_LVL_ALT_LF_Y_V: usize = 1;
pub(crate) const SEG_LVL_REF_FRAME: usize = 5;
pub(crate) const SEG_LVL_SKIP: usize = 6;

pub(crate) const RESTORE_NONE: u8 = 0;
pub(crate) const RESTORE_WIENER: u8 = 1;
pub(crate) const RESTORE_SGRPROJ: u8 = 2;
pub(crate) const RESTORE_SWITCHABLE: u8 = 3;

#[derive(Clone, Debug, Default)]
pub(crate) struct FilmGrain {
    pub apply: bool,
    pub seed: u16,
    pub num_y_points: usize,
    pub y_points: [(u8, u8); 14],
    pub chroma_scaling_from_luma: bool,
    pub num_cb_points: usize,
    pub cb_points: [(u8, u8); 10],
    pub num_cr_points: usize,
    pub cr_points: [(u8, u8); 10],
    pub scaling_shift: u32,
    pub ar_coeff_lag: usize,
    pub ar_coeffs_y: [i32; 24],
    pub ar_coeffs_cb: [i32; 25],
    pub ar_coeffs_cr: [i32; 25],
    pub ar_coeff_shift: u32,
    pub grain_scale_shift: u32,
    pub cb_mult: i32,
    pub cb_luma_mult: i32,
    pub cb_offset: i32,
    pub cr_mult: i32,
    pub cr_luma_mult: i32,
    pub cr_offset: i32,
    pub overlap: bool,
    pub clip_to_restricted_range: bool,
}

#[derive(Clone, Debug, Default)]
pub(crate) struct FrameHeader {
    pub show_existing_frame: bool,
    pub frame_to_show: u32,
    pub frame_type: u32,
    pub show_frame: bool,
    pub refresh_frame_flags: u32,
    pub disable_cdf_update: bool,
    pub allow_screen_content_tools: bool,
    pub frame_width: u32,
    pub frame_height: u32,
    pub upscaled_width: u32,
    pub use_superres: bool,
    pub superres_denom: u32,
    pub allow_intrabc: bool,
    pub mi_cols: usize,
    pub mi_rows: usize,
    pub mi_col_starts: Vec<usize>,
    pub mi_row_starts: Vec<usize>,
    pub tile_cols_log2: u32,
    pub tile_rows_log2: u32,
    pub tile_size_bytes: u32,
    pub base_q_idx: i32,
    pub delta_q_y_dc: i32,
    pub delta_q_u_dc: i32,
    pub delta_q_u_ac: i32,
    pub delta_q_v_dc: i32,
    pub delta_q_v_ac: i32,
    pub using_qmatrix: bool,
    pub qm: [u8; 3],
    pub segmentation_enabled: bool,
    pub feature_enabled: [[bool; 8]; 8],
    pub feature_data: [[i32; 8]; 8],
    pub seg_id_pre_skip: bool,
    pub last_active_seg_id: usize,
    pub delta_q_present: bool,
    pub delta_q_res: u32,
    pub delta_lf_present: bool,
    pub delta_lf_res: u32,
    pub delta_lf_multi: bool,
    pub coded_lossless: bool,
    pub lossless: [bool; 8],
    pub seg_qm_level: [[u8; 8]; 3],
    pub loop_filter_level: [u8; 4],
    pub loop_filter_sharpness: u8,
    pub loop_filter_delta_enabled: bool,
    pub loop_filter_ref_deltas: [i32; 8],
    pub cdef_damping: u32,
    pub cdef_bits: u32,
    pub cdef_y_pri: [u8; 8],
    pub cdef_y_sec: [u8; 8],
    pub cdef_uv_pri: [u8; 8],
    pub cdef_uv_sec: [u8; 8],
    pub lr_type: [u8; 3],
    pub lr_size: [usize; 3],
    pub tx_mode_select: bool,
    pub reduced_tx_set: bool,
    pub film_grain: FilmGrain,
}

impl FrameHeader {
    pub fn tile_cols(&self) -> usize {
        self.mi_col_starts.len() - 1
    }

    pub fn tile_rows(&self) -> usize {
        self.mi_row_starts.len() - 1
    }

    /// `get_qindex( ignoreDeltaQ = 1, segment )`; the block's own index is added by the caller.
    pub fn seg_qindex(&self, segment: usize, base: i32) -> i32 {
        if self.segmentation_enabled && self.feature_enabled[segment][SEG_LVL_ALT_Q] {
            (base + self.feature_data[segment][SEG_LVL_ALT_Q]).clamp(0, 255)
        } else {
            base
        }
    }
}

/// `uncompressed_header()`. `op` is the extension's (temporal_id, spatial_id).
pub(crate) fn frame_header(
    b: &mut Bits,
    seq: &SequenceHeader,
    op: (u32, u32),
    max_width: u32,
    max_height: u32,
    max_pixels: u64,
) -> Result<FrameHeader, Error> {
    let mut h = FrameHeader::default();
    let id_len = seq.additional_frame_id_length + seq.delta_frame_id_length + 1;
    let frame_is_intra;
    let mut error_resilient = false;
    let mut showable = false;
    if seq.reduced_still_picture_header {
        h.frame_type = KEY_FRAME;
        h.show_frame = true;
        frame_is_intra = true;
    } else {
        h.show_existing_frame = b.flag()?;
        if h.show_existing_frame {
            h.frame_to_show = b.f(3)?;
            return Ok(h);
        }
        h.frame_type = b.f(2)?;
        frame_is_intra = h.frame_type == INTRA_ONLY_FRAME || h.frame_type == KEY_FRAME;
        h.show_frame = b.flag()?;
        if h.show_frame && seq.decoder_model_info_present && !seq.equal_picture_interval {
            b.f(seq.frame_presentation_time_length)?;
        }
        showable = if h.show_frame {
            h.frame_type != KEY_FRAME
        } else {
            b.flag()?
        };
        error_resilient = h.frame_type == SWITCH_FRAME
            || (h.frame_type == KEY_FRAME && h.show_frame)
            || b.flag()?;
    }
    if !frame_is_intra {
        return Err(Error::Unsupported("inter frame"));
    }
    h.disable_cdf_update = b.flag()?;
    h.allow_screen_content_tools = if seq.seq_force_screen_content_tools == 2 {
        b.flag()?
    } else {
        seq.seq_force_screen_content_tools != 0
    };
    if h.allow_screen_content_tools && seq.seq_force_integer_mv == 2 {
        b.f(1)?;
    }
    if seq.frame_id_numbers_present {
        b.f(id_len)?;
    }
    let size_override = !seq.reduced_still_picture_header && b.flag()?;
    b.f(seq.order_hint_bits)?;
    if seq.decoder_model_info_present && b.flag()? {
        for (i, &idc) in seq.operating_point_idc.iter().enumerate() {
            if seq.decoder_model_present_for_op[i] {
                let in_temporal = (idc >> op.0) & 1 != 0;
                let in_spatial = (idc >> (op.1 + 8)) & 1 != 0;
                if idc == 0 || (in_temporal && in_spatial) {
                    b.f(seq.buffer_removal_time_length)?;
                }
            }
        }
    }
    h.refresh_frame_flags = if h.frame_type == KEY_FRAME && h.show_frame {
        0xff
    } else {
        b.f(8)?
    };
    if h.refresh_frame_flags != 0xff && error_resilient && seq.enable_order_hint {
        for _ in 0..8 {
            b.f(seq.order_hint_bits)?;
        }
    }

    // frame_size() and superres_params().
    let (mut width, height) = if size_override {
        (
            b.f(seq.frame_width_bits)? + 1,
            b.f(seq.frame_height_bits)? + 1,
        )
    } else {
        (seq.max_frame_width, seq.max_frame_height)
    };
    h.use_superres = seq.enable_superres && b.flag()?;
    h.superres_denom = if h.use_superres { b.f(3)? + 9 } else { 8 };
    h.upscaled_width = width;
    width = (width * 8 + h.superres_denom / 2) / h.superres_denom;
    h.frame_width = width;
    h.frame_height = height;
    if h.upscaled_width > max_width
        || h.frame_height > max_height
        || u64::from(h.upscaled_width) * u64::from(h.frame_height) > max_pixels
    {
        return Err(Error::TooLarge(h.upscaled_width, h.frame_height));
    }
    if width == 0 {
        return Err(Error::Invalid("frame width"));
    }
    h.mi_cols = 2 * ((width as usize + 7) >> 3);
    h.mi_rows = 2 * ((height as usize + 7) >> 3);
    // render_size()
    if b.flag()? {
        b.f(32)?;
    }
    if h.allow_screen_content_tools && h.upscaled_width == h.frame_width {
        h.allow_intrabc = b.flag()?;
    }
    if !(seq.reduced_still_picture_header || h.disable_cdf_update) {
        // disable_frame_end_update_cdf: only the next frame would see the result.
        b.f(1)?;
    }
    tile_info(b, seq, &mut h)?;
    quantization_params(b, seq, &mut h)?;
    segmentation_params(b, &mut h)?;
    // delta_q_params() and delta_lf_params()
    if h.base_q_idx > 0 {
        h.delta_q_present = b.flag()?;
    }
    if h.delta_q_present {
        h.delta_q_res = b.f(2)?;
        if !h.allow_intrabc {
            h.delta_lf_present = b.flag()?;
        }
        if h.delta_lf_present {
            h.delta_lf_res = b.f(2)?;
            h.delta_lf_multi = b.flag()?;
        }
    }
    h.coded_lossless = true;
    for segment in 0..8 {
        let qindex = h.seg_qindex(segment, h.base_q_idx);
        h.lossless[segment] = qindex == 0
            && h.delta_q_y_dc == 0
            && h.delta_q_u_ac == 0
            && h.delta_q_u_dc == 0
            && h.delta_q_v_ac == 0
            && h.delta_q_v_dc == 0;
        if !h.lossless[segment] {
            h.coded_lossless = false;
        }
        for plane in 0..3 {
            h.seg_qm_level[plane][segment] = if h.lossless[segment] {
                15
            } else {
                h.qm[plane]
            };
        }
    }
    let all_lossless = h.coded_lossless && h.frame_width == h.upscaled_width;
    loop_filter_params(b, seq, &mut h)?;
    cdef_params(b, seq, &mut h)?;
    lr_params(b, seq, all_lossless, &mut h)?;
    if !h.coded_lossless {
        h.tx_mode_select = b.flag()?;
    }
    h.reduced_tx_set = b.flag()?;
    h.film_grain = film_grain_params(b, seq, h.show_frame || showable)?;
    Ok(h)
}

fn tile_log2(block: usize, target: usize) -> u32 {
    let mut k = 0;
    while (block << k) < target {
        k += 1;
    }
    k
}

fn tile_info(b: &mut Bits, seq: &SequenceHeader, h: &mut FrameHeader) -> Result<(), Error> {
    let sb_shift = if seq.use_128x128_superblock { 5 } else { 4 };
    let sb_cols = (h.mi_cols + (1 << sb_shift) - 1) >> sb_shift;
    let sb_rows = (h.mi_rows + (1 << sb_shift) - 1) >> sb_shift;
    let sb_size = sb_shift + 2;
    let max_tile_width_sb = 4096 >> sb_size;
    let mut max_tile_area_sb = (4096 * 2304) >> (2 * sb_size);
    let min_log2_cols = tile_log2(max_tile_width_sb, sb_cols);
    let max_log2_cols = tile_log2(1, sb_cols.min(64));
    let max_log2_rows = tile_log2(1, sb_rows.min(64));
    let min_log2_tiles = min_log2_cols.max(tile_log2(max_tile_area_sb, sb_rows * sb_cols));
    if b.flag()? {
        h.tile_cols_log2 = min_log2_cols;
        while h.tile_cols_log2 < max_log2_cols && b.flag()? {
            h.tile_cols_log2 += 1;
        }
        let width = (sb_cols + (1 << h.tile_cols_log2) - 1) >> h.tile_cols_log2;
        h.mi_col_starts = (0..sb_cols)
            .step_by(width.max(1))
            .map(|s| s << sb_shift)
            .collect();
        h.tile_rows_log2 = min_log2_tiles.saturating_sub(h.tile_cols_log2);
        while h.tile_rows_log2 < max_log2_rows && b.flag()? {
            h.tile_rows_log2 += 1;
        }
        let height = (sb_rows + (1 << h.tile_rows_log2) - 1) >> h.tile_rows_log2;
        h.mi_row_starts = (0..sb_rows)
            .step_by(height.max(1))
            .map(|s| s << sb_shift)
            .collect();
    } else {
        let mut widest = 1;
        let mut start = 0;
        while start < sb_cols {
            h.mi_col_starts.push(start << sb_shift);
            let size = b.ns((sb_cols - start).min(max_tile_width_sb) as u32)? as usize + 1;
            widest = widest.max(size);
            start += size;
            if h.mi_col_starts.len() > 64 {
                return Err(Error::Invalid("tile columns"));
            }
        }
        h.tile_cols_log2 = tile_log2(1, h.mi_col_starts.len());
        if min_log2_tiles > 0 {
            max_tile_area_sb = (sb_rows * sb_cols) >> (min_log2_tiles + 1);
        } else {
            max_tile_area_sb = sb_rows * sb_cols;
        }
        let max_height = (max_tile_area_sb / widest).max(1);
        let mut start = 0;
        while start < sb_rows {
            h.mi_row_starts.push(start << sb_shift);
            let size = b.ns((sb_rows - start).min(max_height) as u32)? as usize + 1;
            start += size;
            if h.mi_row_starts.len() > 64 {
                return Err(Error::Invalid("tile rows"));
            }
        }
        h.tile_rows_log2 = tile_log2(1, h.mi_row_starts.len());
    }
    h.mi_col_starts.push(h.mi_cols);
    h.mi_row_starts.push(h.mi_rows);
    if h.tile_cols_log2 > 0 || h.tile_rows_log2 > 0 {
        b.f(h.tile_rows_log2 + h.tile_cols_log2)?;
        h.tile_size_bytes = b.f(2)? + 1;
    }
    Ok(())
}

fn read_delta_q(b: &mut Bits) -> Result<i32, Error> {
    if b.flag()? { b.su(7) } else { Ok(0) }
}

fn quantization_params(
    b: &mut Bits,
    seq: &SequenceHeader,
    h: &mut FrameHeader,
) -> Result<(), Error> {
    h.base_q_idx = b.f(8)? as i32;
    h.delta_q_y_dc = read_delta_q(b)?;
    if !seq.color.mono_chrome {
        let diff_uv = seq.color.separate_uv_delta_q && b.flag()?;
        h.delta_q_u_dc = read_delta_q(b)?;
        h.delta_q_u_ac = read_delta_q(b)?;
        if diff_uv {
            h.delta_q_v_dc = read_delta_q(b)?;
            h.delta_q_v_ac = read_delta_q(b)?;
        } else {
            h.delta_q_v_dc = h.delta_q_u_dc;
            h.delta_q_v_ac = h.delta_q_u_ac;
        }
    }
    h.using_qmatrix = b.flag()?;
    if h.using_qmatrix {
        h.qm[0] = b.f(4)? as u8;
        h.qm[1] = b.f(4)? as u8;
        h.qm[2] = if seq.color.separate_uv_delta_q {
            b.f(4)? as u8
        } else {
            h.qm[1]
        };
    }
    Ok(())
}

fn segmentation_params(b: &mut Bits, h: &mut FrameHeader) -> Result<(), Error> {
    const BITS: [u32; 8] = [8, 6, 6, 6, 6, 3, 0, 0];
    const SIGNED: [bool; 8] = [true, true, true, true, true, false, false, false];
    const MAX: [i32; 8] = [255, 63, 63, 63, 63, 7, 0, 0];
    h.segmentation_enabled = b.flag()?;
    if !h.segmentation_enabled {
        return Ok(());
    }
    // An intra frame has no primary reference frame: the map and the data are always sent.
    for i in 0..8 {
        for j in 0..8 {
            if !b.flag()? {
                continue;
            }
            h.feature_enabled[i][j] = true;
            h.feature_data[i][j] = if SIGNED[j] {
                b.su(1 + BITS[j])?.clamp(-MAX[j], MAX[j])
            } else {
                (b.f(BITS[j])? as i32).min(MAX[j])
            };
            h.last_active_seg_id = i;
            if j >= SEG_LVL_REF_FRAME {
                h.seg_id_pre_skip = true;
            }
        }
    }
    Ok(())
}

fn loop_filter_params(
    b: &mut Bits,
    seq: &SequenceHeader,
    h: &mut FrameHeader,
) -> Result<(), Error> {
    h.loop_filter_delta_enabled = true;
    h.loop_filter_ref_deltas = [1, 0, 0, 0, -1, 0, -1, -1];
    if h.coded_lossless || h.allow_intrabc {
        return Ok(());
    }
    h.loop_filter_level[0] = b.f(6)? as u8;
    h.loop_filter_level[1] = b.f(6)? as u8;
    if !seq.color.mono_chrome && (h.loop_filter_level[0] != 0 || h.loop_filter_level[1] != 0) {
        h.loop_filter_level[2] = b.f(6)? as u8;
        h.loop_filter_level[3] = b.f(6)? as u8;
    }
    h.loop_filter_sharpness = b.f(3)? as u8;
    h.loop_filter_delta_enabled = b.flag()?;
    if h.loop_filter_delta_enabled && b.flag()? {
        for i in 0..8 {
            if b.flag()? {
                h.loop_filter_ref_deltas[i] = b.su(7)?;
            }
        }
        // The mode deltas only apply to inter blocks.
        for _ in 0..2 {
            if b.flag()? {
                b.su(7)?;
            }
        }
    }
    Ok(())
}

fn cdef_params(b: &mut Bits, seq: &SequenceHeader, h: &mut FrameHeader) -> Result<(), Error> {
    h.cdef_damping = 3;
    if h.coded_lossless || h.allow_intrabc || !seq.enable_cdef {
        return Ok(());
    }
    h.cdef_damping = b.f(2)? + 3;
    h.cdef_bits = b.f(2)?;
    for i in 0..1usize << h.cdef_bits {
        h.cdef_y_pri[i] = b.f(4)? as u8;
        h.cdef_y_sec[i] = b.f(2)? as u8;
        h.cdef_y_sec[i] += u8::from(h.cdef_y_sec[i] == 3);
        if !seq.color.mono_chrome {
            h.cdef_uv_pri[i] = b.f(4)? as u8;
            h.cdef_uv_sec[i] = b.f(2)? as u8;
            h.cdef_uv_sec[i] += u8::from(h.cdef_uv_sec[i] == 3);
        }
    }
    Ok(())
}

fn lr_params(
    b: &mut Bits,
    seq: &SequenceHeader,
    all_lossless: bool,
    h: &mut FrameHeader,
) -> Result<(), Error> {
    h.lr_size = [64; 3];
    if all_lossless || h.allow_intrabc || !seq.enable_restoration {
        return Ok(());
    }
    let mut uses = false;
    let mut uses_chroma = false;
    let planes = if seq.color.mono_chrome { 1 } else { 3 };
    for i in 0..planes {
        h.lr_type[i] = [
            RESTORE_NONE,
            RESTORE_SWITCHABLE,
            RESTORE_WIENER,
            RESTORE_SGRPROJ,
        ][b.f(2)? as usize];
        if h.lr_type[i] != RESTORE_NONE {
            uses = true;
            uses_chroma |= i > 0;
        }
    }
    if uses {
        let mut shift = b.f(1)?;
        if seq.use_128x128_superblock {
            shift += 1;
        } else if shift != 0 {
            shift += b.f(1)?;
        }
        h.lr_size[0] = 256 >> (2 - shift);
        let uv_shift = if seq.color.subsampling_x != 0 && seq.color.subsampling_y != 0 && uses_chroma
        {
            b.f(1)?
        } else {
            0
        };
        h.lr_size[1] = h.lr_size[0] >> uv_shift;
        h.lr_size[2] = h.lr_size[1];
    }
    Ok(())
}

fn film_grain_params(
    b: &mut Bits,
    seq: &SequenceHeader,
    shown: bool,
) -> Result<FilmGrain, Error> {
    let mut g = FilmGrain::default();
    if !seq.film_grain_params_present || !shown || !b.flag()? {
        return Ok(g);
    }
    g.apply = true;
    g.seed = b.f(16)? as u16;
    // Only inter frames can take the parameters of a reference frame.
    g.num_y_points = b.f(4)? as usize;
    if g.num_y_points > 14 {
        return Err(Error::Invalid("film grain luma points"));
    }
    for p in &mut g.y_points[..g.num_y_points] {
        *p = (b.f(8)? as u8, b.f(8)? as u8);
    }
    let color = &seq.color;
    g.chroma_scaling_from_luma = !color.mono_chrome && b.flag()?;
    if !(color.mono_chrome
        || g.chroma_scaling_from_luma
        || (color.subsampling_x == 1 && color.subsampling_y == 1 && g.num_y_points == 0))
    {
        g.num_cb_points = b.f(4)? as usize;
        if g.num_cb_points > 10 {
            return Err(Error::Invalid("film grain cb points"));
        }
        for p in &mut g.cb_points[..g.num_cb_points] {
            *p = (b.f(8)? as u8, b.f(8)? as u8);
        }
        g.num_cr_points = b.f(4)? as usize;
        if g.num_cr_points > 10 {
            return Err(Error::Invalid("film grain cr points"));
        }
        for p in &mut g.cr_points[..g.num_cr_points] {
            *p = (b.f(8)? as u8, b.f(8)? as u8);
        }
    }
    g.scaling_shift = b.f(2)? + 8;
    g.ar_coeff_lag = b.f(2)? as usize;
    let luma = 2 * g.ar_coeff_lag * (g.ar_coeff_lag + 1);
    let chroma = luma + usize::from(g.num_y_points > 0);
    if g.num_y_points > 0 {
        for c in &mut g.ar_coeffs_y[..luma] {
            *c = b.f(8)? as i32 - 128;
        }
    }
    if g.chroma_scaling_from_luma || g.num_cb_points > 0 {
        for c in &mut g.ar_coeffs_cb[..chroma] {
            *c = b.f(8)? as i32 - 128;
        }
    }
    if g.chroma_scaling_from_luma || g.num_cr_points > 0 {
        for c in &mut g.ar_coeffs_cr[..chroma] {
            *c = b.f(8)? as i32 - 128;
        }
    }
    g.ar_coeff_shift = b.f(2)? + 6;
    g.grain_scale_shift = b.f(2)?;
    if g.num_cb_points > 0 {
        g.cb_mult = b.f(8)? as i32;
        g.cb_luma_mult = b.f(8)? as i32;
        g.cb_offset = b.f(9)? as i32;
    }
    if g.num_cr_points > 0 {
        g.cr_mult = b.f(8)? as i32;
        g.cr_luma_mult = b.f(8)? as i32;
        g.cr_offset = b.f(9)? as i32;
    }
    g.overlap = b.flag()?;
    g.clip_to_restricted_range = b.flag()?;
    Ok(g)
}
