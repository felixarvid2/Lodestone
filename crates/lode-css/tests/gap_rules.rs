//! CSS Gaps 1 §4: gap decoration value lists and `repeat()` for `column-rule-*`, `row-rule-*`
//! and the bidirectional `rule-*` shorthands: parsing, computed values, serialization, CSSOM
//! specified values and the list caps.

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

fn computed(css_decl: &str, property: &str) -> String {
    computed_property_value(&one(css_decl), property, None).unwrap_or_default()
}

fn accepted(property: &str, value: &str) -> bool {
    let css = format!("{property}: {value}");
    !parse_declaration_list(&css).declarations.is_empty()
}

#[test]
fn width_lists_parse_compute_and_serialize() {
    for property in ["column-rule-width", "row-rule-width", "rule-width"] {
        for (input, want) in [
            ("repeat(4, thin)", "repeat(4, 1px)"),
            ("repeat(3, thin, medium, thick)", "repeat(3, 1px, 3px, 5px)"),
            (
                "repeat(1, 10px, thin, medium, thick)",
                "repeat(1, 10px, 1px, 3px, 5px)",
            ),
            ("10px", "10px"),
            ("10px, 15px", "10px, 15px"),
            (
                "10px, 15px, 20px, 25px, 30px",
                "10px, 15px, 20px, 25px, 30px",
            ),
            (
                "repeat(3, 10px), repeat(4, 15px)",
                "repeat(3, 10px), repeat(4, 15px)",
            ),
            (
                "10px, repeat(3, 20px), 30px, repeat(4, thin, medium, thick)",
                "10px, repeat(3, 20px), 30px, repeat(4, 1px, 3px, 5px)",
            ),
            (
                "repeat(4, 10px, 20px, 30px), repeat(5, 40px), 50px",
                "repeat(4, 10px, 20px, 30px), repeat(5, 40px), 50px",
            ),
            ("repeat(auto, thin)", "repeat(auto, 1px)"),
            (
                "repeat(auto, 10px, 20px, 30px)",
                "repeat(auto, 10px, 20px, 30px)",
            ),
            (
                "repeat(auto, 10px, 20px), 30px",
                "repeat(auto, 10px, 20px), 30px",
            ),
            (
                "repeat(4, 10px, 20px, 30px), repeat(auto, 40px)",
                "repeat(4, 10px, 20px, 30px), repeat(auto, 40px)",
            ),
            (
                "10px, repeat(auto, 20px, 30px), repeat(4, thin, 50px, 60px)",
                "10px, repeat(auto, 20px, 30px), repeat(4, 1px, 50px, 60px)",
            ),
        ] {
            assert_eq!(
                computed(&format!("{property}: {input}"), property),
                want,
                "{property}: {input}"
            );
        }
    }
}

#[test]
fn width_computed_values_resolve_units_and_math() {
    let css = "font-size: 40px; column-rule-width: calc(10px + 0.5em)";
    assert_eq!(computed(css, "column-rule-width"), "30px");
    let css = "font-size: 40px; column-rule-width: calc(10px - 0.5em)";
    assert_eq!(computed(css, "column-rule-width"), "0px");
    assert_eq!(
        computed("column-rule-width: 2px, 4px, 6px", "column-rule-width"),
        "2px, 4px, 6px"
    );
    assert_eq!(
        computed("column-rule-width: repeat(4, 2px)", "column-rule-width"),
        "repeat(4, 2px)"
    );
    assert_eq!(
        computed("column-rule-width: repeat(auto, 10px)", "column-rule-width"),
        "repeat(auto, 10px)"
    );
    assert_eq!(
        computed(
            "column-rule-width: repeat(calc(5 + 3), 10px)",
            "column-rule-width"
        ),
        "repeat(8, 10px)"
    );
    // An integer calculation rounds half up (CSS Values 4 §10.12).
    assert_eq!(
        computed(
            "column-rule-width: repeat(calc(1 + 0.5), 10px)",
            "column-rule-width"
        ),
        "repeat(2, 10px)"
    );
    assert_eq!(
        computed(
            "font-size: 40px; column-rule-width: repeat(5, 10px, calc(10px + 0.5em))",
            "column-rule-width"
        ),
        "repeat(5, 10px, 30px)"
    );
    assert_eq!(
        computed(
            "font-size: 40px; column-rule-width: repeat(auto, min(5px, 10px)), repeat(5, 10px), calc(10px + 0.5em)",
            "column-rule-width"
        ),
        "repeat(auto, 5px), repeat(5, 10px), 30px"
    );
    // The width is independent of the style (CSS Gaps 1 supersedes the multicol definition).
    assert_eq!(
        computed("column-rule-width: thin", "column-rule-width"),
        "1px"
    );
    assert_eq!(
        computed("row-rule-width: 4px", "column-rule-width"),
        "3px",
        "the row property does not touch the column one"
    );
}

