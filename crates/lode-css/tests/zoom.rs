//! `zoom` (CSS Viewport 1 §4): parsing, computation, effective zoom down the tree,
//! serialization (unscaled) and the layout copy (`scaled_for_zoom`).

use lode_css::*;
use lode_dom::{Attribute, Document, Namespace, NodeId};

fn el(doc: &mut Document, parent: NodeId, name: &str, attrs: &[(&str, &str)]) -> NodeId {
    let a = attrs.iter().map(|(k, v)| Attribute::new(*k, *v)).collect();
    let n = doc.create_element(name, a);
    doc.append_child(parent, n).unwrap();
    n
}

fn skeleton() -> (Document, NodeId, NodeId) {
    let mut d = Document::new();
    let root = d.root();
    let html = el(&mut d, root, "html", &[]);
    let body = el(&mut d, html, "body", &[]);
    (d, html, body)
}

fn styles(d: &Document, css: &str) -> StyledDocument {
    let s = parse_stylesheet(css, Origin::Author);
    compute_styles(d, &[user_agent_stylesheet(), &s])
}

#[test]
fn content_gradients_scale_their_lengths_with_zoom() {
    let (mut d, _, body) = skeleton();
    let p = el(
        &mut d,
        body,
        "div",
        &[("style", "zoom: 2; font-size: 10px")],
    );
    let st = styles(
        &d,
        "div::before{content:linear-gradient(red 1px, blue 5px)}",
    );
    let s = st.pseudo(p, PseudoElement::Before).unwrap();
    let ContentItem::Gradient(g) = &s.content.as_ref().unwrap()[0] else {
        panic!("not a gradient");
    };
    assert_eq!(
        g.items[0],
        GradientItem::Stop {
            color: Color::rgb(255, 0, 0),
            position: Some(GradientPosition::Px(1.0)),
        }
    );
    let scaled = s.scaled_for_zoom(2.0);
    let ContentItem::Gradient(g) = &scaled.content.as_ref().unwrap()[0] else {
        panic!("not a gradient");
    };
    assert_eq!(
        g.items[0],
        GradientItem::Stop {
            color: Color::rgb(255, 0, 0),
            position: Some(GradientPosition::Px(2.0)),
        }
    );
    assert_eq!(
        g.items[1],
        GradientItem::Stop {
            color: Color::rgb(0, 0, 255),
            position: Some(GradientPosition::Px(10.0)),
        }
    );
}

#[test]
fn parses_normal_numbers_percentages_zero_and_reset() {
    let (mut d, _, body) = skeleton();
    let p = el(&mut d, body, "div", &[]);
    let st = styles(&d, "div { zoom: normal }");
    assert_eq!(st.get(p).unwrap().zoom, Zoom::Factor(1.0));
    let cases = [
        ("zoom: 1.5", Zoom::Factor(1.5)),
        ("zoom: 150%", Zoom::Factor(1.5)),
        ("zoom: 75%", Zoom::Factor(0.75)),
        ("zoom: 0", Zoom::Factor(1.0)),
        ("zoom: 0%", Zoom::Factor(1.0)),
        ("zoom: calc(1 - 0.5)", Zoom::Factor(0.5)),
        ("zoom: calc(0 - 1)", Zoom::Factor(1.0)),
        ("zoom: calc(100% - 50%)", Zoom::Factor(0.5)),
        ("zoom: reset", Zoom::Reset),
    ];
    for (decl, want) in cases {
        let st = styles(&d, &format!("div {{ {decl} }}"));
        assert_eq!(st.get(p).unwrap().zoom, want, "{decl}");
    }
    // Negative and unknown values are invalid: the declaration is dropped.
    for bad in [
        "zoom: -1",
        "zoom: -100%",
        "zoom: auto",
        "zoom: document",
        "zoom: 10px",
        "zoom: 1 2",
    ] {
        let s = parse_stylesheet(&format!("div {{ {bad} }}"), Origin::Author);
        assert!(!s.diagnostics().is_empty(), "{bad}");
        let st = styles(&d, &format!("div {{ {bad} }}"));
        assert_eq!(st.get(p).unwrap().zoom, Zoom::Factor(1.0), "{bad}");
    }
}

#[test]
fn clamps_huge_zoom() {
    let (mut d, _, body) = skeleton();
    let p = el(&mut d, body, "div", &[]);
    let st = styles(&d, "div { zoom: 1e30 }");
    assert_eq!(st.get(p).unwrap().zoom, Zoom::Factor(MAX_ZOOM));
}

