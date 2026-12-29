//! Form controls part 3 (submission, reset, `<label>`), end to end through `View` with a
//! `MockFetcher`: the submitted URL and body, the submitter, `formaction` / `formmethod`,
//! implicit submission, redirects after a POST, refused submissions, history and reload.

use std::sync::Arc;
use std::time::{Duration, Instant};

use lode_net::{Method, MockFetcher};
use lodestone::{
    AllowAll, Engine, EngineConfig, FetchRequest, InputEvent, Key, LoadMode, Modifiers, NodeHandle,
    PointerButton, SubmissionBlocked, Url, View, ViewConfig, ViewEvent, ViewServices,
};

const PAGE: &str = "https://example.test/dir/page.html?old=1#frag";

fn u(s: &str) -> Url {
    Url::parse(s).unwrap()
}

fn ok_page(mock: &MockFetcher, url: &str, title: &str) {
    mock.respond(
        url,
        200,
        &[("Content-Type", "text/html")],
        format!("<!DOCTYPE html><title>{title}</title><p>{title}</p>").as_bytes(),
    );
}

fn setup_with(body: &str, mode: LoadMode) -> (View, Arc<MockFetcher>) {
    let mock = Arc::new(MockFetcher::new());
    let engine = Engine::new(EngineConfig::default());
    let mut v = engine.create_view_with(
        ViewConfig {
            width: 400,
            height: 300,
            scale_factor: 1.0,
        },
        ViewServices {
            delegate: Box::new(AllowAll),
            fetcher: Some(mock.clone()),
            policy: None,
        },
    );
    v.load_html(
        &format!(
            "<!DOCTYPE html><style>body{{margin:0}} \
             input:not([type=hidden]),button,textarea,select,label{{display:block}}</style>{body}"
        ),
        u(PAGE),
    );
    v.set_load_mode(mode);
    v.drain_events();
    (v, mock)
}

fn setup(body: &str) -> (View, Arc<MockFetcher>) {
    setup_with(body, LoadMode::Immediate)
}

fn node(v: &mut View, id: &str) -> NodeHandle {
    v.mutate(|e| e.element_by_id(id)).unwrap().unwrap()
}

fn key(v: &mut View, k: Key) {
    for pressed in [true, false] {
        v.send_input(InputEvent::Key {
            key: k,
            modifiers: Modifiers::default(),
            pressed,
        });
    }
}

fn click(v: &mut View, x: f32, y: f32) {
    click_with(v, x, y, Modifiers::default());
}