#[test]
fn style_lists_parse_compute_and_serialize() {
    for property in ["column-rule-style", "row-rule-style", "rule-style"] {
        for (input, want) in [
            ("repeat(4, dotted)", "repeat(4, dotted)"),
            (
                "repeat(3, dashed, double, dotted)",
                "repeat(3, dashed, double, dotted)",
            ),
            ("dotted, ridge", "dotted, ridge"),
            (
                "repeat(3, groove), repeat(4, ridge)",
                "repeat(3, groove), repeat(4, ridge)",
            ),
            (
                "inset, repeat(3, ridge), none, repeat(4, groove, hidden, dashed)",
                "inset, repeat(3, ridge), none, repeat(4, groove, hidden, dashed)",
            ),
            ("repeat(auto, solid)", "repeat(auto, solid)"),
            (
                "repeat(auto, dotted, solid, inset)",
                "repeat(auto, dotted, solid, inset)",
            ),
            (
                "repeat(4, dotted, double, dashed), repeat(auto, solid), ridge",
                "repeat(4, dotted, double, dashed), repeat(auto, solid), ridge",
            ),
            ("repeat(calc(5 + 3), ridge)", "repeat(8, ridge)"),
            ("SOLID", "solid"),
        ] {
            assert_eq!(
                computed(&format!("{property}: {input}"), property),
                want,
                "{property}: {input}"
            );
        }
    }
}

#[test]
fn color_lists_parse_compute_and_serialize() {
    for property in ["column-rule-color", "row-rule-color", "rule-color"] {
        for (decl, want) in [
            (
                "color: lime; column-rule-color: currentcolor".to_owned(),
                "rgb(0, 255, 0)",
            ),
            ("red".to_owned(), "rgb(255, 0, 0)"),
            (
                "red, green, blue".to_owned(),
                "rgb(255, 0, 0), rgb(0, 128, 0), rgb(0, 0, 255)",
            ),
            (
                "repeat(7, lime), repeat(3, red)".to_owned(),
                "repeat(7, rgb(0, 255, 0)), repeat(3, rgb(255, 0, 0))",
            ),
            (
                "repeat(auto, red)".to_owned(),
                "repeat(auto, rgb(255, 0, 0))",
            ),
            (
                "repeat(calc(5 + 3), salmon)".to_owned(),
                "repeat(8, rgb(250, 128, 114))",
            ),
            (
                "color: lime; column-rule-color: rgb(from currentcolor r g b)".to_owned(),
                "rgb(0, 255, 0)",
            ),
            (
                "color: lime; column-rule-color: red, rgb(from currentcolor g b r)".to_owned(),
                "rgb(255, 0, 0), rgb(255, 0, 0)",
            ),
        ] {
            let decl = if decl.contains("column-rule-color") {
                decl.replace("column-rule-color", property)
            } else {
                format!("{property}: {decl}")
            };
            assert_eq!(computed(&decl, property), want, "{decl}");
        }
    }
}

