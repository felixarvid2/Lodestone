//! `zoom` in layout (CSS Viewport 1 §4): used values of lengths are multiplied by the
//! effective zoom, percentages and `auto` are not, and nested zoom multiplies down the tree.

use std::sync::Arc;

use lode_css::{LengthPercentage as LP, LengthPercentageAuto as LPA, LineHeight, Zoom};
use lode_image::DecodedImage;

use super::*;
use crate::ImageMap;

fn edges(v: f32) -> crate::EdgeSizes {
    crate::EdgeSizes {
        top: v,
        right: v,
        bottom: v,
        left: v,
    }
}

fn zoomed(z: f32, effective: f32) -> ComputedStyle {
    ComputedStyle {
        zoom: Zoom::Factor(z),
        effective_zoom: effective,
        ..block()
    }
}

#[test]
fn a_zoomed_box_scales_lengths_padding_border_and_margin() {
    let mut d = Doc::new();
    let (_, body) = d.html_body();
    let style = ComputedStyle {
        width: LPA::Px(100.0),
        height: LPA::Px(50.0),
        padding: Edges::all(LP::Px(5.0)),
        border_width: Edges::all(2.0),
        margin: Edges::all(LPA::Px(3.0)),
        font_size: 10.0,
        ..zoomed(2.0, 2.0)
    };
    let div = d.el(body, "div", style);
    let next = d.el(body, "div", sized(10.0));
    let t = d.layout();
    let b = get(&t, div);
    assert_eq!(
        (b.dimensions.content.width, b.dimensions.content.height),
        (200.0, 100.0)
    );
    assert_eq!(
        (b.dimensions.content.x, b.dimensions.content.y),
        (20.0, 20.0)
    );
    assert_eq!(b.dimensions.padding, edges(10.0));
    assert_eq!(b.dimensions.border, edges(4.0));
    assert_eq!(
        (
            b.dimensions.margin.top,
            b.dimensions.margin.bottom,
            b.dimensions.margin.left
        ),
        (6.0, 6.0, 6.0)
    );
    assert_eq!(b.dimensions.border_box().width, 228.0);
    assert_eq!(b.dimensions.border_box().height, 128.0);
    assert_eq!(b.dimensions.margin_box().height, 140.0);
    assert_eq!(get(&t, next).dimensions.content.y, 140.0);
    assert_eq!(b.style.font_size, 20.0);
}

#[test]
fn nested_zoom_multiplies_the_effective_zoom() {
    let mut d = Doc::new();
    let (_, body) = d.html_body();
    let outer = d.el(
        body,
        "div",
        ComputedStyle {
            width: LPA::Px(100.0),
            height: LPA::Px(100.0),
            padding: Edges::all(LP::Px(5.0)),
            ..zoomed(2.0, 2.0)
        },
    );
    let middle = d.el(
        outer,
        "div",
        ComputedStyle {
            width: LPA::Px(50.0),
            height: LPA::Px(20.0),
            ..zoomed(2.0, 4.0)
        },
    );
    let inner = d.el(
        middle,
        "div",
        ComputedStyle {
            width: LPA::Px(10.0),
            height: LPA::Px(10.0),
            padding: Edges::all(LP::Px(2.0)),
            font_size: 5.0,
            ..zoomed(2.0, 8.0)
        },
    );
    let t = d.layout();
    let o = get(&t, outer).dimensions;
    assert_eq!((o.content.width, o.border_box().width), (200.0, 220.0));
    let m = get(&t, middle).dimensions;
    assert_eq!((m.content.width, m.content.height), (200.0, 80.0));
    assert_eq!((m.content.x, m.content.y), (10.0, 10.0));
    let i = get(&t, inner).dimensions;
    // Inner effective zoom is 8: width 10 -> 80, padding 2 -> 16 each.
    assert_eq!((i.content.width, i.content.height), (80.0, 80.0));
    assert_eq!(i.padding, edges(16.0));
    assert_eq!(i.border_box().width, 112.0);
    assert_eq!((i.content.x, i.content.y), (26.0, 26.0));
    assert_eq!(get(&t, inner).style.font_size, 40.0);
}

