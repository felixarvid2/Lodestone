//! `<iframe>` end to end (part 1): nested documents from `srcdoc`, `data:` and `http(s)` URLs,
//! sizing, CSP `frame-src`, URL and resource policy, the nesting and count caps, the recursion
//! guard, `@media` and viewport units inside a frame, scrolling and hit testing (link clicks
//! and deferred loading are in `iframes_navigation.rs`). Servers are
//! local `TcpListener`s or a `MockFetcher`; nothing leaves the machine.

use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::sync::{Arc, Mutex};
use std::time::Instant;

use lode_net::MockFetcher;
use lodestone::{
    AllowAll, CancelToken, Destination, Engine, EngineConfig, FetchError, FetchRequest,
    FetchResponse, Fetcher, Frame, HitTestResult, InputEvent, ResourceDecision, ResourcePolicy,
    ResourceRequest, Url, View, ViewConfig, ViewEvent, ViewServices,
};

const WHITE: [u8; 4] = [255, 255, 255, 255];
const RED: [u8; 4] = [255, 0, 0, 255];
const BLUE: [u8; 4] = [0, 0, 255, 255];

fn config(w: u32, h: u32) -> ViewConfig {
    ViewConfig {
        width: w,
        height: h,
        scale_factor: 1.0,
    }
}

/// A view with no fetcher that shows `html` at `https://a.test/`.
fn page(html: &str, w: u32, h: u32) -> View {
    let engine = Engine::new(EngineConfig::default());
    let mut v = engine.create_view(config(w, h), Box::new(AllowAll));
    v.load_html(html, Url::parse("https://a.test/").unwrap());
    v
}

/// A view backed by `mock` that loads `https://a.test/page`.
fn mock_view(mock: &Arc<MockFetcher>, policy: Option<Arc<dyn ResourcePolicy>>) -> View {
    let engine = Engine::new(EngineConfig::default());
    let mut v = engine.create_view_with(
        config(400, 300),
        ViewServices {
            delegate: Box::new(AllowAll),
            fetcher: Some(mock.clone()),
            policy,
        },
    );
    v.load_url("https://a.test/page");
    v.pump(Instant::now());
    v
}

/// `text` as a double-quoted attribute value.
fn esc(text: &str) -> String {
    text.replace('&', "&amp;")
        .replace('"', "&quot;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
}

fn html_doc(body: &str) -> String {
    format!("<!DOCTYPE html><style>body{{margin:0}}</style>{body}")
}

fn respond_html(mock: &MockFetcher, url: &str, headers: &[(&str, &str)], body: &str) {
    let mut h = vec![("Content-Type", "text/html")];
    h.extend_from_slice(headers);
    mock.respond(url, 200, &h, html_doc(body).as_bytes());
}

fn px(f: &Frame, x: u32, y: u32) -> [u8; 4] {
    let i = ((y * f.width + x) * 4) as usize;
    [f.rgba[i], f.rgba[i + 1], f.rgba[i + 2], f.rgba[i + 3]]
}

fn is(f: &Frame, x: u32, y: u32, want: [u8; 4]) -> bool {
    px(f, x, y)
        .iter()
        .zip(want)
        .all(|(a, b)| (i32::from(*a) - i32::from(b)).abs() <= 2)
}

#[track_caller]
fn assert_px(f: &Frame, x: u32, y: u32, want: [u8; 4]) {
    assert!(
        is(f, x, y, want),
        "pixel ({x}, {y}) is {:?}, want {want:?}",
        px(f, x, y)
    );
}

/// A borderless `width` x `height` iframe showing a red `srcdoc` document.
fn red_frame(attrs: &str) -> String {
    html_doc(&format!(
        "<iframe {attrs} srcdoc=\"<body style='margin:0;background:red'>\"></iframe>"
    ))
}

fn frame_of(v: &View, x: f32, y: f32) -> Option<lodestone::FrameHit> {
    v.hit_test(x, y).and_then(|h| h.frame)
}

#[test]
fn srcdoc_renders_clipped_to_the_content_box() {
    let html = html_doc(
        "<iframe style='border:0;width:100px;height:50px;display:block' \
         srcdoc=\"<body style='margin:0;background:red'><div style='width:500px;height:500px;background:blue'></div>\"></iframe>",
    );
    let mut v = page(&html, 300, 200);
    let f = v.render();
    assert_px(&f, 0, 0, BLUE);
    assert_px(&f, 99, 49, BLUE);
    // Outside the content box: the page.
    assert_px(&f, 100, 10, WHITE);
    assert_px(&f, 10, 50, WHITE);
}

#[test]
fn default_size_is_300_by_150_with_an_inset_border() {
    let html = html_doc(
        "<iframe style='display:block' srcdoc=\"<body style='margin:0;background:red'>\"></iframe>",
    );
    let mut v = page(&html, 400, 300);
    let f = v.render();
    // The 2px border, then the content box from 2 to 302 and from 2 to 152.
    assert!(!is(&f, 0, 0, WHITE) && !is(&f, 0, 0, RED), "border drawn");
    assert_px(&f, 2, 2, RED);
    assert_px(&f, 301, 151, RED);
    assert!(!is(&f, 302, 100, RED), "right border");
    assert!(!is(&f, 100, 152, RED), "bottom border");
    assert_px(&f, 320, 100, WHITE);
    // The border box is 304 x 154.
    assert!(v.hit_test(303.0, 153.0).is_some_and(|h| h.tag == "iframe"));
    assert_eq!(
        v.hit_test(304.0, 10.0).map(|h| h.tag).as_deref(),
        Some("body")
    );
}

#[test]
fn width_and_height_attributes_and_css_size_the_frame() {
    let sized = |attrs: &str, style: &str| {
        let mut v = page(
            &red_frame(&format!("{attrs} style='border:0;display:block;{style}'")),
            400,
            300,
        );
        v.render()
    };
    // Attributes only.
    let f = sized("width=120 height=60", "");
    assert_px(&f, 119, 59, RED);
    assert_px(&f, 120, 30, WHITE);
    assert_px(&f, 60, 60, WHITE);
    // A lone width keeps the natural height 150 (an iframe has no ratio).
    let f = sized("width=80", "");
    assert_px(&f, 79, 149, RED);
    assert_px(&f, 80, 10, WHITE);
    assert_px(&f, 10, 150, WHITE);
    // A lone height keeps the natural width 300.
    let f = sized("height=40", "");
    assert_px(&f, 299, 39, RED);
    assert_px(&f, 300, 10, WHITE);
    assert_px(&f, 10, 40, WHITE);
    // CSS wins over the presentational hints, and percentages resolve against the page.
    let f = sized("width=120 height=60", "width:50%;height:20px");
    assert_px(&f, 199, 19, RED);
    assert_px(&f, 200, 10, WHITE);
    assert_px(&f, 10, 20, WHITE);
    // `width:auto` is the natural 300 again, `max-width` and `min-height` apply.
    let f = sized("", "width:auto;max-width:100px;height:10px;min-height:30px");
    assert_px(&f, 99, 29, RED);
    assert_px(&f, 100, 10, WHITE);
    // Invalid attribute values are ignored.
    let f = sized("width=abc height=-5", "");
    assert_px(&f, 299, 149, RED);
}

#[test]
fn no_source_and_about_blank_are_empty_documents() {
    for attrs in ["", "src=about:blank", "src=''", "src='about:blank#x'"] {
        let html = format!(
            "<!DOCTYPE html><style>body{{margin:0;background:#00f}}</style>\
             <iframe {attrs} style='border:0;width:50px;height:50px;display:block'></iframe>"
        );
        let mut v = page(&html, 100, 100);
        let f = v.render();
        // Nothing is painted in the frame: the page shows through.
        assert_px(&f, 10, 10, BLUE);
        assert_px(&f, 49, 49, BLUE);
        assert_px(&f, 60, 10, BLUE);
        let hit = frame_of(&v, 10.0, 10.0).expect("the blank frame is hit");
        assert_eq!(hit.url.as_str(), "about:blank", "{attrs}");
        assert_eq!(hit.depth, 1);
    }
}

#[test]
fn the_page_shows_through_a_frame_without_a_background() {
    let frame = |scheme: &str, css: &str| {
        format!(
            "<iframe style='border:0;width:20px;height:50px;float:left;color-scheme:{scheme}' \
             srcdoc='<style>{css}</style><div></div>'></iframe>"
        )
    };
    let html = format!(
        "<!DOCTYPE html><style>body{{margin:0;background:#00f}}</style>{}{}{}{}{}{}{}",
        frame("normal", ""),
        frame("normal", "html{background:rgba(255,255,255,.5)}"),
        frame(
            "light",
            "div{position:fixed;inset:0;background:rgb(0 0 0/50%)}"
        ),
        frame("normal", ":root{color-scheme:light}"),
        // The text of a light document would not show on a dark page, nor the other way.
        frame("dark", ""),
        frame("dark", ":root{color-scheme:dark}"),
        frame("normal", ":root{color-scheme:dark}"),
    );
    let f = page(&html, 200, 100).render();
    let at = |frame: u32| px(&f, frame * 20 + 10, 25);
    assert_eq!(at(0), BLUE);
    assert!(
        matches!(at(1), [127 | 128, 127 | 128, 255, 255]),
        "{:?}",
        at(1)
    );
    assert!(matches!(at(2), [0, 0, 127 | 128, 255]), "{:?}", at(2));
    let dark = [0x12, 0x12, 0x12, 255];
    assert_eq!([3, 4, 5, 6].map(at), [BLUE, WHITE, BLUE, dark]);
    assert_eq!(at(7), BLUE);
}

#[test]
fn a_srcdoc_document_without_a_doctype_is_not_in_quirks_mode() {
    let at = |source: &str| {
        let html = format!(
            "<!DOCTYPE html><style>body{{margin:0;background:#00f}}</style>\
             <iframe style='border:0;width:50px;height:50px;display:block' {source}></iframe>"
        );
        // In quirks mode the first paragraph of a body has no margin above it.
        let f = page(&html, 100, 60).render();
        (0..50).find(|&y| px(&f, 20, y) == [255, 0, 0, 255])
    };
    let text = "<p><b style=display:block;width:30px;height:9px;background:red></b>";
    let strict = Some(16);
    assert_eq!(at(&format!("srcdoc='<!DOCTYPE html>{text}'")), strict);
    assert_eq!(at(&format!("srcdoc='{text}'")), strict);
    let old = "<!DOCTYPE HTML PUBLIC \"-//W3C//DTD HTML 3.2 Final//EN\">";
    assert_eq!(at(&format!("srcdoc='{old}{text}'")), strict);
}

#[test]
fn fallback_content_is_not_rendered() {
    let html = html_doc(
        "<iframe style='border:0;width:60px;height:30px;font-size:30px;color:red'>XXXXXX</iframe>",
    );
    let mut v = page(&html, 100, 60);
    let f = v.render();
    for y in 0..60 {
        for x in 0..100 {
            let p = px(&f, x, y);
            assert!(
                p == [255, 255, 255, 255],
                "non-white pixel {p:?} at ({x}, {y})"
            );
        }
    }
}

#[test]
fn srcdoc_wins_over_src_and_the_src_is_never_fetched() {
    let mock = Arc::new(MockFetcher::new());
    respond_html(
        &mock,
        "https://a.test/page",
        &[],
        "<iframe style='border:0;width:50px;height:50px;display:block' \
         src='https://a.test/blue' \
         srcdoc=\"<body style='margin:0;background:red'>\"></iframe>",
    );
    respond_html(
        &mock,
        "https://a.test/blue",
        &[],
        "<body style='background:blue'>",
    );
    let mut v = mock_view(&mock, None);
    let f = v.render();
    assert_px(&f, 10, 10, RED);
    assert!(
        mock.calls().iter().all(|c| c.url.path() != "/blue"),
        "src fetched despite srcdoc"
    );
}

#[test]
fn srcdoc_has_its_own_cascade_and_inherits_nothing_from_the_page() {
    // The page's `div` rule must not reach the frame; the frame's `<style>` must not leak out.
    let html = html_doc(
        "<style>div{background:blue;width:40px;height:40px}</style>\
         <iframe style='border:0;width:100px;height:60px;display:block' \
         srcdoc=\"<style>body{margin:0}div{background:red;width:30px;height:30px}</style><div></div>\"></iframe>\
         <div></div>",
    );
    let mut v = page(&html, 200, 200);
    let f = v.render();
    assert_px(&f, 10, 10, RED);
    assert_px(&f, 35, 10, WHITE);
    // The page's own div follows the frame.
    assert_px(&f, 10, 70, BLUE);
}

#[test]
fn data_url_frames_render_html_and_plain_text() {
    let html = html_doc(
        "<iframe style='border:0;width:50px;height:50px;display:block' \
         src='data:text/html,%3Cbody%20style%3D%22margin:0;background:red%22%3E'></iframe>\
         <iframe style='border:0;width:80px;height:40px;display:block;font-size:30px' \
         src='data:text/plain,XXXXXX'></iframe>\
         <iframe style='border:0;width:50px;height:50px;display:block' \
         src='data:image/png;base64,AAAA'></iframe>",
    );
    let mut v = page(&html, 200, 200);
    let f = v.render();
    assert_px(&f, 10, 10, RED);
    // Plain text is a `<pre>` document: some dark text pixels in the second frame.
    let dark = (50..90)
        .flat_map(|y| (0..80).map(move |x| (x, y)))
        .filter(|&(x, y)| px(&f, x, y)[0] < 100)
        .count();
    assert!(dark > 20, "text drawn ({dark} dark pixels)");
    // A data: type that is not a document leaves the frame empty.
    assert_px(&f, 10, 100, WHITE);
}

// ---- http(s) through a local TcpListener -------------------------------------------------

type Log = Arc<Mutex<Vec<String>>>;

fn server(route: impl Fn(&str) -> (u16, String, Vec<u8>) + Send + 'static) -> (u16, Log) {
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
            let (status, ctype, body) = route(&path);
            let out = format!(
                "HTTP/1.0 {status} X\r\nContent-Type: {ctype}\r\nContent-Length: {}\r\n\r\n",
                body.len()
            );
            let _ = stream.write_all(out.as_bytes());
            let _ = stream.write_all(&body);
        }
    });
    (port, log)
}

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

