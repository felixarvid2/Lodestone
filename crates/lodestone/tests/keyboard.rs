//! Keyboard input (M3.10 of `docs/design/PHASE6_NETWORK_INPUT.md`): scroll keys, Tab focus
//! order, `:focus` / `:focus-visible` / `:focus-within`, the focus ring, Enter on links and
//! scrolling focus into view.

use std::cell::RefCell;
use std::rc::Rc;
use std::sync::Arc;

use lode_net::MockFetcher;
use lodestone::{
    AllowAll, EmbedderDelegate, Engine, EngineConfig, InputEvent, Key, Modifiers, NavigationCause,
    NavigationDecision, NavigationRequest, OpenDisposition, PointerButton, Url, View, ViewConfig,
    ViewEvent, ViewServices,
};

fn config() -> ViewConfig {
    ViewConfig {
        width: 200,
        height: 200,
        scale_factor: 1.0,
    }
}

fn view(html: &str) -> View {
    let engine = Engine::new(EngineConfig::default());
    let mut v = engine.create_view(config(), Box::new(AllowAll));
    v.load_html(html, Url::parse("https://example.test/dir/page").unwrap());
    v.drain_events();
    v
}

fn key_with(v: &mut View, key: Key, modifiers: Modifiers) {
    for pressed in [true, false] {
        v.send_input(InputEvent::Key {
            key,
            modifiers,
            pressed,
        });
    }
}

fn key(v: &mut View, k: Key) {
    key_with(v, k, Modifiers::default());
}

fn shift() -> Modifiers {
    Modifiers {
        shift: true,
        ..Modifiers::default()
    }
}

fn ctrl() -> Modifiers {
    Modifiers {
        ctrl: true,
        ..Modifiers::default()
    }
}

/// The access key modifiers: Alt, with Ctrl+Alt on macOS (Option alone types characters).
fn access() -> Modifiers {
    Modifiers {
        alt: true,
        ctrl: cfg!(target_os = "macos"),
        ..Modifiers::default()
    }
}

/// Runs `body` on a thread with a 256 MiB stack for the JavaScript parser and VM.
fn big_stack(body: impl FnOnce() + Send + 'static) {
    std::thread::Builder::new()
        .stack_size(256 << 20)
        .spawn(body)
        .expect("spawn the script thread")
        .join()
        .unwrap_or_else(|e| std::panic::resume_unwind(e));
}

fn settle(v: &mut View) -> Vec<ViewEvent> {
    v.pump(std::time::Instant::now());
    v.drain_events()
}

/// A view with scripting on, settled after its load.
fn scripted_view(html: &str) -> View {
    let engine = Engine::new(EngineConfig {
        scripting: true,
        ..Default::default()
    });
    let mut v = engine.create_view(config(), Box::new(AllowAll));
    v.load_html(html, Url::parse("https://example.test/dir/page").unwrap());
    let _ = settle(&mut v);
    v
}

fn console(events: &[ViewEvent]) -> Vec<String> {
    events
        .iter()
        .filter_map(|e| match e {
            ViewEvent::Console { message, .. } => Some(message.clone()),
            _ => None,
        })
        .collect()
}

fn pixel(v: &mut View, x: usize, y: usize) -> [u8; 3] {
    let f = v.render();
    let i = (y * f.width as usize + x) * 4;
    [f.rgba[i], f.rgba[i + 1], f.rgba[i + 2]]
}

fn focused(v: &View) -> String {
    v.focused_id().unwrap_or_default()
}

/// Presses Tab (or Shift+Tab) `n` times and returns the focused ids.
fn tabs(v: &mut View, n: usize, back: bool) -> Vec<String> {
    (0..n)
        .map(|_| {
            if back {
                key_with(v, Key::Tab, shift());
            } else {
                key(v, Key::Tab);
            }
            focused(v)
        })
        .collect()
}

fn press(v: &mut View, x: f32, y: f32) {
    v.send_input(InputEvent::PointerDown {
        x,
        y,
        button: PointerButton::Primary,
        modifiers: Modifiers::default(),
    });
}

const TALL: &str = "<!DOCTYPE html><style>body{margin:0}</style><div style='height:1000px'></div>";

// ---- scrolling ----