fn click_with(v: &mut View, x: f32, y: f32, modifiers: Modifiers) {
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

/// A 10 px list box (12 px rows, 1 px border): row `row` centre at y = 7 + 12 * row.
fn click_list_row(v: &mut View, row: f32, modifiers: Modifiers) {
    click_with(v, 20.0, 7.0 + 12.0 * row, modifiers);
}

const LIST_BOX_STYLE: &str = "<style>select{font-size:10px;margin:0}</style>";

fn centre(v: &View, h: NodeHandle) -> (f32, f32) {
    let (mut x0, mut y0, mut x1, mut y1) = (f32::MAX, f32::MAX, 0f32, 0f32);
    for y in 0..300 {
        for x in 0..400 {
            if v.hit_test(x as f32, y as f32).is_some_and(|r| r.node == h) {
                x0 = x0.min(x as f32);
                y0 = y0.min(y as f32);
                x1 = x1.max(x as f32);
                y1 = y1.max(y as f32);
            }
        }
    }
    assert!(x1 > 0.0, "element not hit anywhere");
    ((x0 + x1) / 2.0, (y0 + y1) / 2.0)
}

fn click_on(v: &mut View, id: &str) {
    let h = node(v, id);
    let (x, y) = centre(v, h);
    click(v, x, y);
}

fn type_in(v: &mut View, id: &str, text: &str) {
    click_on(v, id);
    v.send_input(InputEvent::Text { text: text.into() });
}

fn started(events: &[ViewEvent]) -> Vec<Url> {
    events
        .iter()
        .filter_map(|e| match e {
            ViewEvent::NavigationStarted { url, .. } => Some(url.clone()),
            _ => None,
        })
        .collect()
}

fn blocked(events: &[ViewEvent]) -> Vec<SubmissionBlocked> {
    events
        .iter()
        .filter_map(|e| match e {
            ViewEvent::FormSubmissionBlocked { reason, .. } => Some(reason.clone()),
            _ => None,
        })
        .collect()
}

fn calls(mock: &MockFetcher) -> Vec<FetchRequest> {
    mock.calls()
}

#[test]
fn get_submission_replaces_the_query_and_keeps_the_fragment() {
    let (mut v, mock) = setup(
        "<form action='/search?stale=1#top'>\
         <input id=q name=q>\
         <input type=checkbox name=c checked>\
         <select name=s><option value=a>A</option><option value='b c' selected>B</option></select>\
         <input type=hidden name=h value='x&y'>\
         <button id=go name=go value=Go>Go</button></form>",
    );
    ok_page(
        &mock,
        "https://example.test/search?q=a+b%26c+%C3%A9&c=on&s=b+c&h=x%26y&go=Go",
        "R",
    );
    type_in(&mut v, "q", "a b&c é");
    click_on(&mut v, "go");
    let events = v.drain_events();
    let want = "https://example.test/search?q=a+b%26c+%C3%A9&c=on&s=b+c&h=x%26y&go=Go#top";
    assert_eq!(started(&events), vec![u(want)], "{events:?}");
    let seen = calls(&mock);
    assert_eq!(seen.len(), 1);
    assert_eq!(seen[0].method, Method::Get);
    assert!(seen[0].body.is_none());
    assert_eq!(v.url().unwrap().as_str(), want);
    assert_eq!(v.title().as_deref(), Some("R"));
}

#[test]
fn list_box_submits_every_selected_option() {
    // A `multiple` list box submits every selected option, in tree order, skipping disabled
    // ones; a disabled row clicked over does not change the selection.
    let (mut v, mock) = setup(&format!(
        "{LIST_BOX_STYLE}<form action=/s>\
         <select id=s name=s multiple size=4>\
         <option id=a value=1>One<option id=d value=2 disabled>Two\
         <option id=c value=3>Three<option id=e value=4>Four</select>\
         <input type=hidden name=h value=x><button id=go>Go</button></form>"
    ));
    ok_page(&mock, "https://example.test/s?s=1&s=3&h=x", "S");
    click_list_row(&mut v, 0.0, Modifiers::default());
    click_list_row(&mut v, 1.0, Modifiers::default());
    click_list_row(
        &mut v,
        2.0,
        Modifiers {
            ctrl: true,
            ..Modifiers::default()
        },
    );
    click_on(&mut v, "go");
    let events = v.drain_events();
    assert_eq!(
        started(&events),
        vec![u("https://example.test/s?s=1&s=3&h=x")]
    );
    assert_eq!(
        calls(&mock)[0].url.as_str(),
        "https://example.test/s?s=1&s=3&h=x"
    );

    // A Shift + click extends from the anchor, and the keyboard does the same.
    let (mut v, mock) = setup(&format!(
        "{LIST_BOX_STYLE}<form action=/s>\
         <select id=s name=s multiple size=4>\
         <option id=a value=1>One<option id=d value=2 disabled>Two\
         <option id=c value=3>Three<option id=e value=4>Four</select>\
         <button id=go>Go</button></form>"
    ));
    ok_page(&mock, "https://example.test/s?s=1&s=3&s=4", "S");
    click_list_row(&mut v, 0.0, Modifiers::default());
    click_list_row(
        &mut v,
        3.0,
        Modifiers {
            shift: true,
            ..Modifiers::default()
        },
    );
    click_on(&mut v, "go");
    let events = v.drain_events();
    assert_eq!(
        started(&events),
        vec![u("https://example.test/s?s=1&s=3&s=4")]
    );
    assert_eq!(
        calls(&mock)[0].url.as_str(),
        "https://example.test/s?s=1&s=3&s=4"
    );

    let (mut v, mock) = setup(&format!(
        "{LIST_BOX_STYLE}<form action=/k>\
         <select id=s name=s multiple size=4>\
         <option id=a value=1>One<option id=d value=2 disabled>Two\
         <option id=c value=3>Three<option id=e value=4>Four</select>\
         <button id=go>Go</button></form>"
    ));
    ok_page(&mock, "https://example.test/k?s=1&s=3", "K");
    key(&mut v, Key::Tab);
    for (key, shift) in [(Key::ArrowDown, false), (Key::ArrowDown, true)] {
        for pressed in [true, false] {
            v.send_input(InputEvent::Key {
                key,
                modifiers: Modifiers {
                    shift,
                    ..Modifiers::default()
                },
                pressed,
            });
        }
    }
    click_on(&mut v, "go");
    let events = v.drain_events();
    assert_eq!(started(&events), vec![u("https://example.test/k?s=1&s=3")]);
    assert_eq!(
        calls(&mock)[0].url.as_str(),
        "https://example.test/k?s=1&s=3"
    );
}

#[test]
fn single_selection_list_box_submits_one_option_and_none_by_default() {
    // A single-selection list box has no implicit first selection: without one nothing is
    // submitted.
    let (mut v, mock) = setup(&format!(
        "{LIST_BOX_STYLE}<form action=/none>\
         <select id=s name=s size=3>\
         <option id=a value=1>One<option id=b value=2>Two<option id=c value=3>Three</select>\
         <button id=go>Go</button></form>"
    ));
    ok_page(&mock, "https://example.test/none?", "None");
    click_on(&mut v, "go");
    let events = v.drain_events();
    assert_eq!(started(&events), vec![u("https://example.test/none?")]);
    assert_eq!(calls(&mock)[0].url.as_str(), "https://example.test/none?");

    // A click selects one option; a second click, also with Shift or Ctrl, still leaves one.
    let (mut v, mock) = setup(&format!(
        "{LIST_BOX_STYLE}<form action=/one>\
         <select id=s name=s size=3>\
         <option id=a value=1>One<option id=b value=2>Two<option id=c value=3>Three</select>\
         <button id=go>Go</button></form>"
    ));
    ok_page(&mock, "https://example.test/one?s=1", "One");
    click_list_row(&mut v, 2.0, Modifiers::default());
    click_list_row(
        &mut v,
        0.0,
        Modifiers {
            shift: true,
            ..Modifiers::default()
        },
    );
    click_list_row(
        &mut v,
        2.0,
        Modifiers {
            ctrl: true,
            ..Modifiers::default()
        },
    );
    click_on(&mut v, "go");
    let events = v.drain_events();
    assert_eq!(started(&events), vec![u("https://example.test/one?s=3")]);
    assert_eq!(calls(&mock)[0].url.as_str(), "https://example.test/one?s=3");
}

#[test]
fn list_box_selected_attributes_and_post_submit_the_selection() {
    // `selected` attributes supply the default: the last one for a single-selection list box,
    // every enabled one for a `multiple` list box.
    let (mut v, mock) = setup(
        "<form action=/attrs method=post>\
         <select name=s size=3>\
         <option value=1 selected>One<option value=2 selected>Two</select>\
         <select name=m multiple size=3>\
         <option value=a selected>A<option value=b selected disabled>B\
         <option value=c selected>C</select>\
         <button id=go>Go</button></form>",
    );
    ok_page(&mock, "https://example.test/attrs", "P");
    click_on(&mut v, "go");
    let seen = calls(&mock);
    assert_eq!(seen[0].method, Method::Post);
    assert_eq!(
        seen[0].body.as_deref(),
        Some(&b"s=2&m=a&m=c"[..]),
        "every selected option of the list box is submitted"
    );

    // Clicks change what a `POST` submits.
    let (mut v, mock) = setup(&format!(
        "{LIST_BOX_STYLE}<form action=/p method=post>\
         <select id=s name=s multiple size=3>\
         <option value=1 selected>One<option value=2>Two<option value=3 selected>Three</select>\
         <button id=go>Go</button></form>"
    ));
    ok_page(&mock, "https://example.test/p", "P");
    click_list_row(&mut v, 1.0, Modifiers::default());
    click_list_row(
        &mut v,
        2.0,
        Modifiers {
            ctrl: true,
            ..Modifiers::default()
        },
    );
    click_on(&mut v, "go");
    let seen = calls(&mock);
    assert_eq!(
        seen[0].content_type.as_deref(),
        Some("application/x-www-form-urlencoded")
    );
    assert_eq!(seen[0].body.as_deref(), Some(&b"s=2&s=3"[..]));
}

#[test]
fn an_empty_action_is_the_document_url_and_get_is_the_default() {
    let (mut v, mock) = setup("<form><input id=q name=q value=1><button id=go>Go</button></form>");
    ok_page(&mock, "https://example.test/dir/page.html?q=1", "Same");
    click_on(&mut v, "go");
    let events = v.drain_events();
    assert_eq!(
        started(&events),
        vec![u("https://example.test/dir/page.html?q=1#frag")]
    );
    assert_eq!(calls(&mock)[0].method, Method::Get);
}

#[test]
fn post_sends_a_urlencoded_body_with_the_content_type() {
    let (mut v, mock) = setup(
        "<form action=/submit method=POST target=_blank>\
         <input id=a name=a><textarea id=t name=t></textarea>\
         <button id=go>Go</button></form>",
    );
    ok_page(&mock, "https://example.test/submit", "Posted");
    type_in(&mut v, "a", "x y");
    click_on(&mut v, "t");
    v.send_input(InputEvent::Text { text: "é+".into() });
    key(&mut v, Key::Enter);
    v.send_input(InputEvent::Text { text: "z".into() });
    click_on(&mut v, "go");
    let events = v.drain_events();
    // `target` is ignored: this view navigates, nothing asks for a new view.
    assert!(
        !events
            .iter()
            .any(|e| matches!(e, ViewEvent::OpenInNewViewRequested { .. }))
    );
    assert_eq!(started(&events), vec![u("https://example.test/submit")]);
    let seen = calls(&mock);
    assert_eq!(seen.len(), 1);
    let req = &seen[0];
    assert_eq!(req.method, Method::Post);
    assert_eq!(
        req.content_type.as_deref(),
        Some("application/x-www-form-urlencoded")
    );
    assert_eq!(
        String::from_utf8(req.body.clone().unwrap()).unwrap(),
        "a=x+y&t=%C3%A9%2B%0D%0Az"
    );
    // The POST carries the origin of the page (`null`: a `load_html` document).
    assert_eq!(
        req.initiator.as_ref().map(|o| o.ascii_serialization()),
        Some("null".to_owned())
    );
    assert_eq!(v.title().as_deref(), Some("Posted"));
}

#[test]
fn text_plain_enctype_is_sent_unescaped() {
    let (mut v, mock) = setup(
        "<form action=/p method=post enctype='text/plain'>\
         <input type=hidden name=a value='x y'><button id=go>Go</button></form>",
    );
    ok_page(&mock, "https://example.test/p", "P");
    click_on(&mut v, "go");
    let req = &calls(&mock)[0];
    assert_eq!(req.content_type.as_deref(), Some("text/plain"));
    assert_eq!(req.body.as_deref(), Some(&b"a=x y\r\n"[..]));
}

#[test]
fn dirname_entries_follow_text_fields_and_textareas() {
    let (mut v, mock) = setup(
        "<form action=/s>\
         <input id=t name=t value=x dirname=t.dir>\
         <textarea id=a name=a dirname=a.dir>line</textarea>\
         <div dir=rtl><input id=r name=r value=y dirname=r.dir></div>\
         <input type=checkbox name=c checked dirname=c.dir>\
         <input name=e value=z dirname=''>\
         <input dirname=no.name>\
         <button id=go>Go</button></form>",
    );
    ok_page(
        &mock,
        "https://example.test/s?t=x&t.dir=ltr&a=line&a.dir=ltr&r=y&r.dir=rtl&c=on&e=z",
        "S",
    );
    click_on(&mut v, "go");
    let events = v.drain_events();
    assert_eq!(
        started(&events),
        vec![u(
            "https://example.test/s?t=x&t.dir=ltr&a=line&a.dir=ltr&r=y&r.dir=rtl&c=on&e=z"
        )]
    );
    assert_eq!(
        calls(&mock)[0].url.as_str(),
        "https://example.test/s?t=x&t.dir=ltr&a=line&a.dir=ltr&r=y&r.dir=rtl&c=on&e=z"
    );
}

#[test]
fn dirname_uses_the_controls_computed_direction() {
    let (mut v, mock) = setup(
        "<style>.rtl{direction:rtl}.ltr{direction:ltr}</style>\
         <form action=/s>\
         <div class=rtl><input name=inh value=1 dirname=inh.dir></div>\
         <input name=a value=2 dirname=a.dir class=rtl>\
         <div dir=rtl><input name=b value=3 dirname=b.dir class=ltr></div>\
         <textarea name=c class=rtl dirname=c.dir>v</textarea>\
         <button id=go>Go</button></form>",
    );
    let want = "https://example.test/s?inh=1&inh.dir=rtl&a=2&a.dir=rtl&b=3&b.dir=ltr&c=v&c.dir=rtl";
    ok_page(&mock, want, "S");
    click_on(&mut v, "go");
    let events = v.drain_events();
    assert_eq!(started(&events), vec![u(want)]);
    assert_eq!(calls(&mock)[0].url.as_str(), want);
}

#[test]
fn dirname_entries_in_every_post_encoding() {
    // application/x-www-form-urlencoded
    let (mut v, mock) = setup(
        "<form action=/p method=post>\
         <input name=a value=x dirname=a.dir>\
         <div dir=rtl><input name=b value=y dirname=b.dir></div>\
         <button id=go>Go</button></form>",
    );
    ok_page(&mock, "https://example.test/p", "P");
    click_on(&mut v, "go");
    let req = &calls(&mock)[0];
    assert_eq!(req.method, Method::Post);
    assert_eq!(
        req.content_type.as_deref(),
        Some("application/x-www-form-urlencoded")
    );
    assert_eq!(
        String::from_utf8(req.body.clone().unwrap()).unwrap(),
        "a=x&a.dir=ltr&b=y&b.dir=rtl"
    );

    // text/plain
    let (mut v, mock) = setup(
        "<form action=/p method=post enctype='text/plain'>\
         <input name=a value=x dirname=a.dir dir=rtl>\
         <button id=go>Go</button></form>",
    );
    ok_page(&mock, "https://example.test/p", "P");
    click_on(&mut v, "go");
    let req = &calls(&mock)[0];
    assert_eq!(req.content_type.as_deref(), Some("text/plain"));
    assert_eq!(req.body.as_deref(), Some(&b"a=x\r\na.dir=rtl\r\n"[..]));

    // multipart/form-data
    let (mut v, mock) = setup(
        "<form action=/p method=post enctype='multipart/form-data'>\
         <input name=a value=x dirname=a.dir>\
         <div dir=rtl><textarea name=b dirname=b.dir>y</textarea></div>\
         <button id=go>Go</button></form>",
    );
    ok_page(&mock, "https://example.test/p", "P");
    click_on(&mut v, "go");
    let req = &calls(&mock)[0];
    assert_eq!(req.method, Method::Post);
    let ct = req.content_type.clone().unwrap_or_default();
    assert!(ct.starts_with("multipart/form-data; boundary="), "{ct}");
    let body = String::from_utf8_lossy(req.body.as_ref().unwrap()).into_owned();
    let part = |name: &str| -> String {
        let key = format!("name=\"{name}\"");
        let at = body.find(&key).unwrap_or_else(|| panic!("no part {name}"));
        let rest = &body[at..];
        let sep = rest
            .find("\r\n\r\n")
            .unwrap_or_else(|| panic!("no body {name}"))
            + 4;
        let end = rest[sep..]
            .find("\r\n")
            .unwrap_or_else(|| panic!("no end {name}"));
        rest[sep..sep + end].to_owned()
    };
    assert_eq!(part("a"), "x");
    assert_eq!(part("a.dir"), "ltr");
    assert_eq!(part("b"), "y");
    assert_eq!(part("b.dir"), "rtl");
    let order = ["a", "a.dir", "b", "b.dir"].map(|n| body.find(&format!("name=\"{n}\"")).unwrap());
    assert!(order.windows(2).all(|w| w[0] < w[1]), "{order:?}");
}

#[test]
fn only_the_submitter_among_the_buttons_is_included() {
    let (mut v, mock) = setup(
        "<form action=/s method=post>\
         <button id=b1 name=b value=one>One</button>\
         <button id=b2 name=b value=two>Two</button>\
         <input id=b3 type=submit name=i value=three>\
         <input type=button name=plain value=p>\
         <input type=reset name=r value=r></form>",
    );
    ok_page(&mock, "https://example.test/s", "S");
    click_on(&mut v, "b2");
    v.go_back().unwrap();
    click_on(&mut v, "b3");
    let seen = calls(&mock);
    assert_eq!(seen.len(), 2);
    assert_eq!(seen[0].body.as_deref(), Some(&b"b=two"[..]));
    assert_eq!(seen[1].body.as_deref(), Some(&b"i=three"[..]));
}

#[test]
fn formaction_formmethod_and_formenctype_of_the_submitter_win() {
    let (mut v, mock) = setup(
        "<form action=/form method=get>\
         <input type=hidden name=k value=v>\
         <button id=a formaction='/other' formmethod=post>A</button>\
         <button id=b formaction='/third?x=1' formmethod=get>B</button>\
         <button id=c formmethod=post formenctype=text/plain>C</button>\
         </form>",
    );
    for p in ["/other", "/third?k=v", "/form"] {
        ok_page(&mock, &format!("https://example.test{p}"), "X");
    }
    click_on(&mut v, "a");
    v.go_back().unwrap();
    click_on(&mut v, "b");
    v.go_back().unwrap();
    click_on(&mut v, "c");
    let seen = calls(&mock);
    assert_eq!(seen.len(), 3);
    assert_eq!(seen[0].url.as_str(), "https://example.test/other");
    assert_eq!(seen[0].method, Method::Post);
    assert_eq!(seen[0].body.as_deref(), Some(&b"k=v"[..]));
    // The action's own query is replaced.
    assert_eq!(seen[1].url.as_str(), "https://example.test/third?k=v");
    assert_eq!(seen[1].method, Method::Get);
    assert_eq!(seen[2].url.as_str(), "https://example.test/form");
    assert_eq!(seen[2].method, Method::Post);
    assert_eq!(seen[2].content_type.as_deref(), Some("text/plain"));
}

#[test]
fn enter_in_a_field_submits_the_form() {
    let (mut v, mock) = setup(
        "<form action=/s><input id=a name=a><button id=go name=go value=1>Go</button></form>",
    );
    ok_page(&mock, "https://example.test/s?a=hi&go=1", "S");
    type_in(&mut v, "a", "hi");
    key(&mut v, Key::Enter);
    // The default button is the submitter.
    assert_eq!(
        calls(&mock)[0].url.as_str(),
        "https://example.test/s?a=hi&go=1"
    );
}

#[test]
fn implicit_submission_without_a_button_needs_at_most_one_blocking_field() {
    let (mut v, mock) =
        setup("<form action=/one><input id=a name=a value=1><input type=checkbox name=c></form>");
    ok_page(&mock, "https://example.test/one?a=1", "One");
    click_on(&mut v, "a");
    key(&mut v, Key::Enter);
    assert_eq!(calls(&mock).len(), 1, "one text field submits");
    assert_eq!(calls(&mock)[0].url.as_str(), "https://example.test/one?a=1");

    let (mut v, mock) = setup("<form action=/two><input id=a name=a><input name=b></form>");
    ok_page(&mock, "https://example.test/two?a=&b=", "Two");
    click_on(&mut v, "a");
    key(&mut v, Key::Enter);
    assert!(calls(&mock).is_empty(), "two blocking fields do not submit");

    // A disabled default button means nothing happens, even with one field.
    let (mut v, mock) =
        setup("<form action=/d><input id=a name=a><button disabled>No</button></form>");
    ok_page(&mock, "https://example.test/d?a=", "D");
    click_on(&mut v, "a");
    key(&mut v, Key::Enter);
    assert!(calls(&mock).is_empty());
}

#[test]
fn enter_and_space_on_a_focused_button_activate_it() {
    let (mut v, mock) = setup(
        "<form action=/s><input type=hidden name=h value=1>\
         <button id=go>Go</button></form>",
    );
    ok_page(&mock, "https://example.test/s?h=1", "S");
    // Tab focuses the button (the hidden input is not focusable).
    key(&mut v, Key::Tab);
    assert_eq!(v.focused_id().as_deref(), Some("go"));
    key(&mut v, Key::Space);
    assert_eq!(calls(&mock).len(), 1);
    // Back to the form (a fresh document), focus the button again.
    v.go_back().unwrap();
    key(&mut v, Key::Tab);
    assert_eq!(v.focused_id().as_deref(), Some("go"));
    key(&mut v, Key::Enter);
    assert_eq!(calls(&mock).len(), 2);
}

#[test]
fn enter_in_a_textarea_is_a_newline_not_a_submission() {
    let (mut v, mock) = setup("<form action=/s><textarea id=t name=t></textarea></form>");
    ok_page(&mock, "https://example.test/s?t=", "S");
    click_on(&mut v, "t");
    key(&mut v, Key::Enter);
    assert!(calls(&mock).is_empty());
}

#[test]
fn disabled_controls_and_buttons_do_nothing_or_are_skipped() {
    let (mut v, mock) = setup(
        "<form action=/s>\
         <input id=a name=a value=1 disabled>\
         <fieldset disabled><input name=b value=2></fieldset>\
         <input name=ok value=3>\
         <input name='' value=4>\
         <input value=5>\
         <button id=off disabled name=off value=x>Off</button>\
         <fieldset disabled><button id=off2 name=off2>Off2</button></fieldset>\
         <button id=go>Go</button></form>",
    );
    ok_page(&mock, "https://example.test/s?ok=3", "S");
    click_on(&mut v, "off");
    click_on(&mut v, "off2");
    assert!(calls(&mock).is_empty());
    click_on(&mut v, "go");
    assert_eq!(calls(&mock)[0].url.as_str(), "https://example.test/s?ok=3");
}

#[test]
fn the_form_attribute_connects_controls_outside_the_form() {
    let (mut v, mock) = setup(
        "<form id=f action=/s><input name=in value=1>\
         <button id=go>Go</button></form>\
         <input name=out value=2 form=f>\
         <form action=/other><input name=moved value=3 form=f></form>",
    );
    ok_page(&mock, "https://example.test/s?in=1&out=2&moved=3", "S");
    click_on(&mut v, "go");
    assert_eq!(
        calls(&mock)[0].url.as_str(),
        "https://example.test/s?in=1&out=2&moved=3"
    );
}

#[test]
fn clicking_a_label_toggles_its_checkbox() {
    let (mut v, _mock) = setup(
        "<label id=l1 for=c1>One</label><input type=checkbox id=c1>\
         <label id=l2><input type=checkbox id=c2>Two</label>\
         <label id=l3 for=missing>Three</label>\
         <label id=l4 for=c1><span id=inner>Four</span></label>\
         <input type=radio id=r1 name=g><label id=l5 for=r1>Radio</label>",
    );
    let c1 = node(&mut v, "c1");
    let c2 = node(&mut v, "c2");
    let r1 = node(&mut v, "r1");
    click_on(&mut v, "l1");
    assert_eq!(v.is_checked(c1), Some(true));
    assert_eq!(v.focused_id().as_deref(), Some("c1"));
    click_on(&mut v, "l1");
    assert_eq!(v.is_checked(c1), Some(false));
    // A label around the control: a click on the text.
    click_on(&mut v, "l2");
    assert_eq!(v.is_checked(c2), Some(true));
    // A click on the control itself toggles once, not twice (the label does not repeat it).
    click_on(&mut v, "c2");
    assert_eq!(v.is_checked(c2), Some(false));
    // `for` that names nothing, or a click on an element inside the label.
    click_on(&mut v, "l3");
    click_on(&mut v, "inner");
    assert_eq!(v.is_checked(c1), Some(true));
    click_on(&mut v, "l5");
    assert_eq!(v.is_checked(r1), Some(true));
    click_on(&mut v, "l5");
    assert_eq!(v.is_checked(r1), Some(true), "a radio stays checked");
}

#[test]
fn a_label_focuses_a_text_field_and_a_disabled_control_ignores_it() {
    let (mut v, _mock) = setup(
        "<label id=l for=t>Name</label><input id=t name=t>\
         <label id=ld for=d>D</label><input type=checkbox id=d disabled>",
    );
    let d = node(&mut v, "d");
    click_on(&mut v, "l");
    assert_eq!(v.focused_id().as_deref(), Some("t"));
    v.send_input(InputEvent::Text { text: "ab".into() });
    let t = node(&mut v, "t");
    assert_eq!(v.form_value(t).as_deref(), Some("ab"));
    click_on(&mut v, "ld");
    assert_eq!(v.is_checked(d), Some(false));
}

#[test]
fn a_label_around_a_submit_button_submits() {
    let (mut v, mock) = setup(
        "<form action=/s><input type=hidden name=h value=1>\
         <label id=l for=b>Send</label><button id=b name=b value=y>B</button></form>",
    );
    ok_page(&mock, "https://example.test/s?h=1&b=y", "S");
    click_on(&mut v, "l");
    assert_eq!(
        calls(&mock)[0].url.as_str(),
        "https://example.test/s?h=1&b=y"
    );
}

#[test]
fn reset_clears_the_user_state_of_its_form_only() {
    let (mut v, mock) = setup(
        "<form id=f action=/s><input id=a name=a value=init>\
         <input type=checkbox id=c name=c checked>\
         <textarea id=t name=t>area</textarea>\
         <select id=s name=s><option>One</option><option>Two</option></select>\
         <button id=r type=reset>Reset</button><input id=r2 type=reset></form>\
         <form><input id=other value=keep><button type=reset id=r3>R</button></form>",
    );
    let (a, c, t, s, other) = (
        node(&mut v, "a"),
        node(&mut v, "c"),
        node(&mut v, "t"),
        node(&mut v, "s"),
        node(&mut v, "other"),
    );
    type_in(&mut v, "a", "typed");
    click_on(&mut v, "c");
    type_in(&mut v, "t", "more");
    assert!(v.set_form_value(s, "Two"));
    assert!(v.set_form_value(other, "edited"));
    assert_eq!(v.is_checked(c), Some(false));
    click_on(&mut v, "r");
    assert_eq!(v.form_value(a).as_deref(), Some("init"));
    assert_eq!(v.is_checked(c), Some(true));
    assert_eq!(v.form_value(t).as_deref(), Some("area"));
    assert_eq!(v.form_value(s).as_deref(), Some("One"));
    assert_eq!(v.form_value(other).as_deref(), Some("edited"));
    // The `<input type=reset>` does the same.
    type_in(&mut v, "a", "again");
    click_on(&mut v, "r2");
    assert_eq!(v.form_value(a).as_deref(), Some("init"));
    assert!(calls(&mock).is_empty(), "reset does not navigate");
}

#[test]
fn post_then_303_becomes_a_get_without_a_body() {
    let (mut v, mock) = setup(
        "<form action=/submit method=post><input type=hidden name=a value=1>\
         <button id=go>Go</button></form>",
    );
    mock.respond(
        "https://example.test/submit",
        303,
        &[("Location", "/done")],
        b"",
    );
    ok_page(&mock, "https://example.test/done", "Done");
    click_on(&mut v, "go");
    let seen = calls(&mock);
    assert_eq!(seen.len(), 2);
    assert_eq!(seen[0].method, Method::Post);
    assert_eq!(seen[1].method, Method::Get);
    assert_eq!(seen[1].url.as_str(), "https://example.test/done");
    assert!(seen[1].body.is_none() && seen[1].content_type.is_none());
    assert_eq!(v.url().unwrap().as_str(), "https://example.test/done");
    assert_eq!(v.title().as_deref(), Some("Done"));
}

#[test]
fn post_301_302_become_get_and_307_308_keep_post() {
    for (status, keeps) in [(301, false), (302, false), (307, true), (308, true)] {
        let (mut v, mock) = setup(
            "<form action=/submit method=post><input type=hidden name=a value=1>\
             <button id=go>Go</button></form>",
        );
        mock.respond(
            "https://example.test/submit",
            status,
            &[("Location", "/next")],
            b"",
        );
        ok_page(&mock, "https://example.test/next", "Next");
        click_on(&mut v, "go");
        let seen = calls(&mock);
        assert_eq!(seen.len(), 2, "status {status}");
        if keeps {
            assert_eq!(seen[1].method, Method::Post, "status {status}");
            assert_eq!(seen[1].body.as_deref(), Some(&b"a=1"[..]));
            assert_eq!(
                seen[1].content_type.as_deref(),
                Some("application/x-www-form-urlencoded")
            );
        } else {
            assert_eq!(seen[1].method, Method::Get, "status {status}");
            assert!(seen[1].body.is_none());
        }
    }
}

#[test]
fn reload_and_traversal_never_resubmit_a_post() {
    let (mut v, mock) = setup(
        "<form action=/submit method=post><input type=hidden name=a value=1>\
         <button id=go>Go</button></form>",
    );
    ok_page(&mock, "https://example.test/submit", "Result");
    click_on(&mut v, "go");
    assert_eq!(calls(&mock).len(), 1);
    assert_eq!(calls(&mock)[0].method, Method::Post);
    v.drain_events();
    // Reload re-requests the final URL with GET and no body.
    v.reload().unwrap();
    let seen = calls(&mock);
    assert_eq!(seen.len(), 2);
    assert_eq!(seen[1].method, Method::Get);
    assert!(seen[1].body.is_none());
    // Back to the form page (an in-memory document), then forward: a GET again.
    v.go_back().unwrap();
    assert_eq!(v.url().unwrap().as_str(), PAGE);
    v.go_forward().unwrap();
    let seen = calls(&mock);
    assert_eq!(seen.len(), 3);
    assert!(
        seen.iter()
            .skip(1)
            .all(|r| r.method == Method::Get && r.body.is_none()),
        "no request after the first re-submits"
    );
    assert!(seen.iter().filter(|r| r.method == Method::Post).count() == 1);
}

#[test]
fn refused_submissions_leave_the_page_alone() {
    let cases: [(&str, SubmissionBlocked); 7] = [
        (
            "<form action='file:///etc/passwd' method=post>",
            SubmissionBlocked::PostScheme("file".into()),
        ),
        (
            "<form action='data:text/html,hi' method=post>",
            SubmissionBlocked::UnsupportedScheme("data".into()),
        ),
        (
            "<form action='javascript:alert(1)'>",
            SubmissionBlocked::UnsupportedScheme("javascript".into()),
        ),
        (
            "<form action='mailto:a@example.test'>",
            SubmissionBlocked::UnsupportedScheme("mailto".into()),
        ),
        (
            "<form action='ftp://example.test/x' method=post>",
            SubmissionBlocked::UnsupportedScheme("ftp".into()),
        ),
        (
            "<form action='file:///tmp/x' method=post enctype='multipart/form-data'>",
            SubmissionBlocked::PostScheme("file".into()),
        ),
        (
            "<form action=/s method=dialog>",
            SubmissionBlocked::DialogMethod,
        ),
    ];
    for (open, reason) in cases {
        let (mut v, mock) = setup(&format!(
            "{open}<input type=hidden name=a value=1><button id=go>Go</button></form>"
        ));
        click_on(&mut v, "go");
        let events = v.drain_events();
        assert_eq!(blocked(&events), vec![reason.clone()], "{open}: {events:?}");
        assert!(started(&events).is_empty(), "{open}");
        assert!(calls(&mock).is_empty(), "{open}");
        assert_eq!(v.url().unwrap().as_str(), PAGE, "{open}");
        assert!(!reason.to_string().is_empty());
    }
}

#[test]
fn a_large_form_is_refused() {
    // Under the cap as it is, over it once each byte is percent-encoded.
    let limit = lode_net::limits::MAX_REQUEST_BODY_BYTES;
    let name = "!".repeat(limit / 3 + 1);
    let (mut v, mock) = setup(&format!(
        "<form action=/s method=post><input type=hidden name={name}>\
         <button id=go>Go</button></form>"
    ));
    click_on(&mut v, "go");
    let events = v.drain_events();
    assert_eq!(
        blocked(&events),
        vec![SubmissionBlocked::TooLarge { limit }]
    );
    assert!(calls(&mock).is_empty());
}

#[test]
fn a_press_and_release_on_different_buttons_is_not_a_click() {
    let (mut v, mock) =
        setup("<form action=/s><button id=a>A</button><button id=b>B</button></form>");
    ok_page(&mock, "https://example.test/s?", "S");
    let a = node(&mut v, "a");
    let b = node(&mut v, "b");
    let (ax, ay) = centre(&v, a);
    let (bx, by) = centre(&v, b);
    let (button, modifiers) = (PointerButton::Primary, Modifiers::default());
    v.send_input(InputEvent::PointerDown {
        x: ax,
        y: ay,
        button,
        modifiers,
    });
    v.send_input(InputEvent::PointerUp {
        x: bx,
        y: by,
        button,
        modifiers,
    });
    assert!(calls(&mock).is_empty());
}

#[test]
fn a_post_in_deferred_mode_is_sent_by_a_worker() {
    let (mut v, mock) = setup_with(
        "<form action=/submit method=post><input type=hidden name=a value=1>\
         <button id=go>Go</button></form>",
        LoadMode::Deferred,
    );
    mock.respond(
        "https://example.test/submit",
        303,
        &[("Location", "/done")],
        b"",
    );
    ok_page(&mock, "https://example.test/done", "Done");
    v.pump(Instant::now());
    click_on(&mut v, "go");
    let end = Instant::now() + Duration::from_secs(10);
    while v.title().as_deref() != Some("Done") {
        v.pump(Instant::now());
        assert!(Instant::now() < end, "timed out");
        std::thread::sleep(Duration::from_millis(2));
    }
    let seen = calls(&mock);
    assert_eq!(seen[0].method, Method::Post);
    assert_eq!(seen[0].body.as_deref(), Some(&b"a=1"[..]));
    assert_eq!(seen[1].method, Method::Get);
}

/// Pages keep their state in hidden fields (ASP.NET's `__VIEWSTATE`), and a list of countries is
/// longer than any one screen: both are sent whole.
#[test]
fn long_hidden_fields_texts_and_lists_are_sent_whole() {
    let state = "Ab\n".repeat(20_000);
    let text = "t".repeat(9_000);
    let options: String = (0..900)
        .map(|i| {
            format!(
                "<option value=v{i}{}>Land {i}</option>\n",
                ["", " selected"][usize::from(i == 700)]
            )
        })
        .collect();
    let (mut v, mock) = setup(&format!(
        "<form action=/s method=post><input type=hidden name=h value='{state}'>\
         <textarea name=t>{text}</textarea><select name=s>{options}</select>\
         <button id=go>Go</button></form>"
    ));
    ok_page(&mock, "https://example.test/s", "S");
    click_on(&mut v, "go");
    let body = String::from_utf8(calls(&mock)[0].body.clone().unwrap().to_vec()).unwrap();
    let want = format!("h={}&t={text}&s=v700", "Ab%0D%0A".repeat(20_000));
    assert!(body == want, "{} bytes", body.len());
}
