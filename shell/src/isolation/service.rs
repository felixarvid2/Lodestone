//! Dedicated HTTP services, each locked to the origin of one page. [`serve`] makes requests to
//! that origin only. It keeps no state: the broker owns the cookies. [`serve_foreign`] is another
//! process and does the opposite: GET and HEAD to other origins, without cookies, to addresses
//! the page's address space reaches. Page headers pass the shared policy again here, and
//! `Origin`, `User-Agent` and the framing are the service's own.
use super::network::{allowed, destination, foreign, request};
use lode_ipc::{Kind, MAX_BODY, MAX_FOREIGN, Message, Method, Sender, receive, send};
use lode_net::{
    AddressSpace, CancelToken, FetchError, FetchRequest, Fetcher, HttpFetcher, Origin, RequestMode,
    Url,
};
use std::collections::BTreeMap;
use std::io::{self, ErrorKind, Read};
use std::sync::{Mutex, mpsc};
use std::time::{Duration, Instant};

/// Bytes of `Set-Cookie` in one answer. The jar takes at most 4 KiB per cookie.
const MAX_SET_COOKIE: usize = 24 << 10;
/// For one request to another origin, with its body. A blocking script of a host that never
/// answers must not use up the time of the broker's command.
const FOREIGN_TIMEOUT: Duration = Duration::from_secs(10);
const FOREIGN_THREADS: usize = 8;
/// How long a host that did not answer in time is left alone. A page often has several scripts
/// from the same one, and each would hold it up.
const DEAD: Duration = Duration::from_secs(30);

fn get(
    fetcher: &HttpFetcher,
    root: &Url,
    message: Message,
    body: Vec<u8>,
) -> Option<(Message, Vec<u8>)> {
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
    let mut res = fetcher.fetch(&req, &CancelToken::new()).ok()?;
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
    Some((
        Message::Response {
            status: res.status,
            headers: res.headers,
        },
        bytes,
    ))
}

/// `within`: another origin's redirect led to this page, so its addresses are checked too.
pub(super) fn serve(origin: &str, within: Option<AddressSpace>) -> io::Result<()> {
    let root = Url::parse(origin).map_err(io::Error::other)?;
    if !allowed(&root) {
        return Err(io::Error::other("invalid service origin"));
    }
    let client = within.map_or_else(HttpFetcher::new, |space| {
        HttpFetcher::within(space, lode_net::limits::TOTAL_TIMEOUT)
    });
    let (mut input, mut out) = (io::stdin().lock(), io::stdout().lock());
    send(&mut out, &Message::Ready { landlock: false }, &[])?;
    while let (message @ Message::Fetch { .. }, body) = receive(&mut input)? {
        let (response, body) =
            get(&client, &root, message, body).unwrap_or((Message::Refused, vec![]));
        match send(&mut out, &response, &body) {
            // Nothing is written of an answer whose headers do not fit in a packet.
            Err(e) if e.kind() == ErrorKind::InvalidData => {
                send(&mut out, &Message::Refused, &[])?;
            }
            sent => sent?,
        }
    }
    Err(io::Error::other("unexpected network service message"))
}

/// One answer from another origin: status, headers without cookies and body.
type Answer = (u16, Vec<(String, String)>, Vec<u8>);

fn get_foreign(
    fetcher: &HttpFetcher,
    root: &Url,
    message: &Message,
    dead: &Mutex<BTreeMap<String, Instant>>,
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
    let answer = fetcher.fetch(&req, &CancelToken::new()).and_then(|res| {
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
    let (jobs, queue) = mpsc::sync_channel::<Message>(MAX_FOREIGN);
    let queue = Mutex::new(queue);
    let output = Mutex::new(io::stdout());
    std::thread::scope(|scope| {
        for _ in 0..FOREIGN_THREADS {
            scope.spawn(|| {
                while let Ok(job) = { queue.lock().unwrap().recv() } {
                    let Message::Foreign { id, .. } = job else {
                        break;
                    };
                    let answer = get_foreign(&client, &root, &job, &dead);
                    let (response, body) = match answer {
                        Some((status, headers, body)) => (Some((status, headers)), body),
                        None => (None, vec![]),
                    };
                    let mut output = output.lock().unwrap();
                    let sent = match send(&mut *output, &Message::Fetched { id, response }, &body) {
                        // Nothing is written of an answer whose headers do not fit.
                        Err(e) if e.kind() == ErrorKind::InvalidData => {
                            send(&mut *output, &Message::Fetched { id, response: None }, &[])
                        }
                        sent => sent,
                    };
                    if sent.is_err() {
                        // The broker is gone.
                        std::process::exit(1);
                    }
                }
            });
        }
        // Moved in, so the threads end with the loop.
        let jobs = jobs;
        let mut input = io::stdin().lock();
        while let (message @ Message::Foreign { .. }, _) = receive(&mut input)? {
            if jobs.send(message).is_err() {
                break;
            }
        }
        Err(io::Error::other("unexpected network service message"))
    })
}
