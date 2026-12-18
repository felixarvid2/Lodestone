//! `anchor-name`, `position-anchor` and `anchor-scope` (CSS Anchor Positioning Level 1):
//! parsing, computed values, non-inheritance, CSS-wide keywords and robustness.

use lode_css::*;
use lode_dom::{Attribute, Document, NodeId};

fn el(doc: &mut Document, parent: NodeId, name: &str, attrs: &[(&str, &str)]) -> NodeId {
    let a = attrs.iter().map(|(k, v)| Attribute::new(*k, *v)).collect();
    let n = doc.create_element(name, a);
    doc.append_child(parent, n).unwrap();
    n
}

fn author(css: &str) -> Stylesheet {
    parse_stylesheet(css, Origin::Author)
}

/// html > body > div#c > div#t (and a sibling div#u after #c).
fn tree() -> (Document, NodeId, NodeId, NodeId) {
    let mut d = Document::new();
    let root = d.root();
    let html = el(&mut d, root, "html", &[]);
    let body = el(&mut d, html, "body", &[]);
    let c = el(&mut d, body, "div", &[("id", "c")]);
    let t = el(&mut d, c, "div", &[("id", "t")]);
    let u = el(&mut d, body, "div", &[("id", "u")]);
    (d, c, t, u)
}

fn style_of(css: &str) -> ComputedStyle {
    let (d, c, _, _) = tree();
    let s = author(css);
    compute_styles(&d, &[&s]).get(c).unwrap().clone()
}

fn text(s: &ComputedStyle, name: &str) -> String {
    computed_property_value(s, name, None).unwrap()
}

fn names(css: &str) -> Vec<String> {
    style_of(css)
        .anchor_name
        .iter()
        .map(|n| n.to_string())
        .collect()
}

fn scope_names(css: &str) -> Vec<String> {
    match &style_of(css).anchor_scope {
        AnchorScope::Names(n) => n.iter().map(|v| v.to_string()).collect(),
        other => panic!("expected names, got {other:?}"),
    }
}

#[test]
fn initial_values_and_serialization() {
    let s = style_of("#c{}");
    assert!(s.anchor_name.is_empty());
    assert_eq!(s.position_anchor, None);
    assert_eq!(s.anchor_scope, AnchorScope::None);
    assert_eq!(text(&s, "anchor-name"), "none");
    assert_eq!(text(&s, "position-anchor"), "auto");
    assert_eq!(text(&s, "anchor-scope"), "none");
}

#[test]
fn anchor_name_values() {
    assert_eq!(names("#c{anchor-name:--a}"), ["--a"]);
    assert_eq!(
        names("#c{anchor-name:--a, --b, --Card}"),
        ["--a", "--b", "--Card"]
    );
    // Dashed idents are case-sensitive; `none` is a case-insensitive keyword.
    assert_eq!(names("#c{anchor-name:--A}"), ["--A"]);
    assert!(names("#c{anchor-name:none}").is_empty());
    assert!(names("#c{anchor-name:NONE}").is_empty());
    assert!(names("#c{anchor-name:--a;anchor-name:initial}").is_empty());
    assert_eq!(
        text(&style_of("#c{anchor-name:--a, --b}"), "anchor-name"),
        "--a, --b"
    );
    // Invalid values drop the declaration, so the earlier one stays.
    for bad in [
        "",
        "--",
        "a",
        "-a",
        "none, --a",
        "--a, none",
        "--a none",
        "--a, , --b",
        "--a,",
        ",--a",
        "--a, --b, --a",
        "--a --b",
        "'--a'",
        "1",
        "--a 1",
    ] {
        // `--a, --b, --a` is a valid list (the spec keeps duplicates); check only the
        // syntactically invalid ones here.
        if bad == "--a, --b, --a" {
            assert_eq!(
                names("#c{anchor-name:--a, --b, --a}"),
                ["--a", "--b", "--a"]
            );
            continue;
        }
        assert_eq!(
            names(&format!("#c{{anchor-name:--keep;anchor-name:{bad}}}")),
            ["--keep"],
            "{bad}"
        );
    }
}

