//! Image documents: a navigation whose response is an image renders as a synthetic document with
//! the image centred on a dark page, fit to the window, and a click toggles actual size. Through
//! `View` with a `MockFetcher` (no network); pixels checked on `render()`.

use std::sync::Arc;

use lode_net::MockFetcher;
use lodestone::{
    AllowAll, Cursor, Engine, EngineConfig, Frame, InputEvent, Modifiers, PointerButton, View,
    ViewConfig, ViewEvent, ViewServices,
};

const DARK: [u8; 4] = [14, 14, 14, 255];
const RED: [u8; 4] = [255, 0, 0, 255];
const BLUE: [u8; 4] = [0, 0, 255, 255];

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

fn near(got: [u8; 4], want: [u8; 4]) -> bool {
    got.iter()
        .zip(want)
        .all(|(a, b)| (i32::from(*a) - i32::from(b)).abs() <= 3)
}

fn assert_px(f: &Frame, x: u32, y: u32, want: [u8; 4]) {
    let got = px(f, x, y);
    assert!(near(got, want), "pixel ({x},{y}) is {got:?}, want {want:?}");
}

fn setup(mock: &Arc<MockFetcher>) -> View {
    let engine = Engine::new(EngineConfig::default());
    engine.create_view_with(
        ViewConfig {
            width: 200,
            height: 100,
            scale_factor: 1.0,
        },
        ViewServices {
            delegate: Box::new(AllowAll),
            fetcher: Some(mock.clone()),
            policy: None,
        },
    )
}

fn image(mock: &MockFetcher, url: &str, body: &[u8]) {
    mock.respond(url, 200, &[("Content-Type", "image/png")], body);
}

fn calls_for(mock: &MockFetcher, url: &str) -> usize {
    mock.calls()
        .iter()
        .filter(|c| c.url.as_str() == url)
        .count()
}

fn click(v: &mut View, x: f32, y: f32) {
    let m = Modifiers::default();
    v.send_input(InputEvent::PointerDown {
        x,
        y,
        button: PointerButton::Primary,
        modifiers: m,
    });
    v.send_input(InputEvent::PointerUp {
        x,
        y,
        button: PointerButton::Primary,
        modifiers: m,
    });
}

fn last_cursor(events: &[ViewEvent]) -> Option<Cursor> {
    events.iter().rev().find_map(|e| match e {
        ViewEvent::CursorChanged { cursor } => Some(*cursor),
        _ => None,
    })
}

#[test]
fn a_small_image_is_centred_on_a_dark_page_with_its_size_in_the_title() {
    let mock = Arc::new(MockFetcher::new());
    image(&mock, "http://a.test/pics/My%20Red.png", &png(40, 20, RED));
    let mut v = setup(&mock);
    v.load_url("http://a.test/pics/My%20Red.png");
    let events = v.drain_events();
    assert!(
        events
            .iter()
            .any(|e| matches!(e, ViewEvent::LoadFinished { .. })),
        "{events:?}"
    );
    assert!(events.iter().any(|e| matches!(
        e,
        ViewEvent::TitleChanged { title: Some(t) } if t == "My Red.png (40\u{d7}20)"
    )));
    assert_eq!(v.title().as_deref(), Some("My Red.png (40\u{d7}20)"));
    let f = v.render();
    assert_px(&f, 2, 2, DARK);
    assert_px(&f, 197, 97, DARK);
    assert_px(&f, 100, 50, RED);
    // Natural size (40x20) at the centre: x 80..120, y 40..60.
    assert_px(&f, 82, 42, RED);
    assert_px(&f, 78, 50, DARK);
    assert_px(&f, 122, 50, DARK);
    assert_px(&f, 100, 38, DARK);
    // Not scaled up, nothing to scroll.
    assert!(v.document_height() <= 100.0);
    // No second request for the image.
    assert_eq!(mock.calls().len(), 1);
}

