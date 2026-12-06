//! Floats, part 1a: the placement of block boxes with `float: left | right` and their effect
//! on the flow. Lines are not shortened around them yet (part 1b).
//!
//! Fake metrics at 16px: 8px per character, a line is 19.2px tall.

use lode_css::{
    Clear, ComputedStyle, Display, Float, LengthPercentageAuto as LPA, SizeKeyword as K,
};

use super::*;

fn floater(side: Float) -> ComputedStyle {
    ComputedStyle {
        display: Display::Block,
        float: side,
        ..ComputedStyle::default()
    }
}

fn with(mut s: ComputedStyle, f: impl FnOnce(&mut ComputedStyle)) -> ComputedStyle {
    f(&mut s);
    s
}

/// A float `w` wide and `h` tall.
fn sized_float(side: Float, w: f32, h: f32) -> ComputedStyle {
    with(floater(side), |s| {
        s.width = LPA::Px(w);
        s.height = LPA::Px(h);
    })
}

/// (x, y, width, height) of a box's content box.
fn rect(b: &LayoutBox) -> (f32, f32, f32, f32) {
    let c = b.dimensions.content;
    (c.x, c.y, c.width, c.height)
}

#[test]
fn a_left_float_sits_at_the_left_edge_and_takes_no_flow_space() {
    let mut d = Doc::new();
    let (_, body) = d.html_body();
    let f = d.el(body, "div", sized_float(Float::Left, 100.0, 50.0));
    let after = d.el(body, "div", sized(30.0));
    let t = d.layout();
    assert_eq!(rect(get(&t, f)), (0.0, 0.0, 100.0, 50.0));
    // The in-flow block after it starts at the top: the float takes no space.
    assert_eq!(rect(get(&t, after)), (0.0, 0.0, 800.0, 30.0));
    // The float adds nothing to the parent's height.
    assert_eq!(get(&t, body).dimensions.content.height, 30.0);
}

#[test]
fn left_floats_sit_side_by_side_until_one_does_not_fit() {
    let mut d = Doc::new();
    let (_, body) = d.html_body();
    let a = d.el(body, "div", sized_float(Float::Left, 100.0, 40.0));
    let b = d.el(body, "div", sized_float(Float::Left, 200.0, 30.0));
    // 100 + 200 + 600 > 800: below both floats, at the bottom of the lower one.
    let c = d.el(body, "div", sized_float(Float::Left, 600.0, 10.0));
    let t = d.layout();
    assert_eq!(rect(get(&t, a)), (0.0, 0.0, 100.0, 40.0));
    assert_eq!(rect(get(&t, b)), (100.0, 0.0, 200.0, 30.0));
    assert_eq!(rect(get(&t, c)), (0.0, 40.0, 600.0, 10.0));
}

#[test]
fn right_floats_sit_against_the_right_edge() {
    let mut d = Doc::new();
    let (_, body) = d.html_body();
    let a = d.el(body, "div", sized_float(Float::Right, 150.0, 20.0));
    let b = d.el(body, "div", sized_float(Float::Right, 60.0, 20.0));
    let left = d.el(body, "div", sized_float(Float::Left, 100.0, 20.0));
    let t = d.layout();
    assert_eq!(rect(get(&t, a)), (650.0, 0.0, 150.0, 20.0));
    // Beside the first right float, on its left.
    assert_eq!(rect(get(&t, b)), (590.0, 0.0, 60.0, 20.0));
    // A left float starts at the left edge, whatever right floats are there.
    assert_eq!(rect(get(&t, left)), (0.0, 0.0, 100.0, 20.0));
}

#[test]
fn a_float_moves_below_the_floats_it_does_not_fit_beside() {
    let mut d = Doc::new();
    let (_, body) = d.html_body();
    let a = d.el(body, "div", sized_float(Float::Left, 500.0, 100.0));
    let b = d.el(body, "div", sized_float(Float::Left, 400.0, 20.0));
    // It fits beside the first float, above the second one's bottom.
    let c = d.el(body, "div", sized_float(Float::Left, 100.0, 5.0));
    let t = d.layout();
    assert_eq!(rect(get(&t, a)), (0.0, 0.0, 500.0, 100.0));
    assert_eq!(rect(get(&t, b)), (0.0, 100.0, 400.0, 20.0));
    assert_eq!(rect(get(&t, c)), (500.0, 0.0, 100.0, 5.0));
}

