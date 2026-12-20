//! Window mode: a winit window showing `View::render()` through softbuffer, or with `--gpu`
//! the view's paint snapshot through the wgpu compositor (see the `gpu` module).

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
}

/// Pixels scrolled per mouse-wheel line (CSS px); keys scroll in the engine.
const LINE_PX: f32 = 40.0;

// A View contains a thread-local JS heap. Only owned inputs, events and
// rendered frames cross the boundary, with at most one call outstanding.
type Operation = Box<dyn FnOnce(&mut View) + Send>;
enum WindowView {
    Local(Box<View>),
    /// The view on its worker, and what the compositor thread did for it to take up before its
    /// next operation, so posting that never waits for a busy script.
    Worker(mpsc::SyncSender<Operation>, Arc<Mutex<Posted>>),
}

/// What the compositor thread did that the view has not seen yet.
#[derive(Default)]
struct Posted {
    /// The wheel it scrolled for, coalesced: the last pointer position and the summed deltas
    /// (CSS px). The page's listeners still see it, though none of them may cancel it.
    wheel: Option<(f32, f32, f32, f32)>,
    /// The page offset it scrolled to.
    scroll_y: Option<f32>,
}

impl Posted {
    fn wheel(&mut self, x: f32, y: f32, dx: f32, dy: f32) {
        let (sx, sy) = self.wheel.map_or((0.0, 0.0), |w| (w.2, w.3));
        self.wheel = Some((x, y, sx + dx, sy + dy));
    }

    /// Has `view` take this up: the wheel event first, then the offset.
    fn apply(self, view: &mut View) {
        if let Some((x, y, dx, dy)) = self.wheel {
            view.wheel_scrolled_at(x, y, dx, dy);
        }
        if let Some(y) = self.scroll_y {
            view.scroll_page_to(y);
        }
    }
}

