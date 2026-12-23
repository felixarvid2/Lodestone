//! Window mode: a winit window showing `View::render()` through softbuffer, or with `--gpu`
//! the view's paint snapshot through the wgpu compositor (see the `gpu` module).

use crate::gpu::KeyScroll;
use std::num::NonZeroU32;
use std::sync::{Arc, Mutex, mpsc};
use std::time::Instant;

use lodestone::{
    Cursor, InputEvent, Key as EngineKey, Modifiers, PointerButton, View, ViewConfig, ViewEvent,
};
use winit::application::ApplicationHandler;
use winit::dpi::PhysicalSize;
use winit::event::{ElementState, MouseButton, MouseScrollDelta, WindowEvent};
use winit::event_loop::{ActiveEventLoop, ControlFlow, EventLoop};
use winit::keyboard::{Key, ModifiersState, NamedKey};
use winit::window::{CursorIcon, Window, WindowId};

/// Why the event loop was woken from another thread.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Wake {
    /// The view has work (timers, loads).
    View,
    /// The compositor thread has news (a scroll offset, a failure).
    Compositor,
    /// The view's worker reported after a batch of operations.
    Report,
}

/// Pixels scrolled per mouse-wheel line (CSS px); keys scroll in the engine.
const LINE_PX: f32 = 40.0;

/// A wheel whose sideways part is at most this share of its vertical part scrolls vertically
/// only: a touchpad's fingers never move quite straight (a scroll rail, as browsers lock a
/// gesture to its main axis).
const RAIL: f32 = 0.25;

/// The deltas a wheel scrolls by: `(dx, dy)`, with `dx` dropped when it is within [`RAIL`] of
/// a vertical wheel.
fn railed(dx: f32, dy: f32) -> (f32, f32) {
    match dx.abs() <= dy.abs() * RAIL {
        true => (0.0, dy),
        false => (dx, dy),
    }
}

// A View contains a thread-local JS heap. Only owned inputs, events and
// rendered frames cross the boundary.
type Operation = Box<dyn FnOnce(&mut View) + Send>;
enum WindowView {
    Local(Box<View>),
    /// The view on its worker thread. The window posts operations without waiting and reads
    /// what the worker reports after each batch, so a busy script never holds up the window
    /// (and its wheels for the compositor thread).
    Worker(Worker),
}

struct Worker {
    tx: mpsc::Sender<Operation>,
    shared: Arc<Mutex<Shared>>,
    reports: mpsc::Receiver<Report>,
    /// The pointer move posted last, while nothing was posted after it: later moves replace
    /// it until the worker takes it, so a busy worker sees only the latest.
    last_move: Option<Arc<Mutex<Option<InputEvent>>>>,
    /// Inputs and commands posted that may change what keys do (all but pointer moves and
    /// the compositor's wheels and offsets), counted.
    epoch: u64,
}

/// What the window and the view's worker share.
#[derive(Default)]
struct Shared {
    posted: Posted,
    /// While the GPU presents: the worker commits the page after each batch.
    committer: Option<crate::gpu::SharedCommitter>,
    /// Wakes the window when a report is ready.
    notify: Option<Arc<dyn Fn() + Send + Sync>>,
    /// Operations posted and not started.
    queued: usize,
    /// The [`Worker::epoch`] of the last such input the view has taken.
    done_epoch: u64,
}

/// What the view had to say after a batch of operations (what `sync_events` reads).
struct Report {
    bitmap: Option<lodestone::CursorBitmap>,
    caret: bool,
    find: Option<lode_ipc::FindCount>,
    next_wakeup: Option<Instant>,
    title: String,
    events: Vec<ViewEvent>,
    /// `View::effective_scale`, for wheel deltas in pixels.
    scale: f32,
}

impl Report {
    fn of(view: &mut View) -> Report {
        let status = view.pump(Instant::now());
        let events = view.drain_events();
        let bitmap = events
            .iter()
            .any(|e| matches!(e, ViewEvent::CursorChanged { .. }))
            .then(|| view.cursor_image())
            .flatten();
        Report {
            bitmap,
            caret: view.caret_browsing(),
            find: crate::find::count(view),
            next_wakeup: status.next_wakeup,
            title: view.title().unwrap_or_default(),
            events,
            scale: view.effective_scale(),
        }
    }
}

/// What the compositor thread did that the view has not seen yet.
#[derive(Default)]
struct Posted {
    /// The wheel it scrolled for, coalesced: the last pointer position and the summed deltas
    /// (CSS px). The page's listeners still see it, though none of them may cancel it.
    wheel: Option<(f32, f32, f32, f32)>,
    /// The page offset it scrolled to, and the scroll's `seq`.
    scroll_y: Option<(f32, u64)>,
    /// The offsets `(x, y)` it scrolled boxes to (the last for each box), and the latest `seq`.
    boxes: Vec<(lode_gpu::NodeId, (f32, f32))>,
    box_seq: Option<u64>,
}

impl Posted {
    fn wheel(&mut self, x: f32, y: f32, dx: f32, dy: f32) {
        let (sx, sy) = self.wheel.map_or((0.0, 0.0), |w| (w.2, w.3));
        self.wheel = Some((x, y, sx + dx, sy + dy));
    }

    /// Has `view` take this up: the wheel event first, then the offset. The `seq` of the
    /// offset it adopted, if any.
    fn apply(self, view: &mut View) -> Option<u64> {
        if let Some((x, y, dx, dy)) = self.wheel {
            view.wheel_scrolled_at(x, y, dx, dy);
        }
        for (node, (x, y)) in self.boxes {
            view.scroll_layer_to(node, x, y);
        }
        if let Some((y, _)) = self.scroll_y {
            view.scroll_page_to(y);
        }
        match (self.scroll_y.map(|(_, seq)| seq), self.box_seq) {
            (Some(a), Some(b)) => Some(a.max(b)),
            (a, b) => a.or(b),
        }
    }

