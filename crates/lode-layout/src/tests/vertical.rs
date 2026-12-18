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
    // An `inline-block` in the subtree is not supported: the container is laid out
    // horizontally (as wide as the viewport).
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
            ..inline()
        },
    );
    d.el(ib, "div", child(mode, |_| {}));
    let t = d.layout();
    assert!(approx(rect(&t, c).width, 800.0));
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

// ------------------------------------------------- reverse orthogonal flow (step 4)

fn horizontal_child(f: impl FnOnce(&mut ComputedStyle)) -> ComputedStyle {
    let mut s = block();
    s.writing_mode = WritingMode::HorizontalTb;
    f(&mut s);
    s
}

#[test]
fn a_horizontal_child_is_stacked_by_the_vertical_parent_in_both_modes() {
    for (mode, x) in [
        (WritingMode::VerticalLr, 0.0),
        (WritingMode::VerticalRl, 70.0),
    ] {
        let mut d = Doc::new();
        let (_, body) = d.html_body();
        let c = d.el(
            body,
            "div",
            vertical(mode, |s| {
                s.width = LPA::Px(120.0);
                s.height = LPA::Px(100.0);
            }),
        );
        let h = d.el(
            c,
            "div",
            horizontal_child(|s| {
                s.width = LPA::Px(50.0);
                s.height = LPA::Px(20.0);
            }),
        );
        let t = d.layout();
        assert_rect(&t, c, 0.0, 0.0, 120.0, 100.0);
        // The child's physical width is its block size in the vertical flow, and its
        // physical height is its own block size (content height).
        assert_rect(&t, h, x, 0.0, 50.0, 20.0);
        assert_eq!(get_any(&t, h).style.writing_mode, WritingMode::HorizontalTb);
    }
}

#[test]
fn the_width_of_a_horizontal_child_resolves_against_the_vertical_parent_width() {
    for (mode, pct_x, auto_x) in [
        (WritingMode::VerticalLr, 0.0, 100.0),
        (WritingMode::VerticalRl, 100.0, -100.0),
    ] {
        let mut d = Doc::new();
        let (_, body) = d.html_body();
        let c = d.el(
            body,
            "div",
            vertical(mode, |s| {
                s.width = LPA::Px(200.0);
                s.height = LPA::Px(100.0);
            }),
        );
        let pct = d.el(
            c,
            "div",
            horizontal_child(|s| {
                s.width = LPA::Percent(50.0);
                s.height = LPA::Px(20.0);
            }),
        );
        let auto = d.el(c, "div", horizontal_child(|s| s.height = LPA::Px(20.0)));
        let t = d.layout();
        // 50% of the parent's 200px block size: 100, at the block-start edge.
        assert_rect(&t, pct, pct_x, 0.0, 100.0, 20.0);
        // An auto width fills the 200px block size; the second child starts after the first
        // and overflows the parent.
        assert_rect(&t, auto, auto_x, 0.0, 200.0, 20.0);
    }
}

#[test]
fn a_horizontal_child_falls_back_to_the_viewport_width_when_the_parent_width_is_indefinite() {
    let mut d = Doc::new();
    let (_, body) = d.html_body();
    let c = d.el(body, "div", vertical(WritingMode::VerticalLr, |_| {}));
    let h = d.el(
        c,
        "div",
        horizontal_child(|s| {
            s.width = LPA::Percent(50.0);
            s.height = LPA::Px(20.0);
        }),
    );
    let t = d.layout();
    // The parent's width is auto (indefinite): 50% of the 800px viewport width, CSS
    // Writing Modes 4 section 7.3.1. The parent's auto height fills the viewport height.
    assert_rect(&t, h, 0.0, 0.0, 400.0, 20.0);
    assert_rect(&t, c, 0.0, 0.0, 400.0, 600.0);
}

#[test]
fn nested_orthogonal_boxes_nest_in_physical_coordinates() {
    for (mode, outer_x) in [
        (WritingMode::VerticalLr, 0.0),
        (WritingMode::VerticalRl, 100.0),
    ] {
        let mut d = Doc::new();
        let (_, body) = d.html_body();
        let c = d.el(
            body,
            "div",
            vertical(mode, |s| {
                s.width = LPA::Px(200.0);
                s.height = LPA::Px(150.0);
            }),
        );
        let h = d.el(c, "div", horizontal_child(|s| s.width = LPA::Px(100.0)));
        let e = d.el(
            h,
            "div",
            vertical(WritingMode::VerticalLr, |s| {
                s.width = LPA::Px(30.0);
                s.height = LPA::Px(40.0);
            }),
        );
        let t = d.layout();
        assert_rect(&t, c, 0.0, 0.0, 200.0, 150.0);
        // The horizontal box is 100 wide (its block size in the vertical parent) and 40 tall
        // (the vertical child's physical height).
        assert_rect(&t, h, outer_x, 0.0, 100.0, 40.0);
        assert_rect(&t, e, outer_x, 0.0, 30.0, 40.0);
        assert_eq!(get_any(&t, e).style.writing_mode, WritingMode::VerticalLr);
    }
}