#[test]
fn position_anchor_values() {
    assert_eq!(
        style_of("#c{position-anchor:--a}")
            .position_anchor
            .as_deref(),
        Some("--a")
    );
    assert_eq!(
        style_of("#c{position-anchor:--A}")
            .position_anchor
            .as_deref(),
        Some("--A")
    );
    let s = style_of("#c{position-anchor:auto}");
    assert_eq!(s.position_anchor, None);
    assert_eq!(text(&s, "position-anchor"), "auto");
    assert_eq!(
        text(&style_of("#c{position-anchor:AUTO}"), "position-anchor"),
        "auto"
    );
    let s = style_of("#c{position-anchor:--x;position-anchor:initial}");
    assert_eq!(s.position_anchor, None);
    for bad in [
        "", "none", "a", "--", "--a --b", "--a, --b", "auto --a", "'--a'", "1",
    ] {
        let s = style_of(&format!(
            "#c{{position-anchor:--keep;position-anchor:{bad}}}"
        ));
        assert_eq!(s.position_anchor.as_deref(), Some("--keep"), "{bad}");
    }
}

#[test]
fn anchor_scope_values() {
    assert_eq!(
        style_of("#c{anchor-scope:none}").anchor_scope,
        AnchorScope::None
    );
    assert_eq!(
        style_of("#c{anchor-scope:all}").anchor_scope,
        AnchorScope::All
    );
    assert_eq!(
        style_of("#c{anchor-scope:ALL}").anchor_scope,
        AnchorScope::All
    );
    assert_eq!(scope_names("#c{anchor-scope:--a, --b}"), ["--a", "--b"]);
    assert_eq!(
        text(&style_of("#c{anchor-scope:all}"), "anchor-scope"),
        "all"
    );
    assert_eq!(
        text(&style_of("#c{anchor-scope:--a, --b}"), "anchor-scope"),
        "--a, --b"
    );
    assert_eq!(
        style_of("#c{anchor-scope:all;anchor-scope:initial}").anchor_scope,
        AnchorScope::None
    );
    for bad in [
        "",
        "--",
        "a",
        "none, --a",
        "all, --a",
        "--a --b",
        "--a,",
        ",--a",
        "'--a'",
        "1",
    ] {
        let s = style_of(&format!("#c{{anchor-scope:all;anchor-scope:{bad}}}"));
        assert_eq!(s.anchor_scope, AnchorScope::All, "{bad}");
    }
}

#[test]
fn none_are_not_inherited_and_the_wide_keywords_work() {
    let (d, _, t, _) = tree();
    let s = author(
        "#c{anchor-name:--a;position-anchor:--p;anchor-scope:--s} \
         #t{anchor-name:inherit;position-anchor:inherit;anchor-scope:inherit}",
    );
    let st = compute_styles(&d, &[&s]);
    assert_eq!(st.get(t).unwrap().anchor_name.len(), 1);
    assert_eq!(st.get(t).unwrap().position_anchor.as_deref(), Some("--p"));
    assert_eq!(
        st.get(t).unwrap().anchor_scope,
        AnchorScope::Names(vec!["--s".into()])
    );

    let s = author(
        "#c{anchor-name:--a;position-anchor:--p;anchor-scope:all} \
         #t{anchor-name:unset;position-anchor:unset;anchor-scope:unset}",
    );
    let st = compute_styles(&d, &[&s]);
    let c = st.get(t).unwrap();
    assert!(c.anchor_name.is_empty());
    assert_eq!(c.position_anchor, None);
    assert_eq!(c.anchor_scope, AnchorScope::None);

    let s = author("#c{anchor-name:--a;position-anchor:--p;anchor-scope:all} #t{}");
    let st = compute_styles(&d, &[&s]);
    let c = st.get(t).unwrap();
    assert!(c.anchor_name.is_empty());
    assert_eq!(c.position_anchor, None);
    assert_eq!(c.anchor_scope, AnchorScope::None);

    // `revert` with no UA declaration acts as unset.
    let s = author(
        "#c{anchor-name:--a;position-anchor:--p;anchor-scope:all} \
         #t{anchor-name:revert;position-anchor:revert;anchor-scope:revert}",
    );
    let st = compute_styles(&d, &[&s]);
    let c = st.get(t).unwrap();
    assert!(c.anchor_name.is_empty());
    assert_eq!(c.position_anchor, None);
    assert_eq!(c.anchor_scope, AnchorScope::None);
}

