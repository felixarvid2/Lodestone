//! Forms inside frame documents and `POST` into frames (`lodestone::submit`): a frame's submit
//! button, Enter in its fields and Enter or Space on its buttons submit its forms under the
//! frame's own CSP `form-action` and the `allow-forms` sandbox flag; the target follows the
//! frame link rules; a `POST` that loads in a frame carries its body and the submitting
//! document's `Origin` once (a later load of the frame is a `GET`); `<base target>` applies to
//! links and forms of the page and of frames. Every fetch goes to a `MockFetcher`.

use std::sync::Arc;
use std::time::{Duration, Instant};

use lode_net::{Method, MockFetcher};
use lodestone::{
    AllowAll, Destination, Engine, EngineConfig, FetchRequest, Frame, InputEvent, Key, LoadMode,
    Modifiers, PointerButton, SubmissionBlocked, Url, View, ViewConfig, ViewEvent, ViewServices,
};

const RED: [u8; 4] = [255, 0, 0, 255];
const BLUE: [u8; 4] = [0, 0, 255, 255];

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

/// A frame document: red, with a form (`x=1`) whose 50 x 50 submit button is at its top left.
fn form_doc(head: &str, form_attrs: &str) -> String {
    doc(&format!(
        "{head}<body style='background:red'><form {form_attrs}><input type=hidden name=x value=1>\
         <button style='display:block;width:50px;height:50px;border:0'>go</button></form>"
    ))
}

/// A borderless 100 x 100 iframe at the top left of the page.
fn iframe(attrs: &str) -> String {
    format!("<iframe {attrs} style='border:0;width:100px;height:100px;display:block'></iframe>")
}

/// The page `https://a.test/page` (`body`), and blue results at `a.test` and `b.test`.
/// A document a test serves: URL, extra headers and body.
type Served<'a> = (&'a str, &'a [(&'a str, &'a str)], String);

