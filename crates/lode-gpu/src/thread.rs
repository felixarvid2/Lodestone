//! The compositor thread: scrolls and draws without the main thread.
//!
//! A [`CompositorThread`] owns a [`Compositor`] and its output (a [`WindowSurface`], or frames
//! sent back as images). The main thread commits scenes to it; the embedder's input thread
//! sends it scroll deltas. A delta scrolls the page at once, within the limit the last commit
//! gave, and the thread reports the new offset ([`CompositorEvent::Scrolled`]) for the view to
//! adopt. Until a commit says the view has seen every such offset ([`Commit::seen`]), commits
//! do not move the page back; after that the view leads again, wherever it scrolled.
//!
//! Tiles the frame lacks are rasterized on raster threads of its own (up to
//! [`MAX_RASTER_THREADS`], leaving a core for the rest) and drawn when they arrive; until then
//! they show the page background. The tiles in view go first, then the margin around it, and
//! tiles a scroll left behind before a raster thread took them are dropped.

use crate::plan::LayerKind;
use crate::rects::PreparedTile;
use crate::scene::{BoxScroll, Scene, TILE_SIZE, TileKey, Viewport};
use crate::surface::{Presented, WindowSurface};
use crate::{Composited, Compositor, Drawn, GpuError, NodeId};
use lode_text::FontContext;
use std::collections::{HashSet, VecDeque};
use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::{Arc, Condvar, Mutex, MutexGuard};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

/// Device pixels of tiles rasterized around the viewport, so a short scroll finds them ready.
pub const PREFETCH: u32 = TILE_SIZE;

/// After the usual viewport ahead, cover up to four recent steps in case
/// wheel deltas arrive together. Never look beyond a second viewport.
fn lookahead(y: i32, height: i32, [previous, delta]: [i32; 2], limit: i32) -> [i32; 2] {
    let towards = |distance: i32| {
        y.saturating_add(delta.signum() * distance)
            .clamp(0, limit.max(0))
    };
    // A single large jump (or a reversal) should not start extra raster work.
    let step = if previous.signum() == delta.signum() {
        previous.saturating_abs().min(delta.saturating_abs())
    } else {
        0
    };
    let span = step.saturating_mul(4).clamp(height, 2 * height);
    [towards(height), towards(span)]
}

/// How long a [`CompositorThread::smooth_wheel_at`] scroll takes (ease-out).
pub const SMOOTH_SCROLL: Duration = Duration::from_millis(150);

/// How long after a wheel that scrolled the page the next one at the same place does, too, even
/// if a box that takes wheels has come under the pointer by then: a page is not caught by the
/// boxes that pass during a scroll. As in Chromium, which latches a wheel's target.
const WHEEL_LATCH: Duration = Duration::from_millis(500);

/// How far (device px) the pointer may be from where that scroll began.
const WHEEL_LATCH_REACH: i32 = 10;

/// How often an animated scroll steps when no message wakes the thread first.
const ANIMATION_TICK: Duration = Duration::from_millis(8);

/// Most raster threads a [`CompositorThread`] starts.
pub const MAX_RASTER_THREADS: usize = 4;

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
    /// Regions that move with a sticky box (`PaintSnapshot::sticky_wheel_regions`): each is
    /// lower by its shift at the thread's offset, the shift's values in device px like the
    /// rectangle's.
    pub sticky_wheel_regions: Vec<((i32, i32, i32, i32), lode_layout::StickyShift)>,
    /// Regions in a fixed box (`PaintSnapshot::viewport_wheel_regions`): viewport rectangles
    /// in device px, which do not move with the offset.
    pub viewport_wheel_regions: Vec<(i32, i32, i32, i32)>,
}

impl std::fmt::Debug for Commit {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Commit")
            .field("generation", &self.scene.generation())
            .field("scroll", &self.scroll)
            .field("scroll_limit", &self.scroll_limit)
            .field("seen", &self.seen)
            .field("wheel_regions", &self.wheel_regions.len())
            .field("sticky_wheel_regions", &self.sticky_wheel_regions.len())
            .field("viewport_wheel_regions", &self.viewport_wheel_regions.len())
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
    /// The thread scrolled the container of a scroll layer (`lode_paint::ScrollLayer`) to
    /// `(scroll_x, scroll_y)` device px: tell the view (`View::scroll_layer_to`, in CSS px).
    BoxScrolled {
        /// The container's element.
        node: lode_dom::NodeId,
        /// Its new horizontal offset in device px.
        scroll_x: i32,
        /// Its new vertical offset in device px.
        scroll_y: i32,
        /// Counts the thread's scrolls (of the page and of boxes alike) from 1, as for
        /// [`CompositorEvent::Scrolled`].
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
        /// The horizontal delta.
        dx: i32,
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
    WheelAt {
        x: i32,
        y: i32,
        dx: i32,
        dy: i32,
        smooth: bool,
    },
    Glide(i32),
    GlideTo(i32),
    GlideBoxTo {
        node: NodeId,
        x: i32,
        y: i32,
    },
    KeyBox {
        node: NodeId,
        dy: i32,
        chain: bool,
    },
    Resize(u32, u32),
    Redraw,
    Tiles(Vec<PreparedTile>),
    Quit,
}

/// Tiles waiting for a raster thread.
#[derive(Default)]
struct RasterQueue {
    pending: Mutex<Pending>,
    ready: Condvar,
}

/// A scene to rasterize, its fonts and the viewport (for viewport layers).
type Job = (Arc<Scene>, Arc<FontContext>, Viewport);

#[derive(Default)]
struct Pending {
    /// The job the units belong to.
    job: Option<Job>,
    /// Each unit is rasterized in one go: a document tile, or the tiles of a viewport layer
    /// (painted once for the whole viewport) or of a live layer for one offset. The most
    /// urgent first.
    units: VecDeque<Vec<TileKey>>,
    stop: bool,
}

impl RasterQueue {
    fn lock(&self) -> MutexGuard<'_, Pending> {
        self.pending.lock().unwrap_or_else(|e| e.into_inner())
    }

