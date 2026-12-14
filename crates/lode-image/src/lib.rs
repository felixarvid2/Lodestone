//! Lodestone image decoding: BMP, PNG, JPEG, GIF and WebP bytes to a premultiplied RGBA8 bitmap.
//!
//! A crate of its own (not a module of `lode-paint`) because `lode-layout` needs the decoded
//! size and `lode-paint` the pixels, and neither should depend on the other for it; `lodestone`
//! owns loading and the per-page resource map. BMP uses a bounded scanline decoder.
//! The other formats use `image` 0.25 with only the four decoders of decision D10.
//!
//! Hostile input is the normal case here, so:
//! - The header is read first and the dimensions are checked against [`ImageLimits`] before any
//!   pixel buffer exists ([`ImageError::TooLarge`]). A PNG header that claims 100000 x 100000
//!   fails without allocating. The decoder's own allocation limit is set as well
//!   ([`ImageLimits::max_alloc`]), which bounds what a decoder may allocate besides the output.
//! - The encoded size is limited before the decoder is created ([`ImageError::EncodedTooLarge`]).
//! - Any decoder error (truncated, corrupt, unsupported format) is an [`ImageError`]; the crate
//!   never panics on input (`unsafe` is forbidden).
//!
//! Behaviour worth knowing:
//! - The format comes from the content (magic bytes), never from a MIME type or file name.
//! - An animated GIF decodes to its first frame only (documented deviation: there is no
//!   animation clock yet).
//! - EXIF orientation is applied (the browser default, `image-orientation: from-image`), so the
//!   decoded size is that of the upright image. [`DecodedImage::stored`] gives the pixels as
//!   stored in the file (for `image-orientation: none`), permuted back on first use and kept
//!   once; it allocates at most one more buffer of the image's size.
//! - Colour: the pixels are taken as sRGB. Embedded ICC profiles and gamma chunks are ignored;
//!   16-bit and float samples are reduced to 8 bits.
//! - The result is premultiplied (rounded), as tiny-skia expects.

mod bmp;
use std::fmt;
use std::io::Cursor;
use std::sync::{Arc, OnceLock};

use image::metadata::Orientation as ExifOrientation;
use image::{DynamicImage, ImageDecoder, ImageFormat, ImageReader, Limits};

/// Limits for one [`decode`] call.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub struct ImageLimits {
    /// Most bytes of encoded data.
    pub max_encoded_bytes: u64,
    /// Widest and tallest image, in pixels.
    pub max_side: u32,
    /// Most pixels (width times height).
    pub max_pixels: u64,
    /// Most bytes a decoder may allocate at one time, output included.
    pub max_alloc: u64,
}

impl ImageLimits {
    /// The defaults of the limits table in `docs/design/PHASE6_NETWORK_INPUT.md` section 4:
    /// 16 MiB encoded, 16384 px per side, 2^25 px. `max_alloc` is 768 MiB: room for one
    /// 2^25 px image at 16 bits per channel plus its 8-bit conversion.
    pub const DEFAULT: ImageLimits = ImageLimits {
        max_encoded_bytes: 16 * 1024 * 1024,
        max_side: 16384,
        max_pixels: 1 << 25,
        max_alloc: 768 * 1024 * 1024,
    };
}

impl Default for ImageLimits {
    fn default() -> Self {
        Self::DEFAULT
    }
}

/// A JPEG EXIF orientation (EXIF 2.32 §4.6.4, the orientation tag 0x0112): the transform from
/// the pixels as stored in the file to the upright image. The values and the transform are those
/// of the decoder (`image`'s `Orientation`): `Rotate90FlipH` is a 90° clockwise rotation followed
/// by a horizontal flip, `FlipVertical` a vertical flip, and so on.
#[derive(Copy, Clone, Debug, Default, PartialEq, Eq)]
pub enum Orientation {
    #[default]
    NoTransforms,
    Rotate90,
    Rotate180,
    Rotate270,
    FlipHorizontal,
    FlipVertical,
    Rotate90FlipH,
    Rotate270FlipH,
}

impl Orientation {
    fn from_exif(o: ExifOrientation) -> Orientation {
        match o {
            ExifOrientation::NoTransforms => Orientation::NoTransforms,
            ExifOrientation::Rotate90 => Orientation::Rotate90,
            ExifOrientation::Rotate180 => Orientation::Rotate180,
            ExifOrientation::Rotate270 => Orientation::Rotate270,
            ExifOrientation::FlipHorizontal => Orientation::FlipHorizontal,
            ExifOrientation::FlipVertical => Orientation::FlipVertical,
            ExifOrientation::Rotate90FlipH => Orientation::Rotate90FlipH,
            ExifOrientation::Rotate270FlipH => Orientation::Rotate270FlipH,
        }
    }

