//! `<iframe>` end to end (parts 3d-1 and 3d-2): a frame document's own overlay scrollbars.
//! Paint, hit testing, track paging and thumb dragging of a frame's viewport bar and of its
//! scroll containers' bars, the ordering against the page's bars, the frame's bar and nested
//! frames', and that a press on one never reaches the content.

use lodestone::{
    AllowAll, Engine, EngineConfig, Frame, InputEvent, Modifiers, PointerButton, Url, View,
    ViewConfig, ViewEvent,
};

const WHITE: [u8; 4] = [255, 255, 255, 255];
const RED: [u8; 4] = [255, 0, 0, 255];
const BLUE: [u8; 4] = [0, 0, 255, 255];
const GREEN: [u8; 4] = [0, 255, 0, 255];
const YELLOW: [u8; 4] = [255, 255, 0, 255];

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

/// A frame document whose top-left 80 x 80 scroll container (`#c`) holds 1000 px of content:
/// red for the first 80 px and blue below.
fn scroller(style: &str) -> String {
    format!(
        "<!DOCTYPE html><body style='margin:0'>\
         <div id=c style='width:80px;height:80px;{style}'>\
         <div style='height:80px;background:red'></div>\
         <div style='height:920px;background:blue'></div></div>"
    )
}

#[test]
fn a_frames_container_gets_a_bar_that_pages_it() {
    let mut v = view(&framed(
        &scroller("overflow-y:scroll;overflow-x:hidden"),
        "",
    ));
    let f = v.render();
    // The 8 px track sits at the right edge of the container's 80 x 80 box (72..80); the
    // thumb is inset by 2 px on each side and 24 px long (a tenth of 1000 px is under the
    // minimum). The frame document is 80 px tall, so the frame itself has no bar.
    assert_eq!(px(&f, 70, 10), RED, "the content left of the track");
    let p = px(&f, 76, 10);
    assert!(p[0] < 200 && p[0] > 60, "thumb pixel {p:?}");
    // A press below the thumb pages the container by its visible 80 px.
    down(&mut v, 76.0, 60.0);
    up(&mut v, 76.0, 60.0);
    let f = v.render();
    assert_eq!(px(&f, 10, 10), BLUE, "the container scrolled a page");
    assert_eq!(frame_scroll(&v), 0.0, "the frame itself did not scroll");
    assert_eq!(v.focused_id(), None);
    assert!(
        !v.drain_events()
            .iter()
            .any(|e| matches!(e, ViewEvent::HoveredLinkChanged { .. })),
    );
    assert!(v.scrollbars().is_empty(), "the page has no bars");
}

#[test]
fn dragging_a_frames_container_thumb_scrolls_in_proportion() {
    let mut v = view(&framed(
        &scroller("overflow-y:scroll;overflow-x:hidden"),
        "",
    ));
    // Press the thumb (2..26) at 12 and drag down 48 px: the thumb's start moves to 40,
    // (40 - 2) / 52 * 920 = 672.
    down(&mut v, 76.0, 12.0);
    mv(&mut v, 76.0, 60.0);
    let f = v.render();
    assert_eq!(px(&f, 76, 20), BLUE, "above the thumb the content shows");
    let p = px(&f, 76, 50);
    assert!(p[2] < 200 && p[2] > 60, "thumb pixel at 50 {p:?}");
    // The pointer leaves the frame: the drag keeps acting on the same bar (28 px of
    // movement, (20 - 2) / 52 * 920 = 318, the thumb's start at 20).
    mv(&mut v, 300.0, 40.0);
    let f = v.render();
    assert_eq!(px(&f, 76, 10), BLUE, "above the thumb the content shows");
    let p = px(&f, 76, 30);
    assert!(p[2] < 200 && p[2] > 60, "thumb pixel at 30 {p:?}");
    // A drag to the end clamps at the container's bottom.
    mv(&mut v, 76.0, 400.0);
    let f = v.render();
    let p = px(&f, 76, 58);
    assert!(p[2] < 200 && p[2] > 60, "thumb at the track's end {p:?}");
    up(&mut v, 76.0, 400.0);
    // The release ends the drag: a later move does nothing (the thumb stays at the end).
    mv(&mut v, 76.0, 12.0);
    let p = px(&v.render(), 76, 58);
    assert!(p[2] < 200 && p[2] > 60, "thumb stays at the end {p:?}");
    assert_eq!(frame_scroll(&v), 0.0);
}