#[test]
fn invalid_lists_are_rejected() {
    for property in ["column-rule-width", "row-rule-width", "rule-width"] {
        for bad in [
            "auto",
            "thin medium thick",
            "repeat(auto, thin 10px thick)",
            "repeat(0, 10px, 20px, 30px)",
            "repeat(-1, 10px, thin, medium)",
            "repeat(auto, 10px), thin, repeat(auto, thick)",
            "10 20 30",
            "repeat(2, -20px)",
            "30%",
            "repeat(2, repeat(2, 1px))",
            "10px,",
            ", 10px",
            "repeat()",
            "repeat(2)",
            "repeat(2, 1px,)",
            "repeat(1.5, 1px)",
            "repeat(calc(0), 1px)",
            "repeat(auto, )",
        ] {
            assert!(
                !accepted(property, bad),
                "{property}: {bad} must be invalid"
            );
        }
    }
    for property in ["column-rule-style", "row-rule-style", "rule-style"] {
        for bad in [
            "auto",
            "dashed dotted solid",
            "repeat(auto, groove dotted ridge)",
            "repeat(0, dotted, solid, double)",
            "repeat(-1, dotted, dashed, double)",
            "repeat(auto, dotted), ridge, repeat(auto, solid)",
            "repeat(2, repeat(2, dotted))",
            "solid,",
        ] {
            assert!(
                !accepted(property, bad),
                "{property}: {bad} must be invalid"
            );
        }
    }
    for property in ["column-rule-color", "row-rule-color", "rule-color"] {
        for bad in [
            "auto",
            "red blue green",
            "repeat(auto, red blue green)",
            "repeat(0, red, blue, green)",
            "repeat(-1, red, blue, green)",
            "repeat(auto, red), red, repeat(auto, blue)",
            "repeat(2, repeat(2, red))",
            "red,",
        ] {
            assert!(
                !accepted(property, bad),
                "{property}: {bad} must be invalid"
            );
        }
    }
    // An invalid declaration leaves the earlier value in place.
    let s = one("column-rule-width: 2px, 4px; column-rule-width: repeat(0, 1px)");
    assert_eq!(
        computed_property_value(&s, "column-rule-width", None).as_deref(),
        Some("2px, 4px")
    );
}

#[test]
fn rule_shorthands_set_both_axes_and_serialize_when_equal() {
    let s =
        one("rule-width: 1px, repeat(2, 3px); rule-style: solid, dashed; rule-color: red, blue");
    assert_eq!(s.column_rule_width, s.row_rule_width);
    assert_eq!(s.column_rule_style, s.row_rule_style);
    assert_eq!(s.column_rule_color, s.row_rule_color);
    let get = |name| computed_property_value(&s, name, None).unwrap();
    assert_eq!(get("rule-width"), "1px, repeat(2, 3px)");
    assert_eq!(get("rule-style"), "solid, dashed");
    assert_eq!(get("rule-color"), "rgb(255, 0, 0), rgb(0, 0, 255)");
    assert_eq!(get("column-rule-width"), "1px, repeat(2, 3px)");
    assert_eq!(get("row-rule-width"), "1px, repeat(2, 3px)");

    // As soon as the axes differ the bidirectional shorthand has no single value.
    let s = one("rule-width: 3px; column-rule-width: 4px");
    assert_eq!(
        computed_property_value(&s, "rule-width", None).as_deref(),
        Some("")
    );
    let s = one("rule-style: solid; row-rule-style: dotted");
    assert_eq!(
        computed_property_value(&s, "rule-style", None).as_deref(),
        Some("")
    );
    let s = one("rule-color: red; row-rule-color: blue");
    assert_eq!(
        computed_property_value(&s, "rule-color", None).as_deref(),
        Some("")
    );
    // Independent longhands are computed separately.
    let s = one("column-rule-width: 1px, 2px; row-rule-width: 3px");
    assert_eq!(
        computed_property_value(&s, "column-rule-width", None).as_deref(),
        Some("1px, 2px")
    );
    assert_eq!(
        computed_property_value(&s, "row-rule-width", None).as_deref(),
        Some("3px")
    );
}

#[test]
fn css_wide_keywords_and_inherit_work_on_lists_and_shorthands() {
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
            "column-rule-width: 7px; row-rule-width: 9px; column-rule-style: solid; row-rule-color: red",
        )],
    );
    let inner = el(
        &mut d,
        outer,
        "p",
        &[(
            "style",
            "rule-width: inherit; column-rule-style: inherit; row-rule-color: inherit",
        )],
    );
    let initial = el(
        &mut d,
        outer,
        "span",
        &[("style", "rule-width: initial; rule-color: initial")],
    );
    // Not inherited by default.
    let plain = el(&mut d, outer, "em", &[]);
    let styles = compute_styles(&d, &[]);
    let i = styles.get(inner).unwrap();
    assert_eq!(i.column_rule_width, GapList::single(7.0));
    assert_eq!(i.row_rule_width, GapList::single(9.0));
    assert_eq!(i.column_rule_style, GapList::single(BorderStyle::Solid));
    assert_eq!(i.row_rule_color, GapList::single(Color::rgb(255, 0, 0)));
    let p = styles.get(plain).unwrap();
    assert_eq!(p.column_rule_width, GapList::single(3.0));
    // `initial` resets both axes of the shorthand.
    let s = styles.get(initial).unwrap();
    assert_eq!(s.column_rule_width, GapList::single(3.0));
    assert_eq!(s.row_rule_width, GapList::single(3.0));
    assert_eq!(s.column_rule_color, GapList::single(s.color));
    assert_eq!(s.row_rule_color, GapList::single(s.color));
}

