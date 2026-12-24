//! Request and response types, the [`Fetcher`] trait and cancellation.

use std::fmt;
use std::io::Read;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::time::Instant;

use url::Url;

use crate::body::read_body;
use crate::origin::Origin;
use crate::policy::BlockReason;
use crate::referrer::ReferrerPolicy;

/// What a request is for. Policy (schemes, mixed content, size limits) depends on it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum Destination {
    /// A top-level navigation.
    Document,
    /// A `<link rel=stylesheet>`.
    Style,
    /// An `<img>`.
    Image,
    /// A web font (`@font-face` `src: url()`).
    Font,
    /// The document of an `<iframe>`: a nested navigation started by a page. Unlike a top-level
    /// [`Destination::Document`] it may be a `data:` URL, and it is restricted by the CSP
    /// `frame-src` directive and by mixed-content blocking.
    Frame,
    /// A `<script>`. Nothing is fetched for it yet: lodestone reports an inline script that the
    /// page's CSP blocked with this destination (and the page's URL).
    Script,
    /// An HTTP(S) request from page script, governed by CSP connect-src.
    Connect,
}

/// The Fetch request mode. It decides whether a cross-origin response may be used: see
/// [`crate::cors`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum RequestMode {
    /// Cross-origin responses are used without a CORS check (the default of a subresource).
    NoCors,
    /// A cross-origin response must pass the CORS check ([`crate::cors::cors_check`]), and the
    /// request carries `Origin`.
    Cors,
    /// A cross-origin request (or redirect) fails.
    SameOrigin,
    /// A navigation (the default of [`Destination::Document`]).
    Navigate,
    /// The opening handshake of a WebSocket connection ([`Fetcher::open_socket`]). There is no
    /// CORS check; the server decides by the `Origin` header.
    WebSocket,
}

/// The Fetch credentials mode: whether cookies are sent and stored.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum CredentialsMode {
    /// No cookies are sent and `Set-Cookie` is ignored.
    Omit,
    /// Cookies only for same-origin requests.
    SameOrigin,
    /// Cookies as the cookie jar's own (third-party) policy allows. The default, which is
    /// what requests did before request modes existed.
    Include,
}

/// The HTTP methods supported by the transport and redirect driver.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum Method {
    Get,
    Head,
    Post,
    Put,
    Patch,
    Delete,
    Options,
}

impl Method {
    /// The HTTP method token.
    pub fn as_str(self) -> &'static str {
        match self {
            Method::Get => "GET",
            Method::Head => "HEAD",
            Method::Post => "POST",
            Method::Put => "PUT",
            Method::Patch => "PATCH",
            Method::Delete => "DELETE",
            Method::Options => "OPTIONS",
        }
    }
}

/// How a request may use an HTTP cache (see [`crate::CachingFetcher`]); transports without a
/// cache ignore it. Request `Cache-Control` headers in [`FetchRequest::headers`] are honoured
/// as well.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum CacheMode {
    /// Serve a fresh stored response, validate a stale one.
    #[default]
    Default,
    /// Always validate with the origin before using a stored response (`Cache-Control:
    /// no-cache`). A reload uses this.
    NoCache,
    /// Ignore stored responses; the new response replaces them.
    Reload,
    /// Neither consult nor populate the HTTP cache. In particular a live
    /// response must reach an incremental consumer without cache buffering.
    NoStore,
}

