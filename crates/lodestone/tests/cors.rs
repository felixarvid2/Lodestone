//! CORS (Fetch `cors` mode) for `@font-face`, `<img crossorigin>` and
//! `<link rel=stylesheet crossorigin>`, against local `TcpListener` servers on several ports
//! (every port is its own origin).
//!
//! The fetcher below stands in for a real transport: it sends `Origin` when the request asks for
//! it (`FetchRequest::origin_header`) and a `Cookie` when the request's credentials mode allows
//! it (`FetchRequest::include_credentials`), which is what `HttpFetcher` does too (tested in
//! `lode-net`). The page-side behaviour (modes, credentials, the CORS check in the redirect
//! driver, the failure of the load) is the engine's and runs for real.

use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use lodestone::{
    AllowAll, CancelToken, Destination, Engine, EngineConfig, FetchError, FetchRequest,
    FetchResponse, Fetcher, Frame, RequestMode, ResourceDecision, ResourcePolicy, ResourceRequest,
    Url, View, ViewConfig, ViewServices,
};

const SERIF: &[u8] = include_bytes!("../../lode-text/fonts/DejaVuSerif.ttf");
const WHITE: [u8; 4] = [255, 255, 255, 255];
const RED: [u8; 4] = [255, 0, 0, 255];
const BLUE: [u8; 4] = [0, 0, 255, 255];
const COOKIE: &str = "sid=abc";

fn u(s: &str) -> Url {
    Url::parse(s).unwrap()
}

fn png(c: [u8; 4]) -> Vec<u8> {
    let mut out = Vec::new();
    {
        let mut enc = png::Encoder::new(&mut out, 4, 4);
        enc.set_color(png::ColorType::Rgba);
        enc.set_depth(png::BitDepth::Eight);
        let mut writer = enc.write_header().unwrap();
        let data: Vec<u8> = (0..16).flat_map(|_| c).collect();
        writer.write_image_data(&data).unwrap();
    }
    out
}

/// One resource of a test server.
#[derive(Clone)]
struct Route {
    path: &'static str,
    status: u16,
    headers: Vec<(String, String)>,
    body: Vec<u8>,
}

fn route(path: &'static str, ctype: &str, extra: &[(&str, &str)], body: &[u8]) -> Route {
    let mut headers = vec![("Content-Type".to_owned(), ctype.to_owned())];
    headers.extend(
        extra
            .iter()
            .map(|(n, v)| ((*n).to_owned(), (*v).to_owned())),
    );
    Route {
        path,
        status: 200,
        headers,
        body: body.to_vec(),
    }
}

fn redirect(path: &'static str, to: &str, extra: &[(&str, &str)]) -> Route {
    let mut r = route(path, "text/plain", extra, b"");
    r.status = 302;
    r.headers.push(("Location".to_owned(), to.to_owned()));
    r
}

/// A running server: its origin and the request heads it has seen.
struct Server {
    origin: String,
    seen: Arc<Mutex<Vec<String>>>,
}

impl Server {
    fn start(routes: Vec<Route>) -> Server {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let seen = Arc::new(Mutex::new(Vec::new()));
        let log = Arc::clone(&seen);
        std::thread::spawn(move || {
            for stream in listener.incoming() {
                let Ok(mut s) = stream else { return };
                let mut head = Vec::new();
                let mut b = [0u8; 1];
                while !head.ends_with(b"\r\n\r\n") && matches!(s.read(&mut b), Ok(1)) {
                    head.push(b[0]);
                }
                let head = String::from_utf8_lossy(&head).into_owned();
                let path = head.split(' ').nth(1).unwrap_or("").to_owned();
                log.lock().unwrap().push(head);
                let found = routes.iter().find(|r| r.path == path);
                let (status, headers, body) = match found {
                    Some(r) => (r.status, r.headers.clone(), r.body.clone()),
                    None => (404, Vec::new(), Vec::new()),
                };
                let mut out = format!("HTTP/1.0 {status} X\r\n");
                for (n, v) in headers {
                    out.push_str(&format!("{n}: {v}\r\n"));
                }
                out.push_str(&format!("Content-Length: {}\r\n\r\n", body.len()));
                let _ = s.write_all(out.as_bytes());
                let _ = s.write_all(&body);
            }
        });
        Server {
            origin: format!("http://127.0.0.1:{port}"),
            seen,
        }
    }

