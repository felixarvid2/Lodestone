//! Child process. Only this process runs page code. A single pipe owner
//! multiplexes synchronous and asynchronous fetches with View commands.
use super::network;
use lode_ipc::{Input, Kind, Message, Size, receive, send};
use lode_net::cookies::DocumentCookies;
use lode_net::{
    CancelToken, Cookie, Destination, FetchError, FetchRequest, FetchResponse, Fetcher, Method,
    SameSite, Url,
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
    Load(Message, Vec<u8>, SyncSender<Packet>),
    Reply(Packet),
}
struct Transport(SyncSender<Out>, Mutex<Option<(Url, String)>>, Arc<Cookies>);

/// `document.cookie` over the pipe. What the broker said last holds until its next command, a
/// response or an assignment.
struct Cookies {
    out: SyncSender<Out>,
    seen: Mutex<Option<(Url, Vec<Cookie>)>>,
}
impl Cookies {
    fn forget(&self) {
        *self.seen.lock().unwrap() = None;
    }
    fn ask(&self, url: &Url, message: Message) -> Vec<Cookie> {
        let (tx, rx) = mpsc::sync_channel(1);
        if self.out.send(Out::Load(message, vec![], tx)).is_err() {
            return vec![];
        }
        let Ok((Message::CookieList(list), _)) = rx.recv() else {
            return vec![];
        };
        let host = url.host_str().unwrap_or_default();
        let list: Vec<Cookie> = list
            .into_iter()
            .map(|c| {
                let mut cookie = Cookie::visible(c.name, c.value, host, c.domain);
                cookie.path = c.path;
                cookie.secure = c.secure;
                cookie.expires = c.expires;
                cookie.same_site = match c.same_site {
                    'S' => SameSite::Strict,
                    'N' => SameSite::None,
                    _ => SameSite::Lax,
                };
                cookie
            })
            .collect();
        *self.seen.lock().unwrap() = Some((url.clone(), list.clone()));
        list
    }
}
impl DocumentCookies for Cookies {
    fn list(&self, url: &Url) -> Vec<Cookie> {
        if let Some((seen, list)) = &*self.seen.lock().unwrap()
            && seen == url
        {
            return list.clone();
        }
        let message = Message::Cookies {
            url: url.to_string(),
        };
        self.ask(url, message)
    }
    fn set(&self, url: &Url, value: &str) {
        if value.len() <= lode_net::cookies::MAX_COOKIE_BYTES {
            let message = Message::SetCookie {
                url: url.to_string(),
                value: value.into(),
            };
            self.ask(url, message);
        }
    }
}

