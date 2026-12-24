//! CSS Values 5 `sibling-index()` and `sibling-count()`: parsing, computed values, style sharing
//! and sibling mutation restyles.

use lode_css::*;
use lode_dom::{Attribute, Document, NodeId};

fn el(doc: &mut Document, parent: NodeId, name: &str, attrs: &[(&str, &str)]) -> NodeId {
    let a = attrs.iter().map(|(k, v)| Attribute::new(*k, *v)).collect();
    let n = doc.create_element(name, a);
    doc.append_child(parent, n).unwrap();
    n
}

fn list(css: &str) -> (Document, NodeId, NodeId, Vec<NodeId>) {
    let mut d = Document::new();
    let root = d.root();
    let html = el(&mut d, root, "html", &[]);
    let body = el(&mut d, html, "body", &[]);
    let list = el(&mut d, body, "div", &[("id", "list")]);
    let kids = (0..3)
        .map(|_| el(&mut d, list, "div", &[]))
        .collect::<Vec<_>>();
    let sheet = parse_stylesheet(css, Origin::Author);
    // Keep the sheet alive by returning it through a leaked reference is not needed: callers
    // parse again or use stylesheet computed here. The helper returns the document and kids.
    let _ = sheet;
    (d, body, list, kids)
}

fn px_width(styles: &StyledDocument, n: NodeId) -> Option<f32> {
    match styles.get(n)?.width {
        LengthPercentageAuto::Px(v) => Some(v),
        _ => None,
    }
}

#[test]
fn sibling_functions_compute_per_element_in_lists_and_calc() {
    let (d, _body, _list, kids) = list("");
    let sheet = parse_stylesheet(
        "#list > div { display: block; \
         width: calc(sibling-index() * 10px); \
         height: calc((sibling-index() + sibling-count()) * 2px); \
         z-index: sibling-index(); order: sibling-count(); \
         margin-left: calc(sibling-index() * 2px); }",
        Origin::Author,
    );
    let styles = compute_styles(&d, &[&sheet]);
    for (i, n) in kids.iter().enumerate() {
        let s = styles.get(*n).unwrap();
        assert_eq!(px_width(&styles, *n), Some((i as f32 + 1.0) * 10.0));
        assert_eq!(
            match s.height {
                LengthPercentageAuto::Px(v) => Some(v),
                _ => None,
            },
            Some(((i as f32 + 1.0) + 3.0) * 2.0)
        );
        assert_eq!(s.z_index, Some(i as i32 + 1));
        assert_eq!(s.order, 3);
        assert_eq!(
            match s.margin.left {
                LengthPercentageAuto::Px(v) => Some(v),
                _ => None,
            },
            Some((i as f32 + 1.0) * 2.0)
        );
    }
}

#[test]
fn sibling_functions_work_in_custom_properties_and_supports() {
    let (d, _body, _list, kids) = list("");
    let sheet = parse_stylesheet(
        "#list > div { --i: sibling-index(); width: calc(var(--i) * 5px); \
         height: calc(sibling-count() * 1px); }",
        Origin::Author,
    );
    let styles = compute_styles(&d, &[&sheet]);
    for (i, n) in kids.iter().enumerate() {
        assert_eq!(px_width(&styles, *n), Some((i as f32 + 1.0) * 5.0));
        assert_eq!(
            match styles.get(*n).unwrap().height {
                LengthPercentageAuto::Px(v) => Some(v),
                _ => None,
            },
            Some(3.0)
        );
    }
    assert!(css_supports("width", Some("calc(sibling-index() * 1px)")));
    assert!(css_supports("order", Some("sibling-count()")));
    assert!(!css_supports("width", Some("sibling-index(1)")));
    let applied = parse_stylesheet(
        "@supports (width: calc(sibling-index() * 1px)) { #x { width: 2px } }",
        Origin::Author,
    );
    let mut d = Document::new();
    let root = d.root();
    let html = el(&mut d, root, "html", &[]);
    let body = el(&mut d, html, "body", &[]);
    let x = el(&mut d, body, "div", &[("id", "x")]);
    let styles = compute_styles(&d, &[&applied]);
    assert_eq!(px_width(&styles, x), Some(2.0));
}

