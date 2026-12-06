//! Request modes and the CORS check through the redirect driver (`MockFetcher`), and the
//! `Origin` header and credentials mode of `HttpFetcher` over local sockets.

use lode_net::cors::CorsError;
use lode_net::redirect::{
    FetchLimits, FinalResponse, HopDecision, PolicyContext, RedirectHop, fetch_with_redirects,
};
use lode_net::{
    CancelToken, CredentialsMode, Destination, FetchError, FetchRequest, Initiator, MockFetcher,
    Origin, RequestMode, Url,
};

fn u(s: &str) -> Url {
    Url::parse(s).unwrap()
}

const PAGE: &str = "https://a.test/page";

fn font_req(url: &str, mode: RequestMode, creds: CredentialsMode) -> FetchRequest {
    let mut r = FetchRequest::new(u(url), Destination::Font);
    r.initiator = Some(Origin::of(&u(PAGE)));
    r.mode = mode;
    r.credentials = creds;
    r
}

fn run(m: &MockFetcher, req: FetchRequest) -> Result<FinalResponse, FetchError> {
    let page = u(PAGE);
    fetch_with_redirects(
        m,
        req,
        PolicyContext::new(Initiator::Document(&page)),
        &mut |_: &RedirectHop<'_>| HopDecision::Follow,
        &FetchLimits::new(1024, CancelToken::new()),
    )
}

fn cors(url: &str, creds: CredentialsMode) -> FetchRequest {
    font_req(url, RequestMode::Cors, creds)
}

fn cors_err(r: Result<FinalResponse, FetchError>) -> CorsError {
    match r {
        Err(FetchError::Cors(e)) => e,
        other => panic!("expected a CORS error, got {other:?}"),
    }
}

#[test]
fn defaults_keep_the_old_behaviour() {
    let doc = FetchRequest::new(u(PAGE), Destination::Document);
    assert_eq!(doc.mode, RequestMode::Navigate);
    let font = FetchRequest::new(u(PAGE), Destination::Font);
    assert_eq!(font.mode, RequestMode::NoCors);
    assert_eq!(font.credentials, CredentialsMode::Include);
    // No-cors cross-origin: no CORS check, no Origin header.
    let m = MockFetcher::new();
    m.respond("https://b.test/f", 200, &[], b"x");
    run(
        &m,
        font_req(
            "https://b.test/f",
            RequestMode::NoCors,
            CredentialsMode::Include,
        ),
    )
    .unwrap();
    assert_eq!(m.calls()[0].origin_header(), None);
}

#[test]
fn cors_cross_origin_needs_allow_origin_and_sends_origin() {
    let m = MockFetcher::new();
    m.respond("https://b.test/none", 200, &[], b"x");
    m.respond(
        "https://b.test/star",
        200,
        &[("Access-Control-Allow-Origin", "*")],
        b"x",
    );
    m.respond(
        "https://b.test/exact",
        200,
        &[("Access-Control-Allow-Origin", "https://a.test")],
        b"x",
    );
    m.respond(
        "https://b.test/other",
        200,
        &[("Access-Control-Allow-Origin", "https://c.test")],
        b"x",
    );
    m.respond(
        "https://b.test/dup",
        200,
        &[
            ("Access-Control-Allow-Origin", "https://a.test"),
            ("Access-Control-Allow-Origin", "https://a.test"),
        ],
        b"x",
    );
    let omit = CredentialsMode::SameOrigin;
    assert_eq!(
        cors_err(run(&m, cors("https://b.test/none", omit))),
        CorsError::MissingAllowOrigin
    );
    run(&m, cors("https://b.test/star", omit)).unwrap();
    run(&m, cors("https://b.test/exact", omit)).unwrap();
    assert!(matches!(
        cors_err(run(&m, cors("https://b.test/other", omit))),
        CorsError::OriginMismatch { .. }
    ));
    assert_eq!(
        cors_err(run(&m, cors("https://b.test/dup", omit))),
        CorsError::MultipleAllowOrigin
    );
    for call in m.calls() {
        assert_eq!(call.origin_header().as_deref(), Some("https://a.test"));
    }
}

#[test]
fn a_failed_check_applies_to_error_statuses_too() {
    let m = MockFetcher::new();
    m.respond("https://b.test/404", 404, &[], b"");
    assert_eq!(
        cors_err(run(&m, cors("https://b.test/404", CredentialsMode::Omit))),
        CorsError::MissingAllowOrigin
    );
}

