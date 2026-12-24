//! `HttpFetcher` against local `TcpListener` servers. No test touches the network.
#![cfg(feature = "http-client")]

use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::sync::Arc;
use std::sync::mpsc;
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use lode_net::redirect::{FetchLimits, HopDecision, PolicyContext, fetch_with_redirects};
use lode_net::{
    CancelToken, Destination, FetchError, FetchRequest, Fetcher, HttpFetcher, Initiator, Url,
};

fn u(s: &str) -> Url {
    Url::parse(s).unwrap()
}

fn deadline() -> Instant {
    Instant::now() + Duration::from_secs(20)
}

/// Reads one request head (up to the blank line) and returns it as text.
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

/// Serves `connections` connections with `handler`; returns the port, a channel with the request
/// heads seen, and the server thread.
fn serve<F>(connections: usize, handler: F) -> (u16, mpsc::Receiver<String>, JoinHandle<()>)
where
    F: Fn(&mut TcpStream) + Send + 'static,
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
            let _ = tx.send(head);
            handler(&mut stream);
        }
    });
    (port, rx, handle)
}

fn respond(stream: &mut TcpStream, status: &str, headers: &[(&str, String)], body: &[u8]) {
    let mut out = format!("HTTP/1.1 {status}\r\nConnection: close\r\n");
    for (n, v) in headers {
        out.push_str(&format!("{n}: {v}\r\n"));
    }
    out.push_str(&format!("Content-Length: {}\r\n\r\n", body.len()));
    let _ = stream.write_all(out.as_bytes());
    let _ = stream.write_all(body);
    let _ = stream.flush();
}

fn fetch(url: &str) -> Result<lode_net::FetchResponse, FetchError> {
    HttpFetcher::new().fetch(
        &FetchRequest::new(u(url), Destination::Document),
        &CancelToken::new(),
    )
}

fn read_all(resp: &mut lode_net::FetchResponse, limit: u64) -> Result<Vec<u8>, FetchError> {
    resp.read_limited(limit, deadline(), &CancelToken::new())
}

fn gzip(data: &[u8]) -> Vec<u8> {
    let mut e = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::default());
    e.write_all(data).unwrap();
    e.finish().unwrap()
}

/// A valid brotli stream made of one uncompressed meta-block (at most 65536 bytes).
fn brotli_stored(data: &[u8]) -> Vec<u8> {
    assert!(!data.is_empty() && data.len() <= 65536);
    // Bits, LSB first: WBITS=16 (0), ISLAST=0, MNIBBLES=4 (00), MLEN-1 (16 bits),
    // ISUNCOMPRESSED=1, then padding to the byte boundary.
    let header: u32 = ((data.len() as u32 - 1) << 4) | (1 << 20);
    let mut out = header.to_le_bytes()[..3].to_vec();
    out.extend_from_slice(data);
    out.push(0x03); // ISLAST=1, ISLASTEMPTY=1
    out
}

#[test]
fn serves_a_200_body_and_sends_the_expected_headers() {
    let (port, rx, server) = serve(1, |s| {
        respond(
            s,
            "200 OK",
            &[("Content-Type", "text/html".into())],
            b"<p>hi",
        );
    });
    let mut req = FetchRequest::new(
        u(&format!("http://127.0.0.1:{port}/p?q=1#frag")),
        Destination::Document,
    );
    req.headers.push(("Accept".into(), "text/html".into()));
    req.headers.push(("User-Agent".into(), "LodeTest/1".into()));
    req.headers.push(("Cookie".into(), "secret=1".into()));
    req.headers
        .push(("Authorization".into(), "Bearer x".into()));
    req.referrer = Some(u("https://ref.test/page"));
    let mut resp = HttpFetcher::new().fetch(&req, &CancelToken::new()).unwrap();
    assert_eq!(resp.status, 200);
    assert_eq!(resp.header("content-type"), Some("text/html"));
    assert_eq!(read_all(&mut resp, 100).unwrap(), b"<p>hi");
    server.join().unwrap();

    let head = rx.recv().unwrap().to_ascii_lowercase();
    assert!(head.starts_with("get /p?q=1 http/1.1\r\n"), "{head}");
    assert!(head.contains("\r\naccept: text/html\r\n"), "{head}");
    assert!(head.contains("\r\nuser-agent: lodetest/1\r\n"), "{head}");
    assert!(
        head.contains("\r\nreferer: https://ref.test/page\r\n"),
        "{head}"
    );
    assert!(
        head.contains("accept-encoding: gzip, deflate, br"),
        "{head}"
    );
    assert!(!head.contains("cookie"), "{head}");
    assert!(head.contains("\r\nauthorization: bearer x\r\n"), "{head}");
    assert!(!head.contains("frag"), "{head}");
}

