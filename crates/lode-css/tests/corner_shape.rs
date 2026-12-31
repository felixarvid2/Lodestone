//! CSS Borders and Box Decorations 4 §3.7–3.9: the `corner-*-shape` longhands, their logical
//! forms and the `corner-shape`, `corner-*` and `corner` shorthands.
use lode_css::*;
use lode_dom::{Attribute, Document, NodeId};

fn el(doc: &mut Document, parent: NodeId, name: &str, attrs: &[(&str, &str)]) -> NodeId {
    let a = attrs.iter().map(|(k, v)| Attribute::new(*k, *v)).collect();
    let n = doc.create_element(name, a);
    doc.append_child(parent, n).unwrap();
    n
}

fn page() -> (Document, NodeId) {
    let mut d = Document::new();
    let root = d.root();
    let html = el(&mut d, root, "html", &[]);
    let body = el(&mut d, html, "body", &[]);
    (d, body)
}

fn one(css: &str) -> ComputedStyle {
    let (mut d, body) = page();
    let n = el(&mut d, body, "div", &[("style", css)]);
    compute_styles(&d, &[]).get(n).unwrap().clone()
}

fn get(s: &ComputedStyle, name: &str) -> String {
    computed_property_value(s, name, None).unwrap_or_else(|| panic!("missing {name}"))
}

fn px(v: f32) -> LengthPercentage {
    LengthPercentage::Px(v)
}

#[test]
fn longhands_parse_and_serialize_as_superellipses() {
    let s = one(
        "corner-top-left-shape: round; corner-top-right-shape: scoop; \
                 corner-bottom-right-shape: squircle; corner-bottom-left-shape: bevel",
    );
    assert_eq!(s.corner_shape.top_left, CornerShape::Superellipse(1.0));
    assert_eq!(s.corner_shape.top_right, CornerShape::Superellipse(-1.0));
    assert_eq!(s.corner_shape.bottom_right, CornerShape::Superellipse(2.0));
    assert_eq!(s.corner_shape.bottom_left, CornerShape::Superellipse(0.0));
    assert_eq!(get(&s, "corner-top-left-shape"), "superellipse(1)");
    assert_eq!(get(&s, "corner-top-right-shape"), "superellipse(-1)");
    assert_eq!(get(&s, "corner-bottom-right-shape"), "superellipse(2)");
    assert_eq!(get(&s, "corner-bottom-left-shape"), "superellipse(0)");

    let s = one("corner-top-left-shape: square; corner-top-right-shape: notch");
    assert_eq!(s.corner_shape.top_left, CornerShape::Square);
    assert_eq!(s.corner_shape.top_right, CornerShape::Notch);
    assert_eq!(get(&s, "corner-top-left-shape"), "superellipse(infinity)");
    assert_eq!(get(&s, "corner-top-right-shape"), "superellipse(-infinity)");

    let s = one("corner-top-left-shape: superellipse(5); \
                 corner-top-right-shape: superellipse(-.5); \
                 corner-bottom-right-shape: superellipse(calc(0.5 * 4)); \
                 corner-bottom-left-shape: superellipse(infinity)");
    assert_eq!(s.corner_shape.top_left, CornerShape::Superellipse(5.0));
    assert_eq!(s.corner_shape.top_right, CornerShape::Superellipse(-0.5));
    assert_eq!(s.corner_shape.bottom_right, CornerShape::Superellipse(2.0));
    assert_eq!(s.corner_shape.bottom_left, CornerShape::Square);
}

#[test]
fn invalid_corner_shapes_leave_the_earlier_value() {
    for bad in [
        "auto",
        "none",
        "superellipse()",
        "superellipse(8 8)",
        "superellipse(,)",
        "superellipse(4,0.1)",
        "superellipse(foo)",
        "superellipse(1 abc)",
        "superellipse(--.3)",
        "10px",
        "round round",
    ] {
        let s = one(&format!(
            "corner-top-left-shape: bevel; corner-top-left-shape: {bad}"
        ));
        assert_eq!(
            s.corner_shape.top_left,
            CornerShape::Superellipse(0.0),
            "{bad}"
        );
    }
}

#[test]
fn corner_shapes_are_not_inherited_but_take_inherit() {
    let (mut d, body) = page();
    let a = el(
        &mut d,
        body,
        "div",
        &[("style", "corner-top-left-shape: bevel")],
    );
    let b = el(&mut d, a, "div", &[]);
    let c = el(
        &mut d,
        a,
        "div",
        &[("style", "corner-top-left-shape: inherit")],
    );
    let styles = compute_styles(&d, &[]);
    assert_eq!(
        styles.get(a).unwrap().corner_shape.top_left,
        CornerShape::Superellipse(0.0)
    );
    assert_eq!(
        styles.get(b).unwrap().corner_shape.top_left,
        CornerShape::ROUND
    );
    assert_eq!(
        styles.get(c).unwrap().corner_shape.top_left,
        CornerShape::Superellipse(0.0)
    );
}

