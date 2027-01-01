//! Multi-column and fragmentation properties (CSS Multicol 1, CSS Fragmentation 3):
//! `column-count`, `column-width`, `columns`, `column-rule*`, `column-fill`, `column-span`,
//! `break-before` / `break-after` / `break-inside` (and the legacy `page-break-*` aliases):
//! parsing, invalid values, the shorthands and the cascade.

use lode_css::*;
use lode_dom::{Attribute, Document, NodeId};

fn el(doc: &mut Document, parent: NodeId, name: &str, attrs: &[(&str, &str)]) -> NodeId {
    let a = attrs.iter().map(|(k, v)| Attribute::new(*k, *v)).collect();
    let n = doc.create_element(name, a);
    doc.append_child(parent, n).unwrap();
    n
}

fn one(css_decl: &str) -> ComputedStyle {
    let mut d = Document::new();
    let root = d.root();
    let html = el(&mut d, root, "html", &[]);
    let body = el(&mut d, html, "body", &[]);
    let n = el(&mut d, body, "div", &[("style", css_decl)]);
    compute_styles(&d, &[]).get(n).unwrap().clone()
}

#[test]
fn initial_values() {
    let s = one("color: #0a0");
    assert_eq!(s.column_count, None);
    assert_eq!(s.column_width, None);
    assert!(!s.is_multicol());
    assert_eq!(s.column_fill, ColumnFill::Balance);
    assert_eq!(s.column_rule_style, GapList::single(BorderStyle::None));
    // CSS Gaps 1 supersedes the multicol definition: the width is independent of the style.
    assert_eq!(s.column_rule_width, GapList::single(3.0));
}

#[test]
fn column_count_accepts_positive_integers_and_clamps() {
    assert_eq!(one("column-count: 3").column_count, Some(3));
    assert_eq!(one("column-count: auto").column_count, None);
    assert_eq!(
        one("column-count: 99999999").column_count,
        Some(MAX_COLUMN_COUNT)
    );
    assert!(one("column-count: 2").is_multicol());
    for bad in ["0", "-2", "2.5", "1px", "none", "3 4", "10%", ""] {
        assert_eq!(
            one(&format!("column-count: 4; column-count: {bad}")).column_count,
            Some(4),
            "column-count: {bad} must be invalid"
        );
    }
}

#[test]
fn column_width_accepts_positive_lengths() {
    assert_eq!(one("column-width: 120px").column_width, Some(120.0));
    assert_eq!(
        one("column-width: 10em; font-size: 10px").column_width,
        Some(100.0)
    );
    assert_eq!(one("column-width: auto").column_width, None);
    assert!(one("column-width: 5px").is_multicol());
    for bad in ["0", "0px", "-5px", "10%", "3", "wide", "10px 20px"] {
        assert_eq!(
            one(&format!("column-width: 40px; column-width: {bad}")).column_width,
            Some(40.0),
            "column-width: {bad} must be invalid"
        );
    }
}

#[test]
fn columns_shorthand() {
    let s = one("columns: 3");
    assert_eq!((s.column_count, s.column_width), (Some(3), None));
    let s = one("columns: 10em; font-size: 10px");
    assert_eq!((s.column_count, s.column_width), (None, Some(100.0)));
    let s = one("columns: 100px 4");
    assert_eq!((s.column_count, s.column_width), (Some(4), Some(100.0)));
    let s = one("columns: 4 100px");
    assert_eq!((s.column_count, s.column_width), (Some(4), Some(100.0)));
    let s = one("columns: auto");
    assert_eq!((s.column_count, s.column_width), (None, None));
    let s = one("columns: auto 3");
    assert_eq!((s.column_count, s.column_width), (Some(3), None));
    let s = one("columns: 50px auto");
    assert_eq!((s.column_count, s.column_width), (None, Some(50.0)));
    // The shorthand resets what it omits.
    let s = one("column-count: 5; column-width: 9px; columns: 7");
    assert_eq!((s.column_count, s.column_width), (Some(7), None));
}

#[test]
fn columns_shorthand_rejects_invalid_values() {
    for bad in [
        "",
        "3 4",
        "10px 20px",
        "0",
        "3 0",
        "-1",
        "1.5",
        "10%",
        "auto auto auto",
        "3 4 5",
        "red",
        "3, 4",
    ] {
        let s = one(&format!("columns: 6; columns: {bad}"));
        assert_eq!(s.column_count, Some(6), "columns: {bad} must be invalid");
    }
}

