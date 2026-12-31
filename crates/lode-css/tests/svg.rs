//! The SVG painting properties (SVG 2 §13) through the cascade: values, inheritance,
//! presentation attributes and what `getComputedStyle()` says.

use lode_css::*;
use lode_dom::{Attribute, Document, Namespace, NodeId};

fn el(doc: &mut Document, parent: NodeId, name: &str, attrs: &[(&str, &str)]) -> NodeId {
    let a = attrs.iter().map(|(k, v)| Attribute::new(*k, *v)).collect();
    let n = match name {
        "div" | "html" => doc.create_element(name, a),
        _ => doc.create_element_in(name, Namespace::Svg, a),
    };
    doc.append_child(parent, n).unwrap();
    n
}

/// `html > div > svg > (g[g] > path[path], circle)` with `css`.
fn page(css: &str, g: &[(&str, &str)], path: &[(&str, &str)]) -> (StyledDocument, [NodeId; 4]) {
    let mut d = Document::new();
    let root = d.root();
    let html = el(&mut d, root, "html", &[]);
    let div = el(&mut d, html, "div", &[]);
    let svg = el(&mut d, div, "svg", &[]);
    let g = el(&mut d, svg, "g", g);
    let path = el(&mut d, g, "path", path);
    let circle = el(&mut d, svg, "circle", &[]);
    let sheet = parse_stylesheet(css, Origin::Author);
    let styled = compute_styles(&d, &[user_agent_stylesheet(), &sheet]);
    (styled, [svg, g, path, circle])
}

fn fill(st: &StyledDocument, n: NodeId) -> SvgPaint {
    let s = st.get(n).unwrap();
    s.svg.as_deref().unwrap_or(SvgStyle::initial()).fill.clone()
}

fn solid(r: u8, g: u8, b: u8) -> SvgPaint {
    SvgPaint::Color(SvgColor::Color(Color::rgb(r, g, b)))
}

#[test]
fn initial_values_take_no_room() {
    let (st, nodes) = page("", &[], &[]);
    for n in nodes {
        let s = st.get(n).unwrap();
        assert!(s.svg.is_none() && s.svg_own.is_none());
    }
    // Neither does an initial value that is written out.
    let (st, [_, g, ..]) = page("g { fill: #000; stroke: none }", &[], &[]);
    assert!(st.get(g).unwrap().svg.is_none());
}

#[test]
fn paint_is_inherited_and_current_color_follows_the_element() {
    let (st, [svg, g, path, circle]) = page(
        "svg { fill: currentColor } g { color: red } circle { fill: inherit; stroke: blue }",
        &[],
        &[],
    );
    for n in [svg, g, path, circle] {
        assert_eq!(fill(&st, n), SvgPaint::Color(SvgColor::Current));
    }
    assert_eq!(st.get(path).unwrap().color, Color::rgb(255, 0, 0));
    let stroke = |n| st.get(n).unwrap().svg.as_ref().unwrap().stroke.clone();
    assert_eq!(stroke(circle), solid(0, 0, 255));
    assert_eq!(stroke(path), SvgPaint::None);
}

#[test]
fn presentation_attributes_are_below_every_rule() {
    let attrs = [
        ("fill", "red"),
        ("stroke-width", "3"),
        ("style", "stroke-width: 5px"),
    ];
    let (st, [_, _, path, _]) = page("", &[("fill", "blue")], &attrs);
    assert_eq!(fill(&st, path), solid(255, 0, 0));
    let width = |st: &StyledDocument| {
        let s = st.get(path).unwrap();
        s.svg.as_ref().unwrap().stroke_width.clone()
    };
    assert_eq!(width(&st), LengthPercentage::Px(5.0));
    let (st, _) = page("* { fill: lime }", &[], &attrs);
    assert_eq!(fill(&st, path), solid(0, 255, 0));
    // Not in HTML, and an attribute gives one property only.
    let (st, [svg, _, path, _]) = page("", &[], &[("fill", "red;display:none")]);
    assert_eq!(fill(&st, path), solid(0, 0, 0));
    assert_ne!(st.get(path).unwrap().display, Display::None);
    assert!(st.get(svg).is_some());
    for hostile in [
        "red}*{color:red",
        "red/*",
        "\"red",
        "url(",
        "red !important",
        "",
    ] {
        let (st, [svg, _, path, circle]) = page(
            "path { fill: lime }",
            &[],
            &[("fill", hostile), ("stroke", "blue")],
        );
        assert_eq!(fill(&st, path), solid(0, 255, 0), "{hostile}");
        assert_eq!(st.get(svg).unwrap().color, Color::BLACK, "{hostile}");
        assert_eq!(st.get(circle).unwrap().color, Color::BLACK, "{hostile}");
        let s = st.get(path).unwrap().svg.clone().unwrap();
        assert_eq!(s.stroke, solid(0, 0, 255), "{hostile}");
    }
}

