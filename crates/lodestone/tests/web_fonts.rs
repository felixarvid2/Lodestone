//! `@font-face` (part 1): faces from `data:`, `file:` and `http(s)` URLs, matching by family,
//! `unicode-range`, `src` fallback, bad fonts, policy, limits and the load events.
//!
//! The test font is DejaVu Serif registered under a new family name, so a page that says
//! `font-family: Webby` renders exactly like one that says `font-family: serif` once the face
//! is loaded, and like `sans-serif` (the fallback) before.

use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use lode_net::MockFetcher;
use lodestone::{
    AllowAll, CancelToken, Destination, Engine, EngineConfig, FetchError, FetchRequest,
    FetchResponse, Fetcher, Frame, ResourceDecision, ResourcePolicy, ResourceRequest, Url, View,
    ViewConfig, ViewEvent, ViewServices,
};

const SERIF: &[u8] = include_bytes!("../../lode-text/fonts/DejaVuSerif.ttf");
const MONO: &[u8] = include_bytes!("../../lode-text/fonts/DejaVuSansMono.ttf");
const OPSZ: &[u8] = include_bytes!("../../lode-text/fonts/OpszTest.ttf");
const SANS: &[u8] = include_bytes!("../../lode-text/fonts/DejaVuSans.ttf");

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

fn data_url(font: &[u8]) -> String {
    format!("data:font/ttf;base64,{}", base64(font))
}

fn u(s: &str) -> Url {
    Url::parse(s).unwrap()
}

fn config() -> ViewConfig {
    ViewConfig {
        width: 360,
        height: 70,
        scale_factor: 1.0,
    }
}

fn view(
    engine: &Engine,
    fetcher: Option<Arc<dyn Fetcher>>,
    policy: Option<Arc<dyn ResourcePolicy>>,
) -> View {
    engine.create_view_with(
        config(),
        ViewServices {
            delegate: Box::new(AllowAll),
            fetcher,
            policy,
        },
    )
}

fn plain_view() -> View {
    view(&Engine::new(EngineConfig::default()), None, None)
}

fn page(face_css: &str, family: &str, text: &str) -> String {
    format!(
        "<!DOCTYPE html><style>{face_css} body{{margin:0;background:#fff}} \
         p{{margin:4px;font:28px/36px {family}}}</style><p>{text}</p>"
    )
}

fn render_page(html: &str, base: &str) -> Frame {
    let mut v = plain_view();
    v.load_html(html, u(base));
    v.render()
}

/// The page with a plain generic family, for comparison.
fn reference(family: &str, text: &str) -> Frame {
    render_page(&page("", family, text), "https://example.test/")
}

const TEXT: &str = "Hamburgefonstiv 123";

fn face(url: &str, extra: &str) -> String {
    format!("@font-face{{font-family:Webby;src:url({url});{extra}}}")
}

#[test]
fn a_data_url_face_changes_the_text_before_the_first_frame() {
    let css = face(&data_url(SERIF), "");
    let mut v = plain_view();
    v.load_html(
        &page(&css, "Webby, sans-serif", TEXT),
        u("https://example.test/"),
    );
    assert_eq!(v.font_stats().declared, 1);
    assert_eq!(v.font_stats().loaded, 1);
    assert_eq!(v.pending_subresources(), 0);
    let frame = v.render();
    assert_eq!(frame.rgba, reference("DejaVu Serif", TEXT).rgba);
    assert_ne!(frame.rgba, reference("sans-serif", TEXT).rgba);
    // Family names match without regard to case, quoted or not.
    let mut v = plain_view();
    v.load_html(&page(&css, "'WEBBY'", TEXT), u("https://example.test/"));
    assert_eq!(v.render().rgba, reference("DejaVu Serif", TEXT).rgba);
}

#[test]
fn an_unused_family_is_not_loaded() {
    let fetcher = Arc::new(MockFetcher::new());
    fetcher.respond("http://example.test/w.ttf", 200, &[], SERIF);
    let engine = Engine::new(EngineConfig::default());
    let mut v = view(&engine, Some(fetcher.clone()), None);
    // `Other` is used, `Webby` is only declared.
    v.load_html(
        &page(&face("http://example.test/w.ttf", ""), "Other", TEXT),
        u("http://example.test/"),
    );
    assert_eq!(v.font_stats().declared, 1);
    assert_eq!(v.pending_subresources(), 0);
    assert!(fetcher.calls().is_empty());
    assert_eq!(v.font_stats().loaded, 0);
    assert_eq!(v.font_stats().failed, 0);
}

#[test]
fn a_family_that_starts_being_used_later_is_loaded_then() {
    let css = face(&data_url(SERIF), "");
    let mut v = plain_view();
    v.load_html(&page(&css, "sans-serif", TEXT), u("https://example.test/"));
    assert_eq!(v.font_stats().loaded, 0);
    let before = v.render();
    v.mutate(|d| {
        let p = d.elements_by_tag("p")[0];
        d.set_attribute(p, "style", "font-family: Webby");
    });
    let after = v.render();
    assert_eq!(v.font_stats().loaded, 1);
    assert_ne!(before.rgba, after.rgba);
    assert_eq!(after.rgba, reference("DejaVu Serif", TEXT).rgba);
}

#[test]
fn src_entries_are_tried_in_order() {
    // a woff2 entry that cannot be fetched fails and moves on, local() is skipped, a bad data URL fails to parse and
    // the next entry is used; a fourth entry is never needed.
    let src = format!(
        "url(a.woff2) format(woff2), local(Nothing), url(\"data:font/ttf;base64,AAAA\") format(truetype), url({}) format(\"truetype\")",
        data_url(SERIF)
    );
    let css = format!("@font-face{{font-family:Webby;src:{src}}}");
    let mut v = plain_view();
    v.load_html(&page(&css, "Webby", TEXT), u("https://example.test/"));
    assert_eq!(v.font_stats().loaded, 1);
    assert_eq!(v.render().rgba, reference("DejaVu Serif", TEXT).rgba);
}

