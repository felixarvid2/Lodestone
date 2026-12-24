//! Lodestone image decoding: BMP, PNG, JPEG, GIF, WebP and AVIF bytes to a premultiplied RGBA8 bitmap.
//!
//! A crate of its own (not a module of `lode-paint`) because `lode-layout` needs the decoded
//! size and `lode-paint` the pixels, and neither should depend on the other for it; `lodestone`
//! owns loading and the per-page resource map. BMP uses a bounded scanline decoder.
//! AVIF uses `lode-av1`, our own AV1 decoder ((`avif.rs`)). The other formats use `image` 0.25
//! with only the four decoders of decision D10.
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
//! - An animated GIF decodes to all its frames under a frame and pixel budget (see
//!   [`MAX_ANIMATION_FRAMES`] and [`DecodedImage::animation_frame_at`]): the decoder composites
//!   each frame with the disposal method of the frame before it, a delay under 20 ms becomes
//!   10 ms (as browsers show it), and the loop count is kept. A GIF over the budget is shown
//!   as its first frame only. The animation clock is the embedder's: the caller picks the frame
//!   with [`DecodedImage::set_current_frame`].
//! - EXIF orientation is applied (the browser default, `image-orientation: from-image`), so the
//!   decoded size is that of the upright image. [`DecodedImage::stored`] gives the pixels as
//!   stored in the file (for `image-orientation: none`), permuted back on first use and kept
//!   once; it allocates at most one more buffer of the image's size.
//! - Colour: the pixels are taken as sRGB. Embedded ICC profiles and gamma chunks are ignored;
//!   16-bit and float samples are reduced to 8 bits.
//! - The result is premultiplied (rounded), as tiny-skia expects.

mod avif;
pub mod blur;
mod bmp;
mod drawing;
use std::borrow::Cow;
use std::fmt;
use std::io::Cursor;
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Arc, Mutex, OnceLock, PoisonError};
use std::time::Duration;

pub use drawing::{Drawing, NaturalSize};
use image::metadata::Orientation as ExifOrientation;
use image::{AnimationDecoder, DynamicImage, ImageDecoder, ImageFormat, ImageReader, Limits};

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

/// Most frames an animated GIF may have, the first frame counted. A GIF with more frames is
/// shown as its first frame only.
pub const MAX_ANIMATION_FRAMES: u32 = 1024;
/// Shortest delay of one frame of an animated GIF.
const MIN_ANIMATION_DELAY_MS: u64 = 10;
/// A GIF frame delay under this is shown as [`MIN_ANIMATION_DELAY_MS`] (the browsers' rule).
const SHORT_DELAY_LIMIT_MS: u64 = 20;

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

/// How often an animated image plays: a GIF's loop count (Netscape loop extension).
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum LoopCount {
    /// Play forever (wire loop count 0).
    Forever,
    /// Play `Times(n)` times in total, then stay on the last frame (`n` >= 1). The wire loop
    /// count N means N repeats after the first play, as browsers show it (`Times(N + 1)`); a
    /// GIF without the loop extension plays once (`Times(1)`).
    Times(u32),
}

/// The animation of a decoded image: the frames after the first, the delay of every frame and
/// the loop count. Frame 0 stays in [`DecodedImage::rgba`].
struct Animation {
    /// The frames after the first, premultiplied RGBA8, `width` x `height` each.
    frames: Vec<Vec<u8>>,
    /// How long each frame stays on screen, the first frame first.
    delays: Vec<Duration>,
    loops: LoopCount,
}

/// A decoded image: `width * height` pixels, row-major, 4 bytes each, premultiplied RGBA8, with
/// the EXIF orientation that [`decode`] applied. An animated GIF also carries its other frames;
/// [`Self::rgba`] gives the pixels of the frame shown now ([`Self::current_frame`]).
pub struct DecodedImage {
    width: u32,
    height: u32,
    rgba: Vec<u8>,
    orientation: Orientation,
    /// The pixels as stored in the file, computed on first use (see [`Self::stored`]).
    stored: OnceLock<Option<Arc<DecodedImage>>>,
    /// The frames after the first, delays and loop count of an animated GIF; `None` for a
    /// still image.
    animation: Option<Arc<Animation>>,
    /// The index of the frame shown now (0 for a still image).
    frame: AtomicU32,
    /// What draws the image at other sizes, for an SVG image; the pixels here are then those of
    /// its natural size.
    vector: Option<Arc<drawing::Vector>>,
    /// The reductions made so far, see [`Self::reduction`].
    reductions: Mutex<Vec<Arc<Reduction>>>,
}