#[test]
fn scroll_keys_move_by_the_documented_amounts_and_clamp() {
    let mut v = view(TALL);
    key(&mut v, Key::ArrowDown);
    assert_eq!(v.scroll_y(), 40.0);
    key(&mut v, Key::ArrowDown);
    assert_eq!(v.scroll_y(), 80.0);
    key(&mut v, Key::ArrowUp);
    assert_eq!(v.scroll_y(), 40.0);
    key(&mut v, Key::ArrowUp);
    key(&mut v, Key::ArrowUp);
    assert_eq!(v.scroll_y(), 0.0, "clamped at the top");
    // A page is the viewport height minus 10%.
    key(&mut v, Key::PageDown);
    assert_eq!(v.scroll_y(), 180.0);
    key(&mut v, Key::Space);
    assert_eq!(v.scroll_y(), 360.0);
    key_with(&mut v, Key::Space, shift());
    assert_eq!(v.scroll_y(), 180.0);
    key(&mut v, Key::PageUp);
    assert_eq!(v.scroll_y(), 0.0);
    key(&mut v, Key::End);
    assert_eq!(v.scroll_y(), 800.0);
    key(&mut v, Key::ArrowDown);
    key(&mut v, Key::PageDown);
    assert_eq!(v.scroll_y(), 800.0, "clamped at the bottom");
    key(&mut v, Key::Home);
    assert_eq!(v.scroll_y(), 0.0);
}

#[test]
fn releases_and_modified_keys_do_not_scroll() {
    let mut v = view(TALL);
    v.send_input(InputEvent::Key {
        key: Key::ArrowDown,
        modifiers: Modifiers::default(),
        pressed: false,
    });
    assert_eq!(v.scroll_y(), 0.0);
    key_with(&mut v, Key::ArrowDown, ctrl());
    key_with(
        &mut v,
        Key::End,
        Modifiers {
            alt: true,
            ..Modifiers::default()
        },
    );
    assert_eq!(v.scroll_y(), 0.0);
    // A short page does not scroll at all.
    let mut short = view("<!DOCTYPE html><p>short</p>");
    key(&mut short, Key::End);
    key(&mut short, Key::PageDown);
    assert_eq!(short.scroll_y(), 0.0);
}

// ---- Tab order ----

const ORDER: &str = "<!DOCTYPE html><style>body{margin:0}a,div{display:block;height:20px}</style>\
    <a id=a href=/a>a</a>\
    <a id=b href=/b tabindex=2>b</a>\
    <div id=c tabindex=1>c</div>\
    <a id=d href=/d tabindex=-1>d</a>\
    <div id=plain>plain</div>\
    <a id=e href=/e>e</a>\
    <div id=f tabindex=0>f</div>\
    <a id=nohref>nohref</a>\
    <div id=bad tabindex=abc>bad</div>";

#[test]
fn tab_visits_positive_tabindex_first_then_tree_order_and_wraps() {
    let mut v = view(ORDER);
    assert_eq!(focused(&v), "");
    // c (1), b (2), then a, e, f in tree order; d (-1), plain, nohref and bad are not tabbable.
    assert_eq!(
        tabs(&mut v, 7, false),
        ["c", "b", "a", "e", "f", "c", "b"],
        "wraps from the last back to the first"
    );
}

#[test]
fn shift_tab_goes_backwards_and_wraps() {
    let mut v = view(ORDER);
    // From nothing it starts at the last.
    assert_eq!(tabs(&mut v, 7, true), ["f", "e", "a", "b", "c", "f", "e"]);
    key(&mut v, Key::Tab);
    assert_eq!(focused(&v), "f");
}

#[test]
fn negative_tabindex_is_focusable_by_pointer_but_not_by_tab() {
    let mut v = view(ORDER);
    press(&mut v, 10.0, 70.0); // d
    assert_eq!(focused(&v), "d");
    key(&mut v, Key::Tab);
    assert_eq!(focused(&v), "c", "restarts at the first tabbable element");
}

