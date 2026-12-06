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
    let st = compute_styles_with_viewport(&d, &[], Viewport { width, height });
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
        LengthPercentageAuto::Calc(c) => c,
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
        ("", 1303.0 / 2048.0, 1120.0 / 2048.0),
        ("font-family: sans-serif", 1303.0 / 2048.0, 1120.0 / 2048.0),
        ("font-family: serif", 1303.0 / 2048.0, 1063.0 / 2048.0),
        ("font-family: monospace", 1233.0 / 2048.0, 1120.0 / 2048.0),
        ("font-weight: bold", 1425.0 / 2048.0, 1120.0 / 2048.0),
        // No bold serif face: the regular metrics.
        (
            "font-family: serif; font-weight: 700",
            1303.0 / 2048.0,
            1063.0 / 2048.0,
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
            "font-family: monospace; font-size: 10ex",
        )],
    );
    d.append_child(body, div).unwrap();
    let st = compute_styles_with_viewport(
        &d,
        &[],
        Viewport {
            width: 800.0,
            height: 600.0,
        },
    );
    let fs = st.get(div).unwrap().font_size;
    let want = 10.0 * 16.0 * 1063.0 / 2048.0;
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

// ---------- math functions ----------

/// The value of a width and its resolution against a 1000px basis.
fn resolved(decl: &str) -> (LengthPercentageAuto, Option<f32>) {
    let v = w(decl);
    let r = match v {
        LengthPercentageAuto::Math(m) => Some(m.resolve(1000.0)),
        LengthPercentageAuto::Calc(c) => Some(c.resolve(1000.0)),
        LengthPercentageAuto::Px(p) => Some(p),
        LengthPercentageAuto::Percent(p) => Some(p * 10.0),
        other => panic!("{other:?}"),
    };
    (v, r)
}

fn math(decl: &str) -> Math {
    match w(decl) {
        LengthPercentageAuto::Math(m) => m,
        other => panic!("expected a Math for {decl}, got {other:?}"),
    }
}

/// The px value of a width that has no percentage.
fn px_value(decl: &str) -> f32 {
    match w(decl) {
        LengthPercentageAuto::Px(p) => p,
        other => panic!("expected px for {decl}, got {other:?}"),
    }
}

#[test]
fn math_constants() {
    let near = |v: f32, want: f32| assert!((v - want).abs() < 1e-5, "{v} != {want}");
    near(px_value("calc(pi * 1px)"), std::f32::consts::PI);
    near(px_value("calc(e * 1px)"), std::f32::consts::E);
    near(px_value("calc(PI * 1px)"), std::f32::consts::PI);
    // `infinity` is the largest value, `NaN` becomes 0 (css-values-4 §10.8).
    assert_eq!(w("calc(infinity * 1px)"), px(1e7));
    assert_eq!(w("calc(-infinity * 1px)"), px(-1e7));
    assert_eq!(w("calc(NaN * 1px)"), px(0.0));
    assert_eq!(w("calc(infinity + infinity)"), LengthPercentageAuto::Auto);
    // They are only values inside a math function.
    assert_eq!(w("pi"), LengthPercentageAuto::Auto);
    assert_eq!(w("calc(pi + e)"), LengthPercentageAuto::Auto);
}

#[test]
fn round_and_the_other_functions_fold_when_they_are_numbers_or_px() {
    // `round(nearest, A, B)` rounds to the nearest multiple, the midway point up.
    assert_eq!(w("round(up, 10px, 3px)"), px(12.0));
    assert_eq!(w("round(down, 10px, 3px)"), px(9.0));
    assert_eq!(w("round(to-zero, -10px, 3px)"), px(-9.0));
    assert_eq!(w("round(-10px, 3px)"), px(-9.0));
    assert_eq!(w("round(nearest, 4.5px, 3px)"), px(6.0));
    assert_eq!(w("round(nearest, 4px, 3px)"), px(3.0));
    // Unit conversion happens before the function.
    assert_eq!(w("round(up, 1in, 2pc)"), px(96.0));
    assert_eq!(w("round(up, 1em, 5px)"), px(20.0));
    assert_eq!(w("abs(-10px)"), px(10.0));
    assert_eq!(w("abs(10px - 1em)"), px(6.0));
    // `mod()` takes the sign of B, `rem()` the sign of A.
    assert_eq!(w("mod(10px, 3px)"), px(1.0));
    assert_eq!(w("mod(-10px, 3px)"), px(2.0));
    assert_eq!(w("mod(10px, -3px)"), px(-2.0));
    assert_eq!(w("rem(-10px, 3px)"), px(-1.0));
    assert_eq!(w("rem(10px, -3px)"), px(1.0));
    // A number result in a number property.
    assert_eq!(
        one("line-height: round(up, 1.6, 0.5)").line_height,
        LineHeight::Px(32.0)
    );
    assert_eq!(
        one("line-height: calc(sign(-3) + 4)").line_height,
        LineHeight::Px(48.0)
    );
    assert_eq!(w("sign(10px)"), LengthPercentageAuto::Auto);
    assert_eq!(w("calc(sign(2) * 10px)"), px(10.0));
}