#[test]
fn logical_shape_longhands_follow_writing_mode() {
    let s = one(
        "corner-start-start-shape: bevel; corner-start-end-shape: scoop; \
                 corner-end-start-shape: notch; corner-end-end-shape: square",
    );
    assert_eq!(s.corner_shape.top_left, CornerShape::Superellipse(0.0));
    assert_eq!(s.corner_shape.top_right, CornerShape::Superellipse(-1.0));
    assert_eq!(s.corner_shape.bottom_left, CornerShape::Notch);
    assert_eq!(s.corner_shape.bottom_right, CornerShape::Square);
    let s = one("direction: rtl; corner-start-start-shape: bevel; corner-end-start-shape: scoop");
    assert_eq!(s.corner_shape.top_right, CornerShape::Superellipse(0.0));
    assert_eq!(s.corner_shape.bottom_right, CornerShape::Superellipse(-1.0));
    assert_eq!(s.corner_shape.top_left, CornerShape::ROUND);
    let s = one("corner-start-start-shape: bevel; corner-top-left-shape: notch");
    assert_eq!(s.corner_shape.top_left, CornerShape::Notch);
    let s = one("corner-top-left-shape: notch; corner-start-start-shape: bevel");
    assert_eq!(s.corner_shape.top_left, CornerShape::Superellipse(0.0));
    assert_eq!(get(&s, "corner-start-start-shape"), "superellipse(0)");
}

#[test]
fn corner_shape_shorthands_copy_values_and_serialize_shortest() {
    let s = one("corner-shape: round scoop");
    assert_eq!(s.corner_shape.top_left, CornerShape::ROUND);
    assert_eq!(s.corner_shape.top_right, CornerShape::Superellipse(-1.0));
    assert_eq!(s.corner_shape.bottom_right, CornerShape::ROUND);
    assert_eq!(s.corner_shape.bottom_left, CornerShape::Superellipse(-1.0));
    assert_eq!(get(&s, "corner-shape"), "superellipse(1) superellipse(-1)");

    let s = one("corner-shape: bevel superellipse(0.1) round squircle");
    assert_eq!(
        get(&s, "corner-shape"),
        "superellipse(0) superellipse(0.1) superellipse(1) superellipse(2)"
    );
    let s = one("corner-shape: round round round round");
    assert_eq!(get(&s, "corner-shape"), "superellipse(1)");

    let s = one("corner-top-shape: round scoop; corner-bottom-shape: bevel notch");
    assert_eq!(s.corner_shape.top_left, CornerShape::ROUND);
    assert_eq!(s.corner_shape.top_right, CornerShape::Superellipse(-1.0));
    assert_eq!(s.corner_shape.bottom_left, CornerShape::Superellipse(0.0));
    assert_eq!(s.corner_shape.bottom_right, CornerShape::Notch);
    assert_eq!(
        get(&s, "corner-top-shape"),
        "superellipse(1) superellipse(-1)"
    );
    assert_eq!(
        get(&s, "corner-bottom-shape"),
        "superellipse(0) superellipse(-infinity)"
    );

    let s = one("corner-right-shape: bevel notch");
    assert_eq!(s.corner_shape.top_right, CornerShape::Superellipse(0.0));
    assert_eq!(s.corner_shape.bottom_right, CornerShape::Notch);
    assert_eq!(
        get(&s, "corner-right-shape"),
        "superellipse(0) superellipse(-infinity)"
    );
    let s = one("corner-left-shape: squircle square");
    assert_eq!(s.corner_shape.top_left, CornerShape::Superellipse(2.0));
    assert_eq!(s.corner_shape.bottom_left, CornerShape::Square);
    let s = one("corner-bottom-shape: scoop");
    assert_eq!(s.corner_shape.bottom_left, CornerShape::Superellipse(-1.0));
    assert_eq!(s.corner_shape.bottom_right, CornerShape::Superellipse(-1.0));
    assert_eq!(get(&s, "corner-bottom-shape"), "superellipse(-1)");

    for bad in [
        "corner-shape: auto",
        "corner-shape: round round round round round",
        "corner-shape: superellipse(1) / bevel",
        "corner-shape: straight",
        "corner-top-shape: round scoop round",
    ] {
        let s = one(&format!("corner-top-left-shape: square; {bad}"));
        assert_eq!(s.corner_shape.top_left, CornerShape::Square, "{bad}");
    }
}