#[test]
fn a_corrupt_font_fails_cleanly() {
    for bad in [
        "data:font/ttf;base64,AAAA".to_string(),
        "data:font/ttf;base64,".to_string(),
        data_url(&SERIF[..300]),
        data_url(b"wOF2 not really"),
        data_url(&[0xFF; 2000]),
    ] {
        let mut v = plain_view();
        v.load_html(
            &page(&face(&bad, ""), "Webby, sans-serif", TEXT),
            u("https://example.test/"),
        );
        let stats = v.font_stats();
        assert_eq!(
            (stats.loaded, stats.failed, stats.pending),
            (0, 1, 0),
            "{bad:.40}"
        );
        // The text stays on the fallback and the load finishes.
        assert_eq!(v.render().rgba, reference("sans-serif", TEXT).rgba);
        let events = v.drain_events();
        assert!(
            events
                .iter()
                .any(|e| matches!(e, ViewEvent::LoadFinished { .. }))
        );
    }
}

#[test]
fn unicode_range_uses_the_face_only_for_matching_characters() {
    // Webby covers only the digits. "ab12": the letters are sans-serif, the digits serif.
    let css = face(&data_url(SERIF), "unicode-range: U+30-39");
    let mut v = plain_view();
    v.load_html(
        &page(&css, "Webby, sans-serif", "ab12"),
        u("https://example.test/"),
    );
    let mixed = page(
        "",
        "sans-serif",
        "ab<span style=\"font-family:DejaVu Serif\">12</span>",
    );
    assert_eq!(
        v.render().rgba,
        render_page(&mixed, "https://example.test/").rgba
    );
    // Two subsets of one family: letters from mono, digits from serif.
    let css = format!(
        "{} {}",
        face(&data_url(SERIF), "unicode-range: U+30-39"),
        face(&data_url(MONO), "unicode-range: U+61-7A"),
    );
    let mut v = plain_view();
    v.load_html(&page(&css, "Webby", "ab12"), u("https://example.test/"));
    let want = page(
        "",
        "sans-serif",
        "<span style=\"font-family:monospace\">ab</span><span style=\"font-family:DejaVu Serif\">12</span>",
    );
    assert_eq!(
        v.render().rgba,
        render_page(&want, "https://example.test/").rgba
    );
}

#[test]
fn weight_and_style_pick_the_face_of_the_family() {
    // Regular is serif, bold is mono: bold text uses the mono face.
    let css = format!(
        "@font-face{{font-family:Webby;src:url({});font-weight:400}}\
         @font-face{{font-family:Webby;src:url({});font-weight:700}}",
        data_url(SERIF),
        data_url(MONO)
    );
    let mut v = plain_view();
    v.load_html(
        &page(&css, "Webby", "<b>Hamburg</b> Hamburg"),
        u("https://example.test/"),
    );
    let want = page(
        "",
        "DejaVu Serif",
        "<span style=\"font-family:monospace\"><b>Hamburg</b></span> Hamburg",
    );
    assert_eq!(v.font_stats().loaded, 2);
    // Bold mono is the bundled regular mono (there is no bold mono face, nor a synthetic one for
    // a web face), so the first word equals `monospace` at weight 700 with synthesis off.
    let want = want.replace("<b>", "<b style=\"font-synthesis:none\">");
    let a = v.render();
    let b = render_page(&want, "https://example.test/");
    assert_eq!(a.rgba, b.rgba);
}

#[test]
fn media_gated_faces_follow_the_viewport() {
    let css = format!(
        "@media (min-width: 600px) {{ {} }}",
        face(&data_url(SERIF), "")
    );
    let mut v = plain_view();
    v.load_html(
        &page(&css, "Webby, sans-serif", TEXT),
        u("https://example.test/"),
    );
    assert_eq!(v.font_stats().loaded, 0);
    assert_eq!(v.render().rgba, reference("sans-serif", TEXT).rgba);
    v.resize(ViewConfig {
        width: 700,
        ..config()
    });
    assert_eq!(v.font_stats().loaded, 1);
    let wide = v.render();
    let mut want = plain_view();
    want.load_html(&page("", "DejaVu Serif", TEXT), u("https://example.test/"));
    want.resize(ViewConfig {
        width: 700,
        ..config()
    });
    assert_eq!(wide.rgba, want.render().rgba);
}

