//! End to end: positioned boxes with the same `z-index` paint in document tree order, although
//! layout appends out-of-flow boxes after the in-flow siblings (CSS 2.1 Appendix E, step 8).
//! Each case overlaps two or more boxes at (50, 50) and checks the pixel and the hit-test result.

use lodestone::{AllowAll, Engine, EngineConfig, Frame, Url, View, ViewConfig};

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

fn px(f: &Frame, x: u32, y: u32) -> [u8; 4] {
    let i = ((y * f.width + x) * 4) as usize;
    [f.rgba[i], f.rgba[i + 1], f.rgba[i + 2], f.rgba[i + 3]]
}

const RED: [u8; 4] = [255, 0, 0, 255];
const BLUE: [u8; 4] = [0, 0, 255, 255];
const LIME: [u8; 4] = [0, 255, 0, 255];

/// The pixel and the hit element id at (50, 50) of `body` (boxes of 100x100 at 0,0 by default).
fn top(body: &str) -> ([u8; 4], String) {
    let mut v = view(&format!(
        "<!DOCTYPE html><style>body{{margin:0}}div{{width:100px;height:100px;top:0;left:0}}\
         .a{{position:absolute}}.r{{position:relative}}.r,.s{{margin-bottom:-100px}}.f{{position:fixed}}\
         .s{{position:sticky}}.red{{background:#f00}}.blue{{background:#00f}}\
         .lime{{background:#0f0}}</style>{body}"
    ));
    let frame = v.render();
    let hit = v.hit_test(50.0, 50.0).map(|h| h.id.unwrap_or(h.tag));
    (px(&frame, 50, 50), hit.unwrap_or_default())
}

#[test]
fn absolute_before_relative_sibling_paints_below_it() {
    // The WPT failure: absolute first in the tree, relative later; the relative box wins.
    let (p, hit) = top("<div class='a red' id=x></div><div class='r lime' id=y></div>");
    assert_eq!((p, hit.as_str()), (LIME, "y"));
}

#[test]
fn relative_before_absolute_sibling_paints_below_it() {
    let (p, hit) = top("<div class='r lime' id=x></div><div class='a red' id=y></div>");
    assert_eq!((p, hit.as_str()), (RED, "y"));
}

#[test]
fn absolute_before_a_later_absolute_sibling_keeps_tree_order() {
    let (p, hit) = top("<div class='a red' id=x></div><div class='a blue' id=y></div>");
    assert_eq!((p, hit.as_str()), (BLUE, "y"));
}

#[test]
fn absolute_in_the_middle_of_three_positioned_siblings() {
    let (p, hit) = top(
        "<div class='r red' id=x></div><div class='a blue' id=y></div>\
         <div class='r lime' id=z></div>",
    );
    assert_eq!((p, hit.as_str()), (LIME, "z"));
}

#[test]
fn static_siblings_stay_below_every_positioned_box() {
    // A later in-flow box does not cover an earlier absolute one.
    let (p, hit) = top("<div class='a red' id=x></div><div class=lime id=y></div>");
    assert_eq!((p, hit.as_str()), (RED, "x"));
}

#[test]
fn absolute_inside_relative_inside_absolute() {
    // outer (absolute) > mid (relative) > inner (absolute); `late` is a relative sibling of
    // outer that comes after it in the tree and paints over everything inside outer.
    let (p, hit) = top("<div class='a red' id=outer><div class='r blue' id=mid>\
         <div class='a red' id=inner></div></div></div>\
         <div class='r lime' id=late></div>");
    assert_eq!((p, hit.as_str()), (LIME, "late"));
    // Without the later sibling the innermost box is on top.
    let (p, hit) = top("<div class='a blue' id=outer><div class='r blue' id=mid>\
         <div class='a red' id=inner></div></div></div>");
    assert_eq!((p, hit.as_str()), (RED, "inner"));
}

#[test]
fn descendants_of_an_earlier_positioned_box_stay_below_a_later_one() {
    // `deep` is an absolute box inside the relative box `first`; both belong to the root
    // context and come before `second` in the tree.
    let (p, hit) = top(
        "<div class='r red' id=first><div class='a blue' id=deep></div></div>\
         <div class='r lime' id=second></div>",
    );
    assert_eq!((p, hit.as_str()), (LIME, "second"));
}