#[test]
fn a_large_image_fits_and_a_click_toggles_actual_size() {
    let mock = Arc::new(MockFetcher::new());
    image(&mock, "http://a.test/big.png", &png(400, 300, BLUE));
    let mut v = setup(&mock);
    v.load_url("http://a.test/big.png");
    assert_eq!(v.title().as_deref(), Some("big.png (400\u{d7}300)"));
    v.drain_events();
    // Fit: scaled down to the 100 px height (133 px wide), centred, the page does not scroll.
    let f = v.render();
    assert_px(&f, 100, 50, BLUE);
    assert_px(&f, 40, 50, BLUE);
    assert_px(&f, 160, 50, BLUE);
    assert_px(&f, 20, 50, DARK);
    assert_px(&f, 180, 50, DARK);
    assert!(v.document_height() <= 100.0, "{}", v.document_height());
    // The cursor invites zooming in.
    v.send_input(InputEvent::PointerMove { x: 100.0, y: 50.0 });
    assert_eq!(last_cursor(&v.drain_events()), Some(Cursor::ZoomIn));
    // A click shows the actual size: the document scrolls, the image starts at the left.
    click(&mut v, 100.0, 50.0);
    // The rendering update runs on `render()`.
    let f = v.render();
    assert!(v.document_height() >= 299.0, "{}", v.document_height());
    assert_px(&f, 5, 50, BLUE);
    assert_px(&f, 195, 50, BLUE);
    v.send_input(InputEvent::PointerMove { x: 101.0, y: 50.0 });
    assert_eq!(last_cursor(&v.drain_events()), Some(Cursor::ZoomOut));
    // A second click fits again.
    click(&mut v, 100.0, 50.0);
    let f = v.render();
    assert!(v.document_height() <= 100.0);
    assert_px(&f, 20, 50, DARK);
    // Still one request.
    assert_eq!(mock.calls().len(), 1);
}

#[test]
fn a_click_beside_the_image_does_nothing_and_a_small_image_has_no_zoom_cursor() {
    let mock = Arc::new(MockFetcher::new());
    image(&mock, "http://a.test/big.png", &png(400, 300, BLUE));
    image(&mock, "http://a.test/small.png", &png(40, 20, RED));
    let mut v = setup(&mock);
    v.load_url("http://a.test/big.png");
    click(&mut v, 5.0, 50.0);
    v.render();
    assert!(v.document_height() <= 100.0);
    v.load_url("http://a.test/small.png");
    v.drain_events();
    v.send_input(InputEvent::PointerMove { x: 100.0, y: 50.0 });
    // No zoom cursor (the default one is not reported as a change).
    assert!(!matches!(
        last_cursor(&v.drain_events()),
        Some(Cursor::ZoomIn | Cursor::ZoomOut)
    ));
    click(&mut v, 100.0, 50.0);
    assert_px(&v.render(), 100, 50, RED);
    assert!(v.document_height() <= 100.0);
}

#[test]
fn a_corrupt_image_shows_the_fallback_and_is_not_fetched_again() {
    let mock = Arc::new(MockFetcher::new());
    image(
        &mock,
        "http://a.test/bad.png",
        b"\x89PNG\r\n\x1a\nnot really",
    );
    let mut v = setup(&mock);
    v.load_url("http://a.test/bad.png");
    assert_eq!(v.title().as_deref(), Some("bad.png"));
    let f = v.render();
    assert_px(&f, 198, 98, DARK);
    assert_eq!(mock.calls().len(), 1);
    let stats = v.image_stats();
    assert_eq!((stats.decoded, stats.failed, stats.pending), (0, 1, 0));
}

#[test]
fn hostile_names_and_urls_cannot_inject_markup() {
    let mock = Arc::new(MockFetcher::new());
    let url = "http://a.test/%3Cscript%3Ealert(1)%3C%2Fscript%3E%22%3E%3Cb%3E.png?q=%22%3E%3Cscript%3Ex&a=b";
    image(&mock, url, &png(4, 4, RED));
    let mut v = setup(&mock);
    v.load_url(url);
    assert_eq!(
        v.title().as_deref(),
        Some("<script>alert(1)</script>\"><b>.png (4\u{d7}4)")
    );
    let src = v.html_source().unwrap();
    assert!(!src.contains("<script"), "{src}");
    assert!(!src.contains("<b>"), "{src}");
    assert!(src.contains("&lt;script&gt;alert(1)&lt;/script&gt;&quot;&gt;&lt;b&gt;.png"));
    assert_eq!(src.matches("<img ").count(), 1);
    assert_eq!(mock.calls().len(), 1);
}

