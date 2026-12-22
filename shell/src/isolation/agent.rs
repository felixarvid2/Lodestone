//! The hands and eyes of an agent (`--mcp`): its requests run on the window's event loop
//! through the functions of the window's own events, or on the tab's worker after the input
//! before them. What it may do is what a person at the window can.
use super::{App, Command, Session, address, strip::Action, tabs};
use lode_ipc::{Content, Find, FindCount, Message};
use lodestone::Frame;
use std::{
    io,
    sync::mpsc::{Receiver, Sender, SyncSender, channel, sync_channel},
    time::Duration,
};
use winit::{
    event::MouseButton,
    event_loop::{ActiveEventLoop, EventLoopProxy},
    keyboard::{Key, ModifiersState},
};

/// Longest wait for a tab: a load may take 30 s, and one may be ahead of the question.
const PATIENCE: Duration = Duration::from_secs(70);

/// Something for the window to do.
pub(in crate::isolation) enum Act {
    /// A typed address or search, checked as the location window checks it.
    Go {
        search: bool,
        text: String,
    },
    Reload,
    Traverse(bool),
    NewTab,
    SelectTab(usize),
    CloseTab(usize),
    Move(f32, f32),
    Button {
        button: MouseButton,
        down: bool,
        mods: ModifiersState,
    },
    Wheel(f32, f32),
    Key {
        key: Key,
        text: Option<String>,
        mods: ModifiersState,
        down: bool,
    },
    Find(Find),
    Zoom(crate::window::ZoomCommand),
    Download(bool),
    Look,
    Ask(Question, Sender<Answer>),
    Quit,
}

/// Something for the current tab to answer, after the input sent to it before.
pub(in crate::isolation) enum Question {
    Status,
    Read { whole: bool },
    Reveal(u16),
    Frame,
    Copy,
    Paste(String),
}

pub(in crate::isolation) enum Answer {
    Status {
        pending: bool,
        find: Option<FindCount>,
        zoom: f32,
        title: String,
    },
    Content(Content),
    Point(Option<(f32, f32)>),
    Frame(Frame),
    Text(Option<String>),
}

pub(super) struct Ask(Question, Sender<Answer>);
impl Ask {
    pub(super) fn run(self, s: &mut Session) -> io::Result<()> {
        let answer = match self.0 {
            Question::Status => Answer::Status {
                pending: s.pending,
                find: s.find,
                zoom: s.zoom,
                title: s.title.clone(),
            },
            Question::Read { whole } => Answer::Content(s.read(whole)?),
            Question::Reveal(i) => Answer::Point(s.reveal(i)?),
            Question::Frame => Answer::Frame(s.frame()?),
            Question::Copy => Answer::Text(s.clipboard(None)?),
            Question::Paste(text) => Answer::Text(s.clipboard(Some(text))?),
        };
        let _ = self.1.send(answer);
        Ok(())
    }
}

/// The window as the host knows it, without asking the page.
#[derive(Clone, Default)]
pub(in crate::isolation) struct Look {
    /// Title and address of each tab.
    pub tabs: Vec<(String, String)>,
    pub active: usize,
    /// Why the current tab stopped.
    pub failed: Option<String>,
    pub download: Option<String>,
    pub size: (u32, u32),
}

struct Job(Act, SyncSender<Result<Look, String>>);
pub(super) struct Inbox(Receiver<Job>);

/// The agent's end, on its own thread.
pub(in crate::isolation) struct Hands {
    jobs: Sender<Job>,
    wake: EventLoopProxy<()>,
}
impl Hands {
    pub(in crate::isolation) fn act(&self, act: Act) -> Result<Look, String> {
        let closed = || "the browser window is closed".to_string();
        let (tx, rx) = sync_channel(1);
        self.jobs.send(Job(act, tx)).map_err(|_| closed())?;
        self.wake.send_event(()).map_err(|_| closed())?;
        rx.recv_timeout(PATIENCE).map_err(|_| closed())?
    }
    pub(in crate::isolation) fn ask(&self, question: Question) -> Result<Answer, String> {
        let (tx, rx) = channel();
        self.act(Act::Ask(question, tx))?;
        rx.recv_timeout(PATIENCE).map_err(|_| {
            match self.act(Act::Look).ok().and_then(|look| look.failed) {
                Some(why) => format!("the tab stopped: {why}. Reload it or open another address"),
                None => "the page did not answer".into(),
            }
        })
    }
}