#[test]
fn transform_origin_is_the_corner_and_takes_plain_numbers() {
    let origin = |v: Option<&str>, css: &str| {
        let attrs: Vec<_> = v.iter().map(|v| ("transform-origin", *v)).collect();
        let (st, [svg, _, path, _]) = page(css, &[], &attrs);
        let get = |n| computed_property_value(st.get(n).unwrap(), "transform-origin", None);
        assert_ne!(get(svg).as_deref(), Some("0px 0px"));
        get(path).unwrap()
    };
    assert_eq!(origin(None, ""), "0px 0px");
    assert_eq!(origin(Some("100 0"), ""), "100px 0px");
    assert_eq!(origin(Some("1in 2.5"), ""), "96px 2.5px");
    assert_eq!(origin(Some("bad 1"), ""), "0px 0px");
    assert_eq!(
        origin(Some("1 2"), "path { transform-origin: 3px 4px }"),
        "3px 4px"
    );
}

#[test]
fn own_values_are_not_inherited() {
    let (st, [_, g, path, circle]) = page(
        "g { stop-color: red; stop-opacity: 50%; vector-effect: non-scaling-stroke }
         path { stop-color: inherit }",
        &[],
        &[],
    );
    let own = |n: NodeId| st.get(n).unwrap().svg_own.clone();
    let of_g = own(g).unwrap();
    assert_eq!(of_g.stop_opacity, 0.5);
    assert_eq!(of_g.vector_effect, "non-scaling-stroke");
    let of_path = own(path).unwrap();
    assert_eq!(of_path.stop_color, of_g.stop_color);
    assert_eq!((of_path.stop_opacity, of_path.vector_effect), (1.0, "none"));
    assert!(own(circle).is_none());
}

#[test]
fn geometry_comes_from_attributes_and_from_rules() {
    let computed = |css: &str, name: &str, attrs: &[(&str, &str)], ask: &str| {
        let sheet = parse_stylesheet_with_base(css, Origin::Author, &[], None);
        let mut d = Document::new();
        let root = d.root();
        let svg = el(&mut d, root, "svg", &[]);
        let shape = el(&mut d, svg, name, attrs);
        let st = compute_styles(&d, &[&sheet]);
        computed_property_value(st.get(shape).unwrap(), ask, None).unwrap()
    };
    let circle = [("cx", "10%"), ("cy", " 4 "), ("r", "2em")];
    for (css, ask, want) in [
        ("", "cx", "10%"),
        ("", "cy", "4px"),
        ("", "r", "32px"),
        ("", "x", "0px"),
        ("", "rx", "auto"),
        ("circle { r: 5px }", "r", "5px"),
        ("circle { r: 5 }", "r", "5px"),
        ("circle { r: -5px }", "r", "32px"),
        ("circle { cy: calc(1px + 2px) }", "cy", "3px"),
    ] {
        assert_eq!(computed(css, "circle", &circle, ask), want, "{css} {ask}");
    }
    // The centre of a gradient is no property.
    assert_eq!(computed("", "radialGradient", &circle, "cx"), "0px");
    let rect = [("width", "7"), ("height", "50%")];
    assert_eq!(computed("", "rect", &rect, "width"), "7px");
    assert_eq!(computed("", "rect", &rect, "height"), "50%");
    let path = [("d", "M0 0h9")];
    let rule = "path { d: path('M1 1h2') }";
    assert_eq!(computed(rule, "path", &path, "d"), "path(\"M1 1h2\")");
    assert_eq!(computed("path { d: none }", "path", &path, "d"), "none");
    assert_eq!(
        computed("path { d: path('x') }", "path", &path, "d"),
        "none"
    );
}

