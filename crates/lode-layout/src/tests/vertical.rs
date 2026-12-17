//! Vertical block flow, step 1 (`writing-mode: vertical-rl | vertical-lr`, see
//! [`crate::vertical`]). The viewport is 800 x 600 px.

use lode_css::{LengthPercentageAuto as LPA, WritingMode};

use super::*;
use crate::Rect;

fn vertical(mode: WritingMode, f: impl FnOnce(&mut ComputedStyle)) -> ComputedStyle {
    let mut s = block();
    s.writing_mode = mode;
    f(&mut s);
    s
}

fn child(mode: WritingMode, f: impl FnOnce(&mut ComputedStyle)) -> ComputedStyle {
    vertical(mode, f)
}

/// The tests' layout trees hold document coordinates.
fn rect(t: &LayoutTree, n: NodeId) -> Rect {
    get_any(t, n).dimensions.border_box()
}

fn assert_rect(t: &LayoutTree, n: NodeId, x: f32, y: f32, w: f32, h: f32) {
    let r = rect(t, n);
    assert!(
        approx(r.x, x) && approx(r.y, y) && approx(r.width, w) && approx(r.height, h),
        "got {r:?}, want ({x}, {y}, {w}, {h})"
    );
}

/// A vertical container of `300 x 200` with two children: `50 x auto` and `30 x 100`.
fn two_children(mode: WritingMode) -> (LayoutTree, NodeId, NodeId, NodeId) {
    let mut d = Doc::new();
    let (_, body) = d.html_body();
    let c = d.el(
        body,
        "div",
        vertical(mode, |s| {
            s.width = LPA::Px(300.0);
            s.height = LPA::Px(200.0);
        }),
    );
    let a = d.el(c, "div", child(mode, |s| s.width = LPA::Px(50.0)));
    let b = d.el(
        c,
        "div",
        child(mode, |s| {
            s.width = LPA::Px(30.0);
            s.height = LPA::Px(100.0);
        }),
    );
    (d.layout(), c, a, b)
}

#[test]
fn vertical_rl_stacks_children_from_the_right() {
    let (t, c, a, b) = two_children(WritingMode::VerticalRl);
    assert_rect(&t, c, 0.0, 0.0, 300.0, 200.0);
    // The first child is at the block-start (right) edge; an auto height fills the inline size.
    assert_rect(&t, a, 250.0, 0.0, 50.0, 200.0);
    assert_rect(&t, b, 220.0, 0.0, 30.0, 100.0);
}

#[test]
fn vertical_lr_stacks_children_from_the_left() {
    let (t, c, a, b) = two_children(WritingMode::VerticalLr);
    assert_rect(&t, c, 0.0, 0.0, 300.0, 200.0);
    assert_rect(&t, a, 0.0, 0.0, 50.0, 200.0);
    assert_rect(&t, b, 50.0, 0.0, 30.0, 100.0);
}

#[test]
fn an_auto_block_size_wraps_the_children_and_an_auto_inline_size_fills_the_viewport_height() {
    for (mode, ax, bx) in [
        (WritingMode::VerticalLr, 0.0, 50.0),
        (WritingMode::VerticalRl, 30.0, 0.0),
    ] {
        let mut d = Doc::new();
        let (_, body) = d.html_body();
        let c = d.el(body, "div", vertical(mode, |_| {}));
        let a = d.el(c, "div", child(mode, |s| s.width = LPA::Px(50.0)));
        let b = d.el(c, "div", child(mode, |s| s.width = LPA::Px(30.0)));
        let t = d.layout();
        assert_rect(&t, c, 0.0, 0.0, 80.0, 600.0);
        assert_rect(&t, a, ax, 0.0, 50.0, 600.0);
        assert_rect(&t, b, bx, 0.0, 30.0, 600.0);
    }
}

