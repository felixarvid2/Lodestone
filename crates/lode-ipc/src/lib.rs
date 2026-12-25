//! Versioned, length-prefixed messages between the shell, renderer and HTTP
//! service. No OS handles, output paths, HTML objects or native pointer values.
use serde::{Deserialize, Serialize};
use std::io::{self, ErrorKind::InvalidData, Read, Write};

pub const MAGIC: [u8; 4] = *b"LD\0\x0f";
pub const MAX_META: usize = 64 * 1024;
/// Raw UTF-8 bytes for a single physical copy or paste gesture.
pub const MAX_CLIPBOARD: usize = 512 * 1024;
pub const MAX_BODY: usize = 16 << 20;
pub const MAX_PIXELS: usize = 16 << 20;
pub const MAX_URL: usize = 8192;
/// Longest `Referer` (`lode_net` cuts longer ones to the origin), bytes.
const MAX_REFERRER: usize = 4096;
/// One optional pre-Open font snapshot. The renderer never requests a file.
pub const MAX_FONT_FILES: usize = 64;
/// Room for a face with all of Chinese, Japanese and Korean (19 MiB), one with the emoji (10 MiB)
/// the usual families in all their faces, and other scripts.
pub const MAX_FONT_SET: usize = 48 << 20;

#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct Size {
    pub width: u32,
    pub height: u32,
    pub scale: f32,
}
impl Size {
    pub fn bytes(self) -> io::Result<usize> {
        if self.width == 0
            || self.height == 0
            || self.width > 16384
            || self.height > 16384
            || !(0.1..=10.).contains(&self.scale)
        {
            return Err(bad());
        }
        let pixels = (self.width as usize) * (self.height as usize);
        if pixels > MAX_PIXELS {
            return Err(bad());
        }
        Ok(4 * pixels)
    }
}
#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq)]
pub enum Kind {
    Document,
    Frame,
    Image,
    Style,
    Font,
    Script,
    Connect,
}
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub enum Input {
    Move(f32, f32),
    Leave,
    Button {
        x: f32,
        y: f32,
        down: bool,
        button: u8,
        modifiers: u8,
    },
    Wheel(f32, f32, f32, f32),
    Key {
        key: String,
        pressed: bool,
        modifiers: u8,
    },
    Text(String),
}
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct Surface {
    pub id: u64,
    pub url: String,
    /// The embedding page's Referrer Policy lets the request for the frame name its origin.
    pub names_owner: bool,
    /// What led to the frame is no document of the embedding page's origin.
    pub foreign: bool,
    /// The type of a form's body that asks for the frame. [`Message::TakeForm`] gets the body.
    pub post: Option<String>,
    /// The frame's `window.name`.
    pub name: Option<String>,
    pub sandbox: Option<String>,
    /// The element lets the user scroll the document.
    pub scrolls: bool,
    /// CSS matrix linear terms. Translation is in parent device pixels.
    pub linear: [f32; 4],
    pub pointer: bool,
    pub inert: bool,
    /// Whether it has a place in the document. Else it is one pixel large and never drawn.
    pub shown: bool,
    pub x: i32,
    pub y: i32,
    pub size: Size,
}
/// Frames in other processes that one document shows.
pub const MAX_SURFACES: usize = 16;
/// Pixels of one of them. A larger one is cut off at the bottom.
pub const MAX_SURFACE_PIXELS: usize = 4 << 20;
/// Documents above one in another process.
pub const MAX_ANCESTORS: usize = 4;
/// Messages, and bytes of them, between a document and a frame in another process in one exchange.
pub const MAX_MAIL: usize = 256;
pub const MAX_MAIL_BYTES: usize = 4 << 20;
impl Surface {
    /// Inverse of the affine mapping used for both sampling and hit testing.
    pub fn local(&self, x: f64, y: f64) -> (f64, f64) {
        let [a, b, c, d] = self.linear.map(f64::from);
        let (x, y) = (x - f64::from(self.x), y - f64::from(self.y));
        let det = a * d - b * c;
        ((d * x - c * y) / det, (a * y - b * x) / det)
    }
    pub fn valid(&self) -> bool {
        let [a, b, c, d] = self.linear.map(f64::from);
        self.linear.iter().all(|v| v.abs() <= 1.0e7)
            && (a * d - b * c).abs() >= 1.0e-10
            && self.id != 0
            && self.url.len() <= MAX_URL
            && self.name.as_ref().is_none_or(|n| fits(n))
            && self.sandbox.as_ref().is_none_or(|s| s.len() <= 512)
            && self.post.as_ref().is_none_or(|p| p.len() <= 1024)
            && (self.size.bytes()).is_ok_and(|bytes| {
                bytes
                    <= if self.shown {
                        4 * MAX_SURFACE_PIXELS
                    } else {
                        4
                    }
            })
            && self.x.unsigned_abs() <= 1_000_000
            && self.y.unsigned_abs() <= 1_000_000
    }
}
/// Whether a frame's name fits in a message together with those of all others: 4096 bytes as JSON,
/// the limit of `window.name` itself where nothing is escaped.
pub fn fits(name: &str) -> bool {
    name.len() <= 4096 && serde_json::to_string(name).is_ok_and(|s| s.len() <= 4096 + 2)
}
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub enum Find {
    Set {
        query: String,
        case_sensitive: bool,
        whole_word: bool,
        #[serde(default)]
        ignore_accents: bool,
    },
    Select(u16),
    Next,
    Previous,
    Close,
}
/// Query limit in Unicode scalar values. The engine has the same limit.
pub const MAX_QUERY: usize = 256;
/// One-based active index (zero when empty) and total.
pub type FindCount = (u16, u16);