#[test]
fn percentages_and_auto_are_not_scaled() {
    let mut d = Doc::new();
    let (_, body) = d.html_body();
    let outer = d.el(
        body,
        "div",
        ComputedStyle {
            width: LPA::Px(200.0),
            height: LPA::Px(100.0),
            ..block()
        },
    );
    let child = d.el(
        outer,
        "div",
        ComputedStyle {
            width: LPA::Percent(50.0),
            height: LPA::Px(10.0),
            ..zoomed(2.0, 2.0)
        },
    );
    let auto = d.el(
        outer,
        "div",
        ComputedStyle {
            margin: Edges::all(LPA::Auto),
            ..zoomed(2.0, 2.0)
        },
    );
    let t = d.layout();
    let c = get(&t, child).dimensions;
    // 50% of 200 is 100 (not scaled); height 10px is scaled to 20.
    assert_eq!((c.content.width, c.content.height), (100.0, 20.0));
    assert_eq!(c.content.x, 0.0);
    // `auto` width stays the containing block width.
    assert_eq!(get(&t, auto).dimensions.content.width, 200.0);
}

#[test]
fn reset_uses_unscaled_lengths() {
    let mut d = Doc::new();
    let (_, body) = d.html_body();
    let parent = d.el(
        body,
        "div",
        ComputedStyle {
            width: LPA::Px(100.0),
            height: LPA::Px(100.0),
            ..zoomed(2.0, 2.0)
        },
    );
    let child = d.el(
        parent,
        "div",
        ComputedStyle {
            width: LPA::Px(50.0),
            height: LPA::Px(20.0),
            padding: Edges::all(LP::Px(5.0)),
            zoom: Zoom::Reset,
            effective_zoom: 1.0,
            ..block()
        },
    );
    let t = d.layout();
    let c = get(&t, child).dimensions;
    assert_eq!((c.content.width, c.content.height), (50.0, 20.0));
    assert_eq!(c.padding, edges(5.0));
    assert_eq!(c.border_box().width, 60.0);
}

#[test]
fn text_is_shaped_at_the_zoomed_font_size_and_line_height() {
    let mut d = Doc::new();
    let (_, body) = d.html_body();
    let div = d.el(
        body,
        "div",
        ComputedStyle {
            width: LPA::Px(100.0),
            font_size: 10.0,
            line_height: LineHeight::Px(12.0),
            ..zoomed(2.0, 2.0)
        },
    );
    d.text(div, "abc");
    let t = d.layout();
    let b = get(&t, div);
    let line = &b.lines[0];
    assert_eq!(line.fragments.len(), 1);
    let f = &line.fragments[0];
    assert_eq!(f.font_size, 20.0);
    assert_eq!(f.width, 30.0, "3 chars * 0.5 * 20px");
    assert_eq!(line.rect.height, 24.0);
    assert_eq!(line.rect.width, 200.0);
}

#[test]
fn replaced_natural_size_is_scaled_by_zoom() {
    let mut d = Doc::new();
    let (_, body) = d.html_body();
    let img = d.el(body, "img", ComputedStyle { ..zoomed(2.0, 2.0) });
    let image: Arc<DecodedImage> =
        Arc::new(DecodedImage::from_premultiplied(3, 2, vec![255; 3 * 2 * 4]).expect("image"));
    let mut images = ImageMap::new();
    images.insert(img, image.into());
    let t = layout_images(&d.doc, &d.styles, &FakeText, VIEWPORT, None, &images);
    let b = get(&t, img);
    assert_eq!(
        (b.dimensions.content.width, b.dimensions.content.height),
        (6.0, 4.0)
    );
}