    fn scrolled_box(&mut self, node: lode_gpu::NodeId, to: (f32, f32), seq: u64) {
        match self.boxes.iter_mut().find(|(n, _)| *n == node) {
            Some(slot) => slot.1 = to,
            None => self.boxes.push((node, to)),
        }
        self.box_seq = Some(seq);
    }
}

impl WindowView {
    /// Runs `f` on the view and waits for its result.
    fn call<R: Send + 'static>(&mut self, f: impl FnOnce(&mut View) -> R + Send + 'static) -> R {
        match self {
            Self::Local(view) => f(view),
            Self::Worker(w) => {
                let (reply, result) = mpsc::sync_channel(1);
                w.send(Box::new(move |view| {
                    let _ = reply.send(f(view));
                }));
                result.recv().expect("view worker stopped")
            }
        }
    }

    /// Runs `f` on the view without waiting (at once for a local view).
    fn post(&mut self, f: impl FnOnce(&mut View) + Send + 'static) {
        match self {
            Self::Local(view) => f(view),
            Self::Worker(w) => w.send_marked(Box::new(f)),
        }
    }

    /// The inputs posted so far that may change what keys do; a commit painted after the view
    /// took them all carries the same count. Always 0 for a local view, which takes each at
    /// once.
    fn epoch(&self) -> u64 {
        match self {
            Self::Local(_) => 0,
            Self::Worker(w) => w.epoch,
        }
    }

    /// Sends input to the view without waiting; consecutive pointer moves are coalesced.
    fn post_input(&mut self, event: InputEvent) {
        let Self::Worker(w) = self else {
            return self.post(move |v| v.send_input(event));
        };
        if matches!(event, InputEvent::PointerMove { .. }) {
            if let Some(slot) = &w.last_move {
                let mut slot = slot.lock().unwrap_or_else(|e| e.into_inner());
                if slot.is_some() {
                    *slot = Some(event);
                    return;
                }
            }
            let slot = Arc::new(Mutex::new(Some(event)));
            let taken = Arc::clone(&slot);
            w.send(Box::new(move |v| {
                let event = taken.lock().unwrap_or_else(|e| e.into_inner()).take();
                if let Some(event) = event {
                    v.send_input(event);
                }
            }));
            w.last_move = Some(slot);
            return;
        }
        w.send_marked(Box::new(move |v| v.send_input(event)));
    }

    /// Has the worker run a batch (and report) if nothing is queued; nothing for a local view.
    fn nudge(&mut self) {
        if let Self::Worker(w) = self
            && w.lock().queued == 0
        {
            w.send(Box::new(|_| {}));
        }
    }

    /// Has the view adopt the page offset `scroll_y` (CSS px) the compositor scrolled to
    /// (`seq`), without waiting for it: a busy worker adopts it before its next operation.
    fn post_scroll(&mut self, scroll_y: f32, seq: u64) {
        match self {
            Self::Local(view) => view.scroll_page_to(scroll_y),
            Self::Worker(w) => {
                w.lock().posted.scroll_y = Some((scroll_y, seq));
                self.nudge();
            }
        }
    }

    /// Has the view adopt the offset `y` (CSS px) the compositor scrolled box `node` to
    /// (`seq`), without waiting for it, as [`post_scroll`](Self::post_scroll) does.
    fn post_box_scroll(&mut self, node: lode_gpu::NodeId, (x, y): (f32, f32), seq: u64) {
        match self {
            Self::Local(view) => view.scroll_layer_to(node, x, y),
            Self::Worker(w) => {
                w.lock().posted.scrolled_box(node, (x, y), seq);
                self.nudge();
            }
        }
    }

    /// Tells the view's listeners of a wheel at `(x, y)` that the compositor thread scrolled
    /// for, without waiting for a busy worker (such wheels are coalesced).
    fn post_wheel(&mut self, x: f32, y: f32, dx: f32, dy: f32) {
        match self {
            Self::Local(view) => view.wheel_scrolled_at(x, y, dx, dy),
            Self::Worker(w) => {
                w.lock().posted.wheel(x, y, dx, dy);
                self.nudge();
            }
        }
    }

    /// Lets the worker commit to the compositor (`None`: the CPU presents). A local view is
    /// committed by the window.
    fn set_committer(&mut self, committer: Option<crate::gpu::SharedCommitter>) {
        if let Self::Worker(w) = self {
            w.lock().committer = committer;
            self.nudge();
        }
    }

    fn is_worker(&self) -> bool {
        matches!(self, Self::Worker(_))
    }
}

impl Worker {
    fn lock(&self) -> std::sync::MutexGuard<'_, Shared> {
        self.shared.lock().unwrap_or_else(|e| e.into_inner())
    }

    fn send(&mut self, op: Operation) {
        self.last_move = None;
        self.lock().queued += 1;
        self.tx.send(op).expect("view worker stopped");
    }

    /// Sends `op` as a new [`epoch`](Self::epoch).
    fn send_marked(&mut self, op: Operation) {
        self.epoch += 1;
        let epoch = self.epoch;
        let shared = Arc::clone(&self.shared);
        self.send(Box::new(move |v| {
            op(v);
            shared.lock().unwrap_or_else(|e| e.into_inner()).done_epoch = epoch;
        }));
    }
}

