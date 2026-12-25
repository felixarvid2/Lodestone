//! `scrollbar-gutter: auto | stable | stable both-edges` end to end: the gutter is reserved
//! whether or not the content overflows, on scroll containers and the root's viewport, so the
//! content does not move when an overlay scrollbar appears.

use lodestone::{AllowAll, Engine, EngineConfig, Frame, InputEvent, Url, View, ViewConfig};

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
    view_with(html, false)
}

fn px(f: &Frame, x: u32, y: u32) -> [u8; 4] {
    let i = ((y * f.width + x) * 4) as usize;
    [f.rgba[i], f.rgba[i + 1], f.rgba[i + 2], f.rgba[i + 3]]
}

const RED: [u8; 4] = [255, 0, 0, 255];
const WHITE: [u8; 4] = [255, 255, 255, 255];

#[test]
fn a_scroll_container_reserves_its_gutter_with_or_without_overflow() {
    let page = |style: &str, tall: bool| {
        format!(
            "<!DOCTYPE html><style>body{{margin:0}}\
             #s{{width:100px;height:100px;background:#fff;{style}}}\
             #c{{height:10px;background:#f00}}</style>\
             <div id=s><div id=c></div>{}</div>",
            if tall {
                "<div style='height:300px'></div>"
            } else {
                ""
            }
        )
    };
    // `stable`: the content is 92 px wide whether the container scrolls or not.
    for tall in [false, true] {
        let mut v = view(&page("overflow:auto;scrollbar-gutter:stable", tall));
        let f = v.render();
        assert_eq!(px(&f, 50, 5), RED, "{tall}");
        assert_eq!(px(&f, 90, 5), RED, "{tall}");
        assert_eq!(px(&f, 95, 5), WHITE, "reserved gutter {tall}");
    }
    // `auto`: no gutter with overlay scrollbars.
    for tall in [false, true] {
        let mut v = view(&page("overflow:auto;scrollbar-gutter:auto", tall));
        let f = v.render();
        assert_eq!(px(&f, 95, 5), RED, "{tall}");
    }
    // `overflow: hidden` reserves the gutter only for `stable`.
    let f = view(&page("overflow:hidden;scrollbar-gutter:stable", false)).render();
    assert_eq!(px(&f, 95, 5), WHITE);
    let f = view(&page("overflow:hidden;scrollbar-gutter:auto", false)).render();
    assert_eq!(px(&f, 95, 5), RED);
    // `both-edges`: 8 px on each side of the 100 px box.
    let f = view(&page(
        "overflow:auto;scrollbar-gutter:stable both-edges",
        false,
    ))
    .render();
    assert_eq!(px(&f, 4, 5), WHITE);
    assert_eq!(px(&f, 10, 5), RED);
    assert_eq!(px(&f, 95, 5), WHITE);
    // The overlay bar sits in the gutter and does not move the content.
    let mut v = view_with(&page("overflow:auto;scrollbar-gutter:stable", true), true);
    let f = v.render();
    assert_eq!(px(&f, 90, 5), RED, "the content did not move");
    assert_ne!(px(&f, 95, 5), RED, "the bar is in the gutter");
    // The bar is at the right edge of the 100 px padding box, 8 px thick.
    let b = v.scrollbars().into_iter().next().expect("a bar");
    assert_eq!((b.track.x, b.track.width), (92.0, 8.0));
}

#[test]
fn the_root_reserves_the_viewport_gutter() {
    let page = |style: &str, tall: bool| {
        format!(
            "<!DOCTYPE html><style>html{{scrollbar-gutter:{style}}}body{{margin:0}}\
             div{{height:10px;background:#f00}}</style>\
             <div></div>{}",
            if tall {
                "<div style='height:1000px'></div>"
            } else {
                ""
            }
        )
    };
    for tall in [false, true] {
        let f = view(&page("stable", tall)).render();
        assert_eq!(px(&f, 190, 5), RED, "{tall}");
        assert_eq!(px(&f, 195, 5), WHITE, "{tall}");
    }
    let f = view(&page("auto", false)).render();
    assert_eq!(px(&f, 195, 5), RED);
    let f = view(&page("stable both-edges", false)).render();
    assert_eq!(px(&f, 4, 5), WHITE);
    assert_eq!(px(&f, 10, 5), RED);
    assert_eq!(px(&f, 790, 5), RED);
    assert_eq!(px(&f, 196, 5), WHITE);
    // The viewport's overlay bar paints in the right gutter and the content stays put.
    let mut v = view_with(&page("stable", true), true);
    let f = v.render();
    assert_eq!(px(&f, 190, 5), RED, "the content did not move");
    assert_ne!(px(&f, 195, 5), RED, "the bar is in the gutter");
    let b = v.scrollbars().into_iter().next().expect("a bar");
    assert_eq!((b.track.x, b.track.width), (192.0, 8.0));
}