pub(super) fn start(wake: EventLoopProxy<()>) -> io::Result<Inbox> {
    let (jobs, inbox) = channel();
    let hands = Hands { jobs, wake };
    std::thread::Builder::new()
        .name("lode-mcp".into())
        .spawn(move || {
            crate::isolation::mcp::serve(io::stdin().lock(), io::stdout(), &hands);
            // The client is gone: so is the browser it started.
            let _ = hands.act(Act::Quit);
        })?;
    Ok(Inbox(inbox))
}

impl App {
    /// Runs what the agent asked for since the last wake-up.
    pub(super) fn serve(&mut self, el: &ActiveEventLoop) {
        while let Some(Job(act, reply)) = self.agent.as_ref().and_then(|a| a.0.try_recv().ok()) {
            let result = self.perform(el, act).map(|()| self.look());
            let _ = reply.send(result);
        }
    }

    fn look(&self) -> Look {
        Look {
            tabs: self
                .tabs
                .items
                .iter()
                .map(|t| (t.title.clone(), t.url.clone()))
                .collect(),
            active: self.tabs.active,
            failed: self
                .tabs
                .current()
                .failed
                .map(|_| self.tabs.current().reason.clone()),
            download: self.downloads.prompt(),
            size: (self.size.width, self.size.height),
        }
    }

    fn perform(&mut self, el: &ActiveEventLoop, act: Act) -> Result<(), String> {
        let stopped = self.tabs.current().failed.is_some();
        let count = self.tabs.items.len();
        let no_tab = |i: usize| format!("there is no tab {}, only {count}", i + 1);
        match act {
            Act::Look => {}
            Act::Quit => el.exit(),
            Act::Go { search, text } => {
                if !self.tabs.settings.network {
                    return Err("the network is off: start the browser with --allow-network".into());
                }
                let url = address::typed(search, &text)
                    .ok_or("not an http or https address the browser opens")?;
                self.tabs.send(Command::Navigate(url));
            }
            Act::Reload => self.tabs.send(Command::Reload),
            Act::Traverse(forward) => self.tabs.send(Command::Traverse(forward)),
            Act::NewTab => {
                self.action(el, Action::Open);
                if self.tabs.items.len() == count {
                    return Err(format!("at most {} tabs, close one first", tabs::LIMIT));
                }
            }
            Act::SelectTab(i) if i < count => self.action(el, Action::Select(i)),
            Act::CloseTab(i) if i < count => {
                if count == 1 {
                    return Err("the last tab closes the browser, open another first".into());
                }
                self.action(el, Action::Close(i));
            }
            Act::SelectTab(i) | Act::CloseTab(i) => return Err(no_tab(i)),
            Act::Move(x, y) => {
                let (w, h) = (self.size.width as f32, self.size.height as f32);
                if !(0. ..w).contains(&x) || !(0. ..h).contains(&y) {
                    return Err(format!(
                        "({x}, {y}) is outside the page, which is {w} x {h}"
                    ));
                }
                self.moved(x, y + self.header() as f32);
            }
            Act::Button { button, down, mods } => {
                let held = std::mem::replace(&mut self.modifiers, mods);
                self.button(el, button, down);
                self.modifiers = held;
            }
            Act::Wheel(dx, dy) => {
                let (x, y) = (self.cursor.0, self.cursor.1 - self.header() as f32);
                self.input(lode_ipc::Input::Wheel(x, y, dx, dy));
            }
            Act::Key {
                key,
                text,
                mods,
                down,
            } => {
                let held = std::mem::replace(&mut self.modifiers, mods);
                self.key(el, &key, text.as_deref(), down, false, false);
                self.modifiers = held;
            }
            Act::Find(find) => self.tabs.send(Command::Send(Message::Find(find))),
            Act::Zoom(zoom) => self.tabs.send(Command::Zoom(zoom)),
            Act::Download(accept) => {
                if !self.downloads.decide(accept) {
                    return Err("no download is waiting for an answer".into());
                }
            }
            Act::Ask(question, reply) => {
                if stopped {
                    return Err(format!(
                        "the tab stopped: {}. Reload it or open another address",
                        self.tabs.current().reason
                    ));
                }
                if let Question::Paste(text) = &question
                    && (text.len() > lode_ipc::MAX_CLIPBOARD || text.contains('\0'))
                {
                    return Err("too much text to paste".into());
                }
                self.tabs.send(Command::Ask(Ask(question, reply)));
            }
        }
        Ok(())
    }
}
