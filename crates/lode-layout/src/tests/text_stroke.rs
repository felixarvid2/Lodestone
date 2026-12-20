//! `-webkit-text-stroke-*` and `-webkit-text-fill-color`: the values carried by text fragments,
//! the cap, the shadow currentcolor rule and that the stroke never changes the line box.

use super::*;

fn page(text: &str, f: impl FnOnce(&mut ComputedStyle)) -> (Doc, NodeId) {
    let mut d = Doc::new();
    let (_, body) = d.html_body();
    let p = d.el(body, "p", text_block(400.0, f));
    d.text(p, text);
    (d, p)
}

fn line(d: &Doc, p: NodeId) -> crate::LineBox {
    let t = layout_with(&d.doc, &d.styles, &FakeText, VIEWPORT, None);
    get(&t, p).lines[0].clone()
}

fn approx(a: f32, b: f32) {
    assert!((a - b).abs() < 0.01, "{a} vs {b}");
}

#[test]
fn defaults_have_no_stroke_and_use_color() {
    let (d, p) = page("ab", |s| s.color = Color::rgb(9, 8, 7));
    let f = &line(&d, p).fragments[0];
    assert_eq!(f.color, Color::rgb(9, 8, 7));
    assert_eq!(f.stroke_width, 0.0);
    assert_eq!(f.stroke_color, Color::rgb(9, 8, 7));
}

#[test]
fn stroke_and_fill_values_reach_the_fragment() {
    let (d, p) = page("ab", |s| {
        s.color = Color::rgb(0, 0, 255);
        s.webkit_text_fill_color = Some(Color::TRANSPARENT);
        s.webkit_text_stroke_width = 6.0;
        s.webkit_text_stroke_color = Some(Color::rgb(255, 0, 0));
    });
    let f = &line(&d, p).fragments[0];
    assert_eq!(f.color, Color::TRANSPARENT);
    assert_eq!(f.stroke_width, 6.0);
    assert_eq!(f.stroke_color, Color::rgb(255, 0, 0));
    assert_eq!(f.paint_order, lode_css::PaintOrder::NORMAL);
}

#[test]
fn paint_order_reaches_the_fragment() {
    let (d, p) = page("ab", |_| {});
    assert_eq!(
        line(&d, p).fragments[0].paint_order,
        lode_css::PaintOrder::NORMAL
    );
    let (d, p) = page("ab", |s| {
        s.paint_order = text_block_paint_order();
    });
    let order = line(&d, p).fragments[0].paint_order;
    assert!(order.stroke_before_fill());
    assert_eq!(
        order.components(),
        [
            lode_css::PaintOrderComponent::Stroke,
            lode_css::PaintOrderComponent::Fill,
            lode_css::PaintOrderComponent::Markers,
        ]
    );
}

/// `paint-order: stroke` parsed by the CSS parser (the layout tests build styles by hand).
fn text_block_paint_order() -> lode_css::PaintOrder {
    use lode_dom::{Attribute, Document};
    let mut doc = Document::new();
    let root = doc.root();
    let el = doc.create_element("div", vec![Attribute::new("style", "paint-order: stroke")]);
    doc.append_child(root, el).unwrap();
    let styles = lode_css::compute_styles(&doc, &[]);
    styles.get(el).unwrap().paint_order
}

#[test]
fn currentcolor_resolves_against_the_element_color() {
    let (d, p) = page("ab", |s| {
        s.color = Color::rgb(1, 2, 3);
        s.webkit_text_fill_color = None;
        s.webkit_text_stroke_width = 3.0;
        s.webkit_text_stroke_color = None;
    });
    let f = &line(&d, p).fragments[0];
    assert_eq!(f.color, Color::rgb(1, 2, 3));
    assert_eq!(f.stroke_color, Color::rgb(1, 2, 3));
}

#[test]
fn the_stroke_never_changes_the_line_box_or_advances() {
    let (plain, pp) = page("abc", |_| {});
    let (stroked, sp) = page("abc", |s| {
        s.webkit_text_stroke_width = 60.0;
        s.webkit_text_stroke_color = Some(Color::rgb(255, 0, 0));
        s.webkit_text_fill_color = Some(Color::TRANSPARENT);
    });
    let a = line(&plain, pp);
    let b = line(&stroked, sp);
    approx(a.rect.height, b.rect.height);
    approx(a.baseline, b.baseline);
    approx(a.fragments[0].width, b.fragments[0].width);
    assert_eq!(b.fragments[0].glyphs.len(), a.fragments[0].glyphs.len());
    assert_eq!(b.fragments[0].stroke_width, 60.0);
}

#[test]
fn widths_are_clamped_and_non_finite_is_no_stroke() {
    let (d, p) = page("ab", |s| s.webkit_text_stroke_width = 5000.0);
    assert_eq!(
        line(&d, p).fragments[0].stroke_width,
        lode_css::MAX_TEXT_STROKE_WIDTH
    );
    let (d, p) = page("ab", |s| s.webkit_text_stroke_width = f32::NAN);
    assert_eq!(line(&d, p).fragments[0].stroke_width, 0.0);
    let (d, p) = page("ab", |s| s.webkit_text_stroke_width = -4.0);
    assert_eq!(line(&d, p).fragments[0].stroke_width, 0.0);
    let (d, p) = page("ab", |s| s.webkit_text_stroke_width = f32::INFINITY);
    assert_eq!(line(&d, p).fragments[0].stroke_width, 0.0);
}

#[test]
fn currentcolor_shadows_use_color_not_the_fill_color() {
    let shadow = lode_css::TextShadow {
        offset_x: 2.0,
        offset_y: 1.0,
        blur: 0.0,
        color: None,
    };
    let (d, p) = page("ab", |s| {
        s.color = Color::rgb(0, 0, 255);
        s.webkit_text_fill_color = Some(Color::rgb(255, 0, 0));
        s.text_shadow = vec![shadow];
    });
    let f = &line(&d, p).fragments[0];
    assert_eq!(f.color, Color::rgb(255, 0, 0));
    assert_eq!(f.shadows.len(), 1);
    assert_eq!(f.shadows[0].color, Some(Color::rgb(0, 0, 255)));
    // An explicit shadow colour is kept, and the style vector is cloned as is when the fill
    // colour is the text colour.
    let shadow = lode_css::TextShadow {
        color: Some(Color::rgb(0, 128, 0)),
        ..shadow
    };
    let (d, p) = page("ab", |s| {
        s.color = Color::rgb(0, 0, 255);
        s.text_shadow = vec![shadow];
    });
    let f = &line(&d, p).fragments[0];
    assert_eq!(f.shadows[0].color, Some(Color::rgb(0, 128, 0)));
}
