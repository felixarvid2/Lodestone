//! The compositor thread: scrolls and draws without the main thread.
//!
//! A [`CompositorThread`] owns a [`Compositor`] and its output (a [`WindowSurface`], or frames
//! sent back as images). The main thread commits scenes to it; the embedder's input thread
//! sends it scroll deltas. A delta scrolls the page at once, within the limit the last commit
//! gave, and the thread reports the new offset ([`CompositorEvent::Scrolled`]) for the view to
//! adopt. Until a commit says the view has seen every such offset ([`Commit::seen`]), commits
//! do not move the page back; after that the view leads again, wherever it scrolled. Tiles the frame lacks are rasterized on a raster thread of its own and drawn when
//! they arrive; until then they show the page background.

use crate::scene::{RasteredTile, Scene, TILE_SIZE, TileKey, Viewport};
use crate::surface::{Presented, WindowSurface};
use crate::{Composited, Compositor, Drawn, GpuError};
use lode_text::FontContext;
use std::collections::HashSet;
use std::sync::Arc;
use std::sync::mpsc::{self, Receiver, Sender};
use std::thread::JoinHandle;

/// Device pixels of tiles rasterized around the viewport, so a short scroll finds them ready.
pub const PREFETCH: u32 = TILE_SIZE;

/// Where a compositor thread's frames go.
#[derive(Debug)]
pub enum Output {
    /// Presented in a window.
    Window(WindowSurface),
    /// Read back and sent as [`CompositorEvent::Frame`] (tests, screenshots).
    Offscreen,
}

/// A page for the compositor thread to show.
#[derive(Clone)]
pub struct Commit {
    /// The scene.
    pub scene: Arc<Scene>,
    /// The fonts its text runs refer to; `None` for a scene without text ([`Scene::blank`]),
    /// whose tiles are then never rasterized (they show its white background).
    pub fonts: Option<Arc<FontContext>>,
    /// The view's scroll offset (device px).
    pub scroll: (i32, i32),
    /// `Some(max)`: the thread may scroll vertically by itself within `0..=max` device px
    /// (from `PaintSnapshot::scroll_limit`). `None`: scroll deltas are ignored.
    pub scroll_limit: Option<i32>,
    /// The `seq` of the last [`CompositorEvent::Scrolled`] the view had adopted when this was
    /// painted (0 for none). While the thread has scrolled further, it keeps its own offset.
    pub seen: u64,
    /// Where a wheel goes to the view instead (`PaintSnapshot::wheel_regions`): document
    /// rectangles in device px, `(x0, y0, x1, y1)`.
    pub wheel_regions: Vec<(i32, i32, i32, i32)>,
}

impl std::fmt::Debug for Commit {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Commit")
            .field("generation", &self.scene.generation())
            .field("scroll", &self.scroll)
            .field("scroll_limit", &self.scroll_limit)
            .field("seen", &self.seen)
            .field("wheel_regions", &self.wheel_regions.len())
            .finish()
    }
}

/// What the compositor thread reports.
#[derive(Debug)]
pub enum CompositorEvent {
    /// The thread scrolled the page to `scroll_y` device px: tell the view
    /// (`View::scroll_page_to`, in CSS px).
    Scrolled {
        /// The new vertical offset in device px.
        scroll_y: i32,
        /// Counts the thread's scrolls from 1: once the view adopted this offset, its commits
        /// carry it as [`Commit::seen`].
        seq: u64,
    },
    /// A wheel sent with [`CompositorThread::wheel_at`]: `taken` when the thread scrolled for it
    /// (or would have, at the end of the page; pass it on to the page's passive listeners),
    /// otherwise the view must handle it (it is over a [`Commit::wheel_regions`] box, or the
    /// page no longer lets the thread scroll). Viewport device px, before any `Scrolled` it
    /// caused.
    Wheel {
        /// Where the pointer was.
        x: i32,
        /// Where the pointer was.
        y: i32,
        /// The vertical delta.
        dy: i32,
        /// The thread scrolled for it.
        taken: bool,
    },
    /// A frame was presented in the window.
    Presented(Drawn),
    /// A frame was composited ([`Output::Offscreen`]) for `viewport`.
    Frame {
        /// The frame.
        composited: Composited,
        /// The size and scroll offset it shows.
        viewport: Viewport,
    },
    /// The GPU or the surface failed; the thread has stopped drawing. Open a new one or fall
    /// back to the CPU frame.
    Failed(GpuError),
}

