//! Floats: the placement of block boxes with `float: left | right`, their effect on the flow
//! (part 1a) and the shortening of the lines beside them (part 1b-i).
//!
//! Fake metrics at 16px: 8px per character, a line is 19.2px tall.

use lode_css::{ComputedStyle, Display, Float, LengthPercentageAuto as LPA, SizeKeyword as K};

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

/// A `<p>` (block, no margins) with the text `s` in the body.
fn paragraph(d: &mut Doc, body: NodeId, s: &str) -> NodeId {
    let p = d.el(body, "p", block());
    d.text(p, s);
    p
}

/// The rect of line `i` of a box.
fn line_rect(b: &LayoutBox, i: usize) -> (f32, f32, f32, f32) {
    let r = b.lines[i].rect;
    (r.x, r.y, r.width, r.height)
}

#[test]
fn lines_beside_a_left_float_start_after_its_margin_box() {
    let mut d = Doc::new();
    let (_, body) = d.html_body();
    d.el(body, "div", sized_float(Float::Left, 100.0, 50.0));
    let p = paragraph(&mut d, body, &"word ".repeat(80));
    let t = d.layout();
    // A line is 19.2 tall: the lines whose top is inside the float are shortened.
    assert_eq!(line_rect(get(&t, p), 0), (100.0, 0.0, 700.0, 19.2));
    assert_eq!(line_rect(get(&t, p), 1), (100.0, 19.2, 700.0, 19.2));
    assert_eq!(line_rect(get(&t, p), 2), (100.0, 38.4, 700.0, 19.2));
    // The first line whose top is below the float's bottom (50) takes the full width.
    let (x, y, width, _) = line_rect(get(&t, p), 3);
    assert_eq!((x, width), (0.0, 800.0));
    assert!(approx(y, 57.6), "{y}");
    // Every fragment of a shortened line starts after the float.
    for line in &get(&t, p).lines[..3] {
        for f in &line.fragments {
            assert!(f.origin.x >= 100.0 - 1e-3, "{:?}", f.origin);
            assert!(f.origin.x + f.width <= 800.0 + 1e-3, "{:?}", f.origin);
        }
    }
}

#[test]
fn a_line_between_two_floats_fits_the_space_between_them() {
    let mut d = Doc::new();
    let (_, body) = d.html_body();
    d.el(body, "div", sized_float(Float::Left, 100.0, 50.0));
    d.el(body, "div", sized_float(Float::Right, 200.0, 50.0));
    let p = paragraph(&mut d, body, "aa bb");
    let t = d.layout();
    assert_eq!(line_rect(get(&t, p), 0), (100.0, 0.0, 500.0, 19.2));
    assert_eq!(get(&t, p).lines[0].fragments[0].origin.x, 100.0);
}

#[test]
fn lines_beside_a_right_float_end_before_it() {
    let mut d = Doc::new();
    let (_, body) = d.html_body();
    d.el(body, "div", sized_float(Float::Right, 150.0, 50.0));
    let p = paragraph(&mut d, body, &"word ".repeat(80));
    let t = d.layout();
    assert_eq!(line_rect(get(&t, p), 0), (0.0, 0.0, 650.0, 19.2));
    // The line is filled up to the float: 16 words of 40px fit in 650px.
    let text = &get(&t, p).lines[0]
        .fragments
        .iter()
        .map(|f| f.text.as_str())
        .collect::<String>();
    assert_eq!(text.trim_end().len(), 79, "{text:?}");
    // Below the float the line is full width again.
    let (x, y, width, _) = line_rect(get(&t, p), 3);
    assert_eq!((x, width), (0.0, 800.0));
    assert!(approx(y, 57.6), "{y}");
}

#[test]
fn lines_are_shortened_by_the_floats_of_an_ancestor() {
    let mut d = Doc::new();
    let (_, body) = d.html_body();
    d.el(body, "div", sized_float(Float::Left, 100.0, 50.0));
    let inner = d.el(body, "div", block());
    let p = paragraph(&mut d, inner, "aa bb");
    let t = d.layout();
    // The nested block does not establish a formatting context: the float reaches its lines.
    assert_eq!(line_rect(get(&t, p), 0), (100.0, 0.0, 700.0, 19.2));
}

