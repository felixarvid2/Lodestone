//! Lodestone image decoding: PNG, JPEG, GIF and WebP bytes to a premultiplied RGBA8 bitmap.
//!
//! A crate of its own (not a module of `lode-paint`) because `lode-layout` needs the decoded
//! size and `lode-paint` the pixels, and neither should depend on the other for it; `lodestone`
//! owns loading and the per-page resource map. Decoding is `image` 0.25 with no default features
//! and only the four decoders of decision D10 (`docs/DECISIONS.md`); this crate adds the limits.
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
//! - The EXIF orientation is read and applied (the initial `image-orientation: from-image`
//!   of CSS Images 3 §5.2), so the decoded size is that of the upright image. The
//!   orientation is kept on the [`DecodedImage`], so a caller that does not want it
//!   (`image-orientation: none`) gets the image as stored back with [`DecodedImage::stored`]
//!   and the size in the file with [`DecodedImage::stored_size`].
//! - Colour: the pixels are taken as sRGB. Embedded ICC profiles and gamma chunks are ignored;
//!   16-bit and float samples are reduced to 8 bits.
//! - The result is premultiplied (rounded), as tiny-skia expects.

use std::fmt;
use std::io::Cursor;
use std::sync::Arc;

use image::{DynamicImage, ImageDecoder, ImageFormat, ImageReader, Limits};

/// The EXIF orientation of an image, as the `image` crate names it (see
/// [`DecodedImage::orientation`]).
pub use image::metadata::Orientation as ExifOrientation;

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

/// A decoded image: `width * height` pixels, row-major, 4 bytes each, premultiplied RGBA8.
///
/// The pixels are those of the upright image: the EXIF orientation [`decode`] read has been
/// applied, and [`DecodedImage::orientation`] still names it, so the image as stored in the
/// file can be recovered with [`DecodedImage::stored`].
#[derive(Clone, PartialEq, Eq)]
pub struct DecodedImage {
    width: u32,
    height: u32,
    rgba: Vec<u8>,
    orientation: ExifOrientation,
}

impl fmt::Debug for DecodedImage {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "DecodedImage({}x{})", self.width, self.height)
    }
}

impl DecodedImage {
    /// Builds an image from premultiplied RGBA8 `rgba` that is already upright (no EXIF
    /// orientation applied); `None` unless its length is exactly `width * height * 4` and both
    /// sides are positive.
    pub fn from_premultiplied(width: u32, height: u32, rgba: Vec<u8>) -> Option<DecodedImage> {
        DecodedImage::from_stored(width, height, rgba, ExifOrientation::NoTransforms)
    }

    /// Builds an upright image from premultiplied RGBA8 `rgba` as stored in the file and the
    /// EXIF `orientation` to apply to it, exactly as [`decode`] does; `None` unless the length
    /// is exactly `width * height * 4` and both sides are positive. The `orientation` is kept
    /// for [`DecodedImage::stored`] and [`DecodedImage::stored_size`].
    pub fn from_stored(
        width: u32,
        height: u32,
        rgba: Vec<u8>,
        orientation: ExifOrientation,
    ) -> Option<DecodedImage> {
        let len = u64::from(width) * u64::from(height) * 4;
        if width == 0 || height == 0 || len != rgba.len() as u64 {
            return None;
        }
        let (width, height, rgba) = orient(width, height, rgba, orientation)?;
        Some(DecodedImage {
            width,
            height,
            rgba,
            orientation,
        })
    }
    pub fn width(&self) -> u32 {
        self.width
    }
    pub fn height(&self) -> u32 {
        self.height
    }
    /// The premultiplied RGBA8 pixels of the upright image.
    pub fn rgba(&self) -> &[u8] {
        &self.rgba
    }
    /// The EXIF orientation that was applied to the pixels (the file's own orientation):
    /// [`ExifOrientation::NoTransforms`] when it is the identity.
    pub fn orientation(&self) -> ExifOrientation {
        self.orientation
    }
    /// The size `(width, height)` of the image as stored in the file, before the EXIF
    /// orientation: the size an `image-orientation: none` box uses.
    pub fn stored_size(&self) -> (u32, u32) {
        if swaps(self.orientation) {
            (self.height, self.width)
        } else {
            (self.width, self.height)
        }
    }
    /// A copy of the image as stored in the file, the EXIF orientation un-applied (the pixels
    /// of an `image-orientation: none` box). Allocates a pixel buffer unless the orientation
    /// is the identity.
    pub fn stored(&self) -> DecodedImage {
        let orientation = inverse(self.orientation);
        if orientation == ExifOrientation::NoTransforms {
            return self.clone();
        }
        let (width, height, rgba) = orient(self.width, self.height, self.rgba.clone(), orientation)
            .unwrap_or((self.width, self.height, self.rgba.clone()));
        DecodedImage {
            width,
            height,
            rgba,
            orientation: ExifOrientation::NoTransforms,
        }
    }
    /// Memory the pixels take, bytes (what counts against a per-page decoded-image budget).
    pub fn byte_len(&self) -> u64 {
        self.rgba.len() as u64
    }
}

