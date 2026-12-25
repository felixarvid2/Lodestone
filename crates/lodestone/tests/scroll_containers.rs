//! Scroll containers end to end: `overflow: auto | scroll | hidden` boxes scroll from the wheel
//! and keys with chaining, paint and hit-test their scrolled content, and fragment navigation
//! and Tab focus scroll targets into view through them.

use lodestone::{
    AllowAll, Engine, EngineConfig, Frame, InputEvent, Key, Modifiers, NodeHandle, PointerButton,
    Url, View, ViewConfig,
};

fn cfg(h: u32) -> ViewConfig {
    ViewConfig {
        width: 200,
        height: h,
        scale_factor: 1.0,
    }
}

fn view_at(html: &str, url: &str) -> View {
    let engine = Engine::new(EngineConfig::default());
    let mut v = engine.create_view(cfg(200), Box::new(AllowAll));
    v.load_html(html, Url::parse(url).unwrap());
    v.drain_events();
    v
}

fn view(html: &str) -> View {
    view_at(html, "https://example.test/")
}

fn px(f: &Frame, x: u32, y: u32) -> [u8; 4] {
    let i = ((y * f.width + x) * 4) as usize;
    [f.rgba[i], f.rgba[i + 1], f.rgba[i + 2], f.rgba[i + 3]]
}

const RED: [u8; 4] = [255, 0, 0, 255];
const BLUE: [u8; 4] = [0, 0, 255, 255];
const YELLOW: [u8; 4] = [255, 255, 0, 255];

fn handle(v: &mut View, id: &str) -> NodeHandle {
    v.mutate(|e| e.element_by_id(id)).flatten().expect(id)
}

fn offset(v: &mut View, id: &str) -> Option<(f32, f32)> {
    let h = handle(v, id);
    v.scroll_offset_of(h)
}

fn wheel(v: &mut View, x: f32, y: f32, dx: f32, dy: f32) {
    v.send_input(InputEvent::WheelAt {
        x,
        y,
        delta_x: dx,
        delta_y: dy,
    });
}

fn hit(v: &View, x: f32, y: f32) -> String {
    let r = v.hit_test(x, y).expect("a hit");
    r.id.unwrap_or(r.tag)
}

fn press(v: &mut View, k: Key) {
    for pressed in [true, false] {
        v.send_input(InputEvent::Key {
            key: k,
            modifiers: Modifiers::default(),
            pressed,
        });
    }
}

/// A 100x100 scroll container (`#box`) at the top with a 50 px red and a 250 px blue block
/// (content 300 px, so it scrolls by 200), then a 500 px tail: the page is 600 px tall.
fn page(overflow: &str) -> String {
    format!(
        "<!DOCTYPE html><style>body{{margin:0}}\
         #box{{width:100px;height:100px;overflow:{overflow};background:#fff}}\
         #a{{height:50px;background:#f00}}#b{{height:250px;background:#00f}}\
         #tail{{height:500px;background:#0f0}}</style>\
         <div id=box><div id=a></div><div id=b></div></div><div id=tail></div>"
    )
}

#[test]
fn a_box_that_overflows_by_a_rounding_error_does_not_scroll() {
    // Content 0.004 px taller than the box: what adding up lengths far down a page leaves.
    let mut v = view(
        "<!DOCTYPE html><style>body{margin:0}\
         #box{width:100px;height:100px;overflow:auto;background:#fff}\
         #a{height:100.004px;background:#f00}#tail{height:500px;background:#0f0}</style>\
         <div id=box><div id=a></div></div><div id=tail></div>",
    );
    // The wheel over it scrolls the page at once, and the box has no bar.
    wheel(&mut v, 10.0, 10.0, 0.0, 30.0);
    assert_eq!(offset(&mut v, "box"), Some((0.0, 0.0)));
    assert_eq!(v.scroll_y(), 30.0);
    let s = v.paint_snapshot().expect("a page");
    assert!(s.wheel_regions.is_empty(), "{:?}", s.wheel_regions);
}

#[test]
fn a_hidden_or_off_screen_menu_is_no_wheel_region() {
    // Off-canvas menus: a fixed panel slid off to the left, one hidden in place (as Bootstrap
    // does), and one hidden in place with a visible link inside.
    let menu = |style: &str, inner: &str| {
        format!(
            "<div style='position:fixed;top:0;width:120px;height:100px;overflow:auto;{style}'>\
             <div style='height:400px{inner}'>menu</div></div>"
        )
    };
    let page = |menus: &str| {
        format!(
            "<!DOCTYPE html><style>body{{margin:0}}</style>{menus}\
             <div style='height:2000px;background:#0f0'></div>"
        )
    };
    let mut v = view(&page(&format!(
        "{}{}",
        menu("left:-130px", ""),
        menu("left:20px;visibility:hidden", "")
    )));
    let s = v.paint_snapshot().expect("a page");
    assert!(s.scroll_limit.is_some());
    assert!(
        s.viewport_wheel_regions.is_empty(),
        "{:?}",
        s.viewport_wheel_regions
    );
    // A wheel over the hidden one scrolls the page, as the compositor would.
    wheel(&mut v, 40.0, 40.0, 0.0, 30.0);
    assert_eq!(v.scroll_y(), 30.0);
    // What is visible inside a hidden box can be hit, so its box keeps the wheel.
    let mut v = view(&page(&menu(
        "left:20px;visibility:hidden",
        ";visibility:visible",
    )));
    let s = v.paint_snapshot().expect("a page");
    assert_eq!(s.viewport_wheel_regions.len(), 1);
}

