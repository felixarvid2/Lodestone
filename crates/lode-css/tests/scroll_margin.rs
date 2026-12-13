//! `scroll-margin` and `scroll-padding` (CSS Scroll Snap 1 §3): grammar, computed values, the
//! logical forms, non-inheritance and `@supports`.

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

/// Computed style of a `div` with the given `style` attribute.
fn one(css: &str) -> ComputedStyle {
    let (mut d, body) = page();
    let n = el(&mut d, body, "div", &[("style", css)]);
    styles(&d, "").get(n).unwrap().clone()
}

fn p_style(decl: &str) -> ComputedStyle {
    let (mut d, body) = page();
    let n = el(&mut d, body, "div", &[]);
    styles(&d, &format!("div {{ {decl} }}"))
        .get(n)
        .unwrap()
        .clone()
}

/// Computes `css` for `html > body > div` (with a `span` inside) and returns the styles of the
/// `div` and the `span` and the sheet's diagnostics.
fn compute(css: &str) -> (ComputedStyle, ComputedStyle, usize) {
    let (mut d, body) = page();
    let p = el(&mut d, body, "div", &[]);
    let span = el(&mut d, p, "span", &[]);
    let sheet = parse_stylesheet(css, Origin::Author);
    let st = compute_styles(&d, &[user_agent_stylesheet(), &sheet]);
    (
        st.get(p).unwrap().clone(),
        st.get(span).unwrap().clone(),
        sheet.diagnostics().len(),
    )
}

fn margins(s: &ComputedStyle) -> [f32; 4] {
    [
        s.scroll_margin.top,
        s.scroll_margin.right,
        s.scroll_margin.bottom,
        s.scroll_margin.left,
    ]
}

fn paddings(s: &ComputedStyle) -> [LengthPercentageAuto; 4] {
    [
        s.scroll_padding.top.clone(),
        s.scroll_padding.right.clone(),
        s.scroll_padding.bottom.clone(),
        s.scroll_padding.left.clone(),
    ]
}

const AUTO: LengthPercentageAuto = LengthPercentageAuto::Auto;

#[test]
fn initial_values() {
    let s = one("");
    assert_eq!(margins(&s), [0.0; 4]);
    assert_eq!(paddings(&s), [AUTO; 4]);
    // Only one side is touched by a longhand.
    let s = one("scroll-margin-left: 3px; scroll-padding-right: 4px");
    assert_eq!(margins(&s), [0.0, 0.0, 0.0, 3.0]);
    assert_eq!(
        paddings(&s),
        [AUTO, LengthPercentageAuto::Px(4.0), AUTO, AUTO]
    );
}

#[test]
fn shorthand_expands_to_the_four_sides() {
    assert_eq!(margins(&p_style("scroll-margin: 1px")), [1.0; 4]);
    assert_eq!(
        margins(&p_style("scroll-margin: 1px 2px")),
        [1.0, 2.0, 1.0, 2.0]
    );
    assert_eq!(
        margins(&p_style("scroll-margin: 1px 2px 3px")),
        [1.0, 2.0, 3.0, 2.0]
    );
    assert_eq!(
        margins(&p_style("scroll-margin: 1px 2px 3px 4px")),
        [1.0, 2.0, 3.0, 4.0]
    );
    assert_eq!(
        paddings(&p_style("scroll-padding: 1px")),
        [const { LengthPercentageAuto::Px(1.0) }; 4]
    );
    assert_eq!(
        paddings(&p_style("scroll-padding: 1px 10%")),
        [
            LengthPercentageAuto::Px(1.0),
            LengthPercentageAuto::Percent(10.0),
            LengthPercentageAuto::Px(1.0),
            LengthPercentageAuto::Percent(10.0),
        ]
    );
    assert_eq!(
        paddings(&p_style("scroll-padding: 1px 2px 3px 4px")),
        [
            LengthPercentageAuto::Px(1.0),
            LengthPercentageAuto::Px(2.0),
            LengthPercentageAuto::Px(3.0),
            LengthPercentageAuto::Px(4.0),
        ]
    );
}

