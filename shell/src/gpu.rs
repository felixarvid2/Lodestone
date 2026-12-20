//! `--gpu`: the window shows the page through the wgpu compositor (`lode-gpu`) running on a
//! thread of its own.
//!
//! The window thread commits the view's paint snapshot after each change. While the display
//! list is the same one (a scroll of a page without sticky boxes or scrollbars changes only the
//! offset; the overlay scrollbar's thumb is a layer the compositor moves itself), the scene
//! and its uploaded tiles are kept. A wheel over a page the compositor may
//! scroll by itself (`PaintSnapshot::scroll_limit`) goes straight to the compositor thread,
//! which moves the tiles, rasterizes what comes into view on its raster thread and reports the
//! new offset; the view adopts it afterwards. Other wheels go to the view as before.

use std::sync::Arc;

use lode_gpu::{
    Commit, Compositor, CompositorEvent, CompositorThread, GpuContext, GpuError, GpuOptions,
    Output, Scene,
};
use lodestone::PaintSnapshot;
use winit::window::Window;

/// What the compositor thread had to say since the last call.
#[derive(Debug, Default)]
pub struct News {
    /// The page offset it scrolled to last (CSS px), for the view.
    pub scrolled_to: Option<f32>,
    /// It failed: carry on with the CPU frame.
    pub failed: Option<GpuError>,
    /// The wheels it was sent, in order.
    pub wheels: Vec<Wheel>,
}

/// A wheel the compositor thread was sent, in viewport CSS px.
#[derive(Debug, Clone, Copy)]
pub struct Wheel {
    pub x: f32,
    pub y: f32,
    pub dy: f32,
    /// It scrolled the page: the page's passive listeners still see the wheel. Otherwise the
    /// view handles the wheel (a scrollable box under the pointer).
    pub taken: bool,
}

/// Frames and tiles the compositor thread reported, for `--events`.
#[derive(Debug, Default, Clone, Copy)]
pub struct Counts {
    pub frames: u64,
    pub frames_missing_tiles: u64,
    pub scrolls: u64,
    /// Wheels the thread handed back (over a scrollable box).
    pub wheels_declined: u64,
}

pub struct GpuPresenter {
    thread: CompositorThread,
    adapter: String,
    scene: Option<Arc<Scene>>,
    /// `scroll_limit` and scale of the last commit: whether a wheel may go to the thread.
    limit: Option<f32>,
    /// The `seq` of the last offset [`Self::news`] reported: the window posts it to the view at
    /// once, and the view adopts it before any later operation, so every snapshot committed
    /// from then on has seen it.
    seen: u64,
    scale: f32,
    counts: Counts,
}

impl GpuPresenter {
    /// Opens the GPU for `window` (the low-power adapter, else a software one) and starts the
    /// compositor thread. `waker` wakes the window's event loop when the thread has news.
    pub fn new(
        window: Arc<Window>,
        waker: Arc<dyn Fn() + Send + Sync>,
    ) -> Result<GpuPresenter, GpuError> {
        let size = window.inner_size();
        let (gpu, surface) = GpuContext::for_window(GpuOptions::default(), window)?;
        let a = gpu.adapter();
        let adapter = format!(
            "{} ({}, {:?}), {:?}",
            a.name,
            a.backend,
            a.kind,
            surface.format()
        );
        let compositor = Compositor::new(Arc::new(gpu))?;
        let thread = CompositorThread::spawn(
            compositor,
            Output::Window(surface),
            (size.width, size.height),
            waker,
        )?;
        Ok(GpuPresenter {
            thread,
            adapter,
            scene: None,
            limit: None,
            seen: 0,
            scale: 1.0,
            counts: Counts::default(),
        })
    }

    /// The adapter and surface format, for the `--events` log.
    pub fn describe(&self) -> &str {
        &self.adapter
    }

    pub fn counts(&self) -> Counts {
        self.counts
    }

    pub fn resize(&self, width: u32, height: u32) {
        self.thread.resize(width, height);
    }

