//! `HttpFetcher`: the built-in [`Fetcher`] (cargo feature `http-client`, M3.4).
//!
//! - Transport: ureq 3, HTTP/1.1 only, no cache, no proxy (the embedder that needs them supplies
//!   its own [`Fetcher`]; environment proxies are deliberately ignored).
//! - Cookies are off unless a [`CookieJar`] is attached ([`HttpFetcher::with_cookie_jar`]). With
//!   a jar, every request (redirect hops included, the engine's redirect driver calls `fetch` per
//!   hop) gets a `Cookie` header and every response's `Set-Cookie` headers are stored, under the
//!   "third-party cookies blocked" policy of [`site_context`]: a request that is not same-site
//!   with the top-level document neither sends nor stores cookies. A caller-supplied `Cookie`
//!   header is always ignored.
//! - TLS: rustls 0.23 with the `ring` provider (no aws-lc-rs) and `rustls-platform-verifier`
//!   for certificates (the operating system's trust store; no bundled `webpki-roots`). There
//!   is no API to turn verification off or to add roots, and none is planned (decision N3).
//! - Redirects are off in ureq: 3xx responses go back to the engine's redirect driver, which
//!   re-runs URL policy per hop.
//! - Timeouts: connect 30 s, read 30 s, total 120 s ([`crate::limits`]).
//! - `Content-Encoding` `gzip`, `deflate` and `br` is decoded while streaming. The decoded
//!   bytes are what the caller's body limit counts, so a compression bomb stops at the limit.
//!   `Content-Encoding` and `Content-Length` are removed from the returned headers once the
//!   body is decoded. Unknown encodings are an error rather than undecoded bytes.
//! - `POST`, `PUT`, `PATCH` and `DELETE` send `FetchRequest::body` with its `Content-Type` and an `Origin`
//!   header from the initiator; a cross-origin `cors`-mode `GET` sends `Origin` too
//!   ([`FetchRequest::origin_header`]); credentials mode `omit` sends and stores no cookies; the body is capped at [`crate::limits::MAX_REQUEST_BODY_BYTES`].
//! - Request headers come from [`FetchRequest::headers`] (`Accept`, `User-Agent`) plus
//!   `Referer` (and `Cookie` from the jar, if one is attached); hop-by-hop, framing and credential
//!   headers are ignored, and URL credentials
//!   are never sent.

use std::io::{self, Cursor, Read};
use std::sync::Arc;
use std::time::Duration;

use ureq::config::Config;
use ureq::tls::{RootCerts, TlsConfig, TlsProvider};
use ureq::unversioned::resolver::DefaultResolver;
use ureq::unversioned::transport::DefaultConnector;
use ureq::{Agent, Error as UreqError, RequestBuilder};

use crate::cookies::{CookieJar, SiteContext, site_context};
use crate::limits::{CONNECT_TIMEOUT, MAX_REQUEST_BODY_BYTES, READ_TIMEOUT, TOTAL_TIMEOUT};
use crate::names::{Lookup, Names};
use crate::reach::Reach;
use crate::request::{CancelToken, FetchError, FetchRequest, FetchResponse, Fetcher, Method};
use crate::socket::Opening;
use crate::websocket::{Socket, SocketSink, valid_protocols};
use crate::{AddressSpace, Origin, Url};

/// Value of `Accept-Encoding`: what [`decode_body`] can decode.
const ACCEPT_ENCODING: &str = "gzip, deflate, br";
/// Most `Content-Encoding` layers decoded (a hostile server could stack thousands).
const MAX_ENCODING_LAYERS: usize = 4;
/// Brotli decoder input buffer, bytes.
const BROTLI_BUFFER: usize = 8 * 1024;
use crate::DEFAULT_USER_AGENT;
use crate::request::fetch_dest;

