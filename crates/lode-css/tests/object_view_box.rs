//! `object-view-box: none | <basic-shape-rect>` (CSS Images 5 §5.1): parsing, the computed
//! value (not inherited), the CSS-wide keywords, invalid values and the view rectangle
//! resolved against a natural size.

use lode_css::*;
use lode_dom::{Attribute, Document, NodeId};

fn el(doc: &mut Document, parent: NodeId, name: &str, attrs: &[(&str, &str)]) -> NodeId {
    let a = attrs.iter().map(|(k, v)| Attribute::new(*k, *v)).collect();
    let n = doc.create_element(name, a);
    doc.append_child(parent, n).unwrap();
    n
}

/// Computes `css` (author) for `html > body > p.x` (with a `span` inside) and returns the
/// styles of the `p` and the `span` and the sheet's diagnostics.
fn compute(css: &str) -> (ComputedStyle, ComputedStyle, usize) {
    let mut d = Document::new();
    let root = d.root();
    let html = el(&mut d, root, "html", &[]);
    let body = el(&mut d, html, "body", &[]);
    let p = el(&mut d, body, "p", &[("class", "x")]);
    let span = el(&mut d, p, "span", &[]);
    let sheet = parse_stylesheet(css, Origin::Author);
    let st = compute_styles(&d, &[&sheet]);
    (
        st.get(p).unwrap().clone(),
        st.get(span).unwrap().clone(),
        sheet.diagnostics().len(),
    )
}

fn p_style(decl: &str) -> ComputedStyle {
    compute(&format!("p {{ {decl} }}")).0
}

fn px(v: f32) -> LengthPercentage {
    LengthPercentage::Px(v)
}

fn pct(v: f32) -> LengthPercentage {
    LengthPercentage::Percent(v)
}

/// Compares view rectangles within 1e-3 (percentages are f32 arithmetic).
fn close(got: (f32, f32, f32, f32), want: (f32, f32, f32, f32)) -> bool {
    [
        got.0 - want.0,
        got.1 - want.1,
        got.2 - want.2,
        got.3 - want.3,
    ]
    .iter()
    .all(|d| d.abs() <= 1e-3)
}

#[test]
fn none_is_the_initial_value() {
    let s = p_style("color: red");
    assert_eq!(s.object_view_box, None);
    assert_eq!(p_style("object-view-box: none").object_view_box, None);
    assert_eq!(p_style("object-view-box: NONE").object_view_box, None);
}

#[test]
fn inset_rect_and_xywh_parse_and_compute() {
    let s = p_style("object-view-box: inset(10%)");
    assert_eq!(
        s.object_view_box,
        Some(ObjectViewBox::Inset {
            top: pct(10.0),
            right: pct(10.0),
            bottom: pct(10.0),
            left: pct(10.0),
        })
    );
    let s = p_style("object-view-box: inset(10px 20% 30px 40%)");
    assert_eq!(
        s.object_view_box,
        Some(ObjectViewBox::Inset {
            top: px(10.0),
            right: pct(20.0),
            bottom: px(30.0),
            left: pct(40.0),
        })
    );
    // Three values expand like a margin: the left takes the right's value.
    let s = p_style("object-view-box: INSET(10px 20px 30px)");
    assert_eq!(
        s.object_view_box,
        Some(ObjectViewBox::Inset {
            top: px(10.0),
            right: px(20.0),
            bottom: px(30.0),
            left: px(20.0),
        })
    );
    // Negative offsets are valid.
    assert!(matches!(
        *p_style("object-view-box: inset(-5px)").object_view_box,
        Some(ObjectViewBox::Inset { .. })
    ));
    // The round radius is accepted and ignored.
    assert_eq!(
        p_style("object-view-box: inset(5px round 3px 4px / 5px)").object_view_box,
        p_style("object-view-box: inset(5px)").object_view_box
    );
    let s = p_style("object-view-box: rect(1px 10% 100px 50%)");
    assert_eq!(
        s.object_view_box,
        Some(ObjectViewBox::Rect {
            top: px(1.0),
            right: pct(10.0),
            bottom: px(100.0),
            left: pct(50.0),
        })
    );
    // `auto` computes to 0% for top and left and 100% for bottom and right.
    let s = p_style("object-view-box: rect(auto 5px auto 10%)");
    assert_eq!(
        s.object_view_box,
        Some(ObjectViewBox::Rect {
            top: pct(0.0),
            right: px(5.0),
            bottom: pct(100.0),
            left: pct(10.0),
        })
    );
    let s = p_style("object-view-box: RECT(AUTO AUTO AUTO AUTO)");
    assert_eq!(
        s.object_view_box,
        Some(ObjectViewBox::Rect {
            top: pct(0.0),
            right: pct(100.0),
            bottom: pct(100.0),
            left: pct(0.0),
        })
    );
    assert_eq!(
        p_style("object-view-box: rect(1px 2px 3px 4px round 2px)").object_view_box,
        p_style("object-view-box: rect(1px 2px 3px 4px)").object_view_box
    );
    let s = p_style("object-view-box: xywh(1px 10% 100px 50%)");
    assert_eq!(
        s.object_view_box,
        Some(ObjectViewBox::Xywh {
            x: px(1.0),
            y: pct(10.0),
            width: px(100.0),
            height: pct(50.0),
        })
    );
    // A calc() length stays a calc; the declaration is valid.
    let s = p_style("object-view-box: inset(calc(1px + 10%))");
    assert!(matches!(
        *s.object_view_box,
        Some(ObjectViewBox::Inset {
            top: LengthPercentage::Calc(_),
            ..
        })
    ));
}

