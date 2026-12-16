//! `contain-intrinsic-size`, `-width`, `-height` and the logical longhands (CSS Sizing 4 §5.1):
//! parsing, invalid values, the shorthand, the cascade and the computed serialization.

use lode_css::*;
use lode_dom::{Attribute, Document, NodeId};

fn el(doc: &mut Document, parent: NodeId, name: &str, attrs: &[(&str, &str)]) -> NodeId {
    let a = attrs.iter().map(|(k, v)| Attribute::new(*k, *v)).collect();
    let n = doc.create_element(name, a);
    doc.append_child(parent, n).unwrap();
    n
}

fn one(css_decl: &str) -> ComputedStyle {
    let mut d = Document::new();
    let root = d.root();
    let html = el(&mut d, root, "html", &[]);
    let body = el(&mut d, html, "body", &[("style", "font-size: 10px")]);
    let n = el(&mut d, body, "div", &[("style", css_decl)]);
    compute_styles(&d, &[]).get(n).unwrap().clone()
}

fn len(auto: bool, l: Option<f32>) -> ContainIntrinsic {
    ContainIntrinsic { auto, length: l }
}

fn text(s: &ComputedStyle, name: &str) -> String {
    computed_property_value(s, name, None).unwrap()
}

#[test]
fn the_initial_value_is_none() {
    let s = one("color: red");
    assert_eq!(s.contain_intrinsic_width, len(false, None));
    assert_eq!(s.contain_intrinsic_height, len(false, None));
    assert_eq!(text(&s, "contain-intrinsic-width"), "none");
    assert_eq!(text(&s, "contain-intrinsic-height"), "none");
}

#[test]
fn longhands_take_a_length_auto_length_or_none() {
    let s = one("contain-intrinsic-width: 120px; contain-intrinsic-height: auto 3em");
    assert_eq!(s.contain_intrinsic_width, len(false, Some(120.0)));
    assert_eq!(s.contain_intrinsic_height, len(true, Some(30.0)));
    assert_eq!(text(&s, "contain-intrinsic-width"), "120px");
    assert_eq!(text(&s, "contain-intrinsic-height"), "auto 30px");
    let s = one("contain-intrinsic-width: auto none; contain-intrinsic-height: 0");
    assert_eq!(s.contain_intrinsic_width, len(true, None));
    assert_eq!(text(&s, "contain-intrinsic-width"), "auto none");
    assert_eq!(text(&s, "contain-intrinsic-height"), "0px");
    let s = one("contain-intrinsic-width: calc(10px + 2em)");
    assert_eq!(s.contain_intrinsic_width, len(false, Some(30.0)));
}

#[test]
fn invalid_values_leave_the_declaration_out() {
    for bad in [
        "-1px",
        "10%",
        "auto",
        "auto auto",
        "1px 2px",
        "none none",
        "red",
        "5",
        "auto 10%",
        "calc(10% + 1px)",
        "",
    ] {
        let s = one(&format!(
            "contain-intrinsic-width: 7px; contain-intrinsic-width: {bad}"
        ));
        assert_eq!(
            s.contain_intrinsic_width,
            len(false, Some(7.0)),
            "contain-intrinsic-width: {bad} must be invalid"
        );
    }
}

#[test]
fn a_negative_calc_is_clamped_to_zero() {
    let s = one("contain-intrinsic-height: calc(1px - 10px)");
    assert_eq!(s.contain_intrinsic_height, len(false, Some(0.0)));
}