/// What `getComputedStyle()` gives for `name: value` on the path.
fn computed(name: &str, value: &str) -> String {
    let (st, [_, _, path, _]) = page(&format!("path {{ {name}: {value} }}"), &[], &[]);
    computed_property_value(st.get(path).unwrap(), name, None).unwrap_or_default()
}

#[test]
fn values_parse_and_serialize() {
    for (name, value, want) in [
        ("fill", "none", "none"),
        ("fill", "RED", "rgb(255, 0, 0)"),
        ("fill", "url(#g)", "url(\"#g\")"),
        ("fill", "url(\"#g\") blue", "url(\"#g\") rgb(0, 0, 255)"),
        ("fill", "url(#g) none", "url(\"#g\")"),
        ("fill", "5px", "rgb(0, 0, 0)"),
        ("fill-opacity", "40%", "0.4"),
        ("fill-opacity", "7", "1"),
        ("fill-rule", "EvenOdd", "evenodd"),
        ("clip-rule", "both", "nonzero"),
        ("stroke-width", "2", "2px"),
        ("stroke-width", "-2", "1px"),
        ("stroke-width", "10%", "10%"),
        ("stroke-linecap", "round", "round"),
        ("stroke-linejoin", "bevel", "bevel"),
        ("stroke-miterlimit", "2.5", "2.5"),
        ("stroke-dasharray", "none", "none"),
        ("stroke-dasharray", "1, 2px 3", "1px, 2px, 3px"),
        ("stroke-dasharray", "1,,2", "none"),
        ("stroke-dashoffset", "-3", "-3px"),
        ("text-anchor", "middle", "middle"),
        ("stop-color", "lime", "rgb(0, 255, 0)"),
        ("stop-opacity", "0.25", "0.25"),
        ("vector-effect", "non-scaling-stroke", "non-scaling-stroke"),
    ] {
        assert_eq!(computed(name, value), want, "{name}: {value}");
    }
}

#[test]
fn legacy_svg_baseline_aliases_are_presentation_attributes_and_css_aliases() {
    let attrs = [
        ("dominant-baseline", "text-before-edge"),
        ("alignment-baseline", "text-after-edge"),
    ];
    let (st, [_, g, ..]) = page("", &attrs, &[]);
    let s = st.get(g).unwrap();
    assert_eq!(s.dominant_baseline, DominantBaseline::TextTop);
    assert_eq!(s.alignment_baseline, AlignmentBaseline::TextBottom);
    assert_eq!(
        computed_property_value(s, "dominant-baseline", None).as_deref(),
        Some("text-top")
    );
    assert_eq!(
        computed_property_value(s, "alignment-baseline", None).as_deref(),
        Some("text-bottom")
    );
    // An author rule overrides the presentation attribute.
    let (st, [_, g, ..]) = page(
        "g { dominant-baseline: text-after-edge; alignment-baseline: text-before-edge }",
        &attrs,
        &[],
    );
    let s = st.get(g).unwrap();
    assert_eq!(s.dominant_baseline, DominantBaseline::TextBottom);
    assert_eq!(s.alignment_baseline, AlignmentBaseline::TextTop);
}

#[test]
fn a_fragment_in_a_sheet_stays_in_the_document() {
    // A fragment-only URL is the document's own, wherever the sheet is (css-values-4 §4.5.1).
    let base = url::Url::parse("https://cdn.test/css/x.css").unwrap();
    let css = "path { fill: url(#g); background-image: url(a.png) }";
    let sheet = parse_stylesheet_with_base(css, Origin::Author, &[], Some(&base));
    let mut d = Document::new();
    let root = d.root();
    let path = el(&mut d, root, "path", &[]);
    let st = compute_styles(&d, &[&sheet]);
    assert_eq!(fill(&st, path), SvgPaint::Url("#g".into(), None));
    let image = st.get(path).unwrap().background_urls[0].clone();
    assert_eq!(image.as_deref(), Some("https://cdn.test/css/a.png"));
}