#[test]
fn invalid_values_are_ignored_with_one_diagnostic() {
    let decls = [
        "object-view-box: circle(5px)",
        "object-view-box: ellipse(5px 6px)",
        "object-view-box: polygon(0 0, 10px 10px)",
        "object-view-box: path('M0 0 L10 10')",
        "object-view-box: inset(1px) border-box",
        "object-view-box: border-box",
        "object-view-box: inset(1px) inset(2px)",
        "object-view-box: inset()",
        "object-view-box: inset(1px 2px 3px 4px 5px)",
        "object-view-box: inset(1px, 2px)",
        "object-view-box: inset(red)",
        "object-view-box: inset(1px round -2px)",
        "object-view-box: rect()",
        "object-view-box: rect(1px 2px 3px)",
        "object-view-box: rect(1px 2px 3px 4px 5px)",
        "object-view-box: rect(1px, 2px, 3px, 4px)",
        "object-view-box: xywh()",
        "object-view-box: xywh(1px 2px 3px)",
        "object-view-box: xywh(0 0 -5px 5px)",
        "object-view-box: xywh(0 0 5px -5%)",
        "object-view-box: auto",
        "object-view-box: none none",
        "object-view-box: none inset(1px)",
    ];
    for decl in decls {
        let (p, _, diagnostics) = compute(&format!("p {{ object-view-box: inset(1px); {decl} }}"));
        assert_eq!(
            p.object_view_box,
            Some(ObjectViewBox::Inset {
                top: px(1.0),
                right: px(1.0),
                bottom: px(1.0),
                left: px(1.0),
            }),
            "{decl} is invalid"
        );
        assert_eq!(diagnostics, 1, "{decl} reports one diagnostic");
    }
    // A valid declaration after an invalid one still applies.
    let (p, _, _) = compute("p { object-view-box: circle(5px); object-view-box: inset(2px) }");
    assert!(matches!(
        *p.object_view_box,
        Some(ObjectViewBox::Inset { ref top, .. }) if *top == px(2.0)
    ));
}

#[test]
fn not_inherited_and_css_wide_keywords() {
    // The span inside the p does not inherit the view box.
    let (p, span, _) = compute("p { object-view-box: inset(10px) }");
    assert!(p.object_view_box.is_some());
    assert_eq!(span.object_view_box, None);
    // inherit takes the parent's; initial, unset and revert reset it to none.
    let css = "p { object-view-box: inset(10px) } span { object-view-box: inherit }";
    let (_, span, _) = compute(css);
    assert_eq!(
        span.object_view_box,
        p_style("object-view-box: inset(10px)").object_view_box
    );
    for kw in ["initial", "unset", "revert"] {
        let (_, span, _) = compute(&format!(
            "p {{ object-view-box: inset(10px) }} span {{ object-view-box: {kw} }}"
        ));
        assert_eq!(span.object_view_box, None, "{kw}");
    }
}