#[test]
fn margins_and_padding_of_a_horizontal_child_map_through_the_vertical_mode() {
    for (mode, x) in [
        (WritingMode::VerticalLr, 10.0),
        (WritingMode::VerticalRl, 127.0),
    ] {
        let mut d = Doc::new();
        let (_, body) = d.html_body();
        let c = d.el(
            body,
            "div",
            vertical(mode, |s| {
                s.width = LPA::Px(200.0);
                s.height = LPA::Px(100.0);
            }),
        );
        let h = d.el(
            c,
            "div",
            horizontal_child(|s| {
                s.width = LPA::Px(50.0);
                s.height = LPA::Px(20.0);
                s.margin.left = LPA::Px(10.0);
                s.margin.right = LPA::Px(20.0);
                s.margin.top = LPA::Px(5.0);
                s.margin.bottom = LPA::Px(15.0);
                s.padding.top = lode_css::LengthPercentage::Px(7.0);
                s.padding.left = lode_css::LengthPercentage::Px(3.0);
            }),
        );
        let t = d.layout();
        // 50 x 20 content, plus the 3 and 7 padding; 10 and 20 to the sides, 5 and 15
        // above and below (physical axes of the horizontal child).
        assert_rect(&t, h, x, 5.0, 53.0, 27.0);
        let dims = get_any(&t, h).dimensions;
        assert!(approx(dims.content.x, x + 3.0) && approx(dims.content.y, 12.0));
        assert!(approx(dims.content.width, 50.0) && approx(dims.content.height, 20.0));
        assert!(approx(dims.margin.left, 10.0) && approx(dims.margin.right, 20.0));
        // The parent's inline axis is physical y: the extra inline space fills the
        // inline-end (bottom) margin (CSS 2.1 section 10.3.3): 100 - 5 - 27.
        assert!(approx(dims.margin.top, 5.0) && approx(dims.margin.bottom, 68.0));
        assert!(approx(dims.padding.top, 7.0) && approx(dims.padding.left, 3.0));
    }
}

#[test]
fn the_block_axis_margins_of_horizontal_children_collapse() {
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
    let a = d.el(
        c,
        "div",
        horizontal_child(|s| {
            s.width = LPA::Px(50.0);
            s.height = LPA::Px(20.0);
            s.margin.right = LPA::Px(10.0);
        }),
    );
    let b = d.el(
        c,
        "div",
        horizontal_child(|s| {
            s.width = LPA::Px(30.0);
            s.height = LPA::Px(20.0);
            s.margin.left = LPA::Px(25.0);
        }),
    );
    let t = d.layout();
    // The margins between the siblings (10 and 25) collapse to 25: the second starts at
    // 50 + 25 = 75; the parent keeps its specified 200px width.
    assert_rect(&t, c, 0.0, 0.0, 200.0, 100.0);
    assert_rect(&t, a, 0.0, 0.0, 50.0, 20.0);
    assert_rect(&t, b, 75.0, 0.0, 30.0, 20.0);
}

#[test]
fn horizontal_inline_content_in_a_vertical_parent_lays_out_horizontally() {
    let mut d = Doc::new();
    let (_, body) = d.html_body();
    let c = d.el(
        body,
        "div",
        vertical(WritingMode::VerticalRl, |s| {
            s.width = LPA::Px(200.0);
            s.height = LPA::Px(100.0);
            s.font_size = 16.0;
        }),
    );
    let h = d.el(
        c,
        "div",
        horizontal_child(|s| {
            s.width = LPA::Px(100.0);
            s.font_size = 16.0;
        }),
    );
    d.text(h, "aa");
    let t = d.layout();
    let hb = get_any(&t, h);
    assert!(!hb.lines.is_empty());
    assert!(hb.lines.iter().all(|l| !l.vertical));
    assert!(hb.lines[0].fragments.iter().all(|f| f.vertical.is_none()));
    // The horizontal box sits at the block-start (right) edge, 16px tall (one line).
    let r = hb.dimensions.border_box();
    assert!(approx(r.x, 100.0) && approx(r.y, 0.0));
    assert!(approx(r.width, 100.0) && approx(r.height, 19.2));
}

#[test]
fn a_horizontal_child_too_deep_in_alternating_modes_falls_back_to_horizontal_layout() {
    let mut d = Doc::new();
    let (_, body) = d.html_body();
    let outer = d.el(body, "div", vertical(WritingMode::VerticalLr, |_| {}));
    let mut parent = outer;
    let mut mode = WritingMode::HorizontalTb;
    // One more alternating change than the limit.
    for _ in 0..=crate::vertical::MAX_VERTICAL_DEPTH {
        let style = if mode.is_vertical() {
            vertical(mode, |s| s.width = LPA::Px(10.0))
        } else {
            horizontal_child(|s| {
                s.width = LPA::Px(10.0);
                s.height = LPA::Px(10.0);
            })
        };
        parent = d.el(parent, "div", style);
        mode = if mode.is_vertical() {
            WritingMode::HorizontalTb
        } else {
            WritingMode::VerticalLr
        };
    }
    let t = d.layout();
    // The outer vertical box is laid out horizontally (as wide as the viewport).
    assert!(approx(rect(&t, outer).width, 800.0));
}