/// The worker's loop: runs the operations queued, then reports (and commits) once per batch.
fn work(
    mut view: View,
    commands: mpsc::Receiver<Operation>,
    shared: &Mutex<Shared>,
    reports: &mpsc::Sender<Report>,
) {
    let lock = || shared.lock().unwrap_or_else(|e| e.into_inner());
    // The `seq` of the last compositor offset the view adopted.
    let mut adopted = 0;
    while let Ok(first) = commands.recv() {
        let mut next = Some(first);
        while let Some(op) = next.take() {
            let posted = {
                let mut s = lock();
                s.queued = s.queued.saturating_sub(1);
                std::mem::take(&mut s.posted)
            };
            adopted = posted.apply(&mut view).unwrap_or(adopted);
            op(&mut view);
            next = commands.try_recv().ok();
        }
        let report = Report::of(&mut view);
        let (committer, notify, epoch) = {
            let s = lock();
            (s.committer.clone(), s.notify.clone(), s.done_epoch)
        };
        if let Some(c) = committer {
            let snapshot = view.paint_snapshot();
            c.lock()
                .unwrap_or_else(|e| e.into_inner())
                .commit(snapshot, adopted, epoch);
        }
        if reports.send(report).is_err() {
            break;
        }
        if let Some(notify) = notify {
            notify();
        }
    }
}

pub fn run(options: &crate::Options) -> Result<(), String> {
    if !options.enable_javascript {
        return show(
            WindowView::Local(Box::new(crate::load_view(options)?)),
            options,
        );
    }
    let (send, commands) = mpsc::channel::<Operation>();
    let (report_tx, reports) = mpsc::channel::<Report>();
    let shared = Arc::new(Mutex::new(Shared::default()));
    let worker_shared = Arc::clone(&shared);
    let (ready, started) = mpsc::sync_channel(0);
    std::thread::scope(|scope| {
        let worker = std::thread::Builder::new()
            .stack_size(crate::SCRIPT_STACK_BYTES)
            .spawn_scoped(scope, move || {
                let view = match crate::load_view(options) {
                    Ok(view) => view,
                    Err(error) => {
                        let _ = ready.send(Err(error));
                        return;
                    }
                };
                if ready.send(Ok(())).is_err() {
                    return;
                }
                work(view, commands, &worker_shared, &report_tx);
            })
            .map_err(|e| format!("cannot start script thread: {e}"))?;
        started
            .recv()
            .map_err(|_| "view worker failed to start")??;
        let view = WindowView::Worker(Worker {
            tx: send,
            shared,
            reports,
            last_move: None,
            epoch: 0,
        });
        let result = show(view, options);
        worker.join().map_err(|_| "view worker panicked")?;
        result
    })
}

fn show(mut view: WindowView, options: &crate::Options) -> Result<(), String> {
    let event_loop = EventLoop::<Wake>::with_user_event()
        .build()
        .map_err(|e| format!("cannot create event loop: {e}"))?;
    let proxy = event_loop.create_proxy();
    if let WindowView::Worker(w) = &view {
        let proxy = event_loop.create_proxy();
        w.lock().notify = Some(Arc::new(move || {
            let _ = proxy.send_event(Wake::Report);
        }));
    }
    view.call(move |v| {
        v.set_waker(Arc::new(move || {
            let _ = proxy.send_event(Wake::View);
        }))
    });
    let mut app = App {
        pending_cursor: None,
        caret: false,
        find: Default::default(),
        proxy: event_loop.create_proxy(),
        view,
        print_events: options.events,
        want_gpu: options.gpu,
        gfx: None,
        modifiers: ModifiersState::empty(),
        pointer: (0.0, 0.0),
        error: None,
        next_wakeup: None,
        scale: 1.0,
    };
    event_loop
        .run_app(&mut app)
        .map_err(|e| format!("event loop error: {e}"))?;
    app.error.map_or(Ok(()), Err)
}

enum Presenter {
    Cpu(softbuffer::Surface<Arc<Window>, Arc<Window>>),
    Gpu(Box<crate::gpu::GpuPresenter>),
}

struct Gfx {
    window: Arc<Window>,
    presenter: Presenter,
}

fn cpu_presenter(window: &Arc<Window>) -> Result<Presenter, String> {
    let context = softbuffer::Context::new(Arc::clone(window))
        .map_err(|e| format!("cannot create graphics context: {e}"))?;
    let surface = softbuffer::Surface::new(&context, Arc::clone(window))
        .map_err(|e| format!("cannot create surface: {e}"))?;
    Ok(Presenter::Cpu(surface))
}

struct App {
    pending_cursor: Option<lodestone::CursorBitmap>,
    caret: bool,
    find: crate::find::Dialog,
    proxy: winit::event_loop::EventLoopProxy<Wake>,
    view: WindowView,
    next_wakeup: Option<Instant>,
    print_events: bool,
    /// `--gpu`: try the wgpu compositor first.
    want_gpu: bool,
    gfx: Option<Gfx>,
    modifiers: ModifiersState,
    /// The last pointer position in CSS px (a button event carries none).
    pointer: (f32, f32),
    error: Option<String>,
    /// The view's effective scale as last reported (device px per CSS px, with the zoom).
    scale: f32,
}

