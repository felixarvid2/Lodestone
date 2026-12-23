//! Downloads (backlog part 14): `Content-Disposition: attachment`, types the engine cannot
//! render and `<a download>` links turn into `ViewEvent::DownloadRequested` and leave the page,
//! the history and the scroll position alone. Uses `MockFetcher`; no sockets.

use std::sync::Arc;

use lode_net::MockFetcher;
use lodestone::{
    AllowAll, Engine, EngineConfig, InputEvent, Key, Modifiers, PointerButton, Url, View,
    ViewConfig, ViewEvent, ViewServices,
};

fn setup(mock: &Arc<MockFetcher>) -> View {
    let engine = Engine::new(EngineConfig::default());
    engine.create_view_with(
        ViewConfig {
            width: 300,
            height: 200,
            scale_factor: 1.0,
        },
        ViewServices {
            delegate: Box::new(AllowAll),
            fetcher: Some(mock.clone()),
            policy: None,
        },
    )
}

fn html(mock: &MockFetcher, url: &str, body: &str) {
    mock.respond(url, 200, &[("Content-Type", "text/html")], body.as_bytes());
}

#[derive(Debug, PartialEq)]
struct Dl {
    url: String,
    name: String,
    mime: Option<String>,
}

fn downloads(events: &[ViewEvent]) -> Vec<Dl> {
    events
        .iter()
        .filter_map(|e| match e {
            ViewEvent::DownloadRequested {
                url,
                suggested_filename,
                mime,
                ..
            } => Some(Dl {
                url: url.to_string(),
                name: suggested_filename.clone(),
                mime: mime.clone(),
            }),
            _ => None,
        })
        .collect()
}

/// No commit, no failure: the navigation only ended.
fn assert_ended_cleanly(events: &[ViewEvent]) {
    assert!(
        !events.iter().any(|e| matches!(
            e,
            ViewEvent::LoadFailed { .. }
                | ViewEvent::UrlChanged { .. }
                | ViewEvent::TitleChanged { .. }
        )),
        "{events:?}"
    );
    let n = events
        .iter()
        .filter(|e| matches!(e, ViewEvent::LoadFinished { .. }))
        .count();
    assert_eq!(n, 1, "{events:?}");
    // The download comes before the end of the navigation.
    let d = events
        .iter()
        .position(|e| matches!(e, ViewEvent::DownloadRequested { .. }))
        .unwrap();
    let f = events
        .iter()
        .position(|e| matches!(e, ViewEvent::LoadFinished { .. }))
        .unwrap();
    assert!(d < f);
}

fn click_link(v: &mut View, id: &str) {
    let mut p = None;
    'outer: for y in 0..200 {
        for x in 0..300 {
            if v.hit_test(x as f32, y as f32).and_then(|r| r.id).as_deref() == Some(id) {
                p = Some((x as f32, y as f32));
                break 'outer;
            }
        }
    }
    let (x, y) = p.unwrap_or_else(|| panic!("no hit on #{id}"));
    let modifiers = Modifiers::default();
    let button = PointerButton::Primary;
    v.send_input(InputEvent::PointerDown {
        x,
        y,
        button,
        modifiers,
    });
    v.send_input(InputEvent::PointerUp {
        x,
        y,
        button,
        modifiers,
    });
}

const PAGE: &str = "<!DOCTYPE html><title>Home</title><style>body{margin:0}a{display:block;height:20px}</style>\
    <a id=same href=\"/files/report.pdf\" download>same</a>\
    <a id=named href=\"/files/blob\" download=\"my report.txt\">named</a>\
    <a id=cross href=\"http://other.test/x.zip\" download=\"x.zip\">cross</a>\
    <a id=data href=\"data:text/plain;base64,aGVsbG8=\" download=\"hi.txt\">data</a>\
    <a id=datanoname href=\"data:application/zip,PK\" download>data2</a>\
    <a id=plain href=\"/other\">plain</a>";

fn home(mock: &Arc<MockFetcher>) -> View {
    html(mock, "http://a.test/home", PAGE);
    html(mock, "http://other.test/x.zip", "<title>Cross</title>");
    html(mock, "http://a.test/other", "<title>Other</title>");
    mock.respond(
        "http://a.test/files/report.pdf",
        200,
        &[("Content-Type", "application/pdf")],
        b"%PDF",
    );
    mock.respond(
        "http://a.test/files/blob",
        200,
        &[("Content-Type", "text/html")],
        b"<title>Not shown</title>",
    );
    let mut v = setup(mock);
    v.load_url("http://a.test/home");
    assert_eq!(v.title().as_deref(), Some("Home"));
    v.drain_events();
    v
}

