//! Native find window. Its input, drawing and shortcuts belong to the shell.
//! The page only sees the engine's normal find highlights and scrolling.
use lode_ipc::{Find, FindCount, MAX_QUERY};
use lodestone::{AllowAll, Engine, FindOptions, Url, View, ViewConfig};
use std::sync::Arc;
use winit::{
    dpi::{LogicalPosition, LogicalSize},
    event::{Ime, MouseButton, WindowEvent},
    event_loop::ActiveEventLoop,
    keyboard::{Key, ModifiersState, NamedKey},
    window::{Window, WindowId},
};

/// Shared PNG command protocol. An unavailable index must not silently
/// capture the wrong match. Avoid writing the query to diagnostics.
pub(crate) fn capture(
    options: &crate::Options,
    mut run: impl FnMut(Find) -> Result<Option<FindCount>, String>,
) -> Result<(), String> {
    let Some(action) = options.find.clone() else {
        return Ok(());
    };
    let mut status = run(action)?.ok_or("no document for --find")?;
    if let Some(i) = options.find_index {
        if i > status.1 {
            return Err(format!("requested match {i} but only {} found", status.1));
        }
        status = run(Find::Select(i))?
            .filter(|s| s.0 == i)
            .ok_or("find selection changed before capture")?;
    }
    eprintln!("find: {} of {}", status.0, status.1);
    Ok(())
}

pub(crate) fn apply(view: &mut View, action: Find) {
    match action {
        Find::Set {
            query,
            case_sensitive,
            whole_word,
            ignore_accents,
        } => {
            let mut opts = FindOptions::default();
            opts.case_sensitive = case_sensitive;
            opts.whole_word = whole_word;
            opts.ignore_accents = ignore_accents;
            view.find(&query, opts);
        }
        Find::Select(index) => {
            if let Some(i) = index.checked_sub(1) {
                view.find_at(usize::from(i));
            }
        }
        Find::Next => {
            view.find_next();
        }
        Find::Previous => {
            view.find_previous();
        }
        Find::Close => view.stop_finding(),
    }
}

pub(crate) fn count(view: &View) -> Option<FindCount> {
    view.current_find()
        .map(|r| (r.active.map_or(0, |i| i as u16 + 1), r.matches as u16))
}

#[derive(Default)]
struct Editor {
    text: String,
    // Both positions are UTF-8 boundaries. Never pass bytes into page input.
    anchor: usize,
    caret: usize,
    case: bool,
    word: bool,
    accents: bool,
}

