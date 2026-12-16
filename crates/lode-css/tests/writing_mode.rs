//! `writing-mode` and `text-orientation` (CSS Writing Modes 3 §5.1, §7.1): parsing, the SVG
//! aliases, inheritance and computed serialization.

use lode_css::*;
use lode_dom::{Attribute, Document, NodeId};

fn el(doc: &mut Document, parent: NodeId, name: &str, attrs: &[(&str, &str)]) -> NodeId {
    let a = attrs.iter().map(|(k, v)| Attribute::new(*k, *v)).collect();
    let n = doc.create_element(name, a);
    doc.append_child(parent, n).unwrap();
    n
}

fn style(css: &str) -> ComputedStyle {
    let mut d = Document::new();
    let root = d.root();
    let html = el(&mut d, root, "html", &[]);
    let body = el(&mut d, html, "body", &[("style", css)]);
    compute_styles(&d, &[]).get(body).unwrap().clone()
}

fn text(s: &ComputedStyle, name: &str) -> String {
    computed_property_value(s, name, None).unwrap()
}

#[test]
fn writing_mode_parses_serializes_and_maps_the_svg_aliases() {
    assert_eq!(
        style("writing-mode: horizontal-tb").writing_mode,
        WritingMode::HorizontalTb
    );
    assert_eq!(
        style("writing-mode: vertical-rl").writing_mode,
        WritingMode::VerticalRl
    );
    assert_eq!(
        style("writing-mode: vertical-lr").writing_mode,
        WritingMode::VerticalLr
    );
    for alias in ["lr", "lr-tb", "rl", "rl-tb"] {
        let s = style(&format!("writing-mode: {alias}"));
        assert_eq!(s.writing_mode, WritingMode::HorizontalTb, "{alias}");
        assert_eq!(text(&s, "writing-mode"), "horizontal-tb");
    }
    for alias in ["tb", "tb-rl"] {
        let s = style(&format!("writing-mode: {alias}"));
        assert_eq!(s.writing_mode, WritingMode::VerticalRl, "{alias}");
        assert_eq!(text(&s, "writing-mode"), "vertical-rl");
    }
    assert_eq!(
        text(&style("writing-mode: vertical-lr"), "writing-mode"),
        "vertical-lr"
    );
}

#[test]
fn text_orientation_parses_serializes_and_maps_sideways_right() {
    assert_eq!(
        style("text-orientation: mixed").text_orientation,
        TextOrientation::Mixed
    );
    assert_eq!(
        style("text-orientation: upright").text_orientation,
        TextOrientation::Upright
    );
    assert_eq!(
        style("text-orientation: sideways").text_orientation,
        TextOrientation::Sideways
    );
    let s = style("text-orientation: sideways-right");
    assert_eq!(s.text_orientation, TextOrientation::Sideways);
    assert_eq!(text(&s, "text-orientation"), "sideways");
}

#[test]
fn both_are_inherited() {
    let mut d = Document::new();
    let root = d.root();
    let html = el(
        &mut d,
        root,
        "html",
        &[(
            "style",
            "writing-mode: vertical-rl; text-orientation: upright",
        )],
    );
    let body = el(&mut d, html, "body", &[]);
    let div = el(&mut d, body, "div", &[]);
    let styles = compute_styles(&d, &[]);
    for n in [html, div] {
        let s = styles.get(n).unwrap();
        assert_eq!(s.writing_mode, WritingMode::VerticalRl);
        assert_eq!(s.text_orientation, TextOrientation::Upright);
    }
    // The initial values are horizontal-tb and mixed.
    let d = style("color: red");
    assert_eq!(d.writing_mode, WritingMode::HorizontalTb);
    assert_eq!(d.text_orientation, TextOrientation::Mixed);
    assert_eq!(text(&d, "writing-mode"), "horizontal-tb");
    assert_eq!(text(&d, "text-orientation"), "mixed");
}

#[test]
fn invalid_values_are_ignored() {
    for (prop, bad) in [
        ("writing-mode", "vertical"),
        ("writing-mode", "tb-lr"),
        ("writing-mode", "horizontal"),
        ("writing-mode", "vertical-rl vertical-lr"),
        ("text-orientation", "sideways-left"),
        ("text-orientation", "upright sideways"),
        ("text-orientation", "none"),
    ] {
        let s = style(&format!("{prop}: {bad}"));
        assert_eq!(s.writing_mode, WritingMode::HorizontalTb, "{bad}");
        assert_eq!(s.text_orientation, TextOrientation::Mixed, "{bad}");
    }
    // `inherit` and `initial` are CSS-wide keywords.
    let s = style("writing-mode: inherit; text-orientation: initial");
    assert_eq!(s.writing_mode, WritingMode::HorizontalTb);
    assert_eq!(s.text_orientation, TextOrientation::Mixed);
}

#[test]
fn long_and_odd_values_are_rejected_without_panicking() {
    let mut css = String::from("writing-mode: ");
    for _ in 0..1000 {
        css.push_str("vertical-rl ");
    }
    let s = style(&css);
    assert_eq!(s.writing_mode, WritingMode::HorizontalTb);
    for bad in [
        "writing-mode: var(--missing)",
        "writing-mode: calc(1px)",
        "writing-mode: \u{0}",
        "text-orientation: var(--missing)",
        "text-orientation: url(x)",
        "text-orientation: 1px",
        "text-orientation: upright upright",
    ] {
        let s = style(bad);
        assert_eq!(s.writing_mode, WritingMode::HorizontalTb, "{bad}");
        assert_eq!(s.text_orientation, TextOrientation::Mixed, "{bad}");
    }
}
