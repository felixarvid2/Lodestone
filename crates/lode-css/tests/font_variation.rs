//! `font-optical-sizing` and `font-variation-settings`: parsing, inheritance, the `font`
//! shorthand reset, computed values and `@supports`.

use lode_css::*;
use lode_dom::{Attribute, Document, NodeId};

fn el(doc: &mut Document, parent: NodeId, name: &str, attrs: &[(&str, &str)]) -> NodeId {
    let a = attrs.iter().map(|(k, v)| Attribute::new(*k, *v)).collect();
    let n = doc.create_element(name, a);
    doc.append_child(parent, n).unwrap();
    n
}

fn one(decl: &str) -> ComputedStyle {
    let mut d = Document::new();
    let root = d.root();
    let html = el(&mut d, root, "html", &[]);
    let body = el(&mut d, html, "body", &[]);
    let n = el(&mut d, body, "div", &[("style", decl)]);
    compute_styles(&d, &[]).get(n).unwrap().clone()
}

fn values(s: &ComputedStyle) -> Vec<(String, f32)> {
    s.font_variation_settings
        .iter()
        .map(|v| (String::from_utf8(v.tag.to_vec()).unwrap(), v.value))
        .collect()
}

fn v(list: &[(&str, f32)]) -> Vec<(String, f32)> {
    list.iter().map(|&(t, x)| (t.to_string(), x)).collect()
}

#[test]
fn initial_values_and_keywords() {
    let s = one("");
    assert_eq!(s.font_optical_sizing, FontOpticalSizing::Auto);
    assert!(s.font_variation_settings.is_empty());
    assert_eq!(
        one("font-optical-sizing: auto").font_optical_sizing,
        FontOpticalSizing::Auto
    );
    assert_eq!(
        one("font-optical-sizing: NONE").font_optical_sizing,
        FontOpticalSizing::None
    );
    for bad in ["", "normal", "optimized", "auto none"] {
        let s = one(&format!(
            "font-optical-sizing: none; font-optical-sizing: {bad}"
        ));
        assert_eq!(s.font_optical_sizing, FontOpticalSizing::None, "{bad}");
    }
}

#[test]
fn variation_settings_values() {
    assert_eq!(
        values(&one("font-variation-settings: 'opsz' 30")),
        v(&[("opsz", 30.0)])
    );
    assert_eq!(
        values(&one(
            "font-variation-settings: \"wght\" 650, 'wdth' +87.5, \"GRAD\" -200"
        )),
        v(&[("wght", 650.0), ("wdth", 87.5), ("GRAD", -200.0)])
    );
    // Four printable ASCII characters, including spaces and punctuation; tags keep case.
    assert_eq!(
        values(&one("font-variation-settings: 'AbC ' 0, '~~~~' 2")),
        v(&[("AbC ", 0.0), ("~~~~", 2.0)])
    );
    // Huge values are clamped so the computed value is finite.
    assert_eq!(
        values(&one("font-variation-settings: 'opsz' 1e300")),
        v(&[("opsz", MAX_FONT_VARIATION_VALUE)])
    );
    assert_eq!(
        values(&one("font-variation-settings: 'opsz' -1e300")),
        v(&[("opsz", -MAX_FONT_VARIATION_VALUE)])
    );
    // Duplicate axes stay in order; the face instance keeps the later value.
    assert_eq!(
        values(&one("font-variation-settings: 'opsz' 20, 'opsz' 40")),
        v(&[("opsz", 20.0), ("opsz", 40.0)])
    );
    // `normal` resets a previous declaration.
    assert!(
        values(&one(
            "font-variation-settings: 'opsz' 30; font-variation-settings: normal"
        ))
        .is_empty()
    );
}

#[test]
fn invalid_variation_settings_are_dropped() {
    for bad in [
        "none",
        "opsz",
        "\"opsz\"",
        "\"ops\" 30",
        "\"opszz\" 30",
        "\"\" 30",
        "\"li\u{e9}a\" 30",
        "\"li\u{7f}a\" 30",
        "\"opsz\" on",
        "\"opsz\" auto",
        "\"opsz\" 30 40",
        "\"opsz\",",
        ",\"opsz\" 30",
        "\"opsz\" 30,, \"wght\" 500",
        "\"opsz\" 30 \"wght\" 500",
        "normal, \"opsz\" 30",
        "30",
        "",
    ] {
        let s = one(&format!(
            "font-variation-settings: 'wght' 600; font-variation-settings: {bad}"
        ));
        assert_eq!(values(&s), v(&[("wght", 600.0)]), "{bad}");
    }
}

