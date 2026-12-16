//! `contain-intrinsic-size` and its longhands (CSS Sizing 4 §5.1): parsing, the logical
//! longhands, the cascade and computed-value serialization.

use lode_css::*;
use lode_dom::{Attribute, Document, NodeId};

fn el(doc: &mut Document, parent: NodeId, name: &str, attrs: &[(&str, &str)]) -> NodeId {
    let a = attrs.iter().map(|(k, v)| Attribute::new(*k, *v)).collect();
    let n = doc.create_element(name, a);
    doc.append_child(parent, n).unwrap();
    n
}

fn tree() -> (Document, NodeId, NodeId) {
    let mut d = Document::new();
    let root = d.root();
    let html = el(&mut d, root, "html", &[]);
    let body = el(&mut d, html, "body", &[]);
    let c = el(&mut d, body, "div", &[("id", "c")]);
    let t = el(&mut d, c, "div", &[("id", "t")]);
    (d, c, t)
}

fn style_of(css: &str) -> ComputedStyle {
    let (d, c, _) = tree();
    let s = parse_stylesheet(css, Origin::Author);
    compute_styles(&d, &[&s]).get(c).unwrap().clone()
}

fn get(s: &ComputedStyle, name: &str) -> String {
    computed_property_value(s, name, None).unwrap()
}

const NONE: ContainIntrinsicSize = ContainIntrinsicSize::None;

#[test]
fn longhands_parse_lengths_and_auto() {
    let s = style_of("#c{contain-intrinsic-width:120px;contain-intrinsic-height:40px}");
    assert_eq!(
        s.contain_intrinsic_width,
        ContainIntrinsicSize::Length(120.0)
    );
    assert_eq!(
        s.contain_intrinsic_height,
        ContainIntrinsicSize::Length(40.0)
    );
    let s = style_of("#c{contain-intrinsic-width:auto 30px;contain-intrinsic-height:none}");
    assert_eq!(s.contain_intrinsic_width, ContainIntrinsicSize::Auto(30.0));
    assert_eq!(s.contain_intrinsic_height, NONE);
    // Font and viewport units and calc() resolve to px; negatives and percentages are invalid.
    let s = style_of(
        "#c{font-size:10px;contain-intrinsic-width:2em;contain-intrinsic-height:calc(10px + 5px)}",
    );
    assert_eq!(
        s.contain_intrinsic_width,
        ContainIntrinsicSize::Length(20.0)
    );
    assert_eq!(
        s.contain_intrinsic_height,
        ContainIntrinsicSize::Length(15.0)
    );
    let s = style_of(
        "#c{contain-intrinsic-width:10px;contain-intrinsic-width:-5px;\
            contain-intrinsic-height:20px;contain-intrinsic-height:50%}",
    );
    assert_eq!(
        s.contain_intrinsic_width,
        ContainIntrinsicSize::Length(10.0)
    );
    assert_eq!(
        s.contain_intrinsic_height,
        ContainIntrinsicSize::Length(20.0)
    );
}

#[test]
fn invalid_longhand_values_drop_the_declaration() {
    for bad in [
        "auto",
        "none 10px",
        "10px 20px",
        "auto none",
        "auto auto 10px",
        "-1px",
        "50%",
        "10",
        "initial 10px",
        "auto calc(10px + 50%)",
    ] {
        let s = style_of(&format!(
            "#c{{contain-intrinsic-width:7px;contain-intrinsic-width:{bad}}}"
        ));
        assert_eq!(
            s.contain_intrinsic_width,
            ContainIntrinsicSize::Length(7.0),
            "{bad}"
        );
    }
}