    /// The transform as a horizontal flip first and then `turns` clockwise quarter turns (the
    /// order the decoder applies it in).
    fn steps(self) -> (bool, u8) {
        match self {
            Orientation::NoTransforms => (false, 0),
            Orientation::Rotate90 => (false, 1),
            Orientation::Rotate180 => (false, 2),
            Orientation::Rotate270 => (false, 3),
            Orientation::FlipHorizontal => (true, 0),
            Orientation::FlipVertical => (true, 2),
            Orientation::Rotate90FlipH => (true, 3),
            Orientation::Rotate270FlipH => (true, 1),
        }
    }

    /// Whether the transform swaps the width and the height (a quarter turn).
    pub fn swaps_axes(self) -> bool {
        self.steps().1 % 2 == 1
    }

    /// The transform that undoes `self` (the same as `self` for a flip or a half turn).
    fn inverse(self) -> Orientation {
        match self {
            Orientation::Rotate90 => Orientation::Rotate270,
            Orientation::Rotate270 => Orientation::Rotate90,
            other => other,
        }
    }
}

/// `src` (`w` x `h`, premultiplied RGBA8) with `orientation` applied, and the new size; `None`
/// unless the length is exactly `w * h * 4` and both sides are positive.
fn transform(orientation: Orientation, src: &[u8], w: u32, h: u32) -> Option<(Vec<u8>, u32, u32)> {
    let (flip, turns) = orientation.steps();
    let (dw, dh) = if orientation.swaps_axes() {
        (h, w)
    } else {
        (w, h)
    };
    if w == 0 || h == 0 || u64::from(w) * u64::from(h) * 4 != src.len() as u64 {
        return None;
    }
    let mut dst = vec![0u8; src.len()];
    for y in 0..h {
        for x in 0..w {
            let x1 = if flip { w - 1 - x } else { x };
            let (x2, y2) = match turns {
                0 => (x1, y),
                1 => (h - 1 - y, x1),
                2 => (w - 1 - x1, h - 1 - y),
                _ => (y, w - 1 - x1),
            };
            let s = ((y * w + x) * 4) as usize;
            let d = ((y2 * dw + x2) * 4) as usize;
            dst[d..d + 4].copy_from_slice(&src[s..s + 4]);
        }
    }
    Some((dst, dw, dh))
}

/// A decoded image: `width * height` pixels, row-major, 4 bytes each, premultiplied RGBA8, with
/// the EXIF orientation that [`decode`] applied.
#[derive(Clone)]
pub struct DecodedImage {
    width: u32,
    height: u32,
    rgba: Vec<u8>,
    orientation: Orientation,
    /// The pixels as stored in the file, computed on first use (see [`Self::stored`]).
    stored: OnceLock<Option<Arc<DecodedImage>>>,
}

impl fmt::Debug for DecodedImage {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "DecodedImage({}x{})", self.width, self.height)
    }
}

/// Two images are equal when their upright pixels and the recorded orientation are equal; the
/// cache of the stored pixels does not take part.
impl PartialEq for DecodedImage {
    fn eq(&self, other: &Self) -> bool {
        self.width == other.width
            && self.height == other.height
            && self.orientation == other.orientation
            && self.rgba == other.rgba
    }
}

impl Eq for DecodedImage {}

impl DecodedImage {
    /// Builds an image from premultiplied RGBA8 `rgba` (as displayed upright); `None` unless its
    /// length is exactly `width * height * 4` and both sides are positive.
    pub fn from_premultiplied(width: u32, height: u32, rgba: Vec<u8>) -> Option<DecodedImage> {
        Self::with_pixels(width, height, rgba, Orientation::NoTransforms)
    }

    /// Builds an image from the premultiplied RGBA8 pixels as stored in the file and the EXIF
    /// `orientation` that makes them upright. The result is the upright image (so the width and
    /// the height are swapped by a quarter turn) and records `orientation`; [`Self::stored`]
    /// gives the pixels back. `None` unless the length is exactly `width * height * 4` and both
    /// sides are positive.
    pub fn from_stored(
        width: u32,
        height: u32,
        rgba: Vec<u8>,
        orientation: Orientation,
    ) -> Option<DecodedImage> {
        // Without a transform the stored pixels are the upright ones: no copy.
        let (upright, w, h) = if orientation == Orientation::NoTransforms {
            (rgba, width, height)
        } else {
            transform(orientation, &rgba, width, height)?
        };
        Self::with_pixels(w, h, upright, orientation)
    }

