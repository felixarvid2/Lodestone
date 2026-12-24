//! Content Security Policy for subresources: local `TcpListener` servers (no internet) answer
//! the document and the subresources and record every request path, so the tests can show that
//! a blocked URL was never requested.

use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use lodestone::{
    AllowAll, CancelToken, Destination, Engine, EngineConfig, FetchError, FetchRequest,
    FetchResponse, Fetcher, Frame, Url, View, ViewConfig, ViewEvent, ViewServices,
};

const SERIF: &[u8] = include_bytes!("../../lode-text/fonts/DejaVuSerif.ttf");
const WHITE: [u8; 4] = [255, 255, 255, 255];
const RED: [u8; 4] = [255, 0, 0, 255];
const BLUE: [u8; 4] = [0, 0, 255, 255];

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

struct Reply {
    status: u16,
    headers: Vec<(String, String)>,
    body: Vec<u8>,
}

fn reply(status: u16, headers: &[(&str, &str)], body: &[u8]) -> Reply {
    Reply {
        status,
        headers: headers
            .iter()
            .map(|(a, b)| (a.to_string(), b.to_string()))
            .collect(),
        body: body.to_vec(),
    }
}

type Log = Arc<Mutex<Vec<String>>>;

/// A local server. `route` gets the request path and the server's own port. Returns the port and
/// the paths requested so far.
fn server(route: impl Fn(&str, u16) -> Reply + Send + 'static) -> (u16, Log) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    let log: Log = Arc::new(Mutex::new(Vec::new()));
    let seen = Arc::clone(&log);
    std::thread::spawn(move || {
        for stream in listener.incoming() {
            let Ok(mut stream) = stream else { return };
            let mut head = Vec::new();
            let mut byte = [0u8; 1];
            while !head.ends_with(b"\r\n\r\n") && matches!(stream.read(&mut byte), Ok(1)) {
                head.push(byte[0]);
            }
            let head = String::from_utf8_lossy(&head).into_owned();
            let path = head.split_whitespace().nth(1).unwrap_or("/").to_string();
            seen.lock().unwrap().push(path.clone());
            let r = route(&path, port);
            let mut out = format!("HTTP/1.0 {} X\r\n", r.status);
            for (n, v) in &r.headers {
                out.push_str(&format!("{n}: {v}\r\n"));
            }
            out.push_str(&format!("Content-Length: {}\r\n\r\n", r.body.len()));
            let _ = stream.write_all(out.as_bytes());
            let _ = stream.write_all(&r.body);
        }
    });
    (port, log)
}

/// The asset replies shared by every server: images, a sheet and a font by extension.
fn asset(path: &str, image: [u8; 4]) -> Reply {
    match path {
        p if p.ends_with(".png") => reply(200, &[("Content-Type", "image/png")], &png(image)),
        p if p.ends_with(".css") => reply(
            200,
            &[("Content-Type", "text/css")],
            b"#s{display:block;width:10px;height:10px;background:blue}",
        ),
        p if p.ends_with(".ttf") => reply(200, &[("Content-Type", "font/ttf")], SERIF),
        _ => reply(404, &[], b""),
    }
}

/// A server that only serves assets (the cross-origin side).
fn assets() -> (u16, Log) {
    server(|path, _| asset(path, BLUE))
}

/// A document server: `/` is `body(own port)` with the given extra headers, the rest assets.
fn doc(
    headers: &[(&'static str, &'static str)],
    body: impl Fn(u16) -> String + Send + 'static,
) -> (u16, Log) {
    let mut h = vec![("Content-Type", "text/html")];
    h.extend(headers.iter().copied());
    server(move |path, port| match path {
        "/" => reply(200, &h, body(port).as_bytes()),
        _ => asset(path, RED),
    })
}

/// An HTTP/1.0 client that keeps the response headers (the CSP header is one of them).
struct TcpFetcher;

impl Fetcher for TcpFetcher {
    fn fetch(
        &self,
        req: &FetchRequest,
        _cancel: &CancelToken,
    ) -> Result<FetchResponse, FetchError> {
        let host = req.url.host_str().unwrap_or("127.0.0.1");
        let port = req.url.port().unwrap_or(80);
        let mut s = TcpStream::connect((host, port)).map_err(|_| FetchError::TimedOut)?;
        let request = format!("GET {} HTTP/1.0\r\nHost: {host}\r\n\r\n", req.url.path());
        s.write_all(request.as_bytes())
            .map_err(|_| FetchError::TimedOut)?;
        let mut raw = Vec::new();
        s.read_to_end(&mut raw).map_err(|_| FetchError::TimedOut)?;
        let at = raw
            .windows(4)
            .position(|w| w == b"\r\n\r\n")
            .ok_or(FetchError::TimedOut)?;
        let head = String::from_utf8_lossy(&raw[..at]).into_owned();
        let mut lines = head.split("\r\n");
        let status: u16 = lines
            .next()
            .and_then(|l| l.split_whitespace().nth(1))
            .and_then(|s| s.parse().ok())
            .unwrap_or(500);
        let headers = lines
            .filter_map(|l| l.split_once(':'))
            .map(|(n, v)| (n.trim().to_string(), v.trim().to_string()))
            .collect();
        Ok(FetchResponse::new(
            status,
            headers,
            Box::new(std::io::Cursor::new(raw[at + 4..].to_vec())),
        ))
    }
}