#[test]
fn effective_zoom_multiplies_down_the_tree_and_reset_cuts_it() {
    let (mut d, _, body) = skeleton();
    let a = el(&mut d, body, "div", &[("style", "zoom: 2")]);
    let b = el(&mut d, a, "div", &[("style", "zoom: 2")]);
    let c = el(&mut d, b, "div", &[("style", "zoom: normal")]);
    let d1 = el(&mut d, c, "div", &[]);
    let r = el(&mut d, a, "div", &[("style", "zoom: reset")]);
    let s = el(&mut d, r, "div", &[("style", "zoom: 3")]);
    let inherited = el(&mut d, b, "div", &[("style", "zoom: inherit")]);
    let st = styles(&d, "");
    let get = |n| st.get(n).unwrap();
    assert_eq!(get(a).zoom, Zoom::Factor(2.0));
    assert_eq!(get(a).effective_zoom, 2.0);
    assert_eq!(get(b).zoom, Zoom::Factor(2.0));
    assert_eq!(get(b).effective_zoom, 4.0);
    assert_eq!(get(c).zoom, Zoom::Factor(1.0));
    assert_eq!(get(c).effective_zoom, 4.0, "not inherited, multiplied down");
    assert_eq!(get(d1).effective_zoom, 4.0);
    assert_eq!(get(r).zoom, Zoom::Reset);
    assert_eq!(get(r).effective_zoom, 1.0, "reset cuts ancestor zoom");
    assert_eq!(get(s).effective_zoom, 3.0);
    // `zoom: inherit` takes the parent's computed value, then effective zoom multiplies.
    assert_eq!(get(inherited).zoom, Zoom::Factor(2.0));
    assert_eq!(get(inherited).effective_zoom, 8.0);
}

#[test]
fn computed_values_and_serialization_are_unscaled() {
    let (mut d, _, body) = skeleton();
    let p = el(
        &mut d,
        body,
        "div",
        &[("style", "zoom: 2; width: 100px; font-size: 20px")],
    );
    let q = el(
        &mut d,
        p,
        "div",
        &[("style", "zoom: normal; width: 50%; font-size: 10px")],
    );
    let st = styles(&d, "");
    let sp = st.get(p).unwrap();
    assert_eq!(
        computed_property_value(sp, "zoom", None).as_deref(),
        Some("2")
    );
    assert_eq!(
        computed_property_value(sp, "width", None).as_deref(),
        Some("100px")
    );
    assert_eq!(
        computed_property_value(sp, "font-size", None).as_deref(),
        Some("20px")
    );
    let sq = st.get(q).unwrap();
    assert_eq!(
        computed_property_value(sq, "zoom", None).as_deref(),
        Some("1")
    );
    assert_eq!(
        computed_property_value(sq, "width", None).as_deref(),
        Some("50%")
    );
    assert_eq!(
        computed_property_value(sq, "font-size", None).as_deref(),
        Some("10px")
    );

    let scaled = sp.scaled_for_zoom(sp.effective_zoom);
    assert_eq!(scaled.width, LengthPercentageAuto::Px(200.0));
    assert_eq!(scaled.font_size, 40.0);
    let mut with_width = sp.clone();
    with_width.padding = Edges::all(LengthPercentage::Px(5.0));
    with_width.margin = Edges::all(LengthPercentageAuto::Px(3.0));
    with_width.text_indent = LengthPercentage::Percent(10.0);
    with_width.border_width = Edges::all(2.0);
    let scaled = with_width.scaled_for_zoom(2.0);
    assert_eq!(scaled.padding.top, LengthPercentage::Px(10.0));
    assert_eq!(scaled.margin.left, LengthPercentageAuto::Px(6.0));
    assert_eq!(scaled.text_indent, LengthPercentage::Percent(10.0));
    assert_eq!(scaled.border_width.top, 4.0);
    // Only the length scales: the percentage is of a length that is zoomed too. Chromium
    // resolves `calc(100% - 40px)` of 500px to 460px at every zoom.
    let mut calc_style = with_width.clone();
    calc_style.width = LengthPercentageAuto::calc(Calc {
        value: Linear {
            px: 10.0,
            percent: 50.0,
            ..Default::default()
        },
        lo: [None; 2],
        hi: [None; 2],
        nl: None,
        hypot: None,
        term: None,
        anchors: Vec::new(),
    });
    let scaled = calc_style.scaled_for_zoom(2.0);
    assert_eq!(
        scaled.width,
        LengthPercentageAuto::calc(Calc {
            value: Linear {
                px: 20.0,
                percent: 50.0,
                ..Default::default()
            },
            lo: [None; 2],
            hi: [None; 2],
            nl: None,
            hypot: None,
            term: None,
            anchors: Vec::new(),
        })
    );
}