/// Request headers the caller may not set: framing, connection management, content coding
/// (set here) and what the engine decides itself (cookies, `Referer`, `Origin`). `Authorization` is
/// sent as given: only a page's own script sets it, and the redirect driver and the preflight keep
/// it from other origins that did not ask for it.
const IGNORED_HEADERS: &[&str] = &[
    "host",
    "connection",
    "content-length",
    "transfer-encoding",
    "upgrade",
    "te",
    "trailer",
    "keep-alive",
    "accept-encoding",
    "cookie",
    "proxy-authorization",
    "sec-fetch-dest",
    "referer",
    "origin",
    "content-type",
];

/// The built-in ureq [`Fetcher`]. Cloning shares the connection pool.
#[derive(Clone)]
pub struct HttpFetcher {
    agent: Agent,
    /// The names its agent has looked up.
    names: Names,
    jar: Option<CookieJar>,
    /// The addresses it connects to.
    reach: Reach,
}

impl std::fmt::Debug for HttpFetcher {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("HttpFetcher").finish_non_exhaustive()
    }
}

impl Default for HttpFetcher {
    fn default() -> Self {
        HttpFetcher::new()
    }
}

impl HttpFetcher {
    pub fn new() -> HttpFetcher {
        HttpFetcher::build(Reach::default(), TOTAL_TIMEOUT)
    }

    /// A fetcher for a page's requests to other origins: it connects only to addresses that
    /// `space` reaches, and gives each request `timeout` with its body.
    pub fn within(space: AddressSpace, timeout: Duration) -> HttpFetcher {
        HttpFetcher::build(Reach::within(space), timeout)
    }

    /// A fetcher for the requests of a page to its own origin, and to nothing else. It connects
    /// to the addresses that `space` reaches (all when `None`), and once the host was found on
    /// the public web never to a private or loopback address, nor from the private network to
    /// this machine: a name that gets another address must not make a page same-origin with a
    /// local service (DNS rebinding).
    pub fn for_origin(space: Option<AddressSpace>, timeout: Duration) -> HttpFetcher {
        HttpFetcher::build(Reach::pinned(space), timeout)
    }

    fn build(reach: Reach, timeout: Duration) -> HttpFetcher {
        let names = Names::default();
        let lookup = Lookup {
            names: names.clone(),
            reach: reach.clone(),
            inner: DefaultResolver::default(),
        };
        HttpFetcher {
            agent: Agent::with_parts(
                HttpFetcher::config(timeout),
                DefaultConnector::default(),
                lookup,
            ),
            names,
            jar: None,
            reach,
        }
    }

    fn config(total: Duration) -> Config {
        // Deprecated only because ring has no post-quantum key exchange; we chose ring over
        // aws-lc-rs (D10), and classical key exchange is what servers still negotiate.
        #[allow(deprecated)]
        let provider = Arc::new(rustls::crypto::ring::default_provider());
        let tls = TlsConfig::builder()
            .provider(TlsProvider::Rustls)
            .root_certs(RootCerts::PlatformVerifier)
            .unversioned_rustls_crypto_provider(provider)
            .build();
        Agent::config_builder()
            .tls_config(tls)
            .http_status_as_error(false)
            .max_redirects(0)
            .proxy(None)
            .user_agent(DEFAULT_USER_AGENT)
            // As many as fetch from one host at a time: with fewer (the default is 3) a page of
            // hundreds of small scripts makes a new TLS connection for every fourth of them.
            .max_idle_connections(32)
            .max_idle_connections_per_host(8)
            .timeout_connect(Some(CONNECT_TIMEOUT.min(total)))
            .timeout_per_read(Some(READ_TIMEOUT.min(total)))
            .timeout_global(Some(total))
            .build()
    }

    /// Enables cookies with `jar` (opt-in; the default is no cookies). The jar is shared with
    /// every clone of this fetcher and with every other holder of the same [`CookieJar`].
    pub fn with_cookie_jar(mut self, jar: CookieJar) -> HttpFetcher {
        self.jar = Some(jar);
        self
    }