fn view() -> View {
    Engine::new(EngineConfig::default()).create_view_with(
        ViewConfig {
            width: 100,
            height: 60,
            scale_factor: 1.0,
        },
        ViewServices {
            delegate: Box::new(AllowAll),
            fetcher: Some(Arc::new(TcpFetcher)),
            policy: None,
        },
    )
}

fn px(f: &Frame, x: u32, y: u32) -> [u8; 4] {
    let i = ((y * f.width + x) * 4) as usize;
    [f.rgba[i], f.rgba[i + 1], f.rgba[i + 2], f.rgba[i + 3]]
}

fn assert_px(f: &Frame, y: u32, want: [u8; 4]) {
    let got = px(f, 3, y);
    assert!(
        got.iter()
            .zip(want)
            .all(|(a, b)| (i32::from(*a) - i32::from(b)).abs() <= 2),
        "pixel at y={y} is {got:?}, want {want:?}"
    );
}

/// Pumps until the load finished (or failed) and nothing is pending; returns all events.
fn settle(v: &mut View) -> Vec<ViewEvent> {
    let mut all = Vec::new();
    let end = Instant::now() + Duration::from_secs(10);
    loop {
        v.pump(Instant::now());
        all.extend(v.drain_events());
        let done = all.iter().any(|e| {
            matches!(
                e,
                ViewEvent::LoadFinished { .. } | ViewEvent::LoadFailed { .. }
            )
        });
        if done && v.pending_subresources() == 0 {
            return all;
        }
        assert!(Instant::now() < end, "timed out: {all:?}");
        std::thread::sleep(Duration::from_millis(2));
    }
}

fn load(v: &mut View, port: u16) -> Vec<ViewEvent> {
    v.load_url(&format!("http://127.0.0.1:{port}/"));
    settle(v)
}

fn blocked(events: &[ViewEvent]) -> Vec<(String, Destination)> {
    events
        .iter()
        .filter_map(|e| match e {
            ViewEvent::ResourceBlocked {
                url, destination, ..
            } => Some((url.to_string(), *destination)),
            _ => None,
        })
        .collect()
}

fn requested(log: &Log, path: &str) -> bool {
    log.lock().unwrap().iter().any(|p| p == path)
}

fn nothing_requested(log: &Log) -> bool {
    log.lock().unwrap().is_empty()
}

#[test]
fn a_header_policy_blocks_cross_origin_images_and_sheets_without_requesting_them() {
    let (other, other_log) = assets();
    let (port, log) = doc(
        &[(
            "Content-Security-Policy",
            "default-src 'none'; img-src 'self'; style-src 'self' 'unsafe-inline'",
        )],
        move |_| {
            format!(
                "<!DOCTYPE html><html><head>\
                 <link rel=stylesheet href=/ok.css>\
                 <link rel=stylesheet href=http://127.0.0.1:{other}/bad.css>\
                 </head><body style=\"margin:0\">\
                 <img src=/ok.png width=10 height=10 style=\"display:block\">\
                 <img src=http://127.0.0.1:{other}/bad.png width=0 height=0 style=\"display:block\">\
                 <div id=s></div></body></html>"
            )
        },
    );
    let mut v = view();
    let events = load(&mut v, port);
    assert!(requested(&log, "/ok.png") && requested(&log, "/ok.css"));
    assert!(nothing_requested(&other_log), "{other_log:?}");
    let b = blocked(&events);
    assert_eq!(b.len(), 2, "{b:?}");
    assert!(b.contains(&(
        format!("http://127.0.0.1:{other}/bad.css"),
        Destination::Style
    )));
    assert!(b.contains(&(
        format!("http://127.0.0.1:{other}/bad.png"),
        Destination::Image
    )));
    let f = v.render();
    assert_px(&f, 3, RED); // the same-origin image
    assert_px(&f, 13, BLUE); // the same-origin sheet applied
}

