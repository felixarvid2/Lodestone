//! Dedicated HTTP services, each locked to the origin of one page. [`serve`] makes requests to
//! that origin only. It keeps no state: the broker owns the cookies. [`serve_foreign`] is another
//! process and does the opposite: requests to other origins, without cookies, to addresses the
//! page's address space reaches. A third makes those that have cookies, to other origins of the
//! page's site. What does more than get a file has to be allowed by its server
//! first ([`lode_net::preflight`]). Page headers pass the shared policy again here, and
//! `Origin`, `User-Agent` and the framing are the service's own.
use super::network::{
    FOREIGN_TIMEOUT, OWN_TIMEOUT, allowed, destination, foreign, kin, related, request, sender,
    socket,
};
use lode_ipc::{Kind, MAX_BODY, MAX_SET_COOKIE, Message, Method, Sender, Socket, receive, send};
use lode_net::cors::check_response;
use lode_net::preflight::Preflight;
use lode_net::websocket::{self, SocketEvent, SocketMessage, SocketSink};
use lode_net::{
    AddressSpace, CancelToken, CredentialsMode, FetchError, FetchRequest, Fetcher, HttpFetcher,
    Origin, RequestMode, Url,
};
use std::collections::{BTreeMap, VecDeque};
use std::io::{self, ErrorKind, Read};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

/// Requests that one service makes at a time, apart from those for a page itself and those that
/// nobody waits for any more.
const THREADS: usize = 8;
/// How long a host that did not answer in time is left alone. A page often has several scripts
/// from the same one, and each would hold it up.
const DEAD: Duration = Duration::from_secs(30);

/// The least of a page that is passed on before the rest. It is again when it has doubled.
const FIRST_LOOK: usize = 1024;
type Headers = Vec<(String, String)>;
/// One answer: status, headers and body.
type Answer = (u16, Headers, Vec<u8>);
type Connection = Box<dyn websocket::Socket>;

/// Which servers a service talks to, for a page of one origin.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Role {
    Own,
    /// Other origins of the page's site, with cookies.
    Kin,
    /// All other origins, without cookies.
    Foreign,
}

/// Opens a WebSocket for a page of `root`'s origin.
fn connect(
    fetcher: &HttpFetcher,
    root: &Url,
    role: Role,
    act: Socket,
    sink: SocketSink,
) -> Option<Connection> {
    let Socket::Open {
        url,
        protocols,
        cookie,
    } = act
    else {
        return None;
    };
    let target = socket(root, &Url::parse(&url).ok()?)?;
    let fits = match role {
        Role::Own => target.origin() == root.origin(),
        Role::Kin => related(root, &target),
        Role::Foreign => target.origin() != root.origin(),
    };
    if !fits {
        return None;
    }
    let mut req = FetchRequest::new(target, lode_net::Destination::Connect);
    req.mode = RequestMode::WebSocket;
    req.initiator = Some(Origin::of(root));
    req.top_level_url = Some(root.clone());
    req.cookie = cookie.filter(|_| role != Role::Foreign);
    fetcher.open_socket(&req, &protocols, sink)
}

/// An event as a packet, with the cookies that the jar may take.
fn packet(event: SocketEvent) -> (Socket, Vec<u8>) {
    match event {
        SocketEvent::Opened {
            protocol,
            mut cookies,
        } => {
            let mut room = MAX_SET_COOKIE;
            cookies.retain(|c| {
                let keep = c.len() <= 4096 && c.len() <= room;
                if keep {
                    room -= c.len();
                }
                keep
            });
            (Socket::Opened { protocol, cookies }, vec![])
        }
        SocketEvent::Message(SocketMessage::Text(text)) => (Socket::Text, text.into_bytes()),
        SocketEvent::Message(SocketMessage::Binary(bytes)) => (Socket::Binary, bytes),
        SocketEvent::Sent(n) => (Socket::Sent(n as u32), vec![]),
        SocketEvent::Closed {
            code,
            reason,
            clean,
        } => (
            Socket::Closed {
                code,
                reason,
                clean,
            },
            vec![],
        ),
    }
}

/// Leaves the cookies of an answer that the jar may take, or none of them.
fn limit_cookies(headers: &mut Headers, credentials: bool) {
    let mut room = MAX_SET_COOKIE;
    headers.retain(|(n, v)| {
        if n.eq_ignore_ascii_case("set-cookie2") {
            return false;
        }
        if !n.eq_ignore_ascii_case("set-cookie") {
            return true;
        }
        let keep = credentials && v.len() <= 4096 && v.len() <= room;
        if keep {
            room -= v.len();
        }
        keep
    });
}

