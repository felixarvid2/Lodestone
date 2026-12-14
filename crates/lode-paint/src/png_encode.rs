//! PNG encoding of RGBA8 images.
//!
//! The bytes are exactly what `png` 0.18 writes with its default settings (adaptive row filter,
//! zlib level 6 through flate2), but the rows reach the compressor in batches. `png` hands each
//! row to flate2 as two writes (filter byte, then data), and flate2 zero-fills its 32 KiB output
//! buffer on every write: 64 KiB of `memset` for an 800-pixel row of 3 200 bytes, almost a fifth
//! of a full-page `lode-shell --png` run. The deflate stream does not depend on how its input is
//! split into writes, and the adaptive filter below is the one of `png` 0.18
//! (`filter::adaptive_filter` with `sum_buffer`); the tests compare whole files with the `png`
//! crate's own path.

use std::io::Write;

/// Filtered rows are collected up to this many bytes before they are compressed.
const BATCH_BYTES: usize = 256 * 1024;

/// RGBA8: the filters work on bytes `BPP` apart.
const BPP: usize = 4;

/// Encodes `rgba` (`width * height` RGBA8 pixels, rows top to bottom) as a PNG. The caller checks
/// the dimensions.
pub(crate) fn encode(width: u32, height: u32, rgba: &[u8]) -> Result<Vec<u8>, png::EncodingError> {
    encode_batched(width, height, rgba, BATCH_BYTES)
}

/// [`encode`] with the batch size as a parameter, so the tests can cross batch boundaries.
pub(crate) fn encode_batched(
    width: u32,
    height: u32,
    rgba: &[u8],
    batch_bytes: usize,
) -> Result<Vec<u8>, png::EncodingError> {
    let row_len = width as usize * BPP;
    let zlib = compress_rows(rgba, row_len, batch_bytes)?;

    let mut out = Vec::with_capacity(zlib.len() + 64);
    let mut enc = png::Encoder::new(&mut out, width, height);
    enc.set_color(png::ColorType::Rgba);
    enc.set_depth(png::BitDepth::Eight);
    let mut writer = enc.write_header()?;
    // `png` splits the stream at the largest chunk length (2^31 - 1) the same way.
    for chunk in zlib.chunks(i32::MAX as usize) {
        writer.write_chunk(png::chunk::IDAT, chunk)?;
    }
    writer.finish()?;
    Ok(out)
}

/// Filters each row (a filter type byte, then the filtered row) and zlib-compresses the result.
fn compress_rows(rgba: &[u8], row_len: usize, batch_bytes: usize) -> std::io::Result<Vec<u8>> {
    let mut zlib = flate2::write::ZlibEncoder::new(Vec::new(), flate2::Compression::default());
    let zero_row = vec![0; row_len];
    let mut prev: &[u8] = &zero_row;
    let mut batch = Vec::with_capacity(batch_bytes.max(row_len + 1));
    for row in rgba.chunks_exact(row_len) {
        if batch.len() + row_len + 1 > batch.capacity() {
            zlib.write_all(&batch)?;
            batch.clear();
        }
        let start = batch.len();
        batch.resize(start + 1 + row_len, 0);
        let filter = adaptive_filter(prev, row, &mut batch[start + 1..]);
        batch[start] = filter as u8;
        prev = row;
    }
    zlib.write_all(&batch)?;
    zlib.finish()
}

/// PNG row filter types.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum RowFilter {
    Sub = 1,
    Up = 2,
    Avg = 3,
    Paeth = 4,
}

/// `png` 0.18's `Filter::Adaptive`: tries Up, Sub, Avg and Paeth in that order and keeps the last
/// one with the smallest sum of the filtered bytes taken as signed magnitudes, stopping at a sum
/// of zero. `output` ends up holding the row filtered with the returned filter.
fn adaptive_filter(previous: &[u8], current: &[u8], output: &mut [u8]) -> RowFilter {
    let mut min_cost = u64::MAX;
    let mut choice = RowFilter::Up;
    for filter in [
        RowFilter::Up,
        RowFilter::Sub,
        RowFilter::Avg,
        RowFilter::Paeth,
    ] {
        apply_filter(filter, previous, current, output);
        let cost = sum_buffer(output);
        if cost <= min_cost {
            min_cost = cost;
            choice = filter;
            if cost == 0 {
                return choice;
            }
        }
    }
    if choice != RowFilter::Paeth {
        apply_filter(choice, previous, current, output);
    }
    choice
}

fn sum_buffer(buf: &[u8]) -> u64 {
    // Each 32-byte chunk sums to at most 32 * 128, so a `u32` cannot overflow; the chunks keep
    // the loop vectorised.
    let mut chunks = buf.chunks_exact(32);
    let mut sum = 0u64;
    for chunk in &mut chunks {
        let acc: u32 = chunk
            .iter()
            .map(|&b| u32::from((b as i8).unsigned_abs()))
            .sum();
        sum += u64::from(acc);
    }
    let rest: u32 = chunks
        .remainder()
        .iter()
        .map(|&b| u32::from((b as i8).unsigned_abs()))
        .sum();
    sum + u64::from(rest)
}

