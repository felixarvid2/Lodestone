//! `scroll-margin` and `scroll-padding` (CSS Scroll Snap 1 §3): grammar, shorthands, logical
//! names and computed values.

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

/// Computed style of the `div` and of its `span` child.
fn pair(parent_css: &str, child_css: &str) -> (ComputedStyle, ComputedStyle) {
    let (mut d, body) = page();
    let p = el(&mut d, body, "div", &[("style", parent_css)]);
    let c = el(&mut d, p, "span", &[("style", child_css)]);
    let st = styles(&d, "");
    (st.get(p).unwrap().clone(), st.get(c).unwrap().clone())
}

/// Number of invalid declarations in `css`.
fn errors(css: &str) -> usize {
    let s = parse_stylesheet(css, Origin::Author);
    s.diagnostics().len()
}

fn lp(px: f32) -> Option<LengthPercentage> {
    Some(LengthPercentage::Px(px))
}

#[test]
fn initial_values() {
    let s = one("");
    assert_eq!(s.scroll_margin, Edges::all(0.0));
    assert_eq!(s.scroll_padding, Edges::all(None));
}

#[test]
fn scroll_margin_shorthand_expands_to_four_sides() {
    let s = one("scroll-margin: 1px");
    assert_eq!(s.scroll_margin, Edges::all(1.0));
    let s = one("scroll-margin: 1px 2px");
    assert_eq!(
        s.scroll_margin,
        Edges {
            top: 1.0,
            right: 2.0,
            bottom: 1.0,
            left: 2.0,
        }
    );
    let s = one("scroll-margin: 1px 2px 3px");
    assert_eq!(
        s.scroll_margin,
        Edges {
            top: 1.0,
            right: 2.0,
            bottom: 3.0,
            left: 2.0,
        }
    );
    let s = one("scroll-margin: 1px 2px 3px 4px");
    assert_eq!(
        s.scroll_margin,
        Edges {
            top: 1.0,
            right: 2.0,
            bottom: 3.0,
            left: 4.0,
        }
    );
    let s = one("scroll-margin: 2em");
    assert_eq!(s.scroll_margin, Edges::all(32.0));
}

#[test]
fn scroll_margin_longhands_and_negative_values() {
    let s = one("scroll-margin-left: -5px; scroll-margin-bottom: 3px");
    assert_eq!(
        s.scroll_margin,
        Edges {
            top: 0.0,
            right: 0.0,
            bottom: 3.0,
            left: -5.0,
        }
    );
    // A `calc()` is evaluated, negative results included.
    let s = one("scroll-margin-top: calc(2px - 5px)");
    assert_eq!(s.scroll_margin.top, -3.0);
}

#[test]
fn scroll_margin_rejects_percentages_and_keywords() {
    for bad in ["5%", "auto", "1", "1px 2px 3px 4px 5px", "red"] {
        assert_eq!(
            errors(&format!("div {{ scroll-margin: {bad} }}")),
            1,
            "{bad}"
        );
        let s = one(&format!("scroll-margin: 4px; scroll-margin: {bad}"));
        assert_eq!(s.scroll_margin, Edges::all(4.0), "{bad}");
    }
    // A percentage inside `calc()` is invalid too.
    assert_eq!(errors("div { scroll-margin: calc(1px + 5%) }"), 1);
}

#[test]
fn scroll_padding_shorthand_and_auto() {
    let s = one("scroll-padding: 1px 2% 3px auto");
    assert_eq!(
        s.scroll_padding,
        Edges {
            top: lp(1.0),
            right: Some(LengthPercentage::Percent(2.0)),
            bottom: lp(3.0),
            left: None,
        }
    );
    let s = one("scroll-padding: auto");
    assert_eq!(s.scroll_padding, Edges::all(None));
    let s = one("scroll-padding-left: 7px");
    assert_eq!(s.scroll_padding.left, lp(7.0));
    assert_eq!(s.scroll_padding.right, None);
}