#[test]
fn sibling_functions_reject_bad_syntax_and_keep_the_previous_value() {
    let (mut d, _body, _list, kids) = list("");
    let sheet = parse_stylesheet("#list > div { width: 7px; height: 5px; }", Origin::Author);
    let mut styles = compute_styles(&d, &[&sheet]);
    assert_eq!(px_width(&styles, kids[0]), Some(7.0));

    let bad_sheet = parse_stylesheet(
        "#list > div { width: sibling-index(1); height: sibling-count(x); \
         margin: sibling-index(; }",
        Origin::Author,
    );
    let mut updated = compute_styles(&d, &[&sheet, &bad_sheet]);
    for n in &kids {
        assert_eq!(px_width(&updated, *n), Some(7.0));
    }
    // Also long malformed function syntax is bounded and leaves the declaration invalid.
    let long = "x".repeat(10_000);
    let bad_sheet = parse_stylesheet(
        &format!("#list > div {{ width: sibling-index({long}); }}"),
        Origin::Author,
    );
    updated = compute_styles(&d, &[&sheet, &bad_sheet]);
    for n in &kids {
        assert_eq!(px_width(&updated, *n), Some(7.0));
    }
    let _ = &mut d;
    let _ = &mut styles;
}

/// Elements with the same inputs have one style between them, not copies of it.
#[test]
fn siblings_with_the_same_rules_share_their_style() {
    let (d, _body, _list, kids) = list("");
    for display in [
        "block",
        "inline",
        "list-item",
        "table-cell",
        "contents",
        "none",
    ] {
        let css = format!("#list > div {{ display: {display}; color: red }}");
        let sheet = parse_stylesheet(&css, Origin::Author);
        let styles = compute_styles(&d, &[&sheet]);
        let of = |i: usize| styles.shared(kids[i]).unwrap();
        assert!(SharedStyle::ptr_eq(of(0), of(1)), "{display}");
        assert!(SharedStyle::ptr_eq(of(0), of(2)), "{display}");
    }
}

#[test]
fn sibling_functions_are_never_style_shared() {
    let (d, _body, _list, kids) = list("");
    let sheet = parse_stylesheet(
        "#list > div { width: calc(sibling-index() * 10px); height: calc(sibling-count() * 1px); }",
        Origin::Author,
    );
    let styles = compute_styles(&d, &[&sheet]);
    let a = styles.shared(kids[0]).unwrap();
    let b = styles.shared(kids[1]).unwrap();
    assert!(!SharedStyle::ptr_eq(a, b));
    assert_ne!(a.width, b.width);
}

#[test]
fn sibling_functions_update_on_sibling_insertion_and_removal_with_restyle() {
    let mut d = Document::new();
    let root = d.root();
    let html = el(&mut d, root, "html", &[]);
    let body = el(&mut d, html, "body", &[]);
    let list = el(&mut d, body, "div", &[("id", "list")]);
    let a = el(&mut d, list, "div", &[]);
    let space = d.create_text(" ");
    d.append_child(list, space).unwrap();
    let b = el(&mut d, list, "div", &[]);
    let c = el(&mut d, list, "div", &[]);
    d.enable_mutation_log();
    let sheet = parse_stylesheet(
        "#list::before, #list::after { content: 'generated' } #list > div { display: block; width: calc(sibling-index() * 10px); \
         height: calc(sibling-count() * 1px); }",
        Origin::Author,
    );
    let sheets: Vec<&Stylesheet> = vec![&sheet];
    let vp = Viewport::default();
    let mut styles = compute_styles(&d, &sheets);
    for (n, w) in [(&a, 10.0), (&b, 20.0), (&c, 30.0)] {
        assert_eq!(px_width(&styles, *n), Some(w));
    }

    let x = d.create_element("div", vec![]);
    d.insert_before(list, x, Some(b)).unwrap();
    let batch = d.take_mutations();
    let roots = roots_from_mutations(&d, &batch).expect("mutation roots");
    let outcome = restyle(&d, &sheets, vp, &mut styles, &roots).expect("incremental restyle");
    assert!(outcome.changes.iter().any(|(n, _)| *n == x));
    for (n, w) in [(&a, 10.0), (&x, 20.0), (&b, 30.0), (&c, 40.0)] {
        assert_eq!(px_width(&styles, *n), Some(w));
        assert_eq!(
            match styles.get(*n).unwrap().height {
                LengthPercentageAuto::Px(v) => Some(v),
                _ => None,
            },
            Some(4.0)
        );
    }

    d.detach(x);
    let batch = d.take_mutations();
    let roots = roots_from_mutations(&d, &batch).expect("mutation roots");
    restyle(&d, &sheets, vp, &mut styles, &roots).expect("incremental restyle");
    for (n, w) in [(&a, 10.0), (&b, 20.0), (&c, 30.0)] {
        assert_eq!(px_width(&styles, *n), Some(w));
        assert_eq!(
            match styles.get(*n).unwrap().height {
                LengthPercentageAuto::Px(v) => Some(v),
                _ => None,
            },
            Some(3.0)
        );
    }
    // A full recompute agrees with the incremental result.
    let full = compute_styles(&d, &sheets);
    assert_eq!(styles.first_difference(&full, &d), None);
}
