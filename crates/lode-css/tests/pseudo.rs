//! `::before` / `::after` and `content` through the cascade.

use lode_css::*;
use lode_dom::{Attribute, Document, NodeId};

fn el(doc: &mut Document, parent: NodeId, name: &str, attrs: &[(&str, &str)]) -> NodeId {
    let a = attrs.iter().map(|(k, v)| Attribute::new(*k, *v)).collect();
    let n = doc.create_element(name, a);
    doc.append_child(parent, n).unwrap();
    n
}

/// html > body. Returns (doc, body).
fn skeleton() -> (Document, NodeId) {
    let mut d = Document::new();
    let root = d.root();
    let html = el(&mut d, root, "html", &[]);
    let body = el(&mut d, html, "body", &[]);
    (d, body)
}

fn author(css: &str) -> Stylesheet {
    parse_stylesheet(css, Origin::Author)
}

fn only(d: &Document, css: &str) -> StyledDocument {
    let s = author(css);
    compute_styles(d, &[&s])
}

fn px(v: f32) -> LengthPercentageAuto {
    LengthPercentageAuto::Px(v)
}

/// The text of a `content` made of strings only.
fn text(items: &Option<std::sync::Arc<[ContentItem]>>) -> Option<String> {
    items.as_ref().map(|c| {
        c.iter()
            .map(|i| match i {
                ContentItem::Text(t) => t.to_string(),
                other => panic!("not a string item: {other:?}"),
            })
            .collect()
    })
}

fn content_of(css: &str, which: PseudoElement) -> Option<String> {
    let (mut d, body) = skeleton();
    let p = el(&mut d, body, "p", &[("class", "x")]);
    let st = only(&d, css);
    st.pseudo(p, which).and_then(|s| text(&s.content))
}

#[test]
fn pseudo_element_boxes_need_a_string_content() {
    let b = PseudoElement::Before;
    assert_eq!(
        content_of("p::before { content: 'a' }", b).as_deref(),
        Some("a")
    );
    assert_eq!(
        content_of("p::before { content: '' }", b).as_deref(),
        Some("")
    );
    assert_eq!(
        content_of("p:before { content: \"x\" }", b).as_deref(),
        Some("x")
    );
    // Strings concatenate; CSS escapes are decoded by the tokenizer.
    assert_eq!(
        content_of("p::before { content: 'a' \"b\"'\\41 \\\\' }", b).as_deref(),
        Some("abA\\")
    );
    // No `content`, `normal` and `none` generate nothing.
    assert_eq!(content_of("p::before { color: red }", b), None);
    assert_eq!(content_of("p::before { content: normal }", b), None);
    assert_eq!(content_of("p::before { content: NONE }", b), None);
    assert_eq!(
        content_of("p::before { content: 'a'; content: none }", b),
        None
    );
    // `display: none` generates nothing either.
    assert_eq!(
        content_of("p::before { content: 'a'; display: none }", b),
        None
    );
    // The element itself is not affected, and `content` on it has no effect on its box.
    let (mut d, body) = skeleton();
    let p = el(&mut d, body, "p", &[]);
    let st = only(&d, "p { content: 'zz' } p::after { content: 'q' }");
    assert!(st.pseudo(p, PseudoElement::Before).is_none());
    assert_eq!(
        text(&st.pseudo(p, PseudoElement::After).unwrap().content).as_deref(),
        Some("q")
    );
}

#[test]
fn single_url_content_has_a_distinct_image_item() {
    let (mut d, body) = skeleton();
    let p = el(&mut d, body, "p", &[]);
    for value in ["url(x.png)", "url('x.png')"] {
        let st = only(&d, &format!("p::before {{ content: {value} }}"));
        let style = st.pseudo(p, PseudoElement::Before).unwrap();
        assert_eq!(style.content_image().map(AsRef::as_ref), Some("x.png"));
    }
}

