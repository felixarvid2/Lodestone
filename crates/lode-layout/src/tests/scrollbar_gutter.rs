//! `scrollbar-gutter: auto | stable | stable both-edges`: a scroll container (and the root's
//! viewport) reserves the gutter of a scrollbar whether or not it overflows, so the content
//! width does not move when a bar appears.

use lode_css::{
    ComputedStyle, LengthPercentageAuto as LPA, Overflow, Position, ScrollbarGutter, ScrollbarWidth,
};

use super::*;

fn stable(both_edges: bool) -> ScrollbarGutter {
    ScrollbarGutter::Stable { both_edges }
}

fn scroller(overflow: Overflow, gutter: ScrollbarGutter) -> ComputedStyle {
    ComputedStyle {
        width: LPA::Px(100.0),
        height: LPA::Px(100.0),
        overflow_x: overflow,
        overflow_y: overflow,
        scrollbar_gutter: gutter,
        ..block()
    }
}

fn child(height: f32) -> ComputedStyle {
    ComputedStyle {
        height: LPA::Px(height),
        ..block()
    }
}

#[test]
fn stable_reserves_the_content_width_with_and_without_overflow() {
    for tall in [false, true] {
        let mut d = Doc::new();
        let (_, body) = d.html_body();
        let outer = d.el(body, "div", scroller(Overflow::Auto, stable(false)));
        let inner = d.el(outer, "div", child(if tall { 300.0 } else { 10.0 }));
        let t = d.layout();
        let b = get(&t, outer).dimensions;
        assert_eq!((b.content.x, b.content.width), (0.0, 92.0), "{tall}");
        assert_eq!(b.border_box().width, 100.0, "{tall}");
        assert_eq!(b.padding.right, 8.0, "{tall}");
        assert_eq!(get(&t, inner).dimensions.content.width, 92.0, "{tall}");
        assert_eq!(get(&t, inner).dimensions.content.x, 0.0, "{tall}");
    }
    // `auto` reserves no gutter, and overlay bars take no layout space.
    for tall in [false, true] {
        let mut d = Doc::new();
        let (_, body) = d.html_body();
        let outer = d.el(body, "div", scroller(Overflow::Auto, ScrollbarGutter::Auto));
        let inner = d.el(outer, "div", child(if tall { 300.0 } else { 10.0 }));
        let t = d.layout();
        let b = get(&t, outer).dimensions;
        assert_eq!((b.content.x, b.content.width), (0.0, 100.0), "{tall}");
        assert_eq!(get(&t, inner).dimensions.content.width, 100.0, "{tall}");
    }
}

#[test]
fn overflow_hidden_reserves_the_gutter_only_for_stable() {
    for (overflow, gutter, want) in [
        (Overflow::Hidden, stable(false), 92.0),
        (Overflow::Scroll, stable(false), 92.0),
        (Overflow::Auto, stable(false), 92.0),
        (Overflow::Hidden, ScrollbarGutter::Auto, 100.0),
        (Overflow::Scroll, ScrollbarGutter::Auto, 100.0),
        // `visible` and `clip` are not scroll containers.
        (Overflow::Visible, stable(false), 100.0),
        (Overflow::Clip, stable(false), 100.0),
    ] {
        let mut d = Doc::new();
        let (_, body) = d.html_body();
        let outer = d.el(body, "div", scroller(overflow, gutter));
        let inner = d.el(outer, "div", child(10.0));
        let t = d.layout();
        let b = get(&t, outer).dimensions;
        assert_eq!(b.content.width, want, "{overflow:?} {gutter:?}");
        assert_eq!(get(&t, inner).dimensions.content.width, want);
        assert_eq!(b.border_box().width, 100.0);
    }
}

#[test]
fn both_edges_and_scrollbar_width_set_the_gutter() {
    // Width 100 content-box with padding 10 and border 5 on each side: the border box stays
    // 130 wide and the padding box 120 wide; the gutter eats into the content width.
    let case = |gutter: ScrollbarGutter, width: ScrollbarWidth| {
        let mut d = Doc::new();
        let (_, body) = d.html_body();
        let outer = d.el(
            body,
            "div",
            ComputedStyle {
                padding: lode_css::Edges::all(lode_css::LengthPercentage::Px(10.0)),
                border_width: lode_css::Edges::all(5.0),
                scrollbar_width: width,
                ..scroller(Overflow::Auto, gutter)
            },
        );
        let inner = d.el(outer, "div", child(10.0));
        let t = d.layout();
        let b = get(&t, outer).dimensions;
        (b, get(&t, inner).dimensions)
    };
    let (b, inner) = case(stable(true), ScrollbarWidth::Auto);
    assert_eq!((b.border_box().x, b.border_box().width), (0.0, 130.0));
    assert_eq!((b.padding_box().x, b.padding_box().width), (5.0, 120.0));
    assert_eq!((b.content.x, b.content.width), (23.0, 84.0));
    assert_eq!((b.padding.left, b.padding.right), (18.0, 18.0));
    assert_eq!((inner.content.x, inner.content.width), (23.0, 84.0));

    let (b, inner) = case(stable(false), ScrollbarWidth::Thin);
    assert_eq!((b.content.x, b.content.width), (15.0, 96.0));
    assert_eq!(
        (b.border_box().width, b.padding_box().width),
        (130.0, 120.0)
    );
    assert_eq!((b.padding.left, b.padding.right), (10.0, 14.0));
    assert_eq!((inner.content.x, inner.content.width), (15.0, 96.0));

    let (b, inner) = case(stable(true), ScrollbarWidth::None);
    assert_eq!((b.content.x, b.content.width), (15.0, 100.0));
    assert_eq!(
        (b.border_box().width, b.padding_box().width),
        (130.0, 120.0)
    );
    assert_eq!((b.padding.left, b.padding.right), (10.0, 10.0));
    assert_eq!((inner.content.x, inner.content.width), (15.0, 100.0));
}

