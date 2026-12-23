//! `CachingFetcher` around `HttpFetcher` against local `TcpListener` servers that count the
//! requests they get. No test touches the network.
#![cfg(feature = "http-client")]

use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant};

use lode_net::redirect::{FetchLimits, HopDecision, PolicyContext, fetch_with_redirects};
use lode_net::{
    CacheLimits, CacheMode, CachingFetcher, CancelToken, Destination, FetchRequest, FetchResponse,
    Fetcher, HttpCache, HttpFetcher, Initiator, Url,
};

fn u(s: &str) -> Url {
    Url::parse(s).unwrap()
}

/// What the test server answers.
struct Reply {
    status: &'static str,
    headers: Vec<(&'static str, String)>,
    body: Vec<u8>,
}

fn reply(status: &'static str, headers: &[(&'static str, &str)], body: &[u8]) -> Reply {
    Reply {
        status,
        headers: headers.iter().map(|(n, v)| (*n, (*v).to_owned())).collect(),
        body: body.to_vec(),
    }
}

struct Server {
    port: u16,
    count: Arc<AtomicUsize>,
    heads: Arc<Mutex<Vec<String>>>,
}

impl Server {
    fn url(&self, path: &str) -> Url {
        u(&format!("http://127.0.0.1:{}{path}", self.port))
    }
    fn requests(&self) -> usize {
        self.count.load(Ordering::SeqCst)
    }
    fn head(&self, i: usize) -> String {
        self.heads.lock().unwrap()[i].clone()
    }
}