#[test]
fn invalid_content_values_drop_the_declaration() {
    let b = PseudoElement::Before;
    for bad in [
        "counter()",
        "counter(n, inherit)",
        "counter(n, decimal, x)",
        "counter(none)",
        "counters(n)",
        "counters(n, 5)",
        "counters(n, '.', default)",
        "attr()",
        "attr(ns||title)",
        "open-quotes",
        "'a' none",
        "none 'a'",
        "normal normal",
        "a",
        "1",
        "'a', 'b'",
    ] {
        let css = format!("p::before {{ content: 'ok'; content: {bad} }}");
        // The invalid declaration is dropped, so the earlier valid one stays.
        assert_eq!(content_of(&css, b).as_deref(), Some("ok"), "{bad}");
    }
    let s = author("p::before { content: ; content: counter(a, default) }");
    assert_eq!(s.diagnostics().len(), 2, "{:?}", s.diagnostics());
}

#[test]
fn pseudo_elements_inherit_from_their_element() {
    let (mut d, body) = skeleton();
    let p = el(&mut d, body, "p", &[("class", "x")]);
    let st = only(
        &d,
        "p { color: #123456; font-size: 20px; width: 50px; border: 1px solid red } \
         p::before { content: 'a' } p::after { content: 'b'; font-size: 10px; color: #654321 }",
    );
    let e = st.get(p).unwrap();
    let b = st.pseudo(p, PseudoElement::Before).unwrap();
    // Inherited properties come from the element, the others are initial.
    assert_eq!(b.color, Color::rgb(0x12, 0x34, 0x56));
    assert_eq!(b.font_size, 20.0);
    assert_eq!(b.width, LengthPercentageAuto::Auto);
    assert_eq!(b.border_width.top, 0.0);
    assert_eq!(b.display, Display::Inline);
    let a = st.pseudo(p, PseudoElement::After).unwrap();
    assert_eq!(a.color, Color::rgb(0x65, 0x43, 0x21));
    assert_eq!(a.font_size, 10.0);
    // `content` is not inherited.
    assert_eq!(e.content, None);
}

#[test]
fn pseudo_element_cascade_and_specificity() {
    let (mut d, body) = skeleton();
    let p = el(&mut d, body, "p", &[("class", "x")]);
    let st = only(
        &d,
        "p::before { content: 'a'; color: #010101 } \
         .x::before { color: #020202 } \
         p.x:before { color: #030303 } \
         p::before { color: #040404 } \
         p::before { color: #050505 !important } \
         p { color: #060606 } \
         p::after { content: 'z' } .none::after { content: 'no' }",
    );
    let b = st.pseudo(p, PseudoElement::Before).unwrap();
    assert_eq!(b.color, Color::rgb(5, 5, 5));
    // `p::before` does not style the element; its `color` rule is the element's.
    assert_eq!(st.get(p).unwrap().color, Color::rgb(6, 6, 6));
    assert_eq!(
        text(&st.pseudo(p, PseudoElement::After).unwrap().content).as_deref(),
        Some("z")
    );
    // Specificity decides between pseudo-element rules (class beats type).
    let st = only(
        &d,
        "p.x::before { content: 'a'; color: #010101 } .x::before { color: #020202 } \
         p::before { color: #030303 }",
    );
    assert_eq!(
        st.pseudo(p, PseudoElement::Before).unwrap().color,
        Color::rgb(1, 1, 1)
    );
}

#[test]
fn pseudo_element_selectors_use_the_originating_elements_context() {
    let (mut d, body) = skeleton();
    let div = el(&mut d, body, "div", &[("id", "a")]);
    let p1 = el(&mut d, div, "p", &[]);
    let p2 = el(&mut d, div, "p", &[]);
    let st = only(
        &d,
        "#a > p:first-child::before { content: 'f' } div p + p:after { content: 'l' }",
    );
    assert!(st.pseudo(p1, PseudoElement::Before).is_some());
    assert!(st.pseudo(p1, PseudoElement::After).is_none());
    assert!(st.pseudo(p2, PseudoElement::Before).is_none());
    assert!(st.pseudo(p2, PseudoElement::After).is_some());
    assert!(st.pseudo(div, PseudoElement::Before).is_none());
}

#[test]
fn pseudo_element_selectors_do_not_style_elements() {
    let (mut d, body) = skeleton();
    let p = el(&mut d, body, "p", &[]);
    let st = only(&d, "p::before { width: 7px } ::after { height: 8px }");
    let e = st.get(p).unwrap();
    assert_eq!(e.width, LengthPercentageAuto::Auto);
    assert_eq!(e.height, LengthPercentageAuto::Auto);
}