#[test]
fn without_a_policy_the_same_page_loads_everything() {
    let (other, other_log) = assets();
    let (port, _log) = doc(&[], move |_| {
        format!(
            "<!DOCTYPE html><body style=\"margin:0\">\
             <img src=http://127.0.0.1:{other}/a.png width=10 height=10 style=\"display:block\">"
        )
    });
    let mut v = view();
    let events = load(&mut v, port);
    assert!(requested(&other_log, "/a.png"));
    assert!(blocked(&events).is_empty());
    assert_px(&v.render(), 3, BLUE);
}

#[test]
fn css_background_images_follow_img_src() {
    let (other, other_log) = assets();
    let (port, _) = doc(
        &[("Content-Security-Policy", "img-src 'self'")],
        move |_| {
            format!(
                "<!DOCTYPE html><body style=\"margin:0\"><div style=\"width:10px;height:10px;\
             background:url(http://127.0.0.1:{other}/bg.png)\"></div>"
            )
        },
    );
    let mut v = view();
    let events = load(&mut v, port);
    assert!(nothing_requested(&other_log));
    assert_eq!(blocked(&events).len(), 1, "{events:?}");
    assert_px(&v.render(), 3, WHITE);
}

fn font_page(_: u16) -> String {
    "<!DOCTYPE html><html><head><style>\
     @font-face{font-family:Webby;src:url(/w.ttf)}\
     p{font-family:Webby,sans-serif}</style></head><body><p>Hello</p></body></html>"
        .to_string()
}

#[test]
fn font_src_none_blocks_web_fonts() {
    let (port, log) = doc(&[("Content-Security-Policy", "font-src 'none'")], font_page);
    let mut v = view();
    let events = load(&mut v, port);
    assert!(!requested(&log, "/w.ttf"), "{log:?}");
    assert_eq!(
        blocked(&events),
        vec![(format!("http://127.0.0.1:{port}/w.ttf"), Destination::Font)]
    );
    // The control: the same page without a policy fetches the font.
    let (port, log) = doc(&[], font_page);
    let mut v = view();
    load(&mut v, port);
    assert!(requested(&log, "/w.ttf"));
}

fn style_page(_: u16) -> String {
    "<!DOCTYPE html><html><head>\
     <style nonce=abc123>body{margin:0}.c{background:blue}</style>\
     <style>.b{background:green}</style></head><body>\
     <table width=10 height=10 style=\"background:red\"><tr><td></td></tr></table>\
     <table class=b width=10 height=10><tr><td></td></tr></table>\
     <table class=c width=10 height=10><tr><td></td></tr></table></body></html>"
        .to_string()
}

const GREEN: [u8; 4] = [0, 128, 0, 255];

/// Which of the three rules applied: the style attribute (red), the plain `<style>` (green) and
/// the nonce'd `<style>` (blue). Each is a table whose size comes from attributes, so a blocked
/// rule leaves no other trace than its color.
fn style_rows(csp: Option<&'static str>) -> [bool; 3] {
    let headers: Vec<(&'static str, &'static str)> = csp
        .map(|c| ("Content-Security-Policy", c))
        .into_iter()
        .collect();
    let (port, _) = doc(&headers, style_page);
    let mut v = view();
    load(&mut v, port);
    let f = v.render();
    let has = |c: [u8; 4]| {
        (0..f.width * f.height).any(|i| {
            let i = (i * 4) as usize;
            f.rgba[i..i + 4] == c
        })
    };
    [has(RED), has(GREEN), has(BLUE)]
}

#[test]
fn inline_styles_need_unsafe_inline_or_a_matching_nonce() {
    // Control: no policy, everything applies (the `.c` rule comes from the nonce'd style).
    assert_eq!(style_rows(None), [true, true, true]);
    // A nonce: the style attribute and the plain <style> are blocked, the nonce'd one applies.
    assert_eq!(
        style_rows(Some("style-src 'nonce-abc123'")),
        [false, false, true]
    );
    // A wrong nonce blocks everything inline.
    assert_eq!(
        style_rows(Some("style-src 'nonce-other'")),
        [false, false, false]
    );
    // Without 'unsafe-inline' (and `'self'` only) nothing inline applies.
    assert_eq!(style_rows(Some("style-src 'self'")), [false, false, false]);
    // 'unsafe-inline' allows all of it.
    assert_eq!(
        style_rows(Some("style-src 'unsafe-inline'")),
        [true, true, true]
    );
    // default-src is the fallback for style-src; style-src-attr and -elem split the two.
    assert_eq!(
        style_rows(Some("default-src 'self'")),
        [false, false, false]
    );
    assert_eq!(
        style_rows(Some(
            "style-src 'none'; style-src-elem 'unsafe-inline'; style-src-attr 'none'"
        )),
        [false, true, true]
    );
    // A hash source turns 'unsafe-inline' off for <style> elements, while the attribute stays
    // allowed, and allows the element whose text has that digest.
    assert_eq!(
        style_rows(Some("style-src 'unsafe-inline' 'sha256-AAAA'")),
        [true, false, false]
    );
    assert_eq!(
        style_rows(Some(
            "style-src 'sha256-Y5BV5SHP5zeeHx2EdIyC73iao2n2gInd8aijY1dNCkA='"
        )),
        [false, true, false]
    );
}

