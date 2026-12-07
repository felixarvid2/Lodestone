//! The static position of an absolutely positioned box that comes before any in-flow content
//! of its parent is where that content starts, after the margins collapsing through the parent
//! (CSS 2.1 §9.4.3, §10.6.4).

use lodestone::{AllowAll, Engine, EngineConfig, Frame, Url, View, ViewConfig};

fn render(html: &str) -> Frame {
    let engine = Engine::new(EngineConfig::default());
    let mut view: View = engine.create_view(
        ViewConfig {
            width: 100,
            height: 100,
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

const RED: [u8; 4] = [255, 0, 0, 255];
const WHITE: [u8; 4] = [255, 255, 255, 255];

#[test]
fn a_first_child_sits_where_the_collapsed_margins_put_the_parent() {
    // Margins above `#w`: 16 (p), 48 (#b bottom) and -30 (#c top) collapse to 18; `#w` and
    // `#c` start at 10 + 18 = 28, and so does the static position of `#a`.
    let f = render(
        "<!DOCTYPE html><style>body{margin:0}\
         p{margin:0 0 16px;height:10px}\
         #w{position:relative}\
         #a{position:absolute;width:10px;height:10px;background:#f00}\
         #b{margin-bottom:48px}\
         #c{margin-top:-30px;width:20px;height:10px;background:#00f}</style>\
         <p></p><div id=w><div id=a></div><div id=b></div><div id=c></div></div>",
    );
    assert_eq!(px(&f, 5, 27), WHITE);
    assert_eq!(px(&f, 5, 28), RED);
    assert_eq!(px(&f, 5, 37), RED);
    assert_eq!(px(&f, 5, 38), WHITE);
    assert_eq!(px(&f, 15, 30), [0, 0, 255, 255]);
}

#[test]
fn a_box_after_resolved_content_keeps_the_margin_before_it() {
    // After `#x` (bottom margin 20) the static position is below that margin, whatever follows.
    let f = render(
        "<!DOCTYPE html><style>body{margin:0}\
         #x{height:10px;margin-bottom:20px;background:#00f;width:20px}\
         #a{position:absolute;width:10px;height:10px;background:#f00}\
         #y{margin-top:5px;height:10px;width:20px}</style>\
         <div id=x></div><div id=a></div><div id=y></div>",
    );
    assert_eq!(px(&f, 5, 29), WHITE);
    assert_eq!(px(&f, 5, 30), RED);
    assert_eq!(px(&f, 5, 39), RED);
}

#[test]
fn a_first_child_of_a_box_with_a_top_margin_sits_below_it() {
    let f = render(
        "<!DOCTYPE html><style>body{margin:0}\
         #w{position:relative;margin-top:25px;height:30px}\
         #a{position:absolute;width:10px;height:10px;background:#f00}</style>\
         <div id=w><div id=a></div></div>",
    );
    assert_eq!(px(&f, 5, 24), WHITE);
    assert_eq!(px(&f, 5, 25), RED);
}