#[test]
fn a_float_without_a_width_shrinks_to_fit_its_text() {
    let mut d = Doc::new();
    let (_, body) = d.html_body();
    let f = d.el(body, "div", floater(Float::Left));
    d.text(f, "aa bbbb c");
    let t = d.layout();
    // max-content is 72px ("aa bbbb c" is 9 characters).
    assert_eq!(rect(get(&t, f)), (0.0, 0.0, 72.0, 19.2));
}

#[test]
fn a_float_wider_than_the_content_box_overflows_on_its_side() {
    let mut d = Doc::new();
    let (_, body) = d.html_body();
    let left = d.el(body, "div", sized_float(Float::Left, 900.0, 10.0));
    let right = d.el(body, "div", sized_float(Float::Right, 900.0, 10.0));
    let t = d.layout();
    assert_eq!(rect(get(&t, left)), (0.0, 0.0, 900.0, 10.0));
    // Below the left float: its right edge is at -100.
    assert_eq!(rect(get(&t, right)), (-100.0, 10.0, 900.0, 10.0));
}

#[test]
fn float_margins_do_not_collapse_nor_move_the_flow() {
    let mut d = Doc::new();
    let (_, body) = d.html_body();
    let f = d.el(
        body,
        "div",
        with(sized_float(Float::Left, 100.0, 20.0), |s| {
            s.margin = margins(20.0, 0.0);
        }),
    );
    let after = d.el(body, "div", sized(10.0));
    let t = d.layout();
    // The margin box's top is the flow position; the content box is below its margin.
    assert_eq!(rect(get(&t, f)), (0.0, 20.0, 100.0, 20.0));
    assert_eq!(rect(get(&t, after)), (0.0, 0.0, 800.0, 10.0));
    assert_eq!(get(&t, body).dimensions.content.height, 10.0);
}

#[test]
fn a_float_does_not_add_to_the_intrinsic_widths_of_its_parent() {
    let mut d = Doc::new();
    let (_, body) = d.html_body();
    let p = d.el(body, "p", block());
    d.text(p, "x ");
    let ib = d.el(
        p,
        "div",
        with(inline(), |s| {
            s.display = Display::InlineBlock;
            s.size_keywords.width = K::MaxContent;
        }),
    );
    d.el(ib, "div", sized_float(Float::Left, 500.0, 10.0));
    d.text(ib, "aa");
    let t = d.layout();
    // The float is 500px wide but takes no space: only "aa" counts (16px).
    assert_eq!(get_any(&t, ib).dimensions.content.width, 16.0);
}

#[test]
fn floats_beyond_the_cap_are_laid_out_in_flow() {
    let mut d = Doc::new();
    let (_, body) = d.html_body();
    let mut all = Vec::new();
    for _ in 0..=crate::block::MAX_FLOATS {
        all.push(d.el(body, "div", sized_float(Float::Left, 100.0, 10.0)));
    }
    let t = d.layout();
    // The first MAX_FLOATS floats take no space; the last one is in flow and is the only
    // content of the body, so the body is as tall as it.
    assert_eq!(rect(get(&t, all[0])), (0.0, 0.0, 100.0, 10.0));
    assert_eq!(
        rect(get(&t, all[crate::block::MAX_FLOATS])),
        (0.0, 0.0, 100.0, 10.0)
    );
    assert_eq!(get(&t, body).dimensions.content.height, 10.0);
}

#[test]
fn float_has_no_effect_on_a_flex_item() {
    let mut d = Doc::new();
    let (_, body) = d.html_body();
    let flex = d.el(body, "div", with(block(), |s| s.display = Display::Flex));
    let a = d.el(flex, "div", with(sized(20.0), |s| s.width = LPA::Px(100.0)));
    let b = d.el(
        flex,
        "div",
        with(sized_float(Float::Left, 50.0, 20.0), |s| {
            s.display = Display::Block;
        }),
    );
    let t = d.layout();
    assert_eq!(rect(get(&t, a)), (0.0, 0.0, 100.0, 20.0));
    // An ordinary flex item beside the first one, not floated.
    assert_eq!(rect(get(&t, b)), (100.0, 0.0, 50.0, 20.0));
}