#[test]
fn http_frame_with_its_own_stylesheet_from_a_local_server() {
    let (port, log) = server(|path| match path {
        "/" => (
            200,
            "text/html".into(),
            b"<!DOCTYPE html><link rel=stylesheet href=/s.css><body><div id=d></div>".to_vec(),
        ),
        "/s.css" => (
            200,
            "text/css".into(),
            b"body{margin:0}#d{width:40px;height:40px;background:red}".to_vec(),
        ),
        _ => (404, "text/plain".into(), Vec::new()),
    });
    let engine = Engine::new(EngineConfig::default());
    let mut v = engine.create_view_with(
        config(200, 100),
        ViewServices {
            delegate: Box::new(AllowAll),
            fetcher: Some(Arc::new(TcpFetcher)),
            policy: None,
        },
    );
    let page = format!(
        "<!DOCTYPE html><style>body{{margin:0}}</style>\
         <iframe style='border:0;width:100px;height:60px;display:block' \
         src='http://127.0.0.1:{port}/'></iframe>"
    );
    v.load_html(
        &page,
        Url::parse(&format!("http://127.0.0.1:{port}/page")).unwrap(),
    );
    let f = v.render();
    assert_px(&f, 10, 10, RED);
    assert_px(&f, 50, 10, WHITE);
    let seen = log.lock().unwrap().clone();
    assert!(
        seen.contains(&"/".to_string()) && seen.contains(&"/s.css".to_string()),
        "{seen:?}"
    );
    // Rendering again (and scrolling) never fetches the frame again.
    v.render();
    v.send_input(InputEvent::Wheel { delta_y: 10.0 });
    v.render();
    assert_eq!(log.lock().unwrap().len(), seen.len(), "fetched again");
}

#[test]
fn failed_or_unusable_responses_leave_the_frame_empty() {
    let mock = Arc::new(MockFetcher::new());
    respond_html(
        &mock,
        "https://a.test/page",
        &[],
        "<style>body{background:#00f}iframe{display:block;border:0;width:30px;height:30px}</style>\
         <iframe src=/ok></iframe><iframe src=/missing></iframe><iframe src=/image></iframe>\
         <iframe src=/deny></iframe><iframe src=/same></iframe><iframe src=/gone></iframe>
         <iframe src=/no></iframe>",
    );
    respond_html(
        &mock,
        "https://a.test/ok",
        &[],
        "<body style='margin:0;background:red'>",
    );
    mock.respond(
        "https://a.test/missing",
        404,
        &[("Content-Type", "text/html")],
        b"",
    );
    // The page of the server for an error, with the checks of any other.
    let red = b"<body style='margin:0;background:red'>";
    mock.respond(
        "https://a.test/gone",
        410,
        &[("Content-Type", "text/html")],
        red,
    );
    mock.respond(
        "https://a.test/no",
        403,
        &[("Content-Type", "text/html"), ("X-Frame-Options", "DENY")],
        red,
    );
    mock.respond(
        "https://a.test/image",
        200,
        &[("Content-Type", "image/png")],
        b"\x89PNG",
    );
    respond_html(
        &mock,
        "https://a.test/deny",
        &[("X-Frame-Options", "DENY")],
        "<body style='margin:0;background:red'>",
    );
    respond_html(
        &mock,
        "https://a.test/same",
        &[("X-Frame-Options", "SAMEORIGIN")],
        "<body style='margin:0;background:red'>",
    );
    let mut v = mock_view(&mock, None);
    let f = v.render();
    assert_px(&f, 5, 5, RED);
    // Nothing is painted for the failed ones: the page's blue shows through.
    for row in 1..4 {
        assert_px(&f, 5, row * 30 + 5, BLUE);
    }
    // Same origin: SAMEORIGIN allows it.
    assert_px(&f, 5, 125, RED);
    assert_px(&f, 5, 155, RED);
    assert_px(&f, 5, 185, BLUE);
}

#[test]
fn frame_requests_carry_the_referrer_and_follow_the_referrerpolicy_attribute() {
    let mock = Arc::new(MockFetcher::new());
    respond_html(
        &mock,
        "https://a.test/page",
        &[],
        "<iframe src='https://a.test/dir/one'></iframe>\
         <iframe src='https://b.test/two' referrerpolicy=no-referrer></iframe>\
         <iframe src='https://b.test/three'></iframe>",
    );
    for u in [
        "https://a.test/dir/one",
        "https://b.test/two",
        "https://b.test/three",
    ] {
        respond_html(&mock, u, &[], "");
    }
    let _v = mock_view(&mock, None);
    let calls = mock.calls();
    let referrer = |url: &str| {
        calls
            .iter()
            .find(|c| c.url.as_str() == url)
            .unwrap_or_else(|| panic!("no request for {url}"))
            .referrer
            .as_ref()
            .map(|r| r.to_string())
    };
    assert_eq!(
        referrer("https://a.test/dir/one").as_deref(),
        Some("https://a.test/page")
    );
    assert_eq!(referrer("https://b.test/two"), None);
    // The default policy sends the origin cross-origin.
    assert_eq!(
        referrer("https://b.test/three").as_deref(),
        Some("https://a.test/")
    );
    assert!(
        calls
            .iter()
            .filter(|c| c.url.path() != "/page")
            .all(|c| c.destination == Destination::Frame)
    );
}