    fn stop(&self) {
        self.lock().stop = true;
        self.ready.notify_all();
    }

    /// Queues the tiles of `needed` not in `requested` (and adds them to it), the `visible`
    /// ones first, and drops the queued tiles `needed` no longer has (from `requested` too).
    fn update(
        &self,
        job: Job,
        needed: &[TileKey],
        visible: &HashSet<TileKey>,
        requested: &mut HashSet<TileKey>,
    ) {
        let mut p = self.lock();
        let generation = job.0.generation();
        if !p
            .job
            .as_ref()
            .is_some_and(|j| j.0.generation() == generation)
        {
            // Units of another scene: the commit that replaced it cleared `requested`.
            p.units.clear();
        }
        let wanted: HashSet<TileKey> = needed.iter().copied().collect();
        let mut front = Vec::new();
        let mut back = Vec::new();
        for unit in p.units.drain(..) {
            if unit.iter().any(|k| visible.contains(k)) {
                front.push(unit);
            } else if unit.iter().any(|k| wanted.contains(k)) {
                back.push(unit);
            } else {
                for k in &unit {
                    requested.remove(k);
                }
            }
        }
        let mut viewport_units: Vec<Vec<TileKey>> = Vec::new();
        for &key in needed {
            if !requested.insert(key) {
                continue;
            }
            // A live layer's tiles are painted together for their offset, as a viewport
            // layer's are.
            let kind = job.0.plan().layers.get(key.layer as usize).map(|l| l.kind);
            let live = job
                .0
                .plan()
                .layers
                .get(key.layer as usize)
                .is_some_and(|l| l.live);
            if !live
                && matches!(
                    kind,
                    Some(LayerKind::Document | LayerKind::Sticky | LayerKind::Scroll)
                )
            {
                if visible.contains(&key) {
                    front.push(vec![key]);
                } else {
                    back.push(vec![key]);
                }
                continue;
            }
            match viewport_units.iter_mut().find(|u| u[0].layer == key.layer) {
                Some(unit) => unit.push(key),
                None => viewport_units.push(vec![key]),
            }
        }
        // A viewport layer covers the viewport: it is always in view.
        p.units = viewport_units
            .into_iter()
            .chain(front)
            .chain(back)
            .collect();
        p.job = Some(job);
        let any = !p.units.is_empty();
        drop(p);
        if any {
            self.ready.notify_all();
        }
    }

    /// The next unit to rasterize, waiting for one; `None` once stopped.
    fn take(&self) -> Option<(Job, Vec<TileKey>)> {
        let mut p = self.lock();
        loop {
            if p.stop {
                return None;
            }
            if let Some(job) = p.job.clone()
                && let Some(keys) = p.units.pop_front()
            {
                return Some((job, keys));
            }
            p = self.ready.wait(p).unwrap_or_else(|e| e.into_inner());
        }
    }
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

    /// As [`CompositorThread::glide_to`].
    pub fn glide_to(&self, y: i32) {
        let _ = self.tx.send(Msg::GlideTo(y));
    }