#[test]
fn view_rect_of_inset() {
    // Percentages are of the natural width or height; lengths are natural px.
    let vb = ObjectViewBox::Inset {
        top: pct(10.0),
        right: px(20.0),
        bottom: pct(30.0),
        left: px(40.0),
    };
    let got = vb.view_rect((100.0, 50.0));
    assert!(close(got, (40.0, 5.0, 40.0, 30.0)), "{got:?}");
    // Negative offsets grow the view box outside the natural box.
    let vb = ObjectViewBox::Inset {
        top: px(0.0),
        right: px(0.0),
        bottom: px(0.0),
        left: px(-10.0),
    };
    let got = vb.view_rect((100.0, 50.0));
    assert!(close(got, (-10.0, 0.0, 110.0, 50.0)), "{got:?}");
    // Offsets that overlap give an empty (zero-width) box at the left offset.
    let vb = ObjectViewBox::Inset {
        top: px(0.0),
        right: pct(60.0),
        bottom: px(0.0),
        left: pct(60.0),
    };
    let got = vb.view_rect((100.0, 50.0));
    assert!(close(got, (60.0, 0.0, 0.0, 50.0)), "{got:?}");
    // A zero natural size leaves an empty box.
    assert_eq!(vb.view_rect((0.0, 0.0)), (0.0, 0.0, 0.0, 0.0));
}

#[test]
fn view_rect_of_rect_and_xywh() {
    // rect(): top and bottom are distances from the top edge, right and left from the left.
    let vb = ObjectViewBox::Rect {
        top: pct(10.0),
        right: pct(75.0),
        bottom: pct(90.0),
        left: pct(25.0),
    };
    let got = vb.view_rect((200.0, 100.0));
    assert!(close(got, (50.0, 10.0, 100.0, 80.0)), "{got:?}");
    // `auto auto auto auto` (0% 100% 100% 0%) is the whole natural box.
    let vb = ObjectViewBox::Rect {
        top: pct(0.0),
        right: pct(100.0),
        bottom: pct(100.0),
        left: pct(0.0),
    };
    assert_eq!(vb.view_rect((40.0, 20.0)), (0.0, 0.0, 40.0, 20.0));
    // The right and bottom edges are clamped past the left and top edges.
    let vb = ObjectViewBox::Rect {
        top: px(50.0),
        right: px(10.0),
        bottom: px(20.0),
        left: px(60.0),
    };
    assert_eq!(vb.view_rect((100.0, 100.0)), (60.0, 50.0, 0.0, 0.0));
    let vb = ObjectViewBox::Xywh {
        x: pct(10.0),
        y: pct(20.0),
        width: pct(50.0),
        height: pct(40.0),
    };
    let got = vb.view_rect((200.0, 100.0));
    assert!(close(got, (20.0, 20.0, 100.0, 40.0)), "{got:?}");
    // A calc() width that resolves below zero counts as zero.
    let Some(ObjectViewBox::Xywh { width, .. }) =
        (*p_style("object-view-box: xywh(0 0 calc(50% - 100px) 10px)").object_view_box).clone()
    else {
        panic!("calc xywh");
    };
    let vb = ObjectViewBox::Xywh {
        x: px(0.0),
        y: px(0.0),
        width,
        height: px(10.0),
    };
    let (x, y, w, h) = vb.view_rect((100.0, 100.0));
    assert!(
        close((x, y, w, h), (0.0, 0.0, 0.0, 10.0)),
        "{:?}",
        (x, y, w, h)
    );
}

#[test]
fn view_rect_stays_finite_and_bounded() {
    let huge = ObjectViewBox::Inset {
        top: px(f32::INFINITY),
        right: px(3.0e38),
        bottom: px(f32::NAN),
        left: pct(-1.0e30),
    };
    let (x, y, w, h) = huge.view_rect((100.0, 50.0));
    for v in [x, y, w, h] {
        assert!(v.is_finite(), "{v}");
        assert!(v.abs() <= MAX_VIEW_BOX_COORD, "{v}");
    }
    assert!(w >= 0.0 && h >= 0.0);
    // A non-finite natural size counts as zero.
    let vb = ObjectViewBox::Xywh {
        x: px(1.0),
        y: px(2.0),
        width: px(3.0),
        height: px(4.0),
    };
    let (x, y, w, h) = vb.view_rect((f32::NAN, f32::INFINITY));
    assert_eq!((x, y, w, h), (1.0, 2.0, 3.0, 4.0));
    // A huge natural size is clamped too.
    let vb = ObjectViewBox::Inset {
        top: pct(0.0),
        right: pct(0.0),
        bottom: pct(0.0),
        left: pct(0.0),
    };
    let (_, _, w, h) = vb.view_rect((f32::MAX, f32::MAX));
    assert!(w.is_finite() && h.is_finite() && w <= MAX_VIEW_BOX_COORD && h <= MAX_VIEW_BOX_COORD);
}