#[test]
fn wheel_over_a_scroll_container_moves_its_content_not_the_page() {
    let mut v = view(&page("auto"));
    let f = v.render();
    assert_eq!((px(&f, 10, 10), px(&f, 10, 60)), (RED, BLUE));
    wheel(&mut v, 10.0, 10.0, 0.0, 30.0);
    assert_eq!(offset(&mut v, "box"), Some((0.0, 30.0)));
    assert_eq!(v.scroll_y(), 0.0);
    let f = v.render();
    // The red block now covers content 30..50, i.e. box rows 0..20.
    assert_eq!(px(&f, 10, 10), RED);
    assert_eq!(px(&f, 10, 30), BLUE);
    assert_eq!(px(&f, 10, 99), BLUE);
    // The clip still holds: the page below the box is the green tail.
    assert_eq!(px(&f, 10, 101), [0, 255, 0, 255]);
}

#[test]
fn offsets_clamp_and_a_container_at_its_end_chains_to_the_page() {
    let mut v = view(&page("scroll"));
    wheel(&mut v, 10.0, 10.0, 0.0, 1000.0);
    assert_eq!(offset(&mut v, "box"), Some((0.0, 200.0)));
    assert_eq!(v.scroll_y(), 0.0, "the container took the whole delta");
    // At its end the next wheel goes to the page.
    wheel(&mut v, 10.0, 10.0, 0.0, 25.0);
    assert_eq!(offset(&mut v, "box"), Some((0.0, 200.0)));
    assert_eq!(v.scroll_y(), 25.0);
    // The other direction still belongs to the container.
    wheel(&mut v, 10.0, 10.0, 0.0, -1000.0);
    assert_eq!(offset(&mut v, "box"), Some((0.0, 0.0)));
    assert_eq!(v.scroll_y(), 25.0);
    // At the start, up chains to the page too (the box is at -25..75 now, point inside).
    wheel(&mut v, 10.0, 10.0, 0.0, -10.0);
    assert_eq!(v.scroll_y(), 15.0);
    // Outside the box the page scrolls.
    wheel(&mut v, 150.0, 10.0, 0.0, 10.0);
    assert_eq!(v.scroll_y(), 25.0);
    assert_eq!(offset(&mut v, "box"), Some((0.0, 0.0)));
}

#[test]
fn a_scroll_box_without_overflow_lets_the_page_scroll() {
    let mut v = view(
        "<!DOCTYPE html><style>body{margin:0}#box{width:100px;height:100px;overflow:scroll}\
         #t{height:900px}</style><div id=box><p>short</p></div><div id=t></div>",
    );
    wheel(&mut v, 10.0, 10.0, 0.0, 40.0);
    assert_eq!(v.scroll_y(), 40.0);
    assert_eq!(offset(&mut v, "box"), Some((0.0, 0.0)));
}

#[test]
fn hit_testing_follows_the_scrolled_content() {
    let mut v = view(&page("auto"));
    assert_eq!(hit(&v, 10.0, 10.0), "a");
    assert_eq!(hit(&v, 10.0, 60.0), "b");
    wheel(&mut v, 10.0, 10.0, 0.0, 60.0);
    // Content y 60 is now at the top: block `a` (0..50) is gone.
    assert_eq!(hit(&v, 10.0, 10.0), "b");
    assert_eq!(hit(&v, 10.0, 99.0), "b");
    wheel(&mut v, 10.0, 10.0, 0.0, -40.0);
    assert_eq!(hit(&v, 10.0, 10.0), "a");
    assert_eq!(hit(&v, 10.0, 40.0), "b");
    // Outside the clip nothing of the box is hit.
    assert_eq!(hit(&v, 10.0, 150.0), "tail");
}

#[test]
fn overflow_hidden_is_scrollable_by_script_only() {
    let mut v = view(&page("hidden"));
    wheel(&mut v, 10.0, 10.0, 0.0, 30.0);
    assert_eq!(offset(&mut v, "box"), Some((0.0, 0.0)));
    assert_eq!(v.scroll_y(), 30.0, "the wheel went to the page");
    let h = handle(&mut v, "box");
    assert_eq!(v.set_scroll_offset_of(h, 0.0, 1e9), Some((0.0, 200.0)));
    assert_eq!(v.set_scroll_offset_of(h, f32::NAN, -5.0), Some((0.0, 0.0)));
    v.set_scroll_offset_of(h, 0.0, 60.0);
    // The page is scrolled 30, so the box shows at -30..70 and its content starts at 60.
    let f = v.render();
    assert_eq!(px(&f, 10, 10), BLUE);
    // A box without overflow clipping is no container.
    let mut v = view("<div id=x>text</div>");
    let x = handle(&mut v, "x");
    assert_eq!(v.scroll_offset_of(x), None);
    assert_eq!(v.set_scroll_offset_of(x, 0.0, 10.0), None);
}

#[test]
fn horizontal_deltas_scroll_horizontally() {
    let mut v = view(
        "<!DOCTYPE html><style>body{margin:0}#box{width:100px;height:100px;overflow:auto}\
         #w{width:300px;height:50px;background:#00f}#t{height:900px}</style>\
         <div id=box><div id=w></div></div><div id=t></div>",
    );
    wheel(&mut v, 10.0, 10.0, 40.0, 0.0);
    assert_eq!(offset(&mut v, "box"), Some((40.0, 0.0)));
    wheel(&mut v, 10.0, 10.0, 1000.0, 0.0);
    assert_eq!(offset(&mut v, "box"), Some((200.0, 0.0)));
    // The box has no vertical overflow: the page takes the vertical part of a diagonal scroll,
    // the box the horizontal one.
    wheel(&mut v, 10.0, 10.0, -50.0, 30.0);
    assert_eq!(offset(&mut v, "box"), Some((150.0, 0.0)));
    assert_eq!(v.scroll_y(), 30.0);
}

