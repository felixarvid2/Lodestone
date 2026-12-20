//! A page as the compositor sees it: a display list, its layers and the tiles they are cut into.
//!
//! Tiles are rasterized on the CPU with `lode-paint` (tiny-skia stays the one rasterizer, D13),
//! premultiplied, and uploaded once; the GPU only places them. A [`Scene`] is immutable and
//! `Send + Sync`, so the main thread can rasterize tiles for it while the compositor thread
//! composites the tiles it already has.

use crate::plan::{self, Layer, LayerKind, Mode, Plan};
use lode_paint::{DisplayIndex, DisplayList, Image, RasterScope};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

/// The side of a document tile in device pixels.
pub const TILE_SIZE: u32 = 256;

/// The largest viewport side the compositor paints (the rasterizer's own limit, less the
/// margin painted around it).
pub const MAX_VIEWPORT: u32 = 16384 - 2 * RASTER_MARGIN;

/// Device pixels painted around every tile and viewport layer and then dropped (see
/// [`Scene::reference_frame`]).
pub const RASTER_MARGIN: u32 = 16;

/// A tile of one layer. For a [`LayerKind::Document`] layer `col` and `row` count
/// [`TILE_SIZE`] steps from the document origin in device pixels; for a
/// [`LayerKind::Viewport`] layer they count them from the viewport's top-left.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct TileKey {
    /// The layer, an index into [`Plan::layers`].
    pub layer: u16,
    /// The tile column.
    pub col: i32,
    /// The tile row.
    pub row: i32,
}

/// The part of the page shown: its size and scroll offset, in device pixels.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Viewport {
    /// Width in device pixels (clamped to `1..=MAX_VIEWPORT` where used).
    pub width: u32,
    /// Height in device pixels (clamped to `1..=MAX_VIEWPORT` where used).
    pub height: u32,
    /// Horizontal scroll offset in device pixels.
    pub scroll_x: i32,
    /// Vertical scroll offset in device pixels.
    pub scroll_y: i32,
}

impl Viewport {
    pub(crate) fn clamped(self) -> Viewport {
        Viewport {
            width: self.width.clamp(1, MAX_VIEWPORT),
            height: self.height.clamp(1, MAX_VIEWPORT),
            ..self
        }
    }
}

/// A rasterized tile, ready to upload.
#[derive(Debug)]
pub struct RasteredTile {
    /// The scene it was painted for ([`Scene::generation`]).
    pub generation: u64,
    /// Which tile it is.
    pub key: TileKey,
    /// For a viewport layer, the viewport size it was painted for.
    pub viewport: Option<(u32, u32)>,
    /// Premultiplied RGBA, [`TILE_SIZE`] square (a viewport tile at the right or bottom edge
    /// is smaller).
    pub image: Image,
}

static GENERATION: AtomicU64 = AtomicU64::new(1);

/// One display list, planned into layers, at one device scale.
#[derive(Debug)]
pub struct Scene {
    list: Arc<DisplayList>,
    index: DisplayIndex,
    scale: f32,
    plan: Plan,
    /// The scroll offset (device px) a main-thread plan is painted for.
    painted_scroll: (i32, i32),
    generation: u64,
}

impl Scene {
    /// Plans `list` for `scale` device pixels per CSS px. `scroll_dependent` says the list
    /// was built for one scroll offset (sticky boxes), `scroll` is that offset in device
    /// pixels: a scene that must be painted on the main thread shows the page at it.
    pub fn new(
        list: Arc<DisplayList>,
        scale: f32,
        scroll_dependent: bool,
        scroll: (i32, i32),
    ) -> Scene {
        let scale = if scale.is_finite() && scale > 0.0 {
            scale
        } else {
            1.0
        };
        let index = DisplayIndex::build(&list);
        let plan = plan::plan(&list, scroll_dependent);
        Scene {
            list,
            index,
            scale,
            plan,
            painted_scroll: scroll,
            generation: GENERATION.fetch_add(1, Ordering::Relaxed),
        }
    }

    /// The layers.
    pub fn plan(&self) -> &Plan {
        &self.plan
    }

    /// Whether the compositor can scroll this scene by itself.
    pub fn threaded(&self) -> bool {
        self.plan.mode == Mode::Threaded
    }

    /// The scroll offset a main-thread scene was painted for (device px).
    pub fn painted_scroll(&self) -> (i32, i32) {
        self.painted_scroll
    }

    /// A number no other scene in this process has: tiles of an older scene are never shown.
    pub fn generation(&self) -> u64 {
        self.generation
    }

    /// Device pixels per CSS px.
    pub fn scale(&self) -> f32 {
        self.scale
    }

    /// The display list.
    pub fn list(&self) -> &DisplayList {
        &self.list
    }

    /// Whether this scene still shows `list` at `scale` scrolled to `scroll` (device px): the
    /// same list (not an equal one), and for a main-thread scene the same offset. An embedder
    /// keeps the scene, and its tiles, while this holds.
    pub fn shows(&self, list: &Arc<DisplayList>, scale: f32, scroll: (i32, i32)) -> bool {
        Arc::ptr_eq(&self.list, list)
            && self.scale == scale
            && (self.threaded() || self.painted_scroll == scroll)
    }

