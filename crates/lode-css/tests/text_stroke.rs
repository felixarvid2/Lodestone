//! `-webkit-text-stroke-width`, `-webkit-text-stroke-color`, the `-webkit-text-stroke` shorthand
//! and `-webkit-text-fill-color`: parsing, inheritance, CSS-wide keywords, computed values, the
//! width cap and robustness on adversarial input.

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

fn width(v: &str) -> f32 {
    one(&format!("-webkit-text-stroke-width: {v}")).webkit_text_stroke_width
}

fn stroke_color(v: &str) -> Option<Color> {
    one(&format!("-webkit-text-stroke-color: {v}")).webkit_text_stroke_color
}

fn fill_color(v: &str) -> Option<Color> {
    one(&format!("-webkit-text-fill-color: {v}")).webkit_text_fill_color
}

fn computed(s: &ComputedStyle, name: &str) -> String {
    computed_property_value(s, name, None).unwrap_or_else(|| panic!("missing {name}"))
}

#[test]
fn initial_values() {
    let s = one("");
    assert_eq!(s.webkit_text_stroke_width, 0.0);
    assert_eq!(s.webkit_text_stroke_color, None);
    assert_eq!(s.webkit_text_fill_color, None);
    assert_eq!(s.text_fill_color(), Color::BLACK);
    assert_eq!(s.used_text_stroke(), (0.0, Color::BLACK));
    assert_eq!(computed(&s, "-webkit-text-stroke-width"), "0px");
    assert_eq!(computed(&s, "-webkit-text-stroke-color"), "rgb(0, 0, 0)");
    assert_eq!(computed(&s, "-webkit-text-fill-color"), "rgb(0, 0, 0)");
    assert_eq!(computed(&s, "-webkit-text-stroke"), "0px rgb(0, 0, 0)");
}

#[test]
fn widths_and_keywords() {
    assert_eq!(width("0"), 0.0);
    assert_eq!(width("0px"), 0.0);
    assert_eq!(width("2px"), 2.0);
    assert_eq!(width("2.5px"), 2.5);
    assert_eq!(width("thin"), 1.0);
    assert_eq!(width("medium"), 3.0);
    assert_eq!(width("thick"), 5.0);
    assert_eq!(width("THICK"), 5.0);
    assert_eq!(width("1pt"), 4.0 / 3.0);
    assert_eq!(width("1in"), 96.0);
    // Lengths resolve against the element's font size and viewport units.
    assert_eq!(
        one("font-size: 10px; -webkit-text-stroke-width: 2em").webkit_text_stroke_width,
        20.0
    );
    assert_eq!(
        one("-webkit-text-stroke-width: calc(1px + 1em)").webkit_text_stroke_width,
        17.0
    );
}

#[test]
fn width_is_capped_and_clamped() {
    assert_eq!(width("5000px"), MAX_TEXT_STROKE_WIDTH);
    assert_eq!(width("1e30px"), MAX_TEXT_STROKE_WIDTH);
    assert_eq!(width("calc(1e30px)"), MAX_TEXT_STROKE_WIDTH);
    // A negative calc result clamps to 0; negative literals are invalid.
    assert_eq!(
        one("-webkit-text-stroke-width: calc(1px - 5px)").webkit_text_stroke_width,
        0.0
    );
    assert_eq!(width("-2px"), 0.0);
    // Huge lengths do not leave the computed style.
    let s = one("-webkit-text-stroke-width: 99999999px");
    assert_eq!(s.webkit_text_stroke_width, MAX_TEXT_STROKE_WIDTH);
    assert_eq!(computed(&s, "-webkit-text-stroke-width"), "1000px");
}

#[test]
fn invalid_widths_keep_the_previous_value() {
    for v in [
        "",
        "-1px",
        "10%",
        "calc(1px + 10%)",
        "nonsense",
        "2",
        "1px 2px",
        "thin medium",
        "medium thick",
        "2px red",
        "'2px'",
    ] {
        let s = one(&format!(
            "-webkit-text-stroke-width: 4px; -webkit-text-stroke-width: {v}"
        ));
        assert_eq!(
            s.webkit_text_stroke_width, 4.0,
            "value {v:?} must be invalid"
        );
    }
}

