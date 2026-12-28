//! End to end: `container-type: scroll-state` and `@container scroll-state()` queries
//! (CSS Conditional Rules 5 §5.1, §6.3): `stuck`, `snapped` and `scrollable` update when the
//! page or an inner scroll container scrolls.

use lodestone::{AllowAll, Engine, EngineConfig, Frame, NodeHandle, Url, View, ViewConfig};

const RED: [u8; 4] = [255, 0, 0, 255];
const LIME: [u8; 4] = [0, 255, 0, 255];
const BLUE: [u8; 4] = [0, 0, 255, 255];

fn px(f: &Frame, x: u32, y: u32) -> [u8; 4] {
    let i = ((y * f.width + x) * 4) as usize;
    [f.rgba[i], f.rgba[i + 1], f.rgba[i + 2], f.rgba[i + 3]]
}

fn view(html: &str) -> View {
    let engine = Engine::new(EngineConfig::default());
    let mut v = engine.create_view(
        ViewConfig {
            width: 200,
            height: 200,
            scale_factor: 1.0,
        },
        Box::new(AllowAll),
    );
    v.load_html(html, Url::parse("https://example.test/").unwrap());
    v.drain_events();
    v
}

fn handle(v: &mut View, id: &str) -> NodeHandle {
    v.mutate(|e| e.element_by_id(id)).flatten().expect(id)
}

#[test]
fn stuck_query_tracks_sticky_position_in_the_viewport() {
    let html = "<!DOCTYPE html><style>body{margin:0;background:#fff}\
        #before{height:100px}#box{container-type:scroll-state;position:sticky;top:0;height:40px}\
        #marker{height:20px;background:red}#after{height:1000px}\
        @container scroll-state(stuck: top){#marker{background:lime}}\
        @container scroll-state(stuck: none){#marker{background:blue}}\
        </style><div id=before></div><div id=box><div id=marker></div></div>\
        <div id=after style='background:#fff'></div>";
    let mut v = view(html);
    let f = v.render();
    assert_eq!(px(&f, 5, 105), BLUE, "not stuck before scrolling");
    v.scroll_page_to(150.0);
    let f = v.render();
    assert_eq!(px(&f, 5, 5), LIME, "stuck to the top after scrolling");
    v.scroll_page_to(0.0);
    let f = v.render();
    assert_eq!(px(&f, 5, 105), BLUE, "unstuck back at the top");
}

#[test]
fn scrollable_query_tracks_inner_scroll_container_directions() {
    let html = "<!DOCTYPE html><style>body{margin:0;background:#fff}\
        #scroller{container-type:scroll-state;overflow-y:auto;width:200px;height:100px}\
        #bar{position:sticky;top:0;height:20px;background:#fff}\
        #top,#bottom{display:inline-block;width:40px;height:20px;background:red}\
        #filler{height:300px}\
        @container scroll-state(scrollable: top){#top{background:lime}}\
        @container scroll-state(scrollable: bottom){#bottom{background:lime}}\
        </style><div id=scroller><div id=bar><div id=top></div><div id=bottom></div></div>\
        <div id=filler></div></div>";
    let mut v = view(html);
    let scroller = handle(&mut v, "scroller");
    let f = v.render();
    assert_eq!(px(&f, 5, 10), RED, "cannot scroll up at the start");
    assert_eq!(px(&f, 50, 10), LIME, "can scroll down at the start");
    assert_eq!(
        v.set_scroll_offset_of(scroller, 0.0, 50.0),
        Some((0.0, 50.0))
    );
    let f = v.render();
    assert_eq!(px(&f, 5, 10), LIME, "can scroll up in the middle");
    assert_eq!(px(&f, 50, 10), LIME, "can scroll down in the middle");
    v.set_scroll_offset_of(scroller, 0.0, 1e6);
    let f = v.render();
    assert_eq!(px(&f, 5, 10), LIME, "can scroll up at the end");
    // At the end there is no scrollable overflow past the bottom edge; the bottom marker is
    // scrolled out, so scroll back to the start and check again.
    v.set_scroll_offset_of(scroller, 0.0, 0.0);
    let f = v.render();
    assert_eq!(px(&f, 50, 10), LIME, "can scroll down at the start again");
}

#[test]
fn hidden_overflow_is_not_scrollable() {
    let html = "<!DOCTYPE html><style>body{margin:0;background:#fff}\
        #scroller{container-type:scroll-state;overflow:hidden;width:200px;height:100px}\
        #marker{height:20px;background:red}#filler{height:300px}\
        @container scroll-state(scrollable){#marker{background:lime}}\
        </style><div id=scroller><div id=marker></div><div id=filler></div></div>";
    let mut v = view(html);
    let f = v.render();
    assert_eq!(px(&f, 5, 10), RED, "overflow:hidden is not user-scrollable");
}