#[test]
fn unsupported_pseudo_element_rules_are_dropped() {
    let s = author("p::cues { color: red } p::before b { color: red } p::before { content: 'a' }");
    assert_eq!(s.rule_count(), 1);
    assert_eq!(s.diagnostics().len(), 2, "{:?}", s.diagnostics());
}

#[test]
fn content_strings_are_capped_and_cut_at_a_character_boundary() {
    let long = "é".repeat(MAX_CONTENT_BYTES);
    let text = content_of(
        &format!("p::before {{ content: '{long}' 'tail' }}"),
        PseudoElement::Before,
    )
    .unwrap();
    assert_eq!(text.len(), MAX_CONTENT_BYTES);
    assert!(text.chars().all(|c| c == 'é'));
    // The document-wide budget: pseudo-elements past it generate no box.
    let (mut d, body) = skeleton();
    let text = "a".repeat(MAX_CONTENT_BYTES - 1);
    let ps: Vec<NodeId> = (0..80).map(|_| el(&mut d, body, "p", &[])).collect();
    let st = only(&d, &format!("p::before {{ content: '{text}' }}"));
    let n = ps
        .iter()
        .filter(|&&p| st.pseudo(p, PseudoElement::Before).is_some())
        .count();
    assert_eq!(n, (4 << 20) / (MAX_CONTENT_BYTES - 1));
    assert!(n < 80);
}

#[test]
fn content_with_var_and_custom_properties_on_the_pseudo_element() {
    let (mut d, body) = skeleton();
    let p = el(&mut d, body, "p", &[]);
    let st = only(
        &d,
        "p { --s: 'hi' } p::before { content: var(--s) ' there'; --c: #0a0b0c; color: var(--c) } \
         p::after { content: var(--missing) }",
    );
    let b = st.pseudo(p, PseudoElement::Before).unwrap();
    assert_eq!(text(&b.content).as_deref(), Some("hi there"));
    assert_eq!(b.color, Color::rgb(10, 11, 12));
    assert!(st.pseudo(p, PseudoElement::After).is_none());
}

#[test]
fn supports_selector_accepts_the_pseudo_elements() {
    let s = author(
        "@supports selector(::before) { p { width: 1px } } \
         @supports selector(a::after) { p { height: 2px } } \
         @supports selector(p:before) { p { margin-top: 3px } } \
         @supports selector(::placeholder) { p { margin-left: 9px } } \
         @supports selector(input::placeholder) { p { padding-top: 4px } } \
         @supports selector(p:placeholder) { p { padding-left: 5px } } \
         @supports selector(input::file-selector-button) { p { padding-right: 6px } } \
         @supports selector(input::file-selector-button:hover) { p { padding-bottom: 7px } } \
         @supports selector(p:file-selector-button) { p { padding-left: 8px } } \
         @supports selector(a::before b) { p { margin-right: 9px } }",
    );
    let (mut d, body) = skeleton();
    let p = el(&mut d, body, "p", &[]);
    let st = compute_styles(&d, &[&s]);
    let c = st.get(p).unwrap();
    assert_eq!(c.width, px(1.0));
    assert_eq!(c.height, px(2.0));
    assert_eq!(c.margin.top, px(3.0));
    assert_eq!(c.margin.left, px(9.0));
    assert_eq!(c.margin.right, px(0.0));
    assert_eq!(c.padding.top, LengthPercentage::Px(4.0));
    assert_eq!(c.padding.right, LengthPercentage::Px(6.0));
    assert_eq!(c.padding.bottom, LengthPercentage::Px(7.0));
    // The single-colon form is not valid for `::placeholder` or `::file-selector-button`.
    assert_eq!(c.padding.left, LengthPercentage::Px(0.0));
}

