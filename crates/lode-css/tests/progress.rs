//! CSS Values 5 `progress()` in `calc()`: numbers, lengths, percentages, clamping, a zero
//! range and invalid type mixes.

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

#[test]
fn progress_of_numbers_is_a_clamped_number() {
    // line-height numbers multiply the 16px font size at computed-value time.
    assert_eq!(
        at("line-height: progress(5, 0, 10)").line_height,
        LineHeight::Px(8.0)
    );
    assert_eq!(
        at("line-height: progress(20, 0, 10)").line_height,
        LineHeight::Px(16.0)
    );
    assert_eq!(
        at("line-height: progress(-4, 0, 10)").line_height,
        LineHeight::Px(0.0)
    );
    // A zero range gives 0.
    assert_eq!(
        at("line-height: progress(5, 2, 2)").line_height,
        LineHeight::Px(0.0)
    );
    assert_eq!(
        at("line-height: calc(progress(3, 1, 5) + 1)").line_height,
        LineHeight::Px(24.0)
    );
}

#[test]
fn progress_of_lengths_and_percentages_in_calc() {
    assert_eq!(width("calc(progress(20px, 0px, 100px) * 100px)"), px(20.0));
    assert_eq!(width("calc(progress(0px, 0px, 100px) * 100px)"), px(0.0));
    assert_eq!(
        width("calc(progress(200px, 0px, 100px) * 100px)"),
        px(100.0)
    );
    assert_eq!(width("calc(progress(-10px, 0px, 100px) * 100px)"), px(0.0));
    // Same relative unit: the ratio is known at parse time.
    assert_eq!(
        at("font-size: 10px; width: calc(progress(2em, 1em, 3em) * 10px)").width,
        px(5.0)
    );
    // Percentages.
    assert_eq!(width("calc(progress(25%, 0%, 100%) * 100px)"), px(25.0));
    // A length-percentage mix that is a scalar multiple of the range.
    assert_eq!(width("calc(progress(50%, 0px, 100%) * 100px)"), px(50.0));
    // Descending range: the clamp still applies at both ends.
    assert_eq!(width("calc(progress(50%, 10%, 0%) * 100px)"), px(0.0));
    // A zero length range gives 0.
    assert_eq!(width("calc(progress(20px, 10px, 10px) * 100px)"), px(0.0));
}

#[test]
fn progress_rejects_invalid_types_and_arguments() {
    // Mixed number and length: invalid, so the width stays `auto`.
    assert_eq!(
        width("calc(progress(5, 0px, 10px) * 100px)"),
        LengthPercentageAuto::Auto
    );
    assert_eq!(
        width("calc(progress(10px, 0, 100px) * 100px)"),
        LengthPercentageAuto::Auto
    );
    // A wrong argument count is invalid.
    assert_eq!(
        width("calc(progress(10px, 100px) * 1px)"),
        LengthPercentageAuto::Auto
    );
    // So is a percentage next to a length.
    assert_eq!(
        width("calc(progress(calc(10px + 5%), 0px, 100px) * 1px)"),
        LengthPercentageAuto::Auto
    );
    assert_eq!(
        width("calc(progress(max(10px, 50%), 0px, 100px) * 1px)"),
        LengthPercentageAuto::Auto
    );
}

#[test]
fn progress_in_compatible_dimensions() {
    for args in [
        "90deg,0turn,200grad",
        "calc(0.5turn - 90deg),0deg,180deg",
        "500ms,0s,1s",
        "1kHz,0Hz,2kHz",
        "96dpi,0x,2dppx",
    ] {
        assert_eq!(
            width(&format!("calc(progress({args}) * 100px)")),
            px(50.),
            "{args}"
        );
    }
    for args in ["90deg,0turn,1s", "500ms,0s,1px", "1khz,0hz,2dppx"] {
        assert_eq!(
            width(&format!("calc(progress({args}) * 100px)")),
            LengthPercentageAuto::Auto
        );
    }
}