#[test]
fn hidden_elements_are_skipped() {
    let html = "<!DOCTYPE html><style>body{margin:0}a,div{display:block;height:20px}</style>\
        <a id=one href=/1>1</a>\
        <a id=none href=/2 style='display:none'>2</a>\
        <a id=hidden href=/3 style='visibility:hidden'>3</a>\
        <div style='display:none'><a id=nested href=/4>4</a></div>\
        <a id=empty href=/5 style='height:0'></a>\
        <div id=inline-empty><a id=blank href=/6 style='display:inline'></a></div>\
        <div id=two tabindex=0 style='display:none'>x</div>\
        <a id=last href=/7>7</a>";
    let mut v = view(html);
    assert_eq!(tabs(&mut v, 3, false), ["one", "last", "one"]);
    assert_eq!(tabs(&mut v, 2, true), ["last", "one"]);
}

#[test]
fn nothing_focusable_leaves_tab_alone() {
    let mut v = view("<!DOCTYPE html><p>text</p><a>no href</a>");
    v.drain_events();
    key(&mut v, Key::Tab);
    assert!(!v.has_focus());
    assert!(v.drain_events().is_empty());
}

#[test]
fn a_new_document_starts_without_focus() {
    let mut v = view(ORDER);
    key(&mut v, Key::Tab);
    assert!(v.has_focus());
    v.load_html(
        "<!DOCTYPE html><a href=/x>x</a>",
        Url::parse("https://example.test/").unwrap(),
    );
    assert!(!v.has_focus());
}

// ---- autofocus ----

#[test]
fn autofocus_focuses_the_first_focusable_element_in_document_order() {
    let html = "<!DOCTYPE html><style>body{margin:0}input,button{display:block;height:20px}</style>\
        <button id=off autofocus disabled></button>\
        <div inert><input id=inert autofocus></div>\
        <input id=none autofocus style=display:none>\
        <input id=vis autofocus style=visibility:hidden>\
        <template><input id=template autofocus></template>\
        <input id=one autofocus tabindex=5>\
        <button id=two autofocus tabindex=1></button>";
    let v = view(html);
    assert_eq!(focused(&v), "one", "document order, not tabindex order");
}

#[test]
fn autofocus_runs_inside_an_open_dialog_but_not_a_closed_one() {
    let v = view("<!DOCTYPE html><dialog open><input id=in autofocus></dialog>");
    assert_eq!(focused(&v), "in");
    let v = view("<!DOCTYPE html><dialog><input id=in autofocus></dialog>");
    assert!(!v.has_focus(), "a closed dialog hides its contents");
}

#[test]
fn autofocus_keeps_focus_that_another_element_already_has() {
    big_stack(|| {
        let v = scripted_view(
            "<!DOCTYPE html><p id=p tabindex=0></p><input id=a autofocus>\
             <script>document.getElementById('p').focus()</script>",
        );
        assert_eq!(focused(&v), "p");
    });
}

#[test]
fn autofocus_waits_for_a_dialog_that_is_shown_modal_later() {
    big_stack(|| {
        let mut v = scripted_view(
            "<!DOCTYPE html><style>body{margin:0}input{display:block;height:20px}</style>\
             <input id=out autofocus><dialog><input id=in autofocus></dialog>",
        );
        assert_eq!(focused(&v), "out");
        v.evaluate_script("document.querySelector('dialog').showModal()");
        assert_eq!(focused(&v), "in");
    });
}

// ---- pointer focus ----

#[test]
fn a_press_focuses_the_nearest_focusable_element_or_clears_focus() {
    let html = "<!DOCTYPE html><style>body{margin:0}</style>\
        <div id=w tabindex=0 style='height:40px'><span id=s>inside</span></div>\
        <p id=p style='margin:0;height:40px'>text</p>";
    let mut v = view(html);
    press(&mut v, 5.0, 10.0);
    assert_eq!(focused(&v), "w", "the target's focusable ancestor");
    press(&mut v, 5.0, 60.0);
    assert!(!v.has_focus(), "a press on a plain spot clears focus");
    press(&mut v, 5.0, 10.0);
    key(&mut v, Key::Tab);
    assert_eq!(focused(&v), "w", "the only tabbable element");
    // Outside the viewport content: the canvas clears focus too.
    press(&mut v, 150.0, 150.0);
    assert!(!v.has_focus());
}

// ---- pseudo-classes and the ring ----

const FOCUS_CSS: &str = "<!DOCTYPE html><style>body{margin:0}\
    a{display:block;width:100px;height:50px;margin:10px;background:#ff0000}\
    a:focus{background:#00ff00} a:focus-visible{background:#0000ff}</style>\
    <a id=x href=/x></a><a id=y href=/y></a>";

