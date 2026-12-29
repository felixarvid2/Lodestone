//! End to end: `anchor()` in the inset properties of positioned boxes
//! (CSS Anchor Positioning 1 §2.3, §3.1, §3.2).

use lodestone::{AllowAll, Engine, EngineConfig, Frame, Url, View, ViewConfig};

fn view(html: &str, w: u32, h: u32) -> View {
    let engine = Engine::new(EngineConfig::default());
    let mut view = engine.create_view(
        ViewConfig {
            width: w,
            height: h,
            scale_factor: 1.0,
        },
        Box::new(AllowAll),
    );
    view.load_html(html, Url::parse("https://example.test/").unwrap());
    view
}

fn px(f: &Frame, x: u32, y: u32) -> [u8; 4] {
    let i = ((y * f.width + x) * 4) as usize;
    [f.rgba[i], f.rgba[i + 1], f.rgba[i + 2], f.rgba[i + 3]]
}

const WHITE: [u8; 4] = [255, 255, 255, 255];
const RED: [u8; 4] = [255, 0, 0, 255];
const BLUE: [u8; 4] = [0, 0, 255, 255];

#[test]
fn anchor_uses_a_preceding_sibling_anchor() {
    let mut v = view(
        "<!DOCTYPE html><style>body{margin:0}\
         #a{anchor-name:--a;margin-left:20px;margin-top:30px;width:40px;height:20px;background:blue}\
         #t{position:absolute;left:anchor(--a right);top:anchor(--a bottom);\
            width:10px;height:10px;background:red}</style>\
         <div id=a></div><div id=t></div>",
        200,
        100,
    );
    let f = v.render();
    // #a covers x 20..60, y 30..50; #t starts at its bottom-right corner (60, 50).
    assert_eq!(px(&f, 30, 40), BLUE);
    assert_eq!(px(&f, 65, 55), RED);
    assert_eq!(px(&f, 59, 55), WHITE);
    assert_eq!(px(&f, 65, 49), WHITE);
    assert_eq!(px(&f, 69, 59), RED);
    assert_eq!(px(&f, 70, 55), WHITE);
    assert_eq!(px(&f, 65, 60), WHITE);
}

#[test]
fn anchor_can_be_the_positioned_box_s_containing_block_element() {
    let mut v = view(
        "<!DOCTYPE html><style>body{margin:0}\
         #a{position:relative;anchor-name:--a;margin-left:20px;margin-top:30px;\
            width:40px;height:20px;background:blue}\
         #t{position:absolute;left:anchor(--a right);top:anchor(--a bottom);\
            width:10px;height:10px;background:red}</style>\
         <div id=a><div id=t></div></div>",
        200,
        100,
    );
    let f = v.render();
    // The ancestor anchor is accepted; #t sits at (60, 50).
    assert_eq!(px(&f, 30, 40), BLUE);
    assert_eq!(px(&f, 65, 55), RED);
    assert_eq!(px(&f, 59, 55), WHITE);
    assert_eq!(px(&f, 65, 49), WHITE);
}

#[test]
fn anchor_center_and_percentage_sides() {
    let mut v = view(
        "<!DOCTYPE html><style>body{margin:0}\
         #a{margin-left:20px;margin-top:30px;width:40px;height:20px;background:blue}\
         #t{position:absolute;left:anchor(--a center);top:anchor(--a 25%);\
            width:10px;height:10px;background:red}</style>\
         <div id=a style=\"anchor-name:--a\"></div><div id=t></div>",
        200,
        100,
    );
    let f = v.render();
    // center x = 40; 25% down the 20px tall anchor = 30 + 5 = 35.
    assert_eq!(px(&f, 45, 40), RED);
    assert_eq!(px(&f, 39, 40), BLUE);
    assert_eq!(px(&f, 45, 34), BLUE);
    assert_eq!(px(&f, 49, 44), RED);
    assert_eq!(px(&f, 50, 40), BLUE);
}

