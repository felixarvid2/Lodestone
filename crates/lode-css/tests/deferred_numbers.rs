//! `sign()`, `abs()` and `progress()` of relative lengths in numeric properties: the math
//! expression is kept until computed-value time, when the element's units are known.

use lode_css::*;
use lode_dom::{Attribute, Document, NodeId};

fn el(doc: &mut Document, parent: NodeId, name: &str, attrs: &[(&str, &str)]) -> NodeId {
    let a = attrs.iter().map(|(k, v)| Attribute::new(*k, *v)).collect();
    let n = doc.create_element(name, a);
    doc.append_child(parent, n).unwrap();
    n
}

/// The viewport `1000 x 500`: `1cqw = 10px`, so `2cqw = 20px` and `sign(2cqw - 10px) = 1`.
fn viewport() -> Viewport {
    Viewport {
        width: 1000.0,
        height: 500.0,
        device_pixel_ratio: 1.0,
    }
}

fn one(decl: &str) -> ComputedStyle {
    let mut d = Document::new();
    let root = d.root();
    let html = el(&mut d, root, "html", &[]);
    let body = el(&mut d, html, "body", &[]);
    let n = el(&mut d, body, "div", &[("style", decl)]);
    compute_styles_with_viewport(&d, &[], viewport())
        .get(n)
        .unwrap()
        .clone()
}

#[test]
fn z_index_takes_a_relative_number_and_rounds() {
    assert_eq!(
        one("z-index: calc(10 + sign(2cqw - 10px) * 5)").z_index,
        Some(15)
    );
    // A math function rounds to the nearest integer, ties toward +infinity.
    assert_eq!(
        one("z-index: calc(2.5 * sign(2cqw - 10px))").z_index,
        Some(3)
    );
    assert_eq!(
        one("z-index: calc(-2.5 * sign(2cqw - 10px))").z_index,
        Some(-2)
    );
    // A literal fraction is still invalid; `auto` stays `None`.
    assert_eq!(one("z-index: auto; z-index: 2.5").z_index, None);
    assert_eq!(one("z-index: calc(10px / 10px)").z_index, Some(1));
}

#[test]
fn order_and_opacity_take_relative_numbers() {
    assert_eq!(
        one("order: calc(10 + abs(2cqw - 30px) / 1px - 8)").order,
        12
    );
    let s = one("opacity: progress(2cqw, 0px, 40px)");
    assert_eq!(s.opacity, 0.5);
    let s = one("opacity: calc(0.5 + sign(2cqw - 10px) * 0.25)");
    assert_eq!(s.opacity, 0.75);
    // Values outside the range clamp at computed-value time.
    assert_eq!(one("opacity: calc(-1 * sign(2cqw - 10px))").opacity, 0.0);
}

#[test]
fn scale_takes_relative_numbers_and_percentages() {
    let s = one("scale: progress(2cqw, 0px, 40px)");
    let scale = s
        .individual_transforms
        .as_ref()
        .and_then(|t| t.scale)
        .expect("scale");
    assert_eq!(scale, [0.5, 0.5, 1.0]);
    let s = one("scale: 1 calc(2 * sign(2cqw - 10px)) 3");
    let scale = s
        .individual_transforms
        .as_ref()
        .and_then(|t| t.scale)
        .expect("scale");
    assert_eq!(scale, [1.0, 2.0, 3.0]);
    let s = one("scale: calc(50% * sign(2cqw - 10px))");
    let scale = s
        .individual_transforms
        .as_ref()
        .and_then(|t| t.scale)
        .expect("scale");
    assert_eq!(scale, [0.5, 0.5, 1.0]);
}

#[test]
fn font_size_adjust_resolves_a_relative_ratio() {
    assert_eq!(
        one("font-size-adjust: progress(2cqw, 0px, 40px)").font_size_adjust,
        FontSizeAdjust::ExHeight(0.5)
    );
    let s = one("font-size-adjust: cap-height calc(sign(2cqw - 10px) * 0.6)");
    assert_eq!(
        s.font_size_adjust,
        FontSizeAdjust::Metric(lode_css::FontAspect::CapHeight, 0.6)
    );
    // A negative math result clamps to 0; a literal negative is still invalid.
    assert_eq!(
        one("font-size-adjust: calc(0 - 1)").font_size_adjust,
        FontSizeAdjust::ExHeight(0.0)
    );
    assert_eq!(
        one("font-size-adjust: 0.5; font-size-adjust: calc(-1 * sign(2cqw - 10px))")
            .font_size_adjust,
        FontSizeAdjust::ExHeight(0.0)
    );
}