#[test]
fn focus_visible_after_keyboard_focus_but_not_after_pointer_focus() {
    let mut v = view(FOCUS_CSS);
    assert_eq!(pixel(&mut v, 50, 35), [255, 0, 0]);
    key(&mut v, Key::Tab);
    assert!(v.drain_events().contains(&ViewEvent::FrameInvalidated));
    assert_eq!(pixel(&mut v, 50, 35), [0, 0, 255], ":focus-visible wins");
    assert_eq!(
        pixel(&mut v, 50, 95),
        [255, 0, 0],
        "the other link is untouched"
    );
    key(&mut v, Key::Tab);
    assert_eq!(pixel(&mut v, 50, 35), [255, 0, 0]);
    assert_eq!(pixel(&mut v, 50, 95), [0, 0, 255]);
    // A press focuses the link: `:focus` but not `:focus-visible`.
    press(&mut v, 50.0, 35.0);
    assert_eq!(focused(&v), "x");
    assert_eq!(pixel(&mut v, 50, 35), [0, 255, 0]);
    assert_eq!(pixel(&mut v, 50, 95), [255, 0, 0]);
    // Clearing focus restores the style.
    press(&mut v, 180.0, 180.0);
    assert_eq!(pixel(&mut v, 50, 35), [255, 0, 0]);
}

#[test]
fn tab_after_pointer_focus_turns_focus_visible_on_for_the_next_element() {
    let mut v = view(FOCUS_CSS);
    press(&mut v, 50.0, 35.0);
    assert_eq!(pixel(&mut v, 50, 35), [0, 255, 0]);
    key(&mut v, Key::Tab);
    assert_eq!(focused(&v), "y");
    assert_eq!(pixel(&mut v, 50, 35), [255, 0, 0]);
    assert_eq!(pixel(&mut v, 50, 95), [0, 0, 255]);
}

#[test]
fn focus_within_matches_the_ancestors_of_the_focused_element() {
    let html = "<!DOCTYPE html><style>body{margin:0}\
        div{width:100px;height:50px;background:#ff0000}\
        div:focus-within{background:#00ff00}\
        a{display:block;height:50px}\
        #other{background:#ff0000;height:50px}</style>\
        <div id=box><a href=/x></a></div><div id=other></div>";
    let mut v = view(html);
    assert_eq!(pixel(&mut v, 50, 25), [255, 0, 0]);
    key(&mut v, Key::Tab);
    assert_eq!(pixel(&mut v, 50, 25), [0, 255, 0]);
    assert_eq!(
        pixel(&mut v, 50, 75),
        [255, 0, 0],
        "a sibling is not within"
    );
    press(&mut v, 150.0, 150.0);
    assert_eq!(pixel(&mut v, 50, 25), [255, 0, 0]);
}

#[test]
fn the_user_agent_ring_shows_only_for_keyboard_focus() {
    let html = "<!DOCTYPE html><style>body{margin:0;background:#fff}\
        a{display:block;width:100px;height:50px;margin:10px}</style><a href=/x>x</a>";
    let mut v = view(html);
    // 2px auto #1A73E8, offset 1px: the ring covers x 7..9 left of the border box at 10.
    assert_eq!(pixel(&mut v, 8, 35), [255, 255, 255]);
    key(&mut v, Key::Tab);
    assert_eq!(pixel(&mut v, 8, 35), [0x1A, 0x73, 0xE8]);
    press(&mut v, 180.0, 180.0);
    assert_eq!(pixel(&mut v, 8, 35), [255, 255, 255]);
    press(&mut v, 50.0, 35.0);
    assert!(v.has_focus());
    assert_eq!(
        pixel(&mut v, 8, 35),
        [255, 255, 255],
        "no ring for pointer focus"
    );
    // An author rule can remove or restyle it.
    let html2 = "<!DOCTYPE html><style>body{margin:0}a:focus-visible{outline:none}\
        a{display:block;width:100px;height:50px;margin:10px}</style><a href=/x>x</a>";
    let mut v = view(html2);
    key(&mut v, Key::Tab);
    assert_eq!(pixel(&mut v, 8, 35), [255, 255, 255]);
}

// ---- activation ----

