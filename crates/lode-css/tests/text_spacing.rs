//! `text-combine-upright`, `text-autospace` and `text-spacing-trim`: parsing, inheritance,
//! computed values, `@supports` and parser robustness.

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

#[test]
fn initial_values_and_keywords() {
    let s = one("");
    assert_eq!(s.text_combine_upright, TextCombineUpright::None);
    assert_eq!(s.text_autospace, TextAutospace::NoAutospace);
    assert_eq!(s.text_spacing_trim, TextSpacingTrim::Normal);

    assert_eq!(
        one("text-combine-upright: ALL").text_combine_upright,
        TextCombineUpright::All
    );
    assert_eq!(
        one("text-combine-upright: digits").text_combine_upright,
        TextCombineUpright::Digits
    );
    assert_eq!(
        one("text-autospace: no-autospace").text_autospace,
        TextAutospace::NoAutospace
    );
    for (v, want) in [
        ("normal", TextSpacingTrim::Normal),
        ("space-all", TextSpacingTrim::SpaceAll),
        ("space-first", TextSpacingTrim::SpaceFirst),
        ("trim-start", TextSpacingTrim::TrimStart),
        ("trim-both", TextSpacingTrim::TrimBoth),
        ("trim-all", TextSpacingTrim::TrimAll),
        ("punctuation", TextSpacingTrim::Punctuation),
        ("TRIM-ALL", TextSpacingTrim::TrimAll),
        ("Punctuation", TextSpacingTrim::Punctuation),
    ] {
        assert_eq!(
            one(&format!("text-spacing-trim: {v}")).text_spacing_trim,
            want,
            "{v}"
        );
    }
}

#[test]
fn invalid_values_are_dropped() {
    for bad in [
        "",
        "auto",
        "all none",
        "digits none",
        "ALL, none",
        "1",
        "none!important-ish",
    ] {
        let s = one(&format!(
            "text-combine-upright: all; text-combine-upright: {bad}"
        ));
        assert_eq!(s.text_combine_upright, TextCombineUpright::All, "{bad}");
    }
    for bad in [
        "",
        "auto normal",
        "ideograph-alpha ideograph-alpha",
        "normal no-autospace",
        "none",
    ] {
        let s = one(&format!(
            "text-autospace: no-autospace; text-autospace: {bad}"
        ));
        assert_eq!(s.text_autospace, TextAutospace::NoAutospace, "{bad}");
    }
    for bad in [
        "",
        "auto",
        "trim-end",
        "space-end",
        "trim-both trim-start",
        "normal trim-start",
        "none",
    ] {
        let s = one(&format!(
            "text-spacing-trim: space-all; text-spacing-trim: {bad}"
        ));
        assert_eq!(s.text_spacing_trim, TextSpacingTrim::SpaceAll, "{bad}");
    }
}

#[test]
fn properties_are_inherited_and_serialize() {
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
            "text-combine-upright: all; text-autospace: no-autospace; text-spacing-trim: trim-start",
        )],
    );
    let inner = el(&mut d, outer, "p", &[]);
    let inherit = el(
        &mut d,
        outer,
        "p",
        &[(
            "style",
            "text-combine-upright: inherit; text-autospace: inherit; text-spacing-trim: inherit",
        )],
    );
    let reset = el(
        &mut d,
        outer,
        "p",
        &[(
            "style",
            "text-combine-upright: initial; text-autospace: initial; text-spacing-trim: initial",
        )],
    );
    let st = compute_styles(&d, &[]);
    for n in [outer, inner, inherit] {
        let s = st.get(n).unwrap();
        assert_eq!(s.text_combine_upright, TextCombineUpright::All);
        assert_eq!(s.text_autospace, TextAutospace::NoAutospace);
        assert_eq!(s.text_spacing_trim, TextSpacingTrim::TrimStart);
    }
    let s = st.get(reset).unwrap();
    assert_eq!(s.text_combine_upright, TextCombineUpright::None);
    assert_eq!(s.text_autospace, TextAutospace::NoAutospace);
    assert_eq!(s.text_spacing_trim, TextSpacingTrim::Normal);

    let s = one(
        "text-combine-upright: digits; text-autospace: no-autospace; text-spacing-trim: space-first",
    );
    assert_eq!(
        computed_property_value(&s, "text-combine-upright", None).as_deref(),
        Some("digits")
    );
    assert_eq!(
        computed_property_value(&s, "text-autospace", None).as_deref(),
        Some("no-autospace")
    );
    assert_eq!(
        computed_property_value(&s, "text-spacing-trim", None).as_deref(),
        Some("space-first")
    );
    for (v, canonical) in [
        ("normal", "normal"),
        ("space-all", "space-all"),
        ("space-first", "space-first"),
        ("trim-start", "trim-start"),
        ("trim-both", "trim-both"),
        ("trim-all", "trim-all"),
        ("punctuation", "punctuation"),
    ] {
        let s = one(&format!("text-spacing-trim: {v}"));
        assert_eq!(
            computed_property_value(&s, "text-spacing-trim", None).as_deref(),
            Some(canonical),
            "{v}"
        );
    }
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
        "(text-combine-upright: none)",
        "(text-combine-upright: all)",
        "(text-combine-upright: digits)",
        "(text-autospace: normal)",
        "(text-autospace: no-autospace)",
        "(text-spacing-trim: normal)",
        "(text-spacing-trim: space-all)",
        "(text-spacing-trim: space-first)",
        "(text-spacing-trim: trim-start)",
        "(text-spacing-trim: trim-both)",
        "(text-spacing-trim: trim-all)",
        "(text-spacing-trim: punctuation)",
        "(text-autospace: var(--x))",
        "(text-autospace: auto)",
        "(text-autospace: ideograph-alpha)",
        "(text-autospace: ideograph-numeric ideograph-alpha)",
        "(text-combine-upright: digits 3)",
    ] {
        assert_eq!(width(q), LengthPercentageAuto::Px(2.0), "{q}");
    }
    for q in [
        "(text-combine-upright: auto)",
        "(text-autospace: auto normal)",
        "(text-autospace: ideograph-alpha ideograph-alpha)",
        "(text-combine-upright: digits 5)",
        "(text-spacing-trim: trim-end)",
        "(text-spacing-trim: normal trim-start)",
    ] {
        assert_eq!(width(q), LengthPercentageAuto::Px(1.0), "{q}");
    }
}