#[test]
fn a_float_in_a_nested_block_shortens_the_lines_after_that_block() {
    let mut d = Doc::new();
    let (_, body) = d.html_body();
    let inner = d.el(body, "div", block());
    d.el(inner, "div", sized_float(Float::Left, 100.0, 50.0));
    let p = paragraph(&mut d, body, "aa bb");
    let t = d.layout();
    // The float belongs to the body's formatting context, so it shortens the next block too.
    assert_eq!(line_rect(get(&t, p), 0), (100.0, 0.0, 700.0, 19.2));
}

#[test]
fn a_float_does_not_shorten_the_lines_of_another_formatting_context() {
    let mut d = Doc::new();
    let (_, body) = d.html_body();
    let inner = d.el(
        body,
        "div",
        with(block(), |s| s.overflow_x = Overflow::Hidden),
    );
    d.el(inner, "div", sized_float(Float::Left, 100.0, 50.0));
    let p = paragraph(&mut d, body, "aa bb");
    let t = d.layout();
    // The inner block establishes a block formatting context: its float stays inside it.
    assert_eq!(line_rect(get(&t, p), 0), (0.0, 0.0, 800.0, 19.2));
}

#[test]
fn a_float_inside_a_float_shortens_only_the_outer_float_s_lines() {
    let mut d = Doc::new();
    let (_, body) = d.html_body();
    let outer = d.el(
        body,
        "div",
        with(sized_float(Float::Left, 300.0, 100.0), |s| {
            s.height = LPA::Px(100.0);
        }),
    );
    d.el(outer, "div", sized_float(Float::Left, 100.0, 50.0));
    let p = paragraph(&mut d, outer, "aa bb");
    let t = d.layout();
    // The inner float shortens the lines inside the outer one.
    assert_eq!(line_rect(get(&t, p), 0), (100.0, 0.0, 200.0, 19.2));
    // The outer float's own margin box is not affected by it.
    assert_eq!(rect(get(&t, outer)), (0.0, 0.0, 300.0, 100.0));
}

#[test]
fn text_align_works_in_the_space_beside_a_float() {
    let mut d = Doc::new();
    let (_, body) = d.html_body();
    d.el(body, "div", sized_float(Float::Left, 100.0, 50.0));
    let p = d.el(
        body,
        "p",
        with(block(), |s| s.text_align = TextAlign::Right),
    );
    d.text(p, "aa bb");
    let t = d.layout();
    // The shortened line ends at the content box's right edge.
    let f = &get(&t, p).lines[0].fragments[0];
    assert_eq!(f.origin.x + f.width, 800.0);
    assert_eq!(line_rect(get(&t, p), 0), (100.0, 0.0, 700.0, 19.2));
}

#[test]
fn a_float_with_hostile_sizes_keeps_line_bounds_finite() {
    let mut d = Doc::new();
    let (_, body) = d.html_body();
    d.el(
        body,
        "div",
        with(sized_float(Float::Left, f32::MAX, f32::MAX), |s| {
            s.margin.left = LPA::Px(1e30);
        }),
    );
    d.el(body, "div", sized_float(Float::Right, -1e30, 1e30));
    let p = paragraph(&mut d, body, &"word ".repeat(20));
    let t = d.layout();
    for (i, line) in get(&t, p).lines.iter().enumerate() {
        let r = line.rect;
        assert!(
            r.x.is_finite() && r.y.is_finite() && r.width.is_finite() && r.height.is_finite(),
            "line {i}: {r:?}"
        );
        assert!(r.width >= 0.0, "line {i}: {r:?}");
        for f in &line.fragments {
            assert!(
                f.origin.x.is_finite() && f.width.is_finite(),
                "line {i}: {f:?}"
            );
        }
    }
}