#[test]
fn svg_and_other_types_are_downloads_not_image_documents() {
    let mock = Arc::new(MockFetcher::new());
    mock.respond(
        "http://a.test/i.svg",
        200,
        &[("Content-Type", "image/svg+xml")],
        b"<svg xmlns='http://www.w3.org/2000/svg'/>",
    );
    mock.respond(
        "http://a.test/i.tiff",
        200,
        &[("Content-Type", "image/tiff")],
        b"II*....",
    );
    let mut v = setup(&mock);
    for (url, mime) in [
        ("http://a.test/i.svg", "image/svg+xml"),
        ("http://a.test/i.tiff", "image/tiff"),
    ] {
        v.load_url(url);
        let events = v.drain_events();
        assert!(
            events.iter().any(|e| matches!(
                e,
                ViewEvent::DownloadRequested { mime: Some(m), .. } if m == mime
            )),
            "{url}: {events:?}"
        );
    }
}

#[test]
fn a_sniffed_image_without_a_content_type_is_a_document() {
    let mock = Arc::new(MockFetcher::new());
    mock.respond("http://a.test/p", 200, &[], &png(8, 8, RED));
    let mut v = setup(&mock);
    v.load_url("http://a.test/p");
    assert_eq!(v.title().as_deref(), Some("p (8\u{d7}8)"));
    assert_px(&v.render(), 100, 50, RED);
}

#[test]
fn history_and_reload_work_for_image_documents() {
    let mock = Arc::new(MockFetcher::new());
    mock.respond(
        "http://a.test/page",
        200,
        &[("Content-Type", "text/html")],
        b"<title>Page</title><p>hi",
    );
    image(&mock, "http://a.test/a.png", &png(30, 30, RED));
    let mut v = setup(&mock);
    v.load_url("http://a.test/page");
    v.load_url("http://a.test/a.png");
    assert_eq!(v.title().as_deref(), Some("a.png (30\u{d7}30)"));
    assert!(v.go_back().is_some());
    assert_eq!(v.title().as_deref(), Some("Page"));
    assert!(v.go_forward().is_some());
    assert_eq!(v.title().as_deref(), Some("a.png (30\u{d7}30)"));
    assert_px(&v.render(), 100, 50, RED);
    let before = calls_for(&mock, "http://a.test/a.png");
    assert!(v.reload().is_some());
    assert_eq!(v.title().as_deref(), Some("a.png (30\u{d7}30)"));
    assert_px(&v.render(), 100, 50, RED);
    // A reload is one fetch; the image itself adds none.
    assert_eq!(calls_for(&mock, "http://a.test/a.png"), before + 1);
}

#[test]
fn bmp_sniffing_and_declared_type_render_the_same_document() {
    let mut b = vec![0; 54];
    b[..2].copy_from_slice(b"BM");
    b[2] = 102;
    b[10] = 54;
    b[14] = 40;
    b[18] = 4;
    b[22] = 4;
    b[26] = 1;
    b[28] = 24;
    b.extend([0, 0, 255].repeat(16));
    let mock = Arc::new(MockFetcher::new());
    mock.respond("http://a.test/p", 200, &[], &b);
    mock.respond("http://a.test/q", 200, &[("Content-Type", "image/bmp")], &b);
    let mut v = setup(&mock);
    for name in ["p", "q"] {
        v.load_url(&format!("http://a.test/{name}"));
        assert_eq!(v.title().unwrap(), format!("{name} (4×4)"));
        assert_px(&v.render(), 100, 50, RED);
    }
    assert_eq!(mock.calls().len(), 2);
}
