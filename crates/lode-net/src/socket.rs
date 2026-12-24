//! The WebSocket client of [`HttpFetcher`](crate::HttpFetcher): TCP, TLS and the opening
//! handshake on one thread, which then reads frames, and a second thread that writes them. The
//! reader never writes and the writer never reads, so neither side can hold up the other.
use std::collections::VecDeque;
use std::io::{self, ErrorKind, Read, Write};
use std::net::{Shutdown, SocketAddr, TcpStream, ToSocketAddrs};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, OnceLock};
use std::time::{Duration, Instant};

use base64::Engine as _;
use rustls::{ClientConfig, ClientConnection, pki_types::ServerName};
use url::{Host, Url};

use crate::limits::CONNECT_TIMEOUT;
use crate::reach::Reach;
use crate::websocket::{
    Accepted, Decoder, Frame, MAX_HANDSHAKE_BYTES, Socket, SocketEvent, SocketMessage, SocketSink,
    WINDOW_BYTES, check_answer, encode_close, encode_message, encode_pong, request_head,
};

/// How long the server may take for its side of the closing handshake.
const CLOSE_TIMEOUT: Duration = Duration::from_secs(10);
/// How long it may keep the connection once both have closed.
const LINGER: Duration = Duration::from_secs(2);
/// How long a page that is gone still tries to say so.
const FAREWELL: Duration = Duration::from_millis(500);
const CHUNK: usize = 16 * 1024;
/// RFC 6455, section 1.3.
const GUID: &str = "258EAFA5-E914-47DA-95CA-C5AB0DC85B11";

/// Everything the opening handshake needs.
pub(crate) struct Opening {
    /// The `http(s)` form.
    pub url: Url,
    pub origin: String,
    pub protocols: Vec<String>,
    pub cookie: Option<String>,
    /// The addresses it may connect to.
    pub reach: Reach,
    /// Stores the cookies of the answer and gives back those the caller must handle.
    pub store: Box<dyn Fn(Vec<String>) -> Vec<String> + Send>,
}

enum Out {
    Message(SocketMessage),
    Pong(Vec<u8>),
    Close(Option<(u16, String)>),
}

#[derive(Default)]
struct State {
    queue: VecDeque<Out>,
    /// The handshake is done and the writer runs.
    open: bool,
    /// TLS has something to send of its own.
    flush: bool,
    /// The writer is in a write that may block.
    writing: bool,
    /// Nothing more is queued once a close frame is.
    closing: bool,
    /// When the connection is cut whatever the server does.
    deadline: Option<Instant>,
    /// What the page has not taken yet.
    unread: usize,
    /// The page dropped it: no more events.
    gone: bool,
    /// The connection is over.
    dead: bool,
    /// To interrupt a read or write.
    tcp: Option<TcpStream>,
}

impl State {
    fn cut(&mut self) {
        self.dead = true;
        if let Some(tcp) = &self.tcp {
            let _ = tcp.shutdown(Shutdown::Both);
        }
    }

    fn close(&mut self, code: Option<(u16, String)>, within: Duration) {
        if !self.closing {
            self.closing = true;
            self.queue.push_back(Out::Close(code));
        }
        let at = Instant::now() + within;
        self.deadline = Some(self.deadline.map_or(at, |d| d.min(at)));
    }
}

#[derive(Default)]
struct Shared {
    state: Mutex<State>,
    changed: Condvar,
}

impl Shared {
    fn lock(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(|e| e.into_inner())
    }
}

/// The page's end.
struct Handle(Arc<Shared>);

impl Socket for Handle {
    fn send(&self, message: SocketMessage) {
        let mut state = self.0.lock();
        if state.open && !state.closing && !state.dead {
            state.queue.push_back(Out::Message(message));
            self.0.changed.notify_all();
        }
    }

    fn close(&self, code: Option<(u16, String)>) {
        let mut state = self.0.lock();
        if state.open {
            // What is queued goes first, however long it takes: the writer starts the clock.
            if !state.closing {
                state.closing = true;
                state.queue.push_back(Out::Close(code));
            }
        } else {
            state.cut();
        }
        self.0.changed.notify_all();
    }