#[test]
fn column_rule_longhands_and_shorthand() {
    let s = one("column-rule: 2px dashed red");
    assert_eq!(s.column_rule_width, GapList::single(2.0));
    assert_eq!(s.column_rule_style, GapList::single(BorderStyle::Dashed));
    assert_eq!(s.column_rule_color, GapList::single(Color::rgb(255, 0, 0)));
    // Any order; width defaults to medium; colour to currentcolor.
    let s = one("color: #00f; column-rule: solid");
    assert_eq!(s.column_rule_width, GapList::single(3.0));
    assert_eq!(s.column_rule_color, GapList::single(s.color));
    let s = one("column-rule: green 5px double");
    assert_eq!(s.column_rule_style, GapList::single(BorderStyle::Double));
    assert_eq!(s.column_rule_width, GapList::single(5.0));
    // CSS Gaps 1: the width is computed independently of the style.
    assert_eq!(
        one("column-rule: 4px none").column_rule_width,
        GapList::single(4.0)
    );
    assert_eq!(
        one("column-rule: 4px hidden").column_rule_width,
        GapList::single(4.0)
    );
    assert_eq!(
        one("column-rule-width: thick; column-rule-style: solid").column_rule_width,
        GapList::single(5.0)
    );
    // The shorthand resets all three.
    let s = one("column-rule-style: solid; column-rule-width: 9px; column-rule: 1px");
    assert_eq!(s.column_rule_style, GapList::single(BorderStyle::None));
    // Invalid values are dropped.
    assert_eq!(
        one("column-rule-style: solid; column-rule-style: wavy").column_rule_style,
        GapList::single(BorderStyle::Solid)
    );
    assert_eq!(
        one("column-rule-style: solid; column-rule-width: 2px; column-rule-width: -1px")
            .column_rule_width,
        GapList::single(2.0)
    );
    assert_eq!(
        one("column-rule-style: solid; column-rule: 1px solid red blue").column_rule_style,
        GapList::single(BorderStyle::Solid)
    );
    assert_eq!(
        one("column-rule-style: solid; column-rule: auto").column_rule_style,
        GapList::single(BorderStyle::Solid),
        "column-rule-style has no `auto`"
    );
}

#[test]
fn column_fill_values() {
    assert_eq!(one("column-fill: auto").column_fill, ColumnFill::Auto);
    assert_eq!(one("column-fill: balance").column_fill, ColumnFill::Balance);
    for bad in ["balance-all", "none", "1"] {
        assert_eq!(
            one(&format!("column-fill: auto; column-fill: {bad}")).column_fill,
            ColumnFill::Auto,
            "column-fill: {bad} must be invalid"
        );
    }
}

#[test]
fn column_properties_are_not_inherited_unless_asked() {
    let mut d = Document::new();
    let root = d.root();
    let html = el(&mut d, root, "html", &[]);
    let body = el(&mut d, html, "body", &[]);
    let outer = el(
        &mut d,
        body,
        "div",
        &[(
            "style",
            "columns: 3 50px; column-rule: 2px solid red; column-fill: auto",
        )],
    );
    let plain = el(&mut d, outer, "p", &[]);
    let inheriting = el(
        &mut d,
        outer,
        "p",
        &[(
            "style",
            "column-count: inherit; column-fill: inherit; column-rule-width: inherit; column-rule-style: inherit",
        )],
    );
    let styles = compute_styles(&d, &[]);
    let p = styles.get(plain).unwrap();
    assert_eq!(p.column_count, None);
    assert_eq!(p.column_fill, ColumnFill::Balance);
    let i = styles.get(inheriting).unwrap();
    assert_eq!(i.column_count, Some(3));
    assert_eq!(i.column_fill, ColumnFill::Auto);
    assert_eq!(i.column_rule_width, GapList::single(2.0));
}

#[test]
fn var_in_columns_shorthand() {
    let s = one("--n: 4; columns: var(--n) 80px");
    assert_eq!((s.column_count, s.column_width), (Some(4), Some(80.0)));
}