fn mock(body: &str, extra: &[Served<'_>]) -> Arc<MockFetcher> {
    let mock = Arc::new(MockFetcher::new());
    let html = [("Content-Type", "text/html")];
    mock.respond("https://a.test/page", 200, &html, doc(body).as_bytes());
    for url in [
        "https://a.test/result",
        "https://a.test/result?x=1",
        "https://b.test/result",
        "https://b.test/result?x=1",
        "https://b.test/result?x=Zabc%21",
    ] {
        mock.respond(url, 200, &html, solid("blue").as_bytes());
    }
    for (url, headers, body) in extra {
        let mut all = html.to_vec();
        all.extend_from_slice(headers);
        mock.respond(url, 200, &all, body.as_bytes());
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

fn click(v: &mut View, x: f32, y: f32) {
    let (button, modifiers) = (PointerButton::Primary, Modifiers::default());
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

fn key(v: &mut View, key: Key) {
    for pressed in [true, false] {
        v.send_input(InputEvent::Key {
            key,
            modifiers: Modifiers::default(),
            pressed,
        });
    }
}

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

fn blocked(ev: &[ViewEvent]) -> Vec<SubmissionBlocked> {
    ev.iter()
        .filter_map(|e| match e {
            ViewEvent::FormSubmissionBlocked { reason, .. } => Some(reason.clone()),
            _ => None,
        })
        .collect()
}

fn calls_to(mock: &MockFetcher, path: &str) -> Vec<FetchRequest> {
    mock.calls()
        .into_iter()
        .filter(|c| c.url.path() == path)
        .collect()
}

fn url(v: &View) -> &str {
    v.url().map(Url::as_str).unwrap_or("")
}

/// The frame (and not the view) now shows the blue result.
#[track_caller]
fn frame_blue(v: &mut View, ev: &[ViewEvent]) {
    assert!(!navigated(ev), "{ev:?}");
    assert_eq!(url(v), "https://a.test/page");
    assert_px(&v.render(), 50, 50, BLUE);
}

/// A page whose frame `f` (`frame_attrs`) shows `frame_body` from `frame_url`.
fn framed(frame_attrs: &str, frame_url: &str, frame_body: String) -> (View, Arc<MockFetcher>) {
    framed_with(frame_attrs, frame_url, &[], frame_body)
}

fn framed_with(
    frame_attrs: &str,
    frame_url: &str,
    headers: &[(&str, &str)],
    frame_body: String,
) -> (View, Arc<MockFetcher>) {
    let page = iframe(&format!("name=f src={frame_url} {frame_attrs}"));
    let mock = self::mock(&page, &[(frame_url, headers, frame_body)]);
    let v = open(&mock, false);
    (v, mock)
}

#[test]
fn a_submit_button_in_a_frame_submits_its_form_in_the_frame() {
    let (mut v, mock) = framed("", "https://a.test/frame", form_doc("", "action=/result"));
    click(&mut v, 10.0, 10.0);
    let ev = events(&mut v);
    frame_blue(&mut v, &ev);
    let calls = calls_to(&mock, "/result");
    assert_eq!(calls.len(), 1, "{calls:?}");
    assert_eq!(calls[0].url.as_str(), "https://a.test/result?x=1");
    assert_eq!(calls[0].destination, Destination::Frame);
    assert_eq!(calls[0].method, Method::Get);
    // The frame's document is the referrer.
    assert_eq!(
        calls[0].referrer.as_ref().map(Url::as_str),
        Some("https://a.test/frame")
    );
}

#[test]
fn a_frames_form_submits_dirname_entries() {
    let frame_body = doc(
        "<style>.r{direction:rtl}</style><body style='background:red'>\
         <form action=/result>\
         <input type=text name=x value=1 dirname=x.dir class=r style='display:none'>\
         <button style='display:block;width:50px;height:50px;border:0'>go</button></form>",
    );
    let page = iframe("name=f src=https://a.test/frame");
    let mock = mock(
        &page,
        &[
            ("https://a.test/frame", &[], frame_body),
            ("https://a.test/result?x=1&x.dir=rtl", &[], solid("blue")),
        ],
    );
    let mut v = open(&mock, false);
    click(&mut v, 10.0, 10.0);
    let ev = events(&mut v);
    frame_blue(&mut v, &ev);
    let calls = calls_to(&mock, "/result");
    assert_eq!(calls.len(), 1, "{calls:?}");
    assert_eq!(calls[0].url.as_str(), "https://a.test/result?x=1&x.dir=rtl");
    assert_eq!(calls[0].method, Method::Get);
}

#[test]
fn a_frames_post_carries_dirname_entries() {
    let frame_body = doc("<body style='background:red'>\
         <form action=/result method=post enctype='multipart/form-data'>\
         <div dir=rtl><input type=text name=x value=1 dirname=x.dir style='display:none'></div>\
         <button style='display:block;width:50px;height:50px;border:0'>go</button></form>");
    let page = iframe("name=f src=https://a.test/frame");
    let mock = mock(
        &page,
        &[
            ("https://a.test/frame", &[], frame_body),
            ("https://a.test/result", &[], solid("blue")),
        ],
    );
    let mut v = open(&mock, false);
    click(&mut v, 10.0, 10.0);
    let ev = events(&mut v);
    frame_blue(&mut v, &ev);
    let calls = calls_to(&mock, "/result");
    assert_eq!(calls.len(), 1, "{calls:?}");
    assert_eq!(calls[0].method, Method::Post);
    let body = String::from_utf8_lossy(calls[0].body.as_ref().unwrap()).into_owned();
    assert!(
        body.contains("name=\"x\"") && body.contains("name=\"x.dir\""),
        "{body}"
    );
    assert!(body.contains("\r\n\r\nrtl\r\n"), "{body}");
}

#[test]
fn a_sandboxed_frame_submits_only_with_allow_forms() {
    let (mut v, mock) = framed(
        "sandbox",
        "https://a.test/frame",
        form_doc("", "action=/result"),
    );
    click(&mut v, 10.0, 10.0);
    let ev = events(&mut v);
    assert_eq!(blocked(&ev), [SubmissionBlocked::Sandboxed]);
    assert!(calls_to(&mock, "/result").is_empty());
    assert_px(&v.render(), 50, 50, RED);

    // Inherited: a frame inside a sandbox without `allow-forms` cannot submit either.
    let inner = doc(&iframe("src=/frame"));
    let mock = self::mock(
        &iframe("src=/outer sandbox='allow-same-origin'"),
        &[
            ("https://a.test/outer", &[], inner),
            ("https://a.test/frame", &[], form_doc("", "action=/result")),
        ],
    );
    let mut v = open(&mock, false);
    click(&mut v, 10.0, 10.0);
    let ev = events(&mut v);
    assert_eq!(blocked(&ev), [SubmissionBlocked::Sandboxed]);
    assert!(calls_to(&mock, "/result").is_empty());

    let (mut v, mock) = framed(
        "sandbox=allow-forms",
        "https://a.test/frame",
        form_doc("", "action=/result"),
    );
    click(&mut v, 10.0, 10.0);
    let ev = events(&mut v);
    frame_blue(&mut v, &ev);
    assert_eq!(calls_to(&mock, "/result").len(), 1);
}

#[test]
fn the_frames_own_form_action_applies() {
    let (mut v, mock) = framed_with(
        "",
        "https://a.test/frame",
        &[("Content-Security-Policy", "form-action 'none'")],
        form_doc("", "action=/result"),
    );
    click(&mut v, 10.0, 10.0);
    let ev = events(&mut v);
    assert_eq!(blocked(&ev), [SubmissionBlocked::ContentSecurityPolicy]);
    assert!(calls_to(&mock, "/result").is_empty());
    assert_px(&v.render(), 50, 50, RED);

    // The page's policy is not the frame's: a page `form-action 'none'` does not stop it.
    let page = format!(
        "<meta http-equiv=Content-Security-Policy content=\"form-action 'none'\">{}",
        iframe("src=/frame")
    );
    let mock = self::mock(
        &page,
        &[("https://a.test/frame", &[], form_doc("", "action=/result"))],
    );
    let mut v = open(&mock, false);
    click(&mut v, 10.0, 10.0);
    let ev = events(&mut v);
    frame_blue(&mut v, &ev);
}

#[test]
fn a_post_in_a_frame_carries_its_body_and_origin_once() {
    let (mut v, mock) = framed(
        "",
        "https://b.test/frame",
        form_doc("", "action=/result method=post"),
    );
    click(&mut v, 10.0, 10.0);
    let ev = events(&mut v);
    frame_blue(&mut v, &ev);
    let calls = calls_to(&mock, "/result");
    assert_eq!(calls.len(), 1, "{calls:?}");
    let post = &calls[0];
    assert_eq!(post.url.as_str(), "https://b.test/result");
    assert_eq!(post.method, Method::Post);
    assert_eq!(post.destination, Destination::Frame);
    assert_eq!(post.body.as_deref(), Some(&b"x=1"[..]));
    assert_eq!(
        post.content_type.as_deref(),
        Some("application/x-www-form-urlencoded")
    );
    // The frame's origin, not the page's.
    assert_eq!(post.origin_header().as_deref(), Some("https://b.test"));

    // The body is never sent again: later renderings, a resize and pumps reload nothing.
    v.resize(ViewConfig {
        width: 280,
        height: 280,
        scale_factor: 1.0,
    });
    let _ = events(&mut v);
    let _ = events(&mut v);
    let posts: Vec<_> = calls_to(&mock, "/result")
        .into_iter()
        .filter(|c| c.method == Method::Post)
        .collect();
    assert_eq!(posts.len(), 1, "{posts:?}");
}

#[test]
fn an_opaque_sandboxed_frame_posts_with_a_null_origin() {
    let (mut v, mock) = framed(
        "sandbox=allow-forms",
        "https://a.test/frame",
        form_doc("", "action=/result method=post"),
    );
    click(&mut v, 10.0, 10.0);
    let ev = events(&mut v);
    frame_blue(&mut v, &ev);
    let calls = calls_to(&mock, "/result");
    assert_eq!(calls.len(), 1, "{calls:?}");
    assert_eq!(calls[0].origin_header().as_deref(), Some("null"));
}

#[test]
fn a_page_post_targeting_a_frame_loads_there_with_the_pages_origin() {
    let page = format!(
        "{}<form action=https://b.test/result method=post target=f>\
         <input type=hidden name=x value=1>\
         <button style='position:absolute;left:150px;top:0;width:50px;height:50px;border:0'>go</button></form>",
        iframe("name=f src=/frame")
    );
    let mock = self::mock(&page, &[("https://a.test/frame", &[], solid("red"))]);
    let mut v = open(&mock, false);
    click(&mut v, 160.0, 10.0);
    let ev = events(&mut v);
    frame_blue(&mut v, &ev);
    let calls = calls_to(&mock, "/result");
    assert_eq!(calls.len(), 1, "{calls:?}");
    assert_eq!(calls[0].method, Method::Post);
    assert_eq!(calls[0].destination, Destination::Frame);
    assert_eq!(calls[0].body.as_deref(), Some(&b"x=1"[..]));
    assert_eq!(calls[0].origin_header().as_deref(), Some("https://a.test"));
}

#[test]
fn a_frame_form_reaches_the_view_only_as_its_links_do() {
    // Unsandboxed: `_top` navigates the view, with the frame's origin on the `POST`.
    let (mut v, mock) = framed(
        "",
        "https://b.test/frame",
        form_doc("", "action=/result method=post target=_top"),
    );
    click(&mut v, 10.0, 10.0);
    let ev = events(&mut v);
    assert!(navigated(&ev), "{ev:?}");
    assert_eq!(url(&v), "https://b.test/result");
    let calls = calls_to(&mock, "/result");
    assert_eq!(calls.len(), 1, "{calls:?}");
    assert_eq!(calls[0].destination, Destination::Document);
    assert_eq!(calls[0].method, Method::Post);
    assert_eq!(calls[0].origin_header().as_deref(), Some("https://b.test"));

    for (sandbox, target, allowed) in [
        ("allow-forms", "_top", false),
        ("allow-forms", "_parent", false),
        ("allow-forms allow-top-navigation", "_top", true),
        (
            "allow-forms allow-top-navigation-by-user-activation",
            "_top",
            true,
        ),
        ("allow-forms", "_blank", false),
        ("allow-forms allow-popups", "_blank", false),
        (
            "allow-forms allow-popups allow-popups-to-escape-sandbox",
            "_blank",
            false,
        ),
        (
            "allow-forms allow-popups allow-popups-to-escape-sandbox allow-top-navigation",
            "_blank",
            true,
        ),
    ] {
        let (mut v, mock) = framed(
            &format!("sandbox='{sandbox}'"),
            "https://a.test/frame",
            form_doc("", &format!("action=/result target={target}")),
        );
        click(&mut v, 10.0, 10.0);
        let ev = events(&mut v);
        assert_eq!(navigated(&ev), allowed, "{sandbox} {target}: {ev:?}");
        assert_eq!(
            !calls_to(&mock, "/result").is_empty(),
            allowed,
            "{sandbox} {target}"
        );
        assert!(
            !ev.iter()
                .any(|e| matches!(e, ViewEvent::OpenInNewViewRequested { .. })),
            "{sandbox} {target}: {ev:?}"
        );
    }
}

#[test]
fn a_frame_form_names_only_frames_it_is_familiar_with() {
    // A cross-origin frame cannot submit into the page's frame `login`; a same-origin one can.
    for (origin, allowed) in [("https://ads.test", false), ("https://a.test", true)] {
        let page = format!(
            "{}{}",
            iframe(&format!("src={origin}/ad")),
            iframe("name=login src=/login")
        );
        let mock = self::mock(
            &page,
            &[
                (
                    &format!("{origin}/ad"),
                    &[],
                    form_doc("", "action=https://a.test/result target=login"),
                ),
                ("https://a.test/login", &[], solid("red")),
            ],
        );
        let mut v = open(&mock, false);
        click(&mut v, 10.0, 10.0);
        let ev = events(&mut v);
        assert!(!navigated(&ev), "{ev:?}");
        assert_eq!(!calls_to(&mock, "/result").is_empty(), allowed, "{origin}");
        let f = v.render();
        assert_px(&f, 50, 50, RED);
        assert_px(&f, 50, 150, if allowed { BLUE } else { RED });
    }
}

#[test]
fn enter_in_a_frames_field_submits_implicitly() {
    let body = doc("<body style='background:red'><form action=/result>\
         <input name=x value=1 style='display:block;width:50px;height:50px;border:0;padding:0;background:red'></form>");
    let (mut v, mock) = framed("", "https://a.test/frame", body);
    click(&mut v, 10.0, 10.0);
    let _ = events(&mut v);
    assert!(calls_to(&mock, "/result").is_empty());
    key(&mut v, Key::Enter);
    let ev = events(&mut v);
    frame_blue(&mut v, &ev);
    assert_eq!(calls_to(&mock, "/result").len(), 1);

    // Space on a focused submit button clicks it.
    let (mut v, mock) = framed("", "https://a.test/frame", form_doc("", "action=/result"));
    key(&mut v, Key::Tab);
    let _ = events(&mut v);
    assert!(calls_to(&mock, "/result").is_empty());
    key(&mut v, Key::Space);
    let ev = events(&mut v);
    frame_blue(&mut v, &ev);
    assert_eq!(calls_to(&mock, "/result").len(), 1);
}

#[test]
fn base_target_applies_to_forms_and_links_of_the_page() {
    let page = format!(
        "<base target=f>{}<form action=/result><input type=hidden name=x value=1>\
         <button style='position:absolute;left:150px;top:0;width:50px;height:50px;border:0'>go</button></form>",
        iframe("name=f src=/frame")
    );
    let mock = self::mock(&page, &[("https://a.test/frame", &[], solid("red"))]);
    let mut v = open(&mock, false);
    click(&mut v, 160.0, 10.0);
    let ev = events(&mut v);
    frame_blue(&mut v, &ev);

    let page = format!(
        "<base target=f>{}<a href=/result style='position:absolute;left:150px;top:0;width:50px;height:50px;display:block'>x</a>",
        iframe("name=f src=/frame")
    );
    let mock = self::mock(&page, &[("https://a.test/frame", &[], solid("red"))]);
    let mut v = open(&mock, false);
    click(&mut v, 160.0, 10.0);
    let ev = events(&mut v);
    frame_blue(&mut v, &ev);

    // The element's own `target` wins over the base's.
    let page = format!(
        "<base target=f>{}<a href=/result target=_self style='position:absolute;left:150px;top:0;width:50px;height:50px;display:block'>x</a>",
        iframe("name=f src=/frame")
    );
    let mock = self::mock(&page, &[("https://a.test/frame", &[], solid("red"))]);
    let mut v = open(&mock, false);
    click(&mut v, 160.0, 10.0);
    let ev = events(&mut v);
    assert!(navigated(&ev), "{ev:?}");
    assert_eq!(url(&v), "https://a.test/result");
}

#[test]
fn base_target_applies_to_forms_and_links_of_a_frame() {
    let (mut v, _) = framed(
        "",
        "https://a.test/frame",
        form_doc("<base target=_top>", "action=/result"),
    );
    click(&mut v, 10.0, 10.0);
    let ev = events(&mut v);
    assert!(navigated(&ev), "{ev:?}");
    assert_eq!(url(&v), "https://a.test/result?x=1");

    let body = doc("<base target=_top><body style='background:red'>\
         <a href=/result style='display:block;width:50px;height:50px'>x</a>");
    let (mut v, _) = framed("", "https://a.test/frame", body);
    click(&mut v, 10.0, 10.0);
    let ev = events(&mut v);
    assert!(navigated(&ev), "{ev:?}");
    assert_eq!(url(&v), "https://a.test/result");
}

fn big_stack(body: impl FnOnce() + Send + 'static) {
    std::thread::Builder::new()
        .stack_size(256 << 20)
        .spawn(body)
        .expect("script thread")
        .join()
        .unwrap_or_else(|e| std::panic::resume_unwind(e));
}

/// A frame (`frame_attrs`) whose script calls `requestSubmit()` on a form with `form_attrs`.
fn scripted(frame_attrs: &str, form_attrs: &str) -> (View, Arc<MockFetcher>) {
    scripted_at("https://a.test/frame", frame_attrs, form_attrs)
}

fn scripted_at(frame_url: &str, frame_attrs: &str, form_attrs: &str) -> (View, Arc<MockFetcher>) {
    let body = doc(&format!(
        "<body style='background:red'><form {form_attrs}><input type=hidden name=x value=1></form>\
         <script>document.forms[0].requestSubmit()</script>"
    ));
    let page = iframe(&format!("name=f src={frame_url} {frame_attrs}"));
    let mock = mock(&page, &[(frame_url, &[], body)]);
    let engine = Engine::new(EngineConfig {
        scripting: true,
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
    (v, mock)
}

#[test]
fn request_submit_from_a_frame_script_submits_under_the_frames_rules() {
    big_stack(|| {
        let (mut v, mock) = scripted("", "action=/result method=post");
        let _ = events(&mut v);
        assert_eq!(url(&v), "https://a.test/page");
        assert_px(&v.render(), 50, 50, BLUE);
        let calls = calls_to(&mock, "/result");
        assert_eq!(calls.len(), 1, "{calls:?}");
        assert_eq!(calls[0].method, Method::Post);
        assert_eq!(calls[0].origin_header().as_deref(), Some("https://a.test"));

        // Without `allow-forms` nothing is sent.
        let (mut v, mock) = scripted("sandbox=allow-scripts", "action=/result");
        let mut ev = v.drain_events();
        ev.extend(events(&mut v));
        assert!(
            blocked(&ev).contains(&SubmissionBlocked::Sandboxed),
            "{ev:?}"
        );
        assert!(calls_to(&mock, "/result").is_empty());

        // A script has no user activation: `_top` needs plain `allow-top-navigation`.
        let (mut v, mock) = scripted(
            "sandbox='allow-scripts allow-forms allow-top-navigation-by-user-activation'",
            "action=/result target=_top",
        );
        let _ = events(&mut v);
        assert_eq!(url(&v), "https://a.test/page");
        assert!(calls_to(&mock, "/result").is_empty());
        let (mut v, _) = scripted(
            "sandbox='allow-scripts allow-forms allow-top-navigation'",
            "action=/result target=_top",
        );
        let _ = events(&mut v);
        assert_eq!(url(&v), "https://a.test/result?x=1");
    });
}

#[test]
fn a_frame_posts_redirects_stay_under_the_submitters_form_action() {
    let page = format!(
        "<meta http-equiv=Content-Security-Policy content=\"form-action 'self'\">{}\
         <form action=/redirect method=post target=f><input type=hidden name=x value=1>\
         <button style='position:absolute;left:150px;top:0;width:50px;height:50px;border:0'>go</button></form>",
        iframe("name=f src=/frame")
    );
    let mock = mock(&page, &[("https://a.test/frame", &[], solid("red"))]);
    mock.respond(
        "https://a.test/redirect",
        307,
        &[("Location", "https://b.test/result")],
        b"",
    );
    let mut v = open(&mock, false);
    click(&mut v, 160.0, 10.0);
    let _ = events(&mut v);
    assert_eq!(calls_to(&mock, "/redirect").len(), 1);
    // The hop is refused: the frame is left empty (a blocked navigation), nothing reaches b.test.
    assert!(calls_to(&mock, "/result").is_empty());
    assert_eq!(url(&v), "https://a.test/page");
}

#[test]
fn a_cross_origin_frames_script_cannot_submit_to_the_view() {
    big_stack(|| {
        // No user activation: an unsandboxed frame of another origin cannot navigate the view.
        let (mut v, mock) = scripted_at("https://b.test/frame", "", "action=/result target=_top");
        let _ = events(&mut v);
        assert_eq!(url(&v), "https://a.test/page");
        assert!(calls_to(&mock, "/result").is_empty());
        // A same-origin frame can, and either can still submit into itself.
        let (mut v, _) = scripted_at("https://a.test/frame", "", "action=/result target=_top");
        let _ = events(&mut v);
        assert_eq!(url(&v), "https://a.test/result?x=1");
        let (mut v, mock) = scripted_at("https://b.test/frame", "", "action=/result");
        let _ = events(&mut v);
        assert_eq!(url(&v), "https://a.test/page");
        assert_eq!(calls_to(&mock, "/result").len(), 1);
    });
}

#[test]
fn a_canceled_submit_event_in_a_frame_sends_nothing() {
    big_stack(|| {
        for (cancel, want) in [(true, 0), (false, 1)] {
            let body = form_doc("", "action=/result method=post").replace(
                "</form>",
                &format!(
                    "</form><script>document.forms[0].addEventListener('submit', \
                     e => {{ if ({cancel}) e.preventDefault(); }})</script>"
                ),
            );
            let page = iframe("name=f src=https://a.test/frame");
            let mock = mock(&page, &[("https://a.test/frame", &[], body)]);
            let mut v = open(&mock, true);
            click(&mut v, 10.0, 10.0);
            let _ = events(&mut v);
            let _ = events(&mut v);
            let posts: Vec<_> = calls_to(&mock, "/result")
                .into_iter()
                .filter(|c| c.method == Method::Post)
                .collect();
            assert_eq!(posts.len(), want, "cancel {cancel}: {posts:?}");
        }
    });
}

#[test]
fn a_frames_post_to_the_view_follows_the_frames_form_action_on_redirects() {
    let (mut v, mock) = framed_with(
        "",
        "https://b.test/frame",
        &[("Content-Security-Policy", "form-action 'self'")],
        form_doc("", "action=/redirect method=post target=_top"),
    );
    mock.respond(
        "https://b.test/redirect",
        307,
        &[("Location", "https://a.test/result")],
        b"",
    );
    click(&mut v, 10.0, 10.0);
    let _ = events(&mut v);
    // The page has no policy; the frame's forbids the hop to a.test.
    assert_eq!(calls_to(&mock, "/redirect").len(), 1);
    assert!(calls_to(&mock, "/result").is_empty(), "{:?}", mock.calls());
    assert_ne!(url(&v), "https://a.test/result");
}

#[test]
fn a_post_into_a_frame_on_the_worker_pool_is_sent_once() {
    let page = iframe("name=f src=/frame");
    let mock = mock(
        &page,
        &[(
            "https://a.test/frame",
            &[],
            form_doc("", "action=/result method=post"),
        )],
    );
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
    v.set_load_mode(LoadMode::Deferred);
    v.load_url("https://a.test/page");
    for _ in 0..5 {
        settle(&mut v);
        let _ = v.render();
    }
    assert_px(&v.render(), 50, 50, RED);
    click(&mut v, 10.0, 10.0);
    for _ in 0..5 {
        let _ = events(&mut v);
    }
    assert_px(&v.render(), 50, 50, BLUE);
    let posts: Vec<_> = calls_to(&mock, "/result")
        .into_iter()
        .filter(|c| c.method == Method::Post)
        .collect();
    assert_eq!(posts.len(), 1, "{posts:?}");
    assert_eq!(posts[0].body.as_deref(), Some(&b"x=1"[..]));
    assert!(calls_to(&mock, "/result").len() == 1);
}

#[test]
fn an_invalid_form_in_a_frame_does_not_submit() {
    let body = form_doc("", "action=/result").replace(
        "</form>",
        "<input name=y required style=display:none></form>",
    );
    let (mut v, mock) = framed("", "https://a.test/frame", body.clone());
    click(&mut v, 10.0, 10.0);
    let _ = events(&mut v);
    assert!(calls_to(&mock, "/result").is_empty());
    // `novalidate` submits it anyway.
    let body = body.replace("action=/result", "action=/result novalidate");
    let (mut v, mock) = framed("", "https://a.test/frame", body);
    click(&mut v, 10.0, 10.0);
    let _ = events(&mut v);
    assert_eq!(calls_to(&mock, "/result").len(), 1);
}

#[test]
fn a_cross_site_frames_post_gets_no_same_site_cookies() {
    use lode_net::{SiteContext, cookies::site_context};
    // A b.test frame posting into itself, to the page's site: third-party, no cookies.
    let (mut v, mock) = framed(
        "",
        "https://b.test/frame",
        form_doc("", "action=https://a.test/result method=post"),
    );
    click(&mut v, 10.0, 10.0);
    let _ = events(&mut v);
    let calls = calls_to(&mock, "/result");
    assert_eq!(calls.len(), 1, "{calls:?}");
    assert_eq!(site_context(&calls[0]), SiteContext::CrossSite);

    // The same POST from a same-site frame keeps its cookies.
    let (mut v, mock) = framed(
        "",
        "https://a.test/frame",
        form_doc("", "action=https://a.test/result method=post"),
    );
    click(&mut v, 10.0, 10.0);
    let _ = events(&mut v);
    let calls = calls_to(&mock, "/result");
    assert_eq!(calls.len(), 1, "{calls:?}");
    assert_eq!(site_context(&calls[0]), SiteContext::SameSite);

    // A sandboxed (opaque) same-site frame is cross-site too.
    let (mut v, mock) = framed(
        "sandbox=allow-forms",
        "https://a.test/frame",
        form_doc("", "action=https://a.test/result method=post"),
    );
    click(&mut v, 10.0, 10.0);
    let _ = events(&mut v);
    let calls = calls_to(&mock, "/result");
    assert_eq!(calls.len(), 1, "{calls:?}");
    assert_eq!(site_context(&calls[0]), SiteContext::CrossSite);

    // A b.test frame's POST that navigates the view to a.test: no Strict or Lax cookies.
    let (mut v, mock) = framed(
        "",
        "https://b.test/frame",
        form_doc("", "action=https://a.test/result method=post target=_top"),
    );
    click(&mut v, 10.0, 10.0);
    let _ = events(&mut v);
    let calls = calls_to(&mock, "/result");
    assert_eq!(calls.len(), 1, "{calls:?}");
    assert_eq!(calls[0].destination, Destination::Document);
    assert_eq!(
        site_context(&calls[0]),
        SiteContext::CrossSiteUnsafeNavigation
    );
}

#[test]
fn a_key_on_a_button_a_frame_script_focused_is_not_a_user_activation() {
    big_stack(|| {
        // A cross-origin frame focuses its own submit button; the user's next Space must not
        // navigate the view (the script rules apply), but after the user's Tab it does.
        for user_focus in [false, true] {
            let body = form_doc("", "action=https://a.test/result target=_top").replace(
                "</form>",
                "</form><script>document.querySelector('button').focus()</script>",
            );
            let page = iframe("name=f src=https://b.test/frame");
            let mock = mock(&page, &[("https://b.test/frame", &[], body)]);
            let mut v = open(&mock, true);
            if user_focus {
                key(&mut v, Key::Tab);
                let _ = events(&mut v);
            }
            key(&mut v, Key::Space);
            let _ = events(&mut v);
            let want = if user_focus {
                "https://a.test/result?x=1"
            } else {
                "https://a.test/page"
            };
            assert_eq!(url(&v), want, "user focus {user_focus}");
        }
    });
}

#[test]
fn editing_without_script_keeps_the_frames_submission_policy() {
    for sandbox in ["", "sandbox", "sandbox=allow-forms"] {
        let body = doc(
            "<body style='background:red'><form action=/result><input name=x value=abcd style='display:block;width:100px;height:40px;padding:0;border:0'></form>",
        );
        let (mut v, mock) = framed(sandbox, "https://b.test/frame", body);
        click(&mut v, 1., 10.);
        v.send_input(InputEvent::Text { text: "Z".into() });
        key(&mut v, Key::End);
        key(&mut v, Key::Backspace);
        v.send_input(InputEvent::Paste { text: "!".into() });
        key(&mut v, Key::Enter);
        let ev = events(&mut v);
        let calls = calls_to(&mock, "/result");
        if sandbox == "sandbox" {
            assert!(calls.is_empty());
            assert_eq!(blocked(&ev), [SubmissionBlocked::Sandboxed]);
        } else {
            assert_eq!(calls.len(), 1, "{sandbox} {ev:?}");
            assert_eq!(calls[0].url.as_str(), "https://b.test/result?x=Zabc%21");
        }
    }
}
