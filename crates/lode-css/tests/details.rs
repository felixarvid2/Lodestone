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

// `::details-content` (CSS Pseudo-Elements 4 §3.3): the content slot of `<details>`.

#[test]
fn details_content_is_present_for_open_and_closed_details() {
    for open in [false, true] {
        let (d, details, _) = page(open, &["summary", "p"]);
        let st = styles(&d, "");
        let s = st
            .pseudo(details, PseudoElement::DetailsContent)
            .expect("details-content style");
        assert_eq!(s.display, Display::Block);
        assert_eq!(
            s.content_visibility,
            if open {
                ContentVisibility::Visible
            } else {
                ContentVisibility::Hidden
            }
        );
    }
    // An element that is not a details has no content slot.
    let mut d = Document::new();
    let root = d.root();
    let html = el(&mut d, root, "html", &[]);
    let body = el(&mut d, html, "body", &[]);
    let div = el(&mut d, body, "div", &[]);
    let st = styles(&d, "div::details-content { display: flex }");
    assert!(st.pseudo(div, PseudoElement::DetailsContent).is_none());
}

#[test]
fn details_content_cascades_author_display_background_and_margins() {
    let (d, details, _) = page(false, &["summary", "p"]);
    let st = styles(
        &d,
        "details::details-content { display: flex; background-color: #123456; \
         margin: 7px 8px 9px 10px; padding-left: 3px }",
    );
    let s = st.pseudo(details, PseudoElement::DetailsContent).unwrap();
    assert_eq!(s.display, Display::Flex);
    assert_eq!(s.background_color, Color::rgb(0x12, 0x34, 0x56));
    assert_eq!(
        (
            s.margin.top.clone(),
            s.margin.right.clone(),
            s.margin.bottom.clone(),
            s.margin.left.clone()
        ),
        (
            LengthPercentageAuto::Px(7.0),
            LengthPercentageAuto::Px(8.0),
            LengthPercentageAuto::Px(9.0),
            LengthPercentageAuto::Px(10.0)
        )
    );
    assert_eq!(s.padding.left, LengthPercentage::Px(3.0));
    // An author display replaces the UA block; a closed details still hides only through
    // the UA content-visibility unless the author changes it.
    let st = styles(&d, "details::details-content { display: none }");
    assert_eq!(
        st.pseudo(details, PseudoElement::DetailsContent)
            .unwrap()
            .display,
        Display::None
    );
}

#[test]
fn details_content_inherits_from_details_and_resolves_custom_properties() {
    let (d, details, _) = page(true, &["summary", "p"]);
    let st = styles(
        &d,
        "details { color: #112233; font-size: 21px; --slot: 4px } \
         details::details-content { padding-left: var(--slot); --own: #445566; \
         background-color: var(--own) } \
         details[open]::details-content { color: #abcdef }",
    );
    let s = st.pseudo(details, PseudoElement::DetailsContent).unwrap();
    assert_eq!(s.font_size, 21.0);
    assert_eq!(s.padding.left, LengthPercentage::Px(4.0));
    assert_eq!(s.background_color, Color::rgb(0x44, 0x55, 0x66));
    assert_eq!(s.color, Color::rgb(0xab, 0xcd, 0xef));
    // Without an author color it inherits the details element's color.
    let st = styles(
        &d,
        "details { color: #112233 } details::details-content { padding: 1px }",
    );
    let s = st.pseudo(details, PseudoElement::DetailsContent).unwrap();
    assert_eq!(s.color, Color::rgb(0x11, 0x22, 0x33));
}

#[test]
fn details_content_rule_needs_the_pseudo_element_to_match() {
    let (d, details, _) = page(true, &["summary"]);
    // The selector is `::details-content`; a plain element selector does not reach it.
    let st = styles(&d, "details { background-color: #010203 }");
    let s = st.pseudo(details, PseudoElement::DetailsContent).unwrap();
    assert_ne!(s.background_color, Color::rgb(1, 2, 3));
    // `:not()` and attribute selectors work on the originating details element.
    let st = styles(
        &d,
        "details:not([open])::details-content { background-color: #010203 } \
         details[open]::details-content { background-color: #040506 }",
    );
    assert_eq!(
        st.pseudo(details, PseudoElement::DetailsContent)
            .unwrap()
            .background_color,
        Color::rgb(4, 5, 6)
    );
    // Single-colon `:details-content` is not a legacy pseudo-element.
    let bad = parse_stylesheet("details:details-content { color: red }", Origin::Author);
    assert_eq!(bad.rule_count(), 0, "single-colon form must be invalid");
}

#[test]
fn details_content_style_follows_open_changes_in_a_full_style() {
    let (mut d, details, _) = page(false, &["summary", "p"]);
    let s = styles(&d, "details::details-content { display: flex }");
    assert_eq!(
        s.pseudo(details, PseudoElement::DetailsContent)
            .unwrap()
            .content_visibility,
        ContentVisibility::Hidden
    );
    d.set_attribute(details, "open", "");
    let s = styles(&d, "details::details-content { display: flex }");
    assert_eq!(
        s.pseudo(details, PseudoElement::DetailsContent)
            .unwrap()
            .content_visibility,
        ContentVisibility::Visible
    );
}

#[test]
fn incremental_restyle_updates_details_content_like_a_full_style() {
    let (mut d, details, _) = page(false, &["summary", "p"]);
    d.enable_mutation_log();
    let author = parse_stylesheet(
        "details::details-content { background-color: #123456 } \
         details[open]::details-content { background-color: #abcdef; padding-left: 4px }",
        Origin::Author,
    );
    let sheets: Vec<&Stylesheet> = vec![user_agent_stylesheet(), &author];
    let vp = Viewport::default();
    let mut styled = compute_styles_with_containers(&d, &sheets, vp, &ContainerSizes::new());
    assert_eq!(
        styled
            .pseudo(details, PseudoElement::DetailsContent)
            .unwrap()
            .content_visibility,
        ContentVisibility::Hidden
    );
    d.set_attribute(details, "open", "");
    let batch = d.take_mutations();
    let roots = roots_from_mutations(&d, &batch).unwrap();
    restyle(&d, &sheets, vp, &mut styled, &roots).expect("incremental restyle");
    let full = compute_styles_with_containers(&d, &sheets, vp, &ContainerSizes::new());
    assert_eq!(styled.first_difference(&full, &d), None);
    let s = styled
        .pseudo(details, PseudoElement::DetailsContent)
        .unwrap();
    assert_eq!(s.content_visibility, ContentVisibility::Visible);
    assert_eq!(s.background_color, Color::rgb(0xab, 0xcd, 0xef));
    assert_eq!(s.padding.left, LengthPercentage::Px(4.0));
}