    fn taken(&self, cost: usize) {
        let mut state = self.0.lock();
        state.unread = state.unread.saturating_sub(cost);
        self.0.changed.notify_all();
    }
}

impl Drop for Handle {
    fn drop(&mut self) {
        let mut state = self.0.lock();
        state.gone = true;
        if state.open && !state.writing {
            state.queue.retain(|out| matches!(out, Out::Close(_)));
            state.close(Some((1001, String::new())), FAREWELL);
        } else {
            state.cut();
        }
        self.0.changed.notify_all();
    }
}

struct Wire {
    tcp: TcpStream,
    tls: Option<Mutex<ClientConnection>>,
}

impl Wire {
    fn lock(tls: &Mutex<ClientConnection>) -> MutexGuard<'_, ClientConnection> {
        tls.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// Writes `bytes` and what TLS has to say. Only the writer thread calls it, so the records
    /// stay in order; the lock is not held while the network is slow.
    fn write(&self, bytes: &[u8]) -> io::Result<()> {
        let Some(tls) = &self.tls else {
            return (&self.tcp).write_all(bytes);
        };
        let mut chunks = bytes.chunks(CHUNK);
        loop {
            let chunk = chunks.next();
            let mut records = Vec::new();
            {
                let mut tls = Wire::lock(tls);
                if let Some(chunk) = chunk {
                    tls.writer().write_all(chunk)?;
                }
                while tls.wants_write() {
                    tls.write_tls(&mut records)?;
                }
            }
            (&self.tcp).write_all(&records)?;
            if chunk.is_none() {
                return Ok(());
            }
        }
    }

    /// Appends what one read gives to `plain`: `false` at the end. The second value says that
    /// TLS wants to write.
    fn read(&self, buffer: &mut [u8], plain: &mut Vec<u8>) -> io::Result<(bool, bool)> {
        let n = loop {
            match (&self.tcp).read(buffer) {
                Err(e) if e.kind() == ErrorKind::Interrupted => {}
                read => break read?,
            }
        };
        let Some(tls) = &self.tls else {
            plain.extend_from_slice(&buffer[..n]);
            return Ok((n != 0, false));
        };
        let mut tls = Wire::lock(tls);
        let mut records = &buffer[..n];
        let mut open = n != 0;
        while !records.is_empty() {
            tls.read_tls(&mut records)?;
            let state = tls.process_new_packets().map_err(io::Error::other)?;
            open &= !state.peer_has_closed();
            drain(&mut tls, plain)?;
        }
        Ok((open, tls.wants_write()))
    }
}

/// Takes the decrypted bytes out of `tls`.
fn drain(tls: &mut ClientConnection, plain: &mut Vec<u8>) -> io::Result<()> {
    match tls.reader().read_to_end(plain) {
        Err(e) if !matches!(e.kind(), ErrorKind::WouldBlock | ErrorKind::UnexpectedEof) => Err(e),
        _ => Ok(()),
    }
}

/// Certificates are checked by the platform, as for every other request.
fn tls_config() -> Option<Arc<ClientConfig>> {
    static CONFIG: OnceLock<Option<Arc<ClientConfig>>> = OnceLock::new();
    CONFIG
        .get_or_init(|| {
            use rustls_platform_verifier::BuilderVerifierExt;
            #[allow(deprecated)] // As in `HttpFetcher::config`.
            let provider = Arc::new(rustls::crypto::ring::default_provider());
            let mut config = ClientConfig::builder_with_provider(provider)
                .with_safe_default_protocol_versions()
                .ok()?
                .with_platform_verifier()
                .ok()?
                .with_no_client_auth();
            config.alpn_protocols = vec![b"http/1.1".to_vec()];
            Some(Arc::new(config))
        })
        .clone()
}

/// The addresses of `url` in `reach`. The connection uses these, so a name that
/// changes afterwards gains nothing.
fn addresses(url: &Url, reach: &Reach) -> io::Result<Vec<SocketAddr>> {
    let port = url.port_or_known_default().ok_or(ErrorKind::InvalidInput)?;
    let mut found: Vec<SocketAddr> = match url.host().ok_or(ErrorKind::InvalidInput)? {
        Host::Ipv4(ip) => vec![(ip, port).into()],
        Host::Ipv6(ip) => vec![(ip, port).into()],
        Host::Domain(name) => (name, port).to_socket_addrs()?.collect(),
    };
    reach.admit(&mut found);
    found.truncate(8);
    Ok(found)
}

