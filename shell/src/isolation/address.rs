//! Host-only location and search UI. Web content cannot open this window,
//! read edits, or request a search. No suggestions or network while editing.
use super::{Buffer, Command, network};
use lodestone::{AllowAll, Engine, InputEvent, Key, Modifiers, Url, View, ViewConfig};
use std::sync::Arc;
use winit::{
    dpi::LogicalSize,
    event::{Ime, MouseButton, WindowEvent},
    event_loop::ActiveEventLoop,
    keyboard::{Key as WKey, ModifiersState, NamedKey},
    window::{Window, WindowId},
};

#[derive(Clone, Copy, PartialEq, Eq)]
enum Mode {
    Address,
    Search,
}

fn destination(mode: Mode, text: &str) -> Option<Url> {
    let text = text.trim();
    if text.is_empty() || text.len() > lode_ipc::MAX_URL || text.chars().any(char::is_control) {
        return None;
    }
    let url = match mode {
        Mode::Search => {
            let mut url = Url::parse("https://duckduckgo.com/").ok()?;
            url.query_pairs_mut().append_pair("q", text);
            url
        }
        Mode::Address => {
            // Never reinterpret a refused URL, local path or malformed address
            // as a search. Bare host names default to HTTPS.
            if text.starts_with(['/', '?', '#']) || text.contains('\\') {
                return None;
            }
            if text.contains("://") {
                Url::parse(text).ok()?
            } else {
                let host = text.split(['/', '?', '#']).next()?;
                if !host.starts_with('[')
                    && host.contains(':')
                    && host.split_once(':')?.1.parse::<u16>().is_err()
                {
                    return None;
                }
                Url::parse(&format!("https://{text}")).ok()?
            }
        }
    };
    network::allowed(&url).then_some(url)
}

/// What the location window would open for a typed address or a typed search.
pub(super) fn typed(search: bool, text: &str) -> Option<Url> {
    destination(if search { Mode::Search } else { Mode::Address }, text)
}

fn key(ui: &mut View, key: Key, mods: ModifiersState) {
    for pressed in [true, false] {
        ui.send_input(InputEvent::Key {
            key,
            pressed,
            modifiers: Modifiers {
                ctrl: mods.control_key(),
                meta: mods.super_key(),
                shift: mods.shift_key(),
                alt: mods.alt_key(),
            },
        });
    }
}

fn field(ui: &mut View) -> lodestone::NodeHandle {
    ui.mutate(|doc| doc.element_by_id("address"))
        .flatten()
        .expect("static address control")
}

fn form(ui: &mut View, mode: Mode, value: &str, hint: &'static str) {
    let (label, action, alternative) = match mode {
        Mode::Address => ("Address", "Go", "Search DuckDuckGo   Ctrl+K"),
        Mode::Search => ("Search DuckDuckGo", "Search", "Open an address   Ctrl+L"),
    };
    let html = include_str!("address.html")
        .replace("{{mode}}", label)
        .replace("{{action}}", action)
        .replace("{{alternative}}", alternative)
        .replace("{{hint}}", hint);
    ui.load_html(&html, Url::parse("about:blank").unwrap());
    // User and page strings are assigned only as control values.
    let input = field(ui);
    ui.set_form_value(input, value);
    key(ui, Key::Char('a'), ModifiersState::CONTROL);
}

struct Bar {
    window: Arc<Window>,
    surface: Buffer,
    ui: Box<View>,
    mode: Mode,
    mods: ModifiersState,
    cursor: Option<(f32, f32)>,
    pressed: Option<String>,
}

impl Bar {
    fn new(el: &ActiveEventLoop) -> Result<Self, String> {
        let window = Arc::new(
            el.create_window(
                Window::default_attributes()
                    .with_title("Location — Lodestone")
                    .with_resizable(false)
                    .with_inner_size(LogicalSize::new(640., 140.)),
            )
            .map_err(|e| e.to_string())?,
        );
        window.set_ime_allowed(true);
        let ctx = softbuffer::Context::new(window.clone()).map_err(|e| e.to_string())?;
        let surface = softbuffer::Surface::new(&ctx, window.clone()).map_err(|e| e.to_string())?;
        let ui = Box::new(
            Engine::new(Default::default()).create_view(ViewConfig::default(), Box::new(AllowAll)),
        );
        Ok(Self {
            window,
            surface,
            ui,
            mode: Mode::Address,
            mods: ModifiersState::empty(),
            cursor: None,
            pressed: None,
        })
    }