#[test]
fn target_text_is_a_highlight_pseudo_element() {
    let (mut d, body) = skeleton();
    let p = el(&mut d, body, "p", &[("class", "x")]);
    let child = el(&mut d, p, "span", &[]);
    let s = author(
        "::target-text { color: red; background-color: #00ff00; \
         text-decoration: underline blue; text-shadow: 1px 1px black; width: 99px } \
         .x::target-text { background-color: blue }",
    );
    let st = compute_styles(&d, &[&s]);
    let mark = st.target_text_style(p).expect("target-text style");
    assert_eq!(mark.background, Some(Color::rgb(0, 0, 255)));
    assert_eq!(mark.color, Some(Color::rgb(255, 0, 0)));
    assert!(mark.decoration.is_some());
    assert!(mark.shadows.is_some());
    assert_eq!(st.get(p).unwrap().width, LengthPercentageAuto::Auto);
    assert_eq!(st.get(p).unwrap().color, Color::rgb(0, 0, 0));
    let child_mark = st.target_text_style(child).expect("universal target-text");
    assert_eq!(child_mark.background, Some(Color::rgb(0, 255, 0)));
    // Only the double-colon form is valid, and a target-text rule selects no box of its own.
    let s = author(
        "p:target-text { color: red } p::target-text b { color: red } p::target-text { color: lime }",
    );
    assert_eq!(s.rule_count(), 1);
    assert_eq!(s.diagnostics().len(), 2, "{:?}", s.diagnostics());
    // `@supports selector()` knows the pseudo-element.
    let (mut d, body) = skeleton();
    let p = el(&mut d, body, "p", &[]);
    let s = author("@supports selector(::target-text) { p { width: 4px } }");
    assert_eq!(compute_styles(&d, &[&s]).get(p).unwrap().width, px(4.0));
}

#[test]
fn placeholder_applies_to_text_fields_and_textareas() {
    let (mut d, body) = skeleton();
    let text = el(&mut d, body, "input", &[("placeholder", "Name")]);
    let password = el(&mut d, body, "input", &[("type", "password")]);
    let checkbox = el(&mut d, body, "input", &[("type", "checkbox")]);
    let area = el(&mut d, body, "textarea", &[]);
    let div = el(&mut d, body, "div", &[]);
    let select = el(&mut d, body, "select", &[]);
    let sheet = author(
        "input::placeholder { color: red; font-size: 30px; opacity: 0.5 } \
         textarea::placeholder { color: blue }",
    );
    // With the UA sheet, the default placeholder colour stays with the UA rule.
    let ua = user_agent_stylesheet();
    let st = compute_styles(&d, &[ua, &sheet]);
    let p = st.placeholder_style(text).unwrap();
    assert_eq!(p.color, Color::rgb(255, 0, 0));
    assert_eq!(p.font_size, 30.0);
    assert_eq!(p.opacity, 0.5);
    let p = st.placeholder_style(password).unwrap();
    assert_eq!(p.color, Color::rgb(255, 0, 0));
    let p = st.placeholder_style(area).unwrap();
    assert_eq!(p.color, Color::rgb(0, 0, 255));
    // `::placeholder` does not exist on other controls or elements.
    assert!(st.placeholder_style(checkbox).is_none());
    assert!(st.placeholder_style(div).is_none());
    assert!(st.placeholder_style(select).is_none());
    // Without author rules, the UA default is the grey used before.
    let st = compute_styles(&d, &[ua]);
    let p = st.placeholder_style(text).unwrap();
    assert_eq!(p.color, Color::rgb(117, 117, 117));
    assert_eq!(
        st.placeholder_style(area).unwrap().color,
        Color::rgb(117, 117, 117)
    );
    assert!(st.placeholder_style(div).is_none());
}

#[test]
fn placeholder_inherits_from_the_control_and_ignores_other_properties() {
    let (mut d, body) = skeleton();
    let input = el(&mut d, body, "input", &[("placeholder", "x")]);
    let st = only(
        &d,
        "input { color: #102030; font-size: 20px; font-family: serif; text-transform: uppercase } \
         input::placeholder { font-weight: bold; width: 200px; margin-top: 12px; \
           background: red; text-transform: lowercase }",
    );
    let p = st.placeholder_style(input).unwrap();
    // Colour and font size inherit from the control.
    assert_eq!(p.color, Color::rgb(0x10, 0x20, 0x30));
    assert_eq!(p.font_size, 20.0);
    assert_eq!(p.text_transform, TextTransform::Lowercase);
    // Font and background properties apply, sizing and margins do not.
    assert_eq!(p.font_weight, 700);
    assert_eq!(p.width, LengthPercentageAuto::Auto);
    assert_eq!(p.margin.top, px(0.0));
    assert_eq!(p.background_color, Color::rgb(255, 0, 0));
}

