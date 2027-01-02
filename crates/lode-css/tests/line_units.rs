//! The `lh` and `rlh` line-height units (CSS Values 4 §6.1.2): parsing, computed values on and
//! below the root, `normal` from the first available font, `zoom` applied once and restyling
//! when the root's line height changes.

use lode_css::*;
use lode_dom::{Attribute, Document, NodeId};

const VP: Viewport = Viewport {
    width: 800.0,
    height: 600.0,
    device_pixel_ratio: 1.0,
};

fn el(doc: &mut Document, parent: NodeId, name: &str, attrs: &[(&str, &str)]) -> NodeId {
    let a = attrs.iter().map(|(k, v)| Attribute::new(*k, *v)).collect();
    let n = doc.create_element(name, a);
    doc.append_child(parent, n).unwrap();
    n
}

struct Page {
    doc: Document,
    html: NodeId,
    div: NodeId,
}

fn page(html_style: &str, div_style: &str) -> Page {
    let mut doc = Document::new();
    let root = doc.root();
    let html = el(&mut doc, root, "html", &[("style", html_style)]);
    let body = el(&mut doc, html, "body", &[]);
    let div = el(&mut doc, body, "div", &[("style", div_style)]);
    Page { doc, html, div }
}

fn px(v: &LengthPercentageAuto) -> f32 {
    match v {
        LengthPercentageAuto::Px(p) => *p,
        other => panic!("not a px length: {other:?}"),
    }
}

fn line_height(s: &ComputedStyle) -> f32 {
    match s.line_height {
        LineHeight::Px(v) => v,
        LineHeight::Normal => panic!("normal line height where a px one was expected"),
    }
}

/// Reports the normal line height it would measure, so tests can tell which font it used.
struct Metrics;

impl FontMetricsSource for Metrics {
    fn normal_line_height(&self, style: &ComputedStyle) -> f32 {
        style.font_size
            * match style.font_family {
                GenericFamily::Monospace => 2.0,
                _ => 1.5,
            }
    }
    fn unit_ratios(&self, _style: &ComputedStyle) -> Option<FontUnitRatios> {
        None
    }
}

#[test]
fn rlh_is_a_factor_of_the_root_line_height() {
    let p = page("line-height:30px", "width:2rlh;height:1rlh");
    let s = compute_styles(&p.doc, &[]);
    let d = s.get(p.div).unwrap();
    assert_eq!(px(&d.width), 60.0);
    assert_eq!(px(&d.height), 30.0);
    // The root's own non-font-affecting properties use its own line height.
    let p2 = page("line-height:30px;width:1rlh", "");
    let s = compute_styles(&p2.doc, &[]);
    assert_eq!(px(&s.get(p2.html).unwrap().width), 30.0);
}

#[test]
fn rlh_follows_the_root_not_the_element_or_ancestor() {
    let mut doc = Document::new();
    let root = doc.root();
    let html = el(&mut doc, root, "html", &[]);
    let body = el(&mut doc, html, "body", &[("style", "line-height:15px")]);
    let div = el(
        &mut doc,
        body,
        "div",
        &[("style", "line-height:40px;width:1rlh;font-size:1rlh")],
    );
    let sheet = parse_stylesheet("html{line-height:30px}", Origin::Author);
    let s = compute_styles(&doc, &[&sheet]);
    let d = s.get(div).unwrap();
    assert_eq!(px(&d.width), 30.0);
    assert_eq!(d.font_size, 30.0);
    assert_eq!(line_height(d), 40.0);
}

#[test]
fn rlh_in_calc_and_lh_stay_separate() {
    let p = page(
        "line-height:20px;font-size:10px",
        "width:calc(1rlh + 1rem);height:2lh",
    );
    let s = compute_styles(&p.doc, &[]);
    let d = s.get(p.div).unwrap();
    // rlh is the root's 20px, rem the root font size 10px; lh is the element's inherited 20px.
    assert_eq!(px(&d.width), 30.0);
    assert_eq!(px(&d.height), 40.0);
}

