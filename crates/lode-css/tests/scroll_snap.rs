//! `scroll-snap-type`, `scroll-snap-align` and `scroll-snap-stop` (CSS Scroll Snap 1 §2):
//! parsing, computed values, non-inheritance, CSS-wide keywords and serialization.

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
    compute_styles(&d, &[user_agent_stylesheet()])
        .get(n)
        .unwrap()
        .clone()
}

fn text(s: &ComputedStyle, name: &str) -> String {
    computed_property_value(s, name, None).unwrap()
}

fn align(block: SnapAlign, inline: SnapAlign) -> ScrollSnapAlign {
    ScrollSnapAlign { block, inline }
}

#[test]
fn initial_values_and_serialization() {
    let s = one("");
    assert_eq!(s.scroll_snap_type, ScrollSnapType::None);
    assert_eq!(s.scroll_snap_align, align(SnapAlign::None, SnapAlign::None));
    assert_eq!(s.scroll_snap_stop, ScrollSnapStop::Normal);
    assert_eq!(text(&s, "scroll-snap-type"), "none");
    assert_eq!(text(&s, "scroll-snap-align"), "none none");
    assert_eq!(text(&s, "scroll-snap-stop"), "normal");
}

#[test]
fn snap_type_axes_strictness_and_logical_keywords() {
    let s = one("scroll-snap-type: x");
    assert_eq!(
        s.scroll_snap_type,
        ScrollSnapType::X(ScrollSnapStrictness::Proximity)
    );
    assert_eq!(text(&s, "scroll-snap-type"), "x proximity");
    let s = one("scroll-snap-type: y mandatory");
    assert_eq!(
        s.scroll_snap_type,
        ScrollSnapType::Y(ScrollSnapStrictness::Mandatory)
    );
    assert_eq!(text(&s, "scroll-snap-type"), "y mandatory");
    assert_eq!(
        one("scroll-snap-type: both proximity").scroll_snap_type,
        ScrollSnapType::Both(ScrollSnapStrictness::Proximity)
    );
    assert_eq!(
        text(&one("scroll-snap-type: both mandatory"), "scroll-snap-type"),
        "both mandatory"
    );
    // Writing mode is always horizontal-tb: `block` is the vertical axis, `inline` the
    // horizontal one, and the computed value is physical.
    assert_eq!(
        one("scroll-snap-type: block mandatory").scroll_snap_type,
        ScrollSnapType::Y(ScrollSnapStrictness::Mandatory)
    );
    assert_eq!(
        one("scroll-snap-type: inline mandatory").scroll_snap_type,
        ScrollSnapType::X(ScrollSnapStrictness::Mandatory)
    );
    // Keywords are case-insensitive.
    assert_eq!(
        one("scroll-snap-type: Y MANDATORY").scroll_snap_type,
        ScrollSnapType::Y(ScrollSnapStrictness::Mandatory)
    );
    assert_eq!(
        text(&one("scroll-snap-type: none"), "scroll-snap-type"),
        "none"
    );
}

#[test]
fn invalid_snap_type_values_leave_the_declaration_out() {
    for bad in [
        "",
        "x y",
        "mandatory",
        "x mandatory proximity",
        "x proximity mandatory",
        "x none",
        "none mandatory",
        "none x",
        "both both",
        "block inline",
        "foo",
        "mandatory x",
        "x mandatory extra",
    ] {
        let s = one(&format!(
            "scroll-snap-type: y mandatory; scroll-snap-type: {bad}"
        ));
        assert_eq!(
            s.scroll_snap_type,
            ScrollSnapType::Y(ScrollSnapStrictness::Mandatory),
            "scroll-snap-type: {bad} must be invalid"
        );
    }
}

#[test]
fn snap_align_takes_one_or_two_values_block_then_inline() {
    let s = one("scroll-snap-align: start");
    assert_eq!(
        s.scroll_snap_align,
        align(SnapAlign::Start, SnapAlign::Start)
    );
    assert_eq!(text(&s, "scroll-snap-align"), "start start");
    let s = one("scroll-snap-align: start end");
    assert_eq!(s.scroll_snap_align, align(SnapAlign::Start, SnapAlign::End));
    assert_eq!(text(&s, "scroll-snap-align"), "start end");
    let s = one("scroll-snap-align: center none");
    assert_eq!(
        s.scroll_snap_align,
        align(SnapAlign::Center, SnapAlign::None)
    );
    assert_eq!(text(&s, "scroll-snap-align"), "center none");
    let s = one("scroll-snap-align: none end");
    assert_eq!(s.scroll_snap_align, align(SnapAlign::None, SnapAlign::End));
    let s = one("scroll-snap-align: CENTER");
    assert_eq!(
        s.scroll_snap_align,
        align(SnapAlign::Center, SnapAlign::Center)
    );
}