/// The window cursor for a `cursor` value the engine reports.
fn icon(cursor: Cursor) -> CursorIcon {
    match cursor {
        Cursor::Pointer => CursorIcon::Pointer,
        Cursor::Text => CursorIcon::Text,
        Cursor::VerticalText => CursorIcon::VerticalText,
        Cursor::ContextMenu => CursorIcon::ContextMenu,
        Cursor::Help => CursorIcon::Help,
        Cursor::Progress => CursorIcon::Progress,
        Cursor::Wait => CursorIcon::Wait,
        Cursor::Cell => CursorIcon::Cell,
        Cursor::Crosshair => CursorIcon::Crosshair,
        Cursor::Alias => CursorIcon::Alias,
        Cursor::Copy => CursorIcon::Copy,
        Cursor::Move => CursorIcon::Move,
        Cursor::NoDrop => CursorIcon::NoDrop,
        Cursor::NotAllowed => CursorIcon::NotAllowed,
        Cursor::Grab => CursorIcon::Grab,
        Cursor::Grabbing => CursorIcon::Grabbing,
        Cursor::AllScroll => CursorIcon::AllScroll,
        Cursor::ColResize => CursorIcon::ColResize,
        Cursor::RowResize => CursorIcon::RowResize,
        Cursor::EwResize => CursorIcon::EwResize,
        Cursor::NsResize => CursorIcon::NsResize,
        Cursor::EResize => CursorIcon::EResize,
        Cursor::NResize => CursorIcon::NResize,
        Cursor::NeResize => CursorIcon::NeResize,
        Cursor::NwResize => CursorIcon::NwResize,
        Cursor::SResize => CursorIcon::SResize,
        Cursor::SeResize => CursorIcon::SeResize,
        Cursor::SwResize => CursorIcon::SwResize,
        Cursor::WResize => CursorIcon::WResize,
        Cursor::NeswResize => CursorIcon::NeswResize,
        Cursor::NwseResize => CursorIcon::NwseResize,
        Cursor::ZoomIn => CursorIcon::ZoomIn,
        Cursor::ZoomOut => CursorIcon::ZoomOut,
        _ => CursorIcon::Default,
    }
}

impl App {
    /// Has the view run its event loop and report: at once for a local view, else the worker
    /// runs a batch (unless one is queued anyway) and its report arrives as [`Wake::Report`].
    fn sync_events(&mut self) {
        if self.view.is_worker() {
            self.view.nudge();
            return;
        }
        let report = self.view.call(Report::of);
        self.apply_report(report);
    }

    fn apply_report(&mut self, report: Report) {
        self.find.report(report.find);
        self.caret = report.caret;
        let Report {
            bitmap,
            caret: _,
            find: _,
            next_wakeup,
            title,
            events,
            scale,
        } = report;
        self.next_wakeup = next_wakeup;
        self.scale = scale;
        if events
            .iter()
            .any(|e| matches!(e, ViewEvent::CursorChanged { .. }))
        {
            self.pending_cursor = bitmap;
        }
        for event in &events {
            match event {
                ViewEvent::CursorChanged { cursor } => {
                    if let Some(gfx) = &self.gfx {
                        gfx.window.set_cursor(icon(*cursor));
                    }
                }
                ViewEvent::OpenInNewViewRequested { url, disposition } => {
                    eprintln!("lode-shell: new view requested ({disposition:?}): {url}");
                }
                ViewEvent::ContextMenuRequested { x, y } => {
                    let (x, y) = (*x, *y);
                    eprintln!(
                        "lode-shell: context menu at ({x}, {y}): {:?}",
                        self.view.call(move |v| v.context_info(x, y))
                    );
                }
                _ => {}
            }
        }
        if let Err(e) = crate::report_events(events, self.print_events) {
            eprintln!("lode-shell: {e}");
        }
        if let Some(gfx) = &self.gfx {
            let title = if self.caret {
                format!("{title} [Caret browsing]")
            } else {
                title
            };
            gfx.window.set_title(&format!("{title} \u{2014} Lodestone"));
            // A worker commits to the compositor by itself after each batch.
            let worker_commits =
                self.view.is_worker() && matches!(gfx.presenter, Presenter::Gpu(_));
            if !worker_commits {
                gfx.window.request_redraw();
            }
        }
    }

    fn resize(&mut self, size: PhysicalSize<u32>) {
        if size.width == 0 || size.height == 0 {
            return;
        }
        let scale = self
            .gfx
            .as_ref()
            .map_or(1.0, |g| g.window.scale_factor() as f32);
        self.view.post(move |v| {
            v.resize(ViewConfig {
                width: size.width,
                height: size.height,
                scale_factor: scale,
            })
        });
        self.sync_events();
    }

    fn scroll(&mut self, dx: f32, dy: f32) {
        let (x, y) = self.pointer;
        self.view.post_input(InputEvent::WheelAt {
            x,
            y,
            delta_x: dx,
            delta_y: dy,
        });
        self.sync_events();
    }

    fn pointer_modifiers(&self) -> Modifiers {
        Modifiers {
            ctrl: self.modifiers.control_key(),
            shift: self.modifiers.shift_key(),
            alt: self.modifiers.alt_key(),
            meta: self.modifiers.super_key(),
        }
    }

    fn pointer_input(&mut self, event: InputEvent) {
        self.view.post_input(event);
        self.sync_events();
    }

    fn redraw(&mut self) {
        let Some(gfx) = &mut self.gfx else { return };
        let size = gfx.window.inner_size();
        if size.width == 0 || size.height == 0 {
            return;
        }
        let failed = match &mut gfx.presenter {
            Presenter::Cpu(surface) => {
                let frame = self.view.call(View::render);
                blit(surface, size, &frame);
                None
            }
            Presenter::Gpu(gpu) => {
                // The compositor thread draws; this only hands it the page as it is now (a
                // worker commits by itself after a batch).
                gpu.resize(size.width, size.height);
                if self.view.is_worker() {
                    self.view.nudge();
                } else {
                    gpu.commit(self.view.call(View::paint_snapshot));
                }
                None
            }
        };
        self.fall_back(failed);
    }