fn left(end: Instant) -> io::Result<Duration> {
    Some(end.saturating_duration_since(Instant::now()))
        .filter(|d| !d.is_zero())
        .ok_or_else(|| ErrorKind::TimedOut.into())
}

fn random<const N: usize>() -> io::Result<[u8; N]> {
    let mut out = [0; N];
    getrandom::fill(&mut out).map_err(|_| io::Error::other("no random numbers"))?;
    Ok(out)
}

/// Opens `opening` on a thread of its own. `config` is for tests.
pub(crate) fn open(
    opening: Opening,
    config: Option<Arc<ClientConfig>>,
    sink: SocketSink,
) -> Option<Box<dyn Socket>> {
    let shared = Arc::new(Shared::default());
    let handle = Handle(shared.clone());
    std::thread::Builder::new()
        .name("lode-ws-in".into())
        .spawn(move || {
            let sink: Arc<dyn Fn(SocketEvent) + Send + Sync> = sink.into();
            let end = match connect(&opening, config, &shared) {
                Ok((wire, accepted, rest)) => run(&wire, accepted, &rest, &shared, &sink),
                Err(_) => SocketEvent::failed(),
            };
            let mut state = shared.lock();
            state.cut();
            state.tcp = None;
            let gone = state.gone;
            drop(state);
            if !gone {
                sink(end);
            }
        })
        .ok()?;
    Some(Box::new(handle))
}

/// Connects and shakes hands. The last value is what came after the server's head.
fn connect(
    opening: &Opening,
    config: Option<Arc<ClientConfig>>,
    shared: &Shared,
) -> io::Result<(Wire, Accepted, Vec<u8>)> {
    let end = Instant::now() + CONNECT_TIMEOUT;
    let key = base64::prelude::BASE64_STANDARD.encode(random::<16>()?);
    let head = request_head(
        &opening.url,
        &key,
        &opening.origin,
        &opening.protocols,
        opening.cookie.as_deref(),
    )
    .ok_or(ErrorKind::InvalidInput)?;
    let mut last = io::Error::from(ErrorKind::HostUnreachable);
    let mut tcp = None;
    for address in addresses(&opening.url, &opening.reach)? {
        if shared.lock().dead {
            return Err(ErrorKind::ConnectionAborted.into());
        }
        match TcpStream::connect_timeout(&address, left(end)?) {
            Ok(stream) => {
                tcp = Some(stream);
                break;
            }
            Err(e) => last = e,
        }
    }
    let Some(mut tcp) = tcp else {
        return Err(last);
    };
    let _ = tcp.set_nodelay(true);
    {
        let mut state = shared.lock();
        if state.dead {
            return Err(ErrorKind::ConnectionAborted.into());
        }
        state.tcp = Some(tcp.try_clone()?);
    }
    let mut tls = if opening.url.scheme() == "https" {
        let config = config.or_else(tls_config).ok_or(ErrorKind::Unsupported)?;
        let name = match opening.url.host().ok_or(ErrorKind::InvalidInput)? {
            Host::Domain(name) => {
                ServerName::try_from(name.to_owned()).map_err(io::Error::other)?
            }
            Host::Ipv4(ip) => ServerName::from(std::net::IpAddr::V4(ip)),
            Host::Ipv6(ip) => ServerName::from(std::net::IpAddr::V6(ip)),
        };
        Some(ClientConnection::new(config, name).map_err(io::Error::other)?)
    } else {
        None
    };
    // A server that sends one byte at a time gets no more time for it.
    let mut got = Vec::new();
    let mut buffer = [0; 1024];
    if let Some(tls) = &mut tls {
        while tls.is_handshaking() {
            if shared.lock().dead {
                return Err(ErrorKind::ConnectionAborted.into());
            }
            let wait = left(end)?;
            tcp.set_write_timeout(Some(wait))?;
            tcp.set_read_timeout(Some(wait))?;
            if tls.wants_write() {
                tls.write_tls(&mut tcp)?;
            } else {
                if tls.read_tls(&mut tcp)? == 0 {
                    return Err(ErrorKind::UnexpectedEof.into());
                }
                tls.process_new_packets().map_err(io::Error::other)?;
            }
        }
        let wait = left(end)?;
        tcp.set_write_timeout(Some(wait))?;
        tcp.set_read_timeout(Some(wait))?;
        rustls::Stream::new(tls, &mut tcp).write_all(head.as_bytes())?;
    } else {
        let wait = left(end)?;
        tcp.set_write_timeout(Some(wait))?;
        tcp.set_read_timeout(Some(wait))?;
        tcp.write_all(head.as_bytes())?;
    }
    let split = loop {
        if let Some(at) = got.windows(4).position(|w| w == b"\r\n\r\n") {
            break at + 4;
        }
        if got.len() > MAX_HANDSHAKE_BYTES {
            return Err(ErrorKind::InvalidData.into());
        }
        if shared.lock().dead {
            return Err(ErrorKind::ConnectionAborted.into());
        }
        let wait = left(end)?;
        tcp.set_write_timeout(Some(wait))?;
        tcp.set_read_timeout(Some(wait))?;
        let n = match &mut tls {
            Some(tls) => rustls::Stream::new(tls, &mut tcp).read(&mut buffer)?,
            None => tcp.read(&mut buffer)?,
        };
        if n == 0 {
            return Err(ErrorKind::UnexpectedEof.into());
        }
        got.extend_from_slice(&buffer[..n]);
    };
    let digest = ring::digest::digest(
        &ring::digest::SHA1_FOR_LEGACY_USE_ONLY,
        format!("{key}{GUID}").as_bytes(),
    );
    let accept = base64::prelude::BASE64_STANDARD.encode(digest);
    let mut accepted =
        check_answer(&got[..split], &accept, &opening.protocols).ok_or(ErrorKind::InvalidData)?;
    accepted.cookies = (opening.store)(accepted.cookies);
    let mut rest = got.split_off(split);
    if let Some(tls) = &mut tls {
        drain(tls, &mut rest)?;
    }
    // From here an open connection may be silent for as long as it likes.
    tcp.set_read_timeout(None)?;
    tcp.set_write_timeout(None)?;
    let tls = tls.map(Mutex::new);
    Ok((Wire { tcp, tls }, accepted, rest))
}