    /// As [`CompositorThread::glide_box_to`].
    pub fn glide_box_to(&self, node: NodeId, x: i32, y: i32) {
        let _ = self.tx.send(Msg::GlideBoxTo { node, x, y });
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
        let queue = Arc::new(RasterQueue::default());
        let count = std::thread::available_parallelism()
            .map_or(1, |n| n.get().saturating_sub(1))
            .clamp(1, MAX_RASTER_THREADS);
        let mut threads = Vec::with_capacity(count + 1);
        for i in 0..count {
            let worker_queue = Arc::clone(&queue);
            let tiles_tx = tx.clone();
            let spawned = std::thread::Builder::new()
                .name(format!("lode-gpu raster {i}"))
                .spawn(move || {
                    while let Some(((scene, fonts, vp), keys)) = worker_queue.take() {
                        let tiles = scene.prepare_tiles(&fonts, &keys, vp);
                        if tiles_tx.send(Msg::Tiles(tiles)).is_err() {
                            break;
                        }
                    }
                });
            match spawned {
                Ok(t) => threads.push(t),
                Err(e) => {
                    queue.stop();
                    for t in threads {
                        let _ = t.join();
                    }
                    return Err(GpuError::Device(format!(
                        "cannot start a raster thread: {e}"
                    )));
                }
            }
        }
        let stop_queue = Arc::clone(&queue);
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
                    sticky_regions: Vec::new(),
                    viewport_regions: Vec::new(),
                    scrolls: 0,
                    boxes: BoxScroll::default(),
                    fonts: None,
                    requested: HashSet::new(),
                    raster: queue,
                    events: event_tx,
                    waker,
                    failed: false,
                    glide: None,
                    box_glide: None,
                    latch: None,
                    steps: [0; 2],
                };
                state.run(rx);
            })
            .map_err(|e| GpuError::Device(format!("cannot start the compositor thread: {e}")));
        let main = match main {
            Ok(main) => main,
            Err(e) => {
                stop_queue.stop();
                for t in threads {
                    let _ = t.join();
                }
                return Err(e);
            }
        };
        threads.push(main);
        Ok(CompositorThread {
            tx,
            events,
            threads,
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
        self.wheel(x, y, 0, dy, false);
    }

    /// As [`wheel_at`](Self::wheel_at), but the page glides to its new offset over
    /// [`SMOOTH_SCROLL`] (for a wheel that moves in lines). Another wheel while it glides adds
    /// to where it is going.
    pub fn smooth_wheel_at(&self, x: i32, y: i32, dy: i32) {
        self.wheel(x, y, 0, dy, true);
    }

    /// A wheel of `(dx, dy)` device px at the viewport point `(x, y)`, gliding when `smooth`,
    /// as [`wheel_at`](Self::wheel_at) and [`smooth_wheel_at`](Self::smooth_wheel_at). The
    /// thread scrolls a scroll layer under the pointer along both axes; it hands a sideways
    /// wheel that moves no box to the view.
    pub fn wheel(&self, x: i32, y: i32, dx: i32, dy: i32, smooth: bool) {
        let _ = self.tx.send(Msg::WheelAt {
            x,
            y,
            dx,
            dy,
            smooth,
        });
    }

    /// Glides the page by `dy` device px over [`SMOOTH_SCROLL`] (from where a glide under way
    /// is going), if the last commit allows the thread to scroll: a scroll key the view need
    /// not see.
    pub fn smooth_scroll_by(&self, dy: i32) {
        let _ = self.tx.send(Msg::Glide(dy));
    }

    /// Glides the page to the offset `y` (device px, within the limit) over [`SMOOTH_SCROLL`],
    /// if the last commit allows the thread to scroll: a smooth scroll script asked for
    /// (`PaintSnapshot::glide`). A glide under way is replaced.
    pub fn glide_to(&self, y: i32) {
        let _ = self.tx.send(Msg::GlideTo(y));
    }

    /// Glides the scroll layer of box `node` to the offset `(x, y)` (device px, within its
    /// range) over [`SMOOTH_SCROLL`], if the last commit allows the thread to scroll: a smooth
    /// scroll of that box script asked for (`PaintSnapshot::box_glide`). A glide of another
    /// box under way ends at its target; nothing moves when the scene has no such layer.
    pub fn glide_box_to(&self, node: NodeId, x: i32, y: i32) {
        let _ = self.tx.send(Msg::GlideBoxTo { node, x, y });
    }

    /// Glides the scroll layer of box `node` by `dy` device px over [`SMOOTH_SCROLL`] (from
    /// where a glide of it under way is going), if the last commit allows the thread to
    /// scroll: a scroll key for a focused element in that box (`PaintSnapshot::key_box`).
    /// With `chain`, a box at its end hands the key to the boxes around it and the page, as a
    /// wheel over it does (ArrowDown, PageDown); without, only that box moves (Home, End).
    /// Nothing moves when the scene has no such layer.
    pub fn key_scroll_box(&self, node: NodeId, dy: i32, chain: bool) {
        let _ = self.tx.send(Msg::KeyBox { node, dy, chain });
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
    /// The last commit's [`Commit::sticky_wheel_regions`].
    sticky_regions: Vec<((i32, i32, i32, i32), lode_layout::StickyShift)>,
    /// The last commit's [`Commit::viewport_wheel_regions`].
    viewport_regions: Vec<(i32, i32, i32, i32)>,
    /// Scrolls this thread made (the `seq` of the last [`CompositorEvent::Scrolled`] or
    /// [`CompositorEvent::BoxScrolled`]).
    scrolls: u64,
    /// Where this thread scrolled scroll layers to, until the view has seen it.
    boxes: BoxScroll,
    fonts: Option<Arc<FontContext>>,
    /// Tiles queued for or taken by a raster thread, and not back yet.
    requested: HashSet<TileKey>,
    raster: Arc<RasterQueue>,
    events: Sender<CompositorEvent>,
    waker: Arc<dyn Fn() + Send + Sync>,
    failed: bool,
    /// A smooth wheel scroll under way.
    glide: Option<Glide>,
    /// A smooth wheel scroll of a scroll layer's box under way.
    box_glide: Option<BoxGlide>,
    /// The last wheel that scrolled the page, and where the first of its run was.
    latch: Option<(Instant, (i32, i32))>,
    /// Last two vertical steps actually taken (device pixels) for directional prefetch.
    steps: [i32; 2],
}

/// Whether a wheel at `at` goes on with the scroll of `latch` ([`State::latch`]).
fn latched((last, start): (Instant, (i32, i32)), at: (i32, i32), now: Instant) -> bool {
    let near = |a: i32, b: i32| a.abs_diff(b) <= WHEEL_LATCH_REACH.unsigned_abs();
    now.saturating_duration_since(last) < WHEEL_LATCH && near(start.0, at.0) && near(start.1, at.1)
}

/// [`Glide`]s of the box `node` along each axis (device px within the box); `last` is the
/// offset they last set.
#[derive(Clone, Copy, Debug, PartialEq)]
struct BoxGlide {
    node: NodeId,
    x: Glide,
    y: Glide,
    last: (i32, i32),
}

impl BoxGlide {
    /// Where the glide is going.
    fn to(&self) -> (i32, i32) {
        (self.x.to, self.y.to)
    }
}

/// A scroll from `from` to `to` (device px) over [`SMOOTH_SCROLL`] from `start`.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Glide {
    from: i32,
    to: i32,
    start: Instant,
}