    /// After the compositor failed, carries on with the CPU frame.
    fn fall_back(&mut self, failed: Option<lode_gpu::GpuError>) {
        let Some(gfx) = &mut self.gfx else { return };
        if let Some(e) = failed {
            // A lost device or surface: carry on with the CPU frame.
            eprintln!("lode-shell: GPU compositor stopped ({e}); using the CPU frame");
            self.view.set_committer(None);
            match cpu_presenter(&gfx.window) {
                Ok(p) => {
                    gfx.presenter = p;
                    gfx.window.request_redraw();
                }
                Err(e) => eprintln!("lode-shell: {e}"),
            }
        }
    }

    fn key(&mut self, key: &Key, event_loop: &ActiveEventLoop) {
        let ctrl = self.modifiers.control_key();
        let alt = self.modifiers.alt_key();
        let shift = self.modifiers.shift_key();
        match key {
            Key::Named(NamedKey::Escape) => event_loop.exit(),
            Key::Character(c) if ctrl && c.eq_ignore_ascii_case("q") => event_loop.exit(),
            Key::Character(c) if ctrl && c.eq_ignore_ascii_case("r") => self.reload(),
            Key::Named(NamedKey::F5) => self.reload(),
            Key::Named(NamedKey::F7) => {
                self.caret = !self.caret;
                self.view
                    .post(|v| v.set_caret_browsing(!v.caret_browsing()));
                self.sync_events();
            }
            Key::Named(NamedKey::F9) => {
                self.view.post(|v| {
                    v.fit_reading();
                });
                self.sync_events();
            }
            // Page zoom; handled here and never sent to the engine as text or `Char`.
            Key::Character(c) if zoom_command(c, ctrl, alt).is_some() => {
                if let Some(cmd) = zoom_command(c, ctrl, alt) {
                    self.view.post(move |v| v.set_zoom(cmd.apply(v.zoom())));
                    self.sync_events();
                }
            }
            Key::Named(named) if history_command(*named, ctrl, alt, shift).is_some() => {
                let cmd = history_command(*named, ctrl, alt, shift);
                self.view.post(move |v| match cmd {
                    Some(HistoryCommand::Back) => {
                        v.go_back();
                    }
                    Some(HistoryCommand::Forward) => {
                        v.go_forward();
                    }
                    None => {}
                });
                self.sync_events();
            }
            // Other Ctrl + character keys (select all, copy) go to the engine as `Key::Char`.
            Key::Character(c) if ctrl && !alt => {
                if let Some(ch) = c.chars().next() {
                    let modifiers = self.pointer_modifiers();
                    self.pointer_input(InputEvent::Key {
                        key: EngineKey::Char(ch.to_ascii_lowercase()),
                        modifiers,
                        pressed: true,
                    });
                }
            }
            Key::Character(c) if !ctrl && !alt => {
                self.pointer_input(InputEvent::Text {
                    text: c.to_string(),
                });
            }
            Key::Named(named)
                if !(self.caret
                    && matches!(
                        named,
                        NamedKey::ArrowUp | NamedKey::ArrowDown | NamedKey::Home | NamedKey::End
                    ))
                    && self.compositor_key(*named) => {}
            Key::Named(named) => {
                let key = match named {
                    NamedKey::Backspace => EngineKey::Backspace,
                    NamedKey::Delete => EngineKey::Delete,
                    NamedKey::Tab => EngineKey::Tab,
                    NamedKey::Enter => EngineKey::Enter,
                    NamedKey::Space => EngineKey::Space,
                    NamedKey::ArrowUp => EngineKey::ArrowUp,
                    NamedKey::ArrowDown => EngineKey::ArrowDown,
                    NamedKey::ArrowLeft => EngineKey::ArrowLeft,
                    NamedKey::ArrowRight => EngineKey::ArrowRight,
                    NamedKey::PageUp => EngineKey::PageUp,
                    NamedKey::PageDown => EngineKey::PageDown,
                    NamedKey::Home => EngineKey::Home,
                    NamedKey::End => EngineKey::End,
                    _ => return,
                };
                let modifiers = self.pointer_modifiers();
                self.pointer_input(InputEvent::Key {
                    key,
                    modifiers,
                    pressed: true,
                });
            }
            _ => {}
        }
    }

    /// A vertical wheel over a page the compositor thread may scroll by itself goes straight
    /// to it, without asking the view; `false` when the view must handle the wheel.
    fn compositor_wheel(&mut self, delta: MouseScrollDelta) -> bool {
        let Some(Gfx {
            presenter: Presenter::Gpu(gpu),
            ..
        }) = &mut self.gfx
        else {
            return false;
        };
        // A wheel that moves in lines glides; a touchpad's pixels follow the fingers.
        let (dx, dy, smooth) = match delta {
            MouseScrollDelta::LineDelta(x, y) => (-x * LINE_PX, -y * LINE_PX, true),
            MouseScrollDelta::PixelDelta(p) => {
                let scale = gpu.scale();
                (-(p.x as f32) / scale, -(p.y as f32) / scale, false)
            }
        };
        let (dx, dy) = railed(dx, dy);
        let (x, y) = self.pointer;
        gpu.wheel(x, y, dx, dy, smooth)
    }

