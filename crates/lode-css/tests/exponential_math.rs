//! CSS Values 4 §10.5 exponential math functions in `calc()`: `pow()`, `sqrt()`,
//! `hypot()`, `log()` and `exp()`, their argument types, special values, caps and
//! robustness.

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

fn one(decl: &str) -> ComputedStyle {
    at(decl)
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

fn calc_size(k: &SizeKeyword) -> std::sync::Arc<CalcSize> {
    match k {
        SizeKeyword::CalcSize(c) => c.clone(),
        other => panic!("expected calc-size, got {other:?}"),
    }
}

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

fn near(a: f32, b: f32) {
    assert!((a - b).abs() < 1e-3 * (1.0 + b.abs()), "{a} != {b}");
}

#[test]
fn pow_sqrt_exp_and_log_fold_numbers() {
    assert_eq!(num("pow(2, 3)"), 8.0);
    assert_eq!(num("pow(-2, 3)"), -8.0);
    assert_eq!(num("pow(2, -1)"), 0.5);
    assert_eq!(num("pow(-2, 2)"), 4.0);
    assert_eq!(num("sqrt(100)"), 10.0);
    assert_eq!(num("sqrt(0.25)"), 0.5);
    assert_eq!(num("log(1)"), 0.0);
    near(num("log(10, 10)"), 1.0);
    near(num("log(e)"), 1.0);
    near(num("log(2, 0.5)"), -1.0);
    near(num("exp(0)"), 1.0);
    near(num("exp(1)"), std::f32::consts::E);
    near(num("exp(log(1) + exp(0) * 2)"), std::f32::consts::E.powi(2));
    near(num("log(log(1) + exp(0) * 20, 10)"), 1.30103);
    near(num("log(e) / log(e, e) + exp(0 * 1) * 2 * log(e, e)"), 3.0);
}

#[test]
fn exponential_functions_in_other_calc_contexts() {
    assert_eq!(w("calc(1px * pow(2, 3))"), px(8.0));
    assert_eq!(w("calc(100px * sqrt(100))"), px(1000.0));
    assert_eq!(w("calc(1px * pow(2, sqrt(100)))"), px(1024.0));
    assert_eq!(w("calc(100px * pow(2, pow(2, 2)))"), px(1600.0));
    assert_eq!(w("calc(100px * hypot(3, 4))"), px(500.0));
    assert_eq!(w("calc(1px * hypot(-5))"), px(5.0));
    assert_eq!(w("calc(3px * pow(20, 4))"), px(480000.0));
    // Nested numbers and constants in `pow()`/`sqrt()`.
    assert_eq!(num("sqrt(pow(1, 1))"), 1.0);
    assert_eq!(num("hypot(pow(1, sqrt(1)))"), 1.0);
    assert_eq!(num("calc(hypot(pow((1 + sqrt(1)) / 2, sqrt(1))))"), 1.0);
    assert_eq!(num("calc(sqrt(4 * sign(1em)))"), 2.0);
}

#[test]
fn pow_special_values() {
    assert_eq!(num("pow(-2, 0.5)"), 0.0); // NaN becomes 0
    assert_eq!(num("pow(-8, 1 / 3)"), 0.0);
    assert_eq!(num("pow(-infinity, -3)"), 0.0);
    assert_eq!(num("pow(-infinity, -2)"), 0.0);
    assert_eq!(num("pow(-infinity, 0)"), 1.0);
    assert!(num("pow(-infinity, 1)") < -1e4);
    assert!(num("pow(-infinity, 2)") > 1e4);
    assert!(num("pow(-infinity, 3)") < -1e4);
    assert!(num("pow(-0, -3)") < -1e4);
    assert!(num("pow(-0, -2)") > 1e4);
    assert_eq!(num("pow(-0, 0)"), 1.0);
    assert!(num("pow(0, -3)") > 1e4);
    assert_eq!(num("pow(0, 0)"), 1.0);
    assert_eq!(num("pow(0, 2)"), 0.0);
    assert_eq!(num("pow(infinity, -3)"), 0.0);
    assert_eq!(num("pow(infinity, 0)"), 1.0);
    assert!(num("pow(infinity, 2)") > 1e4);
    assert!(num("pow(-2, infinity)") > 1e4);
    assert_eq!(num("pow(-1, infinity)"), 0.0); // NaN
    assert_eq!(num("pow(-0.5, infinity)"), 0.0);
    assert_eq!(num("pow(0.5, infinity)"), 0.0);
    assert_eq!(num("pow(1, infinity)"), 0.0); // NaN
    assert!(num("pow(2, infinity)") > 1e4);
    assert_eq!(num("pow(-2, -infinity)"), 0.0);
    assert_eq!(num("pow(-1, -infinity)"), 0.0); // NaN
    assert!(num("pow(-0.5, -infinity)") > 1e4);
    assert!(num("pow(0.5, -infinity)") > 1e4);
    assert_eq!(num("pow(1, -infinity)"), 0.0); // NaN
    assert_eq!(num("pow(2, -infinity)"), 0.0);
    // NaN is infectious even when JavaScript would return 1.
    assert_eq!(num("pow(NaN, 0)"), 0.0);
    assert_eq!(num("pow(1, NaN)"), 0.0);
    assert_eq!(num("pow(NaN, NaN)"), 0.0);
    // Huge results clamp where the value is used.
    assert!(num("pow(10, 400)") > 1e4);
    assert_eq!(num("pow(10, -400)"), 0.0);
}

#[test]
fn sqrt_exp_and_log_special_values() {
    assert_eq!(num("sqrt(infinity)"), num("sqrt(infinity)"));
    assert!(num("sqrt(infinity)") > 1e4);
    assert_eq!(num("sqrt(-0)"), 0.0);
    assert_eq!(num("sqrt(-1)"), 0.0); // NaN
    assert_eq!(num("sqrt(NaN)"), 0.0);
    assert_eq!(num("sqrt(-infinity)"), 0.0); // NaN
    assert!(num("exp(infinity)") > 1e4);
    assert_eq!(num("exp(-infinity)"), 0.0);
    assert_eq!(num("exp(NaN)"), 0.0);
    assert_eq!(num("log(2, 1)"), 0.0); // NaN
    assert_eq!(num("log(2, -1)"), 0.0);
    assert_eq!(num("log(2, 0)"), 0.0);
    assert_eq!(num("log(2, -0)"), 0.0);
    assert!(num("log(0)") < -1e4);
    assert!(num("log(-0)") < -1e4);
    assert!(num("log(0, 2)") < -1e4);
    assert_eq!(num("log(-1)"), 0.0);
    assert_eq!(num("log(-1, 2)"), 0.0);
    assert_eq!(num("log(1)"), 0.0);
    assert_eq!(num("log(1, 2)"), 0.0);
    assert_eq!(num("log(1, 0.5)"), 0.0);
    assert!(num("log(infinity)") > 1e4);
    assert!(num("log(infinity, 2)") > 1e4);
    assert!(num("log(0, 0.5)") > 1e4);
    assert!(num("log(infinity, 0.5)") < -1e4);
    assert_eq!(num("log(NaN)"), 0.0);
    assert_eq!(num("log(NaN, 1)"), 0.0);
    assert_eq!(num("log(1, NaN)"), 0.0);
    assert_eq!(num("log(NaN, 2)"), 0.0);
    assert_eq!(num("log(2, NaN)"), 0.0);
}

#[test]
fn hypot_of_numbers_and_lengths() {
    assert_eq!(num("hypot(3, 4)"), 5.0);
    assert_eq!(num("hypot(3, 4, 12)"), 13.0);
    assert_eq!(num("hypot(-5)"), 5.0);
    assert_eq!(num("hypot(0, 0)"), 0.0);
    assert!(num("hypot(infinity, 5)") > 1e4);
    assert!(num("hypot(5, -infinity)") > 1e4);
    // NaN is infectious even with an infinity argument.
    assert_eq!(num("hypot(NaN, 5)"), 0.0);
    assert_eq!(num("hypot(infinity, NaN)"), 0.0);
    assert_eq!(num("hypot(NaN, infinity)"), 0.0);
    // Huge finite arguments do not overflow the intermediate squares.
    near(num("hypot(3e3, 4e3)"), 5000.0);

    assert_eq!(w("hypot(3px, 4px)"), px(5.0));
    assert_eq!(w("hypot(3px, 4px, 12px)"), px(13.0));
    assert_eq!(w("hypot(-5px)"), px(5.0));
    assert_eq!(w("calc(100px - hypot(30px, 40px))"), px(50.0));
    assert_eq!(
        one("margin-left: calc(-2 * hypot(3px, 4px))").margin.left,
        px(-10.0)
    );
    assert_eq!(num("calc(10 - hypot(3, 4))"), 5.0);
    assert_eq!(num("calc(10 - hypot(10 - hypot(3, 4), 12))"), -3.0);
    // Relative units resolve at computed-value time.
    assert_eq!(
        at("font-size: 16px; width: hypot(3em, 4em)").width,
        px(80.0)
    );
    near(
        match at("font-size: 16px; width: hypot(3em, 4px)").width {
            LengthPercentageAuto::Px(v) => v,
            other => panic!("{other:?}"),
        },
        (48.0f32 * 48.0 + 16.0).sqrt(),
    );
}

#[test]
fn hypot_of_percentages_and_length_percentages() {
    // A single unit folds at parse time.
    near(
        match w("hypot(3%, 4%)") {
            LengthPercentageAuto::Percent(v) => v,
            other => panic!("{other:?}"),
        },
        5.0,
    );
    near(
        match w("hypot(-3%, 4%)") {
            LengthPercentageAuto::Percent(v) => v,
            other => panic!("{other:?}"),
        },
        5.0,
    );
    assert_eq!(w("hypot(50%, 0px)"), LengthPercentageAuto::Percent(50.0));
    // Mixed lengths and percentages resolve at layout.
    let c = calc_of(w("hypot(3px, 4%)"));
    near(c.resolve(100.0), 5.0);
    near(c.resolve(200.0), (3.0f32 * 3.0 + 64.0).sqrt());
    let c = calc_of(w("hypot(calc(10px - 5%), 3px)"));
    near(c.resolve(100.0), 34.0f32.sqrt());
    near(c.resolve(400.0), 109.0f32.sqrt());
    // Percentage-typed cancellations stay percentages.
    let c = calc_of(w("hypot(0% + 772.333px)"));
    near(c.resolve(100.0), 772.333);
    let c = calc_of(w("hypot(0% + 3px, 0% + 4px)"));
    near(c.resolve(100.0), 5.0);
    let c = calc_of(w("hypot(0% + 600px, 0% + 800px)"));
    near(c.resolve(100.0), 1000.0);
    let c = calc_of(w("hypot(10% - 10%, 3px)"));
    near(c.resolve(100.0), 3.0);
    // Scaling and negation keep the term linear around it.
    let c = calc_of(w("calc(100px - 2 * hypot(3px, 4%))"));
    near(c.resolve(100.0), 90.0);
    let c = calc_of(w("calc(-1 * hypot(3px, 4%))"));
    near(c.resolve(100.0), -5.0);
}

#[test]
fn hypot_in_calc_size() {
    let s = at("width: calc-size(auto, hypot(size, 16px))");
    let c = calc_size(&s.size_keywords.width);
    near(c.resolve(Some(100.0), 30.0).unwrap(), 34.0);
    // A percentage in the arguments resolves against the basis too.
    let s = at("width: calc-size(auto, hypot(size, 50%))");
    let c = calc_size(&s.size_keywords.width);
    near(c.resolve(Some(100.0), 30.0).unwrap(), 58.30952);
}

#[test]
fn invalid_exponential_expressions() {
    for bad in [
        "hypot()",
        "hypot( )",
        "hypot(,)",
        "hypot(1px, )",
        "hypot(, 1px)",
        "hypot(1px, , 2px)",
        "hypot(1px 2px)",
        "hypot(1px + )",
        "hypot(1px, 2)",
        "hypot(2px, 3)",
        "hypot(3, 4px)",
        "hypot(min(1px, 2%), 3px)",
        "hypot(calc(10px + 20%), 1)",
        "sqrt()",
        "sqrt( )",
        "sqrt(1px)",
        "sqrt(1, 2)",
        "sqrt(1, )",
        "sqrt(1 + )",
        "sqrt(1 2)",
        "pow()",
        "pow( )",
        "pow(1)",
        "pow(1, )",
        "pow(, 1)",
        "pow(1, 2, 3)",
        "pow(1, , 2)",
        "pow(1 2)",
        "pow(2px, 3)",
        "pow(2, 3px)",
        "pow(1 / 0, 2)",
        "log()",
        "log( )",
        "log(1, )",
        "log(, 1)",
        "log(1, 2, 3)",
        "log(1, , 2)",
        "log(1px)",
        "log(1, 1%)",
        "exp()",
        "exp( )",
        "exp(1, 2)",
        "exp(1, )",
        "exp(1px)",
        "exp(1 + )",
        "exp(1 2)",
    ] {
        assert_eq!(w(bad), LengthPercentageAuto::Auto, "width: {bad}");
        assert_eq!(
            one(&format!("line-height: {bad}")).line_height,
            LineHeight::Normal,
            "line-height: {bad}"
        );
    }
    // Valid numbers are not lengths.
    for bad in ["pow(2, 3)", "sqrt(4)", "log(1)", "exp(0)", "hypot(3, 4)"] {
        assert_eq!(w(bad), LengthPercentageAuto::Auto, "{bad}");
    }
    // A second non-linear term or a bound cannot mix with hypot().
    for bad in [
        "calc(hypot(1px, 2%) + round(up, 10%, 1px))",
        "calc(hypot(1px, 2%) + hypot(3px, 4%))",
        "min(hypot(1px, 2%), 10px)",
        "max(10px, hypot(1px, 2%))",
        "round(up, hypot(1px, 2%), 1px)",
        "abs(hypot(1px, 2%))",
    ] {
        assert_eq!(w(bad), LengthPercentageAuto::Auto, "{bad}");
    }
}

#[test]
fn exponential_functions_are_bounded() {
    // Deeper than MAX_DEPTH (16).
    let mut s = String::from("1");
    for _ in 0..40 {
        s = format!("exp({s})");
    }
    assert_eq!(w(&format!("calc(1px * {s})")), LengthPercentageAuto::Auto);
    let mut s = String::from("1px");
    for _ in 0..40 {
        s = format!("hypot({s})");
    }
    assert_eq!(w(&s), LengthPercentageAuto::Auto);
    // More than MAX_TERMS (64) operands, including the function itself.
    let many = vec!["1"; 100].join(", ");
    assert_eq!(
        one(&format!("line-height: hypot({many})")).line_height,
        LineHeight::Normal
    );
    let ok = vec!["1"; 63].join(", ");
    match one(&format!("line-height: hypot({ok})")).line_height {
        LineHeight::Px(v) => near(v, 16.0 * 63.0f32.sqrt()),
        other => panic!("{other:?}"),
    }
    // Huge arguments and constants do not panic or leave non-finite lengths.
    assert!(num("hypot(1e30, 1e30, 1e30)") > 1e4);
    near(num("hypot(3e3, 3e3, 3e3)") / 3e3, 3.0f32.sqrt());
}