impl WindowView {
    fn call<R: Send + 'static>(&mut self, f: impl FnOnce(&mut View) -> R + Send + 'static) -> R {
        match self {
            Self::Local(view) => f(view),
            Self::Worker(tx, _) => {
                let (reply, result) = mpsc::sync_channel(0);
                tx.send(Box::new(move |view| {
                    let _ = reply.send(f(view));
                }))
                .expect("view worker stopped");
                result.recv().expect("view worker stopped")
            }
        }
    }

    /// Has the view adopt the page offset `scroll_y` (CSS px) the compositor scrolled to,
    /// without waiting for it: a busy worker adopts it before its next operation.
    fn post_scroll(&mut self, scroll_y: f32) {
        match self {
            Self::Local(view) => view.scroll_page_to(scroll_y),
            Self::Worker(tx, pending) => {
                pending.lock().unwrap_or_else(|e| e.into_inner()).scroll_y = Some(scroll_y);
                // An idle worker takes this at once; a busy one finds the offset later.
                let _ = tx.try_send(Box::new(|_| {}));
            }
        }
    }

    /// Tells the view's listeners of a wheel at `(x, y)` that the compositor thread scrolled
    /// for, without waiting for a busy worker (such wheels are coalesced).
    fn post_wheel(&mut self, x: f32, y: f32, dx: f32, dy: f32) {
        match self {
            Self::Local(view) => view.wheel_scrolled_at(x, y, dx, dy),
            Self::Worker(tx, pending) => {
                pending
                    .lock()
                    .unwrap_or_else(|e| e.into_inner())
                    .wheel(x, y, dx, dy);
                let _ = tx.try_send(Box::new(|_| {}));
            }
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
    let (send, commands) = mpsc::sync_channel::<Operation>(0);
    let pending = Arc::new(Mutex::new(Posted::default()));
    let scroll_slot = Arc::clone(&pending);
    let (ready, started) = mpsc::sync_channel(0);
    std::thread::scope(|scope| {
        let worker = std::thread::Builder::new()
            .stack_size(crate::SCRIPT_STACK_BYTES)
            .spawn_scoped(scope, move || {
                let mut view = match crate::load_view(options) {
                    Ok(view) => view,
                    Err(error) => {
                        let _ = ready.send(Err(error));
                        return;
                    }
                };
                if ready.send(Ok(())).is_err() {
                    return;
                }
                for command in commands {
                    let posted =
                        std::mem::take(&mut *scroll_slot.lock().unwrap_or_else(|e| e.into_inner()));
                    posted.apply(&mut view);
                    command(&mut view);
                }
            })
            .map_err(|e| format!("cannot start script thread: {e}"))?;
        started
            .recv()
            .map_err(|_| "view worker failed to start")??;
        let result = show(WindowView::Worker(send, pending), options);
        worker.join().map_err(|_| "view worker panicked")?;
        result
    })
}

fn show(mut view: WindowView, options: &crate::Options) -> Result<(), String> {
    let event_loop = EventLoop::<Wake>::with_user_event()
        .build()
        .map_err(|e| format!("cannot create event loop: {e}"))?;
    let proxy = event_loop.create_proxy();
    view.call(move |v| {
        v.set_waker(Arc::new(move || {
            let _ = proxy.send_event(Wake::View);
        }))
    });
    let mut app = App {
        proxy: event_loop.create_proxy(),
        view,
        print_events: options.events,
        want_gpu: options.gpu,
        gfx: None,
        modifiers: ModifiersState::empty(),
        pointer: (0.0, 0.0),
        error: None,
        next_wakeup: None,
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
        Cursor::ZoomIn => CursorIcon::ZoomIn,
        Cursor::ZoomOut => CursorIcon::ZoomOut,
        _ => CursorIcon::Default,
    }
}

impl App {
    fn sync_events(&mut self) {
        let (next, title, events) = self.view.call(|view| {
            let status = view.pump(Instant::now());
            (
                status.next_wakeup,
                view.title().unwrap_or_default(),
                view.drain_events(),
            )
        });
        self.next_wakeup = next;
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
            gfx.window.set_title(&format!("{title} \u{2014} Lodestone"));
            gfx.window.request_redraw();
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
        self.view.call(move |v| {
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
        self.view.call(move |v| {
            v.send_input(InputEvent::WheelAt {
                x,
                y,
                delta_x: dx,
                delta_y: dy,
            })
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
        self.view.call(move |v| v.send_input(event));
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
                // The compositor thread draws; this only hands it the page as it is now.
                gpu.resize(size.width, size.height);
                gpu.commit(self.view.call(View::paint_snapshot));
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
            // Page zoom; handled here and never sent to the engine as text or `Char`.
            Key::Character(c) if zoom_command(c, ctrl, alt).is_some() => {
                if let Some(cmd) = zoom_command(c, ctrl, alt) {
                    self.view.call(move |v| v.set_zoom(cmd.apply(v.zoom())));
                    self.sync_events();
                }
            }
            Key::Named(named) if history_command(*named, ctrl, alt, shift).is_some() => {
                let cmd = history_command(*named, ctrl, alt, shift);
                self.view.call(move |v| match cmd {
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
        let (dx, dy) = match delta {
            MouseScrollDelta::LineDelta(x, y) => (-x * LINE_PX, -y * LINE_PX),
            MouseScrollDelta::PixelDelta(p) => {
                let scale = gpu.scale();
                (-(p.x as f32) / scale, -(p.y as f32) / scale)
            }
        };
        let (x, y) = self.pointer;
        dx == 0.0 && gpu.wheel(x, y, dy)
    }

    /// Reads the compositor thread's news: the view adopts the offset it scrolled to, and a
    /// failure falls back to the CPU frame.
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
                self.view.post_wheel(w.x, w.y, 0.0, w.dy);
            }
        }
        if let Some(y) = news.scrolled_to {
            self.view.post_scroll(y);
        }
        // Wheels over a scrollable box go to the view, after the offset the thread scrolled
        // to, as they would have without a compositor.
        let declined: Vec<_> = news.wheels.iter().filter(|w| !w.taken).copied().collect();
        self.fall_back(news.failed);
        for w in &declined {
            let (x, y, dy) = (w.x, w.y, w.dy);
            self.view.call(move |v| {
                v.send_input(InputEvent::WheelAt {
                    x,
                    y,
                    delta_x: 0.0,
                    delta_y: dy,
                })
            });
        }
        if !declined.is_empty() {
            self.sync_events();
        }
    }

    fn reload(&mut self) {
        self.view.call(View::reload);
        self.sync_events();
    }
}

/// Copies `frame` into the softbuffer surface sized `size` (white outside the frame).
fn blit(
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
enum ZoomCommand {
    In,
    Out,
    Reset,
}

impl ZoomCommand {
    /// The zoom after the command; values within 1% of 1.0 snap to 1.0 so the steps return
    /// to exactly 100%. The engine clamps to its limits.
    fn apply(self, zoom: f32) -> f32 {
        let next = match self {
            ZoomCommand::In => zoom * ZOOM_STEP,
            ZoomCommand::Out => zoom / ZOOM_STEP,
            ZoomCommand::Reset => 1.0,
        };
        if (next - 1.0).abs() < 0.01 { 1.0 } else { next }
    }
}

/// Ctrl+= or Ctrl++ (zoom in), Ctrl+- (out), Ctrl+0 (reset), without Alt.
fn zoom_command(key: &str, ctrl: bool, alt: bool) -> Option<ZoomCommand> {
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
                "lode-shell: GPU compositor: {} frames ({} with tiles still missing), \
                 {} scrolls on the compositor thread, {} wheels handed to the view",
                c.frames, c.frames_missing_tiles, c.scrolls, c.wheels_declined
            );
        }
    }

    fn new_events(&mut self, _event_loop: &ActiveEventLoop, cause: winit::event::StartCause) {
        if matches!(cause, winit::event::StartCause::ResumeTimeReached { .. }) {
            self.sync_events();
        }
    }

    fn about_to_wait(&mut self, event_loop: &ActiveEventLoop) {
        event_loop.set_control_flow(
            self.next_wakeup
                .map_or(ControlFlow::Wait, ControlFlow::WaitUntil),
        );
    }

    fn user_event(&mut self, _event_loop: &ActiveEventLoop, wake: Wake) {
        if wake == Wake::Compositor {
            self.compositor_news();
            return;
        }
        self.sync_events();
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
                self.gfx = Some(gfx);
                self.resize(size);
            }
            Err(e) => {
                self.error = Some(e);
                event_loop.exit();
            }
        }
    }

    fn window_event(&mut self, event_loop: &ActiveEventLoop, _id: WindowId, event: WindowEvent) {
        match event {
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
                let scale = self.view.call(|v| v.effective_scale());
                let (dx, dy) = match delta {
                    MouseScrollDelta::LineDelta(x, y) => (-x * LINE_PX, -y * LINE_PX),
                    MouseScrollDelta::PixelDelta(p) => {
                        (-(p.x as f32) / scale, -(p.y as f32) / scale)
                    }
                };
                self.scroll(dx, dy);
            }
            WindowEvent::CursorMoved { position, .. } => {
                let scale = self.view.call(|v| v.effective_scale());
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
            WindowEvent::KeyboardInput { event, .. } if event.state == ElementState::Pressed => {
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