#[test]
fn nested_containers_chain_inner_to_outer_to_page() {
    let mut v = view(
        "<!DOCTYPE html><style>body{margin:0}\
         #o{width:100px;height:100px;overflow:auto}\
         #i{width:100px;height:100px;overflow:auto}\
         #c{height:300px;background:#00f}#d{height:200px;background:#f00}#t{height:900px}</style>\
         <div id=o><div id=i><div id=c></div></div><div id=d></div></div><div id=t></div>",
    );
    wheel(&mut v, 10.0, 10.0, 0.0, 500.0);
    assert_eq!(offset(&mut v, "i"), Some((0.0, 200.0)));
    assert_eq!(offset(&mut v, "o"), Some((0.0, 0.0)));
    wheel(&mut v, 10.0, 10.0, 0.0, 70.0);
    assert_eq!(offset(&mut v, "o"), Some((0.0, 70.0)));
    assert_eq!(v.scroll_y(), 0.0);
    wheel(&mut v, 10.0, 10.0, 0.0, 500.0);
    assert_eq!(offset(&mut v, "o"), Some((0.0, 200.0)));
    wheel(&mut v, 10.0, 10.0, 0.0, 20.0);
    assert_eq!(v.scroll_y(), 20.0);
    // The outer content is 100 (the inner box) + 200 (red): scrolled to the end it shows red.
    let f = v.render();
    assert_eq!(px(&f, 10, 10), RED);
}

#[test]
fn offsets_survive_a_resize_and_clamp_when_the_content_shrinks() {
    let mut v = view(&page("auto"));
    wheel(&mut v, 10.0, 10.0, 0.0, 120.0);
    assert_eq!(offset(&mut v, "box"), Some((0.0, 120.0)));
    v.resize(cfg(300));
    assert_eq!(offset(&mut v, "box"), Some((0.0, 120.0)));
    let f = v.render();
    assert_eq!(px(&f, 10, 10), BLUE);
    // Shrink the content to 150 px: the maximum is 50.
    let b = handle(&mut v, "b");
    assert!(
        v.mutate(|e| e.set_attribute(b, "style", "height:100px"))
            .unwrap()
    );
    let f = v.render();
    assert_eq!(offset(&mut v, "box"), Some((0.0, 50.0)));
    assert_eq!(px(&f, 10, 10), BLUE);
    // A restyle that leaves the geometry alone keeps the offset.
    let a = handle(&mut v, "a");
    v.mutate(|e| e.set_attribute(a, "style", "background:#f00;height:50px"));
    v.render();
    assert_eq!(offset(&mut v, "box"), Some((0.0, 50.0)));
    // Content that no longer overflows resets it.
    v.mutate(|e| e.set_attribute(b, "style", "height:10px"));
    v.render();
    assert_eq!(offset(&mut v, "box"), Some((0.0, 0.0)));
}

#[test]
fn navigation_drops_the_offsets() {
    let mut v = view(&page("auto"));
    wheel(&mut v, 10.0, 10.0, 0.0, 120.0);
    v.load_html(
        &page("auto"),
        Url::parse("https://example.test/other").unwrap(),
    );
    assert_eq!(offset(&mut v, "box"), Some((0.0, 0.0)));
    let f = v.render();
    assert_eq!(px(&f, 10, 10), RED);
}

const FRAGMENT_PAGE: &str = "<!DOCTYPE html><style>body{margin:0}\
    #go{display:block;height:20px}\
    #box{width:100px;height:100px;overflow:auto}\
    #s1{height:150px}#t{height:20px;background:#ff0}#s2{height:200px}#tail{height:500px}\
    </style><a id=go href=\"#t\">go</a>\
    <div id=box><div id=s1></div><div id=t></div><div id=s2></div></div><div id=tail></div>";

#[test]
fn a_fragment_target_in_a_scroll_container_is_scrolled_to_its_top() {
    // A fresh load with the fragment.
    let mut v = view_at(FRAGMENT_PAGE, "https://example.test/#t");
    assert_eq!(offset(&mut v, "box"), Some((0.0, 150.0)));
    // The page scrolled the container's top (y 20) to the viewport top.
    assert_eq!(v.scroll_y(), 20.0);
    let f = v.render();
    assert_eq!(px(&f, 10, 5), YELLOW);
    // A link click inside the same document does the same.
    let mut v = view(FRAGMENT_PAGE);
    assert_eq!(offset(&mut v, "box"), Some((0.0, 0.0)));
    let (x, y, button, modifiers) = (5.0, 5.0, PointerButton::Primary, Modifiers::default());
    v.send_input(InputEvent::PointerDown {
        x,
        y,
        button,
        modifiers,
    });
    v.send_input(InputEvent::PointerUp {
        x,
        y,
        button,
        modifiers,
    });
    assert_eq!(offset(&mut v, "box"), Some((0.0, 150.0)));
    assert_eq!(v.scroll_y(), 20.0);
    assert_eq!(hit(&v, 10.0, 5.0), "t");
}

#[test]
fn tab_focus_scrolls_through_the_container_with_the_least_movement() {
    let mut v = view(
        "<!DOCTYPE html><style>body{margin:0}\
         #box{width:100px;height:100px;overflow:auto}\
         #s1{height:300px}#l{display:block;height:20px}#s2{height:200px}</style>\
         <div id=box><div id=s1></div><a id=l href=\"#x\">link</a><div id=s2></div></div>\
         <div style=\"height:900px\"></div>",
    );
    press(&mut v, Key::Tab);
    assert_eq!(v.focused_id().as_deref(), Some("l"));
    // Link at content 300..320: aligned to the bottom edge of the 100 px box.
    assert_eq!(offset(&mut v, "box"), Some((0.0, 220.0)));
    assert_eq!(v.scroll_y(), 0.0);
    assert_eq!(hit(&v, 5.0, 90.0), "l");
}

