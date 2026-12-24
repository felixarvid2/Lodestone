//! A decoder for AV1 still pictures, the image data inside AVIF files.
//!
//! Written from the AV1 Bitstream & Decoding Process Specification. It decodes intra frames
//! only, so a temporal unit whose first shown frame needs inter prediction is an error. The
//! input is treated as hostile: sizes are checked against the caller's [`Limits`] before
//! anything is allocated.
//!
//! ```
//! let limits = lode_av1::Limits::default();
//! assert!(lode_av1::decode(b"not an AV1 stream", &limits).is_err());
//! ```

mod bits;
mod block;
mod cdef;
mod cdf;
mod cdf_tables;
mod coeffs;
mod consts;
mod deblock;
mod frame;
mod grain;
mod headers;
mod intrabc;
mod itx;
mod msac;
mod palette;
mod predict;
mod restoration;
mod superres;
mod tables;
mod tile;

use std::fmt;
use std::rc::Rc;

use bits::{Bits, leb128};
use cdf::Cdfs;
use frame::{Frame, LrPlane, LrUnit};
use headers::{FrameHeader, RESTORE_NONE, SequenceHeader};

/// Why a stream could not be decoded.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Error {
    /// The data ends too early.
    Truncated,
    /// The stream breaks a rule of the specification.
    Invalid(&'static str),
    /// Valid AV1 that a still-picture decoder does not handle.
    Unsupported(&'static str),
    /// The picture, of this size, is over the caller's limits.
    TooLarge(u32, u32),
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Error::Truncated => write!(f, "truncated AV1 data"),
            Error::Invalid(what) => write!(f, "invalid AV1 data: {what}"),
            Error::Unsupported(what) => write!(f, "unsupported AV1 feature: {what}"),
            Error::TooLarge(w, h) => write!(f, "AV1 picture of {w}x{h} is too large"),
        }
    }
}

impl std::error::Error for Error {}

/// The largest picture to decode.
#[derive(Clone, Copy, Debug)]
pub struct Limits {
    pub max_width: u32,
    pub max_height: u32,
    pub max_pixels: u64,
    /// Bytes for the planes and the per-block information of one frame.
    pub max_alloc: u64,
}

impl Default for Limits {
    fn default() -> Self {
        Limits {
            max_width: 16384,
            max_height: 16384,
            max_pixels: 1 << 25,
            max_alloc: 768 << 20,
        }
    }
}

/// One plane of samples, row after row.
#[derive(Clone, Debug, Default)]
pub struct Plane {
    pub data: Vec<u16>,
    /// Samples from one row to the next.
    pub stride: usize,
    pub width: usize,
    pub height: usize,
}

/// A decoded picture and the colour information of its sequence header.
#[derive(Clone, Debug)]
pub struct Picture {
    pub width: u32,
    pub height: u32,
    /// 8, 10 or 12.
    pub bit_depth: u32,
    /// Only the first plane exists.
    pub mono: bool,
    /// How much narrower and lower the chroma planes are, as shifts.
    pub subsampling: (u32, u32),
    pub color_primaries: u32,
    pub transfer_characteristics: u32,
    pub matrix_coefficients: u32,
    pub full_range: bool,
    pub chroma_sample_position: u32,
    /// Y, U, V.
    pub planes: [Plane; 3],
}

const OBU_SEQUENCE_HEADER: u8 = 1;
const OBU_TEMPORAL_DELIMITER: u8 = 2;
const OBU_FRAME_HEADER: u8 = 3;
const OBU_TILE_GROUP: u8 = 4;
const OBU_FRAME: u8 = 6;

/// Bounds on the work a stream can ask for.
const MAX_OBUS: usize = 4096;
const MAX_FRAMES: usize = 4;

/// A frame whose tiles are being decoded.
struct Pending {
    header: FrameHeader,
    frame: Frame,
    cdfs: Box<Cdfs>,
    next_tile: usize,
}

