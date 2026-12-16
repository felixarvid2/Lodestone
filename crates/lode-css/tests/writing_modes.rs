//! `writing-mode` and `text-orientation` (CSS Writing Modes 3 §3.1, §5.1): parse, compute,
//! inherit, serialize, and map the obsolete SVG1.1 `writing-mode` aliases.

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

fn computed(d: &Document, css: &str) -> StyledDocument {
    let s = parse_stylesheet(css, Origin::Author);
    compute_styles(d, &[user_agent_stylesheet(), &s])
}

fn one(css: &str) -> ComputedStyle {
    let (mut d, body) = page();
    let n = el(&mut d, body, "div", &[("style", css)]);
    computed(&d, "").get(n).unwrap().clone()
}

#[test]
fn defaults_are_horizontal_tb_and_mixed() {
    let s = one("");
    assert_eq!(s.writing_mode, WritingMode::HorizontalTb);
    assert_eq!(s.text_orientation, TextOrientation::Mixed);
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
fn values_parse_and_serialize() {
    for (css, mode, text) in [
        ("horizontal-tb", WritingMode::HorizontalTb, "horizontal-tb"),
        ("vertical-rl", WritingMode::VerticalRl, "vertical-rl"),
        ("vertical-lr", WritingMode::VerticalLr, "vertical-lr"),
    ] {
        let s = one(&format!("writing-mode:{css}"));
        assert_eq!(s.writing_mode, mode);
        assert_eq!(
            computed_property_value(&s, "writing-mode", None).as_deref(),
            Some(text)
        );
    }
    for (css, orientation, text) in [
        ("mixed", TextOrientation::Mixed, "mixed"),
        ("upright", TextOrientation::Upright, "upright"),
        ("sideways", TextOrientation::Sideways, "sideways"),
    ] {
        let s = one(&format!("text-orientation:{css}"));
        assert_eq!(s.text_orientation, orientation);
        assert_eq!(
            computed_property_value(&s, "text-orientation", None).as_deref(),
            Some(text)
        );
    }
}

#[test]
fn svg_aliases_map_to_the_modern_values() {
    // CSS Writing Modes 3 §3.1: `lr`, `lr-tb`, `rl` and `rl-tb` are `horizontal-tb`;
    // `tb` and `tb-rl` are `vertical-rl`.
    for alias in ["lr", "lr-tb", "rl", "rl-tb"] {
        assert_eq!(
            one(&format!("writing-mode:{alias}")).writing_mode,
            WritingMode::HorizontalTb,
            "{alias}"
        );
    }
    for alias in ["tb", "tb-rl"] {
        assert_eq!(
            one(&format!("writing-mode:{alias}")).writing_mode,
            WritingMode::VerticalRl,
            "{alias}"
        );
    }
}

#[test]
fn invalid_values_leave_the_earlier_declaration_alone() {
    for bad in [
        "writing-mode: vertical",
        "writing-mode: sideways",
        "writing-mode: tb-lr",
        "writing-mode: vertical-rl vertical-lr",
        "writing-mode: 1",
    ] {
        assert_eq!(
            one(&format!("writing-mode:vertical-lr;{bad}")).writing_mode,
            WritingMode::VerticalLr,
            "{bad}"
        );
    }
    for bad in [
        "text-orientation: normal",
        "text-orientation: sideways-right",
        "text-orientation: upright mixed",
        "text-orientation: 2",
    ] {
        assert_eq!(
            one(&format!("text-orientation:upright;{bad}")).text_orientation,
            TextOrientation::Upright,
            "{bad}"
        );
    }
}

#[test]
fn both_inherit_from_the_parent() {
    let (mut d, body) = page();
    let parent = el(
        &mut d,
        body,
        "div",
        &[("style", "writing-mode:vertical-rl;text-orientation:upright")],
    );
    let child = el(&mut d, parent, "div", &[]);
    let grandchild = el(
        &mut d,
        child,
        "div",
        &[("style", "writing-mode:horizontal-tb")],
    );
    let styles = computed(&d, "");
    let c = styles.get(child).unwrap();
    assert_eq!(c.writing_mode, WritingMode::VerticalRl);
    assert_eq!(c.text_orientation, TextOrientation::Upright);
    let g = styles.get(grandchild).unwrap();
    assert_eq!(g.writing_mode, WritingMode::HorizontalTb);
    // `text-orientation` still inherits through the `horizontal-tb` child.
    assert_eq!(g.text_orientation, TextOrientation::Upright);
}

#[test]
fn initial_and_inherit_keywords() {
    assert_eq!(
        one("writing-mode:initial").writing_mode,
        WritingMode::HorizontalTb
    );
    assert_eq!(
        one("text-orientation:initial").text_orientation,
        TextOrientation::Mixed
    );
    // `inherit` on a root child sees the initial values.
    assert_eq!(
        one("writing-mode:inherit").writing_mode,
        WritingMode::HorizontalTb
    );
    assert_eq!(
        one("text-orientation:inherit").text_orientation,
        TextOrientation::Mixed
    );
}