#[test]
fn fixed_before_relative_sibling() {
    let (p, hit) = top("<div class='f red' id=x></div><div class='r lime' id=y></div>");
    assert_eq!((p, hit.as_str()), (LIME, "y"));
    let (p, hit) = top("<div class='r lime' id=x></div><div class='f red' id=y></div>");
    assert_eq!((p, hit.as_str()), (RED, "y"));
}

#[test]
fn sticky_and_absolute_in_tree_order() {
    let (p, hit) = top("<div class='a red' id=x></div><div class='s lime' id=y></div>");
    assert_eq!((p, hit.as_str()), (LIME, "y"));
    // A sticky box paints at its place in the tree, below a later absolute box.
    let (p, hit) = top(
        "<div class='s lime' id=x style='margin-bottom:-100px'></div>\
         <div class='a red' id=y></div>",
    );
    assert_eq!((p, hit.as_str()), (RED, "y"));
}

#[test]
fn negative_z_index_goes_below_in_flow_content_whatever_the_tree_order() {
    let (p, hit) = top(
        "<div class='r red' style='z-index:-1' id=x></div><div class=lime id=y></div>\
         <div class='a blue' style='z-index:-1' id=z></div>",
    );
    // Both layers are below the in-flow box.
    assert_eq!((p, hit.as_str()), (LIME, "y"));
    // Of two negative layers with the same z-index the later one in the tree wins (pixels only:
    // a hit test finds `body`, whose in-flow step is above the negative layers).
    let (p, _) = top("<div class='a red' style='z-index:-1' id=x></div>\
         <div class='r blue' style='z-index:-1' id=y></div>");
    assert_eq!(p, BLUE);
    let (p, _) = top("<div class='r red' style='z-index:-1' id=x></div>\
         <div class='a blue' style='z-index:-1' id=y></div>");
    assert_eq!(p, BLUE);
}

#[test]
fn lower_z_index_loses_whatever_the_tree_order() {
    let (p, hit) = top("<div class='a red' style='z-index:3' id=x></div>\
         <div class='r lime' style='z-index:2' id=y></div>");
    assert_eq!((p, hit.as_str()), (RED, "x"));
}

#[test]
fn equal_positive_z_index_paints_in_tree_order() {
    let (p, hit) = top("<div class='a red' style='z-index:2' id=x></div>\
         <div class='r lime' style='z-index:2' id=y></div>");
    assert_eq!((p, hit.as_str()), (LIME, "y"));
    let (p, hit) = top("<div class='r lime' style='z-index:2' id=x></div>\
         <div class='a red' style='z-index:2' id=y></div>");
    assert_eq!((p, hit.as_str()), (RED, "y"));
}

#[test]
fn z_index_zero_equals_auto_in_tree_order() {
    let (p, hit) =
        top("<div class='a red' style='z-index:0' id=x></div><div class='r lime' id=y></div>");
    assert_eq!((p, hit.as_str()), (LIME, "y"));
    let (p, hit) =
        top("<div class='a red' id=x></div><div class='r lime' style='z-index:0' id=y></div>");
    assert_eq!((p, hit.as_str()), (LIME, "y"));
}

#[test]
fn positioned_boxes_in_inline_content() {
    // The absolute box is a child of an inline element; the relative sibling comes later.
    let (p, hit) = top(
        "<p style='margin:0'><span>text<div class='a red' id=x></div></span></p>\
         <div class='r lime' id=y></div>",
    );
    assert_eq!((p, hit.as_str()), (LIME, "y"));
    // And an absolute box after the inline content paints over the earlier relative one.
    let (p, hit) = top("<div class='r lime' id=y></div>\
         <p style='margin:0'><span>text<div class='a red' id=x></div></span></p>");
    assert_eq!((p, hit.as_str()), (RED, "x"));
}

