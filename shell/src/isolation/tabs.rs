//! One independent broker per tab. A wakeup is only a hint to check each
//! mailbox. Neither an index nor a renderer-supplied ID routes a frame.
#[path = "queue.rs"]
mod queue;
use super::{Command, Session, Settings, Source, Update, css_pointer};
use lode_ipc::{Input, Message};
use queue::{Queue, SyncSender};
use std::sync::{
    Arc, Mutex,
    atomic::{AtomicBool, Ordering},
};
use std::thread::JoinHandle;
use std::time::Duration;
use winit::event_loop::EventLoopProxy;

pub(super) const LIMIT: usize = 4;
pub(in crate::isolation) fn blank() -> Source {
    Source {
        url: lodestone::Url::parse("file:///document.html").unwrap(),
        local: Some(include_bytes!("new_tab.html").to_vec()),
        foreign: false,
        within: None,
        referrer: None,
        post: None,
    }
}

#[derive(Default)]
struct Mailbox {
    latest: Mutex<Option<Result<Update, Stopped>>>,
    background: AtomicBool,
}

impl Mailbox {
    fn publish(&self, mut update: Update) -> bool {
        // Keep an offer if a newer bitmap from this same page
        // replaces it before the event loop sees the first one.
        let mut slot = self.latest.lock().unwrap();
        let mut pending = slot.take();
        if update.download.is_none()
            && let Some(Ok(previous)) = pending.as_mut()
            && previous.page_id == update.page_id
            && previous.url == update.url
        {
            update.download = previous.download.take();
        }
        *slot = Some(Ok(update));
        drop(slot);
        pending.is_none()
    }
}

struct Stopped {
    error: std::io::Error,
    generation: u64,
    address: String,
}

fn wait_for_restart(
    queue: &Queue<Command>,
    generation: u64,
) -> Option<(lode_ipc::Size, Option<lodestone::Url>)> {
    std::iter::from_fn(|| queue.next(None)).find_map(|cmd| match cmd {
        Command::Restart {
            generation: id,
            size,
            url,
        } if id == generation => Some((size, url)),
        _ => None,
    })
}

pub(super) struct Tab {
    pub(super) renderer: Option<u32>,
    tx: SyncSender<Command>,
    pending_resize: Option<lode_ipc::Size>,
    mailbox: Arc<Mailbox>,
    worker: JoinHandle<()>,
    pub(super) title: String,
    pub(super) url: String,
    pub(super) failed: Option<u64>,
    /// Why it stopped, for the host only.
    pub(super) reason: String,
}

