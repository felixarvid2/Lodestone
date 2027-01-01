//! Viewport units, `ch` / `ex`, and `calc()` / `min()` / `max()` / `clamp()`.

use lode_css::*;
use lode_dom::{Attribute, Document};

/// The computed style of a `<div style="{decl}">` inside `html > body` (no stylesheets), with
/// the given viewport.
fn at(decl: &str, width: f32, height: f32) -> ComputedStyle {
    let mut d = Document::new();
    let root = d.root();
    let add = |d: &mut Document, parent, name: &str, attrs: Vec<Attribute>| {
        let n = d.create_element(name, attrs);
        d.append_child(parent, n).unwrap();
        n
    };
    let html = add(&mut d, root, "html", vec![]);
    let body = add(&mut d, html, "body", vec![]);
    let div = add(&mut d, body, "div", vec![Attribute::new("style", decl)]);
    let st = compute_styles_with_viewport(
        &d,
        &[],
        Viewport {
            width,
            height,
            device_pixel_ratio: 1.0,
        },
    );
    st.get(div).unwrap().clone()
}

fn one(decl: &str) -> ComputedStyle {
    at(decl, 800.0, 600.0)
}

fn w(decl: &str) -> LengthPercentageAuto {
    one(&format!("width: {decl}")).width
}

fn px(v: f32) -> LengthPercentageAuto {
    LengthPercentageAuto::Px(v)
}

fn calc_of(v: LengthPercentageAuto) -> Calc {
    match v {
        LengthPercentageAuto::Calc(c) => (*c).clone(),
        other => panic!("expected a Calc, got {other:?}"),
    }
}

// ---------- viewport units ----------

#[test]
fn viewport_units_resolve_against_the_viewport() {
    let s = at("width: 10vw; height: 10vh", 1000.0, 500.0);
    assert_eq!((s.width, s.height), (px(100.0), px(50.0)));
    let s = at("width: 10vmin; height: 10vmax", 1000.0, 500.0);
    assert_eq!((s.width, s.height), (px(50.0), px(100.0)));
    let s = at("width: 10vmin; height: 10vmax", 300.0, 900.0);
    assert_eq!((s.width, s.height), (px(30.0), px(90.0)));
    // Case-insensitive, fractional, negative where negatives are allowed.
    assert_eq!(at("width: 12.5VW", 800.0, 600.0).width, px(100.0));
    assert_eq!(at("margin-top: -5vh", 800.0, 600.0).margin.top, px(-30.0));
    assert_eq!(
        at("padding-left: 1vw", 800.0, 600.0).padding.left,
        LengthPercentage::Px(8.0)
    );
}

#[test]
fn default_compute_styles_uses_the_default_viewport() {
    let mut d = Document::new();
    let r = d.root();
    let html = d.create_element("html", vec![]);
    d.append_child(r, html).unwrap();
    let div = d.create_element("div", vec![Attribute::new("style", "width: 50vw")]);
    d.append_child(html, div).unwrap();
    assert_eq!(compute_styles(&d, &[]).get(div).unwrap().width, px(400.0));
    let vp = Viewport {
        width: 200.0,
        height: 100.0,
        device_pixel_ratio: 1.0,
    };
    let st = compute_styles_with_viewport(&d, &[], vp);
    assert_eq!(st.get(div).unwrap().width, px(100.0));
}

#[test]
fn bad_viewports_are_treated_as_zero() {
    for vp in [f32::NAN, f32::INFINITY, -50.0] {
        assert_eq!(at("width: 10vw", vp, vp).width, px(0.0));
    }
}

#[test]
fn viewport_units_in_font_size_and_line_height() {
    let s = at("font-size: 5vw; line-height: 10vh", 800.0, 600.0);
    assert_eq!(s.font_size, 40.0);
    assert_eq!(s.line_height, LineHeight::Px(60.0));
    // Negative font sizes are invalid.
    assert_eq!(at("font-size: -5vw", 800.0, 600.0).font_size, 16.0);
}

// ---------- ch / ex ----------

fn near(v: LengthPercentageAuto, want: f32) {
    match v {
        LengthPercentageAuto::Px(p) => assert!((p - want).abs() < 0.01, "{p} != {want}"),
        other => panic!("expected px, got {other:?}"),
    }
}

#[test]
fn ch_and_ex_follow_the_font_family_and_weight() {
    // (decl, 1ch / 1em, 1ex / 1em) of the bundled face the declaration selects.
    let cases = [
        ("", 1024.0 / 2048.0, 940.0 / 2048.0),
        ("font-family: sans-serif", 1139.0 / 2048.0, 1082.0 / 2048.0),
        ("font-family: serif", 1024.0 / 2048.0, 940.0 / 2048.0),
        ("font-family: monospace", 1233.0 / 2048.0, 1120.0 / 2048.0),
        ("font-weight: bold", 1024.0 / 2048.0, 940.0 / 2048.0),
        (
            "font-family: serif; font-weight: 700",
            1024.0 / 2048.0,
            940.0 / 2048.0,
        ),
    ];
    for (decl, ch, ex) in cases {
        let s = one(&format!("{decl}; font-size: 20px; width: 4ch; height: 6ex"));
        near(s.width, 4.0 * 20.0 * ch);
        near(s.height, 6.0 * 20.0 * ex);
    }
}

#[test]
fn ch_and_ex_in_calc_and_with_other_syntax() {
    let ch = 20.0 * 1233.0 / 2048.0;
    let ex = 20.0 * 1120.0 / 2048.0;
    let m = |d: &str| {
        one(&format!(
            "font-size: 20px; font-family: monospace; width: {d}"
        ))
        .width
    };
    near(m("calc(2ch + 2ex)"), 2.0 * ch + 2.0 * ex);
    near(m("calc(1ch + 5px)"), ch + 5.0);
    near(m("calc(3 * 1ex)"), 3.0 * ex);
    near(m("max(1ch, 1ex)"), ch.max(ex));
    near(m("min(1ch, 1ex, 100px)"), ch.min(ex));
    near(m("calc(1em - 1ch)"), 20.0 - ch);
    near(m("0.5ch"), 0.5 * ch);
    near(m("1CH"), ch);
    // Mixed with a percentage the result stays a calc, resolved at layout time.
    assert!(matches!(
        m("calc(50% + 1ch)"),
        LengthPercentageAuto::Calc(_)
    ));
}

