//! Present a bounded CPU snapshot without importing a remote display list,
//! shader, adapter or texture handle.
use crate::{Compositor, GpuError, MAX_VIEWPORT, Scene, Viewport};
use lode_paint::DisplayList;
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
        self.replace_bitmap(scene, vp, rgba)?;
        Ok(vp)
    }
}

/// Most window frames are opaque. Let wgpu copy those directly from the
/// original rows. For transparency, pack and premultiply at most one tile
/// at a time, keeping the rasterizer's rounding.
pub(crate) fn premultiplied<'a>(
    src: &'a [u8],
    width: u32,
    w: u32,
    h: u32,
    scratch: &'a mut Vec<u8>,
) -> (&'a [u8], u32) {
    let stride = width * 4;
    let rows = src
        .chunks(stride as usize)
        .take(h as usize)
        .map(|row| &row[..(4 * w) as usize]);
    if rows
        .clone()
        .all(|row| row.chunks_exact(4).fold(255, |a, p| a & p[3]) == 255)
    {
        return (src, stride);
    }
    scratch.clear();
    for row in rows {
        scratch.extend_from_slice(row);
    }
    for px in scratch.chunks_exact_mut(4) {
        let a = px[3] as u16;
        if a < 255 {
            for c in &mut px[..3] {
                *c = ((*c as u16 * a + 127) / 255) as u8;
            }
        }
    }
    (scratch, 4 * w)
}