#[test]
fn positioned_pseudo_elements_follow_their_place_in_the_tree() {
    // ::before is before the element's children, ::after after them.
    let css = "<style>#h::before{content:'';position:absolute;left:0;top:0;width:100px;\
               height:100px;background:#f00}\
               #h::after{content:'';position:absolute;left:0;top:0;width:100px;height:100px;\
               background:#00f}</style>";
    // `kid` (relative, a child of #h) is after ::before and before ::after.
    let (p, _) = top(&format!(
        "{css}<div id=h style='position:relative'><div class='r lime' id=kid></div></div>"
    ));
    assert_eq!(p, BLUE);
    // A relative later sibling paints over both.
    let (p, hit) = top(&format!(
        "{css}<div id=h style='position:relative;margin-bottom:-100px'></div><div class='r lime' id=late></div>"
    ));
    assert_eq!((p, hit.as_str()), (LIME, "late"));
    // With only ::before, the relative child paints over it.
    let css = "<style>#h::before{content:'';position:absolute;left:0;top:0;width:100px;\
               height:100px;background:#f00}</style>";
    let (p, _) = top(&format!(
        "{css}<div id=h style='position:relative'><div class='r lime' id=kid></div></div>"
    ));
    assert_eq!(p, LIME);
}

#[test]
fn floats_stay_below_positioned_boxes() {
    let (p, hit) =
        top("<div class='a red' id=x></div><div style='float:left' class=lime id=y></div>");
    assert_eq!((p, hit.as_str()), (RED, "x"));
    let (p, hit) =
        top("<div style='float:left' class=lime id=y></div><div class='a red' id=x></div>");
    assert_eq!((p, hit.as_str()), (RED, "x"));
    let (p, hit) = top(
        "<div class='a red' id=x></div><div style='float:left' class=lime id=y>\
         <div class='r blue' id=z style='width:60px'></div></div>",
    );
    assert_eq!((p, hit.as_str()), (BLUE, "z"));
}

#[test]
fn opacity_and_transform_contexts_take_part_in_tree_order() {
    let (p, hit) =
        top("<div class='a red' id=x></div><div class=lime style='opacity:0.999' id=y></div>");
    assert_eq!(hit, "y");
    assert!(p[1] > 200 && p[0] < 40, "{p:?}");
    let (p, hit) = top("<div class='a red' id=x></div>\
         <div class=lime style='transform:translate(0,0) rotate(0deg)' id=y></div>");
    assert_eq!((p, hit.as_str()), (LIME, "y"));
    // An absolute box after an opacity box covers it.
    let (p, hit) =
        top("<div class=lime style='opacity:0.999' id=y></div><div class='a red' id=x></div>");
    assert_eq!((p, hit.as_str()), (RED, "x"));
}

#[test]
fn a_stacking_context_keeps_its_positioned_descendants_inside() {
    // `ctx` (z-index:1) holds an absolute box; a later z-index:1 sibling paints over all of it.
    let (p, hit) = top(
        "<div class='r red' style='z-index:1' id=ctx><div class='a blue' id=in></div></div>\
         <div class='a lime' style='z-index:1' id=late></div>",
    );
    assert_eq!((p, hit.as_str()), (LIME, "late"));
    let (p, hit) = top("<div class='a lime' style='z-index:1' id=late></div>\
         <div class='r red' style='z-index:1' id=ctx><div class='a blue' id=in></div></div>");
    assert_eq!((p, hit.as_str()), (BLUE, "in"));
}

#[test]
fn many_siblings_paint_in_tree_order() {
    // 400 alternating absolute / relative boxes: the last one wins, and the page still renders.
    let mut body = String::new();
    for i in 0..400 {
        let c = if i % 2 == 0 { "a red" } else { "r blue" };
        body.push_str(&format!("<div class='{c}' id=b{i}></div>"));
    }
    let (p, hit) = top(&body);
    assert_eq!((p, hit.as_str()), (BLUE, "b399"));
}

#[test]
fn positioned_boxes_in_reordered_flex_items_follow_the_order_modified_tree() {
    // `a` comes first in the document but is the second item (`order: 2`); its positioned child
    // paints over the one of `b`.
    let (p, hit) = top("<div style='display:flex;width:auto;height:100px'>\
         <div id=a style='order:2;margin-left:-100px;background:none'>\
         <div class='a red' id=ra></div></div>\
         <div id=b style='order:1;background:none'><div class='a blue' id=rb></div></div></div>");
    assert_eq!((p, hit.as_str()), (RED, "ra"));
}
