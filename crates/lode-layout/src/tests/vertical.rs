//! Vertical block flow, step 1 (`writing-mode: vertical-rl | vertical-lr`, see
//! [`crate::vertical`]). The viewport is 800 x 600 px.

use lode_css::{AlignItems, Direction, LengthPercentageAuto as LPA, WritingMode};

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
fn a_percentage_height_resolves_against_the_fallback_available_size() {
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
    // The body's height is auto (indefinite): 50% of the viewport height (600), CSS Writing
    // Modes 4 section 7.3.1.
    assert_rect(&t, c, 0.0, 0.0, 50.0, 300.0);
}

#[test]
fn a_percentage_height_resolves_against_a_definite_containing_block_height() {
    let mode = WritingMode::VerticalRl;
    let mut d = Doc::new();
    let (_, body) = d.html_body();
    let mut outer = block();
    outer.height = LPA::Px(200.0);
    let outer = d.el(body, "div", outer);
    let c = d.el(
        outer,
        "div",
        vertical(mode, |s| {
            s.width = LPA::Px(50.0);
            s.height = LPA::Percent(50.0);
        }),
    );
    let t = d.layout();
    assert_rect(&t, c, 0.0, 0.0, 50.0, 100.0);
}

#[test]
fn min_and_max_height_percentages_clamp_the_inline_size_of_an_orthogonal_box() {
    let mode = WritingMode::VerticalLr;
    let mut d = Doc::new();
    let (_, body) = d.html_body();
    let capped = d.el(
        body,
        "div",
        vertical(mode, |s| {
            s.width = LPA::Px(40.0);
            s.max_height = LPA::Percent(25.0);
        }),
    );
    let floored = d.el(
        body,
        "div",
        vertical(mode, |s| {
            s.width = LPA::Px(40.0);
            s.height = LPA::Px(10.0);
            s.min_height = LPA::Percent(50.0);
        }),
    );
    let t = d.layout();
    // 25% and 50% of the 600 px fallback available size.
    assert_rect(&t, capped, 0.0, 0.0, 40.0, 150.0);
    assert_rect(&t, floored, 0.0, 150.0, 40.0, 300.0);
}

#[test]
fn an_auto_inline_size_leaves_room_for_the_margins_of_an_orthogonal_box() {
    let mode = WritingMode::VerticalRl;
    let mut d = Doc::new();
    let (_, body) = d.html_body();
    let c = d.el(
        body,
        "div",
        vertical(mode, |s| {
            s.width = LPA::Px(40.0);
            s.margin.top = LPA::Px(30.0);
            s.margin.bottom = LPA::Px(20.0);
            s.padding.left = lode_css::LengthPercentage::Px(5.0);
        }),
    );
    let t = d.layout();
    // 600 (fallback) - 30 - 20 margins.
    assert_rect(&t, c, 0.0, 30.0, 45.0, 550.0);
}