#[test]
fn non_linear_functions_on_percentages_resolve_at_layout_time() {
    let (v, r) = resolved("round(up, 10%, 3px)");
    assert!(matches!(v, LengthPercentageAuto::Math(_)));
    assert_eq!(r, Some(102.0));
    let (_, r) = resolved("round(nearest, 10%, 3px)");
    assert_eq!(r, Some(99.0));
    let (_, r) = resolved("round(down, 10%, 3px)");
    assert_eq!(r, Some(99.0));
    let (_, r) = resolved("round(to-zero, -10%, 3px)");
    assert_eq!(r, Some(-99.0));
    // Every unit including em resolves at computed-value time; the percentage stays.
    let (_, r) = resolved("round(up, 10% + 1em, 3px)");
    assert_eq!(r, Some(117.0));
    let (_, r) = resolved("abs(-10px + 5%)");
    assert_eq!(r, Some(40.0));
    let (_, r) = resolved("mod(10%, 30px)");
    assert_eq!(r, Some(10.0));
    let (_, r) = resolved("rem(10%, 30px)");
    assert_eq!(r, Some(10.0));
    let (_, r) = resolved("calc(2 * round(up, 10%, 3px) + 5px)");
    assert_eq!(r, Some(209.0));
    let (_, r) = resolved("calc(sign(10% - 5px) * 10px)");
    assert_eq!(r, Some(10.0));
    let (_, r) = resolved("min(round(up, 10%, 3px), 50px)");
    assert_eq!(r, Some(50.0));
    let (_, r) = resolved("clamp(10px, abs(-10%), 30px)");
    assert_eq!(r, Some(30.0));
    let (_, r) = resolved("clamp(30px, abs(-10%), 20px)");
    assert_eq!(r, Some(30.0));
    let (_, r) = resolved("max(round(up, 10%, 3px), 10%)");
    assert_eq!(r, Some(102.0));
    let (_, r) = resolved("min(abs(-10%), 5px)");
    assert_eq!(r, Some(5.0));
    // A program resolves against another basis.
    let m = math("round(up, 10%, 3px)");
    assert_eq!(m.resolve(300.0), 30.0);
    assert_eq!(m.resolve(0.0), 0.0);
    // It is a `Math`, not a `Calc`.
    assert!(matches!(
        w("calc(50% + 1ch)"),
        LengthPercentageAuto::Calc(_)
    ));
}

#[test]
fn math_functions_in_every_length_context() {
    let s = one(
        "font-size: calc(10px + 1em); line-height: calc(round(up, 1.6, 0.5) * 1); \
         padding: round(up, 10%, 3px) abs(-1px) 2px 3px; border: 1px solid; \
         width: round(up, 50%, 1px); height: mod(100%, 7px)",
    );
    assert_eq!(s.font_size, 26.0);
    // A number result times the 26px font size.
    assert_eq!(s.line_height, LineHeight::Px(52.0));
    assert!(matches!(s.padding.top, LengthPercentage::Math(_)));
    assert_eq!(s.padding.right, LengthPercentage::Px(1.0));
    assert!(matches!(s.width, LengthPercentageAuto::Math(_)));
    assert!(matches!(s.height, LengthPercentageAuto::Math(_)));
    // A border width takes a `round()` without a percentage.
    let s = one("border: round(up, 4px, 3px) solid");
    assert_eq!(s.border_width, Edges::all(6.0));
    // A font-size percentage is of the parent font (50% is 8px, rounded up to 14px).
    assert_eq!(one("font-size: round(up, 50%, 7px)").font_size, 14.0);
    // A number-valued function on a dimension has no number form: invalid.
    assert_eq!(
        one("line-height: sign(10px)").line_height,
        LineHeight::Normal
    );
    // A percentage in a length-only context is invalid; the initial width stays.
    let s = one("border-style: solid; border-width: round(up, 10%, 30px)");
    assert_eq!(s.border_width, Edges::all(3.0));
}