/// Bytes of a request body.
pub const MAX_REQUEST: usize = 16 << 20;
#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub enum Method {
    Get,
    Head,
    Post,
    Put,
    Patch,
    Delete,
}
/// Requests that one renderer may have outstanding.
pub const MAX_WAITING: usize = 32;
/// The `Origin` header of a request to another origin. The service writes it, so a renderer can
/// hide its origin but never name another.
#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub enum Sender {
    /// No header: a `no-cors` request.
    Unnamed,
    /// The origin the service is locked to.
    Own,
    /// `null`: an opaque origin or a redirect chain that lost it.
    Null,
}
/// Bytes of the reason of a closed WebSocket.
pub const MAX_REASON: usize = 123;
/// Subprotocols that a WebSocket may offer, and their bytes together.
pub const MAX_PROTOCOLS: (usize, usize) = (32, 4096);
/// Bytes of `Set-Cookie` in the answer to one handshake.
pub const MAX_SET_COOKIE: usize = 24 << 10;
/// One step of a WebSocket connection.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub enum Socket {
    /// To the service. Its answers are `Opened` or `Closed`.
    Open {
        /// A `ws` or `wss` URL.
        url: String,
        protocols: Vec<String>,
        /// The `Cookie` header, from the broker to the service only.
        cookie: Option<String>,
    },
    /// A message, in both directions. The text or the bytes are the payload.
    Text,
    Binary,
    /// To the service: start the closing handshake.
    Close {
        code: Option<u16>,
        reason: String,
    },
    /// To the service: the page took messages that cost this much, so more may be read.
    Read(u32),
    /// To the service: nobody listens any more.
    Drop,
    Opened {
        protocol: String,
        /// `Set-Cookie`, from the service to the broker only.
        cookies: Vec<String>,
    },
    /// The oldest unsent message, of this many bytes, is on its way.
    Sent(u32),
    /// The end. Nothing follows.
    Closed {
        code: u16,
        reason: String,
        clean: bool,
    },
}
impl Socket {
    /// The end of a connection that failed or was refused.
    pub fn failed() -> Self {
        Self::Closed {
            code: 1006,
            reason: String::new(),
            clean: false,
        }
    }
    fn fits(&self, len: usize) -> bool {
        match self {
            Self::Text | Self::Binary => len <= MAX_BODY,
            _ if len != 0 => false,
            Self::Open {
                url,
                protocols,
                cookie,
            } => {
                url.len() <= MAX_URL
                    && protocols.len() <= MAX_PROTOCOLS.0
                    && protocols.iter().map(String::len).sum::<usize>() <= MAX_PROTOCOLS.1
                    && cookie.as_ref().is_none_or(|c| c.len() <= 8 << 10)
            }
            Self::Opened { protocol, cookies } => {
                protocol.len() <= MAX_PROTOCOLS.1
                    && cookies.iter().map(String::len).sum::<usize>() <= MAX_SET_COOKIE
            }
            Self::Close { reason, .. } | Self::Closed { reason, .. } => reason.len() <= MAX_REASON,
            Self::Read(_) | Self::Drop | Self::Sent(_) => true,
        }
    }
}
/// A cookie that scripts may see.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct Cookie {
    pub name: String,
    pub value: String,
    /// `None` for the host alone.
    pub domain: Option<String>,
    pub path: String,
    pub secure: bool,
    pub expires: Option<i64>,
    /// `S`, `L` or `N`.
    pub same_site: char,
}

/// A navigation of the page or frame to another origin, or of the tab by a frame. This renderer
/// ends then.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct Leave {
    pub url: String,
    /// Whether the page's Referrer Policy lets the request name the page's origin.
    pub named: bool,
    /// A link that the user clicked, not a script, a form or a refresh.
    pub link: bool,
    /// The new page takes the place of this one in the history.
    pub replaces: bool,
    /// The content type of a form's POST.
    pub post: Option<String>,
    /// A frame that sends the tab elsewhere, not itself.
    #[serde(default)]
    pub top: bool,
}