#[test]
fn orphans_and_widows_parse_inherit_and_serialize() {
    let s = one("color: #0a0");
    assert_eq!((s.orphans, s.widows), (2, 2));
    let s = one("column-span: all; break-inside: avoid; orphans: 3; widows: 4; columns: 2");
    assert_eq!(s.column_count, Some(2));
    assert_eq!(s.column_span, ColumnSpan::All);
    assert_eq!(s.break_inside, BreakInside::Avoid);
    assert_eq!((s.orphans, s.widows), (3, 4));
    assert_eq!(
        computed_property_value(&s, "orphans", None).as_deref(),
        Some("3")
    );
    assert_eq!(
        computed_property_value(&s, "widows", None).as_deref(),
        Some("4")
    );
    assert_eq!(one("orphans: 99999999").orphans, MAX_ORPHANS_WIDOWS);
    assert_eq!(one("widows: 99999999").widows, MAX_ORPHANS_WIDOWS);
    for bad in ["0", "-1", "2.5", "1px", "auto", "none", "3 4", ""] {
        let s = one(&format!(
            "orphans: 5; widows: 6; orphans: {bad}; widows: {bad}"
        ));
        assert_eq!((s.orphans, s.widows), (5, 6), "{bad} must be invalid");
    }
    assert_eq!(one("orphans: calc(2 + 1)").orphans, 3);
    // Inherited, with `inherit` / `initial` working as usual.
    let mut d = Document::new();
    let root = d.root();
    let html = el(&mut d, root, "html", &[]);
    let body = el(&mut d, html, "body", &[]);
    let parent = el(&mut d, body, "div", &[("style", "orphans: 4; widows: 5")]);
    let child = el(&mut d, parent, "span", &[]);
    let reset = el(
        &mut d,
        parent,
        "span",
        &[("style", "orphans: initial; widows: inherit")],
    );
    let styles = compute_styles(&d, &[]);
    assert_eq!(
        (
            styles.get(child).unwrap().orphans,
            styles.get(child).unwrap().widows
        ),
        (4, 5)
    );
    assert_eq!(
        (
            styles.get(reset).unwrap().orphans,
            styles.get(reset).unwrap().widows
        ),
        (2, 5)
    );
}

#[test]
fn column_span_parses_none_and_all() {
    assert_eq!(one("color: red").column_span, ColumnSpan::None);
    assert_eq!(one("column-span: all").column_span, ColumnSpan::All);
    assert_eq!(one("column-span: ALL").column_span, ColumnSpan::All);
    assert_eq!(
        one("column-span: all; column-span: none").column_span,
        ColumnSpan::None
    );
    for bad in [
        "column-span: 2",
        "column-span: auto",
        "column-span: all none",
        "column-span:",
    ] {
        assert_eq!(
            one(&format!("column-span: all; {bad}")).column_span,
            ColumnSpan::All,
            "{bad}"
        );
    }
}

#[test]
fn column_span_is_not_inherited_but_inherit_works() {
    let mut d = Document::new();
    let root = d.root();
    let html = el(&mut d, root, "html", &[]);
    let body = el(&mut d, html, "body", &[]);
    let p = el(&mut d, body, "div", &[("style", "column-span: all")]);
    let c = el(&mut d, p, "div", &[]);
    let i = el(&mut d, p, "div", &[("style", "column-span: inherit")]);
    let styles = compute_styles(&d, &[]);
    assert_eq!(styles.get(c).unwrap().column_span, ColumnSpan::None);
    assert_eq!(styles.get(i).unwrap().column_span, ColumnSpan::All);
}