/// A request handed to a [`Fetcher`]. Build it with [`FetchRequest::new`].
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct FetchRequest {
    pub url: Url,
    pub method: Method,
    pub destination: Destination,
    /// The origin that caused the request; `None` when the embedder started it.
    pub initiator: Option<Origin>,
    /// The URL of the top-level document the request belongs to.
    pub top_level_url: Option<Url>,
    /// The already-computed `Referer` value (see [`crate::referrer`]).
    pub referrer: Option<Url>,
    /// The Referrer Policy of the request: what the redirect driver applies to the referrer at
    /// every hop (default [`ReferrerPolicy::Default`]).
    pub referrer_policy: ReferrerPolicy,
    /// Extra headers (`Accept`, `User-Agent`).
    pub headers: Vec<(String, String)>,
    /// The request body (at most [`crate::limits::MAX_REQUEST_BODY_BYTES`]).
    pub body: Option<Vec<u8>>,
    /// The `Content-Type` of `body`.
    pub content_type: Option<String>,
    /// How an HTTP cache may be used (default [`CacheMode::Default`]).
    pub cache_mode: CacheMode,
    /// The request mode (default [`RequestMode::Navigate`] for a document, else
    /// [`RequestMode::NoCors`]).
    pub mode: RequestMode,
    /// The credentials mode (default [`CredentialsMode::Include`]).
    pub credentials: CredentialsMode,
    /// Fetch "tainted origin": a [`RequestMode::Cors`] request went through a cross-origin
    /// redirect away from a cross-origin URL; its `Origin` is `null` from then on. Set by the
    /// redirect driver.
    pub tainted_origin: bool,
    /// Fetch "response tainting is cors": a [`RequestMode::Cors`] request whose current URL is
    /// cross-origin (sticky across redirects). Such a request sends `Origin` and its response
    /// gets the CORS check. Set by the redirect driver.
    pub cors_tainting: bool,
    /// The `Cookie` header chosen by a host that keeps the jar in another process. The built-in
    /// transport sends it only when it has no jar of its own. The engine never sets it.
    pub cookie: Option<String>,
    /// The body is wanted as it arrives. A fetcher that waits for the end of a body before it
    /// answers (to store it, say) does not do so then, if it can.
    pub progressive: bool,
}

/// The `Sec-Fetch-Dest` of `req`: that a document is for a frame, which some servers give only to
/// one. Nothing else says what it is for. As Fetch Metadata has it, only a potentially trustworthy
/// URL is told.
pub(crate) fn fetch_dest(req: &FetchRequest) -> Option<&'static str> {
    (req.destination == Destination::Frame && crate::policy::is_potentially_trustworthy(&req.url))
        .then_some("iframe")
}

impl FetchRequest {
    /// A `GET` for `url` with no initiator, referrer or headers.
    pub fn new(url: Url, destination: Destination) -> FetchRequest {
        FetchRequest {
            url,
            method: Method::Get,
            destination,
            initiator: None,
            top_level_url: None,
            referrer: None,
            referrer_policy: ReferrerPolicy::Default,
            headers: Vec::new(),
            body: None,
            content_type: None,
            cache_mode: CacheMode::Default,
            mode: if destination == Destination::Document {
                RequestMode::Navigate
            } else {
                RequestMode::NoCors
            },
            credentials: CredentialsMode::Include,
            tainted_origin: false,
            cors_tainting: false,
            cookie: None,
            progressive: false,
        }
    }

    /// A CORS-mode request (Fetch `cors`) with `credentials`: what `crossorigin` attributes and
    /// `@font-face` use. Set `initiator` too: the request origin comes from it.
    pub fn with_cors(mut self, credentials: CredentialsMode) -> FetchRequest {
        self.mode = RequestMode::Cors;
        self.credentials = credentials;
        self
    }

    /// The `Origin` header value to send, if any (Fetch "append a request `Origin` header"): a
    /// request with cors tainting sends the serialized initiator, `null` when the origin is
    /// opaque, missing or tainted. Non-GET/HEAD methods with an initiator send it too.
    pub fn origin_header(&self) -> Option<String> {
        if !(self.cors_tainting
            || !matches!(self.method, Method::Get | Method::Head) && self.initiator.is_some())
        {
            return None;
        }
        Some(match &self.initiator {
            Some(o) if !self.tainted_origin => o.ascii_serialization(),
            _ => "null".to_owned(),
        })
    }

    /// Whether cookies may be sent and stored (Fetch "include credentials"): always for
    /// [`CredentialsMode::Include`], never for `Omit`, and for `SameOrigin` only when the
    /// request has an initiator, its URL has the initiator's origin and no cross-origin hop
    /// happened ([`FetchRequest::cors_tainting`]). The cookie jar's own site policy applies on top.
    pub fn include_credentials(&self) -> bool {
        match self.credentials {
            CredentialsMode::Include => true,
            CredentialsMode::Omit => false,
            CredentialsMode::SameOrigin => {
                !self.cors_tainting
                    && self
                        .initiator
                        .as_ref()
                        .is_some_and(|i| *i == Origin::of(&self.url))
            }
        }
    }