/// Whether `orientation` exchanges the two sides of an image.
fn swaps(orientation: ExifOrientation) -> bool {
    matches!(
        orientation,
        ExifOrientation::Rotate90
            | ExifOrientation::Rotate90FlipH
            | ExifOrientation::Rotate270
            | ExifOrientation::Rotate270FlipH
    )
}

/// The orientation that undoes `orientation` (the same reflection, the opposite rotation).
fn inverse(orientation: ExifOrientation) -> ExifOrientation {
    match orientation {
        ExifOrientation::Rotate90 => ExifOrientation::Rotate270,
        ExifOrientation::Rotate270 => ExifOrientation::Rotate90,
        // Reflections and a half turn are their own inverses.
        other => other,
    }
}

/// Applies `orientation` to premultiplied RGBA8 `rgba` of size `width` x `height`; the new
/// size follows the rotation. `None` only if the buffer length does not match the size (the
/// callers check it first).
fn orient(
    width: u32,
    height: u32,
    rgba: Vec<u8>,
    orientation: ExifOrientation,
) -> Option<(u32, u32, Vec<u8>)> {
    if orientation == ExifOrientation::NoTransforms {
        return Some((width, height, rgba));
    }
    let mut img = DynamicImage::ImageRgba8(image::RgbaImage::from_raw(width, height, rgba)?);
    img.apply_orientation(orientation);
    let img = img.into_rgba8();
    Some((img.width(), img.height(), img.into_raw()))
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
    /// Not PNG, JPEG, GIF or WebP.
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
    open(bytes, limits).map(|o| o.size)
}

/// Decodes `bytes` (PNG, JPEG, GIF or WebP; an animated GIF gives its first frame) to a
/// premultiplied RGBA8 image, within `limits`. Never panics.
pub fn decode(bytes: &[u8], limits: &ImageLimits) -> Result<DecodedImage, ImageError> {
    let Opened {
        decoder,
        orientation,
        ..
    } = open(bytes, limits)?;
    let img = DynamicImage::from_decoder(decoder).map_err(|e| map_error(e, bytes))?;
    let (width, height) = (img.width(), img.height());
    if width == 0 || height == 0 {
        return Err(ImageError::Empty);
    }
    // Premultiply before the rotation: both are per-pixel operations, so the result is the
    // same and the rotation moves whole pixels.
    let mut rgba = img.into_rgba8().into_raw();
    for px in rgba.chunks_exact_mut(4) {
        let a = u32::from(px[3]);
        if a != 255 {
            for c in &mut px[..3] {
                *c = ((u32::from(*c) * a + 127) / 255) as u8;
            }
        }
    }
    let (width, height, rgba) = orient(width, height, rgba, orientation)
        .ok_or_else(|| ImageError::Corrupt("pixel buffer does not match its size".into()))?;
    Ok(DecodedImage {
        width,
        height,
        rgba,
        orientation,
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
    Ok(Opened {
        decoder,
        orientation,
        size: if swaps(orientation) { (h, w) } else { (w, h) },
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