    /// The attached cookie jar, if any.
    pub fn cookie_jar(&self) -> Option<&CookieJar> {
        self.jar.as_ref()
    }
}

/// Adds the caller's headers (minus [`IGNORED_HEADERS`]), `Accept-Encoding` and `Referer`.
fn with_headers<B>(mut builder: RequestBuilder<B>, req: &FetchRequest) -> RequestBuilder<B> {
    for (name, value) in &req.headers {
        if !IGNORED_HEADERS.iter().any(|h| name.eq_ignore_ascii_case(h)) {
            builder = builder.header(name.as_str(), value.as_str());
        }
    }
    builder = builder.header("Accept-Encoding", ACCEPT_ENCODING);
    if let Some(referrer) = &req.referrer {
        builder = builder.header("Referer", referrer.as_str());
    }
    if let Some(dest) = fetch_dest(req) {
        builder = builder.header("Sec-Fetch-Dest", dest);
    }
    builder
}

fn map_error(e: UreqError) -> FetchError {
    match e {
        UreqError::Timeout(_) => FetchError::TimedOut,
        other => FetchError::Network(other.to_string()),
    }
}

impl Fetcher for HttpFetcher {
    fn cookie_jar(&self) -> Option<&CookieJar> {
        self.jar.as_ref()
    }

    /// The page's address space applies here even where it does not to [`HttpFetcher::new`]'s
    /// other requests: CORS keeps a page from reading what a server on this machine or its
    /// network answers, but nothing of the kind protects one that speaks WebSocket. Only the
    /// page's own origin is left out.
    fn open_socket(
        &self,
        req: &FetchRequest,
        protocols: &[String],
        sink: SocketSink,
    ) -> Option<Box<dyn Socket>> {
        if !matches!(req.url.scheme(), "http" | "https") || !valid_protocols(protocols) {
            return None;
        }
        let initiator = req.initiator.as_ref()?;
        let mut reach = self.reach.clone();
        if !initiator.same_origin(&Origin::of(&req.url)) {
            let page = Url::parse(&initiator.ascii_serialization()).ok()?;
            for page in [Some(&page), req.top_level_url.as_ref()]
                .into_iter()
                .flatten()
            {
                reach = reach.elsewhere(AddressSpace::of_page(page));
            }
        }
        let context = site_context(req);
        let jar = self.jar.clone().filter(|_| req.include_credentials());
        let cookie = match &self.jar {
            Some(_) => (jar.as_ref()).and_then(|jar| jar.cookie_header(&req.url, context)),
            None => req.cookie.clone(),
        };
        let url = req.url.clone();
        let has_jar = self.jar.is_some();
        let opening = Opening {
            url: req.url.clone(),
            origin: initiator.ascii_serialization(),
            protocols: protocols.to_vec(),
            cookie,
            reach,
            store: Box::new(move |cookies| {
                if let Some(jar) = &jar
                    && context != SiteContext::CrossSite
                {
                    jar.store_response(&url, &cookies);
                }
                if has_jar { vec![] } else { cookies }
            }),
        };
        crate::socket::open(opening, None, sink)
    }

