//! `<iframe>` end to end (part 3i): a frame document's own horizontal scroll offset. Paint,
//! hit testing, the wheel, the scroll keys, scroll chaining to the page's containers, the
//! frame's horizontal viewport scrollbar and `position: sticky` boxes for `scroll_x`.

use lodestone::{
    AllowAll, Engine, EngineConfig, FrameHit, InputEvent, Key, Modifiers, PointerButton, Url, View,
    ViewConfig,
};

const WHITE: [u8; 3] = [255, 255, 255];
const RED: [u8; 3] = [255, 0, 0];
const BLUE: [u8; 3] = [0, 0, 255];
const GREEN: [u8; 3] = [0, 255, 0];

fn config() -> ViewConfig {
    ViewConfig {
        width: 200,
        height: 200,
        scale_factor: 1.0,
    }
}

fn view_with(html: &str, show_scrollbars: bool) -> View {
    let engine = Engine::new(EngineConfig {
        show_scrollbars,
        ..EngineConfig::default()
    });
    let mut v = engine.create_view(config(), Box::new(AllowAll));
    v.load_html(html, Url::parse("https://a.test/").unwrap());
    v.drain_events();
    v
}

fn view(html: &str) -> View {
    view_with(html, false)
}

fn quoted(html: &str) -> String {
    html.replace('&', "&amp;").replace('"', "&quot;")
}

/// A page whose top-left 100 x 100 borderless iframe shows `doc` as `srcdoc`.
fn framed(doc: &str) -> String {
    format!(
        "<!DOCTYPE html><style>body{{margin:0}}\
         iframe{{border:0;width:100px;height:100px;display:block}}</style>\
         <iframe srcdoc=\"{}\"></iframe>",
        quoted(doc)
    )
}

/// A frame document 400 px wide (the frame viewport is 100 px, so it scrolls horizontally):
/// red from 0 to 100 and blue from 300 to 400.
const WIDE_DOC: &str = "<!DOCTYPE html><body style='margin:0'>\
    <div id='red' style='position:absolute;left:0;top:0;width:100px;height:100px;\
    background:red'></div>\
    <div id='blue' style='position:absolute;left:300px;top:0;width:100px;height:100px;\
    background:blue'></div>";

fn px(v: &mut View, x: usize, y: usize) -> [u8; 3] {
    let f = v.render();
    let i = (y * f.width as usize + x) * 4;
    [f.rgba[i], f.rgba[i + 1], f.rgba[i + 2]]
}

/// The innermost frame's hit at the page point, if the point is inside one.
fn at(v: &View, x: f32, y: f32) -> Option<FrameHit> {
    v.hit_test(x, y).and_then(|h| h.frame)
}

fn frame(v: &View) -> FrameHit {
    at(v, 50.0, 50.0).expect("a frame document at the point")
}

fn scroll_x(v: &View) -> f32 {
    frame(v).scroll_x
}

fn wheel(v: &mut View, x: f32, y: f32, dx: f32, dy: f32) {
    v.send_input(InputEvent::WheelAt {
        x,
        y,
        delta_x: dx,
        delta_y: dy,
    });
}

fn down(v: &mut View, x: f32, y: f32) {
    v.send_input(InputEvent::PointerDown {
        x,
        y,
        button: PointerButton::Primary,
        modifiers: Modifiers::default(),
    });
}

fn up(v: &mut View, x: f32, y: f32) {
    v.send_input(InputEvent::PointerUp {
        x,
        y,
        button: PointerButton::Primary,
        modifiers: Modifiers::default(),
    });
}