/// An image made smaller by [`halve`]: premultiplied RGBA8.
pub struct Reduction {
    pub width: usize,
    pub height: usize,
    pub rgba: Vec<u8>,
}

impl fmt::Debug for Reduction {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "Reduction({}x{})", self.width, self.height)
    }
}

/// One 2x2 box-filter reduction of premultiplied RGBA8 (an odd last row or column averages the
/// pixels that exist).
pub fn halve(w: usize, h: usize, px: &[u8]) -> Reduction {
    let (nw, nh) = (w.div_ceil(2), h.div_ceil(2));
    let mut out = vec![0u8; nw * nh * 4];
    for y in 0..nh {
        for x in 0..nw {
            let mut sum = [0u32; 4];
            let mut n = 0u32;
            for dy in 0..2 {
                for dx in 0..2 {
                    let (sx, sy) = (x * 2 + dx, y * 2 + dy);
                    if sx < w && sy < h {
                        let i = (sy * w + sx) * 4;
                        for c in 0..4 {
                            sum[c] += u32::from(px[i + c]);
                        }
                        n += 1;
                    }
                }
            }
            let o = (y * nw + x) * 4;
            for c in 0..4 {
                out[o + c] = ((sum[c] + n / 2) / n) as u8;
            }
        }
    }
    Reduction {
        width: nw,
        height: nh,
        rgba: out,
    }
}

/// Clones the image and its animation; the clone shows the same frame as `self`.
impl Clone for DecodedImage {
    fn clone(&self) -> Self {
        let stored = OnceLock::new();
        if let Some(v) = self.stored.get() {
            let _ = stored.set(v.clone());
        }
        DecodedImage {
            width: self.width,
            height: self.height,
            rgba: self.rgba.clone(),
            orientation: self.orientation,
            stored,
            animation: self.animation.clone(),
            frame: AtomicU32::new(self.frame.load(Ordering::Relaxed)),
            vector: self.vector.clone(),
            reductions: Mutex::default(),
        }
    }
}

impl fmt::Debug for DecodedImage {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "DecodedImage({}x{})", self.width, self.height)
    }
}

