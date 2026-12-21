//! The native window never owns the page View. Bound both the input queue and the
//! number of pending bitmaps, keeping slow IPC off the native event loop.
#[path = "address.rs"]
mod address;
use super::{Session, Settings, Source, network};
use lode_ipc::{Input, Message, Size};
use lodestone::Frame;
use std::sync::{Arc, Mutex, mpsc};
use winit::{
    application::ApplicationHandler,
    dpi::PhysicalSize,
    event::{MouseButton, MouseScrollDelta, WindowEvent},
    event_loop::{ActiveEventLoop, EventLoop},
    keyboard::{Key, ModifiersState, NamedKey},
    window::{Window, WindowId},
};

type Buffer = softbuffer::Surface<Arc<Window>, Arc<Window>>;
enum Presenter {
    Cpu(Box<Buffer>),
    Gpu(Box<(lode_gpu::Compositor, lode_gpu::WindowSurface)>),
}
impl Presenter {
    fn new(win: Arc<Window>, gpu: bool) -> Result<Self, String> {
        if gpu {
            let (device, surface) = lode_gpu::GpuContext::for_window(Default::default(), win)
                .map_err(|e| e.to_string())?;
            let compositor =
                lode_gpu::Compositor::new(Arc::new(device)).map_err(|e| e.to_string())?;
            return Ok(Self::Gpu(Box::new((compositor, surface))));
        }
        let ctx = softbuffer::Context::new(win.clone()).map_err(|e| e.to_string())?;
        Ok(Self::Cpu(Box::new(
            softbuffer::Surface::new(&ctx, win).map_err(|e| e.to_string())?,
        )))
    }
    fn draw(&mut self, win: &Window, frame: &Frame) -> Result<(), String> {
        let size = win.inner_size();
        if size.width == 0 || size.height == 0 {
            return Ok(());
        }
        match self {
            Self::Cpu(surface) => crate::window::blit(surface, size, frame),
            Self::Gpu(pair) => {
                let (compositor, surface) = pair.as_mut();
                let vp = compositor
                    .upload_bitmap(frame.width, frame.height, &frame.rgba)
                    .map_err(|e| e.to_string())?;
                surface.resize(compositor, size.width, size.height);
                if matches!(
                    surface.present(compositor, vp).map_err(|e| e.to_string())?,
                    lode_gpu::Presented::Skipped
                ) {
                    win.request_redraw();
                }
            }
        }
        Ok(())
    }
}
struct Update {
    title: String,
    url: String,
    frame: Frame,
    find: Option<lode_ipc::FindCount>,
}
type Latest = Arc<Mutex<Option<Update>>>;
enum Command {
    Send(Message),
    Reload,
    Traverse(bool),
    Navigate(lodestone::Url),
    Zoom(crate::window::ZoomCommand),
    Pointer(Input),
    ScrollLines(f32, f32, f32, f32),
}