#[test]
fn snapped_query_tracks_the_scroll_snap_position() {
    let html = "<!DOCTYPE html><style>html{scroll-snap-type:y mandatory}\
        body{margin:0;background:#fff}\
        #before{height:100px}#target{container-type:scroll-state;scroll-snap-align:start;height:50px}\
        #marker{height:20px;background:red}#after{height:1000px}\
        @container scroll-state(snapped: y){#marker{background:lime}}\
        @container scroll-state(snapped: none){#marker{background:blue}}\
        </style><div id=before></div>\
        <div id=target><div id=marker></div></div><div id=after></div>";
    let mut v = view(html);
    let f = v.render();
    assert_eq!(px(&f, 5, 105), BLUE, "not at the target's snap position");
    v.scroll_page_to(100.0);
    let f = v.render();
    assert_eq!(px(&f, 5, 5), LIME, "at the target's snap position");
}

#[test]
fn scrolled_query_tracks_relative_viewport_scroll() {
    let html = "<!DOCTYPE html><style>html{container-type:scroll-state}\
        body{margin:0;height:1000px;background:#fff}\
        #marker{position:fixed;top:0;left:0;width:20px;height:20px;background:red}\
        @container scroll-state(scrolled: none){#marker{background:blue}}\
        @container scroll-state(scrolled: bottom){#marker{background:lime}}\
        @container scroll-state(scrolled: top){#marker{background:#0ff}}\
        @container scroll-state(scrolled: y){#marker{outline:1px solid #0ff}}\
        </style><div id=marker></div>";
    let mut v = view(html);
    let f = v.render();
    assert_eq!(px(&f, 5, 5), BLUE, "no relative scroll yet");
    v.send_input(lodestone::InputEvent::Wheel { delta_y: 100.0 });
    let f = v.render();
    assert_eq!(px(&f, 5, 5), LIME, "a wheel down scrolls downwards");
    v.send_input(lodestone::InputEvent::Wheel { delta_y: -50.0 });
    let f = v.render();
    assert_eq!(
        px(&f, 5, 5),
        [0, 255, 255, 255],
        "a wheel up scrolls upwards"
    );
    v.scroll_page_to(0.0);
    let f = v.render();
    assert_eq!(
        px(&f, 5, 5),
        [0, 255, 255, 255],
        "compositor scrolling is a relative scroll"
    );
}

#[test]
fn scrolled_query_tracks_inner_relative_scrolls_and_ignores_absolute_ones() {
    let html = "<!DOCTYPE html><style>body{margin:0;background:#fff}\
        #scroller{container-type:scroll-state;overflow-y:auto;width:200px;height:100px}\
        #marker{position:sticky;top:0;height:20px;background:red}\
        #filler{height:400px}\
        @container scroll-state(scrolled: none){#marker{background:blue}}\
        @container scroll-state(scrolled: bottom){#marker{background:lime}}\
        @container scroll-state(scrolled: top){#marker{background:#0ff}}\
        </style><div id=scroller><div id=marker></div><div id=filler></div></div>";
    let mut v = view(html);
    let scroller = handle(&mut v, "scroller");
    let f = v.render();
    assert_eq!(px(&f, 5, 10), BLUE, "not scrolled yet");
    // An absolute programmatic scroll does not change scrolled.
    v.set_scroll_offset_of(scroller, 0.0, 50.0);
    let f = v.render();
    assert_eq!(px(&f, 5, 10), BLUE, "absolute scroll keeps scrolled: none");
    // A wheel is a relative scroll and records its direction.
    v.send_input(lodestone::InputEvent::WheelAt {
        x: 5.0,
        y: 10.0,
        delta_x: 0.0,
        delta_y: 50.0,
    });
    let f = v.render();
    assert_eq!(px(&f, 5, 10), LIME, "wheel down records scrolled: bottom");
    v.send_input(lodestone::InputEvent::WheelAt {
        x: 5.0,
        y: 10.0,
        delta_x: 0.0,
        delta_y: -50.0,
    });
    let f = v.render();
    assert_eq!(
        px(&f, 5, 10),
        [0, 255, 255, 255],
        "wheel up records scrolled: top"
    );
}

#[test]
fn scrolled_query_matches_nothing_when_the_container_does_not_scroll() {
    let html = "<!DOCTYPE html><style>body{margin:0;background:#fff}\
        #box{container-type:scroll-state;width:100px;height:100px}\
        #marker{width:20px;height:20px;background:red}\
        @container scroll-state(scrolled: none){#marker{background:lime}}\
        </style><div id=box><div id=marker></div></div>";
    let mut v = view(html);
    let f = v.render();
    assert_eq!(px(&f, 5, 10), RED, "not a scroll container");
}