#[test]
fn colours_and_currentcolor() {
    assert_eq!(stroke_color("red"), Some(Color::rgb(255, 0, 0)));
    assert_eq!(stroke_color("#00f"), Some(Color::rgb(0, 0, 255)));
    assert_eq!(stroke_color("currentcolor"), None);
    assert_eq!(stroke_color("currentColor"), None);
    assert_eq!(set_after("red", "currentcolor"), None);
    assert_eq!(fill_color("red"), Some(Color::rgb(255, 0, 0)));
    assert_eq!(fill_color("transparent"), Some(Color::TRANSPARENT));
    assert_eq!(fill_color("currentcolor"), None);
    assert_eq!(set_after("red", "currentcolor"), None);
    // currentcolor resolves against the element's own `color`.
    let s = one(
        "color: #123456; -webkit-text-fill-color: currentcolor; -webkit-text-stroke-color: currentcolor",
    );
    assert_eq!(s.text_fill_color(), Color::rgb(0x12, 0x34, 0x56));
    assert_eq!(s.used_text_stroke().1, Color::rgb(0x12, 0x34, 0x56));
    // `light-dark()` resolves against the used colour scheme.
    let s = one("color-scheme: dark; -webkit-text-stroke-color: light-dark(red, blue)");
    assert_eq!(s.webkit_text_stroke_color, Some(Color::rgb(0, 0, 255)));
    let s = one("color-scheme: light; -webkit-text-fill-color: light-dark(red, blue)");
    assert_eq!(s.webkit_text_fill_color, Some(Color::rgb(255, 0, 0)));
    // Relative colours resolved against currentcolor keep it `Some`.
    let s = one("color: #0f0; -webkit-text-stroke-color: rgb(from currentcolor r g b / 50%)");
    assert_eq!(
        s.webkit_text_stroke_color,
        Some(Color {
            r: 0,
            g: 255,
            b: 0,
            a: 128
        })
    );
    for v in ["", "dot", "red blue", "5", "'red'", "rgb(1,2)"] {
        let s = one(&format!(
            "-webkit-text-stroke-color: red; -webkit-text-stroke-color: {v}"
        ));
        assert_eq!(
            s.webkit_text_stroke_color,
            Some(Color::rgb(255, 0, 0)),
            "value {v:?} must be invalid"
        );
        let s = one(&format!(
            "-webkit-text-fill-color: red; -webkit-text-fill-color: {v}"
        ));
        assert_eq!(
            s.webkit_text_fill_color,
            Some(Color::rgb(255, 0, 0)),
            "value {v:?} must be invalid"
        );
    }
}

fn set_after(first: &str, second: &str) -> Option<Color> {
    one(&format!(
        "-webkit-text-stroke-color: {first}; -webkit-text-stroke-color: {second}"
    ))
    .webkit_text_stroke_color
}

#[test]
fn shorthand_forms() {
    let s = one("-webkit-text-stroke: 2px red");
    assert_eq!(s.webkit_text_stroke_width, 2.0);
    assert_eq!(s.webkit_text_stroke_color, Some(Color::rgb(255, 0, 0)));
    let s = one("-webkit-text-stroke: red 2px");
    assert_eq!(s.webkit_text_stroke_width, 2.0);
    assert_eq!(s.webkit_text_stroke_color, Some(Color::rgb(255, 0, 0)));
    let s = one("-webkit-text-stroke: THICK rgb(1, 2, 3)");
    assert_eq!(s.webkit_text_stroke_width, 5.0);
    assert_eq!(s.webkit_text_stroke_color, Some(Color::rgb(1, 2, 3)));
    let s = one("-webkit-text-stroke: calc(1px + 2px) #0f0");
    assert_eq!(s.webkit_text_stroke_width, 3.0);
    assert_eq!(s.webkit_text_stroke_color, Some(Color::rgb(0, 255, 0)));
    // A missing width is 0, a missing colour is currentcolor.
    let s = one("-webkit-text-stroke: blue");
    assert_eq!(s.webkit_text_stroke_width, 0.0);
    assert_eq!(s.webkit_text_stroke_color, Some(Color::rgb(0, 0, 255)));
    let s = one("-webkit-text-stroke: 3px");
    assert_eq!(s.webkit_text_stroke_width, 3.0);
    assert_eq!(s.webkit_text_stroke_color, None);
    let s = one("-webkit-text-stroke: currentcolor thick");
    assert_eq!(s.webkit_text_stroke_width, 5.0);
    assert_eq!(s.webkit_text_stroke_color, None);
    // The shorthand resets both longhands; it leaves the fill colour alone.
    let s = one(
        "-webkit-text-stroke-width: 9px; -webkit-text-stroke-color: green; \
         -webkit-text-fill-color: red; -webkit-text-stroke: 2px",
    );
    assert_eq!(s.webkit_text_stroke_width, 2.0);
    assert_eq!(s.webkit_text_stroke_color, None);
    assert_eq!(s.webkit_text_fill_color, Some(Color::rgb(255, 0, 0)));
    // A colour with a function form takes part in the shorthand.
    let s = one("-webkit-text-stroke: 2px light-dark(red, blue)");
    assert_eq!(s.webkit_text_stroke_color, Some(Color::rgb(255, 0, 0)));
}