    fn url(&self, path: &str) -> String {
        format!("{}{path}", self.origin)
    }

    /// The request heads for `path`.
    fn heads(&self, path: &str) -> Vec<String> {
        let want = format!(" {path} ");
        self.seen
            .lock()
            .unwrap()
            .iter()
            .filter(|h| h.lines().next().is_some_and(|l| l.contains(&want)))
            .cloned()
            .collect()
    }
}

fn header(head: &str, name: &str) -> Option<String> {
    head.lines().skip(1).find_map(|l| {
        let (n, v) = l.split_once(": ")?;
        n.eq_ignore_ascii_case(name).then(|| v.to_owned())
    })
}

/// An HTTP/1.0 transport over local sockets. See the module docs.
struct Transport;

impl Fetcher for Transport {
    fn fetch(
        &self,
        req: &FetchRequest,
        _cancel: &CancelToken,
    ) -> Result<FetchResponse, FetchError> {
        let host = req.url.host_str().unwrap_or("127.0.0.1");
        let port = req.url.port().unwrap_or(80);
        let mut s = TcpStream::connect((host, port)).map_err(|_| FetchError::TimedOut)?;
        let mut head = format!("GET {} HTTP/1.0\r\nHost: {host}\r\n", req.url.path());
        if let Some(origin) = req.origin_header() {
            head.push_str(&format!("Origin: {origin}\r\n"));
        }
        if req.include_credentials() {
            head.push_str(&format!("Cookie: {COOKIE}\r\n"));
        }
        head.push_str("\r\n");
        s.write_all(head.as_bytes())
            .map_err(|_| FetchError::TimedOut)?;
        let mut raw = Vec::new();
        s.read_to_end(&mut raw).map_err(|_| FetchError::TimedOut)?;
        let at = raw
            .windows(4)
            .position(|w| w == b"\r\n\r\n")
            .ok_or(FetchError::TimedOut)?;
        let text = String::from_utf8_lossy(&raw[..at]).into_owned();
        let mut lines = text.lines();
        let status: u16 = lines
            .next()
            .and_then(|l| l.split_whitespace().nth(1))
            .and_then(|s| s.parse().ok())
            .unwrap_or(500);
        let headers = lines
            .filter_map(|l| l.split_once(": "))
            .map(|(n, v)| (n.to_owned(), v.to_owned()))
            .collect();
        Ok(FetchResponse::new(
            status,
            headers,
            Box::new(std::io::Cursor::new(raw[at + 4..].to_vec())),
        ))
    }
}

fn view(policy: Option<Arc<dyn ResourcePolicy>>) -> View {
    Engine::new(EngineConfig::default()).create_view_with(
        ViewConfig {
            width: 360,
            height: 70,
            scale_factor: 1.0,
        },
        ViewServices {
            delegate: Box::new(AllowAll),
            fetcher: Some(Arc::new(Transport)),
            policy,
        },
    )
}

fn settle(v: &mut View) {
    let end = Instant::now() + Duration::from_secs(10);
    while Instant::now() < end {
        v.pump(Instant::now());
        if v.pending_subresources() == 0 {
            return;
        }
        std::thread::sleep(Duration::from_millis(2));
    }
    panic!("timed out");
}

fn px(f: &Frame, x: u32, y: u32) -> [u8; 4] {
    let i = ((y * f.width + x) * 4) as usize;
    [f.rgba[i], f.rgba[i + 1], f.rgba[i + 2], f.rgba[i + 3]]
}

fn assert_px(f: &Frame, want: [u8; 4]) {
    let got = px(f, 3, 3);
    assert!(
        got.iter()
            .zip(want)
            .all(|(a, b)| (i32::from(*a) - i32::from(b)).abs() <= 2),
        "pixel is {got:?}, want {want:?}"
    );
}

// ---- fonts ----

const TEXT: &str = "Hamburgefonstiv 123";

fn font_page(src: &str, family: &str) -> String {
    format!(
        "<!DOCTYPE html><style>@font-face{{font-family:Webby;src:url({src})}} \
         body{{margin:0;background:#fff}} p{{margin:4px;font:28px/36px {family}}}</style><p>{TEXT}</p>"
    )
}