enum Msg {
    Commit(Box<Commit>),
    ScrollBy(i32),
    WheelAt(i32, i32, i32),
    Resize(u32, u32),
    Redraw,
    Tiles(Vec<RasteredTile>),
    Quit,
}

struct RasterJob {
    scene: Arc<Scene>,
    fonts: Arc<FontContext>,
    keys: Vec<TileKey>,
    viewport: Viewport,
}

/// A compositor running on a thread of its own, with a raster thread. Dropping it stops both.
pub struct CompositorThread {
    tx: Sender<Msg>,
    events: Receiver<CompositorEvent>,
    threads: Vec<JoinHandle<()>>,
}

/// Commits to a [`CompositorThread`] from another thread (the view's): cheap to clone, and
/// harmless once the thread has stopped.
#[derive(Clone)]
pub struct CompositorHandle {
    tx: Sender<Msg>,
}

impl CompositorHandle {
    /// As [`CompositorThread::commit`].
    pub fn commit(&self, commit: Commit) {
        let _ = self.tx.send(Msg::Commit(Box::new(commit)));
    }
}

impl std::fmt::Debug for CompositorHandle {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("CompositorHandle").finish_non_exhaustive()
    }
}

impl std::fmt::Debug for CompositorThread {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("CompositorThread").finish_non_exhaustive()
    }
}

impl CompositorThread {
    /// Starts the thread drawing into `output` at `size` (device px). `waker` is called after
    /// each batch of events, so the embedder's event loop can read them.
    pub fn spawn(
        compositor: Compositor,
        output: Output,
        size: (u32, u32),
        waker: Arc<dyn Fn() + Send + Sync>,
    ) -> Result<CompositorThread, GpuError> {
        let (tx, rx) = mpsc::channel();
        let (event_tx, events) = mpsc::channel();
        let (raster_tx, raster_rx) = mpsc::channel::<RasterJob>();
        let tiles_tx = tx.clone();
        let raster = std::thread::Builder::new()
            .name("lode-gpu raster".into())
            .spawn(move || {
                while let Ok(mut job) = raster_rx.recv() {
                    // A newer job for the same scene makes this one's keys part of it anyway.
                    while let Ok(next) = raster_rx.try_recv() {
                        job = next;
                    }
                    let tiles = job.scene.raster(&job.fonts, &job.keys, job.viewport);
                    if tiles_tx.send(Msg::Tiles(tiles)).is_err() {
                        break;
                    }
                }
            })
            .map_err(|e| GpuError::Device(format!("cannot start the raster thread: {e}")))?;
        let main = std::thread::Builder::new()
            .name("lode-gpu compositor".into())
            .spawn(move || {
                let mut state = State {
                    compositor,
                    output,
                    size,
                    scroll: (0, 0),
                    limit: None,
                    regions: Vec::new(),
                    scrolls: 0,
                    fonts: None,
                    requested: HashSet::new(),
                    raster: raster_tx,
                    events: event_tx,
                    waker,
                    failed: false,
                };
                state.run(rx);
            })
            .map_err(|e| GpuError::Device(format!("cannot start the compositor thread: {e}")))?;
        Ok(CompositorThread {
            tx,
            events,
            threads: vec![main, raster],
        })
    }

    /// A handle that commits from another thread.
    pub fn handle(&self) -> CompositorHandle {
        CompositorHandle {
            tx: self.tx.clone(),
        }
    }