#[test]
fn attachment_on_html_is_a_download_and_keeps_the_page() {
    let mock = Arc::new(MockFetcher::new());
    let mut v = home(&mock);
    mock.respond(
        "http://a.test/dl",
        200,
        &[
            ("Content-Type", "text/html"),
            (
                "Content-Disposition",
                "ATTACHMENT; filename=\"saved page.html\"",
            ),
        ],
        b"<title>Downloaded</title>",
    );
    v.load_url("http://a.test/dl");
    let events = v.drain_events();
    assert_eq!(
        downloads(&events),
        vec![Dl {
            url: "http://a.test/dl".into(),
            name: "saved page.html".into(),
            mime: Some("text/html".into()),
        }]
    );
    assert_ended_cleanly(&events);
    assert!(matches!(events[0], ViewEvent::NavigationStarted { .. }));
    assert_eq!(v.title().as_deref(), Some("Home"));
    assert_eq!(v.url().map(Url::as_str), Some("http://a.test/home"));
}

#[test]
fn inline_with_a_filename_still_renders() {
    let mock = Arc::new(MockFetcher::new());
    let mut v = home(&mock);
    mock.respond(
        "http://a.test/inl",
        200,
        &[
            ("Content-Type", "text/html"),
            ("Content-Disposition", "inline; filename=\"x.html\""),
        ],
        b"<title>Inline</title>",
    );
    v.load_url("http://a.test/inl");
    let events = v.drain_events();
    assert!(downloads(&events).is_empty());
    assert_eq!(v.title().as_deref(), Some("Inline"));
}

#[test]
fn unrenderable_type_is_a_download_named_from_the_url() {
    let mock = Arc::new(MockFetcher::new());
    let mut v = home(&mock);
    mock.respond(
        "http://a.test/pack/archive%20one.zip?token=1",
        200,
        &[("Content-Type", "application/zip; charset=binary")],
        b"PK\x03\x04",
    );
    v.load_url("http://a.test/pack/archive%20one.zip?token=1");
    let events = v.drain_events();
    assert_eq!(
        downloads(&events),
        vec![Dl {
            url: "http://a.test/pack/archive%20one.zip?token=1".into(),
            name: "archive one.zip".into(),
            mime: Some("application/zip".into()),
        }]
    );
    assert_ended_cleanly(&events);
    assert_eq!(v.title().as_deref(), Some("Home"));
}

#[test]
fn a_sniffed_binary_without_a_type_is_a_download() {
    let mock = Arc::new(MockFetcher::new());
    let mut v = home(&mock);
    mock.respond("http://a.test/bin", 200, &[], b"\x00\x01\x02binary");
    v.load_url("http://a.test/bin");
    let events = v.drain_events();
    assert_eq!(downloads(&events)[0].name, "bin");
    assert_ended_cleanly(&events);
}

#[test]
fn header_filename_beats_the_hint_which_beats_the_url() {
    let mock = Arc::new(MockFetcher::new());
    let mut v = home(&mock);
    // filename* over filename, both over the URL.
    mock.respond(
        "http://a.test/f/one",
        200,
        &[
            ("Content-Type", "application/octet-stream"),
            (
                "Content-Disposition",
                "attachment; filename=\"plain.bin\"; filename*=UTF-8''na%C3%AFve%20file.bin",
            ),
        ],
        b"x",
    );
    v.load_url("http://a.test/f/one");
    assert_eq!(downloads(&v.drain_events())[0].name, "naïve file.bin");
    // A same-origin `<a download=hint>` whose response has a header name: the header wins.
    mock.respond(
        "http://a.test/files/blob",
        200,
        &[
            ("Content-Type", "text/html"),
            (
                "Content-Disposition",
                "attachment; filename=\"from-header.txt\"",
            ),
        ],
        b"x",
    );
    click_link(&mut v, "named");
    assert_eq!(downloads(&v.drain_events())[0].name, "from-header.txt");
}

#[test]
fn hostile_header_names_are_sanitised() {
    let mock = Arc::new(MockFetcher::new());
    let mut v = home(&mock);
    mock.respond(
        "http://a.test/evil",
        200,
        &[
            ("Content-Type", "application/octet-stream"),
            (
                "Content-Disposition",
                "attachment; filename=\"../../.ssh/authorized\u{202E}_keys\"",
            ),
        ],
        b"x",
    );
    v.load_url("http://a.test/evil");
    assert_eq!(downloads(&v.drain_events())[0].name, "authorized_keys");
}

#[test]
fn same_origin_download_link_downloads_with_the_hint_or_the_url_name() {
    let mock = Arc::new(MockFetcher::new());
    let mut v = home(&mock);
    click_link(&mut v, "same");
    let events = v.drain_events();
    assert_eq!(
        downloads(&events),
        vec![Dl {
            url: "http://a.test/files/report.pdf".into(),
            name: "report.pdf".into(),
            mime: Some("application/pdf".into()),
        }]
    );
    assert_ended_cleanly(&events);
    // A renderable response (text/html) is still a download because of the attribute, and the
    // hint is the name when the response has no header name.
    click_link(&mut v, "named");
    let events = v.drain_events();
    assert_eq!(downloads(&events)[0].name, "my report.txt");
    assert_eq!(downloads(&events)[0].mime.as_deref(), Some("text/html"));
    assert_ended_cleanly(&events);
    assert_eq!(v.title().as_deref(), Some("Home"));
}

