//! A native prompt with a static, non-scripted document. The website has
//! no access to the selected folder, the controls or the save result.
use super::Buffer;
use crate::isolation::broker::Download;
use lodestone::{AllowAll, Engine, Url, View, ViewConfig};
use std::fs::File;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::{Arc, mpsc};
use winit::{
    dpi::LogicalSize,
    event::{MouseButton, WindowEvent},
    event_loop::{ActiveEventLoop, EventLoopProxy},
    keyboard::{Key, NamedKey},
    window::{Window, WindowId},
};

struct Folder {
    handle: File,
    label: PathBuf,
}

impl Folder {
    fn open(path: &Path) -> io::Result<Self> {
        let label = path.canonicalize()?;
        let selected = label.symlink_metadata()?;
        if !selected.is_dir() {
            return Err(io::Error::other("download destination must be a directory"));
        }
        let handle = File::open(&label)?;
        let opened = handle.metadata()?;
        if !opened.is_dir() {
            return Err(io::Error::other("download destination changed"));
        }
        #[cfg(target_os = "linux")]
        {
            use std::os::unix::fs::MetadataExt;
            if (opened.dev(), opened.ino()) != (selected.dev(), selected.ino()) {
                return Err(io::Error::other(
                    "download directory replaced during startup",
                ));
            }
        }
        Ok(Self { handle, label })
    }

    #[cfg(target_os = "linux")]
    fn save(&self, name: &str, body: &[u8]) -> io::Result<()> {
        use std::{
            io::Write,
            os::{fd::AsRawFd, unix::fs::OpenOptionsExt},
        };
        if name.len() > 84
            || !name.starts_with("lodestone-")
            || !name.ends_with(".download")
            || !name
                .bytes()
                .all(|c| c.is_ascii_alphanumeric() || matches!(c, b'-' | b'_' | b'.'))
        {
            return Err(io::Error::other("invalid download basename"));
        }
        // The directory can be moved or replaced during the prompt. Bind
        // the operation to the open descriptor and never truncate a target.
        let path = PathBuf::from(format!("/proc/self/fd/{}", self.handle.as_raw_fd())).join(name);
        let mut file = File::options()
            .write(true)
            .create_new(true)
            .mode(0o600)
            .open(path)?;
        file.write_all(body)?;
        file.sync_all()
    }

    #[cfg(not(target_os = "linux"))]
    fn save(&self, _: &str, _: &[u8]) -> io::Result<()> {
        let _ = &self.handle;
        Err(io::Error::other("isolated downloads require Linux"))
    }
}

fn filename(suggestion: &str) -> String {
    // One ordinary ASCII path component, host prefix and inert suffix.
    let safe: String = suggestion
        .chars()
        .take(64)
        .map(|c| {
            if c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.') {
                c
            } else {
                '_'
            }
        })
        .collect();
    format!("lodestone-{safe}.download")
}

// Keep the full host suffix visible. Both the serialized origin
// and the sanitized basename are ASCII.
fn wrap_label(text: &str) -> String {
    let mut out = String::new();
    for (i, c) in text.chars().enumerate() {
        if i != 0 && i % 56 == 0 {
            out.push('\n');
        }
        out.push(c);
    }
    out
}

fn labels(item: &Download, name: &str) -> Result<(String, String, f64), String> {
    let source = wrap_label(&format!("{} bytes from {}", item.body.len(), item.origin));
    let label = wrap_label(name);
    let lines = source.lines().count() + label.lines().count();
    if lines > 8 {
        return Err("download origin too long to display".into());
    }
    Ok((source, label, 238. + 20. * lines.saturating_sub(2) as f64))
}