fn apply_filter(filter: RowFilter, previous: &[u8], current: &[u8], output: &mut [u8]) {
    // `a` is the byte to the left (zero in the first pixel), `b` the one above, `c` the one above
    // and to the left.
    let len = current.len();
    let (cur_first, cur) = current.split_at(BPP);
    let (up_first, up) = previous.split_at(BPP);
    let left = &current[..len - BPP];
    let up_left = &previous[..len - BPP];
    let (out_first, out) = output.split_at_mut(BPP);
    match filter {
        RowFilter::Sub => {
            out_first.copy_from_slice(cur_first);
            for ((o, &x), &a) in out.iter_mut().zip(cur).zip(left) {
                *o = x.wrapping_sub(a);
            }
        }
        RowFilter::Up => {
            for ((o, &x), &b) in out_first.iter_mut().zip(cur_first).zip(up_first) {
                *o = x.wrapping_sub(b);
            }
            for ((o, &x), &b) in out.iter_mut().zip(cur).zip(up) {
                *o = x.wrapping_sub(b);
            }
        }
        RowFilter::Avg => {
            for ((o, &x), &b) in out_first.iter_mut().zip(cur_first).zip(up_first) {
                *o = x.wrapping_sub(b / 2);
            }
            for (((o, &x), &a), &b) in out.iter_mut().zip(cur).zip(left).zip(up) {
                *o = x.wrapping_sub((a & b) + ((a ^ b) >> 1));
            }
        }
        RowFilter::Paeth => {
            for ((o, &x), &b) in out_first.iter_mut().zip(cur_first).zip(up_first) {
                *o = x.wrapping_sub(paeth(0, b, 0));
            }
            for ((((o, &x), &a), &b), &c) in out.iter_mut().zip(cur).zip(left).zip(up).zip(up_left)
            {
                *o = x.wrapping_sub(paeth(a, b, c));
            }
        }
    }
}

/// The Paeth predictor of the PNG specification (left `a`, above `b`, upper left `c`), in the
/// all-`u8` form `png` uses (from FPNGE), which vectorises: `|p - a|` is `|b - c|`, `|p - b|` is
/// `|a - c|`, and `|p - c|` only matters when `c` lies between `a` and `b`, where it is the
/// difference of the other two.
fn paeth(a: u8, b: u8, c: u8) -> u8 {
    let pa = b.max(c) - b.min(c);
    let pb = a.max(c) - a.min(c);
    let pc = if (a < c) == (c < b) {
        pa.max(pb) - pa.min(pb)
    } else {
        255
    };
    if pa <= pb && pa <= pc {
        a
    } else if pb <= pc {
        b
    } else {
        c
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The previous encoder: the `png` crate's own row loop, default settings.
    fn reference(width: u32, height: u32, rgba: &[u8]) -> Vec<u8> {
        let mut out = Vec::new();
        let mut enc = png::Encoder::new(&mut out, width, height);
        enc.set_color(png::ColorType::Rgba);
        enc.set_depth(png::BitDepth::Eight);
        let mut writer = enc.write_header().unwrap();
        writer.write_image_data(rgba).unwrap();
        writer.finish().unwrap();
        out
    }

    /// Deterministic test images: noise, gradients, flat fills, stripes and their mix.
    fn image(kind: u32, width: u32, height: u32) -> Vec<u8> {
        let mut seed = 0x9e37_79b9_u32.wrapping_mul(kind + 1);
        let mut noise = move || {
            seed ^= seed << 13;
            seed ^= seed >> 17;
            seed ^= seed << 5;
            seed
        };
        let mut rgba = Vec::with_capacity((width * height * 4) as usize);
        for y in 0..height {
            for x in 0..width {
                let px = match kind {
                    0 => noise().to_le_bytes(),
                    1 => [x as u8, y as u8, (x + y) as u8, 255],
                    2 => [250, 250, 250, 255],
                    3 if (y / 3) % 2 == 0 => [20, 20, 20, 255],
                    3 => [255, 255, 255, (x * 7) as u8],
                    _ if (x / 16 + y / 16) % 3 == 0 => noise().to_le_bytes(),
                    _ => [
                        (x * 3) as u8,
                        128,
                        (y * 5) as u8,
                        if x % 5 == 0 { 0 } else { 255 },
                    ],
                };
                rgba.extend_from_slice(&px);
            }
        }
        rgba
    }

    #[test]
    fn matches_the_png_crate_byte_for_byte() {
        let sizes = [
            (1, 1),
            (1, 9),
            (3, 2),
            (7, 40),
            (33, 17),
            (257, 64),
            (300, 200),
            (800, 61),
        ];
        for kind in 0..5 {
            for &(width, height) in &sizes {
                let rgba = image(kind, width, height);
                let expected = reference(width, height, &rgba);
                let row = width as usize * 4 + 1;
                // One row, a few rows and the default per batch.
                for batch in [row, 3 * row + 5, BATCH_BYTES] {
                    let got = encode_batched(width, height, &rgba, batch).unwrap();
                    assert!(
                        got == expected,
                        "kind {kind}, {width}x{height}, batch {batch}: {} bytes, expected {}",
                        got.len(),
                        expected.len()
                    );
                }
            }
        }
    }

    #[test]
    fn noise_spans_several_batches_and_output_buffers() {
        // 400x300 noise does not compress: about 480 KB of zlib output, many of flate2's 32 KiB
        // output buffers, in two default batches.
        let rgba = image(0, 400, 300);
        let got = encode(400, 300, &rgba).unwrap();
        assert!(got.len() > 400_000);
        assert!(got == reference(400, 300, &rgba));
    }
}