    fn with_pixels(
        width: u32,
        height: u32,
        rgba: Vec<u8>,
        orientation: Orientation,
    ) -> Option<DecodedImage> {
        let len = u64::from(width) * u64::from(height) * 4;
        (width > 0 && height > 0 && len == rgba.len() as u64).then_some(DecodedImage {
            width,
            height,
            rgba,
            orientation,
            stored: OnceLock::new(),
        })
    }

    pub fn width(&self) -> u32 {
        self.width
    }
    pub fn height(&self) -> u32 {
        self.height
    }
    /// The premultiplied RGBA8 pixels, upright (the EXIF orientation applied).
    pub fn rgba(&self) -> &[u8] {
        &self.rgba
    }
    /// The EXIF orientation that [`decode`] applied: `NoTransforms` when there was none.
    pub fn orientation(&self) -> Orientation {
        self.orientation
    }
    /// The size of the image as stored in the file (the EXIF orientation unapplied): the size
    /// that `image-orientation: none` gives it. The upright size otherwise.
    pub fn stored_size(&self) -> (u32, u32) {
        if self.orientation.swaps_axes() {
            (self.height, self.width)
        } else {
            (self.width, self.height)
        }
    }
    /// The image as stored in the file (the EXIF orientation unapplied), for
    /// `image-orientation: none`; `None` when the pixels are already the stored ones (no
    /// orientation), so there is nothing to keep. Computed on the first call and kept (`Arc`
    /// shared), at most one buffer of the image's size.
    pub fn stored(&self) -> Option<Arc<DecodedImage>> {
        self.stored
            .get_or_init(|| {
                if self.orientation == Orientation::NoTransforms {
                    return None;
                }
                let (rgba, w, h) = transform(
                    self.orientation.inverse(),
                    &self.rgba,
                    self.width,
                    self.height,
                )?;
                Self::with_pixels(w, h, rgba, Orientation::NoTransforms).map(Arc::new)
            })
            .clone()
    }
    /// Memory the pixels take, bytes (what counts against a per-page decoded-image budget).
    pub fn byte_len(&self) -> u64 {
        self.rgba.len() as u64
    }
}

/// A shared, immutable decoded image.
pub type SharedImage = Arc<DecodedImage>;

/// Why an image did not decode.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum ImageError {
    /// More encoded bytes than [`ImageLimits::max_encoded_bytes`].
    EncodedTooLarge { limit: u64 },
    /// The header names a size over [`ImageLimits::max_side`] or [`ImageLimits::max_pixels`].
    /// Reported before anything is allocated for pixels.
    TooLarge { width: u32, height: u32 },
    /// The header names an image without pixels.
    Empty,
    /// Not BMP, PNG, JPEG, GIF or WebP.
    UnsupportedFormat,
    /// The data is corrupt or truncated (the decoder's message).
    Corrupt(String),
}

impl fmt::Display for ImageError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            ImageError::EncodedTooLarge { limit } => {
                write!(f, "image file larger than {limit} bytes")
            }
            ImageError::TooLarge { width, height } => {
                write!(f, "image of {width}x{height} px exceeds the size limits")
            }
            ImageError::Empty => f.write_str("image has no pixels"),
            ImageError::UnsupportedFormat => f.write_str("unsupported image format"),
            ImageError::Corrupt(m) => write!(f, "cannot decode image: {m}"),
        }
    }
}

impl std::error::Error for ImageError {}

/// An opened image: the decoder (limits set, nothing decoded yet), the EXIF orientation and the
/// size of the upright image.
struct Opened<D> {
    decoder: D,
    orientation: ExifOrientation,
    size: (u32, u32),
}

/// Reads only the header: the pixel size of the upright image (EXIF orientation applied) that
/// [`decode`] would produce, checked against `limits`. Allocates no pixel buffer.
pub fn probe(bytes: &[u8], limits: &ImageLimits) -> Result<(u32, u32), ImageError> {
    if bytes.starts_with(b"BM") {
        return bmp::Bitmap::parse(bytes, limits).map(|b| b.size);
    }
    open(bytes, limits).map(|o| o.size)
}