impl Editor {
    fn search(&self) -> Find {
        if self.text.is_empty() {
            return Find::Close;
        }
        Find::Set {
            query: self.text.clone(),
            case_sensitive: self.case,
            whole_word: self.word,
            ignore_accents: self.accents,
        }
    }
    fn select_all(&mut self) {
        self.anchor = 0;
        self.caret = self.text.len();
    }
    fn range(&self) -> std::ops::Range<usize> {
        self.caret.min(self.anchor)..self.caret.max(self.anchor)
    }
    fn insert(&mut self, value: &str) -> Option<Find> {
        let r = self.range();
        let limit = MAX_QUERY - (self.text.chars().count() - self.text[r.clone()].chars().count());
        let add: String = value
            .chars()
            .filter(|c| !c.is_control())
            .take(limit)
            .collect();
        if add.is_empty() && (!value.is_empty() || r.is_empty()) {
            return None;
        }
        self.caret = r.start + add.len();
        self.anchor = self.caret;
        self.text.replace_range(r, &add);
        Some(self.search())
    }
    fn press(&mut self, key: &Key, text: Option<&str>, mods: ModifiersState) -> Option<Find> {
        let command = mods.control_key() || mods.super_key();
        let shift = mods.shift_key();
        let step = if shift { Find::Previous } else { Find::Next };
        let left = self.text[..self.caret]
            .char_indices()
            .next_back()
            .map_or(0, |(i, _)| i);
        let right = self.text[self.caret..]
            .chars()
            .next()
            .map_or(self.caret, |c| self.caret + c.len_utf8());
        match key {
            Key::Named(NamedKey::Enter | NamedKey::F3) => return Some(step),
            Key::Character(s) if command && s.eq_ignore_ascii_case("g") => return Some(step),
            Key::Character(s)
                if command && (s.eq_ignore_ascii_case("a") || s.eq_ignore_ascii_case("f")) =>
            {
                self.select_all();
                return None;
            }
            Key::Character(s) if mods.alt_key() && !command && s.eq_ignore_ascii_case("c") => {
                self.case = !self.case;
                return Some(self.search());
            }
            Key::Character(s) if mods.alt_key() && !command && s.eq_ignore_ascii_case("w") => {
                self.word = !self.word;
                return Some(self.search());
            }
            Key::Character(s) if mods.alt_key() && !command && s.eq_ignore_ascii_case("i") => {
                self.accents = !self.accents;
                return Some(self.search());
            }
            Key::Named(k @ (NamedKey::Backspace | NamedKey::Delete)) => {
                if self.anchor == self.caret {
                    self.anchor = if *k == NamedKey::Backspace {
                        left
                    } else {
                        right
                    };
                }
                return self.insert("");
            }
            Key::Named(NamedKey::ArrowLeft) => {
                self.caret = if !shift && self.anchor != self.caret {
                    self.range().start
                } else {
                    left
                }
            }
            Key::Named(NamedKey::ArrowRight) => {
                self.caret = if !shift && self.anchor != self.caret {
                    self.range().end
                } else {
                    right
                }
            }
            Key::Named(NamedKey::Home) => self.caret = 0,
            Key::Named(NamedKey::End) => self.caret = self.text.len(),
            Key::Character(_) | Key::Named(NamedKey::Space) if !command || mods.alt_key() => {
                return self.insert(text?);
            }
            _ => return None,
        }
        if !shift {
            self.anchor = self.caret;
        }
        None
    }
    fn markup(&self, count: Option<FindCount>) -> String {
        fn escape(s: &str) -> String {
            s.replace('&', "&amp;")
                .replace('<', "&lt;")
                .replace('>', "&gt;")
        }
        let r = self.range();
        let field = if self.text.is_empty() {
            "<span class=cursor></span><span class=hint>Find in page</span>".into()
        } else {
            // Keep the insertion point in view for long input.
            let start = self.text[..self.caret]
                .char_indices()
                .rev()
                .nth(13)
                .map_or(0, |(i, _)| i);
            let before = escape(&self.text[start..r.start.max(start)]);
            let selected = escape(&self.text[r.start.max(start)..r.end]);
            let after = escape(&self.text[r.end..]);
            let cursor = "<span class=cursor></span>";
            let mid = if r.is_empty() {
                cursor.into()
            } else {
                format!("<span class=selection>{selected}</span>")
            };
            format!("{before}{mid}{after}")
        };
        let status = match count {
            _ if self.text.is_empty() => String::new(),
            None => "…".into(),
            Some((_, 0)) => "No match".into(),
            Some((active, total)) => format!("{active} / {total}"),
        };
        format!(
            include_str!("find.html"),
            field = field,
            status = status,
            case = if self.case { "on" } else { "" },
            accents = if self.accents { "on" } else { "" },
            word = if self.word { "on" } else { "" }
        )
    }
}

struct Panel {
    window: Arc<Window>,
    surface: softbuffer::Surface<Arc<Window>, Arc<Window>>,
    ui: Box<View>,
    editor: Editor,
    count: Option<FindCount>,
    cursor: Option<(f64, f64)>,
    mods: ModifiersState,
}