/// Bytes of the JSON [`Content`] in the payload of [`Message::Content`].
pub const MAX_CONTENT: usize = 8 << 20;
pub const MAX_CONTROLS: usize = 1000;
/// What a person sees on the page, for the agent host. Everything in it comes from the page.
/// Positions are device pixels from the top left of the page's area.
#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct Content {
    pub text: String,
    pub truncated: bool,
    pub controls: Vec<Control>,
    /// The scroll offset and the document's height.
    pub scroll: (f32, f32),
}
#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct Control {
    pub role: String,
    pub name: String,
    pub value: Option<String>,
    pub states: Vec<String>,
    pub options: Vec<String>,
    pub link: Option<String>,
    /// Where a click reaches it now.
    pub point: Option<(f32, f32)>,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub enum Message {
    /// Host request for the visible content (or the whole document's), answered by `Content`
    /// with the JSON of a [`Content`] as its payload.
    Read {
        whole: bool,
    },
    Content,
    /// Scrolls to a control of the last `Content`, answered by `Point` in device pixels.
    Reveal(u16),
    Point(Option<(f32, f32)>),
    /// Lengths in bytes. The payload is the concatenation of the files.
    FontSet(Vec<u32>),
    FontsReceived,
    Find(Find),
    Survey,
    SetFocus(Option<u64>),
    Advance(bool),
    QueryFocus,
    QueryCapture,
    /// Observation only. Neither message takes a binary payload.
    QueryPaint,
    ContentfulPaint(bool),
    ToggleCaret,
    FitReading,
    Zoom(f32),
    Captured(bool),
    Focused {
        id: Option<u64>,
        exit: bool,
    },
    Surfaces(Vec<Surface>),
    Mask(u64),
    /// The payload of this and of the answer is the mail ([`join_mail`]).
    Exchange {
        id: u64,
        loaded: bool,
    },
    Letters {
        loaded: bool,
    },
    /// Frame `id` goes on to another origin, and its mail so far is void. The answer is `Moved`:
    /// whether the policy of its owner lets it.
    Move {
        id: u64,
        origin: String,
    },
    Moved(bool),
    /// The body of the form that asks for frame `id`, which the payload of `Form` holds.
    TakeForm(u64),
    Form,
    Ready {
        landlock: bool,
        // The kernel limits the renderer's threads.
        threads: bool,
    },
    Open {
        zoom: f32,
        url: String,
        /// The origin of the page that led to this page or frame, for `document.referrer`.
        referrer: Option<String>,
        size: Size,
        local: bool,
        remote: bool,
        container: Option<Surface>,
        // Outer origins only, before the immediate embedding origin.
        ancestors: Vec<String>,
        scripts: bool,
        full: bool,
        events: bool,
        window: bool,
    },
    Resize(Size),
    Input(Input),
    /// The matching Update may return plain text in its binary payload.
    Copy,
    /// The binary payload contains plain text. No request from a renderer
    /// can cause the broker to supply this message.
    Paste,
    /// Host command for one step within the current top-level View.
    Traverse {
        forward: bool,
    },
    Tick,
    Render,
    /// A request to the page's own origin; its body is the payload. The service adds what it
    /// takes from nobody else: `Origin`, the framing and its own `User-Agent`. The broker answers
    /// at once with `Queued` or `Fetched`, so a slow server holds nothing up.
    Fetch {
        id: u32,
        url: String,
        kind: Kind,
        method: Method,
        headers: Vec<(String, String)>,
        content_type: Option<String>,
        /// The `Referer`: an address of the page's own origin, or none.
        referrer: Option<String>,
        /// The request's Referrer Policy keeps the page from other origins: a redirect to one
        /// does not name it.
        discreet: bool,
        /// Whether cookies may go with it and be stored from the answer.
        credentials: bool,
        /// The `Cookie` header, from the broker to the service only.
        cookie: Option<String>,
        /// The origin of a page of another origin that led to this one or embeds it: the
        /// `Referer` then. From the broker to the service only.
        from: Option<String>,
        /// The `Origin` of a form that a page of another origin sends here with POST: that origin
        /// or `null`. From the broker to the service only.
        posted: Option<String>,
    },
    /// A subresource of another origin, without cookies unless the broker adds them for one of the
    /// same site. Answered like `Fetch`. Only a script request may have a body (the payload), another method than GET and HEAD, or more headers
    /// than the few that everything has; the service then asks that server first.
    Foreign {
        id: u32,
        url: String,
        kind: Kind,
        method: Method,
        headers: Vec<(String, String)>,
        content_type: Option<String>,
        /// Whether the page asked for cookies. The server's leave must then be for a request that
        /// has them, whether or not any are sent.
        credentials: bool,
        /// The `Cookie` header, from the broker to the service only.
        cookie: Option<String>,
        sender: Sender,
        /// The `Referer`: the page's own origin, or none.
        referrer: Option<String>,
    },
    Queued,
    /// Asks for one finished request, answered by `Fetched` or `Queued`. With `wait`
    /// the broker may take a moment for one to finish.
    Poll {
        wait: bool,
    },
    /// Nobody waits for this request any more, so it must not take the place of another. It has
    /// no answer of its own; the broker says `Queued`.
    Cancel {
        id: u32,
    },
    /// The answer to a request with its body, `None` when it was refused or failed.
    Fetched {
        id: u32,
        response: Option<(u16, Vec<(String, String)>)>,
    },
    /// The page itself as far as it has come: its status, its headers and all of the body that is
    /// there. `Fetched` follows, with the whole body or none.
    Beginning {
        id: u32,
        status: u16,
        headers: Vec<(String, String)>,
    },
    /// A WebSocket connection, by the renderer's number for it (the broker's, to the service).
    /// The broker answers what the renderer says with `Queued`, or with `Closed` when it refuses
    /// the connection. What the service says is an answer to `Poll`.
    Socket {
        id: u32,
        act: Socket,
    },
    /// What `document.cookie` shows for a URL, answered by `CookieList`.
    Cookies {
        url: String,
    },
    /// An assignment to `document.cookie`, answered by the new `CookieList`.
    SetCookie {
        url: String,
        value: String,
    },
    CookieList(Vec<Cookie>),
    Refused,
    // Events are plain text. The broker decides what, if anything, to display.
    Update {
        /// Current zero-based index and length, never an allocation size.
        history: Option<(u32, u32)>,
        /// A pump with no new pixels or events. Absence requests a normal frame.
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        quiet: bool,
        zoom: f32,
        find: Option<FindCount>,
        title: String,
        events: String,
        next_ms: Option<u32>,
        pending: bool,
        /// Untrusted (URL, suggested basename). No paths or file bytes.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        download: Option<(String, String)>,
        /// Where the page goes in another origin. The payload is the body of a form's POST.
        leave: Option<Leave>,
        url: String,
    },
    Frame(Size),
    Failure(String),
}
fn bad() -> io::Error {
    io::Error::new(InvalidData, "invalid renderer IPC message")
}
/// Whether the headers of a request are within the limits.
fn few(headers: &[(String, String)]) -> bool {
    headers.len() <= 64
        && headers
            .iter()
            .map(|(n, v)| n.len() + v.len())
            .sum::<usize>()
            <= 16 << 10
}
impl Message {
    /// Whether the message with a payload of `len` bytes is within the limits.
    pub fn check(&self, len: usize) -> io::Result<()> {
        match self {
            Self::FontSet(sizes) => {
                if sizes.is_empty()
                    || sizes.len() > MAX_FONT_FILES
                    || sizes.contains(&0)
                    || len > MAX_FONT_SET
                    || sizes.iter().map(|&n| u64::from(n)).sum::<u64>() != len as u64
                {
                    return Err(bad());
                }
            }
            Self::Open {
                zoom,
                url,
                size,
                local,
                remote,
                container,
                ancestors,
                referrer,
                ..
            } => {
                size.bytes()?;
                if !(0.25..=5.).contains(zoom)
                    || (container.is_some() && *zoom != 1.)
                    || (*remote && *local)
                    || (!ancestors.is_empty() && container.is_none())
                    || ancestors.len() >= MAX_ANCESTORS
                    || (referrer.is_some() && *local)
                    || ancestors.iter().chain(referrer).any(|a| a.len() > MAX_URL)
                    || container
                        .as_ref()
                        .is_some_and(|s| *local || *remote || !s.valid() || s.size != *size)
                {
                    return Err(bad());
                }
                if url.len() > MAX_URL || len > MAX_BODY || (!local && len != 0) {
                    return Err(bad());
                }
            }
            Self::Frame(s) => {
                if s.bytes()? != len {
                    return Err(bad());
                }
            }
            Self::Fetched { response, .. } => match response {
                Some((status, headers))
                    if (100..=599).contains(status) && headers.len() <= 256 && len <= MAX_BODY => {}
                None if len == 0 => {}
                _ => return Err(bad()),
            },
            Self::Beginning {
                status, headers, ..
            } => {
                if *status != 200 || headers.len() > 256 || len > MAX_BODY {
                    return Err(bad());
                }
            }
            Self::Socket { act, .. } if !act.fits(len) => return Err(bad()),
            Self::Content if len > MAX_CONTENT => return Err(bad()),
            Self::Fetch { .. } | Self::Foreign { .. } if len > MAX_REQUEST => return Err(bad()),
            Self::Form if len > MAX_REQUEST => return Err(bad()),
            Self::Paste if len > MAX_CLIPBOARD => return Err(bad()),
            Self::Update {
                leave: Some(Leave { post: Some(_), .. }),
                ..
            } if len <= MAX_REQUEST => {}
            Self::Update { .. } if len > MAX_CLIPBOARD => return Err(bad()),
            _ if len != 0
                && !matches!(
                    self,
                    Self::Paste
                        | Self::Form
                        | Self::Update { .. }
                        | Self::Content
                        | Self::Fetch { .. }
                        | Self::Foreign { .. }
                        | Self::Socket { .. }
                        | Self::Exchange { .. }
                        | Self::Letters { .. }
                ) =>
            {
                return Err(bad());
            }
            Self::Update {
                history: Some((index, count)),
                ..
            } if index >= count => {
                return Err(bad());
            }
            Self::Point(Some((x, y))) if !(x.is_finite() && y.is_finite()) => return Err(bad()),
            Self::Find(Find::Select(i)) if !(1..=1000).contains(i) => return Err(bad()),
            Self::Zoom(z) | Self::Update { zoom: z, .. } if !(0.25..=5.).contains(z) => {
                return Err(bad());
            }
            Self::Find(Find::Set { query, .. })
                if query.chars().count() > MAX_QUERY || query.chars().any(char::is_control) =>
            {
                return Err(bad());
            }
            Self::Update {
                find: Some((active, count)),
                ..
            } if *count > 1000 || *active > *count || (*count != 0 && *active == 0) => {
                return Err(bad());
            }
            Self::SetFocus(Some(0))
            | Self::Mask(0)
            | Self::Focused { id: Some(0), .. }
            | Self::Focused {
                id: Some(_),
                exit: true,
            } => return Err(bad()),
            Self::Surfaces(list)
                if list.len() > MAX_SURFACES
                    || list.iter().enumerate().any(|(i, s)| {
                        !s.valid() || list[..i].iter().any(|prior| prior.id == s.id)
                    }) =>
            {
                return Err(bad());
            }
            Self::Move { origin, .. } if origin.len() > MAX_URL => return Err(bad()),
            Self::Exchange { .. } | Self::Letters { .. } if len > MAX_MAIL_BYTES => {
                return Err(bad());
            }
            Self::Input(input) => {
                let valid = match input {
                    Input::Move(x, y) => x.is_finite() && y.is_finite(),
                    Input::Button {
                        x,
                        y,
                        button,
                        modifiers,
                        ..
                    } => x.is_finite() && y.is_finite() && *button <= 2 && *modifiers <= 15,
                    Input::Wheel(x, y, dx, dy) => [x, y, dx, dy].into_iter().all(|n| n.is_finite()),
                    Input::Key { modifiers, .. } => *modifiers <= 15,
                    Input::Text(_) | Input::Leave => true,
                };
                if !valid {
                    return Err(bad());
                }
            }
            Self::Resize(s) => {
                s.bytes()?;
            }
            Self::Fetch {
                url,
                method,
                headers,
                content_type,
                referrer,
                cookie,
                from,
                ..
            } if url.len() > MAX_URL
                || (referrer.iter().chain(from)).any(|r| r.len() > MAX_REFERRER)
                || (len != 0 && matches!(method, Method::Get | Method::Head))
                || !few(headers)
                || content_type.as_ref().is_some_and(|t| t.len() > 1024)
                || cookie.as_ref().is_some_and(|c| c.len() > 8 << 10) =>
            {
                return Err(bad());
            }
            Self::Foreign {
                url,
                method,
                headers,
                content_type,
                referrer,
                ..
            } if url.len() > MAX_URL
                || referrer.as_ref().is_some_and(|r| r.len() > MAX_REFERRER)
                || (len != 0 && matches!(method, Method::Get | Method::Head))
                || !few(headers)
                || content_type.as_ref().is_some_and(|t| t.len() > 1024) =>
            {
                return Err(bad());
            }
            Self::Foreign {
                kind,
                method,
                headers,
                content_type,
                ..
            } if *kind != Kind::Connect
                && (!matches!(method, Method::Get | Method::Head)
                    || headers.len() > 8
                    || headers.iter().any(|(n, v)| n.len() > 32 || v.len() > 128)
                    || content_type.is_some()) =>
            {
                return Err(bad());
            }
            Self::Cookies { url } if url.len() > MAX_URL => return Err(bad()),
            Self::SetCookie { url, value } if url.len() > MAX_URL || value.len() > 4096 => {
                return Err(bad());
            }
            Self::CookieList(list) if list.len() > 100 => return Err(bad()),
            Self::Update {
                download: Some((url, name)),
                ..
            } if url.len() > MAX_URL
                || name.is_empty()
                || name.len() > 200
                || name.contains(['/', '\\'])
                || name.chars().any(char::is_control) =>
            {
                return Err(bad());
            }
            Self::Update { url, leave, .. }
                if url.len() > MAX_URL
                    || leave.as_ref().is_some_and(|l| {
                        l.url.len() > MAX_URL || l.post.as_ref().is_some_and(|t| t.len() > 1024)
                    }) =>
            {
                return Err(bad());
            }
            _ => {}
        }
        Ok(())
    }
}
impl Content {
    /// The checked payload of a [`Message::Content`].
    pub fn parse(bytes: &[u8]) -> io::Result<Self> {
        let content: Self = serde_json::from_slice(bytes).map_err(|_| bad())?;
        let finite = |(x, y): (f32, f32)| x.is_finite() && y.is_finite();
        if content.controls.len() > MAX_CONTROLS
            || !finite(content.scroll)
            || content.controls.iter().any(|c| {
                !c.point.is_none_or(finite) || c.states.len() > 16 || c.options.len() > 100
            })
        {
            return Err(bad());
        }
        Ok(content)
    }
    pub fn to_bytes(&self) -> Vec<u8> {
        serde_json::to_vec(self).unwrap_or_default()
    }
}