fn mv(v: &mut View, x: f32, y: f32) {
    v.send_input(InputEvent::PointerMove { x, y });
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

// ---- paint and hit testing ----------------------------------------------------------------

#[test]
fn paint_and_hit_testing_follow_the_frames_horizontal_scroll() {
    let mut v = view(&framed(WIDE_DOC));
    assert_eq!(scroll_x(&v), 0.0);
    assert_eq!(frame(&v).id.as_deref(), Some("red"));
    assert_eq!(px(&mut v, 50, 50), RED);
    wheel(&mut v, 50.0, 50.0, 300.0, 0.0);
    assert_eq!(scroll_x(&v), 300.0);
    assert_eq!(frame(&v).id.as_deref(), Some("blue"));
    assert_eq!(px(&mut v, 50, 50), BLUE, "the content moved left by 300 px");
    // Back past the start clamps at 0.
    wheel(&mut v, 50.0, 50.0, -400.0, 0.0);
    assert_eq!(scroll_x(&v), 0.0);
    assert_eq!(frame(&v).id.as_deref(), Some("red"));
    assert_eq!(px(&mut v, 50, 50), RED);
}

#[test]
fn the_wheel_clamps_at_the_frames_maximum_and_ignores_hostile_input() {
    let mut v = view(&framed(WIDE_DOC));
    wheel(&mut v, 50.0, 50.0, 1.0e9, 0.0);
    assert_eq!(scroll_x(&v), 300.0, "the document is 400 px wide");
    wheel(&mut v, 50.0, 50.0, f32::NAN, 0.0);
    assert_eq!(scroll_x(&v), 300.0);
    wheel(&mut v, 50.0, 50.0, f32::INFINITY, 0.0);
    assert_eq!(scroll_x(&v), 300.0);
    // A point on the frame's border or outside it does not scroll the frame.
    wheel(&mut v, 150.0, 50.0, -100.0, 0.0);
    assert_eq!(scroll_x(&v), 300.0);
    wheel(&mut v, f32::NAN, 0.0, -100.0, 0.0);
    assert_eq!(scroll_x(&v), 300.0);
}

#[test]
fn a_frame_wider_than_its_box_scrolls_both_axes_independently() {
    let doc = "<!DOCTYPE html><body style='margin:0'>\
        <div style='width:400px;height:400px;background:red'></div></body>";
    let mut v = view(&framed(doc));
    wheel(&mut v, 50.0, 50.0, 120.0, 0.0);
    assert_eq!(scroll_x(&v), 120.0);
    assert_eq!(frame(&v).scroll_y, 0.0, "the horizontal wheel moved y");
    wheel(&mut v, 50.0, 50.0, 0.0, 80.0);
    assert_eq!(scroll_x(&v), 120.0);
    assert_eq!(frame(&v).scroll_y, 80.0);
    wheel(&mut v, 50.0, 50.0, 0.0, 1.0e9);
    assert_eq!(frame(&v).scroll_y, 300.0);
    assert_eq!(scroll_x(&v), 120.0, "the vertical wheel moved x");
}

// ---- scroll containers inside a frame -----------------------------------------------------

#[test]
fn the_wheel_scrolls_a_frames_horizontal_container_before_the_frame() {
    // A 100 x 100 scroll container holding 400 px of content (a blue block from 300 to 400);
    // the frame's own document fits its 100 px width, so only the container scrolls.
    let doc = "<!DOCTYPE html><body style='margin:0'>\
        <div style='width:100px;height:100px;overflow-x:auto;overflow-y:hidden'>\
        <div style='width:400px;height:100px;background:red'>\
        <div style='margin-left:300px;width:100px;height:100px;background:blue'></div>\
        </div></div></body>";
    let mut v = view(&framed(doc));
    assert_eq!(px(&mut v, 50, 50), RED);
    wheel(&mut v, 50.0, 50.0, 50.0, 0.0);
    assert_eq!(scroll_x(&v), 0.0, "the frame itself does not overflow");
    assert_eq!(px(&mut v, 50, 50), RED);
    wheel(&mut v, 50.0, 50.0, 250.0, 0.0);
    assert_eq!(px(&mut v, 50, 50), BLUE);
}

// ---- scroll keys -------------------------------------------------------------------------

/// A frame document that fits horizontally, with a 100 x 100 horizontal scroll container:
/// a 40 x 40 focusable green block and then 360 px of red.
const CONTAINER_DOC: &str = "<!DOCTYPE html><body style='margin:0'>\
     <div style='position:relative;width:100px;height:100px;overflow-x:auto;\
     overflow-y:hidden'>\
     <div style='width:400px;height:100px;background:red'></div>\
     <div id='a' tabindex='0' style='position:absolute;left:0;top:0;width:40px;\
     height:40px;background:#00ff00'></div></div></body>";

#[test]
fn left_and_right_scroll_the_focused_frames_horizontal_container_first() {
    let mut v = view(&framed(CONTAINER_DOC));
    assert_eq!(px(&mut v, 20, 20), GREEN);
    down(&mut v, 20.0, 20.0);
    up(&mut v, 20.0, 20.0);
    assert_eq!(v.focused_id().as_deref(), Some("a"));
    key(&mut v, Key::ArrowRight);
    assert_eq!(scroll_x(&v), 0.0, "the frame's own scroll did not move");
    assert_eq!(px(&mut v, 20, 20), RED, "the container scrolled 40 px");
    assert_eq!(frame(&v).scroll_x, 0.0);
    key(&mut v, Key::ArrowLeft);
    assert_eq!(px(&mut v, 20, 20), GREEN, "the container scrolled back");
}

#[test]
fn left_and_right_scroll_the_frames_own_scroll_when_no_container_takes_them() {
    let doc = "<!DOCTYPE html><body style='margin:0'>\
        <div id='a' tabindex='0' style='position:absolute;left:0;top:0;width:10px;\
        height:10px;background:#00ff00'></div>\
        <div style='position:absolute;left:0;top:20px;width:400px;height:80px;\
        background:red'></div></body>";
    let mut v = view(&framed(doc));
    down(&mut v, 5.0, 5.0);
    up(&mut v, 5.0, 5.0);
    assert_eq!(v.focused_id().as_deref(), Some("a"));
    key(&mut v, Key::ArrowRight);
    assert_eq!(scroll_x(&v), 40.0, "one line");
    key(&mut v, Key::ArrowRight);
    assert_eq!(scroll_x(&v), 80.0);
    key(&mut v, Key::ArrowLeft);
    assert_eq!(scroll_x(&v), 40.0);
    for _ in 0..10 {
        key(&mut v, Key::ArrowRight);
    }
    assert_eq!(scroll_x(&v), 300.0, "clamped at the maximum");
    key(&mut v, Key::Home);
    assert_eq!(v.scroll_y(), 0.0, "Home never scrolls x");
    assert_eq!(scroll_x(&v), 300.0);
}

#[test]
fn horizontal_keys_chain_to_a_page_container_around_the_iframe() {
    // The page's 50 px wide container overflows by 50 px; the frame's document fits (green to
    // 10 px, a white gap to 50 px, then blue), so the key's scroll goes to the page's
    // container (the page itself never scrolls horizontally).
    let doc = "<!DOCTYPE html><body style='margin:0'>\
        <div id='a' tabindex='0' style='float:left;width:10px;height:100px;\
        background:#00ff00'></div>\
        <div style='float:left;width:40px;height:100px'></div>\
        <div style='float:left;width:50px;height:100px;background:blue'></div></body>";
    let html = format!(
        "<!DOCTYPE html><style>body{{margin:0}}\
         div{{width:50px;height:100px;overflow-x:auto;overflow-y:hidden}}\
         iframe{{border:0;width:100px;height:100px;display:block}}</style>\
         <div><iframe srcdoc=\"{}\"></iframe></div>",
        quoted(doc)
    );
    let mut v = view(&html);
    assert_eq!(px(&mut v, 5, 50), GREEN);
    down(&mut v, 5.0, 5.0);
    up(&mut v, 5.0, 5.0);
    assert_eq!(v.focused_id().as_deref(), Some("a"));
    key(&mut v, Key::ArrowRight);
    assert_eq!(
        at(&v, 5.0, 50.0).map(|f| f.scroll_x),
        Some(0.0),
        "the frame itself cannot scroll"
    );
    // The page's container moved the iframe left by 40 px: the frame's white gap is at the
    // page's x 5.
    assert_eq!(px(&mut v, 5, 50), WHITE);
    key(&mut v, Key::ArrowRight);
    // The container is clamped at 50, where the frame's blue block covers the page's x 5; the
    // rest of the key's 40 px is dropped (the page never scrolls horizontally).
    assert_eq!(px(&mut v, 5, 50), BLUE);
    assert_eq!(v.scroll_y(), 0.0);
    key(&mut v, Key::ArrowLeft);
    key(&mut v, Key::ArrowLeft);
    assert_eq!(px(&mut v, 5, 50), GREEN, "the container scrolled back");
}

// ---- scrollbars --------------------------------------------------------------------------

#[test]
fn a_horizontal_viewport_bar_pages_and_drags_the_frames_scroll_x() {
    let mut v = view_with(&framed(WIDE_DOC), true);
    // The 8 px track sits at the bottom edge of the frame's 100 x 100 content box; the thumb
    // is inset by 2 px and is 24 px long (100 of 400 px visible is under the minimum).
    let mut f = v.render();
    let i = ((96 * f.width as usize) + 10) * 4;
    let thumb = [f.rgba[i], f.rgba[i + 1], f.rgba[i + 2]];
    assert!(
        thumb[0] < 200 && thumb[0] > 60,
        "a horizontal bar at the bottom edge: {thumb:?}"
    );
    assert_eq!(px(&mut v, 10, 90), RED, "the track is transparent");
    // A press on the track pages one visible width (100 px).
    down(&mut v, 50.0, 96.0);
    up(&mut v, 50.0, 96.0);
    assert_eq!(scroll_x(&v), 100.0);
    // The thumb now starts at x 2 + 100 / 300 * 72 = 26: a press on it drags.
    down(&mut v, 30.0, 96.0);
    assert_eq!(scroll_x(&v), 100.0, "the press itself does not move");
    mv(&mut v, 102.0, 96.0);
    assert_eq!(scroll_x(&v), 300.0, "the drag ran to the maximum");
    mv(&mut v, -100.0, 96.0);
    assert_eq!(scroll_x(&v), 0.0, "the drag ran back to the start");
    up(&mut v, -100.0, 96.0);
    assert_eq!(scroll_x(&v), 0.0);
    f = v.render();
    let i = ((96 * f.width as usize) + 10) * 4;
    let thumb = [f.rgba[i], f.rgba[i + 1], f.rgba[i + 2]];
    assert!(
        thumb[0] < 200 && thumb[0] > 60,
        "the thumb is back at the start: {thumb:?}"
    );
}

#[test]
fn a_horizontal_viewport_bar_leaves_a_corner_beside_the_vertical_one() {
    let doc = "<!DOCTYPE html><body style='margin:0'>\
        <div style='width:400px;height:400px;background:red'></div></body>";
    let mut v = view_with(&framed(doc), true);
    let f = v.render();
    // The vertical track ends 8 px above the bottom and the horizontal one 8 px before the
    // right edge: the corner at (96, 96) shows the frame's content.
    let corner = &f.rgba[((96 * f.width as usize) + 96) * 4..][..3];
    assert_eq!(corner, RED, "the corner is not part of a track");
    // The vertical bar's track pages y; the horizontal one's track pages x.
    down(&mut v, 96.0, 40.0);
    up(&mut v, 96.0, 40.0);
    assert_eq!(frame(&v).scroll_y, 100.0);
    assert_eq!(scroll_x(&v), 0.0);
    down(&mut v, 40.0, 96.0);
    up(&mut v, 40.0, 96.0);
    assert_eq!(frame(&v).scroll_y, 100.0);
    assert_eq!(scroll_x(&v), 100.0);
}

// ---- sticky boxes and nested frames ------------------------------------------------------

#[test]
fn sticky_boxes_follow_the_frames_horizontal_scroll() {
    // A 400 px wide document makes the frame scroll; the blue floated sticky box sticks to
    // `left: 200px`, so it is pushed along as the frame scrolls: 200 px when the frame is
    // not scrolled, 300 px at scroll 100 and 390 px (its containing block's end) at 300.
    let doc = "<!DOCTYPE html><body style='margin:0;width:400px'>\
        <div style='width:400px;height:10px;background:red'></div>\
        <div style='position:sticky;float:left;left:200px;width:10px;height:10px;\
        background:blue'></div></body>";
    let mut v = view(&framed(doc));
    assert_eq!(
        px(&mut v, 95, 15),
        WHITE,
        "the box is at 200 px, out of view"
    );
    wheel(&mut v, 50.0, 50.0, 100.0, 0.0);
    assert_eq!(scroll_x(&v), 100.0);
    assert_eq!(px(&mut v, 95, 15), WHITE, "the box is at 300 px");
    wheel(&mut v, 50.0, 50.0, 200.0, 0.0);
    assert_eq!(scroll_x(&v), 300.0);
    assert_eq!(px(&mut v, 90, 15), BLUE, "stuck at 390 px");
    assert_eq!(px(&mut v, 95, 15), BLUE);
}

#[test]
fn a_nested_frame_scrolls_horizontally_on_its_own() {
    // The outer frame's document fits its 100 px width and holds a 100 x 100 iframe whose own
    // document is 400 px wide: only the innermost frame scrolls.
    let outer = format!(
        "<!DOCTYPE html><style>body{{margin:0}}\
         iframe{{border:0;width:100px;height:100px;display:block}}</style>\
         <iframe srcdoc=\"{}\"></iframe>",
        quoted(WIDE_DOC)
    );
    let mut v = view(&framed(&outer));
    assert_eq!(px(&mut v, 50, 50), RED);
    wheel(&mut v, 50.0, 50.0, 300.0, 0.0);
    let hit = at(&v, 50.0, 50.0).expect("the innermost frame");
    assert_eq!(hit.depth, 2);
    assert_eq!(hit.scroll_x, 300.0);
    assert_eq!(px(&mut v, 50, 50), BLUE);
}

#[test]
fn an_empty_frame_document_has_no_horizontal_scroll() {
    let mut v = view(&framed(""));
    assert_eq!(scroll_x(&v), 0.0);
    assert_eq!(px(&mut v, 50, 50), WHITE);
    wheel(&mut v, 50.0, 50.0, 100.0, 0.0);
    assert_eq!(scroll_x(&v), 0.0);
}
