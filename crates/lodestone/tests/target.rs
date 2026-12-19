//! `:target` and `:target-within` in pages: the target named by the fragment at load, after
//! same-document fragment navigation, `location.hash` and history traversal; restyled
//! incrementally through the mutation log.

use std::sync::Arc;
use std::time::Instant;

use lode_net::MockFetcher;
use lodestone::{
    AllowAll, Engine, EngineConfig, InputEvent, Modifiers, PointerButton, Url, View, ViewConfig,
    ViewServices,
};

const RED: [u8; 4] = [255, 0, 0, 255];
const BLUE: [u8; 4] = [0, 0, 255, 255];
const GREEN: [u8; 4] = [0, 255, 0, 255];
const YELLOW: [u8; 4] = [255, 255, 0, 255];
const WHITE: [u8; 4] = [255, 255, 255, 255];

fn u(s: &str) -> Url {
    Url::parse(s).unwrap()
}

fn config() -> ViewConfig {
    ViewConfig {
        width: 200,
        height: 100,
        scale_factor: 1.0,
    }
}

/// `#wrap` (150x30) holds `#a` and `#b` (50x10 each); `#c` (50x10) is below it and the block
/// link `#l` (150x10) is last. The rows of the wrap show its own background (y 20..30).
const PAGE: &str = "<!DOCTYPE html><style>body{margin:0}\
#wrap{width:150px;height:30px}#wrap:target-within{background:#0f0}\
.box{height:10px;width:50px;background:#fff}\
#a:target{background:#f00}#b:target{background:#00f}#c:target{background:#ff0}\
#l{display:block;height:10px;background:#0ff}</style>\
<div id=wrap><div id=a class=box></div><div id=b class=box></div></div>\
<div id=c class=box></div><a id=l href=\"#b\">go</a>";

// y: #a 0..10, #b 10..20, #wrap's background 20..30, #c 30..40, #l 40..50.

fn px(f: &lodestone::Frame, x: u32, y: u32) -> [u8; 4] {
    let i = ((y * f.width + x) * 4) as usize;
    [f.rgba[i], f.rgba[i + 1], f.rgba[i + 2], f.rgba[i + 3]]
}

fn setup() -> (Arc<MockFetcher>, View) {
    let mock = Arc::new(MockFetcher::new());
    mock.respond(
        "https://example.test/doc",
        200,
        &[("Content-Type", "text/html")],
        PAGE.as_bytes(),
    );
    mock.respond(
        "https://example.test/frame",
        200,
        &[("Content-Type", "text/html")],
        PAGE.as_bytes(),
    );
    let engine = Engine::new(EngineConfig::default());
    let v = engine.create_view_with(
        config(),
        ViewServices {
            delegate: Box::new(AllowAll),
            fetcher: Some(mock.clone()),
            policy: None,
        },
    );
    (mock, v)
}

fn loaded(fragment: &str) -> View {
    let (_mock, mut v) = setup();
    v.load_url(&format!("https://example.test/doc{fragment}"));
    v.drain_events();
    v.render();
    v
}

fn click(v: &mut View, x: f32, y: f32) {
    let modifiers = Modifiers::default();
    v.send_input(InputEvent::PointerDown {
        x,
        y,
        button: PointerButton::Primary,
        modifiers,
    });
    v.send_input(InputEvent::PointerUp {
        x,
        y,
        button: PointerButton::Primary,
        modifiers,
    });
}

/// `#a` (row 0) is red and the wrap is green (it is an ancestor of the target).
fn is_a(v: &mut View) {
    let f = v.render();
    assert_eq!(px(&f, 5, 5), RED, "#a is the target");
    assert_eq!(px(&f, 5, 15), WHITE);
    assert_eq!(px(&f, 5, 25), GREEN, "#wrap is target-within");
    assert_eq!(px(&f, 5, 35), WHITE);
}

/// `#b` (row 1) is blue and the wrap is green.
fn is_b(v: &mut View) {
    let f = v.render();
    assert_eq!(px(&f, 5, 5), WHITE);
    assert_eq!(px(&f, 5, 15), BLUE, "#b is the target");
    assert_eq!(px(&f, 5, 25), GREEN, "#wrap is target-within");
    assert_eq!(px(&f, 5, 35), WHITE);
}

/// No target (no fragment, an empty one or one that names nothing): no pseudo-class matches.
fn is_none(v: &mut View) {
    let f = v.render();
    assert_eq!(px(&f, 5, 5), WHITE);
    assert_eq!(px(&f, 5, 15), WHITE);
    assert_eq!(px(&f, 5, 25), WHITE, "#wrap is not target-within");
    assert_eq!(px(&f, 5, 35), WHITE);
}

#[test]
fn the_fragment_at_load_styles_the_target_and_its_ancestors() {
    is_b(&mut loaded("#b"));
    is_a(&mut loaded("#a"));
    // `#c` is outside the wrapper: the wrapper is not an ancestor of the target.
    let mut v = loaded("#c");
    let f = v.render();
    assert_eq!(px(&f, 5, 35), YELLOW, "#c is the target");
    assert_eq!(px(&f, 5, 5), WHITE);
    assert_eq!(px(&f, 5, 15), WHITE);
    assert_eq!(px(&f, 5, 25), WHITE);
    // No match when the fragment names nothing, or is empty.
    is_none(&mut loaded(""));
    is_none(&mut loaded("#"));
    is_none(&mut loaded("#nothing-here"));
    // A target that scrolls into view is still styled: a tall spacer above the target.
    let tall = "<!DOCTYPE html><style>body{margin:0}#s{height:500px}#t:target{background:#00f}</style>\
                <div id=s></div><div id=t style=\"height:20px\"></div>";
    let mock = Arc::new(MockFetcher::new());
    mock.respond(
        "https://example.test/tall",
        200,
        &[("Content-Type", "text/html")],
        tall.as_bytes(),
    );
    let engine = Engine::new(EngineConfig::default());
    let mut vp = engine.create_view_with(
        config(),
        ViewServices {
            delegate: Box::new(AllowAll),
            fetcher: Some(mock),
            policy: None,
        },
    );
    vp.load_url("https://example.test/tall#t");
    vp.drain_events();
    assert_eq!(vp.scroll_y(), 420.0, "the target is scrolled to");
    let f = vp.render();
    // `#t` is 500..520 in the document: on screen at 80..100 after scrolling 420.
    assert_eq!(px(&f, 5, 85), BLUE, "#t is the target on screen");
}

