//! `<iframe>` parts 3f to 3h end to end: a frame's own `@font-face` fonts, `http(s)` images in a
//! frame (`<img>` and `background-image`) through the frame's policy, referrer and CSP, and CSP
//! `frame-ancestors` on a frame document. Servers are local `TcpListener`s or a `MockFetcher`;
//! nothing leaves the machine.
//!
//! The test font is DejaVu Serif registered as `Webby`, so text in `Webby, sans-serif` renders
//! exactly like `serif` once the face is loaded and like `sans-serif` before.

use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use lode_net::MockFetcher;
use lodestone::{
    AllowAll, CancelToken, Destination, Engine, EngineConfig, FetchError, FetchRequest,
    FetchResponse, Fetcher, Frame, InputEvent, LoadMode, Modifiers, PointerButton,
    ResourceDecision, ResourcePolicy, ResourceRequest, Url, View, ViewConfig, ViewEvent,
    ViewServices,
};

const WHITE: [u8; 4] = [255, 255, 255, 255];
const RED: [u8; 4] = [255, 0, 0, 255];
const BLUE: [u8; 4] = [0, 0, 255, 255];

const SERIF: &[u8] = include_bytes!("../../lode-text/fonts/DejaVuSerif.ttf");
const TEXT: &str = "Hamburgefonstiv 123";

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

fn font_data_url() -> String {
    format!("data:font/ttf;base64,{}", base64(SERIF))
}