fn reference(family: &str) -> Frame {
    let mut v = view(None);
    v.load_html(
        &font_page("data:font/ttf;base64,AAAA", family),
        u("https://example.test/"),
    );
    v.render()
}

/// Loads a page on `page` whose font is `src`; returns the view once everything settled.
fn font_view(page: &Server, src: &str) -> View {
    let mut v = view(None);
    v.load_html(&font_page(src, "Webby, sans-serif"), u(&page.url("/")));
    settle(&mut v);
    v
}

fn font_route(path: &'static str, extra: &[(&str, &str)]) -> Route {
    route(path, "font/ttf", extra, SERIF)
}

#[test]
fn a_cross_origin_font_without_allow_origin_is_not_used() {
    let page = Server::start(vec![]);
    let font = Server::start(vec![font_route("/w.ttf", &[])]);
    let mut v = font_view(&page, &font.url("/w.ttf"));
    assert_eq!(v.font_stats().loaded, 0);
    assert_eq!(v.font_stats().failed, 1);
    // The fallback face is used, as before the font could arrive.
    assert_eq!(v.render().rgba, reference("sans-serif").rgba);
    let heads = font.heads("/w.ttf");
    assert_eq!(heads.len(), 1);
    assert_eq!(header(&heads[0], "origin"), Some(page.origin.clone()));
    // Credentials mode `same-origin`: no cookie goes to another origin.
    assert_eq!(header(&heads[0], "cookie"), None);
}

#[test]
fn a_cross_origin_font_with_allow_origin_is_used() {
    let page = Server::start(vec![]);
    for allow in ["*", "exact"] {
        let value = if allow == "*" {
            "*".to_owned()
        } else {
            page.origin.clone()
        };
        let font = Server::start(vec![font_route(
            "/w.ttf",
            &[("Access-Control-Allow-Origin", &value)],
        )]);
        let mut v = font_view(&page, &font.url("/w.ttf"));
        assert_eq!(v.font_stats().loaded, 1, "{allow}");
        assert_eq!(v.render().rgba, reference("DejaVu Serif").rgba, "{allow}");
        assert_ne!(v.render().rgba, reference("sans-serif").rgba);
    }
}

#[test]
fn a_font_for_another_origin_fails_and_the_next_src_entry_is_tried() {
    let page = Server::start(vec![]);
    let other = Server::start(vec![]);
    let font = Server::start(vec![
        font_route(
            "/bad.ttf",
            &[("Access-Control-Allow-Origin", &other.origin)],
        ),
        font_route(
            "/dup.ttf",
            &[
                ("Access-Control-Allow-Origin", "*"),
                ("access-control-allow-origin", "*"),
            ],
        ),
        font_route("/ok.ttf", &[("Access-Control-Allow-Origin", "*")]),
    ]);
    let src = format!(
        "{}) , url({}) , url({}",
        font.url("/bad.ttf"),
        font.url("/dup.ttf"),
        font.url("/ok.ttf")
    );
    let mut v = font_view(&page, &src);
    assert_eq!(v.font_stats().loaded, 1);
    assert_eq!(v.render().rgba, reference("DejaVu Serif").rgba);
    assert_eq!(font.heads("/bad.ttf").len(), 1);
    assert_eq!(font.heads("/ok.ttf").len(), 1);
}

#[test]
fn a_same_origin_font_needs_no_headers_and_gets_no_origin() {
    let page = Server::start(vec![font_route("/w.ttf", &[])]);
    let mut v = font_view(&page, &page.url("/w.ttf"));
    assert_eq!(v.font_stats().loaded, 1);
    assert_eq!(v.render().rgba, reference("DejaVu Serif").rgba);
    let heads = page.heads("/w.ttf");
    assert_eq!(header(&heads[0], "origin"), None);
    // `same-origin` credentials include cookies for a same-origin font.
    assert_eq!(header(&heads[0], "cookie").as_deref(), Some(COOKIE));
}

#[test]
fn a_data_font_is_unaffected() {
    let mut v = view(None);
    let data = {
        let t = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
        let mut out = String::from("data:font/ttf;base64,");
        for c in SERIF.chunks(3) {
            let n = (u32::from(c[0]) << 16)
                | (u32::from(*c.get(1).unwrap_or(&0)) << 8)
                | u32::from(*c.get(2).unwrap_or(&0));
            for k in 0..4 {
                out.push(if k <= c.len() {
                    t[(n >> (18 - 6 * k) & 63) as usize] as char
                } else {
                    '='
                });
            }
        }
        out
    };
    v.load_html(
        &font_page(&data, "Webby, sans-serif"),
        u("http://127.0.0.1:9/"),
    );
    assert_eq!(v.font_stats().loaded, 1);
    assert_eq!(v.render().rgba, reference("DejaVu Serif").rgba);
}