/// Decodes `bytes` (BMP, PNG, JPEG, GIF or WebP; an animated GIF gives its first frame) to a
/// premultiplied RGBA8 image, within `limits`. Never panics.
pub fn decode(bytes: &[u8], limits: &ImageLimits) -> Result<DecodedImage, ImageError> {
    if bytes.starts_with(b"BM") {
        return bmp::Bitmap::parse(bytes, limits)?.decode();
    }
    let Opened {
        decoder,
        orientation,
        ..
    } = open(bytes, limits)?;
    let img = DynamicImage::from_decoder(decoder).map_err(|e| map_error(e, bytes))?;
    // The pixels as stored in the file, premultiplied, and then the orientation applied. The
    // per-pixel premultiplication commutes with the pixel permutation, so this is the same
    // upright image as applying the orientation first. Keeping the order this way means the
    // stored pixels that `stored` gives back are the premultiplied ones.
    let (w, h) = (img.width(), img.height());
    if w == 0 || h == 0 {
        return Err(ImageError::Empty);
    }
    let mut rgba = img.into_rgba8().into_raw();
    for px in rgba.chunks_exact_mut(4) {
        let a = u32::from(px[3]);
        if a != 255 {
            for c in &mut px[..3] {
                *c = ((u32::from(*c) * a + 127) / 255) as u8;
            }
        }
    }
    let orientation = Orientation::from_exif(orientation);
    let (rgba, width, height) = if orientation == Orientation::NoTransforms {
        (rgba, w, h)
    } else {
        transform(orientation, &rgba, w, h).ok_or(ImageError::Empty)?
    };
    Ok(DecodedImage {
        width,
        height,
        rgba,
        orientation,
        stored: OnceLock::new(),
    })
}

fn map_error(e: image::ImageError, bytes: &[u8]) -> ImageError {
    match e {
        image::ImageError::Unsupported(_) => ImageError::UnsupportedFormat,
        // A decoder that enforces a limit itself: say which size it was when the header allows.
        image::ImageError::Limits(_) => {
            let (width, height) = header_size(bytes).unwrap_or((0, 0));
            ImageError::TooLarge { width, height }
        }
        other => ImageError::Corrupt(other.to_string()),
    }
}

/// Checks the encoded size, finds the format, reads the header and checks the dimensions.
fn open<'a>(
    bytes: &'a [u8],
    limits: &ImageLimits,
) -> Result<Opened<impl ImageDecoder + 'a>, ImageError> {
    if bytes.len() as u64 > limits.max_encoded_bytes {
        return Err(ImageError::EncodedTooLarge {
            limit: limits.max_encoded_bytes,
        });
    }
    let format = image::guess_format(bytes).map_err(|_| ImageError::UnsupportedFormat)?;
    if !matches!(
        format,
        ImageFormat::Png | ImageFormat::Jpeg | ImageFormat::Gif | ImageFormat::WebP
    ) {
        return Err(ImageError::UnsupportedFormat);
    }
    let mut reader = ImageReader::with_format(Cursor::new(bytes), format);
    let mut l = Limits::default();
    l.max_image_width = Some(limits.max_side);
    l.max_image_height = Some(limits.max_side);
    l.max_alloc = Some(limits.max_alloc);
    reader.limits(l);
    let mut decoder = reader.into_decoder().map_err(|e| map_error(e, bytes))?;
    let (w, h) = decoder.dimensions();
    if w == 0 || h == 0 {
        return Err(ImageError::Empty);
    }
    if w > limits.max_side || h > limits.max_side || u64::from(w) * u64::from(h) > limits.max_pixels
    {
        return Err(ImageError::TooLarge {
            width: w,
            height: h,
        });
    }
    let orientation = decoder
        .orientation()
        .unwrap_or(ExifOrientation::NoTransforms);
    let swaps = matches!(
        orientation,
        ExifOrientation::Rotate90
            | ExifOrientation::Rotate90FlipH
            | ExifOrientation::Rotate270
            | ExifOrientation::Rotate270FlipH
    );
    Ok(Opened {
        decoder,
        orientation,
        size: if swaps { (h, w) } else { (w, h) },
    })
}

/// The header size of `bytes`, read without limits (to name the size in an error).
fn header_size(bytes: &[u8]) -> Option<(u32, u32)> {
    let mut r = ImageReader::new(Cursor::new(bytes))
        .with_guessed_format()
        .ok()?;
    r.no_limits();
    Some(r.into_decoder().ok()?.dimensions())
}

#[cfg(test)]
mod tests;