#[test]
fn invalid_shorthands_drop_the_declaration() {
    for v in [
        "",
        "2px 3px",
        "thin medium",
        "red blue",
        "red 2px blue",
        "2px red 3px",
        "red red",
        "thick thick",
        "-1px red",
        "10% red",
        "nonsense red",
        "2px, red",
        "2px calc(1px + 10%)",
    ] {
        let s = one(&format!(
            "-webkit-text-stroke: open; -webkit-text-stroke-width: 7px; \
             -webkit-text-stroke-color: blue; -webkit-text-stroke: {v}"
        ));
        assert_eq!(
            s.webkit_text_stroke_width, 7.0,
            "value {v:?} must be invalid"
        );
        assert_eq!(
            s.webkit_text_stroke_color,
            Some(Color::rgb(0, 0, 255)),
            "value {v:?} must be invalid"
        );
    }
}

#[test]
fn inherited_and_css_wide_keywords() {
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
            "-webkit-text-stroke: 2px red; -webkit-text-fill-color: #0f0",
        )],
    );
    let inner = el(&mut d, outer, "span", &[("style", "color: blue")]);
    let reset = el(
        &mut d,
        outer,
        "span",
        &[(
            "style",
            "-webkit-text-stroke: initial; -webkit-text-fill-color: initial",
        )],
    );
    let inherit = el(
        &mut d,
        reset,
        "b",
        &[(
            "style",
            "-webkit-text-stroke-color: inherit; -webkit-text-fill-color: inherit",
        )],
    );
    let unset = el(
        &mut d,
        outer,
        "i",
        &[(
            "style",
            "-webkit-text-stroke: unset; -webkit-text-fill-color: unset",
        )],
    );
    let styles = compute_styles(&d, &[]);
    let s = styles.get(inner).unwrap();
    assert_eq!(s.webkit_text_stroke_width, 2.0);
    assert_eq!(s.webkit_text_stroke_color, Some(Color::rgb(255, 0, 0)));
    assert_eq!(s.webkit_text_fill_color, Some(Color::rgb(0, 255, 0)));
    assert_eq!(s.text_fill_color(), Color::rgb(0, 255, 0));
    let s = styles.get(reset).unwrap();
    assert_eq!(s.webkit_text_stroke_width, 0.0);
    assert_eq!(s.webkit_text_stroke_color, None);
    assert_eq!(s.webkit_text_fill_color, None);
    assert_eq!(s.text_fill_color(), s.color);
    // `inherit` copies the reset value; `unset` on inherited properties inherits.
    let s = styles.get(inherit).unwrap();
    assert_eq!(s.webkit_text_stroke_width, 0.0);
    assert_eq!(s.webkit_text_stroke_color, None);
    assert_eq!(s.webkit_text_fill_color, None);
    let s = styles.get(unset).unwrap();
    assert_eq!(s.webkit_text_stroke_width, 2.0);
    assert_eq!(s.webkit_text_stroke_color, Some(Color::rgb(255, 0, 0)));
    assert_eq!(s.webkit_text_fill_color, Some(Color::rgb(0, 255, 0)));
    // A currentcolor stroke stays currentcolor when inherited: the child's own color shows.
    let parent = el(
        &mut d,
        body,
        "div",
        &[("style", "color: red; -webkit-text-stroke: 2px currentcolor")],
    );
    let child = el(&mut d, parent, "span", &[("style", "color: blue")]);
    let styles = compute_styles(&d, &[]);
    let s = styles.get(child).unwrap();
    assert_eq!(s.webkit_text_stroke_color, None);
    assert_eq!(s.used_text_stroke(), (2.0, Color::rgb(0, 0, 255)));
}