// Keep coordinates physical until earlier resize and zoom commands have
// completed. A stationary mouse must also point at the reflowed content.
fn css_pointer(mut event: Input, scale: f32) -> Input {
    match &mut event {
        Input::Move(x, y) | Input::Button { x, y, .. } | Input::Wheel(x, y, ..) => {
            *x /= scale;
            *y /= scale;
        }
        _ => {}
    }
    if let Input::Wheel(_, _, dx, dy) = &mut event {
        *dx /= scale;
        *dy /= scale;
    }
    event
}
struct App {
    location: address::Dialog,
    find: crate::find::Dialog,
    gpu: bool,
    gfx: Option<(Arc<Window>, Presenter)>,
    size: Size,
    cursor: (f32, f32),
    modifiers: ModifiersState,
    tx: mpsc::SyncSender<Command>,
    latest: Latest,
    frame: Option<Frame>,
    error: Option<String>,
}
impl App {
    fn create(&mut self, el: &ActiveEventLoop) -> Result<(), String> {
        let attrs = Window::default_attributes()
            .with_title("Lodestone (isolated)")
            .with_inner_size(PhysicalSize::new(self.size.width, self.size.height));
        let win = Arc::new(el.create_window(attrs).map_err(|e| e.to_string())?);
        let surface = Presenter::new(win.clone(), self.gpu).or_else(|e| {
            if !self.gpu {
                return Err(e);
            }
            eprintln!("GPU unavailable ({e}), using isolated CPU display");
            Presenter::new(win.clone(), false)
        })?;
        self.gfx = Some((win, surface));
        Ok(())
    }
    fn input(&self, e: Input) {
        let cmd = match e {
            Input::Move(..) | Input::Button { .. } | Input::Wheel(..) => Command::Pointer(e),
            _ => Command::Send(Message::Input(e)),
        };
        let _ = self.tx.try_send(cmd);
    }
    fn mods(&self) -> u8 {
        u8::from(self.modifiers.control_key())
            | u8::from(self.modifiers.shift_key()) << 1
            | u8::from(self.modifiers.alt_key()) << 2
            | u8::from(self.modifiers.super_key()) << 3
    }
}
impl ApplicationHandler<Result<(), String>> for App {
    fn resumed(&mut self, el: &ActiveEventLoop) {
        if self.gfx.is_none()
            && let Err(e) = self.create(el)
        {
            self.error = Some(e);
            el.exit();
        }
    }
    fn user_event(&mut self, el: &ActiveEventLoop, event: Result<(), String>) {
        if let Err(e) = event {
            self.error = Some(e);
            el.exit();
            return;
        }
        if let Some(Update {
            title,
            url,
            frame,
            find,
        }) = self.latest.lock().unwrap().take()
        {
            self.location.address = url;
            self.find.report(find);
            self.frame = Some(frame);
            if let Some((w, _)) = &self.gfx {
                w.set_title(&format!("Lodestone (isolated) — {title}"));
                w.request_redraw();
            }
        }
    }
    fn window_event(&mut self, el: &ActiveEventLoop, id: WindowId, event: WindowEvent) {
        if let Some((owner, _)) = &self.gfx {
            let (handled, action) = self.location.handle(el, owner, self.modifiers, id, &event);
            if let Some(action) = action {
                let _ = self.tx.try_send(action);
            }
            if handled {
                return;
            }
            let (handled, action) = self.find.handle(el, owner, self.modifiers, id, &event);
            if let Some(action) = action {
                let _ = self.tx.try_send(Command::Send(Message::Find(action)));
            }
            if handled {
                return;
            }
        }
        let (x, y) = self.cursor;
        let modifiers = self.mods();
        let scale = self.size.scale;
        match event {
            WindowEvent::Focused(false) => self.modifiers = ModifiersState::empty(),
            WindowEvent::CloseRequested => el.exit(),
            WindowEvent::RedrawRequested => {
                if let (Some((win, surface)), Some(frame)) = (&mut self.gfx, &self.frame)
                    && let Err(e) = surface.draw(win, frame)
                {
                    self.error = Some(e);
                    el.exit();
                }
            }
            WindowEvent::Resized(p) => {
                let size = Size {
                    width: p.width,
                    height: p.height,
                    scale,
                };
                if size.bytes().is_ok()
                    && self
                        .tx
                        .try_send(Command::Send(Message::Resize(size)))
                        .is_ok()
                {
                    self.size = size;
                }
            }
            WindowEvent::CursorMoved { position, .. } => {
                self.cursor = (position.x as f32, position.y as f32);
                self.input(Input::Move(self.cursor.0, self.cursor.1));
            }
            WindowEvent::CursorLeft { .. } => self.input(Input::Leave),
            WindowEvent::ModifiersChanged(m) => self.modifiers = m.state(),
            WindowEvent::MouseInput { button, state, .. } => {
                let button = match button {
                    MouseButton::Left => 0,
                    MouseButton::Middle => 1,
                    MouseButton::Right => 2,
                    MouseButton::Back | MouseButton::Forward => {
                        if !state.is_pressed() {
                            let _ = self
                                .tx
                                .try_send(Command::Traverse(button == MouseButton::Forward));
                        }
                        return;
                    }
                    _ => return,
                };
                self.input(Input::Button {
                    x,
                    y,
                    down: state.is_pressed(),
                    button,
                    modifiers,
                });
            }
            WindowEvent::MouseWheel { delta, .. } => match delta {
                MouseScrollDelta::LineDelta(dx, dy) => {
                    let _ = self.tx.try_send(Command::ScrollLines(x, y, dx, dy));
                }
                MouseScrollDelta::PixelDelta(p) => {
                    self.input(Input::Wheel(x, y, -p.x as f32, -p.y as f32))
                }
            },
            WindowEvent::KeyboardInput {
                event,
                is_synthetic,
                ..
            } => {
                let pressed = event.state.is_pressed();
                if let Key::Character(c) = &event.logical_key
                    && let Some(cmd) = crate::window::zoom_command(
                        c,
                        self.modifiers.control_key(),
                        self.modifiers.alt_key(),
                    )
                {
                    if pressed {
                        let _ = self.tx.try_send(Command::Zoom(cmd));
                    }
                    return;
                }
                let traversal = match event.logical_key {
                    Key::Named(NamedKey::ArrowLeft) if modifiers == 4 => Some(false),
                    Key::Named(NamedKey::ArrowRight) if modifiers == 4 => Some(true),
                    Key::Named(NamedKey::BrowserBack) => Some(false),
                    Key::Named(NamedKey::BrowserForward) => Some(true),
                    _ => None,
                };
                if let Some(forward) = traversal {
                    if pressed && !event.repeat && !is_synthetic {
                        let _ = self.tx.try_send(Command::Traverse(forward));
                    }
                    return;
                }
                let key = match event.logical_key {
                    Key::Named(NamedKey::F7) => {
                        if pressed && !event.repeat {
                            let _ = self.tx.try_send(Command::Send(Message::ToggleCaret));
                        }
                        return;
                    }
                    Key::Named(NamedKey::F9) => {
                        if pressed && !event.repeat {
                            let _ = self.tx.try_send(Command::Send(Message::FitReading));
                        }
                        return;
                    }
                    Key::Named(NamedKey::Escape) if pressed => {
                        el.exit();
                        return;
                    }
                    Key::Named(NamedKey::F5) if pressed => {
                        let _ = self.tx.try_send(Command::Reload);
                        return;
                    }
                    Key::Named(k) => format!("{k:?}"),
                    Key::Character(s) => s.to_string(),
                    _ => return,
                };
                if modifiers == 1 && pressed {
                    if key.eq_ignore_ascii_case("q") {
                        el.exit();
                        return;
                    }
                    if key.eq_ignore_ascii_case("r") {
                        let _ = self.tx.try_send(Command::Reload);
                        return;
                    }
                }
                self.input(Input::Key {
                    key,
                    modifiers,
                    pressed,
                });
                if pressed
                    && modifiers & 13 == 0
                    && let Some(s) = event.text
                    && !s.chars().any(|c| c.is_control() || c == ' ')
                {
                    self.input(Input::Text(s.to_string()));
                }
            }
            _ => {}
        }
    }
}