#[test]
fn smil_animations_change_presentation_and_geometry_attributes() {
    let mut d = Document::new();
    let root = d.root();
    let html = el(&mut d, root, "html", &[]);
    let div = el(&mut d, html, "div", &[]);
    let svg = el(&mut d, div, "svg", &[]);
    // A geometry attribute (width) and a presentation property (fill) on the element's own
    // attribute values.
    let rect = el(
        &mut d,
        svg,
        "rect",
        &[
            ("x", "1"),
            ("width", "10"),
            ("height", "10"),
            ("fill", "red"),
        ],
    );
    el(
        &mut d,
        rect,
        "animate",
        &[
            ("attributeName", "width"),
            ("dur", "2s"),
            ("values", "10;20"),
            ("fill", "freeze"),
        ],
    );
    el(
        &mut d,
        rect,
        "animate",
        &[
            ("attributeName", "fill"),
            ("dur", "2s"),
            ("values", "red;blue"),
            ("fill", "freeze"),
        ],
    );
    // An animated attribute the element does not have (no `fill` attribute of its own).
    let circle = el(&mut d, svg, "circle", &[("cx", "1"), ("r", "1")]);
    el(
        &mut d,
        circle,
        "animate",
        &[
            ("attributeName", "fill"),
            ("dur", "2s"),
            ("values", "lime;blue"),
            ("fill", "freeze"),
        ],
    );
    el(
        &mut d,
        circle,
        "animate",
        &[
            ("attributeName", "r"),
            ("dur", "2s"),
            ("values", "1;3"),
            ("fill", "freeze"),
        ],
    );
    // A sibling with the same inputs is unaffected by the animations.
    let plain = el(
        &mut d,
        svg,
        "rect",
        &[
            ("x", "1"),
            ("width", "10"),
            ("height", "10"),
            ("fill", "red"),
        ],
    );
    let sheet = parse_stylesheet("", Origin::Author);
    d.set_smil_time(0.5);
    let st = compute_styles(&d, &[user_agent_stylesheet(), &sheet]);
    assert_eq!(st.get(rect).unwrap().width, LengthPercentageAuto::Px(12.5));
    assert_eq!(fill(&st, rect), solid(191, 0, 64));
    assert_eq!(fill(&st, plain), solid(255, 0, 0));
    assert_eq!(st.get(plain).unwrap().width, LengthPercentageAuto::Px(10.0));
    let c = st.get(circle).unwrap();
    assert_eq!(
        c.svg_own.as_ref().unwrap().geometry.r,
        Some(LengthPercentage::Px(1.5))
    );
    assert_eq!(fill(&st, circle), solid(0, 191, 64));
    d.set_smil_time(2.0);
    let st = compute_styles(&d, &[user_agent_stylesheet(), &sheet]);
    assert_eq!(st.get(rect).unwrap().width, LengthPercentageAuto::Px(20.0));
    assert_eq!(fill(&st, rect), solid(0, 0, 255));
    let c = st.get(circle).unwrap();
    assert_eq!(
        c.svg_own.as_ref().unwrap().geometry.r,
        Some(LengthPercentage::Px(3.0))
    );
    assert_eq!(fill(&st, circle), solid(0, 0, 255));
}

#[test]
fn smil_animation_bounds_are_enforced_in_the_cascade() {
    let mut d = Document::new();
    let root = d.root();
    let html = el(&mut d, root, "html", &[]);
    let div = el(&mut d, html, "div", &[]);
    let svg = el(&mut d, div, "svg", &[]);
    let rect = el(&mut d, svg, "rect", &[("width", "10")]);
    let values = (0..5000)
        .map(|i| i.to_string())
        .collect::<Vec<_>>()
        .join(";");
    el(
        &mut d,
        rect,
        "animate",
        &[
            ("attributeName", "width"),
            ("dur", "1s"),
            ("values", &values),
        ],
    );
    d.set_smil_time(0.5);
    let st = compute_styles(&d, &[user_agent_stylesheet()]);
    // Too many values: the animation is ignored and the attribute applies.
    assert_eq!(st.get(rect).unwrap().width, LengthPercentageAuto::Px(10.0));
}
