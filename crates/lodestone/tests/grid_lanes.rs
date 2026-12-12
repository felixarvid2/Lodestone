//! End to end: column lanes (CSS Grid 3 `grid-lanes`) through parse, cascade, layout and paint.

use lodestone::{AllowAll, Engine, EngineConfig, Frame, Url, ViewConfig};

fn render(body: &str) -> Frame {
    let engine = Engine::new(EngineConfig::default());
    let mut view = engine.create_view(
        ViewConfig {
            width: 400,
            height: 300,
            scale_factor: 1.0,
        },
        Box::new(AllowAll),
    );
    view.load_html(
        &format!(
            "<!DOCTYPE html><body style='margin:0;background:#fff'>\
             <style>.r{{background:#f00}}.g{{background:#0f0}}.b{{background:#00f}}\
             .k{{background:#000}}</style>{body}"
        ),
        Url::parse("https://example.test/").unwrap(),
    );
    view.render()
}

fn px(f: &Frame, x: u32, y: u32) -> [u8; 4] {
    let i = ((y * f.width + x) * 4) as usize;
    [f.rgba[i], f.rgba[i + 1], f.rgba[i + 2], f.rgba[i + 3]]
}

const RED: [u8; 4] = [255, 0, 0, 255];
const GREEN: [u8; 4] = [0, 255, 0, 255];
const BLUE: [u8; 4] = [0, 0, 255, 255];
const BLACK: [u8; 4] = [0, 0, 0, 255];

#[test]
fn column_lanes_paint_in_their_lanes_and_stack() {
    let f = render(
        "<div style='display:grid-lanes;grid-template-columns:100px 100px'>\
         <div class=r style='height:20px'></div>\
         <div class=g style='height:50px'></div>\
         <div class=b style='height:10px'></div>\
         </div>",
    );
    // The first two items fill the two lanes; the third starts below the first one.
    assert_eq!(px(&f, 10, 10), RED);
    assert_eq!(px(&f, 110, 10), GREEN);
    assert_eq!(px(&f, 10, 25), BLUE);
    // The second lane is taller than the first: the third item does not start below it.
    assert_eq!(px(&f, 210, 10), [255, 255, 255, 255]);
}

#[test]
fn a_lanes_container_is_a_block_that_contains_its_float() {
    let f = render(
        "<div style='display:grid-lanes;grid-template-columns:50px 50px'>\
         <div class=r style='height:30px'></div>\
         <div class=g style='height:60px'></div>\
         </div><div class=k style='height:10px'></div>",
    );
    // The lanes' height is the tallest lane: the block below starts at 60 px.
    assert_eq!(px(&f, 10, 20), RED);
    assert_eq!(px(&f, 60, 30), GREEN);
    assert_eq!(px(&f, 10, 65), BLACK);
}

#[test]
fn a_spanning_item_paints_across_its_lanes() {
    let f = render(
        "<div style='display:grid-lanes;grid-template-columns:60px 60px'>\
         <div class=r style='grid-column:span 2;height:20px'></div>\
         <div class=g style='height:20px'></div>\
         </div>",
    );
    // The item spans both lanes, so it paints over the whole 120 px.
    assert_eq!(px(&f, 10, 10), RED);
    assert_eq!(px(&f, 100, 10), RED);
    // The next item starts below it, in the first lane.
    assert_eq!(px(&f, 10, 30), GREEN);
    assert_eq!(px(&f, 70, 30), [255, 255, 255, 255]);
}

#[test]
fn fill_reverse_paints_from_the_bottom() {
    let f = render(
        "<div style='display:grid-lanes;grid-template-columns:100px;\
         grid-lanes-direction:column fill-reverse'>\
         <div class=r style='height:20px'></div>\
         <div class=g style='height:30px'></div>\
         </div>",
    );
    // The first item of the lane sits at the block end; the second follows it upwards.
    assert_eq!(px(&f, 10, 35), RED);
    assert_eq!(px(&f, 10, 10), GREEN);
}