#[test]
fn ch_and_ex_in_font_size_use_the_parents_font() {
    // The element's own font-family does not affect its own font-size; the parent's does.
    let mut d = Document::new();
    let root = d.root();
    let html = d.create_element("html", vec![]);
    d.append_child(root, html).unwrap();
    let body = d.create_element("body", vec![Attribute::new("style", "font-family: serif")]);
    d.append_child(html, body).unwrap();
    let div = d.create_element(
        "div",
        vec![Attribute::new(
            "style",
            "font-family: monospace, monospace; font-size: 10ex",
        )],
    );
    d.append_child(body, div).unwrap();
    let st = compute_styles_with_viewport(
        &d,
        &[],
        Viewport {
            width: 800.0,
            height: 600.0,
            device_pixel_ratio: 1.0,
        },
    );
    let fs = st.get(div).unwrap().font_size;
    let want = 10.0 * 16.0 * 940.0 / 2048.0;
    assert!((fs - want).abs() < 0.01, "{fs} vs {want}");
}

// ---------- calc ----------

#[test]
fn calc_of_one_kind_folds_to_a_plain_value() {
    assert_eq!(w("calc(1px + 2px)"), px(3.0));
    assert_eq!(w("calc(10px - 4px)"), px(6.0));
    assert_eq!(w("calc(10px - -4px)"), px(14.0));
    assert_eq!(w("calc(2 * (3px + 1px))"), px(8.0));
    assert_eq!(w("calc((3px + 1px) * 2)"), px(8.0));
    assert_eq!(w("calc(10px / 4)"), px(2.5));
    assert_eq!(w("calc(1em + 1rem)"), px(32.0));
    assert_eq!(w("calc(50% + 25%)"), LengthPercentageAuto::Percent(75.0));
    assert_eq!(w("calc(100% / 4)"), LengthPercentageAuto::Percent(25.0));
    assert_eq!(w("CALC(1PX + 2Px)"), px(3.0));
    assert_eq!(w("calc(calc(1px))"), px(1.0));
    assert_eq!(w("calc(1in + 1pt)"), px(96.0 + 4.0 / 3.0));
    // The unitless number 0 is not a length inside calc().
    assert_eq!(w("calc(0)"), LengthPercentageAuto::Auto);
}

#[test]
fn calc_mixing_percent_and_length_resolves_at_layout_time() {
    let c = calc_of(w("calc(50% - 10px)"));
    assert_eq!(c.resolve(200.0), 90.0);
    assert_eq!(c.resolve(0.0), -10.0);
    // Units resolve to px, the percentage stays.
    let s = one("font-size: 10px; width: calc(2em + 10% + 1vw)");
    let c = calc_of(s.width);
    assert_eq!((c.value.px, c.value.percent), (28.0, 10.0));
    assert_eq!(c.resolve(100.0), 38.0);
    // Scaling and division keep the percentage.
    let c = calc_of(w("calc((10px + 20%) * 2 / 4)"));
    assert_eq!((c.value.px, c.value.percent), (5.0, 10.0));
}

#[test]
fn calc_in_every_length_property() {
    let s = one(
        "margin: calc(1px + 1%) auto calc(2px) calc(10% - 1px); padding: calc(5px + 5%); \
         border: calc(1px + 1px) solid; height: calc(100% - 3px); \
         font-size: calc(10px + 1em); line-height: calc(1px + 10%)",
    );
    assert_eq!(calc_of(s.margin.top).resolve(100.0), 2.0);
    assert_eq!(s.margin.right, LengthPercentageAuto::Auto);
    assert_eq!(s.margin.bottom, px(2.0));
    assert_eq!(calc_of(s.margin.left).resolve(100.0), 9.0);
    match s.padding.left {
        LengthPercentage::Calc(c) => assert_eq!(c.resolve(100.0), 10.0),
        other => panic!("{other:?}"),
    }
    assert_eq!(s.border_width, Edges::all(2.0));
    assert_eq!(calc_of(s.height).resolve(50.0), 47.0);
    // em in font-size is relative to the parent font size (16px).
    assert_eq!(s.font_size, 26.0);
    // Percent in line-height is of the element's own font size.
    match s.line_height {
        LineHeight::Px(v) => assert!((v - 3.6).abs() < 1e-4, "{v}"),
        other => panic!("{other:?}"),
    }
}

#[test]
fn calc_font_size_percent_and_line_height_number() {
    assert_eq!(one("font-size: calc(50% + 2px)").font_size, 10.0);
    assert_eq!(
        one("line-height: calc(1.5 * 2)").line_height,
        LineHeight::Px(48.0)
    );
    assert_eq!(
        one("line-height: calc(3 - 5)").line_height,
        LineHeight::Px(0.0)
    );
    assert_eq!(
        one("line-height: calc(10px * 2)").line_height,
        LineHeight::Px(20.0)
    );
    // A number-valued calc is not a width.
    assert_eq!(w("calc(1 + 2)"), LengthPercentageAuto::Auto);
}

#[test]
fn calc_in_the_inherited_font_size_chain() {
    let mut d = Document::new();
    let r = d.root();
    let html = d.create_element(
        "html",
        vec![Attribute::new("style", "font-size: calc(10px + 2px)")],
    );
    d.append_child(r, html).unwrap();
    let div = d.create_element(
        "div",
        vec![Attribute::new("style", "width: 2rem; font-size: calc(2em)")],
    );
    d.append_child(html, div).unwrap();
    let st = compute_styles(&d, &[]);
    let s = st.get(div).unwrap();
    assert_eq!(s.font_size, 24.0);
    assert_eq!(s.width, px(24.0));
}

#[test]
fn negative_calc_results_are_clamped_by_the_property() {
    let s = one(
        "padding-top: calc(1px - 5px); border: calc(1px - 5px) solid; font-size: calc(1px - 5px)",
    );
    assert_eq!(s.border_width, Edges::all(0.0));
    assert_eq!(s.font_size, 0.0);
    match s.padding.top {
        LengthPercentage::Px(v) => assert!(v <= 0.0),
        other => panic!("{other:?}"),
    }
    assert_eq!(one("margin-top: calc(1px - 5px)").margin.top, px(-4.0));
}

// ---------- min / max / clamp ----------

