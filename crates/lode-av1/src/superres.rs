//! Horizontal upscaling (specification section 7.16).

use crate::frame::{Frame, PlaneBuf};
use crate::headers::FrameHeader;
use crate::tables::UPSCALE_FILTER;

/// The planes widened from the coded width to the upscaled width. `planes` are the deblocked or
/// filtered planes of `frame`.
pub(crate) fn upscale(
    frame: &Frame,
    planes: &[PlaneBuf; 3],
    hdr: &FrameHeader,
    bit_depth: u32,
) -> [PlaneBuf; 3] {
    let mut out: [PlaneBuf; 3] = Default::default();
    let max = (1i32 << bit_depth) - 1;
    for plane in 0..frame.num_planes {
        let (sx, sy) = if plane == 0 {
            (0, 0)
        } else {
            (frame.ss_x, frame.ss_y)
        };
        let down = (hdr.frame_width as usize + sx) >> sx;
        let up = (hdr.upscaled_width as usize + sx) >> sx;
        let height = (hdr.frame_height as usize + sy) >> sy;
        let source = &planes[plane];
        let mut dest = PlaneBuf::new(source.stride, source.height);
        let step = (((down as i64) << 14) + (up as i64 / 2)) / up as i64;
        let err = up as i64 * step - ((down as i64) << 14);
        let start = (-(((up - down) as i64) << 13) + up as i64 / 2) / up as i64 + (1 << 7)
            - err / 2;
        let start = start & 0x3fff;
        let max_x = ((hdr.mi_cols >> sx) * 4) as i64 - 1;
        for y in 0..height {
            let from = &source.data[y * source.stride..][..source.stride];
            let to = &mut dest.data[y * dest.stride..][..up];
            for (x, to) in to.iter_mut().enumerate() {
                let src = -(1 << 14) + start + x as i64 * step;
                let px = src >> 14;
                let taps = &UPSCALE_FILTER[((src & 0x3fff) >> 8) as usize];
                let mut sum = 0;
                for (k, &tap) in taps.iter().enumerate() {
                    let at = (px + k as i64 - 3).clamp(0, max_x) as usize;
                    sum += i32::from(from[at]) * i32::from(tap);
                }
                *to = ((sum + 64) >> 7).clamp(0, max) as u16;
            }
        }
        out[plane] = dest;
    }
    out
}