pub(super) fn run(source: Source, settings: Settings, gpu: bool) -> Result<(), String> {
    let events = EventLoop::<Result<(), String>>::with_user_event()
        .build()
        .map_err(|e| e.to_string())?;
    let wake = events.create_proxy();
    let (tx, rx) = mpsc::sync_channel(64);
    let latest = Latest::default();
    let mut app = App {
        location: address::Dialog::new(settings.network),
        find: Default::default(),
        gpu,
        gfx: None,
        size: settings.size,
        cursor: (0., 0.),
        modifiers: ModifiersState::default(),
        tx,
        latest: latest.clone(),
        frame: None,
        error: None,
    };
    let worker = std::thread::Builder::new()
        .name("lode-broker".into())
        .spawn(move || {
            let drive = || -> std::io::Result<()> {
                let mut session = Session::new(source, settings)?;
                loop {
                    let frame = session.frame()?;
                    let title = if session.zoom == 1. {
                        session.title.clone()
                    } else {
                        format!("{:.0}% — {}", session.zoom * 100., session.title)
                    };
                    if latest
                        .lock()
                        .unwrap()
                        .replace(Update {
                            title,
                            url: session.address().to_owned(),
                            frame,
                            find: session.find,
                        })
                        .is_none()
                        && wake.send_event(Ok(())).is_err()
                    {
                        break;
                    }
                    let wait = session
                        .next
                        .unwrap_or(std::time::Duration::from_secs(1))
                        .max(std::time::Duration::from_millis(16));
                    let cmd = match rx.recv_timeout(wait) {
                        Ok(c) => c,
                        Err(mpsc::RecvTimeoutError::Disconnected) => break,
                        Err(mpsc::RecvTimeoutError::Timeout) => Command::Send(Message::Tick),
                    };
                    match cmd {
                        Command::Reload => session.start()?,
                        Command::Navigate(url) => session.navigate(url)?,
                        Command::Traverse(forward) => session.traverse(forward)?,
                        Command::Zoom(cmd) => {
                            let z = cmd.apply(session.zoom).clamp(0.25, 5.);
                            if session.accepts_zoom(z) && z != session.zoom {
                                session.step(Message::Zoom(z))?;
                            }
                        }
                        Command::Pointer(e) => {
                            session.step(Message::Input(css_pointer(e, session.scale())))?
                        }
                        Command::ScrollLines(x, y, dx, dy) => {
                            let scale = session.scale();
                            session.step(Message::Input(Input::Wheel(
                                x / scale,
                                y / scale,
                                -dx * 40.,
                                -dy * 40.,
                            )))?;
                        }
                        Command::Send(msg) => session.step(msg)?,
                    }
                }
                Ok(())
            };
            if let Err(e) = drive() {
                let _ = wake.send_event(Err(e.to_string()));
            }
        })
        .map_err(|e| e.to_string())?;
    let result = events.run_app(&mut app).map_err(|e| e.to_string());
    drop(app.tx);
    worker.join().map_err(|_| "renderer broker stopped")?;
    result.and(app.error.map_or(Ok(()), Err))
}

#[test]
fn pointer_and_pixel_deltas_follow_queued_zoom() {
    assert_eq!(
        css_pointer(Input::Move(15., 30.), 1.5),
        Input::Move(10., 20.)
    );
    assert_eq!(
        css_pointer(Input::Wheel(15., 30., -3., 6.), 3.),
        Input::Wheel(5., 10., -1., 2.)
    );
    let press = |x, y| Input::Button {
        x,
        y,
        down: true,
        button: 0,
        modifiers: 1,
    };
    assert_eq!(css_pointer(press(15., 30.), 0.5), press(30., 60.));
}
