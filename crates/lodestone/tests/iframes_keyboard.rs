//! `<iframe>` end to end (part 3c): keyboard input inside a frame: scrolling its
//! containers and its own scroll (and chaining to the page), Enter on its links, Tab across
//! the page and its frames, and scrolling a Tab stop into view.

use std::sync::Arc;
use std::time::Instant;

use lode_net::MockFetcher;
use lodestone::{
    AllowAll, Engine, EngineConfig, Frame, InputEvent, Key, Modifiers, OpenDisposition,
    PointerButton, Url, View, ViewConfig, ViewEvent, ViewServices,
};

const WHITE: [u8; 4] = [255, 255, 255, 255];
const RED: [u8; 4] = [255, 0, 0, 255];
const BLUE: [u8; 4] = [0, 0, 255, 255];
const GREEN: [u8; 4] = [0, 128, 0, 255];

fn config() -> ViewConfig {
    ViewConfig {
        width: 200,
        height: 200,
        scale_factor: 1.0,
    }
}

/// A view showing `html` at `https://a.test/`.
fn page(html: &str) -> View {
    let engine = Engine::new(EngineConfig::default());
    let mut v = engine.create_view(config(), Box::new(AllowAll));
    v.load_html(html, Url::parse("https://a.test/").unwrap());
    v
}

fn mock_with(pages: &[(&str, String)]) -> Arc<MockFetcher> {
    let mock = Arc::new(MockFetcher::new());
    for (url, body) in pages {
        mock.respond(url, 200, &[("Content-Type", "text/html")], body.as_bytes());
    }
    mock
}

