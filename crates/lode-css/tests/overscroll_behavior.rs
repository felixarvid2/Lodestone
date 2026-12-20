//! `overscroll-behavior` and its longhands (CSS Overscroll 1 §3): parsing, computed
//! values, non-inheritance, CSS-wide keywords, logical axes and serialization.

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
    compute_styles(&d, &[user_agent_stylesheet()])
        .get(n)
        .unwrap()
        .clone()
}

fn text(s: &ComputedStyle, name: &str) -> String {
    computed_property_value(s, name, None).unwrap()
}

#[test]
fn initial_values_and_serialization() {
    let s = one("");
    assert_eq!(s.overscroll_x, OverscrollBehavior::Auto);
    assert_eq!(s.overscroll_y, OverscrollBehavior::Auto);
    assert_eq!(text(&s, "overscroll-behavior-x"), "auto");
    assert_eq!(text(&s, "overscroll-behavior-y"), "auto");
    assert_eq!(text(&s, "overscroll-behavior"), "auto");
}

#[test]
fn values_and_shorthand_order() {
    for (v, want, name) in [
        ("auto", OverscrollBehavior::Auto, "auto"),
        ("contain", OverscrollBehavior::Contain, "contain"),
        ("none", OverscrollBehavior::None, "none"),
        ("CONTAIN", OverscrollBehavior::Contain, "contain"),
    ] {
        let s = one(&format!(
            "overscroll-behavior-x: {v}; overscroll-behavior-y: {v}"
        ));
        assert_eq!(s.overscroll_x, want, "{v}");
        assert_eq!(s.overscroll_y, want, "{v}");
        assert_eq!(text(&s, "overscroll-behavior-x"), name, "{v}");
        assert_eq!(text(&s, "overscroll-behavior-y"), name, "{v}");
        let s = one(&format!("overscroll-behavior: {v}"));
        assert_eq!(s.overscroll_x, want, "{v}");
        assert_eq!(s.overscroll_y, want, "{v}");
        assert_eq!(text(&s, "overscroll-behavior"), name, "{v}");
        let s = one(&format!("overscroll-behavior-x: {v}"));
        assert_eq!(s.overscroll_x, want, "{v}");
        assert_eq!(s.overscroll_y, OverscrollBehavior::Auto, "{v}");
        let s = one(&format!("overscroll-behavior-y: {v}"));
        assert_eq!(s.overscroll_x, OverscrollBehavior::Auto, "{v}");
        assert_eq!(s.overscroll_y, want, "{v}");
    }
    let s = one("overscroll-behavior: contain none");
    assert_eq!(s.overscroll_x, OverscrollBehavior::Contain);
    assert_eq!(s.overscroll_y, OverscrollBehavior::None);
    assert_eq!(text(&s, "overscroll-behavior-x"), "contain");
    assert_eq!(text(&s, "overscroll-behavior-y"), "none");
    assert_eq!(text(&s, "overscroll-behavior"), "contain none");
    let s = one("overscroll-behavior: none contain");
    assert_eq!(s.overscroll_x, OverscrollBehavior::None);
    assert_eq!(s.overscroll_y, OverscrollBehavior::Contain);
    assert_eq!(text(&s, "overscroll-behavior"), "none contain");
    // The later declaration wins, also across the shorthand and longhands.
    let s = one("overscroll-behavior: none; overscroll-behavior-y: auto");
    assert_eq!(s.overscroll_x, OverscrollBehavior::None);
    assert_eq!(s.overscroll_y, OverscrollBehavior::Auto);
    let s = one("overscroll-behavior-y: contain; overscroll-behavior: auto");
    assert_eq!(s.overscroll_x, OverscrollBehavior::Auto);
    assert_eq!(s.overscroll_y, OverscrollBehavior::Auto);
}

#[test]
fn invalid_values_leave_the_declaration_out() {
    for bad in [
        "",
        "foo",
        "auto auto auto",
        "contain none auto",
        "none countain",
        "initial auto",
    ] {
        let s = one(&format!(
            "overscroll-behavior: contain; overscroll-behavior: {bad}"
        ));
        assert_eq!(s.overscroll_x, OverscrollBehavior::Contain, "{bad}");
        assert_eq!(s.overscroll_y, OverscrollBehavior::Contain, "{bad}");
    }
    for bad in ["", "foo", "auto none", "none auto", "contain contain"] {
        let s = one(&format!(
            "overscroll-behavior-x: none; overscroll-behavior-x: {bad}"
        ));
        assert_eq!(s.overscroll_x, OverscrollBehavior::None, "{bad}");
        assert_eq!(s.overscroll_y, OverscrollBehavior::Auto, "{bad}");
    }
    for bad in ["", "foo", "auto none", "none auto"] {
        let s = one(&format!(
            "overscroll-behavior-y: contain; overscroll-behavior-y: {bad}"
        ));
        assert_eq!(s.overscroll_x, OverscrollBehavior::Auto, "{bad}");
        assert_eq!(s.overscroll_y, OverscrollBehavior::Contain, "{bad}");
    }
}