#[test]
fn hostile_float_sizes_stay_finite() {
    let mut d = Doc::new();
    let (_, body) = d.html_body();
    let f = d.el(
        body,
        "div",
        with(sized_float(Float::Right, 1e30, 1e30), |s| {
            s.margin.top = LPA::Px(-1e30);
            s.margin.left = LPA::Px(1e30);
        }),
    );
    let g = d.el(body, "div", sized_float(Float::Left, f32::MAX, f32::MAX));
    let t = d.layout();
    for b in [get(&t, f), get(&t, g)] {
        let c = b.dimensions.content;
        assert!(
            c.x.is_finite() && c.y.is_finite() && c.width.is_finite() && c.height.is_finite(),
            "{c:?}"
        );
        assert!(c.width >= 0.0 && c.height >= 0.0, "{c:?}");
    }
}

#[test]
fn a_float_inside_a_float_is_placed_in_its_parent() {
    let mut d = Doc::new();
    let (_, body) = d.html_body();
    let outer = d.el(
        body,
        "div",
        with(floater(Float::Left), |s| s.width = LPA::Px(300.0)),
    );
    let inner = d.el(outer, "div", sized_float(Float::Left, 100.0, 40.0));
    let t = d.layout();
    assert_eq!(rect(get(&t, inner)), (0.0, 0.0, 100.0, 40.0));
    // The outer float's margins do not collapse with the inner box's (it is a formatting
    // context root), but it does not contain the inner float yet (part 2).
    assert_eq!(get(&t, outer).dimensions.content.height, 0.0);
}

// `clear` (CSS 2.1 §9.5.2): a box that clears floats starts below them.

fn cleared(mut s: ComputedStyle, clear: Clear) -> ComputedStyle {
    s.clear = clear;
    s
}

#[test]
fn clear_left_moves_the_box_and_the_flow_below_a_left_float() {
    let mut d = Doc::new();
    let (_, body) = d.html_body();
    d.el(body, "div", sized_float(Float::Left, 100.0, 50.0));
    let a = d.el(body, "div", cleared(sized(10.0), Clear::Left));
    let b = d.el(body, "div", sized(10.0));
    let t = d.layout();
    // The clearance is above its top margin edge, so its border box starts there.
    assert_eq!(rect(get(&t, a)), (0.0, 50.0, 800.0, 10.0));
    // The content after it follows it.
    assert_eq!(rect(get(&t, b)), (0.0, 60.0, 800.0, 10.0));
    assert_eq!(get(&t, body).dimensions.content.height, 70.0);
}

#[test]
fn clear_left_and_right_only_clear_their_own_side() {
    let mut d = Doc::new();
    let (_, body) = d.html_body();
    d.el(body, "div", sized_float(Float::Right, 100.0, 50.0));
    let a = d.el(body, "div", cleared(sized(10.0), Clear::Left));
    let b = d.el(body, "div", cleared(sized(10.0), Clear::Right));
    let t = d.layout();
    // Only a right float is there: `clear: left` does not move the box.
    assert_eq!(rect(get(&t, a)), (0.0, 0.0, 800.0, 10.0));
    // `clear: right` does, below the right float.
    assert_eq!(rect(get(&t, b)), (0.0, 50.0, 800.0, 10.0));
}

#[test]
fn clear_both_moves_the_box_below_the_lowest_float_on_either_side() {
    let mut d = Doc::new();
    let (_, body) = d.html_body();
    d.el(body, "div", sized_float(Float::Left, 100.0, 40.0));
    d.el(body, "div", sized_float(Float::Right, 100.0, 60.0));
    let a = d.el(body, "div", cleared(sized(10.0), Clear::Both));
    let t = d.layout();
    // Below both, at the bottom of the lower one.
    assert_eq!(rect(get(&t, a)), (0.0, 60.0, 800.0, 10.0));
}