// An empty owner at the *real* parent origin, with no parent data or script.
// The engine loads the target as an iframe so XFO, frame-ancestors and
// sandboxing use its ordinary frame implementation. No HTML from the
// embedding renderer is accepted here.
fn container_html(surface: &lode_ipc::Surface) -> String {
    fn escape(value: &str) -> String {
        value
            .replace('&', "&amp;")
            .replace('"', "&quot;")
            .replace('<', "&lt;")
            .replace('>', "&gt;")
    }
    let sandbox = surface
        .sandbox
        .as_deref()
        .map(|s| format!(r#" sandbox="{}""#, escape(s)))
        .unwrap_or_default();
    format!(
        r#"<!doctype html><body style="margin:0;overflow:hidden"><iframe style="display:block;width:100vw;height:100vh;border:0" src="{}"{sandbox}></iframe>"#,
        escape(&surface.url)
    )
}
impl Fetcher for Transport {
    fn document_cookies(&self) -> Option<Arc<dyn DocumentCookies>> {
        Some(self.2.clone())
    }

    fn fetch(&self, r: &FetchRequest, cancel: &CancelToken) -> Result<FetchResponse, FetchError> {
        let refused = || FetchError::Network("isolated request denied".into());
        if cancel.is_cancelled() {
            return Err(FetchError::Cancelled);
        }
        if r.destination == Destination::Document
            && let Some((parent, html)) = self.1.lock().unwrap().take()
        {
            if r.url != parent || r.method != Method::Get {
                return Err(refused());
            }
            return Ok(FetchResponse::new(
                200,
                vec![
                    ("content-type".into(), "text/html; charset=utf-8".into()),
                    ("referrer-policy".into(), "no-referrer".into()),
                ],
                Box::new(Cursor::new(html.into_bytes())),
            ));
        }
        let method = match r.method {
            Method::Get => lode_ipc::Method::Get,
            Method::Head => lode_ipc::Method::Head,
            Method::Post => lode_ipc::Method::Post,
            Method::Put => lode_ipc::Method::Put,
            Method::Patch => lode_ipc::Method::Patch,
            Method::Delete => lode_ipc::Method::Delete,
            _ => return Err(refused()),
        };
        let body = r.body.clone().unwrap_or_default();
        if body.len() > lode_ipc::MAX_REQUEST {
            return Err(FetchError::TooLarge {
                limit: lode_ipc::MAX_REQUEST as u64,
            });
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
        let message = Message::Fetch {
            url: r.url.to_string(),
            kind,
            method,
            // The service has its own `User-Agent` and sends no `Referer`.
            headers: r
                .headers
                .iter()
                .filter(|(n, v)| network::header(n, v))
                .cloned()
                .collect(),
            content_type: r.content_type.clone(),
            credentials: r.include_credentials(),
            cookie: None,
        };
        // A packet over the limits would end this process.
        message.check(body.len()).map_err(|_| refused())?;
        let (tx, rx) = mpsc::sync_channel(1);
        self.0
            .send(Out::Load(message, body, tx))
            .map_err(|_| refused())?;
        let reply = rx.recv();
        self.2.forget();
        let (Message::Response { status, headers }, bytes) = reply.map_err(|_| refused())? else {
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
    remote: bool,
    child: Option<Url>,
    allow_navigation: bool,
    link: Arc<Mutex<Option<String>>>,
}
impl EmbedderDelegate for Lock {
    fn navigation_request(&self, r: &NavigationRequest) -> NavigationDecision {
        if r.cause == NavigationCause::Embedder && r.url == self.initial {
            return NavigationDecision::Allow;
        }
        if self.child.is_some() {
            return NavigationDecision::Deny;
        }
        if network::allowed(&r.url) && r.url.origin() == self.initial.origin() {
            return NavigationDecision::Allow;
        }
        if r.cause == NavigationCause::LinkClick && network::allowed(&r.url) {
            *self.link.lock().unwrap() = Some(r.url.to_string());
        }
        NavigationDecision::Deny
    }
}
impl ResourcePolicy for Lock {
    fn isolate_frame(&self, owner: &Url, target: &Url) -> bool {
        (self.remote || self.child.is_some())
            && owner.origin() == self.child.as_ref().unwrap_or(&self.initial).origin()
            && network::can_frame(owner, target)
    }
    fn resource_request(&self, r: &ResourceRequest) -> ResourceDecision {
        if r.destination == Destination::Frame
            && let Some(child) = &self.child
        {
            let same_origin = self.allow_navigation
                && r.document_url == self.initial
                && network::allowed(&r.url)
                && r.url.origin() == child.origin();
            return if same_origin
                || (!r.redirected
                    && ((r.url == *child && r.document_url == self.initial)
                        || self.isolate_frame(&r.document_url, &r.url)))
            {
                ResourceDecision::Allow
            } else {
                ResourceDecision::Block
            };
        }
        if (r.url.scheme() == "data" && r.destination != Destination::Frame)
            || (r.destination == Destination::Frame && self.isolate_frame(&r.document_url, &r.url))
            || (network::allowed(&r.url)
                && r.url.origin() == self.child.as_ref().unwrap_or(&self.initial).origin())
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

/// What a person sees, at most what fits the packet.
fn content(view: &mut View, whole: bool) -> lode_ipc::Content {
    let page = view.read_page(whole);
    let scale = view.effective_scale();
    let mut left = 4usize << 20;
    let mut truncated = page.truncated;
    let mut controls = Vec::new();
    for c in page.controls {
        let size = c.name.len() + c.options.iter().map(String::len).sum::<usize>();
        if controls.len() == lode_ipc::MAX_CONTROLS || size > left {
            truncated = true;
            break;
        }
        left -= size;
        controls.push(lode_ipc::Control {
            role: c.role,
            name: c.name,
            value: c.value,
            states: c.states.into_iter().map(str::to_owned).collect(),
            options: c.options,
            link: c
                .link
                .map(String::from)
                .filter(|u| u.len() <= lode_ipc::MAX_URL)
                .map(|u| u.chars().take(500).collect()),
            point: c.point.map(|(x, y)| (x * scale, y * scale)),
        });
    }
    lode_ipc::Content {
        text: page.text,
        truncated,
        controls,
        scroll: (view.scroll_y() * scale, view.document_height() * scale),
    }
}

struct Page {
    embedded: Option<u64>,
    view: View,
    lock: Lock,
    cookies: Arc<Cookies>,
    size: Size,
    full: bool,
    events: bool,
}
impl Page {
    fn open(packet: Packet, out: SyncSender<Out>, fonts: Vec<Vec<u8>>) -> Result<Self, String> {
        let (
            Message::Open {
                zoom,
                url,
                size,
                local,
                remote,
                container,
                ancestors,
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
        let child = container
            .as_ref()
            .map(|s| Url::parse(&s.url))
            .transpose()
            .map_err(|e| e.to_string())?;
        if child
            .as_ref()
            .is_some_and(|target| !network::can_frame(&initial, target))
        {
            return Err("invalid frame target".into());
        }
        let lock = Lock {
            initial: initial.clone(),
            remote,
            allow_navigation: container.as_ref().is_some_and(|s| s.allow_navigation),
            child,
            link: Arc::default(),
        };
        let cookies = Arc::new(Cookies {
            out: out.clone(),
            seen: Mutex::default(),
        });
        let mut services = ViewServices::new(Box::new(lock.clone()));
        services.policy = Some(Arc::new(lock.clone()));
        if !local {
            services.fetcher = Some(Arc::new(Transport(
                out,
                Mutex::new(
                    container
                        .as_ref()
                        .map(|s| (initial.clone(), container_html(s))),
                ),
                cookies.clone(),
            )));
        }
        let engine = Engine::with_font_data(
            EngineConfig {
                scripting: scripts,
                error_pages: window && !local && lock.child.is_none(),
                show_scrollbars: window,
                system_fonts: !fonts.is_empty(),
                allow_file_urls: false,
                // The browser can stop this process, so pages get the larger bounds real sites
                // need under Boa (docs/SECURITY_MODEL.md, "Script bounds").
                script_limits: lodestone::ScriptLimits::renderer(),
                ..Default::default()
            },
            fonts,
        );
        let mut view = engine.create_view_with(viewport(size), services);
        view.set_zoom(zoom);
        if lock.child.is_some() {
            let origins = ancestors
                .iter()
                .map(|s| {
                    let url = Url::parse(s).map_err(|_| "invalid ancestor")?;
                    if !network::allowed(&url) || url.origin().ascii_serialization() != *s {
                        return Err("invalid ancestor");
                    }
                    Ok(lode_net::Origin::of(&url))
                })
                .collect::<Result<Vec<_>, _>>()?;
            view.configure_embedded(origins);
        }
        if local {
            let html =
                String::from_utf8(bytes).map_err(|_| "isolated local page requires UTF-8")?;
            view.load_html(&html, initial);
        } else {
            view.load_url(&url);
        }
        let embedded = lock
            .child
            .as_ref()
            .map(|url| {
                if lock.allow_navigation {
                    view.bind_embedded_origin(url)
                } else {
                    view.bind_embedded_frame(url)
                }
                .ok_or("iframe denied or unavailable")
            })
            .transpose()?;
        Ok(Self {
            embedded,
            view,
            lock,
            cookies,
            size,
            full,
            events,
        })
    }
    fn step(&mut self, (cmd, body): Packet) -> Result<Packet, String> {
        // Another tab may have changed them.
        self.cookies.forget();
        // Never reuse the previous window's mailbox on a navigation.
        // Leave the broker's tuple and synthetic ancestor chain unchanged.
        if let Some(token) = self.embedded
            && !self.view.embedded_frame_current(token)
        {
            let child = self
                .lock
                .child
                .as_ref()
                .filter(|_| self.lock.allow_navigation)
                .ok_or("embedded document replaced")?;
            self.embedded = Some(
                self.view
                    .bind_embedded_origin(child)
                    .ok_or("replacement denied")?,
            );
            if let Message::Exchange { id: 0, .. } = cmd {
                return Ok((
                    Message::Letters {
                        loaded: false,
                        mail: vec![],
                    },
                    vec![],
                ));
            }
        }
        let copying = matches!(cmd, Message::Copy);
        let mut reading = false;
        match cmd {
            Message::Traverse { forward } if self.embedded.is_none() => {
                if forward {
                    self.view.go_forward();
                } else {
                    self.view.go_back();
                }
            }
            Message::ToggleCaret if self.embedded.is_none() => {
                self.view.set_caret_browsing(!self.view.caret_browsing());
            }
            Message::Find(action) if self.embedded.is_none() => {
                crate::find::apply(&mut self.view, action);
            }
            Message::Zoom(zoom) if self.embedded.is_none() && !self.full => {
                self.view.set_zoom(zoom)
            }
            Message::FitReading if self.embedded.is_none() && !self.full => {
                reading = self.view.fit_reading();
            }
            Message::SetFocus(id) => {
                self.view.select_remote(id).ok_or("stale focus target")?;
            }
            Message::Advance(forward) => self.view.advance_remote(forward),
            Message::QueryPaint if self.embedded.is_none() => {
                return Ok((
                    Message::ContentfulPaint(self.view.frame_has_content()),
                    vec![],
                ));
            }
            Message::QueryCapture => {
                return Ok((Message::Captured(self.view.remote_mouse_capture()), vec![]));
            }
            Message::QueryFocus => {
                let (id, exit) = self.view.remote_focus();
                return Ok((Message::Focused { id, exit }, vec![]));
            }
            Message::Survey if self.lock.remote || self.embedded.is_some() => {
                let scale = self.view.effective_scale();
                let allow_navigation = self.view.remote_navigation_unrestricted();
                let list = self
                    .view
                    .remote_frames()
                    .into_iter()
                    .map(|f| lode_ipc::Surface {
                        id: f.id,
                        allow_navigation,
                        linear: f.linear,
                        pointer: f.pointer,
                        inert: f.inert,
                        url: f.url.to_string(),
                        sandbox: f.sandbox,
                        x: (f.rect.x * scale).round() as i32,
                        y: (f.rect.y * scale).round() as i32,
                        size: Size {
                            width: (f.rect.width * scale).round() as u32,
                            height: (f.rect.height * scale).round() as u32,
                            scale,
                        },
                    })
                    .filter(|s| s.valid())
                    .take(lode_ipc::MAX_SURFACES)
                    .collect();
                return Ok((Message::Surfaces(list), vec![]));
            }
            Message::Mask(id) if self.lock.remote || self.embedded.is_some() => {
                let frame = self.view.remote_mask(id).ok_or("stale frame")?;
                return Ok((Message::Frame(self.size), frame.rgba));
            }
            Message::Exchange { id, loaded, mail } => {
                let (loaded, mail) = if let Some(token) = self.embedded.filter(|_| id == 0) {
                    self.view
                        .embedded_messages(token, &mail)
                        .ok_or("frame replaced")?
                } else if self.lock.remote || self.embedded.is_some() {
                    (
                        false,
                        self.view
                            .remote_messages(id, loaded, &mail)
                            .ok_or("stale frame")?,
                    )
                } else {
                    return Err("no proxy".into());
                };
                return Ok((Message::Letters { loaded, mail }, vec![]));
            }
            Message::Read { whole } if self.embedded.is_none() => {
                return Ok((Message::Content, content(&mut self.view, whole).to_bytes()));
            }
            Message::Reveal(i) if self.embedded.is_none() => {
                let i = usize::from(i);
                let scale = self.view.effective_scale();
                let point = if self.view.reveal_control(i) {
                    self.view.control_point(i)
                } else {
                    None
                };
                return Ok((
                    Message::Point(point.map(|(x, y)| (x * scale, y * scale))),
                    vec![],
                ));
            }
            Message::Tick => {}
            Message::Resize(size) => {
                self.size = size;
                self.view.resize(viewport(size));
            }
            Message::Copy | Message::Paste => {
                self.view.send_input(InputEvent::Key {
                    key: Key::Char(if copying { 'c' } else { 'v' }),
                    modifiers: mods(1),
                    pressed: true,
                });
                if !copying {
                    self.view.send_input(InputEvent::Paste {
                        text: String::from_utf8(body).map_err(|_| "invalid paste")?,
                    });
                }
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
        let mut quiet = !status.wants_frame;
        let link = self.lock.link.lock().unwrap().take();
        let mut download = None;
        let mut events = if reading {
            format!("reading zoom: {}\n", self.view.zoom())
        } else {
            String::new()
        };
        let mut copied = vec![];
        for e in self.view.drain_events() {
            if copying && let ViewEvent::CopyRequested { text } = e {
                if copied.is_empty()
                    && text.len() <= lode_ipc::MAX_CLIPBOARD
                    && !text.contains('\0')
                {
                    copied = text.into_bytes();
                }
                continue;
            }
            if let ViewEvent::LoadFailed { ref error, .. } = e
                && link.is_none()
                && self.view.url().is_none()
            {
                return Err(format!("load failed: {error}").chars().take(1024).collect());
            }
            if let ViewEvent::DownloadRequested {
                url,
                suggested_filename,
                ..
            } = &e
                && self.lock.child.is_none()
                && network::allowed(url)
                && url.origin() == self.lock.initial.origin()
                && url.as_str().len() <= lode_ipc::MAX_URL
            {
                download = Some((url.to_string(), suggested_filename.clone()));
            }
            if events.len() >= 4096 {
                continue;
            }
            quiet = false;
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
                quiet,
                history: self
                    .view
                    .history_position()
                    .map(|(index, len)| (index as u32, len as u32)),
                zoom: self.view.zoom(),
                find: crate::find::count(&self.view),
                title,
                events,
                next_ms,
                pending: self.view.pending_subresources() != 0,
                download,
                link,
                url,
            },
            copied,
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
            // At most one host-selected snapshot, after lockdown and before
            // Open. The IPC decoder has checked every length and their sum.
            let (first, fonts) = match first {
                (Message::FontSet(sizes), bytes) => {
                    let mut rest = bytes.as_slice();
                    let files = sizes
                        .into_iter()
                        .map(|n| {
                            let (file, tail) = rest.split_at(n as usize);
                            rest = tail;
                            file.to_vec()
                        })
                        .collect();
                    if out
                        .send(Out::Reply((Message::FontsReceived, vec![])))
                        .is_err()
                    {
                        return;
                    }
                    let Ok(open) = commands.recv() else { return };
                    (open, files)
                }
                open => (open, vec![]),
            };
            let mut page = match Page::open(first, out.clone(), fonts) {
                Ok(p) => p,
                Err(e) => {
                    let _ = out.send(Out::Reply((Message::Failure(e), vec![])));
                    return;
                }
            };
            let mut cmd = (Message::Tick, vec![]);
            loop {
                let result = page
                    .step(cmd)
                    .unwrap_or_else(|e| (Message::Failure(e), vec![]));
                if out.send(Out::Reply(result)).is_err() {
                    break;
                }
                let Ok(next) = commands.recv() else {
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
                Out::Load(m, body, tx) => {
                    send(&mut output, &m, &body)?;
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