#[test]
fn not_inherited_css_wide_keywords_and_var() {
    let mut d = Document::new();
    let root = d.root();
    let html = el(&mut d, root, "html", &[]);
    let body = el(&mut d, html, "body", &[]);
    let parent = el(
        &mut d,
        body,
        "div",
        &[("style", "overscroll-behavior: contain none")],
    );
    let plain = el(&mut d, parent, "span", &[]);
    let inherit = el(
        &mut d,
        parent,
        "span",
        &[("style", "overscroll-behavior: inherit")],
    );
    let initial = el(
        &mut d,
        parent,
        "span",
        &[(
            "style",
            "overscroll-behavior-x: initial; overscroll-behavior-y: unset",
        )],
    );
    let st = compute_styles(&d, &[user_agent_stylesheet()]);
    let plain = st.get(plain).unwrap();
    assert_eq!(plain.overscroll_x, OverscrollBehavior::Auto);
    assert_eq!(plain.overscroll_y, OverscrollBehavior::Auto);
    let inherit = st.get(inherit).unwrap();
    assert_eq!(inherit.overscroll_x, OverscrollBehavior::Contain);
    assert_eq!(inherit.overscroll_y, OverscrollBehavior::None);
    let initial = st.get(initial).unwrap();
    assert_eq!(initial.overscroll_x, OverscrollBehavior::Auto);
    assert_eq!(initial.overscroll_y, OverscrollBehavior::Auto);

    let s = one("--v: none; overscroll-behavior-x: var(--v)");
    assert_eq!(s.overscroll_x, OverscrollBehavior::None);
    let s = one("--v: contain none; overscroll-behavior: var(--v)");
    assert_eq!(s.overscroll_x, OverscrollBehavior::Contain);
    assert_eq!(s.overscroll_y, OverscrollBehavior::None);
    let s = one("overscroll-behavior-x: contain; --v: nope; overscroll-behavior-x: var(--v)");
    assert_eq!(s.overscroll_x, OverscrollBehavior::Auto);
}

#[test]
fn logical_longhands_follow_the_writing_mode() {
    for prefix in ["", "direction: rtl; "] {
        let s = one(&format!(
            "{prefix}overscroll-behavior-inline: contain; overscroll-behavior-block: none"
        ));
        assert_eq!(s.overscroll_x, OverscrollBehavior::Contain, "{prefix}");
        assert_eq!(s.overscroll_y, OverscrollBehavior::None, "{prefix}");
    }
    for prefix in [
        "writing-mode: vertical-rl; ",
        "writing-mode: vertical-lr; ",
        "writing-mode: vertical-rl; direction: rtl; ",
    ] {
        let s = one(&format!(
            "{prefix}overscroll-behavior-inline: contain; overscroll-behavior-block: none"
        ));
        assert_eq!(s.overscroll_x, OverscrollBehavior::None, "{prefix}");
        assert_eq!(s.overscroll_y, OverscrollBehavior::Contain, "{prefix}");
    }
    // Cascade order with the physical longhands and the shorthand.
    let s = one("overscroll-behavior: none; overscroll-behavior-inline: auto");
    assert_eq!(s.overscroll_x, OverscrollBehavior::Auto);
    assert_eq!(s.overscroll_y, OverscrollBehavior::None);
    let s = one("overscroll-behavior-inline: contain; overscroll-behavior: auto");
    assert_eq!(s.overscroll_x, OverscrollBehavior::Auto);
    assert_eq!(s.overscroll_y, OverscrollBehavior::Auto);
    let s = one("overscroll-behavior-block: contain; overscroll-behavior-y: none");
    assert_eq!(s.overscroll_x, OverscrollBehavior::Auto);
    assert_eq!(s.overscroll_y, OverscrollBehavior::None);
    let s = one(
        "writing-mode: vertical-rl; overscroll-behavior-inline: contain; overscroll-behavior-x: none",
    );
    assert_eq!(s.overscroll_x, OverscrollBehavior::None);
    assert_eq!(s.overscroll_y, OverscrollBehavior::Contain);
    for bad in [
        "overscroll-behavior-inline: auto none",
        "overscroll-behavior-block: foo",
        "overscroll-behavior-inline:",
    ] {
        let s = one(&format!("overscroll-behavior-block: contain; {bad}"));
        assert_eq!(s.overscroll_y, OverscrollBehavior::Contain, "{bad}");
        assert_eq!(s.overscroll_x, OverscrollBehavior::Auto, "{bad}");
    }
}

#[test]
fn supports_reports_the_supported_forms() {
    let supported = |q: &str| {
        let mut d = Document::new();
        let root = d.root();
        let html = el(&mut d, root, "html", &[]);
        let body = el(&mut d, html, "body", &[]);
        let n = el(&mut d, body, "div", &[]);
        let sheet = parse_stylesheet(
            &format!("div {{ width: 1px }} @supports {q} {{ div {{ width: 2px }} }}"),
            Origin::Author,
        );
        let st = compute_styles(&d, &[user_agent_stylesheet(), &sheet]);
        st.get(n).unwrap().width == LengthPercentageAuto::Px(2.0)
    };
    for q in [
        "(overscroll-behavior: contain)",
        "(overscroll-behavior: none auto)",
        "(overscroll-behavior-x: auto)",
        "(overscroll-behavior-y: none)",
        "(overscroll-behavior-inline: contain)",
        "(overscroll-behavior-block: none)",
    ] {
        assert!(supported(q), "{q} is supported");
    }
    for q in [
        "(overscroll-behavior: contain none auto)",
        "(overscroll-behavior-x: contain none)",
        "(overscroll-behavior-y: nope)",
        "(overscroll-behavior-block: auto none)",
    ] {
        assert!(!supported(q), "{q} is not supported");
    }
}