#[test]
fn the_request_for_a_frame_says_so_and_no_other_does() {
    let (port, rx, server) = serve(2, |s| respond(s, "200 OK", &[], b""));
    for (destination, says) in [(Destination::Frame, true), (Destination::Document, false)] {
        let mut req = FetchRequest::new(u(&format!("http://127.0.0.1:{port}/")), destination);
        req.headers.push(("Sec-Fetch-Dest".into(), "script".into()));
        HttpFetcher::new().fetch(&req, &CancelToken::new()).unwrap();
        let head = rx.recv().unwrap().to_ascii_lowercase();
        assert_eq!(
            head.contains("\r\nsec-fetch-dest: iframe\r\n"),
            says,
            "{head}"
        );
        assert_eq!(head.contains("sec-fetch-dest"), says, "{head}");
    }
    server.join().unwrap();
}

#[test]
fn default_user_agent_has_the_form_of_a_browsers_and_names_this_one() {
    let (port, rx, server) = serve(1, |s| respond(s, "200 OK", &[], b""));
    fetch(&format!("http://127.0.0.1:{port}/")).unwrap();
    server.join().unwrap();
    let head = rx.recv().unwrap();
    let agent = lode_net::DEFAULT_USER_AGENT;
    assert!(
        head.to_ascii_lowercase()
            .contains(&format!("user-agent: {agent}\r\n").to_ascii_lowercase()),
        "{head}"
    );
    assert!(agent.starts_with("Mozilla/5.0 (") && agent.contains(") AppleWebKit/537.36 "));
    assert!(agent.ends_with(" Lodestone/0.1"), "{agent}");
    for other in ["Chrome", "Safari", "Firefox", "Edg"] {
        assert!(!agent.contains(other), "{agent}");
    }
}

#[test]
fn url_credentials_are_not_sent() {
    let (port, rx, server) = serve(1, |s| respond(s, "200 OK", &[], b""));
    fetch(&format!("http://user:pw@127.0.0.1:{port}/")).unwrap();
    server.join().unwrap();
    let head = rx.recv().unwrap().to_ascii_lowercase();
    assert!(!head.contains("authorization"), "{head}");
}

#[test]
fn a_404_is_a_response_not_an_error() {
    let (port, _rx, server) = serve(1, |s| respond(s, "404 Not Found", &[], b"missing"));
    let mut resp = fetch(&format!("http://127.0.0.1:{port}/x")).unwrap();
    assert_eq!(resp.status, 404);
    assert_eq!(read_all(&mut resp, 100).unwrap(), b"missing");
    server.join().unwrap();
}

#[test]
fn a_302_goes_back_to_the_caller_unfollowed() {
    // One connection only: following the redirect would fail to connect.
    let (port, _rx, server) = serve(1, |s| {
        respond(
            s,
            "302 Found",
            &[("Location", "http://127.0.0.1:1/elsewhere".into())],
            b"",
        );
    });
    let resp = fetch(&format!("http://127.0.0.1:{port}/")).unwrap();
    assert_eq!(resp.status, 302);
    assert_eq!(
        resp.header("location"),
        Some("http://127.0.0.1:1/elsewhere")
    );
    server.join().unwrap();
}

