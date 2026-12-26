//! What CSS Typed OM 1 needs of the parser and of computed styles.

use lode_css::*;
use lode_dom::{Attribute, Document};

fn computed(name: &str, decl: &str) -> Option<String> {
    let mut d = Document::new();
    let root = d.root();
    let html = d.create_element("html", vec![]);
    d.append_child(root, html).unwrap();
    let div = d.create_element("div", vec![Attribute::new("style", decl)]);
    d.append_child(html, div).unwrap();
    computed_property_text(compute_styles(&d, &[]).get(div).unwrap(), name)
}

#[test]
fn a_value_is_split_into_the_tokens_it_was_written_with() {
    let tokens = InlineStyle::value_tokens("calc(1PX + /* c */ var(--A)), 50% #f00");
    let kinds: Vec<_> = tokens.iter().map(|t| (t.kind, t.name.as_str())).collect();
    assert_eq!(
        kinds,
        [
            ("function", "calc"),
            ("dimension", "px"),
            ("space", ""),
            ("delim", "+"),
            ("space", ""),
            ("space", ""),
            ("function", "var"),
            ("ident", "--a"),
            (")", ""),
            (")", ""),
            (",", ""),
            ("space", ""),
            ("percent", ""),
            ("space", ""),
            ("other", ""),
        ]
    );
    assert_eq!(tokens[1].value, 1.0);
    // Together they spell the value.
    let text: String = tokens.iter().map(|t| t.text.as_str()).collect();
    assert_eq!(text, "calc(1PX + /* c */ var(--A)), 50% #f00");
}

#[test]
fn the_computed_functions_of_a_transform_stay_apart() {
    let transform = |v: &str| computed("transform", &format!("transform: {v}")).unwrap();
    assert_eq!(
        transform("translate(1in, 50%) scale(2) rotate(0.5turn)"),
        "translate(96px, 50%) scale(2, 2) rotate(180deg)"
    );
    assert_eq!(transform("none"), "none");
    assert_eq!(computed("width", "width: 1in").unwrap(), "96px");
}

#[test]
fn perspective_takes_none_and_calc() {
    let transform = |v: &str| computed("transform", &format!("transform: {v}")).unwrap();
    assert_eq!(
        transform("perspective(none)"),
        "matrix3d(1, 0, 0, 0, 0, 1, 0, 0, 0, 0, 1, 0, 0, 0, 0, 1)"
    );
    assert_eq!(
        transform("perspective(calc(1px + 9px))"),
        transform("perspective(10px)")
    );
    assert_eq!(
        transform("translateZ(calc(2px * 3))"),
        transform("translateZ(6px)")
    );
    // A percentage of nothing, and a distance below zero.
    assert_eq!(transform("translateZ(10%)"), "none");
    assert_eq!(transform("perspective(-1px)"), "none");
}

#[test]
fn a_declaration_sets_one_longhand_or_those_of_its_shorthand() {
    assert_eq!(InlineStyle::longhands("width"), 1);
    assert_eq!(InlineStyle::longhands("display"), 1);
    assert_eq!(InlineStyle::longhands("margin"), 4);
}