#[test]
fn min_max_clamp_of_one_kind_fold() {
    assert_eq!(w("min(10px, 20px)"), px(10.0));
    assert_eq!(w("max(10px, 20px, 5px)"), px(20.0));
    assert_eq!(w("clamp(10px, 5px, 20px)"), px(10.0));
    assert_eq!(w("clamp(10px, 15px, 20px)"), px(15.0));
    assert_eq!(w("clamp(10px, 50px, 20px)"), px(20.0));
    // When min > max, the minimum wins.
    assert_eq!(w("clamp(30px, 15px, 20px)"), px(30.0));
    assert_eq!(w("min(10%, 20%)"), LengthPercentageAuto::Percent(10.0));
    assert_eq!(w("max(1em, 5px)"), px(16.0));
    assert_eq!(w("min(1em, 5px)"), px(5.0));
    // vw only resolves with the viewport.
    assert_eq!(w("clamp(10px, 50vw, 100px)"), px(100.0));
    assert_eq!(
        at("width: clamp(10px, 50vw, 100px)", 100.0, 100.0).width,
        px(50.0)
    );
    assert_eq!(
        at("width: clamp(10px, 50vw, 100px)", 10.0, 10.0).width,
        px(10.0)
    );
    assert_eq!(w("MIN(1px, 2px)"), px(1.0));
    assert_eq!(w("min(5px)"), px(5.0));
    assert_eq!(w("calc(min(10px, 20px) + max(1px, 2px))"), px(12.0));
}

#[test]
fn clamp_none_leaves_a_side_open_and_negation_keeps_the_minimum_winning() {
    // CSS Values 4 §10.2: `none` as the first or third argument of clamp() leaves that side
    // open. The minimum still wins over the maximum when they are in the wrong order.
    assert_eq!(w("clamp(none, 30px, 33px)"), px(30.0));
    assert_eq!(w("clamp(none, 33px, 30px)"), px(30.0));
    assert_eq!(w("clamp(30px, 33px, none)"), px(33.0));
    assert_eq!(w("clamp(33px, 30px, none)"), px(33.0));
    assert_eq!(w("clamp(none, 30px, none)"), px(30.0));
    assert_eq!(w("clamp(NONE, 30px, 33px)"), px(30.0));
    assert_eq!(w("clamp(none, 1em / 1rem * 1px, none)"), px(1.0));
    assert_eq!(w("clamp(1000px, 1em / 1rem * 1px, none)"), px(1000.0));
    // Negative bounds and negating the whole clamp.
    assert_eq!(w("clamp(-30px, -20px, -10px)"), px(-20.0));
    assert_eq!(w("clamp(-30px, -100px, -10px)"), px(-30.0));
    assert_eq!(w("clamp(-30px, 100px, -10px)"), px(-10.0));
    assert_eq!(w("clamp(-10px, 100px, -30px)"), px(-10.0));
    assert_eq!(w("clamp(-10px, -100px, -30px)"), px(-10.0));
    assert_eq!(w("calc(0px + clamp(10px, 20px, 30px))"), px(20.0));
    assert_eq!(w("calc(0px - clamp(10px, 20px, 30px))"), px(-20.0));
    assert_eq!(w("calc(0px + clamp(30px, 100px, 20px))"), px(30.0));
    assert_eq!(w("calc(0px - clamp(30px, 100px, 20px))"), px(-30.0));
    // Bounds that only cross after relative units resolve are negated exactly too.
    let s = at(
        "font-size: 20px; width: calc(0px - clamp(1em, 2px, 0.5em))",
        800.0,
        600.0,
    );
    assert_eq!(s.width, px(-20.0));
    let s = at(
        "font-size: 20px; width: calc(0px - clamp(1em, 2em, 3em))",
        800.0,
        600.0,
    );
    assert_eq!(s.width, px(-40.0));
    // A percentage clamp whose bounds cross keeps the minimum winning (`-30%`).
    assert_eq!(
        w("calc(0% - clamp(30%, 100%, 20%))"),
        LengthPercentageAuto::Percent(-30.0)
    );
    // Bounds that cannot be compared at parse time keep an exact calculation term.
    let c = calc_of(w("calc(0% - clamp(1em, 2px, 1rem))"));
    assert_eq!(c.resolve(1000.0), -16.0);
    // The same syntax computes in colour channels, numbers and letter-spacing.
    assert_eq!(
        one("color: rgb(clamp(none, 30, 33) 0 0)").color,
        Color::rgb(30, 0, 0)
    );
    assert_eq!(one("z-index: clamp(none, 30, 33)").z_index, Some(30));
    for bad in [
        "clamp(10, none, 20)",
        "clamp(10, 15 + none, 20)",
        "clamp(none + 10, 15, 20)",
        "clamp(-none, 15, 20)",
        "clamp(10, abs(none), 20)",
        "clamp(10, sign(none), 20)",
        "clamp(10, progress(none, none, none), 20)",
    ] {
        assert_eq!(one(&format!("z-index: {bad}")).z_index, None, "{bad}");
    }
    assert_eq!(
        one("letter-spacing: clamp(none, 30px, 33px)").letter_spacing,
        30.0
    );
}

#[test]
fn clamp_none_with_relative_units_resolves_at_computed_time() {
    let s = at(
        "font-size: 20px; width: clamp(1600px / 1em * 1px, 1em / 1rem * 1px, none); \
         letter-spacing: clamp(1000px, 1em / 1rem * 1px, none)",
        800.0,
        600.0,
    );
    assert_eq!(s.width, px(80.0));
    assert_eq!(s.letter_spacing, 1000.0);
}

#[test]
fn min_max_clamp_with_percentages_resolve_at_layout_time() {
    let c = calc_of(w("min(100%, 600px)"));
    assert_eq!((c.resolve(1000.0), c.resolve(300.0)), (600.0, 300.0));
    let c = calc_of(w("max(10%, 50px)"));
    assert_eq!((c.resolve(1000.0), c.resolve(100.0)), (100.0, 50.0));
    let c = calc_of(w("clamp(100px, 50%, 300px)"));
    assert_eq!(
        (c.resolve(100.0), c.resolve(400.0), c.resolve(2000.0)),
        (100.0, 200.0, 300.0)
    );
    let c = calc_of(w("min(5px, 10px, 3%)"));
    assert_eq!((c.resolve(100.0), c.resolve(1000.0)), (3.0, 5.0));
    // A bounded value can be shifted and scaled.
    let c = calc_of(w("calc(min(100%, 600px) - 20px)"));
    assert_eq!((c.resolve(1000.0), c.resolve(300.0)), (580.0, 280.0));
    let c = calc_of(w("calc(min(100%, 600px) / 2)"));
    assert_eq!((c.resolve(1000.0), c.resolve(300.0)), (300.0, 150.0));
    // Negation swaps the bounds: -min(a, b) = max(-a, -b).
    let c = calc_of(w("calc(-1 * min(100%, 600px) + 1000px)"));
    assert_eq!((c.resolve(1000.0), c.resolve(300.0)), (400.0, 700.0));
    // Viewport units mixed with percentages resolve their part at style time.
    let c = calc_of(w("min(100%, 90vw)"));
    assert_eq!((c.resolve(1000.0), c.resolve(100.0)), (720.0, 100.0));
}

