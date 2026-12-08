//! `<iframe>` part 3d: a frame's own overlay scrollbars, painted inside the frame and hit
//! before the frame's content, per frame (with `show_scrollbars` on).

use lodestone::{
    AllowAll, Engine, EngineConfig, Frame, InputEvent, Modifiers, PointerButton, Url, View,
    ViewConfig,
};

const WHITE: [u8; 4] = [255, 255, 255, 255];
const BLUE: [u8; 4] = [0, 0, 255, 255];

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

/// A page whose only content is a 100 x 100 borderless iframe showing `doc` as `srcdoc`.
fn framed(doc: &str) -> String {
    let doc = doc.replace('&', "&amp;").replace('"', "&quot;");
    format!(
        "<!DOCTYPE html><style>body{{margin:0}}</style>\
         <iframe style='border:0;width:100px;height:100px;display:block' srcdoc=\"{doc}\"></iframe>"
    )
}

fn frame_scroll_y(v: &View) -> f32 {
    v.hit_test(50.0, 50.0)
        .and_then(|h| h.frame)
        .map_or(0.0, |f| f.scroll_y)
}

const TALL: &str = "<!DOCTYPE html><style>body{margin:0}div{height:400px;background:blue}</style>\
                     <div></div>";

#[test]
fn a_frame_gets_its_own_viewport_bar() {
    let mut v = view(&framed(TALL));
    let f = v.render();
    // An 8 px track at the right edge of the frame's content box; the thumb spans 24 px
    // (a quarter of the 400 px document visible) and is inset by 2 px.
    let p = px(&f, 96, 10);
    assert!(p[0] < 150 && p[2] > 100, "thumb pixel {p:?}");
    // The transparent track shows the frame's content.
    assert_px(&f, 96, 60, BLUE);
    // Beside the track the content is untouched.
    assert_px(&f, 90, 10, BLUE);
    // The page's own bars stay empty (`View::scrollbars` reports the page only).
    assert!(v.scrollbars().is_empty());
    // A wheel inside the frame scrolls the frame, not the page, and moves its thumb.
    v.send_input(InputEvent::WheelAt {
        x: 10.0,
        y: 10.0,
        delta_x: 0.0,
        delta_y: 300.0,
    });
    assert_eq!(v.scroll_y(), 0.0);
    assert_eq!(frame_scroll_y(&v), 300.0);
    let f = v.render();
    assert!(px(&f, 96, 90)[0] < 150, "{:?}", px(&f, 96, 90));
    assert_px(&f, 96, 10, BLUE);
}

#[test]
fn dragging_a_frame_bar_scrolls_the_frame_only() {
    let mut v = view(&framed(TALL));
    // The thumb is at y = 2..26; 72 px of free room for 300 px of scrolling.
    down(&mut v, 96.0, 14.0);
    mv(&mut v, 96.0, 50.0);
    assert!(
        (frame_scroll_y(&v) - 150.0).abs() < 1.0,
        "{}",
        frame_scroll_y(&v)
    );
    assert_eq!(v.scroll_y(), 0.0);
    // The drag goes on when the pointer leaves the frame.
    mv(&mut v, 20.0, 85.0);
    assert!(frame_scroll_y(&v) > 200.0, "{}", frame_scroll_y(&v));
    // Past the end it clamps, and the release ends the drag.
    mv(&mut v, 96.0, 5000.0);
    assert_eq!(frame_scroll_y(&v), 300.0);
    up(&mut v, 96.0, 5000.0);
    mv(&mut v, 96.0, 14.0);
    assert_eq!(frame_scroll_y(&v), 300.0);
}

#[test]
fn a_frame_track_press_pages_that_frame() {
    let mut v = view(&framed(TALL));
    // Below the thumb: one frame viewport down, and the page did not move.
    click(&mut v, 96.0, 60.0);
    assert_eq!(frame_scroll_y(&v), 100.0);
    assert_eq!(v.scroll_y(), 0.0);
    // Above the thumb: back up.
    click(&mut v, 96.0, 3.0);
    assert_eq!(frame_scroll_y(&v), 0.0);
}

#[test]
fn a_frame_bar_press_does_not_follow_a_link_under_it() {
    let doc = "<!DOCTYPE html><style>body{margin:0}a{display:block;height:400px}</style>\
               <a href='/next'>link</a>";
    let mut v = view(&framed(doc));
    click(&mut v, 96.0, 60.0);
    // The bar paged the frame and did not follow the link.
    assert_eq!(frame_scroll_y(&v), 100.0);
    let events = format!("{:?}", v.drain_events());
    assert!(!events.contains("Navigation"), "{events}");
    assert_eq!(v.url().unwrap().as_str(), "https://a.test/");
    // The click did not hover or press the link: a secondary press on the bar is consumed
    // without touching what is under it either.
    down(&mut v, 96.0, 60.0);
    up(&mut v, 96.0, 60.0);
}

