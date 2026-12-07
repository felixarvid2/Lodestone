//! End to end: float placement and avoidance corner cases (CSS 2.1 §9.5, §9.5.1), checked on
//! painted pixels: a line with a tall atomic inline, zero-height and empty floats, floats wider than their containing block and block formatting
//! contexts beside floats that start below their top edge.

use lodestone::{AllowAll, Engine, EngineConfig, Frame, Url, View, ViewConfig};

fn render(html: &str) -> Frame {
    let engine = Engine::new(EngineConfig::default());
    let mut view: View = engine.create_view(
        ViewConfig {
            width: 300,
            height: 300,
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
const GREEN: [u8; 4] = [0, 128, 0, 255];

fn solid(f: &Frame, (x0, x1): (u32, u32), (y0, y1): (u32, u32), colour: [u8; 4]) -> bool {
    (y0..y1).all(|y| (x0..x1).all(|x| px(f, x, y) == colour))
}

const BODY: &str = "<style>body{margin:0}</style>";

#[test]
fn tall_atomic_inline_moves_below_floats_that_start_lower() {
    // The second 60px-wide box does not fit beside the left float, and the right float (which
    // sits below the left one) overlaps the extent of a 50px-tall line: it goes below both.
    let f = render(&format!(
        "{BODY}<div style='width:200px'><div style='float:left;width:100px;height:75px'></div>\
         <div style='float:right;width:150px;height:75px'></div>\
         <span style='display:inline-block;vertical-align:top;width:100px;height:50px;background:green'></span>\
         <span style='display:inline-block;vertical-align:top;width:100px;height:50px;background:green'></span></div>"
    ));
    assert!(solid(&f, (100, 200), (0, 50), GREEN));
    assert!(solid(&f, (100, 200), (50, 150), WHITE));
    assert!(solid(&f, (0, 100), (150, 200), GREEN));
}

#[test]
fn zero_height_float_shortens_a_line_that_straddles_it() {
    let f = render(&format!(
        "{BODY}<div style='width:300px'><div style='float:left;width:10px;height:30px'></div>\
         <div style='float:left;clear:left;width:100px;height:0'></div>\
         <span style='display:inline-block;vertical-align:bottom;width:250px;height:20px;background:green'></span>\
         <span style='display:inline-block;vertical-align:bottom;width:150px;height:20px;background:green'></span></div>"
    ));
    // First line (0..20) beside the 10px float; the second (20..40) straddles the zero-height
    // float at y=30 and starts after its 100px.
    assert!(solid(&f, (10, 260), (0, 20), GREEN));
    assert!(solid(&f, (0, 100), (20, 40), WHITE));
    assert!(solid(&f, (100, 250), (20, 40), GREEN));
}

#[test]
fn float_wider_than_its_block_sticks_out_beside_a_float() {
    let f = render(&format!(
        "{BODY}<div style='float:left;width:300px;height:100px'>\
         <div style='float:left;width:50px;height:80px'></div>\
         <div style='margin-left:100px'><div style='float:right;width:225px;height:10px;background:green'></div></div></div>"
    ));
    assert!(solid(&f, (75, 300), (0, 10), GREEN));
    assert!(solid(&f, (0, 75), (0, 10), WHITE));
}

#[test]
fn bfc_beside_floats_ignores_empty_margin_boxes_and_margin_reaches_under_floats() {
    let f = render(&format!(
        "{BODY}<div style='width:100px'><div style='float:left;width:20px;height:20px'></div>\
         <div style='float:right;width:20px;height:20px'></div>\
         <div style='display:flow-root;width:30px;height:20px;margin-left:40px;background:green'></div></div>"
    ));
    assert!(solid(&f, (40, 70), (0, 20), GREEN));
    // A zero-width float does not push a box that avoids floats.
    let f = render(&format!(
        "{BODY}<div style='width:200px'><div style='float:left;width:50px;height:10px'></div>\
         <div style='float:left;width:0;height:40px'></div><div style='height:20px'></div>\
         <div style='overflow:hidden;width:100px;height:10px;background:green'></div></div>"
    ));
    assert!(solid(&f, (0, 100), (20, 30), GREEN));
}

#[test]
fn bfc_avoids_a_float_that_starts_below_its_top_edge() {
    let f = render(&format!(
        "{BODY}<div style='width:280px'><div style='float:left;width:105px;height:75px'></div>\
         <div style='float:right;width:210px;height:75px'></div>\
         <div style='overflow:hidden;width:140px;height:50px;background:green'></div>\
         <div style='overflow:hidden;width:140px;height:50px;background:green'></div></div>"
    ));
    assert!(solid(&f, (105, 245), (0, 50), GREEN));
    assert!(solid(&f, (0, 280), (50, 150), WHITE));
    assert!(solid(&f, (0, 140), (150, 200), GREEN));
}

#[test]
fn zero_height_float_goes_below_floats_covering_its_top() {
    let f = render(&format!(
        "{BODY}<div style='width:100px'><div style='float:left;width:100px;height:60px;background:red'></div>\
         <div style='width:100px;height:80px'>\
         <div style='float:left;width:100px;height:60px;background:blue;margin-top:-20px'></div>\
         <div style='float:left;width:100px;height:80px;background:green;margin-top:-100px'></div></div></div>"
    ));
    assert!(solid(&f, (0, 100), (0, 80), GREEN));
    assert!(solid(&f, (0, 100), (80, 88), [0, 0, 255, 255]));
}