#[test]
fn calc_on_percentages_in_heights_keeps_the_percentage() {
    let c = calc_of(one("height: min(50%, 200px)").height);
    assert_eq!(c.resolve(1000.0), 200.0);
}

// ---------- invalid ----------

#[test]
fn invalid_expressions_drop_the_declaration() {
    for bad in [
        "calc()",
        "calc(1px +)",
        "calc(+ 1px)",
        "calc(1px 2px)",
        "calc(1px + 2)",
        "calc(1px * 2px)",
        "calc(2 / 1px)",
        "calc(1px+2px)",
        "calc(1px, 2px)",
        "calc(1px))",
        "calc(1px) 2px",
        "calc(foo)",
        "calc(1px + red)",
        "calc(1fr)",
        "calc(1px + url(x))",
        "calc(1px + unknown(2px))",
        "min()",
        "min(1px,)",
        "min(1px, 2)",
        "max(,1px)",
        "clamp(1px, 2px)",
        "clamp(1px, 2px, 3px, 4px)",
        "clamp(1px, 2, 3px)",
        "clamp(none, none, none)",
        "clamp(10px, none, 20px)",
        "clamp(none, none + 1, none)",
        "clamp(none + 10px, 15px, 20px)",
        "clamp(none / 10, 15px, 20px)",
        "clamp(-none, 1px, 1px)",
        "clamp(10px, 15px, abs(none))",
        "clamp(none, 1px)",
        "clamp(none, 1px, none, 2px)",
        "calc(clamp(none, 1px, 2px) + clamp(none, 2px, 3px, 4px))",
        "calc(1px + [2px])",
        "calc(1px + {2px})",
        "calc(inf * 1px)",
    ] {
        assert_eq!(w(bad), LengthPercentageAuto::Auto, "{bad}");
    }
    // Invalid values do not override earlier valid ones in the same block.
    assert_eq!(one("width: 10px; width: calc(1px +)").width, px(10.0));
    // Percentages are not lengths for border widths.
    let s = one("border-style: solid; border-width: calc(10% + 1px)");
    assert_eq!(s.border_width, Edges::all(3.0));
    assert_eq!(one("border: calc(10%) solid").border_width, Edges::all(0.0));
    // Nor is a number a line height factor unless it is a number.
    assert_eq!(
        one("line-height: calc(1px + 1)").line_height,
        LineHeight::Normal
    );
}

// ---------- robustness ----------

fn nested(open: &str, depth: usize, inner: &str) -> String {
    format!("{}{inner}{}", open.repeat(depth), ")".repeat(depth))
}

#[test]
fn nesting_depth_is_capped() {
    assert_eq!(w(&nested("calc(", 8, "7px")), px(7.0));
    assert_eq!(w(&nested("(", 8, "7px").replacen("(", "calc(", 1)), px(7.0));
    assert_eq!(w(&nested("calc(", 40, "7px")), LengthPercentageAuto::Auto);
    assert_eq!(
        w(&nested("min(1px, ", 40, "7px")),
        LengthPercentageAuto::Auto
    );
    // Pathologically deep input neither overflows the stack nor panics.
    for depth in [1_000, 100_000] {
        let v = nested("calc(", depth, "1px");
        assert_eq!(w(&v), LengthPercentageAuto::Auto);
        let v = format!("calc{}1px{}", "(".repeat(depth), ")".repeat(depth));
        assert_eq!(w(&v), LengthPercentageAuto::Auto);
        // Unclosed.
        assert_eq!(
            w(&format!("calc{}1px", "(".repeat(depth))),
            LengthPercentageAuto::Auto
        );
    }
}

#[test]
fn number_of_terms_is_capped() {
    let sum = |n: usize| format!("calc({})", vec!["1px"; n].join(" + "));
    assert_eq!(w(&sum(30)), px(30.0));
    assert_eq!(w(&sum(60)), px(60.0));
    assert_eq!(w(&sum(65)), LengthPercentageAuto::Auto);
    assert_eq!(w(&sum(5000)), LengthPercentageAuto::Auto);
    let product = format!("calc({})", vec!["1"; 5000].join(" * "));
    assert_eq!(
        one(&format!("line-height: {product}")).line_height,
        LineHeight::Normal
    );
}

#[test]
fn clamp_none_with_many_arguments_stays_bounded() {
    // The new `none` path is linear in its input and keeps the term and depth caps.
    let many = format!("clamp({})", vec!["none"; 5000].join(", "));
    assert_eq!(w(&many), LengthPercentageAuto::Auto);
    let mut deep = String::from("1px");
    for _ in 0..40 {
        deep = format!("clamp(none, {deep}, none)");
    }
    assert_eq!(w(&deep), LengthPercentageAuto::Auto);
    let mut valid = String::from("1px");
    for _ in 0..8 {
        valid = format!("clamp(none, {valid}, none)");
    }
    assert_eq!(w(&valid), px(1.0));
}

#[test]
fn huge_numbers_saturate_and_never_become_nan() {
    assert_eq!(w("calc(1e308px * 1e308)"), px(1e7));
    // Negative saturation; layout clamps a negative width to 0.
    assert_eq!(w("calc(1e308px * -1e308)"), px(-1e7));
    assert_eq!(w("calc(1e308px + 1e308px)"), px(1e7));
    assert_eq!(w("calc(1px / 1e-300)"), px(1e7));
    assert_eq!(w("calc(1e308px - 1e308px)"), px(0.0));
    assert_eq!(w("calc(3e38in * 3e38)"), px(1e7));
    assert_eq!(w("max(1e308px, 1e308vw)"), px(1e7));
    assert_eq!(
        w("calc(1e308% * 1e308)"),
        LengthPercentageAuto::Percent(1e7)
    );
    let c = calc_of(w("calc(1e308% * 1e308 + 1px)"));
    assert!(c.resolve(1e30).is_finite());
    assert!(c.resolve(f32::MAX).is_finite());
    assert!(c.resolve(f32::NAN) == 0.0);
    let c = calc_of(w("calc(1e308% * -1e308 + 1e308px * 1e308)"));
    assert!(c.resolve(f32::INFINITY).is_finite());
    let s = one("font-size: calc(1e308px * 1e308); line-height: calc(1e308px * 1e308)");
    assert_eq!(s.font_size, 10_000.0);
    assert_eq!(s.line_height, LineHeight::Px(1e7));
    assert_eq!(
        one("line-height: calc(1e308 * 1e308)").line_height,
        LineHeight::Px(1e7)
    );
}