    fn set(&mut self, mode: Mode, address: &str, network: bool) {
        self.pressed = None;
        self.mode = mode;
        let hint = if !network {
            "Network disabled"
        } else if mode == Mode::Address {
            "Enter to open · Esc to close"
        } else {
            "Only Enter or Search sends your query"
        };
        form(
            &mut self.ui,
            mode,
            if mode == Mode::Address { address } else { "" },
            hint,
        );
        self.window.request_redraw();
    }

    fn draw(&mut self) {
        let size = self.window.inner_size();
        if size.width == 0
            || size.height == 0
            || u64::from(size.width) * u64::from(size.height) > 4_194_304
        {
            return;
        }
        self.ui.resize(ViewConfig {
            width: size.width,
            height: size.height,
            scale_factor: self.window.scale_factor() as f32,
        });
        crate::window::blit(&mut self.surface, size, &self.ui.render());
    }

    fn edit(&mut self, logical: &WKey, text: Option<&str>) {
        let k = match logical {
            WKey::Named(NamedKey::Backspace) => Key::Backspace,
            WKey::Named(NamedKey::Delete) => Key::Delete,
            WKey::Named(NamedKey::ArrowLeft) => Key::ArrowLeft,
            WKey::Named(NamedKey::ArrowRight) => Key::ArrowRight,
            WKey::Named(NamedKey::Home) => Key::Home,
            WKey::Named(NamedKey::End) => Key::End,
            WKey::Named(NamedKey::Space) => Key::Space,
            WKey::Character(c) if self.mods.control_key() || self.mods.super_key() => {
                if !c.eq_ignore_ascii_case("a") {
                    return;
                }
                Key::Char('a')
            }
            WKey::Character(_) => {
                if let Some(text) = text {
                    self.ui.send_input(InputEvent::Text {
                        text: text.to_owned(),
                    });
                }
                return;
            }
            _ => return,
        };
        key(&mut self.ui, k, self.mods)
    }
}

#[derive(Default)]
pub(super) struct Dialog {
    bar: Option<Bar>,
    pub(super) address: String,
    network: bool,
}

impl Dialog {
    pub(super) fn new(network: bool) -> Self {
        Self {
            network,
            ..Self::default()
        }
    }

    pub(super) fn open_address(&mut self, el: &ActiveEventLoop) {
        self.open(el, Mode::Address);
    }

    fn open(&mut self, el: &ActiveEventLoop, mode: Mode) {
        if self.bar.is_none() {
            match Bar::new(el) {
                Ok(bar) => self.bar = Some(bar),
                Err(e) => eprintln!("Cannot open location window: {e}"),
            }
        }
        if let Some(bar) = &mut self.bar {
            bar.set(mode, &self.address, self.network);
            bar.window.focus_window();
        }
    }

