//! `image-orientation` (CSS Images 3 §5.2): parsing, the computed value (inherited), the CSS-wide
//! keywords and `@supports`. Only `<img>` reads it (see `lode_layout` and `lodestone::images`).

use lode_css::*;
use lode_dom::{Attribute, Document, NodeId};

fn el(doc: &mut Document, parent: NodeId, name: &str, attrs: &[(&str, &str)]) -> NodeId {
    let a = attrs.iter().map(|(k, v)| Attribute::new(*k, *v)).collect();
    let n = doc.create_element(name, a);
    doc.append_child(parent, n).unwrap();
    n
}

/// Computes `css` (author) for `html > body > p.x` (with a `span` inside) and returns the
/// styles of the `p` and the `span` and the sheet's diagnostics.
fn compute(css: &str) -> (ComputedStyle, ComputedStyle, usize) {
    let mut d = Document::new();
    let root = d.root();
    let html = el(&mut d, root, "html", &[]);
    let body = el(&mut d, html, "body", &[]);
    let p = el(&mut d, body, "p", &[("class", "x")]);
    let span = el(&mut d, p, "span", &[]);
    let sheet = parse_stylesheet(css, Origin::Author);
    let st = compute_styles(&d, &[&sheet]);
    (
        st.get(p).unwrap().clone(),
        st.get(span).unwrap().clone(),
        sheet.diagnostics().len(),
    )
}

fn p_style(decl: &str) -> ComputedStyle {
    compute(&format!("p {{ {decl} }}")).0
}

#[test]
fn parses_from_image_and_none() {
    // The initial value is `from-image`.
    assert_eq!(
        p_style("color: red").image_orientation,
        ImageOrientation::FromImage
    );
    assert_eq!(
        p_style("image-orientation: from-image").image_orientation,
        ImageOrientation::FromImage
    );
    assert_eq!(
        p_style("image-orientation: none").image_orientation,
        ImageOrientation::None
    );
    // Case-insensitive keywords.
    assert_eq!(
        p_style("image-orientation: FROM-IMAGE").image_orientation,
        ImageOrientation::FromImage
    );
    assert_eq!(
        p_style("image-orientation: None").image_orientation,
        ImageOrientation::None
    );
}

#[test]
fn rejects_other_values() {
    for decl in [
        "image-orientation: auto",
        "image-orientation: 90deg",
        "image-orientation: 0deg",
        "image-orientation: -90deg",
        "image-orientation: 0.25turn",
        "image-orientation: flip",
        "image-orientation: 90deg flip",
        "image-orientation: flip 90deg",
        "image-orientation: none flip",
        "image-orientation: from-image none",
        "image-orientation: 1px",
        "image-orientation: ",
    ] {
        let (p, _, diagnostics) = compute(&format!("p {{ image-orientation: none; {decl} }}"));
        assert_eq!(
            p.image_orientation,
            ImageOrientation::None,
            "{decl} is invalid"
        );
        assert_eq!(diagnostics, 1, "{decl} reports one diagnostic");
    }
}

#[test]
fn is_inherited() {
    // The child inherits the parent's value.
    let (p, span, _) = compute("p { image-orientation: none }");
    assert_eq!(p.image_orientation, ImageOrientation::None);
    assert_eq!(span.image_orientation, ImageOrientation::None);
    // The initial value is inherited too, and a child can set it back.
    let (_, span, _) =
        compute("p { image-orientation: none } span { image-orientation: from-image }");
    assert_eq!(span.image_orientation, ImageOrientation::FromImage);
    // CSS-wide keywords: `inherit`, `unset` and `revert` (no user or UA declaration) take the
    // parent's value, `initial` goes back to `from-image`.
    for (span_decl, expected) in [
        ("inherit", ImageOrientation::None),
        ("unset", ImageOrientation::None),
        ("revert", ImageOrientation::None),
        ("initial", ImageOrientation::FromImage),
    ] {
        let (_, span, _) = compute(&format!(
            "p {{ image-orientation: none }} span {{ image-orientation: {span_decl} }}"
        ));
        assert_eq!(span.image_orientation, expected, "{span_decl}");
    }
    // The parent's `initial` leaves the child at the initial value.
    let (_, span, _) = compute("p { image-orientation: initial }");
    assert_eq!(span.image_orientation, ImageOrientation::FromImage);
}

#[test]
fn supports_reports_the_property() {
    let width = |q: &str| {
        compute(&format!(
            "p {{ width: 1px }} @supports {q} {{ p {{ width: 2px }} }}"
        ))
        .0
        .width
    };
    for q in [
        "(image-orientation: from-image)",
        "(image-orientation: none)",
    ] {
        assert_eq!(width(q), LengthPercentageAuto::Px(2.0), "{q} is supported");
    }
    for q in [
        "(image-orientation: auto)",
        "(image-orientation: 90deg)",
        "(image-orientation: flip)",
        "(image-orientation: none none)",
    ] {
        assert_eq!(
            width(q),
            LengthPercentageAuto::Px(1.0),
            "{q} is not supported"
        );
    }
}