    /// Shows `snapshot` (white without one) from the next frame on.
    pub fn commit(&mut self, snapshot: Option<PaintSnapshot>) {
        let Some(s) = snapshot else {
            let scene = Arc::new(Scene::blank(self.scale));
            self.scene = Some(scene.clone());
            self.limit = None;
            self.thread.commit(Commit {
                scene,
                fonts: None,
                scroll: (0, 0),
                scroll_limit: None,
                seen: self.seen,
                wheel_regions: Vec::new(),
            });
            return;
        };
        let scroll = (
            (s.scroll_x * s.scale).round() as i32,
            (s.scroll_y * s.scale).round() as i32,
        );
        let thumb = s.thumb.map(|t| (t.items, t.ratio));
        let scene = match &self.scene {
            // The same page; at most the view moved its scrollbar thumb, which the scene's
            // thumb layer already follows.
            Some(scene) if scene.shows_page(&s.list, s.scale, scroll, thumb) => scene.clone(),
            _ => {
                let scene = Scene::new(s.list.clone(), s.scale, s.scroll_dependent, scroll);
                Arc::new(match thumb {
                    Some((items, ratio)) => scene.with_thumb(items, ratio),
                    None => scene,
                })
            }
        };
        self.scene = Some(scene.clone());
        self.limit = s.scroll_limit;
        self.scale = s.scale;
        self.thread.commit(Commit {
            scene,
            fonts: Some(s.fonts),
            scroll,
            // Whole device pixels at or below the view's limit.
            scroll_limit: s.scroll_limit.map(|m| (m * s.scale).floor() as i32),
            seen: self.seen,
            // Grown to whole device pixels: a wheel on a box's edge goes to the view.
            wheel_regions: s
                .wheel_regions
                .iter()
                .map(|r| {
                    let px = |v: f32, round: fn(f32) -> f32| round(v * s.scale) as i32;
                    (
                        px(r.x, f32::floor),
                        px(r.y, f32::floor),
                        px(r.x + r.width, f32::ceil),
                        px(r.y + r.height, f32::ceil),
                    )
                })
                .collect(),
        });
    }

    /// Sends a wheel of `dy` CSS px at the viewport point `(x, y)` (CSS px) to the compositor
    /// thread if the page lets it scroll; `false` sends the wheel to the view instead. The
    /// thread may still hand it back ([`News::wheels`]).
    pub fn wheel(&mut self, x: f32, y: f32, dy: f32) -> bool {
        if self.limit.is_none() || ![x, y, dy].iter().all(|v| v.is_finite()) {
            return false;
        }
        let device = |v: f32| (v * self.scale).round() as i32;
        if device(dy) != 0 {
            self.thread.wheel_at(device(x), device(y), device(dy));
        }
        true
    }

    /// Device pixels per CSS px of the last commit.
    pub fn scale(&self) -> f32 {
        self.scale
    }

    /// Reads the compositor thread's events. The caller must post `scrolled_to` to the view
    /// before it next takes a snapshot.
    pub fn news(&mut self) -> News {
        let mut news = News::default();
        while let Some(event) = self.thread.try_event() {
            match event {
                CompositorEvent::Scrolled { scroll_y, seq } => {
                    self.counts.scrolls += 1;
                    self.seen = seq;
                    news.scrolled_to = Some(scroll_y as f32 / self.scale);
                }
                CompositorEvent::Presented(drawn) => {
                    self.counts.frames += 1;
                    if !drawn.missing.is_empty() {
                        self.counts.frames_missing_tiles += 1;
                    }
                }
                CompositorEvent::Wheel { x, y, dy, taken } => {
                    self.counts.wheels_declined += u64::from(!taken);
                    let css = |v: i32| v as f32 / self.scale;
                    news.wheels.push(Wheel {
                        x: css(x),
                        y: css(y),
                        dy: css(dy),
                        taken,
                    });
                }
                CompositorEvent::Frame { .. } => {}
                CompositorEvent::Failed(e) => news.failed = Some(e),
            }
        }
        news
    }
}