/// A view fetching `url` through `mock`.
fn open(mock: &Arc<MockFetcher>, url: &str) -> View {
    let engine = Engine::new(EngineConfig::default());
    let mut v = engine.create_view_with(
        config(),
        ViewServices {
            delegate: Box::new(AllowAll),
            fetcher: Some(mock.clone() as Arc<dyn lodestone::Fetcher>),
            policy: None,
        },
    );
    v.load_url(url);
    v.pump(Instant::now());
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

/// A primary press (focus only; no release, which could follow a link).
fn down(v: &mut View, x: f32, y: f32) {
    v.send_input(InputEvent::PointerDown {
        x,
        y,
        button: PointerButton::Primary,
        modifiers: Modifiers::default(),
    });
}

/// The focused `id`.
fn focused(v: &View) -> String {
    v.focused_id().unwrap_or_default()
}

/// Presses Tab (`back`: Shift+Tab) `n` times and returns the focused ids.
fn tabs(v: &mut View, n: usize, back: bool) -> Vec<String> {
    (0..n)
        .map(|_| {
            key_with(
                v,
                Key::Tab,
                if back { shift() } else { Modifiers::default() },
            );
            focused(v)
        })
        .collect()
}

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

/// A page whose only content is a borderless 100 x 100 iframe showing `doc` as `srcdoc`
/// (then nothing else; `after` follows it).
fn framed(doc: &str, after: &str) -> String {
    let doc = doc.replace('&', "&amp;").replace('"', "&quot;");
    format!(
        "<!DOCTYPE html><style>body{{margin:0}}</style>\
         <iframe style='border:0;width:100px;height:100px;display:block' srcdoc=\"{doc}\"></iframe>\
         {after}"
    )
}

/// The vertical scroll offset of the frame under the point (in CSS px).
fn frame_scroll(v: &View, x: f32, y: f32) -> f32 {
    v.hit_test(x, y)
        .and_then(|h| h.frame)
        .map_or(-1.0, |f| f.scroll_y)
}

// ---- scroll keys act on the focused frame -----------------------------------------------

#[test]
fn scroll_keys_scroll_the_focused_frame_and_not_the_page() {
    let inner = "<!DOCTYPE html><style>body{margin:0}</style>\
                 <div tabindex=0 id=in style='height:1000px'></div>";
    let mut v = page(&framed(inner, ""));
    // A press inside the frame focuses its focusable block.
    down(&mut v, 10.0, 10.0);
    assert_eq!(focused(&v), "in");
    key(&mut v, Key::ArrowDown);
    assert_eq!(frame_scroll(&v, 10.0, 10.0), 40.0);
    assert_eq!(v.scroll_y(), 0.0, "the page did not scroll");
    // A page is 90% of the frame's viewport.
    key(&mut v, Key::PageDown);
    assert_eq!(frame_scroll(&v, 10.0, 10.0), 130.0);
    key(&mut v, Key::End);
    assert_eq!(frame_scroll(&v, 10.0, 10.0), 900.0, "clamped at the bottom");
    key(&mut v, Key::ArrowDown);
    key(&mut v, Key::PageDown);
    assert_eq!(frame_scroll(&v, 10.0, 10.0), 900.0);
    key(&mut v, Key::Home);
    assert_eq!(frame_scroll(&v, 10.0, 10.0), 0.0);
    key(&mut v, Key::ArrowUp);
    assert_eq!(frame_scroll(&v, 10.0, 10.0), 0.0, "clamped at the top");
    assert_eq!(v.scroll_y(), 0.0);
}

#[test]
fn scroll_keys_chain_from_a_frame_that_cannot_scroll_to_the_page() {
    let inner = "<!DOCTYPE html><style>body{margin:0}</style>\
                 <div tabindex=0 id=in style='height:100px'></div>";
    let mut v = page(&framed(
        inner,
        "<div style='height:2000px;background:blue'></div>",
    ));
    down(&mut v, 10.0, 10.0);
    assert_eq!(focused(&v), "in");
    key(&mut v, Key::ArrowDown);
    assert_eq!(frame_scroll(&v, 10.0, 10.0), 0.0);
    assert_eq!(v.scroll_y(), 40.0, "the page scrolled");
    // Home does not chain: the frame is already at its top, so nothing moves.
    key(&mut v, Key::Home);
    assert_eq!(v.scroll_y(), 40.0);
}

#[test]
fn scroll_keys_scroll_the_frames_own_container_before_the_frame() {
    let inner = "<!DOCTYPE html><style>body{margin:0}</style>\
                 <div style='overflow:auto;height:50px'>\
                 <div tabindex=0 id=in>\
                 <div style='height:40px;background:blue'></div>\
                 <div style='height:40px;background:red'></div>\
                 <div style='height:40px;background:green'></div>\
                 </div></div>";
    let mut v = page(&framed(inner, ""));
    down(&mut v, 10.0, 10.0);
    assert_eq!(focused(&v), "in");
    assert_px(&v.render(), 10, 10, BLUE);
    key(&mut v, Key::ArrowDown);
    let f = v.render();
    assert_px(&f, 10, 10, RED);
    assert_eq!(
        frame_scroll(&v, 10.0, 10.0),
        0.0,
        "the frame did not scroll"
    );
    // A page is 90% of the container's height (45 px); the container stops at 70.
    key(&mut v, Key::PageDown);
    let f = v.render();
    assert_px(&f, 10, 10, GREEN);
    assert_eq!(frame_scroll(&v, 10.0, 10.0), 0.0);
    key(&mut v, Key::End);
    let f = v.render();
    assert_px(&f, 10, 40, GREEN);
    key(&mut v, Key::Home);
    assert_px(&v.render(), 10, 10, BLUE);
}

// ---- Tab across the page and its frames -------------------------------------------------

#[test]
fn tab_visits_the_page_and_every_frames_focusables_in_tree_order() {
    let inner = "<!DOCTYPE html><style>body{margin:0}a{display:block;height:20px}</style>\
                 <a id=a href='https://b.test/a'>a</a><a id=b href='https://b.test/b'>b</a>";
    let outer = format!(
        "<!DOCTYPE html><style>body{{margin:0}}a{{display:block;height:20px}}</style>\
         <a id=one href='https://c.test/one'>1</a>{}<a id=two href='https://c.test/two'>2</a>",
        framed(inner, "")
    );
    let mut v = page(&outer);
    assert_eq!(tabs(&mut v, 1, false), ["one"]);
    // The frame's focusables come at the `<iframe>` element, in the frame's tree order.
    assert_eq!(tabs(&mut v, 1, false), ["a"]);
    assert!(v.has_focus());
    assert_eq!(tabs(&mut v, 1, false), ["b"]);
    // Back in the page, then around.
    assert_eq!(tabs(&mut v, 1, false), ["two"]);
    assert_eq!(tabs(&mut v, 1, false), ["one"]);
    // Shift+Tab goes backwards, through the frame again.
    assert_eq!(tabs(&mut v, 1, true), ["two"]);
    assert_eq!(tabs(&mut v, 1, true), ["b"]);
    assert_eq!(tabs(&mut v, 1, true), ["a"]);
    assert_eq!(tabs(&mut v, 1, true), ["one"]);
    assert_eq!(tabs(&mut v, 1, true), ["two"], "wraps backwards");
}

#[test]
fn positive_tabindex_values_come_first_across_the_page_and_its_frames() {
    let inner = "<!DOCTYPE html><style>body{margin:0}a{display:block;height:20px}</style>\
                 <a id=in href='https://b.test/in' tabindex=3>i</a>";
    let outer = format!(
        "<!DOCTYPE html><style>body{{margin:0}}a{{display:block;height:20px}}</style>\
         <a id=late href='https://c.test/late'>l</a>{}<a id=early href='https://c.test/early' tabindex=1>e</a>",
        framed(inner, "")
    );
    let mut v = page(&outer);
    assert_eq!(tabs(&mut v, 4, false), ["early", "in", "late", "early"]);
}

#[test]
fn tab_focus_in_a_frame_matches_focus_visible() {
    let inner = "<!DOCTYPE html><style>body{margin:0}\
                 a{display:block;width:100px;height:100px;background:blue}\
                 a:focus-visible{background:red}</style><a id=in href='https://b.test/'>x</a>";
    let mut v = page(&framed(inner, ""));
    assert_px(&v.render(), 50, 50, BLUE);
    key(&mut v, Key::Tab);
    assert_eq!(focused(&v), "in");
    assert_px(&v.render(), 50, 50, RED);
    // A press in another frame's document clears this one's focus and does not match
    // `:focus-visible`.
    let inner2 = "<!DOCTYPE html><style>body{margin:0}a{display:block;width:100px;height:100px}</style>\
                  <a id=two href='https://d.test/'>y</a>";
    let mut v2 = page(&format!(
        "<!DOCTYPE html><style>body{{margin:0}}</style>\
         <iframe style='border:0;width:100px;height:100px;display:block' srcdoc=\"{}\"></iframe>\
         <iframe style='border:0;width:100px;height:100px;display:block' srcdoc=\"{}\"></iframe>",
        inner.replace('&', "&amp;").replace('"', "&quot;"),
        inner2.replace('&', "&amp;").replace('"', "&quot;")
    ));
    key(&mut v2, Key::Tab);
    assert_eq!(focused(&v2), "in");
    assert_px(&v2.render(), 50, 50, RED);
    down(&mut v2, 50.0, 150.0);
    assert_eq!(focused(&v2), "two");
    assert_px(&v2.render(), 50, 50, BLUE);
}

// ---- Enter on a frame's link ------------------------------------------------------------

#[test]
fn enter_activates_the_focused_link_of_a_frame() {
    let inner = "<!DOCTYPE html><style>body{margin:0}\
                 a{display:block;width:100px;height:100px;background:blue}</style>\
                 <a id=l href='https://b.test/next'>x</a>";
    let mock = mock_with(&[
        ("https://a.test/page", framed(inner, "")),
        ("https://a.test/inner", inner.to_string()),
        (
            "https://b.test/next",
            "<!DOCTYPE html><style>body{margin:0;background:red}</style>".to_string(),
        ),
    ]);
    let mut v = open(&mock, "https://a.test/page");
    assert_eq!(focused(&v), "");
    key(&mut v, Key::Tab);
    assert_eq!(focused(&v), "l");
    assert_px(&v.render(), 50, 50, BLUE);
    key(&mut v, Key::Enter);
    v.pump(Instant::now());
    assert_px(&v.render(), 50, 50, RED);
    assert_eq!(v.url().map(Url::as_str), Some("https://a.test/page"));
    assert!(!v.has_focus(), "the new frame document has no focus");
}

#[test]
fn target_top_on_a_frames_link_navigates_the_view() {
    let inner = "<!DOCTYPE html><style>body{margin:0}\
                 a{display:block;width:100px;height:100px;background:blue}</style>\
                 <a id=l href='https://b.test/top' target=_top>x</a>";
    let mock = mock_with(&[
        ("https://a.test/page", framed(inner, "")),
        ("https://a.test/inner", inner.to_string()),
        (
            "https://b.test/top",
            "<!DOCTYPE html><style>body{margin:0;background:green}</style>".to_string(),
        ),
    ]);
    let mut v = open(&mock, "https://a.test/page");
    key(&mut v, Key::Tab);
    assert_eq!(focused(&v), "l");
    key(&mut v, Key::Enter);
    v.pump(Instant::now());
    assert_eq!(v.url().map(Url::as_str), Some("https://b.test/top"));
    assert_px(&v.render(), 150, 150, GREEN);
}

#[test]
fn ctrl_enter_on_a_frames_link_asks_for_a_new_view() {
    let inner = "<!DOCTYPE html><style>body{margin:0}\
                 a{display:block;width:100px;height:100px}</style>\
                 <a id=l href='https://b.test/next'>x</a>";
    let mock = mock_with(&[
        ("https://a.test/page", framed(inner, "")),
        ("https://a.test/inner", inner.to_string()),
    ]);
    let mut v = open(&mock, "https://a.test/page");
    v.drain_events();
    key(&mut v, Key::Tab);
    key_with(&mut v, Key::Enter, ctrl());
    let url = Url::parse("https://b.test/next").unwrap();
    assert_eq!(
        v.drain_events()
            .into_iter()
            .filter(|e| matches!(e, ViewEvent::OpenInNewViewRequested { .. }))
            .collect::<Vec<_>>(),
        vec![ViewEvent::OpenInNewViewRequested {
            url,
            disposition: OpenDisposition::NewBackgroundView
        }]
    );
    assert_eq!(v.url().map(Url::as_str), Some("https://a.test/page"));
    assert_px(&v.render(), 50, 50, WHITE);
}

#[test]
fn enter_ignores_a_focused_element_of_a_frame_that_is_not_a_link() {
    let inner = "<!DOCTYPE html><style>body{margin:0}</style>\
                 <div tabindex=0 id=d style='height:100px'></div>";
    let mut v = page(&framed(inner, ""));
    down(&mut v, 10.0, 10.0);
    assert_eq!(focused(&v), "d");
    key(&mut v, Key::Enter);
    assert_eq!(v.url().map(Url::as_str), Some("https://a.test/"));
}

// ---- scrolling a Tab stop into view -----------------------------------------------------

#[test]
fn tab_scrolls_a_frames_element_into_view_then_the_page() {
    let inner = "<!DOCTYPE html><style>body{margin:0}a{display:block;height:20px}</style>\
                 <div style='height:400px'></div>\
                 <a id=in href='https://b.test/in'>x</a>\
                 <div style='height:400px'></div>";
    let outer = format!(
        "<!DOCTYPE html><style>body{{margin:0}}a{{display:block;height:20px}}</style>\
         <a id=p href='https://c.test/p'>p</a>\
         <div style='height:500px'></div>{}",
        framed(inner, "")
    );
    let mut v = page(&outer);
    assert_eq!(tabs(&mut v, 1, false), ["p"]);
    assert_eq!(v.scroll_y(), 0.0);
    // The frame's own scroll brings the link (400..420 in a 100 px viewport) into view, then
    // the page scrolls the frame's content box (520..620) into view.
    assert_eq!(tabs(&mut v, 1, false), ["in"]);
    // The frame (520..620 on the page) is at the bottom of the viewport after the page
    // scrolled: its link is at the frame's top edge (320).
    assert!((frame_scroll(&v, 10.0, 150.0) - 320.0).abs() < 1.0);
    assert!((v.scroll_y() - 420.0).abs() < 1.0, "{}", v.scroll_y());
}