#[test]
fn scroll_keys_act_on_the_container_around_the_focused_element() {
    let mut v = view(
        "<!DOCTYPE html><style>body{margin:0}\
         #box{width:100px;height:100px;overflow:auto}\
         #l{display:block;height:20px}#s{height:400px}</style>\
         <div id=box><a id=l href=\"#x\">link</a><div id=s></div></div>\
         <div style=\"height:900px\"></div>",
    );
    // Without focus the page scrolls.
    press(&mut v, Key::ArrowDown);
    assert_eq!(v.scroll_y(), 40.0);
    press(&mut v, Key::Home);
    assert_eq!(v.scroll_y(), 0.0);
    press(&mut v, Key::Tab);
    assert_eq!(v.focused_id().as_deref(), Some("l"));
    press(&mut v, Key::ArrowDown);
    assert_eq!(offset(&mut v, "box"), Some((0.0, 40.0)));
    assert_eq!(v.scroll_y(), 0.0);
    press(&mut v, Key::PageDown);
    assert_eq!(offset(&mut v, "box"), Some((0.0, 130.0)));
    press(&mut v, Key::Space);
    assert_eq!(offset(&mut v, "box"), Some((0.0, 220.0)));
    press(&mut v, Key::End);
    assert_eq!(offset(&mut v, "box"), Some((0.0, 320.0)));
    assert_eq!(v.scroll_y(), 0.0);
    // At the end the relative keys chain to the page.
    press(&mut v, Key::ArrowDown);
    assert_eq!(v.scroll_y(), 40.0);
    // The other direction still belongs to the container.
    press(&mut v, Key::ArrowUp);
    assert_eq!(v.scroll_y(), 40.0);
    assert_eq!(offset(&mut v, "box"), Some((0.0, 280.0)));
    press(&mut v, Key::Home);
    assert_eq!(offset(&mut v, "box"), Some((0.0, 0.0)));
}

#[test]
fn invalid_wheel_input_is_ignored() {
    let mut v = view(&page("auto"));
    for (x, y, dx, dy) in [
        (f32::NAN, 10.0, 0.0, 10.0),
        (10.0, f32::INFINITY, 0.0, 10.0),
        (10.0, 10.0, f32::NAN, 10.0),
        (10.0, 10.0, 0.0, f32::NEG_INFINITY),
    ] {
        wheel(&mut v, x, y, dx, dy);
    }
    assert_eq!(offset(&mut v, "box"), Some((0.0, 0.0)));
    // A pointer that is not finite counts as outside the viewport and scrolls the page, like
    // any other point outside it; non-finite deltas scroll nothing.
    assert_eq!(v.scroll_y(), 20.0);
    wheel(&mut v, -5.0, 10.0, 0.0, 10.0);
    assert_eq!(v.scroll_y(), 30.0);
}

/// The scroll groups of the view's display list: the container's element index and offset.
fn scroll_groups(v: &mut View) -> Vec<(usize, f32)> {
    let s = v.paint_snapshot().expect("a page");
    s.list
        .items
        .iter()
        .filter_map(|i| match i {
            lode_paint::DisplayItem::PushScroll { scroll } => {
                Some((scroll.node.index(), scroll.offset.y))
            }
            _ => None,
        })
        .collect()
}

/// A box the user scrolls is painted unscrolled, in groups the rasterizer moves (a compositor
/// can move them too): what is shown and hit is the scrolled content all the same (a solid
/// rectangle and a gradient, which the rasterizer places in different ways).
#[test]
fn a_scrollable_box_is_painted_unscrolled_for_the_rasterizer_to_move() {
    let mut v = view(
        "<body style='margin:0'><div id=b style='overflow:auto;height:100px'>\
         <div id=red style='height:100px;background:#f00'></div>\
         <div id=blue style='height:300px;background:linear-gradient(#00f,#00f)'>text</div>\
         </div></body>",
    );
    let b = handle(&mut v, "b").index();
    assert!(scroll_groups(&mut v).iter().all(|&g| g == (b, 0.0)));
    wheel(&mut v, 50.0, 50.0, 0.0, 120.0);
    assert_eq!(offset(&mut v, "b"), Some((0.0, 120.0)));
    let groups = scroll_groups(&mut v);
    assert!(!groups.is_empty());
    assert!(groups.iter().all(|&g| g == (b, 120.0)), "{groups:?}");
    let f = v.render();
    assert_eq!(px(&f, 150, 10), BLUE);
    assert_eq!(px(&f, 150, 150), [255, 255, 255, 255]);
    assert_eq!(hit(&v, 150.0, 10.0), "blue");
    // A compositor's offset is adopted like a wheel's.
    let node = v
        .paint_snapshot()
        .unwrap()
        .list
        .items
        .iter()
        .find_map(|i| match i {
            lode_paint::DisplayItem::PushScroll { scroll } => Some(scroll.node),
            _ => None,
        })
        .unwrap();
    v.scroll_layer_to(node, 0.0, 30.0);
    assert_eq!(offset(&mut v, "b"), Some((0.0, 30.0)));
    let f = v.render();
    assert_eq!(px(&f, 150, 10), RED);
    assert_eq!(px(&f, 150, 80), BLUE);
    assert_eq!(hit(&v, 150.0, 80.0), "blue");
}