#[test]
fn credentials_need_a_specific_origin_and_allow_credentials() {
    let m = MockFetcher::new();
    m.respond(
        "https://b.test/star",
        200,
        &[("Access-Control-Allow-Origin", "*")],
        b"x",
    );
    m.respond(
        "https://b.test/noacac",
        200,
        &[("Access-Control-Allow-Origin", "https://a.test")],
        b"x",
    );
    m.respond(
        "https://b.test/ok",
        200,
        &[
            ("Access-Control-Allow-Origin", "https://a.test"),
            ("Access-Control-Allow-Credentials", "true"),
        ],
        b"x",
    );
    let inc = CredentialsMode::Include;
    assert_eq!(
        cors_err(run(&m, cors("https://b.test/star", inc))),
        CorsError::WildcardWithCredentials
    );
    assert_eq!(
        cors_err(run(&m, cors("https://b.test/noacac", inc))),
        CorsError::MissingAllowCredentials
    );
    run(&m, cors("https://b.test/ok", inc)).unwrap();
    // `same-origin` credentials is not `include`: a wildcard is fine.
    run(&m, cors("https://b.test/star", CredentialsMode::SameOrigin)).unwrap();
}

#[test]
fn same_origin_cors_requests_need_nothing() {
    let m = MockFetcher::new();
    m.respond("https://a.test/f", 200, &[], b"x");
    run(&m, cors("https://a.test/f", CredentialsMode::Include)).unwrap();
    assert_eq!(m.calls()[0].origin_header(), None);
}

#[test]
fn a_cors_request_without_an_initiator_fails() {
    let m = MockFetcher::new();
    m.respond(
        "https://b.test/f",
        200,
        &[("Access-Control-Allow-Origin", "*")],
        b"",
    );
    let mut r = cors("https://b.test/f", CredentialsMode::Omit);
    r.initiator = None;
    assert_eq!(cors_err(run(&m, r)), CorsError::NoRequestOrigin);
    assert!(m.calls().is_empty());
}

#[test]
fn same_origin_mode_refuses_cross_origin_urls_and_hops() {
    let m = MockFetcher::new();
    m.respond("https://a.test/f", 200, &[], b"x");
    m.respond("https://b.test/f", 200, &[], b"x");
    m.respond(
        "https://a.test/r",
        302,
        &[("Location", "https://b.test/f")],
        b"",
    );
    run(
        &m,
        font_req(
            "https://a.test/f",
            RequestMode::SameOrigin,
            CredentialsMode::Include,
        ),
    )
    .unwrap();
    assert_eq!(
        cors_err(run(
            &m,
            font_req(
                "https://b.test/f",
                RequestMode::SameOrigin,
                CredentialsMode::Include
            )
        )),
        CorsError::NotSameOrigin
    );
    assert_eq!(
        cors_err(run(
            &m,
            font_req(
                "https://a.test/r",
                RequestMode::SameOrigin,
                CredentialsMode::Include
            )
        )),
        CorsError::NotSameOrigin
    );
    // The cross-origin hop was never requested.
    assert!(m.calls().iter().all(|c| c.url.host_str() != Some("b.test")));
}

#[test]
fn every_hop_of_a_cross_origin_redirect_is_checked() {
    let m = MockFetcher::new();
    // The redirect response itself must pass the check.
    m.respond(
        "https://b.test/r1",
        302,
        &[("Location", "https://b.test/f")],
        b"",
    );
    m.respond(
        "https://b.test/f",
        200,
        &[("Access-Control-Allow-Origin", "https://a.test")],
        b"x",
    );
    assert_eq!(
        cors_err(run(&m, cors("https://b.test/r1", CredentialsMode::Omit))),
        CorsError::MissingAllowOrigin
    );
    assert_eq!(m.calls().len(), 1);
    // With the header on the redirect and the final response it passes.
    let m = MockFetcher::new();
    m.respond(
        "https://b.test/r1",
        302,
        &[
            ("Location", "https://b.test/f"),
            ("Access-Control-Allow-Origin", "https://a.test"),
        ],
        b"",
    );
    m.respond(
        "https://b.test/f",
        200,
        &[("Access-Control-Allow-Origin", "https://a.test")],
        b"x",
    );
    run(&m, cors("https://b.test/r1", CredentialsMode::Omit)).unwrap();
    // The final response without the header fails.
    let m = MockFetcher::new();
    m.respond(
        "https://b.test/r1",
        302,
        &[
            ("Location", "https://b.test/f"),
            ("Access-Control-Allow-Origin", "*"),
        ],
        b"",
    );
    m.respond("https://b.test/f", 200, &[], b"x");
    assert_eq!(
        cors_err(run(&m, cors("https://b.test/r1", CredentialsMode::Omit))),
        CorsError::MissingAllowOrigin
    );
}

