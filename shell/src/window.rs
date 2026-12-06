//! Window mode: winit window + softbuffer blit of `View::render()`.

use std::num::NonZeroU32;
use std::rc::Rc;
use std::sync::Arc;

use lodestone::{
    Cursor, InputEvent, Key as EngineKey, Modifiers, PointerButton, View, ViewConfig, ViewEvent,
};
use winit::application::ApplicationHandler;
use winit::dpi::PhysicalSize;
use winit::event::{ElementState, MouseButton, MouseScrollDelta, WindowEvent};
use winit::event_loop::{ActiveEventLoop, ControlFlow, EventLoop};
use winit::keyboard::{Key, ModifiersState, NamedKey};
use winit::window::{CursorIcon, Window, WindowId};

/// Pixels scrolled per mouse-wheel line (CSS px); keys scroll in the engine.
const LINE_PX: f32 = 40.0;

pub fn run(view: View, print_events: bool) -> Result<(), String> {
    let event_loop =
        EventLoop::<()>::new().map_err(|e| format!("cannot create event loop: {e}"))?;
    event_loop.set_control_flow(ControlFlow::Wait);
    // A network load finishes on a worker thread: the waker wakes the event loop, which pumps.
    let proxy = event_loop.create_proxy();
    let mut view = view;
    view.set_waker(Arc::new(move || {
        let _ = proxy.send_event(());
    }));
    let mut app = App {
        view,
        print_events,
        gfx: None,
        modifiers: ModifiersState::empty(),
        pointer: (0.0, 0.0),
        error: None,
    };
    event_loop
        .run_app(&mut app)
        .map_err(|e| format!("event loop error: {e}"))?;
    app.error.map_or(Ok(()), Err)
}

struct Gfx {
    window: Rc<Window>,
    surface: softbuffer::Surface<Rc<Window>, Rc<Window>>,
}

struct App {
    view: View,
    print_events: bool,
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
        if let Err(e) = crate::report_events(&mut self.view, self.print_events) {
            // Keep the window open on a failed navigation; just report it.
            eprintln!("lode-shell: {e}");
        }
        if let Some(gfx) = &self.gfx {
            let title = self.view.title().unwrap_or_default();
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
        self.view.resize(ViewConfig {
            width: size.width,
            height: size.height,
            scale_factor: scale,
        });
        self.sync_events();
    }

    fn scroll(&mut self, dx: f32, dy: f32) {
        let (x, y) = self.pointer;
        self.view.send_input(InputEvent::WheelAt {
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

    /// Sends a pointer or key event and acts on the events it caused: the window cursor, new-view
    /// requests (this host has one view, so they are only reported) and a failed navigation. The
    /// events are taken here because the shared reporting (`report_events`) would drop them.
    fn pointer_input(&mut self, event: InputEvent) {
        self.view.send_input(event);
        for e in self.view.drain_events() {
            if self.print_events {
                eprintln!("event: {e:?}");
            }
            match e {
                ViewEvent::CursorChanged { cursor } => {
                    if let Some(gfx) = &self.gfx {
                        gfx.window.set_cursor(icon(cursor));
                    }
                }
                ViewEvent::OpenInNewViewRequested { url, disposition } => {
                    eprintln!("lode-shell: new view requested ({disposition:?}): {url}");
                }
                ViewEvent::ContextMenuRequested { x, y } => {
                    // No menu in this host: print what is there, for manual testing.
                    eprintln!(
                        "lode-shell: context menu at ({x}, {y}): {:?}",
                        self.view.context_info(x, y)
                    );
                }
                ViewEvent::LoadFailed { url, error, .. } => {
                    eprintln!("lode-shell: failed to load {url}: {error}");
                }
                _ => {}
            }
        }
        self.sync_events();
    }

    fn redraw(&mut self) {
        let Some(gfx) = &mut self.gfx else { return };
        let size = gfx.window.inner_size();
        let (Some(w), Some(h)) = (NonZeroU32::new(size.width), NonZeroU32::new(size.height)) else {
            return;
        };
        let frame = self.view.render();
        if gfx.surface.resize(w, h).is_err() {
            return;
        }
        let Ok(mut buffer) = gfx.surface.buffer_mut() else {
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
                    self.view.set_zoom(cmd.apply(self.view.zoom()));
                    self.sync_events();
                }
            }
            Key::Named(named) if history_command(*named, ctrl, alt, shift).is_some() => {
                match history_command(*named, ctrl, alt, shift) {
                    Some(HistoryCommand::Back) => {
                        self.view.go_back();
                    }
                    Some(HistoryCommand::Forward) => {
                        self.view.go_forward();
                    }
                    None => {}
                }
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

    fn reload(&mut self) {
        self.view.reload();
        self.sync_events();
    }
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

impl ApplicationHandler for App {
    fn user_event(&mut self, _event_loop: &ActiveEventLoop, (): ()) {
        self.sync_events();
    }

    fn resumed(&mut self, event_loop: &ActiveEventLoop) {
        if self.gfx.is_some() {
            return;
        }
        let vp = self.view.viewport();
        let attrs = Window::default_attributes()
            .with_title("Lodestone")
            .with_inner_size(winit::dpi::LogicalSize::new(
                f64::from(vp.width) / f64::from(vp.scale_factor),
                f64::from(vp.height) / f64::from(vp.scale_factor),
            ));
        let setup = event_loop
            .create_window(attrs)
            .map_err(|e| format!("cannot create window: {e}"))
            .map(Rc::new)
            .and_then(|window| {
                let context = softbuffer::Context::new(Rc::clone(&window))
                    .map_err(|e| format!("cannot create graphics context: {e}"))?;
                let surface = softbuffer::Surface::new(&context, Rc::clone(&window))
                    .map_err(|e| format!("cannot create surface: {e}"))?;
                Ok(Gfx { window, surface })
            });
        match setup {
            Ok(gfx) => {
                let size = gfx.window.inner_size();
                self.gfx = Some(gfx);
                self.resize(size);
                self.sync_events();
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
                // The engine's coordinates are CSS px of the zoomed layout.
                let scale = self.view.effective_scale();
                let (dx, dy) = match delta {
                    MouseScrollDelta::LineDelta(x, y) => (-x * LINE_PX, -y * LINE_PX),
                    MouseScrollDelta::PixelDelta(p) => {
                        (-(p.x as f32) / scale, -(p.y as f32) / scale)
                    }
                };
                self.scroll(dx, dy);
            }
            WindowEvent::CursorMoved { position, .. } => {
                let scale = self.view.effective_scale();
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