type Log = Rc<RefCell<Vec<(String, NavigationCause)>>>;

struct Recorder(Log);

impl EmbedderDelegate for Recorder {
    fn navigation_request(&self, r: &NavigationRequest) -> NavigationDecision {
        self.0.borrow_mut().push((r.url.to_string(), r.cause));
        NavigationDecision::Allow
    }
}

fn scripted_nav_view(html: &str) -> (View, Log) {
    let log = Rc::new(RefCell::new(Vec::new()));
    let mock = MockFetcher::new();
    mock.respond(
        "https://example.test/next",
        200,
        &[("Content-Type", "text/html")],
        b"<title>Next</title><p>next</p>",
    );
    let engine = Engine::new(EngineConfig {
        scripting: true,
        ..Default::default()
    });
    let mut v = engine.create_view_with(
        config(),
        ViewServices {
            delegate: Box::new(Recorder(Rc::clone(&log))),
            fetcher: Some(Arc::new(mock)),
            policy: None,
        },
    );
    v.load_html(html, Url::parse("https://example.test/dir/page").unwrap());
    log.borrow_mut().clear();
    let _ = settle(&mut v);
    (v, log)
}

fn nav_view(html: &str) -> (View, Log) {
    let log = Rc::new(RefCell::new(Vec::new()));
    let mock = MockFetcher::new();
    mock.respond(
        "https://example.test/next",
        200,
        &[("Content-Type", "text/html")],
        b"<title>Next</title><p>next page</p>",
    );
    let engine = Engine::new(EngineConfig::default());
    let mut v = engine.create_view_with(
        config(),
        ViewServices {
            delegate: Box::new(Recorder(Rc::clone(&log))),
            fetcher: Some(Arc::new(mock)),
            policy: None,
        },
    );
    v.load_html(html, Url::parse("https://example.test/dir/page").unwrap());
    log.borrow_mut().clear();
    v.drain_events();
    (v, log)
}

const LINKS: &str = "<!DOCTYPE html><style>body{margin:0}a,div{display:block;height:40px}</style>\
    <a id=a href='/next'>a</a><a id=js href='javascript:alert(1)'>js</a>\
    <div id=d tabindex=0>d</div><a id=blank href='/next' target=_blank>c</a>";

#[test]
fn enter_activates_the_focused_link_like_a_click() {
    let (mut v, log) = nav_view(LINKS);
    key(&mut v, Key::Enter);
    assert!(
        log.borrow().is_empty(),
        "nothing focused: Enter does nothing"
    );
    key(&mut v, Key::Tab);
    assert_eq!(focused(&v), "a");
    key(&mut v, Key::Enter);
    assert_eq!(
        *log.borrow(),
        vec![(
            "https://example.test/next".to_string(),
            NavigationCause::LinkClick
        )]
    );
    assert_eq!(v.url().unwrap().as_str(), "https://example.test/next");
    assert_eq!(v.title().as_deref(), Some("Next"));
    assert!(!v.has_focus(), "the new document has no focus");
}

#[test]
fn enter_ignores_unfollowable_links_and_non_links() {
    let (mut v, log) = nav_view(LINKS);
    key(&mut v, Key::Tab);
    key(&mut v, Key::Tab);
    assert_eq!(focused(&v), "js");
    key(&mut v, Key::Enter);
    key(&mut v, Key::Tab);
    assert_eq!(focused(&v), "d");
    key(&mut v, Key::Enter);
    assert!(log.borrow().is_empty());
    assert!(
        !v.drain_events()
            .iter()
            .any(|e| matches!(e, ViewEvent::OpenInNewViewRequested { .. }))
    );
}

#[test]
fn ctrl_enter_and_target_blank_ask_for_a_new_view() {
    let (mut v, log) = nav_view(LINKS);
    key(&mut v, Key::Tab);
    key_with(&mut v, Key::Enter, ctrl());
    let url = Url::parse("https://example.test/next").unwrap();
    assert_eq!(
        v.drain_events()
            .into_iter()
            .filter(|e| matches!(e, ViewEvent::OpenInNewViewRequested { .. }))
            .collect::<Vec<_>>(),
        vec![ViewEvent::OpenInNewViewRequested {
            url: url.clone(),
            disposition: OpenDisposition::NewBackgroundView
        }]
    );
    assert!(log.borrow().is_empty(), "the delegate was not asked");
    assert_eq!(v.url().unwrap().as_str(), "https://example.test/dir/page");
    // target=_blank opens a foreground view even with a plain Enter.
    key(&mut v, Key::Tab);
    key(&mut v, Key::Tab);
    key(&mut v, Key::Tab);
    assert_eq!(focused(&v), "blank");
    key(&mut v, Key::Enter);
    assert!(
        v.drain_events()
            .contains(&ViewEvent::OpenInNewViewRequested {
                url,
                disposition: OpenDisposition::NewForegroundView
            })
    );
}