#[test]
fn a_font_redirected_across_origins_sends_origin_null() {
    let page = Server::start(vec![]);
    // b -> c: the request left a cross-origin URL for a third origin, so `Origin` is `null`.
    let c_fail = Server::start(vec![font_route(
        "/w.ttf",
        &[("Access-Control-Allow-Origin", &page.origin)],
    )]);
    let b = Server::start(vec![redirect(
        "/r",
        &c_fail.url("/w.ttf"),
        &[("Access-Control-Allow-Origin", "*")],
    )]);
    let v = font_view(&page, &b.url("/r"));
    assert_eq!(v.font_stats().loaded, 0);
    assert_eq!(v.font_stats().failed, 1);
    assert_eq!(
        header(&b.heads("/r")[0], "origin"),
        Some(page.origin.clone())
    );
    assert_eq!(
        header(&c_fail.heads("/w.ttf")[0], "origin").as_deref(),
        Some("null")
    );

    let c_ok = Server::start(vec![font_route(
        "/w.ttf",
        &[("Access-Control-Allow-Origin", "null")],
    )]);
    let b = Server::start(vec![redirect(
        "/r",
        &c_ok.url("/w.ttf"),
        &[("Access-Control-Allow-Origin", "*")],
    )]);
    let v = font_view(&page, &b.url("/r"));
    assert_eq!(v.font_stats().loaded, 1);
}

// ---- images ----

fn img_page(attr: &str, src: &str) -> String {
    format!(
        "<!DOCTYPE html><body style=\"margin:0\"><img src=\"{src}\" {attr} width=10 height=10 \
         style=\"display:block\">"
    )
}

/// Loads an image page; returns the frame and the failed count.
fn image(page: &Server, attr: &str, src: &str) -> (Frame, usize) {
    let mut v = view(None);
    v.load_html(&img_page(attr, src), u(&page.url("/")));
    settle(&mut v);
    (v.render(), v.image_stats().failed)
}

fn png_route(extra: &[(&str, &str)]) -> Route {
    route("/a.png", "image/png", extra, &png(RED))
}

#[test]
fn img_without_crossorigin_loads_cross_origin_and_sends_no_origin() {
    let page = Server::start(vec![]);
    let img = Server::start(vec![png_route(&[])]);
    let (frame, failed) = image(&page, "", &img.url("/a.png"));
    assert_px(&frame, RED);
    assert_eq!(failed, 0);
    let head = &img.heads("/a.png")[0];
    assert_eq!(header(head, "origin"), None);
    // `no-cors` with the default credentials: the cookie is sent (site policy is the jar's).
    assert_eq!(header(head, "cookie").as_deref(), Some(COOKIE));
}

#[test]
fn img_crossorigin_without_allow_origin_fails() {
    let page = Server::start(vec![]);
    let img = Server::start(vec![png_route(&[])]);
    for attr in [
        "crossorigin",
        "crossorigin=anonymous",
        "crossorigin=bogus",
        "crossorigin=Use-Credentials",
    ] {
        let (frame, failed) = image(&page, attr, &img.url("/a.png"));
        assert_px(&frame, WHITE);
        assert_eq!(failed, 1, "{attr}");
    }
    for head in img.heads("/a.png") {
        assert_eq!(header(&head, "origin"), Some(page.origin.clone()));
    }
}

#[test]
fn img_crossorigin_anonymous_sends_no_cookie_and_accepts_a_wildcard() {
    let page = Server::start(vec![]);
    let img = Server::start(vec![png_route(&[("Access-Control-Allow-Origin", "*")])]);
    for attr in ["crossorigin", "crossorigin=anonymous", "crossorigin=bogus"] {
        let (frame, failed) = image(&page, attr, &img.url("/a.png"));
        assert_px(&frame, RED);
        assert_eq!(failed, 0, "{attr}");
    }
    for head in img.heads("/a.png") {
        assert_eq!(header(&head, "cookie"), None, "{head}");
        assert_eq!(header(&head, "origin"), Some(page.origin.clone()));
    }
}