#[test]
fn break_between_values_parse_compute_and_serialize() {
    let auto = one("color: red");
    assert_eq!(auto.break_before, BreakBetween::Auto);
    assert_eq!(auto.break_after, BreakBetween::Auto);
    assert_eq!(auto.break_inside, BreakInside::Auto);
    for (css, want) in [
        ("auto", BreakBetween::Auto),
        ("avoid", BreakBetween::Avoid),
        ("always", BreakBetween::Always),
        ("all", BreakBetween::All),
        ("avoid-page", BreakBetween::AvoidPage),
        ("page", BreakBetween::Page),
        ("left", BreakBetween::Left),
        ("right", BreakBetween::Right),
        ("recto", BreakBetween::Recto),
        ("verso", BreakBetween::Verso),
        ("avoid-column", BreakBetween::AvoidColumn),
        ("column", BreakBetween::Column),
        ("avoid-region", BreakBetween::AvoidRegion),
        ("region", BreakBetween::Region),
    ] {
        let s = one(&format!("break-before: {css}; break-after: {css}"));
        assert_eq!(s.break_before, want, "break-before: {css}");
        assert_eq!(s.break_after, want, "break-after: {css}");
        let upper = css.to_ascii_uppercase();
        let s = one(&format!("break-before: {upper}; break-after: {upper}"));
        assert_eq!(s.break_before, want, "break-before: {upper}");
        assert_eq!(s.break_after, want, "break-after: {upper}");
        let name = match want {
            BreakBetween::Auto => "auto",
            BreakBetween::Avoid => "avoid",
            BreakBetween::Always => "always",
            BreakBetween::All => "all",
            BreakBetween::AvoidPage => "avoid-page",
            BreakBetween::Page => "page",
            BreakBetween::Left => "left",
            BreakBetween::Right => "right",
            BreakBetween::Recto => "recto",
            BreakBetween::Verso => "verso",
            BreakBetween::AvoidColumn => "avoid-column",
            BreakBetween::Column => "column",
            BreakBetween::AvoidRegion => "avoid-region",
            BreakBetween::Region => "region",
        };
        assert_eq!(
            computed_property_value(&s, "break-before", None).as_deref(),
            Some(name)
        );
        assert_eq!(
            computed_property_value(&s, "break-after", None).as_deref(),
            Some(name)
        );
    }
    for bad in [
        "within",
        "avoid-line",
        "always-page",
        "auto avoid",
        "page-break",
        "",
        "1",
    ] {
        let s = one(&format!("break-before: column; break-before: {bad}"));
        assert_eq!(s.break_before, BreakBetween::Column, "break-before: {bad}");
        let s = one(&format!("break-after: column; break-after: {bad}"));
        assert_eq!(s.break_after, BreakBetween::Column, "break-after: {bad}");
    }
}

#[test]
fn break_inside_values_parse_compute_and_serialize() {
    for (css, want, name) in [
        ("auto", BreakInside::Auto, "auto"),
        ("avoid", BreakInside::Avoid, "avoid"),
        ("avoid-page", BreakInside::AvoidPage, "avoid-page"),
        ("avoid-column", BreakInside::AvoidColumn, "avoid-column"),
        ("avoid-region", BreakInside::AvoidRegion, "avoid-region"),
    ] {
        let s = one(&format!("break-inside: {css}"));
        assert_eq!(s.break_inside, want, "{css}");
        assert_eq!(
            computed_property_value(&s, "break-inside", None).as_deref(),
            Some(name)
        );
    }
    for bad in [
        "column",
        "always",
        "all",
        "page",
        "left",
        "avoid-line",
        "",
        "1",
    ] {
        let s = one(&format!("break-inside: avoid; break-inside: {bad}"));
        assert_eq!(s.break_inside, BreakInside::Avoid, "break-inside: {bad}");
    }
}

#[test]
fn legacy_page_break_aliases() {
    for (css, want) in [
        ("auto", BreakBetween::Auto),
        ("always", BreakBetween::Always),
        ("avoid", BreakBetween::Avoid),
        ("left", BreakBetween::Left),
        ("right", BreakBetween::Right),
    ] {
        let s = one(&format!(
            "page-break-before: {css}; page-break-after: {css}"
        ));
        assert_eq!(s.break_before, want, "page-break-before: {css}");
        assert_eq!(s.break_after, want, "page-break-after: {css}");
    }
    // The legacy properties accept only their own values.
    for bad in [
        "page",
        "recto",
        "verso",
        "column",
        "avoid-column",
        "always page",
        "",
        "1",
    ] {
        let s = one(&format!(
            "page-break-before: left; page-break-before: {bad}"
        ));
        assert_eq!(
            s.break_before,
            BreakBetween::Left,
            "page-break-before: {bad}"
        );
    }
    let s = one("page-break-inside: avoid");
    assert_eq!(s.break_inside, BreakInside::Avoid);
    assert_eq!(
        one("page-break-inside: auto").break_inside,
        BreakInside::Auto
    );
    for bad in ["column", "always", "left", "avoid-column", "1", ""] {
        let s = one(&format!(
            "page-break-inside: avoid; page-break-inside: {bad}"
        ));
        assert_eq!(
            s.break_inside,
            BreakInside::Avoid,
            "page-break-inside: {bad}"
        );
    }
    // `inherit` works on the aliases like on the canonical properties.
    let mut d = Document::new();
    let root = d.root();
    let html = el(&mut d, root, "html", &[]);
    let body = el(&mut d, html, "body", &[]);
    let p = el(
        &mut d,
        body,
        "div",
        &[(
            "style",
            "break-before: column; break-after: avoid; break-inside: avoid-column",
        )],
    );
    let c = el(
        &mut d,
        p,
        "div",
        &[(
            "style",
            "page-break-before: inherit; page-break-after: inherit; page-break-inside: inherit",
        )],
    );
    let styles = compute_styles(&d, &[]);
    let c = styles.get(c).unwrap();
    assert_eq!(c.break_before, BreakBetween::Column);
    assert_eq!(c.break_after, BreakBetween::Avoid);
    assert_eq!(c.break_inside, BreakInside::AvoidColumn);
}

