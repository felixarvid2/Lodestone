//! `image-orientation: from-image | none` (CSS Images 3 §5.2): parsing, the computed value
//! (inherited), the CSS-wide keywords and `@supports`. `from-image` is the initial value and
//! `none` ignores the EXIF orientation; the deprecated `<angle> || flip` forms are invalid.
//! `lode-layout` uses the value for an `<img>` (see `crates/lode-layout/src/replaced.rs`).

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
fn from_image_is_the_initial_value_and_none_parses() {
    assert_eq!(
        p_style("color: red").image_orientation,
        ImageOrientation::FromImage
    );
    for (decl, expected) in [
        ("image-orientation: from-image", ImageOrientation::FromImage),
        ("image-orientation: none", ImageOrientation::None),
        // Keywords are ASCII case-insensitive.
        ("image-orientation: FROM-IMAGE", ImageOrientation::FromImage),
        ("image-orientation: None", ImageOrientation::None),
    ] {
        assert_eq!(p_style(decl).image_orientation, expected, "{decl}");
    }
}

#[test]
fn other_values_are_invalid() {
    // The deprecated `<angle> || flip` forms are invalid (they applied to content images
    // only), and so is any other value.
    for decl in [
        "image-orientation: 90deg",
        "image-orientation: -90deg",
        "image-orientation: 0.5turn",
        "image-orientation: flip",
        "image-orientation: from-image flip",
        "image-orientation: none flip",
        "image-orientation: 180deg flip",
        "image-orientation: auto",
        "image-orientation: smooth",
        "image-orientation: from-image none",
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
    // An invalid declaration in an otherwise valid rule keeps the other declarations.
    let (p, _, diagnostics) = compute("p { color: red; image-orientation: 90deg }");
    assert_eq!(p.color, Color::rgb(255, 0, 0));
    assert_eq!(p.image_orientation, ImageOrientation::FromImage);
    assert_eq!(diagnostics, 1);
    // A very long keyword is just an invalid keyword (no panic, no allocation per character).
    let long = format!("image-orientation: {}", "a".repeat(4096));
    let (p, _, diagnostics) = compute(&format!("p {{ image-orientation: none; {long} }}"));
    assert_eq!(p.image_orientation, ImageOrientation::None);
    assert_eq!(diagnostics, 1);
}

#[test]
fn the_value_is_inherited_and_reset_by_the_wide_keywords() {
    let (p, span, _) = compute("p { image-orientation: none }");
    assert_eq!(p.image_orientation, ImageOrientation::None);
    assert_eq!(span.image_orientation, ImageOrientation::None);
    // `inherit` takes the parent's value, `initial` goes back to `from-image`, and `unset` on
    // an inherited property inherits.
    let (_, span, _) = compute("p { image-orientation: none } span { image-orientation: inherit }");
    assert_eq!(span.image_orientation, ImageOrientation::None);
    let (_, span, _) = compute("p { image-orientation: none } span { image-orientation: initial }");
    assert_eq!(span.image_orientation, ImageOrientation::FromImage);
    let (_, span, _) = compute("p { image-orientation: none } span { image-orientation: unset }");
    assert_eq!(span.image_orientation, ImageOrientation::None);
    // A child that does not set it keeps the parent's `none`.
    let (_, span, _) = compute("p { image-orientation: none } span { color: red }");
    assert_eq!(span.image_orientation, ImageOrientation::None);
    // `all` resets it too (it is inherited, so `all: initial` is `from-image`).
    let (_, span, _) = compute("p { image-orientation: none } span { all: initial }");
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
    // An unsupported value or property makes the condition false.
    for q in [
        "(image-orientation: 90deg)",
        "(image-orientation: flip)",
        "(image-orientation: from-image flip)",
        "(image-orientation: auto)",
        "(image-orientation: nope)",
        "(image-entomology: none)",
    ] {
        assert_eq!(
            width(q),
            LengthPercentageAuto::Px(1.0),
            "{q} is not supported"
        );
    }
}