    /// Reads the compositor thread's news: the view adopts the offset it scrolled to, and a
    /// failure falls back to the CPU frame.
    /// Sends a scroll key to the compositor thread if the page lets it take keys; whether it
    /// did (the view does not see the key).
    fn compositor_key(&mut self, key: NamedKey) -> bool {
        let shift = self.modifiers.shift_key();
        if self.modifiers.control_key() || self.modifiers.alt_key() || self.modifiers.super_key() {
            return false;
        }
        let scroll = match key {
            NamedKey::ArrowDown if !shift => KeyScroll::Lines(1.0),
            NamedKey::ArrowUp if !shift => KeyScroll::Lines(-1.0),
            NamedKey::PageDown if !shift => KeyScroll::Pages(1.0),
            NamedKey::PageUp if !shift => KeyScroll::Pages(-1.0),
            NamedKey::Space => KeyScroll::Space(if shift { -1.0 } else { 1.0 }),
            NamedKey::Home if !shift => KeyScroll::Edge { end: false },
            NamedKey::End if !shift => KeyScroll::Edge { end: true },
            _ => return false,
        };
        let epoch = self.view.epoch();
        let Some(Gfx {
            presenter: Presenter::Gpu(gpu),
            ..
        }) = &mut self.gfx
        else {
            return false;
        };
        gpu.key_scroll(scroll, epoch)
    }

    fn compositor_news(&mut self) {
        let Some(Gfx {
            presenter: Presenter::Gpu(gpu),
            ..
        }) = &mut self.gfx
        else {
            return;
        };
        let news = gpu.news();
        for w in &news.wheels {
            if w.taken {
                self.view.post_wheel(w.x, w.y, w.dx, w.dy);
            }
        }
        let boxes = news.boxes;
        for &(node, to, seq) in &boxes {
            self.view.post_box_scroll(node, to, seq);
        }
        if let Some((y, seq)) = news.scrolled_to {
            self.view.post_scroll(y, seq);
        }
        // Wheels over a scrollable box go to the view, after the offset the thread scrolled
        // to, as they would have without a compositor.
        let declined: Vec<_> = news.wheels.iter().filter(|w| !w.taken).copied().collect();
        self.fall_back(news.failed);
        for w in &declined {
            self.view.post_input(InputEvent::WheelAt {
                x: w.x,
                y: w.y,
                delta_x: w.dx,
                delta_y: w.dy,
            });
        }
        // A box the thread scrolled is painted again (its bar moved), and the scroll may
        // have woken listeners: the view reports, and a frame commits the new list.
        if !declined.is_empty() || !boxes.is_empty() {
            self.sync_events();
        }
    }

    fn reload(&mut self) {
        self.view.post(|v| {
            v.reload();
        });
        self.sync_events();
    }
}

/// Copies `frame` into the softbuffer surface sized `size` (white outside the frame).
pub(crate) fn blit(
    surface: &mut softbuffer::Surface<Arc<Window>, Arc<Window>>,
    size: PhysicalSize<u32>,
    frame: &lodestone::Frame,
) {
    let (Some(w), Some(h)) = (NonZeroU32::new(size.width), NonZeroU32::new(size.height)) else {
        return;
    };
    if surface.resize(w, h).is_err() {
        return;
    }
    let Ok(mut buffer) = surface.buffer_mut() else {
        return;
    };
    let (fw, fh) = (frame.width as usize, frame.height as usize);
    let width = w.get() as usize;
    for (y, row) in buffer.chunks_mut(width).enumerate() {
        for (x, px) in row.iter_mut().enumerate() {
            *px = if x < fw && y < fh {
                let i = (y * fw + x) * 4;
                u32::from(frame.rgba[i]) << 16
                    | u32::from(frame.rgba[i + 1]) << 8
                    | u32::from(frame.rgba[i + 2])
            } else {
                0x00FF_FFFF
            };
        }
    }
    let _ = buffer.present();
}

/// Multiplier of one zoom step (Ctrl+= / Ctrl+-).
const ZOOM_STEP: f32 = 1.1;

#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub(crate) enum ZoomCommand {
    In,
    Out,
    Reset,
}

impl ZoomCommand {
    /// The zoom after the command; values within 1% of 1.0 snap to 1.0 so the steps return
    /// to exactly 100%. The engine clamps to its limits.
    pub(crate) fn apply(self, zoom: f32) -> f32 {
        let next = match self {
            ZoomCommand::In => zoom * ZOOM_STEP,
            ZoomCommand::Out => zoom / ZOOM_STEP,
            ZoomCommand::Reset => 1.0,
        };
        if (next - 1.0).abs() < 0.01 { 1.0 } else { next }
    }
}

/// Ctrl+= or Ctrl++ (zoom in), Ctrl+- (out), Ctrl+0 (reset), without Alt.
pub(crate) fn zoom_command(key: &str, ctrl: bool, alt: bool) -> Option<ZoomCommand> {
    if !ctrl || alt {
        return None;
    }
    match key {
        "=" | "+" => Some(ZoomCommand::In),
        "-" | "_" => Some(ZoomCommand::Out),
        "0" => Some(ZoomCommand::Reset),
        _ => None,
    }
}

#[derive(Copy, Clone, Debug, PartialEq, Eq)]
enum HistoryCommand {
    Back,
    Forward,
}

/// Alt+Left (back) and Alt+Right (forward), without Ctrl or Shift.
fn history_command(key: NamedKey, ctrl: bool, alt: bool, shift: bool) -> Option<HistoryCommand> {
    if !alt || ctrl || shift {
        return None;
    }
    match key {
        NamedKey::ArrowLeft => Some(HistoryCommand::Back),
        NamedKey::ArrowRight => Some(HistoryCommand::Forward),
        _ => None,
    }
}

impl ApplicationHandler<Wake> for App {
    fn exiting(&mut self, _event_loop: &ActiveEventLoop) {
        if self.print_events
            && let Some(Gfx {
                presenter: Presenter::Gpu(gpu),
                ..
            }) = &self.gfx
        {
            let c = gpu.counts();
            eprintln!(
                "lode-shell: GPU compositor: {} frames ({} with tiles still missing, {} of them \
                 with holes), {} scrolls on the compositor thread, {} wheels handed to the view",
                c.frames, c.frames_missing_tiles, c.frames_with_holes, c.scrolls, c.wheels_declined
            );
        }
    }