#[test]
fn requests_are_bounded() {
    let fetch = |method, headers: Vec<(String, String)>| Message::Fetch {
        id: 1,
        url: "https://a.test/".into(),
        kind: Kind::Document,
        method,
        headers,
        content_type: None,
        referrer: None,
        credentials: true,
        discreet: false,
        cookie: None,
        from: None,
        posted: None,
    };
    let mut pipe = vec![];
    send(&mut pipe, &fetch(Method::Post, vec![]), b"a=1").unwrap();
    assert_eq!(receive(pipe.as_slice()).unwrap().1, b"a=1");
    assert!(fetch(Method::Post, vec![]).check(MAX_REQUEST + 1).is_err());
    assert!(fetch(Method::Get, vec![]).check(1).is_err());
    assert!(
        fetch(Method::Get, vec![Default::default(); 65])
            .check(0)
            .is_err()
    );
    assert!(
        fetch(Method::Get, vec![("a".into(), "b".repeat(17 << 10))])
            .check(0)
            .is_err()
    );
    let set = |n| Message::SetCookie {
        url: "https://a.test/".into(),
        value: "x".repeat(n),
    };
    assert!(set(4096).check(0).is_ok() && set(4097).check(0).is_err());
}

#[test]
fn only_script_requests_to_other_origins_carry_a_body_and_many_headers() {
    let message = |kind, method, headers: Vec<(String, String)>| Message::Foreign {
        id: 1,
        url: "https://b.test/".into(),
        kind,
        method,
        headers,
        content_type: None,
        credentials: false,
        cookie: None,
        sender: Sender::Own,
        referrer: None,
    };
    let ask = |headers| message(Kind::Image, Method::Get, headers);
    assert!(message(Kind::Image, Method::Post, vec![]).check(0).is_err());
    let script = |method, headers| message(Kind::Connect, method, headers);
    assert!(script(Method::Post, vec![]).check(MAX_REQUEST).is_ok());
    assert!(script(Method::Post, vec![]).check(MAX_REQUEST + 1).is_err());
    assert!(script(Method::Get, vec![]).check(1).is_err());
    assert!(
        script(Method::Get, vec![Default::default(); 64])
            .check(0)
            .is_ok()
    );
    assert!(
        script(Method::Get, vec![Default::default(); 65])
            .check(0)
            .is_err()
    );
    assert!(ask(vec![]).check(0).is_ok() && ask(vec![]).check(1).is_err());
    assert!(ask(vec![Default::default(); 9]).check(0).is_err());
    assert!(
        ask(vec![("accept".into(), "a".repeat(129))])
            .check(0)
            .is_err()
    );
    let done = |response| Message::Fetched { id: 1, response };
    let mut pipe = vec![];
    send(&mut pipe, &done(Some((200, vec![]))), b"body").unwrap();
    assert_eq!(receive(pipe.as_slice()).unwrap().1, b"body");
    assert!(done(Some((200, vec![]))).check(MAX_BODY + 1).is_err());
    assert!(done(Some((99, vec![]))).check(0).is_err());
    assert!(
        done(Some((200, vec![Default::default(); 257])))
            .check(0)
            .is_err()
    );
    assert!(done(None).check(0).is_ok() && done(None).check(1).is_err());
    let begun = |status, headers| Message::Beginning {
        id: 1,
        status,
        headers: vec![Default::default(); headers],
    };
    assert!(begun(200, 256).check(MAX_BODY).is_ok());
    assert!(begun(200, 257).check(0).is_err());
    assert!(begun(200, 0).check(MAX_BODY + 1).is_err());
    assert!(begun(302, 0).check(0).is_err());
}