#[test]
fn computed_values_and_shorthand_serialize() {
    let s = one("color: blue; -webkit-text-fill-color: transparent; \
         -webkit-text-stroke: 2px red");
    assert_eq!(computed(&s, "-webkit-text-fill-color"), "rgba(0, 0, 0, 0)");
    assert_eq!(computed(&s, "-webkit-text-stroke-width"), "2px");
    assert_eq!(computed(&s, "-webkit-text-stroke-color"), "rgb(255, 0, 0)");
    assert_eq!(computed(&s, "-webkit-text-stroke"), "2px rgb(255, 0, 0)");
    let s = one("color: #0f0; -webkit-text-stroke: thick; -webkit-text-fill-color: currentcolor");
    assert_eq!(computed(&s, "-webkit-text-fill-color"), "rgb(0, 255, 0)");
    assert_eq!(computed(&s, "-webkit-text-stroke-width"), "5px");
    assert_eq!(computed(&s, "-webkit-text-stroke-color"), "rgb(0, 255, 0)");
}

#[test]
fn var_substitution_sets_the_longhands_and_the_shorthand() {
    let s = one("--w: 3px; --c: #00f; -webkit-text-stroke: var(--w) var(--c)");
    assert_eq!(s.webkit_text_stroke_width, 3.0);
    assert_eq!(s.webkit_text_stroke_color, Some(Color::rgb(0, 0, 255)));
    let s = one("--w: 4px; -webkit-text-stroke-width: var(--w); -webkit-text-fill-color: var(--c)");
    // The missing custom property makes the declaration invalid at computed-value time:
    // the inherited fill colour falls back to its initial value (`currentcolor`).
    assert_eq!(s.webkit_text_stroke_width, 4.0);
    assert_eq!(s.webkit_text_fill_color, None);
}

#[test]
fn adversarial_input_is_rejected_without_heavy_work() {
    // A huge token list, deep calc nesting, a function that the end closes and very long identifiers.
    let many = "1px ".repeat(2000);
    let s = one(&format!(
        "-webkit-text-stroke-width: 3px; -webkit-text-stroke-width: {many}"
    ));
    assert_eq!(s.webkit_text_stroke_width, 3.0);
    let many_colors = "red ".repeat(2000);
    let s = one(&format!(
        "-webkit-text-stroke: 2px blue; -webkit-text-stroke: {many_colors}"
    ));
    assert_eq!(s.webkit_text_stroke_width, 2.0);
    assert_eq!(s.webkit_text_stroke_color, Some(Color::rgb(0, 0, 255)));
    let deep = format!("{}1px{}", "calc(".repeat(500), ")".repeat(500));
    let s = one(&format!(
        "-webkit-text-stroke-width: 4px; -webkit-text-stroke-width: {deep}"
    ));
    assert_eq!(s.webkit_text_stroke_width, 4.0);
    let s = one("-webkit-text-stroke-width: calc(1px + 2px");
    assert_eq!(s.webkit_text_stroke_width, 3.0);
    let huge = "a".repeat(100_000);
    let s = one(&format!("-webkit-text-stroke: {huge}"));
    assert_eq!(s.webkit_text_stroke_width, 0.0);
    assert_eq!(s.webkit_text_stroke_color, None);
    let s = one(&format!(
        "-webkit-text-stroke-color: #{huge}; -webkit-text-fill-color: {huge}"
    ));
    assert_eq!(s.webkit_text_stroke_color, None);
    assert_eq!(s.webkit_text_fill_color, None);
}

fn order(v: &str) -> PaintOrder {
    one(&format!("paint-order: {v}")).paint_order
}

