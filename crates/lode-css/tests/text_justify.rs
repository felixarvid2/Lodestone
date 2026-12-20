//! `text-justify` (CSS Text 3 §6.4): parsing, the computed value (inherited, `distribute` as
//! the legacy alias of `inter-character`) and `@supports`.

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

fn serialized(decl: &str) -> String {
    let s = p_style(decl);
    computed_property_value(&s, "text-justify", None).unwrap()
}

#[test]
fn text_justify_parses_every_value_and_the_legacy_alias() {
    for (v, want) in [
        ("auto", TextJustify::Auto),
        ("none", TextJustify::None),
        ("inter-word", TextJustify::InterWord),
        ("inter-character", TextJustify::InterCharacter),
        // `distribute` is the legacy alias of `inter-character`.
        ("distribute", TextJustify::InterCharacter),
    ] {
        assert_eq!(
            p_style(&format!("text-justify: {v}")).text_justify,
            want,
            "{v}"
        );
        assert_eq!(
            p_style(&format!("text-justify: {}", v.to_uppercase())).text_justify,
            want,
            "uppercase {v}"
        );
    }
    // The initial value.
    assert_eq!(p_style("color: red").text_justify, TextJustify::Auto);
}

#[test]
fn text_justify_rejects_invalid_values() {
    for decl in [
        "text-justify: justify",
        "text-justify: inter-word inter-character",
        "text-justify: inter_word",
        "text-justify: 1",
        "text-justify: url(#a)",
        "text-justify: auto none",
        "text-justify: initial-value",
    ] {
        let (p, _, diagnostics) =
            compute(&format!("p {{ text-justify: inter-character; {decl} }}"));
        assert_eq!(
            p.text_justify,
            TextJustify::InterCharacter,
            "{decl} is invalid"
        );
        assert_eq!(diagnostics, 1, "{decl} reports one diagnostic");
    }
}

#[test]
fn text_justify_parser_is_bounded() {
    let cases = [
        format!("p {{ text-justify: {} }}", "inter-character ".repeat(2000)),
        format!("p {{ text-justify: {} }}", "(".repeat(4000)),
        "p { text-justify: func(func(auto)) }".to_string(),
        // A NULL (replaced by U+FFFD by the tokenizer) is not a keyword.
        "p { text-justify: \u{0} }".to_string(),
    ];
    for css in cases {
        let (p, _, diagnostics) = compute(&css);
        assert_eq!(p.text_justify, TextJustify::Auto, "{css:.60}");
        assert_eq!(diagnostics, 1, "{css:.60}");
    }
}

#[test]
fn text_justify_is_inherited_and_reset_by_the_wide_keywords_and_all() {
    let (p, span, _) = compute("p { text-justify: none }");
    assert_eq!(p.text_justify, TextJustify::None);
    assert_eq!(span.text_justify, TextJustify::None);
    let (_, span, _) = compute("p { text-justify: inter-word } span { text-justify: initial }");
    assert_eq!(span.text_justify, TextJustify::Auto);
    let (_, span, _) =
        compute("p { text-justify: inter-character } span { text-justify: inherit }");
    assert_eq!(span.text_justify, TextJustify::InterCharacter);
    let (_, span, _) = compute("p { text-justify: inter-character } span { text-justify: unset }");
    assert_eq!(span.text_justify, TextJustify::InterCharacter);
    let (_, span, _) = compute("p { text-justify: inter-character } span { all: initial }");
    assert_eq!(span.text_justify, TextJustify::Auto);
}

#[test]
fn text_justify_computes_and_serializes() {
    for (decl, want) in [
        ("text-justify: auto", "auto"),
        ("text-justify: none", "none"),
        ("text-justify: inter-word", "inter-word"),
        ("text-justify: inter-character", "inter-character"),
        // The legacy alias computes and serializes to `inter-character`.
        ("text-justify: distribute", "inter-character"),
    ] {
        assert_eq!(serialized(decl), want, "{decl}");
    }
    let s = ComputedStyle {
        text_justify: TextJustify::InterCharacter,
        ..ComputedStyle::default()
    };
    assert_eq!(
        computed_property_value(&s, "text-justify", None).unwrap(),
        "inter-character"
    );
}

#[test]
fn supports_reports_text_justify() {
    let width = |q: &str| {
        compute(&format!(
            "p {{ width: 1px }} @supports {q} {{ p {{ width: 2px }} }}"
        ))
        .0
        .width
    };
    for q in [
        "(text-justify: auto)",
        "(text-justify: none)",
        "(text-justify: inter-word)",
        "(text-justify: inter-character)",
        "(text-justify: distribute)",
    ] {
        assert_eq!(width(q), LengthPercentageAuto::Px(2.0), "{q} supported");
    }
    for q in [
        "(text-justify: justify)",
        "(text-justify: inter_word)",
        "(text-justify: auto none)",
        "(text-justify: bogus)",
    ] {
        assert_eq!(width(q), LengthPercentageAuto::Px(1.0), "{q} not supported");
    }
}

#[test]
fn var_substitutes_text_justify() {
    let (p, _, diagnostics) = compute("p { --j: inter-character; text-justify: var(--j) }");
    assert_eq!(p.text_justify, TextJustify::InterCharacter);
    assert_eq!(diagnostics, 0);
    // An invalid substitution is invalid at computed-value time: as `unset`, the initial
    // value of a root-level inherited property (or the inherited value when overridden).
    let (p, _, _) = compute("p { --j: bogus; text-justify: var(--j, none) }");
    assert_eq!(p.text_justify, TextJustify::Auto);
    let (_, span, _) =
        compute("p { text-justify: none } span { --j: bogus; text-justify: var(--j, inter-word) }");
    assert_eq!(span.text_justify, TextJustify::None);
}