// ---- policy --------------------------------------------------------------------------------

/// A page at `https://a.test/page` with the CSP `csp` framing `https://a.test/f` (red) and
/// `https://b.test/f` (red), side by side. Returns the rendering and the requested URLs.
fn framed_with_csp(csp: &str) -> (Frame, Vec<String>) {
    let mock = Arc::new(MockFetcher::new());
    respond_html(
        &mock,
        "https://a.test/page",
        &[("Content-Security-Policy", csp)],
        "<style>body{background:#00f}iframe{display:block;border:0;width:30px;height:30px}</style>\
         <iframe src='https://a.test/f'></iframe><iframe src='https://b.test/f'></iframe>\
         <iframe src='data:text/html,%3Cbody%20style%3D%22margin:0;background:red%22%3E'></iframe>",
    );
    for u in ["https://a.test/f", "https://b.test/f"] {
        respond_html(&mock, u, &[], "<body style='margin:0;background:red'>");
    }
    let mut v = mock_view(&mock, None);
    let f = v.render();
    let urls = mock.calls().iter().map(|c| c.url.to_string()).collect();
    (f, urls)
}

#[test]
fn csp_frame_src_and_its_fallbacks_block_frames() {
    // Row 0: https://a.test, row 1: https://b.test, row 2: data:.
    let rows = |f: &Frame| [is(f, 5, 5, RED), is(f, 5, 35, RED), is(f, 5, 65, RED)];
    let (f, urls) = framed_with_csp("frame-src 'none'");
    assert_eq!(rows(&f), [false, false, false]);
    assert!(!urls.iter().any(|u| u.ends_with("/f")), "{urls:?}");
    let (f, urls) = framed_with_csp("frame-src 'self'");
    assert_eq!(rows(&f), [true, false, false]);
    assert!(!urls.contains(&"https://b.test/f".to_string()), "{urls:?}");
    // `child-src` is the fallback of `frame-src`, `default-src` of both.
    let (f, _) = framed_with_csp("child-src https://b.test data:");
    assert_eq!(rows(&f), [false, true, true]);
    let (f, _) = framed_with_csp("default-src 'self' 'unsafe-inline'");
    assert_eq!(rows(&f), [true, false, false]);
    let (f, _) = framed_with_csp(
        "default-src 'none'; style-src 'unsafe-inline'; child-src 'self'; frame-src https://b.test",
    );
    assert_eq!(rows(&f), [false, true, false]);
    // A policy without any of the three directives restricts nothing.
    let (f, _) = framed_with_csp("img-src 'none'");
    assert_eq!(rows(&f), [true, true, true]);
}

#[test]
fn csp_meta_applies_to_srcdoc_children_too() {
    // The srcdoc frame inherits the page's policy, so its own frame is blocked as well.
    let html = "<!DOCTYPE html><meta http-equiv='Content-Security-Policy' content=\"frame-src data:\">\
        <style>body{margin:0}</style>\
        <iframe style='border:0;width:60px;height:60px;display:block' srcdoc=\"\
        <style>body{margin:0}</style><iframe style='border:0;width:30px;height:30px;display:block' \
        src='https://b.test/f'></iframe>\"></iframe>";
    let mock = Arc::new(MockFetcher::new());
    respond_html(
        &mock,
        "https://b.test/f",
        &[],
        "<body style='background:red'>",
    );
    let engine = Engine::new(EngineConfig::default());
    let mut v = engine.create_view_with(
        config(100, 100),
        ViewServices {
            delegate: Box::new(AllowAll),
            fetcher: Some(mock.clone()),
            policy: None,
        },
    );
    v.load_html(html, Url::parse("https://a.test/").unwrap());
    let f = v.render();
    assert_px(&f, 5, 5, WHITE);
    assert!(mock.calls().is_empty(), "{:?}", mock.calls());
}

#[test]
fn url_policy_blocks_bad_schemes_ports_files_and_mixed_content() {
    let mock = Arc::new(MockFetcher::new());
    let mut body =
        String::from("<style>iframe{display:block;border:0;width:10px;height:10px}</style>");
    let blocked = [
        "javascript:alert(1)",
        "ftp://a.test/x",
        "file:///etc/hostname",
        "http://b.test/mixed",
        "https://a.test:25/bad-port",
        "about:srcdoc",
        "view-source:https://a.test/f",
    ];
    for u in blocked {
        body.push_str(&format!("<iframe src='{u}'></iframe>"));
    }
    respond_html(&mock, "https://a.test/page", &[], &body);
    for u in ["http://b.test/mixed", "https://a.test:25/bad-port"] {
        respond_html(&mock, u, &[], "<body style='background:red'>");
    }
    let mut v = mock_view(&mock, None);
    let f = v.render();
    for row in 0..blocked.len() as u32 {
        assert_px(&f, 5, row * 10 + 5, WHITE);
    }
    assert_eq!(mock.calls().len(), 1, "only the page was requested");
}

struct BlockFrames(Mutex<Vec<ResourceRequest>>);

impl ResourcePolicy for BlockFrames {
    fn resource_request(&self, request: &ResourceRequest) -> ResourceDecision {
        self.0.lock().unwrap().push(request.clone());
        if request.destination == Destination::Frame && request.url.path().starts_with("/blocked") {
            ResourceDecision::Block
        } else {
            ResourceDecision::Allow
        }
    }
}

#[test]
fn the_embedder_policy_is_asked_with_the_frame_destination() {
    let mock = Arc::new(MockFetcher::new());
    respond_html(
        &mock,
        "https://a.test/page",
        &[],
        "<style>iframe{display:block;border:0;width:10px;height:10px}</style>\
         <iframe src=/blocked></iframe><iframe src=/allowed></iframe>",
    );
    for u in ["https://a.test/blocked", "https://a.test/allowed"] {
        respond_html(&mock, u, &[], "<body style='margin:0;background:red'>");
    }
    let policy = Arc::new(BlockFrames(Mutex::new(Vec::new())));
    let mut v = mock_view(&mock, Some(policy.clone()));
    let f = v.render();
    assert_px(&f, 5, 5, WHITE);
    assert_px(&f, 5, 15, RED);
    assert!(mock.calls().iter().all(|c| c.url.path() != "/blocked"));
    let seen = policy.0.lock().unwrap();
    assert!(
        seen.iter()
            .any(|r| r.destination == Destination::Frame && r.url.path() == "/blocked")
    );
}

#[test]
fn a_redirect_hop_is_checked_by_the_policy() {
    let mock = Arc::new(MockFetcher::new());
    respond_html(
        &mock,
        "https://a.test/page",
        &[],
        "<iframe style='border:0;width:10px;height:10px' src=/hop></iframe>",
    );
    mock.respond(
        "https://a.test/hop",
        302,
        &[("Location", "/blocked-target")],
        b"",
    );
    respond_html(
        &mock,
        "https://a.test/blocked-target",
        &[],
        "<body style='background:red'>",
    );
    let policy = Arc::new(BlockFrames(Mutex::new(Vec::new())));
    let mut v = mock_view(&mock, Some(policy));
    let f = v.render();
    assert_px(&f, 5, 5, WHITE);
    assert!(
        mock.calls()
            .iter()
            .all(|c| c.url.path() != "/blocked-target")
    );
}

// ---- caps and recursion --------------------------------------------------------------------

#[test]
fn nesting_is_capped_at_eight_levels() {
    let mock = Arc::new(MockFetcher::new());
    let frame = |next: usize| {
        format!(
            "<iframe style='border:0;width:100%;height:100%;display:block' src=/n{next}></iframe>"
        )
    };
    respond_html(&mock, "https://a.test/page", &[], &frame(1));
    for i in 1..12 {
        respond_html(&mock, &format!("https://a.test/n{i}"), &[], &frame(i + 1));
    }
    let mut v = mock_view(&mock, None);
    v.render();
    let hit = frame_of(&v, 200.0, 100.0).expect("innermost frame hit");
    // Level 8 is the deepest document; its own `<iframe>` has no document.
    assert_eq!(hit.depth, 8);
    assert_eq!(hit.tag, "iframe");
    let requested = mock
        .calls()
        .iter()
        .filter(|c| c.url.path().starts_with("/n"))
        .count();
    assert_eq!(requested, 8, "frames past the cap are not fetched");
}

#[test]
fn a_page_holds_at_most_64_frames() {
    let mut body =
        String::from("<style>iframe{display:block;border:0;width:10px;height:10px}</style>");
    for _ in 0..70 {
        body.push_str("<iframe srcdoc=\"<body style='margin:0;background:red'>\"></iframe>");
    }
    let mut v = page(&html_doc(&body), 50, 750);
    let f = v.render();
    assert_px(&f, 5, 63 * 10 + 5, RED);
    assert_px(&f, 5, 64 * 10 + 5, WHITE);
    assert_px(&f, 5, 69 * 10 + 5, WHITE);
}

#[test]
fn frames_count_across_nesting_in_tree_order() {
    // Each of the 40 outer frames holds one inner frame: 80 frames, the cap stops at 64.
    let inner = "<iframe srcdoc=\"<body style='margin:0;background:red'>\" \
                 style='border:0;width:5px;height:5px;display:block'></iframe>";
    let outer = format!("<body style='margin:0'>{inner}");
    let mut body =
        String::from("<style>iframe{display:block;border:0;width:10px;height:10px}</style>");
    for _ in 0..40 {
        body.push_str(&format!("<iframe srcdoc=\"{}\"></iframe>", esc(&outer)));
    }
    let mut v = page(&html_doc(&body), 50, 420);
    let f = v.render();
    // Outer frame k (0-based) is frame number 2k+1 and its inner frame 2k+2: the first 32 outer
    // frames get an inner frame (2k+2 <= 64); the 33rd (frame 65) and the rest stay empty even
    // though only 40 frames sit directly in the page.
    assert_px(&f, 2, 31 * 10 + 2, RED);
    assert!(frame_of(&v, 2.0, 31.0 * 10.0 + 2.0).is_some_and(|h| h.depth == 2));
    assert!(!is(&f, 2, 32 * 10 + 2, RED));
    assert!(frame_of(&v, 2.0, 32.0 * 10.0 + 2.0).is_none());
    assert!(frame_of(&v, 2.0, 39.0 * 10.0 + 2.0).is_none());
}