    /// A `POST` for `url` with `body` of type `content_type` (otherwise like [`FetchRequest::new`]).
    pub fn post(
        url: Url,
        destination: Destination,
        body: Vec<u8>,
        content_type: &str,
    ) -> FetchRequest {
        FetchRequest {
            method: Method::Post,
            body: Some(body),
            content_type: Some(content_type.to_owned()),
            ..FetchRequest::new(url, destination)
        }
    }
}

/// A response. Redirects (3xx) are returned as they are: the engine follows them.
#[non_exhaustive]
pub struct FetchResponse {
    pub status: u16,
    pub headers: Vec<(String, String)>,
    pub body: Box<dyn Read + Send>,
    /// How the response arrived, for Resource Timing ([`Transfer::default`] from
    /// [`FetchResponse::new`]: from the network, no content decoding by the transport).
    pub transfer: Transfer,
}

/// Where a response came from (Fetch "cache state").
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum CacheState {
    /// Received from the network.
    #[default]
    Network,
    /// Served from a stored response without contacting the server (Fetch `local`).
    Local,
    /// A stored response after a `304` from the server (Fetch `validated`).
    Validated,
}

/// What a transport reports about the bytes of a response, for Resource Timing.
#[derive(Clone, Debug, Default)]
#[non_exhaustive]
pub struct Transfer {
    /// Body bytes as received, before content decoding, counted while the body is read. A
    /// transport that removes content codings sets it; `None` means the body read is the body
    /// received, so the encoded size equals the decoded size.
    pub encoded: Option<Arc<AtomicU64>>,
    /// Whether a cache served the response.
    pub cache: CacheState,
}

impl Transfer {
    /// A counter for [`Transfer::encoded`] and a reader that adds what it reads to it.
    pub fn counting<R: Read + Send + 'static>(inner: R) -> (Transfer, Box<dyn Read + Send>) {
        let count = Arc::new(AtomicU64::new(0));
        let reader = CountingReader {
            inner,
            count: Arc::clone(&count),
        };
        (
            Transfer {
                encoded: Some(count),
                cache: CacheState::Network,
            },
            Box::new(reader),
        )
    }

    /// The encoded bytes counted so far, if the transport counts them.
    pub fn encoded_bytes(&self) -> Option<u64> {
        self.encoded.as_ref().map(|c| c.load(Ordering::Acquire))
    }
}

struct CountingReader<R> {
    inner: R,
    count: Arc<AtomicU64>,
}

impl<R: Read> Read for CountingReader<R> {
    fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        let n = self.inner.read(buf)?;
        self.count.fetch_add(n as u64, Ordering::AcqRel);
        Ok(n)
    }
}

impl FetchResponse {
    pub fn new(status: u16, headers: Vec<(String, String)>, body: Box<dyn Read + Send>) -> Self {
        FetchResponse {
            status,
            headers,
            body,
            transfer: Transfer::default(),
        }
    }

    /// The same response with `transfer` (see [`FetchResponse::transfer`]).
    pub fn with_transfer(mut self, transfer: Transfer) -> Self {
        self.transfer = transfer;
        self
    }

    /// The first header called `name` (ASCII case-insensitive).
    pub fn header(&self, name: &str) -> Option<&str> {
        self.headers
            .iter()
            .find(|(n, _)| n.eq_ignore_ascii_case(name))
            .map(|(_, v)| v.as_str())
    }

    /// Reads the whole body under `limit`, a deadline and a cancel token. A `Content-Length`
    /// larger than `limit` fails at once without reading. See [`read_body`].
    pub fn read_limited(
        &mut self,
        limit: u64,
        deadline: Instant,
        cancel: &CancelToken,
    ) -> Result<Vec<u8>, FetchError> {
        self.check_length(limit)?;
        read_body(&mut self.body, limit, deadline, cancel)
    }

    pub(crate) fn check_length(&self, limit: u64) -> Result<(), FetchError> {
        if let Some(len) = self
            .header("content-length")
            .and_then(|v| v.trim().parse::<u64>().ok())
            && len > limit
        {
            return Err(FetchError::TooLarge { limit });
        }
        Ok(())
    }
}

impl fmt::Debug for FetchResponse {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("FetchResponse")
            .field("status", &self.status)
            .field("headers", &self.headers)
            .finish_non_exhaustive()
    }
}

