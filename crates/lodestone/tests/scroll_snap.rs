//! `scroll-snap-type`, `scroll-snap-align` and `scroll-snap-stop` end to end (CSS Scroll
//! Snap 1): wheel, key and fragment scrolling settle on snap positions, with `scroll-padding`
//! and `scroll-margin` applied.

use lodestone::{
    AllowAll, Engine, EngineConfig, InputEvent, Key, Modifiers, NodeHandle, Url, View, ViewConfig,
};

fn view_at(html: &str, url: &str) -> View {
    let engine = Engine::new(EngineConfig::default());
    let config = ViewConfig {
        width: 200,
        height: 200,
        scale_factor: 1.0,
    };
    let mut v = engine.create_view(config, Box::new(AllowAll));
    v.load_html(html, Url::parse(url).unwrap());
    v.drain_events();
    v
}

fn view(html: &str) -> View {
    view_at(html, "https://example.test/")
}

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

fn wheel_y(v: &mut View, dy: f32) {
    v.send_input(InputEvent::Wheel { delta_y: dy });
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

/// Six 60 px blocks, each a vertical snap target, and a 600 px tail: snap positions at
/// 0, 60, ..., 300 in a 200 px viewport.
const PAGE_BLOCKS: &str = "<!DOCTYPE html><style>body{margin:0}\
    html{scroll-snap-type:y %1}\
    .s{height:60px;scroll-snap-align:start}\
    </style>\
    <div class=s id=a></div><div class=s id=b></div><div class=s id=c></div>\
    <div class=s id=d></div><div class=s id=e></div><div class=s id=f></div>\
    <div style=\"height:600px\"></div>";

#[test]
fn mandatory_page_snaps_after_wheel_and_arrow_keys() {
    let mut v = view(&PAGE_BLOCKS.replace("%1", "mandatory"));
    // 40 px would stop between a (0) and b (60): the nearest is 60.
    wheel_y(&mut v, 40.0);
    assert_eq!(v.scroll_y(), 60.0);
    wheel_y(&mut v, 40.0);
    assert_eq!(v.scroll_y(), 120.0);

    let mut v = view(&PAGE_BLOCKS.replace("%1", "mandatory"));
    press(&mut v, Key::ArrowDown);
    assert_eq!(v.scroll_y(), 60.0);
    press(&mut v, Key::ArrowDown);
    assert_eq!(v.scroll_y(), 120.0);
}

#[test]
fn a_wheel_step_shorter_than_half_the_gap_moves_on_to_the_next_position() {
    let blocks = PAGE_BLOCKS
        .replace("%1", "mandatory")
        .replace("height:60px", "height:100px");
    let mut v = view(&blocks);
    // 40 px is nearer to a (0) than to b (100), but the wheel goes down: b.
    wheel_y(&mut v, 40.0);
    assert_eq!(v.scroll_y(), 100.0);
    wheel_y(&mut v, 40.0);
    assert_eq!(v.scroll_y(), 200.0);
    // And back up.
    wheel_y(&mut v, -40.0);
    assert_eq!(v.scroll_y(), 100.0);
    // A box too.
    let mut v = view(
        &CONTAINER
            .replace("%1", "")
            .replace("height:60px", "height:100px"),
    );
    wheel(&mut v, 10.0, 10.0, 0.0, 30.0);
    assert_eq!(offset(&mut v, "box"), Some((0.0, 80.0)));
}

#[test]
fn proximity_page_snaps_only_within_the_threshold() {
    let html = "<!DOCTYPE html><style>body{margin:0}\
        html{scroll-snap-type:y proximity}\
        .s{height:400px;scroll-snap-align:start}\
        </style>\
        <div class=s id=a></div><div class=s id=b></div><div class=s id=c></div>\
        <div style=\"height:600px\"></div>";
    let mut v = view(html);
    // 150 px is more than half the 200 px snapport from 0 and 400: no snap.
    wheel_y(&mut v, 150.0);
    assert_eq!(v.scroll_y(), 150.0);
    wheel_y(&mut v, 30.0);
    assert_eq!(v.scroll_y(), 180.0);
    // 360 px is 40 px from 400, inside the 100 px threshold: it snaps.
    wheel_y(&mut v, 180.0);
    assert_eq!(v.scroll_y(), 400.0);
}

#[test]
fn snap_padding_and_margin_move_the_snap_positions() {
    // Targets at 0, 400 and 600; `b` has a 30 px scroll-margin-top, so its snap area starts
    // at 370. The 50 px scroll-padding-top moves the snapport start to 50: b snaps at 320.
    let html = "<!DOCTYPE html><style>body{margin:0}\
        html{scroll-snap-type:y mandatory;scroll-padding-top:50px}\
        .s{height:200px;scroll-snap-align:start}\
        </style>\
        <div class=s id=a></div>\
        <div class=s id=b style=\"scroll-margin-top:30px\"></div>\
        <div class=s id=c></div><div style=\"height:600px\"></div>";
    let mut v = view(html);
    // a at 0, b at 200 (snap area starts at 170 -> snap position 120), c at 400
    // (snap position 350).
    wheel_y(&mut v, 100.0);
    assert_eq!(v.scroll_y(), 120.0);
    wheel_y(&mut v, 200.0);
    assert_eq!(v.scroll_y(), 350.0);
}

#[test]
fn fragment_navigation_snaps_to_the_nearest_snap_position() {
    // `t` is at 400 and 400 px tall, aligned `center`: its snap position is
    // 400 + 200 - 100 = 500. The fragment aligns its top (400) first, then snaps to 500.
    let html = "<!DOCTYPE html><style>body{margin:0}\
        html{scroll-snap-type:y mandatory}\
        .s{height:400px}\
        </style>\
        <div class=s id=a style=\"scroll-snap-align:start\"></div>\
        <div class=s id=t style=\"scroll-snap-align:center\"></div>\
        <div style=\"height:600px\"></div>";
    let v = view_at(html, "https://example.test/#t");
    assert_eq!(v.scroll_y(), 500.0);
    // With 50 px scroll-padding-top: the fragment aligns the target to 350, and the
    // centred snap position is 600 - (50 + 75) = 475.
    let html = html.replace(
        "scroll-snap-type:y mandatory",
        "scroll-snap-type:y mandatory;scroll-padding-top:50px",
    );
    let v = view_at(&html, "https://example.test/#t");
    assert_eq!(v.scroll_y(), 475.0);
}

const CONTAINER: &str = "<!DOCTYPE html><style>body{margin:0}\
    #box{width:100px;height:100px;overflow:auto;scroll-snap-type:y mandatory;%1}\
    .i{height:60px;scroll-snap-align:start}\
    #b{scroll-margin-top:20px}\
    </style>\
    <div id=box><div class=i id=a></div><div class=i id=b></div>\
    <div class=i id=c></div><div class=i id=d></div></div>\
    <div style=\"height:500px\"></div>";

#[test]
fn a_container_snaps_after_wheel_with_padding_and_margin() {
    let mut v = view(&CONTAINER.replace("%1", ""));
    // Items at 0, 60, 120, 180 (clamped to the 140 px maximum): 45 is nearest to 60.
    // b has a 20 px scroll-margin-top, so its snap area starts at 40.
    wheel(&mut v, 10.0, 10.0, 0.0, 45.0);
    assert_eq!(offset(&mut v, "box"), Some((0.0, 40.0)));
    assert_eq!(v.scroll_y(), 0.0);

    // scroll-padding-top 10 moves the snapport start to 10; b's 20 px scroll-margin moves
    // its snap area start from 60 to 40: its snap position is 30.
    let mut v = view(&CONTAINER.replace("%1", "scroll-padding-top:10px"));
    wheel(&mut v, 10.0, 10.0, 0.0, 25.0);
    assert_eq!(offset(&mut v, "box"), Some((0.0, 30.0)));
}

#[test]
fn a_container_snaps_horizontally() {
    let html = "<!DOCTYPE html><style>body{margin:0}\
        #box{width:100px;height:100px;overflow:auto;scroll-snap-type:x mandatory;white-space:nowrap}\
        .i{display:inline-block;width:120px;height:20px;scroll-snap-align:start}\
        </style>\
        <div id=box><div class=i></div><div class=i></div><div class=i></div></div>\
        <div style=\"height:500px\"></div>";
    let mut v = view(html);
    wheel(&mut v, 10.0, 10.0, 100.0, 0.0);
    assert_eq!(offset(&mut v, "box"), Some((120.0, 0.0)));
}

#[test]
fn a_container_snaps_after_keyboard_scroll() {
    let html = "<!DOCTYPE html><style>body{margin:0}\
        #box{width:100px;height:100px;overflow:auto;scroll-snap-type:y mandatory}\
        #l{display:block;height:20px}\
        #s2{height:300px;scroll-snap-align:start}\
        </style>\
        <div id=box><div style=\"height:40px\"></div><a id=l href=\"#x\">link</a>\
        <div id=s2></div></div><div style=\"height:500px\"></div>";
    let mut v = view(html);
    press(&mut v, Key::Tab);
    assert_eq!(v.focused_id().as_deref(), Some("l"));
    assert_eq!(offset(&mut v, "box"), Some((0.0, 0.0)));
    // ArrowDown scrolls 40 px; the snap target at 60 is nearer than 0.
    press(&mut v, Key::ArrowDown);
    assert_eq!(offset(&mut v, "box"), Some((0.0, 60.0)));
}

#[test]
fn fragment_navigation_snaps_inside_a_container() {
    let html = "<!DOCTYPE html><style>body{margin:0}\
        #box{width:100px;height:100px;overflow:auto;scroll-snap-type:y mandatory}\
        #s1{height:150px}#t{height:20px;scroll-snap-align:center}#s2{height:200px}\
        </style>\
        <div id=box><div id=s1></div><div id=t></div><div id=s2></div></div>\
        <div style=\"height:500px\"></div>";
    let mut v = view_at(html, "https://example.test/#t");
    // The fragment aligns t's top (150) to the container's top, then snaps to t's centred
    // snap position: 150 + 10 - 50 = 110. The target is then 40 px down, so the page
    // scrolls 40 to keep it at its own top.
    assert_eq!(offset(&mut v, "box"), Some((0.0, 110.0)));
    assert_eq!(v.scroll_y(), 40.0);
}

const STOP_PAGE: &str = "<!DOCTYPE html><style>body{margin:0}\
    html{scroll-snap-type:y mandatory}\
    .s{height:400px;scroll-snap-align:start}\
    %1\
    </style>\
    <div class=s id=a></div><div class=s id=b></div><div class=s id=c></div>\
    <div style=\"height:600px\"></div>";

#[test]
fn scroll_snap_stop_always_stops_at_the_first_snap_position_crossed() {
    // Snap positions at 0, 400 and 800; a 1000 px wheel would otherwise pass b at 400.
    let mut v = view(&STOP_PAGE.replace("%1", "#b{scroll-snap-stop:always}"));
    wheel_y(&mut v, 1000.0);
    assert_eq!(v.scroll_y(), 400.0);
    // Going back from 800 crosses 400 (always), not c at 800 (normal).
    let mut v = view(&STOP_PAGE.replace("%1", "#b{scroll-snap-stop:always}"));
    wheel_y(&mut v, 400.0);
    assert_eq!(v.scroll_y(), 400.0);
    wheel_y(&mut v, 400.0);
    assert_eq!(v.scroll_y(), 800.0);
    wheel_y(&mut v, -800.0);
    assert_eq!(v.scroll_y(), 400.0);

    // With the default `normal`, the same 1000 px wheel skips to the nearest position, 800.
    let mut v = view(&STOP_PAGE.replace("%1", ""));
    wheel_y(&mut v, 1000.0);
    assert_eq!(v.scroll_y(), 800.0);
}

#[test]
fn horizontal_end_and_center_alignments() {
    let page_with = |align: &str| {
        format!(
            "<!DOCTYPE html><style>body{{margin:0}}\
             #box{{width:100px;height:100px;overflow:auto;scroll-snap-type:x mandatory;white-space:nowrap}}\
             .i{{display:inline-block;width:80px;height:20px;scroll-snap-align:{align}}}\
             </style>\
             <div id=box><div class=i></div><div class=i></div><div class=i></div></div>\
             <div style=\"height:500px\"></div>"
        )
    };
    // end: items at 0, 80, 160; snap positions (item end - port end) are 0, 60, 140.
    let mut v = view(&page_with("end"));
    wheel(&mut v, 10.0, 10.0, 50.0, 0.0);
    assert_eq!(offset(&mut v, "box"), Some((60.0, 0.0)));
    // center: snap positions (item centre - port centre) are 0, 70, 140.
    let mut v = view(&page_with("center"));
    wheel(&mut v, 10.0, 10.0, 50.0, 0.0);
    assert_eq!(offset(&mut v, "box"), Some((70.0, 0.0)));
    // Two values: the block axis first, the inline axis second.
    let mut v = view(&page_with("start center"));
    wheel(&mut v, 10.0, 10.0, 50.0, 0.0);
    assert_eq!(offset(&mut v, "box"), Some((70.0, 0.0)));
}

/// The page snap targets of [RELAYOUT_PAGE]: a at 0, b at 100 and c at 200, with a long tail.
const RELAYOUT_MOVE: &str = "<!DOCTYPE html><style>body{margin:0}\
    html{scroll-snap-type:y mandatory}\
    .s{height:100px;scroll-snap-align:start}\
    </style>\
    <div class=s id=a></div><div class=s id=b></div><div class=s id=c></div>\
    <div style=\"height:600px\"></div>";

#[test]
fn a_target_moved_by_layout_keeps_the_container_snapped_to_it() {
    let mut v = view(RELAYOUT_MOVE);
    wheel_y(&mut v, 60.0);
    assert_eq!(v.scroll_y(), 100.0);
    // `a` grows by 50 px: `b` moves to 150, and the page stays snapped to `b`.
    v.mutate(|d| {
        let a = d.element_by_id("a").unwrap();
        assert!(d.set_attribute(a, "style", "height:150px"));
    });
    v.render();
    assert_eq!(v.scroll_y(), 150.0);
}

#[test]
fn a_target_that_loses_its_alignment_resnaps_to_the_nearest_position() {
    // a at 0, b at 100 (50 px tall) and c at 150: b is removed as a snap target and the nearest
    // position to 100 is c at 150.
    let html = "<!DOCTYPE html><style>body{margin:0}\
        html{scroll-snap-type:y mandatory}\
        .s{scroll-snap-align:start}\
        </style>\
        <div class=s id=a style=\"height:100px\"></div>\
        <div class=s id=b style=\"height:50px\"></div>\
        <div class=s id=c style=\"height:100px\"></div>\
        <div style=\"height:600px\"></div>";
    let mut v = view(html);
    wheel_y(&mut v, 60.0);
    assert_eq!(v.scroll_y(), 100.0);
    v.mutate(|d| {
        let b = d.element_by_id("b").unwrap();
        assert!(d.set_attribute(b, "style", "height:50px;scroll-snap-align:none"));
    });
    v.render();
    assert_eq!(v.scroll_y(), 150.0);
}

#[test]
fn a_resnap_snaps_even_when_proximity_would_not() {
    let html = "<!DOCTYPE html><style>body{margin:0}\
        html{scroll-snap-type:y proximity}\
        .s{scroll-snap-align:start}\
        </style>\
        <div class=s id=a style=\"height:400px\"></div>\
        <div class=s id=b style=\"height:200px\"></div>\
        <div class=s id=c style=\"height:400px\"></div>\
        <div style=\"height:600px\"></div>";
    let mut v = view(html);
    v.scroll_page_to(400.0);
    assert_eq!(v.scroll_y(), 400.0);
    v.mutate(|d| {
        let b = d.element_by_id("b").unwrap();
        assert!(d.set_attribute(b, "style", "height:200px;scroll-snap-align:none"));
    });
    v.render();
    // c is at 600, 200 px away: more than half the 200 px snapport, but a re-snap snaps.
    assert_eq!(v.scroll_y(), 600.0);
}

#[test]
fn a_resnap_is_immediate_with_smooth_scroll_behavior() {
    let html = "<!DOCTYPE html><style>body{margin:0}\
        #box{width:100px;height:100px;overflow:auto;scroll-snap-type:y mandatory;\
             scroll-behavior:smooth}\
        </style>\
        <div id=box><div id=a style=\"height:100px\"></div>\
        <div id=b style=\"height:50px;scroll-snap-align:start\"></div>\
        <div style=\"height:400px\"></div></div>";
    let mut v = view(html);
    let scroller = handle(&mut v, "box");
    assert_eq!(
        v.set_scroll_offset_of(scroller, 0.0, 100.0),
        Some((0.0, 100.0))
    );
    // b now ends at 150, so its `end` snap position is 150 - 100 = 50.
    v.mutate(|d| {
        let b = d.element_by_id("b").unwrap();
        assert!(d.set_attribute(b, "style", "height:50px;scroll-snap-align:end"));
    });
    v.render();
    assert_eq!(offset(&mut v, "box"), Some((0.0, 50.0)));
}

#[test]
fn an_animated_scroll_snap_align_moves_the_snap_position() {
    use std::time::{Duration, Instant};
    let html = "<!DOCTYPE html><style>body{margin:0}\
        #box{width:100px;height:100px;overflow:auto;scroll-snap-type:y mandatory}\
        .i{scroll-snap-align:start}\
        #b{height:50px;transition:scroll-snap-align 1s linear allow-discrete}\
        </style>\
        <div id=box><div class=i id=a style=\"height:100px\"></div>\
        <div class=i id=b></div><div class=i id=c style=\"height:250px\"></div></div>";
    let mut v = view(html);
    let scroller = handle(&mut v, "box");
    assert_eq!(
        v.set_scroll_offset_of(scroller, 0.0, 100.0),
        Some((0.0, 100.0))
    );
    let t0 = Instant::now();
    v.pump(t0);
    v.mutate(|d| {
        let b = d.element_by_id("b").unwrap();
        assert!(d.set_attribute(
            b,
            "style",
            "height:50px;scroll-snap-align:end;\
             transition:scroll-snap-align 1s linear allow-discrete"
        ));
    });
    v.pump(t0);
    assert_eq!(offset(&mut v, "box"), Some((0.0, 100.0)));
    // The discrete transition flips at half the duration: b ends at 150, so end puts it at 50.
    v.pump(t0 + Duration::from_millis(600));
    assert_eq!(offset(&mut v, "box"), Some((0.0, 50.0)));
}

/// Two snap targets at the same position, `g` first in tree order and `f` second.
fn duplicates(f_tag: &str) -> String {
    format!(
        "<!DOCTYPE html><style>body{{margin:0}}\
         #box{{position:relative;width:100px;height:100px;overflow:auto;\
              scroll-snap-type:y mandatory}}\
         .t{{position:absolute;left:0;width:20px;height:20px;scroll-snap-align:start}}\
         #g{{top:100px}}#f{{top:100px}}\
         </style><div id=box><div class=t id=g></div>\
         <{f_tag} id=f class=t tabindex=0></{f_tag}>\
         <div style=\"height:600px\"></div></div>"
    )
}

#[test]
fn a_resnap_prefers_the_targeted_box_among_aligned_boxes() {
    let mut v = view_at(&duplicates("div"), "https://example.test/#f");
    assert_eq!(offset(&mut v, "box"), Some((0.0, 100.0)));
    v.mutate(|d| {
        let f = d.element_by_id("f").unwrap();
        assert!(d.set_attribute(f, "style", "top:200px"));
    });
    v.render();
    // `f` is the :target: the container follows it rather than staying on `g` at 100.
    assert_eq!(offset(&mut v, "box"), Some((0.0, 200.0)));
}

#[test]
fn a_resnap_prefers_the_focused_box_among_aligned_boxes() {
    let mut v = view(&duplicates("a"));
    press(&mut v, Key::Tab);
    assert_eq!(v.focused_id().as_deref(), Some("f"));
    v.render();
    assert_eq!(offset(&mut v, "box"), Some((0.0, 100.0)));
    v.mutate(|d| {
        let f = d.element_by_id("f").unwrap();
        assert!(d.set_attribute(f, "style", "top:200px"));
    });
    v.render();
    assert_eq!(offset(&mut v, "box"), Some((0.0, 200.0)));
}