#[test]
fn a_fragment_link_click_restyles_incrementally() {
    let (_mock, mut v) = setup();
    v.load_url("https://example.test/doc");
    v.drain_events();
    is_none(&mut v);
    let before = v.debug_counters();
    click(&mut v, 5.0, 45.0);
    assert_eq!(v.url().unwrap().fragment(), Some("b"));
    is_b(&mut v);
    let after = v.debug_counters();
    assert_eq!(after.restyles, before.restyles, "no full restyle");
    assert!(
        after.incremental_restyles > before.incremental_restyles,
        "a restyle from the mutation log: {after:?}"
    );
    // Clicking the same link again scrolls back to the target without a new entry.
    v.send_input(InputEvent::Wheel { delta_y: -10.0 });
    click(&mut v, 5.0, 45.0);
    is_b(&mut v);
}

#[test]
fn same_document_load_url_changes_the_target() {
    let mut v = loaded("#b");
    is_b(&mut v);
    let before = v.debug_counters();
    v.load_url("https://example.test/doc#a");
    is_a(&mut v);
    v.load_url("https://example.test/doc#c");
    let f = v.render();
    assert_eq!(px(&f, 5, 35), YELLOW);
    assert_eq!(px(&f, 5, 25), WHITE);
    // A fragment that names nothing, and an empty fragment, remove the target.
    v.load_url("https://example.test/doc#nothing-here");
    is_none(&mut v);
    v.load_url("https://example.test/doc#");
    is_none(&mut v);
    v.load_url("https://example.test/doc#a");
    is_a(&mut v);
    let after = v.debug_counters();
    assert_eq!(after.restyles, before.restyles, "no full restyle");
    assert!(
        after.incremental_restyles > before.incremental_restyles,
        "restyles from the mutation log: {after:?}"
    );
}

#[test]
fn history_traversal_restores_the_target() {
    let mut v = loaded("");
    is_none(&mut v);
    v.load_url("https://example.test/doc#a");
    is_a(&mut v);
    v.load_url("https://example.test/doc#b");
    is_b(&mut v);
    v.go_back().unwrap();
    assert_eq!(v.url().unwrap().fragment(), Some("a"));
    is_a(&mut v);
    v.go_back().unwrap();
    assert_eq!(v.url().unwrap().fragment(), None);
    is_none(&mut v);
    v.go_forward().unwrap();
    is_a(&mut v);
    v.go_forward().unwrap();
    assert_eq!(v.url().unwrap().fragment(), Some("b"));
    is_b(&mut v);
    assert!(!v.can_go_forward());
}

#[test]
fn location_hash_changes_the_target() {
    std::thread::Builder::new()
        .stack_size(256 << 20)
        .spawn(|| {
            let html = format!(
                "{PAGE}<script>setTimeout(function () {{ location.hash = 'b' }}, 0)</script>"
            );
            let engine = Engine::new(EngineConfig {
                scripting: true,
                ..Default::default()
            });
            let mut v = engine.create_view(config(), Box::new(AllowAll));
            v.load_html(&html, u("https://a.test/doc"));
            v.drain_events();
            is_none(&mut v);
            // The timer fires on a pump and its navigation is taken in by the next one.
            let t0 = Instant::now();
            for _ in 0..4 {
                v.pump(t0 + std::time::Duration::from_millis(1));
                v.drain_events();
                if v.url().unwrap().fragment() == Some("b") {
                    break;
                }
            }
            assert_eq!(v.url().unwrap().fragment(), Some("b"));
            is_b(&mut v);
        })
        .expect("spawn the script thread")
        .join()
        .unwrap_or_else(|e| std::panic::resume_unwind(e));
}

#[test]
fn an_iframe_has_its_own_target_and_fragment_links() {
    let mock = Arc::new(MockFetcher::new());
    let page = "<!DOCTYPE html><style>body{margin:0}\
                iframe{border:0;width:150px;height:60px;display:block}</style>\
                <iframe src=\"/frame\"></iframe>";
    mock.respond(
        "https://example.test/doc",
        200,
        &[("Content-Type", "text/html")],
        page.as_bytes(),
    );
    mock.respond(
        "https://example.test/frame",
        200,
        &[("Content-Type", "text/html")],
        PAGE.as_bytes(),
    );
    let engine = Engine::new(EngineConfig::default());
    let mut v = engine.create_view_with(
        config(),
        ViewServices {
            delegate: Box::new(AllowAll),
            fetcher: Some(mock),
            policy: None,
        },
    );
    v.load_url("https://example.test/doc");
    v.drain_events();
    // No fragment: the frame document has no target.
    is_none(&mut v);
    // The frame's link navigates only the frame's fragment: its target becomes `#b`, and its
    // own styles restyle without a full restyle of the frame.
    click(&mut v, 5.0, 45.0);
    v.drain_events();
    is_b(&mut v);
}
