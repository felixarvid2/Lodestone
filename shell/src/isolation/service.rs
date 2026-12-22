//! Dedicated HTTP service. Its only authority is requests to one origin. It keeps no state: the
//! broker owns the cookies. Page headers pass the shared policy again here, and `Origin`,
//! `User-Agent` and the framing are the service's own.
use super::network::{allowed, destination, request};
use lode_ipc::{MAX_BODY, Message, Method, receive, send};
use lode_net::{CancelToken, FetchRequest, Fetcher, HttpFetcher, Origin, Url};
use std::io::{self, ErrorKind, Read};

/// Bytes of `Set-Cookie` in one answer. The jar takes at most 4 KiB per cookie.
const MAX_SET_COOKIE: usize = 24 << 10;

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

pub(super) fn serve(origin: &str) -> io::Result<()> {
    let root = Url::parse(origin).map_err(io::Error::other)?;
    if !allowed(&root) {
        return Err(io::Error::other("invalid service origin"));
    }
    let client = HttpFetcher::new();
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