    fn fetch(&self, req: &FetchRequest, cancel: &CancelToken) -> Result<FetchResponse, FetchError> {
        if cancel.is_cancelled() {
            return Err(FetchError::Cancelled);
        }
        if !matches!(req.url.scheme(), "http" | "https") {
            return Err(FetchError::Network(format!(
                "unsupported scheme {}",
                req.url.scheme()
            )));
        }
        // The fragment is never sent; credentials in the URL are never used.
        let mut url = req.url.clone();
        url.set_fragment(None);
        let _ = url.set_username("");
        let _ = url.set_password(None);

        // Cookies from the jar (if one is attached) under the third-party policy; a
        // caller-supplied `Cookie` header is in `IGNORED_HEADERS`.
        // The credentials mode comes first: `omit` sends and stores no cookies.
        let jar_ctx = self
            .jar
            .as_ref()
            .filter(|_| req.include_credentials())
            .map(|jar| (jar, site_context(req)));
        let cookie = jar_ctx
            .as_ref()
            .and_then(|(jar, ctx)| jar.cookie_header(&url, *ctx))
            .or_else(|| req.cookie.clone().filter(|_| self.jar.is_none()));
        let response = match req.method {
            Method::Post | Method::Put | Method::Patch | Method::Delete => {
                let body = req.body.as_deref().unwrap_or_default();
                if body.len() > MAX_REQUEST_BODY_BYTES {
                    return Err(FetchError::TooLarge {
                        limit: MAX_REQUEST_BODY_BYTES as u64,
                    });
                }
                let uri = url.as_str();
                let request = match req.method {
                    Method::Put => self.agent.put(uri),
                    Method::Patch => self.agent.patch(uri),
                    Method::Delete => self.agent.delete(uri).force_send_body(),
                    _ => self.agent.post(uri),
                };
                let mut builder = with_headers(request, req);
                if let Some(cookie) = &cookie {
                    builder = builder.header("Cookie", cookie.as_str());
                }
                if let Some(ct) = &req.content_type {
                    builder = builder.header("Content-Type", ct.as_str());
                }
                if let Some(origin) = req.origin_header() {
                    // A request with a body carries Origin.
                    builder = builder.header("Origin", origin);
                }
                builder.send(body)
            }
            _ => {
                let uri = url.as_str();
                let request = match req.method {
                    Method::Head => self.agent.head(uri),
                    Method::Options => self.agent.options(uri),
                    _ => self.agent.get(uri),
                };
                let mut builder = with_headers(request, req);
                if let Some(ct) = &req.content_type {
                    builder = builder.header("Content-Type", ct.as_str());
                }
                if let Some(cookie) = &cookie {
                    builder = builder.header("Cookie", cookie.as_str());
                }
                if let Some(origin) = req.origin_header() {
                    // A cross-origin `cors`-mode request (see `crate::cors`).
                    builder = builder.header("Origin", origin);
                }
                builder.call()
            }
        };
        let response = response.map_err(|e| {
            self.names.forget(&url);
            map_error(e)
        })?;
        if cancel.is_cancelled() {
            return Err(FetchError::Cancelled);
        }

        let status = response.status().as_u16();
        let mut headers: Vec<(String, String)> = response
            .headers()
            .iter()
            .map(|(n, v)| {
                (
                    n.as_str().to_string(),
                    String::from_utf8_lossy(v.as_bytes()).into_owned(),
                )
            })
            .collect();
        if let Some((jar, ctx)) = &jar_ctx
            && *ctx != SiteContext::CrossSite
        {
            let set: Vec<&str> = headers
                .iter()
                .filter(|(n, _)| n.eq_ignore_ascii_case("set-cookie"))
                .map(|(_, v)| v.as_str())
                .collect();
            jar.store_response(&url, &set);
        }
        let encodings = content_encodings(&headers)?;
        // Resource Timing's encoded body size: the bytes before content decoding.
        let (transfer, raw) = crate::Transfer::counting(CancelReader {
            inner: response.into_body().into_reader(),
            cancel: cancel.clone(),
        });
        let body: Box<dyn Read + Send> = if encodings.is_empty() {
            raw
        } else {
            headers.retain(|(n, _)| {
                !n.eq_ignore_ascii_case("content-encoding")
                    && !n.eq_ignore_ascii_case("content-length")
            });
            decode_body(raw, &encodings)
        };
        Ok(FetchResponse::new(status, headers, body).with_transfer(transfer))
    }
}

/// A body reader that stops once the fetch is cancelled.
struct CancelReader<R> {
    inner: R,
    cancel: CancelToken,
}