    /// The colour shown where a tile is still missing: the page background over white, as the
    /// bottom layer paints it. Straight RGBA.
    pub fn checkerboard(&self) -> [u8; 4] {
        let bg = self.list.background;
        let a = bg.a as u32;
        let over = |c: u8| ((c as u32 * a + 255 * (255 - a) + 127) / 255) as u8;
        [over(bg.r), over(bg.g), over(bg.b), 255]
    }

    /// The tiles of every layer that the viewport shows, grown by `margin` device pixels on
    /// each side for document layers (what scrolling a little will show), bottom layer first.
    pub fn tiles_for(&self, viewport: Viewport, margin: u32) -> Vec<TileKey> {
        let vp = viewport.clamped();
        let mut keys = Vec::new();
        for (i, layer) in self.plan.layers.iter().enumerate() {
            let Ok(li) = u16::try_from(i) else { break };
            let (x0, y0, x1, y1) = match layer.kind {
                LayerKind::Document => {
                    let m = margin.min(MAX_VIEWPORT) as i64;
                    (
                        vp.scroll_x as i64 - m,
                        vp.scroll_y as i64 - m,
                        vp.scroll_x as i64 + vp.width as i64 + m,
                        vp.scroll_y as i64 + vp.height as i64 + m,
                    )
                }
                LayerKind::Viewport => (0, 0, vp.width as i64, vp.height as i64),
            };
            let t = TILE_SIZE as i64;
            let (c0, r0) = (x0.div_euclid(t), y0.div_euclid(t));
            let (c1, r1) = ((x1 - 1).div_euclid(t), (y1 - 1).div_euclid(t));
            for row in r0..=r1 {
                for col in c0..=c1 {
                    keys.push(TileKey {
                        layer: li,
                        col: col.clamp(i32::MIN as i64, i32::MAX as i64) as i32,
                        row: row.clamp(i32::MIN as i64, i32::MAX as i64) as i32,
                    });
                }
            }
        }
        keys
    }

    /// Rasterizes the `w` x `h` device-pixel region at (`x0`, `y0`) (device px of the space
    /// the layer is painted in) with [`RASTER_MARGIN`] pixels more on every side, and keeps the
    /// middle. tiny-skia's anti-aliasing covers a path a little differently in the pixel rows
    /// next to the surface edge it is cut at; with the margin no shown pixel is next to a cut,
    /// so tiles meet without seams and a frame does not depend on where the tiles fall.
    fn raster_region(
        &self,
        fonts: &lode_text::FontContext,
        scope: &RasterScope,
        x0: i64,
        y0: i64,
        w: u32,
        h: u32,
    ) -> Image {
        let m = RASTER_MARGIN;
        let scroll = lode_layout::Point {
            x: (x0 - m as i64) as f32 / self.scale,
            y: (y0 - m as i64) as f32 / self.scale,
        };
        // The viewport starts `m` pixels into the surface: fixed content is placed there.
        let scope = RasterScope {
            canvas_offset: lode_layout::Point {
                x: -(m as f32) / self.scale,
                y: -(m as f32) / self.scale,
            },
            ..scope.clone()
        };
        let full = lode_paint::rasterize_layer(
            &self.list,
            Some(&self.index),
            fonts,
            w + 2 * m,
            h + 2 * m,
            self.scale,
            scroll,
            &scope,
        );
        crop(&full, m as i64, m as i64, w, h).unwrap_or(full)
    }

    /// The whole frame for `viewport` painted in one piece, the way its tiles are (with the
    /// margin), straight RGBA: what a composite of this scene should show. For tests and for
    /// checking a GPU against the CPU.
    pub fn reference_frame(&self, fonts: &lode_text::FontContext, viewport: Viewport) -> Image {
        let vp = viewport.clamped();
        let (sx, sy) = match self.plan.mode {
            Mode::Threaded => (vp.scroll_x, vp.scroll_y),
            Mode::MainThread(_) => self.painted_scroll,
        };
        self.raster_region(
            fonts,
            &RasterScope::FRAME,
            sx as i64,
            sy as i64,
            vp.width,
            vp.height,
        )
    }

    fn scope(layer: &Layer) -> RasterScope {
        RasterScope {
            items: layer.items.clone(),
            background: layer.background,
            premultiplied: true,
            canvas_offset: lode_layout::Point { x: 0.0, y: 0.0 },
        }
    }

