//! Embedded colour bitmap glyphs (CBDT, sbix): decoding, a bounded cache and drawing.
//!
//! The PNG data comes from fonts that may be hostile: decoded images are bounded, and a glyph
//! that does not decode draws nothing.

use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;

use lode_image::{ImageLimits, decode};
use lode_text::{FontContext, FontId, GlyphBitmap};
use tiny_skia::{FilterQuality, Paint, Pattern, Pixmap, SpreadMode, Transform};

/// Limits of one decoded glyph.
const LIMITS: ImageLimits = ImageLimits {
    max_encoded_bytes: 1 << 20,
    max_side: 512,
    max_pixels: 512 * 512,
    max_alloc: 8 << 20,
};
/// Most glyphs the cache holds.
const MAX_ENTRIES: usize = 256;
/// Most pixel bytes the cache holds.
const MAX_BYTES: usize = 8 << 20;

/// A decoded glyph image and its successive halvings, so that a large strike drawn small does
/// not alias. `None` for data that does not decode.
type Mips = Option<Rc<Vec<Pixmap>>>;

#[derive(Default)]
struct Cache {
    /// By (face, glyph, strike ppem): the image and when it was last used.
    entries: HashMap<(u64, u16, u32), (Mips, u64)>,
    bytes: usize,
    clock: u64,
}

thread_local! {
    static CACHE: RefCell<Cache> = RefCell::default();
}

fn size_of(mips: &Mips) -> usize {
    mips.as_ref()
        .map_or(0, |m| m.iter().map(|p| p.data().len()).sum())
}

impl Cache {
    fn get(&mut self, key: (u64, u16, u32), png: &[u8]) -> Mips {
        self.clock += 1;
        if let Some(entry) = self.entries.get_mut(&key) {
            entry.1 = self.clock;
            return entry.0.clone();
        }
        let mips = build(png);
        let bytes = size_of(&mips);
        while self.entries.len() >= MAX_ENTRIES || self.bytes + bytes > MAX_BYTES {
            let Some(oldest) = self.entries.iter().min_by_key(|e| e.1.1).map(|e| *e.0) else {
                break;
            };
            if let Some((old, _)) = self.entries.remove(&oldest) {
                self.bytes -= size_of(&old);
            }
        }
        self.bytes += bytes;
        self.entries.insert(key, (mips.clone(), self.clock));
        mips
    }
}

fn build(png: &[u8]) -> Mips {
    if !png.starts_with(b"\x89PNG\r\n\x1a\n") {
        return None;
    }
    let image = decode(png, &LIMITS).ok()?;
    let mut base = Pixmap::new(image.width(), image.height())?;
    if base.data().len() != image.rgba().len() {
        return None;
    }
    base.data_mut().copy_from_slice(image.rgba());
    let mut mips = vec![base];
    while let Some(next) = mips.last().and_then(halve) {
        mips.push(next);
    }
    Some(Rc::new(mips))
}

/// Half the size, each pixel the mean of up to four (the pixels are premultiplied).
fn halve(source: &Pixmap) -> Option<Pixmap> {
    let (w, h) = (source.width() as usize, source.height() as usize);
    if w < 2 || h < 2 {
        return None;
    }
    let (nw, nh) = (w.div_ceil(2), h.div_ceil(2));
    let mut out = Pixmap::new(nw as u32, nh as u32)?;
    let from = source.data();
    for (i, px) in out.data_mut().chunks_exact_mut(4).enumerate() {
        let (x, y) = (i % nw * 2, i / nw * 2);
        let (x1, y1) = ((x + 1).min(w - 1), (y + 1).min(h - 1));
        for (c, v) in px.iter_mut().enumerate() {
            let at = |x: usize, y: usize| u16::from(from[(y * w + x) * 4 + c]);
            *v = ((at(x, y) + at(x1, y) + at(x, y1) + at(x1, y1) + 2) / 4) as u8;
        }
    }
    Some(out)
}

/// One glyph to draw: `ts` maps px at the text size, origin on the baseline, to the target.
pub(crate) struct BitmapDraw {
    pub font: FontId,
    pub glyph: u16,
    pub size: f32,
    pub skew: f32,
    pub ts: Transform,
    pub opacity: f32,
}

impl BitmapDraw {
    /// Draws the glyph's colour bitmap onto `target`; false when the glyph has none (the
    /// caller then draws its outline).
    pub(crate) fn draw(&self, target: &mut Pixmap, fonts: &FontContext) -> bool {
        let ts = self.ts;
        // Device px per text px along the two axes.
        let (sx, sy) = (ts.sx.hypot(ts.ky), ts.kx.hypot(ts.sy));
        fonts
            .with_glyph_bitmap(self.font, self.glyph, self.size, sx.max(sy), |bitmap| {
                self.paint(target, bitmap, sx);
            })
            .is_some()
    }

    fn paint(&self, target: &mut Pixmap, bitmap: &GlyphBitmap<'_>, device_scale: f32) {
        let key = (bitmap.face, self.glyph, bitmap.ppem.to_bits());
        let Some(mips) = CACHE.with_borrow_mut(|c| c.get(key, bitmap.png)) else {
            return;
        };
        let Some(base) = mips.first() else {
            return;
        };
        let width = base.width() as f32 * bitmap.scale;
        let height = base.height() as f32 * bitmap.scale;
        let top = if bitmap.bottom_origin {
            bitmap.edge - height
        } else {
            bitmap.edge
        };
        let Some(rect) = tiny_skia::Rect::from_xywh(bitmap.left, top, width, height) else {
            return;
        };
        // The smallest level that still has a pixel for every device pixel.
        let level = mips
            .iter()
            .rev()
            .find(|m| m.width() as f32 >= width * device_scale)
            .unwrap_or(base);
        let paint = Paint {
            shader: Pattern::new(
                level.as_ref(),
                SpreadMode::Pad,
                FilterQuality::Bilinear,
                self.opacity.clamp(0.0, 1.0),
                Transform::from_row(
                    width / level.width() as f32,
                    0.0,
                    0.0,
                    height / level.height() as f32,
                    bitmap.left,
                    top,
                ),
            ),
            anti_alias: true,
            ..Paint::default()
        };
        let skew = if self.skew.is_finite() {
            self.skew
        } else {
            0.0
        };
        let ts = self
            .ts
            .pre_concat(Transform::from_row(1.0, 0.0, -skew, 1.0, 0.0, 0.0));
        target.fill_rect(rect, &paint, ts, None);
    }
}

/// Adds the alpha of `source` to the coverage in `mask` (source over), for text shadows.
pub(crate) fn add_alpha(mask: &mut [u8], source: &Pixmap) {
    for (m, px) in mask.iter_mut().zip(source.data().chunks_exact(4)) {
        let (a, b) = (u32::from(*m), u32::from(px[3]));
        *m = (a + b - (a * b + 127) / 255) as u8;
    }
}