#[test]
fn a_frame_with_an_ancestors_url_stays_empty() {
    let mock = Arc::new(MockFetcher::new());
    // The page frames itself.
    respond_html(
        &mock,
        "https://a.test/page",
        &[],
        "<iframe style='border:0;width:100px;height:100px;display:block' src=/page></iframe>",
    );
    let mut v = mock_view(&mock, None);
    v.render();
    assert!(frame_of(&v, 10.0, 10.0).is_none());
    assert_eq!(
        v.hit_test(10.0, 10.0).map(|h| h.tag).as_deref(),
        Some("iframe")
    );
    assert_eq!(
        mock.calls().len(),
        1,
        "no second request for the page itself"
    );

    // a -> b -> a: the inner frame of b (showing a) stays empty.
    let mock = Arc::new(MockFetcher::new());
    let f = |src: &str| {
        format!(
            "<iframe style='border:0;width:200px;height:100px;display:block' src={src}></iframe>"
        )
    };
    respond_html(&mock, "https://a.test/page", &[], &f("/b"));
    respond_html(&mock, "https://a.test/b", &[], &f("/page"));
    let mut v = mock_view(&mock, None);
    v.render();
    let hit = frame_of(&v, 10.0, 10.0).expect("frame b");
    assert_eq!((hit.depth, hit.tag.as_str()), (1, "iframe"));
    assert_eq!(mock.calls().len(), 2);
}

// ---- media queries, viewport, scrolling, hit testing -------------------------------------

#[test]
fn media_queries_and_viewport_units_use_the_frame_size() {
    let doc = "<style>body{margin:0;background:blue}@media (max-width:150px){body{background:red}}\
               #v{width:50vw;height:10px;background:#0f0}</style><div id=v></div>";
    let html = html_doc(&format!(
        "<iframe style='border:0;height:40px;display:block' width=100 srcdoc=\"{doc}\"></iframe>\
         <iframe style='border:0;height:40px;display:block' width=200 srcdoc=\"{doc}\"></iframe>"
    ));
    let mut v = page(&html, 500, 200);
    let f = v.render();
    // The page is 500 wide, so the media query matches only because of the frame's width.
    assert_px(&f, 90, 30, RED);
    assert_px(&f, 190, 70, BLUE);
    // 50vw of a 100 px and of a 200 px frame.
    assert_px(&f, 49, 5, [0, 255, 0, 255]);
    assert_px(&f, 51, 5, RED);
    assert_px(&f, 99, 45, [0, 255, 0, 255]);
    assert_px(&f, 101, 45, BLUE);
}

#[test]
fn resizing_the_page_resizes_percentage_frames_and_reevaluates_media() {
    let doc = "<style>body{margin:0;background:blue}@media (max-width:150px){body{background:red}}</style>";
    let html = html_doc(&format!(
        "<iframe style='border:0;width:50%;height:40px;display:block' srcdoc=\"{doc}\"></iframe>"
    ));
    let mut v = page(&html, 400, 100);
    let f = v.render();
    assert_px(&f, 150, 10, BLUE);
    assert_px(&f, 250, 10, WHITE);
    v.resize(config(200, 100));
    let f = v.render();
    assert_px(&f, 50, 10, RED);
    assert_px(&f, 150, 10, WHITE);
}

// Keep the link's line inside its 10px box so wheel chaining has a fixed
// endpoint independent of the default font metrics.
const SCROLL_DOC: &str = "<body style='margin:0'>\
    <div id=top style='height:100px;background:red'></div>\
    <div id=mid style='height:100px;background:#0f0'></div>\
    <div id=bottom style='height:100px;background:blue'></div>\
    <a id=l href='https://x.test/next' style='display:block;height:10px;font-size:8px;line-height:10px'>l</a>";

fn scroll_page() -> View {
    let html = html_doc(&format!(
        "<iframe style='border:0;width:100px;height:100px;display:block' srcdoc=\"{SCROLL_DOC}\"></iframe>\
         <div style='height:1000px'></div>"
    ));
    page(&html, 200, 200)
}

#[test]
fn a_visible_line_can_extend_the_frame_scroll_range_past_its_block() {
    let html = html_doc(
        r#"<iframe style="border:0;width:100px;height:100px;display:block"
        srcdoc="<body style='margin:0'><div style='height:300px'></div>
        <div style='height:10px;line-height:30px'>x</div>"></iframe>"#,
    );
    let mut v = page(&html, 200, 200);
    v.send_input(InputEvent::WheelAt {
        x: 10.,
        y: 10.,
        delta_x: 0.,
        delta_y: 500.,
    });
    assert_eq!(frame_of(&v, 10., 10.).unwrap().scroll_y, 230.);
}

#[test]
fn the_wheel_scrolls_the_frame_first_then_the_page() {
    let mut v = scroll_page();
    assert_px(&v.render(), 10, 10, RED);
    // Over the frame: the frame moves, the page does not.
    v.send_input(InputEvent::WheelAt {
        x: 10.0,
        y: 10.0,
        delta_x: 0.0,
        delta_y: 100.0,
    });
    assert_eq!(v.scroll_y(), 0.0);
    let f = v.render();
    assert_px(&f, 10, 10, [0, 255, 0, 255]);
    assert_px(&f, 10, 99, [0, 255, 0, 255]);
    // Outside the frame the page moves.
    v.send_input(InputEvent::WheelAt {
        x: 150.0,
        y: 10.0,
        delta_x: 0.0,
        delta_y: 30.0,
    });
    assert_eq!(v.scroll_y(), 30.0);
    v.send_input(InputEvent::WheelAt {
        x: 150.0,
        y: 10.0,
        delta_x: 0.0,
        delta_y: -30.0,
    });
    // The frame is clamped to its document: 310 px tall in a 100 px frame.
    for _ in 0..2 {
        v.send_input(InputEvent::WheelAt {
            x: 10.0,
            y: 10.0,
            delta_x: 0.0,
            delta_y: 100.0,
        });
    }
    let hit = frame_of(&v, 10.0, 10.0).unwrap();
    assert_eq!(hit.scroll_y, 210.0);
    // At its end the frame hands the wheel to the page.
    v.send_input(InputEvent::WheelAt {
        x: 10.0,
        y: 10.0,
        delta_x: 0.0,
        delta_y: 50.0,
    });
    assert_eq!(v.scroll_y(), 50.0);
    // Scrolling back up scrolls the frame again.
    v.send_input(InputEvent::WheelAt {
        x: 10.0,
        y: 10.0,
        delta_x: 0.0,
        delta_y: -10.0,
    });
    assert_eq!(v.scroll_y(), 50.0);
    assert_eq!(frame_of(&v, 10.0, 10.0).unwrap().scroll_y, 200.0);
    // A non-finite delta is ignored.
    v.send_input(InputEvent::WheelAt {
        x: 10.0,
        y: 10.0,
        delta_x: 0.0,
        delta_y: f32::NAN,
    });
    assert_eq!(v.scroll_y(), 50.0);
}

/// The scroll groups of the page's display list: their element and offset.
fn scroll_groups(v: &mut View) -> Vec<lode_paint::ScrollLayer> {
    let s = v.paint_snapshot().expect("a page");
    s.list
        .items
        .iter()
        .filter_map(|i| match i {
            lode_paint::DisplayItem::PushScroll { scroll } => Some(*scroll),
            _ => None,
        })
        .collect()
}

/// A frame whose document only ever scrolls itself is painted unscrolled in a scroll group,
/// for a compositor to scroll: what is shown and hit is the scrolled document all the same,
/// and [`View::scroll_layer_to`] scrolls the frame's document.
#[test]
fn a_scrolling_frame_document_is_a_scroll_group() {
    let mut v = scroll_page();
    let groups = scroll_groups(&mut v);
    assert_eq!(groups.len(), 1, "{groups:?}");
    let g = groups[0];
    assert_eq!((g.offset.x, g.offset.y), (0.0, 0.0));
    assert_eq!((g.max_x, g.max_y, g.chain), (0.0, 210.0, true));
    assert_eq!((g.port.width, g.port.height), (100.0, 100.0));
    // The wheel scrolls the frame, and the group follows.
    v.send_input(InputEvent::WheelAt {
        x: 10.0,
        y: 10.0,
        delta_x: 0.0,
        delta_y: 100.0,
    });
    assert_eq!(scroll_groups(&mut v)[0].offset.y, 100.0);
    let f = v.render();
    assert_px(&f, 10, 10, [0, 255, 0, 255]);
    // A compositor's scroll goes to the frame's document, clamped.
    v.scroll_layer_to(g.node, 0.0, 150.0);
    assert_eq!(frame_of(&v, 10.0, 10.0).unwrap().scroll_y, 150.0);
    assert_eq!(scroll_groups(&mut v)[0].offset.y, 150.0);
    let f = v.render();
    assert_px(&f, 10, 10, [0, 255, 0, 255]);
    assert_px(&f, 10, 60, BLUE);
    assert_eq!(
        frame_of(&v, 10.0, 60.0).unwrap().id.as_deref(),
        Some("bottom")
    );
    v.scroll_layer_to(g.node, 0.0, 5000.0);
    assert_eq!(frame_of(&v, 10.0, 10.0).unwrap().scroll_y, 210.0);
    assert_eq!(v.scroll_y(), 0.0);
}