#[test]
fn margins_padding_and_borders_map_through_the_writing_mode() {
    let mode = WritingMode::VerticalLr;
    let mut d = Doc::new();
    let (_, body) = d.html_body();
    let c = d.el(
        body,
        "div",
        vertical(mode, |s| {
            s.width = LPA::Px(200.0);
            s.height = LPA::Px(300.0);
        }),
    );
    let a = d.el(
        c,
        "div",
        child(mode, |s| {
            s.width = LPA::Px(40.0);
            s.margin.left = LPA::Px(10.0);
            s.margin.top = LPA::Px(5.0);
            s.margin.bottom = LPA::Px(15.0);
            s.padding.top = lode_css::LengthPercentage::Px(7.0);
            s.padding.left = lode_css::LengthPercentage::Px(3.0);
            s.border_width.right = 2.0;
        }),
    );
    let t = d.layout();
    // Block size: 40 content + 3 + 2 of padding and border; block-start margin 10 on the left.
    // Inline size: 300 - 5 - 15 (an auto height fills what the margins leave).
    assert_rect(&t, a, 10.0, 5.0, 45.0, 280.0);
    let dims = get_any(&t, a).dimensions;
    assert!(approx(dims.padding.top, 7.0) && approx(dims.padding.left, 3.0));
    assert!(approx(dims.border.right, 2.0));
    assert!(approx(dims.margin.left, 10.0) && approx(dims.margin.top, 5.0));
    assert!(approx(dims.margin.bottom, 15.0));
    // The content box: inside the border box by border and padding.
    assert!(approx(dims.content.width, 40.0));
    assert!(approx(dims.content.height, 273.0));
}

#[test]
fn block_axis_margins_of_siblings_collapse() {
    let mode = WritingMode::VerticalRl;
    let mut d = Doc::new();
    let (_, body) = d.html_body();
    let c = d.el(body, "div", vertical(mode, |_| {}));
    let a = d.el(
        c,
        "div",
        child(mode, |s| {
            s.width = LPA::Px(50.0);
            s.margin.left = LPA::Px(10.0);
        }),
    );
    let b = d.el(
        c,
        "div",
        child(mode, |s| {
            s.width = LPA::Px(30.0);
            s.margin.right = LPA::Px(25.0);
        }),
    );
    let t = d.layout();
    // The margins between the siblings (10 and 25) collapse to 25: 50 + 25 + 30 = 105 wide.
    assert_rect(&t, c, 0.0, 0.0, 105.0, 600.0);
    assert_rect(&t, a, 55.0, 0.0, 50.0, 600.0);
    assert_rect(&t, b, 0.0, 0.0, 30.0, 600.0);
}

#[test]
fn an_auto_margin_in_the_inline_axis_centres_a_child() {
    let mode = WritingMode::VerticalLr;
    let mut d = Doc::new();
    let (_, body) = d.html_body();
    let c = d.el(
        body,
        "div",
        vertical(mode, |s| {
            s.width = LPA::Px(100.0);
            s.height = LPA::Px(300.0);
        }),
    );
    let a = d.el(
        c,
        "div",
        child(mode, |s| {
            s.width = LPA::Px(20.0);
            s.height = LPA::Px(100.0);
            s.margin.top = LPA::Auto;
            s.margin.bottom = LPA::Auto;
        }),
    );
    let t = d.layout();
    assert_rect(&t, a, 0.0, 100.0, 20.0, 100.0);
}

#[test]
fn nested_vertical_blocks_nest_in_physical_coordinates() {
    let mode = WritingMode::VerticalRl;
    let mut d = Doc::new();
    let (_, body) = d.html_body();
    let c = d.el(
        body,
        "div",
        vertical(mode, |s| {
            s.width = LPA::Px(200.0);
            s.height = LPA::Px(300.0);
            s.padding.top = lode_css::LengthPercentage::Px(10.0);
            s.padding.right = lode_css::LengthPercentage::Px(20.0);
        }),
    );
    let a = d.el(c, "div", child(mode, |s| s.width = LPA::Px(120.0)));
    let inner = d.el(
        a,
        "div",
        child(mode, |s| {
            s.width = LPA::Px(40.0);
            s.height = LPA::Px(50.0);
        }),
    );
    let t = d.layout();
    // Content-box 200 wide, 20 of padding on the right: the container's border box is 220 x 310.
    assert_rect(&t, c, 0.0, 0.0, 220.0, 310.0);
    assert_rect(&t, a, 80.0, 10.0, 120.0, 300.0);
    assert_rect(&t, inner, 160.0, 10.0, 40.0, 50.0);
}

#[test]
fn a_vertical_box_is_placed_by_the_horizontal_parent_not_by_its_own_mode() {
    for mode in [WritingMode::VerticalRl, WritingMode::VerticalLr] {
        let mut d = Doc::new();
        let (_, body) = d.html_body();
        let first = d.el(
            body,
            "div",
            vertical(mode, |s| {
                s.width = LPA::Px(200.0);
                s.height = LPA::Px(100.0);
                s.margin.left = LPA::Px(30.0);
                s.margin.bottom = LPA::Px(10.0);
            }),
        );
        let second = d.el(
            body,
            "div",
            vertical(mode, |s| {
                s.width = LPA::Px(200.0);
                s.height = LPA::Px(50.0);
                s.margin.left = LPA::Auto;
                s.margin.right = LPA::Auto;
                s.margin.top = LPA::Px(40.0);
            }),
        );
        let t = d.layout();
        assert_rect(&t, first, 30.0, 0.0, 200.0, 100.0);
        // The bottom and top margins collapse (40), the auto side margins centre the box.
        assert_rect(&t, second, 300.0, 140.0, 200.0, 50.0);
    }
}