/// A box that scrolls only sideways (a carousel) is painted unscrolled too, with its
/// horizontal range: a compositor can move it along that axis.
#[test]
fn a_box_that_scrolls_sideways_is_painted_unscrolled_too() {
    let mut v = view(
        "<body style='margin:0'><div id=b style='overflow-x:auto;overflow-y:hidden;width:200px;\
         height:100px;white-space:nowrap;font-size:0'>\
         <div id=red style='display:inline-block;width:150px;height:100px;background:#f00'></div>\
         <div id=blue style='display:inline-block;width:400px;height:100px;\
         background:linear-gradient(#00f,#00f)'></div></div></body>",
    );
    let layer = |v: &mut View| {
        let s = v.paint_snapshot().expect("a page");
        s.list.items.iter().find_map(|i| match i {
            lode_paint::DisplayItem::PushScroll { scroll } => Some(*scroll),
            _ => None,
        })
    };
    let scroll = layer(&mut v).expect("a scroll group");
    assert_eq!((scroll.max_x, scroll.max_y), (350.0, 0.0));
    wheel(&mut v, 50.0, 50.0, 120.0, 0.0);
    assert_eq!(offset(&mut v, "b"), Some((120.0, 0.0)));
    assert_eq!(layer(&mut v).expect("a scroll group").offset.x, 120.0);
    let f = v.render();
    assert_eq!(px(&f, 10, 50), RED);
    assert_eq!(px(&f, 40, 50), BLUE);
    assert_eq!(hit(&v, 40.0, 50.0), "blue");
    // A compositor's offset is adopted; a non-finite axis stays where it is.
    v.scroll_layer_to(scroll.node, 300.0, f32::NAN);
    assert_eq!(offset(&mut v, "b"), Some((300.0, 0.0)));
    let f = v.render();
    assert_eq!(px(&f, 10, 50), BLUE);
    assert_eq!(hit(&v, 10.0, 50.0), "blue");
}

/// A scrollable box inside another is a scroll group inside the outer one's: each moves what
/// is painted and hit, and the outer one carries the inner one along. With scrollbars shown,
/// the inner box's bar is painted in the outer one's scroll group and moves with it too.
#[test]
fn a_scrollable_box_inside_another_is_a_scroll_group_in_it() {
    let html = "<body style='margin:0'><div id=b style='overflow:auto;height:150px'>\
        <div id=c style='overflow:auto;height:100px'>\
        <div id=red style='height:100px;background:#f00'></div>\
        <div id=blue style='height:200px;background:#00f'></div></div>\
        <div id=yellow style='height:300px;background:#ff0'></div></div>\
        <div style='height:1000px'></div></body>";
    let mut v = view(html);
    let (b, c) = (handle(&mut v, "b").index(), handle(&mut v, "c").index());
    let groups = scroll_groups(&mut v);
    assert!(groups.iter().any(|&(n, _)| n == b), "{groups:?}");
    assert!(groups.iter().any(|&(n, _)| n == c), "{groups:?}");
    // The inner box scrolls under the pointer.
    wheel(&mut v, 50.0, 50.0, 0.0, 100.0);
    assert_eq!(offset(&mut v, "c"), Some((0.0, 100.0)));
    assert_eq!(offset(&mut v, "b"), Some((0.0, 0.0)));
    let f = v.render();
    assert_eq!(px(&f, 50, 50), BLUE);
    assert_eq!(hit(&v, 50.0, 50.0), "blue");
    // Below it the outer box scrolls, and takes it along: it is at y -60..40 now.
    wheel(&mut v, 50.0, 120.0, 0.0, 60.0);
    assert_eq!(offset(&mut v, "b"), Some((0.0, 60.0)));
    let f = v.render();
    assert_eq!(px(&f, 50, 20), BLUE);
    assert_eq!(hit(&v, 50.0, 20.0), "blue");
    assert_eq!(px(&f, 50, 100), YELLOW);
    assert_eq!(hit(&v, 50.0, 100.0), "yellow");
    // The inner box at its end hands the wheel to the outer one.
    wheel(&mut v, 50.0, 20.0, 0.0, 1000.0);
    assert_eq!(offset(&mut v, "c"), Some((0.0, 200.0)));
    wheel(&mut v, 50.0, 20.0, 0.0, 30.0);
    assert_eq!(offset(&mut v, "b"), Some((0.0, 90.0)));
    // With scrollbars, both are scroll groups still.
    let engine = Engine::new(EngineConfig {
        show_scrollbars: true,
        ..EngineConfig::default()
    });
    let mut v = engine.create_view(cfg(200), Box::new(AllowAll));
    // Narrower, so that the three bars are apart.
    let html = html
        .replace("height:150px'", "height:150px;width:170px'")
        .replace("height:100px'>", "height:100px;width:140px'>");
    v.load_html(&html, Url::parse("https://example.test/").unwrap());
    v.drain_events();
    let (b, c) = (handle(&mut v, "b").index(), handle(&mut v, "c").index());
    let groups = scroll_groups(&mut v);
    assert!(groups.iter().any(|&(n, _)| n == b), "{groups:?}");
    assert!(groups.iter().any(|&(n, _)| n == c), "{groups:?}");
    let inner_bar = |v: &View| {
        v.scrollbars()
            .into_iter()
            .find(|bar| bar.owner.map(|o| o.index()) == Some(c))
            .expect("the inner box's bar")
    };
    // The inner box scrolled to its end, then the outer one below it: the inner box's bar
    // goes along, and is shown and painted where the box is (its thumb over the blue).
    wheel(&mut v, 50.0, 50.0, 0.0, 200.0);
    assert_eq!(offset(&mut v, "c"), Some((0.0, 200.0)));
    let before = inner_bar(&v);
    wheel(&mut v, 50.0, 120.0, 0.0, 60.0);
    assert_eq!(offset(&mut v, "b"), Some((0.0, 60.0)));
    let after = inner_bar(&v);
    assert_eq!(after.thumb.y, before.thumb.y - 60.0, "{before:?} {after:?}");
    let groups = scroll_groups(&mut v);
    assert!(
        groups.iter().filter(|&&(n, _)| n == b).count() >= 2,
        "{groups:?}"
    );
    let f = v.render();
    let (tx, ty) = (
        (after.thumb.x + after.thumb.width / 2.0) as u32,
        (after.thumb.y + after.thumb.height / 2.0) as u32,
    );
    assert!(after.thumb.y > 0.0, "{after:?}");
    assert_ne!(px(&f, tx, ty), BLUE, "the thumb at ({tx}, {ty})");
    assert_eq!(px(&f, tx - 20, ty), BLUE);
    // Dragging the thumb there scrolls the inner box back.
    v.send_input(InputEvent::PointerDown {
        x: tx as f32,
        y: ty as f32,
        button: lodestone::PointerButton::Primary,
        modifiers: Modifiers::default(),
    });
    v.send_input(InputEvent::PointerMove {
        x: tx as f32,
        y: ty as f32 - 20.0,
    });
    v.send_input(InputEvent::PointerUp {
        x: tx as f32,
        y: ty as f32 - 20.0,
        button: lodestone::PointerButton::Primary,
        modifiers: Modifiers::default(),
    });
    let (_, y) = offset(&mut v, "c").expect("an offset");
    assert!(y < 200.0, "the drag scrolled the inner box: {y}");
    assert_eq!(offset(&mut v, "b"), Some((0.0, 60.0)));
}

