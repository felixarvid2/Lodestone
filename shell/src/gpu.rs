//! `--gpu`: the window shows the page through the wgpu compositor (`lode-gpu`) running on a
//! thread of its own.
//!
//! The view's worker thread commits its paint snapshot after each batch of operations (through
//! the shared [`Committer`]); a view kept on the window thread commits from there. While the display
//! list is the same one (a scroll of a page without sticky boxes or scrollbars changes only the
//! offset; the overlay scrollbar's thumb is a layer the compositor moves itself), the scene
//! and its uploaded tiles are kept. A wheel over a page the compositor may
//! scroll by itself (`PaintSnapshot::scroll_limit`) goes straight to the compositor thread,
//! which moves the tiles, rasterizes what comes into view on its raster threads and reports the
//! new offset; the view adopts it afterwards. Other wheels go to the view as before.

use std::sync::{Arc, Mutex};

use lode_gpu::{
    Commit, Compositor, CompositorEvent, CompositorHandle, CompositorThread, GpuContext, GpuError,
    GpuOptions, Output, Scene,
};
use lodestone::PaintSnapshot;
use winit::window::Window;

/// What the compositor thread had to say since the last call.
#[derive(Debug, Default)]
pub struct News {
    /// The page offset it scrolled to last (CSS px) and its `seq`, for the view.
    pub scrolled_to: Option<(f32, u64)>,
    /// The boxes it scrolled, in order: the container, its offset `(x, y)` (CSS px) and the
    /// `seq`.
    pub boxes: Vec<(lode_gpu::NodeId, (f32, f32), u64)>,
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
    pub dx: f32,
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
    /// Of those, frames that showed the background for a tile (no older tile stood in).
    pub frames_with_holes: u64,
    pub scrolls: u64,
    /// Wheels the thread handed back (over a scrollable box).
    pub wheels_declined: u64,
}

/// Turns the view's paint snapshots into commits. It lives behind a mutex so the thread that
/// owns the view (the script worker) can commit by itself, while the window thread reads the
/// scroll limit for its wheels.
pub struct Committer {
    handle: CompositorHandle,
    scene: Option<Arc<Scene>>,
    /// `scroll_limit` and scale of the last commit: whether a wheel may go to the thread.
    limit: Option<f32>,
    scale: f32,
    /// The last commit's `key_page`: whether scroll keys may go to the thread.
    key_page: Option<f32>,
    /// The last commit's `key_box`: the scroll layer scroll keys may move on the thread.
    key_box: Option<(lode_gpu::NodeId, f32)>,
    /// The last commit's `keys_taken`: the keys the focused control takes (the view's).
    keys_taken: lodestone::ScrollKeys,
    /// The count of the last `PaintSnapshot::glide` sent to the thread.
    glide: Option<u64>,
    /// The count of the last `PaintSnapshot::box_glide` sent to the thread.
    box_glide: Option<u64>,
    /// The input the view had taken when the last commit was painted (see
    /// [`GpuPresenter::key_scroll`]).
    epoch: u64,
}

/// A scroll key the compositor thread may take ([`GpuPresenter::key_scroll`]).
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum KeyScroll {
    /// Lines of [`lodestone::KEY_LINE_PX`] (ArrowDown is 1, ArrowUp -1).
    Lines(f32),
    /// Pages (PageDown is 1, PageUp -1).
    Pages(f32),
    /// Pages by Space (1) or Shift + Space (-1).
    Space(f32),
    /// To the end (End) or the start (Home).
    Edge { end: bool },
}

impl KeyScroll {
    /// Whether a focused control that takes `keys` takes this key (`PaintSnapshot::keys_taken`).
    pub fn taken_by(self, keys: lodestone::ScrollKeys) -> bool {
        match self {
            KeyScroll::Lines(_) => keys.arrows,
            KeyScroll::Pages(_) => keys.pages,
            KeyScroll::Space(_) => keys.space,
            KeyScroll::Edge { .. } => keys.ends,
        }
    }
}

/// A [`Committer`] shared between the window and the view's thread.
pub type SharedCommitter = Arc<Mutex<Committer>>;

