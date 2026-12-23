//! `font-size-adjust`: parsing, inheritance, the `font` shorthand reset and `@supports`.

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
fn initial_value_is_none() {
    assert_eq!(one("").font_size_adjust, FontSizeAdjust::None);
    assert_eq!(
        one("font-size-adjust: none").font_size_adjust,
        FontSizeAdjust::None
    );
}

#[test]
fn numbers_and_ex_height() {
    assert_eq!(
        one("font-size-adjust: ex-height calc(1 / 2)").font_size_adjust,
        FontSizeAdjust::ExHeight(0.5)
    );
    assert_eq!(
        one("font-size-adjust: calc(0 - 1)").font_size_adjust,
        FontSizeAdjust::ExHeight(0.0)
    );
    assert_eq!(
        one("font-size-adjust: 0.5").font_size_adjust,
        FontSizeAdjust::ExHeight(0.5)
    );
    // A bare number is an ex-height ratio; `ex-height` is the same, in any case.
    assert_eq!(
        one("font-size-adjust: EX-HEIGHT 0.55").font_size_adjust,
        FontSizeAdjust::ExHeight(0.55)
    );
    // A leading `.`, a sign and a zero value.
    assert_eq!(
        one("font-size-adjust: .5").font_size_adjust,
        FontSizeAdjust::ExHeight(0.5)
    );
    assert_eq!(
        one("font-size-adjust: +1.25").font_size_adjust,
        FontSizeAdjust::ExHeight(1.25)
    );
    assert_eq!(
        one("font-size-adjust: 0").font_size_adjust,
        FontSizeAdjust::ExHeight(0.0)
    );
}

#[test]
fn a_large_ratio_is_clamped() {
    let s = one("font-size-adjust: 9999999999");
    assert_eq!(
        s.font_size_adjust,
        FontSizeAdjust::ExHeight(MAX_SIZE_ADJUST)
    );
    // A value that does not fit in `f32` saturates to the cap too.
    let s = one("font-size-adjust: 1e300");
    assert_eq!(
        s.font_size_adjust,
        FontSizeAdjust::ExHeight(MAX_SIZE_ADJUST)
    );
}

#[test]
fn invalid_values_are_dropped() {
    for bad in [
        "",
        "auto",
        "-0.5",
        "-1",
        "50%",
        "0.5px",
        "ch-height 0.5",
        "ic-width -1",
        "from-font 0.5",
        "calc(0.5px)",
        "ex-height",
        "ex-height 0.5 0.6",
        "0.5 0.6",
        "ex-height auto",
        "none 0.5",
        "ex-height 1e",
    ] {
        let s = one(&format!("font-size-adjust: 0.5; font-size-adjust: {bad}"));
        assert_eq!(s.font_size_adjust, FontSizeAdjust::ExHeight(0.5), "{bad}");
    }
}

#[test]
fn it_is_inherited_and_reset_by_initial_and_the_font_shorthand() {
    let mut d = Document::new();
    let root = d.root();
    let html = el(&mut d, root, "html", &[]);
    let body = el(&mut d, html, "body", &[]);
    let outer = el(&mut d, body, "div", &[("style", "font-size-adjust: 0.6")]);
    let inner = el(&mut d, outer, "p", &[]);
    let inherit = el(
        &mut d,
        outer,
        "p",
        &[("style", "font-size-adjust: inherit")],
    );
    let reset = el(
        &mut d,
        outer,
        "p",
        &[("style", "font-size-adjust: initial")],
    );
    let short = el(&mut d, outer, "p", &[("style", "font: 16px serif")]);
    let st = compute_styles(&d, &[]);
    let ex = FontSizeAdjust::ExHeight(0.6);
    assert_eq!(st.get(outer).unwrap().font_size_adjust, ex);
    assert_eq!(st.get(inner).unwrap().font_size_adjust, ex);
    assert_eq!(st.get(inherit).unwrap().font_size_adjust, ex);
    assert_eq!(
        st.get(reset).unwrap().font_size_adjust,
        FontSizeAdjust::None
    );
    assert_eq!(
        st.get(short).unwrap().font_size_adjust,
        FontSizeAdjust::None
    );
}

#[test]
fn supports_reports_the_supported_forms() {
    // A supported condition makes the rule inside apply (`width: 2px`).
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
        let st = compute_styles(&d, &[&sheet]);
        st.get(p).unwrap().width.clone()
    };
    for q in [
        "(font-size-adjust: none)",
        "(font-size-adjust: 0.5)",
        "(font-size-adjust: ex-height 0.5)",
        "(font-size-adjust: var(--x))",
        "(font-size-adjust: from-font)",
        "(font-size-adjust: cap-height from-font)",
        "(font-size-adjust: ic-height 0.5)",
        "(font-kerning: auto)",
        "(font-kerning: none)",
    ] {
        assert_eq!(width(q), LengthPercentageAuto::Px(2.0), "{q}");
    }
    for q in [
        "(font-size-adjust: ch-height 0.5)",
        "(font-size-adjust: -0.5)",
        "(font-kerning: business)",
    ] {
        assert_eq!(width(q), LengthPercentageAuto::Px(1.0), "{q}");
    }
}

#[test]
fn author_stylesheet_rules_apply() {
    let sheet = parse_stylesheet(
        "p { font-size-adjust: 0.5 }
         p { font-size-adjust: from-font }",
        Origin::Author,
    );
    assert_eq!(sheet.rule_count(), 2);
    assert_eq!(sheet.diagnostics().len(), 0, "{:?}", sheet.diagnostics());
}

#[test]
fn metric_ratios_compute_before_inheritance() {
    for metric in ["cap-height", "ch-width", "ic-width", "ic-height"] {
        let s = one(&format!("font-size-adjust:{metric} calc(1 / 2)"));
        assert_eq!(
            computed_property_value(&s, "font-size-adjust", None).unwrap(),
            format!("{metric} 0.5")
        );
    }
    let mut d = Document::new();
    let root = d.root();
    let outer = el(
        &mut d,
        root,
        "div",
        &[(
            "style",
            "font-family:serif;font-size-adjust:ch-width from-font",
        )],
    );
    let inner = el(&mut d, outer, "span", &[("style", "font-family:monospace")]);
    let st = compute_styles(&d, &[]);
    // A font that arrives recomputes `outer`, and `inner` with it when the ratio changed.
    assert!(st.font_unit_elements().eq([outer]));
    let expected = FontSizeAdjust::Metric(
        FontAspect::ChWidth,
        font_unit_ratios(GenericFamily::Serif, 400).ch,
    );
    assert_eq!(st.get(outer).unwrap().font_size_adjust, expected);
    assert_eq!(st.get(inner).unwrap().font_size_adjust, expected);
}