fn read_head(stream: &mut TcpStream) -> String {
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

/// Serves connections one at a time until the process ends; `handler` gets the request head and
/// the 0-based request number. A `POST` body is read (it is small) before answering.
fn serve<F>(handler: F) -> Server
where
    F: Fn(&str, usize) -> Reply + Send + 'static,
{
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    let count = Arc::new(AtomicUsize::new(0));
    let heads = Arc::new(Mutex::new(Vec::new()));
    let (c, hs) = (Arc::clone(&count), Arc::clone(&heads));
    thread::spawn(move || {
        while let Ok((mut stream, _)) = listener.accept() {
            let head = read_head(&mut stream);
            if head.is_empty() {
                continue;
            }
            if let Some(len) = head
                .lines()
                .find_map(|l| {
                    l.to_ascii_lowercase()
                        .strip_prefix("content-length:")
                        .map(str::to_owned)
                })
                .and_then(|v| v.trim().parse::<usize>().ok())
            {
                let mut body = vec![0u8; len];
                let _ = stream.read_exact(&mut body);
            }
            let n = c.fetch_add(1, Ordering::SeqCst);
            hs.lock().unwrap().push(head.clone());
            let r = handler(&head, n);
            let mut out = format!("HTTP/1.1 {}\r\nConnection: close\r\n", r.status);
            for (name, v) in &r.headers {
                out.push_str(&format!("{name}: {v}\r\n"));
            }
            out.push_str(&format!("Content-Length: {}\r\n\r\n", r.body.len()));
            let _ = stream.write_all(out.as_bytes());
            let _ = stream.write_all(&r.body);
            let _ = stream.flush();
        }
    });
    Server { port, count, heads }
}

fn fetcher() -> CachingFetcher<HttpFetcher> {
    CachingFetcher::new(HttpFetcher::new())
}

fn get(f: &impl Fetcher, req: &FetchRequest) -> (u16, Vec<u8>) {
    let mut r: FetchResponse = f.fetch(req, &CancelToken::new()).unwrap();
    let body = r
        .read_limited(
            64 * 1024 * 1024,
            Instant::now() + Duration::from_secs(30),
            &CancelToken::new(),
        )
        .unwrap();
    (r.status, body)
}

fn doc(url: Url) -> FetchRequest {
    FetchRequest::new(url, Destination::Document)
}

#[test]
fn a_max_age_response_is_served_from_the_cache_without_a_request() {
    let s = serve(|_, _| reply("200 OK", &[("Cache-Control", "max-age=3600")], b"one"));
    let f = fetcher();
    assert_eq!(get(&f, &doc(s.url("/a"))), (200, b"one".to_vec()));
    assert_eq!(get(&f, &doc(s.url("/a#frag"))), (200, b"one".to_vec()));
    assert_eq!(s.requests(), 1);
    let st = f.cache().stats();
    assert_eq!((st.hits, st.misses, st.stores), (1, 1, 1));
    // Another path is another entry.
    get(&f, &doc(s.url("/b")));
    assert_eq!(s.requests(), 2);
}

#[test]
fn the_cache_is_partitioned_by_top_level_site() {
    let s = serve(|_, _| reply("200 OK", &[("Cache-Control", "max-age=3600")], b"one"));
    let f = fetcher();
    let from = |top: &str| {
        let mut r = FetchRequest::new(s.url("/shared.png"), Destination::Image);
        r.top_level_url = Some(u(top));
        r
    };
    get(&f, &from("https://a.test/page"));
    // The same site (another path or port) hits the entry; another site does not see it.
    get(&f, &from("https://a.test:8443/other"));
    assert_eq!(s.requests(), 1);
    get(&f, &from("https://b.test/"));
    assert_eq!(s.requests(), 2);
    get(&f, &from("http://a.test/"));
    assert_eq!(s.requests(), 3);
    // A request without a top-level URL has its own partition.
    get(&f, &doc(s.url("/shared.png")));
    assert_eq!(s.requests(), 4);
    get(&f, &from("https://b.test/again"));
    assert_eq!(s.requests(), 4);
}

#[test]
fn a_stale_etag_response_is_revalidated_with_a_conditional_request() {
    let s = serve(|head, n| {
        if n == 0 {
            reply(
                "200 OK",
                &[
                    ("Cache-Control", "max-age=0"),
                    ("ETag", "\"v1\""),
                    ("X-Gen", "first"),
                ],
                b"stored body",
            )
        } else {
            assert!(
                head.to_ascii_lowercase().contains("if-none-match: \"v1\""),
                "{head}"
            );
            reply(
                "304 Not Modified",
                &[
                    ("ETag", "\"v1\""),
                    ("Cache-Control", "max-age=3600"),
                    ("X-Gen", "second"),
                ],
                b"",
            )
        }
    });
    let f = fetcher();
    let url = s.url("/doc");
    assert_eq!(get(&f, &doc(url.clone())), (200, b"stored body".to_vec()));
    let r = f.fetch(&doc(url.clone()), &CancelToken::new()).unwrap();
    assert_eq!(r.status, 200, "the 304 is not shown to the caller");
    assert_eq!(r.header("x-gen"), Some("second"));
    assert_eq!(s.requests(), 2);
    let st = f.cache().stats();
    assert_eq!((st.revalidations, st.revalidated), (1, 1));
    // The 304 renewed the lifetime: the third fetch needs no request.
    assert_eq!(get(&f, &doc(url)), (200, b"stored body".to_vec()));
    assert_eq!(s.requests(), 2);
}

#[test]
fn a_200_to_a_conditional_request_replaces_the_entry() {
    let s = serve(|_, n| {
        let body: &[u8] = if n == 0 { b"old" } else { b"new" };
        reply(
            "200 OK",
            &[
                ("Cache-Control", "max-age=0"),
                ("ETag", if n == 0 { "\"1\"" } else { "\"2\"" }),
            ],
            body,
        )
    });
    let f = fetcher();
    let url = s.url("/");
    assert_eq!(get(&f, &doc(url.clone())).1, b"old");
    assert_eq!(get(&f, &doc(url.clone())).1, b"new");
    assert!(
        s.head(1)
            .to_ascii_lowercase()
            .contains("if-none-match: \"1\"")
    );
    assert_eq!(get(&f, &doc(url)).1, b"new");
    assert!(
        s.head(2)
            .to_ascii_lowercase()
            .contains("if-none-match: \"2\"")
    );
}

#[test]
fn no_store_is_never_cached() {
    let s = serve(|_, _| {
        reply(
            "200 OK",
            &[("Cache-Control", "no-store, max-age=3600")],
            b"x",
        )
    });
    let f = fetcher();
    get(&f, &doc(s.url("/")));
    get(&f, &doc(s.url("/")));
    assert_eq!(s.requests(), 2);
    assert!(f.cache().is_empty());
    // The same for a request that says no-store.
    let s = serve(|_, _| reply("200 OK", &[("Cache-Control", "max-age=3600")], b"x"));
    let mut req = doc(s.url("/"));
    req.headers
        .push(("Cache-Control".into(), "no-store".into()));
    get(&f, &req);
    get(&f, &req);
    assert_eq!(s.requests(), 2);
    assert!(f.cache().is_empty());
}

#[test]
fn vary_keeps_variants_apart_and_star_is_never_served() {
    let s = serve(|head, _| {
        let lang = if head.to_ascii_lowercase().contains("accept-language: de") {
            "hallo"
        } else {
            "hello"
        };
        reply(
            "200 OK",
            &[
                ("Cache-Control", "max-age=3600"),
                ("Vary", "Accept-Language"),
            ],
            lang.as_bytes(),
        )
    });
    let f = fetcher();
    let with = |lang: &str| {
        let mut r = doc(s.url("/"));
        r.headers.push(("Accept-Language".into(), lang.into()));
        r
    };
    assert_eq!(get(&f, &with("de")).1, b"hallo");
    assert_eq!(get(&f, &with("en")).1, b"hello");
    assert_eq!(get(&f, &with("de")).1, b"hallo");
    assert_eq!(get(&f, &with("en")).1, b"hello");
    assert_eq!(s.requests(), 2);

    let star = serve(|_, n| {
        reply(
            "200 OK",
            &[("Cache-Control", "max-age=3600"), ("Vary", "*")],
            format!("{n}").as_bytes(),
        )
    });
    assert_eq!(get(&f, &doc(star.url("/"))).1, b"0");
    assert_eq!(get(&f, &doc(star.url("/"))).1, b"1");
    assert_eq!(star.requests(), 2);
}

#[test]
fn reload_bypasses_or_validates() {
    let s = serve(|head, n| {
        if head.to_ascii_lowercase().contains("if-none-match") {
            return reply("304 Not Modified", &[], b"");
        }
        reply(
            "200 OK",
            &[("Cache-Control", "max-age=3600"), ("ETag", "\"e\"")],
            format!("gen{n}").as_bytes(),
        )
    });
    let f = fetcher();
    let url = s.url("/");
    assert_eq!(get(&f, &doc(url.clone())).1, b"gen0");
    // `no-cache` (what `View::reload` uses) validates: a request, a 304, the stored body.
    let mut nc = doc(url.clone());
    nc.cache_mode = CacheMode::NoCache;
    assert_eq!(get(&f, &nc).1, b"gen0");
    assert_eq!(s.requests(), 2);
    assert!(s.head(1).to_ascii_lowercase().contains("if-none-match"));
    // `reload` skips the cache entirely (no validators) and replaces the entry.
    let mut rl = doc(url.clone());
    rl.cache_mode = CacheMode::Reload;
    assert_eq!(get(&f, &rl).1, b"gen2");
    assert!(!s.head(2).to_ascii_lowercase().contains("if-none-match"));
    assert_eq!(get(&f, &doc(url)).1, b"gen2");
    assert_eq!(s.requests(), 3);
}

#[test]
fn a_post_invalidates_the_cached_url_and_its_location() {
    let s = serve(|head, _| {
        if head.starts_with("POST") {
            reply("303 See Other", &[("Location", "/list")], b"")
        } else {
            reply("200 OK", &[("Cache-Control", "max-age=3600")], b"page")
        }
    });
    let f = fetcher();
    get(&f, &doc(s.url("/form")));
    get(&f, &doc(s.url("/list")));
    get(&f, &doc(s.url("/other")));
    assert_eq!(s.requests(), 3);
    let post = FetchRequest::post(
        s.url("/form"),
        Destination::Document,
        b"a=b".to_vec(),
        "application/x-www-form-urlencoded",
    );
    assert_eq!(f.fetch(&post, &CancelToken::new()).unwrap().status, 303);
    assert_eq!(s.requests(), 4);
    get(&f, &doc(s.url("/form")));
    get(&f, &doc(s.url("/list")));
    assert_eq!(s.requests(), 6, "both were fetched again");
    get(&f, &doc(s.url("/other")));
    assert_eq!(s.requests(), 6, "an unrelated entry survives");
    assert_eq!(f.cache().stats().invalidations, 2);
}

#[test]
fn an_oversize_body_passes_through_unstored() {
    let big = vec![b'q'; 100_000];
    let b = big.clone();
    let s = serve(move |_, _| reply("200 OK", &[("Cache-Control", "max-age=3600")], &b));
    let f = CachingFetcher::with_cache(
        HttpFetcher::new(),
        Arc::new(HttpCache::with_limits(CacheLimits {
            max_entry_bytes: 4096,
            ..CacheLimits::default()
        })),
    );
    assert_eq!(get(&f, &doc(s.url("/big"))).1, big);
    assert_eq!(get(&f, &doc(s.url("/big"))).1, big);
    assert_eq!(s.requests(), 2);
    assert!(f.cache().is_empty());
}

#[test]
fn the_default_entry_cap_is_8_mib() {
    let over = vec![b'o'; 8 * 1024 * 1024 + 1];
    let at = vec![b'a'; 8 * 1024 * 1024];
    let (o, a) = (over.clone(), at.clone());
    let s = serve(move |head, _| {
        let body = if head.contains("/over") { &o } else { &a };
        reply("200 OK", &[("Cache-Control", "max-age=3600")], body)
    });
    let f = fetcher();
    assert_eq!(get(&f, &doc(s.url("/over"))).1, over);
    assert!(f.cache().is_empty());
    assert_eq!(get(&f, &doc(s.url("/at"))).1, at);
    assert_eq!(f.cache().len(), 1);
    assert_eq!(get(&f, &doc(s.url("/at"))).1, at);
    assert_eq!(s.requests(), 2);
}

#[test]
fn the_redirect_driver_gets_a_cached_301() {
    let s = serve(|head, _| {
        if head.contains("/old") {
            reply(
                "301 Moved Permanently",
                &[("Location", "/new"), ("Cache-Control", "max-age=3600")],
                b"",
            )
        } else {
            reply("200 OK", &[("Content-Type", "text/html")], b"target")
        }
    });
    let f = fetcher();
    for _ in 0..2 {
        let mut hook = |_: &lode_net::redirect::RedirectHop<'_>| HopDecision::Follow;
        let mut r = fetch_with_redirects(
            &f,
            doc(s.url("/old")),
            PolicyContext::new(Initiator::Embedder),
            &mut hook,
            &FetchLimits::new(1 << 20, CancelToken::new()),
        )
        .unwrap();
        assert!(r.redirected());
        assert_eq!(r.read_body().unwrap(), b"target");
    }
    // /old twice would be 3 requests more; the second walk asked only for /new.
    assert_eq!(s.requests(), 3);
    assert_eq!(f.cache().stats().hits, 1);
}

#[test]
fn a_failed_request_is_an_error_not_a_stale_body() {
    let s = serve(|_, n| {
        if n == 0 {
            reply(
                "200 OK",
                &[
                    ("Cache-Control", "max-age=0, must-revalidate"),
                    ("ETag", "\"x\""),
                ],
                b"stale",
            )
        } else {
            reply("500 Internal Server Error", &[], b"boom")
        }
    });
    let f = fetcher();
    get(&f, &doc(s.url("/")));
    // The 500 is what the caller sees; the stale entry is not served in its place.
    assert_eq!(get(&f, &doc(s.url("/"))), (500, b"boom".to_vec()));
}

#[test]
fn min_fresh_requires_enough_remaining_lifetime() {
    let s = serve(|_, _| {
        reply(
            "200 OK",
            &[("Cache-Control", "max-age=3600"), ("Age", "1800")],
            b"one",
        )
    });
    let f = fetcher();
    let mut req = doc(s.url("/a"));
    get(&f, &req);
    for (value, requests) in [
        ("min-fresh=10", 1),
        ("min-fresh=2400, MIN-FRESH=1", 2),
        ("min-fresh=invalid", 3),
    ] {
        req.headers = vec![("Cache-Control".into(), value.into())];
        get(&f, &req);
        assert_eq!(s.requests(), requests);
    }
}

#[test]
fn only_if_cached_never_goes_to_the_transport_even_for_validation() {
    let s = serve(|_, _| {
        reply(
            "200 OK",
            &[("Cache-Control", "max-age=300"), ("ETag", "\"test\"")],
            b"hit",
        )
    });
    let f = fetcher();
    let mut req = doc(s.url("/offline"));
    req.headers = vec![("Cache-Control".into(), "only-if-cached".into())];
    assert_eq!(get(&f, &req).0, 504);
    assert_eq!(s.requests(), 0);
    get(&f, &doc(req.url.clone()));
    assert_eq!(get(&f, &req), (200, b"hit".to_vec()));
    for mode in [CacheMode::NoCache, CacheMode::Reload, CacheMode::NoStore] {
        req.cache_mode = mode;
        assert_eq!(get(&f, &req).0, 504);
    }
    req.cache_mode = CacheMode::Default;
    req.headers.push(("Range".into(), "bytes=2-".into()));
    assert_eq!(get(&f, &req).0, 504);
    assert_eq!(s.requests(), 1);
}