/// A frame stays on the view's paint when a wheel over it may need more than its document's
/// own scroll and the scroll groups in it: a box or frame in it that keeps a wheel it cannot use,
/// a box in it with a `local` background or around a frame, a scrollable box around it (which
/// takes what the frame passes on) or a frame that fits.
#[test]
fn a_frame_whose_wheels_need_the_view_is_no_scroll_group() {
    let iframe = |doc: &str| {
        format!(
            "<iframe style='border:0;width:100px;height:100px;display:block' srcdoc=\"{doc}\">\
             </iframe>"
        )
    };
    let tall = "<div style='height:300px'></div>";
    for (what, body) in [
        (
            "a box in it keeps wheels",
            iframe(&format!(
                "<div style='overflow:auto;height:50px;overscroll-behavior:contain'>x</div>{tall}"
            )),
        ),
        (
            "a box in it has a local background",
            iframe(&format!(
                "<div style='overflow:auto;height:50px;background:linear-gradient(red,blue) local'>\
                 <div style='height:200px'></div></div>{tall}"
            )),
        ),
        (
            "a box around it scrolls",
            format!(
                "<div style='overflow:auto;height:150px'>{}<div style='height:300px'></div></div>",
                iframe(SCROLL_DOC)
            ),
        ),
        (
            "a frame in it keeps wheels",
            iframe(&format!(
                "<iframe style='border:0;width:50px;height:50px;display:block' \
                 srcdoc='<div style=overflow:auto;height:20px;overscroll-behavior:contain>x</div>'>\
                 </iframe>{tall}"
            )),
        ),
        (
            "a box in it scrolls around a frame",
            iframe(&format!(
                "<div style='overflow:auto;height:50px'>\
                 <iframe style='border:0;width:50px;height:50px;display:block' srcdoc='x'></iframe>\
                 <div style='height:200px'></div></div>{tall}"
            )),
        ),
        (
            "a box in it scrolls around a sticky box in a transformed box",
            iframe(&format!(
                "<div style='overflow:auto;height:50px'><div style='transform:scale(1)'>\
                 <div style='position:sticky;top:0;height:10px'></div>\
                 <div style='height:200px'></div></div></div>{tall}"
            )),
        ),
        (
            "it scrolls sideways around a sticky box placed sideways",
            iframe(
                "<div style='position:sticky;left:0;width:20px;height:10px'></div>\
                 <div style='width:300px;height:300px'></div>",
            ),
        ),
        ("it fits", iframe("<p>x")),
    ] {
        let mut v = page(
            &html_doc(&format!("{body}<div style='height:1000px'></div>")),
            200,
            200,
        );
        let groups = scroll_groups(&mut v);
        assert!(
            groups
                .iter()
                .all(|g| g.port.width != 100.0 || g.port.height != 100.0),
            "{what}: {groups:?}"
        );
    }
}

/// A box that scrolls in a frame whose document is a scroll group is a scroll group inside it,
/// named by an alias: [`View::scroll_layer_to`] with the alias scrolls the box, and what is shown
/// and hit follows.
#[test]
fn a_box_in_a_frame_is_a_scroll_group_inside_the_frame() {
    let doc = "<body style='margin:0'><div id=box style='overflow:auto;height:50px'>\
               <div id=red style='height:50px;background:#f00'></div>\
               <div id=blue style='height:150px;background:#00f'></div></div>\
               <div style='height:300px'></div></body>";
    let html = html_doc(&format!(
        "<iframe style='border:0;width:100px;height:100px;display:block' srcdoc=\"{doc}\">\
         </iframe><div style='height:1000px'></div>"
    ));
    let mut v = page(&html, 200, 200);
    let groups = scroll_groups(&mut v);
    let frame = groups
        .iter()
        .find(|g| g.port.width == 100.0 && g.port.height == 100.0)
        .unwrap_or_else(|| panic!("{groups:?}"));
    assert!(!frame.node.is_alias());
    let inner = groups
        .iter()
        .find(|g| g.node.is_alias())
        .unwrap_or_else(|| panic!("{groups:?}"));
    // In the page's coordinates, with the frame at the top-left.
    assert_eq!((inner.port.y, inner.port.height), (0.0, 50.0), "{inner:?}");
    assert_eq!(
        frame_of(&v, 10.0, 10.0).and_then(|h| h.id).as_deref(),
        Some("red")
    );
    v.scroll_layer_to(inner.node, 0.0, 60.0);
    let groups = scroll_groups(&mut v);
    let moved = groups
        .iter()
        .find(|g| g.node == inner.node)
        .expect("the same alias");
    assert_eq!(moved.offset.y, 60.0);
    assert_eq!(
        frame_of(&v, 10.0, 10.0).and_then(|h| h.id).as_deref(),
        Some("blue")
    );
    let f = v.render();
    let i = ((10 * f.width + 10) * 4) as usize;
    assert_eq!(&f.rgba[i..i + 4], &[0, 0, 255, 255]);
    // An alias that names nothing, or a node of no layer, changes nothing.
    v.scroll_layer_to(lode_dom::NodeId::alias(9999), 0.0, 10.0);
    assert_eq!(
        frame_of(&v, 10.0, 10.0).and_then(|h| h.id).as_deref(),
        Some("blue")
    );
}

/// A frame that scrolls in a frame whose document is a scroll group is a scroll group inside
/// it, named by an alias: [`View::scroll_layer_to`] with the alias scrolls the inner frame's
/// document, and the outer frame's scroll moves it along.
#[test]
fn a_frame_in_a_frame_is_a_scroll_group_inside_it() {
    let inner = "<body style='margin:0'><div id=red style='height:80px;background:#f00'></div>\
                 <div id=blue style='height:400px;background:#00f'></div>";
    let outer = format!(
        "<body style='margin:0'><iframe style='border:0;width:80px;height:80px;display:block' \
         srcdoc=\"{}\"></iframe><div id=green style='height:300px;background:#0f0'></div>",
        esc(inner)
    );
    let html = html_doc(&format!(
        "<iframe style='border:0;width:100px;height:100px;display:block' srcdoc=\"{}\">\
         </iframe><div style='height:1000px'></div>",
        esc(&outer)
    ));
    let mut v = page(&html, 200, 200);
    let groups = scroll_groups(&mut v);
    let frame = groups
        .iter()
        .find(|g| !g.node.is_alias() && g.port.width == 100.0)
        .copied()
        .unwrap_or_else(|| panic!("{groups:?}"));
    let nested = groups
        .iter()
        .find(|g| g.node.is_alias() && g.port.width == 80.0)
        .copied()
        .unwrap_or_else(|| panic!("{groups:?}"));
    assert_eq!(
        (nested.port.y, nested.port.height),
        (0.0, 80.0),
        "{nested:?}"
    );
    assert_eq!(
        frame_of(&v, 10.0, 10.0).and_then(|h| h.id).as_deref(),
        Some("red")
    );
    v.scroll_layer_to(nested.node, 0.0, 100.0);
    let groups = scroll_groups(&mut v);
    let moved = groups
        .iter()
        .find(|g| g.node == nested.node)
        .expect("the same alias");
    assert_eq!(moved.offset.y, 100.0);
    assert_eq!(
        frame_of(&v, 10.0, 10.0).and_then(|h| h.id).as_deref(),
        Some("blue")
    );
    let f = v.render();
    let i = ((10 * f.width + 10) * 4) as usize;
    assert_eq!(&f.rgba[i..i + 4], &[0, 0, 255, 255]);
    // The outer frame scrolls and takes the nested one along: below it, the green.
    v.scroll_layer_to(frame.node, 0.0, 30.0);
    let f = v.render();
    let i = ((60 * f.width + 10) * 4) as usize;
    assert_eq!(&f.rgba[i..i + 4], &[0, 255, 0, 255]);
    assert_eq!(
        frame_of(&v, 10.0, 60.0).and_then(|h| h.id).as_deref(),
        Some("green")
    );
}

/// A frame whose document has a sticky header is a scroll group: the header is painted in a
/// sticky group inside it that moves with the frame's scroll, and paint and hit testing keep it
/// at the top of the frame.
#[test]
fn a_frame_with_a_sticky_header_is_a_scroll_group() {
    let doc = "<body style='margin:0'><div id=head style='position:sticky;top:0;height:20px;\
               background:#f00'></div><div id=body style='height:400px;background:#00f'></div>";
    let html = html_doc(&format!(
        "<iframe style='border:0;width:100px;height:100px;display:block' srcdoc=\"{}\">\
         </iframe><div style='height:1000px'></div>",
        esc(doc)
    ));
    let mut v = page(&html, 200, 200);
    let s = v.paint_snapshot().expect("a page");
    let (mut depth, mut sticky_in_scroll) = (0, false);
    for item in &s.list.items {
        match item {
            lode_paint::DisplayItem::PushScroll { .. } => depth += 1,
            lode_paint::DisplayItem::PopScroll => depth -= 1,
            lode_paint::DisplayItem::PushSticky { .. } => sticky_in_scroll |= depth > 0,
            _ => {}
        }
    }
    assert!(sticky_in_scroll, "{:?}", s.list.items);
    let frame = scroll_groups(&mut v)
        .into_iter()
        .find(|g| g.port.width == 100.0)
        .expect("the frame is a scroll group");
    for y in [0.0, 100.0, 300.0] {
        v.scroll_layer_to(frame.node, 0.0, y);
        let f = v.render();
        let at = |x: u32, y: u32| {
            let i = ((y * f.width + x) * 4) as usize;
            [f.rgba[i], f.rgba[i + 1], f.rgba[i + 2], f.rgba[i + 3]]
        };
        assert_eq!(at(10, 10), [255, 0, 0, 255], "the header at {y}");
        assert_eq!(at(10, 50), [0, 0, 255, 255], "the body at {y}");
        assert_eq!(
            frame_of(&v, 10.0, 10.0).and_then(|h| h.id).as_deref(),
            Some("head"),
            "at {y}"
        );
        assert_eq!(
            frame_of(&v, 10.0, 50.0).and_then(|h| h.id).as_deref(),
            Some("body"),
            "at {y}"
        );
    }
}