#[test]
fn the_driver_follows_redirects_over_real_sockets() {
    let (port, _rx, server) = serve(2, |s| {
        // Both connections get the same handler; the second path differs.
        respond(s, "200 OK", &[], b"done");
    });
    // First hop is answered by a second server that redirects to the first.
    let (port2, _rx2, server2) = serve(1, move |s| {
        respond(
            s,
            "302 Found",
            &[("Location", format!("http://127.0.0.1:{port}/final"))],
            b"",
        );
    });
    let fetcher = HttpFetcher::new();
    let mut fin = fetch_with_redirects(
        &fetcher,
        FetchRequest::new(
            u(&format!("http://127.0.0.1:{port2}/start")),
            Destination::Document,
        ),
        PolicyContext::new(Initiator::Embedder),
        &mut |_: &lode_net::redirect::RedirectHop<'_>| HopDecision::Follow,
        &FetchLimits::new(100, CancelToken::new()),
    )
    .unwrap();
    assert_eq!(fin.url, u(&format!("http://127.0.0.1:{port}/final")));
    assert_eq!(fin.read_body().unwrap(), b"done");
    server2.join().unwrap();
    // The first server only served one request; unblock its second accept.
    let _ = TcpStream::connect(("127.0.0.1", port));
    server.join().unwrap();
}

#[test]
fn gzip_bodies_are_decoded() {
    let text = "hello gzip ".repeat(100);
    let body = gzip(text.as_bytes());
    let (port, _rx, server) = serve(1, move |s| {
        respond(s, "200 OK", &[("Content-Encoding", "gzip".into())], &body);
    });
    let mut resp = fetch(&format!("http://127.0.0.1:{port}/")).unwrap();
    assert_eq!(resp.header("content-encoding"), None);
    assert_eq!(resp.header("content-length"), None);
    assert_eq!(read_all(&mut resp, 10_000).unwrap(), text.as_bytes());
    server.join().unwrap();
}

#[test]
fn brotli_bodies_are_decoded() {
    let text = "hello brotli ".repeat(50);
    let body = brotli_stored(text.as_bytes());
    let (port, _rx, server) = serve(1, move |s| {
        respond(s, "200 OK", &[("Content-Encoding", "br".into())], &body);
    });
    let mut resp = fetch(&format!("http://127.0.0.1:{port}/")).unwrap();
    assert_eq!(read_all(&mut resp, 10_000).unwrap(), text.as_bytes());
    server.join().unwrap();
}

#[test]
fn deflate_bodies_are_decoded_zlib_and_raw() {
    let text = "hello deflate ".repeat(50);
    let mut zlib = flate2::write::ZlibEncoder::new(Vec::new(), flate2::Compression::default());
    zlib.write_all(text.as_bytes()).unwrap();
    let zlib = zlib.finish().unwrap();
    let mut raw = flate2::write::DeflateEncoder::new(Vec::new(), flate2::Compression::default());
    raw.write_all(text.as_bytes()).unwrap();
    let raw = raw.finish().unwrap();
    for body in [zlib, raw] {
        let (port, _rx, server) = serve(1, move |s| {
            respond(
                s,
                "200 OK",
                &[("Content-Encoding", "deflate".into())],
                &body,
            );
        });
        let mut resp = fetch(&format!("http://127.0.0.1:{port}/")).unwrap();
        assert_eq!(read_all(&mut resp, 10_000).unwrap(), text.as_bytes());
        server.join().unwrap();
    }
}

#[test]
fn stacked_encodings_are_decoded_in_reverse_order() {
    let text = "layered ".repeat(40);
    let body = brotli_stored(&gzip(text.as_bytes()));
    let (port, _rx, server) = serve(1, move |s| {
        respond(
            s,
            "200 OK",
            &[("Content-Encoding", "gzip, br".into())],
            &body,
        );
    });
    let mut resp = fetch(&format!("http://127.0.0.1:{port}/")).unwrap();
    assert_eq!(read_all(&mut resp, 10_000).unwrap(), text.as_bytes());
    server.join().unwrap();
}

#[test]
fn unknown_content_encoding_is_an_error() {
    let (port, _rx, server) = serve(1, |s| {
        respond(s, "200 OK", &[("Content-Encoding", "zstd".into())], b"x");
    });
    let err = fetch(&format!("http://127.0.0.1:{port}/")).unwrap_err();
    assert!(matches!(err, FetchError::Network(_)), "{err:?}");
    server.join().unwrap();
}

#[test]
fn a_corrupt_gzip_body_is_an_error() {
    let (port, _rx, server) = serve(1, |s| {
        respond(
            s,
            "200 OK",
            &[("Content-Encoding", "gzip".into())],
            b"not gzip at all",
        );
    });
    let mut resp = fetch(&format!("http://127.0.0.1:{port}/")).unwrap();
    assert!(matches!(read_all(&mut resp, 1000), Err(FetchError::Io(_))));
    server.join().unwrap();
}