    /// Shows `commit` from the next frame on.
    pub fn commit(&self, commit: Commit) {
        let _ = self.tx.send(Msg::Commit(Box::new(commit)));
    }

    /// Scrolls the page by `dy` device px (down is positive), if the last commit allows it.
    pub fn scroll_by(&self, dy: i32) {
        let _ = self.tx.send(Msg::ScrollBy(dy));
    }

    /// A wheel of `dy` device px at the viewport point `(x, y)` (device px): the thread scrolls
    /// the page unless the point is over a [`Commit::wheel_regions`] box, and reports what it
    /// did with [`CompositorEvent::Wheel`].
    pub fn wheel_at(&self, x: i32, y: i32, dy: i32) {
        let _ = self.tx.send(Msg::WheelAt(x, y, dy));
    }

    /// The output's new size in device px.
    pub fn resize(&self, width: u32, height: u32) {
        let _ = self.tx.send(Msg::Resize(width, height));
    }

    /// Draws a frame (the window asked for one).
    pub fn redraw(&self) {
        let _ = self.tx.send(Msg::Redraw);
    }

    /// The next event, without waiting.
    pub fn try_event(&self) -> Option<CompositorEvent> {
        self.events.try_recv().ok()
    }

    /// The event channel, for waiting.
    pub fn events(&self) -> &Receiver<CompositorEvent> {
        &self.events
    }
}

impl Drop for CompositorThread {
    fn drop(&mut self) {
        let _ = self.tx.send(Msg::Quit);
        for t in self.threads.drain(..) {
            let _ = t.join();
        }
    }
}

struct State {
    compositor: Compositor,
    output: Output,
    size: (u32, u32),
    scroll: (i32, i32),
    limit: Option<i32>,
    /// The last commit's [`Commit::wheel_regions`].
    regions: Vec<(i32, i32, i32, i32)>,
    /// Scrolls this thread made (the `seq` of the last [`CompositorEvent::Scrolled`]).
    scrolls: u64,
    fonts: Option<Arc<FontContext>>,
    /// Tiles sent to the raster thread and not back yet.
    requested: HashSet<TileKey>,
    raster: Sender<RasterJob>,
    events: Sender<CompositorEvent>,
    waker: Arc<dyn Fn() + Send + Sync>,
    failed: bool,
}

impl State {
    fn run(&mut self, rx: Receiver<Msg>) {
        if let Output::Window(surface) = &mut self.output {
            surface.resize(&self.compositor, self.size.0, self.size.1);
        }
        while let Ok(first) = rx.recv() {
            // Take everything queued, so a burst of wheel events makes one frame.
            let mut batch = vec![first];
            batch.extend(rx.try_iter());
            let mut draw = false;
            for msg in batch {
                match msg {
                    Msg::Quit => return,
                    Msg::Commit(c) => {
                        self.commit(*c);
                        draw = true;
                    }
                    Msg::ScrollBy(dy) => draw |= self.scroll_by(dy),
                    Msg::WheelAt(x, y, dy) => draw |= self.wheel_at(x, y, dy),
                    Msg::Resize(w, h) => {
                        self.size = (w, h);
                        if let Output::Window(surface) = &mut self.output {
                            surface.resize(&self.compositor, w, h);
                        }
                        draw = true;
                    }
                    Msg::Redraw => draw = true,
                    Msg::Tiles(tiles) => {
                        for t in &tiles {
                            self.requested.remove(&t.key);
                        }
                        if let Err(e) = self.compositor.upload(tiles) {
                            self.fail(e);
                        }
                        draw = true;
                    }
                }
            }
            if draw && !self.failed {
                self.frame();
            }
            (self.waker)();
        }
    }