#[test]
fn clear_none_does_not_move_the_box() {
    let mut d = Doc::new();
    let (_, body) = d.html_body();
    d.el(body, "div", sized_float(Float::Left, 100.0, 50.0));
    let a = d.el(body, "div", cleared(sized(10.0), Clear::None));
    let t = d.layout();
    assert_eq!(rect(get(&t, a)), (0.0, 0.0, 800.0, 10.0));
}

#[test]
fn a_cleared_box_keeps_its_top_margin_below_the_float() {
    let mut d = Doc::new();
    let (_, body) = d.html_body();
    d.el(body, "div", sized_float(Float::Left, 100.0, 50.0));
    let a = d.el(
        body,
        "div",
        with(cleared(sized(10.0), Clear::Left), |s| {
            s.margin = margins(20.0, 0.0);
        }),
    );
    let t = d.layout();
    // The clearance puts its top margin edge at the float's bottom and the margin applies
    // below it, so the margins do not collapse with the float.
    assert_eq!(rect(get(&t, a)), (0.0, 70.0, 800.0, 10.0));
    assert_eq!(get(&t, body).dimensions.content.height, 80.0);
}

#[test]
fn clear_does_not_move_a_box_that_is_already_below_the_floats() {
    let mut d = Doc::new();
    let (_, body) = d.html_body();
    d.el(body, "div", sized_float(Float::Left, 100.0, 50.0));
    let above = d.el(body, "div", sized(60.0));
    let a = d.el(body, "div", cleared(sized(10.0), Clear::Both));
    let t = d.layout();
    // The in-flow block is already below the float (it takes no flow space), so the cleared
    // box follows it without moving.
    assert_eq!(rect(get(&t, above)), (0.0, 0.0, 800.0, 60.0));
    assert_eq!(rect(get(&t, a)), (0.0, 60.0, 800.0, 10.0));
}

#[test]
fn a_cleared_float_starts_below_the_floats_it_clears() {
    let mut d = Doc::new();
    let (_, body) = d.html_body();
    let a = d.el(body, "div", sized_float(Float::Left, 100.0, 50.0));
    // It would fit beside the first float; `clear: left` puts it below it instead.
    let b = d.el(
        body,
        "div",
        with(sized_float(Float::Left, 100.0, 20.0), |s| {
            s.clear = Clear::Left;
        }),
    );
    let c = d.el(body, "div", sized_float(Float::Left, 100.0, 10.0));
    let t = d.layout();
    assert_eq!(rect(get(&t, a)), (0.0, 0.0, 100.0, 50.0));
    assert_eq!(rect(get(&t, b)), (0.0, 50.0, 100.0, 20.0));
    // The next float still fits beside the first one (a float laid out below does not
    // shorten the space beside one above it).
    assert_eq!(rect(get(&t, c)), (100.0, 0.0, 100.0, 10.0));
}

#[test]
fn clear_inside_a_nested_block_clears_the_floats_of_that_block() {
    let mut d = Doc::new();
    let (_, body) = d.html_body();
    let outer = d.el(
        body,
        "div",
        with(floater(Float::Left), |s| {
            s.width = LPA::Px(200.0);
        }),
    );
    let inner = d.el(outer, "div", sized(20.0));
    d.el(inner, "div", sized_float(Float::Left, 100.0, 30.0));
    let a = d.el(inner, "div", cleared(sized(10.0), Clear::Left));
    let t = d.layout();
    // The float of the nested block is cleared; the outer float is not reached (part 1b).
    assert_eq!(rect(get(&t, a)), (0.0, 30.0, 200.0, 10.0));
}

#[test]
fn hostile_clear_layout_stays_finite() {
    let mut d = Doc::new();
    let (_, body) = d.html_body();
    for _ in 0..40 {
        d.el(body, "div", sized_float(Float::Left, 1e30, 1e30));
        d.el(body, "div", sized_float(Float::Right, 1e30, 1e30));
    }
    let a = d.el(body, "div", cleared(sized(10.0), Clear::Both));
    let t = d.layout();
    for b in [get(&t, body), get(&t, a)] {
        let c = b.dimensions.content;
        assert!(
            c.x.is_finite() && c.y.is_finite() && c.width.is_finite() && c.height.is_finite(),
            "{c:?}"
        );
    }
}