#[test]
fn a_gzip_bomb_hits_the_decoded_size_limit() {
    // 64 MiB of zeros compress to about 64 KiB; the limit counts decoded bytes.
    let bomb = gzip(&vec![0u8; 64 * 1024 * 1024]);
    assert!(bomb.len() < 1024 * 1024);
    let (port, _rx, server) = serve(1, move |s| {
        respond(s, "200 OK", &[("Content-Encoding", "gzip".into())], &bomb);
    });
    let mut resp = fetch(&format!("http://127.0.0.1:{port}/")).unwrap();
    let err = read_all(&mut resp, 1024 * 1024).unwrap_err();
    assert_eq!(err, FetchError::TooLarge { limit: 1024 * 1024 });
    server.join().unwrap();
}

#[test]
fn a_slow_body_can_be_cancelled() {
    // Headers at once, then one byte every 20 ms for much longer than the test runs.
    let (port, _rx, server) = serve(1, |s| {
        let _ = s.write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 100000\r\n\r\n");
        for _ in 0..500 {
            if s.write_all(b"x").is_err() || s.flush().is_err() {
                return;
            }
            thread::sleep(Duration::from_millis(20));
        }
    });
    let cancel = CancelToken::new();
    let fetcher = HttpFetcher::new();
    let mut resp = fetcher
        .fetch(
            &FetchRequest::new(
                u(&format!("http://127.0.0.1:{port}/")),
                Destination::Document,
            ),
            &cancel,
        )
        .unwrap();
    let canceller = {
        let cancel = cancel.clone();
        thread::spawn(move || {
            thread::sleep(Duration::from_millis(200));
            cancel.cancel();
        })
    };
    let started = Instant::now();
    let err = resp
        .read_limited(
            1024 * 1024,
            Instant::now() + Duration::from_secs(60),
            &cancel,
        )
        .unwrap_err();
    assert_eq!(err, FetchError::Cancelled);
    assert!(started.elapsed() < Duration::from_secs(10));
    canceller.join().unwrap();
    drop(resp);
    server.join().unwrap();
}

#[test]
fn a_cancelled_token_fails_before_connecting() {
    let cancel = CancelToken::new();
    cancel.cancel();
    let err = HttpFetcher::new()
        .fetch(
            &FetchRequest::new(u("http://127.0.0.1:9/"), Destination::Document),
            &cancel,
        )
        .unwrap_err();
    assert_eq!(err, FetchError::Cancelled);
}

#[test]
fn connection_refused_is_a_network_error() {
    let port = {
        let l = TcpListener::bind("127.0.0.1:0").unwrap();
        l.local_addr().unwrap().port()
    };
    let err = fetch(&format!("http://127.0.0.1:{port}/")).unwrap_err();
    assert!(matches!(err, FetchError::Network(_)), "{err:?}");
}

#[test]
fn non_http_schemes_are_refused_by_the_fetcher() {
    let err = fetch("file:///etc/passwd").unwrap_err();
    assert!(matches!(err, FetchError::Network(_)), "{err:?}");
}

#[test]
fn https_to_a_plain_http_listener_fails() {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    let server = thread::spawn(move || {
        let (mut tcp, _) = listener.accept().unwrap();
        // Read the TLS ClientHello, answer with plain HTTP and hang up.
        let mut buf = [0u8; 1024];
        let _ = tcp.read(&mut buf);
        let _ = tcp.write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 5\r\n\r\nplain");
    });
    let err = fetch(&format!("https://127.0.0.1:{port}/")).unwrap_err();
    assert!(matches!(err, FetchError::Network(_)), "{err:?}");
    server.join().unwrap();
}