/// An open connection, to its end.
fn run(
    wire: &Wire,
    accepted: Accepted,
    rest: &[u8],
    shared: &Shared,
    sink: &Arc<dyn Fn(SocketEvent) + Send + Sync>,
) -> SocketEvent {
    {
        let mut state = shared.lock();
        if state.dead {
            return SocketEvent::failed();
        }
        state.open = true;
    }
    sink(SocketEvent::Opened {
        protocol: accepted.protocol,
        cookies: accepted.cookies,
    });
    std::thread::scope(|scope| {
        let writer = std::thread::Builder::new()
            .name("lode-ws-out".into())
            .spawn_scoped(scope, || {
                write(wire, shared, sink);
                shared.lock().cut();
                shared.changed.notify_all();
            });
        let close = if writer.is_ok() {
            read(wire, rest, shared, sink)
        } else {
            None
        };
        shared.lock().cut();
        shared.changed.notify_all();
        match close {
            Some(close) => {
                let (code, reason) = close.unwrap_or((1005, String::new()));
                SocketEvent::Closed {
                    code,
                    reason,
                    clean: true,
                }
            }
            None => SocketEvent::failed(),
        }
    })
}

/// Reads frames until the connection ends. The server's close frame, if it came.
#[allow(clippy::option_option)]
fn read(
    wire: &Wire,
    rest: &[u8],
    shared: &Shared,
    sink: &Arc<dyn Fn(SocketEvent) + Send + Sync>,
) -> Option<Option<(u16, String)>> {
    let mut decoder = Decoder::default();
    let mut buffer = vec![0; CHUNK];
    let mut plain = rest.to_vec();
    let mut close = None;
    let mut open = true;
    loop {
        let result = decoder.feed(&plain, |frame| {
            let mut state = shared.lock();
            match frame {
                Frame::Message(message) => {
                    state.unread += message.cost();
                    let gone = state.gone;
                    drop(state);
                    if !gone {
                        sink(SocketEvent::Message(message));
                    }
                    return;
                }
                // One answer is enough for pings that come faster than answers leave.
                Frame::Ping(payload) if !state.closing => {
                    let waiting = state.queue.iter_mut().find_map(|out| match out {
                        Out::Pong(old) => Some(old),
                        _ => None,
                    });
                    match waiting {
                        Some(old) => *old = payload,
                        None => state.queue.push_front(Out::Pong(payload)),
                    }
                }
                Frame::Ping(_) | Frame::Pong => return,
                Frame::Close(code) => {
                    // Messages after it would never be read.
                    state.queue.retain(|out| matches!(out, Out::Close(_)));
                    let echo = code.as_ref().map(|(code, _)| (*code, String::new()));
                    state.close(echo, LINGER);
                    close = Some(code);
                }
            }
            shared.changed.notify_all();
        });
        if let Err(e) = result {
            let mut state = shared.lock();
            state.queue.retain(|out| matches!(out, Out::Close(_)));
            state.close(Some((e.code(), String::new())), FAREWELL);
            shared.changed.notify_all();
            // The writer cuts the connection.
            drop(
                shared
                    .changed
                    .wait_while(state, |s| !s.dead)
                    .unwrap_or_else(|e| e.into_inner()),
            );
            return None;
        }
        plain.clear();
        if !open {
            return close;
        }
        // The page is behind: the server waits. A closing connection reads on, for the end.
        let state = shared.lock();
        drop(
            shared
                .changed
                .wait_while(state, |s| {
                    s.unread > WINDOW_BYTES && !s.dead && !s.gone && close.is_none()
                })
                .unwrap_or_else(|e| e.into_inner()),
        );
        match wire.read(&mut buffer, &mut plain) {
            Ok((more, flush)) => {
                open = more;
                if flush {
                    shared.lock().flush = true;
                    shared.changed.notify_all();
                }
            }
            Err(_) => return close,
        }
    }
}