#[test]
fn invalid_snap_align_values_leave_the_declaration_out() {
    for bad in [
        "",
        "start end center",
        "block-start",
        "inline-end",
        "start start end",
        "foo",
        "1px",
        "start,",
    ] {
        let s = one(&format!(
            "scroll-snap-align: end none; scroll-snap-align: {bad}"
        ));
        assert_eq!(
            s.scroll_snap_align,
            align(SnapAlign::End, SnapAlign::None),
            "scroll-snap-align: {bad} must be invalid"
        );
    }
}

#[test]
fn snap_stop_is_normal_or_always() {
    let s = one("scroll-snap-stop: always");
    assert_eq!(s.scroll_snap_stop, ScrollSnapStop::Always);
    assert_eq!(text(&s, "scroll-snap-stop"), "always");
    let s = one("scroll-snap-stop: normal");
    assert_eq!(s.scroll_snap_stop, ScrollSnapStop::Normal);
    assert_eq!(text(&s, "scroll-snap-stop"), "normal");
    for bad in ["", "auto", "always normal", "ALWAYS extra"] {
        let s = one(&format!(
            "scroll-snap-stop: always; scroll-snap-stop: {bad}"
        ));
        assert_eq!(
            s.scroll_snap_stop,
            ScrollSnapStop::Always,
            "scroll-snap-stop: {bad} must be invalid"
        );
    }
}

#[test]
fn not_inherited_css_wide_keywords_and_var() {
    let mut d = Document::new();
    let root = d.root();
    let html = el(&mut d, root, "html", &[]);
    let body = el(&mut d, html, "body", &[]);
    let parent = el(
        &mut d,
        body,
        "div",
        &[(
            "style",
            "scroll-snap-type: y mandatory; scroll-snap-align: start end; scroll-snap-stop: always",
        )],
    );
    let plain = el(&mut d, parent, "span", &[]);
    let inherit = el(
        &mut d,
        parent,
        "span",
        &[(
            "style",
            "scroll-snap-type: inherit; scroll-snap-align: inherit; scroll-snap-stop: inherit",
        )],
    );
    let initial = el(
        &mut d,
        parent,
        "span",
        &[(
            "style",
            "scroll-snap-type: initial; scroll-snap-align: unset; scroll-snap-stop: initial",
        )],
    );
    let st = compute_styles(&d, &[user_agent_stylesheet()]);
    let plain = st.get(plain).unwrap();
    assert_eq!(plain.scroll_snap_type, ScrollSnapType::None);
    assert_eq!(
        plain.scroll_snap_align,
        align(SnapAlign::None, SnapAlign::None)
    );
    assert_eq!(plain.scroll_snap_stop, ScrollSnapStop::Normal);
    let inherit = st.get(inherit).unwrap();
    assert_eq!(
        inherit.scroll_snap_type,
        ScrollSnapType::Y(ScrollSnapStrictness::Mandatory)
    );
    assert_eq!(
        inherit.scroll_snap_align,
        align(SnapAlign::Start, SnapAlign::End)
    );
    assert_eq!(inherit.scroll_snap_stop, ScrollSnapStop::Always);
    let initial = st.get(initial).unwrap();
    assert_eq!(initial.scroll_snap_type, ScrollSnapType::None);
    assert_eq!(
        initial.scroll_snap_align,
        align(SnapAlign::None, SnapAlign::None)
    );
    assert_eq!(initial.scroll_snap_stop, ScrollSnapStop::Normal);

    let s = one("--t: x mandatory; scroll-snap-type: var(--t)");
    assert_eq!(
        s.scroll_snap_type,
        ScrollSnapType::X(ScrollSnapStrictness::Mandatory)
    );
    let s = one("--a: start end; scroll-snap-align: var(--a)");
    assert_eq!(s.scroll_snap_align, align(SnapAlign::Start, SnapAlign::End));
    let s = one("scroll-snap-stop: always; --s: nope; scroll-snap-stop: var(--s)");
    assert_eq!(s.scroll_snap_stop, ScrollSnapStop::Normal);
}

#[test]
fn supports_reports_the_supported_forms() {
    let supported = |q: &str| {
        let mut d = Document::new();
        let root = d.root();
        let html = el(&mut d, root, "html", &[]);
        let body = el(&mut d, html, "body", &[]);
        let n = el(&mut d, body, "div", &[]);
        let sheet = parse_stylesheet(
            &format!("div {{ width: 1px }} @supports {q} {{ div {{ width: 2px }} }}"),
            Origin::Author,
        );
        let st = compute_styles(&d, &[user_agent_stylesheet(), &sheet]);
        st.get(n).unwrap().width == LengthPercentageAuto::Px(2.0)
    };
    for q in [
        "(scroll-snap-type: y mandatory)",
        "(scroll-snap-align: start end)",
        "(scroll-snap-stop: always)",
        "(scroll-snap-type: none)",
    ] {
        assert!(supported(q), "{q} is supported");
    }
    for q in [
        "(scroll-snap-type: y x)",
        "(scroll-snap-align: start end center)",
        "(scroll-snap-stop: auto)",
        "(scroll-snap-type: nope)",
    ] {
        assert!(!supported(q), "{q} is not supported");
    }
}