impl Glide {
    /// The offset at `now` (ease-out cubic), and whether the glide is over.
    fn at(&self, now: Instant) -> (i32, bool) {
        let t =
            now.saturating_duration_since(self.start).as_secs_f32() / SMOOTH_SCROLL.as_secs_f32();
        if t >= 1.0 {
            return (self.to, true);
        }
        let eased = 1.0 - (1.0 - t).powi(3);
        let y = self.from as f32 + (self.to - self.from) as f32 * eased;
        (y.round() as i32, false)
    }
}

impl Drop for State {
    fn drop(&mut self) {
        // Also when the thread panics: the raster threads must not wait forever.
        self.raster.stop();
    }
}

impl State {
    fn run(&mut self, rx: Receiver<Msg>) {
        if let Output::Window(surface) = &mut self.output {
            surface.resize(&self.compositor, self.size.0, self.size.1);
        }
        loop {
            // While a glide is under way, wake up for its next step.
            let motion = self
                .compositor
                .scene()
                .is_some_and(|s| s.animating(Instant::now()));
            let first = if self.glide.is_some() || self.box_glide.is_some() || motion {
                match rx.recv_timeout(ANIMATION_TICK) {
                    Ok(msg) => Some(msg),
                    Err(mpsc::RecvTimeoutError::Timeout) => None,
                    Err(mpsc::RecvTimeoutError::Disconnected) => return,
                }
            } else {
                match rx.recv() {
                    Ok(msg) => Some(msg),
                    Err(_) => return,
                }
            };
            // Take everything queued, so a burst of wheel events makes one frame.
            let mut batch: Vec<Msg> = first.into_iter().collect();
            batch.extend(rx.try_iter());
            let mut draw = motion;
            for msg in batch {
                match msg {
                    Msg::Quit => return,
                    Msg::Commit(c) => {
                        self.commit(*c);
                        draw = true;
                    }
                    Msg::ScrollBy(dy) => draw |= self.scroll_by(dy),
                    Msg::WheelAt {
                        x,
                        y,
                        dx,
                        dy,
                        smooth,
                    } => draw |= self.wheel_at(x, y, (dx, dy), smooth),
                    Msg::Glide(dy) => self.glide_by(dy),
                    Msg::GlideTo(y) => {
                        let goal = self.glide.map_or(self.scroll.1, |g| g.to);
                        self.glide_by(y.saturating_sub(goal));
                    }
                    Msg::KeyBox { node, dy, chain } => draw |= self.key_box(node, dy, chain),
                    Msg::GlideBoxTo { node, x, y } => draw |= self.glide_box_to(node, (x, y)),
                    Msg::Resize(w, h) => {
                        self.size = (w, h);
                        if let Output::Window(surface) = &mut self.output {
                            surface.resize(&self.compositor, w, h);
                        }
                        draw = true;
                    }
                    Msg::Redraw => draw = true,
                    Msg::Tiles(mut tiles) => {
                        let generation = self.compositor.scene().map(|s| s.generation());
                        for t in tiles.iter().filter(|t| Some(t.generation) == generation) {
                            self.requested.remove(&t.key);
                        }
                        // Only a tile the frame lacks shows: one fetched ahead waits for the
                        // frame that scrolls to it (a window would present the same frame again,
                        // and wait a display frame for it).
                        let lacking: HashSet<TileKey> = self
                            .compositor
                            .needed_tiles(self.viewport(), 0)
                            .into_iter()
                            .collect();
                        draw |= tiles.iter().any(|t| lacking.contains(&t.key));
                        // Raster threads can finish out of order. An earlier scroll or
                        // resize must not evict a live tile for the current frame. Clear
                        // requests and schedule retries for missing tiles above even when
                        // the viewport changed while a worker held the job.
                        let vp = self.viewport().clamped();
                        if let Some(scene) = self.compositor.scene() {
                            tiles.retain(|t| {
                                t.viewport.is_none_or(|size| size == (vp.width, vp.height))
                                    && (t.key.at == vp.scroll_y
                                        || !scene
                                            .plan()
                                            .layers
                                            .get(t.key.layer as usize)
                                            .is_some_and(|layer| layer.live))
                            });
                        }
                        if !tiles.is_empty()
                            && let Err(e) = self.compositor.upload_prepared(tiles)
                        {
                            self.fail(e);
                        }
                    }
                }
            }
            draw |= self.step(Instant::now());
            if draw && !self.failed {
                self.frame();
            }
            (self.waker)();
        }
    }