    fn new_events(&mut self, _event_loop: &ActiveEventLoop, cause: winit::event::StartCause) {
        if matches!(cause, winit::event::StartCause::ResumeTimeReached { .. }) {
            self.sync_events();
        }
    }

    fn about_to_wait(&mut self, event_loop: &ActiveEventLoop) {
        if let Some(bitmap) = self.pending_cursor.take()
            && let Some(gfx) = &self.gfx
            && let Ok(source) = winit::window::CustomCursor::from_rgba(
                bitmap.rgba,
                bitmap.width,
                bitmap.height,
                bitmap.hotspot.0,
                bitmap.hotspot.1,
            )
        {
            gfx.window
                .set_cursor(event_loop.create_custom_cursor(source));
        }
        event_loop.set_control_flow(
            self.next_wakeup
                .map_or(ControlFlow::Wait, ControlFlow::WaitUntil),
        );
    }

    fn user_event(&mut self, _event_loop: &ActiveEventLoop, wake: Wake) {
        match wake {
            Wake::Compositor => self.compositor_news(),
            Wake::Report => {
                let reports: Vec<Report> = match &self.view {
                    WindowView::Worker(w) => w.reports.try_iter().collect(),
                    WindowView::Local(_) => Vec::new(),
                };
                for report in reports {
                    self.apply_report(report);
                }
            }
            Wake::View => self.sync_events(),
        }
    }

    fn resumed(&mut self, event_loop: &ActiveEventLoop) {
        if self.gfx.is_some() {
            return;
        }
        let vp = self.view.call(|v| v.viewport());
        let attrs = Window::default_attributes()
            .with_title("Lodestone")
            .with_inner_size(winit::dpi::LogicalSize::new(
                f64::from(vp.width) / f64::from(vp.scale_factor),
                f64::from(vp.height) / f64::from(vp.scale_factor),
            ));
        let want_gpu = self.want_gpu;
        let print_events = self.print_events;
        let setup = event_loop
            .create_window(attrs)
            .map_err(|e| format!("cannot create window: {e}"))
            .map(Arc::new)
            .and_then(|window| {
                let gpu = if want_gpu {
                    let proxy = self.proxy.clone();
                    let waker = Arc::new(move || {
                        let _ = proxy.send_event(Wake::Compositor);
                    });
                    match crate::gpu::GpuPresenter::new(Arc::clone(&window), waker) {
                        Ok(p) => {
                            if print_events {
                                eprintln!("lode-shell: GPU compositor on {}", p.describe());
                            }
                            Some(Presenter::Gpu(Box::new(p)))
                        }
                        Err(e) => {
                            eprintln!("lode-shell: no GPU compositor ({e}); using the CPU frame");
                            None
                        }
                    }
                } else {
                    None
                };
                let presenter = match gpu {
                    Some(p) => p,
                    None => cpu_presenter(&window)?,
                };
                Ok(Gfx { window, presenter })
            });
        match setup {
            Ok(gfx) => {
                let size = gfx.window.inner_size();
                if let Presenter::Gpu(gpu) = &gfx.presenter {
                    self.view.set_committer(Some(gpu.committer()));
                    // Smooth scrolls of the page that script asks for glide on the thread.
                    self.view.call(|v| v.set_compositor_glides(true));
                }
                self.gfx = Some(gfx);
                self.resize(size);
            }
            Err(e) => {
                self.error = Some(e);
                event_loop.exit();
            }
        }
    }