impl Tab {
    fn spawn(
        source: Source,
        mut settings: Settings,
        wake: EventLoopProxy<()>,
    ) -> std::io::Result<Self> {
        let (tx, rx) = queue::channel();
        let bell = rx.clone();
        settings.wake = Arc::new(move || bell.ring());
        let allow_batch = !settings.remote;
        let mailbox = Arc::new(Mailbox::default());
        let shared = mailbox.clone();
        let worker = std::thread::Builder::new()
            .name("lode-broker".into())
            .spawn(move || {
                let drive = |session: &mut Session| -> std::io::Result<()> {
                    let mut paint = true;
                    let mut turn = std::time::Instant::now();
                    while !rx.closed() {
                        let background = shared.background.load(Ordering::Acquire);
                        if !background && paint {
                            let frame = session.frame()?;
                            let title = if session.zoom == 1. {
                                session.title.clone()
                            } else {
                                format!("{:.0}% — {}", session.zoom * 100., session.title)
                            };
                            let update = Update {
                                renderer: session.renderer_id(),
                                title,
                                url: session.address().to_owned(),
                                frame,
                                find: session.find,
                                download: session.download.take(),
                                page_id: session.renderer_id(),
                            };
                            if shared.publish(update) && wake.send_event(()).is_err() {
                                break;
                            }
                        } else {
                            session.download = None;
                        }
                        // A page that paints has 60 turns a second. One that loads and shows
                        // nothing new does not wait for the next of them.
                        let least = if background {
                            Duration::from_millis(250)
                        } else if paint {
                            Duration::from_millis(16).saturating_sub(turn.elapsed())
                        } else {
                            Duration::from_millis(1)
                        };
                        let wait = (session.next)
                            .map_or(Duration::from_secs(1), |at| {
                                at.saturating_duration_since(std::time::Instant::now())
                            })
                            .max(least);
                        let wait = Some((least, wait));
                        let Some(cmd) = rx.next(wait) else {
                            break;
                        };
                        // Closing a tab discards queued input even during a slow load.
                        if rx.closed() {
                            break;
                        }
                        // Preserve the IPC and DOM order but avoid exchanging a full
                        // bitmap between keydown, text and keyup. Remote frame routing
                        // needs each intermediate composition for its exposure masks.
                        let timer = matches!(cmd, Command::Send(Message::Tick));
                        let batch = if allow_batch && !background {
                            queue::batch(&cmd)
                        } else {
                            None
                        };
                        let renderer = session.renderer_id();
                        let start = std::time::Instant::now();
                        turn = start;
                        apply(session, cmd)?;
                        // Only skip a frame after an idle timer. User input,
                        // refresh on selection and initial paint always publish.
                        paint = !timer || background || !session.quiet;
                        // Each wheel still makes a separate round trip and pumps
                        // the page, including cancelable DOM events. Only the
                        // bitmap transfer can wait for another queued wheel.
                        if let Some(kind) = batch {
                            for _ in 1..8 {
                                if start.elapsed() >= Duration::from_millis(8)
                                    || rx.closed()
                                    || session.renderer_id() != renderer
                                    || shared.background.load(Ordering::Acquire)
                                {
                                    break;
                                }
                                let Some(next) = rx.next_input(kind) else {
                                    break;
                                };
                                apply(session, next)?;
                            }
                        }
                    }
                    Ok(())
                };
                let mut session = Session::unstarted(source, settings);
                let mut opened = session.start();
                let mut generation = 0;
                while !rx.closed() {
                    let result = opened.and_then(|_| drive(&mut session));
                    let Err(error) = result else { break };
                    session.stop();
                    generation += 1;
                    *shared.latest.lock().unwrap() = Some(Err(Stopped {
                        error,
                        generation,
                        address: session.address().to_owned(),
                    }));
                    if wake.send_event(()).is_err() {
                        break;
                    }
                    // Old input and even a queued F5 predate the error page.
                    // Only the window that received this notice can resume.
                    let Some((size, url)) = wait_for_restart(&rx, generation) else {
                        break;
                    };
                    if rx.closed() {
                        break;
                    }
                    opened = session.restart(size, url);
                }
            })?;
        Ok(Self {
            tx,
            pending_resize: None,
            renderer: None,
            mailbox,
            worker,
            title: "Loading…".into(),
            url: String::new(),
            failed: None,
            reason: String::new(),
        })
    }

    // If the queue is full during a resize storm, retry the final size
    // as the worker drains the queue. Otherwise its frames may never fit.
    pub(super) fn resize(&mut self, size: lode_ipc::Size) {
        self.pending_resize = (!self.tx.push(Command::Send(Message::Resize(size)))).then_some(size);
    }

    pub(super) fn poll(&mut self) -> Option<Update> {
        if let Some(size) = self.pending_resize {
            self.resize(size);
        }
        match self.mailbox.latest.lock().unwrap().take()? {
            Ok(u) => {
                self.renderer = u.renderer;
                self.title.clone_from(&u.title);
                self.url.clone_from(&u.url);
                self.failed = None;
                Some(u)
            }
            Err(Stopped {
                error,
                address,
                generation,
            }) => {
                eprintln!("Tab stopped: {error}");
                self.renderer = None;
                self.title = "Tab stopped".into();
                self.url = address;
                self.failed = Some(generation);
                self.reason = error.to_string();
                None
            }
        }
    }

    fn stop(self) -> JoinHandle<()> {
        drop(self.tx);
        self.worker
    }
}

pub(super) struct Tabs {
    pub(super) items: Vec<Tab>,
    pub(super) active: usize,
    pub(super) settings: Settings,
    wake: EventLoopProxy<()>,
    retiring: Vec<JoinHandle<()>>,
}