#[test]
fn page_content_is_bounded_and_checked() {
    let content = Content {
        text: "a\nb".into(),
        controls: vec![Control {
            role: "link".into(),
            point: Some((1., 2.)),
            ..Default::default()
        }],
        ..Default::default()
    };
    let mut pipe = vec![];
    send(&mut pipe, &Message::Content, &content.to_bytes()).unwrap();
    let (msg, body) = receive(pipe.as_slice()).unwrap();
    assert_eq!(msg, Message::Content);
    assert_eq!(Content::parse(&body).unwrap(), content);
    let many = Content {
        controls: vec![Control::default(); MAX_CONTROLS + 1],
        ..Default::default()
    };
    assert!(Content::parse(&many.to_bytes()).is_err());
    assert!(Content::parse(b"{}").is_err());
    assert!(Message::Content.check(MAX_CONTENT + 1).is_err());
    assert!(Message::Read { whole: true }.check(1).is_err());
    assert!(Message::Point(Some((f32::NAN, 0.))).check(0).is_err());
}

#[test]
fn socket_messages_are_bounded_and_text_is_utf8() {
    let socket = |act| Message::Socket { id: 1, act };
    let mut pipe = vec![];
    send(&mut pipe, &socket(Socket::Text), "a\0å".as_bytes()).unwrap();
    assert_eq!(
        receive(pipe.as_slice()).unwrap(),
        (socket(Socket::Text), "a\0å".into())
    );
    *pipe.last_mut().unwrap() = 0xff;
    assert!(receive(pipe.as_slice()).is_err());
    assert!(send(vec![], &socket(Socket::Binary), &[0xff]).is_ok());
    assert!(socket(Socket::Binary).check(MAX_BODY).is_ok());
    assert!(socket(Socket::Binary).check(MAX_BODY + 1).is_err());
    let open = |url: usize, protocols: usize, cookie: usize| {
        socket(Socket::Open {
            url: "u".repeat(url),
            protocols: vec!["p".into(); protocols],
            cookie: Some("c".repeat(cookie)),
        })
    };
    assert!(open(MAX_URL, 32, 8 << 10).check(0).is_ok());
    for (message, len) in [
        (open(MAX_URL + 1, 0, 0), 0),
        (open(1, 33, 0), 0),
        (open(1, 0, (8 << 10) + 1), 0),
        (open(1, 0, 0), 1),
        (socket(Socket::Read(1)), 1),
        (socket(Socket::Drop), 1),
        (
            socket(Socket::Close {
                code: None,
                reason: "r".repeat(MAX_REASON + 1),
            }),
            0,
        ),
        (
            socket(Socket::Opened {
                protocol: String::new(),
                cookies: vec!["c".repeat(MAX_SET_COOKIE + 1)],
            }),
            0,
        ),
    ] {
        assert!(message.check(len).is_err(), "{message:?}");
    }
}

