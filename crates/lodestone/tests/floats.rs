//! End to end: `float: left | right` through parse, cascade, layout and paint.

use lodestone::{AllowAll, Engine, EngineConfig, Frame, Url, View, ViewConfig};

fn view(html: &str, w: u32, h: u32) -> View {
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
    view
}

fn px(f: &Frame, x: u32, y: u32) -> [u8; 4] {
    let i = ((y * f.width + x) * 4) as usize;
    [f.rgba[i], f.rgba[i + 1], f.rgba[i + 2], f.rgba[i + 3]]
}

const WHITE: [u8; 4] = [255, 255, 255, 255];
const BLUE: [u8; 4] = [0, 0, 255, 255];
const RED: [u8; 4] = [255, 0, 0, 255];
const GREEN: [u8; 4] = [0, 128, 0, 255];

#[test]
fn a_left_float_is_painted_at_the_content_edge_without_moving_the_flow() {
    let v = view(
        "<!DOCTYPE html><style>body{margin:0;background:#fff}\
         #a{float:left;width:60px;height:40px;background:red}\
         #b{height:20px;background:green}</style>\
         <div id=a></div><div id=b></div>",
        200,
        100,
    );
    let f = v.render();
    // #b stays at the top of the body and paints over the float's upper part; the float's
    // lower part stays visible below it.
    assert_eq!(px(&f, 30, 10), GREEN);
    assert_eq!(px(&f, 80, 10), GREEN);
    assert_eq!(px(&f, 30, 30), RED);
    assert_eq!(px(&f, 80, 30), WHITE);
}

#[test]
fn a_right_float_is_painted_at_the_right_content_edge() {
    let v = view(
        "<!DOCTYPE html><style>body{margin:0;background:#fff}\
         #a{float:right;width:60px;height:40px;background:red}\
         #b{height:20px;background:green}</style>\
         <div id=a></div><div id=b></div>",
        200,
        100,
    );
    let f = v.render();
    assert_eq!(px(&f, 30, 10), GREEN);
    assert_eq!(px(&f, 190, 10), GREEN);
    assert_eq!(px(&f, 150, 30), RED);
    assert_eq!(px(&f, 190, 30), RED);
    assert_eq!(px(&f, 100, 30), WHITE);
}

#[test]
fn text_after_a_float_starts_beside_it_on_the_line() {
    let v = view(
        "<!DOCTYPE html><style>body{margin:0;background:#fff}\
         #a{float:left;width:100px;height:50px;background:blue}\
         #s{background:red}</style>\
         <div id=a></div><span id=s>hello</span>",
        200,
        100,
    );
    let f = v.render();
    // The line starts at the float's right content edge, so the span's background starts
    // there instead of at the content edge (where it would paint over the float).
    assert_eq!(px(&f, 50, 8), BLUE);
    assert_eq!(px(&f, 120, 8), RED);
}
