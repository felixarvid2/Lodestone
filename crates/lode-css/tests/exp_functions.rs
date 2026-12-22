//! CSS Values 4 §10.5 exponential functions in `calc()`: `pow()`, `sqrt()`, `hypot()`, `log()`
//! and `exp()` with numbers, lengths, percentages, nesting and invalid types.

use lode_css::*;
use lode_dom::{Attribute, Document};

fn at(decl: &str) -> ComputedStyle {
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
    compute_styles(&d, &[]).get(div).unwrap().clone()
}

fn width(expr: &str) -> LengthPercentageAuto {
    at(&format!("width: {expr}")).width
}

fn px(v: f32) -> LengthPercentageAuto {
    LengthPercentageAuto::Px(v)
}

/// The number `expr` evaluates to, read back as a `margin-left` of `calc(({expr}) * 1px)`.
fn num(expr: &str) -> f32 {
    match at(&format!("margin-left: calc(({expr}) * 1px)"))
        .margin
        .left
    {
        LengthPercentageAuto::Px(p) => p,
        other => panic!("{expr}: expected px, got {other:?}"),
    }
}

fn near(a: f32, b: f32) {
    assert!((a - b).abs() <= 1e-3 * (1.0 + b.abs()), "{a} vs {b}");
}

fn near_px(v: LengthPercentageAuto, want: f32) {
    match v {
        LengthPercentageAuto::Px(p) => near(p, want),
        other => panic!("expected px, got {other:?}"),
    }
}

fn calc_of(v: LengthPercentageAuto) -> Calc {
    match v {
        LengthPercentageAuto::Calc(c) => *c,
        other => panic!("expected a Calc, got {other:?}"),
    }
}

#[test]
fn number_functions_fold_with_special_values() {
    assert_eq!(num("pow(2, 3)"), 8.0);
    assert_eq!(num("pow(9, 0.5)"), 3.0);
    assert_eq!(num("pow(-2, 3)"), -8.0);
    assert_eq!(num("pow(-2, 2)"), 4.0);
    assert!(num("pow(2, 10000)") > 1e4); // infinity, clamped where used
    assert!(num("pow(0, -1)") > 1e4);
    assert_eq!(num("pow(-2, 0.5)"), 0.0); // NaN becomes 0
    assert_eq!(num("pow(NaN, 0)"), 0.0);
    assert_eq!(num("sqrt(9)"), 3.0);
    assert_eq!(num("sqrt(0)"), 0.0);
    assert_eq!(num("sqrt(-1)"), 0.0);
    assert_eq!(num("sqrt(NaN)"), 0.0);
    assert!(num("sqrt(infinity)") > 1e4);
    near(num("sqrt(2)"), 2.0f32.sqrt());
    near(num("exp(0)"), 1.0);
    near(num("exp(1)"), std::f32::consts::E);
    assert!(num("exp(1000)") > 1e4);
    assert_eq!(num("exp(-1000)"), 0.0);
    assert_eq!(num("exp(NaN)"), 0.0);
    assert_eq!(num("log(1)"), 0.0);
    near(num("log(e)"), 1.0);
    assert!(num("log(0)") < -1e4); // -infinity, clamped where used
    assert_eq!(num("log(-1)"), 0.0);
    assert_eq!(num("log(NaN)"), 0.0);
    near(num("log(8, 2)"), 3.0);
    near(num("log(1000, 10)"), 3.0);
    near(num("log(pow(10, 3), 10)"), 3.0);
    assert!(num("log(8, 1)") > 1e4);
    assert_eq!(num("log(8, 0)"), 0.0);
    near(num("exp(log(5))"), 5.0);
    near(num("log(exp(2))"), 2.0);
    near(num("pow(hypot(3, 4), 2)"), 25.0);
    near(num("hypot(sqrt(9), 4)"), 5.0);
    near(num("sqrt(pow(3, 2) + 7)"), 4.0);
    assert_eq!(num("POW(2, 3)"), 8.0);
}

