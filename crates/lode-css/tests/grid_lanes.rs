//! Grid lanes (CSS Grid 3): the `grid-lanes` display keywords, `grid-lanes-direction` and
//! `fit-tolerance`, and the grid axis they give. Parsing, invalid values and the cascade. A
//! `grid-lanes` container whose grid axis is the inline axis is laid out in column lanes (see
//! `lode-layout`); row lanes lay out as a block container for now.

use lode_css::*;
use lode_dom::{Attribute, Document, NodeId};

fn el(doc: &mut Document, parent: NodeId, name: &str, attrs: &[(&str, &str)]) -> NodeId {
    let a = attrs.iter().map(|(k, v)| Attribute::new(*k, *v)).collect();
    let n = doc.create_element(name, a);
    doc.append_child(parent, n).unwrap();
    n
}

fn one(css_decl: &str) -> ComputedStyle {
    let mut d = Document::new();
    let root = d.root();
    let html = el(&mut d, root, "html", &[]);
    let body = el(&mut d, html, "body", &[]);
    let n = el(&mut d, body, "div", &[("style", css_decl)]);
    compute_styles(&d, &[]).get(n).unwrap().clone()
}

#[test]
fn display_grid_lanes() {
    assert_eq!(one("display: grid-lanes").display, Display::GridLanes);
    assert_eq!(
        one("display: inline-grid-lanes").display,
        Display::InlineGridLanes
    );
    // The multi-keyword forms (CSS Display 3 §2) and the `-webkit-box` fallback.
    assert_eq!(one("display: block grid-lanes").display, Display::GridLanes);
    assert_eq!(
        one("display: inline grid-lanes").display,
        Display::InlineGridLanes
    );
    assert_eq!(
        one("flow grid-lanes").display,
        Display::Inline,
        "not a pair"
    );
    // An out-of-flow or floated box is blockified (CSS 2.1 §9.7).
    for position in ["position: absolute", "position: fixed", "float: left"] {
        assert_eq!(
            one(&format!("display: inline-grid-lanes; {position}")).display,
            Display::GridLanes,
            "{position}"
        );
    }
}

#[test]
fn grid_lanes_direction_values() {
    let initial = GridLanesDirection::default();
    assert_eq!(initial.axis, LanesAxis::Normal);
    assert!(!initial.track_reverse);
    assert!(!initial.fill_reverse);
    // Not inherited.
    assert_eq!(one("color: #0a0").grid_lanes_direction, initial);

    let d = one("grid-lanes-direction: row").grid_lanes_direction;
    assert_eq!(d.axis, LanesAxis::Row);
    assert!(!d.track_reverse && !d.fill_reverse);
    let d = one("grid-lanes-direction: column").grid_lanes_direction;
    assert_eq!(d.axis, LanesAxis::Column);
    let d = one("grid-lanes-direction: column fill-reverse").grid_lanes_direction;
    assert_eq!(d.axis, LanesAxis::Column);
    assert!(d.fill_reverse && !d.track_reverse);
    let d = one("grid-lanes-direction: fill-reverse column").grid_lanes_direction;
    assert_eq!(d.axis, LanesAxis::Column);
    assert!(d.fill_reverse && !d.track_reverse);
    let d = one("grid-lanes-direction: row track-reverse fill-reverse").grid_lanes_direction;
    assert_eq!(d.axis, LanesAxis::Row);
    assert!(d.track_reverse && d.fill_reverse);
    // `normal` picks the grid axis from the templates.
    assert_eq!(
        one("grid-lanes-direction: normal").grid_lanes_direction,
        initial
    );
    assert_eq!(
        one("grid-lanes-direction: normal; grid-lanes-direction: bogus").grid_lanes_direction,
        initial,
        "the invalid declaration leaves the initial value"
    );
}

#[test]
fn grid_lanes_direction_invalid_values() {
    for bad in [
        "",
        "row row",
        "column column",
        "row column",
        "row make-believe",
        "track-reverse",
        "fill-reverse",
        "normal row",
        "row normal",
        "row track-reverse track-reverse",
        "row fill-reverse fill-reverse",
    ] {
        assert_eq!(
            one(&format!("grid-lanes-direction: {bad}")).grid_lanes_direction,
            GridLanesDirection::default(),
            "`grid-lanes-direction: {bad}` must be invalid"
        );
    }
}

#[test]
fn fit_tolerance_values() {
    assert_eq!(one("color: #0a0").fit_tolerance, FitTolerance::Normal);
    assert_eq!(
        one("fit-tolerance: normal").fit_tolerance,
        FitTolerance::Normal
    );
    assert_eq!(
        one("fit-tolerance: infinite").fit_tolerance,
        FitTolerance::Infinite
    );
    assert_eq!(
        one("fit-tolerance: 0").fit_tolerance,
        FitTolerance::Size(LengthPercentage::Px(0.0))
    );
    assert_eq!(
        one("fit-tolerance: 10px").fit_tolerance,
        FitTolerance::Size(LengthPercentage::Px(10.0))
    );
    // A length resolves against the font size at computed-value time.
    assert_eq!(
        one("fit-tolerance: 2em").fit_tolerance,
        FitTolerance::Size(LengthPercentage::Px(32.0))
    );
    assert_eq!(
        one("font-size: 10px; fit-tolerance: 2em").fit_tolerance,
        FitTolerance::Size(LengthPercentage::Px(20.0))
    );
    // A percentage is kept for layout (of the grid-axis content size).
    assert_eq!(
        one("fit-tolerance: 5%").fit_tolerance,
        FitTolerance::Size(LengthPercentage::Percent(5.0))
    );
    assert_eq!(
        one("fit-tolerance: calc(1em + 2px)").fit_tolerance,
        FitTolerance::Size(LengthPercentage::Px(18.0))
    );
}