    fn commit(&mut self, c: Commit) {
        let same = self
            .compositor
            .scene()
            .is_some_and(|s| s.generation() == c.scene.generation());
        if !same {
            self.requested.clear();
        }
        self.compositor.set_scene(c.scene);
        self.fonts = c.fonts;
        self.limit = c.scroll_limit;
        self.regions = c.wheel_regions;
        self.scroll.0 = c.scroll.0;
        match self.limit {
            // The view has not adopted this thread's latest offset: keep it, within the new
            // limit (the view adopts it and commits it later).
            Some(max) if c.seen < self.scrolls => {
                self.scroll.1 = self.scroll.1.clamp(0, max.max(0));
            }
            // The view saw every scroll (or scrolls the page itself): it leads.
            _ => self.scroll.1 = c.scroll.1,
        }
    }

    /// A wheel at the viewport point `(x, y)`: scrolls unless the view must take it; whether
    /// the offset changed.
    fn wheel_at(&mut self, x: i32, y: i32, dy: i32) -> bool {
        let (px, py) = (
            x as i64 + self.scroll.0 as i64,
            y as i64 + self.scroll.1 as i64,
        );
        let over_box = self.regions.iter().any(|&(x0, y0, x1, y1)| {
            (x0 as i64..x1 as i64).contains(&px) && (y0 as i64..y1 as i64).contains(&py)
        });
        let taken = !over_box
            && self.limit.is_some()
            && self.compositor.scene().is_some_and(|s| s.threaded());
        let _ = self.events.send(CompositorEvent::Wheel { x, y, dy, taken });
        taken && self.scroll_by(dy)
    }

    /// Scrolls by `dy` within the limit; whether the offset changed.
    fn scroll_by(&mut self, dy: i32) -> bool {
        let Some(max) = self.limit else {
            return false;
        };
        if !self.compositor.scene().is_some_and(|s| s.threaded()) {
            return false;
        }
        let y = self.scroll.1.saturating_add(dy).clamp(0, max.max(0));
        if y == self.scroll.1 {
            return false;
        }
        self.scroll.1 = y;
        self.scrolls += 1;
        let _ = self.events.send(CompositorEvent::Scrolled {
            scroll_y: y,
            seq: self.scrolls,
        });
        true
    }

    fn fail(&mut self, e: GpuError) {
        if !self.failed {
            self.failed = true;
            let _ = self.events.send(CompositorEvent::Failed(e));
        }
    }

    fn frame(&mut self) {
        let vp = Viewport {
            width: self.size.0,
            height: self.size.1,
            scroll_x: self.scroll.0,
            scroll_y: self.scroll.1,
        };
        if vp.width == 0 || vp.height == 0 {
            return;
        }
        // Ask for what the frame and its surroundings lack, once per tile.
        if let (Some(scene), Some(fonts)) = (self.compositor.scene().cloned(), self.fonts.clone()) {
            let keys: Vec<TileKey> = self
                .compositor
                .needed_tiles(vp, PREFETCH)
                .into_iter()
                .filter(|k| !self.requested.contains(k))
                .collect();
            if !keys.is_empty() {
                self.requested.extend(keys.iter().copied());
                let _ = self.raster.send(RasterJob {
                    scene,
                    fonts,
                    keys: self.requested.iter().copied().collect(),
                    viewport: vp,
                });
            }
        }
        let result = match &mut self.output {
            Output::Window(surface) => match surface.present(&mut self.compositor, vp) {
                Ok(Presented::Shown(drawn)) => Ok(Some(CompositorEvent::Presented(drawn))),
                Ok(Presented::Skipped) => Ok(None),
                Err(e) => Err(e),
            },
            Output::Offscreen => self.compositor.composite(vp).map(|composited| {
                Some(CompositorEvent::Frame {
                    composited,
                    viewport: vp,
                })
            }),
        };
        match result {
            Ok(Some(event)) => {
                let _ = self.events.send(event);
            }
            Ok(None) => {}
            Err(e) => self.fail(e),
        }
    }
}