#[test]
fn lists_are_capped_and_repeat_counts_clamped() {
    // Top-level item cap.
    let at_cap = vec!["1px"; MAX_GAP_RULE_ITEMS].join(", ");
    assert!(accepted("column-rule-width", &at_cap));
    let over = vec!["1px"; MAX_GAP_RULE_ITEMS + 1].join(", ");
    assert!(!accepted("column-rule-width", &over));
    // Values inside one repeat have their own cap.
    let inner_at = vec!["1px"; MAX_GAP_RULE_REPEAT_VALUES].join(", ");
    assert!(accepted(
        "column-rule-width",
        &format!("repeat(auto, {inner_at})")
    ));
    let inner_over = vec!["1px"; MAX_GAP_RULE_REPEAT_VALUES + 1].join(", ");
    assert!(!accepted(
        "column-rule-width",
        &format!("repeat(auto, {inner_over})")
    ));
    // Larger integer repeat counts clamp, as does the computed value.
    assert_eq!(
        computed(
            "column-rule-width: repeat(999999999, 2px)",
            "column-rule-width"
        ),
        format!("repeat({MAX_GAP_RULE_REPEAT_COUNT}, 2px)")
    );
    assert_eq!(
        computed("column-rule-width: repeat(1001, 2px)", "column-rule-width"),
        "repeat(1000, 2px)"
    );
}

#[test]
fn hostile_gap_rule_input_is_bounded_and_never_panics() {
    let many = format!("column-rule-width: {}", "1px, ".repeat(50_000));
    let _ = parse_declaration_list(&many);
    let deep = format!("column-rule-width: {}", "repeat(".repeat(100_000));
    let _ = parse_declaration_list(&deep);
    let repeat = format!(
        "column-rule-color: repeat(auto, {})",
        "red, ".repeat(50_000)
    );
    let _ = parse_declaration_list(&repeat);
    let long = "a".repeat(100_000);
    let _ = parse_declaration_list(&format!("rule-width: {long}"));
    let parens = format!("column-rule-style: {}", "(".repeat(100_000));
    let _ = parse_declaration_list(&parens);
    // A very long value still computes to the initial value when invalid.
    let s = one(&format!("column-rule-width: {}", "1px ".repeat(10_000)));
    assert_eq!(s.column_rule_width, GapList::single(3.0));
}

#[test]
fn inline_style_cssom_reads_rule_longhands_and_shorthands() {
    let mut style = InlineStyle::default();
    assert!(style.set("rule-width", "5px", ""));
    assert_eq!(style.value("rule-width"), "5px");
    assert_eq!(style.value("column-rule-width"), "5px");
    assert_eq!(style.value("row-rule-width"), "5px");
    assert!(style.set("rule-style", "solid", ""));
    assert!(style.set("rule-color", "red", ""));
    assert_eq!(style.value("rule-style"), "solid");
    assert_eq!(style.value("rule-color"), "red");
    // Differing axes serialize to the empty string.
    assert!(style.set("column-rule-width", "7px", ""));
    assert_eq!(style.value("rule-width"), "");
    // The `column-rule` shorthand splits into its longhands for script reads.
    let mut style = InlineStyle::default();
    assert!(style.set("column-rule", "5px solid red", "important"));
    assert_eq!(style.value("column-rule-width"), "5px");
    assert_eq!(style.value("column-rule-style"), "solid");
    assert_eq!(style.value("column-rule-color"), "red");
    assert_eq!(style.value("column-rule"), "5px solid red");
    // A list value survives specified serialization as written (canonical spacing).
    let mut style = InlineStyle::default();
    assert!(style.set("rule-width", "repeat(2, 1px, 2px), 3px", ""));
    assert_eq!(style.value("rule-width"), "repeat(2, 1px, 2px), 3px");
}
