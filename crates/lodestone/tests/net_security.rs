//! M3.12 security review: the invariants of `docs/SECURITY_MODEL.md` for subresources
//! (images, stylesheets, web fonts) as seen from the engine, through a `MockFetcher` and local
//! files only. Each test names the invariant. Document-level behaviour is in `redirects.rs` and
//! `network_nav.rs`, the policy tables in `crates/lode-net/tests`.

use std::io::Read;
use std::sync::Arc;
use std::time::{Duration, Instant};

use lode_net::MockFetcher;
use lodestone::{
    AllowAll, CancelToken, Engine, EngineConfig, FetchError, FetchRequest, FetchResponse, Fetcher,
    Frame, Url, View, ViewConfig, ViewServices,
};

const SERIF: &[u8] = include_bytes!("../../lode-text/fonts/DejaVuSerif.ttf");
const WHITE: [u8; 4] = [255, 255, 255, 255];
const GREEN: [u8; 4] = [0, 128, 0, 255];
const RED: [u8; 4] = [255, 0, 0, 255];

fn u(s: &str) -> Url {
    Url::parse(s).unwrap()
}

fn png(c: [u8; 4]) -> Vec<u8> {
    let mut out = Vec::new();
    {
        let mut enc = png::Encoder::new(&mut out, 2, 2);
        enc.set_color(png::ColorType::Rgba);
        enc.set_depth(png::BitDepth::Eight);
        let mut writer = enc.write_header().unwrap();
        let data: Vec<u8> = (0..4).flat_map(|_| c).collect();
        writer.write_image_data(&data).unwrap();
    }
    out
}

fn px(f: &Frame) -> [u8; 4] {
    [f.rgba[12], f.rgba[13], f.rgba[14], f.rgba[15]]
}

fn view(allow_file: bool, fetcher: Option<Arc<dyn Fetcher>>) -> View {
    let engine = Engine::new(EngineConfig {
        allow_file_urls: allow_file,
        ..EngineConfig::default()
    });
    engine.create_view_with(
        ViewConfig {
            width: 100,
            height: 60,
            scale_factor: 1.0,
        },
        ViewServices {
            delegate: Box::new(AllowAll),
            fetcher,
            policy: None,
        },
    )
}

fn settle(v: &mut View) {
    let end = Instant::now() + Duration::from_secs(20);
    while v.pending_subresources() > 0 {
        assert!(Instant::now() < end, "timed out");
        v.pump(Instant::now());
        std::thread::sleep(Duration::from_millis(2));
    }
}

fn img_page(src: &str) -> String {
    format!(
        "<!DOCTYPE html><body style=\"margin:0\">\
         <img src=\"{src}\" width=10 height=10 style=\"display:block\">"
    )
}

fn sheet_page(href: &str) -> String {
    format!(
        "<!DOCTYPE html><link rel=stylesheet href=\"{href}\">\
         <body style=\"margin:0\"><div style=\"height:20px\" class=a>x</div>"
    )
}

fn font_page(src: &str) -> String {
    format!(
        "<!DOCTYPE html><style>@font-face{{font-family:Webby;src:url({src})}}\
         p{{font:20px Webby}}</style><p>Hello"
    )
}