/// A sticky box directly in a scroll container sticks all the way through its scroll: its
/// containing block is the container's scrollable overflow, not its content box. So whether
/// the box is a scroll layer (painted unscrolled) or scrolled by the tree (it holds the focus).
#[test]
fn a_sticky_box_directly_in_a_scroll_container_sticks_through_its_scroll() {
    for focus in [false, true] {
        let mut v = view(
            "<body style='margin:0'><div id=b style='overflow:auto;height:60px'>\
             <div id=head style='position:sticky;top:0;height:20px;background:#f00'></div>\
             <input id=i style='display:block;height:20px;border:0;padding:0'>\
             <div style='height:400px;background:#00f'></div></div></body>",
        );
        if focus {
            press(&mut v, Key::Tab);
            assert_eq!(v.focused_id().as_deref(), Some("i"));
        }
        let b = handle(&mut v, "b").index();
        let layered = scroll_groups(&mut v).iter().any(|&(n, _)| n == b);
        assert_eq!(layered, !focus);
        wheel(&mut v, 50.0, 30.0, 0.0, 200.0);
        assert_eq!(offset(&mut v, "b"), Some((0.0, 200.0)));
        assert_eq!(px(&v.render(), 50, 10), RED, "focus: {focus}");
        assert_eq!(hit(&v, 50.0, 10.0), "head", "focus: {focus}");
        assert_eq!(px(&v.render(), 50, 40), BLUE, "focus: {focus}");
    }
}

/// A sticky header in a box the user scrolls is painted in a sticky group inside the box's
/// scroll group, placed for the box's offset: shown and hit at the top of the box once the
/// box is scrolled past it, and back in flow when scrolled back.
#[test]
fn a_sticky_header_in_a_scrollable_box_moves_with_its_scroll_group() {
    let mut v = view(
        "<body style='margin:0'><div id=b style='overflow:auto;height:100px'>\
         <div id=above style='height:30px;background:#ff0'></div>\
         <div id=head style='position:sticky;top:0;height:20px;background:#f00'></div>\
         <div id=body style='height:400px;background:#00f'></div></div>\
         <div style='height:1000px'></div></body>",
    );
    let b = handle(&mut v, "b").index();
    assert!(scroll_groups(&mut v).iter().any(|&(n, _)| n == b));
    let s = v.paint_snapshot().expect("a page");
    let (mut depth, mut inside) = (0, false);
    for item in &s.list.items {
        match item {
            lode_paint::DisplayItem::PushScroll { .. } => depth += 1,
            lode_paint::DisplayItem::PopScroll => depth -= 1,
            lode_paint::DisplayItem::PushSticky { .. } => inside |= depth > 0,
            _ => {}
        }
    }
    assert!(
        inside,
        "the header is a sticky group in the box's scroll group"
    );
    for (dy, head_at, below) in [(0.0, 30, "above"), (10.0, 20, "above"), (60.0, 0, "body")] {
        let at = offset(&mut v, "b").unwrap().1;
        wheel(&mut v, 50.0, 50.0, 0.0, dy - at);
        assert_eq!(offset(&mut v, "b"), Some((0.0, dy)));
        let f = v.render();
        assert_eq!(px(&f, 50, head_at + 10), RED, "the header at {dy}");
        assert_eq!(hit(&v, 50.0, head_at as f32 + 10.0), "head", "at {dy}");
        let y = if head_at == 0 { 50 } else { head_at - 5 };
        assert_eq!(hit(&v, 50.0, y as f32), below, "at {dy}");
    }
    // Scrolled back up, the header is in flow again.
    wheel(&mut v, 50.0, 50.0, 0.0, -60.0);
    assert_eq!(offset(&mut v, "b"), Some((0.0, 0.0)));
    assert_eq!(px(&v.render(), 50, 40), RED);
    assert_eq!(px(&v.render(), 50, 10), YELLOW);
}