/// Two images are equal when their upright pixels (of the first frame) and the recorded
/// orientation are equal; the cache of the stored pixels, the other animation frames and the
/// current frame do not take part.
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
            animation: None,
            frame: AtomicU32::new(0),
            vector: None,
            reductions: Mutex::default(),
        })
    }

    /// Makes this the image that `drawing` draws, in its natural size `natural`.
    pub fn with_drawing(mut self, drawing: Arc<dyn Drawing>, natural: NaturalSize) -> Self {
        self.vector = Some(Arc::new(drawing::Vector::new(drawing, natural)));
        self
    }

    /// The natural size in CSS px, for one image pixel to the px.
    pub fn natural_size(&self) -> NaturalSize {
        match &self.vector {
            Some(v) => v.natural,
            None => NaturalSize::of(self.width as f32, self.height as f32),
        }
    }

    /// Whether the image is a drawing (SVG), which [`Self::drawn_at`] draws at any size.
    pub fn is_drawing(&self) -> bool {
        self.vector.is_some()
    }

    /// The file of a drawing, which other drawings can take parts of (`<use>`).
    pub fn drawing_source(&self) -> Option<&Arc<[u8]>> {
        self.vector.as_ref()?.source()
    }

    /// The image for a box of `size` CSS px that is `pixels` device pixels: a drawing is
    /// rasterized for it (or was before) and fills it, with `preserveAspectRatio` where the
    /// proportions differ. The size of the raster is `pixels` rounded up, or less when that is
    /// too much. `None` for any other image and for a size without an area.
    pub fn drawn_at(&self, size: (f32, f32), pixels: (f32, f32)) -> Option<Arc<DecodedImage>> {
        self.vector.as_ref()?.at(size, pixels)
    }

    pub fn width(&self) -> u32 {
        self.width
    }
    pub fn height(&self) -> u32 {
        self.height
    }
    /// The premultiplied RGBA8 pixels of the first frame, upright (the EXIF orientation
    /// applied): the only frame of a still image, the first frame of an animated one (what CSS
    /// Shapes 1 §4 uses for a shape image, whatever frame is showing).
    pub fn first_frame_rgba(&self) -> &[u8] {
        &self.rgba
    }
    /// The premultiplied RGBA8 pixels of the frame shown now, upright (the EXIF orientation
    /// applied): the only frame of a still image, the current frame of an animated one.
    pub fn rgba(&self) -> &[u8] {
        match &self.animation {
            Some(a) => {
                let i = self.current_frame() as usize;
                if i == 0 { &self.rgba } else { &a.frames[i - 1] }
            }
            None => &self.rgba,
        }
    }
    /// The image halved `level` times ([`halve`]), for a picture that is shown much smaller than
    /// it is. It is kept, so that not every repaint goes through all the pixels again: together
    /// the reductions take at most a twelfth of the image. `None` for an animated image and for
    /// a level under 2, which would take more.
    pub fn reduction(&self, level: u32) -> Option<Arc<Reduction>> {
        let index = level.checked_sub(2)? as usize;
        if self.animation.is_some() {
            return None;
        }
        let mut kept = self
            .reductions
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        while kept.len() <= index {
            let next = match kept.last() {
                Some(r) => halve(r.width, r.height, &r.rgba),
                None => {
                    let half = halve(self.width as usize, self.height as usize, &self.rgba);
                    halve(half.width, half.height, &half.rgba)
                }
            };
            kept.push(Arc::new(next));
        }
        Some(Arc::clone(&kept[index]))
    }
    /// Frames of the image: 1 for a still image, every frame of an animated GIF otherwise
    /// (never more than [`MAX_ANIMATION_FRAMES`]).
    pub fn frame_count(&self) -> u32 {
        self.animation
            .as_ref()
            .map_or(1, |a| (a.frames.len() + 1) as u32)
    }
    /// Whether the image has more than one frame.
    pub fn is_animated(&self) -> bool {
        self.frame_count() > 1
    }
    /// The index of the frame shown now (0 for a still image).
    pub fn current_frame(&self) -> u32 {
        if self.animation.is_none() {
            return 0;
        }
        self.frame
            .load(Ordering::Relaxed)
            .min(self.frame_count() - 1)
    }
    /// Shows frame `index` (clamped to the frames the image has) and returns whether the shown
    /// frame changed. Takes `&self`: the decoded image is shared (`Arc`) by every display item
    /// that paints it, so a frame change shows everywhere the image is drawn, without building
    /// a new image.
    pub fn set_current_frame(&self, index: u32) -> bool {
        if self.animation.is_none() {
            return false;
        }
        let i = index.min(self.frame_count() - 1);
        self.frame.swap(i, Ordering::Relaxed) != i
    }
    /// How long frame `index` stays on screen; `None` for a still image or an index out of
    /// range. A GIF delay under 20 ms is 10 ms.
    pub fn frame_delay(&self, index: u32) -> Option<Duration> {
        self.animation.as_ref()?.delays.get(index as usize).copied()
    }
    /// How often the animation plays: [`LoopCount::Times(1)`] for a still image.
    pub fn loop_count(&self) -> LoopCount {
        match &self.animation {
            Some(a) => a.loops,
            None => LoopCount::Times(1),
        }
    }
    /// The frame of an animated image at `elapsed` since its animation started, and the time
    /// from `elapsed` until the frame changes (or `None` when a finite animation has played
    /// all its loops and rests on its last frame). `None` for a still image.
    ///
    /// [`LoopCount::Times(n)`] plays the frames `n` times in total; [`LoopCount::Forever`]
    /// wraps around every cycle. The delays are at least 10 ms, so a cycle is never zero.
    pub fn animation_frame_at(&self, elapsed: Duration) -> Option<(u32, Option<Duration>)> {
        let a = self.animation.as_ref()?;
        let count = a.frames.len() + 1;
        if count < 2 || a.delays.len() != count {
            return None;
        }
        let cycle = a
            .delays
            .iter()
            .fold(Duration::ZERO, |acc, d| acc.saturating_add(*d));
        if cycle.is_zero() {
            return Some(((count - 1) as u32, None));
        }
        if let LoopCount::Times(n) = a.loops {
            let total = cycle.saturating_mul(n.max(1));
            if elapsed >= total {
                return Some(((count - 1) as u32, None));
            }
        }
        // Position in one play of the frames.
        let nanos = elapsed.as_nanos() % cycle.as_nanos();
        let t = Duration::new(
            (nanos / 1_000_000_000) as u64,
            (nanos % 1_000_000_000) as u32,
        );
        let mut at = Duration::ZERO;
        for (i, d) in a.delays.iter().enumerate() {
            let end = at.saturating_add(*d);
            if t < end {
                return Some((i as u32, Some(end - t)));
            }
            at = end;
        }
        Some(((count - 1) as u32, None))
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
    /// Memory the pixels take, bytes (what counts against a per-page decoded-image budget):
    /// every frame of an animated image.
    pub fn byte_len(&self) -> u64 {
        let extra: u64 = self
            .animation
            .as_ref()
            .map_or(0, |a| a.frames.iter().map(|f| f.len() as u64).sum());
        self.rgba.len() as u64 + extra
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
    /// Not BMP, PNG, JPEG, GIF, WebP or AVIF.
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
    if avif::is_avif(bytes) {
        return avif::probe(bytes, limits);
    }
    open(bytes, limits).map(|o| o.size)
}

/// Premultiplies straight RGBA8 pixels in place (rounded), as tiny-skia expects.
fn premultiply(rgba: &mut [u8]) {
    for px in rgba.chunks_exact_mut(4) {
        let a = u32::from(px[3]);
        if a != 255 {
            for c in &mut px[..3] {
                *c = ((u32::from(*c) * a + 127) / 255) as u8;
            }
        }
    }
}

/// Decodes `bytes` (BMP, PNG, JPEG, GIF, WebP or AVIF) to a premultiplied RGBA8 image, within
/// `limits`. An animated GIF gives every frame within the budget: at most [`MAX_ANIMATION_FRAMES`]
/// frames and at most [`ImageLimits::max_pixels`] pixels over all frames together; a GIF over
/// that budget is its first frame only. Never panics.
pub fn decode(bytes: &[u8], limits: &ImageLimits) -> Result<DecodedImage, ImageError> {
    if bytes.starts_with(b"BM") {
        return bmp::Bitmap::parse(bytes, limits)?.decode();
    }
    if avif::is_avif(bytes) {
        return avif::decode(bytes, limits);
    }
    if matches!(image::guess_format(bytes), Ok(ImageFormat::Gif)) {
        return decode_gif(bytes, limits);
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
    premultiply(&mut rgba);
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
        animation: None,
        frame: AtomicU32::new(0),
        vector: None,
        reductions: Mutex::default(),
    })
}