#[test]
fn hostile_input_does_not_panic() {
    for css in [
        "text-combine-upright:",
        "text-combine-upright: all all",
        "text-autospace:",
        "text-autospace: normal, no-autospace",
        "text-spacing-trim:",
        "text-spacing-trim: trim-start trim-start",
        "text-spacing-trim: trim-both punctuation",
        "text-spacing-trim: trim-all trim-all",
        "text-spacing-trim: !important-ish",
        "text-combine-upright: 'all'",
    ] {
        let mut d = Document::new();
        let root = d.root();
        let html = el(&mut d, root, "html", &[]);
        let body = el(&mut d, html, "body", &[]);
        let _ = el(&mut d, body, "p", &[("style", css)]);
        let _ = compute_styles(&d, &[]);
    }
}

#[test]
fn normal_is_an_explicit_keyword_that_resets_inherited_line_end_values() {
    let mut d = Document::new();
    let root = d.root();
    let html = el(&mut d, root, "html", &[]);
    let body = el(&mut d, html, "body", &[]);
    let outer = el(
        &mut d,
        body,
        "div",
        &[("style", "text-spacing-trim: trim-both")],
    );
    let inner = el(
        &mut d,
        outer,
        "p",
        &[("style", "text-spacing-trim: normal")],
    );
    let st = compute_styles(&d, &[]);
    assert_eq!(
        st.get(outer).unwrap().text_spacing_trim,
        TextSpacingTrim::TrimBoth
    );
    let s = st.get(inner).unwrap();
    assert_eq!(s.text_spacing_trim, TextSpacingTrim::Normal);
    assert_eq!(
        computed_property_value(s, "text-spacing-trim", None).as_deref(),
        Some("normal")
    );
    assert_eq!(
        one("text-spacing-trim: trim-start; text-spacing-trim: normal").text_spacing_trim,
        TextSpacingTrim::Normal
    );
}

#[test]
fn text_combine_upright_computes_in_both_writing_modes() {
    // CSS Writing Modes 4 §9.1: the property applies to inline boxes and text and inherits;
    // whether it has an effect depends on the writing mode at used-value time, so its computed
    // value is the same in horizontal and vertical writing modes.
    let mut d = Document::new();
    let root = d.root();
    let html = el(&mut d, root, "html", &[]);
    let body = el(&mut d, html, "body", &[]);
    for mode in ["horizontal-tb", "vertical-rl", "vertical-lr"] {
        let block = el(
            &mut d,
            body,
            "div",
            &[(
                "style",
                &format!("writing-mode: {mode}; text-combine-upright: all")[..],
            )],
        );
        let span = el(&mut d, block, "span", &[]);
        let st = compute_styles(&d, &[]);
        for n in [block, span] {
            let s = st.get(n).unwrap();
            assert_eq!(s.text_combine_upright, TextCombineUpright::All, "{mode}");
            assert_eq!(
                computed_property_value(s, "text-combine-upright", None).as_deref(),
                Some("all"),
                "{mode}"
            );
        }
    }
}