#[test]
fn math_functions_are_bounded() {
    // At most 6 linear values and 12 instructions in a deferred program.
    let leaf = "round(up, 10%, 3px)";
    let six = format!("calc({leaf} + {leaf} + 1px + 1px)");
    assert!(matches!(w(&six), LengthPercentageAuto::Math(_)));
    let seven = format!("calc({six} + 1px)");
    assert_eq!(w(&seven), LengthPercentageAuto::Auto);
    // Deeply nested round() is rejected by the depth cap, not by a panic.
    for depth in [1, 8, 40, 100_000] {
        let v = format!("{}10%{}", "abs(".repeat(depth), ")".repeat(depth));
        let _ = w(&format!("calc({v})"));
    }
    // A huge argument list is rejected by the term cap.
    let sum = format!("round(up, 10%, 3px + {})", vec!["1px"; 5000].join(" + "));
    assert_eq!(w(&format!("calc({sum})")), LengthPercentageAuto::Auto);
    // Division by a constant zero stays invalid; a divisor that only becomes 0 at layout
    // time is clamped like any other infinite result.
    assert_eq!(w("calc(1px / abs(0))"), LengthPercentageAuto::Auto);
    assert_eq!(
        w("calc(round(up, 10%, 3px) / abs(0))"),
        LengthPercentageAuto::Auto
    );
    let m = math("calc(1px / sign(1%))");
    assert_eq!(m.resolve(0.0), 1e7);
    assert_eq!(m.resolve(100.0), 1.0);
    assert_eq!(math("round(up, 10%, 3px)").resolve(f32::NAN), 0.0);
    assert!(
        math("round(up, 10%, 3px)")
            .resolve(f32::INFINITY)
            .is_finite()
    );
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
        "calc(1px / 0)",
        "calc(1px / (1 - 1))",
        "calc(1px+2px)",
        "calc(1px, 2px)",
        "calc(1px",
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
        "calc(min(1%, 2px) + min(3%, 4px))",
        "min(1%, 2%+1px, 3%+2px, 4%+3px)",
        "calc(1px + [2px])",
        "calc(1px + {2px})",
        // Math functions and constants (see the tests below).
        "round(up, 1px)",
        "round(up 1px, 3px)",
        "round(up, 1px, 3px, 2px)",
        "round(1, 3px)",
        "round(1px, 3)",
        "round(sideways, 1px, 3px)",
        "mod(1px)",
        "mod(1px, 3)",
        "rem(1, 3px)",
        "abs(1px, 3px)",
        "abs()",
        "sign(1px, 3px)",
        "sign()",
        "calc(infinity + 1px)",
        "calc(NaN + 1px)",
        "calc(e 1px)",
        "calc(pi)",
        "calc(-infinity + 1px)",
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
fn division_by_zero_is_invalid_not_infinite() {
    for bad in [
        "calc(1px / 0)",
        "calc(1px / 0.0)",
        "calc(1px / -0)",
        "calc(10% / 0)",
        "calc(1 / 0 * 1px)",
        "calc(1px / 1e-400)",
        "min(1px, 2px / 0)",
        "clamp(1px, 5px / 0, 9px)",
    ] {
        assert_eq!(w(bad), LengthPercentageAuto::Auto, "{bad}");
    }
    assert_eq!(
        one("line-height: calc(1 / 0)").line_height,
        LineHeight::Normal
    );
    // Multiplying by zero is fine.
    assert_eq!(w("calc(0 * 100%)"), px(0.0));
    assert_eq!(w("calc(0 * min(1%, 2px))"), px(0.0));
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
