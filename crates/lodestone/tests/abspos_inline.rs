//! End to end, on painted pixels: the static position of out-of-flow boxes among inline content
//! (CSS 2.1 §10.6.4), the containing block formed by a `position: relative` inline element
//! (CSS 2.1 §10.1), a positioned root element, and the static position of a flex container's
//! out-of-flow child (CSS Flexbox 1 §4.1).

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
const BLUE: [u8; 4] = [0, 0, 255, 255];
const WHITE: [u8; 4] = [255, 255, 255, 255];

/// The `(min, max)` x of the red pixels of row `y`, if any.
fn red_span(f: &Frame, y: u32) -> Option<(u32, u32)> {
    let xs: Vec<u32> = (0..f.width).filter(|&x| px(f, x, y) == RED).collect();
    Some((*xs.first()?, *xs.last()?))
}

/// The `(min, max)` y of the red pixels of column `x`, if any.
fn red_rows(f: &Frame, x: u32) -> Option<(u32, u32)> {
    let ys: Vec<u32> = (0..f.height).filter(|&y| px(f, x, y) == RED).collect();
    Some((*ys.first()?, *ys.last()?))
}

const LINE: &str = "body{margin:0}\
    #c{width:100px;font-size:0;line-height:0}\
    .w{display:inline-block;width:30px;height:10px;background:#0f0}\
    #a{position:absolute;width:10px;height:10px;background:#f00}";

#[test]
fn an_inline_level_box_is_at_the_pen_position_on_the_line() {
    // `display: inline` as specified: it stays on the line, after the 30px box.
    let f = render(&format!(
        "<!DOCTYPE html><style>{LINE}#a{{display:inline}}</style>\
         <div id=c><span class=w></span><div id=a></div></div>"
    ));
    assert_eq!(red_span(&f, 5), Some((30, 39)));
    assert_eq!(red_rows(&f, 35), Some((0, 9)));
}

#[test]
fn a_block_level_box_is_below_the_line_it_follows() {
    let f = render(&format!(
        "<!DOCTYPE html><style>{LINE}</style>\
         <div id=c><span class=w></span><div id=a></div><span class=w></span></div>"
    ));
    // Left edge of the container, top at the bottom of the (10px) line.
    assert_eq!(red_span(&f, 15), Some((0, 9)));
    assert_eq!(px(&f, 5, 9), [0, 255, 0, 255]);
    assert_eq!(red_rows(&f, 5), Some((10, 19)));
}

#[test]
fn a_box_before_the_content_is_where_the_content_starts() {
    let f = render(&format!(
        "<!DOCTYPE html><style>{LINE}#a{{display:inline}}</style>\
         <div id=c> <div id=a></div> <span class=w></span></div>"
    ));
    assert_eq!(red_span(&f, 5), Some((0, 9)));
    // The marker takes no space: no line, no height of its own.
    let g = render(&format!(
        "<!DOCTYPE html><style>{LINE}#c{{background:#00f}}</style><div id=c><div id=a></div></div>\
         <p style='margin:0;height:5px;background:#0f0'></p>"
    ));
    assert_eq!(px(&g, 50, 2), [0, 255, 0, 255]);
}

#[test]
fn a_relative_inline_element_is_the_containing_block() {
    // The span's padding box starts after the 30px box; `left: 0; top: 0` is its corner (the
    // block container's padding box would put the box at x = 0).
    let f = render(&format!(
        "<!DOCTYPE html><style>{LINE}\
         #s{{position:relative;font-size:16px;line-height:20px}}\
         #a{{left:0;top:0}}</style>\
         <div id=c><span class=w></span><span id=s><span class=w \
         style='width:40px'></span><div id=a></div></span></div>"
    ));
    let rows = red_rows(&f, 32).expect("the box is painted");
    assert_eq!(red_span(&f, rows.0), Some((30, 39)));
    assert_eq!(px(&f, 29, rows.0), WHITE);
}

#[test]
fn a_relative_inline_element_split_over_lines_spans_first_to_last_fragment() {
    // Start edge of the first fragment (x = 20, line 1) to the end edge of the last (x = 50,
    // line 2), CSS 2.1 §10.1.
    let f = render(
        "<!DOCTYPE html><style>body{margin:0}\
         #c{width:60px;font-size:0;line-height:0}\
         .w{display:inline-block;height:10px;background:#0f0;width:20px}\
         #s{position:relative}\
         #a{position:absolute;left:0;right:0;top:0;height:5px;background:#f00}</style>\
         <div id=c><span class=w></span><span id=s>\
         <span class=w></span><span class=w></span><span class=w style='width:50px'></span>\
         <div id=a></div></span></div>",
    );
    let rows = red_rows(&f, 30).expect("the box is painted");
    assert_eq!(red_span(&f, rows.0), Some((20, 49)));
}

#[test]
fn a_positioned_root_element_is_laid_out_against_the_viewport() {
    let f = render(
        "<!DOCTYPE html><html style='position:absolute;left:20px;top:10px;width:40px;\
         height:30px;border:2px solid #00f'><body style='margin:0'></body></html>",
    );
    // Border box x 20..64, y 10..44.
    assert_eq!(px(&f, 19, 10), WHITE);
    assert_eq!(px(&f, 20, 10), BLUE);
    assert_eq!(px(&f, 63, 20), BLUE);
    assert_eq!(px(&f, 64, 20), WHITE);
    assert_eq!(px(&f, 30, 43), BLUE);
    assert_eq!(px(&f, 30, 44), WHITE);
    assert_eq!(px(&f, 30, 20), WHITE);
}