fn verb(method: Method) -> lode_net::Method {
    match method {
        Method::Get => lode_net::Method::Get,
        Method::Head => lode_net::Method::Head,
        Method::Post => lode_net::Method::Post,
        Method::Put => lode_net::Method::Put,
        Method::Patch => lode_net::Method::Patch,
        Method::Delete => lode_net::Method::Delete,
    }
}

fn get(
    fetcher: &HttpFetcher,
    root: &Url,
    message: Message,
    body: Vec<u8>,
    cancel: &CancelToken,
    begin: &dyn Fn(u16, Headers, &[u8]),
) -> Option<Answer> {
    let target = request(root, &message)?;
    let Message::Fetch {
        kind,
        method,
        headers,
        content_type,
        referrer,
        credentials,
        cookie,
        from,
        posted,
        ..
    } = message
    else {
        return None;
    };
    let mut req = FetchRequest::new(target, destination(kind));
    req.method = verb(method);
    if !matches!(method, Method::Get | Method::Head) {
        // Servers check `Origin` against forged forms. Only this origin's documents post here,
        // and those of another whose form led to this page: the broker says which.
        req.initiator = match posted {
            Some(posted) => Some(sender(root, &posted)?),
            None => Some(Origin::of(root)),
        };
        req.body = Some(body);
    }
    req.headers = headers;
    req.content_type = content_type;
    // An address of this origin or the name of another, as `request` has checked.
    req.referrer = from.or(referrer).and_then(|r| Url::parse(&r).ok());
    req.cookie = cookie.filter(|_| credentials);
    let mut res = fetcher.fetch(&req, cancel).ok()?;
    limit_cookies(&mut res.headers, credentials);
    // The page can ask for what it needs before all of it is here.
    let page = kind == Kind::Document && method == Method::Get && res.status == 200;
    let mut next = if page { FIRST_LOOK } else { usize::MAX };
    let mut bytes = Vec::new();
    let mut body = res.body.take(MAX_BODY as u64 + 1);
    let mut chunk = vec![0; 64 << 10];
    loop {
        let n = match body.read(&mut chunk) {
            Ok(0) => break,
            Ok(n) => n,
            Err(e) if e.kind() == ErrorKind::Interrupted => continue,
            Err(_) => return None,
        };
        bytes.extend_from_slice(&chunk[..n]);
        if (next..=MAX_BODY).contains(&bytes.len()) {
            next = bytes.len() * 2;
            begin(res.status, res.headers.clone(), &bytes);
            // The cookies are kept with the first.
            (res.headers).retain(|(n, _)| !n.eq_ignore_ascii_case("set-cookie"));
        }
    }
    if bytes.len() > MAX_BODY {
        return None;
    }
    Some((res.status, res.headers, bytes))
}

/// `within`: another origin's redirect or frame led to this page, so its addresses are checked
/// too. In any case the host stays in the address space it is first found in.
pub(super) fn serve(origin: &str, within: Option<AddressSpace>) -> io::Result<()> {
    lode_sandbox::confine_service().map_err(io::Error::other)?;
    let root = Url::parse(origin).map_err(io::Error::other)?;
    if !allowed(&root) {
        return Err(io::Error::other("invalid service origin"));
    }
    let client = HttpFetcher::for_origin(within, OWN_TIMEOUT);
    work(
        |message, body, cancel, begin| get(&client, &root, message, body, cancel, begin),
        |act, sink| connect(&client, &root, Role::Own, act, sink),
    )
}

struct Job {
    id: u32,
    message: Message,
    body: Vec<u8>,
    cancel: CancelToken,
}
struct Running {
    /// It is one of the `THREADS`.
    counts: bool,
    /// To stop it changes nothing on the server.
    safe: bool,
    cancel: CancelToken,
}
#[derive(Default)]
struct Board {
    queue: VecDeque<Job>,
    /// Without the cancelled ones, which end when they end.
    running: BTreeMap<u32, Running>,
}
impl Board {
    fn run(&mut self, job: Job, counts: bool) -> Job {
        let safe = match &job.message {
            Message::Fetch { method, .. } | Message::Foreign { method, .. } => {
                matches!(method, Method::Get | Method::Head)
            }
            _ => true,
        };
        let cancel = job.cancel.clone();
        let running = Running {
            counts,
            safe,
            cancel,
        };
        self.running.insert(job.id, running);
        job
    }
    /// The next job, when there is a free place.
    fn next(&mut self) -> Option<Job> {
        if self.running.values().filter(|r| r.counts).count() >= THREADS {
            return None;
        }
        let job = self.queue.pop_front()?;
        Some(self.run(job, true))
    }
}

/// Tells the broker what happened on a WebSocket. A broker that does not read holds up the
/// socket's thread, and with it the server.
fn tell(output: &Mutex<io::Stdout>, id: u32, event: SocketEvent) {
    let (act, body) = packet(event);
    let mut output = output.lock().unwrap();
    if send(&mut *output, &Message::Socket { id, act }, &body).is_err() {
        // The broker is gone.
        std::process::exit(1);
    }
}

