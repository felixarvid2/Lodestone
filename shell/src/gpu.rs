//! `--gpu`: the window shows the page through the wgpu compositor (`lode-gpu`).
//!
//! Each redraw takes the view's paint snapshot. While the display list is the same one (a
//! scroll of a page without sticky boxes or scrollbars changes only the offset), the scene and
//! its uploaded tiles are kept and the frame only moves them; tiles that scroll into view, plus
//! a tile's margin around the viewport, are rasterized on this thread before the frame is drawn.

use std::sync::Arc;

use lode_gpu::{
    Compositor, CompositorStats, GpuContext, GpuError, GpuOptions, Presented, Scene, TILE_SIZE,
    Viewport, WindowSurface,
};
use lodestone::PaintSnapshot;
use winit::window::Window;

/// Device pixels of tiles rasterized around the viewport, so a short scroll finds them ready.
const PREFETCH: u32 = TILE_SIZE;

pub struct GpuPresenter {
    compositor: Compositor,
    surface: WindowSurface,
}

impl GpuPresenter {
    /// Opens the GPU for `window`: the low-power adapter, else a software one.
    pub fn new(window: Arc<Window>) -> Result<GpuPresenter, GpuError> {
        let (gpu, surface) = GpuContext::for_window(GpuOptions::default(), window)?;
        let compositor = Compositor::new(Arc::new(gpu))?;
        Ok(GpuPresenter {
            compositor,
            surface,
        })
    }

    /// The adapter, for the `--events` log.
    pub fn describe(&self) -> String {
        let a = self.compositor.gpu().adapter();
        format!(
            "{} ({}, {:?}), {:?}",
            a.name,
            a.backend,
            a.kind,
            self.surface.format()
        )
    }

    pub fn stats(&self) -> CompositorStats {
        self.compositor.stats()
    }

    pub fn resize(&mut self, width: u32, height: u32) {
        self.surface.resize(&self.compositor, width, height);
    }

    /// Shows `snapshot` (white without one), rasterizing only the tiles the compositor lacks.
    pub fn present(&mut self, snapshot: Option<PaintSnapshot>) -> Result<Presented, GpuError> {
        let (width, height) = self.surface.size();
        let Some(s) = snapshot else {
            self.compositor.clear_scene();
            return self.surface.present(
                &mut self.compositor,
                Viewport {
                    width,
                    height,
                    scroll_x: 0,
                    scroll_y: 0,
                },
            );
        };
        let scroll = device_scroll(&s);
        let vp = Viewport {
            width,
            height,
            scroll_x: scroll.0,
            scroll_y: scroll.1,
        };
        let keep = self
            .compositor
            .scene()
            .is_some_and(|scene| scene.shows(&s.list, s.scale, scroll));
        if !keep {
            let scene = Scene::new(s.list.clone(), s.scale, s.scroll_dependent, scroll);
            self.compositor.set_scene(Arc::new(scene));
        }
        let keys = self.compositor.needed_tiles(vp, PREFETCH);
        if !keys.is_empty()
            && let Some(scene) = self.compositor.scene().cloned()
        {
            let tiles = scene.raster(&s.fonts, &keys, vp);
            self.compositor.upload(tiles)?;
        }
        self.surface.present(&mut self.compositor, vp)
    }
}

/// The snapshot's scroll offset in whole device pixels: the compositor moves tiles by whole
/// pixels.
fn device_scroll(s: &PaintSnapshot) -> (i32, i32) {
    (
        (s.scroll_x * s.scale).round() as i32,
        (s.scroll_y * s.scale).round() as i32,
    )
}