impl<R: Read> Read for CancelReader<R> {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        if self.cancel.is_cancelled() {
            return Err(io::Error::other("cancelled"));
        }
        self.inner.read(buf)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Encoding {
    Gzip,
    Deflate,
    Brotli,
}

/// The codings to undo, in the order of the header (the order they were applied). `identity`
/// is skipped; anything unknown or more than [`MAX_ENCODING_LAYERS`] layers is an error.
fn content_encodings(headers: &[(String, String)]) -> Result<Vec<Encoding>, FetchError> {
    let mut out = Vec::new();
    for (_, value) in headers
        .iter()
        .filter(|(n, _)| n.eq_ignore_ascii_case("content-encoding"))
    {
        for token in value.split(',') {
            match token.trim().to_ascii_lowercase().as_str() {
                "" | "identity" => {}
                "gzip" | "x-gzip" => out.push(Encoding::Gzip),
                "deflate" => out.push(Encoding::Deflate),
                "br" => out.push(Encoding::Brotli),
                other => {
                    return Err(FetchError::Network(format!(
                        "unsupported content-encoding {other:?}"
                    )));
                }
            }
        }
    }
    if out.len() > MAX_ENCODING_LAYERS {
        return Err(FetchError::Network(
            "too many content-encoding layers".into(),
        ));
    }
    Ok(out)
}

/// Wraps `body` in decoders, the last-applied coding outermost-first undone.
fn decode_body(body: Box<dyn Read + Send>, encodings: &[Encoding]) -> Box<dyn Read + Send> {
    let mut reader = body;
    for enc in encodings.iter().rev() {
        reader = match enc {
            Encoding::Gzip => Box::new(flate2::read::MultiGzDecoder::new(reader)),
            Encoding::Deflate => Box::new(DeflateReader::new(reader)),
            Encoding::Brotli => Box::new(brotli_decompressor::Decompressor::new(
                reader,
                BROTLI_BUFFER,
            )),
        };
    }
    reader
}

/// HTTP `deflate` is the zlib format (RFC 1950), but some servers send raw deflate (RFC 1951).
/// The first two bytes tell them apart on the first read.
struct DeflateReader {
    state: DeflateState,
}

enum DeflateState {
    Undecided(Box<dyn Read + Send>),
    Zlib(flate2::read::ZlibDecoder<Box<dyn Read + Send>>),
    Raw(flate2::read::DeflateDecoder<Box<dyn Read + Send>>),
    Failed,
}

impl DeflateReader {
    fn new(inner: Box<dyn Read + Send>) -> DeflateReader {
        DeflateReader {
            state: DeflateState::Undecided(inner),
        }
    }
}

fn is_zlib_header(head: &[u8]) -> bool {
    head.len() == 2
        && head[0] & 0x0f == 8
        && head[0] >> 4 <= 7
        && (u16::from(head[0]) << 8 | u16::from(head[1])) % 31 == 0
}

impl Read for DeflateReader {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        if let DeflateState::Undecided(_) = self.state {
            let DeflateState::Undecided(mut inner) =
                std::mem::replace(&mut self.state, DeflateState::Failed)
            else {
                unreachable!("checked above");
            };
            let mut head = Vec::with_capacity(2);
            (&mut inner).take(2).read_to_end(&mut head)?;
            let zlib = is_zlib_header(&head);
            let chained: Box<dyn Read + Send> = Box::new(Cursor::new(head).chain(inner));
            self.state = if zlib {
                DeflateState::Zlib(flate2::read::ZlibDecoder::new(chained))
            } else {
                DeflateState::Raw(flate2::read::DeflateDecoder::new(chained))
            };
        }
        match &mut self.state {
            DeflateState::Zlib(d) => d.read(buf),
            DeflateState::Raw(d) => d.read(buf),
            _ => Err(io::Error::other("deflate stream failed")),
        }
    }
}
