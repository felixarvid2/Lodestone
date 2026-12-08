//! `<iframe>` end to end (part 3d): a frame's own overlay scrollbars. Its document gets a
//! viewport bar and bars for its scroll containers, painted above the frame's content and hit and
//! dragged per frame; the page's bars stay above them.

use lodestone::{
    AllowAll, Engine, EngineConfig, Frame, InputEvent, Modifiers, PointerButton, Url, View,
    ViewConfig,
};

fn view_with(html: &str, show: bool) -> View {
    let engine = Engine::new(EngineConfig {
        show_scrollbars: show,
        ..EngineConfig::default()
    });
    let config = ViewConfig {
        width: 200,
        height: 200,
        scale_factor: 1.0,
    };
    let mut v = engine.create_view(config, Box::new(AllowAll));
    v.load_html(html, Url::parse("https://a.test/").unwrap());
    v.drain_events();
    v.render();
    v
}

fn view(html: &str) -> View {
    view_with(html, true)
}

fn px(f: &Frame, x: u32, y: u32) -> [u8; 4] {
    let i = ((y * f.width + x) * 4) as usize;
    [f.rgba[i], f.rgba[i + 1], f.rgba[i + 2], f.rgba[i + 3]]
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

fn click(v: &mut View, x: f32, y: f32) {
    down(v, x, y);
    up(v, x, y);
}

/// The vertical scroll offset of the innermost frame under the page point.
fn frame_scroll(v: &View, x: f32, y: f32) -> f32 {
    v.hit_test(x, y)
        .and_then(|h| h.frame)
        .map_or(0.0, |f| f.scroll_y)
}

/// A 100 x 100 borderless iframe at the top left showing `srcdoc`.
fn frame(style: &str, srcdoc: &str) -> String {
    format!(
        "<!DOCTYPE html><style>body{{margin:0;background:#fff}}</style>\
         <iframe style='border:0;display:block;width:100px;height:100px;{style}' \
         srcdoc=\"{}\"></iframe>",
        srcdoc
            .replace('&', "&amp;")
            .replace('"', "&quot;")
            .replace('<', "&lt;")
            .replace('>', "&gt;")
    )
}

/// A frame document taller than the 100 px viewport.
const TALL: &str = "<body style='margin:0;background:#fff'><div style='height:400px'></div></body>";

#[test]
fn a_frame_gets_a_viewport_bar_on_its_right_edge() {
    let mut v = view(&frame("", TALL));
    let f = v.render();
    // The thumb (inset 2 px) over white: (60, 60, 60) at alpha 150.
    assert!(px(&f, 96, 10)[0] < 200, "thumb {:?}", px(&f, 96, 10));
    // The transparent track and the content beside it stay white.
    assert_eq!(px(&f, 96, 60), [255, 255, 255, 255]);
    assert_eq!(px(&f, 80, 10), [255, 255, 255, 255]);
    // The page is only 200 px tall, so it has no bar of its own.
    assert_eq!(px(&f, 196, 10), [255, 255, 255, 255]);
}

#[test]
fn a_track_click_pages_the_frame_by_a_visible_size() {
    let mut v = view(&frame("", TALL));
    // The thumb is 24 px long at the top; below it one visible size (100 px).
    click(&mut v, 96.0, 60.0);
    assert_eq!(frame_scroll(&v, 50.0, 50.0), 100.0);
    click(&mut v, 96.0, 60.0);
    assert_eq!(frame_scroll(&v, 50.0, 50.0), 200.0);
    // Clamped at the end and toward the top again.
    click(&mut v, 96.0, 90.0);
    assert_eq!(frame_scroll(&v, 50.0, 50.0), 300.0);
    click(&mut v, 96.0, 1.0);
    assert_eq!(frame_scroll(&v, 50.0, 50.0), 200.0);
}

#[test]
fn dragging_a_frames_thumb_scrolls_in_proportion_and_keeps_going_outside() {
    let mut v = view(&frame("", TALL));
    down(&mut v, 96.0, 10.0);
    // 196 px -> 96 px of usable track with a 24 px thumb: 72 px of free room.
    mv(&mut v, 96.0, 46.0);
    assert!((frame_scroll(&v, 50.0, 50.0) - 150.0).abs() < 0.5);
    // The pointer may leave the frame sideways and entirely; the drag goes on.
    mv(&mut v, 10.0, 82.0);
    assert!((frame_scroll(&v, 50.0, 50.0) - 300.0).abs() < 0.5);
    mv(&mut v, 96.0, -5000.0);
    assert_eq!(frame_scroll(&v, 50.0, 50.0), 0.0);
    up(&mut v, 96.0, -5000.0);
    // After the release moves do not scroll.
    mv(&mut v, 96.0, 60.0);
    assert_eq!(frame_scroll(&v, 50.0, 50.0), 0.0);
}

#[test]
fn a_frames_container_gets_a_bar_and_scrolls_only_its_content() {
    let srcdoc = "<body style='margin:0;background:#fff'>\
        <div id=s style='width:60px;height:40px;overflow-y:scroll;background:#eee'>\
        <div style='height:20px;background:red'></div>\
        <div style='height:280px;background:blue'></div></div></body>";
    let mut v = view(&frame("", srcdoc));
    let f = v.render();
    // The container's 8 px track at its right edge, thumb 24 px near the top.
    assert!(px(&f, 56, 10)[0] < 230, "thumb {:?}", px(&f, 56, 10));
    assert_eq!(px(&f, 10, 10), [255, 0, 0, 255]);
    // Below the thumb: one visible size of the container (40 px).
    click(&mut v, 56.0, 36.0);
    // At 40 px down the content under the point is the blue child.
    assert_eq!(px(&f, 10, 10), [255, 0, 0, 255]);
    let f = v.render();
    assert_eq!(px(&f, 10, 10), [0, 0, 255, 255]);
    // The frame itself did not scroll and its document still fits the viewport.
    assert_eq!(frame_scroll(&v, 70.0, 50.0), 0.0);
}

#[test]
fn a_nested_frames_bar_is_hit_through_the_outer_frame() {
    // The page's 100 x 100 frame holds a second 50 x 50 frame, whose document is taller.
    let outer = format!(
        "<!DOCTYPE html><style>body{{margin:0}}</style>\
         <iframe style='border:0;display:block;width:50px;height:50px' srcdoc=\"{}\"></iframe>",
        TALL.replace('&', "&amp;")
            .replace('"', "&quot;")
            .replace('<', "&lt;")
            .replace('>', "&gt;")
    );
    let mut v = view(&frame("", &outer));
    assert_eq!(frame_scroll(&v, 20.0, 20.0), 0.0);
    // The inner frame's bar (x 42..50 of its 50 px box) pages it below the thumb.
    click(&mut v, 46.0, 40.0);
    assert_eq!(frame_scroll(&v, 20.0, 20.0), 50.0);
}

#[test]
fn the_frames_viewport_bar_follows_the_root_or_body_overflow() {
    // `hidden` on the root: no bar and nothing to click, though the document is taller.
    let hidden = "<html style='overflow-y:hidden'>\
        <body style='margin:0;background:#fff'><div style='height:400px'></div></body></html>";
    let mut v = view(&frame("", hidden));
    assert_eq!(px(&v.render(), 96, 10), [255, 255, 255, 255]);
    click(&mut v, 96.0, 60.0);
    assert_eq!(frame_scroll(&v, 50.0, 50.0), 0.0);
    // `scroll` always shows the bar, even when the document fits.
    let always = "<html style='overflow-y:scroll'>\
        <body style='margin:0;background:#fff'>short</body></html>";
    let mut v = view(&frame("", always));
    assert!(px(&v.render(), 96, 10)[0] < 200);
    // A visible root lets the body's `overflow-y` go to the viewport.
    let body = "<body style='margin:0;background:#fff;overflow-y:scroll'>short</body>";
    let mut v = view(&frame("", body));
    assert!(px(&v.render(), 96, 10)[0] < 200);
    // A hidden root stops the body's `scroll` from reaching the viewport: the body keeps its
    // own (short) container bar, but there is no viewport bar below it.
    let root_hidden = "<html style='overflow-y:hidden;overflow-x:hidden'>\
        <body style='margin:0;background:#fff;overflow-y:scroll'>short</body></html>";
    let mut v = view(&frame("", root_hidden));
    assert!(px(&v.render(), 96, 10)[0] < 200);
    assert_eq!(px(&v.render(), 96, 90), [255, 255, 255, 255]);
}

#[test]
fn bars_are_off_by_default_and_without_the_config() {
    let mut v = view_with(&frame("", TALL), false);
    let f = v.render();
    assert_eq!(px(&f, 96, 10), [255, 255, 255, 255]);
    click(&mut v, 96.0, 60.0);
    assert_eq!(frame_scroll(&v, 50.0, 50.0), 0.0);
}

#[test]
fn a_frame_bar_press_does_not_follow_a_link_or_hover_it() {
    let srcdoc = "<body style='margin:0;background:#fff'>\
        <a id=l href='/next' style='display:block;height:400px'>link</a></body>";
    let mut v = view(&frame("", srcdoc));
    v.drain_events();
    // Next to the bar the link is hovered, with the pointer cursor.
    mv(&mut v, 80.0, 10.0);
    let events = format!("{:?}", v.drain_events());
    assert!(events.contains(r#"Domain("a.test")"#), "{events}");
    assert!(events.contains(r#"path: "/next""#), "{events}");
    assert!(events.contains("Pointer"), "{events}");
    // The bar covers the right edge of the link: nothing there is hovered.
    mv(&mut v, 96.0, 10.0);
    let events = format!("{:?}", v.drain_events());
    assert!(
        events.contains("HoveredLinkChanged { url: None"),
        "{events}"
    );
    assert!(!events.contains("Pointer"), "cursor over the bar: {events}");
    click(&mut v, 96.0, 60.0);
    assert_eq!(frame_scroll(&v, 50.0, 50.0), 100.0);
    let events = format!("{:?}", v.drain_events());
    assert!(!events.contains("Navigation"), "{events}");
}

#[test]
fn a_press_on_a_frames_bar_never_reaches_the_content_under_it() {
    // A checkbox under the bar: a bar press must not focus it.
    let srcdoc = "<body style='margin:0;background:#fff'>\
        <input id=c type=checkbox style='position:absolute;left:88px;top:40px;width:12px;height:12px'>\
        <div style='height:400px'></div></body>";
    let mut v = view(&frame("", srcdoc));
    assert_eq!(v.focused_id(), None);
    click(&mut v, 96.0, 46.0);
    assert_eq!(frame_scroll(&v, 50.0, 50.0), 100.0);
    assert_eq!(v.focused_id(), None);
}
