//! `font-size-adjust` (CSS Fonts 4 §2.6): parsing (a bare `<number>` or `ex-height <number>`),
//! the computed value, inheritance, the `font` shorthand reset and `@supports`.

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
fn a_number_is_an_ex_height_aspect_value() {
    assert_eq!(
        one("font-size-adjust: 0.5").font_size_adjust,
        FontSizeAdjust::ExHeight(0.5)
    );
    assert_eq!(
        one("font-size-adjust: EX-HEIGHT 0.5").font_size_adjust,
        FontSizeAdjust::ExHeight(0.5)
    );
    assert_eq!(
        one("font-size-adjust: ex-height .545").font_size_adjust,
        FontSizeAdjust::ExHeight(0.545)
    );
    // Zero is allowed (it makes the used font size zero).
    assert_eq!(
        one("font-size-adjust: 0").font_size_adjust,
        FontSizeAdjust::ExHeight(0.0)
    );
    // The later declaration of a list wins as usual.
    assert_eq!(
        one("font-size-adjust: 0.5; font-size-adjust: ex-height 0.6").font_size_adjust,
        FontSizeAdjust::ExHeight(0.6)
    );
}

#[test]
fn a_large_aspect_value_is_capped() {
    assert_eq!(MAX_SIZE_ADJUST, 1e3);
    assert_eq!(
        one("font-size-adjust: 1e9").font_size_adjust,
        FontSizeAdjust::ExHeight(MAX_SIZE_ADJUST)
    );
    assert_eq!(
        one("font-size-adjust: ex-height 99999").font_size_adjust,
        FontSizeAdjust::ExHeight(MAX_SIZE_ADJUST)
    );
}

#[test]
fn invalid_values_are_dropped() {
    for bad in [
        "-0.5",
        "ex-height",
        "ex-height -1",
        "ex-height .",
        "ex-height 0.5 0.5",
        "0.5 0.5",
        "cap-height 0.5",
        "ch-width 0.5",
        "ic-width 0.5",
        "ic-height 0.5",
        "from-font",
        "ex-height from-font",
        "auto",
        "1px",
        "50%",
        "calc(0.5)",
        "ex-height calc(0.5)",
        "normal",
        "",
    ] {
        let s = one(&format!("font-size-adjust: 0.5; font-size-adjust: {bad}"));
        assert_eq!(s.font_size_adjust, FontSizeAdjust::ExHeight(0.5), "{bad}");
    }
}

#[test]
fn it_inherits_and_the_font_shorthand_resets_it() {
    let mut d = Document::new();
    let root = d.root();
    let html = el(&mut d, root, "html", &[]);
    let body = el(&mut d, html, "body", &[]);
    let parent = el(&mut d, body, "div", &[("style", "font-size-adjust: 0.45")]);
    let child = el(&mut d, parent, "p", &[]);
    let reset = el(&mut d, parent, "p", &[("style", "font: 16px serif")]);
    let own = el(
        &mut d,
        parent,
        "p",
        &[("style", "font-size-adjust: initial")],
    );
    let st = compute_styles(&d, &[]);
    let parent = st.get(parent).unwrap();
    assert_eq!(parent.font_size_adjust, FontSizeAdjust::ExHeight(0.45));
    assert_eq!(parent.font_size, 16.0);
    assert_eq!(
        st.get(child).unwrap().font_size_adjust,
        parent.font_size_adjust
    );
    assert_eq!(
        st.get(reset).unwrap().font_size_adjust,
        FontSizeAdjust::None
    );
    assert_eq!(st.get(own).unwrap().font_size_adjust, FontSizeAdjust::None);
}

#[test]
fn supports_reports_the_supported_forms() {
    let applies = |q: &str| {
        let mut d = Document::new();
        let root = d.root();
        let html = el(&mut d, root, "html", &[]);
        let body = el(&mut d, html, "body", &[]);
        let p = el(&mut d, body, "p", &[]);
        let css = format!("p {{ color: blue }} @supports {q} {{ p {{ color: red }} }}");
        let sheet = parse_stylesheet(&css, Origin::Author);
        compute_styles(&d, &[&sheet]).get(p).unwrap().color == Color::rgb(255, 0, 0)
    };
    assert!(applies("(font-size-adjust: 0.5)"));
    assert!(applies("(font-size-adjust: ex-height 0.5)"));
    assert!(applies("(font-size-adjust: none)"));
    assert!(!applies("(font-size-adjust: from-font)"));
    assert!(!applies("(font-size-adjust: -1)"));
    assert!(!applies("(font-size-adjust: cap-height 0.5)"));
    assert!(!applies("(font-size-adjust: calc(0.5))"));
}

#[test]
fn author_rules_apply() {
    let sheet = parse_stylesheet(
        "p { font-size-adjust: 0.6 }
         p { font-size-adjust: 0.4 }",
        Origin::Author,
    );
    assert_eq!(sheet.rule_count(), 2);
    assert!(sheet.diagnostics().is_empty(), "{:?}", sheet.diagnostics());
    let mut d = Document::new();
    let root = d.root();
    let html = el(&mut d, root, "html", &[]);
    let body = el(&mut d, html, "body", &[]);
    let p = el(&mut d, body, "p", &[]);
    let s = compute_styles(&d, &[&sheet]);
    assert_eq!(
        s.get(p).unwrap().font_size_adjust,
        FontSizeAdjust::ExHeight(0.4)
    );
}