#[test]
fn placeholder_uses_variables_and_custom_properties() {
    let (mut d, body) = skeleton();
    let input = el(&mut d, body, "input", &[("placeholder", "x")]);
    let st = only(
        &d,
        "input { --c: #0a0b0c } \
         input::placeholder { --c: #0d0e0f; color: var(--c); font-size: 1.5em }",
    );
    let p = st.placeholder_style(input).unwrap();
    assert_eq!(p.color, Color::rgb(13, 14, 15));
    assert_eq!(p.font_size, 16.0 * 1.5);
}

#[test]
fn content_mixes_images_and_text_and_takes_an_alternative_text() {
    let content = |value: &str| {
        let (mut d, body) = skeleton();
        let p = el(&mut d, body, "p", &[]);
        let css = format!("p::before{{content:{value}}}");
        let sheet = parse_stylesheet(&css, Origin::Author);
        let styles = compute_styles(&d, &[&sheet]);
        styles
            .pseudo(p, PseudoElement::Before)
            .and_then(|s| s.content.as_ref().map(|c| c.len()))
    };
    assert_eq!(content("url(a.png) 'x' 'y' url(b.png)"), Some(3));
    assert_eq!(content("url(x.png) 'text'"), Some(2));
    assert_eq!(content("url('x.png') url(y.png)"), Some(2));
    assert_eq!(content("url(a.png) / 'alt' attr(title)"), Some(1));
    assert_eq!(content("'x' image-set(url(a.png) 1x) / ''"), Some(2));
    for invalid in [
        "url(a.png) /",
        "/ 'alt'",
        "url(a.png) / url(b.png)",
        "url(a.png) / 'a' / 'b'",
        "url(a.png) / open-quote",
        "url(a.png) none",
        "url(a.png), url(b.png)",
    ] {
        assert_eq!(content(invalid), None, "{invalid}");
    }
}

#[test]
fn content_gradients_are_computed_gradient_images() {
    let (mut d, body) = skeleton();
    let p = el(&mut d, body, "p", &[]);
    let gradient = |value: &str| {
        let css = format!("p{{font-size:10px;color:#123456}}p::before{{content:{value}}}");
        let st = only(&d, &css);
        let before = st.pseudo(p, PseudoElement::Before)?;
        match before.content.as_deref() {
            Some([ContentItem::Gradient(g)]) => Some(g.clone()),
            _ => None,
        }
    };
    let g = gradient("linear-gradient(to right, currentcolor 1em, blue 50%)").unwrap();
    assert_eq!(g.kind, GradientKind::Linear(GradientDirection::Angle(90.0)));
    assert_eq!(
        g.items[0],
        GradientItem::Stop {
            color: Color::rgb(0x12, 0x34, 0x56),
            position: Some(GradientPosition::Px(10.0)),
        }
    );
    assert_eq!(
        g.items[1],
        GradientItem::Stop {
            color: Color::rgb(0, 0, 255),
            position: Some(GradientPosition::Percent(50.0)),
        }
    );
    for value in [
        "radial-gradient(circle, red, blue)",
        "conic-gradient(red, blue)",
        "repeating-linear-gradient(red, blue 10px)",
        "repeating-radial-gradient(circle, red, blue)",
        "repeating-conic-gradient(red, blue)",
    ] {
        assert!(gradient(value).is_some(), "{value}");
    }
    // The computed value serializes like a background gradient.
    let st = only(
        &d,
        "p::before{content:linear-gradient(to right,red,blue 50%)}",
    );
    assert_eq!(
        computed_property_value(
            st.pseudo(p, PseudoElement::Before).unwrap(),
            "content",
            None
        )
        .as_deref(),
        Some("linear-gradient(90deg, rgb(255, 0, 0), rgb(0, 0, 255) 50%)")
    );
    // Mixed with text and images; the alternative text after `/` is dropped.
    let st = only(
        &d,
        "p::before{content:'a' linear-gradient(red, blue) url(x.png) / 'alt'}",
    );
    let items = st
        .pseudo(p, PseudoElement::Before)
        .unwrap()
        .content
        .clone()
        .unwrap();
    assert_eq!(items.len(), 3);
    assert!(matches!(items[1], ContentItem::Gradient(_)));
    // An invalid gradient invalidates the declaration, and gradients are not alternative text.
    for bad in [
        "linear-gradient(red)",
        "linear-gradient(red, blue) 1",
        "linear-gradient(red, blue) / linear-gradient(blue, red)",
    ] {
        let css = format!("p::before{{content:'ok';content:{bad}}}");
        assert_eq!(
            content_of(&css, PseudoElement::Before).as_deref(),
            Some("ok"),
            "{bad}"
        );
    }
    // Stops keep the gradient parser's cap.
    let stops: Vec<&str> = vec!["red"; MAX_GRADIENT_STOPS + 1];
    let many = format!("linear-gradient({})", stops.join(","));
    let css = format!("p::before{{content:'ok';content:{many}}}");
    assert_eq!(
        content_of(&css, PseudoElement::Before).as_deref(),
        Some("ok")
    );
    let stops: Vec<&str> = vec!["red"; MAX_GRADIENT_STOPS];
    let most = format!("linear-gradient({})", stops.join(","));
    let css = format!("p::before{{content:{most}}}");
    let st = only(&d, &css);
    assert!(
        st.pseudo(p, PseudoElement::Before)
            .and_then(|s| s.content.clone())
            .is_some()
    );
    // `light-dark()` resolves against the used colour scheme like a background gradient.
    let st = only(
        &d,
        "p{color-scheme:dark}p::before{content:linear-gradient(light-dark(red, blue), green)}",
    );
    match st
        .pseudo(p, PseudoElement::Before)
        .unwrap()
        .content
        .as_deref()
    {
        Some([ContentItem::Gradient(g)]) => assert_eq!(
            g.items[0],
            GradientItem::Stop {
                color: Color::rgb(0, 0, 255),
                position: None,
            }
        ),
        _ => panic!("not a gradient"),
    }
}