/// A box with a sticky header in a frame's document is a scroll group inside the frame's: the
/// header is placed for the box's offset.
#[test]
fn a_box_with_a_sticky_header_in_a_frame_is_a_scroll_group_inside_it() {
    let doc = "<body style='margin:0'><div id=box style='overflow:auto;height:60px'><div>\
               <div id=head style='position:sticky;top:0;height:20px;background:#f00'></div>\
               <div id=body style='height:400px;background:#00f'></div></div></div>\
               <div style='height:400px'></div>";
    let html = html_doc(&format!(
        "<iframe style='border:0;width:100px;height:100px;display:block' srcdoc=\"{}\">\
         </iframe><div style='height:1000px'></div>",
        esc(doc)
    ));
    let mut v = page(&html, 200, 200);
    let groups = scroll_groups(&mut v);
    let inner = groups
        .iter()
        .find(|g| g.port.height == 60.0)
        .unwrap_or_else(|| panic!("the box is a scroll group: {groups:?}"))
        .node;
    assert!(groups.iter().any(|g| g.port.height == 100.0), "{groups:?}");
    let s = v.paint_snapshot().expect("a page");
    let (mut depth, mut deepest) = (0, 0);
    for item in &s.list.items {
        match item {
            lode_paint::DisplayItem::PushScroll { .. } => depth += 1,
            lode_paint::DisplayItem::PopScroll => depth -= 1,
            lode_paint::DisplayItem::PushSticky { .. } => deepest = deepest.max(depth),
            _ => {}
        }
    }
    assert_eq!(
        deepest, 2,
        "the header is a sticky group in the box's scroll group"
    );
    for y in [0.0, 50.0, 200.0] {
        v.scroll_layer_to(inner, 0.0, y);
        let f = v.render();
        let at = |x: u32, y: u32| {
            let i = ((y * f.width + x) * 4) as usize;
            [f.rgba[i], f.rgba[i + 1], f.rgba[i + 2], f.rgba[i + 3]]
        };
        assert_eq!(at(10, 10), [255, 0, 0, 255], "the header at {y}");
        assert_eq!(at(10, 40), [0, 0, 255, 255], "the body at {y}");
        assert_eq!(
            frame_of(&v, 10.0, 10.0).and_then(|h| h.id).as_deref(),
            Some("head"),
            "at {y}"
        );
    }
}

#[test]
fn hit_testing_reports_the_element_inside_the_frame() {
    let mut v = scroll_page();
    let hit: HitTestResult = v.hit_test(10.0, 10.0).unwrap();
    // The outer fields describe the iframe element of this document.
    assert_eq!(hit.tag, "iframe");
    let inner = hit.frame.expect("a frame hit");
    assert_eq!(
        (inner.tag.as_str(), inner.id.as_deref()),
        ("div", Some("top"))
    );
    assert_eq!(inner.depth, 1);
    assert_eq!(inner.url.as_str(), "about:srcdoc");
    assert_eq!((inner.x, inner.y), (10.0, 10.0));
    assert!(!inner.text);
    // After the frame scrolled, the point maps into the scrolled document.
    v.send_input(InputEvent::WheelAt {
        x: 10.0,
        y: 10.0,
        delta_x: 0.0,
        delta_y: 150.0,
    });
    let inner = frame_of(&v, 10.0, 10.0).unwrap();
    assert_eq!(inner.id.as_deref(), Some("mid"));
    assert_eq!((inner.x, inner.y), (10.0, 60.0));
    // Outside the frame there is no frame hit, and a point on the page reports the page.
    assert!(frame_of(&v, 150.0, 10.0).is_none());
    assert_eq!(
        v.hit_test(150.0, 10.0).map(|h| h.tag).as_deref(),
        Some("body")
    );
    v.render();
}

#[test]
fn the_border_of_the_frame_is_the_iframe_itself() {
    let html = html_doc(
        "<iframe style='border:4px solid #888;padding:3px;width:100px;height:60px;display:block' \
         srcdoc=\"<body style='margin:0;background:red'>\"></iframe>",
    );
    let mut v = page(&html, 200, 100);
    let f = v.render();
    // Border 0..4, padding 4..7, content from 7.
    assert_px(&f, 2, 20, [0x88, 0x88, 0x88, 255]);
    // The padding area is transparent: the page shows.
    assert_px(&f, 5, 20, WHITE);
    assert_px(&f, 8, 8, RED);
    assert!(frame_of(&v, 2.0, 20.0).is_none());
    assert!(frame_of(&v, 5.0, 20.0).is_none());
    assert!(frame_of(&v, 8.0, 8.0).is_some());
    assert!(frame_of(&v, 106.0, 8.0).is_some());
    assert!(frame_of(&v, 107.0, 8.0).is_none());
    assert_eq!(
        v.hit_test(2.0, 20.0).map(|h| h.tag).as_deref(),
        Some("iframe")
    );
}

#[test]
fn nested_frames_report_the_innermost_hit_and_scroll_innermost_first() {
    let inner = "<body style='margin:0'><div style='height:80px;background:red'></div>\
                 <div id=deep style='height:400px;background:blue'></div>";
    let outer = format!(
        "<body style='margin:0'><iframe id=in style='border:0;width:80px;height:80px;display:block' \
         srcdoc=\"{}\"></iframe><div style='height:300px'></div>",
        esc(inner)
    );
    let html = html_doc(&format!(
        "<iframe style='border:0;width:100px;height:100px;display:block' srcdoc=\"{}\"></iframe>",
        esc(&outer)
    ));
    let mut v = page(&html, 200, 200);
    let f = v.render();
    assert_px(&f, 10, 10, RED);
    let hit = frame_of(&v, 10.0, 10.0).unwrap();
    assert_eq!(hit.depth, 2);
    assert_eq!(hit.tag, "div");
    // The inner frame scrolls first.
    v.send_input(InputEvent::WheelAt {
        x: 10.0,
        y: 10.0,
        delta_x: 0.0,
        delta_y: 100.0,
    });
    let f = v.render();
    assert_px(&f, 10, 10, BLUE);
    let hit = frame_of(&v, 10.0, 10.0).unwrap();
    assert_eq!((hit.id.as_deref(), hit.y), (Some("deep"), 30.0));
    // Outside the inner frame (80 px) but inside the outer one: the outer frame scrolls.
    v.send_input(InputEvent::WheelAt {
        x: 90.0,
        y: 90.0,
        delta_x: 0.0,
        delta_y: 50.0,
    });
    let hit = frame_of(&v, 10.0, 10.0).unwrap();
    assert_eq!(
        (hit.depth, hit.id.as_deref(), hit.y),
        (2, Some("deep"), 80.0)
    );
    assert_px(&v.render(), 10, 10, BLUE);
}

#[test]
fn the_wheel_scrolls_a_scroll_container_inside_a_frame_first() {
    let doc = "<body style='margin:0'>\
        <div style='height:10px'></div>\
        <div id=box style='width:100px;height:60px;overflow:auto'>\
        <div id=red style='height:80px;background:red'></div>\
        <div id=blue style='height:400px;background:blue'></div></div>\
        <div id=green style='height:400px;background:#0f0'></div></body>";
    let html = html_doc(&format!(
        "<iframe style='border:0;width:100px;height:100px;display:block' srcdoc=\"{}\"></iframe>",
        esc(doc)
    ));
    let mut v = page(&html, 200, 200);
    let f = v.render();
    assert_px(&f, 10, 15, RED);
    assert_px(&f, 10, 80, [0, 255, 0, 255]);
    // A point over the container scrolls it; the frame itself stays where it was.
    v.send_input(InputEvent::WheelAt {
        x: 10.0,
        y: 15.0,
        delta_x: 0.0,
        delta_y: 50.0,
    });
    let hit = frame_of(&v, 10.0, 15.0).unwrap();
    assert_eq!(hit.scroll_y, 0.0);
    assert_eq!(hit.id.as_deref(), Some("red"));
    let f = v.render();
    // 50 of the 80 px red block scrolled away: blue follows at 40 and below.
    assert_px(&f, 10, 15, RED);
    assert_px(&f, 10, 45, BLUE);
    // A point below the container scrolls the frame itself.
    v.send_input(InputEvent::WheelAt {
        x: 10.0,
        y: 80.0,
        delta_x: 0.0,
        delta_y: 100.0,
    });
    let hit = frame_of(&v, 10.0, 10.0).unwrap();
    assert_eq!((hit.scroll_y, hit.id.as_deref()), (100.0, Some("green")));
    assert_px(&v.render(), 10, 10, [0, 255, 0, 255]);
    // Back to the top, the container takes the whole delta (clamped at its end).
    v.send_input(InputEvent::WheelAt {
        x: 10.0,
        y: 80.0,
        delta_x: 0.0,
        delta_y: -100.0,
    });
    v.send_input(InputEvent::WheelAt {
        x: 10.0,
        y: 15.0,
        delta_x: 0.0,
        delta_y: 1000.0,
    });
    let hit = frame_of(&v, 10.0, 15.0).unwrap();
    assert_eq!((hit.scroll_y, hit.id.as_deref()), (0.0, Some("blue")));
    // A non-finite delta is ignored.
    v.send_input(InputEvent::WheelAt {
        x: 10.0,
        y: 15.0,
        delta_x: 0.0,
        delta_y: f32::NAN,
    });
    assert_eq!(
        frame_of(&v, 10.0, 15.0).unwrap().id.as_deref(),
        Some("blue")
    );
}

