//! End to end: lines shortened around a `float: left` through parse, cascade, layout and paint.

use lodestone::{AllowAll, Engine, EngineConfig, Frame, Url, View, ViewConfig};

fn render(html: &str, w: u32, h: u32) -> Frame {
    let engine = Engine::new(EngineConfig::default());
    let mut view: View = engine.create_view(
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
const GREEN: [u8; 4] = [0, 255, 0, 255];

/// Leftmost x with ink (a non-white, non-green pixel) in rows `y0..y1`.
fn left_ink(f: &Frame, y0: u32, y1: u32) -> Option<u32> {
    (0..f.width).find(|&x| {
        (y0..y1).any(|y| {
            let p = px(f, x, y);
            p != WHITE && p != GREEN
        })
    })
}

/// A left float of 100 x 100 px and a paragraph of two-letter words beside it.
const PAGE: &str = "<!DOCTYPE html><style>body{margin:0}\
    div{float:left;width:100px;height:100px;background:#00ff00}\
    p{margin:0;font-size:20px}</style>\
    <div></div><p>HH HH HH HH HH HH HH HH HH HH HH HH HH HH HH HH \
    HH HH HH HH HH HH HH HH HH HH HH HH HH HH HH HH HH HH HH HH HH HH HH HH</p>";

#[test]
fn text_beside_a_left_float_starts_after_it() {
    let f = render(PAGE, 300, 300);
    // The float paints the left 100 px of its first rows.
    assert_eq!(px(&f, 99, 10), GREEN);
    // No text ink in the float's rows is left of its right margin edge: the lines of the
    // paragraph wrap in the space beside it instead of painting over it.
    for y in 0..100 {
        if let Some(x) = left_ink(&f, y, y + 1) {
            assert!(x >= 100, "row {y}: text ink at {x}");
        }
    }
}

#[test]
fn text_below_a_left_float_starts_at_the_content_edge() {
    let f = render(PAGE, 300, 300);
    // Some line below the float starts at the left edge again.
    let row = (100..300)
        .find(|&y| left_ink(&f, y, y + 1).is_some_and(|x| x < 40))
        .expect("a line below the float");
    assert!(left_ink(&f, row, row + 1).unwrap() < 40);
}

#[test]
fn a_paragraph_before_a_float_paints_at_the_left_edge() {
    // The float comes after the text, so its lines are not shortened.
    let f = render(
        "<!DOCTYPE html><style>body{margin:0}\
         div{float:left;width:100px;height:100px;background:#00ff00}\
         p{margin:0;font-size:20px}</style>\
         <p>HH HH HH HH</p><div></div>",
        300,
        300,
    );
    // The first line starts at the left edge, above the float.
    assert!(left_ink(&f, 0, 20).unwrap() < 40);
}