#[test]
fn hypot_of_numbers_and_nesting() {
    assert_eq!(num("hypot(3, 4)"), 5.0);
    assert_eq!(num("hypot(5, 12)"), 13.0);
    assert_eq!(num("hypot(-3, 4)"), 5.0);
    assert_eq!(num("hypot(-3)"), 3.0);
    assert_eq!(num("hypot(3)"), 3.0);
    assert_eq!(num("hypot(0)"), 0.0);
    near(num("hypot(3, 4, 12)"), 13.0);
    assert_eq!(num("hypot(NaN, 4)"), 0.0);
    assert!(num("hypot(1e308, 1e308)") > 1e4);
    assert_eq!(num("calc(2 + pow(2, 3))"), 10.0);
    assert_eq!(num("calc(hypot(3, 4) * 2)"), 10.0);
    assert_eq!(num("calc(pow(2, 2) * 1)"), 4.0);
}

#[test]
fn hypot_of_lengths_folds_or_resolves_after_units() {
    assert_eq!(width("hypot(3px, 4px)"), px(5.0));
    assert_eq!(width("hypot(-3px, 4px)"), px(5.0));
    assert_eq!(width("hypot(3px)"), px(3.0));
    // Same relative unit: folded to one `em` coefficient.
    assert_eq!(width("hypot(3em, 4em)"), px(80.0)); // 5em at 16px
    assert_eq!(width("hypot(3em, 4em, 12em)"), px(208.0)); // 13em
    near_px(width("calc(2 * hypot(3px, 4px))"), 10.0);
    // Different units resolve at computed-value time.
    let s = at("font-size: 10px; width: hypot(3em, 4px)");
    near_px(s.width, (30.0f64.powi(2) + 4.0f64.powi(2)).sqrt() as f32);
    let s = at("font-size: 10px; width: calc(hypot(3em, 4px) + 5px)");
    near_px(
        s.width,
        (30.0f64.powi(2) + 4.0f64.powi(2)).sqrt() as f32 + 5.0,
    );
    // Three arguments and viewport units.
    let s = at("width: hypot(3em, 4px, 12vw)");
    near_px(
        s.width,
        (48.0f64.powi(2) + 4.0f64.powi(2) + 96.0f64.powi(2)).sqrt() as f32,
    );
    // A mixed-sign linear combination is not collinear and resolves after units.
    let s = at("font-size: 10px; width: hypot(calc(3em - 2px), calc(4em + 2px))");
    near_px(s.width, (28.0f64.powi(2) + 42.0f64.powi(2)).sqrt() as f32);
    // Nested bounds and nested hypot.
    assert_eq!(width("hypot(min(3em, 4px), 3px)"), px(5.0));
    let s = at("width: hypot(max(3em, 4px), 3px)");
    near_px(s.width, (48.0f64.powi(2) + 9.0).sqrt() as f32);
    assert_eq!(width("hypot(hypot(3em, 4em), 12em)"), px(208.0));
    assert_eq!(width("calc(hypot(3em, 4px) * 0)"), px(0.0));
    // `abs()` inside `hypot()`.
    let s = at("font-size: 10px; width: hypot(abs(-3em), 4em)");
    near_px(s.width, (30.0f64.powi(2) + 40.0f64.powi(2)).sqrt() as f32);
}

#[test]
fn hypot_of_percentages_folds() {
    assert_eq!(width("hypot(3%, 4%)"), LengthPercentageAuto::Percent(5.0));
    assert_eq!(
        width("hypot(30%, 40%)"),
        LengthPercentageAuto::Percent(50.0)
    );
    assert_eq!(
        width("hypot(3%, 4%, 12%)"),
        LengthPercentageAuto::Percent(13.0)
    );
    assert_eq!(width("hypot(-3%, 4%)"), LengthPercentageAuto::Percent(5.0));
    assert_eq!(width("hypot(0%, 0%)"), LengthPercentageAuto::Percent(0.0));
    // Percentage math functions as arguments.
    assert_eq!(
        width("hypot(round(up, 33%, 10%), 0%)"),
        LengthPercentageAuto::Percent(40.0)
    );
    assert_eq!(
        width("hypot(mod(33%, 10%), 4%)"),
        LengthPercentageAuto::Percent(5.0)
    );
    assert_eq!(
        width("hypot(abs(-3%), 4%)"),
        LengthPercentageAuto::Percent(5.0)
    );
    assert_eq!(
        width("hypot(min(3%, 5%), 4%)"),
        LengthPercentageAuto::Percent(5.0)
    );
    let c = calc_of(width("calc(hypot(3%, 4%) + 10px)"));
    assert_eq!((c.resolve(100.0), c.resolve(200.0)), (15.0, 20.0));
    let c = calc_of(width("calc(hypot(round(up, 33%, 10%), 4%) + 10px)"));
    let want = 10.0 + (40.0f64.powi(2) + 4.0f64.powi(2)).sqrt() as f32;
    near(c.resolve(100.0), want);
}