#[test]
fn fit_tolerance_invalid_values() {
    for bad in ["-1px", "bogus", "1px 2px", "normal 1px"] {
        assert_eq!(
            one(&format!("fit-tolerance: {bad}")).fit_tolerance,
            FitTolerance::Normal,
            "`fit-tolerance: {bad}` must be invalid"
        );
    }
    // A negative `calc()` result is clamped to zero.
    assert_eq!(
        one("fit-tolerance: calc(1px - 2em)").fit_tolerance,
        FitTolerance::Size(LengthPercentage::Px(0.0))
    );
}

#[test]
fn grid_lanes_properties_inherit_from_the_parent() {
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
            "grid-lanes-direction: column fill-reverse; fit-tolerance: 7px",
        )],
    );
    let child = el(
        &mut d,
        parent,
        "div",
        &[(
            "style",
            "grid-lanes-direction: inherit; fit-tolerance: inherit",
        )],
    );
    let st = compute_styles(&d, &[]);
    let s = st.get(child).unwrap();
    assert_eq!(s.grid_lanes_direction.axis, LanesAxis::Column);
    assert!(s.grid_lanes_direction.fill_reverse);
    assert_eq!(
        s.fit_tolerance,
        FitTolerance::Size(LengthPercentage::Px(7.0))
    );
}

#[test]
fn grid_lanes_properties_are_not_inherited() {
    let mut d = Document::new();
    let root = d.root();
    let html = el(&mut d, root, "html", &[]);
    let body = el(&mut d, html, "body", &[]);
    let parent = el(
        &mut d,
        body,
        "div",
        &[("style", "grid-lanes-direction: row; fit-tolerance: 7px")],
    );
    let child = el(&mut d, parent, "div", &[]);
    let st = compute_styles(&d, &[]);
    let s = st.get(child).unwrap();
    assert_eq!(s.grid_lanes_direction, GridLanesDirection::default());
    assert_eq!(s.fit_tolerance, FitTolerance::Normal);
}

#[test]
fn grid_lanes_values_are_bounded() {
    // A long list of keywords stays invalid without a quadratic scan.
    let many = "row ".repeat(1000);
    assert_eq!(
        one(&format!("grid-lanes-direction: {many}")).grid_lanes_direction,
        GridLanesDirection::default()
    );
    // A huge length is clamped like every other computed length.
    match one("fit-tolerance: 99999999999px").fit_tolerance {
        FitTolerance::Size(LengthPercentage::Px(p)) => {
            assert!(p.is_finite() && p <= 1e7, "{p}");
        }
        other => panic!("{other:?}"),
    }
}

#[test]
fn the_grid_axis_comes_from_the_direction_or_the_templates() {
    // `grid-lanes-direction`: `column` and `row` decide the axis themselves.
    assert!(one("display: grid-lanes; grid-lanes-direction: column").is_column_lanes());
    assert!(!one("display: grid-lanes; grid-lanes-direction: row").is_column_lanes());
    // `normal` (`row` in the grammar is not the axis): the templates decide, the inline axis
    // when both or neither has tracks.
    let only_rows = "display: grid-lanes; grid-template-rows: 10px 10px";
    assert!(!one(only_rows).is_column_lanes());
    assert!(one("display: grid-lanes; grid-template-columns: 10px").is_column_lanes());
    assert!(
        one("display: grid-lanes; grid-template-columns: 10px; grid-template-rows: 10px")
            .is_column_lanes()
    );
    assert!(one("display: grid-lanes").is_column_lanes());
    // A non-lanes container is never column lanes.
    assert!(!one("display: grid; grid-template-rows: 10px").is_column_lanes());
    assert!(!one("display: block").is_column_lanes());
    // `inline-grid-lanes` is a lanes container too.
    assert!(one("display: inline-grid-lanes; grid-lanes-direction: column").is_column_lanes());
    assert!(one("display: inline-grid-lanes").is_lanes());
}

#[test]
fn a_grid_layout_is_a_grid_or_column_lanes() {
    assert!(one("display: grid").is_grid_layout());
    assert!(one("display: inline-grid").is_grid_layout());
    assert!(one("display: grid-lanes; grid-lanes-direction: column").is_grid_layout());
    // Row lanes stay a block container, so they are not a grid layout.
    assert!(!one("display: grid-lanes; grid-lanes-direction: row").is_grid_layout());
    assert!(!one("display: grid-lanes; grid-template-rows: 10px").is_grid_layout());
    assert!(!one("display: block").is_grid_layout());
    assert!(!one("display: flex").is_grid_layout());
}
