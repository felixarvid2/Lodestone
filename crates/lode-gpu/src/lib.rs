//! The wgpu compositor (D13, phase E, milestone M5).
//!
//! Painting stays on the CPU: `lode-paint` (tiny-skia) rasterizes the page into
//! [`TILE_SIZE`] tiles, and the GPU only places them. Scrolling moves the tiles that are already
//! there instead of painting the page again, so a compositor thread can show a new scroll offset
//! while the main thread is busy; tiles it does not have yet show the page background
//! (checkerboarding) until the main thread has rasterized them.
//!
//! The pieces:
//! - [`plan`] splits a display list into layers. Content that moves with the document is
//!   tiled; `position: fixed` groups are viewport layers; a page the compositor cannot scroll
//!   by itself is one viewport layer painted for one scroll offset.
//! - [`Scene`] is an immutable, `Send + Sync` page: display list, index, plan and scale. The
//!   main thread rasterizes its tiles ([`Scene::raster`]).
//! - [`GpuContext`] picks an adapter and opens a device. It asks for the low-power adapter by
//!   default (the integrated GPU on a machine with two): compositing is light work, and the
//!   discrete GPU would cost battery for nothing.
//! - [`Compositor`] owns the uploaded tiles and composites a [`Viewport`] into an image, or
//!   draws it into a [`WindowSurface`].
//! - [`CompositorThread`] runs a compositor on a thread of its own: it scrolls the page as
//!   wheel deltas arrive, within the limit the view allows, and rasterizes missing tiles on a
//!   raster thread, so scrolling never waits for the main thread.
//!
//! Every composite is checked against the CPU rasterizer in the tests: for whole-pixel scroll
//! offsets the bytes are the same as [`lode_paint::rasterize_viewport`] up to the rounding of
//! blending premultiplied layers.

mod bitmap;
mod compositor;
pub mod plan;
mod scene;
mod surface;
mod thread;

pub use compositor::{
    Composited, Compositor, CompositorStats, DEFAULT_TILE_BUDGET, Drawn, supports_format,
};
pub use lode_dom::NodeId;
pub use plan::{Layer, LayerKind, MainThreadReason, Mode, Plan};
pub use scene::{
    DeviceRect, MAX_VIEWPORT, RASTER_MARGIN, RasteredTile, Scene, TILE_SIZE, TileKey, Viewport,
};
pub use surface::{Presented, WindowSurface};
pub use thread::{Commit, CompositorEvent, CompositorHandle, CompositorThread, Output, PREFETCH};
/// The wgpu version the compositor is built on, for embedders that draw with it too.
pub use wgpu;

use std::fmt;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

/// Which adapter to ask for first.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum PowerPreference {
    /// The low-power adapter: the integrated GPU on a machine with two (the default).
    #[default]
    LowPower,
    /// The high-performance adapter: the discrete GPU on a machine with two.
    HighPerformance,
}

/// How to open the GPU.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct GpuOptions {
    /// Which adapter to ask for first.
    pub power: PowerPreference,
    /// Accept a software adapter (Mesa's lavapipe or llvmpipe, WARP) when there is no GPU.
    pub allow_software: bool,
}

impl Default for GpuOptions {
    fn default() -> Self {
        GpuOptions {
            power: PowerPreference::LowPower,
            allow_software: true,
        }
    }
}

/// What kind of adapter was opened.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AdapterKind {
    /// A GPU sharing the CPU's package and memory.
    Integrated,
    /// A GPU of its own.
    Discrete,
    /// A virtual GPU (a virtual machine's).
    Virtual,
    /// A rasterizer running on the CPU.
    Software,
    /// Unknown.
    Other,
}

/// The adapter a [`GpuContext`] uses.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AdapterSummary {
    /// The adapter's name as the driver gives it.
    pub name: String,
    /// The graphics API (Vulkan, Metal, Dx12, Gl).
    pub backend: String,
    /// Integrated, discrete, software...
    pub kind: AdapterKind,
    /// The driver's name and version, where the driver gives them.
    pub driver: String,
}

/// Why the GPU could not be used.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum GpuError {
    /// No adapter (or only a software one, when those are not allowed).
    NoAdapter(String),
    /// The adapter would not open a device.
    Device(String),
    /// The device was lost (driver reset, GPU removed). Open a new context.
    DeviceLost,
    /// wgpu rejected a command (a bug in the compositor).
    Validation(String),
    /// The frame could not be read back.
    Readback(String),
    /// The window surface could not be made, configured or drawn into.
    Surface(String),
}

impl fmt::Display for GpuError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            GpuError::NoAdapter(m) => write!(f, "no GPU adapter: {m}"),
            GpuError::Device(m) => write!(f, "the GPU device would not open: {m}"),
            GpuError::DeviceLost => write!(f, "the GPU device was lost"),
            GpuError::Validation(m) => write!(f, "GPU validation error: {m}"),
            GpuError::Readback(m) => write!(f, "GPU readback failed: {m}"),
            GpuError::Surface(m) => write!(f, "window surface: {m}"),
        }
    }
}

impl std::error::Error for GpuError {}

/// An open GPU device. `Send + Sync`: it can move to a compositor thread.
pub struct GpuContext {
    pub(crate) device: wgpu::Device,
    pub(crate) queue: wgpu::Queue,
    adapter: AdapterSummary,
    pub(crate) max_texture: u32,
    lost: Arc<AtomicBool>,
}

impl fmt::Debug for GpuContext {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("GpuContext")
            .field("adapter", &self.adapter)
            .field("max_texture", &self.max_texture)
            .finish()
    }
}