#[test]
fn a_horizontal_scroll_container_inside_a_frame_takes_the_horizontal_wheel() {
    let doc = "<body style='margin:0'>\
        <div id=box style='width:100px;height:50px;overflow-x:auto;overflow-y:hidden'>\
        <div style='display:flex;width:200px;height:50px'>\
        <div id=red style='width:100px;background:red'></div>\
        <div id=blue style='width:100px;background:blue'></div></div></div>\
        <div style='height:50px;background:#0f0'></div></body>";
    let html = html_doc(&format!(
        "<iframe style='border:0;width:100px;height:100px;display:block' srcdoc=\"{}\"></iframe>",
        esc(doc)
    ));
    let mut v = page(&html, 200, 200);
    let f = v.render();
    // The blue half is past the container's scrollport.
    assert_px(&f, 10, 10, RED);
    assert_px(&f, 90, 10, RED);
    assert_px(&f, 10, 60, [0, 255, 0, 255]);
    v.send_input(InputEvent::WheelAt {
        x: 50.0,
        y: 25.0,
        delta_x: 60.0,
        delta_y: 0.0,
    });
    let f = v.render();
    // 60 px to the left: red for 40 px, then blue.
    assert_px(&f, 10, 10, RED);
    assert_px(&f, 30, 10, RED);
    assert_px(&f, 60, 10, BLUE);
    let hit = frame_of(&v, 60.0, 10.0).unwrap();
    assert_eq!((hit.scroll_y, hit.id.as_deref()), (0.0, Some("blue")));
    // The container takes what it can and the frame has no horizontal offset: the frame
    // cannot scroll vertically either, so nothing else moves.
    v.send_input(InputEvent::WheelAt {
        x: 50.0,
        y: 25.0,
        delta_x: 1000.0,
        delta_y: 10.0,
    });
    let hit = frame_of(&v, 10.0, 10.0).unwrap();
    assert_eq!(hit.scroll_y, 0.0);
    assert_px(&v.render(), 10, 10, BLUE);
}

#[test]
fn a_scroll_container_in_a_nested_frame_scrolls_before_the_outer_frames() {
    let inner = "<body style='margin:0'>\
        <div id=box style='width:60px;height:60px;overflow:auto'>\
        <div style='height:100px;background:red'></div>\
        <div id=blue style='height:100px;background:blue'></div></div>\
        <div style='height:300px;background:#0f0'></div></body>";
    let outer = format!(
        "<body style='margin:0'><iframe style='border:0;width:80px;height:80px;display:block' \
         srcdoc=\"{}\"></iframe><div style='height:300px'></div></body>",
        esc(inner)
    );
    let html = html_doc(&format!(
        "<iframe style='border:0;width:100px;height:100px;display:block' srcdoc=\"{}\"></iframe>",
        esc(&outer)
    ));
    let mut v = page(&html, 200, 200);
    let f = v.render();
    assert_px(&f, 10, 10, RED);
    assert_px(&f, 10, 70, [0, 255, 0, 255]);
    // The inner frame's container scrolls; neither frame nor the page moves.
    v.send_input(InputEvent::WheelAt {
        x: 10.0,
        y: 10.0,
        delta_x: 0.0,
        delta_y: 100.0,
    });
    let hit = frame_of(&v, 10.0, 10.0).unwrap();
    assert_eq!((hit.depth, hit.id.as_deref()), (2, Some("blue")));
    assert_eq!(hit.scroll_y, 0.0);
    assert_eq!(v.scroll_y(), 0.0);
    assert_px(&v.render(), 10, 10, BLUE);
    // The container is at its end: the inner frame itself scrolls next.
    v.send_input(InputEvent::WheelAt {
        x: 70.0,
        y: 70.0,
        delta_x: 0.0,
        delta_y: 50.0,
    });
    // The inner frame scrolled 50 px: the point is still in the container's blue block.
    let hit = frame_of(&v, 10.0, 5.0).unwrap();
    assert_eq!(
        (hit.depth, hit.id.as_deref(), hit.scroll_y),
        (2, Some("blue"), 50.0)
    );
    assert_eq!(v.scroll_y(), 0.0);
}

#[test]
fn a_sticky_box_inside_a_frame_sticks_to_the_frame_viewport() {
    let doc = "<body style='margin:0'>\
        <div style='height:50px;background:red'></div>\
        <div id=s style='position:sticky;top:0;height:20px;background:blue'></div>\
        <div id=green style='height:300px;background:#0f0'></div></body>";
    let html = html_doc(&format!(
        "<iframe style='border:0;width:100px;height:100px;display:block' srcdoc=\"{}\"></iframe>",
        esc(doc)
    ));
    let mut v = page(&html, 200, 200);
    let f = v.render();
    assert_px(&f, 10, 10, RED);
    assert_px(&f, 10, 60, BLUE);
    assert_px(&f, 10, 80, [0, 255, 0, 255]);
    // Scrolling the frame keeps the sticky box at the top of its viewport.
    v.send_input(InputEvent::WheelAt {
        x: 10.0,
        y: 10.0,
        delta_x: 0.0,
        delta_y: 60.0,
    });
    let hit = frame_of(&v, 10.0, 5.0).unwrap();
    assert_eq!((hit.scroll_y, hit.id.as_deref()), (60.0, Some("s")));
    let f = v.render();
    assert_px(&f, 10, 5, BLUE);
    assert_px(&f, 10, 25, [0, 255, 0, 255]);
    // Scrolling back puts it in flow again.
    v.send_input(InputEvent::WheelAt {
        x: 10.0,
        y: 5.0,
        delta_x: 0.0,
        delta_y: -60.0,
    });
    let f = v.render();
    assert_px(&f, 10, 10, RED);
    assert_px(&f, 10, 60, BLUE);
}

#[test]
fn a_sticky_box_inside_a_scrolled_container_sticks_to_the_container() {
    let doc = "<body style='margin:0'>\
        <div id=box style='width:100px;height:80px;overflow:auto'>\
        <div style='height:50px;background:red'></div>\
        <div id=s style='position:sticky;top:0;height:20px;background:blue'></div>\
        <div style='height:300px;background:#0f0'></div></div>\
        <div style='height:200px;background:#0f0'></div></body>";
    let html = html_doc(&format!(
        "<iframe style='border:0;width:100px;height:100px;display:block' srcdoc=\"{}\"></iframe>",
        esc(doc)
    ));
    let mut v = page(&html, 200, 200);
    let f = v.render();
    assert_px(&f, 10, 10, RED);
    assert_px(&f, 10, 60, BLUE);
    // The frame's container scrolls (not the frame): the sticky box stays at the top of
    // the container.
    v.send_input(InputEvent::WheelAt {
        x: 10.0,
        y: 10.0,
        delta_x: 0.0,
        delta_y: 60.0,
    });
    let hit = frame_of(&v, 10.0, 5.0).unwrap();
    assert_eq!((hit.id.as_deref(), hit.scroll_y), (Some("s"), 0.0));
    let f = v.render();
    assert_px(&f, 10, 5, BLUE);
    assert_px(&f, 10, 25, [0, 255, 0, 255]);
    // Below the container the frame itself scrolls; the sticky box goes with the container.
    v.send_input(InputEvent::WheelAt {
        x: 10.0,
        y: 90.0,
        delta_x: 0.0,
        delta_y: 100.0,
    });
    let hit = frame_of(&v, 10.0, 10.0).unwrap();
    assert_eq!((hit.id.as_deref(), hit.scroll_y), (None, 100.0));
    assert_px(&v.render(), 10, 10, [0, 255, 0, 255]);
}

#[test]
fn resizing_a_frame_reclamps_its_scroll_containers() {
    let doc = "<body style='margin:0'>\
        <div id=box style='width:100%;height:60px;overflow-x:auto;overflow-y:hidden'>\
        <div style='display:flex;width:300px;height:20px'>\
        <div style='width:100px;background:red'></div>\
        <div style='width:100px;background:blue'></div>\
        <div style='width:100px;background:#0f0'></div></div></div></body>";
    let html = html_doc(&format!(
        "<iframe style='border:0;width:50%;height:60px;display:block' srcdoc=\"{}\"></iframe>",
        esc(doc)
    ));
    let mut v = page(&html, 200, 100);
    v.send_input(InputEvent::WheelAt {
        x: 50.0,
        y: 10.0,
        delta_x: 150.0,
        delta_y: 0.0,
    });
    let f = v.render();
    // 150 px to the left in a 200 px wide overflow area: blue, then green.
    assert_px(&f, 10, 5, BLUE);
    assert_px(&f, 30, 5, BLUE);
    assert_px(&f, 60, 5, [0, 255, 0, 255]);
    // A 300 px wide frame has nothing to scroll: the offset is dropped.
    v.resize(config(600, 100));
    let f = v.render();
    assert_px(&f, 10, 5, RED);
    assert_px(&f, 190, 5, BLUE);
    assert_px(&f, 250, 5, [0, 255, 0, 255]);
    v.resize(config(200, 100));
    assert_px(&v.render(), 10, 5, RED);
}