#[test]
fn logical_shape_shorthands_map_to_physical_corners() {
    let s = one("corner-block-start-shape: round scoop");
    assert_eq!(s.corner_shape.top_left, CornerShape::ROUND);
    assert_eq!(s.corner_shape.top_right, CornerShape::Superellipse(-1.0));
    assert_eq!(
        get(&s, "corner-block-start-shape"),
        "superellipse(1) superellipse(-1)"
    );
    let s = one("direction: rtl; corner-block-start-shape: bevel squircle");
    assert_eq!(s.corner_shape.top_right, CornerShape::Superellipse(0.0));
    assert_eq!(s.corner_shape.top_left, CornerShape::Superellipse(2.0));
    let s = one("corner-inline-start-shape: bevel");
    assert_eq!(s.corner_shape.top_left, CornerShape::Superellipse(0.0));
    assert_eq!(s.corner_shape.bottom_left, CornerShape::Superellipse(0.0));
    let s = one("direction: rtl; corner-inline-end-shape: notch");
    assert_eq!(s.corner_shape.top_left, CornerShape::Notch);
    assert_eq!(s.corner_shape.bottom_left, CornerShape::Notch);
    let s = one("writing-mode: vertical-rl; corner-inline-start-shape: scoop");
    assert_eq!(s.corner_shape.top_right, CornerShape::Superellipse(-1.0));
    assert_eq!(s.corner_shape.top_left, CornerShape::Superellipse(-1.0));
    assert_eq!(s.corner_shape.bottom_left, CornerShape::ROUND);
    let s = one("corner-block-end-shape: scoop scoop");
    assert_eq!(get(&s, "corner-block-end-shape"), "superellipse(-1)");
}

#[test]
fn corner_sizing_shorthands_set_shape_and_radius() {
    let s = one("corner-top-left: 10px bevel");
    assert_eq!(s.corner_shape.top_left, CornerShape::Superellipse(0.0));
    assert_eq!(s.border_radius.top_left.horizontal, px(10.0));
    assert_eq!(s.border_radius.top_left.vertical, px(10.0));
    assert_eq!(get(&s, "corner-top-left"), "superellipse(0) 10px");

    let s = one("corner-top-left: round");
    assert_eq!(s.corner_shape.top_left, CornerShape::ROUND);
    assert_eq!(
        s.border_radius.top_left.horizontal,
        LengthPercentage::Px(0.0)
    );
    assert_eq!(get(&s, "corner-top-left"), "0px");

    let s = one("corner-top: 10px 20px / 5px bevel scoop");
    assert_eq!(s.corner_shape.top_left, CornerShape::Superellipse(0.0));
    assert_eq!(s.corner_shape.top_right, CornerShape::Superellipse(-1.0));
    assert_eq!(s.border_radius.top_left.horizontal, px(10.0));
    assert_eq!(s.border_radius.top_left.vertical, px(5.0));
    assert_eq!(s.border_radius.top_right.horizontal, px(20.0));
    assert_eq!(s.border_radius.top_right.vertical, px(5.0));
    assert_eq!(
        get(&s, "corner-top"),
        "superellipse(0) superellipse(-1) 10px 20px / 5px"
    );

    let s = one("corner: 0 5px 5px 0 / 0 50% 50% 0 bevel");
    assert_eq!(s.border_radius.top_left.horizontal, px(0.0));
    assert_eq!(s.border_radius.top_right.horizontal, px(5.0));
    assert_eq!(
        s.border_radius.top_right.vertical,
        LengthPercentage::Percent(50.0)
    );
    assert_eq!(
        get(&s, "corner"),
        "superellipse(0) 0px 5px 5px 0px / 0px 50% 50% 0px"
    );

    let s = one("corner: square bevel bevel square 10px / 50%");
    assert_eq!(
        get(&s, "corner"),
        "superellipse(infinity) superellipse(0) superellipse(0) superellipse(infinity) 10px / 50%"
    );
    let s = one("corner: 0% bevel");
    assert_eq!(get(&s, "corner"), "superellipse(0) 0%");
    let s = one("corner: round");
    assert_eq!(get(&s, "corner"), "0px");
}

