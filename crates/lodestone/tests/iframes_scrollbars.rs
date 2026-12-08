//! `<iframe>` end to end (part 3d-1): a frame document's own overlay scrollbar. Paint, hit
//! testing, track paging and thumb dragging of a frame's viewport bar, the ordering against the
//! page's bars and nested frames', and that a press on it never reaches the content.
//!
//! A frame's own scroll containers show no bars yet (part 3d-2).

use lodestone::{
    AllowAll, Engine, EngineConfig, Frame, InputEvent, Modifiers, PointerButton, Url, View,
    ViewConfig, ViewEvent,
};

const WHITE: [u8; 4] = [255, 255, 255, 255];
const RED: [u8; 4] = [255, 0, 0, 255];

fn config(w: u32, h: u32) -> ViewConfig {
    ViewConfig {
        width: w,
        height: h,
        scale_factor: 1.0,
    }
}

fn view_with(html: &str, show: bool) -> View {
    let engine = Engine::new(EngineConfig {
        show_scrollbars: show,
        ..EngineConfig::default()
    });
    let mut v = engine.create_view(config(200, 200), Box::new(AllowAll));
    v.load_html(html, Url::parse("https://a.test/").unwrap());
    v.drain_events();
    v
}

fn view(html: &str) -> View {
    view_with(html, true)
}

fn px(f: &Frame, x: u32, y: u32) -> [u8; 4] {
    let i = ((y * f.width + x) * 4) as usize;
    [f.rgba[i], f.rgba[i + 1], f.rgba[i + 2], f.rgba[i + 3]]
}

