//! `details` / `summary` in the user-agent sheet: the summary is a `list-item` with an inside
//! disclosure marker that follows `open`, and a `details` without a summary gets a generated
//! default summary (HTML §15.5.4).

use lode_css::*;
use lode_dom::{Attribute, Document, NodeId};

fn el(doc: &mut Document, parent: NodeId, name: &str, attrs: &[(&str, &str)]) -> NodeId {
    let a = attrs.iter().map(|(k, v)| Attribute::new(*k, *v)).collect();
    let n = doc.create_element(name, a);
    doc.append_child(parent, n).unwrap();
    n
}

/// html > body > details[attrs] > children (names). Returns (doc, details, children).
fn page(open: bool, children: &[&str]) -> (Document, NodeId, Vec<NodeId>) {
    let mut d = Document::new();
    let root = d.root();
    let html = el(&mut d, root, "html", &[]);
    let body = el(&mut d, html, "body", &[]);
    let attrs: &[(&str, &str)] = if open { &[("open", "")] } else { &[] };
    let details = el(&mut d, body, "details", attrs);
    let kids = children
        .iter()
        .map(|c| el(&mut d, details, c, &[]))
        .collect();
    (d, details, kids)
}

fn styles(d: &Document, css: &str) -> StyledDocument {
    let s = parse_stylesheet(css, Origin::Author);
    compute_styles(d, &[user_agent_stylesheet(), &s])
}

#[test]
fn summary_is_an_inside_list_item_with_a_closed_disclosure_marker() {
    let (d, details, kids) = page(false, &["summary", "p"]);
    let st = styles(&d, "");
    assert_eq!(st.get(details).unwrap().display, Display::Block);
    let s = st.get(kids[0]).unwrap();
    assert_eq!(s.display, Display::ListItem);
    assert_eq!(s.list_style_position, ListStylePosition::Inside);
    assert_eq!(
        s.list_style_type,
        ListStyleType::Named("disclosure-closed".into())
    );
    // `counter-increment: none`: the summary does not count as a list item.
    assert!(s.counter_increment.is_empty());
}

#[test]
fn open_details_gets_the_open_marker() {
    let (d, _, kids) = page(true, &["summary"]);
    let s = styles(&d, "");
    assert_eq!(
        s.get(kids[0]).unwrap().list_style_type,
        ListStyleType::Named("disclosure-open".into())
    );
}

#[test]
fn only_the_first_summary_is_the_widget() {
    let (d, _, kids) = page(true, &["summary", "summary"]);
    let s = styles(&d, "");
    assert_eq!(s.get(kids[0]).unwrap().display, Display::ListItem);
    assert_eq!(s.get(kids[1]).unwrap().display, Display::Block);
}

#[test]
fn summary_outside_details_is_a_plain_block() {
    let mut d = Document::new();
    let root = d.root();
    let html = el(&mut d, root, "html", &[]);
    let body = el(&mut d, html, "body", &[]);
    let s = el(&mut d, body, "summary", &[]);
    let st = styles(&d, "");
    assert_eq!(st.get(s).unwrap().display, Display::Block);
}

#[test]
fn author_can_pick_any_marker_type() {
    let (d, _, kids) = page(false, &["summary"]);
    let s = styles(&d, "summary { list-style-type: disclosure-open }");
    assert_eq!(
        s.get(kids[0]).unwrap().list_style_type,
        ListStyleType::Named("disclosure-open".into())
    );
    let s = styles(&d, "summary { list-style: none }");
    assert_eq!(s.get(kids[0]).unwrap().list_style_type, ListStyleType::None);
}

#[test]
fn disclosure_styles_format_as_triangles() {
    let st = styles(&page(false, &[]).0, "");
    let cs = st.counter_styles();
    let t = |n: &str| cs.marker_text(&ListStyleType::Named(n.into()), 1);
    assert_eq!(t("disclosure-closed"), "\u{25B8} ");
    assert_eq!(t("disclosure-open"), "\u{25BE} ");
}

#[test]
fn default_summary_is_generated_only_without_a_summary_child() {
    let (d, details, _) = page(false, &["p"]);
    let st = styles(&d, "");
    let b = st.pseudo(details, PseudoElement::Before).unwrap();
    assert_eq!(b.display, Display::Block);
    assert!(b.content.is_some());
    let (d, details, _) = page(false, &["p", "summary"]);
    assert!(
        styles(&d, "")
            .pseudo(details, PseudoElement::Before)
            .is_none()
    );
}

#[test]
fn default_summary_content_follows_open() {
    let text = |open: bool| {
        let (d, details, _) = page(open, &[]);
        let st = styles(&d, "");
        format!(
            "{:?}",
            st.pseudo(details, PseudoElement::Before)
                .unwrap()
                .content
                .clone()
        )
    };
    assert!(text(false).contains("\u{25B8} Details"));
    assert!(text(true).contains("\u{25BE} Details"));
}