#[test]
fn aspect_ratio_resolves_relative_numbers() {
    let s = one("aspect-ratio: calc(10 + sign(2cqw - 10px) * 5) / 3");
    assert_eq!(s.aspect_ratio, Some(5.0));
    assert_eq!(s.aspect_ratio_terms, [15.0, 3.0]);
    // `progress()` in the denominator: `2 / (40 / 0.5)` gives 0.025.
    let s = one("aspect-ratio: calc(2 * sign(2cqw - 10px)) / calc(40 / progress(2cqw, 0px, 40px))");
    assert_eq!(s.aspect_ratio, Some(0.025));
    let s = one("aspect-ratio: auto calc(2 * sign(2cqw - 10px))");
    assert_eq!((s.aspect_ratio, s.aspect_ratio_auto), (Some(2.0), true));
    // A deferred zero part is invalid and falls back to `auto`.
    let s = one("aspect-ratio: 3; aspect-ratio: calc((2cqw - 20px) / 1px) / 2");
    assert_eq!((s.aspect_ratio, s.aspect_ratio_auto), (None, false));
    // Negative literals are still invalid at parse time.
    let s = one("aspect-ratio: 3; aspect-ratio: -1");
    assert_eq!(s.aspect_ratio, Some(3.0));
}

#[test]
fn border_image_outset_and_width_resolve_relative_numbers() {
    let s = one("border-image-outset: calc(10 + sign(2cqw - 10px) * 5)");
    assert_eq!(s.border_image.outset[0], BorderImageOutset::Number(15.0));
    assert_eq!(s.border_image.outset[3], BorderImageOutset::Number(15.0));
    let s = one("border-image-width: calc(10 + sign(2cqw - 10px) * 5)");
    assert_eq!(s.border_image.width[0], BorderImageWidth::Number(15.0));
    // A negative math result clamps to 0.
    let s = one("border-image-outset: calc(-1 * sign(2cqw - 10px))");
    assert_eq!(s.border_image.outset[0], BorderImageOutset::Number(0.0));
}

#[test]
fn counter_properties_take_relative_integers() {
    let s = one("counter-increment: c calc(2 + sign(2cqw - 10px))");
    assert_eq!(
        s.counter_increment,
        vec![CounterOp {
            name: "c".into(),
            value: Some(3),
            reversed: false
        }]
    );
    let s = one("counter-set: c calc(10 + progress(2cqw, 0px, 40px) * 10)");
    assert_eq!(
        s.counter_set,
        vec![CounterOp {
            name: "c".into(),
            value: Some(15),
            reversed: false
        }]
    );
    let s = one("counter-reset: c calc(4 * sign(2cqw - 10px)) d");
    assert_eq!(
        s.counter_reset,
        vec![
            CounterOp {
                name: "c".into(),
                value: Some(4),
                reversed: false
            },
            CounterOp {
                name: "d".into(),
                value: Some(0),
                reversed: false
            }
        ]
    );
}

#[test]
fn filter_amounts_resolve_relative_numbers() {
    assert_eq!(
        one("filter: brightness(calc(10 + sign(2cqw - 10px) * 5))").filter,
        vec![FilterFunction::Brightness(15.0)]
    );
    assert_eq!(
        one("filter: opacity(progress(2cqw, 0px, 40px)) saturate(calc(0.5 * sign(2cqw - 10px)))")
            .filter,
        vec![FilterFunction::Opacity(0.5), FilterFunction::Saturate(0.5)]
    );
    // Clamped to the function's range at computed-value time.
    assert_eq!(
        one("filter: grayscale(calc(2 * sign(2cqw - 10px)))").filter,
        vec![FilterFunction::Grayscale(1.0)]
    );
    assert_eq!(
        one("filter: brightness(calc(-1 * sign(2cqw - 10px)))").filter,
        vec![FilterFunction::Brightness(0.0)]
    );
}

#[test]
fn line_height_takes_a_relative_number() {
    // A unitless factor multiplies the 16px font size.
    assert_eq!(
        one("line-height: calc(1 + progress(2cqw, 0px, 40px))").line_height,
        LineHeight::Px(24.0)
    );
    let s = one("font-size: 10px; line-height: calc(2 * sign(2cqw - 10px))");
    assert_eq!(s.line_height, LineHeight::Px(20.0));
}