#[test]
fn pseudo_attributes_substitute_before_content_validation() {
    let before = PseudoElement::Before;
    assert_eq!(
        content_of("p::before{content:attr(title, 'x')}", before).as_deref(),
        Some("x")
    );
    for value in ["attr(title string)", "attr(title, string)"] {
        let css = format!("p::before{{content:'ok';content:{value}}}");
        assert_eq!(content_of(&css, before), None, "{value}");
    }
}

// `::file-selector-button` (CSS Pseudo-Elements 4 §3.5): the button of an `<input type=file>`.
#[test]
fn file_selector_button_applies_to_file_inputs_only() {
    let (mut d, body) = skeleton();
    let file = el(&mut d, body, "input", &[("type", "file")]);
    let text = el(&mut d, body, "input", &[]);
    let div = el(&mut d, body, "div", &[]);
    let button = el(&mut d, body, "button", &[]);
    let sheet = author(
        "input::file-selector-button { color: red; background: #010203; padding: 4px 8px; \
         border: 3px solid #112233; border-radius: 5px; font-size: 18px }",
    );
    let ua = user_agent_stylesheet();
    let st = compute_styles(&d, &[ua, &sheet]);
    let b = st.file_selector_button_style(file).unwrap();
    assert_eq!(b.color, Color::rgb(255, 0, 0));
    assert_eq!(b.background_color, Color::rgb(1, 2, 3));
    assert_eq!(b.padding.top, LengthPercentage::Px(4.0));
    assert_eq!(b.padding.left, LengthPercentage::Px(8.0));
    assert_eq!(b.border_width.top, 3.0);
    assert_eq!(b.border_style.top, BorderStyle::Solid);
    assert_eq!(b.border_color.top, Color::rgb(0x11, 0x22, 0x33));
    assert_eq!(
        b.border_radius.top_left.horizontal,
        LengthPercentage::Px(5.0)
    );
    assert_eq!(b.font_size, 18.0);
    // The pseudo-element exists only on HTML file inputs.
    assert!(st.file_selector_button_style(text).is_none());
    assert!(st.file_selector_button_style(div).is_none());
    assert!(st.file_selector_button_style(button).is_none());
    // Without author rules the UA sheet gives the button its default look.
    let st = compute_styles(&d, &[ua]);
    let b = st.file_selector_button_style(file).unwrap();
    assert_eq!(b.display, Display::InlineBlock);
    assert_eq!(b.padding.top, LengthPercentage::Px(1.0));
    assert_eq!(b.padding.left, LengthPercentage::Px(6.0));
    assert_eq!(b.border_width.top, 2.0);
    assert_eq!(b.border_style.top, BorderStyle::Outset);
    assert_eq!(b.background_color, Color::rgb(239, 239, 239));
    assert_eq!(b.color, Color::rgb(0, 0, 0));
    assert_eq!(b.margin.right, LengthPercentageAuto::Px(4.0));
    assert_eq!(
        st.pseudo(file, PseudoElement::FileSelectorButton)
            .unwrap()
            .display,
        Display::InlineBlock
    );
}

