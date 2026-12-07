//! End to end: `position: fixed` boxes stay in the viewport at any scroll offset (CSS Positioned
//! Layout 3 §3.4): painting, hit testing, links, stacking, transformed ancestors, page zoom and
//! nested documents.

use lodestone::{AllowAll, Engine, EngineConfig, Frame, InputEvent, Url, View, ViewConfig};

const WHITE: [u8; 4] = [255, 255, 255, 255];
const RED: [u8; 4] = [255, 0, 0, 255];
const GREEN: [u8; 4] = [0, 128, 0, 255];
const BLUE: [u8; 4] = [0, 0, 255, 255];

fn view_scaled(html: &str, w: u32, h: u32, scale: f32) -> View {
    let engine = Engine::new(EngineConfig::default());
    let mut view = engine.create_view(
        ViewConfig {
            width: w,
            height: h,
            scale_factor: scale,
        },
        Box::new(AllowAll),
    );
    view.load_html(html, Url::parse("https://example.test/").unwrap());
    view.drain_events();
    view
}

fn view(html: &str) -> View {
    view_scaled(html, 100, 100, 1.0)
}

fn px(f: &Frame, x: u32, y: u32) -> [u8; 4] {
    let i = ((y * f.width + x) * 4) as usize;
    [f.rgba[i], f.rgba[i + 1], f.rgba[i + 2], f.rgba[i + 3]]
}

fn scroll_to(v: &mut View, y: f32) {
    let d = y - v.scroll_y();
    v.send_input(InputEvent::Wheel { delta_y: d });
    assert_eq!(v.scroll_y(), y, "scroll position reached");
}

fn id(v: &View, x: f32, y: f32) -> String {
    let r = v.hit_test(x, y).expect("a hit");
    r.id.unwrap_or(r.tag)
}

/// A 1000 px red page with a 20 px blue fixed header over its top-left 60 px.
const HEADER: &str = "<!DOCTYPE html><style>body{margin:0}\
    #c{height:1000px;background:red}\
    #h{position:fixed;top:0;left:0;width:60px;height:20px;background:blue}</style>\
    <div id=c></div><div id=h></div>";

#[test]
fn a_fixed_header_stays_in_the_viewport_at_every_scroll_offset() {
    let mut v = view(HEADER);
    for s in [0.0, 1.0, 250.0, 500.0, 900.0] {
        scroll_to(&mut v, s);
        let f = v.render();
        assert_eq!(px(&f, 5, 5), BLUE, "scroll {s}");
        assert_eq!(px(&f, 55, 19), BLUE, "scroll {s}");
        assert_eq!(px(&f, 5, 21), RED, "scroll {s}");
        assert_eq!(px(&f, 65, 5), RED, "scroll {s}");
    }
}

#[test]
fn a_click_on_the_fixed_header_hits_it_at_a_scrolled_position() {
    let mut v = view(HEADER);
    assert_eq!(id(&v, 5.0, 5.0), "h");
    for s in [10.0, 500.0, 900.0] {
        scroll_to(&mut v, s);
        assert_eq!(id(&v, 5.0, 5.0), "h", "scroll {s}");
        assert_eq!(id(&v, 59.0, 19.0), "h", "scroll {s}");
        // Beside and below it the page is hit.
        assert_eq!(id(&v, 65.0, 5.0), "c", "scroll {s}");
        assert_eq!(id(&v, 5.0, 21.0), "c", "scroll {s}");
    }
    // The local point is in the header's own box.
    scroll_to(&mut v, 500.0);
    let r = v.hit_test(7.0, 9.0).expect("a hit");
    assert_eq!((r.x, r.y), (7.0, 9.0));
}

#[test]
fn the_fixed_box_does_not_extend_the_scrollable_height() {
    let html = "<!DOCTYPE html><style>body{margin:0}#c{height:300px}\
        #f{position:fixed;top:2000px;left:0;width:10px;height:50px;background:blue}</style>\
        <div id=c></div><div id=f></div>";
    let v = view(html);
    assert_eq!(v.document_height(), 300.0);
}

#[test]
fn a_link_in_a_fixed_box_is_under_the_pointer_when_scrolled() {
    let html = "<!DOCTYPE html><style>body{margin:0}#c{height:1000px}\
        #n{position:fixed;top:0;left:0;width:80px;height:30px;background:blue}\
        #n a{display:block;height:30px}</style>\
        <div id=c></div><div id=n><a href=\"/target\" id=l>go</a></div>";
    let mut v = view(html);
    scroll_to(&mut v, 400.0);
    let r = v.hit_test(10.0, 10.0).expect("a hit");
    assert_eq!(r.id.as_deref(), Some("l"));
    assert_eq!(
        r.link.as_ref().map(ToString::to_string).as_deref(),
        Some("https://example.test/target")
    );
    // Away from it there is no link.
    assert!(v.hit_test(90.0, 90.0).expect("a hit").link.is_none());
}