/// Why a fetch failed.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum FetchError {
    /// URL policy refused the request.
    Blocked(BlockReason),
    Cancelled,
    TimedOut,
    /// The body is larger than `limit` bytes.
    TooLarge {
        limit: u64,
    },
    /// A transport failure (DNS, connection, TLS, protocol).
    Network(String),
    /// More than the allowed number of redirect hops ([`crate::limits::MAX_REDIRECTS`]).
    TooManyRedirects,
    /// A redirect response with a missing, empty or unparsable `Location`.
    BadRedirect(String),
    /// A local I/O failure.
    Io(String),
    /// The request mode refused the load: a failed CORS check, a cross-origin request in
    /// `same-origin` mode, or credentials in a CORS redirect.
    Cors(crate::cors::CorsError),
}

impl fmt::Display for FetchError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            FetchError::Blocked(r) => write!(f, "blocked: {r}"),
            FetchError::Cancelled => f.write_str("cancelled"),
            FetchError::TimedOut => f.write_str("timed out"),
            FetchError::TooLarge { limit } => write!(f, "body larger than {limit} bytes"),
            FetchError::Network(e) => write!(f, "network error: {e}"),
            FetchError::TooManyRedirects => f.write_str("too many redirects"),
            FetchError::BadRedirect(e) => write!(f, "bad redirect: {e}"),
            FetchError::Io(e) => write!(f, "I/O error: {e}"),
            FetchError::Cors(e) => write!(f, "CORS: {e}"),
        }
    }
}

impl std::error::Error for FetchError {}

/// A cloneable cancellation flag. Cancelling is sticky and visible to all clones.
#[derive(Clone, Debug, Default)]
pub struct CancelToken(Arc<AtomicBool>);

impl CancelToken {
    pub fn new() -> CancelToken {
        CancelToken::default()
    }

    pub fn cancel(&self) {
        self.0.store(true, Ordering::Release);
    }

    pub fn is_cancelled(&self) -> bool {
        self.0.load(Ordering::Acquire)
    }
}

/// Transport, supplied by the embedder: one fetcher is one network context.
///
/// The engine runs URL policy before calling it and follows redirects itself, so an
/// implementation never needs to enforce the policy again. It is called from worker threads.
pub trait Fetcher: Send + Sync {
    /// The jar this transport uses for HTTP requests and responses, if enabled.
    /// The active document sees only its script-visible subset.
    fn cookie_jar(&self) -> Option<&crate::CookieJar> {
        None
    }

    /// The script-visible cookies, if cookies are enabled: those of [`Fetcher::cookie_jar`], or
    /// of a jar in another process.
    fn document_cookies(&self) -> Option<Arc<dyn crate::cookies::DocumentCookies>> {
        self.cookie_jar()
            .map(|jar| Arc::new(jar.clone()) as Arc<dyn crate::cookies::DocumentCookies>)
    }

    /// Whether this transport itself makes the CORS preflight of a request that needs one, and
    /// sends nothing else before the server has agreed: one whose network is in another process,
    /// which must not take this one's word for it. [`crate::preflight::Preflight`] then makes
    /// none.
    fn asks_first(&self) -> bool {
        false
    }

    /// Whether a response that may be stored is kept, for the next request of the same resource:
    /// fetching one ahead then saves time and not doubles it.
    fn keeps_responses(&self) -> bool {
        false
    }

    /// Opens the WebSocket connection that `req` asks for: a `GET` with the `http(s)` form of
    /// its URL ([`crate::websocket::request_url`]), which has passed URL policy. Everything it
    /// does and how it ends goes to `sink`. `None` when the transport has no WebSockets (the
    /// default) or cannot start one.
    fn open_socket(
        &self,
        _req: &FetchRequest,
        _protocols: &[String],
        _sink: crate::websocket::SocketSink,
    ) -> Option<Box<dyn crate::websocket::Socket>> {
        None
    }

    /// Performs one request. Must not follow redirects: 3xx responses go back to the engine.
    /// Should return [`FetchError::Cancelled`] soon after `cancel` is set.
    fn fetch(&self, req: &FetchRequest, cancel: &CancelToken) -> Result<FetchResponse, FetchError>;
}