#[test]
fn wheel_scrolling_still_works_with_a_gutter() {
    let mut v = view(
        "<!DOCTYPE html><style>body{margin:0}\
         #s{width:100px;height:100px;overflow:auto;scrollbar-gutter:stable}\
         #c{height:300px;background:#f00}</style>\
         <div id=s><div id=c></div></div>",
    );
    let s = v.mutate(|e| e.element_by_id("s")).flatten().expect("s");
    v.send_input(InputEvent::WheelAt {
        x: 50.0,
        y: 50.0,
        delta_x: 0.0,
        delta_y: 40.0,
    });
    assert_eq!(v.scroll_offset_of(s).unwrap().1, 40.0);
    let f = v.render();
    // Content y 40..100 is red over the 100 px box's content width (0..92).
    assert_eq!(px(&f, 50, 5), RED);
    assert_eq!(px(&f, 95, 5), WHITE);
}

#[test]
fn rtl_reserves_inline_end_or_both_edges() {
    for (gutter, right) in [("stable", RED), ("stable both-edges", WHITE)] {
        let f = view(&format!("<body style='margin:0'><div dir=rtl style='width:100px;height:40px;overflow:auto;scrollbar-gutter:{gutter}'><div style='height:80px;background:red'></div></div>")).render();
        assert_eq!(px(&f, 4, 5), WHITE);
        assert_eq!(px(&f, 10, 5), RED);
        assert_eq!(px(&f, 95, 5), right);
    }
}

#[test]
fn rtl_overlay_tracks_use_reserved_gutters_and_leave_the_corner_free() {
    let mut v = view_with(
        "<body style='margin:0'><div dir=rtl style='height:80px;width:100px;overflow:scroll;scrollbar-gutter:stable'><div style='height:180px;width:180px'></div></div>",
        true,
    );
    v.render();
    let bars = v.scrollbars();
    assert_eq!(bars.len(), 2);
    assert!(
        bars.iter()
            .any(|b| b.track.x == 0.0 && b.track.width == 8.0)
    );
    assert!(
        bars.iter()
            .any(|b| b.track.x == 8.0 && b.track.width == 92.0)
    );
}

#[test]
fn the_page_paints_nothing_in_the_gutter_but_its_canvas() {
    let page = |root: &str| {
        format!(
            "<!DOCTYPE html><style>html{{background:#fff;{root}}}body{{margin:0;height:600px}}\
             div{{height:20px;background:#f00}}#a{{position:absolute;left:100%;width:5px;top:0}}\
             #f{{position:fixed;left:100%;width:5px;top:40px}}#o{{margin:80px -5px 0}}</style>\
             <div id=a></div><div id=f></div><div id=o></div>"
        )
    };
    let mut v = view(&page("scrollbar-gutter:stable;overflow-x:clip"));
    let f = v.render();
    for (y, inside) in [(5, WHITE), (45, WHITE), (85, RED)] {
        assert_eq!(px(&f, 191, y), inside, "{y}");
        assert_eq!(px(&f, 193, y), WHITE, "gutter at {y}");
    }
    // The clip is as tall as the page: scrolled, the fixed box is still cut and the rest shown.
    v.send_input(InputEvent::Wheel { delta_y: 60.0 });
    let f = v.render();
    assert_eq!(px(&f, 191, 25), RED);
    assert_eq!(px(&f, 193, 25), WHITE);
    assert_eq!(px(&f, 193, 45), WHITE);
    let f = view(&page(
        "scrollbar-gutter:stable both-edges;overflow-x:hidden",
    ))
    .render();
    assert_eq!([px(&f, 5, 85), px(&f, 9, 85)], [WHITE, RED]);
    // Without a gutter the edge of the viewport is the edge.
    let f = view(&page("overflow-x:hidden")).render();
    assert_eq!(px(&f, 199, 85), RED);
}