#[test]
fn img_use_credentials_sends_cookies_and_needs_allow_credentials() {
    let page = Server::start(vec![]);
    // `*` is refused with credentials.
    let star = Server::start(vec![png_route(&[("Access-Control-Allow-Origin", "*")])]);
    let (frame, failed) = image(&page, "crossorigin=use-credentials", &star.url("/a.png"));
    assert_px(&frame, WHITE);
    assert_eq!(failed, 1);
    // The right origin without `Allow-Credentials` is refused too.
    let no_acac = Server::start(vec![png_route(&[(
        "Access-Control-Allow-Origin",
        &page.origin,
    )])]);
    let (frame, _) = image(&page, "crossorigin=use-credentials", &no_acac.url("/a.png"));
    assert_px(&frame, WHITE);
    // Both headers: loaded, and the cookie was sent.
    let ok = Server::start(vec![png_route(&[
        ("Access-Control-Allow-Origin", &page.origin),
        ("Access-Control-Allow-Credentials", "true"),
    ])]);
    let (frame, failed) = image(&page, "crossorigin=use-credentials", &ok.url("/a.png"));
    assert_px(&frame, RED);
    assert_eq!(failed, 0);
    let head = &ok.heads("/a.png")[0];
    assert_eq!(header(head, "cookie").as_deref(), Some(COOKIE));
    assert_eq!(header(head, "origin"), Some(page.origin.clone()));
}

#[test]
fn a_same_origin_crossorigin_img_needs_no_headers() {
    let page = Server::start(vec![png_route(&[])]);
    let (frame, failed) = image(&page, "crossorigin", &page.url("/a.png"));
    assert_px(&frame, RED);
    assert_eq!(failed, 0);
    assert_eq!(header(&page.heads("/a.png")[0], "origin"), None);
}

#[test]
fn changing_crossorigin_loads_the_image_again_in_the_new_mode() {
    let page = Server::start(vec![]);
    let img = Server::start(vec![png_route(&[])]);
    let mut v = view(None);
    v.load_html(&img_page("", &img.url("/a.png")), u(&page.url("/")));
    settle(&mut v);
    assert_px(&v.render(), RED);
    v.mutate(|d| {
        let i = d.elements_by_tag("img")[0];
        d.set_attribute(i, "crossorigin", "");
    });
    settle(&mut v);
    assert_px(&v.render(), WHITE);
    assert_eq!(img.heads("/a.png").len(), 2);
}

#[test]
fn a_data_image_with_crossorigin_loads() {
    let mut v = view(None);
    let mut b64 = String::new();
    let t = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    for c in png(BLUE).chunks(3) {
        let n = (u32::from(c[0]) << 16)
            | (u32::from(*c.get(1).unwrap_or(&0)) << 8)
            | u32::from(*c.get(2).unwrap_or(&0));
        for k in 0..4 {
            b64.push(if k <= c.len() {
                t[(n >> (18 - 6 * k) & 63) as usize] as char
            } else {
                '='
            });
        }
    }
    v.load_html(
        &img_page("crossorigin", &format!("data:image/png;base64,{b64}")),
        u("http://127.0.0.1:9/"),
    );
    settle(&mut v);
    assert_px(&v.render(), BLUE);
}

// ---- stylesheets ----

fn sheet_page(attr: &str, href: &str) -> String {
    format!("<!DOCTYPE html><link rel=stylesheet {attr} href=\"{href}\"><body style=\"margin:0\">")
}

fn sheet_view(page: &Server, attr: &str, href: &str) -> View {
    let mut v = view(None);
    v.load_html(&sheet_page(attr, href), u(&page.url("/")));
    settle(&mut v);
    v
}

fn css_route(extra: &[(&str, &str)]) -> Route {
    route("/s.css", "text/css", extra, b"html{background:#00f}")
}