/// Messages as the payload of one packet: a line each. A message is JSON on one line.
pub fn join_mail(mail: &[String]) -> Vec<u8> {
    mail.join("\n").into_bytes()
}

pub fn split_mail(body: &[u8]) -> io::Result<Vec<String>> {
    if body.is_empty() {
        return Ok(vec![]);
    }
    let text = std::str::from_utf8(body).map_err(|_| bad())?;
    let mail: Vec<String> = text
        .split('\n')
        .take(MAX_MAIL + 1)
        .map(str::to_owned)
        .collect();
    if mail.len() > MAX_MAIL {
        return Err(bad());
    }
    Ok(mail)
}

fn check_text(msg: &Message, body: &[u8]) -> io::Result<()> {
    if let Message::Socket {
        act: Socket::Text, ..
    } = msg
        && std::str::from_utf8(body).is_err()
    {
        return Err(bad());
    }
    if matches!(msg, Message::Paste | Message::Update { .. })
        && (body.contains(&0) || std::str::from_utf8(body).is_err())
    {
        return Err(bad());
    }
    Ok(())
}

#[test]
fn clipboard_text_has_a_separate_bounded_utf8_payload() {
    let mut pipe = vec![];
    let bytes = "å".repeat(MAX_CLIPBOARD / 2).into_bytes();
    send(&mut pipe, &Message::Paste, &bytes).unwrap();
    assert_eq!(receive(pipe.as_slice()).unwrap(), (Message::Paste, bytes));
    *pipe.last_mut().unwrap() = 0xff;
    assert!(receive(pipe.as_slice()).is_err());
    assert!(Message::Paste.check(MAX_CLIPBOARD + 1).is_err());
    assert!(send(Vec::new(), &Message::Copy, b"unsolicited").is_err());
    assert!(send(Vec::new(), &Message::Paste, b"a\0b").is_err());
}