    /// Moves a glide on to where it is at `now`; whether the offset changed.
    fn step(&mut self, now: Instant) -> bool {
        let mut moved = false;
        if let Some(b) = self.box_glide {
            let ((x, x_done), (y, y_done)) = (b.x.at(now), b.y.at(now));
            self.box_glide = (!(x_done && y_done)).then_some(BoxGlide { last: (x, y), ..b });
            moved |= self.set_box(b.node, (x, y));
        }
        if let Some(glide) = self.glide {
            let (y, done) = glide.at(now);
            if done {
                self.glide = None;
            }
            moved |= self.scroll_to(y);
        }
        moved
    }

    /// Ends a box glide at its goal; whether the offset changed.
    fn finish_box_glide(&mut self) -> bool {
        match self.box_glide.take() {
            Some(b) => self.set_box(b.node, b.to()),
            None => false,
        }
    }

    /// Scrolls the scroll layer of `node` to `(x, y)` (device px, within its range) and reports
    /// it; whether the offset changed. `false` when no layer of the scene is that box's.
    fn set_box(&mut self, node: NodeId, (x, y): (i32, i32)) -> bool {
        let Some(scene) = self.compositor.scene().cloned() else {
            return false;
        };
        let Some(layer) = (0..scene.plan().layers.len())
            .find(|&i| scene.scroll_layer(i).is_some_and(|s| s.node == node))
        else {
            self.box_glide = self.box_glide.filter(|b| b.node != node);
            return false;
        };
        let (max_x, max_y) = scene.box_max(layer);
        let to = (x.clamp(0, max_x), y.clamp(0, max_y));
        if to == scene.box_offset(layer, &self.boxes) {
            return false;
        }
        self.boxes.insert(node, to);
        self.compositor.set_box_scroll(self.boxes.clone());
        self.scrolls += 1;
        let _ = self.events.send(CompositorEvent::BoxScrolled {
            node,
            scroll_x: to.0,
            scroll_y: to.1,
            seq: self.scrolls,
        });
        true
    }

    fn commit(&mut self, c: Commit) {
        let same = self
            .compositor
            .scene()
            .is_some_and(|s| s.generation() == c.scene.generation());
        if !same {
            self.requested.clear();
        }
        let scene = Arc::clone(&c.scene);
        self.compositor.set_scene(c.scene);
        self.fonts = c.fonts;
        if let Some(fonts) = self.fonts.clone() {
            self.compositor.prepare_masks(&fonts);
        }
        // The boxes this thread scrolled stay where it put them until the view has seen it
        // (within their new range); after that the commit's offsets lead.
        if c.seen >= self.scrolls || c.scroll_limit.is_none() {
            self.boxes.clear();
            // A view that moved a gliding box elsewhere (or lost it) stops the glide.
            if let Some(b) = self.box_glide {
                let painted = (0..scene.plan().layers.len())
                    .find(|&i| scene.scroll_layer(i).is_some_and(|s| s.node == b.node))
                    .map(|i| scene.box_offset(i, &self.boxes));
                let moved =
                    |(x, y): (i32, i32)| (x - b.last.0).abs() > 1 || (y - b.last.1).abs() > 1;
                if c.scroll_limit.is_none() || painted.is_none_or(moved) {
                    self.box_glide = None;
                }
            }
        } else if !self.boxes.is_empty() {
            let mut kept = BoxScroll::default();
            for i in 0..scene.plan().layers.len() {
                if let Some(node) = scene.scroll_layer(i).map(|s| s.node)
                    && let Some(&(x, y)) = self.boxes.get(&node)
                {
                    let (max_x, max_y) = scene.box_max(i);
                    kept.insert(node, (x.clamp(0, max_x), y.clamp(0, max_y)));
                }
            }
            self.boxes = kept;
        }
        self.compositor.set_box_scroll(self.boxes.clone());
        self.limit = c.scroll_limit;
        self.regions = c.wheel_regions;
        self.sticky_regions = c.sticky_wheel_regions;
        self.viewport_regions = c.viewport_wheel_regions;
        self.scroll.0 = c.scroll.0;
        match self.limit {
            // The view has not adopted this thread's latest offset: keep it, within the new
            // limit (the view adopts it and commits it later).
            Some(max) if c.seen < self.scrolls => {
                self.scroll.1 = self.scroll.1.clamp(0, max.max(0));
            }
            // The view saw every scroll (or scrolls the page itself): it leads.
            _ => {
                // A view that moved the page elsewhere stops a glide (a pixel of rounding
                // between device and CSS px does not).
                if self.limit.is_none() || (c.scroll.1 - self.scroll.1).abs() > 1 {
                    self.glide = None;
                    self.steps = [0; 2];
                }
                self.scroll.1 = c.scroll.1;
            }
        }
    }