#[test]
fn a_fixed_box_with_a_z_index_is_above_scrolled_content_and_below_a_higher_one() {
    let html = "<!DOCTYPE html><style>body{margin:0}\
        #c{height:1000px;background:red}\
        #p{position:absolute;top:490px;left:0;width:100px;height:40px;background:green;z-index:5}\
        #h{position:fixed;top:0;left:0;width:60px;height:60px;background:blue;z-index:10}\
        #q{position:absolute;top:530px;left:0;width:100px;height:40px;background:green;z-index:20}\
        </style><div id=c></div><div id=p></div><div id=h></div><div id=q></div>";
    let mut v = view(html);
    // At 480 the green strip #p is at viewport 10..50: the fixed box (z 10) is over it.
    scroll_to(&mut v, 480.0);
    let f = v.render();
    assert_eq!(px(&f, 30, 30), BLUE);
    assert_eq!(px(&f, 80, 30), GREEN);
    assert_eq!(id(&v, 30.0, 30.0), "h");
    assert_eq!(id(&v, 80.0, 30.0), "p");
    // At 520 the strip #q (z 20) is at viewport 10..50 and covers the fixed box.
    scroll_to(&mut v, 520.0);
    let f = v.render();
    assert_eq!(px(&f, 30, 30), GREEN);
    assert_eq!(id(&v, 30.0, 30.0), "q");
    assert_eq!(px(&f, 30, 55), BLUE);
    assert_eq!(id(&v, 30.0, 55.0), "h");
}

#[test]
fn a_fixed_box_in_a_transformed_ancestor_scrolls_with_it() {
    let html = "<!DOCTYPE html><style>body{margin:0}#c{height:1000px;background:red}\
        #t{position:absolute;top:0;left:0;width:100px;height:30px;transform:translateX(10px)}\
        #h{position:fixed;top:0;left:0;width:40px;height:20px;background:blue}</style>\
        <div id=c></div><div id=t><div id=h></div></div>";
    let mut v = view(html);
    // Unscrolled it is at the top, moved by the transform.
    let f = v.render();
    assert_eq!(px(&f, 5, 5), RED);
    assert_eq!(px(&f, 15, 5), BLUE);
    assert_eq!(id(&v, 15.0, 5.0), "h");
    // Scrolled, it has gone with the page.
    scroll_to(&mut v, 300.0);
    let f = v.render();
    assert_eq!(px(&f, 15, 5), RED);
    assert_eq!(id(&v, 15.0, 5.0), "c");
}

#[test]
fn a_fixed_box_in_a_filtered_ancestor_scrolls_with_it() {
    // A `filter` ancestor is the containing block of fixed descendants (Filter Effects 1 §2).
    let html = "<!DOCTYPE html><style>body{margin:0}#c{height:1000px;background:red}\
        #t{position:absolute;top:0;left:0;width:100px;height:30px;filter:opacity(1)}\
        #h{position:fixed;top:0;left:0;width:40px;height:20px;background:blue}</style>\
        <div id=c></div><div id=t><div id=h></div></div>";
    let mut v = view(html);
    assert_eq!(px(&v.render(), 5, 5), BLUE);
    scroll_to(&mut v, 300.0);
    assert_eq!(px(&v.render(), 5, 5), RED);
    assert_eq!(id(&v, 5.0, 5.0), "c");
}

#[test]
fn overflow_ancestors_do_not_clip_a_fixed_box() {
    let html = "<!DOCTYPE html><style>body{margin:0}#c{height:1000px;background:red}\
        #o{position:relative;overflow:hidden;width:50px;height:10px}\
        #h{position:fixed;top:30px;left:20px;width:60px;height:20px;background:blue}</style>\
        <div id=c></div><div id=o><div id=h></div></div>";
    let mut v = view(html);
    for s in [0.0, 400.0] {
        scroll_to(&mut v, s);
        let f = v.render();
        assert_eq!(px(&f, 30, 40), BLUE, "scroll {s}");
        assert_eq!(
            px(&f, 75, 40),
            BLUE,
            "scroll {s}: past the clip's right edge"
        );
        assert_eq!(id(&v, 75.0, 40.0), "h", "scroll {s}");
    }
}

#[test]
fn a_fixed_box_inside_a_fixed_box_is_not_moved_twice() {
    let html = "<!DOCTYPE html><style>body{margin:0}#c{height:1000px;background:red}\
        #a{position:fixed;top:0;left:0;width:80px;height:50px;background:blue}\
        #b{position:fixed;top:60px;left:0;width:30px;height:30px;background:green}</style>\
        <div id=c></div><div id=a><div id=b></div></div>";
    let mut v = view(html);
    for s in [0.0, 200.0, 700.0] {
        scroll_to(&mut v, s);
        let f = v.render();
        assert_eq!(px(&f, 70, 20), BLUE, "scroll {s}");
        assert_eq!(px(&f, 10, 70), GREEN, "scroll {s}");
        assert_eq!(px(&f, 50, 70), RED, "scroll {s}");
    }
}