/// `false` for something that is not said to an open WebSocket.
fn say(socket: &Connection, act: Socket, body: Vec<u8>) -> bool {
    match act {
        Socket::Text => match String::from_utf8(body) {
            Ok(text) => socket.send(SocketMessage::Text(text)),
            Err(_) => return false,
        },
        Socket::Binary => socket.send(SocketMessage::Binary(body)),
        Socket::Close { code, reason } => socket.close(code.map(|c| (c, reason))),
        Socket::Read(cost) => socket.taken(cost as usize),
        _ => return false,
    }
    true
}

/// Answers the requests on standard input with `answer`, in parallel, until the broker is gone,
/// and opens WebSockets with `connect`.
fn work(
    answer: impl Fn(Message, Vec<u8>, &CancelToken, &dyn Fn(u16, Headers, &[u8])) -> Option<Answer>
    + Sync,
    connect: impl Fn(Socket, SocketSink) -> Option<Connection>,
) -> io::Result<()> {
    let board = Mutex::new(Board::default());
    let output = Arc::new(Mutex::new(io::stdout()));
    let reply = |id, answer: Option<Answer>| {
        let (response, body) = match answer {
            Some((status, headers, body)) => (Some((status, headers)), body),
            None => (None, vec![]),
        };
        let mut output = output.lock().unwrap();
        let sent = match send(&mut *output, &Message::Fetched { id, response }, &body) {
            // Nothing is written of an answer whose headers do not fit in a packet.
            Err(e) if e.kind() == ErrorKind::InvalidData => {
                send(&mut *output, &Message::Fetched { id, response: None }, &[])
            }
            sent => sent,
        };
        if sent.is_err() {
            // The broker is gone.
            std::process::exit(1);
        }
    };
    let run = |mut job: Job| {
        loop {
            let id = job.id;
            let begin = |status, headers, body: &[u8]| {
                let beginning = Message::Beginning {
                    id,
                    status,
                    headers,
                };
                match send(&mut *output.lock().unwrap(), &beginning, body) {
                    // Headers that do not fit in a packet, as above.
                    Err(e) if e.kind() != ErrorKind::InvalidData => std::process::exit(1),
                    _ => {}
                }
            };
            let answer = answer(job.message, job.body, &job.cancel, &begin);
            // An unread answer keeps its place, so that bodies do not pile up here.
            reply(job.id, answer);
            let mut board = board.lock().unwrap();
            board.running.remove(&job.id);
            match board.next() {
                Some(next) => job = next,
                None => break,
            }
        }
    };
    let (board, run, reply) = (&board, &run, &reply);
    // The broker says when one that has ended can go.
    let mut sockets = BTreeMap::new();
    std::thread::scope(|scope| {
        let mut input = io::stdin().lock();
        let error = loop {
            let (message, body) = match receive(&mut input) {
                Ok(packet) => packet,
                Err(e) => break e,
            };
            let mut board = board.lock().unwrap();
            let mut never = None;
            let next = match message {
                Message::Fetch { id, .. } | Message::Foreign { id, .. } => {
                    let page = matches!(
                        &message,
                        Message::Fetch {
                            kind: Kind::Document,
                            ..
                        }
                    );
                    let cancel = CancelToken::new();
                    let job = Job {
                        id,
                        message,
                        body,
                        cancel,
                    };
                    if page {
                        Some(board.run(job, false))
                    } else {
                        board.queue.push_back(job);
                        board.next()
                    }
                }
                Message::Cancel { id } => {
                    if let Some(i) = board.queue.iter().position(|j| j.id == id) {
                        board.queue.remove(i);
                        never = Some(id);
                    }
                    if let Some(running) = board.running.remove(&id)
                        && running.safe
                    {
                        running.cancel.cancel();
                    }
                    board.next()
                }
                Message::Socket { id, act } => {
                    drop(board);
                    match act {
                        Socket::Open { .. } => {
                            let out = output.clone();
                            let sink = Box::new(move |event| tell(&out, id, event));
                            match connect(act, sink) {
                                Some(socket) => drop(sockets.insert(id, socket)),
                                // Not on this thread, which must keep reading.
                                None => {
                                    let out = output.clone();
                                    scope.spawn(move || tell(&out, id, SocketEvent::failed()));
                                }
                            }
                        }
                        Socket::Drop => drop(sockets.remove(&id)),
                        act => {
                            if let Some(socket) = sockets.get(&id)
                                && !say(socket, act, body)
                            {
                                break io::Error::other("unexpected WebSocket message");
                            }
                        }
                    }
                    continue;
                }
                _ => break io::Error::other("unexpected network service message"),
            };
            drop(board);
            if let Some(job) = next {
                scope.spawn(move || run(job));
            }
            if let Some(id) = never {
                // Not on this thread, which must keep reading.
                scope.spawn(move || reply(id, None));
            }
        };
        // Nobody reads the answers of what still runs.
        eprintln!("{error}");
        std::process::exit(1)
    })
}

