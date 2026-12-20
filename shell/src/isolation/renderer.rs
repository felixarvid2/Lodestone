//! Child process. Only this process runs page code. A single pipe owner
//! multiplexes synchronous and asynchronous fetches with View commands.
use super::network;
use lode_ipc::{Input, Kind, Message, Size, receive, send};
use lode_net::{
    CancelToken, Destination, FetchError, FetchRequest, FetchResponse, Fetcher, Method, Url,
};
use lodestone::{
    EmbedderDelegate, Engine, EngineConfig, InputEvent, Key, Modifiers, NavigationCause,
    NavigationDecision, NavigationRequest, PointerButton, ResourceDecision, ResourcePolicy,
    ResourceRequest, View, ViewConfig, ViewEvent, ViewServices,
};
use std::io::{self, Cursor};
use std::sync::{
    Arc, Mutex,
    mpsc::{self, SyncSender},
};
use std::time::Instant;

type Packet = (Message, Vec<u8>);
enum Out {
    Load(Message, SyncSender<Packet>),
    Reply(Packet),
}
struct Transport(SyncSender<Out>);
impl Fetcher for Transport {
    fn fetch(&self, r: &FetchRequest, cancel: &CancelToken) -> Result<FetchResponse, FetchError> {
        let refused = || FetchError::Network("isolated request denied".into());
        if cancel.is_cancelled() {
            return Err(FetchError::Cancelled);
        }
        if r.method != Method::Get
            || r.body.is_some()
            || r.headers.iter().any(|(k, _)| {
                !["accept", "user-agent", "accept-language"]
                    .iter()
                    .any(|s| k.eq_ignore_ascii_case(s))
            })
        {
            return Err(refused());
        }
        let kind = match r.destination {
            Destination::Document => Kind::Document,
            Destination::Style => Kind::Style,
            Destination::Image => Kind::Image,
            Destination::Font => Kind::Font,
            Destination::Frame => Kind::Frame,
            Destination::Script => Kind::Script,
            Destination::Connect => Kind::Connect,
            _ => return Err(refused()),
        };
        let (tx, rx) = mpsc::sync_channel(1);
        self.0
            .send(Out::Load(
                Message::Fetch {
                    url: r.url.to_string(),
                    kind,
                },
                tx,
            ))
            .map_err(|_| refused())?;
        let (Message::Response { status, headers }, bytes) = rx.recv().map_err(|_| refused())?
        else {
            return Err(refused());
        };
        if cancel.is_cancelled() {
            return Err(FetchError::Cancelled);
        }
        Ok(FetchResponse::new(
            status,
            headers,
            Box::new(Cursor::new(bytes)),
        ))
    }
}

#[derive(Clone)]
struct Lock {
    initial: Url,
    link: Arc<Mutex<Option<String>>>,
}
impl EmbedderDelegate for Lock {
    fn navigation_request(&self, r: &NavigationRequest) -> NavigationDecision {
        if (r.cause == NavigationCause::Embedder && r.url == self.initial)
            || (network::allowed(&r.url) && r.url.origin() == self.initial.origin())
        {
            return NavigationDecision::Allow;
        }
        if r.cause == NavigationCause::LinkClick && network::allowed(&r.url) {
            *self.link.lock().unwrap() = Some(r.url.to_string());
        }
        NavigationDecision::Deny
    }
}
impl ResourcePolicy for Lock {
    fn resource_request(&self, r: &ResourceRequest) -> ResourceDecision {
        if (r.url.scheme() == "data" && r.destination != Destination::Frame)
            || (network::allowed(&r.url) && r.url.origin() == self.initial.origin())
        {
            ResourceDecision::Allow
        } else {
            ResourceDecision::Block
        }
    }
}
fn viewport(s: Size) -> ViewConfig {
    ViewConfig {
        width: s.width,
        height: s.height,
        scale_factor: s.scale,
    }
}
fn mods(m: u8) -> Modifiers {
    Modifiers {
        ctrl: m & 1 != 0,
        shift: m & 2 != 0,
        alt: m & 4 != 0,
        meta: m & 8 != 0,
    }
}
fn event(input: Input) -> Option<InputEvent> {
    Some(match input {
        Input::Move(x, y) => InputEvent::PointerMove { x, y },
        Input::Leave => InputEvent::PointerLeave,
        Input::Wheel(x, y, delta_x, delta_y) => InputEvent::WheelAt {
            x,
            y,
            delta_x,
            delta_y,
        },
        Input::Text(text) => InputEvent::Text { text },
        Input::Button {
            x,
            y,
            down,
            button,
            modifiers,
        } => {
            let button = match button {
                0 => PointerButton::Primary,
                1 => PointerButton::Middle,
                2 => PointerButton::Secondary,
                _ => return None,
            };
            let modifiers = mods(modifiers);
            if down {
                InputEvent::PointerDown {
                    x,
                    y,
                    button,
                    modifiers,
                }
            } else {
                InputEvent::PointerUp {
                    x,
                    y,
                    button,
                    modifiers,
                }
            }
        }
        Input::Key {
            key,
            modifiers,
            pressed,
        } => {
            let key = match key.as_str() {
                "Tab" => Key::Tab,
                "Enter" => Key::Enter,
                "Space" => Key::Space,
                "ArrowUp" => Key::ArrowUp,
                "ArrowDown" => Key::ArrowDown,
                "ArrowLeft" => Key::ArrowLeft,
                "ArrowRight" => Key::ArrowRight,
                "PageUp" => Key::PageUp,
                "PageDown" => Key::PageDown,
                "Home" => Key::Home,
                "End" => Key::End,
                "Backspace" => Key::Backspace,
                "Delete" => Key::Delete,
                "Escape" => Key::Escape,
                k if k.chars().count() == 1 => Key::Char(k.chars().next()?),
                _ => return None,
            };
            InputEvent::Key {
                key,
                modifiers: mods(modifiers),
                pressed,
            }
        }
    })
}