/// A TLS server with a self-signed certificate for 127.0.0.1 (test fixtures in `tests/data`,
/// generated with openssl, never trusted by anything). Verification must fail: there is no way
/// to turn it off.
#[test]
fn a_self_signed_certificate_fails_verification() {
    use rustls::pki_types::{CertificateDer, PrivateKeyDer};

    let cert = CertificateDer::from(include_bytes!("data/selfsigned_cert.der").to_vec());
    let key = PrivateKeyDer::try_from(include_bytes!("data/selfsigned_key.der").to_vec()).unwrap();
    #[allow(deprecated)]
    let provider = Arc::new(rustls::crypto::ring::default_provider());
    let config = Arc::new(
        rustls::ServerConfig::builder_with_provider(provider)
            .with_safe_default_protocol_versions()
            .unwrap()
            .with_no_client_auth()
            .with_single_cert(vec![cert], key)
            .unwrap(),
    );
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    let (served_tx, served_rx) = mpsc::channel();
    let server = thread::spawn(move || {
        let Ok((mut tcp, _)) = listener.accept() else {
            return;
        };
        let _ = tcp.set_read_timeout(Some(Duration::from_secs(10)));
        let mut conn = rustls::ServerConnection::new(config).unwrap();
        let mut tls = rustls::Stream::new(&mut conn, &mut tcp);
        let mut buf = [0u8; 1024];
        // The client aborts the handshake with an alert, so this read fails.
        let read = tls.read(&mut buf);
        let _ = served_tx.send(read.map(|n| n > 0).unwrap_or(false));
    });
    let err = fetch(&format!("https://127.0.0.1:{port}/")).unwrap_err();
    assert!(matches!(err, FetchError::Network(_)), "{err:?}");
    // Valid for 127.0.0.1 and not a CA, so the only fault is that nobody trusts the issuer.
    assert!(err.to_string().contains("UnknownIssuer"), "{err}");
    // The server never received an HTTP request.
    assert_eq!(served_rx.recv_timeout(Duration::from_secs(15)), Ok(false));
    server.join().unwrap();
}

/// Reads the head and the body (by `Content-Length`) of one request.
fn read_request_with_body(stream: &mut TcpStream) -> (String, Vec<u8>) {
    let head = read_request(stream);
    let len = head
        .lines()
        .find_map(|l| {
            l.to_ascii_lowercase()
                .strip_prefix("content-length:")
                .and_then(|v| v.trim().parse::<usize>().ok())
        })
        .unwrap_or(0);
    let mut body = vec![0u8; len];
    let _ = stream.read_exact(&mut body);
    (head, body)
}

#[test]
fn post_sends_body_content_type_and_origin() {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    let (tx, rx) = mpsc::channel();
    let server = thread::spawn(move || {
        let (mut stream, _) = listener.accept().unwrap();
        let seen = read_request_with_body(&mut stream);
        let _ = tx.send(seen);
        respond(
            &mut stream,
            "200 OK",
            &[("Content-Type", "text/plain".into())],
            b"posted",
        );
    });
    let mut req = FetchRequest::post(
        u(&format!("http://127.0.0.1:{port}/submit")),
        Destination::Document,
        b"a=1&b=%C3%A9".to_vec(),
        "application/x-www-form-urlencoded",
    );
    req.initiator = Some(lode_net::Origin::of(&u("https://example.test/")));
    // A caller-supplied Content-Type or Origin header does not override the request's.
    req.headers
        .push(("Content-Type".into(), "evil/type".into()));
    req.headers
        .push(("Origin".into(), "https://evil.test".into()));
    let mut resp = HttpFetcher::new().fetch(&req, &CancelToken::new()).unwrap();
    assert_eq!(read_all(&mut resp, 100).unwrap(), b"posted");
    let (head, body) = rx.recv_timeout(Duration::from_secs(10)).unwrap();
    server.join().unwrap();
    assert!(head.starts_with("POST /submit HTTP/1.1\r\n"), "{head}");
    let lower = head.to_ascii_lowercase();
    assert!(
        lower.contains("content-type: application/x-www-form-urlencoded\r\n"),
        "{head}"
    );
    assert!(!lower.contains("evil"), "{head}");
    assert!(lower.contains("origin: https://example.test\r\n"), "{head}");
    assert_eq!(body, b"a=1&b=%C3%A9");
}