#[test]
fn a_same_origin_start_that_leaves_the_origin_is_checked_from_then_on() {
    let m = MockFetcher::new();
    m.respond(
        "https://a.test/r",
        302,
        &[("Location", "https://b.test/f")],
        b"",
    );
    m.respond("https://b.test/f", 200, &[], b"x");
    assert_eq!(
        cors_err(run(&m, cors("https://a.test/r", CredentialsMode::Omit))),
        CorsError::MissingAllowOrigin
    );
    let calls = m.calls();
    // The same-origin hop sent no Origin, the cross-origin one did (not tainted: it came from `a`).
    assert_eq!(calls[0].origin_header(), None);
    assert_eq!(calls[1].origin_header().as_deref(), Some("https://a.test"));
}

#[test]
fn a_cross_origin_redirect_chain_sends_origin_null_and_needs_null() {
    let m = MockFetcher::new();
    m.respond(
        "https://b.test/r",
        302,
        &[
            ("Location", "https://c.test/f"),
            ("Access-Control-Allow-Origin", "*"),
        ],
        b"",
    );
    m.respond(
        "https://c.test/f",
        200,
        &[("Access-Control-Allow-Origin", "https://a.test")],
        b"x",
    );
    let err = cors_err(run(&m, cors("https://b.test/r", CredentialsMode::Omit)));
    assert!(matches!(err, CorsError::OriginMismatch { .. }), "{err:?}");
    let calls = m.calls();
    assert_eq!(calls[0].origin_header().as_deref(), Some("https://a.test"));
    assert_eq!(calls[1].origin_header().as_deref(), Some("null"));
    // `*` and `null` pass.
    for allow in ["*", "null"] {
        let m = MockFetcher::new();
        m.respond(
            "https://b.test/r",
            302,
            &[
                ("Location", "https://c.test/f"),
                ("Access-Control-Allow-Origin", "*"),
            ],
            b"",
        );
        m.respond(
            "https://c.test/f",
            200,
            &[("Access-Control-Allow-Origin", allow)],
            b"x",
        );
        run(&m, cors("https://b.test/r", CredentialsMode::Omit)).unwrap();
    }
}

#[test]
fn a_redirect_to_a_url_with_credentials_fails_in_cors_mode() {
    let m = MockFetcher::new();
    m.respond(
        "https://b.test/r",
        302,
        &[
            ("Location", "https://user:pw@b.test/f"),
            ("Access-Control-Allow-Origin", "*"),
        ],
        b"",
    );
    m.respond(
        "https://user:pw@b.test/f",
        200,
        &[("Access-Control-Allow-Origin", "*")],
        b"",
    );
    assert_eq!(
        cors_err(run(&m, cors("https://b.test/r", CredentialsMode::Omit))),
        CorsError::CredentialsInRedirect
    );
    // The same chain in no-cors mode is followed.
    run(
        &m,
        font_req(
            "https://b.test/r",
            RequestMode::NoCors,
            CredentialsMode::Include,
        ),
    )
    .unwrap();
}

#[cfg(feature = "http-client")]
mod sockets {
    use std::io::{Read, Write};
    use std::net::{TcpListener, TcpStream};
    use std::sync::mpsc;
    use std::thread::{self, JoinHandle};

    use lode_net::{CancelToken, CookieJar, HttpFetcher};

    use super::*;

    fn read_head(stream: &mut TcpStream) -> String {
        let mut head = Vec::new();
        let mut b = [0u8; 1];
        while !head.ends_with(b"\r\n\r\n") {
            match stream.read(&mut b) {
                Ok(1) => head.push(b[0]),
                _ => break,
            }
        }
        String::from_utf8_lossy(&head).into_owned()
    }