    pub(super) fn handle(
        &mut self,
        el: &ActiveEventLoop,
        owner: &Window,
        mods: ModifiersState,
        id: WindowId,
        event: &WindowEvent,
    ) -> (bool, Option<Command>) {
        let main = owner.id() == id;
        let address = &self.address;
        let network = self.network;
        if !main && self.bar.as_ref().is_none_or(|b| b.window.id() != id) {
            return (false, None);
        }
        let mods = if main {
            mods
        } else {
            self.bar.as_ref().unwrap().mods
        };
        if let WindowEvent::KeyboardInput {
            event: k,
            is_synthetic: false,
            ..
        } = event
            && let WKey::Character(c) = &k.logical_key
            && (mods.control_key() || mods.super_key())
            && !mods.alt_key()
            && (c.eq_ignore_ascii_case("l") || c.eq_ignore_ascii_case("k"))
        {
            if k.state.is_pressed() && !k.repeat {
                let mode = if c.eq_ignore_ascii_case("k") {
                    Mode::Search
                } else {
                    Mode::Address
                };
                self.open(el, mode);
            }
            return (true, None);
        }
        if main {
            return (false, None);
        }
        let b = self.bar.as_mut().unwrap();
        let mut submit = false;
        let mut action = None;
        let mut close = false;
        match event {
            WindowEvent::CloseRequested => close = true,
            WindowEvent::KeyboardInput {
                event: k,
                is_synthetic: false,
                ..
            } if k.state.is_pressed() => match k.logical_key {
                WKey::Named(NamedKey::Escape) => close = true,
                WKey::Named(NamedKey::Enter) => submit = !k.repeat,
                _ => b.edit(&k.logical_key, k.text.as_deref()),
            },
            WindowEvent::Ime(Ime::Commit(s)) => {
                b.ui.send_input(InputEvent::Text { text: s.clone() })
            }
            WindowEvent::ModifiersChanged(m) => b.mods = m.state(),
            WindowEvent::Focused(false) => {
                b.mods = ModifiersState::empty();
                b.pressed = None;
            }
            WindowEvent::CursorMoved { position, .. } => {
                let p = position.to_logical::<f32>(b.window.scale_factor());
                b.cursor = Some((p.x, p.y));
            }
            WindowEvent::CursorLeft { .. } => b.cursor = None,
            WindowEvent::MouseInput {
                button: MouseButton::Left,
                state,
                ..
            } => {
                let hit = b.cursor.and_then(|(x, y)| b.ui.hit_test(x, y)?.id);
                if state.is_pressed() {
                    b.pressed = hit;
                } else if b.pressed.take() == hit {
                    match hit.as_deref() {
                        Some("submit") => submit = true,
                        Some("address") => key(&mut b.ui, Key::Char('a'), ModifiersState::CONTROL),
                        Some("back") => action = Some(Command::Traverse(false)),
                        Some("forward") => action = Some(Command::Traverse(true)),
                        Some("reload") => action = Some(Command::Reload),
                        Some("switch") => b.set(
                            if b.mode == Mode::Search {
                                Mode::Address
                            } else {
                                Mode::Search
                            },
                            address,
                            network,
                        ),
                        _ => {}
                    }
                }
            }
            WindowEvent::RedrawRequested => {
                b.draw();
                return (true, None);
            }
            _ => return (true, None),
        }
        if submit && network {
            let input = field(&mut b.ui);
            let text = b.ui.form_value(input).unwrap_or_default();
            if let Some(target) = destination(b.mode, &text) {
                action = Some(Command::Navigate(target));
            } else {
                form(&mut b.ui, b.mode, &text, "Invalid or blocked entry");
            }
        }
        b.ui.drain_events();
        if close || action.is_some() {
            self.bar = None;
            owner.focus_window();
        } else {
            b.window.request_redraw()
        }
        (true, action)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn address_rejects_non_web_targets_and_never_switches_to_search() {
        for text in [
            "file:///tmp/page",
            "data:text/html,test",
            "javascript:alert(1)",
            "https://u:p@a.test",
            "https://a.test:25/",
            "/tmp/a",
            "two words",
            "a\nb",
            "",
        ] {
            assert!(destination(Mode::Address, text).is_none(), "{text}");
        }
        assert_eq!(
            destination(Mode::Address, "host.example:444/path")
                .unwrap()
                .as_str(),
            "https://host.example:444/path"
        );
        let u = destination(Mode::Search, "svenska & dansk #å+").unwrap();
        assert_eq!(u.host_str(), Some("duckduckgo.com"));
        assert_eq!(
            u.query_pairs().collect::<Vec<_>>(),
            vec![("q".into(), "svenska & dansk #å+".into())]
        );
        assert!(u.fragment().is_none());
        assert!(destination(Mode::Search, &"ö".repeat(4096)).is_none());
    }

    #[test]
    fn address_and_search_controls_are_clickable_at_both_scales() {
        let mut ui =
            Engine::new(Default::default()).create_view(ViewConfig::default(), Box::new(AllowAll));
        for (mode, scale) in [(Mode::Address, 1), (Mode::Search, 2)] {
            ui.resize(ViewConfig {
                width: 640 * scale,
                height: 140 * scale,
                scale_factor: scale as f32,
            });
            form(&mut ui, mode, "", "");
            let _ = ui.render();
            for (x, y, id) in [
                (32., 60., "address"),
                (585., 60., "submit"),
                (62., 110., "back"),
                (170., 110., "forward"),
                (270., 110., "reload"),
                (400., 110., "switch"),
            ] {
                assert_eq!(ui.hit_test(x, y).unwrap().id.as_deref(), Some(id));
            }
        }
    }

    #[test]
    fn host_editor_selects_the_current_url_and_edits_unicode() {
        let mut ui =
            Engine::new(Default::default()).create_view(ViewConfig::default(), Box::new(AllowAll));
        let raw = "https://a.test/?x=<input>";
        form(&mut ui, Mode::Address, raw, "");
        let input = field(&mut ui);
        assert_eq!(ui.form_value(input).as_deref(), Some(raw));
        assert_eq!(ui.focused_id().as_deref(), Some("address"));
        ui.send_input(InputEvent::Text {
            text: "Hej🌍".into(),
        });
        key(&mut ui, Key::Backspace, ModifiersState::empty());
        assert_eq!(ui.form_value(input).as_deref(), Some("Hej"));
        form(&mut ui, Mode::Search, "", "");
        let input = field(&mut ui);
        assert_eq!(ui.form_value(input).as_deref(), Some(""));
    }
}