// ---- accesskey ----

#[test]
fn accesskey_focuses_with_alt_and_alt_shift_only() {
    let html = "<!DOCTYPE html><style>body{margin:0}input,button{display:block;height:20px}</style>\
        <button id=first accesskey='Z x'></button>\
        <input id=second accesskey=z>";
    let mut v = view(html);
    key(&mut v, Key::Char('z'));
    assert!(!v.has_focus(), "a plain key is not an access key");
    let mut wrong = access();
    wrong.ctrl = !cfg!(target_os = "macos");
    key_with(&mut v, Key::Char('z'), wrong);
    assert!(
        !v.has_focus(),
        "the platform's non-access modifier is ignored"
    );
    key_with(&mut v, Key::Char('z'), access());
    assert_eq!(focused(&v), "first", "case-insensitive, in document order");
    // A second view: Alt+Shift matches too and the list is white-space separated.
    let mut v = view(html);
    let mut shifted = access();
    shifted.shift = true;
    key_with(&mut v, Key::Char('X'), shifted);
    assert_eq!(focused(&v), "first");
    let mut v = view(html);
    key_with(&mut v, Key::Char('z'), shifted);
    assert_eq!(focused(&v), "first");
}

#[test]
fn accesskey_activates_controls_without_typing_a_space() {
    let html = "<!DOCTYPE html><style>body{margin:0}input,button{display:block;height:20px}</style>\
        <input id=text accesskey=t value=ab>\
        <input id=check type=checkbox accesskey=c>\
        <label id=l for=check accesskey=l>pick</label>";
    let mut v = view(html);
    let text = v.mutate(|e| e.element_by_id("text")).unwrap().unwrap();
    let check = v.mutate(|e| e.element_by_id("check")).unwrap().unwrap();
    key_with(&mut v, Key::Char('t'), access());
    assert_eq!(focused(&v), "text");
    assert_eq!(
        v.form_value(text).as_deref(),
        Some("ab"),
        "an access key does not type a space into the field"
    );
    key_with(&mut v, Key::Char('c'), access());
    assert_eq!(focused(&v), "check");
    assert_eq!(v.is_checked(check), Some(true));
    // A label activates its control, which takes the focus and toggles.
    key_with(&mut v, Key::Char('l'), access());
    assert_eq!(v.is_checked(check), Some(false));
    assert_eq!(focused(&v), "check");
}

#[test]
fn accesskey_activates_links_and_submit_buttons() {
    let html = "<!DOCTYPE html><style>body{margin:0}a,button{display:block;height:20px}</style>\
        <a id=link href=/next accesskey=q>next</a>\
        <form action=/next><button id=go accesskey=s>go</button></form>";
    let (mut v, log) = nav_view(html);
    key_with(&mut v, Key::Char('q'), access());
    assert_eq!(
        *log.borrow(),
        vec![(
            "https://example.test/next".to_string(),
            NavigationCause::LinkClick
        )]
    );
    let (mut v, log) = nav_view(html);
    key_with(&mut v, Key::Char('s'), access());
    assert_eq!(
        *log.borrow(),
        vec![(
            "https://example.test/next?".to_string(),
            NavigationCause::FormSubmit
        )]
    );
}

