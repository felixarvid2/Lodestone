//! `<iframe>` end to end (part 3c): keyboard input inside a frame's document. Scroll keys act
//! on the focused frame's containers and its own scroll (what it does not take chains to the
//! page), Enter activates the frame's focused link and Tab visits the page's and every frame's
//! focusables in one sequence.

use std::cell::RefCell;
use std::rc::Rc;
use std::sync::Arc;
use std::time::Instant;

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

fn plain(html: &str) -> View {
    let engine = Engine::new(EngineConfig::default());
    let mut v = engine.create_view(config(), Box::new(AllowAll));
    v.load_html(html, Url::parse("https://a.test/").unwrap());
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

/// A page with a 100 x 100 borderless iframe showing `doc` as `srcdoc`, and a tall block
/// below it so that the page itself can scroll.
fn tall_page(doc: &str) -> String {
    let doc = doc.replace('&', "&amp;").replace('"', "&quot;");
    format!(
        "<!DOCTYPE html><style>body{{margin:0}}\
         iframe{{border:0;width:100px;height:100px;display:block}}</style>\
         <iframe srcdoc=\"{doc}\"></iframe><div style='height:1000px'></div>"
    )
}

/// The frame's vertical scroll offset, read through a hit test inside it.
fn frame_scroll(v: &View) -> f32 {
    v.hit_test(10.0, 10.0)
        .and_then(|h| h.frame)
        .map_or(-1.0, |f| f.scroll_y)
}

fn px(v: &mut View, x: usize, y: usize) -> [u8; 3] {
    let f = v.render();
    let i = (y * f.width as usize + x) * 4;
    [f.rgba[i], f.rgba[i + 1], f.rgba[i + 2]]
}

/// A borderless 100 x 100 iframe with a 100 x 100 link at its top left.
fn linked(color: &str, attrs: &str) -> String {
    format!(
        "<!DOCTYPE html><style>body{{margin:0}}\
         a{{display:block;width:100px;height:100px;background:{color}}}</style>\
         <a {attrs}></a>"
    )
}

fn quoted(html: &str) -> String {
    html.replace('&', "&amp;").replace('"', "&quot;")
}

/// A page with a 100 x 100 iframe that `src` loads, and a 300 x 300 view.
fn mock_view(mock: &Arc<MockFetcher>, policy: Option<Arc<dyn lodestone::ResourcePolicy>>) -> View {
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
            policy,
        },
    );
    v.load_url("https://a.test/page");
    v.pump(Instant::now());
    v.drain_events();
    v
}

// ---- scroll keys ---------------------------------------------------------------------------

#[test]
fn scroll_keys_scroll_the_focused_frames_own_scroll_not_the_page() {
    let doc = "<!DOCTYPE html><style>body{margin:0}\
        div{height:800px;background:blue}a{display:block;height:40px}</style>\
        <a id='a' href='https://b.test/'></a><div></div>";
    let mut v = plain(&tall_page(doc));
    press(&mut v, 10.0, 10.0);
    assert_eq!(focused(&v), "a");
    key(&mut v, Key::ArrowDown);
    assert_eq!(frame_scroll(&v), 40.0);
    assert_eq!(v.scroll_y(), 0.0, "the page did not scroll");
    // PageDown and Space are 90% of the frame's viewport (no scroll container around focus).
    key(&mut v, Key::PageDown);
    assert_eq!(frame_scroll(&v), 130.0);
    key(&mut v, Key::Space);
    assert_eq!(frame_scroll(&v), 220.0);
    key_with(&mut v, Key::Space, shift());
    assert_eq!(frame_scroll(&v), 130.0);
    key(&mut v, Key::PageUp);
    assert_eq!(frame_scroll(&v), 40.0);
    key(&mut v, Key::ArrowUp);
    key(&mut v, Key::ArrowUp);
    assert_eq!(frame_scroll(&v), 0.0, "clamped at the top");
    key(&mut v, Key::End);
    assert_eq!(frame_scroll(&v), 740.0, "the frame's maximum");
    key(&mut v, Key::Home);
    assert_eq!(frame_scroll(&v), 0.0);
    assert_eq!(v.scroll_y(), 0.0, "Home and End never chain to the page");
}