fn temp_dir(name: &str) -> std::path::PathBuf {
    let dir = std::env::temp_dir().join(format!("lode-web-fonts-{name}-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

#[test]
fn a_file_font_loads_relative_to_the_sheet_and_only_when_files_are_allowed() {
    let dir = temp_dir("file");
    std::fs::write(dir.join("w.ttf"), SERIF).unwrap();
    let base = Url::from_file_path(dir.join("page.html")).unwrap();
    let html = page(&face("w.ttf", ""), "Webby", TEXT);
    let engine = Engine::new(EngineConfig {
        allow_file_urls: true,
        ..Default::default()
    });
    let mut v = view(&engine, None, None);
    v.load_html(&html, base.clone());
    assert_eq!(v.font_stats().loaded, 1);
    assert_eq!(v.render().rgba, reference("DejaVu Serif", TEXT).rgba);
    // Files off: the face is not read.
    let mut v = plain_view();
    v.load_html(&html, base.clone());
    assert_eq!(v.font_stats().loaded, 0);
    assert_eq!(v.font_stats().failed, 1);
    // An http page cannot read files.
    let mut v = view(&engine, None, None);
    v.load_html(
        &page(
            &face(base.join("w.ttf").unwrap().as_str(), ""),
            "Webby",
            TEXT,
        ),
        u("https://example.test/"),
    );
    assert_eq!(v.font_stats().loaded, 0);
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn a_font_in_an_external_sheet_resolves_against_the_sheet_url() {
    let dir = temp_dir("sheet");
    std::fs::create_dir_all(dir.join("css")).unwrap();
    std::fs::write(dir.join("css/w.ttf"), SERIF).unwrap();
    std::fs::write(dir.join("css/s.css"), face("w.ttf", "")).unwrap();
    let base = Url::from_file_path(dir.join("page.html")).unwrap();
    let html = "<!DOCTYPE html><link rel=stylesheet href=\"css/s.css\">\
                <style>body{margin:0;background:#fff} p{margin:4px;font:28px/36px Webby}</style>\
                <p>Hamburgefonstiv 123</p>";
    let engine = Engine::new(EngineConfig {
        allow_file_urls: true,
        ..Default::default()
    });
    let mut v = view(&engine, None, None);
    v.load_html(html, base);
    assert_eq!(v.font_stats().loaded, 1);
    assert_eq!(v.render().rgba, reference("DejaVu Serif", TEXT).rgba);
    let _ = std::fs::remove_dir_all(dir);
}

/// A fetcher that does an HTTP/1.0 GET over a local socket.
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
        // One write, so the server's first read has the whole request.
        let request = format!("GET {} HTTP/1.0\r\nHost: {host}\r\n\r\n", req.url.path());
        s.write_all(request.as_bytes())
            .map_err(|_| FetchError::TimedOut)?;
        let mut raw = Vec::new();
        s.read_to_end(&mut raw).map_err(|_| FetchError::TimedOut)?;
        let at = raw
            .windows(4)
            .position(|w| w == b"\r\n\r\n")
            .ok_or(FetchError::TimedOut)?;
        let status: u16 = String::from_utf8_lossy(&raw[..at])
            .split_whitespace()
            .nth(1)
            .and_then(|s| s.parse().ok())
            .unwrap_or(500);
        Ok(FetchResponse::new(
            status,
            Vec::new(),
            Box::new(std::io::Cursor::new(raw[at + 4..].to_vec())),
        ))
    }
}

/// A local server that answers every request with `body` once `release` is set.
fn slow_server(body: Vec<u8>, release: Arc<AtomicBool>, hits: Arc<AtomicUsize>) -> u16 {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    std::thread::spawn(move || {
        for stream in listener.incoming() {
            let Ok(mut stream) = stream else { return };
            hits.fetch_add(1, Ordering::SeqCst);
            // Read the whole request head first (closing with unread bytes would reset the
            // connection and could discard the response).
            let mut head = Vec::new();
            let mut byte = [0u8; 1];
            while !head.ends_with(b"\r\n\r\n") && matches!(stream.read(&mut byte), Ok(1)) {
                head.push(byte[0]);
            }
            let end = Instant::now() + Duration::from_secs(10);
            while !release.load(Ordering::SeqCst) && Instant::now() < end {
                std::thread::sleep(Duration::from_millis(2));
            }
            let _ = write!(
                stream,
                "HTTP/1.0 200 OK\r\nContent-Type: font/ttf\r\nContent-Length: {}\r\n\r\n",
                body.len()
            );
            let _ = stream.write_all(&body);
        }
    });
    port
}

fn pump_until(v: &mut View, mut done: impl FnMut(&View) -> bool) {
    let end = Instant::now() + Duration::from_secs(10);
    while Instant::now() < end {
        v.pump(Instant::now());
        if done(v) {
            return;
        }
        std::thread::sleep(Duration::from_millis(2));
    }
    panic!("timed out");
}

#[test]
fn an_http_font_arrives_after_the_first_layout() {
    let release = Arc::new(AtomicBool::new(false));
    let hits = Arc::new(AtomicUsize::new(0));
    let port = slow_server(SERIF.to_vec(), release.clone(), hits.clone());
    let origin = format!("http://127.0.0.1:{port}");
    let engine = Engine::new(EngineConfig::default());
    let mut v = view(&engine, Some(Arc::new(TcpFetcher)), None);
    v.load_html(
        &page(
            &face(&format!("{origin}/w.ttf"), ""),
            "Webby, sans-serif",
            TEXT,
        ),
        u(&format!("{origin}/")),
    );
    // First layout: the fallback, no invisible text, the load not finished.
    assert_eq!(v.pending_subresources(), 1);
    assert_eq!(v.font_stats().pending, 1);
    let first = v.render();
    assert_eq!(first.rgba, reference("sans-serif", TEXT).rgba);
    let early = v.drain_events();
    assert!(
        !early
            .iter()
            .any(|e| matches!(e, ViewEvent::LoadFinished { .. }))
    );

    release.store(true, Ordering::SeqCst);
    pump_until(&mut v, |v| v.pending_subresources() == 0);
    let events = v.drain_events();
    let finished = events
        .iter()
        .filter(|e| matches!(e, ViewEvent::LoadFinished { .. }))
        .count();
    assert_eq!(finished, 1);
    assert!(
        events
            .iter()
            .any(|e| matches!(e, ViewEvent::FrameInvalidated))
    );
    assert_eq!(v.font_stats().loaded, 1);
    // The page was laid out again with the face.
    assert_eq!(v.render().rgba, reference("DejaVu Serif", TEXT).rgba);
    assert_eq!(hits.load(Ordering::SeqCst), 1);
}

/// Only `ch` and `ex` take something of the font into the styles: without them a face that
/// arrives lays the page out and restyles nothing, and with them only the elements that use one.
#[test]
fn an_arriving_font_restyles_only_a_page_with_font_units() {
    let sized = |width: &str, family: &str, face: &str| {
        let html = page(face, family, TEXT);
        html.replace("</style>", &format!("p{{width:{width}}}</style>"))
    };
    for (width, restyles) in [("90px", 0), ("9ch", 1), ("calc(1px + 9ex)", 1)] {
        let release = Arc::new(AtomicBool::new(false));
        let port = slow_server(SERIF.to_vec(), release.clone(), Arc::default());
        let origin = format!("http://127.0.0.1:{port}");
        let webby = face(&format!("{origin}/w.ttf"), "");
        let engine = Engine::new(EngineConfig::default());
        let mut v = view(&engine, Some(Arc::new(TcpFetcher)), None);
        let html = sized(width, "Webby, sans-serif", &webby);
        v.load_html(&html, u(&format!("{origin}/")));
        v.render();
        let before = v.debug_counters();
        release.store(true, Ordering::SeqCst);
        pump_until(&mut v, |v| v.pending_subresources() == 0);
        let shown = v.render().rgba;
        let after = v.debug_counters();
        assert_eq!(after.restyles, before.restyles, "{width}");
        let some = after.incremental_restyles - before.incremental_restyles;
        assert_eq!(some, restyles, "{width}");
        let same = sized(width, "DejaVu Serif", "");
        assert_eq!(shown, render_page(&same, "https://x.test/").rgba, "{width}");
    }
}

#[test]
fn http_failures_fall_through_to_the_next_src_entry() {
    let fetcher = Arc::new(MockFetcher::new());
    fetcher.respond("http://example.test/missing.ttf", 404, &[], b"nope");
    fetcher.respond("http://example.test/junk.ttf", 200, &[], &[7u8; 5000]);
    let engine = Engine::new(EngineConfig::default());
    let mut v = view(&engine, Some(fetcher.clone()), None);
    let src = format!(
        "url(http://example.test/missing.ttf), url(http://example.test/junk.ttf), url({})",
        data_url(SERIF)
    );
    let css = format!("@font-face{{font-family:Webby;src:{src}}}");
    v.load_html(&page(&css, "Webby", TEXT), u("http://example.test/"));
    pump_until(&mut v, |v| v.pending_subresources() == 0);
    assert_eq!(v.font_stats().loaded, 1);
    assert_eq!(v.font_stats().failed, 0);
    assert_eq!(v.render().rgba, reference("DejaVu Serif", TEXT).rgba);
    assert_eq!(fetcher.calls().len(), 2);
}

struct BlockFonts(Mutex<Vec<Destination>>);

impl ResourcePolicy for BlockFonts {
    fn resource_request(&self, request: &ResourceRequest) -> ResourceDecision {
        self.0.lock().unwrap().push(request.destination);
        if request.destination == Destination::Font {
            ResourceDecision::Block
        } else {
            ResourceDecision::Allow
        }
    }
}

#[test]
fn the_resource_policy_can_block_fonts() {
    let policy = Arc::new(BlockFonts(Mutex::new(Vec::new())));
    let fetcher = Arc::new(MockFetcher::new());
    fetcher.respond("http://example.test/w.ttf", 200, &[], SERIF);
    let engine = Engine::new(EngineConfig::default());
    let mut v = view(&engine, Some(fetcher.clone()), Some(policy.clone()));
    let css = format!(
        "@font-face{{font-family:Webby;src:url(http://example.test/w.ttf)}}\
         @font-face{{font-family:Webby2;src:url({})}}",
        data_url(SERIF)
    );
    let html =
        format!("<!DOCTYPE html><style>{css} p{{font-family:Webby, Webby2}}</style><p>{TEXT}</p>");
    v.load_html(&html, u("http://example.test/"));
    pump_until(&mut v, |v| v.pending_subresources() == 0);
    assert_eq!(v.font_stats().loaded, 0);
    assert_eq!(v.font_stats().failed, 2);
    assert!(fetcher.calls().is_empty());
    let blocked = v
        .drain_events()
        .into_iter()
        .filter(|e| {
            matches!(e, ViewEvent::ResourceBlocked { destination, .. } if *destination == Destination::Font)
        })
        .count();
    assert_eq!(blocked, 2);
}

#[test]
fn an_http_font_on_an_https_page_is_blocked_as_mixed_content() {
    let fetcher = Arc::new(MockFetcher::new());
    fetcher.respond("http://example.test/w.ttf", 200, &[], SERIF);
    let engine = Engine::new(EngineConfig::default());
    let mut v = view(&engine, Some(fetcher.clone()), None);
    v.load_html(
        &page(&face("http://example.test/w.ttf", ""), "Webby", TEXT),
        u("https://example.test/"),
    );
    assert_eq!(v.pending_subresources(), 0);
    assert_eq!(v.font_stats().failed, 1);
    assert!(fetcher.calls().is_empty());
}

#[test]
fn faces_do_not_leak_to_other_pages_or_views() {
    let engine = Engine::new(EngineConfig::default());
    let mut a = view(&engine, None, None);
    let mut b = view(&engine, None, None);
    a.load_html(
        &page(&face(&data_url(SERIF), ""), "Webby, sans-serif", TEXT),
        u("https://example.test/"),
    );
    b.load_html(
        &page("", "Webby, sans-serif", TEXT),
        u("https://example.test/"),
    );
    assert_eq!(b.render().rgba, reference("sans-serif", TEXT).rgba);
    assert_ne!(a.render().rgba, b.render().rgba);
    // A new page in the same view starts without the old page's faces.
    a.load_html(
        &page("", "Webby, sans-serif", TEXT),
        u("https://example.test/2"),
    );
    assert_eq!(a.render().rgba, reference("sans-serif", TEXT).rgba);
    assert_eq!(a.font_stats().declared, 0);
}

#[test]
fn the_declared_face_cap_holds() {
    // Two sheets of 1100 rules each: 2048 are kept per page. The cap is on declarations, so
    // nothing is fetched for names the page does not use.
    let rules = |tag: &str| -> String {
        (0..1100)
            .map(|i| {
                face(&format!("data:font/ttf;base64,AAAA#{tag}{i}"), "")
                    .replace("Webby", &format!("F{tag}{i}"))
            })
            .collect()
    };
    let html = format!(
        "<!DOCTYPE html><style>{}</style><style>{}</style><p>x</p>",
        rules("a"),
        rules("b")
    );
    let mut v = plain_view();
    v.load_html(&html, u("https://example.test/"));
    assert_eq!(v.font_stats().declared, 2048);
    assert_eq!(v.font_stats().loaded, 0);
}

// ---- a full worker pool -----------------------------------------------------------------------

/// Serves `mock`, but a request whose path starts with `/slow` hangs until `open` is set.
struct SlowPaths {
    mock: Arc<MockFetcher>,
    open: AtomicBool,
}

impl Fetcher for SlowPaths {
    fn fetch(&self, req: &FetchRequest, cancel: &CancelToken) -> Result<FetchResponse, FetchError> {
        if req.url.path().starts_with("/slow") {
            while !self.open.load(Ordering::SeqCst) {
                if cancel.is_cancelled() {
                    return Err(FetchError::Cancelled);
                }
                std::thread::sleep(Duration::from_millis(1));
            }
        }
        self.mock.fetch(req, cancel)
    }
}

const W_TTF: &str = "http://example.test/w.ttf";

/// An engine whose worker pool and queue are full of hanging image fetches (14 views of 6 images
/// each: 84 jobs for 16 workers and 64 queue slots; the views are returned, they must live as
/// long as the test needs the pool full), a fetcher for more views of it (`w.ttf` answers at
/// once, with `Access-Control-Allow-Origin: *`) and the gate of the hanging fetches.
fn full_engine() -> (Engine, Arc<SlowPaths>, Arc<MockFetcher>, Vec<View>) {
    let mock = Arc::new(MockFetcher::new());
    for f in 0..14 {
        for i in 0..6 {
            let url = format!("http://example.test/slow{f}-{i}.png");
            mock.respond(&url, 404, &[], b"");
        }
    }
    mock.respond(W_TTF, 200, &[("Access-Control-Allow-Origin", "*")], SERIF);
    let slow = Arc::new(SlowPaths {
        mock: mock.clone(),
        open: AtomicBool::new(false),
    });
    let engine = Engine::new(EngineConfig::default());
    let mut fillers: Vec<View> = (0..14)
        .map(|f| {
            let mut v = view(&engine, Some(slow.clone()), None);
            let imgs: String = (0..6)
                .map(|i| {
                    format!(
                        "<img src=\"http://example.test/slow{f}-{i}.png\" \
                         style=\"display:block;width:2px;height:2px\">"
                    )
                })
                .collect();
            v.load_html(&format!("<body>{imgs}"), u("http://example.test/"));
            v
        })
        .collect();
    // Jobs the queue refused before the workers took theirs are submitted again by the
    // fillers' pumps until the queue is full.
    let fill = Instant::now();
    while fill.elapsed() < Duration::from_millis(400) {
        for v in &mut fillers {
            v.pump(Instant::now());
        }
        std::thread::sleep(Duration::from_millis(5));
    }
    assert_eq!(
        fillers
            .iter()
            .map(View::pending_subresources)
            .sum::<usize>(),
        84
    );
    (engine, slow, mock, fillers)
}

fn requests_for(mock: &MockFetcher, url: &str) -> usize {
    mock.calls()
        .iter()
        .filter(|r| r.url.as_str() == url)
        .count()
}

fn finished(events: &[ViewEvent]) -> usize {
    events
        .iter()
        .filter(|e| matches!(e, ViewEvent::LoadFinished { .. }))
        .count()
}

/// Pumps `v` on the real clock for `ms` milliseconds, keeping its events; every pump asks to
/// be pumped again within the retry delay while something waits for the pool.
fn pump_for(v: &mut View, ms: u64, events: &mut Vec<ViewEvent>) {
    let start = Instant::now();
    while start.elapsed() < Duration::from_millis(ms) {
        let now = Instant::now();
        let status = v.pump(now);
        if v.pending_subresources() > 0 {
            assert!(
                status
                    .next_wakeup
                    .is_some_and(|at| at <= now + Duration::from_millis(100)),
                "{:?}",
                status.next_wakeup
            );
        }
        events.extend(v.drain_events());
        std::thread::sleep(Duration::from_millis(5));
    }
}

/// A one-source `@font-face` whose fetch the engine's full worker queue refuses waits (pending,
/// holding `LoadFinished`, the text on the fallback faces) instead of failing for good, and
/// loads once the pool has room.
#[test]
fn a_page_font_the_full_pool_refuses_loads_once_the_pool_has_room() {
    let (engine, slow, mock, _fillers) = full_engine();
    let mut v = view(&engine, Some(slow.clone()), None);
    v.load_html(
        &page(&face(W_TTF, ""), "Webby, sans-serif", TEXT),
        u("http://example.test/"),
    );
    let mut events = v.drain_events();
    pump_for(&mut v, 500, &mut events);
    assert_eq!(requests_for(&mock, W_TTF), 0);
    assert_eq!(v.pending_subresources(), 1);
    assert_eq!(v.font_stats().pending, 1);
    assert_eq!(v.font_stats().failed, 0);
    assert_eq!(finished(&events), 0);
    assert_eq!(v.render().rgba, reference("sans-serif", TEXT).rgba);
    // The burst ends: the refused source is submitted again and the face arrives.
    slow.open.store(true, Ordering::SeqCst);
    pump_until(&mut v, |v| v.pending_subresources() == 0);
    events.extend(v.drain_events());
    assert_eq!(finished(&events), 1);
    assert_eq!(requests_for(&mock, W_TTF), 1);
    assert_eq!((v.font_stats().loaded, v.font_stats().failed), (1, 0));
    assert_eq!(v.render().rgba, reference("DejaVu Serif", TEXT).rgba);
}

/// A rule's sources that wait for the full pool count as failed loads together once the pump
/// clock (the embedder's, here ahead of real time) passes the document's deadline: the rule
/// moves on to its next `src` entry (here a `data:` one, which loads), and the load finishes.
#[test]
fn a_page_font_moves_to_its_next_source_when_the_pool_stays_full_past_the_deadline() {
    let (engine, slow, mock, _fillers) = full_engine();
    let mut v = view(&engine, Some(slow.clone()), None);
    let css = format!(
        "@font-face{{font-family:Webby;src:url({W_TTF}),url({})}}",
        data_url(SERIF)
    );
    v.load_html(
        &page(&css, "Webby, sans-serif", TEXT),
        u("http://example.test/"),
    );
    let t = Instant::now() + Duration::from_secs(3600);
    let mut events = v.drain_events();
    v.pump(t);
    v.pump(t + Duration::from_secs(9));
    events.extend(v.drain_events());
    assert_eq!(v.pending_subresources(), 1);
    assert_eq!(finished(&events), 0);
    assert_eq!(v.render().rgba, reference("sans-serif", TEXT).rgba);
    v.pump(t + Duration::from_secs(10));
    events.extend(v.drain_events());
    assert_eq!(v.pending_subresources(), 0);
    assert_eq!((v.font_stats().loaded, v.font_stats().failed), (1, 0));
    assert_eq!(finished(&events), 1);
    assert_eq!(v.render().rgba, reference("DejaVu Serif", TEXT).rgba);
    // Later room in the pool does not bring the given-up source back.
    slow.open.store(true, Ordering::SeqCst);
    pump_for(&mut v, 200, &mut events);
    assert_eq!(requests_for(&mock, W_TTF), 0);
}

/// `View::stop` gives up a font source that waits for the full pool: the rule fails and the
/// source is never requested.
#[test]
fn stop_gives_up_a_font_waiting_for_the_full_pool() {
    let (engine, slow, mock, _fillers) = full_engine();
    let mut v = view(&engine, Some(slow.clone()), None);
    v.load_html(
        &page(&face(W_TTF, ""), "Webby, sans-serif", TEXT),
        u("http://example.test/"),
    );
    v.pump(Instant::now());
    v.drain_events();
    assert_eq!(v.pending_subresources(), 1);
    v.stop();
    assert_eq!(v.pending_subresources(), 0);
    assert_eq!(finished(&v.drain_events()), 1);
    slow.open.store(true, Ordering::SeqCst);
    let mut events = Vec::new();
    pump_for(&mut v, 300, &mut events);
    assert_eq!(requests_for(&mock, W_TTF), 0);
    assert_eq!(v.font_stats().failed, 1);
}

/// A page whose 360 x 70 frame (srcdoc) shows the text in `family`, under `face_css`.
fn frame_page(face_css: &str, family: &str) -> String {
    let doc = page(face_css, family, TEXT).replace('"', "&quot;");
    format!(
        "<!DOCTYPE html><style>body{{margin:0;background:#fff}}</style>\
         <iframe srcdoc=\"{doc}\" style='border:0;width:360px;height:70px;display:block'>\
         </iframe>"
    )
}

/// A frame's one-source `@font-face` the full pool refuses waits like the page's (counted in
/// `pending_subresources`, holding `LoadFinished`) and loads once the pool has room.
#[test]
fn a_frames_font_the_full_pool_refuses_loads_once_the_pool_has_room() {
    let base = u("http://example.test/");
    let render = |family: &str| {
        let mut v = plain_view();
        v.load_html(&frame_page("", family), base.clone());
        v.render()
    };
    let (serif, sans) = (render("DejaVu Serif"), render("sans-serif"));
    assert_ne!(serif.rgba, sans.rgba);
    let (engine, slow, mock, _fillers) = full_engine();
    let mut v = view(&engine, Some(slow.clone()), None);
    v.load_html(&frame_page(&face(W_TTF, ""), "Webby, sans-serif"), base);
    let mut events = v.drain_events();
    pump_for(&mut v, 500, &mut events);
    assert_eq!(requests_for(&mock, W_TTF), 0);
    assert_eq!(v.pending_subresources(), 1);
    assert_eq!(finished(&events), 0);
    assert_eq!(v.render().rgba, sans.rgba);
    slow.open.store(true, Ordering::SeqCst);
    pump_until(&mut v, |v| v.pending_subresources() == 0);
    events.extend(v.drain_events());
    assert_eq!(finished(&events), 1);
    assert_eq!(requests_for(&mock, W_TTF), 1);
    assert_eq!(v.render().rgba, serif.rgba);
}

/// A frame with a 100px `H` in the variable `OpszTest` face and `style` on the paragraph.
fn render_opsz(style: &str) -> Vec<u8> {
    render_opsz_face("", style)
}

/// As [`render_opsz`], with `descriptors` appended to the `@font-face` rule.
fn render_opsz_face(descriptors: &str, style: &str) -> Vec<u8> {
    let css = format!(
        "@font-face{{font-family:Opsz;src:url({}){descriptors}}}\
         body{{margin:0;background:#fff}} p{{margin:0;font-family:Opsz;font-size:100px;{style}}}",
        data_url(OPSZ)
    );
    let mut v = plain_view();
    v.load_html(
        &format!("<!DOCTYPE html><style>{css}</style><p>H</p>"),
        u("https://example.test/"),
    );
    assert_eq!(v.font_stats().loaded, 1);
    v.render().rgba
}

#[test]
fn optical_sizing_and_explicit_opsz_change_the_rendered_face() {
    let auto = render_opsz("font-optical-sizing:auto");
    let none = render_opsz("font-optical-sizing:none");
    assert_ne!(auto, none);
    // Explicit opsz values win over optical sizing, in both directions.
    assert_eq!(
        render_opsz("font-optical-sizing:auto;font-variation-settings:'opsz' 72"),
        auto
    );
    assert_eq!(
        render_opsz("font-optical-sizing:auto;font-variation-settings:'opsz' 8"),
        none
    );
    // Without an explicit setting, an `auto` size clamps to the axis range.
    assert_eq!(render_opsz("font-variation-settings:'opsz' 200"), auto);
}

#[test]
fn font_face_variation_descriptor_sets_default_axes() {
    let with_none = "font-optical-sizing:none";
    let axis = |value: &str| format!("{with_none};font-variation-settings:'opsz' {value}");
    let high = render_opsz(&axis("72"));
    let low = render_opsz(&axis("8"));
    assert_ne!(high, low);
    // The descriptor sets the default axis value, unless the element sets it or optical
    // sizing applies.
    let desc = |value: &str| format!(";font-variation-settings:'opsz' {value}");
    assert_eq!(render_opsz_face(&desc("72"), with_none), high);
    assert_eq!(
        render_opsz_face(
            &desc("8"),
            &format!("{with_none};font-variation-settings:'opsz' 72")
        ),
        high
    );
    // With `font-optical-sizing: auto`, the used size at 100px clamps to 72 and overrides the
    // descriptor (CSS Fonts 4 §7.2), as does `font-optical-sizing: auto` alone.
    let auto = render_opsz("font-optical-sizing:auto");
    assert_eq!(
        render_opsz_face(&desc("8"), "font-optical-sizing:auto"),
        auto
    );
    assert_eq!(
        render_opsz_face(
            &desc("8"),
            "font-optical-sizing:auto;font-variation-settings:'opsz' 72"
        ),
        auto
    );
    assert_eq!(
        render_opsz_face(
            &desc("8"),
            "font-optical-sizing:auto;font-variation-settings:'opsz' 8"
        ),
        render_opsz("font-optical-sizing:auto;font-variation-settings:'opsz' 8")
    );
}

#[test]
fn font_face_feature_descriptor_sets_default_features() {
    // DejaVu Sans ligates "fi" by default; the descriptor turns it off for the face.
    let render = |face: &str, style: &str| {
        let css = format!(
            "@font-face{{font-family:Lig;src:url({}){face}}}\
             body{{margin:0;background:#fff}} p{{margin:0;font-family:Lig;font-size:40px;{style}}}",
            data_url(SANS)
        );
        let mut v = plain_view();
        v.load_html(
            &format!("<!DOCTYPE html><style>{css}</style><p>fi</p>"),
            u("https://example.test/"),
        );
        assert_eq!(v.font_stats().loaded, 1);
        v.render().rgba
    };
    let plain = render("", "");
    let off = render(";font-feature-settings:'liga' 0", "");
    assert_ne!(off, plain);
    // The element's property overrides the descriptor.
    assert_eq!(
        render(
            ";font-feature-settings:'liga' 0",
            "font-feature-settings:'liga' 1"
        ),
        plain
    );
    assert_eq!(
        render(
            ";font-feature-settings:'liga' 1",
            "font-feature-settings:'liga' 0"
        ),
        off
    );
    assert_eq!(
        render(
            ";font-feature-settings:'liga' 0",
            "font-variant-ligatures:normal"
        ),
        off
    );
    assert_eq!(
        render(
            ";font-feature-settings:'liga' 0",
            "font-variant-ligatures:common-ligatures"
        ),
        plain
    );
}

#[test]
fn font_face_ranged_feature_descriptor_applies_only_to_its_code_points() {
    let render = |face: &str, style: &str, text: &str| {
        let css = format!(
            "@font-face{{font-family:Ranged;src:url({}){face}}}\
             body{{margin:0;background:#fff}} p{{margin:0;font-family:Ranged;font-size:40px;{style}}}",
            data_url(SANS)
        );
        let mut v = plain_view();
        v.load_html(
            &format!("<!DOCTYPE html><style>{css}</style><p>{text}</p>"),
            u("https://example.test/"),
        );
        assert_eq!(v.font_stats().loaded, 1);
        v.render().rgba
    };
    let plain = render("", "", "fi");
    // `liga` off for `f` only: the range boundary splits "fi", so the ligature is not formed.
    let f_only = render(";font-feature-settings:'liga' 0 102 102", "", "fi");
    assert_ne!(f_only, plain);
    // A range that does not cover "fi" leaves the face's default ligature alone.
    assert_eq!(
        render(";font-feature-settings:'liga' 0 65 90", "", "fi"),
        plain
    );
    // The element's property wins per tag over the ranged descriptor default.
    assert_eq!(
        render(
            ";font-feature-settings:'liga' 0 102 102",
            "font-feature-settings:'liga' 1",
            "fi"
        ),
        plain
    );
    assert_eq!(
        render(
            ";font-feature-settings:'liga' 0 102 102",
            "font-variant-ligatures:normal",
            "fi"
        ),
        f_only
    );
    assert_eq!(
        render(
            ";font-feature-settings:'liga' 0 102 102",
            "font-variant-ligatures:common-ligatures",
            "fi"
        ),
        plain
    );
    // Enabling a discretionary feature only inside its range changes just that text.
    let plain_fist = render("", "", "fist");
    assert_ne!(
        render(";font-feature-settings:'dlig' 1 115 116", "", "fist"),
        plain_fist
    );
    assert_eq!(
        render(";font-feature-settings:'dlig' 1 65 90", "", "fist"),
        plain_fist
    );
}

#[test]
fn font_face_metric_overrides_change_the_rendered_line_box() {
    let render = |overrides: &str| {
        let css = format!(
            "@font-face{{font-family:Over;src:url({});{overrides}}}\
             body{{margin:0;background:#fff}} p{{margin:0;font:20px Over}}\
             div{{height:10px;background:#000}}",
            data_url(SERIF)
        );
        let mut v = plain_view();
        v.load_html(
            &format!("<!DOCTYPE html><style>{css}</style><p>Hg</p><div></div>"),
            u("https://example.test/"),
        );
        assert_eq!(v.font_stats().loaded, 1);
        v.render().rgba
    };
    let natural = render("");
    let overridden = render("ascent-override:100%;descent-override:20%;line-gap-override:25%");
    assert_ne!(natural, overridden);
}

#[test]
fn font_face_size_adjust_scales_glyphs_advances_and_metrics() {
    let render = |face: &str, font_css: &str| {
        let css = format!(
            "{face}body{{margin:0;background:#fff}} p{{margin:0;{font_css}}}\
             div{{height:10px;background:#000}}"
        );
        let mut v = plain_view();
        v.load_html(
            &format!("<!DOCTYPE html><style>{css}</style><p>Hamburgefonstiv</p><div></div>"),
            u("https://example.test/"),
        );
        v.render().rgba
    };
    let face = |extra: &str| {
        format!(
            "@font-face{{font-family:Webby;src:url({});{extra}}}",
            data_url(SERIF)
        )
    };
    // 50% at 28px equals the bundled serif at 14px (outlines, advances and line box).
    let half = render(&face("size-adjust:50%"), "font:28px Webby");
    assert_eq!(half, render("", "font:14px DejaVu Serif"));
    assert_ne!(half, render("", "font:28px DejaVu Serif"));
    // 200% at 14px equals the bundled serif at 28px.
    let double = render(&face("size-adjust:200%"), "font:14px Webby");
    assert_eq!(double, render("", "font:28px DejaVu Serif"));
    assert_ne!(double, render("", "font:14px DejaVu Serif"));
    // Metric overrides multiply the adjusted size.
    let over = render(
        &face("size-adjust:50%;ascent-override:100%;descent-override:20%;line-gap-override:25%"),
        "font:28px Webby",
    );
    assert_ne!(over, half);
    assert_ne!(over, render(&face(""), "font:28px Webby"));
}

/// The paths fetched so far, sorted.
fn fetched(fetcher: &MockFetcher) -> Vec<String> {
    let mut paths: Vec<String> = (fetcher.calls().iter())
        .map(|c| c.url.path().to_string())
        .collect();
    paths.sort();
    paths
}

#[test]
fn only_the_faces_that_the_text_needs_are_fetched() {
    let fetcher = Arc::new(MockFetcher::new());
    let mut css = String::new();
    for (name, more) in [
        ("latin", "unicode-range:U+0-FF"),
        ("cyrillic", "unicode-range:U+400-4FF"),
        ("greek", "unicode-range:U+370-3FF"),
        ("bold", "unicode-range:U+0-FF;font-weight:700"),
        ("italic", "font-style:italic"),
        ("arrows", "unicode-range:U+2190-21FF"),
    ] {
        let url = format!("http://example.test/{name}");
        fetcher.respond(&url, 200, &[], SERIF);
        css.push_str(&face(&url, more));
    }
    let engine = Engine::new(EngineConfig {
        scripting: true,
        ..Default::default()
    });
    let mut v = view(&engine, Some(fetcher.clone()), None);
    let html = "<p id=a>Hamburg</p><p id=b style='display:none'>\u{3b1}</p>\
                <input id=c><i style='font-family:sans-serif'>x</i>";
    v.load_html(&page(&css, "Webby", html), u("http://example.test/"));
    let settle = |v: &mut View, script: &str| {
        assert!(v.evaluate_script(script));
        for _ in 0..3 {
            v.pump(std::time::Instant::now());
        }
        pump_until(v, |v| v.pending_subresources() == 0);
        fetched(&fetcher)
    };
    assert_eq!(settle(&mut v, "document.fonts.size"), ["/latin"]);
    // A text that changes without a restyle, a box that appears, generated content, a weight.
    let text = "document.getElementById('a').firstChild.data='\u{434}\u{430}'";
    assert_eq!(settle(&mut v, text), ["/cyrillic", "/latin"]);
    let shown = "document.getElementById('b').style.display=''";
    assert_eq!(settle(&mut v, shown), ["/cyrillic", "/greek", "/latin"]);
    let bold = "document.getElementById('b').style.fontWeight=700";
    assert_eq!(
        settle(&mut v, bold),
        ["/bold", "/cyrillic", "/greek", "/latin"]
    );
    let more = "document.head.insertAdjacentHTML('beforeend','<style>#a::before{content:\"\u{2192}\"}</style>')";
    let all = settle(&mut v, more);
    assert_eq!(all, ["/arrows", "/bold", "/cyrillic", "/greek", "/latin"]);
    let faces = "[...document.fonts].map(f=>f.weight+' '+f.unicodeRange+' '+f.status).join()";
    assert_eq!(
        v.evaluate_script_string(faces).as_deref(),
        Some(
            "normal U+0-FF loaded,normal U+400-4FF loaded,normal U+370-3FF loaded,\
             700 U+0-FF loaded,normal U+0-10FFFF unloaded,normal U+2190-21FF loaded"
        )
    );
}

/// `ch` is the advance of "0" at the optical size of the text: 600 units at `opsz` 8, 700 at 72.
#[test]
fn ch_follows_the_optical_size() {
    let engine = Engine::new(EngineConfig {
        scripting: true,
        ..Default::default()
    });
    let width = |style: &str| {
        let mut v = view(&engine, None, None);
        let html = format!(
            "<!DOCTYPE html><style>@font-face{{font-family:Opsz;src:url({})}}\
             div{{font-family:Opsz;width:10ch;{style}}}</style><div></div>",
            data_url(OPSZ)
        );
        v.load_html(&html, u("https://example.test/"));
        assert_eq!(v.font_stats().loaded, 1);
        let script = "getComputedStyle(document.querySelector('div')).width";
        let width = v.evaluate_script_string(script).unwrap();
        width.trim_end_matches("px").parse::<f32>().unwrap()
    };
    let close = |a: f32, b: f32| assert!((a - b).abs() < 0.5, "{a} {b}");
    close(width("font-size:8px"), 48.);
    close(width("font-size:40px"), 260.);
    close(width("font-size:100px"), 700.);
    close(width("font-size:100px;font-optical-sizing:none"), 600.);
    close(
        width("font-size:8px;font-variation-settings:'opsz' 72"),
        56.,
    );
}

/// The text of a canvas is set in the page's faces: using one there loads it, as text does.
#[test]
fn canvas_text_uses_and_loads_the_faces_of_the_page() {
    let fetcher = Arc::new(MockFetcher::new());
    let mut css = String::new();
    for (name, family) in [("mono", "Icons"), ("unused", "Unused")] {
        let url = format!("http://example.test/{name}");
        fetcher.respond(&url, 200, &[], MONO);
        css.push_str(&format!(
            "@font-face{{font-family:{family};src:url({url})}}"
        ));
    }
    let engine = Engine::new(EngineConfig {
        scripting: true,
        ..Default::default()
    });
    let mut v = view(&engine, Some(fetcher.clone()), None);
    let html = format!("<!DOCTYPE html><style>{css}</style><p>x</p>");
    v.load_html(&html, u("http://example.test/"));
    assert!(v.evaluate_script(
        "g=document.createElement('canvas').getContext('2d');\
         w=(font,text)=>{g.font=font;return g.measureText(text).width};"
    ));
    let get = |v: &mut View, script: &str| {
        v.evaluate_script_string(&format!("String({script})"))
            .unwrap()
    };
    // The family after the one that is not there yet.
    assert_eq!(
        get(
            &mut v,
            "w('20px Icons, monospace','ii')===w('20px monospace','ii')"
        ),
        "true"
    );
    assert_eq!(
        get(
            &mut v,
            "w('20px Icons, serif','ii')<w('20px monospace','ii')"
        ),
        "true"
    );
    for _ in 0..3 {
        v.pump(std::time::Instant::now());
    }
    pump_until(&mut v, |v| v.pending_subresources() == 0);
    assert_eq!(fetched(&fetcher), ["/mono"]);
    assert_eq!(
        get(
            &mut v,
            "[w('20px Icons, serif','ii')===2*w('20px Icons, serif','M'),\
             w('20px Icons','i')>w('20px serif','i'),g.font,\
             (g.font='no font',g.font='bold  12PX/2 \"A b\",serif',g.font)].join()"
        ),
        "true,true,20px serif,bold 12px \"A b\", serif"
    );
}
