//! Windows BI_RGB, BI_RLE4 and BI_RLE8, and uncompressed OS/2 core bitmaps.
//! Borrow the palette and write directly into the bounded final RGBA buffer.
use super::{DecodedImage, ImageError, ImageLimits};

fn invalid() -> ImageError {
    ImageError::Corrupt("invalid or truncated BMP".into())
}

pub(super) struct Bitmap<'a> {
    pub size: (u32, u32),
    top_down: bool,
    bits: usize,
    palette: &'a [u8],
    entry: usize,
    stride: usize,
    compressed: bool,
    pixels: &'a [u8],
    output: usize,
}

impl<'a> Bitmap<'a> {
    pub fn parse(b: &'a [u8], caps: &ImageLimits) -> Result<Self, ImageError> {
        if b.len() as u64 > caps.max_encoded_bytes {
            return Err(ImageError::EncodedTooLarge {
                limit: caps.max_encoded_bytes,
            });
        }
        let word = |at: usize| {
            b.get(at..at + 2)
                .map(|p| u16::from_le_bytes([p[0], p[1]]))
                .ok_or_else(invalid)
        };
        let dword = |at: usize| {
            b.get(at..at + 4)
                .map(|p| u32::from_le_bytes([p[0], p[1], p[2], p[3]]))
                .ok_or_else(invalid)
        };
        let offset = dword(10)? as usize;
        let header = dword(14)? as usize;
        let (w, h, planes, bits, encoding, used, entry) = match header {
            12 => (
                i32::from(word(18)?),
                i32::from(word(20)?),
                word(22)?,
                word(24)?,
                0,
                0,
                3,
            ),
            40 | 52 | 56 | 108 | 124 => (
                dword(18)? as i32,
                dword(22)? as i32,
                word(26)?,
                word(28)?,
                dword(30)?,
                dword(46)? as usize,
                4,
            ),
            _ => return Err(invalid()),
        };
        if w == 0 || h == 0 {
            return Err(ImageError::Empty);
        }
        if w < 0
            || planes != 1
            || !matches!((bits, encoding), (1 | 4 | 8 | 24 | 32, 0) | (4, 2) | (8, 1))
        {
            return Err(invalid());
        }
        let (width, height) = (w as u32, h.unsigned_abs());
        let count = u64::from(width) * u64::from(height);
        let large = || ImageError::TooLarge { width, height };
        if width > caps.max_side
            || height > caps.max_side
            || count > caps.max_pixels
            || count > caps.max_alloc / 4
            || count > (isize::MAX as u64) / 4
        {
            return Err(large());
        }
        let tables = b.get(14 + header..offset).ok_or_else(invalid)?;
        // The size of the file that the header says is often wrong, and browsers do not read it.
        let mut pixels = b.get(offset..).ok_or_else(invalid)?;
        let palette = if bits <= 8 {
            let max = 1usize << bits;
            if used > max {
                return Err(invalid());
            }
            let colors = if used == 0 { max } else { used };
            tables.get(..colors * entry).ok_or_else(invalid)?
        } else {
            &[]
        };
        let stride = usize::try_from((u64::from(width) * u64::from(bits)).div_ceil(32) * 4)
            .map_err(|_| large())?;
        if encoding == 0 {
            let need = stride.checked_mul(height as usize).ok_or_else(large)?;
            pixels = pixels.get(..need).ok_or_else(invalid)?;
        } else {
            let encoded = dword(34)? as usize;
            if encoded != 0 {
                pixels = pixels.get(..encoded).ok_or_else(invalid)?
            }
            if pixels.len() < 2 {
                return Err(invalid());
            }
        }
        Ok(Self {
            size: (width, height),
            top_down: h < 0,
            bits: usize::from(bits),
            palette,
            entry,
            stride,
            compressed: encoding != 0,
            pixels,
            output: count as usize * 4,
        })
    }

    fn color(&self, index: usize) -> Result<[u8; 4], ImageError> {
        let start = index * self.entry;
        let p = self.palette.get(start..start + 3).ok_or_else(invalid)?;
        Ok([p[2], p[1], p[0], 255])
    }