#[test]
fn a_link_inside_a_frame_is_reported_and_never_navigates_the_page() {
    let mut v = scroll_page();
    let before = v.url().cloned();
    v.send_input(InputEvent::WheelAt {
        x: 10.0,
        y: 10.0,
        delta_x: 0.0,
        delta_y: 210.0,
    });
    v.drain_events();
    let hit = frame_of(&v, 5.0, 95.0).unwrap();
    assert_eq!(hit.id.as_deref(), Some("l"));
    assert_eq!(
        hit.link.as_ref().map(Url::as_str),
        Some("https://x.test/next")
    );
    for event in [
        InputEvent::PointerDown {
            x: 5.0,
            y: 95.0,
            button: lodestone::PointerButton::Primary,
            modifiers: lodestone::Modifiers::default(),
        },
        InputEvent::PointerUp {
            x: 5.0,
            y: 95.0,
            button: lodestone::PointerButton::Primary,
            modifiers: lodestone::Modifiers::default(),
        },
    ] {
        v.send_input(event);
    }
    v.pump(Instant::now());
    let events = v.drain_events();
    assert!(
        !events.iter().any(|e| matches!(
            e,
            ViewEvent::NavigationStarted { .. } | ViewEvent::UrlChanged { .. }
        )),
        "{events:?}"
    );
    assert_eq!(v.url().cloned(), before);
}

#[test]
fn sandbox_is_parsed_and_changes_nothing() {
    let plain = red_frame("style='border:0;width:20px;height:20px;display:block'");
    let sandboxed =
        red_frame("sandbox='allow-scripts' style='border:0;width:20px;height:20px;display:block'");
    let a = page(&plain, 60, 40).render();
    let b = page(&sandboxed, 60, 40).render();
    assert_eq!(a.rgba, b.rgba);
}

#[test]
fn display_none_and_removed_frames_paint_nothing() {
    let html = html_doc(
        "<iframe id=x style='display:none' src='https://a.test/never'></iframe>\
         <iframe id=y style='border:0;width:20px;height:20px;display:block' \
         srcdoc=\"<body style='margin:0;background:red'>\"></iframe>",
    );
    let mut v = page(&html, 60, 40);
    assert_px(&v.render(), 5, 5, RED);
    // Removing the iframe removes its document; the page shows its background again.
    v.mutate(|e| {
        let y = e.element_by_id("y").unwrap();
        e.detach(y);
    });
    assert_px(&v.render(), 5, 5, WHITE);
}

#[test]
fn a_frame_follows_the_scale_factor() {
    let html = red_frame("style='border:0;width:20px;height:20px;display:block'");
    let engine = Engine::new(EngineConfig::default());
    let mut v = engine.create_view(
        ViewConfig {
            width: 100,
            height: 100,
            scale_factor: 2.0,
        },
        Box::new(AllowAll),
    );
    v.load_html(&html, Url::parse("https://a.test/").unwrap());
    let f = v.render();
    assert_px(&f, 39, 39, RED);
    assert_px(&f, 41, 20, WHITE);
}

#[test]
fn a_hostile_attribute_soup_never_panics() {
    let srcs = [
        "",
        " ",
        "http://",
        "http://[::1",
        "data:",
        "data:,",
        "data:;base64,@@@",
        "about:blank?x",
        "https://a.test:99999/",
        "\u{0}",
        "//a.test/x",
        "?q",
        "#f",
        "ftp://x",
        "blob:abc",
    ];
    let mut body = String::new();
    for s in srcs {
        body.push_str(&format!(
            "<iframe src=\"{s}\" width=999999999999 height=-1 style='width:1e9px'></iframe>\
             <iframe srcdoc=\"{s}\" height=0 width=0></iframe>"
        ));
    }
    let mut v = page(&html_doc(&body), 100, 100);
    v.render();
    v.send_input(InputEvent::WheelAt {
        x: 5.0,
        y: 5.0,
        delta_x: 0.0,
        delta_y: 100.0,
    });
    v.hit_test(5.0, 5.0);
    v.render();
}

#[test]
fn a_hostile_frame_document_scrolls_without_panicking() {
    // 200 nested scroll containers around an enormous box in a frame.
    let mut doc = String::from("<body style='margin:0'>");
    for _ in 0..200 {
        doc.push_str("<div style='overflow:auto;width:20px;height:20px'>");
    }
    doc.push_str("<div style='width:1e30px;height:1e30px;background:red'></div>");
    for _ in 0..200 {
        doc.push_str("</div>");
    }
    doc.push_str("</body>");
    let html = html_doc(&format!(
        "<iframe style='border:0;width:100px;height:100px;display:block' srcdoc=\"{}\"></iframe>",
        esc(&doc)
    ));
    let mut v = page(&html, 100, 100);
    v.render();
    for delta in [1e30, -1e30, f32::INFINITY, f32::NEG_INFINITY, f32::NAN] {
        v.send_input(InputEvent::WheelAt {
            x: 5.0,
            y: 5.0,
            delta_x: delta,
            delta_y: delta,
        });
    }
    v.hit_test(5.0, 5.0);
    v.render();
}

/// A frame document scrolls under its fixed boxes and `fixed` backgrounds, which are painted
/// and hit where they are in the frame's viewport.
#[test]
fn a_frame_scrolls_under_what_is_fixed_in_it() {
    // Red and blue halves of the frame's viewport, `fixed` on the canvas and on a box.
    let halves = "linear-gradient(red 50%,blue 0) fixed";
    let bar = "position:fixed;left:0;top:10px;width:30px;height:10px;background:#0f0";
    let docs = [
        // On its own, and in boxes that clip and fade.
        format!("<a href='https://x.test/bar' style='{bar}'></a><p>text</p>"),
        format!(
            "<div style='overflow:hidden;height:5px'><div style='overflow:hidden;height:4px'>\
             <a href='https://x.test/bar' style='{bar}'></a></div></div>"
        ),
        format!(
            "<div style='opacity:.999'><a href='https://x.test/bar' style='{bar};\
             box-shadow:0 0 2px #0f0;clip-path:inset(0)'></a></div>"
        ),
    ];
    for doc in docs {
        for (canvas, scrolls_sideways) in [(true, false), (false, false), (false, true)] {
            let background = if canvas {
                format!("html{{background:{halves}}}")
            } else {
                format!("#b{{background:{halves}}}")
            };
            let width = if scrolls_sideways { "300px" } else { "auto" };
            let srcdoc = esc(&format!(
                "<style>body{{margin:0}}#b{{width:{width};height:900px}}{background}</style>\
                 {doc}<div id=b></div>"
            ));
            let mut v = page(
                &html_doc(&format!(
                    "<div style='height:20px'></div><iframe style='border:0;width:100px;\
                     height:100px;display:block' srcdoc=\"{srcdoc}\"></iframe>\
                     <div style='height:1000px'></div>"
                )),
                200,
                200,
            );
            for page_y in [0u32, 15] {
                v.scroll_page_to(page_y as f32);
                for dy in [0.0, 130.0, 100.0] {
                    v.send_input(InputEvent::WheelAt {
                        x: 50.0,
                        y: 50.0,
                        delta_x: if scrolls_sideways { 20.0 } else { 0.0 },
                        delta_y: dy,
                    });
                    let f = v.render();
                    let top = 20 - page_y;
                    let what = format!("{srcdoc} page {page_y} by {dy}");
                    assert_eq!(px(&f, 5, top + 15), [0, 255, 0, 255], "{what}");
                    let frame = frame_of(&v, 60.0, 60.0).expect("the frame");
                    if frame.scroll_y > 60.0 {
                        assert_eq!(px(&f, 5, top + 25), RED, "{what}");
                        assert_eq!(px(&f, 60, top + 45), RED, "{what}");
                        assert_eq!(px(&f, 60, top + 55), BLUE, "{what}");
                    }
                    let link =
                        |v: &View, y: u32| v.hit_test(5.0, y as f32).and_then(|h| h.frame?.link);
                    assert!(link(&v, top + 15).is_some(), "{what}");
                    assert!(link(&v, top + 25).is_none(), "{what}");
                }
                v.send_input(InputEvent::WheelAt {
                    x: 50.0,
                    y: 50.0,
                    delta_x: -500.0,
                    delta_y: -230.0,
                });
            }
        }
    }
}

/// A wheel over a frame that could not use it is the page's, for a compositor to scroll.
#[test]
fn a_frame_with_nothing_to_scroll_is_no_wheel_region() {
    let big_stack = |f: fn()| {
        let t = std::thread::Builder::new().stack_size(16 << 20).spawn(f);
        t.unwrap().join().unwrap();
    };
    big_stack(|| {
        for (what, doc, regions) in [
            ("nothing", "<p>x</p>", 0),
            ("its own scroll", "<div style='height:900px'></div>", 1),
            (
                "a box in it",
                "<div style='overflow:auto;height:30px'><p>x<p>x<p>x</div>",
                1,
            ),
            (
                "a listener",
                "<p>x</p><script>document.querySelector('p').addEventListener('wheel',e=>{})\
                 </script>",
                1,
            ),
            (
                "a passive listener",
                "<p>x</p><script>addEventListener('wheel',e=>{})</script>",
                0,
            ),
            (
                "a frame in it",
                "<iframe srcdoc='<div style=height:900px></div>'></iframe>",
                1,
            ),
        ] {
            let engine = Engine::new(EngineConfig {
                scripting: true,
                ..EngineConfig::default()
            });
            let mut v = engine.create_view(config(400, 300), Box::new(AllowAll));
            v.load_html(
                &html_doc(&format!(
                    "<iframe style='width:350px;height:250px' srcdoc=\"{}\"></iframe>\
                     <div style='height:1000px'></div>",
                    esc(doc)
                )),
                Url::parse("https://a.test/").unwrap(),
            );
            v.pump(Instant::now());
            let s = v.paint_snapshot().expect("a page");
            assert!(s.scroll_limit.is_some(), "{what}");
            // A frame that is a scroll layer is a region as well.
            assert_eq!(s.wheel_regions.len(), regions, "{what}");
        }
    });
}
