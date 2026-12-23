//! `contain` (CSS Containment 2 §2): parsing, computed values, serialization and inheritance.

use lode_css::*;
use lode_dom::{Attribute, Document, NodeId};

fn el(doc: &mut Document, parent: NodeId, name: &str, attrs: &[(&str, &str)]) -> NodeId {
    let a = attrs.iter().map(|(k, v)| Attribute::new(*k, *v)).collect();
    let n = doc.create_element(name, a);
    doc.append_child(parent, n).unwrap();
    n
}

/// html > body > div#c > div#t.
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

fn text(css: &str) -> String {
    computed_property_value(&style_of(css), "contain", None).unwrap()
}

#[test]
fn contain_values_parse_compute_and_serialize() {
    assert_eq!(style_of("#c{}").contain, Containment::NONE);
    assert_eq!(text("#c{}"), "none");
    let cases: &[(&str, Containment, &str)] = &[
        ("none", Containment::NONE, "none"),
        ("strict", Containment::STRICT, "size layout style paint"),
        ("content", Containment::CONTENT, "layout style paint"),
        (
            "size",
            Containment {
                inline_size: true,
                block_size: true,
                ..Containment::NONE
            },
            "size",
        ),
        (
            "inline-size",
            Containment {
                inline_size: true,
                ..Containment::NONE
            },
            "inline-size",
        ),
        (
            "layout",
            Containment {
                layout: true,
                ..Containment::NONE
            },
            "layout",
        ),
        (
            "style",
            Containment {
                style: true,
                ..Containment::NONE
            },
            "style",
        ),
        (
            "paint",
            Containment {
                paint: true,
                ..Containment::NONE
            },
            "paint",
        ),
        (
            "paint layout",
            Containment {
                layout: true,
                paint: true,
                ..Containment::NONE
            },
            "layout paint",
        ),
        (
            "layout paint style",
            Containment {
                layout: true,
                style: true,
                paint: true,
                ..Containment::NONE
            },
            "layout style paint",
        ),
        (
            "size style",
            Containment {
                inline_size: true,
                block_size: true,
                style: true,
                ..Containment::NONE
            },
            "size style",
        ),
        (
            "paint inline-size layout style",
            Containment {
                inline_size: true,
                layout: true,
                style: true,
                paint: true,
                ..Containment::NONE
            },
            "inline-size layout style paint",
        ),
        (
            "INLINE-SIZE Layout",
            Containment {
                inline_size: true,
                layout: true,
                ..Containment::NONE
            },
            "inline-size layout",
        ),
    ];
    for &(value, flags, expected) in cases {
        let css = format!("#c{{contain:{value}}}");
        assert_eq!(style_of(&css).contain, flags, "{value}");
        assert_eq!(text(&css), expected, "{value}");
    }
}

#[test]
fn invalid_contain_values_drop_the_declaration() {
    for bad in [
        "size inline-size",
        "inline-size size",
        "layout layout",
        "style style",
        "paint paint",
        "size size layout",
        "none layout",
        "strict layout",
        "content layout",
        "none none",
        "block-size",
        "inline",
        "1px",
        "foo",
        "auto",
        "size, layout",
        "calc(1px)",
    ] {
        let css = format!("#c{{contain:layout;contain:{bad}}}");
        assert!(style_of(&css).contain.layout, "{bad}");
        assert!(!style_of(&css).contain.paint, "{bad}");
    }
}

#[test]
fn contain_is_not_inherited_and_takes_wide_keywords() {
    let (d, c, t) = tree();
    let s = parse_stylesheet("#c{contain:strict}", Origin::Author);
    let st = compute_styles(&d, &[&s]);
    assert_eq!(st.get(c).unwrap().contain, Containment::STRICT);
    assert_eq!(st.get(t).unwrap().contain, Containment::NONE);

    let (d, _, t) = tree();
    let s = parse_stylesheet("#c{contain:paint} #t{contain:inherit}", Origin::Author);
    let st = compute_styles(&d, &[&s]);
    assert!(st.get(t).unwrap().contain.paint);
    let (d, c, _) = tree();
    let s = parse_stylesheet("#c{contain:strict;contain:initial}", Origin::Author);
    assert_eq!(
        compute_styles(&d, &[&s]).get(c).unwrap().contain,
        Containment::NONE
    );
}

#[test]
fn containment_helpers_report_the_types() {
    let strict = style_of("#c{display:block;contain:strict}");
    assert!(strict.has_layout_containment());
    assert!(strict.has_paint_containment());
    assert!(strict.has_style_containment());
    assert_eq!(strict.has_size_containment(), (true, true));
    let content = style_of("#c{display:block;contain:content}");
    assert!(content.has_layout_containment());
    assert!(content.has_paint_containment());
    assert!(content.has_style_containment());
    assert_eq!(content.has_size_containment(), (false, false));
    let inline = style_of("#c{contain:inline-size}");
    assert!(!inline.has_layout_containment());
    assert!(!inline.has_paint_containment());
    assert!(!inline.has_style_containment());
    assert_eq!(inline.has_size_containment(), (true, false));
    let none = style_of("#c{display:block;contain:none}");
    assert!(!none.has_layout_containment());
    assert!(!none.has_paint_containment());
    assert!(!none.has_style_containment());
    assert_eq!(none.has_size_containment(), (false, false));
}