#[test]
fn longhands_and_declaration_order() {
    // A later shorthand overrides an earlier longhand and vice versa.
    let s = p_style("scroll-margin-left: 9px; scroll-margin: 1px 2px");
    assert_eq!(s.scroll_margin.left, 2.0);
    let s = p_style("scroll-margin: 1px 2px; scroll-margin-left: 9px");
    assert_eq!(s.scroll_margin.left, 9.0);
    let s = p_style("scroll-padding-bottom: 9px; scroll-padding: 1px");
    assert_eq!(s.scroll_padding.bottom, LengthPercentageAuto::Px(1.0));
    let s = p_style("scroll-padding: 1px; scroll-padding-bottom: 9px");
    assert_eq!(s.scroll_padding.bottom, LengthPercentageAuto::Px(9.0));
}

#[test]
fn negative_scroll_margin_is_allowed() {
    let s = p_style("scroll-margin: -4px");
    assert_eq!(margins(&s), [-4.0; 4]);
    let s = p_style("scroll-margin: -1px 0 2px");
    assert_eq!(margins(&s), [-1.0, 0.0, 2.0, 0.0]);
    // Values are clamped to +-1e7 px, keeping the sign.
    let s = p_style("scroll-margin: 1e30px");
    assert_eq!(margins(&s), [1.0e7; 4]);
    let s = p_style("scroll-margin: -1e30px");
    assert_eq!(margins(&s), [-1.0e7; 4]);
}

#[test]
fn scroll_padding_is_not_negative() {
    for bad in ["-1px", "-10%", "0 -1px"] {
        let (p, _, diagnostics) = compute(&format!("div {{ scroll-padding: 1px; {bad} }}"));
        assert_eq!(
            p.scroll_padding.top,
            LengthPercentageAuto::Px(1.0),
            "scroll-padding: {bad} is invalid"
        );
        assert_eq!(
            diagnostics, 1,
            "scroll-padding: {bad} reports one diagnostic"
        );
    }
    // A calc() without percentages is resolved here, and a negative result becomes 0.
    let s = p_style("scroll-padding: calc(1px - 3px)");
    assert_eq!(s.scroll_padding.top, LengthPercentageAuto::Px(0.0));
    // `auto` and `0` are accepted and distinct.
    assert_eq!(
        paddings(&p_style("scroll-padding: 0")),
        [const { LengthPercentageAuto::Px(0.0) }; 4]
    );
    assert_eq!(p_style("scroll-padding: auto").scroll_padding.top, AUTO);
}

#[test]
fn invalid_values_are_dropped() {
    for bad in [
        "scroll-margin: 5%",
        "scroll-margin: auto",
        "scroll-margin: none",
        "scroll-margin: 1px 2px 3px 4px 5px",
        "scroll-margin: calc(1px + 2%)",
        "scroll-margin-top: 1px 2px",
        "scroll-margin: -1",
        "scroll-margin: thin",
    ] {
        let (p, _, diagnostics) = compute(&format!("div {{ scroll-margin: 7px; {bad} }}"));
        assert_eq!(margins(&p), [7.0; 4], "{bad} is invalid");
        assert_eq!(diagnostics, 1, "{bad} reports one diagnostic");
    }
    for bad in [
        "scroll-padding: none",
        "scroll-padding: -1px",
        "scroll-padding-top: 1px 2px",
    ] {
        let (p, _, _) = compute(&format!("div {{ scroll-padding: 7px; {bad} }}"));
        assert_eq!(
            paddings(&p),
            [const { LengthPercentageAuto::Px(7.0) }; 4],
            "{bad} is invalid"
        );
    }
}

#[test]
fn calc_is_resolved() {
    assert_eq!(
        margins(&p_style("scroll-margin: calc(1px + 2px)")),
        [3.0; 4]
    );
    // `em` resolves against the element's own font size (16 px by default).
    assert_eq!(
        margins(&p_style("scroll-margin: calc(1px + 1em)")),
        [17.0; 4]
    );
    let s = p_style("scroll-padding: calc(1px + 2px)");
    assert_eq!(s.scroll_padding.top, LengthPercentageAuto::Px(3.0));
    // A percentage in the calc() is kept for layout (resolved against the scrollport).
    let s = p_style("scroll-padding: calc(1px + 2%)");
    let LengthPercentageAuto::Calc(c) = s.scroll_padding.top else {
        panic!("expected a deferred calc, got {:?}", s.scroll_padding.top);
    };
    assert_eq!(c.resolve(100.0), 3.0);
}