#[test]
fn invalid_arity_and_types_are_rejected() {
    for bad in [
        "pow()",
        "pow(2)",
        "pow(2, 3, 4)",
        "pow(2px, 2)",
        "pow(2, 2px)",
        "pow(2%, 2)",
        "pow(50%, 2)",
        "sqrt()",
        "sqrt(2, 3)",
        "sqrt(1px)",
        "sqrt(1%)",
        "exp()",
        "exp(1, 2)",
        "exp(1px)",
        "exp(1%)",
        "log()",
        "log(1, 2, 3)",
        "log(1px)",
        "log(1, 1px)",
        "log(1, 1%)",
        "hypot()",
        "hypot(1, 2px)",
        "hypot(1px, 2)",
        "hypot(1%, 2px)",
        "hypot(1px, 2%)",
        "hypot(1%, 2)",
        "hypot(1px, 2%, 3px)",
        "hypot(calc(1px + 1%), 2px)",
        "hypot(calc(1px + 1%), calc(2px + 2%))",
        "calc(hypot(1px, 2%) * 1px)",
        "calc(hypot(3em, 4px) + hypot(4em, 3px))",
        "hypot(1, 2,]",
        "hypot(1, 2,",
        "pow(2, 3",
        "sqrt(9",
        "log(8, 2",
        "exp(1",
    ] {
        assert_eq!(width(bad), LengthPercentageAuto::Auto, "{bad}");
    }
    // `pow()` is a number, not a length.
    assert_eq!(at("width: pow(2, 3)").width, LengthPercentageAuto::Auto);
    // `hypot()` of lengths is a length, not a number in zoom.
    assert_eq!(at("zoom: hypot(3px, 4px)").zoom, Zoom::Factor(1.0));
}

#[test]
fn deep_and_long_input_is_bounded() {
    let deep = format!("{}1, 2{}", "pow(".repeat(10_000), ")".repeat(10_000));
    assert_eq!(
        width(&format!("calc({deep} * 1px)")),
        LengthPercentageAuto::Auto
    );
    let deep = format!("{}2{}", "sqrt(".repeat(10_000), ")".repeat(10_000));
    assert_eq!(
        width(&format!("calc({deep} * 1px)")),
        LengthPercentageAuto::Auto
    );
    let many = vec!["1"; 5000].join(", ");
    assert_eq!(width(&format!("hypot({many})")), LengthPercentageAuto::Auto);
    // The 64-term cap: 32 arguments fit, 64 do not.
    let args = vec!["1px"; 32].join(", ");
    near_px(width(&format!("hypot({args})")), 32.0f32.sqrt());
    let args = vec!["1px"; 64].join(", ");
    assert_eq!(width(&format!("hypot({args})")), LengthPercentageAuto::Auto);
    let args = format!("{}1{}", "hypot(".repeat(10_000), ")".repeat(10_000));
    assert_eq!(
        width(&format!("calc({args} * 1px)")),
        LengthPercentageAuto::Auto
    );
    // Values at the coefficient limit resolve without NaN.
    assert_eq!(width("hypot(1e308px, 1e308px)"), px(1e7));
    assert_eq!(
        width("hypot(1e308%, 1e308%)"),
        LengthPercentageAuto::Percent(1e7)
    );
}