    fn serve(
        connections: usize,
        headers: &'static [&'static str],
    ) -> (u16, mpsc::Receiver<String>, JoinHandle<()>) {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let (tx, rx) = mpsc::channel();
        let h = thread::spawn(move || {
            for _ in 0..connections {
                let Ok((mut s, _)) = listener.accept() else {
                    return;
                };
                let _ = tx.send(read_head(&mut s));
                let mut out = String::from("HTTP/1.1 200 OK\r\nConnection: close\r\n");
                for h in headers {
                    out.push_str(h);
                    out.push_str("\r\n");
                }
                out.push_str("Content-Length: 1\r\n\r\nx");
                let _ = s.write_all(out.as_bytes());
            }
        });
        (port, rx, h)
    }

    fn header(head: &str, name: &str) -> Option<String> {
        head.lines().find_map(|l| {
            let (n, v) = l.split_once(": ")?;
            n.eq_ignore_ascii_case(name).then(|| v.to_string())
        })
    }

    fn req(url: &str, init: &str, mode: RequestMode, c: CredentialsMode) -> FetchRequest {
        let mut r = FetchRequest::new(u(url), Destination::Font);
        r.initiator = Some(Origin::of(&u(init)));
        r.mode = mode;
        r.credentials = c;
        r
    }

    /// Runs the request through the redirect driver with an `HttpFetcher`.
    fn go(f: &HttpFetcher, r: FetchRequest) -> Result<FinalResponse, FetchError> {
        let top = r
            .top_level_url
            .clone()
            .unwrap_or_else(|| u("http://127.0.0.1/"));
        fetch_with_redirects(
            f,
            r,
            PolicyContext::new(Initiator::Document(&top)),
            &mut |_: &RedirectHop<'_>| HopDecision::Follow,
            &FetchLimits::new(1024, CancelToken::new()),
        )
    }

    #[test]
    fn origin_is_sent_for_cross_origin_cors_requests_only() {
        let (port, rx, server) = serve(3, &["Access-Control-Allow-Origin: *"]);
        let url = format!("http://127.0.0.1:{port}/f");
        let f = HttpFetcher::new();
        let page = "http://localhost:1/";
        go(
            &f,
            req(&url, page, RequestMode::Cors, CredentialsMode::Omit),
        )
        .unwrap();
        go(
            &f,
            req(&url, page, RequestMode::NoCors, CredentialsMode::Include),
        )
        .unwrap();
        // Same-origin cors: no Origin.
        go(
            &f,
            req(
                &url,
                &format!("http://127.0.0.1:{port}/"),
                RequestMode::Cors,
                CredentialsMode::Omit,
            ),
        )
        .unwrap();
        server.join().unwrap();
        assert_eq!(
            header(&rx.recv().unwrap(), "origin").as_deref(),
            Some("http://localhost:1")
        );
        assert_eq!(header(&rx.recv().unwrap(), "origin"), None);
        assert_eq!(header(&rx.recv().unwrap(), "origin"), None);
    }

    #[test]
    fn an_opaque_initiator_sends_origin_null() {
        let (port, rx, server) = serve(1, &["Access-Control-Allow-Origin: null"]);
        let mut r = FetchRequest::new(u(&format!("http://127.0.0.1:{port}/f")), Destination::Font);
        r.initiator = Some(Origin::opaque());
        r.mode = RequestMode::Cors;
        r.credentials = CredentialsMode::Omit;
        go(&HttpFetcher::new(), r).unwrap();
        server.join().unwrap();
        assert_eq!(
            header(&rx.recv().unwrap(), "origin").as_deref(),
            Some("null")
        );
    }

    #[test]
    fn credentials_mode_controls_cookies() {
        let (port, rx, server) = serve(
            3,
            &[
                "Access-Control-Allow-Origin: http://127.0.0.1:1",
                "Access-Control-Allow-Credentials: true",
                "Set-Cookie: set=1; Path=/",
            ],
        );
        let url = format!("http://127.0.0.1:{port}/f");
        let jar = CookieJar::new();
        jar.store_response(&u(&url), &["sid=abc; Path=/"]);
        let f = HttpFetcher::new().with_cookie_jar(jar.clone());
        // The page is another origin of the same site (same host), so the jar's own
        // third-party policy allows cookies and only the credentials mode decides.
        let mk = |c: CredentialsMode| {
            let mut r = req(&url, "http://127.0.0.1:1/", RequestMode::Cors, c);
            r.top_level_url = Some(u("http://127.0.0.1:1/"));
            r
        };
        go(&f, mk(CredentialsMode::Omit)).unwrap();
        go(&f, mk(CredentialsMode::SameOrigin)).unwrap();
        // Neither stored the response's cookie.
        assert_eq!(jar.list().len(), 1);
        go(&f, mk(CredentialsMode::Include)).unwrap();
        server.join().unwrap();
        assert_eq!(header(&rx.recv().unwrap(), "cookie"), None);
        assert_eq!(header(&rx.recv().unwrap(), "cookie"), None);
        assert_eq!(
            header(&rx.recv().unwrap(), "cookie").as_deref(),
            Some("sid=abc")
        );
        assert_eq!(jar.list().len(), 2);
    }

    #[test]
    fn same_origin_credentials_send_cookies_to_the_same_origin() {
        let (port, rx, server) = serve(1, &[]);
        let url = format!("http://127.0.0.1:{port}/f");
        let jar = CookieJar::new();
        jar.store_response(&u(&url), &["sid=abc; Path=/"]);
        let f = HttpFetcher::new().with_cookie_jar(jar);
        let mut r = req(
            &url,
            &format!("http://127.0.0.1:{port}/"),
            RequestMode::Cors,
            CredentialsMode::SameOrigin,
        );
        r.top_level_url = Some(u(&format!("http://127.0.0.1:{port}/")));
        go(&f, r).unwrap();
        server.join().unwrap();
        assert_eq!(
            header(&rx.recv().unwrap(), "cookie").as_deref(),
            Some("sid=abc")
        );
    }
}