#[test]
fn reset_serializes_as_reset_and_supports_accepts_zoom() {
    let (mut d, _, body) = skeleton();
    let p = el(&mut d, body, "div", &[("style", "zoom: reset")]);
    let st = styles(&d, "");
    let s = st.get(p).unwrap();
    assert_eq!(
        computed_property_value(s, "zoom", None).as_deref(),
        Some("reset")
    );
    assert!(css_supports("zoom", Some("2")));
    assert!(css_supports("zoom", Some("150%")));
    assert!(css_supports("zoom", Some("normal")));
    assert!(!css_supports("zoom", Some("-1")));
    let q = el(&mut d, body, "div", &[]);
    let st = styles(&d, "div { zoom: 2; zoom: initial }");
    assert_eq!(st.get(q).unwrap().zoom, Zoom::Factor(1.0));
    let st = styles(&d, "div { zoom: 2; zoom: inherit }");
    assert_eq!(
        st.get(q).unwrap().zoom,
        Zoom::Factor(1.0),
        "root parent is 1"
    );
}

#[test]
fn malformed_and_huge_zoom_values_do_not_panic_or_parse() {
    let (mut d, _, body) = skeleton();
    let p = el(&mut d, body, "div", &[]);
    let deep = format!("calc({}1{})", "calc(".repeat(200), ")".repeat(200));
    let sum = format!("calc({}1)", "1 + ".repeat(5000));
    let bad = [
        "zoom:".to_string(),
        "zoom: calc(".to_string(),
        "zoom: calc(1 / 0)".to_string(),
        "zoom: 1e9999".to_string(),
        "zoom: -0".to_string(),
        format!("zoom: {deep}"),
        format!("zoom: {sum}"),
        format!("zoom: {}", "9".repeat(100_000)),
    ];
    for decl in bad {
        let s = parse_stylesheet(&format!("div {{ {decl} }}"), Origin::Author);
        let _ = s.diagnostics().len();
        let st = compute_styles(&d, &[user_agent_stylesheet(), &s]);
        let z = st.get(p).unwrap().effective_zoom;
        assert!(z.is_finite() && z >= 0.0, "{decl:.40} -> {z}");
        let scaled = st
            .get(p)
            .unwrap()
            .scaled_for_zoom(st.get(p).unwrap().effective_zoom);
        assert!(scaled.font_size.is_finite() && scaled.font_size >= 0.0);
    }
}

#[test]
fn effective_zoom_resets_to_one_inside_svg() {
    let (mut d, _, body) = skeleton();
    let outer = el(&mut d, body, "div", &[("style", "zoom: 2")]);
    let svg = d.create_element_in(
        "svg",
        Namespace::Svg,
        vec![Attribute::new("style", "zoom: 2")],
    );
    d.append_child(outer, svg).unwrap();
    let group = d.create_element_in(
        "g",
        Namespace::Svg,
        vec![Attribute::new("style", "zoom: 2")],
    );
    d.append_child(svg, group).unwrap();
    let rect = d.create_element_in(
        "rect",
        Namespace::Svg,
        vec![Attribute::new("style", "zoom: 2")],
    );
    d.append_child(group, rect).unwrap();
    let html_child = el(&mut d, svg, "div", &[("style", "zoom: 2")]);
    let st = styles(&d, "");
    let get = |n| st.get(n).unwrap();
    // The outer `<svg>` is laid out as a replaced element in the HTML tree: the ancestor's
    // zoom applies and multiplies by its own.
    assert_eq!(get(outer).effective_zoom, 2.0);
    assert_eq!(get(svg).effective_zoom, 4.0);
    // Entering SVG content resets the effective zoom to 1, own `zoom` included.
    assert_eq!(get(group).effective_zoom, 1.0);
    assert_eq!(get(rect).effective_zoom, 1.0);
    assert_eq!(get(html_child).effective_zoom, 1.0);
    // The computed value of `zoom` stays as specified.
    assert_eq!(get(rect).zoom, Zoom::Factor(2.0));
}

/// The widths Chromium gives in a parent of 500 px at `zoom: 2`, whose zoomed width is 1000 px.
#[test]
fn functions_of_percentages_zoom_with_their_basis() {
    for (text, expected) in [
        ("calc(100% - 40px)", 460.0),
        ("min(100%, 300px)", 300.0),
        ("round(100%, 30px)", 510.0),
        ("calc(min(100%, 300px) + min(50%, 200px))", 500.0),
        ("max(50%, 10px)", 250.0),
        ("clamp(10px, 50%, 100px)", 100.0),
        ("calc(1px * (100% - 40px) / 1px)", 460.0),
    ] {
        let (mut d, _, body) = skeleton();
        let style = format!("zoom: 2; width: {text}");
        let div = el(&mut d, body, "div", &[("style", style.as_str())]);
        let st = styles(&d, "");
        let scaled = st.get(div).unwrap().scaled_for_zoom(2.0);
        let LengthPercentageAuto::Calc(c) = &scaled.width else {
            panic!("{text}: {:?}", scaled.width);
        };
        let got = c.resolve(1000.0) / 2.0;
        assert!((got - expected).abs() < 0.01, "{text}: {got}");
    }
}