#[test]
fn a_relative_root_element_is_a_containing_block() {
    let f = render(
        "<!DOCTYPE html><html style='position:relative;height:50px'>\
         <body style='margin:0'><div style='position:absolute;bottom:0;width:10px;\
         height:10px;background:#f00'></div></body></html>",
    );
    assert_eq!(red_rows(&f, 5), Some((40, 49)));
}

#[test]
fn a_flex_containers_child_is_placed_as_its_sole_item() {
    let f = render(
        "<!DOCTYPE html><style>body{margin:0}\
         #f{display:flex;justify-content:center;align-items:center;position:relative;\
         width:100px;height:50px}\
         #a{position:absolute;width:20px;height:10px;background:#f00}</style>\
         <div id=f><div id=a></div></div>",
    );
    assert_eq!(red_span(&f, 25), Some((40, 59)));
    assert_eq!(red_rows(&f, 50), Some((20, 29)));
}

#[test]
fn a_flex_containers_child_follows_flex_end_and_reversal() {
    let f = render(
        "<!DOCTYPE html><style>body{margin:0}\
         #f{display:flex;flex-direction:row-reverse;align-items:flex-end;position:relative;\
         width:100px;height:50px}\
         #a{position:absolute;width:20px;height:10px;background:#f00}</style>\
         <div id=f><div id=a></div></div>",
    );
    // Main axis reversed: `flex-start` is the right edge. Cross axis: the bottom.
    assert_eq!(red_span(&f, 45), Some((80, 99)));
    assert_eq!(red_rows(&f, 90), Some((40, 49)));
}

#[test]
fn a_flex_containers_child_with_offsets_ignores_the_alignment() {
    let f = render(
        "<!DOCTYPE html><style>body{margin:0}\
         #f{display:flex;justify-content:center;align-items:center;position:relative;\
         width:100px;height:50px}\
         #a{position:absolute;left:0;top:0;width:20px;height:10px;background:#f00}</style>\
         <div id=f><div id=a></div></div>",
    );
    assert_eq!(red_span(&f, 5), Some((0, 19)));
    assert_eq!(red_rows(&f, 5), Some((0, 9)));
}

#[test]
fn same_coloured_solid_borders_have_no_seam_at_the_corners() {
    let f = render(
        "<!DOCTYPE html><style>body{margin:0}\
         #a{width:20px;height:20px;border:solid #00f;border-width:7px 3px 5px 9px}</style>\
         <div id=a></div>",
    );
    for (x, y) in [
        (4, 3),
        (5, 4),
        (8, 6),
        (0, 0),
        (31, 0),
        (0, 31),
        (31, 31),
        (27, 3),
        (4, 28),
    ] {
        assert_eq!(px(&f, x, y)[..3], BLUE[..3], "({x}, {y})");
    }
}

#[test]
fn thousands_of_out_of_flow_boxes_and_relative_spans_in_one_line_stay_fast() {
    // Hostile input: every box is a marker, and every relative span a containing block.
    let mut body = String::new();
    for _ in 0..3000 {
        body.push_str("<span style='position:relative'>x<div class=a></div></span>");
    }
    let start = std::time::Instant::now();
    let f = render(&format!(
        "<!DOCTYPE html><style>.a{{position:absolute;width:1px;height:1px}}</style>\
         <div>{body}</div>"
    ));
    assert_eq!(f.width, 100);
    assert!(start.elapsed() < std::time::Duration::from_secs(20));
}

/// An `inline-block` that is not positioned is no containing block: the boxes in it are placed
/// against the positioned box around it, or against the relative inline element it is in, and
/// stay where they would have been without offsets.
#[test]
fn an_inline_block_passes_its_absolute_boxes_on() {
    let page = |outer: &str, block: &str, offset: &str| {
        render(&format!(
            "<!DOCTYPE html><style>body{{margin:0;font:10px/20px monospace}}\
             div{{position:relative;padding-left:20px;width:60px}}\
             b{{display:inline-block;width:30px;height:20px;{block}}}\
             i{{position:absolute;width:5px;height:5px;background:red;{offset}}}</style>\
             <div><span style='{outer}'><b><i></i></b></span></div>"
        ))
    };
    assert_eq!(red_span(&page("", "", "left:0;top:0"), 2), Some((0, 4)));
    assert_eq!(red_span(&page("", "", "right:0;top:0"), 2), Some((75, 79)));
    assert_eq!(
        red_span(&page("", "display:inline-flex", "left:0"), 2),
        Some((0, 4))
    );
    let relative = page("position:relative", "", "right:0");
    assert_eq!(red_span(&relative, 2), Some((45, 49)), "the inline element");
    let own = page("", "position:relative", "right:0");
    assert_eq!(red_span(&own, 2), Some((45, 49)), "its own when positioned");
    assert_eq!(red_span(&page("", "", ""), 2), Some((20, 24)), "static");
    // A clipping box that is not the containing block does not clip.
    let out = page("", "overflow:hidden", "left:0;top:30px");
    assert_eq!(red_span(&out, 32), Some((0, 4)));
}
