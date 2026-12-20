//! Dedicated, stateless HTTP service. Its only authority is GET to one
//! origin. Never take method, headers, cookies or referrer from the peer.
use super::network::{allowed, authorize, destination};
use lode_ipc::{Kind, MAX_BODY, Message, receive, send};
use lode_net::{CancelToken, FetchRequest, Fetcher, HttpFetcher, Url};
use std::io::{self, Read};
fn get(fetcher: &HttpFetcher, root: &Url, url: &str, kind: Kind) -> Option<(Message, Vec<u8>)> {
    let target = authorize(root, url, kind)?;
    let req = FetchRequest::new(target, destination(kind));
    let mut res = fetcher.fetch(&req, &CancelToken::new()).ok()?;
    res.headers.retain(|(n, _)| {
        !n.eq_ignore_ascii_case("set-cookie") && !n.eq_ignore_ascii_case("set-cookie2")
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
    while let (Message::Fetch { url, kind }, _) = receive(&mut input)? {
        let (response, body) =
            get(&client, &root, &url, kind).unwrap_or((Message::Refused, vec![]));
        send(&mut out, &response, &body)?;
    }
    Err(io::Error::other("unexpected network service message"))
}