#[test]
fn accesskey_dispatches_a_cancelable_click_with_scripting_on() {
    big_stack(|| {
        let html = "<!DOCTYPE html><template><button accesskey=t onclick=\"console.log('template')\">t</button></template>\
            <a id=l href=/next accesskey=q>next</a><script>\
            document.getElementById('l').addEventListener('click',e=>console.log('click'));\
            </script>";
        let (mut v, log) = scripted_nav_view(html);
        key_with(&mut v, Key::Char('q'), access());
        let events = settle(&mut v);
        assert_eq!(console(&events), ["click"]);
        assert_eq!(
            *log.borrow(),
            vec![(
                "https://example.test/next".to_string(),
                NavigationCause::LinkClick
            )]
        );
        let html = "<!DOCTYPE html><a id=l href=/next accesskey=q>next</a><script>\
            document.getElementById('l').addEventListener('click',e=>e.preventDefault());\
            </script>";
        let (mut v, log) = scripted_nav_view(html);
        key_with(&mut v, Key::Char('q'), access());
        let _ = settle(&mut v);
        assert!(log.borrow().is_empty(), "a canceled click stops the link");
    });
}

#[test]
fn accesskey_skips_inert_elements_while_a_modal_dialog_is_open() {
    big_stack(|| {
        let mut v = scripted_view(
            "<!DOCTYPE html><button id=out accesskey=x onclick=\"console.log('out')\">out</button>\
             <dialog><button id=in accesskey=x onclick=\"console.log('in')\">in</button></dialog>",
        );
        key_with(&mut v, Key::Char('x'), access());
        assert_eq!(console(&settle(&mut v)), ["out"]);
        v.evaluate_script("document.querySelector('dialog').showModal()");
        let _ = settle(&mut v);
        key_with(&mut v, Key::Char('x'), access());
        assert_eq!(console(&settle(&mut v)), ["in"]);
        assert_eq!(focused(&v), "in");
    });
}

#[test]
fn accesskey_activates_a_summary_and_honors_a_canceled_click() {
    big_stack(|| {
        let mut v = scripted_view(
            "<!DOCTYPE html><details id=d><summary id=s accesskey=s>more</summary>\
             <p>text</p></details>",
        );
        key_with(&mut v, Key::Char('s'), access());
        v.evaluate_script(
            "console.log(document.getElementById('d').open,document.activeElement.id)",
        );
        assert_eq!(console(&settle(&mut v)), ["true s"]);
        let mut v = scripted_view(
            "<!DOCTYPE html><input id=c type=checkbox accesskey=c><script>\
             document.getElementById('c').addEventListener('click',e=>e.preventDefault());\
             </script>",
        );
        let check = v.mutate(|e| e.element_by_id("c")).unwrap().unwrap();
        key_with(&mut v, Key::Char('c'), access());
        assert_eq!(focused(&v), "c");
        assert_eq!(v.is_checked(check), Some(false), "the click was canceled");
    });
}

// ---- scrolling focus into view ----

fn spaced_links() -> String {
    let mut s = String::from(
        "<!DOCTYPE html><style>body{margin:0}a{display:block;height:40px;margin-bottom:60px}</style>",
    );
    for i in 0..10 {
        s.push_str(&format!("<a id=l{i} href='/{i}'>{i}</a>"));
    }
    s
}

#[test]
fn focus_scrolls_into_view_with_the_least_movement() {
    let mut v = view(&spaced_links());
    // l0 at 0..40 and l1 at 100..140 are visible: no scrolling.
    key(&mut v, Key::Tab);
    key(&mut v, Key::Tab);
    assert_eq!(v.scroll_y(), 0.0);
    // l2 spans 200..240 in a 200 px viewport: its bottom edge is aligned.
    key(&mut v, Key::Tab);
    assert_eq!(focused(&v), "l2");
    assert_eq!(v.scroll_y(), 40.0);
    // l3 at 300..340.
    key(&mut v, Key::Tab);
    assert_eq!(v.scroll_y(), 140.0);
    // Going back to an element above the viewport aligns its top edge.
    key(&mut v, Key::End);
    key_with(&mut v, Key::Tab, shift());
    assert_eq!(focused(&v), "l2");
    assert_eq!(v.scroll_y(), 200.0);
    key_with(&mut v, Key::Tab, shift());
    key_with(&mut v, Key::Tab, shift());
    assert_eq!(focused(&v), "l0");
    assert_eq!(v.scroll_y(), 0.0);
    // Wrapping from the first to the last scrolls down: l9 ends at 940.
    key_with(&mut v, Key::Tab, shift());
    assert_eq!(focused(&v), "l9");
    assert_eq!(v.scroll_y(), 740.0);
}
