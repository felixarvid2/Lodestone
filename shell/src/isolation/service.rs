//! Dedicated HTTP services, each locked to the origin of one page. [`serve`] makes requests to
//! that origin only. It keeps no state: the broker owns the cookies. [`serve_foreign`] is another
//! process and does the opposite: GET and HEAD to other origins, without cookies, to addresses
//! the page's address space reaches. Page headers pass the shared policy again here, and
//! `Origin`, `User-Agent` and the framing are the service's own.
use super::network::{FOREIGN_TIMEOUT, OWN_TIMEOUT, allowed, destination, foreign, request};
use lode_ipc::{Kind, MAX_BODY, Message, Method, Sender, receive, send};
use lode_net::{
    AddressSpace, CancelToken, FetchError, FetchRequest, Fetcher, HttpFetcher, Origin, RequestMode,
    Url,
};
use std::collections::{BTreeMap, VecDeque};
use std::io::{self, ErrorKind, Read};
use std::sync::Mutex;
use std::time::{Duration, Instant};

/// Bytes of `Set-Cookie` in one answer. The jar takes at most 4 KiB per cookie.
const MAX_SET_COOKIE: usize = 24 << 10;
/// Requests that one service makes at a time, apart from those for a page itself and those that
/// nobody waits for any more.
const THREADS: usize = 8;
/// How long a host that did not answer in time is left alone. A page often has several scripts
/// from the same one, and each would hold it up.
const DEAD: Duration = Duration::from_secs(30);

/// One answer: status, headers and body.
type Answer = (u16, Vec<(String, String)>, Vec<u8>);

fn get(
    fetcher: &HttpFetcher,
    root: &Url,
    message: Message,
    body: Vec<u8>,
    cancel: &CancelToken,
) -> Option<Answer> {
    let target = request(root, &message)?;
    let Message::Fetch {
        kind,
        method,
        headers,
        content_type,
        credentials,
        cookie,
        ..
    } = message
    else {
        return None;
    };
    let mut req = FetchRequest::new(target, destination(kind));
    req.method = match method {
        Method::Get => lode_net::Method::Get,
        Method::Head => lode_net::Method::Head,
        Method::Post => lode_net::Method::Post,
        Method::Put => lode_net::Method::Put,
        Method::Patch => lode_net::Method::Patch,
        Method::Delete => lode_net::Method::Delete,
    };
    if !matches!(method, Method::Get | Method::Head) {
        // Servers check `Origin` against forged forms. Only this origin's documents post here.
        req.initiator = Some(Origin::of(root));
        req.body = Some(body);
    }
    req.headers = headers;
    req.content_type = content_type;
    req.cookie = cookie.filter(|_| credentials);
    let mut res = fetcher.fetch(&req, cancel).ok()?;
    let mut room = MAX_SET_COOKIE;
    res.headers.retain(|(n, v)| {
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
    let mut bytes = Vec::new();
    res.body
        .take(MAX_BODY as u64 + 1)
        .read_to_end(&mut bytes)
        .ok()?;
    if bytes.len() > MAX_BODY {
        return None;
    }
    Some((res.status, res.headers, bytes))
}

/// `within`: another origin's redirect led to this page, so its addresses are checked too.
pub(super) fn serve(origin: &str, within: Option<AddressSpace>) -> io::Result<()> {
    let root = Url::parse(origin).map_err(io::Error::other)?;
    if !allowed(&root) {
        return Err(io::Error::other("invalid service origin"));
    }
    let client = within.map_or_else(HttpFetcher::new, |space| {
        HttpFetcher::within(space, OWN_TIMEOUT)
    });
    work(|message, body, cancel| get(&client, &root, message, body, cancel))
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
            Message::Fetch { method, .. } => matches!(method, Method::Get | Method::Head),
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

/// Answers the requests on standard input with `answer`, in parallel, until the broker is gone.
fn work(
    answer: impl Fn(Message, Vec<u8>, &CancelToken) -> Option<Answer> + Sync,
) -> io::Result<()> {
    let board = Mutex::new(Board::default());
    let output = Mutex::new(io::stdout());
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
            let answer = answer(job.message, job.body, &job.cancel);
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

/// An answer from another origin has no cookies.
fn get_foreign(
    fetcher: &HttpFetcher,
    root: &Url,
    message: &Message,
    dead: &Mutex<BTreeMap<String, Instant>>,
    cancel: &CancelToken,
) -> Option<Answer> {
    let target = foreign(root, message)?;
    let Message::Foreign {
        kind,
        head,
        headers,
        sender,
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
    if *head {
        req.method = lode_net::Method::Head;
    }
    req.headers = headers.clone();
    if *sender != Sender::Unnamed {
        req.mode = RequestMode::Cors;
        req.cors_tainting = true;
        req.tainted_origin = *sender == Sender::Null;
        req.initiator = Some(Origin::of(root));
    }
    let mut bytes = Vec::new();
    let answer = fetcher.fetch(&req, cancel).and_then(|res| {
        let read = res.body.take(MAX_BODY as u64 + 1).read_to_end(&mut bytes);
        let mut headers = res.headers;
        headers.retain(|(n, _)| {
            !n.eq_ignore_ascii_case("set-cookie") && !n.eq_ignore_ascii_case("set-cookie2")
        });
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

pub(super) fn serve_foreign(origin: &str) -> io::Result<()> {
    let root = Url::parse(origin).map_err(io::Error::other)?;
    if !allowed(&root) {
        return Err(io::Error::other("invalid service origin"));
    }
    let client = HttpFetcher::within(AddressSpace::of_page(&root), FOREIGN_TIMEOUT);
    let dead = Mutex::default();
    work(|message, _, cancel| get_foreign(&client, &root, &message, &dead, cancel))
}
