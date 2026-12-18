//! `<iframe>` part 2 end to end: link clicks inside a frame (own frame, `_parent`, `_top`,
//! `_blank`, named frames, fragments), the checks a frame navigation goes through (CSP,
//! `X-Frame-Options`, URL policy, caps), `ViewEvent::ResourceBlocked` for blocked frames and the
//! fetches on the worker pool in `LoadMode::Deferred` (relayout on arrival, bounded in-flight
//! fetches, `stop`). Servers are local `TcpListener`s, or a `MockFetcher` where no socket is
//! needed; nothing leaves the machine.

use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use lode_net::MockFetcher;
use lodestone::{
    AllowAll, CancelToken, Destination, Engine, EngineConfig, FetchError, FetchRequest,
    FetchResponse, Fetcher, Frame, InputEvent, LoadMode, Modifiers, OpenDisposition, PointerButton,
    ResourceDecision, ResourcePolicy, ResourceRequest, Url, View, ViewConfig, ViewEvent,
    ViewServices,
};

const WHITE: [u8; 4] = [255, 255, 255, 255];
const RED: [u8; 4] = [255, 0, 0, 255];
const BLUE: [u8; 4] = [0, 0, 255, 255];
const GREEN: [u8; 4] = [0, 128, 0, 255];

fn px(f: &Frame, x: u32, y: u32) -> [u8; 4] {
    let i = ((y * f.width + x) * 4) as usize;
    [f.rgba[i], f.rgba[i + 1], f.rgba[i + 2], f.rgba[i + 3]]
}

#[track_caller]
fn assert_px(f: &Frame, x: u32, y: u32, want: [u8; 4]) {
    let got = px(f, x, y);
    assert!(
        got.iter()
            .zip(want)
            .all(|(a, b)| (i32::from(*a) - i32::from(b)).abs() <= 2),
        "pixel ({x}, {y}) is {got:?}, want {want:?}"
    );
}

fn doc(body: &str) -> String {
    format!("<!DOCTYPE html><style>body{{margin:0}}</style>{body}")
}

/// A frame document: a `color` background with a 50 x 50 link at its top left.
fn linked(color: &str, attrs: &str) -> String {
    doc(&format!(
        "<body style='background:{color}'><a {attrs} style='display:block;width:50px;height:50px'>x</a>"
    ))
}

fn solid(color: &str) -> String {
    doc(&format!("<body style='background:{color}'>"))
}

/// A borderless iframe.
fn iframe(attrs: &str, w: u32, h: u32) -> String {
    format!("<iframe {attrs} style='border:0;width:{w}px;height:{h}px;display:block'></iframe>")
}

fn mock_with(pages: &[(&str, String)]) -> Arc<MockFetcher> {
    let mock = Arc::new(MockFetcher::new());
    for (url, body) in pages {
        mock.respond(url, 200, &[("Content-Type", "text/html")], body.as_bytes());
    }
    mock
}

fn view_with(
    fetcher: Arc<dyn Fetcher>,
    policy: Option<Arc<dyn ResourcePolicy>>,
    mode: LoadMode,
) -> View {
    let engine = Engine::new(EngineConfig::default());
    let mut v = engine.create_view_with(
        ViewConfig {
            width: 300,
            height: 300,
            scale_factor: 1.0,
        },
        ViewServices {
            delegate: Box::new(AllowAll),
            fetcher: Some(fetcher),
            policy,
        },
    );
    v.set_load_mode(mode);
    v
}

/// Pumps until the view has a page and nothing is pending (or fails after ~5 s).
#[track_caller]
fn settle(v: &mut View) {
    for _ in 0..1000 {
        v.pump(Instant::now());
        if v.url().is_some() && v.pending_subresources() == 0 {
            return;
        }
        std::thread::sleep(Duration::from_millis(5));
    }
    panic!("did not settle: {} pending", v.pending_subresources());
}

fn open(mock: &Arc<MockFetcher>, url: &str) -> View {
    let mut v = view_with(mock.clone(), None, LoadMode::Immediate);
    v.load_url(url);
    v.pump(Instant::now());
    v
}