#[test]
fn an_auto_width_vertical_box_takes_its_content_width_and_ignores_auto_margins() {
    let mode = WritingMode::VerticalRl;
    let mut d = Doc::new();
    let (_, body) = d.html_body();
    let c = d.el(
        body,
        "div",
        vertical(mode, |s| {
            s.margin.left = LPA::Auto;
            s.margin.right = LPA::Auto;
            s.height = LPA::Px(120.0);
        }),
    );
    d.el(c, "div", child(mode, |s| s.width = LPA::Px(60.0)));
    let t = d.layout();
    assert_rect(&t, c, 0.0, 0.0, 60.0, 120.0);
}

#[test]
fn the_margins_of_a_vertical_box_do_not_collapse_with_its_children() {
    let mode = WritingMode::VerticalLr;
    let mut d = Doc::new();
    let (_, body) = d.html_body();
    let c = d.el(
        body,
        "div",
        vertical(mode, |s| {
            s.width = LPA::Px(100.0);
            s.height = LPA::Px(100.0);
            s.margin.left = LPA::Px(10.0);
            s.margin.right = LPA::Px(10.0);
        }),
    );
    let a = d.el(
        c,
        "div",
        child(mode, |s| {
            s.width = LPA::Px(20.0);
            s.margin.left = LPA::Px(20.0);
            s.margin.right = LPA::Px(20.0);
        }),
    );
    let t = d.layout();
    // 10 (the box's own margin) + 20 (the child's, not collapsed with it).
    assert_rect(&t, c, 10.0, 0.0, 100.0, 100.0);
    assert_rect(&t, a, 30.0, 0.0, 20.0, 100.0);
}

#[test]
fn a_percentage_height_needs_a_definite_containing_block_height() {
    let mode = WritingMode::VerticalLr;
    let mut d = Doc::new();
    let (_, body) = d.html_body();
    let c = d.el(
        body,
        "div",
        vertical(mode, |s| {
            s.width = LPA::Px(50.0);
            s.height = LPA::Percent(50.0);
        }),
    );
    let t = d.layout();
    // The body's height is auto: the percentage is `auto`, which fills the viewport height.
    assert_rect(&t, c, 0.0, 0.0, 50.0, 600.0);
}

#[test]
fn unsupported_content_lays_out_horizontally() {
    let mode = WritingMode::VerticalLr;
    let mut d = Doc::new();
    let (_, body) = d.html_body();
    let c = d.el(body, "div", vertical(mode, |_| {}));
    let f = d.el(
        c,
        "div",
        child(mode, |s| {
            s.float = lode_css::Float::Left;
            s.width = LPA::Px(10.0);
            s.height = LPA::Px(10.0);
        }),
    );
    let t = d.layout();
    // A float makes the subtree unsupported: the container fills the width as a horizontal box.
    assert!(approx(rect(&t, c).width, 800.0));
    assert!(approx(rect(&t, f).width, 10.0));
}

#[test]
fn a_huge_subtree_falls_back_to_horizontal_layout() {
    let mode = WritingMode::VerticalLr;
    let mut d = Doc::new();
    let (_, body) = d.html_body();
    let c = d.el(body, "div", vertical(mode, |_| {}));
    for _ in 0..(crate::vertical::MAX_VERTICAL_BOXES + 5) {
        d.el(c, "div", child(mode, |s| s.width = LPA::Px(1.0)));
    }
    let t = d.layout();
    assert!(approx(rect(&t, c).width, 800.0));
}

#[test]
fn a_deeply_nested_vertical_tree_does_not_overflow_the_stack() {
    let mode = WritingMode::VerticalRl;
    let mut d = Doc::new();
    let (_, body) = d.html_body();
    let mut parent = body;
    let mut last = parent;
    for _ in 0..200 {
        last = d.el(parent, "div", vertical(mode, |s| s.width = LPA::Px(1.0)));
        parent = last;
    }
    let t = d.layout();
    assert!(approx(rect(&t, last).width, 1.0));
}