#[test]
fn keyboard_activation_downloads_too() {
    let mock = Arc::new(MockFetcher::new());
    let mut v = home(&mock);
    for key in [Key::Tab, Key::Enter] {
        for pressed in [true, false] {
            v.send_input(InputEvent::Key {
                key,
                modifiers: Modifiers::default(),
                pressed,
            });
        }
    }
    let events = v.drain_events();
    assert_eq!(downloads(&events)[0].name, "report.pdf");
    assert_ended_cleanly(&events);
}

#[test]
fn a_cross_origin_download_link_navigates() {
    let mock = Arc::new(MockFetcher::new());
    let mut v = home(&mock);
    click_link(&mut v, "cross");
    let events = v.drain_events();
    assert!(downloads(&events).is_empty(), "{events:?}");
    assert_eq!(v.title().as_deref(), Some("Cross"));
    assert_eq!(v.url().map(Url::as_str), Some("http://other.test/x.zip"));
}

#[test]
fn a_data_url_download_needs_no_fetch() {
    let mock = Arc::new(MockFetcher::new());
    let mut v = home(&mock);
    let before = mock.calls().len();
    click_link(&mut v, "data");
    let events = v.drain_events();
    assert!(
        events.windows(3).any(|w| matches!(w, [ViewEvent::NavigationStarted{nav:first,..},ViewEvent::DownloadRequested{nav:second,..},ViewEvent::LoadFinished{nav:last,..}] if first==second && first==last))
    );
    assert_eq!(
        downloads(&events),
        vec![Dl {
            url: "data:text/plain;base64,aGVsbG8=".into(),
            name: "hi.txt".into(),
            mime: Some("text/plain".into()),
        }]
    );
    assert_ended_cleanly(&events);
    click_link(&mut v, "datanoname");
    let events = v.drain_events();
    assert_eq!(downloads(&events)[0].name, "download");
    assert_eq!(
        downloads(&events)[0].mime.as_deref(),
        Some("application/zip")
    );
    assert_eq!(mock.calls().len(), before);
    assert_eq!(v.title().as_deref(), Some("Home"));
}

#[test]
fn a_download_leaves_history_and_scroll_alone() {
    let mock = Arc::new(MockFetcher::new());
    let mut v = home(&mock);
    // Second page so back and forward both have somewhere to go.
    click_link(&mut v, "plain");
    v.drain_events();
    assert_eq!(v.title().as_deref(), Some("Other"));
    assert!(v.can_go_back());
    assert!(!v.can_go_forward());
    mock.respond(
        "http://a.test/dl",
        200,
        &[("Content-Disposition", "attachment")],
        b"x",
    );
    v.load_url("http://a.test/dl");
    let events = v.drain_events();
    assert_eq!(downloads(&events).len(), 1);
    assert_eq!(v.url().map(Url::as_str), Some("http://a.test/other"));
    assert!(v.can_go_back());
    assert!(!v.can_go_forward());
    v.go_back();
    v.drain_events();
    assert_eq!(v.title().as_deref(), Some("Home"));
    assert!(!v.can_go_back());
    assert!(v.can_go_forward());
    v.go_forward();
    v.drain_events();
    assert_eq!(v.title().as_deref(), Some("Other"));
}

#[test]
fn deferred_mode_downloads_from_the_worker_result() {
    let mock = Arc::new(MockFetcher::new());
    let mut v = home(&mock);
    v.set_load_mode(lodestone::LoadMode::Deferred);
    mock.respond(
        "http://a.test/big.bin",
        200,
        &[("Content-Type", "application/octet-stream")],
        b"x",
    );
    let nav = v.load_url("http://a.test/big.bin");
    let end = std::time::Instant::now() + std::time::Duration::from_secs(10);
    let mut events = Vec::new();
    while !events
        .iter()
        .any(|e| matches!(e, ViewEvent::LoadFinished { .. }))
    {
        v.pump(std::time::Instant::now());
        events.extend(v.drain_events());
        assert!(std::time::Instant::now() < end, "timed out: {events:?}");
        std::thread::sleep(std::time::Duration::from_millis(2));
    }
    assert!(
        events
            .iter()
            .any(|e| matches!(e, ViewEvent::DownloadRequested { nav: n, .. } if *n == nav))
    );
    assert_ended_cleanly(&events);
    assert_eq!(v.title().as_deref(), Some("Home"));
}

#[test]
fn a_plain_link_still_navigates() {
    let mock = Arc::new(MockFetcher::new());
    let mut v = home(&mock);
    click_link(&mut v, "plain");
    let events = v.drain_events();
    assert!(downloads(&events).is_empty());
    assert_eq!(v.title().as_deref(), Some("Other"));
}