fn temp_dir(name: &str) -> std::path::PathBuf {
    let dir = std::env::temp_dir().join(format!("lodestone-secrev-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

fn requested(f: &MockFetcher) -> Vec<String> {
    f.calls().iter().map(|c| c.url.to_string()).collect()
}

// ---- Invariant: `file:` is reachable only from `file:` documents (and the embedder). ----

#[test]
fn web_documents_never_read_local_files_for_images_sheets_or_fonts() {
    let dir = temp_dir("file");
    std::fs::write(dir.join("i.png"), png(RED)).unwrap();
    std::fs::write(dir.join("s.css"), b".a{background:green}").unwrap();
    std::fs::write(dir.join("f.ttf"), SERIF).unwrap();
    let file = |n: &str| Url::from_file_path(dir.join(n)).unwrap().to_string();

    for base in ["https://example.test/", "http://example.test/"] {
        let mut v = view(true, None);
        v.load_html(&img_page(&file("i.png")), u(base));
        settle(&mut v);
        assert_eq!(v.image_stats().decoded, 0, "image from {base}");
        assert_eq!(px(&v.render()), WHITE);

        let mut v = view(true, None);
        v.load_html(&sheet_page(&file("s.css")), u(base));
        assert_eq!(v.stylesheet_stats().applied, 0, "sheet from {base}");
        assert_eq!(px(&v.render()), WHITE);

        let mut v = view(true, None);
        v.load_html(&font_page(&file("f.ttf")), u(base));
        settle(&mut v);
        assert_eq!(v.font_stats().loaded, 0, "font from {base}");
    }

    // The control: the same page as a `file:` document with file access does load them.
    let mut v = view(true, None);
    v.load_html(&img_page("i.png"), u(&file("page.html")));
    settle(&mut v);
    assert_eq!(v.image_stats().decoded, 1);
    // And without `allow_file_urls` not even a `file:` document does.
    let mut v = view(false, None);
    v.load_html(&img_page("i.png"), u(&file("page.html")));
    settle(&mut v);
    assert_eq!(v.image_stats().decoded, 0);
    let _ = std::fs::remove_dir_all(&dir);
}

// ---- Invariant: a redirect never changes scheme to a forbidden one, and is not requested. ----

#[test]
fn subresource_redirects_to_forbidden_schemes_are_refused_unrequested() {
    let dir = temp_dir("redir");
    std::fs::write(dir.join("i.png"), png(RED)).unwrap();
    let file = Url::from_file_path(dir.join("i.png")).unwrap().to_string();
    let targets = [
        file.as_str(),
        "data:image/png;base64,AAAA",
        "javascript:alert(1)",
        "ftp://example.test/x",
        "http://example.test:25/x",
    ];
    for target in targets {
        let fetcher = Arc::new(MockFetcher::new());
        for (path, ct) in [("i", "image/png"), ("s", "text/css"), ("f", "font/ttf")] {
            fetcher.respond(
                &format!("http://example.test/{path}"),
                302,
                &[("Location", target), ("Content-Type", ct)],
                b"",
            );
        }
        // Both pages are plain `http`, so mixed content is not what stops these.
        let mut v = view(true, Some(fetcher.clone()));
        v.load_html(
            &img_page("http://example.test/i"),
            u("http://example.test/"),
        );
        settle(&mut v);
        assert_eq!(v.image_stats().decoded, 0, "{target}");
        v.load_html(
            &sheet_page("http://example.test/s"),
            u("http://example.test/"),
        );
        settle(&mut v);
        assert_eq!(px(&v.render()), WHITE, "{target}");
        v.load_html(
            &font_page("http://example.test/f"),
            u("http://example.test/"),
        );
        settle(&mut v);
        assert_eq!(v.font_stats().loaded, 0, "{target}");
        // Only the three first requests were made: the target was never requested.
        assert_eq!(
            requested(&fetcher),
            vec![
                "http://example.test/i",
                "http://example.test/s",
                "http://example.test/f"
            ],
            "{target}"
        );
    }
    let _ = std::fs::remove_dir_all(&dir);
}

// ---- Invariant: mixed content (stylesheets and fonts blocked, images upgraded, also via redirect). ----

#[test]
fn a_redirect_to_http_on_an_https_page_is_blocked_or_upgraded() {
    let fetcher = Arc::new(MockFetcher::new());
    fetcher.respond(
        "https://example.test/s",
        302,
        &[("Location", "http://other.test/s.css")],
        b"",
    );
    fetcher.respond(
        "http://other.test/s.css",
        200,
        &[("Content-Type", "text/css")],
        b".a{background:green}",
    );
    fetcher.respond(
        "https://example.test/f",
        302,
        &[("Location", "http://other.test/f.ttf")],
        b"",
    );
    fetcher.respond("http://other.test/f.ttf", 200, &[], SERIF);
    fetcher.respond(
        "https://example.test/i",
        302,
        &[("Location", "http://other.test/i.png")],
        b"",
    );
    fetcher.respond("http://other.test/i.png", 200, &[], &png(RED));
    fetcher.respond("https://other.test/i.png", 200, &[], &png(GREEN));
    let mut v = view(false, Some(fetcher.clone()));
    v.load_html(
        &sheet_page("https://example.test/s"),
        u("https://example.test/"),
    );
    settle(&mut v);
    assert_eq!(px(&v.render()), WHITE, "sheet");
    v.load_html(
        &font_page("https://example.test/f"),
        u("https://example.test/"),
    );
    settle(&mut v);
    assert_eq!(v.font_stats().loaded, 0, "font");
    // The image is upgraded: the `https` URL answers, the `http` one is never requested.
    v.load_html(
        &img_page("https://example.test/i"),
        u("https://example.test/"),
    );
    settle(&mut v);
    assert_eq!(v.image_stats().decoded, 1);
    let seen = requested(&fetcher);
    assert!(!seen.iter().any(|s| s.starts_with("http://")), "{seen:?}");
    assert!(seen.contains(&"https://other.test/i.png".to_string()));
}

// ---- Invariant: size caps on every response type, from the network. ----

#[test]
fn network_bodies_over_the_caps_fail_for_sheets_and_fonts() {
    let fetcher = Arc::new(MockFetcher::new());
    let mut big_css = b".a{background:red}".to_vec();
    big_css.resize(4 * 1024 * 1024 + 1, b' ');
    fetcher.respond(
        "http://example.test/big.css",
        200,
        &[("Content-Type", "text/css")],
        &big_css,
    );
    let mut ok_css = b".a{background:green}".to_vec();
    ok_css.resize(4 * 1024 * 1024, b' ');
    fetcher.respond(
        "http://example.test/ok.css",
        200,
        &[("Content-Type", "text/css")],
        &ok_css,
    );
    // A lying small Content-Length does not let more through: the body is counted.
    fetcher.respond(
        "http://example.test/lie.css",
        200,
        &[("Content-Type", "text/css"), ("Content-Length", "10")],
        &big_css,
    );
    let mut font = SERIF.to_vec();
    font.resize(16 * 1024 * 1024 + 1, 0);
    fetcher.respond("http://example.test/big.ttf", 200, &[], &font);
    let mut v = view(false, Some(fetcher.clone()));
    for name in ["big", "lie"] {
        v.load_html(
            &sheet_page(&format!("http://example.test/{name}.css")),
            u("http://example.test/"),
        );
        settle(&mut v);
        assert_eq!(px(&v.render()), WHITE, "{name}");
        assert_eq!(v.stylesheet_stats().failed, 1, "{name}");
    }
    v.load_html(
        &sheet_page("http://example.test/ok.css"),
        u("http://example.test/"),
    );
    settle(&mut v);
    assert_eq!(px(&v.render()), GREEN, "a sheet exactly at the cap loads");
    v.load_html(
        &font_page("http://example.test/big.ttf"),
        u("http://example.test/"),
    );
    settle(&mut v);
    assert_eq!((v.font_stats().loaded, v.font_stats().failed), (0, 1));
}

// ---- Invariant: `nosniff` (sheets need text/css, images the matching image type). ----

#[test]
fn nosniff_applies_to_stylesheets_and_images() {
    let fetcher = Arc::new(MockFetcher::new());
    let css = b".a{background:green}";
    let nosniff = ("X-Content-Type-Options", "nosniff");
    fetcher.respond("http://example.test/none.css", 200, &[nosniff], css);
    fetcher.respond(
        "http://example.test/plain.css",
        200,
        &[nosniff, ("Content-Type", "text/plain")],
        css,
    );
    fetcher.respond(
        "http://example.test/ok.css",
        200,
        &[nosniff, ("Content-Type", "text/css; charset=utf-8")],
        css,
    );
    fetcher.respond("http://example.test/free.css", 200, &[], css);
    fetcher.respond(
        "http://example.test/nbsp.css",
        200,
        &[("Content-Type", "\u{a0}text/css")],
        css,
    );
    let mut v = view(false, Some(fetcher.clone()));
    for (name, want) in [
        ("none", WHITE),
        ("plain", WHITE),
        ("nbsp", WHITE),
        ("ok", GREEN),
        ("free", GREEN),
    ] {
        v.load_html(
            &sheet_page(&format!("http://example.test/{name}.css")),
            u("http://example.test/"),
        );
        settle(&mut v);
        assert_eq!(px(&v.render()), want, "{name}.css");
    }

    let png = png(RED);
    fetcher.respond("http://example.test/none.png", 200, &[nosniff], &png);
    fetcher.respond(
        "http://example.test/html.png",
        200,
        &[nosniff, ("Content-Type", "text/html")],
        &png,
    );
    fetcher.respond(
        "http://example.test/ok.png",
        200,
        &[nosniff, ("Content-Type", "image/png")],
        &png,
    );
    fetcher.respond(
        "http://example.test/mislabelled.png",
        200,
        &[("Content-Type", "text/html")],
        &png,
    );
    for (name, decoded) in [
        ("none", 0),
        ("html", 0),
        ("ok", 1),
        ("mislabelled", 1), // without nosniff the signature decides, as in browsers
    ] {
        v.load_html(
            &img_page(&format!("http://example.test/{name}.png")),
            u("http://example.test/"),
        );
        settle(&mut v);
        assert_eq!(v.image_stats().decoded, decoded, "{name}.png");
    }
}

// ---- Trust in the embedder's `Fetcher`: a misbehaving result is a failure, not a crash. ----

/// A fetcher whose body reader breaks the `Read` contract, one that panics, and one with an
/// absurd `Content-Length`.
struct Hostile;

struct Liar;

impl Read for Liar {
    fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        Ok(buf.len() + 7)
    }
}

impl Fetcher for Hostile {
    fn fetch(&self, req: &FetchRequest, _: &CancelToken) -> Result<FetchResponse, FetchError> {
        match req.url.path() {
            "/liar" => Ok(FetchResponse::new(200, Vec::new(), Box::new(Liar))),
            "/panic" => panic!("fetcher bug"),
            _ => Ok(FetchResponse::new(
                200,
                vec![("Content-Length".into(), "99999999999999999999999".into())],
                Box::new(std::io::Cursor::new(png(RED))),
            )),
        }
    }
}

#[test]
fn a_misbehaving_fetcher_fails_the_resource_not_the_page() {
    let mut v = view(false, Some(Arc::new(Hostile)));
    for name in ["liar", "panic"] {
        v.load_html(
            &img_page(&format!("http://example.test/{name}")),
            u("http://example.test/"),
        );
        settle(&mut v);
        assert_eq!(v.image_stats().decoded, 0, "{name}");
        assert_eq!(px(&v.render()), WHITE, "{name}");
    }
    // An unparsable Content-Length is ignored; the body is still read under the limit.
    v.load_html(
        &img_page("http://example.test/ok.png"),
        u("http://example.test/"),
    );
    settle(&mut v);
    assert_eq!(v.image_stats().decoded, 1);
}

// ---- Invariant: a web page cannot navigate the view to `file:` (link click, M3.9). ----

fn click_first_link(v: &mut View) {
    use lodestone::{InputEvent, Modifiers, PointerButton};
    let m = Modifiers::default();
    for event in [
        InputEvent::PointerDown {
            x: 5.0,
            y: 5.0,
            button: PointerButton::Primary,
            modifiers: m,
        },
        InputEvent::PointerUp {
            x: 5.0,
            y: 5.0,
            button: PointerButton::Primary,
            modifiers: m,
        },
    ] {
        v.send_input(event);
    }
}

#[test]
fn a_web_page_link_cannot_navigate_to_a_local_file() {
    use lodestone::{LoadError, ViewEvent};
    let dir = temp_dir("link");
    std::fs::write(dir.join("t.html"), "<title>local</title><p>secret").unwrap();
    let target = Url::from_file_path(dir.join("t.html")).unwrap().to_string();
    let html = format!(
        "<!DOCTYPE html><style>body{{margin:0}}a{{display:block;height:40px}}</style>\
         <a href=\"{target}\">go</a>"
    );
    // File access is on, so only the URL policy stands in the way.
    for base in ["https://example.test/", "http://example.test/"] {
        let mut v = view(true, None);
        v.load_html(&html, u(base));
        v.drain_events();
        click_first_link(&mut v);
        assert_eq!(v.url().unwrap().as_str(), base, "stayed on the page");
        assert!(
            v.drain_events().iter().any(|e| matches!(
                e,
                ViewEvent::LoadFailed {
                    error: LoadError::Blocked(_),
                    ..
                }
            )),
            "{base}: blocked"
        );
    }
    // The same link in a `file:` document works (file access on).
    let mut v = view(true, None);
    let doc = Url::from_file_path(dir.join("p.html")).unwrap();
    v.load_html(&html, doc);
    v.drain_events();
    click_first_link(&mut v);
    assert_eq!(v.url().unwrap().as_str(), target);
    let _ = std::fs::remove_dir_all(&dir);
}