impl Tabs {
    pub(super) fn new(
        source: Source,
        settings: Settings,
        wake: EventLoopProxy<()>,
    ) -> std::io::Result<Self> {
        let first = Tab::spawn(source, settings.clone(), wake.clone())?;
        Ok(Self {
            items: vec![first],
            active: 0,
            settings,
            wake,
            retiring: vec![],
        })
    }
    pub(super) fn current(&self) -> &Tab {
        &self.items[self.active]
    }
    pub(super) fn send(&self, command: Command) {
        let tab = self.current();
        let command = if let Some(generation) = tab.failed {
            let url = match command {
                Command::Reload => None,
                Command::Navigate(url) => Some(url),
                _ => return,
            };
            Command::Restart {
                generation,
                size: self.settings.size,
                url,
            }
        } else {
            command
        };
        tab.tx.push(command);
    }
    pub(super) fn create(&mut self) -> std::io::Result<Option<usize>> {
        // Count retiring workers until their renderer and service are reaped.
        self.retiring.retain(|w| !w.is_finished());
        if self.items.len() + self.retiring.len() >= LIMIT {
            return Ok(None);
        }
        let tab = Tab::spawn(blank(), self.settings.clone(), self.wake.clone())?;
        self.items.push(tab);
        Ok(Some(self.items.len() - 1))
    }
    pub(super) fn select(&mut self, index: usize) {
        self.current()
            .mailbox
            .background
            .store(true, Ordering::Release);
        self.send(Command::Send(Message::Input(Input::Leave)));
        self.send(Command::Send(Message::Find(lode_ipc::Find::Close)));
        self.active = index;
        self.current()
            .mailbox
            .background
            .store(false, Ordering::Release);
        self.send(Command::Refresh);
    }
    pub(super) fn close(&mut self, index: usize) {
        // Closing the last tab is a window exit handled by the caller.
        let next = after_close(self.active, index, self.items.len());
        self.retiring.push(self.items.remove(index).stop());
        if index == self.active {
            self.active = next;
            self.current()
                .mailbox
                .background
                .store(false, Ordering::Release);
            self.send(Command::Refresh);
        } else {
            self.active = next;
        }
    }
}

fn after_close(active: usize, removed: usize, count: usize) -> usize {
    debug_assert!(count > 1 && active < count && removed < count);
    if removed < active {
        active - 1
    } else {
        active.min(count - 2)
    }
}

impl Drop for Tabs {
    fn drop(&mut self) {
        self.retiring.extend(self.items.drain(..).map(Tab::stop));
        for w in self.retiring.drain(..) {
            if w.join().is_err() {
                eprintln!("Tab broker panicked");
            }
        }
    }
}

fn apply(session: &mut Session, cmd: Command) -> std::io::Result<()> {
    match cmd {
        Command::Clipboard(gesture) => gesture.run(session)?,
        Command::Ask(ask) => ask.run(session)?,
        Command::Refresh => {}
        Command::Restart { .. } => {}
        Command::Reload => session.start()?,
        Command::Navigate(url) => session.navigate(url)?,
        Command::Traverse(forward) => session.traverse(forward)?,
        Command::Zoom(cmd) => {
            let z = cmd.apply(session.zoom).clamp(0.25, 5.);
            if session.accepts_zoom(z) && z != session.zoom {
                session.step(Message::Zoom(z))?;
            }
        }
        Command::Pointer(e) => session.step(Message::Input(css_pointer(e, session.scale())))?,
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
    Ok(())
}

#[test]
fn retry_requires_the_current_error_page() {
    let (tx, queue) = queue::channel();
    let size = lode_ipc::Size {
        width: 400,
        height: 300,
        scale: 1.,
    };
    assert!(tx.push(Command::Reload));
    assert!(tx.push(Command::Send(Message::Tick)));
    for generation in [1, 2] {
        assert!(tx.push(Command::Restart {
            generation,
            size,
            url: None
        }));
    }
    assert_eq!(wait_for_restart(&queue, 2), Some((size, None)));
    drop(tx);
    assert!(wait_for_restart(&queue, 2).is_none());
}
#[test]
fn closing_a_neighbor_keeps_the_same_page_selected() {
    assert_eq!(after_close(1, 0, 3), 0);
    assert_eq!(after_close(1, 2, 3), 1);
    assert_eq!(after_close(1, 1, 3), 1);
    assert_eq!(after_close(2, 2, 3), 1);
    assert_eq!(after_close(0, 0, 2), 0);
}