/// Only a [`Role::Kin`] service sends cookies and gives those of the answer to the broker. It also
/// makes the CORS check itself, so the renderer never has an answer to them that the server does
/// not let the page read. Nothing with a body, another method than GET
/// and HEAD or a header of the page's own leaves before that server has allowed it, whatever the
/// renderer says about it: a simple POST and one in `no-cors` mode would need no preflight on the
/// web, but do here.
fn get_foreign(
    fetcher: &HttpFetcher,
    (root, with_cookies): (&Url, bool),
    message: &Message,
    body: Vec<u8>,
    dead: &Mutex<BTreeMap<String, Instant>>,
    cancel: &CancelToken,
) -> Option<Answer> {
    let target = if with_cookies { kin } else { foreign }(root, message)?;
    let Message::Foreign {
        kind,
        method,
        headers,
        content_type,
        credentials,
        cookie,
        sender,
        referrer,
        ..
    } = message
    else {
        return None;
    };
    // `fetch()` holds nothing up, and a long poll is slow on purpose.
    let server = (*kind != Kind::Connect).then(|| target.origin().ascii_serialization());
    let start = Instant::now();
    if let Some(server) = &server
        && (dead.lock().unwrap().get(server)).is_some_and(|at| start - *at < DEAD)
    {
        return None;
    }
    let mut req = FetchRequest::new(target, destination(*kind));
    let writes = !matches!(method, Method::Get | Method::Head);
    req.method = verb(*method);
    req.body = writes.then_some(body);
    req.content_type = content_type.clone();
    req.credentials = if *credentials {
        CredentialsMode::Include
    } else {
        CredentialsMode::Omit
    };
    req.cookie = cookie.clone().filter(|_| with_cookies);
    req.headers = headers.clone();
    // Nothing but the page's origin, as `foreign` has checked.
    req.referrer = referrer.as_ref().and_then(|r| Url::parse(r).ok());
    if *sender != Sender::Unnamed {
        req.mode = RequestMode::Cors;
        req.cors_tainting = true;
        req.tainted_origin = *sender == Sender::Null;
        req.initiator = Some(if *sender == Sender::Null {
            Origin::opaque()
        } else {
            Origin::of(root)
        });
    }
    let mut bytes = Vec::new();
    let careful = Preflight {
        fetcher,
        deadline: start + FOREIGN_TIMEOUT,
        force: writes,
    };
    let answer = careful.fetch(&req, cancel).and_then(|res| {
        let mut headers = res.headers;
        limit_cookies(&mut headers, with_cookies);
        if with_cookies && check_response(&req, &headers).is_err() {
            // The jar may have the cookies. The page sees an answer that it cannot read.
            headers.retain(|(n, _)| n.eq_ignore_ascii_case("set-cookie"));
            return Ok((res.status, headers));
        }
        let read = res.body.take(MAX_BODY as u64 + 1).read_to_end(&mut bytes);
        read.map(|_| (res.status, headers))
            .map_err(|e| FetchError::Network(e.to_string()))
    });
    match answer {
        Ok((status, headers)) if bytes.len() <= MAX_BODY => Some((status, headers, bytes)),
        // The time is up, before the headers or in the body.
        Err(_) if start.elapsed() >= FOREIGN_TIMEOUT => {
            if let Some(server) = server {
                dead.lock().unwrap().insert(server, Instant::now());
            }
            None
        }
        _ => None,
    }
}

/// `with_cookies`: for the other origins of the page's site, those requests that have cookies.
pub(super) fn serve_foreign(origin: &str, with_cookies: bool) -> io::Result<()> {
    let role = if with_cookies {
        Role::Kin
    } else {
        Role::Foreign
    };
    lode_sandbox::confine_service().map_err(io::Error::other)?;
    let root = Url::parse(origin).map_err(io::Error::other)?;
    if !allowed(&root) {
        return Err(io::Error::other("invalid service origin"));
    }
    let client = HttpFetcher::within(AddressSpace::of_page(&root), FOREIGN_TIMEOUT);
    let dead = Mutex::default();
    work(
        |message, body, cancel, _| {
            get_foreign(
                &client,
                (&root, with_cookies),
                &message,
                body,
                &dead,
                cancel,
            )
        },
        |act, sink| connect(&client, &root, role, act, sink),
    )
}
