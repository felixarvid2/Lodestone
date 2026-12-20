//! Presenting composited frames in a window.

use crate::compositor::{is_srgb, supports_format};
use crate::{Compositor, Drawn, GpuError, Viewport};
use wgpu::TextureFormat;

/// What [`WindowSurface::present`] did.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Presented {
    /// A frame was shown; what it lacked is listed as for [`Compositor::draw_to`].
    Shown(Drawn),
    /// Nothing was shown (the window is hidden, or the swap chain timed out or was out of date
    /// and has been configured again): try again on the next redraw.
    Skipped,
}

/// A window's swap chain. `Send`: it can live on a compositor thread with the [`Compositor`].
pub struct WindowSurface {
    surface: wgpu::Surface<'static>,
    format: TextureFormat,
    alpha: wgpu::CompositeAlphaMode,
    size: (u32, u32),
    configured: bool,
}

impl std::fmt::Debug for WindowSurface {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("WindowSurface")
            .field("format", &self.format)
            .field("size", &self.size)
            .finish()
    }
}

/// The format to present in, from those the surface offers: plain 8-bit RGBA or BGRA if there
/// is one (the tiles hold sRGB values, which then go to the screen as they are), else their sRGB
/// variant (drawn with a shader that decodes the tiles first).
pub(crate) fn choose_format(offered: &[TextureFormat]) -> Option<TextureFormat> {
    let plain = offered
        .iter()
        .find(|f| supports_format(**f) && !is_srgb(**f));
    plain
        .or_else(|| offered.iter().find(|f| supports_format(**f)))
        .copied()
}

impl WindowSurface {
    pub(crate) fn new(
        surface: wgpu::Surface<'static>,
        adapter: &wgpu::Adapter,
    ) -> Result<WindowSurface, GpuError> {
        let caps = surface.get_capabilities(adapter);
        let format = choose_format(&caps.formats).ok_or_else(|| {
            GpuError::Surface(format!(
                "no 8-bit RGBA or BGRA format among {:?}",
                caps.formats
            ))
        })?;
        let alpha = if caps.alpha_modes.contains(&wgpu::CompositeAlphaMode::Opaque) {
            wgpu::CompositeAlphaMode::Opaque
        } else {
            caps.alpha_modes
                .first()
                .copied()
                .unwrap_or(wgpu::CompositeAlphaMode::Auto)
        };
        Ok(WindowSurface {
            surface,
            format,
            alpha,
            size: (0, 0),
            configured: false,
        })
    }

    /// The format frames are drawn in.
    pub fn format(&self) -> TextureFormat {
        self.format
    }

    /// The size the swap chain is configured for, in device pixels ((0, 0) before the first
    /// [`resize`](Self::resize)).
    pub fn size(&self) -> (u32, u32) {
        self.size
    }

    /// Sizes the swap chain to the window's inner size in device pixels, clamped to the
    /// device's texture limit. A zero side (a minimized window) is ignored.
    pub fn resize(&mut self, compositor: &Compositor, width: u32, height: u32) {
        let max = compositor.gpu().max_texture_size();
        let (width, height) = (width.min(max), height.min(max));
        if width == 0 || height == 0 || (self.configured && self.size == (width, height)) {
            return;
        }
        self.size = (width, height);
        self.configure(compositor);
    }

    fn configure(&mut self, compositor: &Compositor) {
        let (width, height) = self.size;
        self.surface.configure(
            &compositor.gpu().device,
            &wgpu::SurfaceConfiguration {
                usage: wgpu::TextureUsages::RENDER_ATTACHMENT,
                format: self.format,
                color_space: wgpu::SurfaceColorSpace::Auto,
                width,
                height,
                desired_maximum_frame_latency: 2,
                // Always supported, and no tearing.
                present_mode: wgpu::PresentMode::AutoVsync,
                alpha_mode: self.alpha,
                view_formats: vec![],
            },
        );
        self.configured = true;
    }

    /// Composites `viewport` (scroll offset and all) into the next swap-chain texture and
    /// presents it. The viewport's size is taken from the surface, not from `viewport`.
    pub fn present(
        &mut self,
        compositor: &mut Compositor,
        viewport: Viewport,
    ) -> Result<Presented, GpuError> {
        if !self.configured {
            return Ok(Presented::Skipped);
        }
        let texture = match self.surface.get_current_texture() {
            wgpu::CurrentSurfaceTexture::Success(t) => t,
            // Shown anyway; configured again for the next frame.
            wgpu::CurrentSurfaceTexture::Suboptimal(t) => {
                self.configured = false;
                t
            }
            wgpu::CurrentSurfaceTexture::Timeout | wgpu::CurrentSurfaceTexture::Occluded => {
                return Ok(Presented::Skipped);
            }
            wgpu::CurrentSurfaceTexture::Outdated => {
                self.configure(compositor);
                return Ok(Presented::Skipped);
            }
            wgpu::CurrentSurfaceTexture::Lost => {
                return Err(GpuError::Surface("the surface was lost".into()));
            }
            wgpu::CurrentSurfaceTexture::Validation => {
                return Err(GpuError::Validation(
                    "acquiring the surface texture failed".into(),
                ));
            }
        };
        let view = texture.texture.create_view(&wgpu::TextureViewDescriptor {
            format: Some(self.format),
            ..Default::default()
        });
        let vp = Viewport {
            width: self.size.0,
            height: self.size.1,
            ..viewport
        };
        let drawn = compositor.draw_to(&view, self.format, vp)?;
        compositor.gpu().queue.present(texture);
        if !self.configured {
            self.configure(compositor);
        }
        Ok(Presented::Shown(drawn))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn prefers_a_plain_format() {
        use TextureFormat as F;
        assert_eq!(
            choose_format(&[F::Bgra8UnormSrgb, F::Bgra8Unorm]),
            Some(F::Bgra8Unorm)
        );
        assert_eq!(
            choose_format(&[F::Rgba16Float, F::Rgba8UnormSrgb]),
            Some(F::Rgba8UnormSrgb)
        );
        assert_eq!(choose_format(&[F::Rgb10a2Unorm, F::Rgba16Float]), None);
        assert_eq!(choose_format(&[]), None);
    }
}