#[test]
fn scroll_keys_scroll_the_frames_containers_before_its_own_scroll() {
    let doc = "<!DOCTYPE html><style>body{margin:0}\
        div.scroll{height:100px;overflow:auto;background:blue}\
        div.inner{height:90px;background:blue}\
        div.tail{height:410px;background:red}\
        a{display:block;height:10px}</style>\
        <div class='scroll'><div class='inner'><a id='a' href='https://b.test/'></a></div>\
        <div class='tail'></div></div>";
    let mut v = plain(&tall_page(doc));
    press(&mut v, 10.0, 5.0);
    assert_eq!(focused(&v), "a");
    // PageDown is 90% of the container's height; the container scrolls, the frame does not.
    key(&mut v, Key::PageDown);
    assert_eq!(frame_scroll(&v), 0.0);
    let f = v.render();
    let i = (10 * f.width as usize + 10) * 4;
    let top = [f.rgba[i], f.rgba[i + 1], f.rgba[i + 2]];
    assert!(
        top == [255, 0, 0] || top == [0, 0, 255],
        "the container's content moved: {top:?}"
    );
    assert_eq!(top, [255, 0, 0], "the container scrolled to its red tail");
}

#[test]
fn what_the_frame_does_not_take_chains_to_the_page() {
    // The frame's document is exactly its viewport: it cannot scroll.
    let doc = "<!DOCTYPE html><style>body{margin:0}\
        a{display:block;width:100px;height:100px}</style>\
        <a id='a' href='https://b.test/'></a>";
    let mut v = plain(&tall_page(doc));
    press(&mut v, 10.0, 10.0);
    key(&mut v, Key::ArrowDown);
    assert_eq!(frame_scroll(&v), 0.0);
    assert_eq!(v.scroll_y(), 40.0, "the page took what the frame did not");
    // Home and End never chain: the page stays where it is.
    key(&mut v, Key::End);
    assert_eq!(frame_scroll(&v), 0.0);
    assert_eq!(v.scroll_y(), 40.0);
}

#[test]
fn modified_keys_do_not_scroll_a_frame() {
    let doc = "<!DOCTYPE html><style>body{margin:0}\
        div{height:800px}a{display:block;height:40px}</style>\
        <a id='a' href='https://b.test/'></a><div></div>";
    let mut v = plain(&tall_page(doc));
    press(&mut v, 10.0, 10.0);
    key_with(&mut v, Key::ArrowDown, ctrl());
    key_with(
        &mut v,
        Key::End,
        Modifiers {
            alt: true,
            ..Modifiers::default()
        },
    );
    assert_eq!(frame_scroll(&v), 0.0);
    assert_eq!(v.scroll_y(), 0.0);
}

// ---- Tab ------------------------------------------------------------------------------------

fn framed(doc: &str) -> String {
    format!(
        "<!DOCTYPE html><style>body{{margin:0}}a{{display:block;height:20px}}\
         iframe{{border:0;width:100px;height:100px;display:block}}</style>\
         <a id='p1' href='https://a.test/1'>1</a>\
         <iframe srcdoc=\"{}\"></iframe>\
         <a id='p2' href='https://a.test/2'>2</a>",
        quoted(doc)
    )
}

#[test]
fn tab_reaches_a_nested_frames_focusables_at_its_iframe() {
    let inner = "<!DOCTYPE html><style>body{margin:0}\
        a{display:block;height:10px}</style>\
        <a id='n1' href='https://b.test/n'>n1</a>";
    let outer = format!(
        "<!DOCTYPE html><style>body{{margin:0}}a{{display:block;height:10px}}\
         iframe{{border:0;width:50px;height:50px;display:block}}</style>\
         <a id='o1' href='https://b.test/o1'>o1</a><iframe srcdoc=\"{}\"></iframe>\
         <a id='o2' href='https://b.test/o2'>o2</a>",
        quoted(inner)
    );
    let html = format!(
        "<!DOCTYPE html><style>body{{margin:0}}a{{display:block;height:10px}}\
         iframe{{border:0;width:100px;height:100px;display:block}}</style>\
         <a id='p1' href='https://a.test/1'>p1</a><iframe srcdoc=\"{}\"></iframe>\
         <a id='p2' href='https://a.test/2'>p2</a>",
        quoted(&outer)
    );
    let mut v = plain(&html);
    assert_eq!(
        tabs(&mut v, 5, false),
        ["p1", "o1", "n1", "o2", "p2"],
        "a nested frame's focusables sit at its own <iframe>"
    );
}

