//! Ruby display types, `ruby-position` and `ruby-align`, and the user-agent rules for the HTML
//! ruby elements (`<ruby>`, `<rb>`, `<rt>`, `<rtc>`, `<rp>`).

use lode_css::*;
use lode_dom::{Attribute, Document, NodeId};

fn el(doc: &mut Document, parent: NodeId, name: &str, attrs: &[(&str, &str)]) -> NodeId {
    let a = attrs.iter().map(|(k, v)| Attribute::new(*k, *v)).collect();
    let n = doc.create_element(name, a);
    doc.append_child(parent, n).unwrap();
    n
}

fn one(decl: &str) -> ComputedStyle {
    let mut d = Document::new();
    let root = d.root();
    let html = el(&mut d, root, "html", &[]);
    let body = el(&mut d, html, "body", &[]);
    let n = el(&mut d, body, "div", &[("style", decl)]);
    compute_styles(&d, &[]).get(n).unwrap().clone()
}

#[test]
fn display_ruby_types_parse_serialize_and_blockify() {
    for (css, display, text) in [
        ("ruby", Display::Ruby, "ruby"),
        ("ruby-base", Display::RubyBase, "ruby-base"),
        ("ruby-text", Display::RubyText, "ruby-text"),
        (
            "ruby-base-container",
            Display::RubyBaseContainer,
            "ruby-base-container",
        ),
        (
            "ruby-text-container",
            Display::RubyTextContainer,
            "ruby-text-container",
        ),
    ] {
        let s = one(&format!("display: {css}"));
        assert_eq!(s.display, display, "{css}");
        assert_eq!(
            computed_property_value(&s, "display", None).as_deref(),
            Some(text),
            "{css}"
        );
        // Out-of-flow ruby boxes are blockified.
        let abs = one(&format!("display: {css}; position: absolute"));
        assert_eq!(abs.display, Display::Block, "{css} absolute");
    }
    for text in ["inline ruby", "ruby inline"] {
        assert_eq!(one(&format!("display:{text}")).display, Display::Ruby);
    }
    // Invalid values and unsupported block ruby are ignored.
    for bad in [
        "ruby foo",
        "block ruby",
        "inline ruby ruby",
        "ruby ruby",
        "ruby-base ruby-text",
        "",
    ] {
        let s = one(&format!("display: block; display: {bad}"));
        assert_eq!(s.display, Display::Block, "{bad}");
    }
}

#[test]
fn ruby_position_and_align_parse_inherit_and_serialize() {
    let s = one("");
    assert_eq!(s.ruby_position, RubyPosition::Over);
    assert_eq!(s.ruby_align, RubyAlign::SpaceAround);
    for (css, value) in [
        ("over", RubyPosition::Over),
        ("under", RubyPosition::Under),
        ("alternate", RubyPosition::Alternate),
        ("inter-character", RubyPosition::InterCharacter),
    ] {
        let s = one(&format!("ruby-position: {css}"));
        assert_eq!(s.ruby_position, value, "{css}");
        assert_eq!(
            computed_property_value(&s, "ruby-position", None).as_deref(),
            Some(css)
        );
    }
    for (css, value) in [
        ("start", RubyAlign::Start),
        ("center", RubyAlign::Center),
        ("space-between", RubyAlign::SpaceBetween),
        ("space-around", RubyAlign::SpaceAround),
    ] {
        let s = one(&format!("ruby-align: {css}"));
        assert_eq!(s.ruby_align, value, "{css}");
        assert_eq!(
            computed_property_value(&s, "ruby-align", None).as_deref(),
            Some(css)
        );
    }
    for bad in ["", "left", "under over", "before", "over under"] {
        let s = one(&format!("ruby-position: under; ruby-position: {bad}"));
        assert_eq!(s.ruby_position, RubyPosition::Under, "{bad}");
    }
    for bad in [
        "",
        "justify",
        "left",
        "space even",
        "start center",
        "normal",
    ] {
        let s = one(&format!("ruby-align: center; ruby-align: {bad}"));
        assert_eq!(s.ruby_align, RubyAlign::Center, "{bad}");
    }
    // Both are inherited.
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
            "ruby-position: alternate; ruby-align: space-between",
        )],
    );
    let inner = el(&mut d, outer, "span", &[]);
    let reset = el(
        &mut d,
        outer,
        "span",
        &[("style", "ruby-position: initial; ruby-align: initial")],
    );
    let st = compute_styles(&d, &[]);
    assert_eq!(
        st.get(inner).unwrap().ruby_position,
        RubyPosition::Alternate
    );
    assert_eq!(st.get(inner).unwrap().ruby_align, RubyAlign::SpaceBetween);
    assert_eq!(st.get(reset).unwrap().ruby_position, RubyPosition::Over);
    assert_eq!(st.get(reset).unwrap().ruby_align, RubyAlign::SpaceAround);
}