#[test]
fn division_by_zero_is_infinite_and_clamps() {
    // CSS Values 4 §10.9: division by zero gives an infinity (0 / 0 NaN), which clamps to the
    // property's range at computed-value time (§10.12).
    let max = 1e7f32;
    assert_eq!(w("calc(1px / 0)"), px(max));
    assert_eq!(w("calc(1px / 0.0)"), px(max));
    assert_eq!(w("calc(1px / -0)"), px(-max));
    assert_eq!(w("calc(1 / 0 * 1px)"), px(max));
    assert_eq!(w("calc(1px / 1e-400)"), px(max));
    assert_eq!(w("calc(1px / (1 - 1))"), px(max));
    assert_eq!(w("calc(10% / 0)"), LengthPercentageAuto::Percent(max));
    assert_eq!(w("calc(0px / 0)"), px(0.0));
    // Bounds and other terms see the infinity.
    assert_eq!(w("min(1px, 2px / 0)"), px(1.0));
    assert_eq!(w("clamp(1px, 5px / 0, 9px)"), px(9.0));
    assert_eq!(
        one("line-height: calc(1 / 0)").line_height,
        LineHeight::Px(max)
    );
    // Multiplying by zero is fine.
    assert_eq!(w("calc(0 * 100%)"), px(0.0));
    assert_eq!(w("calc(0 * min(1%, 2px))"), px(0.0));
}

#[test]
fn computed_values_replace_nan_and_clamp_infinities() {
    // CSS Values 4 §10.12: NaN becomes 0 and infinities clamp to the property's range.
    assert_eq!(w("calc(1px / NaN)"), px(0.0));
    assert_eq!(w("calc(NaN * 1px)"), px(0.0));
    // NaN propagates across mixed-unit sums and through bounds and terms.
    assert_eq!(w("calc(1px + NaN * 1em)"), px(0.0));
    assert_eq!(w("calc(1em * NaN + 2px)"), px(0.0));
    assert_eq!(w("calc(1px * NaN + 1px)"), px(0.0));
    assert_eq!(w("calc(0px * NaN + 1px)"), px(0.0));
    assert_eq!(w("min(NaN * 1px, 1px)"), px(0.0));
    assert_eq!(w("min(1px, NaN * 1px)"), px(0.0));
    assert_eq!(w("max(NaN * 1px, 1px)"), px(0.0));
    assert_eq!(w("clamp(1px, NaN * 1px, 3px)"), px(0.0));
    assert_eq!(w("calc(1px / 0 * 0)"), px(0.0));
    assert_eq!(w("calc(1px / 0 - 1px / 0)"), px(0.0));
    // Infinities clamp to the largest length, with their sign.
    assert_eq!(w("calc(infinity * 1px)"), px(1e7));
    assert_eq!(w("calc(-infinity * 1px)"), px(-1e7));
    assert_eq!(w("calc(1px / 0 + 1px / 0)"), px(1e7));
    assert_eq!(w("calc(1em / 0)"), px(1e7));
    assert_eq!(w("calc(50% / 0)"), LengthPercentageAuto::Percent(1e7));
    // A NaN length term still lets the percentage part compute.
    assert_eq!(
        w("calc(50% + 1px / NaN)"),
        LengthPercentageAuto::Percent(50.0)
    );
    // Other property ranges clamp too.
    assert_eq!(one("opacity: calc(NaN)").opacity, 0.0);
    assert_eq!(one("opacity: calc(1 / 0)").opacity, 1.0);
    assert_eq!(one("opacity: calc(-1 / 0)").opacity, 0.0);
    assert_eq!(one("font-size: calc(1px / 0)").font_size, 10_000.0);
    assert_eq!(one("z-index: calc(infinity)").z_index, Some(i32::MAX));
    assert_eq!(one("z-index: calc(-infinity)").z_index, Some(i32::MIN));
    assert_eq!(one("z-index: calc(NaN)").z_index, Some(0));
    assert_eq!(one("order: calc(1 / 0)").order, i32::MAX);
    assert_eq!(one("flex-grow: calc(NaN)").flex_grow, 0.0);
    assert_eq!(
        one("transition-duration: calc(1s / 0)")
            .transition
            .unwrap()
            .duration,
        vec![1e7]
    );
    // A NaN time becomes 0, equal to the default `transition-duration`, so it is not kept.
    assert!(
        one("transition-duration: calc(1s * NaN)")
            .transition
            .is_none()
    );
}

#[test]
fn calc_next_to_other_values_and_important() {
    assert_eq!(one("width: calc(1px + 1px) !important").width, px(2.0));
    assert_eq!(one("margin: 1px calc(2px + 1px)").margin.right, px(3.0));
    assert_eq!(
        one("margin: 1px calc(2px + 1px) 2px 4px 5px").margin.right,
        px(0.0)
    );
    assert_eq!(one("margin: calc(1px + 1px calc(2px)").margin.top, px(0.0));
    assert_eq!(one("width: inherit").width, LengthPercentageAuto::Auto);
}

// ---------- round(), mod(), rem(), abs(), sign() and the constants ----------

/// The number `decl` evaluates to, read back as a `margin-left` of `calc(({decl}) * 1px)`.
fn num(decl: &str) -> f32 {
    match one(&format!("margin-left: calc(({decl}) * 1px)"))
        .margin
        .left
    {
        LengthPercentageAuto::Px(p) => p,
        other => panic!("{decl}: expected px, got {other:?}"),
    }
}

#[test]
fn round_modes_on_numbers_and_lengths() {
    assert_eq!(num("round(2.5, 1)"), 3.0);
    assert_eq!(num("round(-2.5, 1)"), -2.0); // a tie goes up
    assert_eq!(num("round(nearest, 2.4, 1)"), 2.0);
    assert_eq!(num("round(up, 2.1, 1)"), 3.0);
    assert_eq!(num("round(up, -2.9, 1)"), -2.0);
    assert_eq!(num("round(down, 2.9, 1)"), 2.0);
    assert_eq!(num("round(down, -2.1, 1)"), -3.0);
    assert_eq!(num("round(to-zero, 2.9, 1)"), 2.0);
    assert_eq!(num("round(to-zero, -2.9, 1)"), -2.0);
    assert_eq!(num("round(to-zero, -4, 2)"), -4.0);
    assert_eq!(num("round(up, 4, 2)"), 4.0);
    assert_eq!(num("round(-7, 4)"), -8.0);
    assert_eq!(num("round(7, -4)"), 8.0); // the sign of the step does not matter
    assert_eq!(num("ROUND(Up, 1.5)"), 2.0); // the step is optional for numbers
    assert_eq!(num("round(2.7)"), 3.0);
    assert_eq!(w("round(up, 33px, 10px)"), px(40.0));
    assert_eq!(w("round(down, 33px, 10px)"), px(30.0));
    assert_eq!(
        one("margin-left: round(-33px, 10px)").margin.left,
        px(-30.0)
    );
    assert_eq!(w("round(up, 1.1em, 1em)"), px(32.0));
    assert_eq!(w("round(nearest, 1.4em, 1em)"), px(16.0));
    // A step of zero is NaN (0 at use); an infinite step follows css-values-4.
    assert_eq!(num("round(5, 0)"), 0.0);
    assert!(num("round(up, 5, infinity)") > 1e4);
    assert_eq!(num("round(down, 5, infinity)"), 0.0);
    assert_eq!(num("round(nearest, 5, infinity)"), 0.0);
    assert!(num("round(down, -5, infinity)") < -1e4);
    assert_eq!(w("round(up, 5px, 0px)"), px(0.0));
    assert_eq!(w("round(up, 5em, 0px)"), px(0.0));
}

