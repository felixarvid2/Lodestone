//! The parent-relative coordinate contract (see `crate::coords`): what the tree holds, the
//! helpers that accumulate, and that moving a box moves its subtree without touching it.

use lode_css::ComputedStyle;

use super::*;
use crate::{Rect, content_origin};

/// body (margin 8) > outer (margin 20, padding 10, border 5) > { inner (10 high), p "a b" }.
fn sample() -> (Doc, NodeId, NodeId, NodeId, NodeId) {
    let mut d = Doc::new();
    let (_, body) = d.html_body();
    d.styles.set(
        body,
        ComputedStyle {
            margin: Edges::all(LPA::Px(8.0)),
            ..block()
        },
    );
    let outer = d.el(
        body,
        "div",
        ComputedStyle {
            width: LPA::Px(200.0),
            padding: Edges::all(LP::Px(10.0)),
            border_width: Edges::all(5.0),
            margin: Edges::all(LPA::Px(20.0)),
            ..block()
        },
    );
    let inner = d.el(outer, "div", sized(10.0));
    let p = d.el(outer, "p", block());
    d.text(p, "a b");
    (d, body, outer, inner, p)
}

/// The tree as `crate::layout` returns it (parent-relative).
fn relative(d: &Doc) -> LayoutTree {
    crate::layout_with(&d.doc, &d.styles, &FakeText, VIEWPORT, None)
}

fn find_mut(b: &mut LayoutBox, node: NodeId) -> Option<&mut LayoutBox> {
    if b.node == Some(node) {
        return Some(b);
    }
    b.children.iter_mut().find_map(|c| find_mut(c, node))
}

#[test]
fn boxes_are_relative_to_the_content_box_of_their_parent() {
    let (d, body, outer, inner, _) = sample();
    let t = relative(&d);
    let at = |n| {
        let b = find(t.root.as_ref().unwrap(), n).unwrap();
        (b.dimensions.content.x, b.dimensions.content.y)
    };
    // The root box is in document px; the body's content box starts at the body margin (8 px
    // left; the top margin collapses with outer's 20 px).
    assert_eq!(at(body), (8.0, 20.0));
    // outer: margin-left 20 + border 5 + padding 10 from the body's content origin, and border
    // 5 + padding 10 below its collapsed margin.
    assert_eq!(at(outer), (35.0, 15.0));
    // inner starts at the content origin of outer.
    assert_eq!(at(inner), (0.0, 0.0));
}

#[test]
fn lines_and_fragments_are_relative_to_their_box() {
    let (d, _, outer, _, p) = sample();
    let rel = relative(&d);
    let abs = rel.clone().into_absolute();
    let line = &find(rel.root.as_ref().unwrap(), p).unwrap().lines[0];
    let line_abs = &find(abs.root.as_ref().unwrap(), p).unwrap().lines[0];
    // The text starts at the left edge of p's content box, on its first line.
    assert_eq!(line.fragments[0].origin.x, 0.0);
    assert_eq!(line.rect.y, 0.0);
    // p is below inner (10 px) inside outer's padding and border.
    let outer_border = rel.absolute_border_box(outer).unwrap();
    assert_eq!(line_abs.fragments[0].origin.x, outer_border.x + 5.0 + 10.0);
    assert_eq!(line_abs.rect.y, outer_border.y + 5.0 + 10.0 + 10.0);
    assert!(approx(
        line_abs.baseline - line_abs.rect.y,
        line.baseline - line.rect.y
    ));
}