/// Boxes whose content the tree places apart from the paint (a scrollable box the view scrolls,
/// an iframe, the focused field), or that snap or have a `local` background, keep painting
/// scrolled.
#[test]
fn some_boxes_stay_scrolled_by_the_tree() {
    let inner = "<div style='height:300px;background:#00f'></div>";
    for (what, html) in [
        (
            "a scrollable box inside that snaps (the view scrolls it)",
            format!(
                "<div id=b style='overflow:auto;height:100px'>\
                 <div style='overflow:auto;height:50px;scroll-snap-type:y mandatory'>{inner}\
                 </div>{inner}</div>"
            ),
        ),
        (
            "a box inside that keeps the wheel",
            format!(
                "<div id=b style='overflow:auto;height:100px'>\
                 <div style='overflow:auto;overscroll-behavior:contain;height:50px'>x</div>\
                 {inner}</div>"
            ),
        ),
        (
            "an iframe inside",
            format!(
                "<div id=b style='overflow:auto;height:100px'>\
                 <iframe srcdoc='x'></iframe>{inner}</div>"
            ),
        ),
        (
            "scroll snapping",
            format!(
                "<div id=b style='overflow:auto;height:100px;scroll-snap-type:y mandatory'>{inner}</div>"
            ),
        ),
        (
            "a local background",
            format!(
                "<div id=b style='overflow:auto;height:100px;\
                 background:linear-gradient(#fff,#000) local'>{inner}</div>"
            ),
        ),
        (
            "a sticky box inside a transformed box inside",
            format!(
                "<div id=b style='overflow:auto;height:100px'><div style='transform:scale(1)'>\
                 <div style='position:sticky;top:0'>s</div>{inner}</div></div>"
            ),
        ),
        (
            "a sticky box placed sideways in a box that scrolls sideways",
            format!(
                "<div id=b style='overflow:auto;height:100px;width:100px'>\
                 <div style='position:sticky;left:0;width:20px'>s</div>\
                 <div style='width:300px'>{inner}</div></div>"
            ),
        ),
        (
            "a sticky box holding a box that scrolls",
            format!(
                "<div id=b style='overflow:auto;height:100px'><div style='position:sticky;top:0'>\
                 <div style='overflow:auto;height:20px'>{inner}</div></div>{inner}</div>"
            ),
        ),
        (
            "nothing the user can scroll",
            format!("<div id=b style='overflow:hidden;height:100px'>{inner}</div>"),
        ),
    ] {
        let mut v = view(&format!("<body style='margin:0'>{html}</body>"));
        let b = handle(&mut v, "b").index();
        let groups = scroll_groups(&mut v);
        assert!(groups.iter().all(|&(n, _)| n != b), "{what}: {groups:?}");
    }
    // A box inside with nothing to scroll (a code block that fits) is content like any other;
    // once it overflows, it is a scroll group of its own inside this one.
    let mut v = view(&format!(
        "<body style='margin:0'><div id=b style='overflow:auto;height:100px'>\
         <pre id=code style='overflow:auto;margin:0;height:40px'>fits</pre>{inner}</div></body>"
    ));
    let b = handle(&mut v, "b").index();
    assert!(scroll_groups(&mut v).iter().any(|&(n, _)| n == b));
    wheel(&mut v, 50.0, 80.0, 0.0, 60.0);
    assert_eq!(offset(&mut v, "b"), Some((0.0, 60.0)));
    assert_eq!(px(&v.render(), 150, 10), BLUE);
    v.mutate(|e| {
        let code = e.element_by_id("code").unwrap();
        e.set_attribute(code, "style", "overflow:auto;margin:0;height:10px");
    });
    let code = handle(&mut v, "code").index();
    let groups = scroll_groups(&mut v);
    assert!(groups.iter().any(|&(n, _)| n == b), "{groups:?}");
    assert!(groups.iter().any(|&(n, _)| n == code), "{groups:?}");
    // The focused field: its caret is placed by the tree.
    let mut v = view(&format!(
        "<body style='margin:0'><div id=b style='overflow:auto;height:100px'>\
         <input id=i>{inner}</div></body>"
    ));
    let b = handle(&mut v, "b").index();
    assert!(scroll_groups(&mut v).iter().any(|&(n, _)| n == b));
    press(&mut v, Key::Tab);
    assert_eq!(v.focused_id().as_deref(), Some("i"));
    assert!(scroll_groups(&mut v).iter().all(|&(n, _)| n != b));
}

