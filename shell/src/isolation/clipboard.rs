//! Text only. The native window issues a short-lived request to one tab.
//! No website, renderer event, synthetic key or headless session can issue it.
use super::Session;
use lode_ipc::MAX_CLIPBOARD;
use std::{
    io::{self, Read, Write},
    process::{Child, Command, Stdio},
    sync::{
        Arc, Mutex,
        atomic::{AtomicU64, Ordering},
        mpsc,
    },
    time::{Duration, Instant},
};
use winit::event_loop::EventLoop;

const TIMEOUT: Duration = Duration::from_secs(1);

struct Owner(Child);
impl Drop for Owner {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

#[derive(Default)]
pub(super) struct Clipboard {
    wayland: bool,
    epoch: AtomicU64,
    owner: Mutex<Option<Owner>>,
}

pub(super) struct Gesture {
    host: Arc<Clipboard>,
    epoch: u64,
    deadline: Instant,
    renderer: u32,
    address: String,
    paste: bool,
}

impl Clipboard {
    pub(super) fn new(events: &EventLoop<()>) -> Arc<Self> {
        #[cfg(target_os = "linux")]
        let wayland = winit::platform::wayland::EventLoopExtWayland::is_wayland(events);
        #[cfg(not(target_os = "linux"))]
        let wayland = {
            let _ = events;
            false
        };
        Arc::new(Self {
            wayland,
            ..Self::default()
        })
    }

    pub(super) fn cancel(&self) {
        self.epoch.fetch_add(1, Ordering::Release);
    }

    pub(super) fn gesture(self: &Arc<Self>, renderer: u32, address: &str, paste: bool) -> Gesture {
        Gesture {
            host: self.clone(),
            epoch: self.epoch.load(Ordering::Acquire),
            deadline: Instant::now() + TIMEOUT * 2,
            renderer,
            address: address.to_owned(),
            paste,
        }
    }

    // Only fixed desktop helpers. Text travels over pipes, never argv or a
    // shell. Keep clipboard ownership in the parent until replaced or exit.
    fn helper(&self, paste: bool) -> io::Result<Owner> {
        let (program, flags): (&str, &[&str]) = match (self.wayland, paste) {
            (false, true) => (
                "xclip",
                &["-selection", "clipboard", "-out", "-target", "UTF8_STRING"],
            ),
            (false, false) => (
                "xclip",
                &[
                    "-selection",
                    "clipboard",
                    "-in",
                    "-quiet",
                    "-target",
                    "UTF8_STRING",
                ],
            ),
            (true, true) => ("wl-paste", &["--no-newline", "--type", "text"]),
            (true, false) => (
                "wl-copy",
                &["--foreground", "--type", "text/plain;charset=utf-8"],
            ),
        };
        // Ignore relative PATH entries (including the working directory).
        let path = std::env::var_os("PATH").unwrap_or_default();
        let bin = std::env::split_paths(&path)
            .filter(|p| p.is_absolute())
            .map(|dir| dir.join(program))
            .find(|p| p.is_file())
            .ok_or_else(|| io::Error::other(format!("{program} not installed")))?;
        Command::new(bin)
            .args(flags)
            .stdin(if paste { Stdio::null() } else { Stdio::piped() })
            .stdout(if paste { Stdio::piped() } else { Stdio::null() })
            .stderr(Stdio::null())
            .spawn()
            .map(Owner)
    }

    fn read(&self) -> io::Result<String> {
        let mut reader = self.helper(true)?;
        let pipe = reader.0.stdout.take().unwrap();
        let start = Instant::now();
        let text = bounded(move || read_text(pipe))?;
        loop {
            if let Some(status) = reader.0.try_wait()? {
                return if status.success() {
                    Ok(text)
                } else {
                    Err(io::Error::other("no text available"))
                };
            }
            if start.elapsed() >= TIMEOUT {
                return Err(io::ErrorKind::TimedOut.into());
            }
            std::thread::sleep(Duration::from_millis(5));
        }
    }

    fn write(&self, text: String) -> io::Result<()> {
        let mut owner = self
            .owner
            .try_lock()
            .map_err(|_| io::Error::other("clipboard busy"))?;
        let mut writer = self.helper(false)?;
        let mut pipe = writer.0.stdin.take().unwrap();
        bounded(move || pipe.write_all(text.as_bytes()))?;
        *owner = Some(writer);
        Ok(())
    }
}

fn read_text(pipe: impl Read) -> io::Result<String> {
    let mut text = String::new();
    pipe.take(MAX_CLIPBOARD as u64 + 1)
        .read_to_string(&mut text)?;
    if text.len() > MAX_CLIPBOARD || text.contains('\0') {
        return Err(io::Error::other("invalid or oversized clipboard text"));
    }
    Ok(text)
}

// The tab broker can wait briefly for a pipe. Never block the window loop.
// On timeout the caller drops the owning child, closing the other pipe end.
fn bounded<T: Send + 'static>(
    work: impl FnOnce() -> io::Result<T> + Send + 'static,
) -> io::Result<T> {
    let (tx, rx) = mpsc::sync_channel(1);
    std::thread::Builder::new()
        .name("lode-clipboard".into())
        .spawn(move || {
            let _ = tx.send(work());
        })?;
    rx.recv_timeout(TIMEOUT)
        .map_err(|_| io::ErrorKind::TimedOut)?
}

impl Gesture {
    fn current(&self, renderer: Option<u32>, address: &str) -> bool {
        self.epoch == self.host.epoch.load(Ordering::Acquire)
            && Instant::now() < self.deadline
            && Some(self.renderer) == renderer
            && self.address == address
    }
    pub(super) fn run(self, session: &mut Session) -> io::Result<()> {
        let current = |s: &Session| self.current(s.renderer_id(), s.address());
        if !current(session) {
            return Ok(());
        }
        if self.paste {
            match self.host.read() {
                Ok(text) if !text.is_empty() && current(session) => {
                    session.clipboard(Some(text))?;
                }
                Err(e) => eprintln!("Paste unavailable: {e}"),
                _ => {}
            }
        } else if let Some(text) = session.clipboard(None)?
            && current(session)
            && let Err(e) = self.host.write(text)
        {
            eprintln!("Copy unavailable: {e}");
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn plain_text_is_bounded_and_never_partially_decoded() {
        assert_eq!(read_text("Å🌍\n".as_bytes()).unwrap(), "Å🌍\n");
        assert!(read_text(&b"abc\0"[..]).is_err());
        assert!(read_text(&b"\xff"[..]).is_err());
        assert!(read_text(&vec![b'a'; MAX_CLIPBOARD][..]).is_ok());
        assert!(read_text(&vec![b'a'; MAX_CLIPBOARD + 1][..]).is_err());
    }
    #[test]
    fn gesture_expires_on_focus_change_navigation_or_restart() {
        let clip = Arc::new(Clipboard::default());
        let mut grant = clip.gesture(9, "a", true);
        assert!(grant.current(Some(9), "a"));
        assert!(!grant.current(Some(9), "b"));
        assert!(!grant.current(Some(10), "a"));
        clip.cancel();
        assert!(!grant.current(Some(9), "a"));
        grant = clip.gesture(9, "a", false);
        grant.deadline = Instant::now();
        assert!(!grant.current(Some(9), "a"));
    }
}
