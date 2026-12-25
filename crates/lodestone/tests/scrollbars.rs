//! Overlay scrollbars end to end: which boxes get them, how they look, and that the pointer drags
//! and clicks them without touching the content under them.

use lodestone::{
    AllowAll, Engine, EngineConfig, Frame, InputEvent, Key, Modifiers, NodeHandle, PointerButton,
    ScrollbarInfo, Url, View, ViewConfig,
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
    v.load_html(html, Url::parse("https://example.test/").unwrap());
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

fn handle(v: &mut View, id: &str) -> NodeHandle {
    v.mutate(|e| e.element_by_id(id)).flatten().expect(id)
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

fn center(r: lodestone::Rect) -> (f32, f32) {
    (r.x + r.width / 2.0, r.y + r.height / 2.0)
}

fn bar_of(v: &View, owner: Option<NodeHandle>, vertical: bool) -> Option<ScrollbarInfo> {
    v.scrollbars()
        .into_iter()
        .find(|b| b.owner == owner && b.vertical == vertical)
}

const TALL: &str = "<!DOCTYPE html><style>body{margin:0}</style><div style='height:1000px'></div>";

#[test]
fn scrollbars_are_off_by_default() {
    let mut v = view_with(TALL, false);
    assert!(v.scrollbars().is_empty());
    let f = v.render();
    assert_eq!(px(&f, 196, 20), [255, 255, 255, 255]);
    // A press at the edge scrolls nothing.
    click(&mut v, 196.0, 190.0);
    assert_eq!(v.scroll_y(), 0.0);
}

#[test]
fn the_viewport_gets_a_bar_when_the_document_is_taller() {
    let mut v = view(TALL);
    let bars = v.scrollbars();
    assert_eq!(bars.len(), 1);
    let b = bars[0];
    assert!(b.owner.is_none() && b.vertical);
    // 8 px track at the right edge, thumb inset by 2 px: 4 px wide.
    assert_eq!(
        (b.track.x, b.track.y, b.track.width, b.track.height),
        (192.0, 0.0, 8.0, 200.0)
    );
    assert_eq!((b.thumb.x, b.thumb.width), (194.0, 4.0));
    // 196 px usable, a fifth of the document visible.
    assert!((b.thumb.height - 39.2).abs() < 0.01, "{:?}", b.thumb);
    assert_eq!(b.thumb.y, 2.0);
    let f = v.render();
    let (cx, cy) = center(b.thumb);
    let p = px(&f, cx as u32, cy as u32);
    assert!(p[0] < 200 && p[0] > 60, "thumb pixel {p:?}");
    // The transparent track and the content beside the bar stay white.
    assert_eq!(px(&f, 192, 150), [255, 255, 255, 255]);
    assert_eq!(px(&f, 100, cy as u32), [255, 255, 255, 255]);
    // No bar when the document fits.
    let short = view("<!DOCTYPE html><p>short");
    assert!(short.scrollbars().is_empty());
}

#[test]
fn the_viewport_bar_follows_the_scroll_position() {
    let mut v = view(TALL);
    v.send_input(InputEvent::Wheel { delta_y: 800.0 });
    assert_eq!(v.scroll_y(), 800.0);
    let b = v.scrollbars()[0];
    assert!(
        (b.thumb.y + b.thumb.height - 198.0).abs() < 0.01,
        "{:?}",
        b.thumb
    );
    let f = v.render();
    let p = px(&f, 196, 190);
    assert!(p[0] < 200, "thumb pixel at the bottom {p:?}");
    assert_eq!(px(&f, 196, 10), [255, 255, 255, 255]);
    // Scrolling back puts it at the top again.
    v.send_input(InputEvent::Wheel { delta_y: -5000.0 });
    assert_eq!(v.scrollbars()[0].thumb.y, 2.0);
    let f = v.render();
    assert!(px(&f, 196, 10)[0] < 200);
}

#[test]
fn dragging_the_thumb_scrolls_in_proportion() {
    let mut v = view(TALL);
    let b = v.scrollbars()[0];
    let (cx, cy) = center(b.thumb);
    down(&mut v, cx, cy);
    // The thumb has 196 - 39.2 px of room for 800 px of scrolling.
    let free = 196.0 - b.thumb.height;
    mv(&mut v, cx, cy + 50.0);
    let want = 50.0 / free * 800.0;
    assert!(
        (v.scroll_y() - want).abs() < 0.5,
        "{} vs {want}",
        v.scroll_y()
    );
    // The pointer may leave the bar sideways; the drag goes on.
    mv(&mut v, 20.0, cy + 100.0);
    assert!((v.scroll_y() - 100.0 / free * 800.0).abs() < 0.5);
    // Past the end clamps.
    mv(&mut v, cx, 5000.0);
    assert_eq!(v.scroll_y(), 800.0);
    mv(&mut v, cx, -5000.0);
    assert_eq!(v.scroll_y(), 0.0);
    mv(&mut v, cx, cy + 20.0);
    let at = v.scroll_y();
    up(&mut v, cx, cy + 20.0);
    // After the release moves do not scroll.
    mv(&mut v, cx, cy + 80.0);
    assert_eq!(v.scroll_y(), at);
}

#[test]
fn a_press_on_the_track_pages_toward_the_press() {
    let mut v = view(TALL);
    // Below the thumb: one visible size down.
    click(&mut v, 196.0, 190.0);
    assert_eq!(v.scroll_y(), 200.0);
    click(&mut v, 196.0, 190.0);
    assert_eq!(v.scroll_y(), 400.0);
    // Above the thumb: back up.
    click(&mut v, 196.0, 5.0);
    assert_eq!(v.scroll_y(), 200.0);
    // Clamped at both ends.
    for _ in 0..10 {
        click(&mut v, 196.0, 199.0);
    }
    assert_eq!(v.scroll_y(), 800.0);
}

#[test]
fn a_bar_press_does_not_focus_select_or_follow_a_link_under_it() {
    let html = "<!DOCTYPE html><style>body{margin:0}a{display:block;height:1000px}</style>\
        <a id=l href='/next'>link text</a><input id=i>";
    let mut v = view(html);
    // The bar covers the right edge of the link.
    click(&mut v, 196.0, 190.0);
    assert_eq!(v.scroll_y(), 200.0);
    assert_eq!(v.url().unwrap().as_str(), "https://example.test/");
    let events = format!("{:?}", v.drain_events());
    assert!(!events.contains("Navigation"), "{events}");
    // Next to the bar the same link is followed.
    click(&mut v, 100.0, 100.0);
    let events = format!("{:?}", v.drain_events());
    assert!(events.contains("Navigation"), "{events}");
}

#[test]
fn a_bar_press_blurs_nothing_and_takes_no_focus() {
    let html = "<!DOCTYPE html><style>body{margin:0}input{display:block;width:100%;height:30px}\
        </style><input id=i><div style='height:1000px'></div>";
    let mut v = view(html);
    click(&mut v, 50.0, 15.0);
    let before = v.focused_id();
    assert!(before.is_some());
    click(&mut v, 196.0, 190.0);
    assert_eq!(v.focused_id(), before);
}

#[test]
fn overflow_scroll_always_shows_its_axis_and_auto_only_when_it_overflows() {
    let html = "<!DOCTYPE html><style>body{margin:0}\
        #s{width:100px;height:100px;overflow:scroll}\
        #fit{width:100px;height:100px;overflow:auto}\
        #over{width:100px;height:100px;overflow:auto}\
        #hid{width:100px;height:100px;overflow:hidden}\
        #xy{width:100px;height:100px;overflow:auto}</style>\
        <div id=s><div style='height:30px'></div></div>\
        <div id=fit><div style='height:30px'></div></div>\
        <div id=over><div style='height:300px'></div></div>\
        <div id=hid><div style='height:300px;width:300px'></div></div>\
        <div id=xy><div style='height:300px;width:300px'></div></div>";
    let mut v = view(html);
    let s = handle(&mut v, "s");
    let fit = handle(&mut v, "fit");
    let over = handle(&mut v, "over");
    let hid = handle(&mut v, "hid");
    let xy = handle(&mut v, "xy");
    // `scroll`: both bars although nothing overflows.
    let sv = bar_of(&v, Some(s), true).expect("vertical bar of scroll");
    let sh = bar_of(&v, Some(s), false).expect("horizontal bar of scroll");
    assert_eq!((sv.track.x, sv.track.y, sv.track.width), (92.0, 0.0, 8.0));
    // The tracks leave the corner to each other.
    assert_eq!(sv.track.height, 92.0);
    assert_eq!((sh.track.y, sh.track.width), (92.0, 92.0));
    // Nothing to scroll: the thumb fills the track.
    assert_eq!(sv.thumb.height, 88.0);
    // `auto` that fits, and `hidden`: none.
    assert!(bar_of(&v, Some(fit), true).is_none() && bar_of(&v, Some(fit), false).is_none());
    assert!(bar_of(&v, Some(hid), true).is_none() && bar_of(&v, Some(hid), false).is_none());
    // `auto` that overflows vertically only.
    assert!(bar_of(&v, Some(over), true).is_some());
    assert!(bar_of(&v, Some(over), false).is_none());
    // Both axes overflow.
    assert!(bar_of(&v, Some(xy), true).is_some() && bar_of(&v, Some(xy), false).is_some());
    // The thumb is in proportion: a third of the box is visible.
    let ov = bar_of(&v, Some(over), true).unwrap();
    assert!(
        (ov.thumb.height - 96.0 / 3.0).abs() < 0.01,
        "{:?}",
        ov.thumb
    );
    // Pixels: the thumb of `over` (box at y = 200..300) is drawn.
    let f = v.render();
    let (cx, cy) = center(ov.thumb);
    if cy < 200.0 {
        assert!(px(&f, cx as u32, cy as u32)[0] < 200);
    }
}

#[test]
fn container_bars_are_drawn_scrolled_and_dragged() {
    let html = "<!DOCTYPE html><style>body{margin:0}\
        #s{width:100px;height:100px;overflow:auto}</style>\
        <div id=s><div style='height:300px'></div></div>";
    let mut v = view(html);
    let s = handle(&mut v, "s");
    let b = bar_of(&v, Some(s), true).unwrap();
    assert_eq!(b.track.x, 92.0);
    let f = v.render();
    let (cx, cy) = center(b.thumb);
    assert!(px(&f, cx as u32, cy as u32)[0] < 200);
    // Drag: 100 px visible of 300; 100 px track, 96 usable.
    down(&mut v, cx, cy);
    let free = 100.0 - 4.0 - b.thumb.height;
    mv(&mut v, cx, cy + free / 2.0);
    let (_, oy) = v.scroll_offset_of(s).unwrap();
    assert!((oy - 100.0).abs() < 0.5, "{oy}");
    mv(&mut v, cx, cy + 1000.0);
    assert_eq!(v.scroll_offset_of(s).unwrap().1, 200.0);
    up(&mut v, cx, cy + 1000.0);
    // The thumb moved with the offset and the pixels follow.
    let b = bar_of(&v, Some(s), true).unwrap();
    assert!(
        (b.thumb.y + b.thumb.height - 98.0).abs() < 0.01,
        "{:?}",
        b.thumb
    );
    let f = v.render();
    assert!(px(&f, 96, 80)[0] < 200);
    assert_eq!(px(&f, 96, 10), [255, 255, 255, 255]);
    // Track click pages by the container's height.
    let mut v = view(html);
    click(&mut v, 96.0, 95.0);
    let s = handle(&mut v, "s");
    assert_eq!(v.scroll_offset_of(s).unwrap().1, 100.0);
    click(&mut v, 96.0, 2.0);
    assert_eq!(v.scroll_offset_of(s).unwrap().1, 0.0);
    // The page did not scroll.
    assert_eq!(v.scroll_y(), 0.0);
}

#[test]
fn a_horizontal_bar_drags_along_x() {
    let html = "<!DOCTYPE html><style>body{margin:0}\
        #s{width:100px;height:100px;overflow-x:auto;overflow-y:hidden}</style>\
        <div id=s><div style='width:400px;height:20px'></div></div>";
    let mut v = view(html);
    let s = handle(&mut v, "s");
    assert!(bar_of(&v, Some(s), true).is_none());
    let b = bar_of(&v, Some(s), false).unwrap();
    assert_eq!(
        (b.track.y, b.track.height, b.track.width),
        (92.0, 8.0, 100.0)
    );
    let (cx, cy) = center(b.thumb);
    down(&mut v, cx, cy);
    let free = 100.0 - 4.0 - b.thumb.width;
    mv(&mut v, cx + free / 4.0, cy);
    let (ox, oy) = v.scroll_offset_of(s).unwrap();
    assert!((ox - 75.0).abs() < 0.5 && oy == 0.0, "{ox} {oy}");
    up(&mut v, cx, cy);
}

#[test]
fn scrollbar_width_none_hides_the_bar_but_the_box_scrolls() {
    let html = "<!DOCTYPE html><style>body{margin:0}\
        #s{width:100px;height:100px;overflow:scroll;scrollbar-width:none}</style>\
        <div id=s><div style='height:300px'></div></div>";
    let mut v = view(html);
    assert!(v.scrollbars().is_empty());
    let s = handle(&mut v, "s");
    v.send_input(InputEvent::WheelAt {
        x: 50.0,
        y: 50.0,
        delta_x: 0.0,
        delta_y: 40.0,
    });
    assert_eq!(v.scroll_offset_of(s).unwrap().1, 40.0);
    // And on the viewport (inherited from nothing: set on the root).
    let v = view(
        "<!DOCTYPE html><style>html{scrollbar-width:none}body{margin:0}</style>\
         <div style='height:1000px'></div>",
    );
    assert!(v.scrollbars().is_empty());
}

#[test]
fn scrollbar_width_thin_is_four_pixels() {
    let html = "<!DOCTYPE html><style>body{margin:0}\
        #s{width:100px;height:100px;overflow:auto;scrollbar-width:thin}</style>\
        <div id=s><div style='height:300px'></div></div>";
    let mut v = view(html);
    let s = handle(&mut v, "s");
    let b = bar_of(&v, Some(s), true).unwrap();
    assert_eq!((b.track.x, b.track.width), (96.0, 4.0));
    assert_eq!((b.thumb.x, b.thumb.width), (97.0, 2.0));
}

#[test]
fn scrollbar_color_sets_thumb_and_track() {
    let html = "<!DOCTYPE html><style>body{margin:0}\
        #s{width:100px;height:100px;overflow:auto;scrollbar-color:#ff0000 #0000ff}</style>\
        <div id=s><div style='height:300px'></div></div>";
    let mut v = view(html);
    let s = handle(&mut v, "s");
    let b = bar_of(&v, Some(s), true).unwrap();
    let f = v.render();
    let (cx, cy) = center(b.thumb);
    assert_eq!(px(&f, cx as u32, cy as u32), [255, 0, 0, 255]);
    // The track below the thumb.
    assert_eq!(px(&f, 93, 90), [0, 0, 255, 255]);
    // The inset between the track edge and the thumb is track-coloured.
    assert_eq!(px(&f, 92, cy as u32), [0, 0, 255, 255]);
    // Inherited by the descendants: the viewport bar of a page that sets it on the root.
    let mut v = view(
        "<!DOCTYPE html><style>html{scrollbar-color:#00ff00 #ffff00}body{margin:0}</style>\
         <div style='height:1000px'></div>",
    );
    let b = v.scrollbars()[0];
    let f = v.render();
    let (cx, cy) = center(b.thumb);
    assert_eq!(px(&f, cx as u32, cy as u32), [0, 255, 0, 255]);
    assert_eq!(px(&f, 192, 150), [255, 255, 0, 255]);
}

#[test]
fn a_bar_inside_a_clipping_ancestor_is_clipped_and_not_hit() {
    let html = "<!DOCTYPE html><style>body{margin:0}\
        #o{width:100px;height:100px;overflow:hidden;background:#fff}\
        #s{width:180px;height:50px;overflow:scroll}</style>\
        <div id=o><div id=s><div style='height:300px;width:100px'></div></div></div>\
        <div style='height:1000px'></div>";
    let mut v = view(html);
    let s = handle(&mut v, "s");
    let b = bar_of(&v, Some(s), true).unwrap();
    // The bar sits at x = 172..180, outside the 100 px wide clip.
    assert_eq!(b.track.x, 172.0);
    let f = v.render();
    assert_eq!(px(&f, 176, 10), [255, 255, 255, 255]);
    let before = v.scroll_offset_of(s).unwrap();
    click(&mut v, 176.0, 45.0);
    assert_eq!(v.scroll_offset_of(s).unwrap(), before);
    assert_eq!(v.scroll_y(), 0.0);
}

#[test]
fn the_viewport_bar_is_above_a_container_bar_at_the_same_place() {
    let html = "<!DOCTYPE html><style>body{margin:0}\
        #s{width:200px;height:100px;overflow:scroll}</style>\
        <div id=s><div style='height:300px'></div></div>\
        <div style='height:1000px'></div>";
    let mut v = view(html);
    let s = handle(&mut v, "s");
    assert!(bar_of(&v, Some(s), true).is_some());
    // The press goes to the topmost bar: the viewport's.
    click(&mut v, 196.0, 190.0);
    assert_eq!(v.scroll_y(), 200.0);
    assert_eq!(v.scroll_offset_of(s).unwrap(), (0.0, 0.0));
}

#[test]
fn bars_follow_a_resize_and_content_changes() {
    let mut v = view(TALL);
    assert_eq!(v.scrollbars().len(), 1);
    v.resize(ViewConfig {
        width: 300,
        height: 1200,
        scale_factor: 1.0,
    });
    assert!(v.scrollbars().is_empty());
    v.resize(ViewConfig {
        width: 300,
        height: 400,
        scale_factor: 1.0,
    });
    let b = v.scrollbars()[0];
    assert_eq!((b.track.x, b.track.height), (292.0, 400.0));
}

#[test]
fn scrolling_does_not_rebuild_the_display_list() {
    let mut v = view(TALL);
    let before = v.debug_counters().display_list_builds;
    for _ in 0..5 {
        v.send_input(InputEvent::Wheel { delta_y: 30.0 });
        let _ = v.render();
    }
    assert_eq!(v.debug_counters().display_list_builds, before);
    assert_eq!(v.scroll_y(), 150.0);
}

#[test]
fn a_bar_in_a_sticky_header_moves_and_is_hit_with_it() {
    // The rasterizer places the header (the list holds at every offset): the bar of the box in
    // it is painted in the header's sticky group, and a press finds it where it is drawn.
    let html = "<!DOCTYPE html><style>body{margin:0}\
        #s{width:100px;height:100px;overflow:auto}</style>\
        <div style='position:sticky;top:0;background:#fff'>\
        <div id=s><div style='height:300px'></div></div></div>\
        <div style='height:2000px'></div>";
    let mut v = view(html);
    let s = handle(&mut v, "s");
    v.send_input(InputEvent::Wheel { delta_y: 300.0 });
    assert_eq!(v.scroll_y(), 300.0);
    let b = bar_of(&v, Some(s), true).unwrap();
    assert_eq!((b.track.x, b.track.y), (92.0, 0.0), "{b:?}");
    let f = v.render();
    let (cx, cy) = center(b.thumb);
    assert!(px(&f, cx as u32, cy as u32)[0] < 200);
    // A press on the track below the thumb pages the box, not the page.
    click(&mut v, 96.0, 95.0);
    assert_eq!(v.scroll_offset_of(s).unwrap().1, 100.0);
    assert_eq!(v.scroll_y(), 300.0);
}

#[test]
fn a_bar_in_a_fixed_box_stays_in_the_viewport() {
    // The box's bar is painted in a fixed group of its own: it stays with the box when the page
    // scrolls, and a press finds it there.
    let html = "<!DOCTYPE html><style>body{margin:0}\
        #s{width:100px;height:100px;overflow:auto}</style>\
        <div style='position:fixed;top:0;left:0;background:#fff'>\
        <div id=s><div style='height:300px'></div></div></div>\
        <div style='height:2000px'></div>";
    let mut v = view(html);
    let s = handle(&mut v, "s");
    v.send_input(InputEvent::Wheel { delta_y: 300.0 });
    assert_eq!(v.scroll_y(), 300.0);
    let b = bar_of(&v, Some(s), true).unwrap();
    assert_eq!((b.track.x, b.track.y), (92.0, 0.0), "{b:?}");
    let f = v.render();
    let (cx, cy) = center(b.thumb);
    assert!(px(&f, cx as u32, cy as u32)[0] < 200);
    click(&mut v, 96.0, 95.0);
    assert_eq!(v.scroll_offset_of(s).unwrap().1, 100.0);
    assert_eq!(v.scroll_y(), 300.0);
}

#[test]
fn horizontal_page_thumb_drags_and_track_stays_at_the_viewport_edge() {
    let mut v =
        view("<!doctype html><style>body{margin:0;width:800px;height:40px}</style><body>wide");
    let bar = bar_of(&v, None, false).unwrap();
    let (x, y) = center(bar.thumb);
    down(&mut v, x, y);
    mv(&mut v, x + 30., y);
    up(&mut v, x + 30., y);
    assert!(v.scroll_x() > 0.);
    let moved = bar_of(&v, None, false).unwrap();
    assert_eq!(moved.track.x, bar.track.x);
    assert!(moved.thumb.x > bar.thumb.x);
}

fn wheel(v: &mut View, x: f32, y: f32, delta_y: f32) {
    v.send_input(InputEvent::WheelAt {
        x,
        y,
        delta_x: 0.0,
        delta_y,
    });
}

/// Pages lock their scroll this way under an open dialog.
#[test]
fn a_page_that_hides_its_overflow_is_not_scrolled_by_the_user() {
    let tall = "<div style='height:1000px;width:900px'></div><p id=end>";
    for (css, x, y) in [
        ("", true, true),
        ("html{overflow:hidden}", false, false),
        ("body{overflow:hidden}", false, false),
        ("html{overflow-x:hidden}", false, true),
        ("body{overflow-y:hidden}", true, false),
        ("html{overflow:auto}body{overflow:hidden}", false, true),
        ("html{overflow:clip}", false, false),
    ] {
        let mut v = view(&format!(
            "<!DOCTYPE html><style>body{{margin:0}}{css}</style>{tall}"
        ));
        assert_eq!(bar_of(&v, None, true).is_some(), y, "{css}");
        assert_eq!(bar_of(&v, None, false).is_some(), x, "{css}");
        assert!(y || v.paint_snapshot().unwrap().scroll_limit.is_none());
        wheel(&mut v, 10.0, 10.0, 50.0);
        assert_eq!(v.scroll_y() > 0.0, y, "{css}");
        for key in [Key::End, Key::ArrowRight] {
            v.send_input(InputEvent::Key {
                key,
                modifiers: Modifiers::default(),
                pressed: true,
            });
        }
        assert_eq!((v.scroll_x() > 0.0, v.scroll_y() > 700.0), (x, y), "{css}");
        // The page itself still scrolls.
        v.scroll_page_to(300.0);
        assert_eq!(v.scroll_y(), 300.0, "{css}");
    }
}

#[test]
fn a_scroll_lock_set_while_the_page_is_open_takes_effect_and_ends() {
    let mut v = view(&TALL.replace("<div", "<body id=b><div"));
    let set = |v: &mut View, style: &str| {
        v.mutate(|e| {
            let body = e.element_by_id("b").unwrap();
            e.set_attribute(body, "style", style)
        });
        v.render();
    };
    set(&mut v, "overflow:hidden");
    assert!(v.scrollbars().is_empty());
    wheel(&mut v, 10.0, 10.0, 50.0);
    assert_eq!(v.scroll_y(), 0.0);
    set(&mut v, "");
    assert_eq!(v.scrollbars().len(), 1);
    wheel(&mut v, 10.0, 10.0, 50.0);
    assert_eq!(v.scroll_y(), 50.0);
}

#[test]
fn a_box_that_does_not_show_has_no_bar() {
    for (style, bar) in [
        ("", true),
        ("visibility:hidden", false),
        ("opacity:0", false),
        ("opacity:.5", true),
    ] {
        for (outer, inner) in [(style, ""), ("", style)] {
            let v = view(&format!(
                "<!DOCTYPE html><div style='{outer}'><div style='height:50px;width:50px;overflow:auto;{inner}'>\
                 <p style='height:300px'></div></div>"
            ));
            assert_eq!(v.scrollbars().len(), usize::from(bar), "{outer}/{inner}");
        }
    }
}
