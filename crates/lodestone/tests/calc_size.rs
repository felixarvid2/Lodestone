//! End to end: `calc-size()` on `width`, `height` and their `min-` / `max-` forms
//! (CSS Values 5 §10.5), checked on painted pixels. Two 40px x 10px inline-blocks side by
//! side have a min-content width of 40px and a max-content width of 80px; a 40px tall child
//! gives a 40px content height.

use lodestone::{AllowAll, Engine, EngineConfig, Frame, Url, View, ViewConfig};

fn render(html: &str) -> Frame {
    let engine = Engine::new(EngineConfig::default());
    let mut view: View = engine.create_view(
        ViewConfig {
            width: 400,
            height: 400,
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

/// A red block (`style` on it) holding two 40x10 inline-blocks, in a 200px wide container.
fn width_page(style: &str) -> String {
    format!(
        "<!DOCTYPE html><style>body{{margin:0;background:#fff}}\
         .b{{background:red;font-size:0;line-height:0}}\
         .i{{display:inline-block;width:40px;height:10px;vertical-align:top}}</style>\
         <div style='width:200px'><div class=b style='{style}'>\
         <span class=i></span><span class=i></span></div></div>"
    )
}

/// The red block's width, found by scanning the first row of its first line.
fn red_width(style: &str) -> u32 {
    let f = render(&width_page(style));
    (0..f.width).take_while(|&x| px(&f, x, 1) == RED).count() as u32
}

/// A red block (`style` on it) holding a 40px tall child, in a 200px tall wrapper.
fn height_page(style: &str) -> String {
    format!(
        "<!DOCTYPE html><style>body{{margin:0;background:#fff}}\
         .b{{background:red;font-size:0;line-height:0}}</style>\
         <div style='width:200px;height:200px'><div class=b style='{style}'>\
         <div style='height:40px'></div></div></div>"
    )
}

/// The red block's height, found by scanning down the column at x = 10.
fn red_height(style: &str) -> u32 {
    let f = render(&height_page(style));
    (0..f.height).take_while(|&y| px(&f, 10, y) == RED).count() as u32
}

#[test]
fn width_calc_size_with_each_basis() {
    // `auto` is the available content width: the 200px container.
    assert_eq!(red_width("width:calc-size(auto, size / 2)"), 100);
    assert_eq!(red_width("width:calc-size(auto, size - 20px)"), 180);
    // Intrinsic keywords use the content measure: 40px min-content, 80px max-content.
    assert_eq!(red_width("width:calc-size(min-content, size + 10px)"), 50);
    assert_eq!(red_width("width:calc-size(max-content, size * 2)"), 160);
    assert_eq!(red_width("width:calc-size(fit-content, size - 10px)"), 70);
    // A length basis is a calc() with size replaced.
    assert_eq!(red_width("width:calc-size(100px, size + 20px)"), 120);
    // Percentages in the calculation are of the containing block width.
    assert_eq!(red_width("width:calc-size(auto, size + 10%)"), 220);
    assert_eq!(
        red_width("width:calc-size(min-content, size + 50px - 10%)"),
        70
    );
    // min/max inside the calculation.
    assert_eq!(red_width("width:calc-size(auto, min(size, 50px))"), 50);
    assert_eq!(red_width("width:calc-size(auto, max(size / 4, 60px))"), 60);
    // A negative result is clamped to 0.
    assert_eq!(red_width("width:calc-size(min-content, size - 100px)"), 0);
}

#[test]
fn nested_width_calc_size() {
    // auto = 200, / 2 = 100, then + 10 = 110.
    assert_eq!(
        red_width("width:calc-size(calc-size(auto, size / 2), size + 10px)"),
        110
    );
    // min-content = 40, + 10 = 50, then * 2 = 100.
    assert_eq!(
        red_width("width:calc-size(calc-size(min-content, size + 10px), size * 2)"),
        100
    );
}

#[test]
fn min_and_max_width_calc_size() {
    assert_eq!(
        red_width("width:10px;min-width:calc-size(min-content, size + 5px)"),
        45
    );
    assert_eq!(
        red_width("width:200px;max-width:calc-size(max-content, size - 10px)"),
        70
    );
    assert_eq!(
        red_width("width:10px;min-width:calc-size(auto, size / 2)"),
        100
    );
    assert_eq!(
        red_width("width:200px;max-width:calc-size(auto, size * 0.5)"),
        100
    );
}

#[test]
fn height_calc_size_with_each_basis() {
    // The content's block size is 40px for every content-based basis.
    assert_eq!(red_height("height:calc-size(auto, size + 10px)"), 50);
    assert_eq!(red_height("height:calc-size(min-content, size + 10px)"), 50);
    assert_eq!(red_height("height:calc-size(max-content, size / 4)"), 10);
    assert_eq!(red_height("height:calc-size(fit-content, size * 1.5)"), 60);
    // A length basis resolves at computed-value time.
    assert_eq!(red_height("height:calc-size(100px, size + 20px)"), 120);
    // A percentage in the calculation is of the containing block height (200px).
    assert_eq!(red_height("height:calc-size(auto, size + 50%)"), 140);
    assert_eq!(red_height("height:calc-size(auto, min(size, 30px))"), 30);
    // `stretch` is the containing block height less margins and edges (200px).
    assert_eq!(red_height("height:calc-size(stretch, size / 2)"), 100);
    assert_eq!(red_height("height:calc-size(stretch, size - 20px)"), 180);
    // Nested: stretch / 2 = 100, + 10 = 110.
    assert_eq!(
        red_height("height:calc-size(calc-size(stretch, size / 2), size + 10px)"),
        110
    );
    // A negative result clamps to 0; the content still paints over it.
    assert_eq!(red_height("height:calc-size(min-content, size - 100px)"), 0);
}

#[test]
fn min_and_max_height_calc_size() {
    assert_eq!(
        red_height("height:auto;min-height:calc-size(auto, size + 50px)"),
        90
    );
    assert_eq!(
        red_height("height:200px;max-height:calc-size(max-content, size - 10px)"),
        30
    );
    assert_eq!(
        red_height("height:10px;min-height:calc-size(min-content, size + 10px)"),
        50
    );
    // `auto` for `max-height` is the box's auto (content) height: 40px / 2 = 20px.
    assert_eq!(
        red_height("height:200px;max-height:calc-size(auto, size / 2)"),
        20
    );
}

#[test]
fn inline_block_and_line_flow_use_calc_size_width() {
    let html = "<!DOCTYPE html><style>body{margin:0;background:#fff}\
        .o{display:inline-block;background:red;font-size:0;line-height:0;\
        width:calc-size(max-content, size / 2);vertical-align:top}\
        .i{display:inline-block;width:40px;height:10px;vertical-align:top}</style>\
        <div style='width:60px'><span class=o><span class=i></span><span class=i></span></span></div>";
    let f = render(html);
    let w = (0..f.width).take_while(|&x| px(&f, x, 1) == RED).count();
    assert_eq!(w, 40, "max-content 80px / 2");
    // The 40px wide inline-block wraps its two 40px children onto two 10px lines (20px);
    // it would be 80px wide (one line, 10px) at its max-content width.
    assert_eq!(px(&f, 20, 5), RED);
    assert_eq!(px(&f, 20, 15), RED);
    assert_eq!(px(&f, 20, 25), WHITE);
}
