//! Present a bounded CPU snapshot without importing a remote display list,
//! shader, adapter or texture handle.
use crate::{Compositor, GpuError, MAX_VIEWPORT, RasteredTile, Scene, TILE_SIZE, Viewport};
use lode_paint::{DisplayList, Image};
use std::sync::Arc;

impl Compositor {
    /// Replace the viewport with one complete, straight-alpha RGBA frame.
    /// No damage history crosses this boundary, even at identical sizes.
    pub fn upload_bitmap(
        &mut self,
        width: u32,
        height: u32,
        rgba: &[u8],
    ) -> Result<Viewport, GpuError> {
        if !(1..=MAX_VIEWPORT).contains(&width)
            || !(1..=MAX_VIEWPORT).contains(&height)
            || width * height > 16 << 20
            || rgba.len() != (width * height * 4) as usize
        {
            return Err(GpuError::Validation("invalid viewport bitmap".into()));
        }
        let vp = Viewport {
            width,
            height,
            scroll_x: 0,
            scroll_y: 0,
        };
        let scene = Arc::new(Scene::new(
            Arc::new(DisplayList {
                background: lode_css::Color::WHITE,
                items: vec![],
            }),
            1.,
            true,
            (0, 0),
        ));
        self.clear_scene();
        self.set_scene(scene.clone());
        let mut tiles = Vec::new();
        for key in scene.tiles_for(vp, 0) {
            let (x, y) = (key.col as u32 * TILE_SIZE, key.row as u32 * TILE_SIZE);
            let (w, h) = (TILE_SIZE.min(width - x), TILE_SIZE.min(height - y));
            let mut data = Vec::with_capacity((4 * w * h) as usize);
            for row in y..y + h {
                let off = ((row * width + x) * 4) as usize;
                data.extend_from_slice(&rgba[off..off + 4 * w as usize]);
            }
            for px in data.chunks_exact_mut(4) {
                let a = px[3] as u16;
                if a < 255 {
                    for c in &mut px[..3] {
                        *c = ((*c as u16 * a + 127) / 255) as u8;
                    }
                }
            }
            tiles.push(RasteredTile {
                generation: scene.generation(),
                key,
                viewport: Some((width, height)),
                image: Image {
                    width: w,
                    height: h,
                    rgba: data,
                },
            });
        }
        self.upload(tiles)?;
        Ok(vp)
    }
}