/// Skips the data sub-blocks of a GIF block starting at `i`; returns the index after the
/// terminating zero-length block. Every step is bounds-checked, so a truncated file ends in
/// `None`.
fn skip_gif_sub_blocks(bytes: &[u8], mut i: usize) -> Option<usize> {
    loop {
        let len = usize::from(*bytes.get(i)?);
        i = i.checked_add(1)?;
        if len == 0 {
            return Some(i);
        }
        i = i.checked_add(len)?;
        if i > bytes.len() {
            return None;
        }
    }
}

/// Walks the GIF blocks and returns the loop count of the first NETSCAPE2.0 application
/// extension: `Some(0)` loops forever, `Some(n)` repeats `n` times after the first play;
/// `None` when the file has no such block (it plays once). Only headers and sub-block lengths
/// are read and every step is bounds-checked; the walk is linear in the encoded bytes and
/// stops at the trailer, a truncated block or a block that does not start a valid stream.
fn gif_loop_extension(bytes: &[u8]) -> Option<u16> {
    let mut i: usize = 13;
    let packed = *bytes.get(10)?;
    if packed & 0x80 != 0 {
        i = i.checked_add(3usize << ((packed & 7) + 1))?;
    }
    loop {
        match *bytes.get(i)? {
            // Extension: label, then data sub-blocks.
            0x21 => {
                let label = *bytes.get(i + 1)?;
                i = i.checked_add(2)?;
                if label == 0xFF {
                    let name_len = usize::from(*bytes.get(i)?);
                    let name_end = i.checked_add(1 + name_len)?;
                    let name = bytes.get(i + 1..name_end)?;
                    let mut j = name_end;
                    if name == b"NETSCAPE2.0" {
                        while let Some(&len) = bytes.get(j) {
                            if len == 0 {
                                break;
                            }
                            let end = j.checked_add(1 + usize::from(len))?;
                            let data = bytes.get(j + 1..end)?;
                            if len == 3 && data[0] == 1 {
                                return Some(u16::from_le_bytes([data[1], data[2]]));
                            }
                            j = end;
                        }
                    }
                }
                i = skip_gif_sub_blocks(bytes, i)?;
            }
            // Image descriptor (9 bytes, optional local colour table), LZW minimum code size,
            // then the pixel data sub-blocks.
            0x2C => {
                let packed = *bytes.get(i + 9)?;
                i = i.checked_add(10)?;
                if packed & 0x80 != 0 {
                    i = i.checked_add(3usize << ((packed & 7) + 1))?;
                }
                i = i.checked_add(1)?;
                i = skip_gif_sub_blocks(bytes, i)?;
            }
            // The trailer, or a block that does not start a valid stream.
            _ => return None,
        }
    }
}

