//! Embedded colour bitmap glyphs (CBDT/CBLC and sbix, PNG data).
//!
//! The tables come from fonts that may be hostile: `skrifa` does the bounds checking, and the
//! painter bounds the decoded size.

use crate::{FontContext, FontId};
use skrifa::GlyphSourceOrder;
use skrifa::raw::TableProvider;
use skrifa::raw::model::glyph::bitmap::{Origin, Pixels};
use std::sync::atomic::{AtomicU64, Ordering};

/// The largest compressed glyph bitmap that is used.
const MAX_BITMAP_BYTES: usize = 1 << 20;

/// One glyph's embedded PNG and where it goes at the size asked for.
#[derive(Debug)]
pub struct GlyphBitmap<'a> {
    /// The PNG file.
    pub png: &'a [u8],
    /// Pixels per em of the strike the PNG comes from.
    pub ppem: f32,
    /// Size px per PNG pixel.
    pub scale: f32,
    /// The left edge in px right of the glyph origin.
    pub left: f32,
    /// The top edge (`bottom_origin` false) or bottom edge (true) in px, y down from the
    /// baseline. CBDT places the top, sbix the bottom: the painter knows the decoded height.
    pub edge: f32,
    /// Whether [`Self::edge`] is the bottom of the image.
    pub bottom_origin: bool,
    /// Unique per parsed face: with the glyph and [`Self::ppem`], a cache key for the decoded
    /// image.
    pub face: u64,
}

pub(crate) fn next_face_serial() -> u64 {
    static NEXT: AtomicU64 = AtomicU64::new(0);
    NEXT.fetch_add(1, Ordering::Relaxed)
}

/// Whether the font has colour bitmaps or COLR v0 glyphs.
pub(crate) fn has_color_glyphs(font: &skrifa::Font) -> bool {
    !font
        .bitmap_strikes_with(GlyphSourceOrder::COLOR_BITMAPS)
        .is_empty()
        || font
            .tables()
            .colr()
            .is_ok_and(|colr| colr.num_base_glyph_records() > 0)
}

impl FontContext {
    /// Calls `f` with the colour bitmap of `glyph_id` for text at `size_px` CSS px drawn at
    /// `device_scale`: the smallest strike at or above the wanted pixel size, else the largest.
    /// `None` when the face has no PNG bitmap for the glyph.
    pub fn with_glyph_bitmap<R>(
        &self,
        font: FontId,
        glyph_id: u16,
        size_px: f32,
        device_scale: f32,
        f: impl FnOnce(&GlyphBitmap<'_>) -> R,
    ) -> Option<R> {
        let font = self.glyph_font(font);
        let face = self.face(font)?;
        if !face.is_color() {
            return None;
        }
        let size = self.adjusted_size(font, size_px);
        let wanted = size * device_scale;
        if !(wanted.is_finite() && wanted > 0.0) {
            return None;
        }
        let glyph = face
            .font
            .bitmap_strikes_with(GlyphSourceOrder::COLOR_BITMAPS)
            .select_bitmap(skrifa::GlyphId::new(u32::from(glyph_id)), Some(wanted))?;
        let Pixels::Png(png) = glyph.pixels() else {
            return None;
        };
        if png.len() > MAX_BITMAP_BYTES || glyph.ppem_x() == 0 || glyph.ppem_y() == 0 {
            return None;
        }
        let ppem = f32::from(glyph.ppem_y());
        let scale = size / ppem;
        let units = size / face.units_per_em;
        let bottom_origin = glyph.origin() == Origin::BottomLeft;
        let left = glyph.x_bearing() as f32 * units + glyph.inner_x_bearing() as f32 * scale;
        // Font bearings are y up.
        let edge = -(glyph.y_bearing() as f32 * units + glyph.inner_y_bearing() as f32 * scale);
        Some(f(&GlyphBitmap {
            png,
            ppem,
            scale,
            left,
            edge,
            bottom_origin,
            face: face.serial,
        }))
    }
}

impl FontContext {
    /// Whether [`Self::with_glyph_bitmap`] has a bitmap for the glyph at some size.
    pub fn has_glyph_bitmap(&self, font: FontId, glyph_id: u16) -> bool {
        self.with_glyph_bitmap(font, glyph_id, 16.0, 1.0, |_| ())
            .is_some()
    }
}

impl crate::Face {
    pub(crate) fn is_color(&self) -> bool {
        *self.color.get_or_init(|| has_color_glyphs(&self.font))
    }
}