/// One request is outstanding per pipe. The peer must answer it before
/// the next one is written. Each connection is private to one child.
pub fn send(mut out: impl Write, msg: &Message, body: &[u8]) -> io::Result<()> {
    msg.check(body.len())?;
    check_text(msg, body)?;
    let json = serde_json::to_vec(msg)?;
    if json.len() > MAX_META {
        return Err(bad());
    }
    out.write_all(&MAGIC)?;
    out.write_all(&(json.len() as u32).to_le_bytes())?;
    out.write_all(&(body.len() as u32).to_le_bytes())?;
    out.write_all(&json)?;
    out.write_all(body)?;
    out.flush()
}
pub fn receive(mut input: impl Read) -> io::Result<(Message, Vec<u8>)> {
    let mut tag = [0; 4];
    input.read_exact(&mut tag)?;
    if tag != MAGIC {
        return Err(bad());
    }
    input.read_exact(&mut tag)?;
    let len = u32::from_le_bytes(tag) as usize;
    if !(1..=MAX_META).contains(&len) {
        return Err(bad());
    }
    input.read_exact(&mut tag)?;
    let payload = u32::from_le_bytes(tag) as usize;
    let mut json = vec![0; len];
    input.read_exact(&mut json)?;
    let msg: Message = serde_json::from_slice(&json).map_err(|_| bad())?;
    msg.check(payload)?;
    // Grow only as bytes arrive. A truncated packet should not cost a frame.
    let mut body = Vec::new();
    input.take(payload as u64).read_to_end(&mut body)?;
    if body.len() != payload {
        return Err(bad());
    }
    check_text(&msg, &body)?;
    Ok((msg, body))
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn bounded_surfaces_and_messages() {
        let mut s = Surface {
            id: 1,
            pointer: true,
            inert: false,
            shown: true,
            linear: [1., 0., 0., 1.],
            x: 0,
            y: 0,
            url: "https://child.example".into(),
            names_owner: true,
            foreign: false,
            post: None,
            name: Some("a \"b\"".into()),
            size: Size {
                width: 1024,
                height: 1024,
                scale: 1.,
            },
            sandbox: None,
            scrolls: true,
        };
        assert!(s.valid());
        assert!(
            Message::Surfaces(vec![s.clone(); MAX_SURFACES + 1])
                .check(0)
                .is_err()
        );
        assert!(
            Message::Surfaces(vec![s.clone(), s.clone()])
                .check(0)
                .is_err()
        );
        for command in [
            Message::SetFocus(Some(0)),
            Message::Mask(0),
            Message::Focused {
                id: Some(1),
                exit: true,
            },
        ] {
            assert!(command.check(0).is_err());
        }
        let open = |n| Message::Open {
            zoom: 1.,
            url: "https://owner.example/".into(),
            referrer: None,
            size: s.size,
            local: false,
            remote: false,
            container: Some(s.clone()),
            ancestors: vec!["https://top.example".into(); n],
            scripts: false,
            full: false,
            events: false,
            window: false,
        };
        assert!(open(MAX_ANCESTORS - 1).check(0).is_ok());
        assert!(open(MAX_ANCESTORS).check(0).is_err());
        s.size.width = 4096;
        assert!(s.valid());
        s.size.width += 1;
        assert!(!s.valid());
        // Without a place it has one pixel.
        (s.shown, s.size.width) = (false, 1);
        assert!(!s.valid());
        s.size.height = 1;
        assert!(s.valid());
        s.shown = true;
        s.linear = [1., 2., 2., 4.];
        assert!(!s.valid());
        s.linear = [f32::INFINITY, 0., 0., 1.];
        assert!(!s.valid());
        s.linear = [0., 1., -1., 0.];
        assert_eq!(s.local(-10., 12.), (12., 10.));
        s.x = i32::MIN;
        assert!(!s.valid());
        let exchange = Message::Exchange {
            id: 1,
            loaded: false,
        };
        assert!(exchange.check(MAX_MAIL_BYTES).is_ok());
        assert!(exchange.check(MAX_MAIL_BYTES + 1).is_err());
        for count in [0, 1, 2, MAX_MAIL] {
            let mail = vec![r#"{"root":"a\nb"}"#.to_owned(); count];
            assert_eq!(split_mail(&join_mail(&mail)).unwrap(), mail);
        }
        assert!(split_mail(&[b'\n'; MAX_MAIL]).is_err());
        assert!(split_mail(&[0xff]).is_err());
    }

    #[test]
    fn paint_observations_carry_no_bytes() {
        for message in [
            Message::QueryPaint,
            Message::ContentfulPaint(false),
            Message::ContentfulPaint(true),
        ] {
            let mut out = vec![];
            send(&mut out, &message, &[]).unwrap();
            assert_eq!(receive(out.as_slice()).unwrap(), (message.clone(), vec![]));
            assert!(send(Vec::new(), &message, &[0]).is_err());
        }
    }

    #[test]
    fn framing_round_trip_and_truncation() {
        let mut bytes = Vec::new();
        let m = Message::Frame(Size {
            width: 3,
            height: 2,
            scale: 1.,
        });
        send(&mut bytes, &m, &[1; 24]).unwrap();
        for n in 0..bytes.len() {
            assert!(receive(&bytes[..n]).is_err());
        }
        assert_eq!(receive(&bytes[..]).unwrap(), (m, vec![1; 24]));
        for i in [0, 3, 7, 11] {
            let mut broken = bytes.clone();
            broken[i] = 255;
            assert!(receive(&broken[..]).is_err())
        }
    }
    #[test]
    fn unexpected_bytes_and_hostile_dimensions() {
        let mut out = Vec::new();
        assert!(send(&mut out, &Message::Render, &[1]).is_err());
        for width in [0, 16385, u32::MAX] {
            assert!(
                Size {
                    width,
                    height: 12,
                    scale: 1.
                }
                .bytes()
                .is_err()
            );
        }
        assert!(
            Size {
                width: 16384,
                height: 16384,
                scale: 1.
            }
            .bytes()
            .is_err()
        );
        assert!(
            Size {
                width: 1,
                height: 1,
                scale: f32::NAN
            }
            .bytes()
            .is_err()
        );
        assert!(receive(&b"LD\0\x09\xff\xff\xff\xff"[..]).is_err());
    }
}

#[test]
fn find_queries_and_reports_have_bounds() {
    let set = |query| {
        Message::Find(Find::Set {
            query,
            case_sensitive: true,
            whole_word: false,
            ignore_accents: false,
        })
    };
    assert!(set("🍏".repeat(MAX_QUERY)).check(0).is_ok());
    assert!(set("x".repeat(MAX_QUERY + 1)).check(0).is_err());
    assert!(set("a\nb".into()).check(0).is_err());
    assert!(set("x".into()).check(1).is_err());
    let report = |active, total| Message::Update {
        history: Some((0, 1)),
        quiet: false,
        zoom: 1.,
        find: Some((active, total)),
        title: String::new(),
        events: String::new(),
        next_ms: None,
        pending: false,
        download: None,
        leave: None,
        url: "about:blank".into(),
    };
    for i in [0, 1001, u16::MAX] {
        assert!(Message::Find(Find::Select(i)).check(0).is_err());
    }
    for value in [
        "../file",
        "dir/file",
        r"dir\file",
        "",
        "a\nb",
        &"x".repeat(201),
    ] {
        let mut bad = report(0, 0);
        if let Message::Update { download, .. } = &mut bad {
            *download = Some(("https://a.test/".into(), value.into()));
        }
        assert!(bad.check(0).is_err());
    }
    let mut invalid = report(0, 0);
    if let Message::Update { history, .. } = &mut invalid {
        *history = Some((1, 1));
    }
    assert!(invalid.check(0).is_err());
    let command = Message::Traverse { forward: true };
    assert!(command.check(1).is_err());
    let mut bytes = vec![];
    send(&mut bytes, &command, &[]).unwrap();
    assert_eq!(receive(bytes.as_slice()).unwrap().0, command);
    assert!(report(0, 0).check(0).is_ok());
    assert!(report(1000, 1000).check(0).is_ok());
    for (active, total) in [(0, 1), (1, 0), (2, 1), (1, 1001)] {
        assert!(report(active, total).check(0).is_err());
    }
}

#[test]
fn font_lengths_are_validated_before_payload_allocation() {
    let mut pipe = vec![];
    let msg = Message::FontSet(vec![2, 1]);
    send(&mut pipe, &msg, b"abc").unwrap();
    assert_eq!(receive(pipe.as_slice()).unwrap(), (msg, b"abc".to_vec()));
    pipe[8..12].copy_from_slice(&u32::MAX.to_le_bytes());
    assert!(receive(pipe.as_slice()).is_err());
    for sizes in [
        vec![],
        vec![0, 3],
        vec![1; MAX_FONT_FILES + 1],
        vec![u32::MAX, 4],
    ] {
        assert!(Message::FontSet(sizes).check(3).is_err());
    }
    assert!(
        Message::FontSet(vec![MAX_FONT_SET as u32])
            .check(MAX_FONT_SET)
            .is_ok()
    );
    assert!(
        Message::FontSet(vec![MAX_FONT_SET as u32 + 1])
            .check(MAX_FONT_SET + 1)
            .is_err()
    );
    assert!(Message::FontsReceived.check(1).is_err());
}

#[test]
fn zoom_requires_a_bounded_finite_factor_and_no_payload() {
    for z in [0.25, 1., 1.1, 1.5, 5.] {
        let msg = Message::Zoom(z);
        let mut bytes = vec![];
        send(&mut bytes, &msg, &[]).unwrap();
        assert_eq!(receive(bytes.as_slice()).unwrap().0, msg);
        assert!(msg.check(1).is_err());
    }
    for z in [f32::NAN, f32::INFINITY, 0.249, 5.001, -1.] {
        assert!(Message::Zoom(z).check(0).is_err());
    }
    assert!(receive(&b"LD\0\x08\x06\0\0\0\0\0\0\0\"Tick\""[..]).is_err());
}
