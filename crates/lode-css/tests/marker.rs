//! `::marker` through the cascade: which properties apply, specificity, inheritance and `content`.

use lode_css::*;
use lode_dom::{Attribute, Document, NodeId};

fn el(doc: &mut Document, parent: NodeId, name: &str, attrs: &[(&str, &str)]) -> NodeId {
    let a = attrs.iter().map(|(k, v)| Attribute::new(*k, *v)).collect();
    let n = doc.create_element(name, a);
    doc.append_child(parent, n).unwrap();
    n
}

/// html > body > ul > li. Returns (doc, ul, li).
fn page() -> (Document, NodeId, NodeId) {
    let mut d = Document::new();
    let root = d.root();
    let html = el(&mut d, root, "html", &[]);
    let body = el(&mut d, html, "body", &[]);
    let ul = el(&mut d, body, "ul", &[]);
    let li = el(&mut d, ul, "li", &[("class", "x")]);
    (d, ul, li)
}

fn styles(d: &Document, css: &str) -> StyledDocument {
    let s = parse_stylesheet(css, Origin::Author);
    compute_styles(d, &[user_agent_stylesheet(), &s])
}

fn marker(css: &str) -> Option<ComputedStyle> {
    let (d, _, li) = page();
    styles(&d, css).pseudo(li, PseudoElement::Marker).cloned()
}

#[test]
fn only_matching_list_items_get_a_marker_style() {
    assert!(marker("p { color: red }").is_none());
    assert!(marker("li::marker { color: red }").is_some());
    // A non-list-item element still gets a computed `::marker` style when a rule matches it
    // (CSS Lists 3 §3.1.1); only list items generate a marker box.
    let (mut d, ul, _) = page();
    let div = el(&mut d, ul, "div", &[]);
    let st = styles(&d, "::marker { color: red }");
    assert!(st.pseudo(div, PseudoElement::Marker).is_some());
    let st = styles(&d, "::marker { color: red } div { display: list-item }");
    assert!(st.pseudo(div, PseudoElement::Marker).is_some());
    // `ul::marker` selects no marker: a list is not a list item.
    assert!(marker("ul::marker { color: red }").is_none());
}

#[test]
fn allowed_properties_apply_and_the_rest_are_ignored() {
    let m = marker(
        "li::marker { color: #f00; font-size: 40px; font-weight: bold; font-style: italic;\
         white-space: pre; letter-spacing: 3px; text-transform: uppercase;\
         background-color: blue; width: 99px; margin-left: 10px; padding-top: 5px;\
         border-top-width: 4px; border-top-style: solid; opacity: 0.5; display: block;\
         text-align: center; text-indent: 7px; list-style-type: square }",
    )
    .unwrap();
    assert_eq!(m.color, Color::rgb(255, 0, 0));
    assert_eq!(m.font_size, 40.0);
    assert_eq!(m.font_weight, 700);
    assert_eq!(m.font_style, FontStyle::Italic);
    assert_eq!(m.white_space_collapse, WhiteSpace::Pre.collapse());
    let d = ComputedStyle::default();
    assert_eq!(m.background_color, d.background_color);
    assert_eq!(m.width, d.width);
    assert_eq!(m.margin, d.margin);
    assert_eq!(m.padding, d.padding);
    assert_eq!(m.border_width, d.border_width);
    assert_eq!(m.opacity, d.opacity);
    assert_eq!(m.display, d.display);
    assert_eq!(m.text_align, d.text_align);
    assert_eq!(m.text_indent, d.text_indent);
    assert_eq!(m.list_style_type, d.list_style_type);
}

#[test]
fn font_shorthand_applies_and_markers_inherit_from_the_item() {
    let m = marker("li { color: green; font-size: 30px } li::marker { font: italic 20px serif }")
        .unwrap();
    assert_eq!(m.font_size, 20.0);
    assert_eq!(m.font_style, FontStyle::Italic);
    // Color is not set on the marker: inherited from the list item.
    assert_eq!(m.color, Color::rgb(0, 128, 0));
    let m = marker("li { font-weight: bold } li::marker { color: red }").unwrap();
    assert_eq!(m.font_weight, 700);
}

#[test]
fn specificity_and_order_decide() {
    let m = marker("li::marker { color: red } .x::marker { color: blue }").unwrap();
    assert_eq!(m.color, Color::rgb(0, 0, 255));
    let m = marker("li.x::marker { color: red } li::marker { color: blue }").unwrap();
    assert_eq!(m.color, Color::rgb(255, 0, 0));
    let m = marker("li::marker { color: red } li::marker { color: blue }").unwrap();
    assert_eq!(m.color, Color::rgb(0, 0, 255));
    let m = marker("li::marker { color: red !important } .x::marker { color: blue }").unwrap();
    assert_eq!(m.color, Color::rgb(255, 0, 0));
}

#[test]
fn custom_properties_apply() {
    let m = marker("li { --c: red } li::marker { color: var(--c) }").unwrap();
    assert_eq!(m.color, Color::rgb(255, 0, 0));
    let m = marker("li::marker { --c: blue; color: var(--c) }").unwrap();
    assert_eq!(m.color, Color::rgb(0, 0, 255));
}