#[test]
fn break_properties_are_not_inherited_but_inherit_works() {
    let mut d = Document::new();
    let root = d.root();
    let html = el(&mut d, root, "html", &[]);
    let body = el(&mut d, html, "body", &[]);
    let p = el(
        &mut d,
        body,
        "div",
        &[(
            "style",
            "break-before: column; break-after: page; break-inside: avoid",
        )],
    );
    let c = el(&mut d, p, "div", &[]);
    let i = el(
        &mut d,
        p,
        "div",
        &[(
            "style",
            "break-before: inherit; break-after: inherit; break-inside: inherit",
        )],
    );
    let styles = compute_styles(&d, &[]);
    let c = styles.get(c).unwrap();
    assert_eq!(c.break_before, BreakBetween::Auto);
    assert_eq!(c.break_after, BreakBetween::Auto);
    assert_eq!(c.break_inside, BreakInside::Auto);
    let i = styles.get(i).unwrap();
    assert_eq!(i.break_before, BreakBetween::Column);
    assert_eq!(i.break_after, BreakBetween::Page);
    assert_eq!(i.break_inside, BreakInside::Avoid);
}

#[test]
fn break_properties_support_feature_queries() {
    for query in [
        "(break-before: auto)",
        "(break-before: avoid)",
        "(break-before: always)",
        "(break-before: all)",
        "(break-before: avoid-page)",
        "(break-before: page)",
        "(break-before: left)",
        "(break-before: right)",
        "(break-before: recto)",
        "(break-before: verso)",
        "(break-before: avoid-column)",
        "(break-before: column)",
        "(break-before: avoid-region)",
        "(break-before: region)",
        "(break-after: column)",
        "(break-inside: auto)",
        "(break-inside: avoid)",
        "(break-inside: avoid-page)",
        "(break-inside: avoid-column)",
        "(break-inside: avoid-region)",
        "(page-break-before: always)",
        "(page-break-after: left)",
        "(page-break-inside: avoid)",
    ] {
        assert!(css_supports(query, None), "{query}");
    }
    for query in [
        "(break-before: within)",
        "(break-after: avoid-line)",
        "(break-inside: column)",
        "(break-inside: always)",
        "(page-break-before: page)",
        "(page-break-before: column)",
        "(page-break-inside: left)",
        "(page-break-inside: always)",
    ] {
        assert!(!css_supports(query, None), "{query}");
    }
}

#[test]
fn break_property_parsing_is_bounded() {
    // Many keywords, a long list of tokens and a huge identifier are all invalid and leave the
    // previous value in place, without unbounded work.
    let many = "column ".repeat(2000);
    let s = one(&format!("break-before: column; break-before: {many}"));
    assert_eq!(s.break_before, BreakBetween::Column);
    let long = format!("a{}", "b".repeat(100_000));
    let s = one(&format!(
        "break-after: avoid; break-after: {long}; break-inside: avoid; break-inside: {long}"
    ));
    assert_eq!(s.break_after, BreakBetween::Avoid);
    assert_eq!(s.break_inside, BreakInside::Avoid);
    let s = one(&format!(
        "page-break-before: right; page-break-before: {many}"
    ));
    assert_eq!(s.break_before, BreakBetween::Right);
}