#[test]
fn rlh_on_the_root_uses_the_initial_line_height_and_font() {
    let initial = NoFontMetrics.normal_line_height(&ComputedStyle::default());
    let p = page("font-size:142px;line-height:2rlh", "");
    let s = compute_styles(&p.doc, &[]);
    assert_eq!(line_height(s.get(p.html).unwrap()), 2.0 * initial);
    let p = page("font-size:2rlh;line-height:142px", "");
    let s = compute_styles(&p.doc, &[]);
    assert_eq!(s.get(p.html).unwrap().font_size, 2.0 * initial);
    // `lh` and `rlh` agree on the root's own font-affecting properties.
    let p = page("font-size:142px;line-height:2lh", "");
    let s = compute_styles(&p.doc, &[]);
    assert_eq!(line_height(s.get(p.html).unwrap()), 2.0 * initial);
}

#[test]
fn normal_uses_the_root_primary_font_and_font_size() {
    let mut doc = Document::new();
    let root = doc.root();
    let html = el(
        &mut doc,
        root,
        "html",
        &[(
            "style",
            "font-family:monospace;font-size:10px;line-height:normal",
        )],
    );
    let body = el(&mut doc, html, "body", &[]);
    let div = el(
        &mut doc,
        body,
        "div",
        &[(
            "style",
            "font-family:serif;font-size:50px;width:1rlh;height:1lh",
        )],
    );
    let s = compute_styles_with_fonts(&doc, &[], VP, &ContainerSizes::new(), &Metrics);
    let d = s.get(div).unwrap();
    // Root, monospace at 10px: normal is 10 * 2 = 20px, not the div's serif 50px * 1.5.
    assert_eq!(px(&d.width), 20.0);
    // `lh` on the div is its own normal line height (serif at 50px: 75px), not the root's.
    assert_eq!(px(&d.height), 75.0);
    let r = s.get(html).unwrap();
    assert_eq!(r.line_height, LineHeight::Normal);
}

#[test]
fn zoom_scales_lh_and_rlh_once() {
    let mut doc = Document::new();
    let root = doc.root();
    let html = el(
        &mut doc,
        root,
        "html",
        &[("style", "font-size:20px;line-height:1.5;zoom:2")],
    );
    let body = el(&mut doc, html, "body", &[]);
    let outside = el(&mut doc, body, "div", &[("style", "height:1rlh")]);
    let zoomed = el(
        &mut doc,
        body,
        "div",
        &[("style", "zoom:2;font-size:20px;line-height:1.5")],
    );
    let inside = el(&mut doc, zoomed, "div", &[("style", "height:1rlh")]);
    let s = compute_styles(&doc, &[]);
    // Computed values stay unscaled: the root line height is 20 * 1.5 = 30px.
    let h = s.get(html).unwrap();
    assert_eq!(line_height(h), 30.0);
    assert_eq!(h.effective_zoom, 2.0);
    let o = s.get(outside).unwrap();
    assert_eq!(px(&o.height), 30.0);
    assert_eq!(px(&o.scaled_for_zoom(o.effective_zoom).height), 60.0);
    let i = s.get(inside).unwrap();
    assert_eq!(px(&i.height), 30.0);
    assert_eq!(i.effective_zoom, 4.0);
    assert_eq!(px(&i.scaled_for_zoom(i.effective_zoom).height), 120.0);
}

#[test]
fn changing_the_root_line_height_restyles_dependents() {
    let mut doc = Document::new();
    let root = doc.root();
    let html = el(&mut doc, root, "html", &[("style", "line-height:20px")]);
    let body = el(&mut doc, html, "body", &[]);
    let outer = el(&mut doc, body, "div", &[("style", "width:1rlh")]);
    let middle = el(&mut doc, outer, "div", &[("style", "line-height:15px")]);
    let inner = el(&mut doc, middle, "div", &[("style", "width:1rlh")]);
    let sheet = parse_stylesheet("div{height:10px}", Origin::Author);
    doc.enable_mutation_log();
    let sheets: Vec<&Stylesheet> = vec![&sheet];
    let mut styled = compute_styles_with_containers(&doc, &sheets, VP, &ContainerSizes::new());
    assert_eq!(px(&styled.get(outer).unwrap().width), 20.0);
    assert_eq!(px(&styled.get(inner).unwrap().width), 20.0);
    doc.take_mutations();

    doc.set_attribute(html, "style", "line-height:40px");
    let batch = doc.take_mutations();
    let roots = roots_from_mutations(&doc, &batch).unwrap();
    // A changed root line height falls back to a full restyle; the signal is `None`, and a
    // caller recomputes the styles.
    if restyle(&doc, &sheets, VP, &mut styled, &roots).is_none() {
        styled = compute_styles_with_containers(&doc, &sheets, VP, &ContainerSizes::new());
    }
    assert_eq!(px(&styled.get(outer).unwrap().width), 40.0);
    assert_eq!(px(&styled.get(inner).unwrap().width), 40.0);
    assert_eq!(line_height(styled.get(middle).unwrap()), 15.0);
}

