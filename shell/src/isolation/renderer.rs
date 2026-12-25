//! Child process. Only this process runs page code. A single pipe owner
//! multiplexes synchronous and asynchronous fetches with View commands.
use super::{network, tip::Tip};
use lode_ipc::{Input, Kind, Leave, Message, Sender, Size, Socket, receive, send};
use lode_net::cookies::DocumentCookies;
use lode_net::websocket::{self, SocketEvent, SocketMessage, SocketSink};
use lode_net::{
    CancelToken, Cookie, Destination, FetchError, FetchRequest, FetchResponse, Fetcher, Method,
    ReferrerPolicy, RequestMode, SameSite, Url,
};
use lodestone::{
    EmbedderDelegate, Engine, EngineConfig, InputEvent, Key, Modifiers, NavigationCause,
    NavigationDecision, NavigationRequest, PointerButton, ResourceDecision, ResourcePolicy,
    ResourceRequest, View, ViewConfig, ViewEvent, ViewServices,
};
use std::collections::BTreeMap;
use std::io::{self, Cursor, Read, Write};
use std::sync::{
    Arc, Mutex,
    atomic::{AtomicBool, AtomicU32, Ordering},
    mpsc::{self, Receiver, RecvTimeoutError, SyncSender},
};
use std::time::{Duration, Instant};