#[test]
fn link_crossorigin_follows_the_cors_check() {
    let page = Server::start(vec![]);
    let plain = Server::start(vec![css_route(&[])]);
    // Without the attribute a cross-origin sheet applies as before, with no `Origin`.
    let mut v = sheet_view(&page, "", &plain.url("/s.css"));
    assert_eq!(v.stylesheet_stats().applied, 1);
    assert_px(&v.render(), BLUE);
    assert_eq!(header(&plain.heads("/s.css")[0], "origin"), None);
    // With it, no `Access-Control-Allow-Origin` fails the load: the sheet is not applied.
    let mut v = sheet_view(&page, "crossorigin", &plain.url("/s.css"));
    assert_eq!(v.stylesheet_stats().applied, 0);
    assert_eq!(v.stylesheet_stats().failed, 1);
    assert_px(&v.render(), WHITE);
    assert_eq!(
        header(&plain.heads("/s.css")[1], "origin"),
        Some(page.origin.clone())
    );
    assert_eq!(header(&plain.heads("/s.css")[1], "cookie"), None);
    // With it, a passing check applies the sheet.
    let ok = Server::start(vec![css_route(&[(
        "Access-Control-Allow-Origin",
        &page.origin,
    )])]);
    let mut v = sheet_view(&page, "crossorigin=anonymous", &ok.url("/s.css"));
    assert_eq!(v.stylesheet_stats().applied, 1);
    assert_px(&v.render(), BLUE);
}

#[test]
fn link_use_credentials_sends_cookies_and_needs_allow_credentials() {
    let page = Server::start(vec![]);
    let star = Server::start(vec![css_route(&[("Access-Control-Allow-Origin", "*")])]);
    let mut v = sheet_view(&page, "crossorigin=use-credentials", &star.url("/s.css"));
    assert_eq!(v.stylesheet_stats().failed, 1);
    assert_px(&v.render(), WHITE);
    let ok = Server::start(vec![css_route(&[
        ("Access-Control-Allow-Origin", &page.origin),
        ("Access-Control-Allow-Credentials", "true"),
    ])]);
    let mut v = sheet_view(&page, "crossorigin=use-credentials", &ok.url("/s.css"));
    assert_px(&v.render(), BLUE);
    assert_eq!(
        header(&ok.heads("/s.css")[0], "cookie").as_deref(),
        Some(COOKIE)
    );
}

// ---- what the embedder sees ----

#[derive(Default)]
struct Recorder(Mutex<Vec<(Destination, RequestMode)>>);

impl ResourcePolicy for Recorder {
    fn resource_request(&self, r: &ResourceRequest) -> ResourceDecision {
        self.0.lock().unwrap().push((r.destination, r.mode));
        ResourceDecision::Allow
    }
}

#[test]
fn the_resource_policy_sees_the_request_mode() {
    let page = Server::start(vec![]);
    let all = Server::start(vec![
        route(
            "/a.png",
            "image/png",
            &[("Access-Control-Allow-Origin", "*")],
            &png(RED),
        ),
        route("/b.png", "image/png", &[], &png(RED)),
        route(
            "/s.css",
            "text/css",
            &[("Access-Control-Allow-Origin", "*")],
            b"",
        ),
        font_route("/w.ttf", &[("Access-Control-Allow-Origin", "*")]),
    ]);
    let rec = Arc::new(Recorder::default());
    let mut v = view(Some(rec.clone()));
    let html = format!(
        "<!DOCTYPE html><link rel=stylesheet crossorigin href=\"{}\"><style>@font-face\
         {{font-family:Webby;src:url({})}} p{{font-family:Webby}}</style>\
         <img src=\"{}\" crossorigin><img src=\"{}\"><p>x</p>",
        all.url("/s.css"),
        all.url("/w.ttf"),
        all.url("/a.png"),
        all.url("/b.png"),
    );
    v.load_html(&html, u(&page.url("/")));
    settle(&mut v);
    let seen = rec.0.lock().unwrap().clone();
    assert!(
        seen.contains(&(Destination::Style, RequestMode::Cors)),
        "{seen:?}"
    );
    assert!(
        seen.contains(&(Destination::Font, RequestMode::Cors)),
        "{seen:?}"
    );
    assert_eq!(
        seen.iter()
            .filter(|(d, _)| *d == Destination::Image)
            .map(|(_, m)| *m)
            .collect::<Vec<_>>()
            .len(),
        2
    );
    assert!(
        seen.contains(&(Destination::Image, RequestMode::Cors)),
        "{seen:?}"
    );
    assert!(
        seen.contains(&(Destination::Image, RequestMode::NoCors)),
        "{seen:?}"
    );
}