#[test]
fn animation_times_and_counts_resolve_relative_numbers() {
    let s = one("animation-name: fade; \
         animation-duration: calc(sign(2cqw - 10px) * 2s); \
         animation-delay: calc(100ms * progress(2cqw, 0px, 40px)); \
         animation-iteration-count: calc(1 + progress(2cqw, 0px, 40px))");
    assert_eq!(
        computed_property_value(&s, "animation-duration", None).as_deref(),
        Some("2s")
    );
    assert_eq!(
        computed_property_value(&s, "animation-delay", None).as_deref(),
        Some("0.05s")
    );
    assert_eq!(
        computed_property_value(&s, "animation-iteration-count", None).as_deref(),
        Some("1.5")
    );
    // A negative math duration clamps to 0; a literal negative is still invalid.
    let s = one("animation-duration: 2s; animation-duration: calc(-1s * sign(2cqw - 10px))");
    assert_eq!(
        computed_property_value(&s, "animation-duration", None).as_deref(),
        Some("0s")
    );
    let s = one("animation-duration: 2s; animation-duration: -1s");
    assert_eq!(
        computed_property_value(&s, "animation-duration", None).as_deref(),
        Some("2s")
    );
}

#[test]
fn registered_property_values_resolve_relative_numbers() {
    let mut d = Document::new();
    let root = d.root();
    let html = el(&mut d, root, "html", &[]);
    let body = el(&mut d, html, "body", &[]);
    let n = el(
        &mut d,
        body,
        "div",
        &[(
            "style",
            "--n: calc(10 + (sign(2cqw - 10px) * 5)); \
             --l: calc(10px + (progress(2cqw, 0px, 40px) * 10px))",
        )],
    );
    let sheet = parse_stylesheet(
        "@property --n { syntax: '<number>'; inherits: false; initial-value: 0 } \
         @property --l { syntax: '<length>'; inherits: false; initial-value: 0px }",
        Origin::Author,
    );
    let st = compute_styles_with_viewport(&d, &[&sheet], viewport());
    assert_eq!(st.custom_property(n, "--n").as_deref(), Some("15"));
    assert_eq!(st.custom_property(n, "--l").as_deref(), Some("15px"));
    // Initial values must be computationally independent, so relative units are still refused.
    assert!(register_property("--i", "<number>", false, Some("sign(2cqw - 10px)")).is_err());
}

#[test]
fn relative_numbers_reject_wrong_types_and_nesting_is_bounded() {
    // A length is not a number and a number is not a length.
    for decl in [
        "z-index: calc(1px)",
        "opacity: calc(1px)",
        "scale: calc(1px)",
        "font-size-adjust: calc(1px)",
        "border-image-outset: calc(1px * 1px)",
        "animation-duration: calc(1px)",
    ] {
        let s = one(decl);
        assert_eq!(s, one(""), "{decl}");
    }
    // Deeply nested math is rejected by the shared calculation caps, not by recursion limits.
    let deep = format!(
        "color: red; z-index: {}1{}",
        "sign(".repeat(40),
        ")".repeat(40)
    );
    let s = one(&deep);
    assert_eq!(s.z_index, None);
    let many = vec!["sign(2cqw - 10px)"; 100].join(" + ");
    assert_eq!(one(&format!("z-index: calc({many})")).z_index, None);
}

#[test]
fn percentage_expressions_reject_length_terms() {
    // `<number> | <percentage>` takes a percentage expression, not a `<length-percentage>`.
    let base = one("");
    for decl in [
        "opacity: calc(50% + 1em)",
        "opacity: calc(50% + 1px)",
        "opacity: calc(min(50%, 1em))",
        "opacity: calc(50% + 1em * sign(2cqw - 10px))",
        "opacity: calc(50% * sign(2cqw - 10px) + 1em)",
        "scale: calc(50% + 1em)",
        "scale: calc(50% + 1px)",
        "shape-image-threshold: calc(50% + 1em)",
    ] {
        assert_eq!(one(decl), base, "{decl}");
    }
    // Number factors that need layout units are still accepted.
    assert_eq!(
        one("opacity: calc(50% * progress(2cqw, 0px, 40px))").opacity,
        0.25
    );
    assert_eq!(
        one("opacity: calc(50% + 0% * sign(2cqw - 10px))").opacity,
        0.5
    );
    let s = one("scale: calc(min(50%, 20%) * sign(2cqw - 10px))");
    let scale = s
        .individual_transforms
        .as_ref()
        .and_then(|t| t.scale)
        .expect("scale");
    assert_eq!(scale, [0.2, 0.2, 1.0]);
    assert_eq!(
        one("shape-image-threshold: calc(50% * sign(2cqw - 10px))").shape_image_threshold,
        0.5
    );
}