    /// A wheel at the viewport point `(x, y)`: scrolls unless the view must take it; whether
    /// the offset changed.
    fn wheel_at(&mut self, x: i32, y: i32, (dx, dy): (i32, i32), smooth: bool) -> bool {
        let (px, py) = (
            x as i64 + self.scroll.0 as i64,
            y as i64 + self.scroll.1 as i64,
        );
        let inside = |(x0, y0, x1, y1): (i32, i32, i32, i32), dy: i64| {
            (x0 as i64..x1 as i64).contains(&px) && (y0 as i64 + dy..y1 as i64 + dy).contains(&py)
        };
        let over_box = self.regions.iter().any(|&r| inside(r, 0))
            // A viewport region is where it is whatever the offset.
            || self.viewport_regions.iter().any(|&(x0, y0, x1, y1)| {
                (x0..x1).contains(&x) && (y0..y1).contains(&y)
            })
            || self.sticky_regions.iter().any(|&(r, shift)| {
                // Rounded as the rasterizer rounds the box's shift.
                inside(r, shift.at(self.scroll.1 as f32).round() as i64)
            });
        if let Some(latch) = self.latch {
            let goal = self.glide.map_or(self.scroll.1, |g| g.to);
            let moves = self
                .limit
                .is_some_and(|max| goal.saturating_add(dy).clamp(0, max) != goal);
            if dx == 0 && moves && latched(latch, (x, y), Instant::now()) {
                return self.page_wheel(x, y, (dx, dy), smooth, false);
            }
            self.latch = None;
        }
        let wheel = |taken| CompositorEvent::Wheel {
            x,
            y,
            dx,
            dy,
            taken,
        };
        // A scroll layer under the pointer scrolls first, on this thread, then the boxes it is
        // inside; past their ends the wheel goes on to the page unless a box keeps it.
        if self.limit.is_some()
            && let Some(scene) = self.compositor.scene().cloned()
            && let Some(layer) = scene.scroll_layer_at(x, y, self.scroll, &self.boxes)
        {
            let mut moved = false;
            // What is left of the wheel, and whether a box took some of it.
            let mut rest = (dx, dy);
            let mut taken = false;
            for box_ in scene.scroll_chain(layer).iter().rev() {
                // Another box's glide ends where it was going.
                if self.box_glide.is_some_and(|b| b.node != box_.node) {
                    moved |= self.finish_box_glide();
                }
                let now = scene.scroll_box_offset(box_, &self.boxes);
                let from = self.box_glide.map_or(now, |b| b.to());
                let (max_x, max_y) = scene.scroll_box_max(box_);
                let to = (
                    from.0.saturating_add(rest.0).clamp(0, max_x),
                    from.1.saturating_add(rest.1).clamp(0, max_y),
                );
                if to != from {
                    if !taken {
                        let _ = self.events.send(wheel(true));
                        taken = true;
                    }
                    if smooth {
                        let start = Instant::now();
                        let glide = |from, to| Glide { from, to, start };
                        self.box_glide = Some(BoxGlide {
                            node: box_.node,
                            x: glide(now.0, to.0),
                            y: glide(now.1, to.1),
                            last: now,
                        });
                    } else {
                        self.box_glide = None;
                        moved |= self.set_box(box_.node, to);
                    }
                    // The vertical part of a diagonal wheel that the box cannot take (a
                    // carousel) goes on to the boxes around it and the page, as browsers chain
                    // each axis; a sideways part the box cannot take is dropped (the page does
                    // not scroll sideways here).
                    if rest.1 != 0 && to.1 == from.1 && box_.chain {
                        rest = (0, rest.1);
                        continue;
                    }
                    return moved;
                }
                if taken {
                    // The vertical rest stops at a box that keeps it.
                    if !box_.chain {
                        return moved;
                    }
                    continue;
                }
                // The page does not scroll sideways on this thread: the view takes a sideways
                // wheel the box cannot move with (and follows `overscroll-behavior-x`).
                if rest.0 != 0 {
                    let _ = self.events.send(wheel(false));
                    return moved;
                }
                if !box_.chain {
                    let _ = self.events.send(wheel(true));
                    return moved;
                }
            }
            if taken {
                if rest.1 != 0 && !over_box && scene.threaded() {
                    if smooth {
                        self.glide_by(rest.1);
                    } else {
                        moved |= self.scroll_by(rest.1);
                    }
                }
                return moved;
            }
            // At their ends the wheel chains on as if there were no layer: to the view when a
            // region is under the pointer (a box's own, whose chain the view follows).
            return self.page_wheel(x, y, (0, dy), smooth, over_box) | moved;
        }
        self.page_wheel(x, y, (dx, dy), smooth, over_box)
    }