#[test]
fn logical_forms_follow_direction() {
    // `ltr`: the inline start is the left.
    let s = one("scroll-margin-inline-start: 5px");
    assert_eq!(margins(&s), [0.0, 0.0, 0.0, 5.0]);
    let s = one("scroll-margin-block-end: 3px");
    assert_eq!(margins(&s), [0.0, 0.0, 3.0, 0.0]);
    // `rtl`: the inline start is the right.
    let s = one("direction: rtl; scroll-margin-inline-start: 5px");
    assert_eq!(margins(&s), [0.0, 5.0, 0.0, 0.0]);
    // A two-value logical shorthand is start, end.
    let s = one("scroll-padding-inline: 1px 2px");
    assert_eq!(
        paddings(&s),
        [
            AUTO,
            LengthPercentageAuto::Px(2.0),
            AUTO,
            LengthPercentageAuto::Px(1.0)
        ]
    );
    let s = one("direction: rtl; scroll-padding-inline: 1px 2px");
    assert_eq!(
        paddings(&s),
        [
            AUTO,
            LengthPercentageAuto::Px(1.0),
            AUTO,
            LengthPercentageAuto::Px(2.0)
        ]
    );
    // It is not a logical form: the bare shorthands stay physical under `rtl`.
    let s = one("direction: rtl; scroll-margin: 1px 2px 3px 4px");
    assert_eq!(margins(&s), [1.0, 2.0, 3.0, 4.0]);
}

#[test]
fn not_inherited() {
    let (_, span, _) = compute("div { scroll-margin: 6px; scroll-padding: 6px }");
    assert_eq!(margins(&span), [0.0; 4]);
    assert_eq!(paddings(&span), [AUTO; 4]);
    // `inherit` takes the parent's computed value.
    let (_, span, _) = compute(
        "div { scroll-margin: 6px; scroll-padding: 6px } \
         span { scroll-margin: inherit; scroll-padding: inherit }",
    );
    assert_eq!(margins(&span), [6.0; 4]);
    assert_eq!(
        paddings(&span),
        [const { LengthPercentageAuto::Px(6.0) }; 4]
    );
}

#[test]
fn css_wide_keywords() {
    let s = p_style("scroll-margin: 4px; scroll-margin: initial");
    assert_eq!(margins(&s), [0.0; 4]);
    let s = p_style("scroll-padding: 4px; scroll-padding: unset");
    assert_eq!(paddings(&s), [AUTO; 4]);
    let (_, span, _) = compute(
        "div { scroll-margin: 4px; scroll-margin: unset; scroll-padding: 4px; scroll-padding: unset }",
    );
    assert_eq!(margins(&span), [0.0; 4]);
    assert_eq!(paddings(&span), [AUTO; 4]);
}

#[test]
fn var_substitution() {
    let s = p_style("--m: 4px; scroll-margin: var(--m) 2px");
    assert_eq!(margins(&s), [4.0, 2.0, 4.0, 2.0]);
    let s = p_style("scroll-padding: var(--p, auto)");
    assert_eq!(paddings(&s), [AUTO; 4]);
    let s = p_style("--p: 5%; scroll-padding-inline-start: var(--p)");
    assert_eq!(s.scroll_padding.left, LengthPercentageAuto::Percent(5.0));
    // An invalid substitution makes the declaration invalid at computed-value time.
    let s = p_style("scroll-margin: 3px; --m: 5%; scroll-margin: var(--m)");
    assert_eq!(margins(&s), [0.0; 4]);
}

#[test]
fn supports_reports_the_supported_forms() {
    let width = |q: &str| {
        compute(&format!(
            "div {{ width: 1px }} @supports {q} {{ div {{ width: 2px }} }}"
        ))
        .0
        .width
    };
    assert_eq!(
        width("(scroll-margin: 1px 2px)"),
        LengthPercentageAuto::Px(2.0)
    );
    assert_eq!(
        width("(scroll-margin-top: -1px)"),
        LengthPercentageAuto::Px(2.0)
    );
    assert_eq!(
        width("(scroll-padding-inline: auto 10%)"),
        LengthPercentageAuto::Px(2.0)
    );
    assert_eq!(
        width("(scroll-padding: 1px)"),
        LengthPercentageAuto::Px(2.0)
    );
    // An unsupported value makes the condition false.
    assert_eq!(width("(scroll-margin: 10%)"), LengthPercentageAuto::Px(1.0));
    assert_eq!(
        width("(scroll-padding: -1px)"),
        LengthPercentageAuto::Px(1.0)
    );
    assert_eq!(
        width("(scroll-margin: nope)"),
        LengthPercentageAuto::Px(1.0)
    );
}