struct Dialog {
    window: Arc<Window>,
    surface: Buffer,
    ui: Box<View>,
    cursor: Option<(f32, f32)>,
    pressed: Option<Action>,
    focused: bool,
    name: String,
    origin: String,
    heading: String,
    body: Option<Vec<u8>>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Action {
    Save,
    Cancel,
}

fn form(ui: &mut View, fields: &[(&str, &str)], confirm: bool) {
    let mut html = include_str!("downloads.html").to_string();
    if confirm {
        html.push_str(r#"<div id="save">Save</div>"#);
    }
    ui.load_html(&html, Url::parse("about:blank").unwrap());
    ui.mutate(|doc| {
        for &(id, text) in fields {
            let node = doc.element_by_id(id).unwrap();
            let text = doc.create_text(text);
            doc.append_child(node, text);
        }
    });
}

impl Dialog {
    fn new(el: &ActiveEventLoop, folder: &Folder, item: Download) -> Result<Self, String> {
        let name = filename(&item.name);
        let (source, label, height) = labels(&item, &name)?;
        let window = Arc::new(
            el.create_window(
                Window::default_attributes()
                    .with_title("Confirm download — Lodestone")
                    .with_resizable(false)
                    .with_inner_size(LogicalSize::new(576., height)),
            )
            .map_err(|e| e.to_string())?,
        );
        let ctx = softbuffer::Context::new(window.clone()).map_err(|e| e.to_string())?;
        let surface = softbuffer::Surface::new(&ctx, window.clone()).map_err(|e| e.to_string())?;
        let mut ui = Box::new(
            Engine::new(Default::default()).create_view(ViewConfig::default(), Box::new(AllowAll)),
        );
        form(
            &mut ui,
            &[
                ("heading", "Save this file?"),
                ("source", &source),
                ("name", &label),
                ("folder", &folder.label.to_string_lossy()),
                ("cancel", "Cancel"),
            ],
            true,
        );
        window.request_redraw();
        Ok(Self {
            window,
            surface,
            ui,
            cursor: None,
            pressed: None,
            focused: false,
            name,
            origin: item.origin,
            heading: String::new(),
            body: Some(item.body),
        })
    }

    fn result(&mut self, heading: &str) {
        self.heading = heading.to_owned();
        self.window.set_title(&format!("{heading} — Lodestone"));
        self.pressed = None;
        form(
            &mut self.ui,
            &[
                ("heading", heading),
                ("name", &wrap_label(&self.name)),
                ("cancel", "Close"),
            ],
            false,
        );
        self.window.request_redraw();
    }

    fn hit(&self) -> Option<Action> {
        let (x, y) = self.cursor?;
        match self.ui.hit_test(x, y)?.id?.as_str() {
            "save" if self.body.is_some() => Some(Action::Save),
            "cancel" => Some(Action::Cancel),
            _ => None,
        }
    }

    fn event(&mut self, event: &WindowEvent) -> Option<Action> {
        match event {
            WindowEvent::CloseRequested => return Some(Action::Cancel),
            WindowEvent::KeyboardInput { event, .. }
                if event.state.is_pressed()
                    && event.logical_key == Key::Named(NamedKey::Escape) =>
            {
                return Some(Action::Cancel);
            }
            WindowEvent::Focused(focused) => {
                self.focused = *focused;
                self.pressed = None;
            }
            WindowEvent::CursorMoved { position, .. } => {
                let p = position.to_logical::<f32>(self.window.scale_factor());
                self.cursor = Some((p.x, p.y));
            }
            WindowEvent::CursorLeft { .. } => {
                self.cursor = None;
                self.pressed = None;
            }
            WindowEvent::MouseInput {
                button: MouseButton::Left,
                state,
                ..
            } if self.focused => {
                let hit = self.hit();
                if state.is_pressed() {
                    self.pressed = hit;
                } else if self.pressed.take() == hit {
                    return hit;
                }
            }
            WindowEvent::RedrawRequested => {
                let size = self.window.inner_size();
                if size.width > 0
                    && size.height > 0
                    && u64::from(size.width) * u64::from(size.height) <= 4_194_304
                {
                    self.ui.resize(ViewConfig {
                        width: size.width,
                        height: size.height,
                        scale_factor: self.window.scale_factor() as f32,
                    });
                    crate::window::blit(&mut self.surface, size, &self.ui.render());
                }
            }
            _ => {}
        }
        None
    }
}

pub(super) struct Host {
    folder: Option<Arc<Folder>>,
    dialog: Option<Dialog>,
    wake: EventLoopProxy<()>,
    writer: Option<(std::thread::JoinHandle<()>, mpsc::Receiver<io::Result<()>>)>,
}

impl Host {
    pub(super) fn new(dir: Option<&Path>, wake: EventLoopProxy<()>) -> io::Result<Self> {
        Ok(Self {
            folder: dir.map(Folder::open).transpose()?.map(Arc::new),
            dialog: None,
            wake,
            writer: None,
        })
    }

    pub(super) fn offer(&mut self, el: &ActiveEventLoop, file: Download) {
        if self.writer.is_none()
            && self.dialog.is_none()
            && let Some(folder) = &self.folder
        {
            match Dialog::new(el, folder, file) {
                Ok(dialog) => self.dialog = Some(dialog),
                Err(e) => eprintln!("Download prompt unavailable: {e}"),
            }
        }
    }
    pub(super) fn dismiss(&mut self) {
        self.dialog = None;
    }

    pub(super) fn handle(&mut self, id: WindowId, event: &WindowEvent) -> bool {
        let Some(d) = self.dialog.as_mut().filter(|d| d.window.id() == id) else {
            return false;
        };
        if let Some(action) = d.event(event) {
            self.act(action);
        }
        true
    }

    fn act(&mut self, action: Action) {
        let Some(d) = self.dialog.as_mut() else {
            return;
        };
        match action {
            Action::Cancel => self.dismiss(),
            Action::Save => {
                let Some(body) = d.body.take() else {
                    return;
                };
                let Some(folder) = self.folder.clone() else {
                    return;
                };
                let name = d.name.clone();
                let wake = self.wake.clone();
                let (tx, rx) = mpsc::sync_channel(1);
                match std::thread::Builder::new()
                    .name("lode-save".into())
                    .spawn(move || {
                        let _ = tx.send(folder.save(&name, &body));
                        let _ = wake.send_event(());
                    }) {
                    Ok(handle) => {
                        self.writer = Some((handle, rx));
                        d.result("Saving…");
                    }
                    Err(_) => d.result("Could not start download"),
                }
            }
        }
    }

    /// The open prompt as an agent reads it: the file it offers, or how saving went.
    pub(super) fn prompt(&self) -> Option<String> {
        let d = self.dialog.as_ref()?;
        Some(match &d.body {
            Some(body) => format!(
                "Download offered: {} ({} bytes from {}). Accept or refuse it.",
                d.name,
                body.len(),
                d.origin
            ),
            None => format!("Download {}: {}", d.name, d.heading),
        })
    }

    /// An agent's answer to the prompt: what the Save and Cancel buttons do. A finished
    /// prompt is closed by either.
    pub(super) fn decide(&mut self, accept: bool) -> bool {
        let open = self.dialog.as_ref().is_some_and(|d| d.body.is_some());
        if open {
            self.act(if accept { Action::Save } else { Action::Cancel });
        }
        open
    }

    pub(super) fn poll(&mut self) {
        let Some((_, rx)) = &self.writer else { return };
        let heading = match rx.try_recv() {
            Ok(Ok(())) => "Download saved",
            Ok(Err(e)) if e.kind() == io::ErrorKind::AlreadyExists => "File already exists",
            Err(mpsc::TryRecvError::Empty) => return,
            _ => "Could not save file",
        };
        self.writer = None;
        if let Some(dialog) = &mut self.dialog {
            dialog.result(heading);
        }
    }
}

impl Drop for Host {
    fn drop(&mut self) {
        if let Some((handle, _)) = self.writer.take() {
            let _ = handle.join();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn long_origins_and_names_leave_room_for_the_confirmation() {
        let mut item = Download {
            origin: format!("https://{}example.org:8443", "very-long-host.".repeat(15)),
            name: "x".repeat(64),
            body: vec![],
        };
        let name = filename(&item.name);
        let (source, label, height) = labels(&item, &name).unwrap();
        assert_eq!(
            source.lines().collect::<String>(),
            format!("0 bytes from {}", item.origin)
        );
        assert_eq!(label.lines().collect::<String>(), name);
        assert!(height > 238.);
        for scale in [1., 2.] {
            let config = ViewConfig {
                width: (576. * scale) as u32,
                height: (height * scale) as u32,
                scale_factor: scale as f32,
            };
            let mut view = Engine::new(Default::default()).create_view(config, Box::new(AllowAll));
            form(&mut view, &[("source", &source), ("name", &label)], true);
            let _ = view.render();
            let button = view.hit_test(500., height as f32 - 38.).unwrap();
            assert_eq!(button.id.as_deref(), Some("save"));
            assert_ne!(
                view.hit_test(500., 200.).and_then(|hit| hit.id).as_deref(),
                Some("save")
            );
        }
        item.origin = "a".repeat(1000);
        assert!(labels(&item, &name).is_err());
    }

    #[test]
    fn names_stay_one_bounded_inert_component() {
        for s in [
            "../../file",
            "/tmp/x",
            "script.sh",
            "../../\u{202e}a",
            "",
            &"x".repeat(200),
        ] {
            let name = filename(s);
            assert!(name.len() <= 84 && name.is_ascii());
            assert!(name.starts_with("lodestone-") && name.ends_with(".download"));
            assert_eq!(Path::new(&name).file_name().unwrap(), name.as_str());
        }
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn replacement_and_symlinks_never_redirect_the_write() {
        use std::{
            fs,
            os::unix::{fs::PermissionsExt, fs::symlink},
        };
        let base = std::env::temp_dir().join(format!("lode-save-{}", std::process::id()));
        fs::create_dir(&base).unwrap();
        let dir = base.join("selected");
        fs::create_dir(&dir).unwrap();
        let folder = Folder::open(&dir).unwrap();
        let moved = base.join("moved");
        fs::rename(&dir, &moved).unwrap();
        fs::create_dir(&dir).unwrap();
        assert!(folder.save("../file", b"no").is_err());
        assert!(folder.save("lodestone-../file.download", b"no").is_err());
        assert!(folder.save("lodestone-script.sh", b"no").is_err());
        let name = filename("test.bin");
        folder.save(&name, b"file").unwrap();
        let good = moved.join(&name);
        assert!(fs::read_dir(&dir).unwrap().next().is_none());
        assert_eq!(fs::metadata(&good).unwrap().permissions().mode() & 0o177, 0);
        assert!(folder.save(&name, b"replacement").is_err());
        let link = filename("link");
        symlink(&good, moved.join(&link)).unwrap();
        assert!(folder.save(&link, b"replacement").is_err());
        assert_eq!(fs::read(&good).unwrap(), b"file");
        fs::remove_dir_all(&base).unwrap();
    }
}
