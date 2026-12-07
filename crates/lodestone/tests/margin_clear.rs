//! End to end: block-flow fixes found with the WPT `margin-padding-clear`, `floats-clear` and
//! `normal-flow` reftests, checked on painted pixels. Every box sits on whole pixels (fixed
//! sizes and margins, no text), so the colours are exact.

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
const BLUE: [u8; 4] = [0, 0, 255, 255];
const GREEN: [u8; 4] = [0, 128, 0, 255];

/// Whether every pixel of `x0..x1` x `y0..y1` is `colour`.
fn solid(f: &Frame, (x0, x1): (u32, u32), (y0, y1): (u32, u32), colour: [u8; 4]) -> bool {
    (y0..y1).all(|y| (x0..x1).all(|x| px(f, x, y) == colour))
}

#[test]
fn a_float_holding_only_a_float_is_as_big_as_the_inner_float() {
    // The outer float shrinks to fit: as wide as the inner float (100) and as tall as its
    // margin box (30 + 30). Before the fix its width was 0 and nothing was painted.
    let f = render(
        "<!DOCTYPE html><style>body{margin:0}\
         .o{float:left;background:#00f}\
         .i{float:left;width:100px;height:30px;margin-bottom:30px;background:#fff}</style>\
         <div class=o><div class=i></div></div>",
    );
    assert!(solid(&f, (0, 100), (0, 30), WHITE), "inner float on top");
    assert!(solid(&f, (0, 100), (30, 60), BLUE), "outer float below it");
    assert!(
        solid(&f, (100, 200), (0, 60), WHITE),
        "nothing to the right"
    );
}

#[test]
fn floats_in_a_shrink_to_fit_float_sit_side_by_side_in_its_width() {
    let f = render(
        "<!DOCTYPE html><style>body{margin:0}\
         .o{float:left;background:#00f}\
         .a,.b{float:left;height:20px}.a{width:60px;background:#008000}\
         .b{width:40px;background:#008000;margin-left:0}</style>\
         <div class=o><div class=a></div><div class=b></div></div>",
    );
    // 60 + 40 side by side in one 100px row (not stacked in a 60px column).
    assert!(solid(&f, (0, 100), (0, 20), GREEN));
    assert!(solid(&f, (0, 100), (20, 40), WHITE));
}

#[test]
fn an_over_constrained_block_in_an_rtl_container_sits_against_the_right_edge() {
    // 100px wide container, `rtl`; the child is 60px with 10px margins on both sides, so its
    // left margin gives way: the box ends 10px from the right edge (x = 30..90).
    let f = render(
        "<!DOCTYPE html><style>body{margin:0}\
         .o{direction:rtl;width:100px}\
         .c{direction:ltr;width:60px;height:20px;margin:0 10px;background:#00f}</style>\
         <div class=o><div class=c></div></div>",
    );
    assert!(solid(&f, (0, 30), (0, 20), WHITE));
    assert!(solid(&f, (30, 90), (0, 20), BLUE));
    assert!(solid(&f, (90, 100), (0, 20), WHITE));
}

#[test]
fn an_over_constrained_block_in_an_ltr_container_keeps_its_left_margin() {
    let f = render(
        "<!DOCTYPE html><style>body{margin:0}\
         .o{width:100px}\
         .c{width:60px;height:20px;margin:0 10px;background:#00f}</style>\
         <div class=o><div class=c></div></div>",
    );
    assert!(solid(&f, (0, 10), (0, 20), WHITE));
    assert!(solid(&f, (10, 70), (0, 20), BLUE));
    assert!(solid(&f, (70, 100), (0, 20), WHITE));
}