    fn window_event(&mut self, event_loop: &ActiveEventLoop, id: WindowId, event: WindowEvent) {
        if let Some(gfx) = &self.gfx {
            let (handled, action) =
                self.find
                    .handle(event_loop, &gfx.window, self.modifiers, id, &event);
            if let Some(action) = action {
                self.view.post(move |v| crate::find::apply(v, action));
                self.sync_events();
            }
            if handled {
                return;
            }
        }
        match event {
            WindowEvent::Focused(false) => self.modifiers = ModifiersState::empty(),
            WindowEvent::CloseRequested => event_loop.exit(),
            WindowEvent::Resized(size) => self.resize(size),
            WindowEvent::ScaleFactorChanged { .. } => {
                if let Some(size) = self.gfx.as_ref().map(|g| g.window.inner_size()) {
                    self.resize(size);
                }
            }
            WindowEvent::RedrawRequested => self.redraw(),
            WindowEvent::ModifiersChanged(m) => self.modifiers = m.state(),
            WindowEvent::MouseWheel { delta, .. } => {
                if self.compositor_wheel(delta) {
                    return;
                }
                // The engine's coordinates are CSS px of the zoomed layout.
                let scale = self.scale;
                let (dx, dy) = match delta {
                    MouseScrollDelta::LineDelta(x, y) => (-x * LINE_PX, -y * LINE_PX),
                    MouseScrollDelta::PixelDelta(p) => {
                        (-(p.x as f32) / scale, -(p.y as f32) / scale)
                    }
                };
                self.scroll(dx, dy);
            }
            WindowEvent::CursorMoved { position, .. } => {
                let scale = self.scale;
                let (x, y) = (position.x as f32 / scale, position.y as f32 / scale);
                self.pointer = (x, y);
                self.pointer_input(InputEvent::PointerMove { x, y });
            }
            WindowEvent::CursorLeft { .. } => self.pointer_input(InputEvent::PointerLeave),
            WindowEvent::MouseInput { state, button, .. } => {
                let button = match button {
                    MouseButton::Left => PointerButton::Primary,
                    MouseButton::Middle => PointerButton::Middle,
                    MouseButton::Right => PointerButton::Secondary,
                    _ => return,
                };
                let (x, y) = self.pointer;
                let modifiers = self.pointer_modifiers();
                self.pointer_input(match state {
                    ElementState::Pressed => InputEvent::PointerDown {
                        x,
                        y,
                        button,
                        modifiers,
                    },
                    ElementState::Released => InputEvent::PointerUp {
                        x,
                        y,
                        button,
                        modifiers,
                    },
                });
            }
            WindowEvent::KeyboardInput { event, .. }
                if event.state == ElementState::Pressed
                    && !(event.repeat && event.logical_key == Key::Named(NamedKey::F7)) =>
            {
                self.key(&event.logical_key, event_loop);
            }
            _ => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_focused_field_keeps_its_keys_but_page_down_scrolls_on_the_compositor() {
        let field = lodestone::ScrollKeys {
            arrows: true,
            space: true,
            ends: true,
            pages: false,
        };
        assert!(KeyScroll::Lines(1.0).taken_by(field));
        assert!(KeyScroll::Space(1.0).taken_by(field));
        assert!(KeyScroll::Edge { end: true }.taken_by(field));
        assert!(!KeyScroll::Pages(1.0).taken_by(field));
        let none = lodestone::ScrollKeys::default();
        assert!(!KeyScroll::Space(-1.0).taken_by(none));
    }

    #[test]
    fn a_nearly_vertical_wheel_scrolls_vertically() {
        assert_eq!(railed(3.0, -40.0), (0.0, -40.0));
        assert_eq!(railed(-10.0, 40.0), (0.0, 40.0));
        // Sideways enough: both stay (the view scrolls on both axes).
        assert_eq!(railed(11.0, 40.0), (11.0, 40.0));
        assert_eq!(railed(5.0, 0.0), (5.0, 0.0));
        assert_eq!(railed(0.0, 0.0), (0.0, 0.0));
    }

    /// A worker running a tall page, as `run` starts it.
    fn worker() -> (WindowView, std::thread::JoinHandle<()>) {
        let (tx, commands) = mpsc::channel::<Operation>();
        let (report_tx, reports) = mpsc::channel::<Report>();
        let shared = Arc::new(Mutex::new(Shared::default()));
        let worker_shared = Arc::clone(&shared);
        let thread = std::thread::spawn(move || {
            let engine = lodestone::Engine::new(lodestone::EngineConfig::default());
            let mut view = engine.create_view_with(
                ViewConfig {
                    width: 200,
                    height: 100,
                    scale_factor: 1.0,
                },
                lodestone::ViewServices::new(Box::new(lodestone::AllowAll)),
            );
            view.load_html(
                "<body style='margin:0'><div style='height:2000px'></div>",
                lodestone::Url::parse("about:blank").unwrap(),
            );
            work(view, commands, &worker_shared, &report_tx);
        });
        let view = WindowView::Worker(Worker {
            tx,
            shared,
            reports,
            last_move: None,
            epoch: 0,
        });
        (view, thread)
    }

    #[test]
    fn a_busy_worker_coalesces_pointer_moves_and_adopts_the_offset_first() {
        let (mut view, thread) = worker();
        let (release, gate) = mpsc::channel::<()>();
        view.post(move |_| {
            let _ = gate.recv();
        });
        for i in 0..50 {
            view.post_input(InputEvent::PointerMove {
                x: i as f32,
                y: 10.0,
            });
        }
        view.post_scroll(300.0, 1);
        let WindowView::Worker(w) = &view else {
            unreachable!()
        };
        // The busy operation (or the one it is still waiting to start) and one move.
        assert!(w.lock().queued <= 2, "queued {}", w.lock().queued);
        assert_eq!(w.lock().posted.scroll_y, Some((300.0, 1)));
        release.send(()).unwrap();
        // The offset is adopted before the next operation runs.
        assert_eq!(view.call(|v| v.scroll_y()), 300.0);
        drop(view);
        thread.join().unwrap();
    }

    #[test]
    fn zoom_keys() {
        assert_eq!(zoom_command("=", true, false), Some(ZoomCommand::In));
        assert_eq!(zoom_command("+", true, false), Some(ZoomCommand::In));
        assert_eq!(zoom_command("-", true, false), Some(ZoomCommand::Out));
        assert_eq!(zoom_command("0", true, false), Some(ZoomCommand::Reset));
        // Without Ctrl these are text; with Alt they are not ours.
        assert_eq!(zoom_command("+", false, false), None);
        assert_eq!(zoom_command("-", true, true), None);
        assert_eq!(zoom_command("a", true, false), None);
    }

    #[test]
    fn history_keys() {
        assert_eq!(
            history_command(NamedKey::ArrowLeft, false, true, false),
            Some(HistoryCommand::Back)
        );
        assert_eq!(
            history_command(NamedKey::ArrowRight, false, true, false),
            Some(HistoryCommand::Forward)
        );
        // Plain arrows scroll or move the caret; Ctrl or Shift with Alt are not ours.
        assert_eq!(
            history_command(NamedKey::ArrowLeft, false, false, false),
            None
        );
        assert_eq!(
            history_command(NamedKey::ArrowLeft, true, true, false),
            None
        );
        assert_eq!(
            history_command(NamedKey::ArrowRight, false, true, true),
            None
        );
        assert_eq!(history_command(NamedKey::ArrowUp, false, true, false), None);
    }

    #[test]
    fn zoom_steps_return_to_one() {
        let z = ZoomCommand::Out.apply(ZoomCommand::In.apply(1.0));
        assert_eq!(z, 1.0);
        assert!((ZoomCommand::In.apply(1.0) - 1.1).abs() < 1e-6);
        assert_eq!(ZoomCommand::Reset.apply(3.0), 1.0);
    }
}