#[test]
fn the_shorthand_takes_one_or_two_values() {
    let s = one("contain-intrinsic-size: 50px");
    assert_eq!(s.contain_intrinsic_width, len(false, Some(50.0)));
    assert_eq!(s.contain_intrinsic_height, len(false, Some(50.0)));
    let s = one("contain-intrinsic-size: 50px 80px");
    assert_eq!(s.contain_intrinsic_width, len(false, Some(50.0)));
    assert_eq!(s.contain_intrinsic_height, len(false, Some(80.0)));
    let s = one("contain-intrinsic-size: auto 50px auto 80px");
    assert_eq!(s.contain_intrinsic_width, len(true, Some(50.0)));
    assert_eq!(s.contain_intrinsic_height, len(true, Some(80.0)));
    let s = one("contain-intrinsic-size: auto 50px none");
    assert_eq!(s.contain_intrinsic_width, len(true, Some(50.0)));
    assert_eq!(s.contain_intrinsic_height, len(false, None));
    let s = one("contain-intrinsic-size: auto calc(1px + 2px)");
    assert_eq!(s.contain_intrinsic_width, len(true, Some(3.0)));
    assert_eq!(s.contain_intrinsic_height, len(true, Some(3.0)));
}

#[test]
fn an_invalid_shorthand_changes_nothing() {
    for bad in [
        "",
        "1px 2px 3px",
        "auto",
        "auto auto 1px",
        "-1px",
        "1px -2px",
        "10%",
    ] {
        let s = one(&format!(
            "contain-intrinsic-size: 9px; contain-intrinsic-size: {bad}"
        ));
        assert_eq!(s.contain_intrinsic_width, len(false, Some(9.0)), "{bad}");
        assert_eq!(s.contain_intrinsic_height, len(false, Some(9.0)), "{bad}");
    }
}

#[test]
fn logical_longhands_map_to_width_and_height() {
    let s = one("contain-intrinsic-inline-size: 11px; contain-intrinsic-block-size: auto 22px");
    assert_eq!(s.contain_intrinsic_width, len(false, Some(11.0)));
    assert_eq!(s.contain_intrinsic_height, len(true, Some(22.0)));
    // The cascade order decides between a physical and a logical declaration.
    let s = one("contain-intrinsic-width: 1px; contain-intrinsic-inline-size: 2px");
    assert_eq!(s.contain_intrinsic_width, len(false, Some(2.0)));
    let s = one("contain-intrinsic-inline-size: 2px; contain-intrinsic-width: 1px");
    assert_eq!(s.contain_intrinsic_width, len(false, Some(1.0)));
}

#[test]
fn it_is_not_inherited_and_css_wide_keywords_work() {
    let mut d = Document::new();
    let root = d.root();
    let html = el(&mut d, root, "html", &[]);
    let body = el(&mut d, html, "body", &[]);
    let outer = el(
        &mut d,
        body,
        "div",
        &[("style", "contain-intrinsic-size: 10px 20px")],
    );
    let plain = el(&mut d, outer, "div", &[]);
    let inherit = el(
        &mut d,
        outer,
        "div",
        &[("style", "contain-intrinsic-width: inherit")],
    );
    let initial = el(
        &mut d,
        outer,
        "div",
        &[(
            "style",
            "contain-intrinsic-size: 1px; contain-intrinsic-size: initial",
        )],
    );
    let styles = compute_styles(&d, &[]);
    assert_eq!(
        styles.get(plain).unwrap().contain_intrinsic_width,
        len(false, None)
    );
    assert_eq!(
        styles.get(inherit).unwrap().contain_intrinsic_width,
        len(false, Some(10.0))
    );
    assert_eq!(
        styles.get(initial).unwrap().contain_intrinsic_height,
        len(false, None)
    );
}

#[test]
fn adversarial_values_do_not_panic() {
    let long = "auto ".repeat(5000);
    let nested = format!("{}1px{}", "calc(".repeat(500), ")".repeat(500));
    for v in [
        long.as_str(),
        nested.as_str(),
        "auto calc(",
        "auto (",
        "1e999px",
        "auto 1e999px 1e999px",
        "var(--x) 1px",
    ] {
        let _ = one(&format!("contain-intrinsic-size: {v}"));
        let _ = one(&format!("contain-intrinsic-width: {v}"));
    }
    assert!(
        one("contain-intrinsic-width: 1e999px")
            .contain_intrinsic_width
            .length
            .is_none_or(f32::is_finite)
    );
}