/// Decodes the first shown frame of a stream of open bitstream units (the data of an AVIF
/// `av01` item).
pub fn decode(data: &[u8], limits: &Limits) -> Result<Picture, Error> {
    let mut rest = data;
    let mut seq: Option<SequenceHeader> = None;
    let mut pending: Option<Pending> = None;
    // Frames that are kept to be shown later share one copy.
    let mut slots: [Option<Rc<Picture>>; 8] = Default::default();
    let mut frames = 0;
    for _ in 0..MAX_OBUS {
        let Some((&first, after)) = rest.split_first() else {
            break;
        };
        rest = after;
        if first & 0x80 != 0 {
            return Err(Error::Invalid("forbidden bit"));
        }
        let kind = (first >> 3) & 15;
        let mut layer = (0, 0);
        let has_extension = first & 4 != 0;
        if has_extension {
            let (&ext, after) = rest.split_first().ok_or(Error::Truncated)?;
            rest = after;
            layer = (u32::from(ext >> 5), u32::from((ext >> 3) & 3));
        }
        let size = if first & 2 != 0 {
            let (size, len) = leb128(rest)?;
            rest = &rest[len..];
            usize::try_from(size).map_err(|_| Error::Truncated)?
        } else {
            rest.len()
        };
        if size > rest.len() {
            return Err(Error::Truncated);
        }
        let (mut payload, after) = rest.split_at(size);
        rest = after;

        if kind != OBU_SEQUENCE_HEADER && kind != OBU_TEMPORAL_DELIMITER && has_extension {
            // Layers outside the first operating point are dropped.
            let idc = seq
                .as_ref()
                .and_then(|s| s.operating_point_idc.first().copied())
                .unwrap_or(0);
            if idc != 0 && ((idc >> layer.0) & 1 == 0 || (idc >> (layer.1 + 8)) & 1 == 0) {
                continue;
            }
        }
        match kind {
            OBU_SEQUENCE_HEADER => {
                if pending.is_none() {
                    seq = Some(headers::sequence_header(payload)?);
                }
                continue;
            }
            OBU_FRAME_HEADER | OBU_FRAME => {
                let seq = seq.as_ref().ok_or(Error::Invalid("no sequence header"))?;
                if pending.is_some() {
                    continue;
                }
                let mut bits = Bits::new(payload);
                let header = headers::frame_header(
                    &mut bits,
                    seq,
                    layer,
                    limits.max_width,
                    limits.max_height,
                    limits.max_pixels,
                )?;
                if header.show_existing_frame {
                    let slot = header.frame_to_show as usize & 7;
                    return slots[slot]
                        .take()
                        .map(Rc::unwrap_or_clone)
                        .ok_or(Error::Invalid("shown frame does not exist"));
                }
                frames += 1;
                if frames > MAX_FRAMES {
                    return Err(Error::Unsupported("too many frames before a shown one"));
                }
                pending = Some(start_frame(seq, header, limits)?);
                if kind == OBU_FRAME_HEADER {
                    continue;
                }
                payload = &payload[bits.bytes_read().min(payload.len())..];
            }
            OBU_TILE_GROUP => {}
            _ => continue,
        }
        let seq = seq.as_ref().ok_or(Error::Invalid("no sequence header"))?;
        let Some(p) = pending.as_mut() else {
            return Err(Error::Invalid("tiles without a frame header"));
        };
        tile_group(seq, p, payload)?;
        if p.next_tile == p.header.tile_cols() * p.header.tile_rows()
            && let Some(p) = pending.take()
        {
            let show = p.header.show_frame;
            let refresh = p.header.refresh_frame_flags;
            let picture = finish(seq, p);
            if show {
                return Ok(picture);
            }
            let picture = Rc::new(picture);
            for (i, slot) in slots.iter_mut().enumerate() {
                if refresh & (1 << i) != 0 {
                    *slot = Some(Rc::clone(&picture));
                }
            }
        }
    }
    Err(Error::Truncated)
}

fn start_frame(
    seq: &SequenceHeader,
    header: FrameHeader,
    limits: &Limits,
) -> Result<Pending, Error> {
    let mut frame = Frame::new(seq, &header, limits.max_alloc)?;
    for plane in 0..frame.num_planes {
        if header.lr_type[plane] == RESTORE_NONE {
            continue;
        }
        let (sx, sy) = if plane == 0 {
            (0, 0)
        } else {
            (frame.ss_x, frame.ss_y)
        };
        let unit = header.lr_size[plane];
        let count = |size: usize| ((size + (unit >> 1)) / unit).max(1);
        let unit_rows = count((header.frame_height as usize + sy) >> sy);
        let unit_cols = count((header.upscaled_width as usize + sx) >> sx);
        frame.lr[plane] = LrPlane {
            unit_rows,
            unit_cols,
            units: vec![LrUnit::default(); unit_rows * unit_cols],
        };
    }
    let cdfs = Box::new(Cdfs::new(header.base_q_idx));
    Ok(Pending {
        header,
        frame,
        cdfs,
        next_tile: 0,
    })
}