impl Panel {
    fn new(el: &ActiveEventLoop, owner: &Window) -> Result<Self, String> {
        let mut attrs = Window::default_attributes()
            .with_title("Find in page — Lodestone")
            .with_resizable(false)
            .with_inner_size(LogicalSize::new(524., 108.));
        if let Ok(p) = owner.inner_position() {
            let scale = owner.scale_factor();
            let x = (f64::from(owner.inner_size().width) / scale - 540.).max(0.);
            let mut pos = p.to_logical::<f64>(scale);
            pos.x += x;
            pos.y += 12.;
            attrs = attrs.with_position(pos);
        }
        let window = Arc::new(el.create_window(attrs).map_err(|e| e.to_string())?);
        window.set_ime_allowed(true);
        window.set_ime_cursor_area(LogicalPosition::new(20., 48.), LogicalSize::new(280., 20.));
        let ctx = softbuffer::Context::new(window.clone()).map_err(|e| e.to_string())?;
        let surface = softbuffer::Surface::new(&ctx, window.clone()).map_err(|e| e.to_string())?;
        // This local UI has no network fetcher, scripts, file access or page markup.
        let ui = Box::new(
            Engine::new(Default::default()).create_view(ViewConfig::default(), Box::new(AllowAll)),
        );
        Ok(Self {
            window,
            surface,
            ui,
            editor: Editor::default(),
            count: None,
            cursor: None,
            mods: ModifiersState::empty(),
        })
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
        self.ui.load_html(
            &self.editor.markup(self.count),
            Url::parse("about:blank").unwrap(),
        );
        crate::window::blit(&mut self.surface, size, &self.ui.render());
    }
    fn click(&mut self) -> Option<Find> {
        let (x, y) = self.cursor?;
        match (x as i32, y as i32) {
            (14..=394, 14..=56) => {
                self.editor.select_all();
                None
            }
            (406..=454, 14..=56) => Some(Find::Previous),
            (460..=508, 14..=56) => Some(Find::Next),
            (14..=124, 65..=96) => {
                self.editor.case = !self.editor.case;
                Some(self.editor.search())
            }
            (132..=249, 65..=96) => {
                self.editor.word = !self.editor.word;
                Some(self.editor.search())
            }
            (257..=387, 65..=96) => {
                self.editor.accents = !self.editor.accents;
                Some(self.editor.search())
            }
            _ => None,
        }
    }
}

#[derive(Default)]
pub(crate) struct Dialog(Option<Box<Panel>>);

impl Dialog {
    pub fn report(&mut self, count: Option<FindCount>) {
        if let Some(panel) = self.0.as_mut()
            && count != panel.count
        {
            if count.is_none() {
                // A document replacement clears the search in the engine.
                // Forget the old query instead of replaying it on a new page.
                panel.editor = Editor::default();
            }
            panel.count = count;
            panel.window.request_redraw();
        }
    }