/// Writes what is queued until the connection ends or its time is up.
fn write(wire: &Wire, shared: &Shared, sink: &Arc<dyn Fn(SocketEvent) + Send + Sync>) {
    let mut said_goodbye = false;
    loop {
        let mut state = shared.lock();
        let out = loop {
            if state.dead {
                return;
            }
            if let Some(out) = state.queue.pop_front() {
                break Some(out);
            }
            if std::mem::take(&mut state.flush) {
                break None;
            }
            if said_goodbye && state.gone {
                return;
            }
            let wait = state
                .deadline
                .map(|at| at.saturating_duration_since(Instant::now()));
            if wait.is_some_and(|w| w.is_zero()) {
                return;
            }
            state = match wait {
                Some(wait) => {
                    let waited = shared.changed.wait_timeout(state, wait);
                    waited.unwrap_or_else(|e| e.into_inner()).0
                }
                None => (shared.changed.wait(state)).unwrap_or_else(|e| e.into_inner()),
            };
        };
        state.writing = true;
        drop(state);
        let Ok(mask) = random::<4>() else {
            return;
        };
        let (bytes, sent) = match &out {
            Some(Out::Message(message)) => (encode_message(message, mask), Some(message.len())),
            Some(Out::Pong(payload)) => (encode_pong(payload, mask), None),
            Some(Out::Close(code)) => (encode_close(code.as_ref(), mask), None),
            None => (vec![], None),
        };
        let written = wire.write(&bytes);
        let mut state = shared.lock();
        state.writing = false;
        if matches!(out, Some(Out::Close(_))) {
            said_goodbye = true;
            let at = Instant::now() + CLOSE_TIMEOUT;
            state.deadline = Some(state.deadline.map_or(at, |d| d.min(at)));
        }
        let gone = state.gone;
        drop(state);
        if written.is_err() {
            return;
        }
        if let Some(sent) = sent
            && !gone
        {
            sink(SocketEvent::Sent(sent));
        }
    }
}

#[cfg(test)]
#[path = "socket_tests.rs"]
mod tests;