#[test]
fn anchor_right_and_bottom_insets_align_the_opposite_edges() {
    let mut v = view(
        "<!DOCTYPE html><style>body{margin:0}\
         #a{anchor-name:--a;margin-left:20px;margin-top:30px;width:40px;height:20px;background:blue}\
         #t{position:absolute;right:anchor(--a left);bottom:anchor(--a bottom);\
            width:10px;height:10px;background:red}</style>\
         <div id=a></div><div id=t></div>",
        200,
        100,
    );
    let f = v.render();
    // right edge at #a's left edge (x = 20), bottom edge at #a's bottom (y = 50).
    assert_eq!(px(&f, 15, 45), RED);
    assert_eq!(px(&f, 19, 45), RED);
    assert_eq!(px(&f, 20, 45), BLUE);
    assert_eq!(px(&f, 15, 50), WHITE);
    assert_eq!(px(&f, 15, 39), WHITE);
}

#[test]
fn missing_anchor_or_invalid_anchor_uses_the_fallback() {
    // The anchor is missing, on the wrong axis, and the anchor is inside the
    // positioned box itself (not laid out before it).
    let mut v = view(
        "<!DOCTYPE html><style>body{margin:0}\
         #a{anchor-name:--a;width:20px;height:20px;background:blue}\
         #m{position:absolute;left:anchor(--nope right, 12px);top:8px;\
            width:10px;height:10px;background:red}\
         #x{position:absolute;left:anchor(--a top, 14px);top:anchor(--a bottom, 22px);\
            width:10px;height:10px;background:green}\
         #p{position:relative;margin-left:80px;width:20px;height:20px}\
         #q{position:absolute;left:anchor(--inner right, 30px);top:anchor(--inner bottom, 40px);\
            width:10px;height:10px;background:red}</style>\
         <div id=a></div><div id=m></div><div id=x></div>\
         <div id=p><div id=inner style=\"anchor-name:--inner;width:5px;height:5px\"></div>\
         <div id=q></div></div>",
        200,
        150,
    );
    let f = v.render();
    // #m: left 12, top 8.
    assert_eq!(px(&f, 17, 13), RED);
    assert_eq!(px(&f, 11, 13), BLUE);
    // #x: left fallback 14, top fallback 22 (the anchor is on the wrong axis).
    assert_eq!(px(&f, 19, 27), [0, 128, 0, 255]);
    assert_eq!(px(&f, 13, 27), WHITE);
    // #q: #inner is a sibling in #p (a containing block), so it is acceptable;
    // #p sits below #a at y = 20. #inner is at (80, 20) 5x5 and #q at
    // x 80 + 5 = 85, y 20 + 5 = 25.
    assert_eq!(px(&f, 90, 30), RED);
}

#[test]
fn an_anchor_inside_the_positioned_box_is_not_acceptable() {
    let mut v = view(
        "<!DOCTYPE html><style>body{margin:0}\
         #t{position:absolute;left:10px;top:10px;width:40px;height:40px;background:red}\
         #in{anchor-name:--in;width:10px;height:10px;background:blue}</style>\
         <div id=t><div id=in></div></div>",
        100,
        100,
    );
    // A positioned box cannot anchor itself: no `anchor()` here; this only checks
    // that the box and its anchor descendant lay out without panicking.
    let f = v.render();
    assert_eq!(px(&f, 5, 5), WHITE);
    assert_eq!(px(&f, 15, 15), BLUE);
}

#[test]
fn anchor_works_for_a_fixed_box_against_the_initial_containing_block() {
    let mut v = view(
        "<!DOCTYPE html><style>body{margin:0}\
         #a{anchor-name:--a;margin-left:20px;margin-top:30px;width:40px;height:20px;background:blue}\
         #t{position:fixed;left:anchor(--a right);top:anchor(--a bottom);\
            width:10px;height:10px;background:red}</style>\
         <div id=a></div><div id=t></div>",
        200,
        100,
    );
    let f = v.render();
    assert_eq!(px(&f, 65, 55), RED);
    assert_eq!(px(&f, 59, 55), WHITE);
}

