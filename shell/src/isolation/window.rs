//! The native window never owns the page View. Bound both the input queue and the
//! number of pending bitmaps, keeping slow IPC off the native event loop.
#[path = "address.rs"]
mod address;
#[path = "clipboard.rs"]
mod clipboard;
#[path = "strip.rs"]
mod strip;
#[path = "tabs.rs"]
mod tabs;
use super::{Session, Settings, Source, network};
use lode_ipc::{Input, Message, Size};
use lodestone::Frame;
use std::sync::Arc;
use strip::{Action, Strip};
use tabs::Tabs;
use winit::{
    application::ApplicationHandler,
    dpi::PhysicalSize,
    event::{MouseButton, MouseScrollDelta, WindowEvent},
    event_loop::{ActiveEventLoop, EventLoop},
    keyboard::{Key, ModifiersState, NamedKey},
    window::{Window, WindowId},
};

type Buffer = softbuffer::Surface<Arc<Window>, Arc<Window>>;
#[path = "downloads.rs"]
mod downloads;
#[path = "presentation.rs"]
mod presentation;
use presentation::Presenter;
struct Update {
    renderer: Option<u32>,
    title: String,
    url: String,
    frame: Frame,
    find: Option<lode_ipc::FindCount>,
    download: Option<super::broker::Download>,
    page_id: Option<u32>,
}
enum Command {
    Clipboard(clipboard::Gesture),
    Refresh,
    Send(Message),
    Reload,
    Restart {
        generation: u64,
        size: Size,
        url: Option<lodestone::Url>,
    },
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
    clipboard: Arc<clipboard::Clipboard>,
    focused: bool,
    location: address::Dialog,
    find: crate::find::Dialog,
    gpu: bool,
    gfx: Option<(Arc<Window>, Presenter)>,
    size: Size,
    cursor: (f32, f32),
    modifiers: ModifiersState,
    tabs: Tabs,
    chrome: Option<Strip>,
    scale: f32,
    pressed: Option<(MouseButton, Action)>,
    page_buttons: u8,
    output: Frame,
    frame: Option<Frame>,
    error: Option<String>,
    downloads: downloads::Host,
    page_id: Option<u32>,
}
impl App {
    fn create(&mut self, el: &ActiveEventLoop) -> Result<(), String> {
        let attrs = Window::default_attributes()
            .with_title("Lodestone (isolated)")
            .with_inner_size(PhysicalSize::new(
                self.size.width,
                self.size.height + strip::HEIGHT,
            ));
        let win = Arc::new(el.create_window(attrs).map_err(|e| e.to_string())?);
        let surface = Presenter::new(win.clone(), self.gpu, self.tabs.settings.events)?;
        self.scale = (win.scale_factor() as f32).clamp(1., 3.);
        if self.scale != 1. {
            self.resize(PhysicalSize::new(
                self.size.width,
                self.size.height + self.header(),
            ));
            let _ = win.request_inner_size(PhysicalSize::new(
                self.size.width,
                self.size.height + self.header(),
            ));
        }
        self.gfx = Some((win, surface));
        Ok(())
    }
    fn input(&self, e: Input) {
        let cmd = match e {
            Input::Move(..) | Input::Button { .. } | Input::Wheel(..) => Command::Pointer(e),
            _ => Command::Send(Message::Input(e)),
        };
        self.tabs.send(cmd);
    }
    fn mods(&self) -> u8 {
        u8::from(self.modifiers.control_key())
            | u8::from(self.modifiers.shift_key()) << 1
            | u8::from(self.modifiers.alt_key()) << 2
            | u8::from(self.modifiers.super_key()) << 3
    }
}
impl App {
    fn header(&self) -> u32 {
        (strip::HEIGHT as f32 * self.scale).round() as u32
    }
    fn draw(&mut self) -> Result<(), String> {
        if let Some((win, surface)) = &mut self.gfx {
            let chrome = self.chrome.get_or_insert_with(|| {
                let titles: Vec<_> = self.tabs.items.iter().map(|t| t.title.as_str()).collect();
                Strip::new(
                    self.size.width,
                    self.scale,
                    &titles,
                    self.tabs.active,
                    self.tabs.current().failed.is_some(),
                )
            });
            chrome.compose(&mut self.output, self.size.height, self.frame.as_ref());
            surface.draw(win, &mut self.output)?;
        }
        Ok(())
    }
    fn refresh(&mut self) {
        self.location.address.clone_from(&self.tabs.current().url);
        if let Some((win, _)) = &self.gfx {
            win.set_title(&format!(
                "Lodestone (isolated) — {}",
                self.tabs.current().title
            ));
            win.request_redraw();
        }
    }
    fn resize(&mut self, p: PhysicalSize<u32>) {
        let size = Size {
            width: p.width,
            height: p.height.saturating_sub(self.header()),
            scale: self.size.scale,
        };
        let Ok(size) = fit_window(size, self.header(), self.gpu) else {
            return;
        };
        if size != self.size {
            self.size = size;
            self.tabs.settings.size = size;
            self.chrome = None;
            for tab in &mut self.tabs.items {
                tab.resize(size);
            }
        }
    }
    fn action(&mut self, el: &ActiveEventLoop, action: Action) {
        // Never split a physical page drag between two documents.
        if self.page_buttons != 0 {
            return;
        }
        self.pressed = None;
        let old = self.tabs.active;
        let count = self.tabs.items.len();
        match action {
            Action::Retry if self.tabs.current().failed.is_some() => {
                self.tabs.send(Command::Reload);
                return;
            }
            Action::Address => {
                self.location.open_address(el);
                return;
            }
            Action::Open => match self.tabs.create() {
                Ok(Some(i)) => self.tabs.select(i),
                Ok(None) => return,
                Err(e) => {
                    eprintln!("Cannot open tab: {e}");
                    return;
                }
            },
            Action::Select(i) if i < count && i != old => self.tabs.select(i),
            Action::Close(i) if i < count => {
                if count == 1 {
                    el.exit();
                    return;
                }
                self.tabs.close(i);
                if old != i {
                    self.chrome = None;
                    self.refresh();
                    return;
                }
            }
            _ => return,
        }
        // Never keep a stale page bitmap or forward a dialog to the new tab.
        self.clipboard.cancel();
        self.frame = None;
        self.downloads.dismiss();
        self.page_id = None;
        self.chrome = None;
        self.location = address::Dialog::new(self.tabs.settings.network);
        self.find = Default::default();
        self.refresh();
    }
}
impl ApplicationHandler<()> for App {
    fn resumed(&mut self, el: &ActiveEventLoop) {
        if self.gfx.is_none()
            && let Err(e) = self.create(el)
        {
            self.error = Some(e);
            el.exit();
        }
    }
    fn user_event(&mut self, el: &ActiveEventLoop, _: ()) {
        self.downloads.poll();
        let mut redraw = false;
        for (i, tab) in self.tabs.items.iter_mut().enumerate() {
            let previous = tab.title.clone();
            let failed = tab.failed;
            let mut update = tab.poll();
            if tab.title != previous || failed != tab.failed {
                self.chrome = None;
                redraw = true;
            }
            if i == self.tabs.active {
                if tab.failed.is_some()
                    || self.location.address != tab.url
                    || update.as_ref().is_some_and(|u| u.page_id != self.page_id)
                {
                    self.page_id = None;
                    self.downloads.dismiss();
                }
                if let Some(u) = &mut update {
                    if self.gfx.as_ref().is_some_and(|(w, _)| w.has_focus())
                        && self.page_id.is_some()
                        && self.page_id == u.page_id
                        && let Some(file) = u.download.take()
                    {
                        self.downloads.offer(el, file);
                    }
                    self.page_id = u.page_id;
                }
                if let Some(u) = update {
                    // Moving over static content and releasing a key can leave
                    // every pixel unchanged. Still report find results and
                    // navigation, and honor host-initiated redraws and resizes.
                    self.find.report(u.find);
                    if redraw
                        || self.chrome.is_none()
                        || self.location.address != tab.url
                        || self.frame.as_ref() != Some(&u.frame)
                    {
                        self.frame = Some(u.frame);
                        redraw = true;
                    }
                } else if tab.failed.is_some() && tab.failed != failed {
                    self.frame = None;
                    self.pressed = None;
                    self.page_buttons = 0;
                    self.location = address::Dialog::new(self.tabs.settings.network);
                    self.find = Default::default();
                }
            }
        }
        if redraw {
            self.refresh();
        }
    }
    fn window_event(&mut self, el: &ActiveEventLoop, id: WindowId, event: WindowEvent) {
        if self.downloads.handle(id, &event) {
            return;
        }
        if let Some((owner, _)) = &self.gfx {
            let (handled, action) = self.location.handle(el, owner, self.modifiers, id, &event);
            if let Some(action) = action {
                self.tabs.send(action);
            }
            if handled {
                return;
            }
            let (handled, action) = self.find.handle(el, owner, self.modifiers, id, &event);
            if let Some(action) = action {
                self.tabs.send(Command::Send(Message::Find(action)));
            }
            if handled {
                return;
            }
        }
        let (x, py) = self.cursor;
        let y = py - self.header() as f32;
        let modifiers = self.mods();
        match event {
            WindowEvent::Focused(true) => self.focused = true,
            WindowEvent::Focused(false) => {
                self.focused = false;
                self.clipboard.cancel();
                self.modifiers = ModifiersState::empty();
                self.pressed = None;
                self.page_buttons = 0;
            }
            WindowEvent::CloseRequested => el.exit(),
            WindowEvent::RedrawRequested => {
                if let Err(e) = self.draw() {
                    self.error = Some(e);
                    el.exit();
                }
            }
            WindowEvent::Resized(p) => self.resize(p),
            WindowEvent::Occluded(false) => self.refresh(),
            WindowEvent::ScaleFactorChanged { scale_factor, .. } => {
                self.scale = (scale_factor as f32).clamp(1., 3.);
                self.chrome = None;
                if let Some((win, _)) = &self.gfx {
                    self.resize(win.inner_size());
                }
            }
            WindowEvent::CursorMoved { position, .. } => {
                self.cursor = (position.x as f32, position.y as f32);
                let cy = self.cursor.1 - self.header() as f32;
                if cy >= 0. || self.page_buttons != 0 {
                    self.input(Input::Move(self.cursor.0, cy));
                } else if y >= 0. {
                    self.input(Input::Leave);
                }
            }
            WindowEvent::CursorLeft { .. } => {
                self.pressed = None;
                self.input(Input::Leave);
            }
            WindowEvent::ModifiersChanged(m) => self.modifiers = m.state(),
            WindowEvent::MouseInput { button, state, .. } => {
                if self.page_buttons == 0
                    && (y < 0. || self.pressed.is_some() || self.tabs.current().failed.is_some())
                {
                    let hit = self
                        .chrome
                        .as_ref()
                        .and_then(|strip| strip.hit(x, py))
                        .and_then(|target| match (button, target) {
                            (MouseButton::Left, a) => Some((button, a)),
                            (MouseButton::Middle, Action::Select(i)) => {
                                Some((button, Action::Close(i)))
                            }
                            _ => None,
                        });
                    if state.is_pressed() {
                        self.pressed = hit;
                    } else if let Some(saved) = self.pressed.take()
                        && Some(saved) == hit
                    {
                        self.action(el, saved.1);
                    }
                    return;
                }
                let button = match button {
                    MouseButton::Left => 0,
                    MouseButton::Middle => 1,
                    MouseButton::Right => 2,
                    MouseButton::Back | MouseButton::Forward => {
                        if !state.is_pressed() {
                            self.tabs
                                .send(Command::Traverse(button == MouseButton::Forward));
                        }
                        return;
                    }
                    _ => return,
                };
                let bit = 1 << button;
                if state.is_pressed() {
                    self.page_buttons |= bit;
                } else if self.page_buttons & bit != 0 {
                    self.page_buttons &= !bit;
                } else {
                    return;
                }
                self.input(Input::Button {
                    x,
                    y,
                    down: state.is_pressed(),
                    button,
                    modifiers,
                });
            }
            WindowEvent::MouseWheel { delta, .. } if y >= 0. => match delta {
                MouseScrollDelta::LineDelta(dx, dy) => {
                    self.tabs.send(Command::ScrollLines(x, y, dx, dy));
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
                if is_synthetic && event.logical_key == Key::Named(NamedKey::Enter) {
                    return;
                }
                if let Some(action) = strip::shortcut(
                    &event.logical_key,
                    modifiers,
                    self.tabs.active,
                    self.tabs.items.len(),
                ) {
                    if pressed && !event.repeat && !is_synthetic {
                        self.action(el, action);
                    }
                    return;
                }
                if let Key::Character(c) = &event.logical_key
                    && let Some(cmd) = crate::window::zoom_command(
                        c,
                        self.modifiers.control_key(),
                        self.modifiers.alt_key(),
                    )
                {
                    if pressed {
                        self.tabs.send(Command::Zoom(cmd));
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
                        self.tabs.send(Command::Traverse(forward));
                    }
                    return;
                }
                let key = match event.logical_key {
                    Key::Named(NamedKey::F7) => {
                        if pressed && !event.repeat {
                            self.tabs.send(Command::Send(Message::ToggleCaret));
                        }
                        return;
                    }
                    Key::Named(NamedKey::F9) => {
                        if pressed && !event.repeat {
                            self.tabs.send(Command::Send(Message::FitReading));
                        }
                        return;
                    }
                    Key::Named(NamedKey::Escape) if pressed => {
                        el.exit();
                        return;
                    }
                    Key::Named(NamedKey::F5) if pressed => {
                        if !event.repeat && !is_synthetic {
                            self.tabs.send(Command::Reload);
                        }
                        return;
                    }
                    Key::Named(k) => format!("{k:?}"),
                    Key::Character(s) => s.to_string(),
                    _ => return,
                };
                if modifiers == 1 && pressed {
                    if key.eq_ignore_ascii_case("c") || key.eq_ignore_ascii_case("v") {
                        let tab = self.tabs.current();
                        if self.focused
                            && self.frame.is_some()
                            && !event.repeat
                            && !is_synthetic
                            && let Some(id) = tab.renderer
                        {
                            self.tabs.send(Command::Clipboard(self.clipboard.gesture(
                                id,
                                &tab.url,
                                key.eq_ignore_ascii_case("v"),
                            )));
                        }
                        return;
                    }
                    if key.eq_ignore_ascii_case("q") {
                        el.exit();
                        return;
                    }
                    if key.eq_ignore_ascii_case("r") {
                        if !event.repeat && !is_synthetic {
                            self.tabs.send(Command::Reload);
                        }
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

// Include the host strip in the output bitmap limit, even at maximum
// viewport sizes. Validate before allocating a window or a frame.
fn fit_window(mut size: Size, header: u32, gpu: bool) -> std::io::Result<Size> {
    size.bytes()?;
    let limit = if gpu { lode_gpu::MAX_VIEWPORT } else { 16384 };
    size.width = size.width.min(limit);
    let max_height = limit.min(lode_ipc::MAX_PIXELS as u32 / size.width);
    size.height = size.height.min(max_height.saturating_sub(header));
    size.bytes()?;
    Ok(size)
}

pub(super) fn run(
    source: Source,
    mut settings: Settings,
    gpu: bool,
    directory: Option<&std::path::Path>,
) -> Result<(), String> {
    settings.size = fit_window(settings.size, strip::HEIGHT, gpu).map_err(|e| e.to_string())?;
    let events = EventLoop::<()>::with_user_event()
        .build()
        .map_err(|e| e.to_string())?;
    let mut app = App {
        clipboard: clipboard::Clipboard::new(&events),
        focused: false,
        location: address::Dialog::new(settings.network),
        find: Default::default(),
        gpu,
        gfx: None,
        size: settings.size,
        cursor: (0., 0.),
        modifiers: ModifiersState::default(),
        tabs: Tabs::new(source, settings, events.create_proxy()).map_err(|e| e.to_string())?,
        chrome: None,
        scale: 1.,
        pressed: None,
        page_buttons: 0,
        output: Frame {
            width: 0,
            height: 0,
            rgba: vec![],
        },
        frame: None,
        error: None,
        downloads: downloads::Host::new(directory, events.create_proxy())
            .map_err(|e| e.to_string())?,
        page_id: None,
    };
    let result = events.run_app(&mut app);
    app.clipboard.cancel();
    result.map_err(|e| e.to_string())?;
    app.error.map_or(Ok(()), Err)
}

#[test]
fn strip_shares_the_output_pixel_budget() {
    let size = Size {
        width: 4096,
        height: 4096,
        scale: 1.,
    };
    for gpu in [false, true] {
        let fit = fit_window(size, 126, gpu).unwrap();
        assert_eq!(fit.height + 126, 4096);
        assert!(
            fit_window(
                Size {
                    height: u32::MAX,
                    ..size
                },
                42,
                gpu
            )
            .is_err()
        );
    }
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