    /// A scroll key for the scroll layer of box `node` ([`CompositorThread::key_scroll_box`]):
    /// the first box from it outwards that can move glides there (what it cannot take is
    /// dropped), and past the ends of all of them the page glides, with `chain`; whether an
    /// offset changed.
    /// Starts a glide of the scroll layer of `node` to `to` (see
    /// [`CompositorThread::glide_box_to`]); whether a glide of another box it ended moved.
    fn glide_box_to(&mut self, node: NodeId, to: (i32, i32)) -> bool {
        if self.limit.is_none() {
            return false;
        }
        let Some(scene) = self.compositor.scene().cloned() else {
            return false;
        };
        let Some(layer) = (0..scene.plan().layers.len())
            .find(|&i| scene.scroll_chain(i).last().is_some_and(|b| b.node == node))
        else {
            return false;
        };
        let Some(box_) = scene.scroll_chain(layer).last().copied() else {
            return false;
        };
        let mut moved = false;
        if self.box_glide.is_some_and(|b| b.node != node) {
            moved |= self.finish_box_glide();
        }
        let now = scene.scroll_box_offset(&box_, &self.boxes);
        let (max_x, max_y) = scene.scroll_box_max(&box_);
        let to = (to.0.clamp(0, max_x), to.1.clamp(0, max_y));
        if to == now {
            self.box_glide = None;
            return moved;
        }
        let start = Instant::now();
        self.box_glide = Some(BoxGlide {
            node,
            x: Glide {
                from: now.0,
                to: to.0,
                start,
            },
            y: Glide {
                from: now.1,
                to: to.1,
                start,
            },
            last: now,
        });
        moved
    }

    fn key_box(&mut self, node: NodeId, dy: i32, chain: bool) -> bool {
        if self.limit.is_none() {
            return false;
        }
        let Some(scene) = self.compositor.scene().cloned() else {
            return false;
        };
        let Some(layer) = (0..scene.plan().layers.len())
            .find(|&i| scene.scroll_chain(i).last().is_some_and(|b| b.node == node))
        else {
            return false;
        };
        let mut moved = false;
        for box_ in scene.scroll_chain(layer).iter().rev() {
            if self.box_glide.is_some_and(|b| b.node != box_.node) {
                moved |= self.finish_box_glide();
            }
            let now = scene.scroll_box_offset(box_, &self.boxes);
            let from = self.box_glide.map_or(now, |b| b.to());
            let (_, max_y) = scene.scroll_box_max(box_);
            let to = from.1.saturating_add(dy).clamp(0, max_y);
            if to != from.1 {
                let start = Instant::now();
                self.box_glide = Some(BoxGlide {
                    node: box_.node,
                    x: Glide {
                        from: now.0,
                        to: from.0,
                        start,
                    },
                    y: Glide {
                        from: now.1,
                        to,
                        start,
                    },
                    last: now,
                });
                return moved;
            }
            if !chain || !box_.chain {
                return moved;
            }
        }
        if scene.threaded() {
            self.glide_by(dy);
        }
        moved
    }

    /// The page's part of [`wheel_at`](Self::wheel_at): scrolls unless the pointer is
    /// `over_box` (the view must take the wheel); whether the offset changed.
    /// A sideways wheel (`dx` other than 0) goes to the view.
    fn page_wheel(
        &mut self,
        x: i32,
        y: i32,
        (dx, dy): (i32, i32),
        smooth: bool,
        over_box: bool,
    ) -> bool {
        let taken = !over_box
            && dx == 0
            && self.limit.is_some()
            && self.compositor.scene().is_some_and(|s| s.threaded());
        let _ = self.events.send(CompositorEvent::Wheel {
            x,
            y,
            dx,
            dy,
            taken,
        });
        if !taken {
            return false;
        }
        let now = Instant::now();
        let start = self
            .latch
            .filter(|&latch| latched(latch, (x, y), now))
            .map_or((x, y), |(_, start)| start);
        self.latch = Some((now, start));
        if !smooth {
            return self.scroll_by(dy);
        }
        self.glide_by(dy);
        false
    }

    /// Starts a glide from here to where the page was going plus `dy`, if the thread may
    /// scroll.
    fn glide_by(&mut self, dy: i32) {
        let Some(max) = self.limit else {
            return;
        };
        if !self.compositor.scene().is_some_and(|s| s.threaded()) {
            return;
        }
        let goal = self
            .glide
            .map_or(self.scroll.1, |g| g.to)
            .saturating_add(dy);
        let to = goal.clamp(0, max.max(0));
        self.glide = (to != self.scroll.1).then(|| Glide {
            from: self.scroll.1,
            to,
            start: Instant::now(),
        });
    }

    /// Scrolls by `dy` within the limit (from where a glide was going, which it ends);
    /// whether the offset changed.
    fn scroll_by(&mut self, dy: i32) -> bool {
        let from = self.glide.take().map_or(self.scroll.1, |g| g.to);
        self.scroll_to(from.saturating_add(dy))
    }