#[test]
fn variation_settings_cap_is_32() {
    let list = |n: usize| {
        (0..n)
            .map(|i| format!("'a{i:03}' 1"))
            .collect::<Vec<_>>()
            .join(",")
    };
    assert_eq!(MAX_FONT_VARIATIONS, 32);
    let s = one(&format!("font-variation-settings: {}", list(32)));
    assert_eq!(s.font_variation_settings.len(), 32);
    let s = one(&format!(
        "font-variation-settings: 'wght' 600; font-variation-settings: {}",
        list(33)
    ));
    assert_eq!(values(&s), v(&[("wght", 600.0)]));
}

#[test]
fn both_properties_are_inherited_and_reset_by_font() {
    let mut d = Document::new();
    let root = d.root();
    let html = el(&mut d, root, "html", &[]);
    let body = el(&mut d, html, "body", &[]);
    let outer = el(
        &mut d,
        body,
        "div",
        &[(
            "style",
            "font-optical-sizing: none; font-variation-settings: 'wght' 650",
        )],
    );
    let inner = el(&mut d, outer, "p", &[]);
    let inherit = el(
        &mut d,
        outer,
        "p",
        &[(
            "style",
            "font-optical-sizing: inherit; font-variation-settings: inherit",
        )],
    );
    let reset = el(
        &mut d,
        outer,
        "p",
        &[(
            "style",
            "font-optical-sizing: initial; font-variation-settings: initial",
        )],
    );
    let short = el(&mut d, outer, "p", &[("style", "font: 16px serif")]);
    let st = compute_styles(&d, &[]);
    assert_eq!(
        st.get(outer).unwrap().font_optical_sizing,
        FontOpticalSizing::None
    );
    assert_eq!(values(st.get(outer).unwrap()), v(&[("wght", 650.0)]));
    assert_eq!(
        st.get(inner).unwrap().font_optical_sizing,
        FontOpticalSizing::None
    );
    assert_eq!(values(st.get(inner).unwrap()), v(&[("wght", 650.0)]));
    assert_eq!(
        st.get(inherit).unwrap().font_optical_sizing,
        FontOpticalSizing::None
    );
    assert_eq!(values(st.get(inherit).unwrap()), v(&[("wght", 650.0)]));
    assert_eq!(
        st.get(reset).unwrap().font_optical_sizing,
        FontOpticalSizing::Auto
    );
    assert!(values(st.get(reset).unwrap()).is_empty());
    assert_eq!(
        st.get(short).unwrap().font_optical_sizing,
        FontOpticalSizing::Auto
    );
    assert!(values(st.get(short).unwrap()).is_empty());
}

#[test]
fn computed_values_serialize() {
    let s = one("font-optical-sizing: none; font-variation-settings: 'opsz' 30, \"wght\" 650.5");
    assert_eq!(
        computed_property_value(&s, "font-optical-sizing", None).as_deref(),
        Some("none")
    );
    assert_eq!(
        computed_property_value(&s, "font-variation-settings", None).as_deref(),
        Some("\"opsz\" 30, \"wght\" 650.5")
    );
    let s = one("");
    assert_eq!(
        computed_property_value(&s, "font-variation-settings", None).as_deref(),
        Some("normal")
    );
    assert_eq!(
        computed_property_value(&s, "font-optical-sizing", None).as_deref(),
        Some("auto")
    );
}

#[test]
fn supports_reports_the_supported_forms() {
    let width = |q: &str| {
        let mut d = Document::new();
        let root = d.root();
        let html = el(&mut d, root, "html", &[]);
        let body = el(&mut d, html, "body", &[]);
        let p = el(&mut d, body, "p", &[]);
        let sheet = parse_stylesheet(
            &format!("p {{ width: 1px }} @supports {q} {{ p {{ width: 2px }} }}"),
            Origin::Author,
        );
        compute_styles(&d, &[&sheet]).get(p).unwrap().width.clone()
    };
    for q in [
        "(font-optical-sizing: auto)",
        "(font-optical-sizing: none)",
        "(font-variation-settings: normal)",
        "(font-variation-settings: 'opsz' 30)",
        "(font-variation-settings: 'wght' 500, 'opsz' 30)",
        "(font-variation-settings: var(--x))",
    ] {
        assert_eq!(width(q), LengthPercentageAuto::Px(2.0), "{q}");
    }
    for q in [
        "(font-optical-sizing: optimized)",
        "(font-variation-settings: 'opsz' on)",
        "(font-variation-settings: 'op' 30)",
    ] {
        assert_eq!(width(q), LengthPercentageAuto::Px(1.0), "{q}");
    }
}
