//! The `::details-content` pseudo-element wrapper of `<details>` (CSS Pseudo-Elements 4 §3.3,
//! HTML §15.5.4): the non-summary children are wrapped in a box styled by the pseudo-element,
//! while the first summary stays the direct summary-slot child.

use super::*;
use lode_css::{Color, ContentVisibility, PseudoElement};

fn wrapper_style() -> ComputedStyle {
    ComputedStyle {
        display: Display::Block,
        content_visibility: ContentVisibility::Visible,
        ..block()
    }
}

fn set_content(d: &mut Doc, details: NodeId, style: ComputedStyle) {
    d.styles
        .set_pseudo(details, PseudoElement::DetailsContent, style);
}

#[test]
fn details_content_wraps_the_non_summary_children_with_its_own_box() {
    let mut d = Doc::new();
    let (_, body) = d.html_body();
    let details = d.el(body, "details", block());
    let summary = d.el(details, "summary", sized(10.0));
    let p = d.el(details, "p", sized(20.0));
    let mut ps = wrapper_style();
    ps.margin.top = LPA::Px(5.0);
    ps.margin.bottom = LPA::Px(7.0);
    ps.padding.top = LP::Px(2.0);
    ps.background_color = Color::rgb(1, 2, 3);
    set_content(&mut d, details, ps);
    let t = d.layout();
    let db = get(&t, details);
    assert_eq!(db.children.len(), 2, "summary and one content wrapper");
    assert_eq!(db.children[0].node, Some(summary));
    let w = &db.children[1];
    assert_eq!(w.node, None, "a generated wrapper has no DOM node");
    assert_eq!(w.style.background_color, Color::rgb(1, 2, 3));
    assert!(approx(w.dimensions.margin.top, 5.0));
    assert!(approx(w.dimensions.margin.bottom, 7.0));
    assert!(approx(w.dimensions.padding.top, 2.0));
    // The paragraph is inside the wrapper, below the summary and the wrapper's top edge.
    let pb = find(w, p).expect("paragraph in the wrapper");
    assert!(approx(pb.dimensions.content.y, 10.0 + 5.0 + 2.0));
    // The wrapper's own bottom margin follows its content.
    assert!(approx(w.dimensions.content.height, 20.0));
    assert!(approx(
        db.dimensions.content.height,
        10.0 + 5.0 + 2.0 + 20.0 + 7.0
    ));
}

#[test]
fn the_summary_slot_comes_before_the_content_slot() {
    let mut d = Doc::new();
    let (_, body) = d.html_body();
    let details = d.el(body, "details", block());
    // The first summary is not the first child; it is still the summary slot, rendered first.
    d.el(details, "p", sized(20.0));
    let summary = d.el(details, "summary", sized(10.0));
    d.el(details, "p", sized(30.0));
    set_content(&mut d, details, wrapper_style());
    let t = d.layout();
    let db = get(&t, details);
    assert_eq!(db.children.len(), 2);
    assert_eq!(db.children[0].node, Some(summary));
    let w = &db.children[1];
    assert_eq!(w.node, None);
    // Both paragraphs are in the wrapper, in document order.
    let kids: Vec<f32> = w.children.iter().map(|c| c.dimensions.content.y).collect();
    assert_eq!(kids.len(), 2);
    assert!(kids[0] < kids[1]);
    assert!(approx(db.dimensions.content.height, 10.0 + 20.0 + 30.0));
}

#[test]
fn closed_details_content_keeps_its_box_but_generates_no_children() {
    let mut d = Doc::new();
    let (_, body) = d.html_body();
    let details = d.el(body, "details", block());
    let summary = d.el(details, "summary", sized(10.0));
    let p = d.el(details, "p", sized(20.0));
    let mut ps = ComputedStyle {
        display: Display::Block,
        content_visibility: ContentVisibility::Hidden,
        ..block()
    };
    ps.height = LPA::Px(12.0);
    ps.background_color = Color::rgb(9, 8, 7);
    set_content(&mut d, details, ps);
    let t = d.layout();
    let db = get(&t, details);
    assert_eq!(db.children.len(), 2);
    assert_eq!(db.children[0].node, Some(summary));
    let w = &db.children[1];
    assert_eq!(w.node, None);
    assert_eq!(w.style.background_color, Color::rgb(9, 8, 7));
    assert!(approx(w.dimensions.content.height, 12.0));
    assert!(w.children.is_empty());
    assert!(find(w, p).is_none(), "hidden content generates no box");
    assert!(approx(db.dimensions.content.height, 10.0 + 12.0));
}