#[test]
fn ua_rules_style_the_html_ruby_elements() {
    let mut d = Document::new();
    let root = d.root();
    let html = el(&mut d, root, "html", &[]);
    let body = el(&mut d, html, "body", &[]);
    let ruby = el(&mut d, body, "ruby", &[]);
    let rb = el(&mut d, ruby, "rb", &[]);
    let rt = el(&mut d, ruby, "rt", &[]);
    let rtc = el(&mut d, ruby, "rtc", &[]);
    let rp = el(&mut d, ruby, "rp", &[]);
    let ua = user_agent_stylesheet();
    let styled = compute_styles(&d, &[ua]);
    assert_eq!(styled.get(ruby).unwrap().display, Display::Ruby);
    assert_eq!(styled.get(rb).unwrap().display, Display::RubyBase);
    assert_eq!(styled.get(rt).unwrap().display, Display::RubyText);
    assert_eq!(styled.get(rtc).unwrap().display, Display::RubyTextContainer);
    assert_eq!(styled.get(rp).unwrap().display, Display::None);
    // The annotation is half the base font size with normal line height (the base is 16px).
    let rt = styled.get(rt).unwrap();
    assert_eq!(rt.font_size, 8.0);
    assert_eq!(rt.line_height, LineHeight::Normal);
}

#[test]
fn supports_and_hostile_values_are_bounded() {
    let width = |q: &str| {
        let mut d = Document::new();
        let root = d.root();
        let html = el(&mut d, root, "html", &[]);
        let body = el(&mut d, html, "body", &[]);
        let p = el(&mut d, body, "p", &[]);
        let sheet = parse_stylesheet(
            &format!("p {{ width: 1px }} @supports {q} {{ p {{ width: 2px }} }}"),
            Origin::Author,
        );
        compute_styles(&d, &[&sheet]).get(p).unwrap().width.clone()
    };
    for q in [
        "(display: ruby)",
        "(display: ruby-base)",
        "(display: ruby-text-container)",
        "(ruby-position: over)",
        "(ruby-position: inter-character)",
        "(ruby-align: space-between)",
    ] {
        assert_eq!(width(q), LengthPercentageAuto::Px(2.0), "{q}");
    }
    for q in [
        "(ruby-position: left)",
        "(ruby-align: justify)",
        "(display: ruby ruby)",
    ] {
        assert_eq!(width(q), LengthPercentageAuto::Px(1.0), "{q}");
    }
    // Long and malformed values never panic and keep the previous value.
    let long = "a".repeat(100_000);
    let s = one(&format!(
        "ruby-position: under; ruby-position: {long}; ruby-align: center; ruby-align: {long}"
    ));
    assert_eq!(s.ruby_position, RubyPosition::Under);
    assert_eq!(s.ruby_align, RubyAlign::Center);
    let long = " ".repeat(100_000);
    let _ = one(&format!(
        "ruby-position: {long}; ruby-align: {long}; display: {long}"
    ));
}
