//! End to end, found with the WPT reftests (`tests/wpt`): a block hoisted out of a
//! `position: relative` inline element moves with the inline's offset, a positioned table row
//! group or row is a containing block for its out-of-flow descendants, and a sticky flex item
//! with an `auto` margin sticks.

use lodestone::{AllowAll, Engine, EngineConfig, Frame, Url, ViewConfig};

fn render(inner: &str) -> Frame {
    let engine = Engine::new(EngineConfig::default());
    let mut view = engine.create_view(
        ViewConfig {
            width: 300,
            height: 200,
            scale_factor: 1.0,
        },
        Box::new(AllowAll),
    );
    let html = format!("<!DOCTYPE html><style>body{{margin:0}}</style>{inner}");
    view.load_html(&html, Url::parse("https://example.test/").unwrap());
    view.render()
}

fn px(f: &Frame, x: u32, y: u32) -> [u8; 4] {
    let i = ((y * f.width + x) * 4) as usize;
    [f.rgba[i], f.rgba[i + 1], f.rgba[i + 2], f.rgba[i + 3]]
}

const WHITE: [u8; 4] = [255, 255, 255, 255];
const GREEN: [u8; 4] = [0, 128, 0, 255];

#[test]
fn a_block_inside_a_relative_inline_takes_the_inline_offset() {
    // The percentage insets of the span resolve against the 100x100 containing block; the
    // block takes the span's (100, 100) offset plus its own (-100, -100).
    let f = render(
        "<div style=\"width:100px;height:100px;background:red\">\
           <span style=\"position:relative;top:100%;left:100%\">\
             <div style=\"width:100px;height:100px;background:green;\
                         position:relative;top:-100px;left:-100px\"></div>\
           </span>\
         </div>",
    );
    for (x, y) in [(0, 0), (99, 0), (0, 99), (99, 99), (50, 50)] {
        assert_eq!(px(&f, x, y), GREEN, "({x}, {y})");
    }
    assert_eq!(px(&f, 100, 50), WHITE);
}

#[test]
fn a_positioned_row_group_is_a_containing_block() {
    let f = render(
        "<div style=\"position:relative;width:150px;height:200px\">\
           <div style=\"position:absolute;background:red;left:0;top:100px;\
                       width:50px;height:50px\"></div>\
           <table style=\"border-collapse:collapse\">\
             <tbody style=\"position:relative;top:50px\">\
               <tr><td style=\"padding:0;width:50px;height:50px\">\
                 <div style=\"position:absolute;top:50px;width:50px;height:50px;\
                             background:green\"></div>\
               </td></tr>\
             </tbody>\
           </table>\
         </div>",
    );
    // The tbody is at 50 after its offset; the absolute child's `top: 50px` is measured
    // from the tbody's padding box, so it covers the red indicator at 100..150.
    assert_eq!(px(&f, 25, 125), GREEN);
    assert_eq!(px(&f, 25, 75), WHITE);
}

#[test]
fn a_positioned_row_is_a_containing_block() {
    let f = render(
        "<div style=\"position:relative;width:150px;height:200px\">\
           <div style=\"position:absolute;background:red;left:100px;width:50px;height:50px\"></div>\
           <table style=\"border-collapse:collapse\">\
             <tbody>\
               <tr style=\"position:relative;left:50px\">\
                 <td style=\"padding:0;width:50px;height:50px\">\
                   <div style=\"position:absolute;left:50px;width:50px;height:50px;\
                               background:green\"></div>\
                 </td>\
               </tr>\
             </tbody>\
           </table>\
         </div>",
    );
    // The row is at 50 after its offset; the child's `left: 50px` is measured from the
    // row's padding box, so it covers the red indicator at 100..150.
    assert_eq!(px(&f, 125, 25), GREEN);
    assert_eq!(px(&f, 75, 25), WHITE);
}

#[test]
fn a_sticky_flex_item_with_an_auto_margin_sticks() {
    let f = render(
        "<div id=c style=\"width:100px;height:100px;overflow:hidden;background:red\">\
           <div style=\"display:flex;flex-direction:column;height:500px\">\
             <div style=\"width:100px;height:100px;background:green;position:sticky;\
                         margin-top:auto;bottom:0\"></div>\
           </div>\
         </div>",
    );
    // The `bottom: 0` constraint lifts the item from the end of the 500px flex box to the
    // bottom of the 100px scrollport; its auto top margin takes no room in that limit.
    assert_eq!(px(&f, 50, 10), GREEN);
    assert_eq!(px(&f, 50, 90), GREEN);
    assert_eq!(px(&f, 50, 150), WHITE);
}