#[test]
fn scroll_keys_scroll_the_innermost_focused_frame() {
    let inner = "<!DOCTYPE html><style>body{margin:0}\
        a{display:block;height:20px}div{height:300px}</style>\
        <a id='n' href='https://b.test/'></a><div></div>";
    let outer = format!(
        "<!DOCTYPE html><style>body{{margin:0}}\
         iframe{{border:0;width:80px;height:80px;display:block}}div{{height:300px}}\
         </style><iframe srcdoc=\"{}\"></iframe><div></div>",
        quoted(inner)
    );
    let html = format!(
        "<!DOCTYPE html><style>body{{margin:0}}\
         iframe{{border:0;width:100px;height:100px;display:block}}</style>\
         <iframe srcdoc=\"{}\"></iframe><div style='height:1000px'></div>",
        quoted(&outer)
    );
    let mut v = plain(&html);
    press(&mut v, 10.0, 10.0);
    assert_eq!(focused(&v), "n");
    key(&mut v, Key::ArrowDown);
    let hit = v
        .hit_test(10.0, 10.0)
        .and_then(|h| h.frame)
        .expect("the innermost frame");
    assert_eq!(hit.scroll_y, 40.0);
    assert_eq!(v.scroll_y(), 0.0);
}

#[test]
fn tab_visits_the_page_and_every_frames_focusables_in_tree_order() {
    let doc = "<!DOCTYPE html><style>body{margin:0}a{display:block;height:20px}</style>\
        <a id='f1' href='https://b.test/1'>f1</a><a id='f2' href='https://b.test/2'>f2</a>";
    let mut v = plain(&framed(doc));
    assert_eq!(
        tabs(&mut v, 5, false),
        ["p1", "f1", "f2", "p2", "p1"],
        "a frame's focusables sit at its <iframe>"
    );
    assert!(v.has_focus());
}

/// The document of an iframe without a box stays, but takes no focus.
#[test]
fn a_hidden_frame_loses_the_focus_and_its_tab_stops() {
    let doc = "<!DOCTYPE html><style>body{margin:0}a{display:block;height:20px}</style>\
        <a id='f1' href='https://b.test/1'>f1</a>";
    let mut v = plain(&framed(doc));
    assert_eq!(tabs(&mut v, 2, false), ["p1", "f1"]);
    let show = |v: &mut View, style: &str| {
        v.mutate(|e| {
            let frame = e.elements_by_tag("iframe")[0];
            e.set_attribute(frame, "style", style);
        });
        v.render();
    };
    show(&mut v, "display:none");
    assert_eq!((focused(&v).as_str(), v.has_focus()), ("", false));
    assert_eq!(tabs(&mut v, 3, false), ["p1", "p2", "p1"]);
    show(&mut v, "");
    assert_eq!(tabs(&mut v, 2, false), ["f1", "p2"]);
}

#[test]
fn shift_tab_wraps_across_frames() {
    let doc = "<!DOCTYPE html><style>body{margin:0}a{display:block;height:20px}</style>\
        <a id='f1' href='https://b.test/1'>f1</a>";
    let mut v = plain(&framed(doc));
    assert_eq!(tabs(&mut v, 4, true), ["p2", "f1", "p1", "p2"]);
}

#[test]
fn positive_tabindex_comes_first_across_the_page_and_its_frames() {
    let doc = "<!DOCTYPE html><style>body{margin:0}a{display:block;height:20px}</style>\
        <a id='f' href='https://b.test/' tabindex='1'>f</a>";
    let html = format!(
        "<!DOCTYPE html><style>body{{margin:0}}a{{display:block;height:20px}}\
         iframe{{border:0;width:100px;height:100px;display:block}}</style>\
         <a id='z1' href='https://a.test/1'>z1</a>\
         <iframe srcdoc=\"{}\"></iframe>\
         <a id='p' href='https://a.test/2' tabindex='2'>p</a>\
         <a id='z2' href='https://a.test/3'>z2</a>",
        quoted(doc)
    );
    let mut v = plain(&html);
    assert_eq!(tabs(&mut v, 5, false), ["f", "p", "z1", "z2", "f"]);
}

#[test]
fn tab_focus_matches_focus_visible_in_the_frame_and_clears_other_focus() {
    let doc = "<!DOCTYPE html><style>body{margin:0}\
        a{display:block;width:100px;height:100px;background:blue}\
        a:focus-visible{background:red}</style>\
        <a id='f' href='https://b.test/'></a>";
    let html = format!(
        "<!DOCTYPE html><style>body{{margin:0}}\
         a{{display:block;width:100px;height:100px;background:green}}\
         a:focus-visible{{background:red}}\
         iframe{{border:0;width:100px;height:100px;display:block}}</style>\
         <a id='p' href='https://a.test/1'></a><iframe srcdoc=\"{}\"></iframe>",
        quoted(doc)
    );
    let mut v = plain(&html);
    key(&mut v, Key::Tab);
    assert_eq!(focused(&v), "p");
    assert_eq!(px(&mut v, 10, 10), [255, 0, 0]);
    assert_eq!(px(&mut v, 10, 110), [0, 0, 255], "the frame has no focus");
    key(&mut v, Key::Tab);
    assert_eq!(focused(&v), "f");
    assert_eq!(
        px(&mut v, 10, 110),
        [255, 0, 0],
        "the frame's link matches :focus-visible"
    );
    assert_eq!(
        px(&mut v, 10, 10),
        [0, 128, 0],
        "the page's link lost focus"
    );
}