#[test]
fn a_container_bar_inside_a_frame_is_drawn_and_dragged() {
    let doc = "<!DOCTYPE html><style>body{margin:0}\
               #s{width:100px;height:100px;overflow:auto}\
               .top{height:50px;background:blue}</style>\
               <div id=s><div class=top></div><div style='height:250px'></div></div>";
    let outer = format!(
        "<!DOCTYPE html><style>body{{margin:0}}</style>\
         <iframe style='border:0;width:100px;height:100px;display:block' srcdoc=\"{}\"></iframe>",
        doc.replace('&', "&amp;").replace('"', "&quot;")
    );
    let mut v = view(&outer);
    let f = v.render();
    // The frame's own document fits (100 x 100), so only the container's bar is there; the
    // frame viewport bar would be at the same place, and the topmost one (the frame's
    // viewport) is absent.
    assert_px(&f, 10, 10, BLUE);
    let p = px(&f, 96, 10);
    assert!(p[0] < 150, "container thumb pixel {p:?}");
    // The thumb is 32 px long (100 visible of 300); 64 px of free room.
    down(&mut v, 96.0, 18.0);
    mv(&mut v, 96.0, 50.0);
    up(&mut v, 96.0, 50.0);
    // Scrolled by about 100 px: the blue top is gone.
    let f = v.render();
    assert_px(&f, 10, 10, WHITE);
    // The thumb moved down with the offset.
    assert!(px(&f, 96, 60)[0] < 150, "{:?}", px(&f, 96, 60));
    assert_px(&f, 96, 5, WHITE);
}

#[test]
fn a_nested_frame_has_its_own_bar() {
    let inner = "<!DOCTYPE html><style>body{margin:0}div{height:300px;background:blue}</style>\
                 <div></div>";
    let outer = format!(
        "<!DOCTYPE html><style>body{{margin:0}}</style>\
         <iframe style='border:0;width:100px;height:100px;display:block' srcdoc=\"{}\"></iframe>",
        inner.replace('&', "&amp;").replace('"', "&quot;")
    );
    let page = format!(
        "<!DOCTYPE html><style>body{{margin:0}}</style>\
         <iframe style='border:0;width:100px;height:100px;display:block' srcdoc=\"{}\"></iframe>",
        outer.replace('&', "&amp;").replace('"', "&quot;")
    );
    let mut v = view(&page);
    // Drag the inner frame's bar: 200 px of scrolling (100 visible of 300), 72 px free.
    down(&mut v, 96.0, 14.0);
    mv(&mut v, 96.0, 50.0);
    let hit = v.hit_test(50.0, 50.0).and_then(|h| h.frame);
    assert_eq!(hit.as_ref().map(|h| h.depth), Some(2), "{hit:?}");
    assert!(hit.as_ref().map_or(0.0, |h| h.scroll_y) > 100.0, "{hit:?}");
    up(&mut v, 96.0, 50.0);
}

#[test]
fn a_page_bar_is_above_a_frame_bar_where_they_overlap() {
    let doc = "<!DOCTYPE html><style>body{margin:0}div{height:400px;background:blue}</style>\
               <div></div>";
    // The iframe covers the page's right edge; a tall box makes the page scroll too.
    let page = format!(
        "<!DOCTYPE html><style>body{{margin:0}}</style>\
         <iframe style='border:0;width:200px;height:100px;display:block' srcdoc=\"{}\"></iframe>\
         <div style='height:1000px'></div>",
        doc.replace('&', "&amp;").replace('"', "&quot;")
    );
    let mut v = view(&page);
    // The page's bar is at 192..200; the frame's bar is at 192..200 too.
    down(&mut v, 196.0, 14.0);
    mv(&mut v, 196.0, 40.0);
    up(&mut v, 196.0, 40.0);
    assert!(v.scroll_y() > 0.0, "the page scrolled");
    assert_eq!(frame_scroll_y(&v), 0.0);
}

#[test]
fn scrollbars_are_off_in_frames_too() {
    let mut v = view_with(&framed(TALL), false);
    let f = v.render();
    assert_px(&f, 96, 10, BLUE);
    assert_px(&f, 96, 60, BLUE);
    // A press at the edge scrolls nothing, a wheel inside the frame still scrolls it.
    click(&mut v, 96.0, 60.0);
    assert_eq!(frame_scroll_y(&v), 0.0);
    v.send_input(InputEvent::WheelAt {
        x: 10.0,
        y: 10.0,
        delta_x: 0.0,
        delta_y: 100.0,
    });
    assert_eq!(frame_scroll_y(&v), 100.0);
    v.send_input(InputEvent::WheelAt {
        x: 10.0,
        y: 10.0,
        delta_x: 0.0,
        delta_y: -100.0,
    });
    assert_eq!(frame_scroll_y(&v), 0.0);
}
