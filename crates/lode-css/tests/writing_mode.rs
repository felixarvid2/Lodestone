//! `writing-mode` and `text-orientation` through the cascade: parsing, the SVG 1.1 aliases,
//! inheritance, `initial` and invalid values, plus robustness against hostile input.

use lode_css::*;
use lode_dom::{Attribute, Document, NodeId};

fn el(doc: &mut Document, parent: NodeId, name: &str, attrs: &[(&str, &str)]) -> NodeId {
    let a = attrs.iter().map(|(k, v)| Attribute::new(*k, *v)).collect();
    let n = doc.create_element(name, a);
    doc.append_child(parent, n).unwrap();
    n
}

fn page() -> (Document, NodeId) {
    let mut d = Document::new();
    let root = d.root();
    let html = el(&mut d, root, "html", &[]);
    let body = el(&mut d, html, "body", &[]);
    (d, body)
}

fn styles(d: &Document, css: &str) -> StyledDocument {
    let s = parse_stylesheet(css, Origin::Author);
    compute_styles(d, &[user_agent_stylesheet(), &s])
}

fn one(css: &str) -> ComputedStyle {
    let (mut d, body) = page();
    let n = el(&mut d, body, "div", &[("style", css)]);
    styles(&d, "").get(n).unwrap().clone()
}

#[test]
fn writing_mode_values_and_svg_aliases() {
    for (v, want) in [
        ("horizontal-tb", WritingMode::HorizontalTb),
        ("vertical-rl", WritingMode::VerticalRl),
        ("vertical-lr", WritingMode::VerticalLr),
        ("VERTICAL-RL", WritingMode::VerticalRl),
        ("lr", WritingMode::HorizontalTb),
        ("lr-tb", WritingMode::HorizontalTb),
        ("rl", WritingMode::HorizontalTb),
        ("rl-tb", WritingMode::HorizontalTb),
        ("tb", WritingMode::VerticalRl),
        ("tb-rl", WritingMode::VerticalRl),
    ] {
        assert_eq!(one(&format!("writing-mode: {v}")).writing_mode, want, "{v}");
    }
    assert_eq!(one("").writing_mode, WritingMode::HorizontalTb);
    assert!(WritingMode::VerticalLr.is_vertical());
    assert!(!WritingMode::HorizontalTb.is_vertical());
}

#[test]
fn invalid_writing_mode_drops_the_declaration() {
    for bad in [
        "writing-mode: sideways-rl",
        "writing-mode: vertical",
        "writing-mode: vertical-rl vertical-lr",
        "writing-mode: 1",
        "writing-mode:",
    ] {
        let css = format!("writing-mode: vertical-lr; {bad}");
        assert_eq!(one(&css).writing_mode, WritingMode::VerticalLr, "{bad}");
    }
}

#[test]
fn writing_mode_and_text_orientation_inherit() {
    let (mut d, body) = page();
    let a = el(
        &mut d,
        body,
        "div",
        &[(
            "style",
            "writing-mode: vertical-rl; text-orientation: upright",
        )],
    );
    let b = el(&mut d, a, "span", &[]);
    let c = el(
        &mut d,
        a,
        "span",
        &[("style", "writing-mode: initial; text-orientation: initial")],
    );
    let e = el(&mut d, a, "span", &[("style", "writing-mode: inherit")]);
    let st = styles(&d, "");
    let g = |n| st.get(n).unwrap().clone();
    assert_eq!(g(b).writing_mode, WritingMode::VerticalRl);
    assert_eq!(g(b).text_orientation, TextOrientation::Upright);
    assert_eq!(g(c).writing_mode, WritingMode::HorizontalTb);
    assert_eq!(g(c).text_orientation, TextOrientation::Mixed);
    assert_eq!(g(e).writing_mode, WritingMode::VerticalRl);
}

#[test]
fn text_orientation_values() {
    for (v, want) in [
        ("mixed", TextOrientation::Mixed),
        ("upright", TextOrientation::Upright),
        ("sideways", TextOrientation::Sideways),
        ("SIDEWAYS", TextOrientation::Sideways),
    ] {
        assert_eq!(
            one(&format!("text-orientation: {v}")).text_orientation,
            want,
            "{v}"
        );
    }
    for bad in [
        "text-orientation: sideways-right",
        "text-orientation: use-glyph-orientation",
        "text-orientation: mixed upright",
        "text-orientation: 3",
    ] {
        let css = format!("text-orientation: upright; {bad}");
        assert_eq!(
            one(&css).text_orientation,
            TextOrientation::Upright,
            "{bad}"
        );
    }
}

#[test]
fn computed_values_serialize() {
    let s = one("writing-mode: tb; text-orientation: sideways");
    assert_eq!(
        computed_property_value(&s, "writing-mode", None).as_deref(),
        Some("vertical-rl")
    );
    assert_eq!(
        computed_property_value(&s, "text-orientation", None).as_deref(),
        Some("sideways")
    );
    let s = one("");
    assert_eq!(
        computed_property_value(&s, "writing-mode", None).as_deref(),
        Some("horizontal-tb")
    );
    assert_eq!(
        computed_property_value(&s, "text-orientation", None).as_deref(),
        Some("mixed")
    );
}

#[test]
fn hostile_values_do_not_panic() {
    let long = "x".repeat(100_000);
    for css in [
        format!("writing-mode: {long}"),
        format!("text-orientation: {long}"),
        "writing-mode: var(--a); text-orientation: var(--b)".to_string(),
        "writing-mode: calc(1px + 2px)".to_string(),
        "writing-mode: \u{0}\u{ffff}".to_string(),
    ] {
        let s = one(&css);
        assert_eq!(s.writing_mode, WritingMode::HorizontalTb);
    }
}