/// The GIF with a global colour table, a black one if it has none: as in browsers the pixels of a
/// frame without any colour table are black (the decoder refuses it), or transparent. A much used
/// spacer image, one transparent pixel, is like that.
fn with_color_table(bytes: &[u8]) -> Cow<'_, [u8]> {
    // The header, the size of the screen, and the flags: a table, and the size of it.
    match bytes.split_at_checked(13) {
        Some((screen, rest)) if screen[10] & 0x80 == 0 => {
            let mut out = Vec::with_capacity(bytes.len() + 768);
            out.extend_from_slice(screen);
            out[10] |= 0x87;
            out.resize(13 + 768, 0);
            out.extend_from_slice(rest);
            Cow::Owned(out)
        }
        _ => Cow::Borrowed(bytes),
    }
}

/// Decodes a GIF to its first frame and, within the budget, its other frames. The decoder
/// composites every frame over the screen left by the disposal method of the frame before it
/// (the background of a `restore to background` frame stays transparent: browsers' opaque
/// background colour is not applied). A frame with a delay under 20 ms gets 10 ms. Once the
/// frame count or the total pixel budget (one [`ImageLimits::max_pixels`] over all frames' full
/// screens) is passed, the extra frames are dropped and the result is the first frame only. A
/// corrupt or truncated frame after the first keeps the frames decoded before it.
fn decode_gif(bytes: &[u8], limits: &ImageLimits) -> Result<DecodedImage, ImageError> {
    if bytes.len() as u64 > limits.max_encoded_bytes {
        return Err(ImageError::EncodedTooLarge {
            limit: limits.max_encoded_bytes,
        });
    }
    let with_colors = with_color_table(bytes);
    let mut decoder = image::codecs::gif::GifDecoder::new(Cursor::new(&*with_colors))
        .map_err(|e| map_error(e, bytes))?;
    let mut l = Limits::default();
    l.max_image_width = Some(limits.max_side);
    l.max_image_height = Some(limits.max_side);
    l.max_alloc = Some(limits.max_alloc);
    ImageDecoder::set_limits(&mut decoder, l).map_err(|e| map_error(e, bytes))?;
    let (w, h) = ImageDecoder::dimensions(&decoder);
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
    // The `image` decoder folds "no loop block" and wire count 0 into the same `Infinite`, so
    // the GIF blocks are walked for the wire count: 1..=65535 repeats after the first play
    // (`Times(n + 1)`), 0 loops forever, and no block plays once (`Times(1)`).
    let loops = match gif_loop_extension(bytes) {
        None => LoopCount::Times(1),
        Some(0) => LoopCount::Forever,
        Some(n) => LoopCount::Times(u32::from(n) + 1),
    };
    let per_frame = u64::from(w) * u64::from(h);
    let mut first: Option<Vec<u8>> = None;
    let mut frames: Vec<Vec<u8>> = Vec::new();
    let mut delays: Vec<Duration> = Vec::new();
    let mut seen: u32 = 0;
    let mut cut = false;
    let iterator = decoder.into_frames();
    for next in iterator {
        let frame = match next {
            Ok(f) => f,
            Err(e) => {
                if first.is_none() {
                    return Err(map_error(e, bytes));
                }
                break;
            }
        };
        seen = seen.saturating_add(1);
        let buf = frame.buffer();
        if buf.dimensions() != (w, h) {
            cut = true;
            break;
        }
        // The budget counts every frame's full screen, whether or not the file stores only
        // the changed rectangle.
        if seen > MAX_ANIMATION_FRAMES
            || u64::from(seen).saturating_mul(per_frame) > limits.max_pixels
        {
            cut = true;
            break;
        }
        let (num, den) = frame.delay().numer_denom_ms();
        let ms = u64::from(num) / u64::from(den.max(1));
        let delay = if ms < SHORT_DELAY_LIMIT_MS {
            Duration::from_millis(MIN_ANIMATION_DELAY_MS)
        } else {
            Duration::from_millis(ms)
        };
        let mut rgba = buf.as_raw().clone();
        premultiply(&mut rgba);
        if first.is_none() {
            first = Some(rgba);
        } else {
            frames.push(rgba);
        }
        delays.push(delay);
    }
    let first = first.ok_or(ImageError::Empty)?;
    if cut {
        frames.clear();
        delays.clear();
    }
    let mut out = DecodedImage::with_pixels(w, h, first, Orientation::NoTransforms)
        .ok_or(ImageError::Empty)?;
    if !frames.is_empty() {
        out.animation = Some(Arc::new(Animation {
            frames,
            delays,
            loops,
        }));
    }
    Ok(out)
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