#[test]
fn mod_and_rem_have_different_sign_rules() {
    assert_eq!(num("mod(7, 4)"), 3.0);
    assert_eq!(num("rem(7, 4)"), 3.0);
    assert_eq!(num("mod(-7, 4)"), 1.0);
    assert_eq!(num("rem(-7, 4)"), -3.0);
    assert_eq!(num("mod(7, -4)"), -1.0);
    assert_eq!(num("rem(7, -4)"), 3.0);
    assert_eq!(num("mod(-7, -4)"), -3.0);
    assert_eq!(num("rem(-7, -4)"), -3.0);
    assert_eq!(num("mod(7, 0)"), 0.0); // NaN becomes 0
    assert_eq!(num("rem(7, 0)"), 0.0);
    assert_eq!(num("mod(5, infinity)"), 5.0);
    assert_eq!(num("mod(-5, infinity)"), 0.0); // NaN
    assert_eq!(num("rem(-5, infinity)"), -5.0);
    assert_eq!(num("mod(infinity, 5)"), 0.0);
    assert_eq!(w("mod(18px, 5px)"), px(3.0));
    assert_eq!(w("mod(-18px, 5px)"), px(2.0));
    assert_eq!(one("margin-left: rem(-18px, 5px)").margin.left, px(-3.0));
    assert_eq!(w("mod(3em, 5px)"), px(3.0));
}

#[test]
fn abs_sign_and_constants() {
    assert_eq!(num("abs(-3)"), 3.0);
    assert_eq!(num("sign(-3)"), -1.0);
    assert_eq!(num("sign(0)"), 0.0);
    assert_eq!(num("sign(4.5)"), 1.0);
    assert_eq!(w("abs(-5px)"), px(5.0));
    assert_eq!(w("calc(abs(-5px) + 1px)"), px(6.0));
    assert_eq!(num("calc(sign(-5px) * 2)"), -2.0);
    assert_eq!(num("sign(3em)"), 1.0);
    assert!((num("calc(pi)") - std::f32::consts::PI).abs() < 1e-6);
    assert!((num("calc(e)") - std::f32::consts::E).abs() < 1e-6);
    assert!((num("calc(PI * 2)") - 2.0 * std::f32::consts::PI).abs() < 1e-5);
    assert!(num("calc(infinity)") > 1e4);
    assert!(num("calc(-infinity)") < -1e4);
    assert_eq!(num("calc(NaN)"), 0.0);
    assert_eq!(num("calc(nan + 5)"), 0.0);
    assert_eq!(num("max(NaN, 5)"), 0.0);
    assert_eq!(num("calc(infinity - infinity)"), 0.0);
    // Constants are only valid inside a math function.
    assert_eq!(one("line-height: pi").line_height, LineHeight::Normal);
    // Infinite lengths clamp to a huge length; NaN lengths to 0.
    match w("calc(infinity * 1px)") {
        LengthPercentageAuto::Px(v) => assert!(v.is_finite() && v > 1e6),
        other => panic!("{other:?}"),
    }
    assert_eq!(w("calc(NaN * 1px)"), px(0.0));
}

#[test]
fn round_with_percentages_resolves_at_layout_time() {
    let c = calc_of(w("round(up, 33%, 10px)"));
    assert_eq!(c.resolve(100.0), 40.0); // 33px -> 40px
    assert_eq!(c.resolve(200.0), 70.0); // 66px -> 70px
    assert_eq!(c.resolve(10.0), 10.0); // 3.3px -> 10px
    let c = calc_of(w("round(down, 33%, 10px)"));
    assert_eq!((c.resolve(100.0), c.resolve(200.0)), (30.0, 60.0));
    let c = calc_of(w("round(to-zero, 7px - 50%, 5px)"));
    assert_eq!((c.resolve(100.0), c.resolve(0.0)), (-40.0, 5.0));
    let c = calc_of(w("mod(100%, 30px)"));
    assert_eq!((c.resolve(100.0), c.resolve(250.0)), (10.0, 10.0));
    let c = calc_of(w("mod(10px - 100%, 30px)"));
    assert_eq!(c.resolve(100.0), 0.0); // -90 mod 30
    assert_eq!(c.resolve(125.0), 5.0); // -115 mod 30
    let c = calc_of(w("rem(10px - 100%, 30px)"));
    assert_eq!(c.resolve(125.0), -25.0); // -115 rem 30
    let c = calc_of(w("abs(10px - 50%)"));
    assert_eq!((c.resolve(100.0), c.resolve(0.0)), (40.0, 10.0));
    // Units in the step resolve at style time, the percentage at layout.
    let c = calc_of(w("round(up, 100px, 10% + 1em)"));
    assert_eq!(c.resolve(100.0), 104.0); // step 26px
    assert_eq!(c.resolve(0.0), 112.0); // step 16px
    // Shifted and scaled like other bounded values.
    let c = calc_of(w("calc(round(up, 33%, 10px) * 2 - 5px)"));
    assert_eq!(c.resolve(100.0), 75.0);
    let c = calc_of(w("calc(-1 * round(up, 33%, 10px))"));
    assert_eq!(c.resolve(100.0), -40.0);
    let c = calc_of(w("calc(round(up, 33%, 10px) / 2 + 1px)"));
    assert_eq!(c.resolve(100.0), 21.0);
    // A zero step is NaN, which counts as 0.
    let c = calc_of(w("round(33%, 0px)"));
    assert_eq!(c.resolve(100.0), 0.0);
    let c = calc_of(w("round(33%, 10% - 10% )"));
    assert_eq!(c.resolve(100.0), 0.0);
}