#[test]
fn an_oversized_post_body_is_refused_before_connecting() {
    let req = FetchRequest::post(
        u("http://127.0.0.1:9/never"),
        Destination::Document,
        vec![b'a'; lode_net::limits::MAX_REQUEST_BODY_BYTES + 1],
        "text/plain",
    );
    let err = HttpFetcher::new()
        .fetch(&req, &CancelToken::new())
        .unwrap_err();
    assert!(matches!(err, FetchError::TooLarge { .. }), "{err:?}");
}

#[test]
fn a_post_redirected_with_303_is_fetched_with_get() {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    let (tx, rx) = mpsc::channel();
    let server = thread::spawn(move || {
        for i in 0..2 {
            let (mut stream, _) = listener.accept().unwrap();
            let seen = read_request_with_body(&mut stream);
            let _ = tx.send(seen);
            if i == 0 {
                respond(
                    &mut stream,
                    "303 See Other",
                    &[("Location", "/done".into())],
                    b"",
                );
            } else {
                respond(&mut stream, "200 OK", &[], b"ok");
            }
        }
    });
    let req = FetchRequest::post(
        u(&format!("http://127.0.0.1:{port}/submit")),
        Destination::Document,
        b"x=1".to_vec(),
        "application/x-www-form-urlencoded",
    );
    let limits = FetchLimits::new(100, CancelToken::new());
    let mut fin = fetch_with_redirects(
        &HttpFetcher::new(),
        req,
        PolicyContext::new(Initiator::Embedder),
        &mut |_| HopDecision::Follow,
        &limits,
    )
    .unwrap();
    assert_eq!(fin.read_body().unwrap(), b"ok");
    let (h1, b1) = rx.recv_timeout(Duration::from_secs(10)).unwrap();
    let (h2, b2) = rx.recv_timeout(Duration::from_secs(10)).unwrap();
    server.join().unwrap();
    assert!(h1.starts_with("POST /submit"), "{h1}");
    assert_eq!(b1, b"x=1");
    assert!(h2.starts_with("GET /done"), "{h2}");
    assert!(b2.is_empty());
    assert!(!h2.to_ascii_lowercase().contains("content-type"), "{h2}");
}

/// M3.12 review: a header name or value with CR, LF or NUL cannot split the request. The
/// request is refused before a connection is made.
#[test]
fn header_injection_is_refused_before_connecting() {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    listener.set_nonblocking(true).unwrap();
    let port = listener.local_addr().unwrap().port();
    let bad: [(&str, &str); 6] = [
        ("Accept", "text/html\r\nX-Injected: 1"),
        ("Accept", "text/html\nX-Injected: 1"),
        ("Accept", "a\0b"),
        ("X-A\r\nX-Injected", "1"),
        ("X A", "1"),
        ("", "1"),
    ];
    for (name, value) in bad {
        let mut req = FetchRequest::new(
            u(&format!("http://127.0.0.1:{port}/")),
            Destination::Document,
        );
        req.headers.push((name.into(), value.into()));
        let result = HttpFetcher::new().fetch(&req, &CancelToken::new());
        assert!(result.is_err(), "{name:?}: {value:?} was accepted");
    }
    assert!(
        listener.accept().is_err(),
        "a connection was made for a request with an injected header"
    );
}

/// M3.12 review: framing, hop-by-hop and credential headers the caller sets are dropped, and
/// the request line cannot be changed through the URL (CR/LF in a URL are removed by the URL
/// parser, so they never reach the wire).
#[test]
fn forbidden_request_headers_are_dropped() {
    let (port, rx, server) = serve(1, |s| respond(s, "200 OK", &[], b""));
    let mut req = FetchRequest::new(
        u(&format!(
            "http://127.0.0.1:{port}/a%0d%0aX-Injected:%201?q=a\r\nb"
        )),
        Destination::Document,
    );
    for (n, v) in [
        ("Host", "evil.test"),
        ("Transfer-Encoding", "chunked"),
        ("Content-Length", "5"),
        ("Connection", "upgrade"),
        ("Upgrade", "websocket"),
        ("TE", "trailers"),
        ("Keep-Alive", "9"),
        ("Proxy-Authorization", "Basic eA=="),
        ("Accept-Encoding", "identity"),
        ("Referer", "http://evil.test/"),
        ("Cookie", "a=b"),
        ("Sec-Fetch-Dest", "iframe"),
    ] {
        req.headers.push((n.into(), v.into()));
    }
    let mut resp = HttpFetcher::new().fetch(&req, &CancelToken::new()).unwrap();
    read_all(&mut resp, 10).unwrap();
    server.join().unwrap();
    let head = rx.recv().unwrap().to_ascii_lowercase();
    for bad in [
        "evil.test",
        "transfer-encoding",
        "content-length",
        "upgrade",
        "\r\nte:",
        "keep-alive",
        "proxy-authorization",
        "cookie",
        "sec-fetch-dest",
        "\r\nx-injected",
        "accept-encoding: identity",
    ] {
        assert!(!head.contains(bad), "{bad}: {head}");
    }
    assert!(
        head.contains(&format!("host: 127.0.0.1:{port}\r\n")),
        "{head}"
    );
}