#[test]
fn an_absolute_child_does_not_change_the_vertical_parents_flow() {
    let mode = WritingMode::VerticalLr;
    let mut d = Doc::new();
    let (_, body) = d.html_body();
    let c = d.el(body, "div", vertical(mode, |_| {}));
    let f = d.el(
        c,
        "div",
        child(mode, |s| {
            s.position = lode_css::Position::Absolute;
            s.width = LPA::Px(10.0);
            s.height = LPA::Px(10.0);
        }),
    );
    let t = d.layout();
    // No in-flow column contributes to the parent's automatic block size.
    assert_rect(&t, c, 0., 0., 0., 600.);
    assert_rect(&t, f, 0., 0., 10., 10.);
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

// ---------------------------------------------------------------- horizontal child (step 4)

/// A horizontal box child of a vertical parent.
fn horizontal_child(f: impl FnOnce(&mut ComputedStyle)) -> ComputedStyle {
    let mut s = block();
    s.writing_mode = WritingMode::HorizontalTb;
    f(&mut s);
    s
}

#[test]
fn a_horizontal_child_is_laid_out_in_its_own_axes_and_stacked_by_the_parent() {
    for (mode, ax, bx) in [
        (WritingMode::VerticalLr, 0.0, 160.0),
        (WritingMode::VerticalRl, 150.0, 50.0),
    ] {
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
        let a = d.el(
            c,
            "div",
            horizontal_child(|s| {
                s.width = LPA::Percent(50.0);
                s.height = LPA::Px(40.0);
            }),
        );
        let b = d.el(
            c,
            "div",
            horizontal_child(|s| {
                s.width = LPA::Px(100.0);
                s.height = LPA::Px(30.0);
                s.margin.left = LPA::Px(10.0);
            }),
        );
        let t = d.layout();
        // The parent's block size (its width, 300) is the available inline size of the
        // horizontal children: 50% is 150.
        assert_rect(&t, a, ax, 0.0, 150.0, 40.0);
        assert_rect(&t, b, bx, 0.0, 100.0, 30.0);
    }
}

#[test]
fn an_auto_width_horizontal_child_fills_the_vertical_parent_block_size() {
    let mode = WritingMode::VerticalLr;
    let mut d = Doc::new();
    let (_, body) = d.html_body();
    let c = d.el(
        body,
        "div",
        vertical(mode, |s| {
            s.width = LPA::Px(300.0);
            s.height = LPA::Px(100.0);
        }),
    );
    let a = d.el(
        c,
        "div",
        horizontal_child(|s| {
            s.height = LPA::Px(20.0);
            s.margin.left = LPA::Px(10.0);
            s.margin.right = LPA::Px(20.0);
        }),
    );
    let t = d.layout();
    // 300 - 10 - 20 margins; the left margin (10) is before it in `vertical-lr`.
    assert_rect(&t, a, 10.0, 0.0, 270.0, 20.0);
}

#[test]
fn a_percentage_width_of_a_horizontal_child_resolves_against_the_fallback_available_size() {
    let mode = WritingMode::VerticalLr;
    let mut d = Doc::new();
    let (_, body) = d.html_body();
    let c = d.el(
        body,
        "div",
        vertical(mode, |s| {
            s.width = LPA::Auto;
            s.height = LPA::Px(100.0);
        }),
    );
    let a = d.el(
        c,
        "div",
        horizontal_child(|s| {
            s.width = LPA::Percent(50.0);
            s.height = LPA::Px(20.0);
        }),
    );
    let t = d.layout();
    // The parent's width is auto (indefinite): 50% of the viewport width (800), CSS
    // Writing Modes 4 section 7.3.1. The parent's own width wraps the child.
    assert_rect(&t, c, 0.0, 0.0, 400.0, 100.0);
    assert_rect(&t, a, 0.0, 0.0, 400.0, 20.0);
}

#[test]
fn deeply_nested_alternating_writing_modes_do_not_overflow_the_stack() {
    let mut d = Doc::new();
    let (_, body) = d.html_body();
    let mut parent = body;
    let mut last = parent;
    for i in 0..30 {
        let s = if i % 2 == 0 {
            vertical(WritingMode::VerticalRl, |s| {
                s.width = LPA::Px(10.0);
                s.height = LPA::Px(10.0);
            })
        } else {
            horizontal_child(|s| {
                s.width = LPA::Px(10.0);
                s.height = LPA::Px(10.0);
            })
        };
        last = d.el(parent, "div", s);
        parent = last;
    }
    let t = d.layout();
    assert_rect(&t, last, 0.0, 0.0, 10.0, 10.0);
}

#[test]
fn the_physical_margins_of_a_horizontal_child_place_it_in_the_transposed_flow() {
    for mode in [WritingMode::VerticalLr, WritingMode::VerticalRl] {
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
        let a = d.el(
            c,
            "div",
            horizontal_child(|s| {
                s.width = LPA::Px(100.0);
                s.height = LPA::Px(50.0);
                s.margin.top = LPA::Auto;
                s.margin.bottom = LPA::Auto;
                s.margin.left = LPA::Px(10.0);
                s.margin.right = LPA::Px(20.0);
            }),
        );
        let t = d.layout();
        let (x, w) = if mode == WritingMode::VerticalLr {
            // Block-start margin 10 on the left.
            (10.0, 100.0)
        } else {
            // Block-start is the right: 300 - 20 (right margin) - 100.
            (180.0, 100.0)
        };
        // The auto top and bottom margins centre it in the parent's inline size (200):
        // (200 - 50) / 2 = 75.
        assert_rect(&t, a, x, 75.0, w, 50.0);
        let dims = get_any(&t, a).dimensions;
        assert!(
            approx(dims.margin.top, 75.0)
                && approx(dims.margin.bottom, 75.0)
                && approx(dims.margin.left, 10.0)
                && approx(dims.margin.right, 20.0)
        );
    }
}

#[test]
fn a_vertical_box_inside_a_horizontal_child_inside_a_vertical_parent_nests() {
    let mode = WritingMode::VerticalLr;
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
    let h = d.el(
        c,
        "div",
        horizontal_child(|s| {
            s.width = LPA::Px(120.0);
            s.height = LPA::Px(80.0);
            s.margin.top = LPA::Px(20.0);
        }),
    );
    let v = d.el(
        h,
        "div",
        child(WritingMode::VerticalRl, |s| {
            s.width = LPA::Px(30.0);
            s.height = LPA::Px(40.0);
            s.margin.left = LPA::Px(5.0);
        }),
    );
    let w = d.el(
        v,
        "div",
        horizontal_child(|s| {
            s.width = LPA::Percent(50.0);
            s.height = LPA::Px(10.0);
        }),
    );
    let t = d.layout();
    assert_rect(&t, h, 0.0, 20.0, 120.0, 80.0);
    assert_rect(&t, v, 5.0, 20.0, 30.0, 40.0);
    // `v` is vertical-rl in `h`: its horizontal child is 15 wide at the right edge of `v`.
    assert_rect(&t, w, 20.0, 20.0, 15.0, 10.0);
}

#[test]
fn a_horizontal_child_with_inline_content_lays_out_horizontally() {
    let mode = WritingMode::VerticalRl;
    let mut d = Doc::new();
    let (_, body) = d.html_body();
    let c = d.el(
        body,
        "div",
        vertical(mode, |s| {
            s.width = LPA::Px(300.0);
            s.height = LPA::Px(200.0);
            s.font_size = 16.0;
        }),
    );
    let h = d.el(
        c,
        "div",
        horizontal_child(|s| {
            s.width = LPA::Px(150.0);
            s.height = LPA::Px(50.0);
            s.font_size = 16.0;
        }),
    );
    d.text(h, "hello world");
    let t = d.layout();
    let b = get_any(&t, h);
    assert_rect(&t, h, 150.0, 0.0, 150.0, 50.0);
    assert_eq!(b.lines.len(), 1);
    assert!(!b.lines[0].vertical);
    assert!(b.lines[0].fragments[0].vertical.is_none());
}

// ---------------------------------------------------------------- inline flow (step 2)

fn paragraph(
    mode: WritingMode,
    w: LPA,
    h: LPA,
    orientation: lode_css::TextOrientation,
    text: &str,
) -> (LayoutTree, NodeId, LayoutBox) {
    let mut d = Doc::new();
    let (_, body) = d.html_body();
    let c = d.el(
        body,
        "div",
        vertical(mode, |s| {
            s.width = w;
            s.height = h;
            s.font_size = 16.0;
            s.text_orientation = orientation;
        }),
    );
    d.text(c, text);
    let t = d.layout();
    let b = get(&t, c).clone();
    (t, c, b)
}

#[test]
fn a_vertical_paragraph_breaks_into_vertical_columns() {
    for (mode, x1, x2) in [
        (WritingMode::VerticalLr, 0.0, 19.2),
        (WritingMode::VerticalRl, 180.8, 161.6),
    ] {
        let (t, id, c) = paragraph(
            mode,
            LPA::Px(200.0),
            LPA::Px(100.0),
            lode_css::TextOrientation::Mixed,
            "aaaa aaaa aaaa",
        );
        // The container is 200 wide (block axis) and 100 tall (inline axis).
        assert_rect(&t, id, 0.0, 0.0, 200.0, 100.0);
        assert_eq!(c.lines.len(), 2);
        assert!(c.lines.iter().all(|l| l.vertical));
        let l1 = &c.lines[0];
        let l2 = &c.lines[1];
        assert!(approx(l1.rect.x, x1) && approx(l1.rect.y, 0.0));
        assert!(approx(l1.rect.width, 19.2) && approx(l1.rect.height, 100.0));
        assert!(approx(l2.rect.x, x2) && approx(l2.rect.y, 0.0));
        assert!(approx(l2.rect.width, 19.2) && approx(l2.rect.height, 100.0));
        // The baseline is near the block-start side of the column (the glyphs read down and
        // are rotated clockwise, tops facing right).
        assert!(approx(l1.baseline, x1 + 4.8));
        // "aaaa aaaa " on the first line (8 glyphs of 8px, the trailing space is 8px too but
        // the content is 9 characters before the break).
        let f = &l1.fragments[0];
        assert!(approx(f.origin.x, x1 + 4.8) && approx(f.origin.y, 0.0));
        assert!(approx(f.width, 72.0));
        assert!(
            !f.vertical
                .as_ref()
                .expect("vertical")
                .upright
                .iter()
                .any(|&u| u)
        );
    }
}

#[test]
fn an_auto_block_size_wraps_the_vertical_lines() {
    let (t, id, c) = paragraph(
        WritingMode::VerticalLr,
        LPA::Auto,
        LPA::Px(100.0),
        lode_css::TextOrientation::Mixed,
        "aaaa aaaa aaaa",
    );
    // Two columns of 19.2 each: the physical width is the block size.
    assert_rect(&t, id, 0.0, 0.0, 38.4, 100.0);
    assert_eq!(c.lines.len(), 2);
}

#[test]
fn mixed_text_orientation_is_per_character() {
    let mixed = lode_css::TextOrientation::Mixed;
    let (_t, _, c) = paragraph(
        WritingMode::VerticalRl,
        LPA::Px(200.0),
        LPA::Px(200.0),
        mixed,
        "a\u{25FD}",
    );
    let f = &c.lines[0].fragments[0];
    let v = f.vertical.as_ref().expect("vertical");
    // Latin "a" is rotated; U+25FD (white medium-small square) is upright in mixed.
    assert_eq!(&v.upright[..], &[false, true]);
    // An upright-mode fragment is upright even for Latin; sideways is rotated even for CJK.
    let (_t, _, c) = paragraph(
        WritingMode::VerticalRl,
        LPA::Px(200.0),
        LPA::Px(200.0),
        lode_css::TextOrientation::Upright,
        "a\u{4E00}",
    );
    let v = c.lines[0].fragments[0].vertical.as_ref().expect("vertical");
    assert_eq!(&v.upright[..], &[true, true]);
    let (_t, _, c) = paragraph(
        WritingMode::VerticalRl,
        LPA::Px(200.0),
        LPA::Px(200.0),
        lode_css::TextOrientation::Sideways,
        "a\u{4E00}",
    );
    let v = c.lines[0].fragments[0].vertical.as_ref().expect("vertical");
    assert_eq!(&v.upright[..], &[false, false]);
}

#[test]
fn vertical_lines_use_the_physical_height_for_breaking() {
    // 13 ideographs at 8px each: 12 fit in 96 of the 100px height; the 13th starts a column.
    let (_t, _, c) = paragraph(
        WritingMode::VerticalLr,
        LPA::Px(200.0),
        LPA::Px(100.0),
        lode_css::TextOrientation::Mixed,
        "\u{4E00}\u{4E00}\u{4E00}\u{4E00}\u{4E00}\u{4E00}\u{4E00}\u{4E00}\u{4E00}\u{4E00}\u{4E00}\u{4E00}\u{4E00}",
    );
    assert_eq!(c.lines.len(), 2);
    assert!(approx(c.lines[0].fragments[0].width, 96.0));
    assert!(approx(c.lines[1].fragments[0].width, 8.0));
    // The ideographs are upright in mixed orientation.
    assert!(
        c.lines[0].fragments[0]
            .vertical
            .as_ref()
            .expect("vertical")
            .upright
            .iter()
            .all(|&u| u)
    );
}

#[test]
fn unsupported_inline_content_stays_horizontal() {
    // A relatively positioned inline block stays horizontal. The container is laid out horizontally
    // (as wide as the viewport).
    let mode = WritingMode::VerticalLr;
    let mut d = Doc::new();
    let (_, body) = d.html_body();
    let c = d.el(body, "div", vertical(mode, |_| {}));
    let ib = d.el(
        c,
        "span",
        ComputedStyle {
            display: Display::InlineBlock,
            writing_mode: mode,
            position: lode_css::Position::Relative,
            ..inline()
        },
    );
    d.el(ib, "div", child(mode, |_| {}));
    let t = d.layout();
    assert!(approx(rect(&t, c).width, 800.0));
}

// ------------------------------------------------------- inline-blocks and floats in vertical flow

/// A vertical container `300 x 200` with `font-size: 16` and a single line of text content.
fn container_with_text(mode: WritingMode) -> (Doc, NodeId) {
    let mut d = Doc::new();
    let (_, body) = d.html_body();
    let c = d.el(
        body,
        "div",
        vertical(mode, |s| {
            s.width = LPA::Px(300.0);
            s.height = LPA::Px(200.0);
            s.font_size = 16.0;
        }),
    );
    d.text(c, "aa");
    (d, c)
}

#[test]
fn an_inline_block_on_a_vertical_line_takes_its_physical_size() {
    for (mode, x) in [
        (WritingMode::VerticalLr, 0.0),
        (WritingMode::VerticalRl, 250.0),
    ] {
        let (mut d, c) = container_with_text(mode);
        let ib = d.el(
            c,
            "span",
            ComputedStyle {
                display: Display::InlineBlock,
                writing_mode: mode,
                width: LPA::Px(50.0),
                height: LPA::Px(40.0),
                ..inline()
            },
        );
        d.text(ib, "x");
        let t = d.layout();
        // After the two characters (16 px along the line): the box keeps its physical size (50
        // wide along the block axis, 40 tall along the line), at the block-start side.
        assert_rect(&t, ib, x, 16.0, 50.0, 40.0);
        // Its text is set along the vertical line inside the box: a vertical column.
        let lines = &get_any(&t, ib).lines;
        assert!(!lines.is_empty() && lines.iter().all(|l| l.vertical));
    }
}

#[test]
fn a_horizontal_inline_block_on_a_vertical_line_keeps_its_own_axes() {
    for (mode, x) in [
        (WritingMode::VerticalLr, 0.0),
        (WritingMode::VerticalRl, 270.0),
    ] {
        let (mut d, c) = container_with_text(mode);
        let ib = d.el(
            c,
            "span",
            ComputedStyle {
                display: Display::InlineBlock,
                width: LPA::Px(30.0),
                height: LPA::Px(20.0),
                ..inline()
            },
        );
        d.text(ib, "xy");
        let t = d.layout();
        // The orthogonal (horizontal) inline-block keeps its physical 30 x 20 box and advances
        // along the vertical line by its height (20 px) after the two characters (16 px).
        assert_rect(&t, ib, x, 16.0, 30.0, 20.0);
        // Its content stays in its own horizontal axes: horizontal lines, text left to right.
        let b = get_any(&t, ib);
        assert!(!b.lines.is_empty() && b.lines.iter().all(|l| !l.vertical));
        let f = &b.lines[0].fragments[0];
        assert!(approx(f.width, 16.0));
    }
}

#[test]
fn floats_sit_on_the_line_left_or_right_side_of_a_vertical_container() {
    for (mode, x) in [
        (WritingMode::VerticalLr, 0.0),
        (WritingMode::VerticalRl, 250.0),
    ] {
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
        let f = d.el(
            c,
            "div",
            child(mode, |s| {
                s.float = lode_css::Float::Left;
                s.width = LPA::Px(50.0);
                s.height = LPA::Px(30.0);
            }),
        );
        let g = d.el(
            c,
            "div",
            child(mode, |s| {
                s.float = lode_css::Float::Right;
                s.width = LPA::Px(50.0);
                s.height = LPA::Px(30.0);
            }),
        );
        let t = d.layout();
        assert_rect(&t, c, 0.0, 0.0, 300.0, 200.0);
        // `float: left` is the line-left side (the physical top), `float: right` the line-right
        // side (the bottom); both sit against the block-start edge (`x` for `vertical-lr`, the
        // right edge for `vertical-rl`).
        assert_rect(&t, f, x, 0.0, 50.0, 30.0);
        assert_rect(&t, g, x, 170.0, 50.0, 30.0);
    }
}

#[test]
fn logical_float_values_follow_the_vertical_containers_axes() {
    for (mode, x) in [
        (WritingMode::VerticalLr, 0.0),
        (WritingMode::VerticalRl, 250.0),
    ] {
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
        let start = d.el(
            c,
            "div",
            child(mode, |s| {
                s.float = lode_css::Float::InlineStart;
                s.width = LPA::Px(50.0);
                s.height = LPA::Px(30.0);
            }),
        );
        let end = d.el(
            c,
            "div",
            child(mode, |s| {
                s.float = lode_css::Float::InlineEnd;
                s.width = LPA::Px(50.0);
                s.height = LPA::Px(30.0);
            }),
        );
        let t = d.layout();
        // In a vertical writing mode (ltr) the inline axis runs top to bottom: `inline-start` is
        // the top (line-left) side and `inline-end` the bottom (line-right) side.
        assert_rect(&t, start, x, 0.0, 50.0, 30.0);
        assert_rect(&t, end, x, 170.0, 50.0, 30.0);
    }
}

#[test]
fn vertical_lines_shorten_beside_a_float() {
    for (mode, col_x) in [
        (WritingMode::VerticalLr, 0.0),
        (WritingMode::VerticalRl, 280.8),
    ] {
        let mut d = Doc::new();
        let (_, body) = d.html_body();
        let c = d.el(
            body,
            "div",
            vertical(mode, |s| {
                s.width = LPA::Px(300.0);
                s.height = LPA::Px(200.0);
                s.font_size = 16.0;
            }),
        );
        let f = d.el(
            c,
            "div",
            child(mode, |s| {
                s.float = lode_css::Float::Left;
                s.width = LPA::Px(60.0);
                s.height = LPA::Px(40.0);
            }),
        );
        d.text(c, &"aaaa ".repeat(30));
        let t = d.layout();
        // The float is 60 wide (three columns and a bit) at the top of the container.
        let fx = if mode == WritingMode::VerticalLr {
            0.0
        } else {
            240.0
        };
        assert_rect(&t, f, fx, 0.0, 60.0, 40.0);
        // The float is a block-level child: the text is in an anonymous block beside it.
        let b = get(&t, c);
        let text = b
            .children
            .iter()
            .find(|x| !x.lines.is_empty())
            .expect("text block");
        let lines = &text.lines;
        // Columns that intersect the float's block range start 40 px down (the float's inline
        // size) and are 160 px long; columns past it are full 200 px columns at the start.
        assert!(lines.len() >= 5, "{} lines", lines.len());
        for (i, line) in lines.iter().enumerate() {
            if i < 4 {
                assert!(
                    approx(line.rect.y, 40.0) && approx(line.rect.height, 160.0),
                    "line {i}: {:?}",
                    line.rect
                );
            } else {
                assert!(
                    approx(line.rect.y, 0.0) && approx(line.rect.height, 200.0),
                    "line {i}: {:?}",
                    line.rect
                );
            }
        }
        // Columns stack from the block-start side (`vertical-lr`: left, `vertical-rl`: right).
        assert!(approx(lines[0].rect.x, col_x), "{:?}", lines[0].rect);
    }
}

#[test]
fn a_float_inside_a_vertical_inline_block_shortens_its_lines() {
    for mode in [WritingMode::VerticalLr, WritingMode::VerticalRl] {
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
        let ib = d.el(
            c,
            "span",
            ComputedStyle {
                display: Display::InlineBlock,
                writing_mode: mode,
                width: LPA::Px(100.0),
                height: LPA::Px(120.0),
                ..inline()
            },
        );
        let f = d.el(
            ib,
            "div",
            child(mode, |s| {
                s.float = lode_css::Float::Left;
                s.width = LPA::Px(40.0);
                s.height = LPA::Px(30.0);
            }),
        );
        d.text(ib, &"aaaa ".repeat(20));
        let t = d.layout();
        let r = rect(&t, ib);
        assert!(approx(r.width, 100.0) && approx(r.height, 120.0), "{r:?}");
        let fx = if mode == WritingMode::VerticalRl {
            r.x + 60.0
        } else {
            r.x
        };
        assert_rect(&t, f, fx, r.y, 40.0, 30.0);
        let b = get_any(&t, ib);
        let text = b
            .children
            .iter()
            .find(|x| !x.lines.is_empty())
            .expect("text block");
        let l = &text.lines[0];
        assert!(
            approx(l.rect.y, r.y + 30.0) && approx(l.rect.height, 90.0),
            "{mode:?} line {l:?}"
        );
    }
}

#[test]
fn too_much_vertical_text_falls_back_to_horizontal_layout() {
    let mode = WritingMode::VerticalLr;
    let mut d = Doc::new();
    let (_, body) = d.html_body();
    let c = d.el(body, "div", vertical(mode, |s| s.height = LPA::Px(100.0)));
    let text = "a".repeat(crate::vertical::MAX_VERTICAL_TEXT + 1);
    d.text(c, &text);
    let t = d.layout();
    // The subtree is over the text budget: the container is laid out horizontally.
    assert!(approx(rect(&t, c).width, 800.0));
}

// ------------------------------------------- decorations and emphasis (step 4)

use crate::DecorationKind;
use lode_css::{
    EmphasisShape, TextDecoration, TextDecorationLine, TextDecorationSkipInk, TextDecorationStyle,
    TextDecorationThickness, TextEmphasisPosition, TextEmphasisStyle, TextUnderlineOffset,
    TextUnderlinePosition,
};

fn deco_with(u: bool, o: bool, l: bool, position: TextUnderlinePosition) -> TextDecoration {
    TextDecoration {
        line: TextDecorationLine {
            underline: u,
            overline: o,
            line_through: l,
        },
        color: Color::BLACK,
        style: TextDecorationStyle::Solid,
        thickness: TextDecorationThickness::Auto,
        underline_offset: TextUnderlineOffset::Auto,
        underline_position: position,
        skip_ink: TextDecorationSkipInk::None,
    }
}

fn dots() -> TextEmphasisStyle {
    TextEmphasisStyle::Shape {
        filled: true,
        shape: EmphasisShape::Dot,
    }
}

/// A `200 x 100` vertical container with the 16px text `text` in `style`.
fn vertical_text(
    mode: WritingMode,
    text: &str,
    style: impl FnOnce(&mut ComputedStyle),
) -> (LayoutTree, NodeId, NodeId) {
    let mut d = Doc::new();
    let (_, body) = d.html_body();
    let c = d.el(
        body,
        "div",
        vertical(mode, |s| {
            s.width = LPA::Px(200.0);
            s.height = LPA::Px(100.0);
            s.font_size = 16.0;
            style(s);
        }),
    );
    d.text(c, text);
    let t = d.layout();
    (t, c, body)
}

#[test]
fn vertical_decorations_run_along_the_line_on_the_line_relative_sides() {
    // FakeText at 16px: ascent 12.8, descent 3.2, half-leading 1.6: the 19.2px line box has
    // its transposed baseline 14.4 from the top. Mapped to a physical column the baseline is
    // 4.8 from the line's left edge (the transposed top is the physical right).
    for (mode, left) in [
        (WritingMode::VerticalLr, 0.0f32),
        (WritingMode::VerticalRl, 180.8f32),
    ] {
        let (t, c, _) = vertical_text(mode, "ab", |s| {
            s.text_decorations = vec![deco_with(true, true, true, TextUnderlinePosition::Auto)];
        });
        let b = get(&t, c);
        let line = &b.lines[0];
        let f = &line.fragments[0];
        assert!(line.vertical, "{mode:?}");
        assert!(
            approx(f.origin.x, left + 4.8) && approx(f.origin.y, 0.0),
            "{mode:?}"
        );
        assert_eq!(f.decorations.len(), 3, "{mode:?}");
        let find = |k| f.decorations.iter().find(|d| d.kind == k).expect("line");
        let u = find(DecorationKind::Underline);
        let o = find(DecorationKind::Overline);
        let l = find(DecorationKind::LineThrough);
        // All three run the whole 16px of the fragment with 1px width.
        for d in [u, o, l] {
            assert!(approx(d.x, 0.0) && approx(d.width, 16.0), "{mode:?}: {d:?}");
            assert!(approx(d.thickness, 1.0), "{mode:?}: {d:?}");
        }
        // Underline on the under (left) side, overline on the over (right) side of the
        // baseline, line-through between them (and through the glyphs).
        assert!(
            u.y + u.thickness <= f.origin.x,
            "{mode:?}: {u:?} vs {}",
            f.origin.x
        );
        assert!(o.y > f.origin.x, "{mode:?}: {o:?} vs {}", f.origin.x);
        assert!(u.y < l.y && l.y < o.y, "{mode:?}: {u:?} {l:?} {o:?}");
        // The line-through crosses the glyphs: right of the baseline (the glyphs' ascent side)
        // and inside the line box.
        assert!(
            l.y > f.origin.x && l.y < left + 19.2,
            "{mode:?}: line-through {l:?} vs baseline {}",
            f.origin.x
        );
    }
}

#[test]
fn text_underline_position_left_and_right_pick_the_side_in_vertical_text() {
    for (mode, left) in [
        (WritingMode::VerticalLr, 0.0f32),
        (WritingMode::VerticalRl, 180.8f32),
    ] {
        for (pos, underline_right, overline_right) in [
            (TextUnderlinePosition::Auto, false, true),
            (TextUnderlinePosition::Under, false, true),
            (TextUnderlinePosition::Left, false, true),
            (TextUnderlinePosition::Right, true, false),
            (TextUnderlinePosition::FromFont, false, true),
            (TextUnderlinePosition::FromFontLeft, false, true),
            (TextUnderlinePosition::FromFontRight, true, false),
        ] {
            let (t, c, _) = vertical_text(mode, "ab", |s| {
                s.text_decorations = vec![deco_with(true, true, false, pos)];
            });
            let b = get(&t, c);
            let f = &b.lines[0].fragments[0];
            let base = f.origin.x;
            let find = |k| {
                f.decorations
                    .iter()
                    .find(|d| d.kind == k)
                    .unwrap_or_else(|| panic!("{mode:?} {pos:?}: {k:?}"))
            };
            let u = find(DecorationKind::Underline);
            let o = find(DecorationKind::Overline);
            assert!(approx(base, left + 4.8), "{mode:?}");
            if underline_right {
                // On the over (right) side of the baseline, at the text's right edge.
                assert!(u.y > base, "{mode:?} {pos:?}: {u:?}");
                if pos == TextUnderlinePosition::FromFontRight {
                    assert!(u.y + u.thickness < left + 19.2);
                } else {
                    assert!(
                        // To the whole pixel.
                        (left + 17.6 - u.y).abs() <= 0.5,
                        "{mode:?} {pos:?}: {u:?}"
                    );
                }
            } else {
                // On the under (left) side, `from-font` measured from the baseline and the
                // others along the text's left edge.
                assert!(u.y < base, "{mode:?} {pos:?}: {u:?}");
                if matches!(
                    pos,
                    TextUnderlinePosition::Auto
                        | TextUnderlinePosition::Left
                        | TextUnderlinePosition::Under
                ) {
                    assert!(
                        approx(u.y + u.thickness, left + 1.2),
                        "{mode:?} {pos:?}: {u:?}"
                    );
                }
            }
            if overline_right {
                assert!(o.y > base, "{mode:?} {pos:?}: {o:?}");
            } else {
                // The overline switches to the under side when the underline takes the over side.
                assert!(o.y < base, "{mode:?} {pos:?}: {o:?}");
                assert!(
                    approx(o.y + o.thickness, left + 1.2),
                    "{mode:?} {pos:?}: {o:?}"
                );
            }
        }
    }
}

#[test]
fn vertical_decoration_thickness_and_style_survive_the_transposition() {
    use TextDecorationStyle as S;
    for mode in [WritingMode::VerticalLr, WritingMode::VerticalRl] {
        for (thickness, style, want_t, want_second) in [
            (TextDecorationThickness::Px(4.0), S::Double, 4.0, 5.0),
            (TextDecorationThickness::Em(0.25), S::Dashed, 4.0, 5.0),
            (TextDecorationThickness::FromFont, S::Dotted, 1.0, 3.0),
            (TextDecorationThickness::Auto, S::Wavy, 1.0, 3.0),
            (TextDecorationThickness::Px(0.0), S::Solid, 1.0, 2.0),
        ] {
            let (t, c, _) = vertical_text(mode, "ab", |s| {
                s.text_decorations = vec![TextDecoration {
                    style,
                    thickness,
                    ..deco_with(true, true, true, TextUnderlinePosition::Auto)
                }];
            });
            let f = &get(&t, c).lines[0].fragments[0];
            // Every line keeps its kind, style and whole-pixel thickness, cut into one
            // segment across the fragment (none crosses the fake glyphs' ink here).
            assert_eq!(f.decorations.len(), 3, "{mode:?} {style:?}");
            for d in &f.decorations {
                assert_eq!(d.style, style, "{mode:?} {style:?}");
                assert!(
                    approx(d.thickness, want_t) && approx(d.second, want_second),
                    "{mode:?} {thickness:?} {style:?}: {d:?}"
                );
                assert!(
                    approx(d.x, 0.0) && approx(d.width, 16.0),
                    "{mode:?} {thickness:?}: {d:?}"
                );
            }
        }
    }
}

/// The segments `(x, width)` of the decoration `kind` of a vertical `"AB"` laid out with
/// [`InkText`], plus the physical x of its line relative to the fragment's baseline.
fn vertical_ink_segments(
    mode: WritingMode,
    skip_ink: TextDecorationSkipInk,
    kind: DecorationKind,
) -> (Vec<(f32, f32)>, f32) {
    let mut d = Doc::new();
    let (_, body) = d.html_body();
    let c = d.el(
        body,
        "div",
        vertical(mode, |s| {
            s.width = LPA::Px(200.0);
            s.height = LPA::Px(100.0);
            s.font_size = 16.0;
            s.text_decorations = vec![TextDecoration {
                skip_ink,
                ..deco_with(
                    kind == DecorationKind::Underline,
                    kind == DecorationKind::Overline,
                    kind == DecorationKind::LineThrough,
                    TextUnderlinePosition::Auto,
                )
            }];
        }),
    );
    d.text(c, "AB");
    let text = InkText::default();
    let tree = layout_with(&d.doc, &d.styles, &text, VIEWPORT, None).into_absolute();
    let f = &get(&tree, c).lines[0].fragments[0];
    let mut segs = Vec::new();
    let mut y = 0.0;
    for l in &f.decorations {
        assert_eq!(l.kind, kind);
        segs.push((l.x, l.width));
        y = l.y;
    }
    (segs, y - f.origin.x)
}

#[test]
fn vertical_skip_ink_cuts_the_decoration_around_the_glyph_ink() {
    use TextDecorationSkipInk as S;
    // The same fake ink as the horizontal skip-ink test: each 8 px glyph's ink is 4.8 px wide
    // between 1.6 and 6.4 px along the column; gaps take the ink and as much on each side as
    // the line is thick (1 px), and the 0.6 px at the ends go. The decorations lie across the
    // column (physical x), so the cuts run along the column (physical y).
    for mode in [WritingMode::VerticalLr, WritingMode::VerticalRl] {
        for (skip_ink, kind, want) in [
            (S::Auto, DecorationKind::Underline, vec![(7.4f32, 1.2f32)]),
            (S::None, DecorationKind::Underline, vec![(0.0, 16.0)]),
            (S::Auto, DecorationKind::Overline, vec![(7.4, 1.2)]),
            (S::Auto, DecorationKind::LineThrough, vec![(0.0, 16.0)]),
            (S::All, DecorationKind::LineThrough, vec![(7.4, 1.2)]),
        ] {
            let (got, y) = vertical_ink_segments(mode, skip_ink, kind);
            assert_eq!(
                got.len(),
                want.len(),
                "{mode:?} {skip_ink:?} {kind:?}: {got:?}"
            );
            for (g, w) in got.iter().zip(want.iter().copied()) {
                assert!(
                    approx(g.0, w.0) && approx(g.1, w.1),
                    "{mode:?} {skip_ink:?} {kind:?}: {got:?} != {want:?}"
                );
            }
            // The line stays on its side of the baseline: the underline on the under (left)
            // side, the overline on the over (right) side, and the line-through across the
            // ascent side of the glyphs.
            match kind {
                DecorationKind::Underline => assert!(y < 0.0, "{mode:?}: {y}"),
                DecorationKind::Overline => assert!(y > 0.0, "{mode:?}: {y}"),
                DecorationKind::LineThrough => assert!(y > 0.0, "{mode:?}: {y}"),
            }
        }
    }
}

#[test]
fn vertical_emphasis_marks_are_upright_beside_each_character() {
    // FakeText: a 16px mark at half size is 8px tall and 4px wide, with ascent 6.4 and
    // descent 1.6. With `right` (the default) the marks grow the transposed top (the physical
    // right of the column); with `left` they grow the transposed bottom (the physical left).
    for (mode, left) in [
        (WritingMode::VerticalLr, 0.0f32),
        (WritingMode::VerticalRl, 174.4f32),
    ] {
        for (position, on_left) in [
            (
                TextEmphasisPosition {
                    under: false,
                    left: false,
                },
                false,
            ),
            (
                TextEmphasisPosition {
                    under: false,
                    left: true,
                },
                true,
            ),
        ] {
            let (t, c, _) = vertical_text(mode, "ab", |s| {
                s.text_emphasis_style = dots();
                s.text_emphasis_position = position;
            });
            let b = get(&t, c);
            let line = &b.lines[0];
            let f = &line.fragments[0];
            // Both sides grow the line box from 19.2 to 14.4 + 11.2 = 25.6 (8px marks); the
            // extra room is on the side the marks go.
            assert!(
                approx(line.rect.x, left),
                "{mode:?} {position:?}: {:?}",
                line.rect
            );
            assert!(
                approx(line.rect.width, 25.6),
                "{mode:?} {position:?}: {:?}",
                line.rect
            );
            let base = f.origin.x;
            assert!(
                approx(base, left + if on_left { 11.2 } else { 4.8 }),
                "{mode:?} {position:?}: {base}"
            );
            let m = f.emphasis.as_ref().expect("marks");
            assert_eq!(m.count, 2, "{mode:?}");
            assert!(approx(m.font_size, 8.0));
            if on_left {
                // Column centre on the left of the baseline, at the left edge of the line box.
                assert!(m.origin.x < base, "{mode:?} left: {:?}", m.origin);
                assert!(
                    approx(m.origin.x, left + 4.0),
                    "{mode:?} left: {:?}",
                    m.origin
                );
            } else {
                // Column centre on the right of the baseline, near the right line box edge.
                assert!(m.origin.x > base, "{mode:?} right: {:?}", m.origin);
                assert!(
                    approx(m.origin.x, left + 21.6),
                    "{mode:?} right: {:?}",
                    m.origin
                );
            }
            // The first mark starts 2px before the first character's centre (x = 4); the
            // advances centre mark 1 at physical y = 4 and mark 2 at physical y = 12 (the
            // characters' centres), and the painter draws every glyph upright.
            assert!(approx(m.origin.y, 2.0), "{mode:?}: {:?}", m.origin);
            assert_eq!(m.glyphs.len(), 2);
            assert!(approx(m.glyphs[0].x_advance, 4.0), "{:?}", m.glyphs[0]);
            assert!(approx(m.glyphs[1].x_advance, 12.0), "{:?}", m.glyphs[1]);
        }
    }
}

#[test]
fn vertical_align_keywords_keep_their_css2_offsets_in_vertical_writing_modes() {
    // `dominant-baseline: auto` is `central` in a vertical writing mode with
    // `text-orientation: mixed`; `vertical-align`'s baseline keywords still apply
    // (CSS 2.1 §10.8.1) instead of the central baseline.
    for mode in [WritingMode::VerticalLr, WritingMode::VerticalRl] {
        for (va, off) in [
            (lode_css::VerticalAlign::TextTop, -6.4),
            (lode_css::VerticalAlign::TextBottom, 1.6),
            (lode_css::VerticalAlign::Middle, -1.271875),
            // `vertical-align: baseline` aligns the child's dominant baseline (central,
            // the inherited `dominant-baseline: auto` here) with the parent's.
            (lode_css::VerticalAlign::Baseline, -2.4),
        ] {
            let mut d = Doc::new();
            let (_, body) = d.html_body();
            let c = d.el(
                body,
                "div",
                vertical(mode, |s| {
                    s.width = LPA::Px(200.0);
                    s.height = LPA::Px(100.0);
                    s.font_size = 16.0;
                    s.text_orientation = lode_css::TextOrientation::Mixed;
                }),
            );
            d.text(c, "x");
            let mut s = inline();
            s.font_size = 8.0;
            s.writing_mode = mode;
            s.vertical_align = va.clone();
            let sp = d.el(c, "span", s);
            d.text(sp, "y");
            let t = d.layout();
            let l = &get(&t, c).lines[0];
            // In vertical text the physical x reverses the transposed baseline offset
            // (see `vertical::Mapper::map_line`): `baseline - origin.x` is the offset.
            let got = l.baseline - l.fragments[1].origin.x;
            assert!(
                approx(got, off),
                "{mode:?} {va:?}: {got} != {off} ({:?})",
                l.fragments.iter().map(|f| f.origin).collect::<Vec<_>>()
            );
        }
    }
}

#[test]
fn markers_follow_vertical_inline_axis_and_clamps_count_columns() {
    for mode in [WritingMode::VerticalLr, WritingMode::VerticalRl] {
        let (tree, c, _) = vertical_text(mode, "abcdefghijklmnopqrstuv", |s| {
            s.text_wrap_mode = lode_css::TextWrapMode::Nowrap;
            s.overflow_y = lode_css::Overflow::Hidden;
            s.text_overflow = lode_css::TextOverflow::Ellipsis.into();
        });
        let lines = &get(&tree, c).lines;
        assert_eq!(lines.len(), 1);
        assert!(lines[0].vertical);
        let marker = lines[0].fragments.last().unwrap();
        assert_eq!(&*marker.text, "…");
        assert!(marker.vertical.is_some() && marker.origin.y > 0.);
        let (tree, c, _) = vertical_text(mode, "abcde abcde abcde abcde abcde abcde abcde", |s| {
            s.line_clamp = Some(2)
        });
        let lines = &get(&tree, c).lines;
        assert_eq!(lines.len(), 2);
        assert!(lines[1].vertical);
        assert_eq!(&*lines[1].fragments.last().unwrap().text, "…");
    }
}

#[test]
fn vertical_flow_roots_and_query_containers_stack_in_columns() {
    use lode_css::{ContainerType, Display};
    for (display, ty) in [
        (Display::FlowRoot, ContainerType::Normal),
        (Display::Block, ContainerType::InlineSize),
        (Display::Block, ContainerType::Size),
    ] {
        let mode = WritingMode::VerticalRl;
        let mut d = Doc::new();
        let (_, body) = d.html_body();
        let c = d.el(
            body,
            "div",
            vertical(mode, |s| {
                s.display = display;
                s.container_type = ty;
                s.width = LPA::Px(300.);
                s.height = LPA::Px(200.);
            }),
        );
        let a = d.el(c, "div", child(mode, |s| s.width = LPA::Px(50.)));
        let b = d.el(c, "div", child(mode, |s| s.width = LPA::Px(30.)));
        let t = d.layout();
        assert_rect(&t, a, 250., 0., 50., 200.);
        assert_rect(&t, b, 220., 0., 30., 200.);
    }
}

#[test]
fn vertical_inline_gutters_reduce_the_port_and_align_rtl_at_the_bottom() {
    use lode_css::{Direction, Overflow, ScrollbarGutter};
    for mode in [WritingMode::VerticalLr, WritingMode::VerticalRl] {
        for direction in [Direction::Ltr, Direction::Rtl] {
            for both_edges in [false, true] {
                let mut d = Doc::new();
                let (_, body) = d.html_body();
                let outer = d.el(
                    body,
                    "div",
                    vertical(mode, |s| {
                        s.direction = direction;
                        s.width = LPA::Px(100.);
                        s.height = LPA::Px(100.);
                        s.overflow_x = Overflow::Auto;
                        s.overflow_y = Overflow::Auto;
                        s.scrollbar_gutter = ScrollbarGutter::Stable { both_edges };
                    }),
                );
                d.text(outer, "ab");
                let t = crate::layout_with(&d.doc, &d.styles, &FakeText, VIEWPORT, None);
                let b = get(&t, outer);
                let top = if both_edges || direction == Direction::Rtl {
                    8.
                } else {
                    0.
                };
                let h = if both_edges { 84. } else { 92. };
                assert_eq!(
                    (b.dimensions.content.width, b.dimensions.content.height),
                    (100., h)
                );
                let c = crate::scroll_containers(&t)
                    .into_iter()
                    .find(|c| c.node == outer)
                    .unwrap();
                assert_eq!((c.port.y, c.port.width, c.port.height), (top, 100., h));
                assert_eq!(
                    (c.max_x(), c.max_y()),
                    (0., 0.),
                    "{direction:?} {both_edges} {c:?} {:?} {:?}",
                    b.dimensions,
                    b.lines[0].rect
                );
                let line = &b.lines[0];
                assert!(line.vertical);
                let f = &line.fragments[0];
                let start = if direction == Direction::Rtl {
                    h - f.width
                } else {
                    0.
                };
                assert!(
                    approx(f.origin.y, start),
                    "{direction:?} got {} expected {start}",
                    f.origin.y
                );
            }
        }
    }
}

#[test]
fn root_vertical_gutter_reduces_the_viewport_height_only() {
    let mut d = Doc::new();
    let (html, body) = d.html_body();
    d.styles.set(
        html,
        vertical(WritingMode::VerticalRl, |s| {
            s.scrollbar_gutter = lode_css::ScrollbarGutter::Stable { both_edges: true };
            s.height = LPA::Percent(100.);
        }),
    );
    d.text(body, "abc");
    let t = d.layout();
    assert_rect(&t, html, 0., 8., 800., 584.);
}

#[test]
fn absolute_children_of_vertical_blocks_use_physical_padding_edges_and_fixed_escape() {
    for mode in [WritingMode::VerticalLr, WritingMode::VerticalRl] {
        let mut d = Doc::new();
        let (_, body) = d.html_body();
        let parent = d.el(
            body,
            "div",
            vertical(mode, |s| {
                s.position = lode_css::Position::Relative;
                s.width = LPA::Px(150.);
                s.height = LPA::Px(210.);
                s.margin.top = LPA::Px(30.);
            }),
        );
        let line = d.el(
            parent,
            "div",
            vertical(mode, |s| {
                s.width = LPA::Px(30.);
            }),
        );
        let absolute = d.el(
            parent,
            "div",
            vertical(mode, |s| {
                s.position = lode_css::Position::Absolute;
                s.width = LPA::Px(20.);
                s.height = LPA::Px(10.);
                s.inset.right = LPA::Px(4.);
                s.inset.bottom = LPA::Px(5.);
            }),
        );
        let fixed = d.el(
            parent,
            "div",
            vertical(mode, |s| {
                s.position = lode_css::Position::Fixed;
                s.width = LPA::Px(20.);
                s.height = LPA::Px(10.);
                s.inset.right = LPA::Px(4.);
                s.inset.bottom = LPA::Px(5.);
            }),
        );
        let t = d.layout();
        let px = if mode == WritingMode::VerticalRl {
            120.
        } else {
            0.
        };
        assert_rect(&t, line, px, 30., 30., 210.);
        assert_rect(&t, absolute, 126., 225., 20., 10.);
        assert_rect(&t, fixed, 776., 585., 20., 10.);
    }
}

// ---------------------------------------------------------------- block justify-self in vertical and mixed modes

const INLINE: f32 = 40.0;
const CONTENT: f32 = 20.0;
const FREE: f32 = INLINE - CONTENT;

/// A vertical container (or horizontal when `wm` is horizontal) of 40 x 40, with the given
/// direction and justify-items, holding one block child with `justify-self`.
fn aligned_child(
    container_wm: WritingMode,
    container_dir: Direction,
    justify_items: AlignItems,
    item_wm: WritingMode,
    item_dir: Direction,
    justify_self: Option<AlignItems>,
) -> (LayoutTree, NodeId, NodeId) {
    let mut d = Doc::new();
    let (_, body) = d.html_body();
    let c = d.el(
        body,
        "div",
        ComputedStyle {
            display: Display::Block,
            writing_mode: container_wm,
            direction: container_dir,
            justify_items,
            width: LPA::Px(40.0),
            height: LPA::Px(40.0),
            ..block()
        },
    );
    let item = d.el(
        c,
        "div",
        ComputedStyle {
            display: Display::Block,
            writing_mode: item_wm,
            direction: item_dir,
            justify_self,
            ..block()
        },
    );
    d.el(
        item,
        "div",
        ComputedStyle {
            display: Display::Block,
            writing_mode: item_wm,
            width: LPA::Px(20.0),
            height: LPA::Px(20.0),
            ..block()
        },
    );
    let t = d.layout();
    (t, c, item)
}

/// The expected physical offset along a container's inline axis (y for a vertical container,
/// x for a horizontal one) and the item's inline size for a `justify-self` value. `self_start`
/// is the item's start side in the container's inline axis (CSS Box Alignment 3 §6.1.1).
fn expected_alignment(
    align: AlignItems,
    container_rtl: bool,
    self_start_is_end: bool,
) -> (f32, f32) {
    let start = if container_rtl { FREE } else { 0.0 };
    let end = FREE - start;
    let (offset, size) = match align {
        AlignItems::Stretch => (0.0, INLINE),
        AlignItems::Start | AlignItems::FlexStart => (start, CONTENT),
        AlignItems::End | AlignItems::FlexEnd => (end, CONTENT),
        AlignItems::Center => (FREE / 2.0, CONTENT),
        AlignItems::Left => (0.0, CONTENT),
        AlignItems::Right => (FREE, CONTENT),
        AlignItems::SelfStart => (if self_start_is_end { FREE } else { 0.0 }, CONTENT),
        AlignItems::SelfEnd => (if self_start_is_end { 0.0 } else { FREE }, CONTENT),
        _ => unreachable!(),
    };
    (offset, size)
}

#[test]
fn justify_self_aligns_a_vertical_child_in_a_vertical_container() {
    for container_wm in [WritingMode::VerticalLr, WritingMode::VerticalRl] {
        for container_rtl in [false, true] {
            let container_dir = if container_rtl {
                Direction::Rtl
            } else {
                Direction::Ltr
            };
            for item_wm in [WritingMode::VerticalLr, WritingMode::VerticalRl] {
                for item_rtl in [false, true] {
                    let item_dir = if item_rtl {
                        Direction::Rtl
                    } else {
                        Direction::Ltr
                    };
                    for align in [
                        AlignItems::Start,
                        AlignItems::End,
                        AlignItems::Center,
                        AlignItems::Left,
                        AlignItems::Right,
                        AlignItems::SelfStart,
                        AlignItems::SelfEnd,
                        AlignItems::Stretch,
                    ] {
                        let (t, c, item) = aligned_child(
                            container_wm,
                            container_dir,
                            AlignItems::Stretch,
                            item_wm,
                            item_dir,
                            Some(align),
                        );
                        let (y, h) = expected_alignment(align, container_rtl, item_rtl);
                        let r = rect(&t, item);
                        let rc = rect(&t, c);
                        assert!(
                            approx(r.y - rc.y, y) && approx(r.height, h),
                            "{container_wm:?} {container_dir:?} {item_wm:?} {item_dir:?} {align:?}: \
                             item {r:?} in {rc:?}, want y {y} h {h}"
                        );
                    }
                }
            }
        }
    }
}

#[test]
fn justify_self_aligns_a_horizontal_child_in_a_vertical_container() {
    for container_wm in [WritingMode::VerticalLr, WritingMode::VerticalRl] {
        for container_rtl in [false, true] {
            let container_dir = if container_rtl {
                Direction::Rtl
            } else {
                Direction::Ltr
            };
            for item_rtl in [false, true] {
                let item_dir = if item_rtl {
                    Direction::Rtl
                } else {
                    Direction::Ltr
                };
                for align in [
                    AlignItems::Start,
                    AlignItems::End,
                    AlignItems::Center,
                    AlignItems::Left,
                    AlignItems::Right,
                    AlignItems::SelfStart,
                    AlignItems::SelfEnd,
                    AlignItems::Stretch,
                ] {
                    let (t, c, item) = aligned_child(
                        container_wm,
                        container_dir,
                        AlignItems::Stretch,
                        WritingMode::HorizontalTb,
                        item_dir,
                        Some(align),
                    );
                    // A horizontal box's inline axis is perpendicular to the vertical
                    // container's: its self-start in that axis is its block-start (top).
                    let (y, h) = expected_alignment(align, container_rtl, false);
                    let r = rect(&t, item);
                    let rc = rect(&t, c);
                    assert!(
                        approx(r.y - rc.y, y) && approx(r.height, h),
                        "{container_wm:?} {container_dir:?} {item_dir:?} {align:?}: \
                         item {r:?} in {rc:?}, want y {y} h {h}"
                    );
                }
            }
        }
    }
}

#[test]
fn justify_self_aligns_a_vertical_child_in_a_horizontal_container() {
    for container_rtl in [false, true] {
        let container_dir = if container_rtl {
            Direction::Rtl
        } else {
            Direction::Ltr
        };
        for item_wm in [WritingMode::VerticalLr, WritingMode::VerticalRl] {
            for item_rtl in [false, true] {
                let item_dir = if item_rtl {
                    Direction::Rtl
                } else {
                    Direction::Ltr
                };
                for align in [
                    AlignItems::Start,
                    AlignItems::End,
                    AlignItems::Center,
                    AlignItems::Left,
                    AlignItems::Right,
                    AlignItems::SelfStart,
                    AlignItems::SelfEnd,
                    AlignItems::Stretch,
                ] {
                    let (t, c, item) = aligned_child(
                        WritingMode::HorizontalTb,
                        container_dir,
                        AlignItems::Stretch,
                        item_wm,
                        item_dir,
                        Some(align),
                    );
                    // A vertical box's block-start side is the physical left (vertical-lr) or
                    // right (vertical-rl), independent of its direction.
                    let self_start_is_end = item_wm == WritingMode::VerticalRl;
                    let (x, w) = expected_alignment(align, container_rtl, self_start_is_end);
                    let r = rect(&t, item);
                    let rc = rect(&t, c);
                    assert!(
                        approx(r.x - rc.x, x) && approx(r.width, w),
                        "{container_dir:?} {item_wm:?} {item_dir:?} {align:?}: \
                         item {r:?} in {rc:?}, want x {x} w {w}"
                    );
                }
            }
        }
    }
}

#[test]
fn justify_items_aligns_vertical_and_mixed_children_with_auto_justify_self() {
    for container_wm in [WritingMode::VerticalLr, WritingMode::VerticalRl] {
        for align in [AlignItems::Start, AlignItems::End, AlignItems::Center] {
            for child_wm in [
                WritingMode::VerticalLr,
                WritingMode::VerticalRl,
                WritingMode::HorizontalTb,
            ] {
                let (t, c, item) = aligned_child(
                    container_wm,
                    Direction::Ltr,
                    align,
                    child_wm,
                    Direction::Ltr,
                    None,
                );
                let (y, h) = expected_alignment(align, false, false);
                let r = rect(&t, item);
                let rc = rect(&t, c);
                assert!(
                    approx(r.y - rc.y, y) && approx(r.height, h),
                    "{container_wm:?} {align:?} {child_wm:?}: item {r:?} in {rc:?}, want y {y} h {h}"
                );
            }
        }
    }
}

fn overflowing_child(
    container_wm: WritingMode,
    container_dir: Direction,
    item_wm: WritingMode,
    justify_self: AlignItems,
) -> (LayoutTree, NodeId, NodeId) {
    let mut d = Doc::new();
    let (_, body) = d.html_body();
    let c = d.el(
        body,
        "div",
        ComputedStyle {
            display: Display::Block,
            writing_mode: container_wm,
            direction: container_dir,
            width: LPA::Px(40.0),
            height: LPA::Px(40.0),
            ..block()
        },
    );
    let item = d.el(
        c,
        "div",
        ComputedStyle {
            display: Display::Block,
            writing_mode: item_wm,
            direction: Direction::Ltr,
            justify_self: Some(justify_self),
            width: LPA::Px(50.0),
            height: LPA::Px(50.0),
            ..block()
        },
    );
    let t = d.layout();
    (t, c, item)
}

#[test]
fn justify_self_safe_start_and_unsafe_end_on_an_overflowing_box() {
    // 50 px box in a 40 px container: `safe end` falls back to the container's start; `unsafe
    // end` keeps the box aligned to the end (offset -10 along the inline axis).
    let modes = [
        (WritingMode::HorizontalTb, WritingMode::HorizontalTb),
        (WritingMode::HorizontalTb, WritingMode::VerticalLr),
        (WritingMode::HorizontalTb, WritingMode::VerticalRl),
        (WritingMode::VerticalLr, WritingMode::VerticalLr),
        (WritingMode::VerticalLr, WritingMode::VerticalRl),
        (WritingMode::VerticalLr, WritingMode::HorizontalTb),
        (WritingMode::VerticalRl, WritingMode::VerticalLr),
        (WritingMode::VerticalRl, WritingMode::VerticalRl),
        (WritingMode::VerticalRl, WritingMode::HorizontalTb),
    ];
    for (container_wm, item_wm) in modes {
        let vertical = container_wm.is_vertical();
        for container_rtl in [false, true] {
            let dir = if container_rtl {
                Direction::Rtl
            } else {
                Direction::Ltr
            };
            let safe_start = if container_rtl { -10.0 } else { 0.0 };
            let unsafe_end = if container_rtl { 0.0 } else { -10.0 };
            for (value, want) in [
                (AlignItems::SafeEnd, safe_start),
                (AlignItems::End, unsafe_end),
            ] {
                let (t, c, item) = overflowing_child(container_wm, dir, item_wm, value);
                let r = rect(&t, item);
                let rc = rect(&t, c);
                let got = if vertical { r.y - rc.y } else { r.x - rc.x };
                assert!(
                    approx(got, want),
                    "{container_wm:?} {item_wm:?} rtl {container_rtl} {value:?}: \
                     got offset {got} (item {r:?} in {rc:?}), want {want}"
                );
            }
        }
    }
}

#[test]
fn a_vertical_inline_block_in_a_horizontal_parent_uses_vertical_layout() {
    for (mode, first_x) in [
        (WritingMode::VerticalLr, 0.0),
        (WritingMode::VerticalRl, 20.0),
    ] {
        let mut d = Doc::new();
        let (_, body) = d.html_body();
        let c = d.el(
            body,
            "div",
            ComputedStyle {
                display: Display::InlineBlock,
                writing_mode: mode,
                width: LPA::Px(40.0),
                height: LPA::Px(40.0),
                ..block()
            },
        );
        let a = d.el(
            c,
            "div",
            ComputedStyle {
                display: Display::Block,
                writing_mode: mode,
                width: LPA::Px(20.0),
                ..block()
            },
        );
        let b = d.el(
            c,
            "div",
            ComputedStyle {
                display: Display::Block,
                writing_mode: mode,
                width: LPA::Px(10.0),
                ..block()
            },
        );
        let t = d.layout();
        let rc = rect(&t, c);
        assert!(approx(rc.width, 40.0) && approx(rc.height, 40.0), "{rc:?}");
        let second_x = if mode == WritingMode::VerticalLr {
            20.0
        } else {
            10.0
        };
        assert_rect(&t, a, rc.x + first_x, rc.y, 20.0, 40.0);
        assert_rect(&t, b, rc.x + second_x, rc.y, 10.0, 40.0);
    }
}

#[test]
fn a_vertical_inline_block_with_auto_height_shrink_fits_its_content() {
    let mut d = Doc::new();
    let (_, body) = d.html_body();
    let c = d.el(
        body,
        "div",
        ComputedStyle {
            display: Display::InlineBlock,
            writing_mode: WritingMode::VerticalLr,
            width: LPA::Px(30.0),
            ..block()
        },
    );
    d.el(
        c,
        "div",
        ComputedStyle {
            display: Display::Block,
            writing_mode: WritingMode::VerticalLr,
            width: LPA::Px(30.0),
            height: LPA::Px(25.0),
            ..block()
        },
    );
    let t = d.layout();
    let rc = rect(&t, c);
    assert!(
        approx(rc.width, 30.0) && approx(rc.height, 25.0),
        "auto inline size should shrink-fit content: {rc:?}"
    );
}

#[test]
fn a_mixed_vertical_child_keeps_its_own_block_direction() {
    // vertical-rl inside vertical-lr: the child's own block flow runs right to left even
    // though its parent stacks left to right.
    let mut d = Doc::new();
    let (_, body) = d.html_body();
    let c = d.el(
        body,
        "div",
        vertical(WritingMode::VerticalLr, |s| {
            s.width = LPA::Px(200.0);
            s.height = LPA::Px(100.0);
        }),
    );
    let item = d.el(
        c,
        "div",
        child(WritingMode::VerticalRl, |s| s.height = LPA::Px(100.0)),
    );
    let a = d.el(
        item,
        "div",
        child(WritingMode::VerticalRl, |s| s.width = LPA::Px(30.0)),
    );
    let b = d.el(
        item,
        "div",
        child(WritingMode::VerticalRl, |s| s.width = LPA::Px(30.0)),
    );
    let t = d.layout();
    // The child wraps its two 30 px columns (60 physical width) and is placed at the
    // parent's block start (left, x = 0).
    let ri = rect(&t, item);
    assert!(approx(ri.x, 0.0) && approx(ri.width, 60.0), "{ri:?}");
    assert_rect(&t, a, 30.0, 0.0, 30.0, 100.0);
    assert_rect(&t, b, 0.0, 0.0, 30.0, 100.0);
}

#[test]
fn stretch_leaves_room_for_the_margins_of_a_vertical_child() {
    let mut d = Doc::new();
    let (_, body) = d.html_body();
    let c = d.el(
        body,
        "div",
        vertical(WritingMode::VerticalLr, |s| {
            s.width = LPA::Px(40.0);
            s.height = LPA::Px(40.0);
        }),
    );
    let item = d.el(
        c,
        "div",
        child(WritingMode::VerticalLr, |s| {
            s.justify_self = Some(AlignItems::Stretch);
            s.margin.top = LPA::Px(5.0);
            s.margin.bottom = LPA::Px(5.0);
        }),
    );
    d.el(
        item,
        "div",
        child(WritingMode::VerticalLr, |s| {
            s.width = LPA::Px(20.0);
            s.height = LPA::Px(20.0);
        }),
    );
    let t = d.layout();
    assert_rect(&t, item, 0.0, 5.0, 20.0, 30.0);
}

#[test]
fn deeply_nested_mixed_vertical_modes_stay_bounded() {
    let mut d = Doc::new();
    let (_, body) = d.html_body();
    let mut parent = body;
    let mut last = parent;
    for i in 0..30 {
        let mode = if i % 2 == 0 {
            WritingMode::VerticalLr
        } else {
            WritingMode::VerticalRl
        };
        last = d.el(
            parent,
            "div",
            vertical(mode, |s| {
                s.width = LPA::Px(10.0);
                s.height = LPA::Px(10.0);
            }),
        );
        parent = last;
    }
    let t = d.layout();
    let r = rect(&t, last);
    assert!(r.width.is_finite() && r.height.is_finite(), "{r:?}");
}