#[test]
fn file_selector_button_inherits_and_resolves_variables() {
    let (mut d, body) = skeleton();
    let file = el(&mut d, body, "input", &[("type", "file")]);
    let st = only(
        &d,
        "input { color: #102030; font-size: 20px; --c: #0d0e0f } \
         input::file-selector-button { --c: #445566; background-color: var(--c); \
           border-color: currentColor; padding-left: 2em }",
    );
    let b = st.file_selector_button_style(file).unwrap();
    assert_eq!(b.color, Color::rgb(0x10, 0x20, 0x30));
    assert_eq!(b.font_size, 20.0);
    assert_eq!(b.background_color, Color::rgb(0x44, 0x55, 0x66));
    assert_eq!(b.border_color.top, Color::rgb(0x10, 0x20, 0x30));
    assert_eq!(b.padding.left, LengthPercentage::Px(40.0));
}

#[test]
fn file_selector_button_matches_pseudo_classes_of_the_input() {
    let (mut d, body) = skeleton();
    let file = el(&mut d, body, "input", &[("type", "file")]);
    let disabled = el(&mut d, body, "input", &[("type", "file"), ("disabled", "")]);
    let ua = user_agent_stylesheet();
    // The UA sheet greys the button of a disabled input.
    let st = compute_styles(&d, &[ua]);
    let b = st.file_selector_button_style(disabled).unwrap();
    assert_eq!(
        b.color,
        Color {
            r: 16,
            g: 16,
            b: 16,
            a: 77
        }
    );
    assert_eq!(
        st.file_selector_button_style(file).unwrap().color,
        Color::rgb(0, 0, 0)
    );
    // Author rules on pseudo-classes of the input override it.
    let sheet = author(
        "input:disabled::file-selector-button { color: red } \
         input::file-selector-button:hover { background-color: #00ff00 }",
    );
    let st = compute_styles(&d, &[ua, &sheet]);
    assert_eq!(
        st.file_selector_button_style(disabled).unwrap().color,
        Color::rgb(255, 0, 0)
    );
    d.set_hover(Some(file));
    let st = compute_styles(&d, &[user_agent_stylesheet(), &sheet]);
    assert_eq!(
        st.file_selector_button_style(file)
            .unwrap()
            .background_color,
        Color::rgb(0, 255, 0)
    );
    d.set_hover(None);
    let st = compute_styles(&d, &[user_agent_stylesheet(), &sheet]);
    assert_eq!(
        st.file_selector_button_style(file)
            .unwrap()
            .background_color,
        Color::rgb(239, 239, 239)
    );
}

#[test]
fn hostile_file_selector_button_selectors_are_bounded() {
    let (mut d, body) = skeleton();
    let file = el(&mut d, body, "input", &[("type", "file")]);
    let long = format!(
        "input::file-selector-button{} {{ color: #010203 }}",
        ":hover".repeat(20_000)
    );
    let sheet = author(&long);
    let st = compute_styles(&d, &[user_agent_stylesheet(), &sheet]);
    // The selector does not match while the input is not hovered.
    assert_eq!(
        st.file_selector_button_style(file).unwrap().color,
        Color::rgb(0, 0, 0)
    );
    let rules = "input::file-selector-button { color: #010203 }".repeat(5_000);
    let sheet = author(&rules);
    d.set_hover(Some(file));
    let st = compute_styles(&d, &[user_agent_stylesheet(), &sheet]);
    assert_eq!(
        st.file_selector_button_style(file).unwrap().color,
        Color::rgb(1, 2, 3)
    );
}