/// M3.12 review: a cross-origin redirect never carries credentials from the first URL, nor an
/// `Authorization` that a script set, and the `Referer` of the second hop has none either.
#[test]
fn credentials_do_not_follow_a_cross_origin_redirect() {
    let (port_b, rx_b, server_b) = serve(1, |s| respond(s, "200 OK", &[], b"ok"));
    let (port_a, rx_a, server_a) = serve(1, move |s| {
        respond(
            s,
            "302 Found",
            &[("Location", format!("http://localhost:{port_b}/next"))],
            b"",
        )
    });
    let source = u("http://user:secret@127.0.0.1:1/page?token=1#f");
    let mut req = FetchRequest::new(
        u(&format!("http://user:secret@127.0.0.1:{port_a}/start")),
        Destination::Image,
    );
    req.headers
        .push(("Authorization".into(), "Bearer leak".into()));
    let mut ctx = PolicyContext::new(Initiator::Embedder);
    ctx.referrer_source = Some(&source);
    let limits = FetchLimits::new(100, CancelToken::new());
    let mut fin = fetch_with_redirects(
        &HttpFetcher::new(),
        req,
        ctx,
        &mut |_| HopDecision::Follow,
        &limits,
    )
    .unwrap();
    assert_eq!(fin.read_body().unwrap(), b"ok");
    server_a.join().unwrap();
    server_b.join().unwrap();
    for (head, first) in [(rx_a.recv().unwrap(), true), (rx_b.recv().unwrap(), false)] {
        let head = head.to_ascii_lowercase();
        assert_eq!(head.contains("authorization: bearer leak"), first, "{head}");
        assert_eq!(head.contains("authorization"), first, "{head}");
        assert!(
            !head.contains("secret") && !head.contains("user:"),
            "{head}"
        );
        assert!(!head.contains("token=1"), "{head}");
    }
}

#[test]
fn connect_transport_preserves_methods_and_preflight_never_sends_or_stores_cookies() {
    use lode_net::{CookieJar, CredentialsMode, Method, Origin};
    let jar = CookieJar::new();
    let client = HttpFetcher::new().with_cookie_jar(jar.clone());
    for method in [
        Method::Head,
        Method::Options,
        Method::Put,
        Method::Patch,
        Method::Delete,
    ] {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let uri = u(&format!("http://{}/test", listener.local_addr().unwrap()));
        let server = thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            let request = read_request_with_body(&mut stream);
            respond(
                &mut stream,
                "200 OK",
                &[("Set-Cookie", "server=value".into())],
                b"",
            );
            request
        });
        let mut req = FetchRequest::new(uri.clone(), Destination::Connect);
        jar.store_response(&uri, &["session=hidden"]);
        req.method = method;
        req.initiator = Some(Origin::of(&uri));
        req.credentials = CredentialsMode::Omit;
        if method == Method::Options {
            req.cors_tainting = true;
            req.headers
                .push(("Access-Control-Request-Method".into(), "PUT".into()));
        }
        if matches!(method, Method::Put | Method::Delete | Method::Patch) {
            req.body = Some(b"test".to_vec());
            req.content_type = Some("text/plain".into());
        }
        client.fetch(&req, &CancelToken::new()).unwrap();
        let (head, body) = server.join().unwrap();
        assert!(
            head.starts_with(&format!("{} /test HTTP/1.1", method.as_str())),
            "{head}"
        );
        let lower = head.to_ascii_lowercase();
        assert!(!lower.contains("cookie:"));
        assert_eq!(body, req.body.unwrap_or_default());
        if method == Method::Options {
            assert!(lower.contains("access-control-request-method: put"));
            assert!(lower.contains("origin: http://127.0.0.1:"));
        }
        assert_eq!(jar.len(), 1);
    }
}