#[test]
fn size_shorthand_sets_width_and_height() {
    let s = style_of("#c{contain-intrinsic-size:30px}");
    assert_eq!(
        s.contain_intrinsic_width,
        ContainIntrinsicSize::Length(30.0)
    );
    assert_eq!(
        s.contain_intrinsic_height,
        ContainIntrinsicSize::Length(30.0)
    );
    let s = style_of("#c{contain-intrinsic-size:30px 40px}");
    assert_eq!(
        s.contain_intrinsic_width,
        ContainIntrinsicSize::Length(30.0)
    );
    assert_eq!(
        s.contain_intrinsic_height,
        ContainIntrinsicSize::Length(40.0)
    );
    let s = style_of("#c{contain-intrinsic-size:auto 30px 40px}");
    assert_eq!(s.contain_intrinsic_width, ContainIntrinsicSize::Auto(30.0));
    assert_eq!(
        s.contain_intrinsic_height,
        ContainIntrinsicSize::Length(40.0)
    );
    let s = style_of("#c{contain-intrinsic-size:30px auto 40px}");
    assert_eq!(
        s.contain_intrinsic_width,
        ContainIntrinsicSize::Length(30.0)
    );
    assert_eq!(s.contain_intrinsic_height, ContainIntrinsicSize::Auto(40.0));
    let s = style_of("#c{contain-intrinsic-size:none}");
    assert_eq!(s.contain_intrinsic_width, NONE);
    assert_eq!(s.contain_intrinsic_height, NONE);
    // A longhand after the shorthand wins; the shorthand resets both longhands.
    let s = style_of("#c{contain-intrinsic-height:9px;contain-intrinsic-size:20px}");
    assert_eq!(
        s.contain_intrinsic_width,
        ContainIntrinsicSize::Length(20.0)
    );
    assert_eq!(
        s.contain_intrinsic_height,
        ContainIntrinsicSize::Length(20.0)
    );
    // Invalid: `none` only stands alone, and each value needs a length.
    for bad in [
        "none 10px",
        "10px none",
        "auto",
        "auto auto",
        "10px 20px 30px",
        "auto 10px 20px 30px",
        "10",
        "-1px",
    ] {
        let s = style_of(&format!(
            "#c{{contain-intrinsic-size:8px;contain-intrinsic-size:{bad}}}"
        ));
        assert_eq!(
            s.contain_intrinsic_width,
            ContainIntrinsicSize::Length(8.0),
            "{bad}"
        );
        assert_eq!(
            s.contain_intrinsic_height,
            ContainIntrinsicSize::Length(8.0),
            "{bad}"
        );
    }
}

#[test]
fn logical_longhands_map_to_the_physical_axes() {
    let s = style_of("#c{contain-intrinsic-inline-size:25px;contain-intrinsic-block-size:15px}");
    assert_eq!(
        s.contain_intrinsic_width,
        ContainIntrinsicSize::Length(25.0)
    );
    assert_eq!(
        s.contain_intrinsic_height,
        ContainIntrinsicSize::Length(15.0)
    );
    // Mapped in cascade order against the physical declarations.
    let s = style_of("#c{contain-intrinsic-inline-size:25px;contain-intrinsic-width:30px}");
    assert_eq!(
        s.contain_intrinsic_width,
        ContainIntrinsicSize::Length(30.0)
    );
    let s = style_of("#c{contain-intrinsic-width:30px;contain-intrinsic-inline-size:25px}");
    assert_eq!(
        s.contain_intrinsic_width,
        ContainIntrinsicSize::Length(25.0)
    );
    let s = style_of("#c{contain-intrinsic-block-size:auto 9px}");
    assert_eq!(s.contain_intrinsic_height, ContainIntrinsicSize::Auto(9.0));
}

#[test]
fn not_inherited_and_inherit_is_honoured() {
    let (d, _, t) = tree();
    let s = parse_stylesheet(
        "#c{contain-intrinsic-size:10px 20px} #t{contain-intrinsic-width:inherit}",
        Origin::Author,
    );
    let st = compute_styles(&d, &[&s]);
    let t_style = st.get(t).unwrap();
    assert_eq!(
        t_style.contain_intrinsic_width,
        ContainIntrinsicSize::Length(10.0)
    );
    assert_eq!(t_style.contain_intrinsic_height, NONE);
    let s = parse_stylesheet(
        "#c{contain-intrinsic-size:10px} #t{contain-intrinsic-size:initial}",
        Origin::Author,
    );
    let st = compute_styles(&d, &[&s]);
    let t_style = st.get(t).unwrap();
    assert_eq!(t_style.contain_intrinsic_width, NONE);
    assert_eq!(t_style.contain_intrinsic_height, NONE);
}

#[test]
fn computed_values_serialize_longhands_and_shorthand() {
    let s = ComputedStyle::default();
    assert_eq!(get(&s, "contain-intrinsic-width"), "none");
    assert_eq!(get(&s, "contain-intrinsic-height"), "none");
    assert_eq!(get(&s, "contain-intrinsic-size"), "none");
    let s = style_of("#c{contain-intrinsic-size:12.5px 30px}");
    assert_eq!(get(&s, "contain-intrinsic-width"), "12.5px");
    assert_eq!(get(&s, "contain-intrinsic-height"), "30px");
    assert_eq!(get(&s, "contain-intrinsic-size"), "12.5px 30px");
    let s = style_of("#c{contain-intrinsic-size:auto 40px}");
    assert_eq!(get(&s, "contain-intrinsic-width"), "auto 40px");
    assert_eq!(get(&s, "contain-intrinsic-height"), "auto 40px");
    // A single value serializes once.
    assert_eq!(get(&s, "contain-intrinsic-size"), "auto 40px");
}

#[test]
fn var_substitution_parses_both_forms() {
    let s = style_of("#c{--w:auto 11px;contain-intrinsic-size:var(--w) 22px}");
    assert_eq!(s.contain_intrinsic_width, ContainIntrinsicSize::Auto(11.0));
    assert_eq!(
        s.contain_intrinsic_height,
        ContainIntrinsicSize::Length(22.0)
    );
}