fn png(w: u32, h: u32, c: [u8; 4]) -> Vec<u8> {
    let mut out = Vec::new();
    {
        let mut enc = png::Encoder::new(&mut out, w, h);
        enc.set_color(png::ColorType::Rgba);
        enc.set_depth(png::BitDepth::Eight);
        let mut writer = enc.write_header().unwrap();
        let data: Vec<u8> = (0..w * h).flat_map(|_| c).collect();
        writer.write_image_data(&data).unwrap();
    }
    out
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

fn esc(text: &str) -> String {
    text.replace('&', "&amp;")
        .replace('"', "&quot;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
}

fn doc(body: &str) -> String {
    format!("<!DOCTYPE html><style>body{{margin:0}}</style>{body}")
}

fn iframe(attrs: &str, w: u32, h: u32) -> String {
    format!("<iframe {attrs} style='border:0;width:{w}px;height:{h}px;display:block'></iframe>")
}

fn u(s: &str) -> Url {
    Url::parse(s).unwrap()
}

fn view_with(
    fetcher: Option<Arc<dyn Fetcher>>,
    policy: Option<Arc<dyn ResourcePolicy>>,
    mode: LoadMode,
    (w, h): (u32, u32),
) -> View {
    let engine = Engine::new(EngineConfig::default());
    let mut v = engine.create_view_with(
        ViewConfig {
            width: w,
            height: h,
            scale_factor: 1.0,
        },
        ViewServices {
            delegate: Box::new(AllowAll),
            fetcher,
            policy,
        },
    );
    v.set_load_mode(mode);
    v
}

/// Pumps until `done` holds (10 s at most).
#[track_caller]
fn pump_until(v: &mut View, mut done: impl FnMut(&View) -> bool) {
    let end = Instant::now() + Duration::from_secs(10);
    while Instant::now() < end {
        v.pump(Instant::now());
        if done(v) {
            return;
        }
        std::thread::sleep(Duration::from_millis(2));
    }
    panic!("timed out, {} pending", v.pending_subresources());
}

#[track_caller]
fn settle(v: &mut View) {
    pump_until(v, |v| v.url().is_some() && v.pending_subresources() == 0);
}

fn blocked(events: &[ViewEvent], what: Destination) -> Vec<String> {
    events
        .iter()
        .filter_map(|e| match e {
            ViewEvent::ResourceBlocked {
                url, destination, ..
            } if *destination == what => Some(url.to_string()),
            _ => None,
        })
        .collect()
}

fn count(mock: &MockFetcher, suffix: &str) -> usize {
    mock.calls()
        .iter()
        .filter(|c| c.url.as_str().ends_with(suffix))
        .count()
}

// ---- servers -------------------------------------------------------------------------------

type Log = Arc<Mutex<Vec<String>>>;

/// A local server; `route` maps a path to (status, content type, headers, body). Every request
/// waits for `gate` (when set) to be released first.
fn server(
    route: impl Fn(&str) -> (u16, String, Vec<u8>) + Send + 'static,
    gate: Option<Arc<AtomicBool>>,
) -> (u16, Log) {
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
            // Only subresources wait; documents answer at once.
            if let Some(gate) = &gate
                && !path.ends_with(".html")
            {
                let end = Instant::now() + Duration::from_secs(10);
                while !gate.load(Ordering::SeqCst) && Instant::now() < end {
                    std::thread::sleep(Duration::from_millis(2));
                }
            }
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

fn html(body: &str) -> (u16, String, Vec<u8>) {
    (200, "text/html".into(), doc(body).into_bytes())
}

// ---- part 3f: web fonts in a frame -----------------------------------------------------------

/// The document of a frame: `face_css`, then a paragraph in `family`.
fn font_doc(face_css: &str, family: &str) -> String {
    format!(
        "<!DOCTYPE html><style>{face_css} body{{margin:0;background:#fff}} \
         p{{margin:4px;font:28px/36px {family}}}</style><p>{TEXT}</p>"
    )
}

fn face(url: &str) -> String {
    format!("@font-face{{font-family:Webby;src:url({url})}}")
}

/// A page with a 360 x 70 frame showing `frame_doc` (srcdoc), then a paragraph in `page_family`.
fn srcdoc_page(page_css: &str, frame_doc: &str, page_family: &str) -> String {
    format!(
        "<!DOCTYPE html><style>{page_css} body{{margin:0;background:#fff}} \
         p{{margin:4px;font:28px/36px {page_family}}}</style>\
         <iframe srcdoc=\"{}\" style='border:0;width:360px;height:70px;display:block'></iframe>\
         <p>{TEXT}</p>",
        esc(frame_doc)
    )
}

fn render_plain(html: &str) -> Frame {
    let mut v = view_with(None, None, LoadMode::Immediate, (360, 140));
    v.load_html(html, u("https://example.test/"));
    v.render()
}

#[test]
fn a_frames_own_data_font_styles_its_text_and_stays_in_the_frame() {
    let with_face = srcdoc_page(
        "",
        &font_doc(&face(&font_data_url()), "Webby, sans-serif"),
        "Webby, sans-serif",
    );
    let mut v = view_with(None, None, LoadMode::Immediate, (360, 140));
    v.load_html(&with_face, u("https://example.test/"));
    assert_eq!(v.pending_subresources(), 0);
    let frame = v.render();
    // The frame has the serif face; the page's own paragraph (same family name, no face of its
    // own) falls back to sans-serif: the face does not leak out of the frame.
    let reference = srcdoc_page("", &font_doc("", "DejaVu Serif"), "Webby, sans-serif");
    assert_eq!(frame.rgba, render_plain(&reference).rgba);
    let fallback = srcdoc_page("", &font_doc("", "sans-serif"), "Webby, sans-serif");
    assert_ne!(frame.rgba, render_plain(&fallback).rgba);
}

#[test]
fn a_pages_font_does_not_reach_its_frames() {
    let page_face = srcdoc_page(
        &face(&font_data_url()),
        &font_doc("", "Webby, sans-serif"),
        "Webby, sans-serif",
    );
    let reference = srcdoc_page(
        &face(&font_data_url()),
        &font_doc("", "sans-serif"),
        "DejaVu Serif",
    );
    // The page's paragraph has the face, the frame's text uses the fallback.
    assert_eq!(render_plain(&page_face).rgba, render_plain(&reference).rgba);
}

#[test]
fn an_http_font_of_a_frame_arrives_later_and_holds_the_load() {
    let gate = Arc::new(AtomicBool::new(false));
    let frame_doc = |family: &str| {
        let face = "@font-face{font-family:Webby;src:url(w.ttf)}";
        html(&format!(
            "<style>{face} p{{margin:4px;font:28px/36px {family}}}</style><p>{TEXT}</p>"
        ))
    };
    let (port, log) = server(
        move |path| match path {
            "/page.html" => html(&iframe("src=/dir/frame.html", 360, 70)),
            "/dir/frame.html" => frame_doc("Webby, sans-serif"),
            "/dir/serif.html" => frame_doc("DejaVu Serif"),
            "/dir/sans.html" => frame_doc("sans-serif"),
            "/dir/w.ttf" => (200, "font/ttf".into(), SERIF.to_vec()),
            _ => (404, "text/plain".into(), Vec::new()),
        },
        Some(gate.clone()),
    );
    let origin = format!("http://127.0.0.1:{port}");
    let show = |name: &str| {
        let mut v = view_with(
            Some(Arc::new(TcpFetcher)),
            None,
            LoadMode::Immediate,
            (360, 70),
        );
        v.load_html(
            &doc(&iframe(&format!("src=/dir/{name}.html"), 360, 70)),
            u(&format!("{origin}/page.html")),
        );
        v
    };
    // References that need no font fetch: open the gate for them.
    gate.store(true, Ordering::SeqCst);
    let mut serif = show("serif");
    let serif = serif.render();
    let mut sans = show("sans");
    let sans = sans.render();
    assert_ne!(serif.rgba, sans.rgba);
    gate.store(false, Ordering::SeqCst);
    log.lock().unwrap().clear();

    let mut v = show("frame");
    // The frame document is there; its face is in flight, so the page is not finished and the
    // first frame uses the fallback faces.
    assert_eq!(v.pending_subresources(), 1);
    assert_eq!(v.render().rgba, sans.rgba);
    assert!(
        !v.drain_events()
            .iter()
            .any(|e| matches!(e, ViewEvent::LoadFinished { .. }))
    );
    gate.store(true, Ordering::SeqCst);
    pump_until(&mut v, |v| v.pending_subresources() == 0);
    let events = v.drain_events();
    assert_eq!(
        events
            .iter()
            .filter(|e| matches!(e, ViewEvent::LoadFinished { .. }))
            .count(),
        1
    );
    assert!(
        events
            .iter()
            .any(|e| matches!(e, ViewEvent::FrameInvalidated))
    );
    assert_eq!(v.render().rgba, serif.rgba);
    // The URL resolved against the frame's document, and was fetched once.
    let seen = log.lock().unwrap().clone();
    assert_eq!(
        seen.iter().filter(|p| p.as_str() == "/dir/w.ttf").count(),
        1,
        "{seen:?}"
    );
}

#[test]
fn a_frames_csp_and_the_pages_csp_apply_to_the_frames_fonts() {
    // The page's CSP reaches a srcdoc frame: even a `data:` face is blocked and reported.
    let page = srcdoc_page(
        "",
        &font_doc(&face(&font_data_url()), "Webby, sans-serif"),
        "sans-serif",
    );
    let meta = "<meta http-equiv=Content-Security-Policy content=\"font-src 'none'\">";
    let mut v = view_with(None, None, LoadMode::Immediate, (360, 140));
    v.load_html(&format!("{meta}{page}"), u("https://example.test/"));
    let ev = v.drain_events();
    assert_eq!(blocked(&ev, Destination::Font).len(), 1, "{ev:?}");
    let fallback = srcdoc_page("", &font_doc("", "sans-serif"), "sans-serif");
    assert_eq!(v.render().rgba, render_plain(&fallback).rgba);

    // An http frame's own header policy: no request is made for the font.
    let mock = Arc::new(MockFetcher::new());
    mock.respond(
        "https://a.test/page",
        200,
        &[("Content-Type", "text/html")],
        doc(&iframe("src=/f", 360, 70)).as_bytes(),
    );
    mock.respond(
        "https://a.test/f",
        200,
        &[
            ("Content-Type", "text/html"),
            ("Content-Security-Policy", "font-src 'none'"),
        ],
        font_doc(&face("https://a.test/w.ttf"), "Webby, sans-serif").as_bytes(),
    );
    mock.respond("https://a.test/w.ttf", 200, &[], SERIF);
    let mut v = view_with(Some(mock.clone()), None, LoadMode::Immediate, (360, 70));
    v.load_url("https://a.test/page");
    settle(&mut v);
    assert_eq!(count(&mock, "/w.ttf"), 0);
    assert_eq!(
        blocked(&v.drain_events(), Destination::Font),
        ["https://a.test/w.ttf"]
    );

    // Without the policy the same font loads, and the page's own CSP does not apply to a
    // frame that has its own response (the header policies are the frame's).
    let mock2 = Arc::new(MockFetcher::new());
    mock2.respond(
        "https://a.test/page",
        200,
        &[
            ("Content-Type", "text/html"),
            ("Content-Security-Policy", "font-src 'none'"),
        ],
        doc(&iframe("src=/f", 360, 70)).as_bytes(),
    );
    mock2.respond(
        "https://a.test/f",
        200,
        &[("Content-Type", "text/html")],
        font_doc(&face("https://a.test/w.ttf"), "Webby, sans-serif").as_bytes(),
    );
    mock2.respond("https://a.test/w.ttf", 200, &[], SERIF);
    let mut v = view_with(Some(mock2.clone()), None, LoadMode::Immediate, (360, 70));
    v.load_url("https://a.test/page");
    settle(&mut v);
    assert_eq!(count(&mock2, "/w.ttf"), 1);
}

/// Records every request and blocks the destinations in `block`.
struct Spy {
    seen: Mutex<Vec<ResourceRequest>>,
    block: Vec<Destination>,
}

impl ResourcePolicy for Spy {
    fn resource_request(&self, request: &ResourceRequest) -> ResourceDecision {
        self.seen.lock().unwrap().push(request.clone());
        if self.block.contains(&request.destination) {
            ResourceDecision::Block
        } else {
            ResourceDecision::Allow
        }
    }
}

#[test]
fn the_embedder_policy_sees_a_frames_fonts_with_the_frames_document() {
    let mock = Arc::new(MockFetcher::new());
    mock.respond(
        "https://a.test/page",
        200,
        &[("Content-Type", "text/html")],
        doc(&iframe("src='https://b.test/f'", 360, 70)).as_bytes(),
    );
    mock.respond(
        "https://b.test/f",
        200,
        &[("Content-Type", "text/html")],
        font_doc(&face("https://b.test/w.ttf"), "Webby, sans-serif").as_bytes(),
    );
    mock.respond("https://b.test/w.ttf", 200, &[], SERIF);
    let spy = Arc::new(Spy {
        seen: Mutex::new(Vec::new()),
        block: vec![Destination::Font],
    });
    let mut v = view_with(
        Some(mock.clone()),
        Some(spy.clone()),
        LoadMode::Immediate,
        (360, 70),
    );
    v.load_url("https://a.test/page");
    settle(&mut v);
    let seen = spy.seen.lock().unwrap().clone();
    let font = seen
        .iter()
        .find(|r| r.destination == Destination::Font)
        .expect("the policy was asked");
    assert_eq!(font.url.as_str(), "https://b.test/w.ttf");
    assert_eq!(font.document_url.as_str(), "https://b.test/f");
    assert_eq!(count(&mock, "/w.ttf"), 0);
    assert_eq!(
        blocked(&v.drain_events(), Destination::Font),
        ["https://b.test/w.ttf"]
    );
}

#[test]
fn a_frame_with_hundreds_of_faces_stays_bounded() {
    let mock = Arc::new(MockFetcher::new());
    let mut css = String::new();
    let mut body = String::new();
    for i in 0..400 {
        css += &format!("@font-face{{font-family:F{i};src:url(/w{i}.ttf)}}");
        body += &format!("<span style='font-family:F{i}'>x</span>");
    }
    mock.respond(
        "https://a.test/page",
        200,
        &[("Content-Type", "text/html")],
        doc(&iframe("src=/f", 200, 100)).as_bytes(),
    );
    mock.respond(
        "https://a.test/f",
        200,
        &[("Content-Type", "text/html")],
        format!("<style>{css}</style>{body}").as_bytes(),
    );
    let mut v = view_with(Some(mock.clone()), None, LoadMode::Immediate, (200, 100));
    v.load_url("https://a.test/page");
    settle(&mut v);
    // At most the declared-face cap (256) of fetches, every one failed (no such file).
    let fonts = mock
        .calls()
        .iter()
        .filter(|c| c.destination == Destination::Font)
        .count();
    assert!(fonts <= 256, "{fonts} font requests");
    assert!(fonts > 0);
}

#[test]
fn a_chain_of_frames_at_the_nesting_cap_each_loads_its_own_font() {
    let mock = Arc::new(MockFetcher::new());
    for i in 0..10 {
        mock.respond(
            &format!("https://a.test/p{i}"),
            200,
            &[("Content-Type", "text/html")],
            format!(
                "<style>{} body{{margin:0;font-family:Webby}}</style>x{}",
                face("https://a.test/w.ttf"),
                iframe(&format!("src=/p{}", i + 1), 100, 100)
            )
            .as_bytes(),
        );
    }
    mock.respond("https://a.test/w.ttf", 200, &[], SERIF);
    let mut v = view_with(Some(mock.clone()), None, LoadMode::Deferred, (200, 200));
    v.load_url("https://a.test/p0");
    settle(&mut v);
    // The page and eight levels of frames: nine documents, each with its own loader.
    assert_eq!(count(&mock, "/w.ttf"), 9);
    assert_eq!(count(&mock, "/p9"), 0);
    v.render();
}

// ---- part 3g: http(s) images in a frame ------------------------------------------------------

#[test]
fn an_http_image_in_a_frame_arrives_after_the_first_layout() {
    let gate = Arc::new(AtomicBool::new(false));
    let red = png(20, 20, RED);
    let (port, log) = server(
        move |path| match path {
            "/page.html" => html(&iframe("src=/d/f.html", 100, 60)),
            "/d/f.html" => html("<img src=i.png style='display:block' width=20 height=20>"),
            "/d/i.png" => (200, "image/png".into(), red.clone()),
            _ => (404, "text/plain".into(), Vec::new()),
        },
        Some(gate.clone()),
    );
    let origin = format!("http://127.0.0.1:{port}");
    let mut v = view_with(
        Some(Arc::new(TcpFetcher)),
        None,
        LoadMode::Immediate,
        (100, 60),
    );
    v.load_html(
        &doc(&iframe("src=/d/f.html", 100, 60)),
        u(&format!("{origin}/page.html")),
    );
    assert_eq!(v.pending_subresources(), 1);
    assert_px(&v.render(), 5, 5, WHITE);
    assert!(
        !v.drain_events()
            .iter()
            .any(|e| matches!(e, ViewEvent::LoadFinished { .. }))
    );
    gate.store(true, Ordering::SeqCst);
    pump_until(&mut v, |v| v.pending_subresources() == 0);
    assert_eq!(
        v.drain_events()
            .iter()
            .filter(|e| matches!(e, ViewEvent::LoadFinished { .. }))
            .count(),
        1
    );
    let f = v.render();
    assert_px(&f, 5, 5, RED);
    assert_px(&f, 50, 5, WHITE);
    let seen = log.lock().unwrap().clone();
    assert_eq!(
        seen.iter().filter(|p| p.as_str() == "/d/i.png").count(),
        1,
        "{seen:?}"
    );
    // Rendering again fetches nothing.
    v.render();
    assert_eq!(log.lock().unwrap().len(), seen.len());
}

fn image_mock() -> Arc<MockFetcher> {
    let mock = Arc::new(MockFetcher::new());
    for (url, color) in [
        ("https://a.test/i.png", RED),
        ("https://b.test/i.png", RED),
        ("https://c.test/i.png", BLUE),
    ] {
        mock.respond(
            url,
            200,
            &[("Content-Type", "image/png")],
            &png(20, 20, color),
        );
    }
    mock
}

fn page_in(mock: &MockFetcher, url: &str, headers: &[(&str, &str)], body: &str) {
    let mut h = vec![("Content-Type", "text/html")];
    h.extend_from_slice(headers);
    mock.respond(url, 200, &h, doc(body).as_bytes());
}

const IMG: &str = "<img src='https://a.test/i.png' style='display:block' width=20 height=20>";

#[test]
fn frame_image_requests_carry_the_frames_origin_and_the_top_level_page() {
    let mock = image_mock();
    page_in(
        &mock,
        "https://a.test/page",
        &[],
        &iframe("src='https://b.test/f'", 100, 60),
    );
    page_in(
        &mock,
        "https://b.test/f",
        &[("Referrer-Policy", "no-referrer")],
        "<img src='https://b.test/i.png' style='display:block' width=20 height=20>",
    );
    let mut v = view_with(Some(mock.clone()), None, LoadMode::Immediate, (100, 60));
    v.load_url("https://a.test/page");
    settle(&mut v);
    assert_px(&v.render(), 5, 5, RED);
    let calls = mock.calls();
    let img = calls
        .iter()
        .find(|c| c.destination == Destination::Image)
        .expect("image requested");
    assert_eq!(img.url.as_str(), "https://b.test/i.png");
    assert_eq!(
        img.initiator.as_ref().map(|o| o.to_string()).as_deref(),
        Some("https://b.test")
    );
    assert_eq!(
        img.top_level_url.as_ref().map(Url::as_str),
        Some("https://a.test/page")
    );
    assert_eq!(img.referrer_policy, lode_net::ReferrerPolicy::NoReferrer);
}

#[test]
fn the_pages_csp_img_src_applies_to_a_srcdoc_frame() {
    let mock = image_mock();
    let frame = format!("<body style='margin:0'>{IMG}");
    let page = format!(
        "<meta http-equiv=Content-Security-Policy content=\"img-src 'none'\">{}",
        iframe(&format!("srcdoc=\"{}\"", esc(&frame)), 100, 60)
    );
    let mut v = view_with(Some(mock.clone()), None, LoadMode::Immediate, (100, 60));
    v.load_html(&doc(&page), u("https://a.test/page"));
    settle(&mut v);
    assert_eq!(count(&mock, "/i.png"), 0);
    assert_eq!(
        blocked(&v.drain_events(), Destination::Image),
        ["https://a.test/i.png"]
    );
    assert_px(&v.render(), 5, 5, WHITE);
}

#[test]
fn a_framed_documents_own_csp_decides_its_images() {
    let mock = image_mock();
    page_in(
        &mock,
        "https://a.test/page",
        &[],
        &iframe("src='https://a.test/f'", 100, 60),
    );
    // Only c.test images: the a.test one is refused without a request, the c.test one loads.
    page_in(
        &mock,
        "https://a.test/f",
        &[("Content-Security-Policy", "img-src https://c.test")],
        &format!("{IMG}<img src='https://c.test/i.png' style='display:block' width=20 height=20>"),
    );
    let mut v = view_with(Some(mock.clone()), None, LoadMode::Immediate, (100, 60));
    v.load_url("https://a.test/page");
    settle(&mut v);
    assert_eq!(count(&mock, "https://a.test/i.png"), 0);
    assert_eq!(count(&mock, "https://c.test/i.png"), 1);
    assert_eq!(
        blocked(&v.drain_events(), Destination::Image),
        ["https://a.test/i.png"]
    );
    // The broken image keeps no box here: the c.test one sits at the top.
    assert!(is(&v.render(), 5, 5, BLUE) || is(&v.render(), 5, 25, BLUE));
}

#[test]
fn the_embedder_policy_sees_frame_images_and_can_block_them() {
    let mock = image_mock();
    page_in(
        &mock,
        "https://a.test/page",
        &[],
        &iframe("src='https://b.test/f'", 100, 60),
    );
    page_in(
        &mock,
        "https://b.test/f",
        &[],
        "<img src='https://b.test/i.png' style='display:block' width=20 height=20>\
         <div style=\"width:20px;height:20px;background:url('https://b.test/i.png')\"></div>",
    );
    let spy = Arc::new(Spy {
        seen: Mutex::new(Vec::new()),
        block: vec![Destination::Image],
    });
    let mut v = view_with(
        Some(mock.clone()),
        Some(spy.clone()),
        LoadMode::Immediate,
        (100, 60),
    );
    v.load_url("https://a.test/page");
    settle(&mut v);
    let seen = spy.seen.lock().unwrap().clone();
    let image = seen
        .iter()
        .find(|r| r.destination == Destination::Image)
        .expect("asked");
    assert_eq!(image.document_url.as_str(), "https://b.test/f");
    assert_eq!(count(&mock, "/i.png"), 0);
    assert!(!blocked(&v.drain_events(), Destination::Image).is_empty());
    assert_px(&v.render(), 5, 5, WHITE);
}

#[test]
fn a_background_image_in_a_frame_loads_over_http() {
    let mock = image_mock();
    page_in(
        &mock,
        "https://a.test/page",
        &[],
        &iframe("src='https://a.test/f'", 100, 60),
    );
    page_in(
        &mock,
        "https://a.test/f",
        &[],
        "<div style='width:40px;height:40px;background:url(/i.png) no-repeat'></div>",
    );
    for mode in [LoadMode::Immediate, LoadMode::Deferred] {
        let mut v = view_with(Some(mock.clone()), None, mode, (100, 60));
        v.load_url("https://a.test/page");
        settle(&mut v);
        assert_px(&v.render(), 5, 5, RED);
        assert_px(&v.render(), 60, 5, WHITE);
    }
}

#[test]
fn images_in_nested_frames_load_too() {
    let mock = image_mock();
    page_in(
        &mock,
        "https://a.test/page",
        &[],
        &iframe("src='https://a.test/outer'", 100, 60),
    );
    page_in(
        &mock,
        "https://a.test/outer",
        &[],
        &iframe("src='https://b.test/inner'", 100, 60),
    );
    page_in(
        &mock,
        "https://b.test/inner",
        &[],
        "<img src='https://b.test/i.png' style='display:block' width=20 height=20>",
    );
    let mut v = view_with(Some(mock.clone()), None, LoadMode::Deferred, (100, 60));
    v.load_url("https://a.test/page");
    settle(&mut v);
    assert_px(&v.render(), 5, 5, RED);
}

#[test]
fn a_frame_with_thousands_of_images_stays_within_the_request_cap() {
    let mock = image_mock();
    page_in(
        &mock,
        "https://a.test/page",
        &[],
        &iframe("src='https://a.test/f'", 100, 60),
    );
    let imgs: String = (0..4300)
        .map(|i| format!("<img src='/x{i}.png' width=1 height=1>"))
        .collect();
    page_in(&mock, "https://a.test/f", &[], &imgs);
    let mut v = view_with(Some(mock.clone()), None, LoadMode::Immediate, (100, 60));
    v.load_url("https://a.test/page");
    settle(&mut v);
    let images = mock
        .calls()
        .iter()
        .filter(|c| c.destination == Destination::Image)
        .count();
    assert!(images > 0 && images <= 4096, "{images} image requests");
    v.render();
}

#[test]
fn stop_gives_up_a_frames_pending_images_and_fonts() {
    let gate = Arc::new(AtomicBool::new(false));
    let red = png(20, 20, RED);
    let (port, _log) = server(
        move |path| match path {
            "/f.html" => html(&format!(
                "<style>{}</style><body style='font-family:Webby'>x\
                 <img src=/i.png style='display:block' width=20 height=20>",
                face("/w.ttf")
            )),
            "/i.png" => (200, "image/png".into(), red.clone()),
            "/w.ttf" => (200, "font/ttf".into(), SERIF.to_vec()),
            _ => (404, "text/plain".into(), Vec::new()),
        },
        Some(gate.clone()),
    );
    let origin = format!("http://127.0.0.1:{port}");
    let mut v = view_with(
        Some(Arc::new(TcpFetcher)),
        None,
        LoadMode::Immediate,
        (100, 60),
    );
    v.load_html(
        &doc(&iframe("src=/f.html", 100, 60)),
        u(&format!("{origin}/page.html")),
    );
    assert_eq!(v.pending_subresources(), 2);
    v.stop();
    assert_eq!(v.pending_subresources(), 0);
    // A late answer is dropped: the image stays broken.
    gate.store(true, Ordering::SeqCst);
    for _ in 0..30 {
        v.pump(Instant::now());
        std::thread::sleep(Duration::from_millis(5));
    }
    assert_eq!(v.pending_subresources(), 0);
    assert!(v.render().rgba.chunks(4).all(|p| p != RED));
}

// ---- part 3h: CSP frame-ancestors ------------------------------------------------------------

const LEAF: &str = "<body style='background:red'>";

/// The page at `https://a.test/page` framing `src` at (0, 0), 100 x 100.
fn ancestors_view(mock: &Arc<MockFetcher>, mode: LoadMode) -> View {
    let mut v = view_with(Some(mock.clone()), None, mode, (200, 200));
    v.load_url("https://a.test/page");
    settle(&mut v);
    v
}

fn framed_by_page(src: &str, leaf_headers: &[(&str, &str)], leaf: &str) -> Arc<MockFetcher> {
    let mock = Arc::new(MockFetcher::new());
    page_in(
        &mock,
        "https://a.test/page",
        &[],
        &format!(
            "<body style='background:#00f'>{}",
            iframe(&format!("src='{src}'"), 100, 100)
        ),
    );
    page_in(&mock, src, leaf_headers, leaf);
    mock
}

fn csp_header(value: &str) -> [(&str, &str); 1] {
    [("Content-Security-Policy", value)]
}

#[test]
fn frame_ancestors_none_keeps_the_frame_empty_and_reports_it() {
    for mode in [LoadMode::Immediate, LoadMode::Deferred] {
        let mock = framed_by_page(
            "https://a.test/f",
            &csp_header("frame-ancestors 'none'"),
            LEAF,
        );
        let mut v = ancestors_view(&mock, mode);
        // The request was made (the policy is in the response), nothing is shown.
        assert_eq!(count(&mock, "/f"), 1);
        assert_px(&v.render(), 50, 50, BLUE);
        assert!(v.hit_test(50.0, 50.0).and_then(|h| h.frame).is_none());
        assert_eq!(
            blocked(&v.drain_events(), Destination::Frame),
            ["https://a.test/f"]
        );
        // Rendering again does not ask again.
        v.render();
        assert_eq!(count(&mock, "/f"), 1);
    }
}

#[test]
fn frame_ancestors_self_and_hosts() {
    let shown = |src: &str, policy: &str| {
        let mock = framed_by_page(src, &csp_header(policy), LEAF);
        let mut v = ancestors_view(&mock, LoadMode::Immediate);
        is(&v.render(), 50, 50, RED)
    };
    // Same origin as the framed document: the page and the frame share it.
    assert!(shown("https://a.test/f", "frame-ancestors 'self'"));
    assert!(!shown("https://b.test/f", "frame-ancestors 'self'"));
    assert!(shown("https://b.test/f", "frame-ancestors https://a.test"));
    assert!(shown("https://b.test/f", "frame-ancestors *.test a.test"));
    assert!(shown("https://b.test/f", "frame-ancestors https:"));
    assert!(shown("https://b.test/f", "frame-ancestors *"));
    assert!(!shown("https://b.test/f", "frame-ancestors https://c.test"));
    // An `http:` source admits the `https:` ancestor (the upgrade rule).
    assert!(shown("https://b.test/f", "frame-ancestors http://a.test"));
    assert!(!shown(
        "https://b.test/f",
        "frame-ancestors https://a.test:444"
    ));
    // A path never matches the origin of an ancestor.
    assert!(!shown(
        "https://b.test/f",
        "frame-ancestors https://a.test/page"
    ));
    // Every policy must allow.
    assert!(!shown(
        "https://b.test/f",
        "frame-ancestors https://a.test, frame-ancestors https://c.test"
    ));
    // Other directives restrict nothing here.
    assert!(shown("https://b.test/f", "img-src 'none'"));
}

#[test]
fn every_ancestor_of_the_chain_must_be_allowed() {
    // a.test/page -> b.test/mid -> c.test/leaf
    let shown = |policy: &str| {
        let mock = framed_by_page(
            "https://b.test/mid",
            &[],
            &iframe("src='https://c.test/leaf'", 100, 100),
        );
        page_in(&mock, "https://c.test/leaf", &csp_header(policy), LEAF);
        let mut v = ancestors_view(&mock, LoadMode::Deferred);
        let f = v.render();
        let inner = v.hit_test(50.0, 50.0).and_then(|h| h.frame);
        // The mid frame is there either way; the leaf only when allowed.
        assert_eq!(
            inner.as_ref().map(|h| h.depth),
            Some(if is(&f, 50, 50, RED) { 2 } else { 1 })
        );
        is(&f, 50, 50, RED)
    };
    // The parent alone is not enough: the page above it is an ancestor too.
    assert!(!shown("frame-ancestors https://b.test"));
    assert!(!shown("frame-ancestors https://a.test"));
    assert!(shown("frame-ancestors https://a.test https://b.test"));
    assert!(shown("frame-ancestors *"));
    assert!(!shown("frame-ancestors 'none'"));
}

#[test]
fn a_srcdoc_ancestor_stands_for_its_parents_origin() {
    let leaf_page = |policy: &str| {
        let mock = Arc::new(MockFetcher::new());
        let inner = iframe("src='https://c.test/leaf'", 100, 100);
        page_in(
            &mock,
            "https://a.test/page",
            &[],
            &format!(
                "<body style='background:#00f'>{}",
                iframe(&format!("srcdoc=\"{}\"", esc(&inner)), 100, 100)
            ),
        );
        page_in(&mock, "https://c.test/leaf", &csp_header(policy), LEAF);
        let mut v = ancestors_view(&mock, LoadMode::Immediate);
        is(&v.render(), 50, 50, RED)
    };
    assert!(leaf_page("frame-ancestors https://a.test"));
    assert!(!leaf_page("frame-ancestors https://c.test"));
    assert!(!leaf_page("frame-ancestors 'none'"));
}

#[test]
fn a_meta_frame_ancestors_is_ignored() {
    let mock = framed_by_page(
        "https://a.test/f",
        &[],
        "<meta http-equiv=Content-Security-Policy content=\"frame-ancestors 'none'\">\
         <body style='background:red'>",
    );
    let mut v = ancestors_view(&mock, LoadMode::Immediate);
    assert_px(&v.render(), 50, 50, RED);
    assert!(blocked(&v.drain_events(), Destination::Frame).is_empty());
}

#[test]
fn frame_ancestors_supersedes_x_frame_options() {
    let shown = |headers: &[(&str, &str)]| {
        let mock = framed_by_page("https://b.test/f", headers, LEAF);
        let mut v = ancestors_view(&mock, LoadMode::Immediate);
        is(&v.render(), 50, 50, RED)
    };
    assert!(!shown(&[("X-Frame-Options", "DENY")]));
    assert!(shown(&[
        ("X-Frame-Options", "DENY"),
        ("Content-Security-Policy", "frame-ancestors https://a.test"),
    ]));
    assert!(!shown(&[
        ("X-Frame-Options", "SAMEORIGIN"),
        ("Content-Security-Policy", "frame-ancestors 'none'"),
    ]));
}

#[test]
fn hostile_frame_ancestors_policies_fail_closed_and_stay_bounded() {
    let shown = |policy: &str| {
        let mock = framed_by_page("https://b.test/f", &csp_header(policy), LEAF);
        let mut v = ancestors_view(&mock, LoadMode::Immediate);
        is(&v.render(), 50, 50, RED)
    };
    // More sources than the cap, a header over its size cap, too many directives: blocked.
    let many: Vec<String> = (0..lode_net::csp::MAX_SOURCES)
        .map(|i| format!("h{i}.test"))
        .collect();
    assert!(!shown(&format!(
        "frame-ancestors {} a.test",
        many.join(" ")
    )));
    assert!(!shown(&format!(
        "frame-ancestors *; img-src {}",
        "a".repeat(20_000)
    )));
    let dirs: Vec<String> = (0..40).map(|i| format!("x{i} y")).collect();
    assert!(!shown(&format!("frame-ancestors *; {}", dirs.join("; "))));
    // 64 sources are fine; so are 16 policies that all allow.
    let ok: Vec<String> = (0..63).map(|i| format!("h{i}.test")).collect();
    assert!(shown(&format!("frame-ancestors {} a.test", ok.join(" "))));
    let sixteen = vec!["frame-ancestors a.test"; 16].join(", ");
    assert!(shown(&sixteen));
    // The 17th policy and beyond block everything.
    let seventeen = vec!["frame-ancestors a.test"; 40].join(", ");
    assert!(!shown(&seventeen));
    // Garbage tokens are ignored, not allowed.
    assert!(!shown("frame-ancestors ''' :::: **"));
}

#[test]
fn a_chain_at_the_nesting_cap_checks_every_level() {
    let mock = Arc::new(MockFetcher::new());
    page_in(
        &mock,
        "https://a.test/p0",
        &[],
        &iframe("src=/p1", 150, 150),
    );
    for i in 1..10 {
        page_in(
            &mock,
            &format!("https://a.test/p{i}"),
            &csp_header("frame-ancestors https://a.test"),
            &format!(
                "<body style='background:red'>{}",
                iframe(&format!("src=/p{}", i + 1), 150, 150)
            ),
        );
    }
    let mut v = view_with(Some(mock.clone()), None, LoadMode::Deferred, (200, 200));
    v.load_url("https://a.test/p0");
    settle(&mut v);
    // Eight levels of frames, the ninth stays empty (the depth cap), nothing panics.
    assert_eq!(
        v.hit_test(5.0, 5.0).and_then(|h| h.frame).map(|f| f.depth),
        Some(8)
    );
    assert_eq!(count(&mock, "/p9"), 0);
    v.render();

    // The same chain with one level from another origin that the policy does not list.
    let mock = Arc::new(MockFetcher::new());
    page_in(
        &mock,
        "https://a.test/p0",
        &[],
        &iframe("src=/p1", 150, 150),
    );
    page_in(
        &mock,
        "https://a.test/p1",
        &[],
        &iframe("src='https://b.test/p2'", 150, 150),
    );
    page_in(
        &mock,
        "https://b.test/p2",
        &[],
        &iframe("src='https://a.test/p3'", 150, 150),
    );
    page_in(
        &mock,
        "https://a.test/p3",
        &csp_header("frame-ancestors https://a.test"),
        LEAF,
    );
    let mut v = view_with(Some(mock.clone()), None, LoadMode::Immediate, (200, 200));
    v.load_url("https://a.test/p0");
    settle(&mut v);
    // b.test/p2 is an ancestor of p3 and is not listed.
    assert_eq!(
        v.hit_test(5.0, 5.0).and_then(|h| h.frame).map(|f| f.depth),
        Some(3 - 1)
    );
    assert_eq!(
        blocked(&v.drain_events(), Destination::Frame),
        ["https://a.test/p3"]
    );
}

#[test]
fn a_link_click_into_a_forbidden_document_leaves_the_frame_empty() {
    let mock = Arc::new(MockFetcher::new());
    page_in(
        &mock,
        "https://a.test/page",
        &[],
        &format!(
            "<body style='background:#00f'>{}",
            iframe("src=/first", 100, 100)
        ),
    );
    page_in(
        &mock,
        "https://a.test/first",
        &[],
        "<body style='background:red'><a href=/second style='display:block;width:50px;height:50px'>x</a>",
    );
    page_in(
        &mock,
        "https://a.test/second",
        &csp_header("frame-ancestors 'none'"),
        LEAF,
    );
    let mut v = ancestors_view(&mock, LoadMode::Immediate);
    assert_px(&v.render(), 80, 80, RED);
    v.drain_events();
    for e in [
        InputEvent::PointerDown {
            x: 10.0,
            y: 10.0,
            button: PointerButton::Primary,
            modifiers: Modifiers::default(),
        },
        InputEvent::PointerUp {
            x: 10.0,
            y: 10.0,
            button: PointerButton::Primary,
            modifiers: Modifiers::default(),
        },
    ] {
        v.send_input(e);
    }
    v.pump(Instant::now());
    assert_px(&v.render(), 80, 80, BLUE);
    assert_eq!(
        blocked(&v.drain_events(), Destination::Frame),
        ["https://a.test/second"]
    );
}

#[test]
fn data_and_srcdoc_frames_have_no_ancestor_policy_to_check() {
    let mock = Arc::new(MockFetcher::new());
    page_in(
        &mock,
        "https://a.test/page",
        &[("Content-Security-Policy", "frame-ancestors 'none'")],
        &format!(
            "<body style='background:#00f'>{}",
            iframe("srcdoc=\"<body style='background:red'>\"", 100, 100)
        ),
    );
    // The policy of the page itself says who may embed the page: not its own frames.
    let mut v = ancestors_view(&mock, LoadMode::Immediate);
    assert_px(&v.render(), 50, 50, RED);
}

// ---- opaque origins: a sandboxed frame's requests ----------------------------------------------

/// A page with one 360 x 70 `srcdoc` frame showing `frame_doc` under `sandbox`.
fn sandboxed_page(sandbox: &str, frame_doc: &str) -> String {
    format!(
        "<!DOCTYPE html><style>body{{margin:0;background:#fff}}</style>\
         <iframe sandbox=\"{sandbox}\" srcdoc=\"{}\" \
         style='border:0;width:360px;height:70px;display:block'></iframe>",
        esc(frame_doc)
    )
}

/// Loads `https://a.test/page` (`page`) from `mock` and waits for every subresource.
fn load_from(mock: &Arc<MockFetcher>, page: &str) -> View {
    load_in(mock, page, LoadMode::Immediate)
}

/// [`load_from`] in `mode` (`Deferred`: the frame's sheets are fetched on the worker pool).
fn load_in(mock: &Arc<MockFetcher>, page: &str, mode: LoadMode) -> View {
    page_in(mock, "https://a.test/page", &[], page);
    let mut v = view_with(Some(mock.clone()), None, mode, (360, 140));
    v.load_url("https://a.test/page");
    settle(&mut v);
    v
}

/// The `Origin` header of the request for `url` (`None`: requested without one).
#[track_caller]
fn origin_sent(mock: &MockFetcher, url: &str) -> Option<String> {
    mock.calls()
        .iter()
        .find(|c| c.url.as_str() == url)
        .unwrap_or_else(|| panic!("{url} was not requested"))
        .origin_header()
}

#[test]
fn a_sandboxed_frames_fonts_carry_origin_null_and_need_cors_even_from_its_urls_origin() {
    // The frame's URL stands for `https://a.test/page`, but without `allow-same-origin` its
    // origin is opaque: a font of `https://a.test` is cross-origin to it, needs a passing CORS
    // check (`*` or `null`) and is requested with `Origin: null`.
    const W: &str = "https://a.test/w.ttf";
    let doc = font_doc(&face(W), "Webby, sans-serif");
    for (sandbox, acao, loads, origin) in [
        ("", None, false, Some("null")),
        ("", Some("https://a.test"), false, Some("null")),
        ("", Some("*"), true, Some("null")),
        ("", Some("null"), true, Some("null")),
        ("allow-same-origin", None, true, None),
    ] {
        let mock = Arc::new(MockFetcher::new());
        let headers: Vec<(&str, &str)> = acao
            .map(|a| vec![("Access-Control-Allow-Origin", a)])
            .unwrap_or_default();
        mock.respond(W, 200, &headers, SERIF);
        let mut v = load_from(&mock, &sandboxed_page(sandbox, &doc));
        let family = if loads { "DejaVu Serif" } else { "sans-serif" };
        let want = render_plain(&sandboxed_page(sandbox, &font_doc("", family)));
        assert!(
            v.render().rgba == want.rgba,
            "sandbox={sandbox:?} ACAO {acao:?}: the face should {}load",
            if loads { "" } else { "not " }
        );
        assert_eq!(
            origin_sent(&mock, W).as_deref(),
            origin,
            "sandbox={sandbox:?}"
        );
    }
}

#[test]
fn a_sandboxed_frames_crossorigin_images_and_sheets_are_cross_origin_to_it() {
    // `<img crossorigin>` and `<link rel=stylesheet crossorigin>` of the frame URL's own origin:
    // from a sandbox without `allow-same-origin` they are CORS requests with `Origin: null`
    // that fail without `Access-Control-Allow-Origin` (`*` passes). A `no-cors` image loads.
    const I: &str = "https://a.test/i.png";
    const S: &str = "https://a.test/s.css";
    let doc = format!(
        "<link rel=stylesheet crossorigin href='{S}'><body style='margin:0'>\
         <img crossorigin src='{I}' style='display:block' width=20 height=20>\
         <img src='https://b.test/i.png' style='display:block' width=20 height=20>"
    );
    // `Immediate`: the sheet is fetched inline at the frame's build; `Deferred`: on the pool.
    let cases = [
        ("", None, false, Some("null")),
        ("", Some("https://a.test"), false, Some("null")),
        ("", Some("*"), true, Some("null")),
        ("allow-same-origin", None, true, None),
    ];
    for ((sandbox, acao, loads, origin), mode) in cases
        .into_iter()
        .flat_map(|c| [(c, LoadMode::Immediate), (c, LoadMode::Deferred)])
    {
        let mock = image_mock();
        let mut headers = vec![("Content-Type", "image/png")];
        headers.extend(acao.map(|a| ("Access-Control-Allow-Origin", a)));
        mock.respond(I, 200, &headers, &png(20, 20, RED));
        headers[0] = ("Content-Type", "text/css");
        mock.respond(S, 200, &headers, b"body{background:#00f}");
        let mut v = load_in(&mock, &sandboxed_page(sandbox, &doc), mode);
        let f = v.render();
        let case = format!("sandbox={sandbox:?} ACAO {acao:?} {mode:?}");
        let (image, canvas) = if loads { (RED, BLUE) } else { (WHITE, WHITE) };
        assert!(
            is(&f, 5, 5, image),
            "{case}: crossorigin image {:?}",
            px(&f, 5, 5)
        );
        assert!(is(&f, 100, 5, canvas), "{case}: sheet {:?}", px(&f, 100, 5));
        // The `no-cors` image of another origin loads either way.
        assert!(
            is(&f, 5, 25, RED),
            "{case}: no-cors image {:?}",
            px(&f, 5, 25)
        );
        assert_eq!(origin_sent(&mock, I).as_deref(), origin, "{case}");
        assert_eq!(origin_sent(&mock, S).as_deref(), origin, "{case}");
        assert_eq!(origin_sent(&mock, "https://b.test/i.png"), None, "{case}");
    }
}

#[test]
fn sameorigin_checks_every_tuple_ancestor_unless_enforced_csp_supersedes_it() {
    const SAME: (&str, &str) = ("X-Frame-Options", "SAMEORIGIN");
    const STAR: (&str, &str) = ("Content-Security-Policy", "frame-ancestors *");
    const REPORT: (&str, &str) = ("Content-Security-Policy-Report-Only", "frame-ancestors *");
    let cases: &[(&[_], bool)] = &[
        (&[], true),
        (&[SAME], false),
        (&[STAR, SAME], true),
        (&[REPORT, SAME], false),
    ];
    for mode in [LoadMode::Immediate, LoadMode::Deferred] {
        for origin in ["https://b.test", "https://a.test:8443"] {
            for &(headers, shown) in cases {
                let parent = format!("{origin}/parent");
                let child = format!("{origin}/leaf");
                let mock = Arc::new(MockFetcher::new());
                page_in(
                    &mock,
                    &parent,
                    &[],
                    &iframe(&format!("src='{child}'"), 100, 100),
                );
                page_in(&mock, &child, headers, LEAF);
                let mut v = load_in(&mock, &iframe(&format!("src='{parent}'"), 100, 100), mode);
                let case = format!("{mode:?}, {origin}, {headers:?}");
                assert_eq!(is(&v.render(), 50, 50, RED), shown, "{case}");
                let refused = blocked(&v.drain_events(), Destination::Frame);
                let expected: Vec<_> = (!shown).then_some(child.as_str()).into_iter().collect();
                assert_eq!(refused, expected, "{case}");
                let calls = mock.calls();
                let request = calls
                    .iter()
                    .find(|c| c.url.as_str() == child)
                    .expect("leaf requested");
                assert_eq!(
                    request.initiator,
                    Some(lode_net::Origin::of(&u(&parent))),
                    "{case}"
                );
            }
        }
    }
}

#[test]
fn an_opaque_ancestor_above_a_same_origin_parent_still_counts() {
    // The top document alone changes origin. Its base URL, the immediate parent
    // and the leaf all stay on a.test. Compare Chromium's opaque about:blank
    // outer document with a network-loaded outer document.
    const OUTER: &str = "https://a.test/page";
    const PARENT: &str = "https://a.test/mid";
    const CHILD: &str = "https://a.test/leaf";
    const SAME: (&str, &str) = ("X-Frame-Options", "SAMEORIGIN");
    const DENY: (&str, &str) = ("X-Frame-Options", "DENY");
    const STAR: (&str, &str) = ("Content-Security-Policy", "frame-ancestors *");
    let cases: &[(&[_], bool, bool)] = &[
        // Headers, shown with an opaque outer document, shown with a tuple outer document.
        (&[], true, true),
        (&[SAME], false, true),
        (&[DENY], false, false),
        (&[STAR], false, true),
        (&[STAR, DENY], false, true),
        (&csp_header("frame-ancestors 'self'"), false, true),
        (&csp_header("frame-ancestors https:"), false, true),
        (&csp_header("frame-ancestors https://a.test"), false, true),
        (&csp_header("frame-ancestors 'none'"), false, false),
        // Keep LEAF's inline background visible while testing default-src.
        (
            &csp_header("default-src *; style-src 'unsafe-inline'"),
            true,
            true,
        ),
        (
            &[
                ("Content-Security-Policy-Report-Only", "frame-ancestors *"),
                SAME,
            ],
            false,
            true,
        ),
    ];
    for mode in [LoadMode::Immediate, LoadMode::Deferred] {
        for &(headers, opaque, tuple) in cases {
            for (from_html, shown) in [(true, opaque), (false, tuple)] {
                let case = format!("{mode:?}, load_html={from_html}, {headers:?}");
                let mock = Arc::new(MockFetcher::new());
                let page = iframe(&format!("src='{PARENT}'"), 100, 100);
                page_in(
                    &mock,
                    PARENT,
                    &[],
                    &iframe(&format!("src='{CHILD}'"), 100, 100),
                );
                page_in(&mock, CHILD, headers, LEAF);
                let mut v = if from_html {
                    let mut v = view_with(Some(mock.clone()), None, mode, (360, 140));
                    v.load_html(&doc(&page), u(OUTER));
                    settle(&mut v);
                    v
                } else {
                    load_in(&mock, &page, mode)
                };
                assert_eq!(count(&mock, "/leaf"), 1, "{case}");
                // The fetch still uses the immediate parent's origin.
                let calls = mock.calls();
                let child = calls.iter().find(|c| c.url.as_str() == CHILD).unwrap();
                assert_eq!(
                    child.initiator,
                    Some(lode_net::Origin::of(&u(PARENT))),
                    "{case}"
                );
                assert_eq!(is(&v.render(), 50, 50, RED), shown, "{case}");
                let refused = blocked(&v.drain_events(), Destination::Frame);
                let expected: &[&str] = if shown { &[] } else { &[CHILD] };
                assert_eq!(refused, expected, "{case}");
            }
        }
    }
}

#[test]
fn a_sandboxed_frames_own_frames_are_cross_origin_to_it() {
    // A frame of `https://a.test/x` (`X-Frame-Options: SAMEORIGIN`, or CSP
    // `frame-ancestors 'self'`, which supersedes it) inside a sandboxed `srcdoc` frame: the
    // embedding document's origin is opaque, so the frame is refused, and its request carries
    // an opaque initiator (a cross-site one for cookies). With `allow-same-origin` the embedder
    // is `https://a.test` and it shows.
    const X: &str = "https://a.test/x";
    let policies: [&[(&str, &str)]; 4] = [
        &[("X-Frame-Options", "SAMEORIGIN")],
        &[("Content-Security-Policy", "frame-ancestors 'self'")],
        // A bare wildcard without XFO still needs every ancestor to have a tuple origin.
        &[("Content-Security-Policy", "frame-ancestors *")],
        // `frame-ancestors` wins over a `DENY`: the opaque ancestor must not slip through it.
        &[
            ("X-Frame-Options", "DENY"),
            (
                "Content-Security-Policy",
                "frame-ancestors 'self' https://a.test *",
            ),
        ],
    ];
    for headers in policies {
        for (sandbox, shown) in [("", false), ("allow-same-origin", true)] {
            let case = format!("sandbox={sandbox:?} {headers:?}");
            let mock = Arc::new(MockFetcher::new());
            page_in(&mock, X, headers, "<body style='background:red'>");
            let inner = format!(
                "<body style='margin:0'>{}",
                iframe(&format!("src='{X}'"), 100, 60)
            );
            let mut v = load_from(&mock, &sandboxed_page(sandbox, &inner));
            assert_eq!(is(&v.render(), 50, 30, RED), shown, "{case}");
            let initiator = mock
                .calls()
                .iter()
                .find(|c| c.url.as_str() == X)
                .and_then(|c| c.initiator.clone())
                .expect("an initiator");
            assert_eq!(initiator.is_opaque(), !shown, "{case}");
        }
        // The same holds for the frames of a page given with `load_html` (opaque whatever its
        // base URL), although its own images, sheets and fonts still use its base URL's origin;
        // a page loaded from that URL embeds it.
        for loaded in [false, true] {
            let mock = Arc::new(MockFetcher::new());
            page_in(&mock, X, headers, "<body style='background:red'>");
            let page = doc(&iframe(&format!("src='{X}'"), 100, 60));
            let mut v = if loaded {
                load_in(&mock, &page, LoadMode::Immediate)
            } else {
                let mut v = view_with(Some(mock.clone()), None, LoadMode::Immediate, (360, 140));
                v.load_html(&page, u("https://a.test/page"));
                settle(&mut v);
                v
            };
            assert_eq!(is(&v.render(), 50, 30, RED), loaded, "{headers:?} {loaded}");
            assert_eq!(count(&mock, "/x"), 1);
        }
    }
}