#[test]
fn tab_focus_scrolls_the_element_into_view_through_its_frame() {
    let doc = "<!DOCTYPE html><style>body{margin:0}\
        a{display:block;height:40px;margin-bottom:60px}</style>\
        <a id='f0' href='https://b.test/0'>0</a><a id='f1' href='https://b.test/1'>1</a>\
        <a id='f2' href='https://b.test/2'>2</a><a id='f3' href='https://b.test/3'>3</a>";
    let mut v = plain(&tall_page(doc));
    // Focus the frame's document by pointer, then Tab from its first link; the third link
    // (200..240) is past the 100 px frame viewport.
    press(&mut v, 10.0, 10.0);
    assert_eq!(focused(&v), "f0");
    key(&mut v, Key::Tab);
    key(&mut v, Key::Tab);
    assert_eq!(focused(&v), "f2");
    assert_eq!(frame_scroll(&v), 140.0, "the frame scrolled the least");
    assert_eq!(v.scroll_y(), 0.0);
    // The page itself brings the outermost iframe into view when the frame cannot.
    let mut v = plain(&tall_page(
        "<!DOCTYPE html><style>body{margin:0}a{display:block;height:40px}\
         div{height:600px}</style>\
         <a id='a' href='https://b.test/0'>0</a><a id='b' href='https://b.test/1'>1</a>\
         <div></div><a id='c' href='https://b.test/2'>2</a>",
    ));
    press(&mut v, 10.0, 10.0);
    key(&mut v, Key::Tab);
    key(&mut v, Key::Tab);
    assert_eq!(focused(&v), "c");
    assert_eq!(frame_scroll(&v), 620.0, "the frame scrolled");
    assert_eq!(v.scroll_y(), 0.0);
}

// ---- Enter ----------------------------------------------------------------------------------

type Log = Rc<RefCell<Vec<(String, NavigationCause)>>>;

struct Recorder(Log);

impl EmbedderDelegate for Recorder {
    fn navigation_request(&self, r: &NavigationRequest) -> NavigationDecision {
        self.0.borrow_mut().push((r.url.to_string(), r.cause));
        NavigationDecision::Allow
    }
}

fn nav_view(html: &str, mock: &Arc<MockFetcher>) -> (View, Log) {
    let log = Rc::new(RefCell::new(Vec::new()));
    let engine = Engine::new(EngineConfig::default());
    let mut v = engine.create_view_with(
        ViewConfig {
            width: 300,
            height: 300,
            scale_factor: 1.0,
        },
        ViewServices {
            delegate: Box::new(Recorder(Rc::clone(&log))),
            fetcher: Some(mock.clone()),
            policy: None,
        },
    );
    v.load_html(html, Url::parse("https://a.test/page").unwrap());
    log.borrow_mut().clear();
    v.drain_events();
    (v, log)
}

fn one_page_mock() -> Arc<MockFetcher> {
    let mock = Arc::new(MockFetcher::new());
    mock.respond(
        "https://a.test/next",
        200,
        &[("Content-Type", "text/html")],
        b"<title>Next</title><p>next page</p>",
    );
    mock
}

#[test]
fn enter_activates_a_link_of_the_focused_frame_like_a_click_there() {
    let mock = one_page_mock();
    let doc = linked("red", "href='/next'");
    let html = format!(
        "<!DOCTYPE html><style>body{{margin:0}}\
         iframe{{border:0;width:100px;height:100px;display:block}}</style>\
         <iframe srcdoc=\"{}\"></iframe>",
        quoted(&doc)
    );
    let (mut v, log) = nav_view(&html, &mock);
    press(&mut v, 10.0, 10.0);
    assert!(v.has_focus());
    key(&mut v, Key::Enter);
    v.render();
    assert!(
        log.borrow().is_empty(),
        "the link has no target: the frame navigates"
    );
    assert_eq!(
        v.url().map(Url::as_str),
        Some("https://a.test/page"),
        "the page did not navigate"
    );
    let frame = v
        .hit_test(10.0, 10.0)
        .and_then(|h| h.frame)
        .expect("the frame has a document");
    assert_eq!(frame.url.as_str(), "https://a.test/next");
}