    /// Events for a closed dialog are discarded too. A key release from
    /// the search window must never go to the page behind it.
    pub fn handle(
        &mut self,
        el: &ActiveEventLoop,
        owner: &Window,
        mods: ModifiersState,
        id: WindowId,
        event: &WindowEvent,
    ) -> (bool, Option<Find>) {
        // winit synthesizes presses for keys still held during a focus
        // change. Do not type the opening F or deliver Escape to the page.
        if matches!(
            event,
            WindowEvent::KeyboardInput {
                is_synthetic: true,
                ..
            }
        ) {
            return (true, None);
        }
        if owner.id() == id {
            if let WindowEvent::KeyboardInput { event, .. } = event
                && (mods.control_key() || mods.super_key())
                && !mods.alt_key()
                && matches!(&event.logical_key,Key::Character(c) if c.eq_ignore_ascii_case("f"))
            {
                if event.state.is_pressed() && !event.repeat {
                    if let Some(p) = self.0.as_mut() {
                        p.editor.select_all();
                        p.window.focus_window();
                        p.window.request_redraw();
                    } else {
                        match Panel::new(el, owner) {
                            Ok(panel) => {
                                panel.window.request_redraw();
                                self.0 = Some(Box::new(panel));
                            }
                            Err(e) => eprintln!("Cannot open find window: {e}"),
                        }
                    }
                }
                return (true, None);
            }
            if self.0.is_some()
                && let WindowEvent::KeyboardInput { event, .. } = event
                && matches!(event.logical_key, Key::Named(NamedKey::F3))
            {
                return (
                    true,
                    event.state.is_pressed().then_some(if mods.shift_key() {
                        Find::Previous
                    } else {
                        Find::Next
                    }),
                );
            }
            return (false, None);
        }
        let Some(p) = self.0.as_mut().filter(|p| p.window.id() == id) else {
            return (true, None);
        };
        let action = match event {
            WindowEvent::CloseRequested => return self.close(owner),
            WindowEvent::KeyboardInput { event, .. } if event.state.is_pressed() => {
                if event.logical_key == Key::Named(NamedKey::Escape) {
                    return self.close(owner);
                }
                p.editor
                    .press(&event.logical_key, event.text.as_deref(), p.mods)
            }
            WindowEvent::Ime(Ime::Commit(s)) => p.editor.insert(s),
            WindowEvent::ModifiersChanged(m) => {
                p.mods = m.state();
                None
            }
            WindowEvent::Focused(false) => {
                p.mods = ModifiersState::empty();
                None
            }
            WindowEvent::CursorMoved { position, .. } => {
                let at = position.to_logical::<f64>(p.window.scale_factor());
                p.cursor = Some((at.x, at.y));
                None
            }
            WindowEvent::CursorLeft { .. } => {
                p.cursor = None;
                None
            }
            WindowEvent::MouseInput {
                button: MouseButton::Left,
                state,
                ..
            } if state.is_pressed() => p.click(),
            WindowEvent::RedrawRequested => {
                p.draw();
                return (true, None);
            }
            _ => return (true, None),
        };
        if matches!(action, Some(Find::Set { .. } | Find::Close)) {
            p.count = None;
        }
        p.window.request_redraw();
        (true, action)
    }
    fn close(&mut self, owner: &Window) -> (bool, Option<Find>) {
        self.0 = None;
        owner.focus_window();
        (true, Some(Find::Close))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn edit_unicode_and_bound_the_query() {
        let mut e = Editor::default();
        e.insert("Smör🍋");
        let press = |e: &mut Editor, k| e.press(&Key::Named(k), None, ModifiersState::empty());
        press(&mut e, NamedKey::ArrowLeft);
        press(&mut e, NamedKey::Backspace);
        assert_eq!(e.text, "Smö🍋");
        press(&mut e, NamedKey::Delete);
        e.press(
            &Key::Named(NamedKey::ArrowLeft),
            None,
            ModifiersState::SHIFT,
        );
        e.insert("å");
        assert_eq!(e.text, "Små");
        e.select_all();
        e.insert(&"a\0🍋".repeat(MAX_QUERY));
        assert_eq!(e.text.chars().count(), MAX_QUERY);
        assert!(!e.text.contains('\0'));
        assert!(e.insert("z").is_none());
        e.select_all();
        assert_eq!(press(&mut e, NamedKey::Backspace), Some(Find::Close));
    }
    #[test]
    fn markup_is_inert_and_shortcuts_change_the_search() {
        let mut e = Editor::default();
        e.insert("</div><img src=x>&");
        assert!(e.markup(None).contains("&lt;img src=x&gt;&amp;"));
        e.select_all();
        e.insert("oak");
        for key in ["c", "w"] {
            e.press(&Key::Character(key.into()), None, ModifiersState::ALT);
        }
        assert_eq!(
            e.search(),
            Find::Set {
                query: "oak".into(),
                case_sensitive: true,
                whole_word: true,
                ignore_accents: false
            }
        );
        assert_eq!(
            e.press(&Key::Named(NamedKey::Enter), None, ModifiersState::SHIFT),
            Some(Find::Previous)
        );
        assert_eq!(
            e.press(&Key::Named(NamedKey::F3), None, ModifiersState::empty()),
            Some(Find::Next)
        );
    }
}