#[test]
fn a_frames_container_bar_follows_its_overflow_and_width() {
    // `overflow: hidden` is scrollable by script only: no bar, and a press changes nothing.
    let mut v = view(&framed(
        &scroller("overflow-y:hidden;overflow-x:hidden"),
        "",
    ));
    let f = v.render();
    assert_eq!(px(&f, 76, 10), RED, "no bar over the content");
    down(&mut v, 76.0, 60.0);
    up(&mut v, 76.0, 60.0);
    assert_eq!(px(&v.render(), 10, 10), RED);
    // `scrollbar-width: none` hides the bar and leaves the container scrollable.
    let mut v = view(&framed(
        &scroller("overflow-y:scroll;overflow-x:hidden;scrollbar-width:none"),
        "",
    ));
    let f = v.render();
    assert_eq!(px(&f, 76, 10), RED, "no bar over the content");
    v.send_input(InputEvent::WheelAt {
        x: 10.0,
        y: 10.0,
        delta_x: 0.0,
        delta_y: 100.0,
    });
    assert_eq!(px(&v.render(), 10, 10), BLUE, "the wheel still scrolls");
    // `thin` is a 4 px track at 76..80, its thumb inset by 1 px (77..79).
    let mut v = view(&framed(
        &scroller("overflow-y:scroll;overflow-x:hidden;scrollbar-width:thin"),
        "",
    ));
    let f = v.render();
    assert_eq!(px(&f, 74, 10), RED, "outside the 4 px track");
    let p = px(&f, 78, 10);
    assert!(p[0] < 200 && p[0] > 60, "thin thumb pixel {p:?}");
}

#[test]
fn scrollbar_colors_apply_to_a_frames_container() {
    let mut v = view(&framed(
        &scroller("overflow-y:scroll;overflow-x:hidden;scrollbar-color:blue white"),
        "",
    ));
    let f = v.render();
    assert_eq!(px(&f, 76, 10), BLUE, "the blue thumb");
    assert_eq!(px(&f, 76, 60), WHITE, "the white track below the thumb");
    assert_eq!(px(&f, 70, 60), RED, "the content beside the track");
}

/// A frame document whose 80 x 80 scroll container scrolls both ways over a 160 x 160
/// area: an 80 x 80 blue block at (80, 0), an 80 x 40 green one at (80, 40) and an 80 x 80
/// yellow one at (0, 80).
fn wide_scroller(style: &str) -> String {
    format!(
        "<!DOCTYPE html><body style='margin:0'>\
         <div id=c style='position:relative;width:80px;height:80px;{style}'>\
         <div style='position:absolute;left:80px;top:0;width:80px;height:80px;\
         background:blue'></div>\
         <div style='position:absolute;left:80px;top:40px;width:80px;height:40px;\
         background:rgb(0,255,0)'></div>\
         <div style='position:absolute;left:0;top:80px;width:80px;height:80px;\
         background:rgb(255,255,0)'></div></div>"
    )
}

#[test]
fn a_frames_container_has_a_bar_per_axis_and_a_corner_gap() {
    let mut v = view(&framed(&wide_scroller("overflow:scroll"), ""));
    let f = v.render();
    assert_eq!(px(&f, 10, 10), WHITE);
    // The tracks stop short of the corner (the vertical one is 0..72 tall, the horizontal
    // one is 0..72 wide): a press at the corner is on neither.
    down(&mut v, 76.0, 76.0);
    up(&mut v, 76.0, 76.0);
    let f = v.render();
    assert_eq!(px(&f, 10, 10), WHITE, "the corner is no bar");
    // The horizontal track (y 72..80) pages the container's x by its visible 80 px.
    down(&mut v, 40.0, 76.0);
    up(&mut v, 40.0, 76.0);
    let f = v.render();
    assert_eq!(px(&f, 10, 10), BLUE, "the container scrolled to the right");
    assert_eq!(px(&f, 10, 50), GREEN, "the vertical scroll did not move");
    // A fresh view: the vertical track (x 72..80) pages the container's y by 80 px
    // (the yellow block now starts at the viewport's top, with x still at the start).
    let mut v = view(&framed(&wide_scroller("overflow:scroll"), ""));
    down(&mut v, 76.0, 40.0);
    up(&mut v, 76.0, 40.0);
    let f = v.render();
    assert_eq!(px(&f, 10, 10), YELLOW, "the container scrolled down");
    assert_eq!(px(&f, 10, 30), YELLOW);
}

