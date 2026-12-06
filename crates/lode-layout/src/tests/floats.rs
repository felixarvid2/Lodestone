//! Floats: the placement of block boxes with `float: left | right`, their effect on the flow,
//! and the lines shortened beside them (CSS 2.1 §9.5).
//!
//! Fake metrics at 16px: 8px per character, a line is 19.2px tall.

use lode_css::{
    ComputedStyle, Display, Float, LengthPercentage as LP, LengthPercentageAuto as LPA, Overflow,
    SizeKeyword as K, TextAlign,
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

// ------------------------------------------------- lines shortened beside floats

/// The anonymous block holding the text of `b` (a float and the text after it are separate
/// block-level children, so the text gets an anonymous block of its own).
fn text_block(b: &LayoutBox) -> &LayoutBox {
    b.children
        .iter()
        .find(|c| c.kind == BoxKind::AnonymousBlock)
        .expect("an anonymous block holds the text")
}

/// The (x, y, width) of each line box of `b`.
fn line_rects(b: &LayoutBox) -> Vec<(f32, f32, f32)> {
    b.lines
        .iter()
        .map(|l| (l.rect.x, l.rect.y, l.rect.width))
        .collect()
}

#[test]
fn a_line_starts_after_a_left_float_and_is_shortened() {
    let mut d = Doc::new();
    let (_, body) = d.html_body();
    let p = d.el(body, "p", block());
    let f = d.el(p, "div", sized_float(Float::Left, 700.0, 38.4));
    d.text(p, "aa bb cc dd ee ff gg hh ii jj kk");
    let t = d.layout();
    assert_eq!(rect(get(&t, f)), (0.0, 0.0, 700.0, 38.4));
    let b = text_block(get(&t, p));
    // Beside the float: 100px wide (12 characters) from its right edge; below it: the full
    // width from the content edge.
    assert_eq!(
        line_texts(b),
        vec!["aa bb cc dd", "ee ff gg hh", "ii jj kk"]
    );
    assert_eq!(
        line_rects(b),
        vec![
            (700.0, 0.0, 100.0),
            (700.0, 19.2, 100.0),
            (0.0, 38.4, 800.0),
        ]
    );
    assert_eq!(b.lines[0].fragments[0].origin.x, 700.0);
    assert_eq!(b.lines[2].fragments[0].origin.x, 0.0);
}

#[test]
fn a_line_ends_before_a_right_float() {
    let mut d = Doc::new();
    let (_, body) = d.html_body();
    let p = d.el(body, "p", block());
    let f = d.el(p, "div", sized_float(Float::Right, 700.0, 38.4));
    d.text(p, "aa bb cc dd ee");
    let t = d.layout();
    assert_eq!(rect(get(&t, f)), (100.0, 0.0, 700.0, 38.4));
    let b = text_block(get(&t, p));
    // Beside the float: 100px wide from the content edge.
    assert_eq!(line_texts(b), vec!["aa bb cc dd", "ee"]);
    assert_eq!(line_rects(b), vec![(0.0, 0.0, 100.0), (0.0, 19.2, 100.0)]);
    assert_eq!(b.lines[0].fragments[0].origin.x, 0.0);
}

#[test]
fn a_line_between_a_left_and_a_right_float_is_shortened_on_both_sides() {
    let mut d = Doc::new();
    let (_, body) = d.html_body();
    let p = d.el(body, "p", block());
    let left = d.el(p, "div", sized_float(Float::Left, 300.0, 38.4));
    let right = d.el(p, "div", sized_float(Float::Right, 300.0, 38.4));
    d.text(p, "aa bb cc dd ee");
    let t = d.layout();
    assert_eq!(rect(get(&t, left)), (0.0, 0.0, 300.0, 38.4));
    // Beside the left float, against the right edge.
    assert_eq!(rect(get(&t, right)), (500.0, 0.0, 300.0, 38.4));
    let b = text_block(get(&t, p));
    // 200px wide between the floats: "aa bb cc dd ee" fits (112px).
    assert_eq!(line_texts(b), vec!["aa bb cc dd ee"]);
    assert_eq!(line_rects(b), vec![(300.0, 0.0, 200.0)]);
    assert_eq!(b.lines[0].fragments[0].origin.x, 300.0);
}

#[test]
fn a_word_that_does_not_fit_beside_a_float_moves_the_line_below_it() {
    let mut d = Doc::new();
    let (_, body) = d.html_body();
    let p = d.el(body, "p", block());
    // One line tall: below it the whole width is available.
    let f = d.el(p, "div", sized_float(Float::Left, 700.0, 19.2));
    // 120px, wider than the 100px beside the float.
    d.text(p, "aaaaaaaaaaaaaaa");
    let t = d.layout();
    assert_eq!(rect(get(&t, f)), (0.0, 0.0, 700.0, 19.2));
    let b = text_block(get(&t, p));
    assert_eq!(line_texts(b), vec!["aaaaaaaaaaaaaaa"]);
    assert_eq!(line_rects(b), vec![(0.0, 19.2, 800.0)]);
    assert_eq!(b.lines[0].fragments[0].origin.x, 0.0);
}

#[test]
fn a_float_shortens_the_lines_of_a_nested_block() {
    let mut d = Doc::new();
    let (_, body) = d.html_body();
    let outer = d.el(body, "div", block());
    d.el(outer, "div", sized_float(Float::Left, 700.0, 38.4));
    let p = d.el(outer, "p", block());
    d.text(p, "aa bb cc dd ee");
    let t = d.layout();
    // The nested block does not establish a formatting context: the float reaches its lines.
    let b = get(&t, p);
    assert_eq!(line_texts(b), vec!["aa bb cc dd", "ee"]);
    assert_eq!(
        line_rects(b),
        vec![(700.0, 0.0, 100.0), (700.0, 19.2, 100.0)]
    );
}

#[test]
fn a_float_reaches_the_lines_of_blocks_two_levels_down() {
    let mut d = Doc::new();
    let (_, body) = d.html_body();
    let outer = d.el(body, "div", block());
    d.el(outer, "div", sized_float(Float::Left, 700.0, 38.4));
    let mid = d.el(outer, "div", block());
    let p = d.el(mid, "p", block());
    d.text(p, "aa bb cc dd ee");
    let t = d.layout();
    let b = get(&t, p);
    assert_eq!(
        line_rects(b),
        vec![(700.0, 0.0, 100.0), (700.0, 19.2, 100.0)]
    );
}

#[test]
fn a_block_that_establishes_a_bfc_sees_no_outside_float() {
    let mut d = Doc::new();
    let (_, body) = d.html_body();
    let f = d.el(body, "div", sized_float(Float::Left, 700.0, 38.4));
    let p = d.el(
        body,
        "p",
        with(block(), |s| s.overflow_x = Overflow::Hidden),
    );
    d.text(p, "aa bb cc dd ee");
    let t = d.layout();
    assert_eq!(rect(get(&t, f)), (0.0, 0.0, 700.0, 38.4));
    // The lines of a block formatting context are not shortened by an outside float.
    let b = get(&t, p);
    assert_eq!(line_texts(b), vec!["aa bb cc dd ee"]);
    assert_eq!(line_rects(b), vec![(0.0, 0.0, 800.0)]);
}

#[test]
fn a_float_in_a_nested_block_is_placed_beside_the_outer_ones() {
    let mut d = Doc::new();
    let (_, body) = d.html_body();
    let outer = d.el(body, "div", block());
    let a = d.el(outer, "div", sized_float(Float::Left, 100.0, 40.0));
    let p = d.el(outer, "p", block());
    let b = d.el(p, "div", sized_float(Float::Left, 100.0, 20.0));
    let t = d.layout();
    assert_eq!(rect(get(&t, a)), (0.0, 0.0, 100.0, 40.0));
    // Beside the float laid out in the outer block.
    assert_eq!(rect(get(&t, b)), (100.0, 0.0, 100.0, 20.0));
}

#[test]
fn text_align_uses_the_width_beside_a_float() {
    let mut d = Doc::new();
    let (_, body) = d.html_body();
    let p = d.el(
        body,
        "p",
        with(block(), |s| s.text_align = TextAlign::Center),
    );
    let f = d.el(p, "div", sized_float(Float::Left, 100.0, 19.2));
    d.text(p, "aa");
    let t = d.layout();
    assert_eq!(rect(get(&t, f)), (0.0, 0.0, 100.0, 19.2));
    // Centred in the 700px from the float's right edge: (700 - 16) / 2 = 342.
    let b = text_block(get(&t, p));
    assert_eq!(b.lines[0].fragments[0].origin.x, 442.0);
    assert_eq!(line_rects(b), vec![(100.0, 0.0, 700.0)]);
}

#[test]
fn text_indent_starts_right_of_a_left_float() {
    let mut d = Doc::new();
    let (_, body) = d.html_body();
    let p = d.el(body, "p", with(block(), |s| s.text_indent = LP::Px(200.0)));
    let f = d.el(p, "div", sized_float(Float::Left, 100.0, 19.2));
    d.text(p, "aa bb cc dd ee");
    let t = d.layout();
    assert_eq!(rect(get(&t, f)), (0.0, 0.0, 100.0, 19.2));
    // The indent (200px) wins over the float's right edge (100px).
    let b = text_block(get(&t, p));
    assert_eq!(line_rects(b), vec![(200.0, 0.0, 600.0)]);
    assert_eq!(b.lines[0].fragments[0].origin.x, 200.0);
}
