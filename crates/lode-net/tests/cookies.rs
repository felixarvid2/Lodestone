//! `HttpFetcher` with a `CookieJar` against local `TcpListener` servers. No test touches the
//! network.
#![cfg(feature = "http-client")]

use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::sync::mpsc;
use std::thread::{self, JoinHandle};

use lode_net::redirect::{FetchLimits, HopDecision, PolicyContext, fetch_with_redirects};
use lode_net::{
    CancelToken, CookieJar, Destination, FetchRequest, Fetcher, HttpFetcher, Initiator, Url,
};

fn u(s: &str) -> Url {
    Url::parse(s).unwrap()
}

fn read_request(stream: &mut TcpStream) -> String {
    let mut head = Vec::new();
    let mut byte = [0u8; 1];
    while !head.ends_with(b"\r\n\r\n") {
        match stream.read(&mut byte) {
            Ok(1) => head.push(byte[0]),
            _ => break,
        }
    }
    String::from_utf8_lossy(&head).into_owned()
}

/// Serves `connections` connections. `handler` gets the request head and returns the status line
/// and extra headers of the response (the body is empty). Returns the port, the request heads
/// seen and the server thread.
fn serve<F>(connections: usize, handler: F) -> (u16, mpsc::Receiver<String>, JoinHandle<()>)
where
    F: Fn(&str) -> (&'static str, Vec<String>) + Send + 'static,
{
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    let (tx, rx) = mpsc::channel();
    let handle = thread::spawn(move || {
        for _ in 0..connections {
            let Ok((mut stream, _)) = listener.accept() else {
                return;
            };
            let head = read_request(&mut stream);
            let (status, headers) = handler(&head);
            let _ = tx.send(head);
            let mut out = format!("HTTP/1.1 {status}\r\nConnection: close\r\n");
            for h in headers {
                out.push_str(&h);
                out.push_str("\r\n");
            }
            out.push_str("Content-Length: 0\r\n\r\n");
            let _ = stream.write_all(out.as_bytes());
            let _ = stream.flush();
        }
    });
    (port, rx, handle)
}

fn get(fetcher: &HttpFetcher, req: &FetchRequest) {
    fetcher.fetch(req, &CancelToken::new()).unwrap();
}

fn doc(url: &str) -> FetchRequest {
    FetchRequest::new(u(url), Destination::Document)
}

/// The value of the `Cookie` request header of `head`, if any.
fn cookie_of(head: &str) -> Option<String> {
    head.lines().find_map(|l| {
        let (n, v) = l.split_once(": ")?;
        n.eq_ignore_ascii_case("cookie").then(|| v.to_string())
    })
}

fn path_of(head: &str) -> &str {
    head.split(' ').nth(1).unwrap_or("")
}

#[test]
fn cookie_from_response_one_is_sent_on_request_two() {
    let (port, rx, server) = serve(2, |head| {
        if path_of(head) == "/set" {
            (
                "200 OK",
                vec!["Set-Cookie: sid=abc; Path=/; HttpOnly".into()],
            )
        } else {
            ("200 OK", vec![])
        }
    });
    let jar = CookieJar::new();
    let fetcher = HttpFetcher::new().with_cookie_jar(jar.clone());
    get(&fetcher, &doc(&format!("http://127.0.0.1:{port}/set")));
    get(&fetcher, &doc(&format!("http://127.0.0.1:{port}/read")));
    server.join().unwrap();
    assert_eq!(cookie_of(&rx.recv().unwrap()), None);
    assert_eq!(cookie_of(&rx.recv().unwrap()).as_deref(), Some("sid=abc"));
    let list = jar.list();
    assert_eq!(list.len(), 1);
    assert!(list[0].http_only);
}

#[test]
fn no_jar_means_no_cookies() {
    let (port, rx, server) = serve(2, |_| {
        ("200 OK", vec!["Set-Cookie: sid=abc; Path=/".into()])
    });
    let fetcher = HttpFetcher::new();
    assert!(fetcher.cookie_jar().is_none());
    get(&fetcher, &doc(&format!("http://127.0.0.1:{port}/a")));
    get(&fetcher, &doc(&format!("http://127.0.0.1:{port}/b")));
    server.join().unwrap();
    assert_eq!(cookie_of(&rx.recv().unwrap()), None);
    assert_eq!(cookie_of(&rx.recv().unwrap()), None);
}

#[test]
fn caller_supplied_cookie_header_is_still_ignored() {
    let (port, rx, server) = serve(1, |_| ("200 OK", vec![]));
    let fetcher = HttpFetcher::new().with_cookie_jar(CookieJar::new());
    let mut req = doc(&format!("http://127.0.0.1:{port}/"));
    req.headers.push(("Cookie".into(), "secret=1".into()));
    get(&fetcher, &req);
    server.join().unwrap();
    assert_eq!(cookie_of(&rx.recv().unwrap()), None);
}

#[test]
fn path_scope_secure_and_max_age_zero() {
    let (port, rx, server) = serve(5, |head| match path_of(head) {
        "/app/set" => (
            "200 OK",
            vec![
                "Set-Cookie: scoped=1; Path=/app".into(),
                "Set-Cookie: gone=1; Path=/".into(),
            ],
        ),
        "/app/del" => (
            "200 OK",
            vec!["Set-Cookie: gone=; Path=/; Max-Age=0".into()],
        ),
        _ => ("200 OK", vec![]),
    });
    let jar = CookieJar::new();
    // A Secure cookie cannot be set over http; put one in the jar the way an https site would.
    jar.store_response(&u("https://127.0.0.1/"), &["sec=1; Secure; Path=/"]);
    let fetcher = HttpFetcher::new().with_cookie_jar(jar.clone());
    let base = format!("http://127.0.0.1:{port}");
    get(&fetcher, &doc(&format!("{base}/app/set")));
    get(&fetcher, &doc(&format!("{base}/app/x")));
    get(&fetcher, &doc(&format!("{base}/other")));
    get(&fetcher, &doc(&format!("{base}/app/del")));
    get(&fetcher, &doc(&format!("{base}/app/y")));
    server.join().unwrap();
    let heads: Vec<_> = rx.iter().map(|h| cookie_of(&h)).collect();
    assert_eq!(heads[0], None);
    // `sec` is Secure: never sent over http.
    assert_eq!(heads[1].as_deref(), Some("scoped=1; gone=1"));
    assert_eq!(heads[2].as_deref(), Some("gone=1"));
    assert_eq!(heads[3].as_deref(), Some("scoped=1; gone=1"));
    assert_eq!(heads[4].as_deref(), Some("scoped=1"));
    assert!(jar.list().iter().any(|c| c.name == "sec"));
}

#[test]
fn third_party_subresources_get_and_set_no_cookies() {
    let (port, rx, server) = serve(3, |head| match path_of(head) {
        "/doc" => ("200 OK", vec!["Set-Cookie: first=1; Path=/".into()]),
        "/i.png" => ("200 OK", vec![]),
        _ => ("200 OK", vec!["Set-Cookie: third=1; Path=/".into()]),
    });
    let jar = CookieJar::new();
    let fetcher = HttpFetcher::new().with_cookie_jar(jar.clone());
    let base = format!("http://127.0.0.1:{port}");
    get(&fetcher, &doc(&format!("{base}/doc")));

    // An image of the same site as the page gets the cookie.
    let mut same = FetchRequest::new(u(&format!("{base}/i.png")), Destination::Image);
    same.top_level_url = Some(u(&format!("{base}/doc")));
    get(&fetcher, &same);

    // The same host embedded in a page of another site gets none, and its Set-Cookie is dropped.
    let mut third = FetchRequest::new(u(&format!("{base}/pixel.png")), Destination::Image);
    third.top_level_url = Some(u("http://other.test/page"));
    get(&fetcher, &third);
    server.join().unwrap();
    let heads: Vec<_> = rx.iter().map(|h| cookie_of(&h)).collect();
    assert_eq!(heads[1].as_deref(), Some("first=1"));
    assert_eq!(heads[2], None);
    let names: Vec<_> = jar.list().iter().map(|c| c.name.clone()).collect();
    assert_eq!(names, ["first"]);
}

#[test]
fn redirect_hop_sets_a_cookie_used_by_the_next_hop() {
    let (port, rx, server) = serve(2, |head| match path_of(head) {
        "/start" => (
            "302 Found",
            vec![
                "Location: /landing".into(),
                "Set-Cookie: hop=1; Path=/".into(),
            ],
        ),
        _ => ("200 OK", vec![]),
    });
    let jar = CookieJar::new();
    let fetcher = HttpFetcher::new().with_cookie_jar(jar.clone());
    let limits = FetchLimits::new(1000, CancelToken::new());
    let fin = fetch_with_redirects(
        &fetcher,
        doc(&format!("http://127.0.0.1:{port}/start")),
        PolicyContext::new(Initiator::Embedder),
        &mut |_: &lode_net::redirect::RedirectHop<'_>| HopDecision::Follow,
        &limits,
    )
    .unwrap();
    assert!(fin.redirected());
    server.join().unwrap();
    assert_eq!(cookie_of(&rx.recv().unwrap()), None);
    assert_eq!(cookie_of(&rx.recv().unwrap()).as_deref(), Some("hop=1"));
    assert_eq!(jar.len(), 1);
}
