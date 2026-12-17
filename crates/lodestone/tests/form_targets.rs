//! Form `target` and submitter `formtarget` (`lodestone::submit`): a submission whose
//! target names an iframe of the page loads in that frame through every check of a frame
//! navigation (`form-action` first, then URL policy and mixed content, `frame-src`); everything
//! else navigates the view as before. Also the sandbox rules for link navigations of a frame
//! (`allow-top-navigation`, `allow-top-navigation-by-user-activation`, `allow-popups`, the
//! sandboxed navigation flag). Every fetch goes to a `MockFetcher`.

use std::sync::Arc;
use std::time::{Duration, Instant};

use lode_net::MockFetcher;
use lodestone::{
    AllowAll, Destination, Engine, EngineConfig, Frame, InputEvent, LoadMode, Modifiers,
    PointerButton, SubmissionBlocked, Url, View, ViewConfig, ViewEvent, ViewServices,
};

const RED: [u8; 4] = [255, 0, 0, 255];
const BLUE: [u8; 4] = [0, 0, 255, 255];

fn big_stack(body: impl FnOnce() + Send + 'static) {
    std::thread::Builder::new()
        .stack_size(256 << 20)
        .spawn(body)
        .expect("script thread")
        .join()
        .unwrap_or_else(|e| std::panic::resume_unwind(e));
}