#[test]
fn logical_sizing_shorthands_follow_flow() {
    let s = one("corner-block-start: bevel 10px 20px");
    assert_eq!(s.corner_shape.top_left, CornerShape::Superellipse(0.0));
    assert_eq!(s.corner_shape.top_right, CornerShape::Superellipse(0.0));
    assert_eq!(s.border_radius.top_left.horizontal, px(10.0));
    assert_eq!(s.border_radius.top_right.horizontal, px(20.0));
    let s = one("direction: rtl; corner-block-start: bevel 10px 20px");
    assert_eq!(s.border_radius.top_right.horizontal, px(10.0));
    assert_eq!(s.border_radius.top_left.horizontal, px(20.0));
    let s = one("writing-mode: vertical-rl; corner-block-start: bevel 10px 20px");
    assert_eq!(s.border_radius.top_right.horizontal, px(10.0));
    assert_eq!(s.border_radius.bottom_right.horizontal, px(20.0));
    let s = one("corner-inline-start: scoop 10px 20px");
    assert_eq!(s.corner_shape.top_left, CornerShape::Superellipse(-1.0));
    assert_eq!(s.corner_shape.bottom_left, CornerShape::Superellipse(-1.0));
    assert_eq!(s.border_radius.top_left.horizontal, px(10.0));
    assert_eq!(s.border_radius.bottom_left.horizontal, px(20.0));
    let s = one("corner-start-start: squircle 4px");
    assert_eq!(s.corner_shape.top_left, CornerShape::Superellipse(2.0));
    assert_eq!(s.border_radius.top_left.horizontal, px(4.0));
    assert_eq!(get(&s, "corner-start-start"), "superellipse(2) 4px");
}

#[test]
fn invalid_corner_sizing_shorthands_are_dropped() {
    for bad in [
        "corner: auto",
        "corner: -1px",
        "corner: round 10px round",
        "corner: round 10% / 2rem squircle",
        "corner: round / 10px",
        "corner: 10px / bevel",
        "corner: 4px /",
        "corner: 1px 2px 3px 4px 5px",
        "corner: 4px angle 2% round",
        "corner-top: 1px 2px 3px",
        "corner-top: 10px / 5px / 3px",
        "corner-top-left: round round",
        "corner-top-left: 10px 5px / 3px",
        "corner-top-left: auto",
    ] {
        let s = one(&format!(
            "corner-top-left: 1px bevel; corner-top-left-shape: square; {bad}"
        ));
        assert_eq!(s.corner_shape.top_left, CornerShape::Square, "{bad}");
        assert_eq!(s.corner_shape.top_right, CornerShape::ROUND, "{bad}");
    }
}

#[test]
fn specified_values_serialize_canonically() {
    for (name, written, text) in [
        (
            "corner-top-left-shape",
            "SUPERELLIPSE(.5)",
            "superellipse(0.5)",
        ),
        (
            "corner-top-left-shape",
            "superellipse(calc(0.5 * 4))",
            "superellipse(calc(2))",
        ),
        ("corner-top-left-shape", "Round", "round"),
        ("corner-shape", "round round round round", "round"),
        ("corner-shape", "round scoop round scoop", "round scoop"),
        (
            "corner-shape",
            "bevel superellipse(2) squircle round",
            "bevel superellipse(2) squircle round",
        ),
        ("corner-top-shape", "bevel notch", "bevel notch"),
        ("corner-top-shape", "scoop scoop", "scoop"),
        ("corner", "0", "0px"),
        ("corner", "0px round", "0px"),
        ("corner", "round 3px", "3px"),
        ("corner", "3px round", "3px"),
        ("corner", "bevel 0.25em", "bevel 0.25em"),
        ("corner", "0.25em bevel", "bevel 0.25em"),
        ("corner", "0% bevel", "bevel 0%"),
        ("corner", "5px / 3px bevel", "bevel 5px / 3px"),
        (
            "corner",
            "bevel 0 5px 5px 0 / 0 50% 50% 0",
            "bevel 0px 5px 5px 0px / 0px 50% 50% 0px",
        ),
        (
            "corner",
            "bevel square bevel square 10px / 100%",
            "bevel square 10px / 100%",
        ),
        ("corner-top-left", "10px / 5px notch", "notch 10px 5px"),
        ("corner-top-left", "10px / 10px notch", "notch 10px"),
        ("corner-top-left", "round 30%", "30%"),
        (
            "corner-top",
            "10px 20px / 5px bevel scoop",
            "bevel scoop 10px 20px / 5px",
        ),
        ("corner-block-start", "10px bevel", "bevel 10px"),
    ] {
        let mut style = InlineStyle::default();
        assert!(style.set(name, written, ""), "{name}: {written}");
        assert_eq!(style.value(name), text, "{name}: {written}");
        // Its own canonical text is accepted and unchanged.
        assert!(!style.set(name, text, ""), "{name}: {text}");
    }
}

