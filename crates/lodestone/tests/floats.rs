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
const RED: [u8; 4] = [255, 0, 0, 255];
const GREEN: [u8; 4] = [0, 128, 0, 255];
const BLUE: [u8; 4] = [0, 0, 255, 255];

/// A 100 px wide box with a 40x20 red float, then a block with green text. The float is out
/// of flow: the next block still starts at the top of the box's content (0), and its text
/// paints after the float (floats paint before the lines of their parent).
#[test]
fn a_left_float_sits_at_the_left_and_does_not_move_the_flow() {
    let html = "<!DOCTYPE html><style>body{margin:0}\
        #box{width:100px}\
        #f{float:left;width:40px;height:20px;background:red}\
        #after{height:20px} #after span{background:green}</style>\
        <div id=box><div id=f></div></div><div id=after><span>aaa</span></div>";
    let f = view(html, 100, 100).render();
    assert_eq!(px(&f, 35, 15), RED, "inside the float");
    assert_eq!(px(&f, 45, 5), WHITE, "right of the float");
    // The next block was not moved down: its text starts at y = 0, over the float.
    assert_eq!(px(&f, 5, 5), GREEN, "the flow did not move");
    assert_eq!(px(&f, 5, 25), WHITE, "below the text");
}

#[test]
fn a_right_float_sits_at_the_right_edge() {
    let html = "<!DOCTYPE html><style>body{margin:0}\
        #box{width:100px}\
        #f{float:right;width:40px;height:20px;background:blue}</style>\
        <div id=box><div id=f></div></div>";
    let f = view(html, 100, 100).render();
    assert_eq!(px(&f, 65, 5), BLUE, "inside the float");
    assert_eq!(px(&f, 95, 15), BLUE, "inside the float");
    assert_eq!(px(&f, 55, 5), WHITE, "left of the float");
    assert_eq!(px(&f, 98, 30), WHITE, "below the float");
}

#[test]
fn lines_are_shortened_beside_a_float() {
    // A 12 px red bar beside a 20x20 blue float: the text line starts after the float, so
    // the bar (a first line box's background) is inset by it.
    let html = "<!DOCTYPE html><style>body{margin:0}\
        #f{float:left;width:20px;height:20px;background:blue}\
        span{background:red}</style>\
        <div><div id=f></div><span>aaa</span></div>";
    let f = view(html, 100, 100).render();
    assert_eq!(px(&f, 5, 15), BLUE, "the float");
    assert_eq!(px(&f, 25, 5), RED, "the line starts beside the float");
    assert_eq!(px(&f, 15, 5), BLUE, "the float covers the line's left edge");
}