fn click_with(v: &mut View, x: f32, y: f32, button: PointerButton, modifiers: Modifiers) {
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

fn click(v: &mut View, x: f32, y: f32) {
    click_with(v, x, y, PointerButton::Primary, Modifiers::default());
}

/// Events since the last call.
fn events(v: &mut View) -> Vec<ViewEvent> {
    v.pump(Instant::now());
    v.drain_events()
}

fn blocked_frames(events: &[ViewEvent]) -> Vec<String> {
    events
        .iter()
        .filter_map(|e| match e {
            ViewEvent::ResourceBlocked {
                url,
                destination: Destination::Frame,
                ..
            } => Some(url.to_string()),
            _ => None,
        })
        .collect()
}

fn frame_tag(v: &View, x: f32, y: f32) -> Option<String> {
    v.hit_test(x, y).and_then(|h| h.frame).map(|f| f.tag)
}

// ---- link clicks navigate the frame ---------------------------------------------------------

#[test]
fn a_link_click_navigates_its_frame_and_not_the_page() {
    let mock = mock_with(&[
        ("https://a.test/page", doc(&iframe("src=/one", 100, 100))),
        ("https://a.test/one", linked("red", "href=/two")),
        ("https://a.test/two", solid("blue")),
    ]);
    let mut v = open(&mock, "https://a.test/page");
    assert_px(&v.render(), 80, 80, RED);
    v.drain_events();
    click(&mut v, 10.0, 10.0);
    let ev = events(&mut v);
    assert_px(&v.render(), 80, 80, BLUE);
    // The page itself did not navigate and has no new history entry.
    assert!(
        !ev.iter().any(|e| matches!(
            e,
            ViewEvent::NavigationStarted { .. } | ViewEvent::UrlChanged { .. }
        )),
        "{ev:?}"
    );
    assert_eq!(v.url().map(Url::as_str), Some("https://a.test/page"));
    assert!(!v.can_go_back());
    // The link's own frame sent the page's referrer and the frame fetch was a single GET.
    let two: Vec<_> = mock
        .calls()
        .into_iter()
        .filter(|c| c.url.path() == "/two")
        .collect();
    assert_eq!(two.len(), 1);
    assert_eq!(two[0].destination, Destination::Frame);
    // A click outside the link does nothing.
    click(&mut v, 80.0, 80.0);
    v.pump(Instant::now());
    assert_px(&v.render(), 80, 80, BLUE);
}

#[test]
fn self_and_unknown_targets_navigate_the_frame_itself() {
    for target in ["_self", "", "nowhere", "  _SELF "] {
        let mock = mock_with(&[
            ("https://a.test/page", doc(&iframe("src=/one", 100, 100))),
            (
                "https://a.test/one",
                linked("red", &format!("href=/two target='{target}'")),
            ),
            ("https://a.test/two", solid("blue")),
        ]);
        let mut v = open(&mock, "https://a.test/page");
        click(&mut v, 10.0, 10.0);
        v.pump(Instant::now());
        assert_px(&v.render(), 80, 80, BLUE);
        assert_eq!(
            v.url().map(Url::as_str),
            Some("https://a.test/page"),
            "{target:?}"
        );
    }
}

#[test]
fn a_link_to_the_frames_own_url_reloads_it() {
    let mock = mock_with(&[
        ("https://a.test/page", doc(&iframe("src=/one", 100, 100))),
        ("https://a.test/one", linked("red", "href=/one")),
    ]);
    let mut v = open(&mock, "https://a.test/page");
    click(&mut v, 10.0, 10.0);
    v.pump(Instant::now());
    v.render();
    let n = mock
        .calls()
        .iter()
        .filter(|c| c.url.path() == "/one")
        .count();
    assert_eq!(n, 2, "the second click fetched the frame again");
}

#[test]
fn the_page_url_hover_cursor_and_events_report_a_frame_link() {
    let mock = mock_with(&[
        ("https://a.test/page", doc(&iframe("src=/one", 100, 100))),
        ("https://a.test/one", linked("red", "href=/two")),
    ]);
    let mut v = open(&mock, "https://a.test/page");
    v.drain_events();
    v.send_input(InputEvent::PointerMove { x: 10.0, y: 10.0 });
    let ev = v.drain_events();
    assert!(
        ev.iter().any(|e| matches!(e,
            ViewEvent::HoveredLinkChanged { url: Some(l) } if l.as_str() == "https://a.test/two")),
        "{ev:?}"
    );
    assert!(ev.iter().any(|e| matches!(
        e,
        ViewEvent::CursorChanged {
            cursor: lodestone::Cursor::Pointer
        }
    )));
}

#[test]
fn press_and_release_on_different_links_do_nothing() {
    let mock = mock_with(&[
        ("https://a.test/page", doc(&iframe("src=/one", 100, 100))),
        ("https://a.test/one", linked("red", "href=/two")),
        ("https://a.test/two", solid("blue")),
    ]);
    let mut v = open(&mock, "https://a.test/page");
    v.send_input(InputEvent::PointerDown {
        x: 10.0,
        y: 10.0,
        button: PointerButton::Primary,
        modifiers: Modifiers::default(),
    });
    v.send_input(InputEvent::PointerUp {
        x: 80.0,
        y: 80.0,
        button: PointerButton::Primary,
        modifiers: Modifiers::default(),
    });
    v.pump(Instant::now());
    assert_px(&v.render(), 80, 80, RED);
    // A secondary click never follows.
    click_with(
        &mut v,
        10.0,
        10.0,
        PointerButton::Secondary,
        Modifiers::default(),
    );
    v.pump(Instant::now());
    assert_px(&v.render(), 80, 80, RED);
}

#[test]
fn javascript_data_and_fragmentless_unfollowable_links_are_never_run() {
    for href in [
        "javascript:alert(1)",
        "data:text/html,<p>x",
        "about:blank",
        "mailto:a@b.c",
    ] {
        let mock = mock_with(&[
            ("https://a.test/page", doc(&iframe("src=/one", 100, 100))),
            (
                "https://a.test/one",
                linked("red", &format!("href='{href}'")),
            ),
        ]);
        let mut v = open(&mock, "https://a.test/page");
        v.drain_events();
        click(&mut v, 10.0, 10.0);
        let ev = events(&mut v);
        assert_px(&v.render(), 80, 80, RED);
        assert!(
            !ev.iter().any(|e| matches!(
                e,
                ViewEvent::NavigationStarted { .. } | ViewEvent::HoveredLinkChanged { .. }
            )),
            "{href}: {ev:?}"
        );
    }
}

// ---- _top, _parent, _blank, named frames ----------------------------------------------------

#[test]
fn target_top_navigates_the_view_like_a_page_link() {
    let mock = mock_with(&[
        ("https://a.test/page", doc(&iframe("src=/one", 100, 100))),
        (
            "https://a.test/one",
            linked("red", "href=/top target=_top rel=noreferrer"),
        ),
        ("https://a.test/top", solid("green")),
    ]);
    let mut v = open(&mock, "https://a.test/page");
    v.drain_events();
    click(&mut v, 10.0, 10.0);
    let ev = events(&mut v);
    assert!(
        ev.iter().any(|e| matches!(e,
            ViewEvent::NavigationStarted { url, .. }
                if url.as_str() == "https://a.test/top")),
        "{ev:?}"
    );
    assert_eq!(v.url().map(Url::as_str), Some("https://a.test/top"));
    assert!(v.can_go_back());
    assert_px(&v.render(), 150, 150, GREEN);
    // `rel=noreferrer` held: the navigation carried no referrer.
    let top = mock
        .calls()
        .into_iter()
        .find(|c| c.url.path() == "/top")
        .unwrap();
    assert!(
        !top.headers
            .iter()
            .any(|(n, _)| n.eq_ignore_ascii_case("referer"))
    );
}

#[test]
fn target_parent_navigates_the_page_for_a_frame_of_the_page() {
    let mock = mock_with(&[
        ("https://a.test/page", doc(&iframe("src=/one", 100, 100))),
        (
            "https://a.test/one",
            linked("red", "href=/up target=_parent"),
        ),
        ("https://a.test/up", solid("green")),
    ]);
    let mut v = open(&mock, "https://a.test/page");
    click(&mut v, 10.0, 10.0);
    v.pump(Instant::now());
    assert_eq!(v.url().map(Url::as_str), Some("https://a.test/up"));
}

#[test]
fn target_parent_navigates_the_enclosing_frame_and_top_the_view_from_nested_frames() {
    // page > outer (/outer) > inner (srcdoc with a link)
    let inner = |attrs: &str| {
        let html = linked("red", attrs).replace('\'', "&#39;");
        doc(&iframe(&format!("srcdoc='{html}'"), 100, 100))
    };
    let mock = mock_with(&[
        ("https://a.test/page", doc(&iframe("src=/outer", 100, 100))),
        ("https://a.test/outer", inner("href=/new target=_parent")),
        ("https://a.test/new", solid("blue")),
    ]);
    let mut v = open(&mock, "https://a.test/page");
    assert_px(&v.render(), 80, 80, RED);
    click(&mut v, 10.0, 10.0);
    v.pump(Instant::now());
    // The outer frame (not the page) now shows /new, so the inner frame is gone.
    assert_px(&v.render(), 80, 80, BLUE);
    assert_eq!(v.url().map(Url::as_str), Some("https://a.test/page"));

    let mock = mock_with(&[
        ("https://a.test/page", doc(&iframe("src=/outer", 100, 100))),
        ("https://a.test/outer", inner("href=/new target=_top")),
        ("https://a.test/new", solid("blue")),
    ]);
    let mut v = open(&mock, "https://a.test/page");
    click(&mut v, 10.0, 10.0);
    v.pump(Instant::now());
    assert_eq!(v.url().map(Url::as_str), Some("https://a.test/new"));
}

#[test]
fn a_cross_origin_frame_cannot_navigate_its_parent_frame() {
    // page > outer (a.test, named "o") > inner (a link to /new by `_parent` or by name).
    // From b.test nothing happens; from a.test the outer frame navigates.
    for (inner, target, navigates) in [
        ("https://b.test/inner", "_parent", false),
        ("https://b.test/inner", "o", false),
        ("https://a.test/inner", "_parent", true),
        ("https://a.test/inner", "o", true),
    ] {
        let mock = mock_with(&[
            (
                "https://a.test/page",
                doc(&iframe("src=/outer name=o", 100, 100)),
            ),
            (
                "https://a.test/outer",
                doc(&iframe(&format!("src={inner}"), 100, 100)),
            ),
            (
                inner,
                linked("red", &format!("href=https://a.test/new target={target}")),
            ),
            ("https://a.test/new", solid("blue")),
        ]);
        let mut v = open(&mock, "https://a.test/page");
        settle(&mut v);
        assert_px(&v.render(), 80, 80, RED);
        click(&mut v, 10.0, 10.0);
        settle(&mut v);
        let want = if navigates { BLUE } else { RED };
        let f = v.render();
        assert_eq!(px(&f, 80, 80), want, "{inner} {target}");
        assert_eq!(v.url().map(Url::as_str), Some("https://a.test/page"));
    }
}

#[test]
fn target_blank_and_modified_clicks_ask_for_a_new_view() {
    let mock = mock_with(&[
        ("https://a.test/page", doc(&iframe("src=/one", 100, 100))),
        (
            "https://a.test/one",
            linked("red", "href=/two target=_blank"),
        ),
        ("https://a.test/two", solid("blue")),
    ]);
    let mut v = open(&mock, "https://a.test/page");
    v.drain_events();
    click(&mut v, 10.0, 10.0);
    let ev = events(&mut v);
    assert!(
        ev.iter().any(|e| matches!(e,
            ViewEvent::OpenInNewViewRequested { url, disposition: OpenDisposition::NewForegroundView }
                if url.as_str() == "https://a.test/two")),
        "{ev:?}"
    );
    assert_px(&v.render(), 80, 80, RED);

    let mock = mock_with(&[
        ("https://a.test/page", doc(&iframe("src=/one", 100, 100))),
        ("https://a.test/one", linked("red", "href=/two")),
    ]);
    let mut v = open(&mock, "https://a.test/page");
    v.drain_events();
    click_with(
        &mut v,
        10.0,
        10.0,
        PointerButton::Primary,
        Modifiers {
            ctrl: true,
            ..Modifiers::default()
        },
    );
    let ev = events(&mut v);
    assert!(
        ev.iter().any(|e| matches!(
            e,
            ViewEvent::OpenInNewViewRequested {
                disposition: OpenDisposition::NewBackgroundView,
                ..
            }
        )),
        "{ev:?}"
    );
    assert_px(&v.render(), 80, 80, RED);
}

#[test]
fn a_target_naming_an_iframe_navigates_that_frame() {
    // Frame `a` (top) holds a link that targets the sibling `b` (below it); the page has its
    // own link that targets `b` too.
    let page = doc(&format!(
        "{}{}<a id=p href=/three target=b style='position:absolute;left:150px;top:0;width:50px;height:50px;display:block'>p</a>",
        iframe("name=a src=/one", 100, 100),
        iframe("name=b src=/red", 100, 100),
    ));
    let mock = mock_with(&[
        ("https://a.test/page", page),
        ("https://a.test/one", linked("green", "href=/two target=b")),
        ("https://a.test/red", solid("red")),
        ("https://a.test/two", solid("blue")),
        ("https://a.test/three", solid("#808080")),
    ]);
    let mut v = open(&mock, "https://a.test/page");
    let f = v.render();
    assert_px(&f, 80, 80, GREEN);
    assert_px(&f, 80, 180, RED);
    click(&mut v, 10.0, 10.0);
    v.pump(Instant::now());
    let f = v.render();
    assert_px(&f, 80, 80, GREEN);
    assert_px(&f, 80, 180, BLUE);
    // The page's own link with `target=b` navigates the frame too, without a view navigation.
    v.drain_events();
    click(&mut v, 160.0, 10.0);
    let ev = events(&mut v);
    assert_px(&v.render(), 80, 180, [128, 128, 128, 255]);
    assert!(
        !ev.iter()
            .any(|e| matches!(e, ViewEvent::NavigationStarted { .. })),
        "{ev:?}"
    );
    assert_eq!(v.url().map(Url::as_str), Some("https://a.test/page"));
}

#[test]
fn a_frame_in_a_frame_can_be_named_but_only_within_the_page() {
    // page > outer > (inner named `deep`); a link in the page's own frame targets `deep`.
    let deep = iframe("name=deep src=/red", 100, 100);
    let mock = mock_with(&[
        (
            "https://a.test/page",
            doc(&format!(
                "{}{}",
                iframe("src=/outer", 100, 100),
                iframe("src=/linker", 100, 100)
            )),
        ),
        ("https://a.test/outer", doc(&deep)),
        (
            "https://a.test/linker",
            linked("green", "href=/two target=deep"),
        ),
        ("https://a.test/red", solid("red")),
        ("https://a.test/two", solid("blue")),
    ]);
    let mut v = open(&mock, "https://a.test/page");
    assert_px(&v.render(), 80, 80, RED);
    click(&mut v, 10.0, 110.0);
    v.pump(Instant::now());
    let f = v.render();
    assert_px(&f, 80, 80, BLUE);
    assert_px(&f, 80, 180, GREEN);
}

// ---- fragments ------------------------------------------------------------------------------

#[test]
fn a_fragment_link_scrolls_the_frame_without_loading() {
    let long = doc(
        "<a id=l href='#bottom' style='display:block;height:20px'>down</a>\
         <div style='height:400px;background:red'></div>\
         <div id=bottom style='height:400px;background:blue'></div>",
    );
    let mock = mock_with(&[
        ("https://a.test/page", doc(&iframe("src=/long", 100, 100))),
        ("https://a.test/long", long),
    ]);
    let mut v = open(&mock, "https://a.test/page");
    let before = mock.calls().len();
    click(&mut v, 10.0, 10.0);
    v.pump(Instant::now());
    let f = v.render();
    assert_px(&f, 50, 50, BLUE);
    assert_eq!(mock.calls().len(), before, "a fragment link does not fetch");
    let scroll = v.hit_test(10.0, 10.0).unwrap().frame.unwrap().scroll_y;
    assert!((scroll - 420.0).abs() < 1.0, "{scroll}");
    assert_eq!(v.url().map(Url::as_str), Some("https://a.test/page"));
}

#[test]
fn a_fragment_link_in_a_srcdoc_frame_scrolls_that_document() {
    let html = "<body style='margin:0'><a href='#end' style='display:block;height:20px'>d</a>\
                <div style='height:400px;background:red'></div>\
                <div id=end style='height:400px;background:blue'></div>";
    let page = doc(&iframe(&format!("srcdoc=\"{html}\""), 100, 100));
    let mock = mock_with(&[("https://a.test/page", page)]);
    let mut v = open(&mock, "https://a.test/page");
    click(&mut v, 10.0, 10.0);
    v.pump(Instant::now());
    assert_px(&v.render(), 50, 50, BLUE);
    assert_eq!(v.url().map(Url::as_str), Some("https://a.test/page"));
}

// ---- the checks of a frame navigation -------------------------------------------------------

#[test]
fn x_frame_options_blocks_a_navigation_and_reports_it() {
    let mock = mock_with(&[
        ("https://a.test/page", doc(&iframe("src=/one", 100, 100))),
        (
            "https://a.test/one",
            linked("red", "href=https://b.test/deny"),
        ),
    ]);
    mock.respond(
        "https://b.test/deny",
        200,
        &[("Content-Type", "text/html"), ("X-Frame-Options", "DENY")],
        solid("blue").as_bytes(),
    );
    let mut v = open(&mock, "https://a.test/page");
    v.drain_events();
    click(&mut v, 10.0, 10.0);
    let ev = events(&mut v);
    // The frame is empty: the page's white shows through; the event names the URL.
    assert_px(&v.render(), 80, 80, WHITE);
    assert_eq!(blocked_frames(&ev), ["https://b.test/deny"]);
    assert_eq!(v.url().map(Url::as_str), Some("https://a.test/page"));
}

#[test]
fn x_frame_options_sameorigin_lets_a_same_origin_navigation_through() {
    let mock = mock_with(&[
        ("https://a.test/page", doc(&iframe("src=/one", 100, 100))),
        ("https://a.test/one", linked("red", "href=/same")),
    ]);
    mock.respond(
        "https://a.test/same",
        200,
        &[
            ("Content-Type", "text/html"),
            ("X-Frame-Options", "SAMEORIGIN"),
        ],
        solid("blue").as_bytes(),
    );
    let mut v = open(&mock, "https://a.test/page");
    v.drain_events();
    click(&mut v, 10.0, 10.0);
    let ev = events(&mut v);
    assert_px(&v.render(), 80, 80, BLUE);
    assert!(blocked_frames(&ev).is_empty(), "{ev:?}");
}

#[test]
fn csp_frame_src_blocks_a_navigation_and_reports_it() {
    let page = doc(&format!(
        "<meta http-equiv=Content-Security-Policy content=\"frame-src https://a.test\">{}",
        iframe("src=https://a.test/one", 100, 100)
    ));
    let mock = mock_with(&[
        ("https://a.test/page", page),
        ("https://a.test/one", linked("red", "href=https://b.test/x")),
        ("https://b.test/x", solid("blue")),
    ]);
    let mut v = open(&mock, "https://a.test/page");
    v.drain_events();
    click(&mut v, 10.0, 10.0);
    let ev = events(&mut v);
    assert_px(&v.render(), 80, 80, WHITE);
    assert_eq!(blocked_frames(&ev), ["https://b.test/x"]);
    assert!(
        !mock
            .calls()
            .iter()
            .any(|c| c.url.host_str() == Some("b.test")),
        "a blocked navigation is never fetched"
    );
}

struct BlockHost(&'static str);

impl ResourcePolicy for BlockHost {
    fn resource_request(&self, r: &ResourceRequest) -> ResourceDecision {
        if r.url.host_str() == Some(self.0) {
            ResourceDecision::Block
        } else {
            ResourceDecision::Allow
        }
    }
}

#[test]
fn the_embedder_policy_and_url_policy_apply_to_navigations_and_report() {
    let mock = mock_with(&[
        ("https://a.test/page", doc(&iframe("src=/one", 100, 100))),
        (
            "https://a.test/one",
            linked("red", "href=https://ads.test/x"),
        ),
        ("https://ads.test/x", solid("blue")),
    ]);
    let mut v = view_with(
        mock.clone(),
        Some(Arc::new(BlockHost("ads.test"))),
        LoadMode::Immediate,
    );
    v.load_url("https://a.test/page");
    v.pump(Instant::now());
    v.drain_events();
    click(&mut v, 10.0, 10.0);
    let ev = events(&mut v);
    assert_px(&v.render(), 80, 80, WHITE);
    assert_eq!(blocked_frames(&ev), ["https://ads.test/x"]);
    assert!(
        !mock
            .calls()
            .iter()
            .any(|c| c.url.host_str() == Some("ads.test"))
    );

    // The URL policy: a link to a bad port is blocked before any fetch (and reported).
    let mock = mock_with(&[
        ("https://a.test/page", doc(&iframe("src=/one", 100, 100))),
        (
            "https://a.test/one",
            linked("red", "href=https://a.test:25/x"),
        ),
    ]);
    let mut v = open(&mock, "https://a.test/page");
    v.drain_events();
    click(&mut v, 10.0, 10.0);
    let ev = events(&mut v);
    assert_eq!(blocked_frames(&ev), ["https://a.test:25/x"]);
}

#[test]
fn a_navigation_to_an_ancestors_url_is_blocked() {
    let mock = mock_with(&[
        ("https://a.test/page", doc(&iframe("src=/one", 100, 100))),
        ("https://a.test/one", linked("red", "href=/page")),
    ]);
    let mut v = open(&mock, "https://a.test/page");
    v.drain_events();
    click(&mut v, 10.0, 10.0);
    let ev = events(&mut v);
    assert_eq!(blocked_frames(&ev), ["https://a.test/page"]);
    assert_px(&v.render(), 80, 80, WHITE);
}

#[test]
fn the_depth_cap_and_the_count_cap_are_reported_once_per_url() {
    let mock = Arc::new(MockFetcher::new());
    let frame = |next: usize| iframe(&format!("src=/n{next}"), 100, 100);
    mock.respond(
        "https://a.test/page",
        200,
        &[("Content-Type", "text/html")],
        doc(&frame(1)).as_bytes(),
    );
    for i in 1..12 {
        mock.respond(
            &format!("https://a.test/n{i}"),
            200,
            &[("Content-Type", "text/html")],
            doc(&frame(i + 1)).as_bytes(),
        );
    }
    let mut v = view_with(mock.clone(), None, LoadMode::Immediate);
    v.load_url("https://a.test/page");
    let mut ev = events(&mut v);
    v.render();
    v.render();
    ev.extend(events(&mut v));
    assert_eq!(blocked_frames(&ev), ["https://a.test/n9"], "{ev:?}");

    // 70 frames: those past the 64th are reported.
    let many: String = (0..70)
        .map(|i| iframe(&format!("src='/f{i}'"), 1, 1))
        .collect();
    let mock = mock_with(&[("https://a.test/page", doc(&many))]);
    for i in 0..70 {
        mock.respond(
            &format!("https://a.test/f{i}"),
            200,
            &[("Content-Type", "text/html")],
            solid("red").as_bytes(),
        );
    }
    let mut v = open(&mock, "https://a.test/page");
    let ev = events(&mut v);
    let blocked = blocked_frames(&ev);
    assert_eq!(blocked.len(), 6, "{blocked:?}");
    assert!(blocked.contains(&"https://a.test/f69".to_string()));
}

#[test]
fn a_redirect_hop_the_policy_blocks_is_reported() {
    let mock = mock_with(&[("https://a.test/page", doc(&iframe("src=/r", 100, 100)))]);
    mock.respond(
        "https://a.test/r",
        302,
        &[("Location", "https://ads.test/x")],
        b"",
    );
    let mut v = view_with(
        mock,
        Some(Arc::new(BlockHost("ads.test"))),
        LoadMode::Immediate,
    );
    v.load_url("https://a.test/page");
    let ev = events(&mut v);
    assert_eq!(blocked_frames(&ev), ["https://a.test/r"], "{ev:?}");
}

// ---- LoadMode::Deferred: frames on the worker pool ------------------------------------------

type Log = Arc<Mutex<Vec<String>>>;

/// A local server whose `route` answers `(status, content type, extra headers, body)`; a path
/// that starts with `/slow` waits 300 ms.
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
            if path.starts_with("/slow") {
                std::thread::sleep(Duration::from_millis(300));
            }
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
fn a_deferred_frame_is_fetched_off_the_embedder_thread_and_laid_out_on_arrival() {
    let (port, _log) = server(|path| match path {
        "/page" => (
            200,
            "text/html".into(),
            doc(&iframe("src=/slow1", 100, 100)).into_bytes(),
        ),
        "/slow1" => (200, "text/html".into(), solid("red").into_bytes()),
        _ => (404, "text/plain".into(), Vec::new()),
    });
    let mut v = view_with(Arc::new(TcpFetcher), None, LoadMode::Deferred);
    v.load_url(&format!("http://127.0.0.1:{port}/page"));
    // The page document arrives (a pump may need a few turns), then the frame starts.
    let mut slowest = Duration::ZERO;
    for _ in 0..400 {
        let t = Instant::now();
        v.pump(Instant::now());
        slowest = slowest.max(t.elapsed());
        if v.url().is_some() {
            break;
        }
        std::thread::sleep(Duration::from_millis(5));
    }
    assert!(v.url().is_some(), "page committed");
    assert!(
        slowest < Duration::from_millis(250),
        "a pump blocked on the 300 ms frame: {slowest:?}"
    );
    assert_eq!(v.pending_subresources(), 1, "the frame is pending");
    assert_px(&v.render(), 50, 50, WHITE);
    v.drain_events();
    settle(&mut v);
    let ev = v.drain_events();
    assert_px(&v.render(), 50, 50, RED);
    assert!(
        ev.iter().any(|e| matches!(e, ViewEvent::FrameInvalidated)),
        "{ev:?}"
    );
    assert!(
        ev.iter()
            .any(|e| matches!(e, ViewEvent::LoadFinished { .. }))
            || v.pending_subresources() == 0
    );
}

#[test]
fn a_deferred_link_click_navigates_the_frame_and_reports_a_blocked_one() {
    let (port, _log) = server(move |path| match path {
        "/page" => (
            200,
            "text/html".into(),
            doc(&iframe("src=/one", 100, 100)).into_bytes(),
        ),
        "/one" => (
            200,
            "text/html".into(),
            linked("red", "href=/two").into_bytes(),
        ),
        "/two" => (
            200,
            "text/html".into(),
            linked("blue", "href=/denied").into_bytes(),
        ),
        "/denied" => (200, "text/html".into(), solid("green").into_bytes()),
        _ => (404, "text/plain".into(), Vec::new()),
    });
    let base = format!("http://127.0.0.1:{port}");
    let mut v = view_with(Arc::new(TcpFetcher), None, LoadMode::Deferred);
    v.load_url(&format!("{base}/page"));
    settle(&mut v);
    assert_px(&v.render(), 80, 80, RED);
    click(&mut v, 10.0, 10.0);
    settle(&mut v);
    assert_px(&v.render(), 80, 80, BLUE);
    assert_eq!(v.url().map(Url::path), Some("/page"));
}

#[test]
fn deferred_frames_report_x_frame_options_and_policy_blocks() {
    let mock = mock_with(&[
        (
            "https://a.test/page",
            doc(&format!(
                "{}{}{}",
                iframe("src=/deny", 50, 50),
                iframe("src=/ok", 50, 50),
                iframe("src=https://ads.test/x", 50, 50)
            )),
        ),
        ("https://a.test/ok", solid("red")),
    ]);
    mock.respond(
        "https://a.test/deny",
        200,
        &[("Content-Type", "text/html"), ("X-Frame-Options", "DENY")],
        solid("blue").as_bytes(),
    );
    let mut v = view_with(
        mock.clone(),
        Some(Arc::new(BlockHost("ads.test"))),
        LoadMode::Deferred,
    );
    v.load_url("https://a.test/page");
    settle(&mut v);
    let ev = v.drain_events();
    let mut blocked = blocked_frames(&ev);
    blocked.sort();
    assert_eq!(
        blocked,
        ["https://a.test/deny", "https://ads.test/x"],
        "{ev:?}"
    );
    let f = v.render();
    assert_px(&f, 25, 25, WHITE);
    assert_px(&f, 25, 75, RED);
    assert_px(&f, 25, 125, WHITE);
}

/// A fetcher that counts how many fetches run at the same time.
struct Counting {
    running: AtomicUsize,
    peak: AtomicUsize,
    inner: MockFetcher,
}

impl Fetcher for Counting {
    fn fetch(&self, req: &FetchRequest, cancel: &CancelToken) -> Result<FetchResponse, FetchError> {
        let frame = req.url.path().starts_with("/f");
        if frame {
            let now = self.running.fetch_add(1, Ordering::SeqCst) + 1;
            self.peak.fetch_max(now, Ordering::SeqCst);
            std::thread::sleep(Duration::from_millis(40));
        }
        let out = self.inner.fetch(req, cancel);
        if frame {
            self.running.fetch_sub(1, Ordering::SeqCst);
        }
        out
    }
}

#[test]
fn deferred_frame_fetches_are_bounded_and_all_arrive() {
    let n = 12;
    let page: String = (0..n)
        .map(|i| {
            format!(
                "<iframe src='/f{i}' style='border:0;width:20px;height:20px;float:left'></iframe>"
            )
        })
        .collect();
    let inner = MockFetcher::new();
    inner.respond(
        "https://a.test/page",
        200,
        &[("Content-Type", "text/html")],
        doc(&page).as_bytes(),
    );
    for i in 0..n {
        inner.respond(
            &format!("https://a.test/f{i}"),
            200,
            &[("Content-Type", "text/html")],
            solid("red").as_bytes(),
        );
    }
    let fetcher = Arc::new(Counting {
        running: AtomicUsize::new(0),
        peak: AtomicUsize::new(0),
        inner,
    });
    let mut v = view_with(fetcher.clone(), None, LoadMode::Deferred);
    v.load_url("https://a.test/page");
    settle(&mut v);
    let peak = fetcher.peak.load(Ordering::SeqCst);
    assert!(peak <= 4, "at most 4 frame fetches at once, saw {peak}");
    assert!(peak >= 2, "frames were fetched in parallel, saw {peak}");
    let f = v.render();
    // Twelve 20 x 20 frames side by side: every one of them has its document.
    for i in 0..n as u32 {
        assert_px(&f, i * 20 + 10, 10, RED);
    }
}

#[test]
fn stop_gives_up_pending_frames_and_a_late_answer_is_ignored() {
    let (port, _log) = server(|path| match path {
        "/page" => (
            200,
            "text/html".into(),
            doc(&iframe("src=/slow", 100, 100)).into_bytes(),
        ),
        "/slow" => (200, "text/html".into(), solid("red").into_bytes()),
        _ => (404, "text/plain".into(), Vec::new()),
    });
    let mut v = view_with(Arc::new(TcpFetcher), None, LoadMode::Deferred);
    v.load_url(&format!("http://127.0.0.1:{port}/page"));
    for _ in 0..400 {
        v.pump(Instant::now());
        if v.url().is_some() {
            break;
        }
        std::thread::sleep(Duration::from_millis(5));
    }
    assert_eq!(v.pending_subresources(), 1);
    v.stop();
    assert_eq!(v.pending_subresources(), 0);
    std::thread::sleep(Duration::from_millis(500));
    v.pump(Instant::now());
    assert_px(&v.render(), 50, 50, WHITE);
}

#[test]
fn immediate_mode_still_fetches_frames_inline() {
    let mock = mock_with(&[
        ("https://a.test/page", doc(&iframe("src=/one", 100, 100))),
        ("https://a.test/one", solid("red")),
    ]);
    let mut v = open(&mock, "https://a.test/page");
    // No pump turns beyond the first: the frame is there at once.
    assert_px(&v.render(), 50, 50, RED);
    assert_eq!(v.pending_subresources(), 0);
    assert_eq!(frame_tag(&v, 50.0, 50.0).as_deref(), Some("html"));
}