#[test]
fn paint_order_parses_keywords_and_fills_the_defaults() {
    use PaintOrderComponent::{Fill, Markers, Stroke};
    let components = |v: &str| order(v).components();
    assert_eq!(order("normal"), PaintOrder::NORMAL);
    assert_eq!(order("NORMAL"), PaintOrder::NORMAL);
    assert_eq!(components("fill"), [Fill, Stroke, Markers]);
    assert_eq!(components("fill stroke"), [Fill, Stroke, Markers]);
    assert_eq!(components("fill stroke markers"), [Fill, Stroke, Markers]);
    assert_eq!(components("markers stroke fill"), [Markers, Stroke, Fill]);
    assert_eq!(components("stroke fill"), [Stroke, Fill, Markers]);
    assert_eq!(components("stroke"), [Stroke, Fill, Markers]);
    assert_eq!(components("markers"), [Markers, Fill, Stroke]);
    assert_eq!(components("markers fill"), [Markers, Fill, Stroke]);
    assert_eq!(components("fill markers"), [Fill, Markers, Stroke]);
    assert_eq!(components("stroke markers"), [Stroke, Markers, Fill]);
    assert_eq!(components("markers stroke"), [Markers, Stroke, Fill]);
    assert_eq!(components("STROKE FILL"), [Stroke, Fill, Markers]);
    // Only the order of stroke and fill decides whether the text stroke is under the fill.
    for (v, under) in [
        ("normal", false),
        ("fill", false),
        ("fill stroke", false),
        ("stroke", true),
        ("stroke fill", true),
        ("markers fill stroke", false),
        ("markers stroke fill", true),
        ("stroke markers", true),
        ("fill markers stroke", false),
    ] {
        assert_eq!(order(v).stroke_before_fill(), under, "{v}");
    }
}

#[test]
fn invalid_paint_orders_keep_the_previous_value() {
    for v in [
        "",
        "none",
        "fill fill",
        "stroke stroke",
        "markers markers",
        "normal fill",
        "fill normal",
        "normal normal",
        "fill stroke markers fill",
        "fill stroke fill",
        "stroke, fill",
        "1px",
        "fill 1px",
        "'fill'",
        "fill / stroke",
    ] {
        let s = one(&format!("paint-order: stroke; paint-order: {v}"));
        assert!(
            s.paint_order.stroke_before_fill(),
            "value {v:?} must be invalid"
        );
        assert_eq!(
            s.paint_order.components(),
            [
                PaintOrderComponent::Stroke,
                PaintOrderComponent::Fill,
                PaintOrderComponent::Markers
            ],
            "value {v:?} must be invalid"
        );
    }
}

#[test]
fn paint_order_is_inherited_and_serializes_the_shortest_form() {
    let mut d = Document::new();
    let root = d.root();
    let html = el(&mut d, root, "html", &[]);
    let body = el(&mut d, html, "body", &[]);
    let outer = el(&mut d, body, "div", &[("style", "paint-order: stroke")]);
    let inner = el(&mut d, outer, "span", &[]);
    let reset = el(&mut d, outer, "span", &[("style", "paint-order: initial")]);
    let unset = el(&mut d, outer, "span", &[("style", "paint-order: unset")]);
    let styles = compute_styles(&d, &[]);
    assert!(styles.get(inner).unwrap().paint_order.stroke_before_fill());
    assert_eq!(styles.get(reset).unwrap().paint_order, PaintOrder::NORMAL);
    assert!(styles.get(unset).unwrap().paint_order.stroke_before_fill());
    let css = |v: &str| computed(&one(&format!("paint-order: {v}")), "paint-order");
    assert_eq!(css("normal"), "normal");
    assert_eq!(css("fill stroke markers"), "normal");
    assert_eq!(css("fill"), "normal");
    assert_eq!(css("stroke"), "stroke");
    assert_eq!(css("stroke fill"), "stroke");
    assert_eq!(css("markers"), "markers");
    assert_eq!(css("markers fill stroke"), "markers");
    assert_eq!(css("fill markers stroke"), "fill markers");
    assert_eq!(css("markers stroke fill"), "markers stroke");
    assert_eq!(css("stroke markers"), "stroke markers");
    assert_eq!(one("").paint_order, PaintOrder::NORMAL);
    assert_eq!(computed(&one(""), "paint-order"), "normal");
}

#[test]
fn paint_order_adversarial_input_is_rejected_without_heavy_work() {
    let many = "fill ".repeat(5000);
    let s = one(&format!("paint-order: stroke; paint-order: {many}"));
    assert!(s.paint_order.stroke_before_fill());
    let huge = "f".repeat(100_000);
    let s = one(&format!("paint-order: stroke; paint-order: {huge}"));
    assert!(s.paint_order.stroke_before_fill());
    let s = one("paint-order: stroke fill markers markers fill stroke");
    assert_eq!(s.paint_order, PaintOrder::NORMAL);
}
