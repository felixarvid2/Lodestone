//! `box-decoration-break` (CSS Fragmentation 3 §6.1): parsing, the computed value (not
//! inherited) and `@supports`.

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
fn box_decoration_break_parses_both_values() {
    assert_eq!(
        p_style("box-decoration-break: slice").box_decoration_break,
        BoxDecorationBreak::Slice
    );
    assert_eq!(
        p_style("box-decoration-break: clone").box_decoration_break,
        BoxDecorationBreak::Clone
    );
    // The initial value.
    assert_eq!(
        p_style("color: red").box_decoration_break,
        BoxDecorationBreak::Slice
    );
    // Case-insensitive keyword.
    assert_eq!(
        p_style("box-decoration-break: CLONE").box_decoration_break,
        BoxDecorationBreak::Clone
    );
}

#[test]
fn box_decoration_break_rejects_other_values() {
    for decl in [
        "box-decoration-break: auto",
        "box-decoration-break: none",
        "box-decoration-break: slice clone",
        "box-decoration-break: 1px",
    ] {
        let (p, _, diagnostics) = compute(&format!("p {{ box-decoration-break: clone; {decl} }}"));
        assert_eq!(
            p.box_decoration_break,
            BoxDecorationBreak::Clone,
            "{decl} is invalid"
        );
        assert_eq!(diagnostics, 1, "{decl} reports one diagnostic");
    }
}

#[test]
fn box_decoration_break_parser_is_bounded() {
    // Long, nested and odd values are rejected without panicking, one diagnostic each.
    let cases = [
        format!("p {{ box-decoration-break: {} }}", "clone".repeat(1000)),
        "p { box-decoration-break: func(func(clone)) }".to_string(),
        format!("p {{ box-decoration-break: {} }}", "(".repeat(2000)),
        "p { box-decoration-break: url(#a) }".to_string(),
        // A NULL (replaced by U+FFFD by the tokenizer) is not a keyword.
        "p { box-decoration-break: \u{0} }".to_string(),
    ];
    for css in cases {
        let (p, _, diagnostics) = compute(&css);
        assert_eq!(p.box_decoration_break, BoxDecorationBreak::Slice);
        assert_eq!(diagnostics, 1, "{css:.60}");
    }
}

#[test]
fn box_decoration_break_is_not_inherited() {
    let (p, span, _) = compute("p { box-decoration-break: clone }");
    assert_eq!(p.box_decoration_break, BoxDecorationBreak::Clone);
    assert_eq!(span.box_decoration_break, BoxDecorationBreak::Slice);
    // `inherit` takes the parent's value.
    let (_, span, _) =
        compute("p { box-decoration-break: clone } span { box-decoration-break: inherit }");
    assert_eq!(span.box_decoration_break, BoxDecorationBreak::Clone);
    // `initial` does not.
    let (_, span, _) =
        compute("p { box-decoration-break: clone } span { box-decoration-break: initial }");
    assert_eq!(span.box_decoration_break, BoxDecorationBreak::Slice);
}

#[test]
fn var_substitutes_box_decoration_break() {
    let (p, _, diagnostics) = compute("p { --b: clone; box-decoration-break: var(--b) }");
    assert_eq!(p.box_decoration_break, BoxDecorationBreak::Clone);
    assert_eq!(diagnostics, 0);
    // An invalid substitution falls back to the initial value.
    let (p, _, _) = compute("p { --b: nope; box-decoration-break: var(--b, slice) }");
    assert_eq!(p.box_decoration_break, BoxDecorationBreak::Slice);
}

#[test]
fn supports_reports_box_decoration_break() {
    let width = |q: &str| {
        compute(&format!(
            "p {{ width: 1px }} @supports {q} {{ p {{ width: 2px }} }}"
        ))
        .0
        .width
    };
    assert_eq!(
        width("(box-decoration-break: clone)"),
        LengthPercentageAuto::Px(2.0)
    );
    assert_eq!(
        width("(box-decoration-break: slice)"),
        LengthPercentageAuto::Px(2.0)
    );
    // An unsupported value makes the condition false.
    assert_eq!(
        width("(box-decoration-break: auto)"),
        LengthPercentageAuto::Px(1.0)
    );
    assert_eq!(
        width("(box-decoration-break: nope)"),
        LengthPercentageAuto::Px(1.0)
    );
}