#[test]
fn root_scrollbar_gutter_reserves_in_the_viewport() {
    let layout = |gutter: ScrollbarGutter, width: ScrollbarWidth, overflow: Overflow| {
        let mut d = Doc::new();
        let (html, body) = d.html_body();
        d.styles.set(
            html,
            ComputedStyle {
                height: LPA::Auto,
                overflow_x: overflow,
                overflow_y: overflow,
                scrollbar_gutter: gutter,
                scrollbar_width: width,
                ..block()
            },
        );
        let fixed = d.el(
            body,
            "div",
            ComputedStyle {
                position: Position::Fixed,
                inset: lode_css::Edges {
                    left: LPA::Px(0.0),
                    right: LPA::Px(0.0),
                    top: LPA::Auto,
                    bottom: LPA::Auto,
                },
                height: LPA::Px(10.0),
                ..block()
            },
        );
        let t = d.layout();
        let h = get(&t, html).dimensions;
        let b = get(&t, body).dimensions;
        let f = get(&t, fixed).dimensions;
        (t, h, b, f)
    };
    let (t, h, b, f) = layout(stable(false), ScrollbarWidth::Auto, Overflow::Visible);
    assert_eq!((h.content.x, h.content.width), (0.0, 792.0));
    assert_eq!((b.content.x, b.content.width), (0.0, 792.0));
    assert_eq!((f.content.x, f.content.width), (0.0, 792.0));
    assert_eq!(t.viewport.width, 800.0);
    assert_eq!(t.document_width, 800.0);

    let (t, h, b, f) = layout(stable(true), ScrollbarWidth::Auto, Overflow::Visible);
    assert_eq!((h.content.x, h.content.width), (8.0, 784.0));
    assert_eq!((b.content.x, b.content.width), (8.0, 784.0));
    assert_eq!((f.content.x, f.content.width), (8.0, 784.0));
    assert_eq!(t.viewport.width, 800.0);

    let (_, h, b, _) = layout(stable(false), ScrollbarWidth::Auto, Overflow::Hidden);
    assert_eq!((h.content.x, h.content.width), (0.0, 792.0));
    assert_eq!((b.content.x, b.content.width), (0.0, 792.0));
    let (_, h, b, _) = layout(
        ScrollbarGutter::Auto,
        ScrollbarWidth::Auto,
        Overflow::Hidden,
    );
    assert_eq!((h.content.x, h.content.width), (0.0, 800.0));
    assert_eq!((b.content.x, b.content.width), (0.0, 800.0));

    let (_, h, _, _) = layout(stable(true), ScrollbarWidth::Thin, Overflow::Visible);
    assert_eq!((h.content.x, h.content.width), (4.0, 792.0));
    let (_, h, _, _) = layout(stable(false), ScrollbarWidth::None, Overflow::Visible);
    assert_eq!((h.content.x, h.content.width), (0.0, 800.0));
}

#[test]
fn the_scrollport_and_range_exclude_the_gutter() {
    let run = |gutter: ScrollbarGutter| {
        let mut d = Doc::new();
        let (_, body) = d.html_body();
        let outer = d.el(body, "div", scroller(Overflow::Auto, gutter));
        d.el(
            outer,
            "div",
            ComputedStyle {
                width: LPA::Px(200.0),
                height: LPA::Px(10.0),
                ..block()
            },
        );
        let t = crate::layout_with(&d.doc, &d.styles, &FakeText, VIEWPORT, None);
        let containers = crate::scroll_containers(&t);
        let c = containers
            .iter()
            .find(|c| c.node == outer)
            .expect("the scroll container");
        *c
    };
    let c = run(stable(false));
    assert_eq!((c.port.x, c.port.width), (0.0, 92.0));
    assert_eq!((c.area.x, c.area.width), (0.0, 200.0));
    assert_eq!(c.max_x(), 108.0);
    assert_eq!(c.max_y(), 0.0);

    let c = run(stable(true));
    assert_eq!((c.port.x, c.port.width), (8.0, 84.0));
    assert_eq!((c.area.x, c.area.width), (8.0, 200.0));
    assert_eq!(c.max_x(), 116.0);
}