#[test]
fn the_absolute_helpers_agree_with_the_converted_tree() {
    let (d, _, outer, inner, _) = sample();
    let rel = relative(&d);
    let abs = rel.clone().into_absolute();
    for n in [outer, inner] {
        assert_eq!(
            rel.absolute_border_box(n),
            Some(
                find(abs.root.as_ref().unwrap(), n)
                    .unwrap()
                    .dimensions
                    .border_box()
            )
        );
    }
    assert_eq!(
        rel.absolute_border_box(inner),
        Some(Rect {
            x: 43.0,
            y: 35.0,
            width: 200.0,
            height: 10.0
        })
    );
    // for_each_box visits every box once with the frame of its parent: the absolute origins it
    // computes are the content origins of the absolute tree.
    let mut from_rel = Vec::new();
    rel.for_each_box(|b, frame| {
        let o = content_origin(b, frame);
        from_rel.push((o.x, o.y));
    });
    let mut from_abs = Vec::new();
    abs.for_each_box(|b, _| from_abs.push((b.dimensions.content.x, b.dimensions.content.y)));
    assert_eq!(from_rel, from_abs);
    assert!(from_rel.len() >= 5);
}

#[test]
fn moving_a_box_moves_what_is_inside_it_without_touching_it() {
    let (d, _, outer, inner, p) = sample();
    let mut t = relative(&d);
    let before = (
        t.absolute_border_box(inner).unwrap(),
        t.absolute_border_box(p).unwrap(),
    );
    let subtree_before: Vec<_> = find(t.root.as_ref().unwrap(), outer)
        .unwrap()
        .children
        .clone();
    let outer_box = find_mut(t.root.as_mut().unwrap(), outer).unwrap();
    outer_box.dimensions.content.x += 7.0;
    outer_box.dimensions.content.y += 3.0;
    // Nothing below the box was rewritten.
    let outer_box = find(t.root.as_ref().unwrap(), outer).unwrap();
    assert_eq!(outer_box.children, subtree_before);
    let after = (
        t.absolute_border_box(inner).unwrap(),
        t.absolute_border_box(p).unwrap(),
    );
    assert_eq!((after.0.x, after.0.y), (before.0.x + 7.0, before.0.y + 3.0));
    assert_eq!((after.1.x, after.1.y), (before.1.x + 7.0, before.1.y + 3.0));
}

#[test]
fn an_atomic_inline_is_relative_to_the_box_that_owns_the_line() {
    let mut d = Doc::new();
    let (_, body) = d.html_body();
    let p = d.el(
        body,
        "p",
        ComputedStyle {
            padding: Edges::all(LP::Px(4.0)),
            ..block()
        },
    );
    d.text(p, "x ");
    let ib = d.el(
        p,
        "span",
        ComputedStyle {
            display: lode_css::Display::InlineBlock,
            width: LPA::Px(30.0),
            ..block()
        },
    );
    let rel = relative(&d);
    let abs = rel.clone().into_absolute();
    let rel_box = find_any(rel.root.as_ref().unwrap(), ib).unwrap();
    let abs_box = find_any(abs.root.as_ref().unwrap(), ib).unwrap();
    let owner = find(abs.root.as_ref().unwrap(), p).unwrap();
    // Relative to the content origin of p (4 px padding): after the text, on the first line.
    assert!(rel_box.dimensions.content.x > 0.0 && rel_box.dimensions.content.x < 40.0);
    assert!(rel_box.dimensions.content.y >= 0.0 && rel_box.dimensions.content.y < 20.0);
    assert_eq!(
        abs_box.dimensions.content.x,
        owner.dimensions.content.x + rel_box.dimensions.content.x
    );
    assert_eq!(
        abs_box.dimensions.content.y,
        owner.dimensions.content.y + rel_box.dimensions.content.y
    );
    assert_eq!(
        rel.absolute_border_box(ib),
        Some(abs_box.dimensions.border_box())
    );
}

#[test]
fn round_trip_through_relative_is_the_identity_for_integral_layouts() {
    let (d, ..) = sample();
    let abs = relative(&d).into_absolute();
    // Converting back and forth again gives the same document coordinates.
    let again = {
        let mut t = abs.clone();
        crate::coords::make_relative(t.root.as_mut().unwrap(), None);
        t.into_absolute()
    };
    assert_eq!(abs, again);
}