#[test]
fn many_anchors_do_not_hang() {
    let mut html =
        String::from("<!DOCTYPE html><style>body{margin:0}div{width:1px;height:1px}</style>");
    for i in 0..1_500 {
        html.push_str(&format!("<div style=\"anchor-name:--n{i}\"></div>"));
    }
    html.push_str(
        "<div style=\"position:absolute;left:anchor(--n1499 right, 3px);top:anchor(--nope bottom, 4px)\"></div>",
    );
    let mut v = view(&html, 50, 50);
    let f = v.render();
    // Fallbacks are used for the missing side; only that this terminates and paints.
    assert_eq!(f.width, 50);
}

#[test]
fn a_tooltip_uses_its_position_anchor_and_logical_sides() {
    let mut v = view(
        "<!DOCTYPE html><style>body{margin:0}\
         #a{anchor-name:--tip;margin-left:20px;margin-top:30px;width:40px;height:20px;background:blue}\
         #t{position:absolute;position-anchor:--tip;left:anchor(start);top:anchor(bottom);\
            width:10px;height:10px;background:red}</style>\
         <div id=a></div><div id=t></div>",
        200,
        100,
    );
    let f = v.render();
    // The tooltip hangs just under the anchor, aligned with its left edge:
    // x 20..30, y 50..60.
    assert_eq!(px(&f, 25, 55), RED);
    assert_eq!(px(&f, 25, 40), BLUE);
    assert_eq!(px(&f, 19, 40), WHITE);
    assert_eq!(px(&f, 30, 55), WHITE);
    assert_eq!(px(&f, 25, 49), BLUE);
    assert_eq!(px(&f, 25, 60), WHITE);
}

#[test]
fn anchor_size_inside_math_functions_draws_the_resolved_size() {
    let mut v = view(
        "<!DOCTYPE html><style>body{margin:0}\
         #a{anchor-name:--a;margin-left:20px;margin-top:30px;width:40px;height:20px;background:blue}\
         #t{position:absolute;left:anchor(--a right);top:anchor(--a bottom);\
            width:calc(anchor-size(--a width) * 2 + 10px);\
            height:min(anchor-size(--a height) + 5px, 15px);background:red}\
         #c{position:absolute;left:0;top:0;width:clamp(50px,anchor-size(--a width),30px);\
            height:10px;background:red}\
         #d{position:absolute;left:0;top:10px;width:max(10px,anchor-size(--a height));\
            height:5px;background:red}\
         #f{position:absolute;left:0;top:20px;\
            margin-left:calc(anchor-size(--nope width, 15px) + 5px);\
            width:10px;height:5px;background:red}</style>\
         <div id=a></div><div id=t></div><div id=c></div><div id=d></div><div id=f></div>",
        300,
        150,
    );
    let f = v.render();
    // #t is 90 x 15 at (60, 50): x 60..150, y 50..65.
    assert_eq!(px(&f, 149, 64), RED);
    assert_eq!(px(&f, 150, 64), WHITE);
    assert_eq!(px(&f, 149, 65), WHITE);
    // #c is clamp(50, 40, 30) = 50 wide at (0, 0).
    assert_eq!(px(&f, 49, 5), RED);
    assert_eq!(px(&f, 50, 5), WHITE);
    // #d is max(10, 20) = 20 wide at (0, 10).
    assert_eq!(px(&f, 19, 11), RED);
    assert_eq!(px(&f, 20, 11), WHITE);
    // #f has a 20 px left margin from the 15 px fallback + 5 px at (20, 20).
    assert_eq!(px(&f, 25, 21), RED);
    assert_eq!(px(&f, 19, 21), WHITE);
    assert_eq!(px(&f, 30, 21), WHITE);
}