    /// Rasterizes the given tiles. A viewport layer is painted once for all its tiles in
    /// `keys` and cut up; keys of layers the scene does not have are skipped.
    pub fn raster(
        &self,
        fonts: &lode_text::FontContext,
        keys: &[TileKey],
        viewport: Viewport,
    ) -> Vec<RasteredTile> {
        let vp = viewport.clamped();
        let mut out = Vec::with_capacity(keys.len());
        let mut viewport_layers: Vec<(u16, Vec<TileKey>)> = Vec::new();
        for &key in keys {
            let Some(layer) = self.plan.layers.get(key.layer as usize) else {
                continue;
            };
            match layer.kind {
                LayerKind::Document => {
                    let t = TILE_SIZE as i64;
                    let image = self.raster_region(
                        fonts,
                        &Self::scope(layer),
                        key.col as i64 * t,
                        key.row as i64 * t,
                        TILE_SIZE,
                        TILE_SIZE,
                    );
                    out.push(RasteredTile {
                        generation: self.generation,
                        key,
                        viewport: None,
                        image,
                    });
                }
                LayerKind::Viewport => {
                    match viewport_layers.iter_mut().find(|(l, _)| *l == key.layer) {
                        Some((_, ks)) => ks.push(key),
                        None => viewport_layers.push((key.layer, vec![key])),
                    }
                }
            }
        }
        for (li, ks) in viewport_layers {
            let layer = &self.plan.layers[li as usize];
            // A fixed layer is painted at scroll (0, 0): its items are in viewport coordinates.
            // The single layer of a main-thread scene is painted at the scene's scroll offset.
            let (sx, sy) = match self.plan.mode {
                Mode::Threaded => (0, 0),
                Mode::MainThread(_) => self.painted_scroll,
            };
            let full = self.raster_region(
                fonts,
                &Self::scope(layer),
                sx as i64,
                sy as i64,
                vp.width,
                vp.height,
            );
            for key in ks {
                if let Some(image) = cut(&full, key) {
                    out.push(RasteredTile {
                        generation: self.generation,
                        key,
                        viewport: Some((vp.width, vp.height)),
                        image,
                    });
                }
            }
        }
        out
    }
}

/// The part of `full` under the viewport tile `key`, or `None` when it lies outside.
fn cut(full: &Image, key: TileKey) -> Option<Image> {
    let t = TILE_SIZE as i64;
    crop(
        full,
        key.col as i64 * t,
        key.row as i64 * t,
        TILE_SIZE,
        TILE_SIZE,
    )
}

/// The `w` x `h` part of `full` at (`x0`, `y0`), cut short at its right and bottom edges, or
/// `None` when it starts outside.
fn crop(full: &Image, x0: i64, y0: i64, w: u32, h: u32) -> Option<Image> {
    if x0 < 0 || y0 < 0 || x0 >= full.width as i64 || y0 >= full.height as i64 {
        return None;
    }
    let (x0, y0) = (x0 as usize, y0 as usize);
    let w = (w as usize).min(full.width as usize - x0);
    let h = (h as usize).min(full.height as usize - y0);
    let stride = full.width as usize * 4;
    let mut rgba = Vec::with_capacity(w * h * 4);
    for y in y0..y0 + h {
        let start = y * stride + x0 * 4;
        rgba.extend_from_slice(full.rgba.get(start..start + w * 4)?);
    }
    Some(Image {
        width: w as u32,
        height: h as u32,
        rgba,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn scene(items: Vec<lode_paint::DisplayItem>) -> Scene {
        Scene::new(
            Arc::new(DisplayList {
                background: lode_css::Color::WHITE,
                items,
            }),
            1.0,
            false,
            (0, 0),
        )
    }

    #[test]
    fn scenes_are_send_and_sync() {
        fn check<T: Send + Sync>() {}
        check::<Scene>();
        check::<RasteredTile>();
    }

    #[test]
    fn visible_tiles_cover_the_viewport_and_the_margin() {
        let s = scene(Vec::new());
        let vp = Viewport {
            width: 300,
            height: 200,
            scroll_x: 0,
            scroll_y: 300,
        };
        let keys = s.tiles_for(vp, 0);
        let rows: Vec<_> = keys.iter().map(|k| (k.col, k.row)).collect();
        // Rows 300..500 lie in tile row 1; columns 0..300 in tile columns 0 and 1.
        assert_eq!(rows, vec![(0, 1), (1, 1)]);
        let more = s.tiles_for(vp, 100);
        assert!(more.contains(&TileKey {
            layer: 0,
            col: -1,
            row: 0
        }));
        assert_eq!(more.len(), 3 * 3);
    }

    #[test]
    fn generations_differ() {
        assert_ne!(
            scene(Vec::new()).generation(),
            scene(Vec::new()).generation()
        );
    }

    #[test]
    fn a_huge_scroll_offset_does_not_overflow() {
        let s = scene(Vec::new());
        let vp = Viewport {
            width: 16384,
            height: 16384,
            scroll_x: i32::MAX,
            scroll_y: i32::MIN,
        };
        let keys = s.tiles_for(vp, 16384);
        assert!(!keys.is_empty());
    }

    #[test]
    fn the_checkerboard_is_the_background_over_white() {
        let mut s = scene(Vec::new());
        assert_eq!(s.checkerboard(), [255, 255, 255, 255]);
        s.list = Arc::new(DisplayList {
            background: lode_css::Color {
                r: 0,
                g: 0,
                b: 0,
                a: 255,
            },
            items: Vec::new(),
        });
        assert_eq!(s.checkerboard(), [0, 0, 0, 255]);
    }
}