impl Committer {
    /// Shows `snapshot` (white without one) from the next frame on.
    /// `seen` is the `seq` of the last compositor scroll the view adopted before `snapshot`
    /// was taken, `epoch` the input it had taken.
    pub fn commit(&mut self, snapshot: Option<PaintSnapshot>, seen: u64, epoch: u64) {
        self.epoch = epoch;
        let Some(s) = snapshot else {
            let scene = Arc::new(Scene::blank(self.scale));
            self.scene = Some(scene.clone());
            self.limit = None;
            self.key_page = None;
            self.key_box = None;
            self.keys_taken = lodestone::ScrollKeys::default();
            self.glide = None;
            self.box_glide = None;
            self.handle.commit(Commit {
                scene,
                fonts: None,
                scroll: (0, 0),
                scroll_limit: None,
                seen,
                wheel_regions: Vec::new(),
                sticky_wheel_regions: Vec::new(),
                viewport_wheel_regions: Vec::new(),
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
            Some(scene)
                if s.motion.is_empty()
                    && scene.motion_layers() == 0
                    && scene.shows_page(&s.list, s.scale, scroll, thumb) =>
            {
                scene.clone()
            }
            _ => {
                let scene = Scene::new(s.list.clone(), s.scale, s.scroll_dependent, scroll);
                Arc::new(
                    match thumb {
                        Some((items, ratio)) => scene.with_thumb(items, ratio),
                        None => scene,
                    }
                    .with_motion(s.motion),
                )
            }
        };
        self.scene = Some(scene.clone());
        self.limit = s.scroll_limit;
        self.key_page = s.key_page;
        self.key_box = s.key_box;
        self.keys_taken = s.keys_taken;
        self.scale = s.scale;
        self.handle.commit(Commit {
            scene,
            fonts: Some(s.fonts),
            scroll,
            // Whole device pixels at or below the view's limit.
            scroll_limit: s.scroll_limit.map(|m| (m * s.scale).floor() as i32),
            seen,
            // Grown to whole device pixels: a wheel on a box's edge goes to the view.
            wheel_regions: s
                .wheel_regions
                .iter()
                .map(|&r| device_rect(r, s.scale))
                .collect(),
            viewport_wheel_regions: s
                .viewport_wheel_regions
                .iter()
                .map(|&r| device_rect(r, s.scale))
                .collect(),
            // The shifts in device px too.
            sticky_wheel_regions: s
                .sticky_wheel_regions
                .iter()
                .map(|&(r, shift)| {
                    let k = s.scale;
                    (device_rect(r, k), shift.scaled(k))
                })
                .collect(),
        });
        // A smooth scroll script asked for that the view left to the thread, once.
        match s.glide {
            Some((n, y)) if self.glide != Some(n) && y.is_finite() => {
                self.glide = Some(n);
                self.handle.glide_to((y * s.scale).round() as i32);
            }
            Some(_) => {}
            None => self.glide = None,
        }
        match s.box_glide {
            Some((n, node, (x, y)))
                if self.box_glide != Some(n) && x.is_finite() && y.is_finite() =>
            {
                self.box_glide = Some(n);
                let px = |v: f32| (v * s.scale).round() as i32;
                self.handle.glide_box_to(node, px(x), px(y));
            }
            Some(_) => {}
            None => self.box_glide = None,
        }
    }
}

pub struct GpuPresenter {
    thread: CompositorThread,
    adapter: String,
    committer: SharedCommitter,
    /// The `seq` of the last offset [`Self::news`] reported. With a view on the window thread
    /// the window gives it to the view at once, so every later snapshot has seen it.
    seen: u64,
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
        let committer = Arc::new(Mutex::new(Committer {
            handle: thread.handle(),
            scene: None,
            limit: None,
            scale: 1.0,
            key_page: None,
            key_box: None,
            keys_taken: lodestone::ScrollKeys::default(),
            glide: None,
            box_glide: None,
            epoch: 0,
        }));
        Ok(GpuPresenter {
            thread,
            adapter,
            committer,
            seen: 0,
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

    /// The committer, for the thread that owns the view to commit by itself.
    pub fn committer(&self) -> SharedCommitter {
        Arc::clone(&self.committer)
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, Committer> {
        self.committer.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// Shows `snapshot` from the next frame on: for a view on the window thread, which adopts
    /// each offset [`Self::news`] reports at once.
    pub fn commit(&mut self, snapshot: Option<PaintSnapshot>) {
        let seen = self.seen;
        self.lock().commit(snapshot, seen, 0);
    }

    /// Sends a scroll key to the compositor thread, which glides the page, or the box around
    /// the focused element, if the last commit allows it (`PaintSnapshot::key_page`,
    /// `PaintSnapshot::key_box`) and was painted after the view took the input `epoch` the
    /// window has posted so far (a click since may have focused a field); `false` sends the key
    /// to the view instead.
    pub fn key_scroll(&mut self, key: KeyScroll, epoch: u64) -> bool {
        let (page, key_box, scale, at, taken) = {
            let c = self.lock();
            let limit = c.limit.is_some();
            (
                c.key_page.filter(|_| limit),
                c.key_box.filter(|_| limit),
                c.scale,
                c.epoch,
                c.keys_taken,
            )
        };
        // A key the focused control takes goes to the view.
        if at != epoch || key.taken_by(taken) {
            return false;
        }
        if let Some((node, page)) = key_box.filter(|(_, p)| p.is_finite()) {
            let (css, chain) = match key {
                KeyScroll::Lines(n) => (n * lodestone::KEY_LINE_PX, true),
                KeyScroll::Pages(n) | KeyScroll::Space(n) => (n * page, true),
                // Past either end of the box alone.
                KeyScroll::Edge { end } => (if end { 1.0e7 } else { -1.0e7 }, false),
            };
            let dy = (css * scale).round();
            if dy.is_finite() && dy != 0.0 {
                self.thread.key_scroll_box(node, dy as i32, chain);
            }
            return true;
        }
        let Some(page) = page.filter(|p| p.is_finite()) else {
            return false;
        };
        let css = match key {
            KeyScroll::Lines(n) => n * lodestone::KEY_LINE_PX,
            KeyScroll::Pages(n) | KeyScroll::Space(n) => n * page,
            // Past either end: the thread stops at the limit.
            KeyScroll::Edge { end } => {
                if end {
                    1.0e7
                } else {
                    -1.0e7
                }
            }
        };
        let dy = (css * scale).round();
        if dy.is_finite() && dy != 0.0 {
            self.thread.smooth_scroll_by(dy as i32);
        }
        true
    }

    /// Sends a wheel of `(dx, dy)` CSS px at the viewport point `(x, y)` (CSS px) to the
    /// compositor thread if the page lets it scroll; `false` sends the wheel to the view
    /// instead. The thread may still hand it back ([`News::wheels`]; a sideways wheel that moves
    /// no box). `smooth`: the page or box glides there.
    pub fn wheel(&mut self, x: f32, y: f32, dx: f32, dy: f32, smooth: bool) -> bool {
        let (limit, scale) = {
            let c = self.lock();
            (c.limit, c.scale)
        };
        if limit.is_none() || ![x, y, dx, dy].iter().all(|v| v.is_finite()) {
            return false;
        }
        let device = |v: f32| (v * scale).round() as i32;
        let (x, y, dx, dy) = (device(x), device(y), device(dx), device(dy));
        if dx != 0 || dy != 0 {
            self.thread.wheel(x, y, dx, dy, smooth);
        }
        true
    }

    /// Device pixels per CSS px of the last commit.
    pub fn scale(&self) -> f32 {
        self.lock().scale
    }

    /// Reads the compositor thread's events. The caller must post `scrolled_to` to the view
    /// before it next takes a snapshot.
    pub fn news(&mut self) -> News {
        let mut news = News::default();
        let scale = self.scale();
        while let Some(event) = self.thread.try_event() {
            match event {
                CompositorEvent::Scrolled { scroll_y, seq } => {
                    self.counts.scrolls += 1;
                    self.seen = seq;
                    news.scrolled_to = Some((scroll_y as f32 / scale, seq));
                }
                CompositorEvent::BoxScrolled {
                    node,
                    scroll_x,
                    scroll_y,
                    seq,
                } => {
                    self.counts.scrolls += 1;
                    self.seen = seq;
                    let to = (scroll_x as f32 / scale, scroll_y as f32 / scale);
                    news.boxes.push((node, to, seq));
                }
                CompositorEvent::Presented(drawn) => {
                    self.counts.frames += 1;
                    if drawn.holes > 0 {
                        self.counts.frames_with_holes += 1;
                    }
                    if !drawn.missing.is_empty() {
                        self.counts.frames_missing_tiles += 1;
                    }
                }
                CompositorEvent::Wheel {
                    x,
                    y,
                    dx,
                    dy,
                    taken,
                } => {
                    self.counts.wheels_declined += u64::from(!taken);
                    let css = |v: i32| v as f32 / scale;
                    news.wheels.push(Wheel {
                        x: css(x),
                        y: css(y),
                        dx: css(dx),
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

/// `r` (document CSS px) as whole device pixels `(x0, y0, x1, y1)` covering it.
fn device_rect(r: lodestone::Rect, scale: f32) -> (i32, i32, i32, i32) {
    let px = |v: f32, round: fn(f32) -> f32| round(v * scale) as i32;
    (
        px(r.x, f32::floor),
        px(r.y, f32::floor),
        px(r.x + r.width, f32::ceil),
        px(r.y + r.height, f32::ceil),
    )
}