#[test]
fn scroll_padding_is_non_negative() {
    for bad in ["-1px", "-5%", "1px 2px 3px 4px 5px", "red"] {
        assert_eq!(
            errors(&format!("div {{ scroll-padding: {bad} }}")),
            1,
            "{bad}"
        );
        let s = one(&format!("scroll-padding: 4px; scroll-padding: {bad}"));
        assert_eq!(s.scroll_padding, Edges::all(lp(4.0)), "{bad}");
    }
    // A negative `calc()` result is clamped to zero.
    let s = one("scroll-padding-top: calc(1px - 5px)");
    assert_eq!(s.scroll_padding.top, lp(0.0));
}

#[test]
fn logical_names_follow_direction() {
    let s = one("scroll-margin-inline: 1px 2px; scroll-margin-block-start: 3px");
    assert_eq!(
        s.scroll_margin,
        Edges {
            top: 3.0,
            right: 2.0,
            bottom: 0.0,
            left: 1.0,
        }
    );
    let s = one("direction: rtl; scroll-margin-inline: 1px 2px");
    assert_eq!(
        s.scroll_margin,
        Edges {
            top: 0.0,
            right: 1.0,
            bottom: 0.0,
            left: 2.0,
        }
    );
    let s = one("scroll-padding-block: 1px 5%; scroll-padding-inline-end: 3px");
    assert_eq!(
        s.scroll_padding,
        Edges {
            top: lp(1.0),
            right: lp(3.0),
            bottom: Some(LengthPercentage::Percent(5.0)),
            left: None,
        }
    );
    // The block axis is vertical whatever `direction` says.
    let s = one("direction: rtl; scroll-margin-block-end: 8px");
    assert_eq!(s.scroll_margin.bottom, 8.0);
}

#[test]
fn logical_and_physical_in_declaration_order() {
    let s = one("scroll-padding-inline-start: 1px; scroll-padding-left: 2px");
    assert_eq!(s.scroll_padding.left, lp(2.0));
    assert_eq!(s.scroll_padding.right, None);
    let s = one("scroll-padding-left: 2px; scroll-padding-inline-start: 1px");
    assert_eq!(s.scroll_padding.left, lp(1.0));
    // `rtl` keeps them apart.
    let s = one("direction: rtl; scroll-margin-left: 2px; scroll-margin-inline-start: 1px");
    assert_eq!(s.scroll_margin.right, 1.0);
    assert_eq!(s.scroll_margin.left, 2.0);
}

#[test]
fn the_shorthands_are_physical_only() {
    // A one-to-four-value shorthand would not fit the per-axis logical form.
    assert_eq!(errors("div { scroll-margin-inline: 1px 2px 3px }"), 1);
    assert_eq!(errors("div { scroll-padding-block: 1px 2px 3px }"), 1);
    assert_eq!(errors("div { scroll-margin-block-start: 1px 2px }"), 1);
}

#[test]
fn properties_are_not_inherited() {
    let (p, c) = pair("scroll-margin: 5px; scroll-padding: 6px", "");
    assert_eq!(p.scroll_margin, Edges::all(5.0));
    assert_eq!(p.scroll_padding, Edges::all(lp(6.0)));
    assert_eq!(c.scroll_margin, Edges::all(0.0));
    assert_eq!(c.scroll_padding, Edges::all(None));
    // `inherit` still takes the parent's value explicitly.
    let (_, c) = pair(
        "scroll-margin: 5px; scroll-padding: 6px",
        "scroll-margin: inherit; scroll-padding: inherit",
    );
    assert_eq!(c.scroll_margin, Edges::all(5.0));
    assert_eq!(c.scroll_padding, Edges::all(lp(6.0)));
}

#[test]
fn css_wide_keywords_reset_all_four_sides() {
    let s = one("scroll-margin: 1px 2px 3px 4px; scroll-margin: initial");
    assert_eq!(s.scroll_margin, Edges::all(0.0));
    let s = one("scroll-padding: 1px 2px 3px 4px; scroll-padding: unset");
    assert_eq!(s.scroll_padding, Edges::all(None));
}

#[test]
fn var_substitution_works_in_the_logical_forms() {
    let s = one("--a: 9px; scroll-padding-inline-end: var(--a)");
    assert_eq!(s.scroll_padding.right, lp(9.0));
    // A `var()` that expands to two values inside the per-side form stays invalid.
    let s = one("--a: 9px 8px; scroll-margin-block-start: var(--a)");
    assert_eq!(s.scroll_margin.top, 0.0);
}