#[test]
fn var_substitution_works_at_computed_value_time() {
    assert_eq!(names("#c{--n:--a;anchor-name:var(--n)}"), ["--a"]);
    let s = style_of("#c{--n:--a;position-anchor:var(--n)}");
    assert_eq!(s.position_anchor.as_deref(), Some("--a"));
    let s = style_of("#c{--n:--a, --b;anchor-scope:var(--n)}");
    assert_eq!(
        s.anchor_scope,
        AnchorScope::Names(vec!["--a".into(), "--b".into()])
    );
    // An invalid substituted value is invalid at computed-value time (`unset`).
    assert!(names("#c{--n:a;anchor-name:--keep;anchor-name:var(--n)}").is_empty());
    let s = style_of("#c{--n:none;position-anchor:--keep;position-anchor:var(--n)}");
    assert_eq!(s.position_anchor, None);
}

#[test]
fn supports_reports_the_anchor_properties() {
    assert!(css_supports("anchor-name", Some("--a")));
    assert!(css_supports("anchor-name", Some("none")));
    assert!(!css_supports("anchor-name", Some("a")));
    assert!(css_supports("position-anchor", Some("--a")));
    assert!(css_supports("position-anchor", Some("auto")));
    assert!(!css_supports("position-anchor", Some("none")));
    assert!(css_supports("anchor-scope", Some("all")));
    assert!(!css_supports("anchor-scope", Some("a")));
}

#[test]
fn caps_bound_names_and_length() {
    let many = (0..MAX_ANCHOR_NAMES)
        .map(|i| format!("--n{i}"))
        .collect::<Vec<_>>()
        .join(", ");
    assert_eq!(
        names(&format!("#c{{anchor-name:{many}}}")).len(),
        MAX_ANCHOR_NAMES
    );
    assert_eq!(
        scope_names(&format!("#c{{anchor-scope:{many}}}")).len(),
        MAX_ANCHOR_NAMES
    );
    let extra = format!("{many}, --extra");
    assert!(names(&format!("#c{{anchor-name:{extra}}}")).is_empty());
    assert_eq!(
        style_of(&format!("#c{{anchor-scope:{extra}}}")).anchor_scope,
        AnchorScope::None
    );
    let max = format!("--{}", "a".repeat(MAX_ANCHOR_NAME_BYTES - 2));
    assert_eq!(names(&format!("#c{{anchor-name:{max}}}")).len(), 1);
    assert_eq!(
        style_of(&format!("#c{{position-anchor:{max}}}"))
            .position_anchor
            .as_deref(),
        Some(max.as_str())
    );
    let too_long = format!("--{}", "a".repeat(MAX_ANCHOR_NAME_BYTES - 1));
    assert!(names(&format!("#c{{anchor-name:{too_long}}}")).is_empty());
    assert_eq!(
        style_of(&format!("#c{{position-anchor:{too_long}}}")).position_anchor,
        None
    );
    assert_eq!(
        style_of(&format!("#c{{anchor-scope:{too_long}}}")).anchor_scope,
        AnchorScope::None
    );
}

#[test]
fn malformed_and_hostile_input_does_not_panic() {
    let huge = "a".repeat(100_000);
    let commas = (0..10_000).map(|_| "--a").collect::<Vec<_>>().join(", ");
    let cases = [
        format!("anchor-name:--{huge}"),
        format!("anchor-name:{commas}"),
        format!("anchor-scope:{commas}"),
        format!("anchor-name:--a, {huge}"),
        "anchor-name:var(".to_string(),
        "position-anchor:var(--x".to_string(),
        "anchor-scope:(-\u{0}\u{7f}\\".to_string(),
        "anchor-name:--\\0 --\\110000".to_string(),
        "anchor-name:--\u{fffd}, --b".to_string(),
        "position-anchor:--a, --b".to_string(),
        "anchor-scope:all, none".to_string(),
        "anchor-name:--a !important; position-anchor:--b !important".to_string(),
    ];
    for css in &cases {
        let s = style_of(&format!("#c{{{css}}}"));
        assert!(s.anchor_name.len() <= MAX_ANCHOR_NAMES);
        assert!(
            s.position_anchor
                .as_ref()
                .is_none_or(|n| n.len() <= MAX_ANCHOR_NAME_BYTES)
        );
        if let AnchorScope::Names(n) = &s.anchor_scope {
            assert!(n.len() <= MAX_ANCHOR_NAMES);
        }
        let _ = text(&s, "anchor-name");
        let _ = text(&s, "position-anchor");
        let _ = text(&s, "anchor-scope");
    }
}