#[test]
fn a_faded_root_keeps_the_fixed_box_in_the_viewport() {
    // The fixed box is painted inside the root's opacity layer, which is allocated for the
    // document region of the viewport: it must not cut the box off.
    let html = "<!DOCTYPE html><style>html{opacity:0.5}body{margin:0}#c{height:1000px}\
        #h{position:fixed;top:40px;left:0;width:60px;height:20px;background:blue}</style>\
        <div id=c></div><div id=h></div>";
    let mut v = view(html);
    for s in [0.0, 600.0] {
        scroll_to(&mut v, s);
        let f = v.render();
        let p = px(&f, 30, 50);
        assert!(
            p[2] == 255 && (120..136).contains(&p[0]),
            "half blue at {s}: {p:?}"
        );
        assert_eq!(px(&f, 30, 80), WHITE, "scroll {s}");
    }
}

#[test]
fn text_in_a_fixed_box_is_drawn_and_hit_when_scrolled() {
    let html = "<!DOCTYPE html><style>body{margin:0}#c{height:1000px}\
        #h{position:fixed;top:0;left:0;width:100px;height:30px;font:20px sans-serif;color:black}\
        </style><div id=c></div><p id=h style=\"margin:0\"><span id=s>HHHH</span></p>";
    let mut v = view(html);
    let top = v.render();
    scroll_to(&mut v, 500.0);
    let scrolled = v.render();
    assert_eq!(top, scrolled, "the same pixels at scroll 0 and 500");
    assert!(
        (0..30).any(|y| (0..60).any(|x| px(&scrolled, x, y) != WHITE)),
        "text is visible"
    );
    let found = (0..30).find_map(|y| (0..60).find(|&x| px(&scrolled, x, y) == [0, 0, 0, 255]));
    assert!(found.is_some());
    assert_eq!(id(&v, 3.0, 10.0), "s");
}

#[test]
fn a_fixed_box_follows_the_device_scale_and_the_page_zoom() {
    // 40x20 CSS px: 80x40 device px at a scale of 2 (by device scale or by page zoom).
    let html = HEADER.replace("width:60px", "width:40px");
    let mut by_scale = view_scaled(&html, 100, 100, 2.0);
    let mut by_zoom = view(&html);
    by_zoom.set_zoom(2.0);
    for v in [&mut by_scale, &mut by_zoom] {
        for s in [0.0, 300.0] {
            scroll_to(v, s);
            let f = v.render();
            assert_eq!((f.width, f.height), (100, 100));
            assert_eq!(px(&f, 5, 5), BLUE, "scroll {s}");
            assert_eq!(px(&f, 75, 35), BLUE, "scroll {s}");
            assert_eq!(px(&f, 85, 10), RED, "scroll {s}");
            assert_eq!(px(&f, 10, 45), RED, "scroll {s}");
            // Pointer coordinates are in CSS px: the header is 40x20 of them.
            assert_eq!(id(v, 35.0, 15.0), "h", "scroll {s}");
            assert_eq!(id(v, 35.0, 25.0), "c", "scroll {s}");
        }
    }
}

#[test]
fn a_fixed_box_in_an_iframe_scrolls_with_the_frame_document() {
    // Documented deviation: a nested document is painted as one page, so its fixed boxes move
    // with it instead of staying in the frame's viewport. The outer page's own fixed boxes
    // stay where they are.
    let doc = "<body style='margin:0'><div style='height:400px;background:white'></div>\
        <div style='position:fixed;top:0;left:0;width:30px;height:20px;background:blue'></div>";
    let html = format!(
        "<!DOCTYPE html><style>body{{margin:0}}\
         #o{{position:fixed;top:120px;left:0;width:30px;height:20px;background:green}}</style>\
         <iframe style='border:0;width:100px;height:100px;display:block' srcdoc=\"{doc}\"></iframe>\
         <div style='height:1000px'></div><div id=o></div>"
    );
    let mut v = view_scaled(&html, 200, 200, 1.0);
    assert_eq!(px(&v.render(), 5, 5), BLUE);
    v.send_input(InputEvent::WheelAt {
        x: 10.0,
        y: 10.0,
        delta_x: 0.0,
        delta_y: 100.0,
    });
    assert_eq!(v.scroll_y(), 0.0, "the frame took the wheel");
    assert_eq!(px(&v.render(), 5, 5), WHITE, "scrolled out with the frame");
    scroll_to(&mut v, 300.0);
    let f = v.render();
    assert_eq!(px(&f, 5, 125), GREEN, "the page's own fixed box stays");
}