#[test]
fn several_policies_must_all_allow_and_report_only_is_not_enforced() {
    let (other, other_log) = assets();
    let body = move |_: u16| {
        format!("<!DOCTYPE html><body><img src=http://127.0.0.1:{other}/a.png width=10 height=10>")
    };
    // Two header fields, and one field with two policies: each must allow.
    let (port, _) = doc(
        &[
            ("Content-Security-Policy", "img-src *"),
            ("Content-Security-Policy", "img-src 'none'"),
        ],
        body,
    );
    load(&mut view(), port);
    assert!(nothing_requested(&other_log));
    let (port, _) = doc(
        &[("Content-Security-Policy", "img-src *, img-src 'none'")],
        body,
    );
    load(&mut view(), port);
    assert!(nothing_requested(&other_log));
    // Report-Only is not enforced.
    let (port, _) = doc(
        &[("Content-Security-Policy-Report-Only", "img-src 'none'")],
        body,
    );
    load(&mut view(), port);
    assert!(requested(&other_log, "/a.png"));
}

#[test]
fn a_redirect_to_a_blocked_origin_is_stopped_at_the_hop() {
    let (other, other_log) = assets();
    let (port, log) = server(move |path, _| match path {
        "/" => reply(
            200,
            &[
                ("Content-Type", "text/html"),
                ("Content-Security-Policy", "img-src 'self'"),
            ],
            b"<!DOCTYPE html><body><img src=/redir.png width=10 height=10>",
        ),
        "/redir.png" => reply(
            302,
            &[("Location", &format!("http://127.0.0.1:{other}/far.png"))],
            b"",
        ),
        _ => reply(404, &[], b""),
    });
    let mut v = view();
    let events = load(&mut v, port);
    assert!(
        requested(&log, "/redir.png"),
        "the first hop is same-origin"
    );
    assert!(
        nothing_requested(&other_log),
        "the target must not be requested"
    );
    assert_eq!(blocked(&events).len(), 1, "{events:?}");
}

fn base64(data: &[u8]) -> String {
    let t = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::new();
    for c in data.chunks(3) {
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
}

/// Loads `html` with `load_html` (no response headers) and waits for the subresources.
fn load_html(html: &str) -> (View, Vec<ViewEvent>) {
    let mut v = view();
    v.load_html(html, Url::parse("http://127.0.0.1:9/").unwrap());
    let mut all = v.drain_events();
    let end = Instant::now() + Duration::from_secs(10);
    while v.pending_subresources() > 0 {
        v.pump(Instant::now());
        all.extend(v.drain_events());
        assert!(Instant::now() < end, "timed out");
        std::thread::sleep(Duration::from_millis(2));
    }
    (v, all)
}

#[test]
fn a_meta_policy_applies_to_embedder_loaded_pages_and_data_urls() {
    let (other, other_log) = assets();
    let page = |head: &str, body_extra: &str| {
        format!(
            "<!DOCTYPE html><html><head>{head}</head><body style=\"margin:0\">{body_extra}\
             <img src=\"http://127.0.0.1:{other}/m.png\" width=10 height=10 style=\"display:block\">\
             <img src=\"data:image/png;base64,{}\" width=10 height=10 style=\"display:block\">\
             </body></html>",
            base64(&png(RED))
        )
    };
    let meta = "<meta http-equiv=\"Content-Security-Policy\" content=\"img-src data:\">";
    let (mut v, events) = load_html(&page(meta, ""));
    assert!(nothing_requested(&other_log));
    assert_eq!(blocked(&events).len(), 1, "{events:?}");
    assert_px(&v.render(), 13, RED);
    // `img-src 'none'` blocks the data: image as well.
    let none = "<meta http-equiv=content-security-policy content=\"img-src 'none'\">";
    let (mut v, events) = load_html(&page(none, ""));
    assert_eq!(blocked(&events).len(), 2, "{events:?}");
    assert_px(&v.render(), 13, WHITE);
    // A meta element in the body (not a child of <head>) is not a policy.
    let (_v, events) = load_html(&page("", meta));
    assert!(blocked(&events).is_empty(), "{events:?}");
    assert!(requested(&other_log, "/m.png"));
}