fn esc(text: &str) -> String {
    text.replace('&', "&amp;")
        .replace('"', "&quot;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
}

/// A page whose top-left 100 x 100 borderless iframe shows `doc` as `srcdoc`.
fn framed(doc: &str, attrs: &str) -> String {
    format!(
        "<!DOCTYPE html><style>body{{margin:0}}\
         iframe{{border:0;width:100px;height:100px;display:block;{attrs}}}</style>\
         <iframe srcdoc=\"{}\"></iframe>",
        esc(doc)
    )
}

/// A frame document 1000 px tall (the frame viewport is 100 px, so it scrolls).
const TALL_DOC: &str =
    "<!DOCTYPE html><body style='margin:0'><div style='height:1000px;background:red'></div>";

/// The frame document's vertical scroll offset, read through a hit test inside it.
fn frame_scroll(v: &View) -> f32 {
    v.hit_test(10.0, 10.0)
        .and_then(|h| h.frame)
        .map_or(-1.0, |f| f.scroll_y)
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

#[test]
fn a_frame_has_no_bar_unless_scrollbars_are_on() {
    let mut v = view_with(&framed(TALL_DOC, ""), false);
    let f = v.render();
    // The whole frame content is the red document: no track at its right edge.
    assert_eq!(px(&f, 96, 10), RED);
    assert_eq!(px(&f, 96, 90), RED);
    down(&mut v, 96.0, 60.0);
    up(&mut v, 96.0, 60.0);
    assert_eq!(frame_scroll(&v), 0.0);
}

#[test]
fn a_frame_taller_than_its_box_gets_a_viewport_bar() {
    let mut v = view(&framed(TALL_DOC, ""));
    let f = v.render();
    // The 8 px track sits at the right edge of the frame's 100 x 100 content box; the thumb is
    // inset by 2 px on each side and is 24 px long (the 100 px viewport shows a tenth of the
    // 1000 px document, so the proportional length is under the minimum).
    assert_eq!(
        px(&f, 92, 12),
        RED,
        "the transparent track leaves the content"
    );
    let p = px(&f, 96, 12);
    assert!(p[0] < 200 && p[0] > 60, "thumb pixel {p:?}");
    // The thumb is 24 px long (2..26): below it the track is transparent.
    assert_eq!(px(&f, 96, 40), RED);
    // Below the thumb the track is transparent; the content beside it is untouched.
    assert_eq!(px(&f, 96, 60), RED);
    assert_eq!(px(&f, 50, 60), RED);
    // Outside the frame's content box there is no bar.
    assert_eq!(px(&f, 96, 120), WHITE);
    // The page has no bar of its own: the frame document does not make it taller.
    assert!(v.scrollbars().is_empty());
}

#[test]
fn a_frame_document_that_fits_gets_no_bar() {
    let mut v = view(&framed(
        "<!DOCTYPE html><body style='margin:0'><p>short",
        "",
    ));
    let f = v.render();
    assert_eq!(px(&f, 96, 10), WHITE);
    down(&mut v, 96.0, 60.0);
    up(&mut v, 96.0, 60.0);
    assert_eq!(frame_scroll(&v), 0.0);
}

#[test]
fn the_frame_bar_follows_the_frames_own_scroll() {
    let mut v = view(&framed(TALL_DOC, ""));
    v.send_input(InputEvent::WheelAt {
        x: 30.0,
        y: 30.0,
        delta_x: 0.0,
        delta_y: 300.0,
    });
    assert_eq!(frame_scroll(&v), 300.0);
    let f = v.render();
    // The thumb is a third of the way down its 72 px free room: 2 + 300/900*72 = 26.
    let p = px(&f, 96, 30);
    assert!(p[0] < 200 && p[0] > 60, "thumb pixel at 30 {p:?}");
    assert_eq!(px(&f, 96, 10), RED, "above the thumb the track is clear");
    // Scrolling back to the top moves the thumb back.
    v.send_input(InputEvent::WheelAt {
        x: 30.0,
        y: 30.0,
        delta_x: 0.0,
        delta_y: -5000.0,
    });
    assert_eq!(frame_scroll(&v), 0.0);
    let f = v.render();
    let p = px(&f, 96, 12);
    assert!(p[0] < 200 && p[0] > 60, "thumb back at the top {p:?}");
}

#[test]
fn pressing_the_track_pages_the_frame_and_never_focuses_it() {
    let mut v = view(&framed(
        "<!DOCTYPE html><body style='margin:0'><p style='margin:0'>\
         <a href='https://a.test/x'>link</a>\
         <div style='height:1000px;background:red'></div>",
        "",
    ));
    // The bar's right edge is over the link's line, but the press belongs to the bar.
    down(&mut v, 96.0, 60.0);
    up(&mut v, 96.0, 60.0);
    // One page: the visible size of the frame's viewport.
    assert_eq!(frame_scroll(&v), 100.0);
    assert_eq!(v.focused_id(), None);
    // No hover and no navigation came from the press.
    assert!(
        !v.drain_events()
            .iter()
            .any(|e| matches!(e, ViewEvent::HoveredLinkChanged { .. })),
    );
    // A second press on the track pages again, clamped at the document's end.
    down(&mut v, 96.0, 60.0);
    up(&mut v, 96.0, 60.0);
    assert_eq!(frame_scroll(&v), 200.0);
}

#[test]
fn a_press_above_the_thumb_pages_back() {
    let mut v = view(&framed(TALL_DOC, ""));
    // Scroll to the bottom, where the thumb sits at the track's end.
    v.send_input(InputEvent::WheelAt {
        x: 30.0,
        y: 30.0,
        delta_x: 0.0,
        delta_y: 5000.0,
    });
    assert_eq!(frame_scroll(&v), 900.0);
    // The thumb now covers 74..98; a press at 20 is on the track above it.
    down(&mut v, 96.0, 20.0);
    up(&mut v, 96.0, 20.0);
    assert_eq!(frame_scroll(&v), 800.0);
}

#[test]
fn dragging_the_thumb_scrolls_in_proportion_and_keeps_acting_outside_the_frame() {
    let mut v = view(&framed(TALL_DOC, ""));
    // Press the thumb (2..26) at 12 and drag down in the viewport.
    down(&mut v, 96.0, 12.0);
    mv(&mut v, 96.0, 60.0);
    // grab = 10, the thumb's start moves to 50: (50 - 2) / 72 * 900 = 600.
    assert_eq!(frame_scroll(&v), 600.0);
    // The pointer leaves the frame (and the page's content under it): the drag continues.
    mv(&mut v, 300.0, 40.0);
    // The thumb's start is 30 px along the track: (30 - 2) / 72 * 900 = 350.
    assert_eq!(frame_scroll(&v), 350.0);
    mv(&mut v, 190.0, 190.0);
    assert_eq!(frame_scroll(&v), 900.0, "clamped at the end");
    up(&mut v, 190.0, 190.0);
    // The release ends the drag: a later move does nothing.
    mv(&mut v, 20.0, 20.0);
    assert_eq!(frame_scroll(&v), 900.0);
}

#[test]
fn an_outer_frames_bar_paints_above_a_nested_frame_at_the_same_place() {
    let inner = "<!DOCTYPE html><body style='margin:0'>\
                 <div style='height:1000px;background:blue'></div>";
    // The outer frame is 200 x 200; an 100 x 100 inner frame at x 100..200 puts its own bar
    // (inner x 92..100) over the outer frame's bar (outer x 192..200). The outer bar paints,
    // and takes the press, above the nested frame.
    let outer = format!(
        "<!DOCTYPE html><body style='margin:0'>\
         <iframe style='border:0;width:100px;height:100px;display:block;margin-left:100px' \
         srcdoc=\"{}\"></iframe><div style='height:1000px'></div>",
        esc(inner)
    );
    let mut v = view(&framed(&outer, "width:200px;height:200px"));
    let f = v.render();
    assert!(
        px(&f, 196, 12)[0] < 100,
        "the outer thumb is painted, got {:?}",
        px(&f, 196, 12)
    );
    down(&mut v, 196.0, 60.0);
    up(&mut v, 196.0, 60.0);
    // The outer frame paged by its 200 px viewport; the inner frame (which would have paged by
    // 100) did not take the press.
    let outer_scroll = v
        .hit_test(10.0, 10.0)
        .and_then(|h| h.frame)
        .map_or(-1.0, |f| f.scroll_y);
    assert!(
        (outer_scroll - 200.0).abs() < 0.01,
        "the outer frame took the press, got {outer_scroll}"
    );
}

#[test]
fn a_nested_frames_own_bar_is_hit_when_the_outer_frame_does_not_cover_it() {
    let inner = "<!DOCTYPE html><body style='margin:0'>\
                 <div style='height:1000px;background:blue'></div>";
    // The outer frame is 100 x 100 and holds an 80 x 80 inner frame at its top-left, so the
    // outer frame's bar (at 92..100) does not overlap the inner one (at 72..80).
    let outer = format!(
        "<!DOCTYPE html><body style='margin:0'>\
         <iframe style='border:0;width:80px;height:80px;display:block' srcdoc=\"{}\"></iframe>\
         <div style='height:1000px'></div>",
        esc(inner)
    );
    let mut v = view(&framed(&outer, ""));
    // A press on the inner frame's bar pages the inner document only.
    down(&mut v, 76.0, 60.0);
    up(&mut v, 76.0, 60.0);
    assert_eq!(
        frame_scroll(&v),
        80.0,
        "the inner frame's viewport sized page"
    );
}

#[test]
fn scrollbar_width_and_color_apply_inside_a_frame() {
    let mut v = view(&framed(
        "<!DOCTYPE html><html style='scrollbar-width:none'><body style='margin:0'>\
         <div style='height:1000px'></div>",
        "",
    ));
    let f = v.render();
    assert_eq!(px(&f, 96, 10), WHITE);
    down(&mut v, 96.0, 60.0);
    up(&mut v, 96.0, 60.0);
    assert_eq!(frame_scroll(&v), 0.0);
    // `thin` is a 4 px track: 96 is inside it, 90 is not.
    let mut v = view(&framed(
        "<!DOCTYPE html><html style='scrollbar-width:thin'><body style='margin:0'>\
         <div style='height:1000px'></div>",
        "",
    ));
    let f = v.render();
    assert_eq!(px(&f, 90, 10), WHITE);
    // The 4 px track is 96..100; inset by 1 px the thumb is 97..99.
    let p = px(&f, 98, 10);
    assert!(p[0] < 200 && p[0] > 60, "thin thumb pixel {p:?}");
    // A coloured track is painted inside the frame too.
    let mut v = view(&framed(
        "<!DOCTYPE html><html style='scrollbar-color: red blue'><body style='margin:0'>\
         <div style='height:1000px'></div>",
        "",
    ));
    let f = v.render();
    assert_eq!(px(&f, 92, 60), [0, 0, 255, 255], "blue track");
    assert_eq!(px(&f, 96, 12), RED, "red thumb");
}

#[test]
fn hostile_frame_sizes_and_pointer_values_do_not_panic() {
    let mut v = view(&framed(
        "<!DOCTYPE html><body style='margin:0'><div style='height:100000000px'></div>",
        "width:100000px;height:100000px",
    ));
    let _ = v.render();
    for (x, y) in [
        (f32::NAN, 10.0),
        (10.0, f32::INFINITY),
        (96.0, 10.0),
        (1.0e9, 1.0e9),
    ] {
        down(&mut v, x, y);
        mv(&mut v, y, x);
        up(&mut v, x, y);
    }
    let _ = v.render();
    assert!(frame_scroll(&v).is_finite());
}