#[test]
fn specified_shorthand_splits_into_longhands() {
    let mut style = InlineStyle::default();
    assert!(style.set("corner-top", "10px 20px / 5px bevel scoop", ""));
    assert_eq!(style.value("corner-top-left-shape"), "bevel");
    assert_eq!(style.value("corner-top-right-shape"), "scoop");
    assert_eq!(style.value("border-top-left-radius"), "10px 5px");
    assert_eq!(style.value("border-top-right-radius"), "20px 5px");
    assert!(style.set("corner-top", "round", ""));
    assert_eq!(style.value("corner-top-left-shape"), "round");
    assert_eq!(style.value("border-top-left-radius"), "0px");

    let mut style = InlineStyle::default();
    assert!(style.set("corner-block-start", "10px bevel", ""));
    assert_eq!(style.value("custom-nothing"), "");
    assert_eq!(style.value("corner-start-start-shape"), "bevel");
    assert_eq!(style.value("corner-start-end-shape"), "bevel");
    assert_eq!(style.value("border-start-start-radius"), "10px");
    assert_eq!(style.value("border-start-end-radius"), "10px");

    let mut style = InlineStyle::default();
    assert!(style.set("corner-top-left", "10px / 5px notch", ""));
    assert_eq!(style.value("corner-top-left-shape"), "notch");
    assert_eq!(style.value("border-top-left-radius"), "10px 5px");
}

#[test]
fn corner_shape_interpolates_through_the_superellipse_parameter() {
    let mix = |a: CornerShape, b: CornerShape, p: f32| match CornerShape::mix(a, b, p) {
        CornerShape::Superellipse(k) => format!("{k:.2}"),
        CornerShape::Square => "inf".into(),
        CornerShape::Notch => "-inf".into(),
    };
    assert_eq!(
        mix(
            CornerShape::Superellipse(1.0),
            CornerShape::Superellipse(0.0),
            0.0
        ),
        "1.00"
    );
    assert_eq!(
        mix(
            CornerShape::Superellipse(1.0),
            CornerShape::Superellipse(0.0),
            0.6
        ),
        "0.36"
    );
    assert_eq!(
        mix(
            CornerShape::Superellipse(1.0),
            CornerShape::Superellipse(0.0),
            1.0
        ),
        "0.00"
    );
    assert_eq!(
        mix(
            CornerShape::Superellipse(1.0),
            CornerShape::Superellipse(0.0),
            1.5
        ),
        "-0.46"
    );
    assert_eq!(
        mix(
            CornerShape::Superellipse(1.0),
            CornerShape::Superellipse(-1.0),
            0.5
        ),
        "0.00"
    );
    assert_eq!(
        mix(
            CornerShape::Superellipse(1.0),
            CornerShape::Superellipse(-1.0),
            -0.3
        ),
        "1.91"
    );
    assert_eq!(
        mix(
            CornerShape::Superellipse(3.0),
            CornerShape::Superellipse(-2.0),
            -0.3
        ),
        "inf"
    );
    assert_eq!(mix(CornerShape::Notch, CornerShape::Square, -0.3), "-inf");
    assert_eq!(mix(CornerShape::Notch, CornerShape::Square, 1.5), "inf");
    assert_eq!(
        mix(
            CornerShape::Superellipse(3.0),
            CornerShape::Superellipse(-2.0),
            0.5
        ),
        "0.16"
    );
}

#[test]
fn adversarial_corner_values_do_not_panic() {
    let deep = "superellipse(".repeat(64) + "1" + &")".repeat(64);
    let long = format!(
        "corner-shape: {}; corner: {}",
        "round ".repeat(500),
        "1px ".repeat(500)
    );
    for css in [
        "corner: / / /",
        "corner: superellipse(",
        "corner-top-left-shape: superellipse()",
        "corner: 999999999999999999999999999999999999999999px",
        "corner-shape: round",
        &format!("corner-top-left-shape: {deep}"),
        &long,
    ] {
        let s = one(css);
        let _ = get(&s, "corner");
        let _ = get(&s, "corner-shape");
        let _ = get(&s, "corner-top-left");
    }
    // Deeply nested calc inside superellipse is bounded and rejected, not a stack overflow.
    let s = one(&format!(
        "corner-top-left-shape: superellipse(calc({}))",
        "(1 + ".repeat(100) + "1" + &")".repeat(100)
    ));
    let _ = s.corner_shape.top_left;
}