    /// Scrolls to `y` within the limit and reports it; whether the offset changed.
    fn scroll_to(&mut self, y: i32) -> bool {
        let Some(max) = self.limit else {
            self.glide = None;
            return false;
        };
        if !self.compositor.scene().is_some_and(|s| s.threaded()) {
            self.glide = None;
            return false;
        }
        let y = y.clamp(0, max.max(0));
        if y == self.scroll.1 {
            return false;
        }
        self.steps = [self.steps[1], y.saturating_sub(self.scroll.1)];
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

    /// The viewport at the thread's scroll offset.
    fn viewport(&self) -> Viewport {
        Viewport {
            width: self.size.0,
            height: self.size.1,
            scroll_x: self.scroll.0,
            scroll_y: self.scroll.1,
        }
    }

    fn frame(&mut self) {
        let vp = self.viewport();
        if vp.width == 0 || vp.height == 0 {
            return;
        }
        // Ask for what the frame and its surroundings lack, once per tile, then what lies
        // ahead of a scroll.
        if let (Some(scene), Some(fonts)) = (self.compositor.scene().cloned(), self.fonts.clone()) {
            let needed = if let Some(limit) = self.limit
                && self.steps[1] != 0
                && scene.threaded()
            {
                let offsets = lookahead(vp.scroll_y, vp.clamped().height as i32, self.steps, limit);
                self.compositor.needed_for_scroll(vp, PREFETCH, offsets)
            } else {
                self.compositor.needed_tiles(vp, PREFETCH)
            };
            let visible: HashSet<TileKey> =
                self.compositor.needed_tiles(vp, 0).into_iter().collect();
            self.raster
                .update((scene, fonts, vp), &needed, &visible, &mut self.requested);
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

#[cfg(test)]
mod tests {
    use super::*;
    use lode_paint::DisplayList;

    fn key(col: i32, row: i32) -> TileKey {
        TileKey {
            layer: 0,
            col,
            row,
            at: 0,
        }
    }

    #[test]
    fn fast_steps_extend_lookahead_only_in_the_scroll_direction_and_within_bounds() {
        assert_eq!(lookahead(2000, 800, [100, 400], 8000), [2800, 2800]);
        assert_eq!(lookahead(2000, 800, [-400, 400], 8000), [2800, 2800]);
        assert_eq!(lookahead(2000, 800, [300, 900], 8000), [2800, 3200]);
        assert_eq!(lookahead(2000, 800, [100; 2], 8000), [2800, 2800]);
        assert_eq!(lookahead(2000, 800, [300; 2], 8000), [2800, 3200]);
        assert_eq!(lookahead(2000, 800, [-300; 2], 8000), [1200, 800]);
        assert_eq!(lookahead(2000, 800, [i32::MIN; 2], 8000), [1200, 400]);
        assert_eq!(lookahead(150, 800, [-300; 2], 8000), [0, 0]);
        assert_eq!(lookahead(7500, 800, [300; 2], 8000), [8000, 8000]);
        assert_eq!(
            lookahead(i32::MAX, 800, [i32::MAX; 2], i32::MAX),
            [i32::MAX; 2]
        );
    }

    #[test]
    fn a_glide_eases_out_to_its_goal() {
        let start = Instant::now();
        let g = Glide {
            from: 100,
            to: 300,
            start,
        };
        assert_eq!(g.at(start), (100, false));
        // Ease-out: past the middle of the way at half the time.
        let (half, done) = g.at(start + SMOOTH_SCROLL / 2);
        assert!(!done && half > 200 && half < 300, "{half}");
        assert_eq!(g.at(start + SMOOTH_SCROLL), (300, true));
        assert_eq!(g.at(start + SMOOTH_SCROLL * 3), (300, true));
        // Upwards too.
        let up = Glide {
            from: 300,
            to: 100,
            start,
        };
        let (y, _) = up.at(start + SMOOTH_SCROLL / 2);
        assert!(y < 200 && y > 100, "{y}");
    }

    #[test]
    fn the_raster_queue_takes_visible_tiles_first_and_drops_tiles_left_behind() {
        let scene = Arc::new(Scene::new(
            Arc::new(DisplayList {
                background: lode_css::Color::WHITE,
                items: Vec::new(),
            }),
            1.0,
            false,
            (0, 0),
        ));
        let fonts = Arc::new(FontContext::with_bundled_fonts());
        let vp = Viewport {
            width: 256,
            height: 256,
            scroll_x: 0,
            scroll_y: 0,
        };
        let queue = RasterQueue::default();
        let mut requested = HashSet::new();
        let job = || (Arc::clone(&scene), Arc::clone(&fonts), vp);
        // Row 1 is the margin, row 0 in view: row 0 goes first.
        let visible: HashSet<TileKey> = [key(0, 0)].into();
        queue.update(job(), &[key(0, 1), key(0, 0)], &visible, &mut requested);
        let order: Vec<_> = queue.lock().units.iter().map(|u| u[0]).collect();
        assert_eq!(order, vec![key(0, 0), key(0, 1)]);
        // Scrolled on: row 1 is in view, row 2 the margin, row 0 no longer needed.
        let visible: HashSet<TileKey> = [key(0, 1)].into();
        queue.update(job(), &[key(0, 1), key(0, 2)], &visible, &mut requested);
        let order: Vec<_> = queue.lock().units.iter().map(|u| u[0]).collect();
        assert_eq!(order, vec![key(0, 1), key(0, 2)]);
        assert_eq!(requested, [key(0, 1), key(0, 2)].into());
        // A raster thread takes the visible one first; a stopped queue gives nothing.
        assert_eq!(queue.take().map(|t| t.1), Some(vec![key(0, 1)]));
        queue.stop();
        assert!(queue.take().is_none());
    }
}