#[test]
fn content_values() {
    let c = |css: &str| marker(css).unwrap().content;
    assert_eq!(c("li::marker { content: normal }"), None);
    assert_eq!(c("li::marker { color: red }"), None);
    assert_eq!(c("li::marker { content: none }").as_deref(), Some(&[][..]));
    let items =
        c("li::marker { content: 'a' counter(list-item) counters(list-item, '.') }").unwrap();
    assert_eq!(items.len(), 3);
    assert_eq!(items[0], ContentItem::Text("a".into()));
    // The marker content is not inherited from the item's own `content`.
    assert_eq!(c("li { content: 'x' } li::marker { color: red }"), None);
    // `none` on `::before` still generates no box.
    let (d, _, li) = page();
    let st = styles(&d, "li::before { content: none }");
    assert!(st.pseudo(li, PseudoElement::Before).is_none());
}

#[test]
fn image_content_and_invalid_lists_in_marker() {
    let m = marker("li::marker { content: url(a.png); color: red }").unwrap();
    assert_eq!(m.content_image().map(AsRef::as_ref), Some("a.png"));
    let m = marker("li::marker { content: url(a.png) url(b.png) }").unwrap();
    assert_eq!(m.content.map(|c| c.len()), Some(2));
    let m = marker("li::marker { content: url(a.png) red; color: red }").unwrap();
    assert_eq!(m.content, None);
    assert_eq!(m.color, Color::rgb(255, 0, 0));
}

#[test]
fn marker_content_counts_against_the_generated_byte_cap() {
    let (mut d, ul, _) = page();
    for _ in 0..99 {
        el(&mut d, ul, "li", &[]);
    }
    // 100 items x 64 KiB (the per-string cap) would be 6.4 MiB: past the 4 MiB cap the rest keep the default marker.
    let big = "x".repeat(200 << 10);
    let st = styles(&d, &format!("li::marker {{ content: '{big}' }}"));
    let with_content = d
        .descendants(d.root())
        .filter(|&n| {
            st.pseudo(n, PseudoElement::Marker)
                .is_some_and(|m| m.content.is_some())
        })
        .count();
    assert!(with_content > 0 && with_content < 100, "{with_content}");
}

#[test]
fn text_and_animation_properties_supported_by_marker_apply() {
    let m = marker(
        "li::marker { line-height: 50px; text-combine-upright: all; unicode-bidi: plaintext;\
         direction: rtl; quotes: '\"«\" \"»\"'; hyphens: none; word-break: break-word;\
         overflow-wrap: anywhere; tab-size: 10px; line-break: anywhere;\
         text-decoration-skip-ink: none; text-emphasis: dot rgb(0, 255, 0);\
         text-shadow: rgb(0, 255, 0) 1px 2px 3px; cursor: move;\
         animation-composition: add; animation-timeline: scroll();\
         animation-range-start: contain 10px; animation-range-end: cover 20px }",
    )
    .unwrap();
    assert_eq!(m.line_height, LineHeight::Px(50.0));
    assert_eq!(m.text_combine_upright, TextCombineUpright::All);
    assert_eq!(m.unicode_bidi, UnicodeBidi::Plaintext);
    assert_eq!(m.direction, Direction::Rtl);
    assert_eq!(m.hyphens, Hyphens::None);
    assert_eq!(m.word_break, WordBreak::BreakWord);
    assert_eq!(m.overflow_wrap, OverflowWrap::Anywhere);
    assert_eq!(m.tab_size, TabSize::Length(10.0));
    assert_eq!(m.line_break, LineBreak::Anywhere);
    assert_eq!(m.text_decoration_skip_ink, TextDecorationSkipInk::None);
    assert_eq!(m.cursor, Cursor::Move);
    assert!(!m.text_shadow.is_empty());
    assert!(m.animation.is_some());
}

#[test]
fn unsupported_inherited_properties_are_initial_and_defaults_apply() {
    let (d, _, li) = page();
    let st = styles(
        &d,
        "li { text-indent: 10px; text-align: center; list-style-type: decimal;\
         text-transform: lowercase } li::marker { color: red }",
    );
    let m = st.pseudo(li, PseudoElement::Marker).unwrap();
    let init = ComputedStyle::default();
    assert_eq!(m.text_indent, init.text_indent);
    assert_eq!(m.text_align, init.text_align);
    assert_eq!(m.list_style_type, init.list_style_type);
    // The user-agent defaults of CSS Lists 3 §3.1.1.
    assert_eq!(m.unicode_bidi, UnicodeBidi::Isolate);
    assert_eq!(m.text_transform, TextTransform::None);
    assert_eq!(m.white_space_collapse, WhiteSpaceCollapse::Preserve);
    assert_eq!(m.text_wrap_mode, TextWrapMode::Nowrap);
    // Supported inherited properties still come from the list item.
    assert_eq!(m.color, Color::rgb(255, 0, 0));

    let fallback = marker_default_style(st.get(li).unwrap());
    assert_eq!(fallback.unicode_bidi, UnicodeBidi::Isolate);
    assert_eq!(fallback.text_transform, TextTransform::None);
    assert_eq!(fallback.white_space_collapse, WhiteSpaceCollapse::Preserve);
    assert_eq!(fallback.text_indent, init.text_indent);
    assert_eq!(fallback.font_size, st.get(li).unwrap().font_size);
}

#[test]
fn all_revert_on_marker_matches_the_default_style() {
    let (d, _, li) = page();
    let st = styles(
        &d,
        "li { color: green; font-size: 20px; text-indent: 5px; --c: blue }\
         li::marker { all: revert }",
    );
    let reverted = st.pseudo(li, PseudoElement::Marker).unwrap();
    let default = marker_default_style(st.get(li).unwrap());
    assert_eq!(reverted, &default);
}