#[test]
fn round_family_in_other_contexts() {
    assert_eq!(
        one("margin-left: round(up, 1.2em, 1em)").margin.left,
        px(32.0)
    );
    assert_eq!(
        one("padding-left: mod(17px, 5px)").padding.left,
        LengthPercentage::Px(2.0)
    );
    assert_eq!(one("font-size: round(up, 13.5px, 2px)").font_size, 14.0);
    assert_eq!(
        one("border-style: solid; border-width: round(2.6px, 1px)").border_width,
        Edges::all(3.0)
    );
    // Percentages are not allowed where lengths only are.
    assert_eq!(
        one("border-style: solid; border-width: round(2%, 1px)").border_width,
        Edges::all(3.0)
    );
}

#[test]
fn invalid_round_family_expressions() {
    for bad in [
        "round()",
        "round(up)",
        "round(up,)",
        "round(sideways, 1px, 1px)",
        "round(up 1px, 1px)",
        "round(1px, 1)",
        "round(1, 1px)",
        "round(1px)",
        "round(1%)",
        "round(1px, 2px, 3px)",
        "round(nearest, up, 1px, 1px)",
        "mod(1px)",
        "mod(1px, 2px, 3px)",
        "mod(1px, 2)",
        "rem(1, 2px)",
        "rem(up, 1px, 2px)",
        "abs()",
        "abs(1px, 2px)",
        "abs(up, 1px)",
        "sign(1px, 2px)",
        "sign(10% - 3px)",
        "sign(-5px)", // a number, not a length
        "round(up, abs(5% - 1px), 1)",
        "calc(e)",
        "calc(foo + 1px)",
    ] {
        assert_eq!(w(bad), LengthPercentageAuto::Auto, "{bad}");
    }
}

#[test]
fn nested_round_family_is_bounded() {
    let mut s = String::from("1px");
    for _ in 0..40 {
        s = format!("abs({s})");
    }
    assert_eq!(w(&s), LengthPercentageAuto::Auto);
    let many = vec!["1"; 100].join(", ");
    assert_eq!(
        one(&format!("line-height: round({many})")).line_height,
        LineHeight::Normal
    );
}

/// A computed `calc()` is stored out of line, so a length slot of a style is 16 bytes, not the
/// 80 of a full [`Calc`] (`docs/design/STYLE_SIZE.md`). Printed with `--nocapture`.
#[test]
#[cfg(target_pointer_width = "64")]
fn length_values_keep_calc_out_of_line() {
    use std::mem::size_of;
    assert_eq!(size_of::<LengthPercentage>(), 16);
    assert_eq!(size_of::<LengthPercentageAuto>(), 16);
    println!(
        "size_of::<ComputedStyle>() = {}",
        size_of::<ComputedStyle>()
    );
}

/// Equality of a `calc()` value is by value, not by pointer.
#[test]
fn calc_values_compare_by_value() {
    let c = Calc {
        value: Linear {
            px: 10.0,
            percent: 50.0,
            ..Default::default()
        },
        ..Default::default()
    };
    assert_eq!(
        LengthPercentage::calc(c.clone()),
        LengthPercentage::calc(c.clone())
    );
    assert_eq!(
        LengthPercentageAuto::calc(c.clone()),
        LengthPercentageAuto::calc(c.clone())
    );
    let other = Calc {
        value: Linear {
            px: 11.0,
            percent: 50.0,
            ..Default::default()
        },
        ..Default::default()
    };
    assert_ne!(LengthPercentage::calc(c), LengthPercentage::calc(other));
}

/// Values Chromium accepts whose parts do not fit in one bounded sum.
#[test]
fn functions_nest_and_add() {
    let at = |v: &str, base: f32| match w(v) {
        LengthPercentageAuto::Px(p) => p,
        LengthPercentageAuto::Percent(p) => p / 100.0 * base,
        LengthPercentageAuto::Calc(c) => c.resolve(base),
        other => panic!("{v}: {other:?}"),
    };
    for (v, base, want) in [
        ("max(160px, min(50%, 420px))", 600.0, 300.0),
        ("max(160px, min(50%, 420px))", 100.0, 160.0),
        ("max(160px, min(50%, 420px))", 2000.0, 420.0),
        ("min(50%, max(100px, 25%))", 1000.0, 250.0),
        ("min(50%, max(100px, 25%))", 100.0, 50.0),
        ("clamp(10px, max(5%, 20px), min(90%, 300px))", 1000.0, 50.0),
        (
            "clamp(400px, max(5%, 20px), min(90%, 300px))",
            1000.0,
            400.0,
        ),
        ("calc(min(1%, 2px) + min(3%, 4px))", 100.0, 4.0),
        ("calc(min(1%, 2px) + min(3%, 4px))", 1000.0, 6.0),
        ("calc(100% - max(20px, 5%) - min(10px, 2%))", 1000.0, 940.0),
        (
            "calc((max(20px, 5%) + min(10px, 2%)) * -2 + 1px)",
            1000.0,
            -119.0,
        ),
        ("min(1%, 2% + 1px, 3% + 2px, 4% + 3px)", 1000.0, 10.0),
        ("max(1%, 5px, 3% - 20px, 2% - 9px)", 1000.0, 11.0),
        ("calc(round(up, 5%, 1px) + abs(5% - 1px))", 50.0, 4.5),
        ("min(round(up, 5%, 1px), 10px)", 50.0, 3.0),
        ("calc(hypot(3px, 4%) + hypot(3%, 4px))", 100.0, 10.0),
    ] {
        assert!(
            (at(v, base) - want).abs() < 1e-3,
            "{v} of {base}: {}",
            at(v, base)
        );
    }
    // Without a percentage the value is known at once; `vw` is 1 % of the viewport.
    let vw = at("100vw", 0.0);
    assert_eq!(w("max(1px, min(50vw, 9999px))"), px(vw / 2.0));
    // Many parts are invalid rather than slow.
    let many = vec!["min(1%, 2px)"; 140].join(" + ");
    assert_eq!(w(&format!("calc({many})")), LengthPercentageAuto::Auto);
}

#[test]
fn nested_functions_serialize_in_order() {
    for (v, want) in [
        ("max(1em, min(50%, 420px))", "max(16px, min(50%, 420px))"),
        ("clamp(1em, 5%, 30px)", "clamp(16px, 5%, 30px)"),
        (
            "calc(min(1%, 2px) + max(3%, 4px))",
            "calc((min(1%, 2px) + max(3%, 4px)))",
        ),
        (
            "calc(2px - 2 * min(1%, max(3%, 4px)))",
            "calc(2px - 2 * min(1%, max(3%, 4px)))",
        ),
        ("calc(10% + 1em)", "calc(10% + 16px)"),
        ("round(up, 5%, 3px)", "round(up, 5%, 3px)"),
    ] {
        let s = one(&format!("text-indent: {v}"));
        let got = lode_css::computed_property_value(&s, "text-indent", None).unwrap();
        assert_eq!(got, want, "{v}");
    }
}