#[test]
fn resource_timing_counts_the_encoded_and_the_decoded_body() {
    let text = "hello timing ".repeat(100);
    let body = gzip(text.as_bytes());
    let encoded = body.len() as u64;
    let (port, _rx, server) = serve(1, move |s| {
        respond(s, "200 OK", &[("Content-Encoding", "gzip".into())], &body);
    });
    let url = u(&format!("http://127.0.0.1:{port}/"));
    let mut fin = fetch_with_redirects(
        &HttpFetcher::new(),
        FetchRequest::new(url.clone(), Destination::Image),
        PolicyContext::new(Initiator::Embedder),
        &mut |_| HopDecision::Follow,
        &FetchLimits::new(1 << 20, CancelToken::new()),
    )
    .unwrap();
    assert_eq!(fin.read_body().unwrap(), text.as_bytes());
    // No request origin: only `*` could allow timing. The check is still on the sizes'
    // source, so read them with an allowed request below.
    assert!(!fin.timing().timing_allow_passed());
    server.join().unwrap();

    let body = gzip(text.as_bytes());
    let (port, _rx, server) = serve(1, move |s| {
        respond(
            s,
            "200 OK",
            &[
                ("Content-Encoding", "gzip".into()),
                ("Timing-Allow-Origin", "*".into()),
            ],
            &body,
        );
    });
    let url = u(&format!("http://127.0.0.1:{port}/"));
    let mut req = FetchRequest::new(url.clone(), Destination::Image);
    req.initiator = Some(lode_net::Origin::of(&url));
    let mut fin = fetch_with_redirects(
        &HttpFetcher::new(),
        req,
        PolicyContext::new(Initiator::Embedder),
        &mut |_| HopDecision::Follow,
        &FetchLimits::new(1 << 20, CancelToken::new()),
    )
    .unwrap();
    fin.read_body().unwrap();
    let r = fin.timing().report(Instant::now());
    assert_eq!(r.encoded_body_size, encoded);
    assert_eq!(r.decoded_body_size, text.len() as u64);
    assert_eq!(r.transfer_size, encoded + 300);
    let p = r.phases.unwrap();
    assert!(!p.secure);
    assert!(p.request_start <= p.response_start && p.response_start <= r.end);
    server.join().unwrap();
}

/// The connection of a redirect takes the request that it leads to, unless the redirect does
/// not say how long its body is: that one is not waited for.
#[test]
fn a_redirect_keeps_its_connection() {
    for (length, connections) in [("Content-Length: 5\r\n", 1), ("", 2)] {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let start = u(&format!("http://{}/start", listener.local_addr().unwrap()));
        let server = thread::spawn(move || {
            for accepted in 1.. {
                let (mut stream, _) = listener.accept().unwrap();
                loop {
                    let request = read_request(&mut stream);
                    if request.starts_with("GET /start ") {
                        let head = format!("HTTP/1.1 302 Found\r\nLocation: /end\r\n{length}\r\n");
                        stream.write_all(head.as_bytes()).unwrap();
                        stream.write_all(b"moved").unwrap();
                        if length.is_empty() {
                            // It stays open.
                            thread::spawn(move || stream.read(&mut [0]));
                            break;
                        }
                    } else if request.starts_with("GET /end ") {
                        let answer = b"HTTP/1.1 200 OK\r\nContent-Length: 2\r\n\r\nok";
                        stream.write_all(answer).unwrap();
                        return accepted;
                    } else {
                        break;
                    }
                }
            }
            0
        });
        let mut end = fetch_with_redirects(
            &HttpFetcher::new(),
            FetchRequest::new(start, Destination::Document),
            PolicyContext::new(Initiator::Embedder),
            &mut |_| HopDecision::Follow,
            &FetchLimits::new(100, CancelToken::new()),
        )
        .unwrap();
        assert_eq!(end.read_body().unwrap(), b"ok");
        assert_eq!(server.join().unwrap(), connections);
    }
}
