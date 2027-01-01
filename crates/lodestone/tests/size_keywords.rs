//! End to end: `min-content`, `max-content` and `fit-content` on `width`, `min-width` and
//! `max-width` (CSS Box Sizing 3 §2.1), checked on painted pixels. Two 40px x 10px inline-blocks
//! side by side have a min-content width of 40px and a max-content width of 80px.

use lodestone::{AllowAll, Engine, EngineConfig, Frame, Url, View, ViewConfig};

fn render(html: &str) -> Frame {
    let engine = Engine::new(EngineConfig::default());
    let mut view: View = engine.create_view(
        ViewConfig {
            width: 300,
            height: 200,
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

/// A red block (`style` on it) holding two 40x10 inline-blocks, in a 100px wide container.
fn page(style: &str) -> String {
    format!(
        "<!DOCTYPE html><style>body{{margin:0;background:#fff}}\
         .b{{background:red;font-size:0;line-height:0}}\
         .i{{display:inline-block;width:40px;height:10px;vertical-align:top}}</style>\
         <div style='width:100px'><div class=b style='{style}'>\
         <span class=i></span><span class=i></span></div></div>"
    )
}

/// The red block's width, found by scanning the first row of its first line.
fn red_width(style: &str) -> u32 {
    let f = render(&page(style));
    (0..f.width).take_while(|&x| px(&f, x, 1) == RED).count() as u32
}

/// The red pixels in the first row (the block may be offset by its margins).
fn red_pixels(style: &str) -> u32 {
    let f = render(&page(style));
    (0..f.width).filter(|&x| px(&f, x, 1) == RED).count() as u32
}

#[test]
fn width_keywords_size_the_block() {
    assert_eq!(red_width(""), 100, "auto fills the container");
    assert_eq!(red_width("width:min-content"), 40);
    assert_eq!(red_width("width:max-content"), 80);
    assert_eq!(red_width("width:fit-content"), 80);
    assert_eq!(red_width("width:fit-content(60px)"), 60);
    assert_eq!(
        red_width("width:fit-content(10px)"),
        40,
        "not below min-content"
    );
    assert_eq!(
        red_width("width:fit-content(500px)"),
        80,
        "not above max-content"
    );
    assert_eq!(red_width("width:fit-content(50%)"), 50);
}

#[test]
fn min_and_max_width_keywords_bound_the_width() {
    assert_eq!(red_width("width:10px;min-width:min-content"), 40);
    assert_eq!(red_width("width:10px;min-width:max-content"), 80);
    assert_eq!(red_width("width:200px;max-width:max-content"), 80);
    assert_eq!(red_width("width:200px;max-width:min-content"), 40);
    assert_eq!(red_width("width:200px;max-width:fit-content(30px)"), 40);
}

#[test]
fn stretch_sizes_the_inline_axis() {
    assert_eq!(red_width("width:stretch"), 100, "fills the container");
    assert_eq!(red_width("width:stretch(50%)"), 50);
    assert_eq!(red_pixels("width:stretch(80px);margin:0 10px"), 60);
    // Percentage margins resolve against the containing block width (10% of 100 = 10 each).
    assert_eq!(red_pixels("width:stretch(80px);margin:0 10%"), 60);
    // `box-sizing` does not change the stretch-fit size.
    assert_eq!(
        red_width("box-sizing:border-box;width:stretch(80px);padding:0 10px"),
        80,
        "60px content plus 20px padding"
    );
    // The logical inline-axis properties take `stretch()` too.
    assert_eq!(red_width("inline-size:stretch(25%)"), 25);
    // An invalid argument leaves the earlier value.
    assert_eq!(red_width("width:stretch(auto)"), 100);
}

#[test]
fn min_and_max_stretch_size_the_inline_axis() {
    assert_eq!(red_width("width:10px;min-width:stretch"), 100);
    assert_eq!(red_width("width:10px;min-width:stretch(80px)"), 80);
    assert_eq!(red_width("width:200px;max-width:stretch"), 100);
    assert_eq!(red_width("width:200px;max-width:stretch(60px)"), 60);
    assert_eq!(red_width("width:200px;max-inline-size:stretch(25%)"), 25);
}

#[test]
fn min_content_wraps_the_inline_blocks_and_height_follows_the_content() {
    let f = render(&page("width:min-content"));
    // Two lines of 10px each.
    assert_eq!(px(&f, 20, 5), RED);
    assert_eq!(px(&f, 20, 15), RED);
    assert_eq!(px(&f, 20, 25), WHITE);
    assert_eq!(px(&f, 60, 5), WHITE);
}

#[test]
fn height_keywords_behave_as_auto() {
    for h in [
        "height:min-content",
        "height:max-content",
        "height:fit-content",
    ] {
        let f = render(&page(&format!("width:max-content;{h}")));
        // One line of 10px: the height is the content height.
        assert_eq!(px(&f, 20, 5), RED, "{h}");
        assert_eq!(px(&f, 20, 15), WHITE, "{h}");
    }
    // `min-height: max-content` does not impose a floor; `max-height: min-content` no cap.
    let f = render(&page(
        "width:min-content;min-height:max-content;max-height:min-content",
    ));
    assert_eq!(px(&f, 20, 15), RED);
    assert_eq!(px(&f, 20, 25), WHITE);
}

#[test]
fn invalid_keyword_values_are_ignored() {
    assert_eq!(red_width("width:fit-content(auto)"), 100);
    assert_eq!(red_width("width:fit-content()"), 100);
    assert_eq!(red_width("width:-moz-max-content"), 100);
    assert_eq!(red_width("width:-webkit-max-content"), 80);
}

#[test]
fn inline_block_with_keyword_width() {
    let html = "<!DOCTYPE html><style>body{margin:0;background:#fff}\
        .o{display:inline-block;background:red;font-size:0;line-height:0;width:max-content;\
        vertical-align:top}\
        .i{display:inline-block;width:40px;height:10px;vertical-align:top}</style>\
        <div style='width:60px'><span class=o><span class=i></span><span class=i></span></span></div>";
    let f = render(html);
    // Shrink-to-fit would wrap at 60px; `max-content` keeps both on one line.
    let w = (0..f.width).take_while(|&x| px(&f, x, 1) == RED).count();
    assert_eq!(w, 80);
    assert_eq!(px(&f, 20, 15), WHITE);
}

#[test]
fn stretch_sizes_positioned_boxes_in_both_axes() {
    // Absolutely positioned with both insets: `stretch` fills the padding box less margins.
    let f = render(
        "<!DOCTYPE html><style>body{margin:0;background:#fff}</style>\
         <div style='position:relative;width:100px;height:100px'>\
         <div style='position:absolute;inset:0;margin:10px;width:stretch;height:stretch;\
         background:red'></div></div>",
    );
    assert_eq!(px(&f, 50, 50), RED);
    assert_eq!(px(&f, 5, 50), WHITE, "margin");
    assert_eq!(px(&f, 50, 5), WHITE, "margin");
    assert_eq!(px(&f, 95, 50), WHITE, "margin");

    // `min-height: stretch` grows between the top and bottom insets; `max-height: stretch`
    // caps a taller box at the same size.
    let f = render(
        "<!DOCTYPE html><style>body{margin:0;background:#fff}</style>\
         <div style='position:relative;width:100px;height:100px'>\
         <div style='position:absolute;top:0;bottom:0;width:20px;height:0;\
         min-height:stretch;background:red'></div>\
         <div style='position:absolute;top:0;bottom:0;left:20px;width:20px;height:200px;\
         max-height:stretch;background:red'></div></div>",
    );
    assert_eq!(px(&f, 10, 50), RED);
    assert_eq!(px(&f, 30, 50), RED);
    assert_eq!(px(&f, 10, 105), WHITE);
}

#[test]
fn stretch_sizes_flex_and_grid_items_in_the_block_axis() {
    let f = render(
        "<!DOCTYPE html><style>body{margin:0;background:#fff}</style>\
         <div style='display:flex;width:200px;height:100px'>\
         <div style='width:20px;height:stretch;background:red'></div></div>\
         <div style='display:grid;grid-template-rows:60px;grid-template-columns:40px'>\
         <div style='height:stretch;background:red'></div></div>",
    );
    // The flex item fills the 100px flex line's height.
    assert_eq!(px(&f, 10, 50), RED);
    assert_eq!(px(&f, 10, 15), RED);
    // The grid item fills its 60px row track (starting below the flex container).
    assert_eq!(px(&f, 10, 130), RED);
    assert_eq!(px(&f, 10, 165), WHITE);
}

#[test]
fn stretch_sizes_tables_and_vertical_boxes() {
    // A table with `height: stretch` fills a 100px high container.
    let f = render(
        "<!DOCTYPE html><style>body{margin:0;background:#fff}\
         table{border-spacing:0;background:red;height:stretch;width:40px}</style>\
         <div style='height:100px'><table><tr><td></td></tr></table></div>",
    );
    assert_eq!(px(&f, 20, 50), RED);
    assert_eq!(px(&f, 20, 95), RED);
    assert_eq!(px(&f, 20, 105), WHITE);

    // In vertical-lr, `height` is the inline axis: stretch(100px) less a 25px bottom margin is
    // 75px of physical height.
    let f = render(
        "<!DOCTYPE html><style>body{margin:0;background:#fff}</style>\
         <div style='writing-mode:vertical-lr;height:150px'>\
         <div style='width:20px;height:stretch(100px);margin-bottom:25px;background:red'>\
         </div></div>",
    );
    assert_eq!(px(&f, 10, 70), RED);
    assert_eq!(px(&f, 10, 80), WHITE);
    assert_eq!(px(&f, 25, 10), WHITE);
}