    fn row<'b>(&self, buf: &'b mut [u8], y: usize) -> Result<&'b mut [u8], ImageError> {
        let (w, h) = self.size;
        if y >= h as usize {
            return Err(invalid());
        }
        let row = if self.top_down { y } else { h as usize - 1 - y };
        let length = w as usize * 4;
        Ok(&mut buf[row * length..(row + 1) * length])
    }

    pub fn decode(self) -> Result<DecodedImage, ImageError> {
        let (width, height) = self.size;
        let mut buf = Vec::new();
        buf.try_reserve_exact(self.output)
            .map_err(|_| ImageError::TooLarge { width, height })?;
        buf.resize(self.output, 0);
        if self.compressed {
            // Deltas and short scanlines leave gaps filled with palette entry 0.
            let background = self.color(0)?;
            for px in buf.chunks_exact_mut(4) {
                px.copy_from_slice(&background)
            }
            self.rle(&mut buf)?;
        } else {
            for (y, line) in self.pixels.chunks_exact(self.stride).enumerate() {
                for (x, dest) in self.row(&mut buf, y)?.chunks_exact_mut(4).enumerate() {
                    let rgba = match self.bits {
                        1 => self.color(usize::from((line[x / 8] >> (7 - x % 8)) & 1))?,
                        4 => self.color(nibble(line[x / 2], x))?,
                        8 => self.color(usize::from(line[x]))?,
                        _ => {
                            // BI_RGB stores BGR or BGRX. The reserved byte is not alpha.
                            let i = x * (self.bits / 8);
                            [line[i + 2], line[i + 1], line[i], 255]
                        }
                    };
                    dest.copy_from_slice(&rgba);
                }
            }
        }
        DecodedImage::from_premultiplied(width, height, buf).ok_or_else(invalid)
    }

    fn rle(&self, buf: &mut [u8]) -> Result<(), ImageError> {
        let mut src = self.pixels;
        let (mut x, mut y) = (0usize, 0usize);
        let (w, h) = (self.size.0 as usize, self.size.1 as usize);
        // Every command consumes at least two bytes. Runs cannot wrap, and
        // cursor movement is monotone, so at most w*h pixels can be written.
        loop {
            let (pair, rest) = src.split_at_checked(2).ok_or_else(invalid)?;
            src = rest;
            match (pair[0], pair[1]) {
                (0, 0) if y < h => {
                    y += 1;
                    x = 0;
                }
                (0, 0) => return Err(invalid()),
                (0, 1) => return Ok(()),
                (0, 2) => {
                    let (delta, rest) = src.split_at_checked(2).ok_or_else(invalid)?;
                    src = rest;
                    x += usize::from(delta[0]);
                    y += usize::from(delta[1]);
                    if x >= w || y >= h {
                        return Err(invalid());
                    }
                }
                (run, value) => {
                    let n = usize::from(if run == 0 { value } else { run });
                    if x + n > w {
                        return Err(invalid());
                    }
                    let line = self.row(buf, y)?;
                    let literal = if run == 0 {
                        let bytes = (n * self.bits).div_ceil(8);
                        let (data, rest) = src
                            .split_at_checked(bytes.next_multiple_of(2))
                            .ok_or_else(invalid)?;
                        src = rest;
                        data
                    } else {
                        &[]
                    };
                    for i in 0..n {
                        let byte = if run > 0 {
                            value
                        } else {
                            literal[i * self.bits / 8]
                        };
                        let idx = if self.bits == 4 {
                            nibble(byte, i)
                        } else {
                            usize::from(byte)
                        };
                        line[x * 4..x * 4 + 4].copy_from_slice(&self.color(idx)?);
                        x += 1;
                    }
                }
            }
        }
    }
}

fn nibble(byte: u8, x: usize) -> usize {
    usize::from(if x.is_multiple_of(2) {
        byte >> 4
    } else {
        byte & 15
    })
}