impl GpuContext {
    /// Opens the GPU. The backends come from `WGPU_BACKEND` when it is set (`vulkan`, `metal`,
    /// `dx12`, `gl`), else all those built for the platform. Blocks until the device is open.
    pub fn new(options: GpuOptions) -> Result<GpuContext, GpuError> {
        let instance =
            wgpu::Instance::new(wgpu::InstanceDescriptor::new_without_display_handle_from_env());
        Self::open(&instance, None, options).map(|(gpu, _)| gpu)
    }

    /// Opens the GPU for a window and makes its surface: the adapter is one that can present
    /// to the window. Size the surface with [`WindowSurface::resize`] before drawing.
    pub fn for_window<W>(
        options: GpuOptions,
        window: W,
    ) -> Result<(GpuContext, WindowSurface), GpuError>
    where
        W: wgpu::rwh::HasWindowHandle
            + wgpu::rwh::HasDisplayHandle
            + fmt::Debug
            + Clone
            + Send
            + Sync
            + 'static,
    {
        // GL on X11 and Wayland needs the display when the instance is made.
        let instance = wgpu::Instance::new(
            wgpu::InstanceDescriptor::new_with_display_handle_from_env(Box::new(window.clone())),
        );
        let surface = instance
            .create_surface(window)
            .map_err(|e| GpuError::Surface(e.to_string()))?;
        let (gpu, adapter) = Self::open(&instance, Some(&surface), options)?;
        let surface = WindowSurface::new(surface, &adapter)?;
        Ok((gpu, surface))
    }

    fn open(
        instance: &wgpu::Instance,
        surface: Option<&wgpu::Surface<'_>>,
        options: GpuOptions,
    ) -> Result<(GpuContext, wgpu::Adapter), GpuError> {
        let power_preference = match options.power {
            PowerPreference::LowPower => wgpu::PowerPreference::LowPower,
            PowerPreference::HighPerformance => wgpu::PowerPreference::HighPerformance,
        };
        let request = |force_fallback_adapter| {
            pollster::block_on(instance.request_adapter(&wgpu::RequestAdapterOptions {
                power_preference,
                force_fallback_adapter,
                compatible_surface: surface,
                ..Default::default()
            }))
        };
        let adapter = match request(false) {
            Ok(a) => a,
            Err(first) if options.allow_software => {
                request(true).map_err(|e| GpuError::NoAdapter(format!("{first}; {e}")))?
            }
            Err(e) => return Err(GpuError::NoAdapter(e.to_string())),
        };
        let info = adapter.get_info();
        let kind = match info.device_type {
            wgpu::DeviceType::IntegratedGpu => AdapterKind::Integrated,
            wgpu::DeviceType::DiscreteGpu => AdapterKind::Discrete,
            wgpu::DeviceType::VirtualGpu => AdapterKind::Virtual,
            wgpu::DeviceType::Cpu => AdapterKind::Software,
            wgpu::DeviceType::Other => AdapterKind::Other,
        };
        if kind == AdapterKind::Software && !options.allow_software {
            return Err(GpuError::NoAdapter(format!(
                "only a software adapter ({})",
                info.name
            )));
        }
        // The WebGL 2 limits run on every adapter wgpu supports (old integrated GPUs and GL
        // drivers included); only the texture size is taken from the adapter.
        let supported = adapter.limits();
        let mut limits = wgpu::Limits::downlevel_webgl2_defaults();
        limits.max_texture_dimension_2d = supported.max_texture_dimension_2d;
        let (device, queue) = pollster::block_on(adapter.request_device(&wgpu::DeviceDescriptor {
            label: Some("lode-gpu"),
            required_features: wgpu::Features::empty(),
            required_limits: limits,
            // Tiles are suballocated from blocks of device memory, and a new block costs its
            // first submit 12 to 60 ms on an integrated GPU (the driver binds and clears it
            // then). `MemoryUsage` starts at 8 MiB and doubles, so a block came mid-scroll at
            // the same wheel on every page; a first block of 128 MiB holds the tile budget and
            // the frame target at 3×, and is made before the first frame.
            memory_hints: wgpu::MemoryHints::Performance,
            ..Default::default()
        }))
        .map_err(|e| GpuError::Device(e.to_string()))?;
        let lost = Arc::new(AtomicBool::new(false));
        let flag = lost.clone();
        device.set_device_lost_callback(move |_, _| flag.store(true, Ordering::Relaxed));
        let driver = [info.driver.as_str(), info.driver_info.as_str()]
            .iter()
            .filter(|s| !s.is_empty())
            .copied()
            .collect::<Vec<_>>()
            .join(" ");
        let gpu = GpuContext {
            device,
            queue,
            adapter: AdapterSummary {
                name: info.name,
                backend: format!("{:?}", info.backend),
                kind,
                driver,
            },
            max_texture: supported.max_texture_dimension_2d.min(MAX_VIEWPORT),
            lost,
        };
        Ok((gpu, adapter))
    }

    /// The adapter in use.
    pub fn adapter(&self) -> &AdapterSummary {
        &self.adapter
    }

    /// The device, for embedders that make their own textures to [`Compositor::draw_to`].
    pub fn device(&self) -> &wgpu::Device {
        &self.device
    }

    /// The device's queue.
    pub fn queue(&self) -> &wgpu::Queue {
        &self.queue
    }

    /// The largest texture side the device takes (and so the largest viewport side).
    pub fn max_texture_size(&self) -> u32 {
        self.max_texture
    }

    pub(crate) fn check_lost(&self) -> Result<(), GpuError> {
        if self.lost.load(Ordering::Relaxed) {
            Err(GpuError::DeviceLost)
        } else {
            Ok(())
        }
    }
}