/// `tile_group_obu()`.
fn tile_group(seq: &SequenceHeader, p: &mut Pending, data: &[u8]) -> Result<(), Error> {
    let hdr = &p.header;
    let count = hdr.tile_cols() * hdr.tile_rows();
    let mut bits = Bits::new(data);
    let (mut start, mut end) = (0, count - 1);
    if count > 1 && bits.flag()? {
        let n = hdr.tile_cols_log2 + hdr.tile_rows_log2;
        start = bits.f(n)? as usize;
        end = bits.f(n)? as usize;
    }
    if start != p.next_tile || end < start || end >= count {
        return Err(Error::Invalid("tile group"));
    }
    let mut rest = data.get(bits.bytes_read()..).ok_or(Error::Truncated)?;
    for tile in start..=end {
        let size = if tile == end {
            rest.len()
        } else {
            let n = hdr.tile_size_bytes as usize;
            let bytes = rest.get(..n).ok_or(Error::Truncated)?;
            let size = bytes
                .iter()
                .rev()
                .fold(0u64, |v, &b| (v << 8) | u64::from(b))
                + 1;
            rest = &rest[n..];
            usize::try_from(size).map_err(|_| Error::Truncated)?
        };
        if size > rest.len() {
            return Err(Error::Truncated);
        }
        let (bytes, after) = rest.split_at(size);
        rest = after;
        let (row, col) = (tile / hdr.tile_cols(), tile % hdr.tile_cols());
        tile::Tile::new(seq, hdr, &mut p.frame, bytes, &p.cdfs, row, col).decode()?;
        p.next_tile = tile + 1;
    }
    Ok(())
}

/// The filters after the last tile, the crop to the frame size and the film grain.
fn finish(seq: &SequenceHeader, pending: Pending) -> Picture {
    let Pending {
        header: hdr,
        mut frame,
        ..
    } = pending;
    let bit_depth = seq.color.bit_depth;
    deblock::deblock(&mut frame, &hdr, bit_depth);
    let restore = hdr.lr_type[..frame.num_planes]
        .iter()
        .any(|&t| t != RESTORE_NONE);
    let deblocked = restore.then(|| frame.planes.clone());
    cdef::cdef(&mut frame, &hdr, bit_depth);
    if hdr.use_superres {
        frame.planes = superres::upscale(&frame, &frame.planes, &hdr, bit_depth);
    }
    if let Some(mut deblocked) = deblocked {
        if hdr.use_superres {
            deblocked = superres::upscale(&frame, &deblocked, &hdr, bit_depth);
        }
        let mut output = frame.planes.clone();
        restoration::restore(
            &frame,
            &deblocked,
            &frame.planes,
            &mut output,
            &hdr,
            bit_depth,
        );
        frame.planes = output;
    }

    let width = hdr.upscaled_width;
    let height = hdr.frame_height;
    let color = &seq.color;
    let mut planes: [Plane; 3] = Default::default();
    for (i, plane) in planes.iter_mut().enumerate().take(frame.num_planes) {
        let (sx, sy) = if i == 0 {
            (0, 0)
        } else {
            (frame.ss_x, frame.ss_y)
        };
        let w = (width as usize + sx) >> sx;
        let h = (height as usize + sy) >> sy;
        let source = std::mem::take(&mut frame.planes[i]);
        let mut data = source.data;
        // Cropped in place: each row moves towards the start.
        for y in 1..h {
            data.copy_within(y * source.stride..y * source.stride + w, y * w);
        }
        data.truncate(w * h);
        data.shrink_to_fit();
        *plane = Plane {
            data,
            stride: w,
            width: w,
            height: h,
        };
    }
    let mut picture = Picture {
        width,
        height,
        bit_depth,
        mono: color.mono_chrome,
        subsampling: (color.subsampling_x, color.subsampling_y),
        color_primaries: color.color_primaries,
        transfer_characteristics: color.transfer_characteristics,
        matrix_coefficients: color.matrix_coefficients,
        full_range: color.full_range,
        chroma_sample_position: color.chroma_sample_position,
        planes,
    };
    if hdr.film_grain.apply {
        grain::apply(&mut picture, seq, &hdr.film_grain);
    }
    picture
}