#[test]
fn details_content_display_contents_and_none() {
    // `display: contents`: the wrapper generates no box and its children join the details box.
    let mut d = Doc::new();
    let (_, body) = d.html_body();
    let details = d.el(body, "details", block());
    let summary = d.el(details, "summary", sized(10.0));
    let p = d.el(details, "p", sized(20.0));
    let mut ps = wrapper_style();
    ps.display = Display::Contents;
    set_content(&mut d, details, ps);
    let t = d.layout();
    let db = get(&t, details);
    assert_eq!(db.children.len(), 2);
    assert_eq!(db.children[0].node, Some(summary));
    assert_eq!(db.children[1].node, Some(p));

    // `display: none`: the wrapper and all non-summary children generate nothing.
    let mut d = Doc::new();
    let (_, body) = d.html_body();
    let details = d.el(body, "details", block());
    let summary = d.el(details, "summary", sized(10.0));
    let p = d.el(details, "p", sized(20.0));
    let mut ps = wrapper_style();
    ps.display = Display::None;
    set_content(&mut d, details, ps);
    let t = d.layout();
    let db = get(&t, details);
    assert_eq!(db.children.len(), 1);
    assert_eq!(db.children[0].node, Some(summary));
    assert!(find(db, p).is_none());
}

#[test]
fn details_content_flex_display_lays_its_children_as_flex_items() {
    let mut d = Doc::new();
    let (_, body) = d.html_body();
    let details = d.el(body, "details", block());
    d.el(details, "summary", sized(10.0));
    let a = d.el(
        details,
        "div",
        ComputedStyle {
            width: LPA::Px(50.0),
            height: LPA::Px(15.0),
            ..block()
        },
    );
    let b = d.el(
        details,
        "div",
        ComputedStyle {
            width: LPA::Px(60.0),
            height: LPA::Px(15.0),
            ..block()
        },
    );
    let mut ps = wrapper_style();
    ps.display = Display::Flex;
    ps.flex_direction = lode_css::FlexDirection::Row;
    ps.background_color = Color::rgb(4, 5, 6);
    set_content(&mut d, details, ps);
    let t = d.layout();
    let w = &get(&t, details).children[1];
    assert_eq!(w.style.display, Display::Flex);
    assert_eq!(w.node, None);
    let ab = find(w, a).unwrap();
    let bb = find(w, b).unwrap();
    assert!(approx(ab.dimensions.content.width, 50.0));
    assert!(approx(bb.dimensions.content.width, 60.0));
    assert!(approx(ab.dimensions.content.y, bb.dimensions.content.y));
    assert!(approx(
        bb.dimensions.content.x,
        ab.dimensions.content.x + 50.0
    ));
}

#[test]
fn details_content_in_a_flex_container_is_one_flex_item() {
    let mut d = Doc::new();
    let (_, body) = d.html_body();
    let mut flex = block();
    flex.display = Display::Flex;
    flex.flex_direction = lode_css::FlexDirection::Row;
    let details = d.el(body, "details", flex);
    d.el(details, "summary", block());
    d.el(details, "div", sized(20.0));
    let mut ps = wrapper_style();
    ps.width = LPA::Px(120.0);
    ps.height = LPA::Px(30.0);
    set_content(&mut d, details, ps);
    let t = d.layout();
    let db = get(&t, details);
    // Summary and the content wrapper are the details element's two flex items.
    assert_eq!(db.children.len(), 2);
    let w = &db.children[1];
    assert_eq!(w.node, None);
    assert!(approx(w.dimensions.content.width, 120.0));
    assert!(approx(w.dimensions.content.height, 30.0));
}

#[test]
fn deeply_nested_details_are_bounded_and_fit_in_a_two_mib_stack() {
    std::thread::Builder::new()
        .stack_size(2 * 1024 * 1024)
        .spawn(|| {
            let mut d = Doc::new();
            let (_, body) = d.html_body();
            let mut parent = body;
            let mut details_nodes = Vec::new();
            for _ in 0..1000 {
                let details = d.el(parent, "details", block());
                d.el(details, "summary", sized(1.0));
                d.styles
                    .set_pseudo(details, PseudoElement::DetailsContent, wrapper_style());
                details_nodes.push(details);
                parent = details;
            }
            d.el(parent, "div", sized(1.0));
            let t = d.layout();
            assert_finite_box(t.root.as_ref().unwrap());
            // The wrapper adds one level per details, so the chain stops before 1000 levels.
            let root = t.root.as_ref().unwrap();
            assert!(find(root, *details_nodes.last().unwrap()).is_none());
            assert!(find(root, details_nodes[0]).is_some());
        })
        .expect("spawn")
        .join()
        .expect("no stack overflow");
}