#[track_caller]
fn assert_px(f: &Frame, x: u32, y: u32, want: [u8; 4]) {
    let i = ((y * f.width + x) * 4) as usize;
    let got = [f.rgba[i], f.rgba[i + 1], f.rgba[i + 2], f.rgba[i + 3]];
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

fn solid(color: &str) -> String {
    doc(&format!("<body style='background:{color}'>"))
}

/// A frame document: a `color` background with a 50 x 50 link at its top left.
fn linked(color: &str, attrs: &str) -> String {
    doc(&format!(
        "<body style='background:{color}'><a {attrs} style='display:block;width:50px;height:50px'>x</a>"
    ))
}

/// A borderless 100 x 100 iframe at the top left of the page.
fn iframe(attrs: &str) -> String {
    format!("<iframe {attrs} style='border:0;width:100px;height:100px;display:block'></iframe>")
}

/// A form with a text field `x=1` and a 50 x 50 submit button at (150, 0).
fn form(form_attrs: &str, button_attrs: &str) -> String {
    format!(
        "<form {form_attrs}><input type=hidden name=x value=1>\
         <button {button_attrs} style='position:absolute;left:150px;top:0;width:50px;height:50px;border:0'>go</button></form>"
    )
}

/// The page (frame `f` showing red, then `body`), the frame and a blue `/result`.
fn mock(head: &str, body: &str) -> Arc<MockFetcher> {
    let mock = Arc::new(MockFetcher::new());
    let html = |s: &str| (vec![("Content-Type", "text/html")], s.to_owned());
    for (url, (headers, body)) in [
        (
            "https://a.test/page",
            html(&doc(&format!(
                "{head}{}{body}",
                iframe("name=f src=/frame")
            ))),
        ),
        ("https://a.test/frame", html(&solid("red"))),
        ("https://a.test/result?x=1", html(&solid("blue"))),
        ("https://a.test/result", html(&solid("blue"))),
        ("https://b.test/result?x=1", html(&solid("blue"))),
        ("http://a.test/result?x=1", html(&solid("blue"))),
    ] {
        mock.respond(url, 200, &headers, body.as_bytes());
    }
    mock
}

fn open(mock: &Arc<MockFetcher>, scripting: bool) -> View {
    let engine = Engine::new(EngineConfig {
        scripting,
        ..Default::default()
    });
    let mut v = engine.create_view_with(
        ViewConfig {
            width: 300,
            height: 300,
            scale_factor: 1.0,
        },
        ViewServices {
            delegate: Box::new(AllowAll),
            fetcher: Some(mock.clone()),
            policy: None,
        },
    );
    v.set_load_mode(LoadMode::Immediate);
    v.load_url("https://a.test/page");
    settle(&mut v);
    assert_px(&v.render(), 50, 50, RED);
    v.drain_events();
    v
}

#[track_caller]
fn settle(v: &mut View) {
    for _ in 0..1000 {
        v.pump(Instant::now());
        if v.url().is_some() && v.pending_subresources() == 0 {
            return;
        }
        std::thread::sleep(Duration::from_millis(5));
    }
    panic!("did not settle");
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

/// Lets the view act on what was queued, renders, and returns the events.
fn events(v: &mut View) -> Vec<ViewEvent> {
    v.pump(Instant::now());
    let _ = v.render();
    settle(v);
    v.drain_events()
}

fn navigated(ev: &[ViewEvent]) -> bool {
    ev.iter()
        .any(|e| matches!(e, ViewEvent::NavigationStarted { .. }))
}

fn requested(mock: &MockFetcher, url: &str) -> bool {
    mock.calls().iter().any(|c| c.url.as_str() == url)
}

fn url(v: &View) -> &str {
    v.url().map(Url::as_str).unwrap_or("")
}

/// The submission loaded `/result?x=1` in frame `f` and left the view alone.
#[track_caller]
fn in_frame(v: &mut View, mock: &MockFetcher, ev: &[ViewEvent]) {
    assert!(!navigated(ev), "{ev:?}");
    assert_eq!(url(v), "https://a.test/page");
    assert!(requested(mock, "https://a.test/result?x=1"));
    assert_px(&v.render(), 50, 50, BLUE);
}

/// The submission navigated the view.
#[track_caller]
fn in_view(v: &mut View, ev: &[ViewEvent], want: &str) {
    assert!(navigated(ev), "{ev:?}");
    assert_eq!(url(v), want);
}

#[test]
fn a_get_form_targeting_a_named_frame_loads_in_that_frame() {
    let mock = mock("", &form("action=/result target=f", ""));
    let mut v = open(&mock, false);
    click(&mut v, 160.0, 10.0);
    let ev = events(&mut v);
    in_frame(&mut v, &mock, &ev);
    // A frame fetch with the form's referrer.
    let call = mock
        .calls()
        .into_iter()
        .find(|c| c.url.path() == "/result")
        .unwrap();
    assert_eq!(call.destination, Destination::Frame);
    assert_eq!(
        call.referrer.as_ref().map(Url::as_str),
        Some("https://a.test/page")
    );
}

#[test]
fn formtarget_overrides_the_forms_target_both_ways() {
    let mock = mock("", &form("action=/result", "formtarget=f"));
    let mut v = open(&mock, false);
    click(&mut v, 160.0, 10.0);
    let ev = events(&mut v);
    in_frame(&mut v, &mock, &ev);

    let mock = self::mock("", &form("action=/result target=f", "formtarget=_self"));
    let mut v = open(&mock, false);
    click(&mut v, 160.0, 10.0);
    let ev = events(&mut v);
    in_view(&mut v, &ev, "https://a.test/result?x=1");
}

#[test]
fn keywords_and_unknown_names_keep_navigating_the_view() {
    for target in ["_top", "_parent", "_blank", "nothing", "F", ""] {
        let mock = mock("", &form(&format!("action=/result target='{target}'"), ""));
        let mut v = open(&mock, false);
        click(&mut v, 160.0, 10.0);
        let ev = events(&mut v);
        in_view(&mut v, &ev, "https://a.test/result?x=1");
        assert!(
            !ev.iter()
                .any(|e| matches!(e, ViewEvent::OpenInNewViewRequested { .. })),
            "{target}: {ev:?}"
        );
    }
    // A `POST` loads in the named frame too (with its body; see `form_frames.rs`).
    let mock = mock("", &form("action=/result method=post target=f", ""));
    let mut v = open(&mock, false);
    click(&mut v, 160.0, 10.0);
    let ev = events(&mut v);
    assert!(!navigated(&ev), "{ev:?}");
    assert_eq!(url(&v), "https://a.test/page");
    assert_px(&v.render(), 50, 50, BLUE);
}

#[test]
fn form_action_is_checked_before_the_frame_is_navigated() {
    let mock = mock(
        "<meta http-equiv=Content-Security-Policy content=\"form-action 'none'\">",
        &form("action=/result target=f", ""),
    );
    let mut v = open(&mock, false);
    click(&mut v, 160.0, 10.0);
    let ev = events(&mut v);
    assert!(
        ev.iter().any(|e| matches!(
            e,
            ViewEvent::FormSubmissionBlocked {
                reason: SubmissionBlocked::ContentSecurityPolicy,
                ..
            }
        )),
        "{ev:?}"
    );
    assert!(!navigated(&ev));
    assert!(!requested(&mock, "https://a.test/result?x=1"));
    assert_px(&v.render(), 50, 50, RED);
}

fn blocked_frames(ev: &[ViewEvent]) -> Vec<String> {
    ev.iter()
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

#[test]
fn frame_src_and_mixed_content_still_apply_to_the_frame() {
    let mock = mock(
        "<meta http-equiv=Content-Security-Policy content=\"frame-src https://a.test\">",
        &form("action=https://b.test/result target=f", ""),
    );
    let mut v = open(&mock, false);
    click(&mut v, 160.0, 10.0);
    let ev = events(&mut v);
    assert_eq!(blocked_frames(&ev), ["https://b.test/result?x=1"]);
    assert!(!navigated(&ev));
    assert!(!requested(&mock, "https://b.test/result?x=1"));
    assert_eq!(url(&v), "https://a.test/page");

    // An `http` frame of an `https` page is blockable mixed content.
    let mock = self::mock("", &form("action=http://a.test/result target=f", ""));
    let mut v = open(&mock, false);
    click(&mut v, 160.0, 10.0);
    let ev = events(&mut v);
    assert!(!navigated(&ev), "{ev:?}");
    assert_eq!(blocked_frames(&ev), ["http://a.test/result?x=1"]);
    assert!(!requested(&mock, "http://a.test/result?x=1"));
    assert_eq!(url(&v), "https://a.test/page");
}

#[test]
fn script_submissions_route_the_same_way() {
    big_stack(|| {
        let body = "<form id=a action=/result><input type=hidden name=x value=1>\
             <button id=b formtarget=f>go</button></form>";
        for code in [
            "a.requestSubmit(b)",
            "a.target='f';a.submit()",
            "a.target='f';a.requestSubmit()",
            "b.click()",
        ] {
            let mock = mock("", body);
            let mut v = open(&mock, true);
            assert!(v.evaluate_script(&format!(
                "const a=document.querySelector('#a'),b=document.querySelector('#b');{code}"
            )));
            let ev = events(&mut v);
            in_frame(&mut v, &mock, &ev);
        }
        // A target the script changes after `requestSubmit` returned is not used.
        let mock = mock("", body);
        let mut v = open(&mock, true);
        assert!(v.evaluate_script(
            "const a=document.querySelector('#a');a.requestSubmit();a.target='f'"
        ));
        let ev = events(&mut v);
        in_view(&mut v, &ev, "https://a.test/result?x=1");
    });
}

// ---- sandboxed frames: link navigations ------------------------------------------------------

/// A page with a frame whose `sandbox` attribute holds `tokens` (`None`: no attribute) and
/// whose link has `attrs`, and a sibling frame `s` below it.
fn sandboxed(tokens: Option<&str>, attrs: &str) -> (View, Arc<MockFetcher>) {
    let mock = Arc::new(MockFetcher::new());
    let sandbox = tokens.map_or(String::new(), |t| format!("sandbox='{t}'"));
    let page = doc(&format!(
        "{}{}",
        iframe(&format!("{sandbox} src=/one")),
        iframe("name=s src=/red")
    ));
    for (url, body) in [
        ("https://a.test/page", page),
        ("https://a.test/one", linked("red", attrs)),
        ("https://a.test/red", solid("red")),
        ("https://a.test/next", solid("blue")),
    ] {
        mock.respond(url, 200, &[("Content-Type", "text/html")], body.as_bytes());
    }
    let engine = Engine::new(EngineConfig::default());
    let mut v = engine.create_view_with(
        ViewConfig {
            width: 300,
            height: 300,
            scale_factor: 1.0,
        },
        ViewServices {
            delegate: Box::new(AllowAll),
            fetcher: Some(mock.clone()),
            policy: None,
        },
    );
    v.set_load_mode(LoadMode::Immediate);
    v.load_url("https://a.test/page");
    settle(&mut v);
    v.drain_events();
    (v, mock)
}

#[test]
fn a_sandboxed_frame_navigates_the_view_only_with_allow_top_navigation() {
    for (tokens, allowed) in [
        ("", false),
        ("allow-scripts allow-same-origin allow-popups", false),
        ("allow-top-navigation", true),
        ("allow-top-navigation-by-user-activation", true),
    ] {
        for target in ["_top", "_parent"] {
            let (mut v, mock) = sandboxed(Some(tokens), &format!("href=/next target={target}"));
            click(&mut v, 10.0, 10.0);
            let ev = events(&mut v);
            assert_eq!(navigated(&ev), allowed, "{tokens} {target}: {ev:?}");
            assert_eq!(requested(&mock, "https://a.test/next"), allowed);
            let want = if allowed {
                "https://a.test/next"
            } else {
                "https://a.test/page"
            };
            assert_eq!(url(&v), want, "{tokens} {target}");
        }
    }
}

#[test]
fn a_sandboxed_frame_navigates_itself_but_not_a_sibling() {
    let (mut v, mock) = sandboxed(Some(""), "href=/next");
    click(&mut v, 10.0, 10.0);
    let ev = events(&mut v);
    assert!(!navigated(&ev));
    assert!(requested(&mock, "https://a.test/next"));
    assert_px(&v.render(), 50, 50, BLUE);

    let (mut v, mock) = sandboxed(Some("allow-top-navigation"), "href=/next target=s");
    click(&mut v, 10.0, 10.0);
    let ev = events(&mut v);
    assert!(!navigated(&ev));
    assert!(!requested(&mock, "https://a.test/next"));
    assert_px(&v.render(), 50, 150, RED);
    // The same link of a frame without a sandbox navigates the sibling.
    let (mut v, mock) = sandboxed(None, "href=/next target=s");
    click(&mut v, 10.0, 10.0);
    let ev = events(&mut v);
    assert!(!navigated(&ev));
    assert!(requested(&mock, "https://a.test/next"));
    assert_px(&v.render(), 50, 150, BLUE);
}

#[test]
fn a_sandboxed_frame_opens_a_new_view_only_if_the_popup_may_escape_the_sandbox() {
    // A new view carries no sandbox flags: `allow-popups` alone is not enough.
    for (tokens, allowed) in [
        ("", false),
        ("allow-popups", false),
        ("allow-popups-to-escape-sandbox", false),
        ("allow-popups allow-popups-to-escape-sandbox", true),
    ] {
        let (mut v, _) = sandboxed(Some(tokens), "href=/next target=_blank");
        click(&mut v, 10.0, 10.0);
        let ev = events(&mut v);
        let opened = ev
            .iter()
            .any(|e| matches!(e, ViewEvent::OpenInNewViewRequested { .. }));
        assert_eq!(opened, allowed, "{tokens}: {ev:?}");
        let (mut v, _) = sandboxed(Some(tokens), "href=/next");
        click_with(
            &mut v,
            10.0,
            10.0,
            PointerButton::Middle,
            Modifiers::default(),
        );
        let ev = events(&mut v);
        let opened = ev
            .iter()
            .any(|e| matches!(e, ViewEvent::OpenInNewViewRequested { .. }));
        assert_eq!(opened, allowed, "{tokens} middle click: {ev:?}");
        assert_eq!(url(&v), "https://a.test/page");
    }
}

#[test]
fn a_nested_frame_inherits_the_sandbox_of_its_parent() {
    // page > sandboxed outer (allow-top-navigation) > inner without its own sandbox.
    let inner = linked("red", "href=/next target=_top").replace('\'', "&#39;");
    let outer = doc(&iframe(&format!("srcdoc='{inner}'")));
    for (tokens, allowed) in [("", false), ("allow-top-navigation", true)] {
        let mock = Arc::new(MockFetcher::new());
        let page = doc(&iframe(&format!("sandbox='{tokens}' src=/outer")));
        for (url, body) in [
            ("https://a.test/page", page),
            ("https://a.test/outer", outer.clone()),
            ("https://a.test/next", solid("blue")),
        ] {
            mock.respond(url, 200, &[("Content-Type", "text/html")], body.as_bytes());
        }
        let engine = Engine::new(EngineConfig::default());
        let mut v = engine.create_view_with(
            ViewConfig {
                width: 300,
                height: 300,
                scale_factor: 1.0,
            },
            ViewServices {
                delegate: Box::new(AllowAll),
                fetcher: Some(mock.clone()),
                policy: None,
            },
        );
        v.set_load_mode(LoadMode::Immediate);
        v.load_url("https://a.test/page");
        settle(&mut v);
        assert_px(&v.render(), 50, 50, RED);
        v.drain_events();
        click(&mut v, 10.0, 10.0);
        let ev = events(&mut v);
        assert_eq!(navigated(&ev), allowed, "{tokens}: {ev:?}");
    }
}

/// A page with a frame `login` (same origin, red) and a frame from `frame_origin` (top) whose
/// link targets `login`.
fn named(frame_origin: &str) -> (View, Arc<MockFetcher>) {
    let mock = Arc::new(MockFetcher::new());
    let page = doc(&format!(
        "{}{}",
        iframe(&format!("src={frame_origin}/ad")),
        iframe("name=login src=/login")
    ));
    for (url, body) in [
        ("https://a.test/page".to_owned(), page),
        (
            format!("{frame_origin}/ad"),
            linked("red", "href=https://a.test/next target=login"),
        ),
        ("https://a.test/login".to_owned(), solid("red")),
        ("https://a.test/next".to_owned(), solid("blue")),
    ] {
        mock.respond(&url, 200, &[("Content-Type", "text/html")], body.as_bytes());
    }
    let engine = Engine::new(EngineConfig::default());
    let mut v = engine.create_view_with(
        ViewConfig {
            width: 300,
            height: 300,
            scale_factor: 1.0,
        },
        ViewServices {
            delegate: Box::new(AllowAll),
            fetcher: Some(mock.clone()),
            policy: None,
        },
    );
    v.set_load_mode(LoadMode::Immediate);
    v.load_url("https://a.test/page");
    settle(&mut v);
    let f = v.render();
    assert_px(&f, 50, 50, RED);
    assert_px(&f, 50, 150, RED);
    v.drain_events();
    (v, mock)
}

#[test]
fn a_cross_origin_frame_cannot_navigate_another_frame_by_name() {
    let (mut v, mock) = named("https://ads.test");
    click(&mut v, 10.0, 10.0);
    let ev = events(&mut v);
    assert!(!navigated(&ev), "{ev:?}");
    assert!(!requested(&mock, "https://a.test/next"));
    let f = v.render();
    assert_px(&f, 50, 50, RED);
    assert_px(&f, 50, 150, RED);
    assert_eq!(url(&v), "https://a.test/page");
}

#[test]
fn a_same_origin_frame_navigates_another_frame_by_name() {
    let (mut v, mock) = named("https://a.test");
    click(&mut v, 10.0, 10.0);
    let ev = events(&mut v);
    assert!(!navigated(&ev), "{ev:?}");
    assert!(requested(&mock, "https://a.test/next"));
    let f = v.render();
    assert_px(&f, 50, 50, RED);
    assert_px(&f, 50, 150, BLUE);
}
