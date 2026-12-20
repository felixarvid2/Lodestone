//! End to end: the CSS `zoom` property through parse, Cascade, layout and paint.

use lodestone::{AllowAll, Engine, EngineConfig, Frame, Url, ViewConfig};

fn render(html: &str, w: u32, h: u32) -> Frame {
    let engine = Engine::new(EngineConfig::default());
    let mut view = engine.create_view(
        ViewConfig {
            width: w,
            height: h,
            scale_factor: 1.0,
        },
        Box::new(AllowAll),
    );
    view.load_html(html, Url::parse("https://example.test/").unwrap());
    view.render()
}

fn px(f: &Frame, x: u32, y: u32) -> [u8; 4] {
    let i = ((y * f.width + x) * 4) as usize;
    [f.rgba[i], f.rgba[i + 1], f.rgba[i + 2], f.rgba[i + 3]]
}

const WHITE: [u8; 4] = [255, 255, 255, 255];
const RED: [u8; 4] = [255, 0, 0, 255];
const GREEN: [u8; 4] = [0, 128, 0, 255];
const BLUE: [u8; 4] = [0, 0, 255, 255];

#[test]
fn zoom_scales_a_box_in_layout_and_paint() {
    let html = "<!DOCTYPE html><style>body{margin:0}\
        #a{width:100px;height:20px;background:#f00}\
        #b{width:100px;height:20px;background:#00f;zoom:2}</style>\
        <div id=a></div><div id=b></div>";
    let f = render(html, 400, 200);
    // #a: 100 x 20 red at (0, 0).
    assert_eq!(px(&f, 99, 19), RED);
    assert_eq!(px(&f, 100, 10), WHITE);
    // #b: width 100 px * 2 = 200, height 20 px * 2 = 40, below #a.
    assert_eq!(px(&f, 0, 20), BLUE);
    assert_eq!(px(&f, 199, 59), BLUE);
    assert_eq!(px(&f, 200, 30), WHITE);
    assert_eq!(px(&f, 100, 60), WHITE);
    assert_eq!(px(&f, 50, 19), RED);
}

#[test]
fn nested_zoom_pixel_test() {
    let html = "<!DOCTYPE html><style>body{margin:0}\
        #outer{width:100px;height:100px;background:#f00;zoom:2}\
        #inner{width:10px;height:10px;background:green;zoom:2}</style>\
        <div id=outer><div id=inner></div></div>";
    let f = render(html, 400, 300);
    // Outer: 200 x 200 red. Inner effective zoom 4: 40 x 40 green at the top-left.
    assert_eq!(px(&f, 0, 0), GREEN);
    assert_eq!(px(&f, 39, 39), GREEN);
    assert_eq!(px(&f, 40, 0), RED);
    assert_eq!(px(&f, 0, 40), RED);
    assert_eq!(px(&f, 199, 199), RED);
    assert_eq!(px(&f, 200, 100), WHITE);
}

#[test]
fn zoom_percentage_and_subunit_scale() {
    let html = "<!DOCTYPE html><style>body{margin:0}\
        #a{width:100px;height:20px;background:#f00;zoom:150%}\
        #b{width:100px;height:20px;background:#00f;zoom:0.5}</style>\
        <div id=a></div><div id=b></div>";
    let f = render(html, 400, 200);
    // #a: 150 x 30 at (0, 0).
    assert_eq!(px(&f, 149, 29), RED);
    assert_eq!(px(&f, 150, 0), WHITE);
    // #b: 50 x 10 blue below #a.
    assert_eq!(px(&f, 0, 30), BLUE);
    assert_eq!(px(&f, 49, 39), BLUE);
    assert_eq!(px(&f, 50, 30), WHITE);
    assert_eq!(px(&f, 0, 40), WHITE);
}

#[test]
fn zoom_reset_cuts_the_ancestor_zoom() {
    let html = "<!DOCTYPE html><style>body{margin:0}\
        #outer{width:100px;height:100px;background:#f00;zoom:2}\
        #inner{width:50px;height:20px;background:#00f;zoom:reset}</style>\
        <div id=outer><div id=inner></div></div>";
    let f = render(html, 400, 300);
    // Outer 200 x 200 red; inner is unscaled 50 x 20 blue at the top-left.
    assert_eq!(px(&f, 0, 0), BLUE);
    assert_eq!(px(&f, 49, 19), BLUE);
    assert_eq!(px(&f, 50, 0), RED);
    assert_eq!(px(&f, 0, 20), RED);
    assert_eq!(px(&f, 199, 199), RED);
}

#[test]
fn zoom_scales_gradient_background_and_border() {
    let html = "<!DOCTYPE html><style>body{margin:0}\
        #a{width:100px;height:20px;background:linear-gradient(to right,#f00 50%,#00f 50%);zoom:2}\
        #b{width:50px;height:10px;background:#fff;border:5px solid #f00;zoom:2}</style>\
        <div id=a></div><div id=b></div>";
    let f = render(html, 400, 200);
    // #a: 200 x 40; the gradient splits at 50% of 200 = 100.
    assert_eq!(px(&f, 99, 10), RED);
    assert_eq!(px(&f, 100, 10), BLUE);
    assert_eq!(px(&f, 199, 39), BLUE);
    // #b: 100px content + 10px border on each side = 120 wide, 20 + 20 = 40 tall at y 40.
    assert_eq!(px(&f, 0, 40), RED);
    assert_eq!(px(&f, 9, 40), RED);
    assert_eq!(px(&f, 10, 55), WHITE);
    assert_eq!(px(&f, 119, 79), RED);
    assert_eq!(px(&f, 120, 50), WHITE);
}