#[test]
fn non_root_changes_keep_incremental_restyles_right() {
    let mut doc = Document::new();
    let root = doc.root();
    let html = el(&mut doc, root, "html", &[("style", "line-height:25px")]);
    let body = el(&mut doc, html, "body", &[]);
    let a = el(
        &mut doc,
        body,
        "div",
        &[("class", "on"), ("style", "width:1rlh")],
    );
    let sheet = parse_stylesheet("div.on{height:12px}", Origin::Author);
    doc.enable_mutation_log();
    let sheets: Vec<&Stylesheet> = vec![&sheet];
    let mut styled = compute_styles_with_containers(&doc, &sheets, VP, &ContainerSizes::new());
    assert_eq!(px(&styled.get(a).unwrap().width), 25.0);
    doc.take_mutations();

    doc.set_attribute(a, "class", "off");
    let batch = doc.take_mutations();
    let roots = roots_from_mutations(&doc, &batch).unwrap();
    restyle(&doc, &sheets, VP, &mut styled, &roots).expect("incremental restyle");
    assert_eq!(px(&styled.get(a).unwrap().width), 25.0);
    assert_eq!(styled.get(a).unwrap().height, LengthPercentageAuto::Auto);
}

#[test]
fn extreme_and_malformed_rlh_are_bounded() {
    let p = page(
        "line-height:1e30px;font-size:10px",
        "width:1rlh;height:calc(2rlh + 1em)",
    );
    let s = compute_styles(&p.doc, &[]);
    let d = s.get(p.div).unwrap();
    let w = px(&d.width);
    assert!(w.is_finite() && w > 0.0, "{w}");
    let h = px(&d.height);
    assert!(h.is_finite() && h > 0.0, "{h}");

    let p = page("line-height:0px", "width:1rlh");
    let s = compute_styles(&p.doc, &[]);
    assert_eq!(px(&s.get(p.div).unwrap().width), 0.0);
    // A negative line-height is invalid and drops back to normal (not a huge negative width).
    let p = page("line-height:-5px", "width:1rlh");
    let s = compute_styles(&p.doc, &[]);
    let initial = NoFontMetrics.normal_line_height(&ComputedStyle::default());
    assert_eq!(px(&s.get(p.div).unwrap().width), initial);

    let p = page("line-height:20px", "");
    for bad in [
        "1rlx",
        "rlh",
        "1 rlh",
        "calc(1rlx + 1px)",
        "calc(1rlh * 1rlh)",
    ] {
        let sheet = parse_stylesheet(&format!("div{{width:{bad}}}"), Origin::Author);
        let s = compute_styles(&p.doc, &[&sheet]);
        assert!(
            s.get(p.div).unwrap().width == LengthPercentageAuto::Auto,
            "{bad}: {:?}",
            s.get(p.div).unwrap().width
        );
    }
}

#[test]
fn rlh_is_accepted_in_supports_and_attr_units() {
    assert!(css_supports("width", Some("1rlh")));
    assert!(css_supports("width", Some("calc(1rlh + 1px)")));
    assert!(css_supports("line-height", Some("2rlh")));
    assert!(!css_supports("width", Some("1rlx")));
    let mut doc = Document::new();
    let root = doc.root();
    let html = el(&mut doc, root, "html", &[("style", "line-height:20px")]);
    let body = el(&mut doc, html, "body", &[]);
    let div = el(&mut doc, body, "div", &[("data-w", "12")]);
    let sheet = parse_stylesheet("div{width:attr(data-w rlh)}", Origin::Author);
    let styles = compute_styles(&doc, &[&sheet]);
    assert_eq!(px(&styles.get(div).unwrap().width), 240.0);
}