#[test]
fn a_frames_viewport_bar_paints_above_its_containers_bars() {
    // The frame document is 1000 px tall; an 80 x 80 scroll container at x 20..100 puts its
    // bar (92..100) under the frame's viewport bar (92..100). The frame's thumb is red, the
    // container's green.
    let doc = "<!DOCTYPE html><html style='scrollbar-color:red blue;\
               scrollbar-width:auto'><body style='margin:0'>\
               <div style='position:absolute;top:0;left:20px;width:80px;height:80px;\
               overflow-y:scroll;overflow-x:hidden;scrollbar-color:green white'>\
               <div style='height:1000px'></div></div>\
               <div style='height:1000px'></div></body></html>";
    let mut v = view(&framed(doc, ""));
    let f = v.render();
    assert_eq!(px(&f, 96, 12), RED, "the frame's thumb paints above");
    // The press belongs to the frame's viewport bar: it pages the frame by 100 px, not the
    // container by 80.
    down(&mut v, 96.0, 60.0);
    up(&mut v, 96.0, 60.0);
    assert_eq!(frame_scroll(&v), 100.0);
}

#[test]
fn many_scroll_containers_in_a_frame_are_bounded() {
    // 1 500 scroll containers (over the 1 024 that may get bars): rendering, pressing and
    // releasing stay bounded work per frame and never panic.
    let mut doc = String::from("<!DOCTYPE html><body style='margin:0'>");
    for _ in 0..1500 {
        doc.push_str(
            "<div style='height:8px;overflow:scroll'>\
             <div style='height:100px'></div></div>",
        );
    }
    doc.push_str("</body>");
    let mut v = view(&framed(&doc, ""));
    let _ = v.render();
    for (x, y) in [(50.0, 50.0), (f32::NAN, 1.0), (1.0e9, 1.0e9)] {
        down(&mut v, x, y);
        up(&mut v, x, y);
    }
    let _ = v.render();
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

/// The scroll groups of the view's paint and, for each item, how many scroll groups it is in.
fn scroll_depths(
    v: &mut View,
) -> (
    Vec<lode_paint::ScrollLayer>,
    Vec<(usize, lode_paint::DisplayItem)>,
) {
    let s = v.paint_snapshot().expect("a page");
    let (mut groups, mut items, mut depth) = (Vec::new(), Vec::new(), 0usize);
    for item in &s.list.items {
        match item {
            lode_paint::DisplayItem::PushScroll { scroll } => {
                groups.push(*scroll);
                depth += 1;
            }
            lode_paint::DisplayItem::PopScroll => depth = depth.saturating_sub(1),
            _ => {}
        }
        items.push((depth, item.clone()));
    }
    (groups, items)
}

/// A frame with bars is a scroll layer: its own bar is painted outside its scroll group (it
/// stays where the frame is while a compositor scrolls the document), and the bar of a box
/// inside another box is painted in the scroll groups of the frame and of the outer box, where
/// a press and a drag find it.
#[test]
fn a_frame_with_bars_is_a_scroll_layer_and_its_boxes_bars_move_with_their_groups() {
    let doc = "<!DOCTYPE html><body style='margin:0'>\
               <div id=b style='overflow:auto;width:90px;height:80px'>\
               <div id=c style='overflow:auto;width:60px;height:50px'>\
               <div id=red style='height:50px;background:red'></div>\
               <div id=blue style='height:150px;background:blue'></div></div>\
               <div style='height:200px;background:#0f0'></div></div>\
               <div style='height:300px'></div>";
    let mut v = view(&framed(doc, ""));
    let (groups, items) = scroll_depths(&mut v);
    let frame = groups
        .iter()
        .find(|g| !g.node.is_alias() && g.port.width == 100.0 && g.port.height == 100.0)
        .copied()
        .unwrap_or_else(|| panic!("the frame is a scroll group: {groups:?}"));
    let b = groups
        .iter()
        .find(|g| g.node.is_alias() && g.port.height == 80.0)
        .copied()
        .unwrap_or_else(|| panic!("{groups:?}"));
    assert!(
        groups
            .iter()
            .any(|g| g.node.is_alias() && g.port.height == 50.0),
        "{groups:?}"
    );
    // The thumbs: the last is the frame's own (outside every group); the box c's is in the
    // frame's group and b's.
    let thumbs: Vec<(usize, lode_layout::Rect)> = items
        .iter()
        .filter_map(|(d, i)| match i {
            lode_paint::DisplayItem::RoundedRect { rect, .. } => Some((*d, *rect)),
            _ => None,
        })
        .collect();
    let (depth, own) = *thumbs.last().expect("thumbs");
    assert_eq!(depth, 0, "{thumbs:?}");
    assert!(own.x >= 92.0, "{own:?}");
    assert!(
        thumbs
            .iter()
            .any(|&(d, r)| d == 2 && r.x >= 52.0 && r.x < 60.0),
        "{thumbs:?}"
    );
    // A compositor scrolls the frame: the main thread paints it scrolled, its bar in place.
    v.scroll_layer_to(frame.node, 0.0, 40.0);
    assert_eq!(frame_scroll(&v), 40.0);
    let f = v.render();
    let p = px(&f, 96, 20);
    assert!(p[0] < 200 && p[0] > 60, "the frame's thumb {p:?}");
    v.scroll_layer_to(frame.node, 0.0, 0.0);
    // b scrolled by 10: c's thumb (2..26 in c) is at -8..16 in the frame.
    v.scroll_layer_to(b.node, 0.0, 10.0);
    let f = v.render();
    let p = px(&f, 56, 10);
    assert!(p[0] < 200 && p[0] > 60, "c's thumb over the red {p:?}");
    assert_eq!(px(&f, 10, 10), RED);
    // Dragging it scrolls c, not b.
    down(&mut v, 56.0, 10.0);
    mv(&mut v, 56.0, 30.0);
    up(&mut v, 56.0, 30.0);
    let f = v.render();
    assert_eq!(px(&f, 10, 10), BLUE, "c scrolled");
    assert_eq!(frame_scroll(&v), 0.0);
    let (groups, _) = scroll_depths(&mut v);
    let b_now = groups.iter().find(|g| g.node == b.node).expect("b's group");
    assert_eq!(b_now.offset.y, 10.0);
}

#[test]
fn a_frame_that_hides_its_overflow_leaves_the_wheel_to_the_page() {
    for (css, moves) in [("", true), ("overflow:hidden", false)] {
        let doc = TALL_DOC.replace("margin:0", &format!("margin:0;{css}"));
        let mut v = view(&(framed(&doc, "") + "<div style='height:900px'></div>"));
        let page_bars = v.scrollbars().len();
        assert_eq!(page_bars, 1, "{css}");
        v.send_input(InputEvent::WheelAt {
            x: 10.0,
            y: 10.0,
            delta_x: 0.0,
            delta_y: 40.0,
        });
        assert_eq!(v.scroll_y() == 0.0, moves, "{css}");
        assert_eq!(frame_scroll(&v) > 0.0, moves, "{css}");
    }
}

#[test]
fn a_frame_whose_element_says_no_scrolling_has_no_bar_and_takes_no_wheel() {
    for (value, moves) in [("no", false), ("OFF", false), ("auto", true), ("yes", true)] {
        let frame = framed(TALL_DOC, "").replace("<iframe", &format!("<iframe scrolling={value}"));
        let mut v = view(&(frame + "<div style='height:900px'></div>"));
        let thumb = px(&v.render(), 96, 12);
        assert_eq!(thumb != RED, moves, "{value}: {thumb:?}");
        v.send_input(InputEvent::WheelAt {
            x: 10.0,
            y: 10.0,
            delta_x: 0.0,
            delta_y: 40.0,
        });
        assert_eq!(v.scroll_y() == 0.0, moves, "{value}");
        assert_eq!(frame_scroll(&v) > 0.0, moves, "{value}");
    }
}