type Packet = (Message, Vec<u8>);
/// Status, headers and body.
type Answer = (u16, Vec<(String, String)>, Vec<u8>);
enum Out {
    /// A question about cookies, answered at once.
    Ask(Message, SyncSender<Packet>),
    /// A [`Message::Fetch`] or [`Message::Foreign`], numbered by the pipe's owner. Its answer
    /// comes when it comes.
    Request(Message, Vec<u8>, mpsc::Sender<Packet>, CancelToken),
    /// A WebSocket to open, by its number, and where its events go.
    Open(u32, Socket, SocketSink),
    /// What the page says about an open one.
    Say(u32, Socket, Vec<u8>),
    Reply(Packet),
}
/// The page's end of a WebSocket.
struct Line {
    id: u32,
    out: SyncSender<Out>,
}
impl Line {
    fn say(&self, act: Socket, body: Vec<u8>) {
        // Fails only when this process ends.
        let _ = self.out.send(Out::Say(self.id, act, body));
    }
}
impl websocket::Socket for Line {
    fn send(&self, message: SocketMessage) {
        match message {
            SocketMessage::Text(text) => self.say(Socket::Text, text.into_bytes()),
            SocketMessage::Binary(bytes) => self.say(Socket::Binary, bytes),
        }
    }
    fn close(&self, code: Option<(u16, String)>) {
        let (code, reason) = code.map_or((None, String::new()), |(c, r)| (Some(c), r));
        self.say(Socket::Close { code, reason }, vec![]);
    }
    fn taken(&self, cost: usize) {
        self.say(Socket::Read(cost as u32), vec![]);
    }
}
impl Drop for Line {
    fn drop(&mut self) {
        self.say(Socket::Drop, vec![]);
    }
}
/// How soon a cancelled request lets its thread go.
const CANCEL: Duration = Duration::from_millis(50);
fn denied() -> FetchError {
    FetchError::Network("isolated request denied".into())
}
fn method(method: Method) -> Option<lode_ipc::Method> {
    Some(match method {
        Method::Get => lode_ipc::Method::Get,
        Method::Head => lode_ipc::Method::Head,
        Method::Post => lode_ipc::Method::Post,
        Method::Put => lode_ipc::Method::Put,
        Method::Patch => lode_ipc::Method::Patch,
        Method::Delete => lode_ipc::Method::Delete,
        _ => return None,
    })
}
fn body(r: &FetchRequest) -> Result<Vec<u8>, FetchError> {
    let body = r.body.clone().unwrap_or_default();
    if body.len() > lode_ipc::MAX_REQUEST {
        return Err(FetchError::TooLarge {
            limit: lode_ipc::MAX_REQUEST as u64,
        });
    }
    Ok(body)
}
/// The answer to a request, and its body for who reads it as it comes.
struct Arriving {
    packets: Receiver<Packet>,
    cancel: CancelToken,
    body: Vec<u8>,
    read: usize,
    /// Whether the last packet had all of the body.
    whole: bool,
}
impl Arriving {
    fn next(&mut self) -> Result<Answer, FetchError> {
        let packet = loop {
            match self.packets.recv_timeout(CANCEL) {
                // The page is gone. Its long polls must not keep the engine's few threads.
                Err(RecvTimeoutError::Timeout) if self.cancel.is_cancelled() => {
                    return Err(FetchError::Cancelled);
                }
                Err(RecvTimeoutError::Timeout) => {}
                packet => break packet,
            }
        };
        match packet {
            Ok((
                Message::Beginning {
                    status, headers, ..
                },
                body,
            )) => Ok((status, headers, body)),
            Ok((
                Message::Fetched {
                    response: Some((status, headers)),
                    ..
                },
                body,
            )) => {
                self.whole = true;
                Ok((status, headers, body))
            }
            _ => Err(denied()),
        }
    }
}
impl Read for Arriving {
    fn read(&mut self, buffer: &mut [u8]) -> io::Result<usize> {
        while self.read >= self.body.len() && !self.whole {
            // Each has what those before it had.
            (_, _, self.body) = self.next().map_err(|e| io::Error::other(e.to_string()))?;
        }
        let n = (self.body.get(self.read..).unwrap_or(&[])).read(buffer)?;
        self.read += n;
        Ok(n)
    }
}
struct Transport {
    out: SyncSender<Out>,
    /// The URL of the document around a frame of another origin, and its source.
    container: Mutex<Option<(Url, String)>>,
    cookies: Arc<Cookies>,
    /// The page's own origin: the URL of the frame in a renderer for one.
    own: Url,
    /// The number of the last WebSocket.
    sockets: AtomicU32,
    leave: Arc<Mutex<Option<Leaving>>>,
    going: Arc<Mutex<Option<Url>>>,
}
impl Transport {
    fn request(
        &self,
        message: Message,
        body: Vec<u8>,
        cancel: &CancelToken,
    ) -> Result<Answer, FetchError> {
        let mut arriving = self.start(message, body, cancel)?;
        loop {
            let answer = arriving.next()?;
            if arriving.whole {
                return Ok(answer);
            }
        }
    }
    /// Sends a request. More than one packet comes for the page itself: see `Beginning`.
    fn start(
        &self,
        message: Message,
        body: Vec<u8>,
        cancel: &CancelToken,
    ) -> Result<Arriving, FetchError> {
        // A packet over the limits would end this process.
        message.check(body.len()).map_err(|_| denied())?;
        let (tx, packets) = mpsc::channel();
        self.out
            .send(Out::Request(message, body, tx, cancel.clone()))
            .map_err(|_| denied())?;
        Ok(Arriving {
            packets,
            cancel: cancel.clone(),
            body: vec![],
            read: 0,
            whole: false,
        })
    }
    /// A subresource of another origin. Only the broker knows whether cookies go along. A script
    /// request with a body, another method than GET and HEAD, or a header of its own goes as it
    /// is: the service makes its preflight (see `asks_first`).
    fn foreign(
        &self,
        r: &FetchRequest,
        kind: Kind,
        cancel: &CancelToken,
    ) -> Result<Answer, FetchError> {
        let sender = match r.origin_header().as_deref() {
            None => Sender::Unnamed,
            Some("null") => Sender::Null,
            Some(_) => Sender::Own,
        };
        let script = kind == Kind::Connect && sender != Sender::Unnamed;
        let message = Message::Foreign {
            id: 0,
            url: r.url.to_string(),
            kind,
            method: method(r.method).ok_or_else(denied)?,
            headers: r
                .headers
                .iter()
                .filter(|(n, v)| {
                    if script {
                        network::header(n, v)
                    } else {
                        network::simple_header(n, v)
                    }
                })
                .cloned()
                .collect(),
            content_type: r.content_type.clone(),
            credentials: r.include_credentials(),
            cookie: None,
            sender,
            // A style sheet of another origin that asks for more is not named.
            referrer: (r.referrer.as_ref())
                .filter(|u| u.origin() == self.own.origin())
                .and_then(|u| network::introduce(u, &r.url)),
        };
        if network::foreign(&self.own, &message).is_none() {
            return Err(denied());
        }
        let reply = self.request(message, body(r)?, cancel);
        self.cookies.forget();
        reply
    }
}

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
        if self.out.send(Out::Ask(message, tx)).is_err() {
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
    let attribute = |name: &str, value: &Option<String>| {
        (value.as_deref())
            .map(|s| format!(r#" {name}="{}""#, escape(s)))
            .unwrap_or_default()
    };
    let sandbox = attribute("sandbox", &surface.sandbox);
    let name = attribute("name", &surface.name);
    let scrolling = if surface.scrolls {
        ""
    } else {
        r#" scrolling="no""#
    };
    format!(
        r#"<!doctype html><body style="margin:0;overflow:hidden"><iframe style="display:block;width:100vw;height:100vh;border:0" src="{}"{sandbox}{name}{scrolling}></iframe>"#,
        escape(&surface.url)
    )
}
impl Fetcher for Transport {
    fn asks_first(&self) -> bool {
        true
    }

    fn open_socket(
        &self,
        req: &FetchRequest,
        protocols: &[String],
        sink: SocketSink,
    ) -> Option<Box<dyn websocket::Socket>> {
        // The services speak for the page's origin only, not for an opaque one inside it.
        if !(req.initiator.as_ref())
            .is_some_and(|i| i.same_origin(&lode_net::Origin::of(&self.own)))
        {
            return None;
        }
        let mut url = req.url.clone();
        let scheme = if url.scheme() == "https" { "wss" } else { "ws" };
        url.set_scheme(scheme).ok()?;
        network::socket(&self.own, &url)?;
        let act = Socket::Open {
            url: url.into(),
            protocols: protocols.to_vec(),
            cookie: None,
        };
        let id = self.sockets.fetch_add(1, Ordering::Relaxed);
        // A packet over the limits would end this process.
        let message = Message::Socket { id, act };
        message.check(0).ok()?;
        let Message::Socket { act, .. } = message else {
            return None;
        };
        self.out.send(Out::Open(id, act, sink)).ok()?;
        let out = self.out.clone();
        Some(Box::new(Line { id, out }))
    }

    fn document_cookies(&self) -> Option<Arc<dyn DocumentCookies>> {
        Some(self.cookies.clone())
    }

    fn fetch(&self, r: &FetchRequest, cancel: &CancelToken) -> Result<FetchResponse, FetchError> {
        if cancel.is_cancelled() {
            return Err(FetchError::Cancelled);
        }
        if r.destination == Destination::Document
            && let Some((parent, html)) = self.container.lock().unwrap().take()
        {
            if r.url != parent || r.method != Method::Get {
                return Err(denied());
            }
            return Ok(FetchResponse::new(
                200,
                vec![("content-type".into(), "text/html; charset=utf-8".into())],
                Box::new(Cursor::new(html.into_bytes())),
            ));
        }
        let kind = match r.destination {
            Destination::Document => Kind::Document,
            Destination::Style => Kind::Style,
            Destination::Image => Kind::Image,
            Destination::Font => Kind::Font,
            Destination::Frame => Kind::Frame,
            Destination::Script => Kind::Script,
            Destination::Connect => Kind::Connect,
            _ => return Err(denied()),
        };
        let answer = |(status, headers, bytes)| {
            if cancel.is_cancelled() {
                return Err(FetchError::Cancelled);
            }
            Ok(FetchResponse::new(
                status,
                headers,
                Box::new(Cursor::new(bytes)),
            ))
        };
        // The page's own service speaks in its name, which a sandboxed document must not have.
        let boxed = (r.initiator.as_ref()).is_some_and(lode_net::Origin::is_opaque);
        if (boxed || r.url.origin() != self.own.origin())
            && !matches!(kind, Kind::Document | Kind::Frame)
        {
            return answer(self.foreign(r, kind, cancel)?);
        }
        let going =
            (self.going.lock().unwrap()).take_if(|url| kind == Kind::Frame && *url == r.url);
        if going.is_some() {
            let post = (r.method == Method::Post)
                .then(|| r.content_type.clone().ok_or_else(denied))
                .transpose()?;
            let body = body(r)?;
            if post.as_ref().is_none_or(|kind| kind.len() <= 1024)
                && body.len() <= lode_ipc::MAX_REQUEST
            {
                let leave = Leave {
                    url: r.url.to_string(),
                    named: r.referrer.is_some(),
                    link: false,
                    replaces: false,
                    post,
                    top: false,
                };
                *self.leave.lock().unwrap() = Some((leave, body));
            }
            return Err(denied());
        }
        let message = Message::Fetch {
            id: 0,
            url: r.url.to_string(),
            kind,
            method: method(r.method).ok_or_else(denied)?,
            // The service has its own `User-Agent`.
            headers: r
                .headers
                .iter()
                .filter(|(n, v)| network::header(n, v))
                .cloned()
                .collect(),
            content_type: r.content_type.clone(),
            // Who led here from another origin is for the broker to say.
            referrer: (r.referrer.as_ref())
                .filter(|u| u.origin() == self.own.origin())
                .map(|u| u.to_string()),
            discreet: matches!(
                r.referrer_policy,
                ReferrerPolicy::NoReferrer | ReferrerPolicy::SameOrigin
            ),
            credentials: r.include_credentials(),
            cookie: None,
            from: None,
            posted: None,
        };
        if r.progressive {
            let mut arriving = self.start(message, body(r)?, cancel)?;
            let first = arriving.next();
            self.cookies.forget();
            let (status, headers, body) = first?;
            arriving.body = body;
            return Ok(FetchResponse::new(status, headers, Box::new(arriving)));
        }
        let reply = self.request(message, body(r)?, cancel);
        self.cookies.forget();
        answer(reply?)
    }
}

type Leaving = (Leave, Vec<u8>);
#[derive(Clone)]
struct Lock {
    initial: Url,
    remote: bool,
    child: Option<Url>,
    /// Where the page goes in another origin, with the body of a form.
    leave: Arc<Mutex<Option<Leaving>>>,
    /// Where the frame goes in another origin, until it is asked for.
    going: Arc<Mutex<Option<Url>>>,
}
/// The device pixels of a frame in another process: at least one, and no more than a bitmap of it
/// may have.
fn surface_size(width: f32, height: f32, scale: f32) -> Size {
    const SIDE: u32 = 16384;
    let width = (width.round() as u32).clamp(1, SIDE);
    let most = (lode_ipc::MAX_SURFACE_PIXELS as u32 / width).min(SIDE);
    let height = (height.round() as u32).clamp(1, most);
    Size {
        width,
        height,
        scale,
    }
}
impl Lock {
    /// Whether the frame that this renderer is for goes to another origin.
    fn left(&self) -> bool {
        let leave = self.leave.lock().unwrap();
        self.child.is_some() && leave.as_ref().is_some_and(|(leave, _)| !leave.top)
    }
}
impl EmbedderDelegate for Lock {
    fn navigation_request(&self, r: &NavigationRequest) -> NavigationDecision {
        if r.cause == NavigationCause::Embedder && r.url == self.initial {
            return NavigationDecision::Allow;
        }
        // What navigates the inert page around a frame is the frame, and means the tab.
        if self.child.is_none()
            && network::allowed(&r.url)
            && r.url.origin() == self.initial.origin()
        {
            return NavigationDecision::Allow;
        }
        let link = r.cause == NavigationCause::LinkClick;
        let page = matches!(
            r.cause,
            NavigationCause::Script | NavigationCause::FormSubmit | NavigationCause::Refresh
        );
        let post = r.post.as_ref();
        if (link || page)
            && network::allowed(&r.url)
            && r.url.as_str().len() <= lode_ipc::MAX_URL
            && post.is_none_or(|p| {
                p.body.len() <= lode_ipc::MAX_REQUEST && p.content_type.len() <= 1024
            })
        {
            let leave = Leave {
                url: r.url.to_string(),
                named: r.referrer.is_some(),
                link,
                replaces: r.replaces,
                top: self.child.is_some(),
                post: post.map(|p| p.content_type.clone()),
            };
            let body = post.map(|p| p.body.clone()).unwrap_or_default();
            *self.leave.lock().unwrap() = Some((leave, body));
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
        if r.mode == RequestMode::WebSocket {
            let page = self.child.as_ref().unwrap_or(&self.initial);
            return if network::socket(page, &r.url).is_some() {
                ResourceDecision::Allow
            } else {
                ResourceDecision::Block
            };
        }
        if r.destination == Destination::Frame
            && let Some(child) = &self.child
        {
            // To another origin it goes with a new renderer (see [`Transport::fetch`]).
            let goes = r.document_url == self.initial
                && network::can_enter(&self.initial, &r.url)
                && network::can_navigate(child, &r.url);
            if goes && r.url.origin() != child.origin() {
                *self.going.lock().unwrap() = Some(r.url.clone());
            }
            // The frames in it that are of its own origin are in this process.
            let own = r.document_url.origin() == child.origin()
                && r.url.origin() == child.origin()
                && network::allowed(&r.url);
            return if goes
                || own
                || (r.url == *child && r.document_url == self.initial)
                || self.isolate_frame(&r.document_url, &r.url)
            {
                ResourceDecision::Allow
            } else {
                ResourceDecision::Block
            };
        }
        // `blob:` is this process's own memory: the document's store finds only what a page of
        // its origin put there.
        if (matches!(r.url.scheme(), "data" | "blob") && r.destination != Destination::Frame)
            || (r.destination == Destination::Frame && self.isolate_frame(&r.document_url, &r.url))
            || (network::allowed(&r.url)
                && r.url.origin() == self.child.as_ref().unwrap_or(&self.initial).origin())
            || (r.destination != Destination::Frame
                && r.destination != Destination::Document
                && network::can_borrow(
                    self.child.as_ref().unwrap_or(&self.initial),
                    &r.url,
                    r.destination,
                ))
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
    engine: Engine,
    /// What the last failed submission said.
    tip: Option<Tip>,
    /// How long until the next look for what other threads have.
    look: Duration,
    embedded: Option<u64>,
    left: bool,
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
                referrer,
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
        let mut referrer =
            (referrer.map(|r| Url::parse(&r)).transpose()).map_err(|_| "invalid referrer")?;
        let child = container
            .as_ref()
            .map(|s| Url::parse(&s.url))
            .transpose()
            .map_err(|e| e.to_string())?;
        if child
            .as_ref()
            .is_some_and(|target| !network::can_enter(&initial, target))
        {
            return Err("invalid frame target".into());
        }
        let lock = Lock {
            initial: initial.clone(),
            remote,
            child,
            leave: Arc::default(),
            going: Arc::default(),
        };
        let cookies = Arc::new(Cookies {
            out: out.clone(),
            seen: Mutex::default(),
        });
        let mut services = ViewServices::new(Box::new(lock.clone()));
        services.policy = Some(Arc::new(lock.clone()));
        if !local {
            services.fetcher = Some(Arc::new(Transport {
                out,
                container: Mutex::new(
                    container
                        .as_ref()
                        .map(|s| (initial.clone(), container_html(s))),
                ),
                cookies: cookies.clone(),
                own: lock.child.as_ref().unwrap_or(&initial).clone(),
                sockets: AtomicU32::new(0),
                leave: lock.leave.clone(),
                going: lock.going.clone(),
            }));
        }
        let engine = Engine::with_font_data(
            EngineConfig {
                scripting: scripts,
                error_pages: window && !local && lock.child.is_none(),
                show_scrollbars: window,
                frame_pacing: true,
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
        view.set_waker(Arc::new(|| NEWS.store(true, Ordering::Relaxed)));
        // The document is there when the load returns, its sheets and frames arrive together. In
        // the renderer of a frame that document is the frame itself, which is bound below.
        if lock.child.is_none() {
            view.set_subresource_mode(lodestone::LoadMode::Deferred);
        }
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
            view.configure_embedded(origins, referrer.take());
        }
        if local {
            let html =
                String::from_utf8(bytes).map_err(|_| "isolated local page requires UTF-8")?;
            view.load_html(&html, initial);
        } else {
            match referrer {
                Some(from) => view.load_url_from(initial, from),
                None => view.load_url(&url),
            };
        }
        // The first answer can lead elsewhere: then the broker hears that, and nothing is shown.
        let left = lock.left();
        let embedded = lock
            .child
            .as_ref()
            .filter(|_| !left)
            .map(|url| {
                view.bind_embedded_origin(url)
                    .ok_or("iframe denied or unavailable")
            })
            .transpose()?;
        Ok(Self {
            engine,
            tip: None,
            look: FIRST_LOOK,
            embedded,
            left,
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
        // A frame that has gone to another origin has nothing more to say or to hear.
        self.left |= self.lock.left();
        if self.left {
            match cmd {
                // But for what it wrote before it left.
                Message::Exchange { id, .. } => {
                    let last = (self.embedded.filter(|_| id == 0))
                        .and_then(|token| self.view.embedded_messages(token, &[]));
                    let (loaded, mail) = last.unwrap_or_default();
                    return Ok((Message::Letters { loaded }, lode_ipc::join_mail(&mail)));
                }
                Message::Survey => return Ok((Message::Surfaces(vec![]), vec![])),
                _ => {}
            }
        } else if let Some(token) = self.embedded
            && !self.view.embedded_frame_current(token)
        {
            let child = self
                .lock
                .child
                .as_ref()
                .ok_or("embedded document replaced")?;
            self.embedded = Some(
                self.view
                    .bind_embedded_origin(child)
                    .ok_or("replacement denied")?,
            );
            if let Message::Exchange { id: 0, .. } = cmd {
                return Ok((Message::Letters { loaded: false }, vec![]));
            }
        }
        let copying = matches!(cmd, Message::Copy);
        let mut reading = false;
        let had_tip = self.tip.is_some();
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
                let list = self
                    .view
                    .remote_frames()
                    .into_iter()
                    .map(|f| lode_ipc::Surface {
                        id: f.id,
                        linear: f.linear,
                        pointer: f.pointer,
                        inert: f.inert,
                        url: f.url.to_string(),
                        names_owner: f.names_owner,
                        foreign: f.foreign,
                        post: f.post,
                        name: Some(f.name).filter(|n| !n.is_empty() && lode_ipc::fits(n)),
                        sandbox: f.sandbox,
                        scrolls: f.scrolls,
                        x: (f.rect.x * scale).round() as i32,
                        y: (f.rect.y * scale).round() as i32,
                        shown: f.shown,
                        size: surface_size(f.rect.width * scale, f.rect.height * scale, scale),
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
            Message::TakeForm(id) => {
                let body = self.view.take_remote_form(id).ok_or("stale frame")?;
                return Ok((Message::Form, body));
            }
            Message::Move { id, origin } => {
                let url = Url::parse(&origin).map_err(|_| "invalid origin")?;
                let moved = self.view.remote_moves(id, &url).ok_or("stale frame")?;
                return Ok((Message::Moved(moved), vec![]));
            }
            Message::Exchange { id, loaded } => {
                let mail = lode_ipc::split_mail(&body).map_err(|e| e.to_string())?;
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
                return Ok((Message::Letters { loaded }, lode_ipc::join_mail(&mail)));
            }
            Message::Read { whole } if self.embedded.is_none() => {
                let mut page = content(&mut self.view, whole);
                if let Some(tip) = &self.tip {
                    page.text.push_str("\n\n[message at the field] ");
                    page.text.push_str(&tip.text);
                }
                return Ok((Message::Content, page.to_bytes()));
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
                    if matches!(
                        e,
                        InputEvent::Text { .. }
                            | InputEvent::PointerDown { .. }
                            | InputEvent::Key { pressed: true, .. }
                    ) {
                        self.tip = None;
                    }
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
                let mut f = self.view.render();
                if (f.width, f.height) != (self.size.width, self.size.height) {
                    return Err("wrong renderer size".into());
                }
                if let Some(tip) = &self.tip {
                    tip.paint(&self.view, self.size, &mut f.rgba);
                }
                return Ok((Message::Frame(self.size), f.rgba));
            }
            _ => return Err("unexpected command".into()),
        }
        let status = self.view.pump(Instant::now());
        self.tip.take_if(|t| t.until <= Instant::now());
        let mut quiet = !status.wants_frame && had_tip == self.tip.is_some();
        // A copied text takes the payload: the page leaves with the next answer.
        let leave = if copying {
            None
        } else {
            self.left |= self.lock.left();
            self.lock.leave.lock().unwrap().take()
        };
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
                && leave.is_none()
                && self.view.url().is_none()
            {
                return Err(format!("load failed: {error}").chars().take(1024).collect());
            }
            match &e {
                ViewEvent::ValidationMessage { node, message } => {
                    self.tip = Some(Tip::new(&self.engine, self.size.scale, *node, message));
                    quiet = false;
                }
                // Its field goes with the document.
                ViewEvent::NavigationStarted { .. } if self.tip.take().is_some() => quiet = false,
                _ => {}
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
        let (leave, body) = leave.unzip();
        let body = body.unwrap_or_default();
        let url = self.view.url().unwrap_or(&self.lock.initial).to_string();
        let title = self
            .view
            .title()
            .unwrap_or_default()
            .chars()
            .take(256)
            .collect();
        let hide = self.tip.as_ref().map(|t| t.until);
        // Only an answer wakes the broker, so it looks for what comes from other threads: soon
        // after something came, which often leads to more, then ever less often.
        if NEWS.swap(false, Ordering::Relaxed) {
            self.look = FIRST_LOOK;
        }
        let look = (self.view.awaits_wake()).then(|| {
            let wait = self.look;
            self.look = (wait * 2).min(LOOK);
            Instant::now() + wait
        });
        let next_ms = (status.next_wakeup.into_iter())
            .chain(hide)
            .chain(look)
            .min()
            .map(|t| {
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
                pending: self.view.loading(),
                download,
                leave,
                url,
            },
            if copying { copied } else { body },
        ))
    }
}

/// What the broker says about a WebSocket.
fn heard(act: Socket, body: Vec<u8>) -> Option<SocketEvent> {
    Some(match act {
        Socket::Opened { protocol, cookies } => SocketEvent::Opened { protocol, cookies },
        Socket::Text => SocketEvent::Message(SocketMessage::Text(String::from_utf8(body).ok()?)),
        Socket::Binary => SocketEvent::Message(SocketMessage::Binary(body)),
        Socket::Sent(n) => SocketEvent::Sent(n as usize),
        Socket::Closed {
            code,
            reason,
            clean,
        } => SocketEvent::Closed {
            code,
            reason,
            clean,
        },
        _ => return None,
    })
}

/// How often a page looks whether something that it waits for has come, at the least.
const LOOK: Duration = Duration::from_millis(50);
/// How soon it looks after something came.
const FIRST_LOOK: Duration = Duration::from_millis(1);
/// Whether an answer came or another thread had something for the page since its last turn.
static NEWS: AtomicBool = AtomicBool::new(false);
/// How long the page runs before the pipe's owner looks for answers to its requests.
const PATIENCE: Duration = Duration::from_millis(2);
/// How long the last requests of a page that leaves for another origin may take to come here.
const LEAVING: Duration = Duration::from_millis(20);
/// Requests that have not been answered.
#[derive(Default)]
struct Pending {
    last: u32,
    waiting: BTreeMap<u32, (mpsc::Sender<Packet>, CancelToken)>,
    /// Open WebSockets, which may have news at any time.
    sockets: BTreeMap<u32, SocketSink>,
}
impl Pending {
    fn ask(
        &mut self,
        mut message: Message,
        body: &[u8],
        waiting: (mpsc::Sender<Packet>, CancelToken),
        input: &mut impl Read,
        output: &mut impl Write,
    ) -> io::Result<()> {
        self.last = self.last.wrapping_add(1);
        if let Message::Fetch { id, .. } | Message::Foreign { id, .. } = &mut message {
            *id = self.last;
        }
        self.waiting.insert(self.last, waiting);
        send(&mut *output, &message, body)?;
        self.settle(receive(input)?).map(drop)
    }
    /// Tells the broker something about a WebSocket that has not ended.
    fn say(
        &mut self,
        id: u32,
        act: Socket,
        body: &[u8],
        input: &mut impl Read,
        output: &mut impl Write,
    ) -> io::Result<()> {
        if !self.sockets.contains_key(&id) {
            return Ok(());
        }
        if act == Socket::Drop {
            self.sockets.remove(&id);
        }
        send(&mut *output, &Message::Socket { id, act }, body)?;
        self.settle(receive(input)?).map(drop)
    }
    /// Whether an answer or an event of a WebSocket came.
    fn poll(
        &mut self,
        wait: bool,
        input: &mut impl Read,
        output: &mut impl Write,
    ) -> io::Result<bool> {
        let cancelled = self.waiting.extract_if(.., |_, (_, c)| c.is_cancelled());
        for (id, _) in cancelled {
            send(&mut *output, &Message::Cancel { id }, &[])?;
            if receive(&mut *input)?.0 != Message::Queued {
                return Err(io::Error::other("unexpected answer to a cancelled request"));
            }
        }
        if self.waiting.is_empty() && self.sockets.is_empty() {
            return Ok(false);
        }
        send(&mut *output, &Message::Poll { wait }, &[])?;
        self.settle(receive(input)?)
    }
    fn settle(&mut self, packet: Packet) -> io::Result<bool> {
        if packet.0 != Message::Queued {
            NEWS.store(true, Ordering::Relaxed);
        }
        match packet.0 {
            Message::Queued => Ok(false),
            Message::Beginning { id, .. } => {
                if let Some((tx, _)) = self.waiting.get(&id) {
                    let _ = tx.send(packet);
                }
                Ok(true)
            }
            Message::Fetched { id, .. } => {
                if let Some((tx, _)) = self.waiting.remove(&id) {
                    let _ = tx.send(packet);
                }
                Ok(true)
            }
            Message::Socket { id, act } => {
                let end = matches!(act, Socket::Closed { .. });
                let event = heard(act, packet.1)
                    .ok_or_else(|| io::Error::other("unexpected WebSocket event"))?;
                // One that the page has given up may still have had something to say.
                if let Some(sink) = self.sockets.get(&id) {
                    sink(event);
                }
                if end {
                    self.sockets.remove(&id);
                }
                Ok(true)
            }
            _ => Err(io::Error::other("unexpected answer to a request")),
        }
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
            threads: protection.threads,
        },
        &[],
    )?;
    let mut requests = Pending::default();
    loop {
        let command = receive(&mut input)?;
        // What came in since the last command. The page sees it in this one.
        while requests.poll(false, &mut input, &mut output)? {}
        to_view
            .send(command)
            .map_err(|_| io::Error::other("view exited"))?;
        loop {
            let next = if requests.waiting.is_empty() {
                replies.recv().map_err(|_| RecvTimeoutError::Disconnected)
            } else {
                replies.recv_timeout(PATIENCE)
            };
            let next = match next {
                Err(RecvTimeoutError::Disconnected) => {
                    return Err(io::Error::other("view failed"));
                }
                // The page may be waiting for a blocking script.
                Err(RecvTimeoutError::Timeout) => {
                    requests.poll(true, &mut input, &mut output)?;
                    continue;
                }
                Ok(next) => next,
            };
            match next {
                Out::Request(message, body, tx, cancel) => {
                    requests.ask(message, &body, (tx, cancel), &mut input, &mut output)?;
                }
                Out::Open(id, act, sink) => {
                    requests.sockets.insert(id, sink);
                    requests.say(id, act, &[], &mut input, &mut output)?;
                }
                Out::Say(id, act, body) => {
                    requests.say(id, act, &body, &mut input, &mut output)?;
                }
                Out::Ask(m, tx) => {
                    send(&mut output, &m, &[])?;
                    let _ = tx.send(receive(&mut input)?);
                }
                Out::Reply((m, data)) => {
                    if matches!(m, Message::Update { leave: Some(_), .. }) {
                        // This process ends now. The click may have sent something, such as a
                        // logout, that a network thread is still about to hand over.
                        let end = Instant::now() + LEAVING;
                        while let Ok(next) =
                            replies.recv_timeout(end.saturating_duration_since(Instant::now()))
                        {
                            if let Out::Request(message, body, tx, cancel) = next {
                                let waiting = (tx, cancel);
                                requests.ask(message, &body, waiting, &mut input, &mut output)?;
                            }
                        }
                    }
                    send(&mut output, &m, &data)?;
                    break;
                }
            }
        }
    }
}

#[cfg(test)]
mod container_tests {
    #[test]
    fn the_wrapper_has_what_the_element_says_of_the_frame() {
        let mut s = lode_ipc::Surface {
            id: 1,
            url: "https://child.example/?a=\"<b>".into(),
            names_owner: true,
            foreign: false,
            post: None,
            name: None,
            sandbox: None,
            scrolls: true,
            linear: [1., 0., 0., 1.],
            pointer: true,
            inert: false,
            shown: true,
            x: 0,
            y: 0,
            size: lode_ipc::Size {
                width: 10,
                height: 10,
                scale: 1.,
            },
        };
        let end = |s: &lode_ipc::Surface| {
            let html = super::container_html(s);
            html[html.find("src=").unwrap()..].to_owned()
        };
        let src = r#"src="https://child.example/?a=&quot;&lt;b&gt;""#;
        assert_eq!(end(&s), format!("{src}></iframe>"));
        (s.scrolls, s.sandbox) = (false, Some("allow-scripts".into()));
        let more = r#" sandbox="allow-scripts" scrolling="no""#;
        assert_eq!(end(&s), format!("{src}{more}></iframe>"));
    }
}
