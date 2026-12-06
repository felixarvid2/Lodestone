//! Floats, parts 1a and 1b: the placement of block boxes with `float: left | right`, their
//! effect on the flow, and the lines shortened around them.
//!
//! Fake metrics at 16px: 8px per character, a line is 19.2px tall.

use lode_css::{
    ComputedStyle, Display, Float, LengthPercentageAuto as LPA, Overflow, SizeKeyword as K,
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

#[test]
fn lines_start_after_a_left_float_and_use_the_full_width_below_it() {
    let mut d = Doc::new();
    let (_, body) = d.html_body();
    let f = d.el(body, "div", sized_float(Float::Left, 100.0, 50.0));
    let p = d.el(body, "p", block());
    d.text(p, "aa");
    d.el(p, "br", inline());
    d.text(p, "bb");
    d.el(p, "br", inline());
    d.text(p, "cc");
    d.el(p, "br", inline());
    d.text(p, "dd");
    let t = d.layout();
    let pb = get(&t, p);
    assert_eq!(line_texts(pb), ["aa", "bb", "cc", "dd"]);
    // Lines whose top edge is inside the float start after it, 700 wide.
    for (i, y) in [0.0, 19.2, 38.4].into_iter().enumerate() {
        assert_eq!(pb.lines[i].rect.x, 100.0);
        assert_eq!(pb.lines[i].rect.width, 700.0);
        assert!(approx(pb.lines[i].rect.y, y), "{:?}", pb.lines[i].rect);
        assert_eq!(pb.lines[i].fragments[0].origin.x, 100.0);
    }
    // The float's bottom is at 50: the last line starts at 57.6 and gets the full width.
    assert_eq!(pb.lines[3].rect.x, 0.0);
    assert_eq!(pb.lines[3].rect.width, 800.0);
    assert!(approx(pb.lines[3].rect.y, 57.6));
    assert_eq!(rect(get(&t, f)), (0.0, 0.0, 100.0, 50.0));
}

#[test]
fn lines_end_before_a_right_float() {
    let mut d = Doc::new();
    let (_, body) = d.html_body();
    d.el(body, "div", sized_float(Float::Right, 150.0, 100.0));
    let p = d.el(body, "p", block());
    d.text(p, "aa");
    let t = d.layout();
    let line = &get(&t, p).lines[0];
    assert_eq!(line.rect.x, 0.0);
    assert_eq!(line.rect.width, 650.0);
    assert_eq!(line.fragments[0].origin.x, 0.0);
}

#[test]
fn floats_reach_a_nested_block_that_does_not_establish_a_bfc() {
    let mut d = Doc::new();
    let (_, body) = d.html_body();
    d.el(body, "div", sized_float(Float::Left, 100.0, 50.0));
    let div = d.el(body, "div", block());
    d.text(div, "aa");
    let t = d.layout();
    let line = &get(&t, div).lines[0];
    assert_eq!(line.rect.x, 100.0);
    assert_eq!(line.rect.width, 700.0);
    assert_eq!(line.fragments[0].origin.x, 100.0);
}

#[test]
fn a_bfc_inside_the_block_is_not_shortened_by_its_floats() {
    let mut d = Doc::new();
    let (_, body) = d.html_body();
    d.el(body, "div", sized_float(Float::Left, 100.0, 50.0));
    let div = d.el(
        body,
        "div",
        ComputedStyle {
            overflow_x: Overflow::Hidden,
            ..block()
        },
    );
    d.text(div, "aa");
    let t = d.layout();
    let line = &get(&t, div).lines[0];
    assert_eq!(line.rect.x, 0.0);
    assert_eq!(line.rect.width, 800.0);
}

#[test]
fn a_word_that_does_not_fit_beside_a_float_moves_the_line_below_it() {
    let mut d = Doc::new();
    let (_, body) = d.html_body();
    let f = d.el(body, "div", sized_float(Float::Left, 100.0, 50.0));
    let p = d.el(body, "p", block());
    // 94 characters: 752px, more than the 700 beside the float and less than the 800 below it.
    d.text(p, &"x".repeat(94));
    let t = d.layout();
    let line = &get(&t, p).lines[0];
    assert_eq!(line.rect.x, 0.0);
    assert_eq!(line.rect.width, 800.0);
    assert_eq!(line.rect.y, 50.0);
    assert_eq!(line.fragments[0].width, 752.0);
    assert_eq!(rect(get(&t, f)), (0.0, 0.0, 100.0, 50.0));
}

#[test]
fn a_nested_float_is_placed_beside_the_outer_ones_and_both_shorten_lines() {
    let mut d = Doc::new();
    let (_, body) = d.html_body();
    let outer = d.el(body, "div", sized_float(Float::Left, 100.0, 50.0));
    let div = d.el(body, "div", block());
    let inner = d.el(div, "div", sized_float(Float::Left, 90.0, 20.0));
    d.text(div, "aa");
    let t = d.layout();
    // The nested float is placed beside the outer one, in the same formatting context.
    assert_eq!(rect(get(&t, inner)), (100.0, 0.0, 90.0, 20.0));
    assert_eq!(rect(get(&t, outer)), (0.0, 0.0, 100.0, 50.0));
    // The text (an anonymous block) starts after both left floats.
    let line = &get(&t, div).children[1].lines[0];
    assert_eq!(line.rect.x, 190.0);
    assert_eq!(line.rect.width, 610.0);
    assert_eq!(line.fragments[0].origin.x, 190.0);
}

#[test]
fn hostile_floats_keep_lines_finite() {
    let mut d = Doc::new();
    let (_, body) = d.html_body();
    d.el(
        body,
        "div",
        with(sized_float(Float::Left, 1e30, 1e30), |s| {
            s.margin.left = LPA::Px(-1e30);
            s.margin.top = LPA::Px(1e30);
        }),
    );
    d.el(body, "div", sized_float(Float::Right, f32::MAX, f32::MAX));
    let p = d.el(body, "p", block());
    d.text(p, "aa bb cc");
    let t = d.layout();
    for line in &get(&t, p).lines {
        let r = line.rect;
        assert!(
            r.x.is_finite() && r.y.is_finite() && r.width.is_finite() && r.height.is_finite(),
            "{r:?}"
        );
        assert!(r.width >= 0.0 && r.height >= 0.0, "{r:?}");
    }
}

#[test]
fn a_float_does_not_reach_the_content_after_its_block() {
    let mut d = Doc::new();
    let (_, body) = d.html_body();
    let div = d.el(body, "div", block());
    d.el(div, "div", sized_float(Float::Left, 100.0, 50.0));
    let p = d.el(body, "p", block());
    d.text(p, "aa");
    let t = d.layout();
    // The float is inside `div`, not in the body's flow: the next block is not shortened
    // (float containment is part 2).
    let line = &get(&t, p).lines[0];
    assert_eq!(line.rect.x, 0.0);
    assert_eq!(line.rect.width, 800.0);
}

#[test]
fn a_float_reaches_deeply_nested_blocks() {
    let mut d = Doc::new();
    let (_, body) = d.html_body();
    d.el(body, "div", sized_float(Float::Left, 100.0, 10.0));
    let mut parent = body;
    for _ in 0..200 {
        parent = d.el(parent, "div", block());
    }
    d.text(parent, "aa");
    let t = d.layout();
    let line = &get(&t, parent).lines[0];
    assert_eq!(line.rect.x, 100.0);
    assert_eq!(line.rect.width, 700.0);
}