struct Page {
    view: View,
    lock: Lock,
    size: Size,
    full: bool,
    events: bool,
}
impl Page {
    fn open(packet: Packet, out: SyncSender<Out>) -> Result<Self, String> {
        let (
            Message::Open {
                url,
                size,
                local,
                scripts,
                full,
                events,
                window,
            },
            bytes,
        ) = packet
        else {
            return Err("expected Open".into());
        };
        let initial = Url::parse(&url).map_err(|e| e.to_string())?;
        if (local && initial.scheme() != "file") || (!local && !network::allowed(&initial)) {
            return Err("invalid initial URL".into());
        }
        let lock = Lock {
            initial: initial.clone(),
            link: Arc::default(),
        };
        let mut services = ViewServices::new(Box::new(lock.clone()));
        services.policy = Some(Arc::new(lock.clone()));
        if !local {
            services.fetcher = Some(Arc::new(Transport(out)));
        }
        let engine = Engine::new(EngineConfig {
            scripting: scripts,
            show_scrollbars: window,
            system_fonts: false,
            allow_file_urls: false,
            ..Default::default()
        });
        let mut view = engine.create_view_with(viewport(size), services);
        if local {
            let html =
                String::from_utf8(bytes).map_err(|_| "isolated local page requires UTF-8")?;
            view.load_html(&html, initial);
        } else {
            view.load_url(&url);
        }
        Ok(Self {
            view,
            lock,
            size,
            full,
            events,
        })
    }
    fn step(&mut self, cmd: Message) -> Result<Packet, String> {
        match cmd {
            Message::Tick => {}
            Message::Resize(size) => {
                self.size = size;
                self.view.resize(viewport(size));
            }
            Message::Input(i) => {
                if let Some(e) = event(i) {
                    self.view.send_input(e);
                }
            }
            Message::Render => {
                if self.full {
                    self.size.height = ((self.view.document_height() * self.size.scale).ceil()
                        as u32)
                        .clamp(self.size.height, 16384);
                    self.size.bytes().map_err(|e| e.to_string())?;
                    self.view.resize(viewport(self.size));
                }
                let f = self.view.render();
                if (f.width, f.height) != (self.size.width, self.size.height) {
                    return Err("wrong renderer size".into());
                }
                return Ok((Message::Frame(self.size), f.rgba));
            }
            _ => return Err("unexpected command".into()),
        }
        let status = self.view.pump(Instant::now());
        let link = self.lock.link.lock().unwrap().take();
        let mut events = String::new();
        for e in self.view.drain_events() {
            if let ViewEvent::LoadFailed { ref error, .. } = e
                && link.is_none()
                && self.view.url().is_none()
            {
                return Err(format!("load failed: {error}").chars().take(1024).collect());
            }
            if events.len() >= 4096 {
                continue;
            }
            let line = match e {
                ViewEvent::Console { level, message } => format!("console.{level:?}: {message}"),
                ViewEvent::ScriptError { message } => format!("script error: {message}"),
                _ if self.events => format!("event: {e:?}"),
                _ => continue,
            };
            events.extend(line.chars().take(1024));
            events.push('\n');
        }
        let url = self.view.url().unwrap_or(&self.lock.initial).to_string();
        let title = self
            .view
            .title()
            .unwrap_or_default()
            .chars()
            .take(256)
            .collect();
        let next_ms = status.next_wakeup.map(|t| {
            t.saturating_duration_since(Instant::now())
                .as_millis()
                .min(60000) as u32
        });
        Ok((
            Message::Update {
                title,
                events,
                next_ms,
                link,
                url,
            },
            Vec::new(),
        ))
    }
}

pub(super) fn serve() -> io::Result<()> {
    let protection = match lode_sandbox::install() {
        Ok(p) => p,
        Err(e) => {
            send(io::stdout().lock(), &Message::Failure(e), &[])?;
            return Err(io::Error::other("renderer lockdown failed"));
        }
    };
    let (to_view, commands) = mpsc::sync_channel::<Packet>(1);
    let (out, replies) = mpsc::sync_channel::<Out>(8);
    std::thread::Builder::new()
        .stack_size(crate::SCRIPT_STACK_BYTES)
        .spawn(move || {
            let Ok(first) = commands.recv() else { return };
            let mut page = match Page::open(first, out.clone()) {
                Ok(p) => p,
                Err(e) => {
                    let _ = out.send(Out::Reply((Message::Failure(e), vec![])));
                    return;
                }
            };
            let mut cmd = Message::Tick;
            loop {
                let result = page
                    .step(cmd)
                    .unwrap_or_else(|e| (Message::Failure(e), vec![]));
                if out.send(Out::Reply(result)).is_err() {
                    break;
                }
                let Ok((next, _)) = commands.recv() else {
                    break;
                };
                cmd = next;
            }
        })?;
    let (mut input, mut output) = (io::stdin().lock(), io::stdout().lock());
    send(
        &mut output,
        &Message::Ready {
            landlock: protection.landlock,
        },
        &[],
    )?;
    loop {
        to_view
            .send(receive(&mut input)?)
            .map_err(|_| io::Error::other("view exited"))?;
        loop {
            match replies
                .recv()
                .map_err(|_| io::Error::other("view failed"))?
            {
                Out::Load(m, tx) => {
                    send(&mut output, &m, &[])?;
                    let _ = tx.send(receive(&mut input)?);
                }
                Out::Reply((m, data)) => {
                    send(&mut output, &m, &data)?;
                    break;
                }
            }
        }
    }
}
