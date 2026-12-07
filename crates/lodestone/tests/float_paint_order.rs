//! End to end: floats paint above the in-flow blocks that follow them and below the inline
//! content (CSS 2.1 Appendix E, steps 4, 5 and 7); hit testing follows the same order.

use lodestone::{AllowAll, Engine, EngineConfig, Frame, HitTestResult, Url, View, ViewConfig};

fn view(html: &str) -> View {
    let engine = Engine::new(EngineConfig::default());
    let mut view = engine.create_view(
        ViewConfig {
            width: 200,
            height: 200,
            scale_factor: 1.0,
        },
        Box::new(AllowAll),
    );
    view.load_html(html, Url::parse("https://example.test/").unwrap());
    view
}

fn render(html: &str) -> Frame {
    view(html).render()
}

fn px(f: &Frame, x: u32, y: u32) -> [u8; 3] {
    let i = ((y * f.width + x) * 4) as usize;
    [f.rgba[i], f.rgba[i + 1], f.rgba[i + 2]]
}

fn name(r: Option<HitTestResult>) -> String {
    let r = r.expect("a hit");
    r.id.unwrap_or(r.tag)
}

const RED: [u8; 3] = [255, 0, 0];
const BLUE: [u8; 3] = [0, 0, 255];
const GREEN: [u8; 3] = [0, 128, 0];
const WHITE: [u8; 3] = [255, 255, 255];

const HEAD: &str = "<!DOCTYPE html><style>body{margin:0;background:#fff}\
                    #f{float:left;width:50px;height:50px;background:red}</style>";

#[test]
fn a_float_paints_above_the_background_of_a_later_block() {
    let html =
        format!("{HEAD}<div id=f></div><div id=b style='height:100px;background:blue'></div>");
    let f = render(&html);
    assert_eq!(px(&f, 25, 25), RED);
    assert_eq!(px(&f, 75, 25), BLUE);
    assert_eq!(px(&f, 25, 75), BLUE);
    let v = view(&html);
    assert_eq!(name(v.hit_test(25.0, 25.0)), "f");
    assert_eq!(name(v.hit_test(75.0, 25.0)), "b");
}

#[test]
fn text_of_a_later_block_paints_above_the_float_and_is_hit_first() {
    // The float is red; its negative right margin lets the block's white text run under it. The
    // glyphs stay visible over the red, so some pixel inside the float's area is neither red
    // nor blue.
    let html = format!(
        "{HEAD}<div id=f style='margin-right:-50px'></div>\
         <div id=b style='height:100px;background:blue;color:#fff;font:40px sans-serif'>HHHH</div>"
    );
    let f = render(&html);
    let mut text = 0;
    for y in 0..50 {
        for x in 0..50 {
            let p = px(&f, x, y);
            if p != RED && p != BLUE {
                text += 1;
            }
        }
    }
    assert!(text > 20, "glyphs over the float: {text}");
    // The background of the block is below the float.
    assert_eq!(px(&f, 49, 49), RED);
    // The text of the block is hit before the float.
    let v = view(&html);
    assert_eq!(name(v.hit_test(25.0, 10.0)), "b");
    assert_eq!(name(v.hit_test(25.0, 49.0)), "f");
}

#[test]
fn a_float_with_a_positioned_box_inside_paints_the_box_in_the_parent_context() {
    // The relative box inside the float paints in the layer 0 step of the root: above a later
    // positioned sibling is not required, but above the later block and the float itself.
    let html = format!(
        "{HEAD}<div id=f><div id=p style='position:relative;left:30px;width:40px;height:20px;\
         background:green'></div></div>\
         <div id=b style='height:100px;background:blue'></div>"
    );
    let f = render(&html);
    assert_eq!(px(&f, 25, 40), RED);
    // Green sticks out of the float over the later block's background.
    assert_eq!(px(&f, 60, 10), GREEN);
    assert_eq!(px(&f, 40, 10), GREEN);
    assert_eq!(px(&f, 60, 30), BLUE);
}

#[test]
fn nested_floats_paint_inside_their_float_in_tree_order() {
    let html = "<!DOCTYPE html><style>body{margin:0}\
                #o{float:left;width:80px;height:80px;background:red}\
                #i{float:left;width:30px;height:30px;background:green}</style>\
                <div id=o><div id=i></div></div>\
                <div id=b style='height:100px;background:blue'></div>";
    let f = render(html);
    assert_eq!(px(&f, 10, 10), GREEN);
    assert_eq!(px(&f, 60, 60), RED);
    assert_eq!(px(&f, 100, 60), BLUE);
}

#[test]
fn a_float_inside_an_overflow_hidden_block_is_clipped_but_above_later_blocks() {
    let html = "<!DOCTYPE html><style>body{margin:0}\
                #c{overflow:hidden;width:100px;height:30px}\
                #f{float:left;width:60px;height:60px;background:red}</style>\
                <div id=c><div id=f></div></div>\
                <div style='height:100px;margin-top:-30px;background:blue'></div>";
    let f = render(html);
    // The later block overlaps the clipping block (negative margin). Inside the clip the float
    // is above it.
    assert_eq!(px(&f, 30, 15), RED);
    assert_eq!(px(&f, 150, 15), BLUE);
    // Below the clip the float is cut off: the later block's background shows.
    assert_eq!(px(&f, 30, 45), BLUE);
}

#[test]
fn a_float_inside_an_inline_block_stays_inside_it() {
    let html = "<!DOCTYPE html><style>body{margin:0}\
                #ib{display:inline-block;width:80px;height:80px;background:green}\
                #f{float:left;width:30px;height:30px;background:red}</style>\
                <div><span id=ib><div id=f></div></span></div>\
                <div id=b style='height:100px;background:blue'></div>";
    let f = render(html);
    assert_eq!(px(&f, 10, 10), RED);
    assert_eq!(px(&f, 60, 10), GREEN);
}

#[test]
fn a_float_in_a_table_cell_paints_above_the_next_row() {
    let html = "<!DOCTYPE html><style>body{margin:0}table{border-spacing:0}\
                td{padding:0;width:100px;height:20px}\
                #f{float:left;width:40px;height:60px;margin-bottom:-40px;background:red}</style>\
                <table><tr><td id=a style='background:green'><div id=f></div></td></tr>\
                <tr><td id=c style='background:blue'></td></tr></table>";
    let f = render(html);
    // The float hangs out of its cell over the second row, above that row's background.
    assert_eq!(px(&f, 20, 10), RED);
    assert_eq!(px(&f, 20, 30), RED);
    assert_eq!(px(&f, 70, 30), BLUE);
    assert_eq!(px(&f, 150, 10), WHITE);
}