/// `flex`, grid tracks, background sizes and positions take the same functions.
#[test]
fn functions_in_other_properties() {
    let get =
        |decl: &str, name: &str| lode_css::computed_property_value(&one(decl), name, None).unwrap();
    let nested = "max(1em, min(50%, 420px))";
    for (decl, name, want) in [
        (
            "flex: 0 9999 NESTED",
            "flex-basis",
            "max(16px, min(50%, 420px))",
        ),
        (
            "background-size: NESTED 2px",
            "background-size",
            "max(16px, min(50%, 420px)) 2px",
        ),
        (
            "background-size: min(100px, 2em) auto",
            "background-size",
            "32px auto",
        ),
        (
            "background-position: max(3px, 1em, 1rem) 4px",
            "background-position",
            "16px 4px",
        ),
        (
            "background-position: right max(3px, 1em) top 1px",
            "background-position",
            "calc(100% - 16px) 1px",
        ),
        ("gap: NESTED", "row-gap", "max(16px, min(50%, 420px))"),
    ] {
        assert_eq!(get(&decl.replace("NESTED", nested), name), want, "{decl}");
    }
    for v in [
        "min(100px, 50%)",
        "minmax(min(100%, 20em), 1fr)",
        "repeat(auto-fill, minmax(min(100%, 9em), 1fr))",
    ] {
        let s = one(&format!("grid-template-columns: {v}"));
        assert_ne!(s, one(""), "{v}");
    }
}

#[test]
fn clip_takes_a_rectangle() {
    let clip = |v: &str| one(&format!("font-size: 10px; clip: {v}")).clip;
    assert_eq!(clip("auto"), None);
    let sides = Some([Some(1.0), Some(20.0), None, Some(-3.0)]);
    assert_eq!(clip("rect(1px, 2em, auto, -3px)"), sides);
    assert_eq!(clip("rect(1px 2em auto -3px)"), sides);
    for bad in [
        "none",
        "rect(1px, 2px, 3px)",
        "rect(1px, 2px, 3px, 4px, 5px)",
        "rect(1px, 2px, 3px, 4%)",
        "rect(1px 2px, 3px 4px)",
        "inset(1px)",
    ] {
        assert_eq!(clip(bad), None, "{bad}");
    }
}

/// An element without a box decorates nothing, and what its ancestors draw goes through it.
#[test]
fn display_contents_draws_no_text_decoration() {
    let s = one("text-decoration: underline; display: contents");
    assert!(s.text_decoration_line.underline, "the computed value stays");
    assert!(s.text_decorations.is_empty());
    assert!(
        !one("text-decoration: underline")
            .text_decorations
            .is_empty()
    );
}

// ---------- typed arithmetic ----------

/// The widths Chromium gives an element in a parent of 500 px, with a viewport of 640x400 and a
/// font of 16 px.
#[test]
fn lengths_multiply_and_divide() {
    for (text, expected) in [
        ("calc(tan(atan2(100vw - 340px, 300px)) * 100px)", 100.0),
        (
            "calc(clamp(20px, 20px + (calc((1480px - 1224px)/2) - 20px) * max(0, \
             min(tan(atan2(100vw - 600px, 300px)), 1)), 128px) - 24px)",
            10.4,
        ),
        ("calc(100px * (1em / 8px))", 200.0),
        ("calc(100px * (50vw / 1px) / 10)", 3200.0),
        ("calc((100% / 1px) * 1px)", 500.0),
        ("calc(1px * 24px / 16px)", 1.5),
        ("calc(24px / 16px * 10px)", 15.0),
        ("calc(10px * sign(1em - 20px))", -10.0),
        ("calc(100px + 10px * sign(1em - 2px))", 110.0),
        ("calc(100px * sin(atan2(1em, 16px)))", 70.71),
        ("calc(100px * cos(atan2(1em, 1vw)))", 37.14),
        ("calc(1px * (100% - 40px) / 1px)", 460.0),
        ("calc(100px / (1em / 8px))", 50.0),
        ("calc(200px * progress(1em, 0px, 32px))", 100.0),
        ("calc(200px * progress(100vw, 320px, 960px))", 100.0),
        ("calc(5px * abs(1em / -8px))", 10.0),
        ("calc(100px * round(1em / 7px, 1))", 200.0),
        ("calc(100px * round(1em / 7px))", 200.0),
        ("calc(100px * (1 - 1em / 32px))", 50.0),
        ("calc(100px * pow(1em / 8px, 2))", 400.0),
        ("calc(100px * sqrt(1em / 4px))", 200.0),
        ("calc(100px * min(1em / 8px, 1.5))", 150.0),
        ("calc(100px * (1em / 8px) * (1em / 16px))", 200.0),
        ("calc(100px * 10% / 1%)", 1000.0),
        ("calc(50% * (1em / 16px))", 250.0),
        (
            "calc(1rem + (3rem - 1rem) * (100vw - 20rem) / (60rem - 20rem))",
            32.0,
        ),
        ("calc(1px * (90deg / 1deg))", 90.0),
        ("calc(3000px * 1em * 100vw / 1em / 100vw)", 3000.0),
    ] {
        let style = at(&format!("width: {text}"), 640.0, 400.0);
        let got = match style.width {
            LengthPercentageAuto::Px(v) => v,
            LengthPercentageAuto::Percent(v) => v / 100.0 * 500.0,
            LengthPercentageAuto::Calc(c) => c.resolve(500.0),
            other => panic!("{text}: {other:?}"),
        };
        assert!(
            (got - expected).abs() < 0.02,
            "{text}: {got}, not {expected}"
        );
    }
}

#[test]
fn an_expression_of_another_type_is_not_a_length() {
    for bad in [
        "calc(1em / 8px)",
        "calc(1em * 1px)",
        "calc(1px / 1em / 1px)",
        "calc(1em / 1px + 1px)",
        "min(1em / 1px, 1px)",
        "clamp(0px, 1em / 1px, 9px)",
        "calc(1px * sin(1em))",
        "calc(1px * sin(1em * 1em))",
        "calc(1px * sqrt(1em))",
        "calc(1px * pow(2, 1em))",
        "atan2(1em, 1px)",
        "calc(1px * tan(atan2(1em, 1)))",
        "calc(1px * (1deg * 1em / 1px))",
        "calc(1px * progress(1em, 0, 2px))",
        "calc(1em * 1em * 1em * 1em * 1em / 1em / 1em / 1em / 1em)",
    ] {
        assert_eq!(w(bad), LengthPercentageAuto::Auto, "{bad}");
    }
    assert_eq!(one("opacity: calc(8px / 16px)").opacity, 0.5);
}