#[test]
fn enter_on_a_top_targeted_link_of_a_frame_navigates_the_view() {
    let mock = one_page_mock();
    let doc = linked("red", "href='/next' target='_top'");
    let html = format!(
        "<!DOCTYPE html><style>body{{margin:0}}\
         iframe{{border:0;width:100px;height:100px;display:block}}</style>\
         <iframe srcdoc=\"{}\"></iframe>",
        quoted(&doc)
    );
    let (mut v, log) = nav_view(&html, &mock);
    press(&mut v, 10.0, 10.0);
    key(&mut v, Key::Enter);
    assert_eq!(
        *log.borrow(),
        vec![(
            "https://a.test/next".to_string(),
            NavigationCause::LinkClick
        )]
    );
    assert_eq!(v.url().map(Url::as_str), Some("https://a.test/next"));
}

#[test]
fn ctrl_enter_on_a_frame_link_asks_for_a_new_view() {
    let mock = one_page_mock();
    let doc = linked("red", "href='/next'");
    let html = format!(
        "<!DOCTYPE html><style>body{{margin:0}}\
         iframe{{border:0;width:100px;height:100px;display:block}}</style>\
         <iframe srcdoc=\"{}\"></iframe>",
        quoted(&doc)
    );
    let (mut v, log) = nav_view(&html, &mock);
    press(&mut v, 10.0, 10.0);
    key_with(&mut v, Key::Enter, ctrl());
    let url = Url::parse("https://a.test/next").unwrap();
    assert!(log.borrow().is_empty(), "the delegate was not asked");
    assert!(
        v.drain_events()
            .contains(&ViewEvent::OpenInNewViewRequested {
                url,
                disposition: OpenDisposition::NewBackgroundView
            })
    );
    assert_eq!(v.url().map(Url::as_str), Some("https://a.test/page"));
}

#[test]
fn enter_ignores_a_frame_element_that_is_not_a_link() {
    let mock = one_page_mock();
    let doc = "<!DOCTYPE html><style>body{margin:0}\
        div{width:100px;height:100px;background:blue}</style>\
        <div id='d' tabindex='0'></div>";
    let html = format!(
        "<!DOCTYPE html><style>body{{margin:0}}\
         iframe{{border:0;width:100px;height:100px;display:block}}</style>\
         <iframe srcdoc=\"{}\"></iframe>",
        quoted(doc)
    );
    let (mut v, log) = nav_view(&html, &mock);
    press(&mut v, 10.0, 10.0);
    key(&mut v, Key::Enter);
    v.render();
    assert!(log.borrow().is_empty());
    assert!(
        !v.drain_events()
            .iter()
            .any(|e| matches!(e, ViewEvent::OpenInNewViewRequested { .. }))
    );
    let frame = v
        .hit_test(10.0, 10.0)
        .and_then(|h| h.frame)
        .expect("the frame still shows its document");
    assert_eq!(frame.url.as_str(), "about:srcdoc");
}

#[test]
fn a_mock_fetcher_frame_keeps_its_own_scroll_after_a_link_navigation() {
    let mock = one_page_mock();
    let html = "<!DOCTYPE html><style>body{margin:0}\
        iframe{border:0;width:100px;height:100px;display:block}</style>\
        <iframe src='https://a.test/one'></iframe><div style='height:1000px'></div>";
    mock.respond(
        "https://a.test/page",
        200,
        &[("Content-Type", "text/html")],
        html.as_bytes(),
    );
    mock.respond(
        "https://a.test/one",
        200,
        &[("Content-Type", "text/html")],
        b"<style>body{margin:0}div{height:800px}a{display:block;height:40px}</style>\
          <a id='a' href='https://a.test/next'></a><div></div>",
    );
    let mut v = mock_view(&mock, None);
    press(&mut v, 10.0, 10.0);
    key(&mut v, Key::ArrowDown);
    assert_eq!(frame_scroll(&v), 40.0);
    // Enter navigates the frame itself: the new document starts at scroll 0.
    key(&mut v, Key::Enter);
    v.render();
    let frame = v
        .hit_test(10.0, 10.0)
        .and_then(|h| h.frame)
        .expect("the frame has its new document");
    assert_eq!(frame.url.as_str(), "https://a.test/next");
    assert_eq!(frame.scroll_y, 0.0);
    assert_eq!(v.scroll_y(), 0.0);
}