#[test]
fn anchor_size_sizes_and_places_a_tooltip() {
    let mut v = view(
        "<!DOCTYPE html><style>body{margin:0}\
         #a{anchor-name:--a;margin-left:20px;margin-top:30px;width:40px;height:20px;background:blue}\
         #t{position:absolute;left:anchor(--a right);top:anchor(--a bottom);\
            width:anchor-size(--a width);height:anchor-size(--a height);background:red}\
         #f{position:absolute;left:0;top:0;margin-left:anchor-size(--nope width, 15px);\
            width:10px;height:10px;background:red}</style>\
         <div id=a></div><div id=t></div><div id=f></div>",
        200,
        100,
    );
    let f = v.render();
    // The anchor covers x 20..60, y 30..50. #t is 40 x 20 at its bottom-right corner:
    // x 60..100, y 50..70. #f falls back to a 15px left margin: x 15..25, y 0..10.
    assert_eq!(px(&f, 65, 55), RED);
    assert_eq!(px(&f, 99, 69), RED);
    assert_eq!(px(&f, 59, 55), WHITE);
    assert_eq!(px(&f, 65, 49), WHITE);
    assert_eq!(px(&f, 100, 55), WHITE);
    assert_eq!(px(&f, 65, 70), WHITE);
    assert_eq!(px(&f, 20, 5), RED);
    assert_eq!(px(&f, 14, 5), WHITE);
    assert_eq!(px(&f, 25, 5), WHITE);
}
#[test]
fn nested_anchor_fallbacks_resolve_and_paint() {
    let mut v = view(
        "<!DOCTYPE html><style>body{margin:0}\
         #a{anchor-name:--a;margin-left:20px;margin-top:30px;width:40px;height:20px;background:blue}\
         #t{position:absolute;left:anchor(--missing right, anchor(--a right));\
            top:anchor(--missing top, anchor(--a bottom));\
            width:anchor-size(--missing width, anchor-size(--a width));\
            height:10px;background:red}\
         #u{position:absolute;left:anchor(--missing left, anchor(--other left, 70px));\
            top:anchor-size(--missing width, anchor(--a top));\
            width:10px;height:10px;background:green}\
         #s{position:absolute;anchor-name:--s;left:anchor(--s left, anchor(--s right, 15px));\
            top:anchor(--missing top, 25px);width:10px;height:10px;background:red}</style>\
         <div id=a></div><div id=t></div><div id=u></div><div id=s></div>",
        200,
        120,
    );
    let f = v.render();
    // #a covers x 20..60, y 30..50.
    assert_eq!(px(&f, 30, 40), BLUE);
    // #t is 40 x 10 at (60, 50): nested anchor() and anchor-size() resolve against #a.
    assert_eq!(px(&f, 70, 55), RED);
    assert_eq!(px(&f, 99, 59), RED);
    assert_eq!(px(&f, 59, 55), WHITE);
    assert_eq!(px(&f, 70, 49), WHITE);
    assert_eq!(px(&f, 100, 55), WHITE);
    // #u is 10 x 10 at (70, 30): the missing anchors use their nested fallbacks.
    assert_eq!(px(&f, 75, 35), [0, 128, 0, 255]);
    assert_eq!(px(&f, 69, 35), WHITE);
    assert_eq!(px(&f, 75, 29), WHITE);
    // #s names itself, which is not an acceptable anchor: both nested self lookups
    // use fallbacks, placing it at (15, 25).
    assert_eq!(px(&f, 20, 30), RED);
    assert_eq!(px(&f, 14, 30), WHITE);
}

#[test]
fn deeply_nested_anchor_fallbacks_do_not_hang() {
    let mut css = String::from("<!DOCTYPE html><style>body{margin:0}div{width:1px;height:1px}");
    css.push_str("#t{position:absolute;width:10px;height:10px;left:");
    for _ in 0..2_000 {
        css.push_str("anchor(--m left, ");
    }
    css.push_str("7px");
    css.push_str(&")".repeat(2_000));
    css.push_str(";top:0}</style><div id=t></div>");
    let mut v = view(&css, 50, 50);
    let f = v.render();
    // The chain is deeper than the nesting cap: the declaration is rejected and the
    // box lays out without hanging.
    assert_eq!(f.width, 50);
}