#[test]
fn table_caption_and_last_column_stay_reachable_inside_overflow() {
    let mut v=view("<!doctype html><style>
        body{margin:0}main{width:160px;overflow:auto}table{width:360px;table-layout:fixed;border-spacing:0}
        caption{height:24px}td{padding:0;height:24px}#end{background:blue}
        </style><main id=p><table><caption>Prices</caption><tr><td colspan=2>Item<td id=end>Cost</table></main>");
    assert_ne!(hit(&v, 130., 40.), "end");
    wheel(&mut v, 110., 30., 500., 0.);
    assert!(offset(&mut v, "p").unwrap().0 >= 200.);
    assert_eq!(hit(&v, 130., 40.), "end");
    assert_eq!(px(&v.render(), 130, 40), BLUE);
    assert_ne!(hit(&v, 175., 40.), "end");
}

#[test]
fn overflow_anchor_keeps_visible_content_stable_unless_excluded() {
    // A container that is itself out of the flow or sticky anchors its own content too.
    let ports = [
        "",
        "height:100px;overflow:auto",
        "height:100px;overflow:auto;position:sticky;top:0",
        "height:100px;width:200px;overflow:auto;position:absolute",
    ];
    for port in ports {
        let nested = !port.is_empty();
        for excluded in [false, true] {
            let rule = if excluded {
                "overflow-anchor:none"
            } else {
                "overflow-anchor:auto"
            };
            let mut v = view(&format!(
                "<!doctype html><style>body{{margin:0}} #box{{{port};{rule}}}</style><div id=box><div id=a style='height:150px'></div><div style='height:30px'>anchor</div><div style='height:500px'></div></div>"
            ));
            wheel(&mut v, 10., 10., 0., 130.);
            let get = |v: &mut View| {
                if nested {
                    offset(v, "box").unwrap().1
                } else {
                    v.scroll_y()
                }
            };
            assert_eq!(get(&mut v), 130.);
            let a = handle(&mut v, "a");
            v.mutate(|e| e.set_attribute(a, "style", "height:190px"));
            v.render();
            assert_eq!(
                get(&mut v),
                if excluded { 130. } else { 170. },
                "{port} excluded={excluded}"
            );
        }
    }
}

#[test]
fn horizontal_viewport_chains_and_moves_content_but_not_fixed_boxes() {
    let mut v = view(
        "<!doctype html><style>body{margin:0}main{width:400px;height:80px;background:red}#blue{margin-left:200px;width:200px;height:80px;background:blue}#pin{position:fixed;top:0;left:0;width:10px;height:10px;background:yellow}#inner{width:100px;height:80px;overflow:auto}#inner div{width:150px;height:20px}</style><main><div id=blue></div></main><div id=pin></div><div id=inner><div></div></div>",
    );
    assert_eq!(px(&v.render(), 120, 25), RED);
    wheel(&mut v, 10., 90., 150., 0.);
    assert_eq!(v.scroll_x(), 0.);
    wheel(&mut v, 10., 90., 100., 0.);
    assert_eq!(offset(&mut v, "inner"), Some((50., 0.)));
    assert_eq!(v.scroll_x(), 100.);
    assert_eq!(hit(&v, 120., 25.), "blue");
    assert_eq!(px(&v.render(), 120, 25), BLUE);
    assert_eq!(hit(&v, 5., 5.), "pin");
    assert_eq!(px(&v.render(), 5, 5), YELLOW);
    wheel(&mut v, 110., 20., 900., 0.);
    assert_eq!(v.scroll_x(), 200.);
    wheel(&mut v, 110., 20., -900., 0.);
    assert_eq!(v.scroll_x(), 0.);
}

#[test]
fn viewport_x_snaps_forward_and_back() {
    let mut v = view(
        "<!doctype html><style>html{scroll-snap-type:x mandatory}body{margin:0;width:600px}div{width:200px;height:30px;scroll-snap-align:start}</style><div></div><div style='margin-left:200px'></div>",
    );
    wheel(&mut v, 10., 10., 10., 0.);
    assert_eq!(v.scroll_x(), 200.);
    wheel(&mut v, 10., 10., -10., 0.);
    assert_eq!(v.scroll_x(), 0.);
}

#[test]
fn horizontal_viewport_reveals_fragments_and_keyboard_focus() {
    let html = "<!doctype html><style>body{margin:0;width:500px}html{scroll-padding-right:10px}a{display:block;width:40px;height:20px;margin-left:300px;scroll-margin-right:5px}</style><a id=here href='#'>link</a>";
    let mut v = view(html);
    press(&mut v, Key::ArrowRight);
    assert!(v.scroll_x() > 0.);
    press(&mut v, Key::ArrowLeft);
    assert_eq!(v.scroll_x(), 0.);
    press(&mut v, Key::Tab);
    assert_eq!(v.scroll_x(), 155.);
    let frag = view_at(html, "https://example.test/#here");
    assert_eq!(frag.scroll_x(), 155.);
}

/// A transform counts for how far a box scrolls, also when it changes without a layout.
#[test]
fn what_a_transform_moves_changes_how_far_it_scrolls() {
    let mut v = view(
        "<!doctype html><style>body{margin:0}#box{width:100px;height:100px;overflow:auto}\
         #in{width:50px;height:80px;transform-origin:0 0;transform:scale(3)}\
         #out{position:absolute;top:0;left:150px;width:20px;height:20px;transform:translateY(400px)}\
         </style><div id=box><div id=in></div></div><div id=out></div>",
    );
    let (inner, outer) = (handle(&mut v, "in"), handle(&mut v, "out"));
    let boxed = handle(&mut v, "box");
    assert_eq!(v.set_scroll_offset_of(boxed, 500., 500.), Some((50., 140.)));
    wheel(&mut v, 150., 150., 0., 900.);
    assert_eq!(v.scroll_y(), 220.);
    let layouts = v.debug_counters().relayouts;
    let turn = |v: &mut View, node, style: &str| {
        v.mutate(|d| d.set_attribute(node, "style", style));
        v.pump(std::time::Instant::now());
        v.debug_check_incremental_layout().unwrap();
    };
    turn(&mut v, inner, "transform:scale(1.5)");
    assert_eq!(v.scroll_offset_of(boxed), Some((0., 20.)));
    turn(&mut v, inner, "transform:scale(2)");
    assert_eq!(v.set_scroll_offset_of(boxed, 500., 500.), Some((0., 60.)));
    turn(&mut v, outer, "transform:translateY(300px)");
    assert_eq!(v.scroll_y(), 120.);
    assert_eq!(v.debug_counters().relayouts, layouts);
}

/// Pages take the end for reached when `scrollTop + clientHeight >= scrollHeight`, and those
/// two are whole numbers.
#[test]
fn the_end_of_a_box_is_where_script_expects_it() {
    let run = || {
        let engine = Engine::new(EngineConfig {
            scripting: true,
            ..Default::default()
        });
        let mut v = engine.create_view(cfg(200), Box::new(AllowAll));
        v.load_html(
            "<!DOCTYPE html><style>body{margin:0}div div{height:300.7px;width:200.6px}</style>\
             <div id=s style='height:100.4px;width:90.3px;overflow:auto;scrollbar-width:none'>\
             <div></div></div><div style='height:900.6px'></div><script>\
             const e = document.documentElement;\
             for (const x of [s, e]) { x.scrollTo(0, 1e6); console.log(x.scrollTop, x.clientHeight, x.scrollHeight); }\
             </script>",
            Url::parse("https://example.test/").unwrap(),
        );
        v.pump(std::time::Instant::now());
        let log: Vec<String> = (v.drain_events().into_iter())
            .filter_map(|e| match e {
                lodestone::ViewEvent::Console { message, .. } => Some(message),
                lodestone::ViewEvent::ScriptError { message } => Some(message),
                _ => None,
            })
            .collect();
        assert_eq!(log, ["201 100 301", "801 200 1001"]);
    };
    let thread = std::thread::Builder::new().stack_size(256 << 20);
    thread.spawn(run).unwrap().join().unwrap();
}
