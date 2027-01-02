//! Tests for `DisplayItem::Image`: drawing, scaling, clips, opacity layers, rounding and hostile
//! input; and the display list built for a replaced box.

use std::sync::Arc;

use super::*;
use lode_css::ComputedStyle;
use lode_image::DecodedImage;
use lode_layout::{BoxKind, Dimensions, LayoutBox, LayoutTree, ReplacedContent, Size};
use lode_text::FontContext;

const WHITE: [u8; 4] = [255, 255, 255, 255];
const RED: [u8; 4] = [255, 0, 0, 255];
const BLUE: [u8; 4] = [0, 0, 255, 255];

fn r(x: f32, y: f32, w: f32, h: f32) -> Rect {
    Rect {
        x,
        y,
        width: w,
        height: h,
    }
}

/// `w` x `h` pixels, the left half `left`, the right half `right` (premultiplied, opaque).
fn halves(w: u32, h: u32, left: [u8; 4], right: [u8; 4]) -> Arc<DecodedImage> {
    let mut data = Vec::new();
    for _y in 0..h {
        for x in 0..w {
            data.extend_from_slice(if x < w / 2 { &left } else { &right });
        }
    }
    Arc::new(DecodedImage::from_premultiplied(w, h, data).unwrap())
}

fn item(rect: Rect, image: Arc<DecodedImage>, radii: CornerRadii) -> DisplayItem {
    DisplayItem::Image {
        rect,
        dest: rect,
        rendering: lode_css::ImageRendering::Auto,
        image,
        radii,
    }
}

fn paint(items: Vec<DisplayItem>, w: u32, h: u32) -> Image {
    let list = DisplayList {
        background: Color::WHITE,
        items,
    };
    rasterize(&list, &FontContext::with_bundled_fonts(), w, h, 1.0)
}

#[test]
fn unscaled_image_is_exact() {
    let img = paint(
        vec![item(
            r(2.0, 3.0, 4.0, 2.0),
            halves(4, 2, RED, BLUE),
            CornerRadii::ZERO,
        )],
        10,
        10,
    );
    assert_eq!(img.pixel(2, 3), RED);
    assert_eq!(img.pixel(3, 4), RED);
    assert_eq!(img.pixel(4, 3), BLUE);
    assert_eq!(img.pixel(5, 4), BLUE);
    assert_eq!(img.pixel(1, 3), WHITE);
    assert_eq!(img.pixel(6, 3), WHITE);
    assert_eq!(img.pixel(2, 2), WHITE);
    assert_eq!(img.pixel(2, 5), WHITE);
}

#[test]
fn enlarged_image_is_filtered_bilinearly() {
    // 2 x 1 stretched over 20 x 4: the middle blends red into blue, the ends are pure.
    let img = paint(
        vec![item(
            r(0.0, 0.0, 20.0, 4.0),
            halves(2, 1, RED, BLUE),
            CornerRadii::ZERO,
        )],
        20,
        4,
    );
    assert_eq!(img.pixel(1, 1), RED);
    assert_eq!(img.pixel(18, 1), BLUE);
    let mid = img.pixel(10, 1);
    assert!(
        mid[0] > 40 && mid[0] < 215 && mid[2] > 40 && mid[2] < 215,
        "{mid:?}"
    );
    // Monotone from red to blue.
    let mut last = 256;
    for x in 0..20 {
        let p = img.pixel(x, 1);
        assert!(i32::from(p[0]) <= last);
        last = i32::from(p[0]);
    }
}

#[test]
fn rounded_corners_are_cut_out() {
    let all = Radius {
        x: 10.0,
        y: 10.0,
        ..Radius::default()
    };
    let radii = CornerRadii {
        top_left: all,
        top_right: all,
        bottom_right: all,
        bottom_left: all,
    };
    let img = paint(
        vec![item(r(0.0, 0.0, 20.0, 20.0), halves(2, 2, RED, RED), radii)],
        20,
        20,
    );
    assert_eq!(img.pixel(10, 10), RED);
    assert_eq!(img.pixel(0, 0), WHITE);
    assert_eq!(img.pixel(19, 19), WHITE);
    assert_eq!(img.pixel(10, 0), RED);
}

#[test]
fn clip_and_opacity_layer_apply() {
    let im = halves(10, 10, RED, RED);
    let img = paint(
        vec![
            DisplayItem::PushClip {
                rect: r(0.0, 0.0, 5.0, 10.0),
            },
            item(r(0.0, 0.0, 10.0, 10.0), Arc::clone(&im), CornerRadii::ZERO),
            DisplayItem::PopClip,
        ],
        10,
        10,
    );
    assert_eq!(img.pixel(2, 5), RED);
    assert_eq!(img.pixel(7, 5), WHITE);
    let img = paint(
        vec![
            DisplayItem::PushLayer {
                bounds: r(0.0, 0.0, 10.0, 10.0),
                opacity: 0.5,
            },
            item(r(0.0, 0.0, 10.0, 10.0), im, CornerRadii::ZERO),
            DisplayItem::PopLayer,
        ],
        10,
        10,
    );
    let p = img.pixel(5, 5);
    assert!(
        p[0] >= 254 && (126..=130).contains(&p[1]) && (126..=130).contains(&p[2]),
        "{p:?}"
    );
}

#[test]
fn offscreen_degenerate_and_non_finite_rects_do_nothing() {
    let im = halves(2, 2, RED, RED);
    let bad = [
        r(100.0, 0.0, 5.0, 5.0),
        r(0.0, 0.0, 0.0, 5.0),
        r(0.0, 0.0, -3.0, 5.0),
        r(f32::NAN, 0.0, 5.0, 5.0),
        r(0.0, 0.0, f32::INFINITY, 5.0),
        r(0.0, 0.0, 1e30, 1e30),
    ];
    for rect in bad {
        let img = paint(vec![item(rect, Arc::clone(&im), CornerRadii::ZERO)], 10, 10);
        // A rect too large for the rasterizer paints nothing (it must not panic either).
        assert_eq!(img.pixel(5, 5), WHITE, "{rect:?}");
    }
}

fn replaced_box(rect: Rect, image: Option<Arc<DecodedImage>>) -> LayoutBox {
    LayoutBox {
        order: Default::default(),
        kind: BoxKind::InlineBlock,
        node: None,
        style: lode_css::SharedStyle::new(ComputedStyle::default()),
        dimensions: Dimensions {
            content: rect,
            ..Default::default()
        },
        children: Default::default(),
        lines: Default::default(),
        marker: None,
        replaced: Some(ReplacedContent {
            image,
            gradient: None,
            canvas_size: None,
            control: None,
            density: 1.0,
            svg: None,
        }),
        tracks: None,
    }
}

fn tree(root: LayoutBox) -> LayoutTree {
    LayoutTree {
        root: Some(root),
        viewport: Size {
            width: 100.0,
            height: 100.0,
        },
        document_height: 100.0,
        document_width: 100.0,
        canvas_background: Color::WHITE,
        scroll_offsets: Default::default(),
        tree_order: Default::default(),
    }
}

#[test]
fn a_replaced_box_emits_an_image_item_over_its_background() {
    let mut b = replaced_box(r(5.0, 5.0, 10.0, 10.0), Some(halves(2, 2, RED, BLUE)));
    b.style.background_color = Color::rgb(0, 255, 0);
    let list = build_display_list(&tree(b));
    let kinds: Vec<&str> = list
        .items
        .iter()
        .map(|i| match i {
            DisplayItem::SolidRect { .. } => "rect",
            DisplayItem::Image { .. } => "image",
            _ => "other",
        })
        .collect();
    assert_eq!(kinds, ["rect", "image"]);
}

#[test]
fn a_broken_or_hidden_replaced_box_emits_no_image() {
    let broken = replaced_box(r(5.0, 5.0, 10.0, 10.0), None);
    assert!(build_display_list(&tree(broken)).items.is_empty());
    let mut hidden = replaced_box(r(5.0, 5.0, 10.0, 10.0), Some(halves(2, 2, RED, BLUE)));
    hidden.style.visibility = lode_css::Visibility::Hidden;
    assert!(build_display_list(&tree(hidden)).items.is_empty());
    let empty = replaced_box(r(5.0, 5.0, 0.0, 10.0), Some(halves(2, 2, RED, BLUE)));
    assert!(build_display_list(&tree(empty)).items.is_empty());
}

fn linear_gradient() -> lode_css::Gradient {
    lode_css::Gradient {
        interpolation: None,
        kind: lode_css::GradientKind::Linear(lode_css::GradientDirection::Angle(90.0)),
        repeating: false,
        items: vec![
            lode_css::GradientItem::Stop {
                color: Color::rgb(255, 0, 0),
                position: None,
            },
            lode_css::GradientItem::Stop {
                color: Color::rgb(0, 0, 255),
                position: None,
            },
        ],
    }
}

#[test]
fn a_replaced_box_emits_a_gradient_item_in_its_content_box() {
    let mut b = replaced_box(r(5.0, 5.0, 20.0, 10.0), None);
    b.style.background_color = Color::rgb(0, 255, 0);
    b.replaced.as_mut().unwrap().gradient = Some(Arc::new(linear_gradient()));
    let list = build_display_list(&tree(b));
    let kinds: Vec<&str> = list
        .items
        .iter()
        .map(|i| match i {
            DisplayItem::SolidRect { .. } => "rect",
            DisplayItem::Gradient { .. } => "gradient",
            _ => "other",
        })
        .collect();
    assert_eq!(kinds, ["rect", "gradient"]);
    let img = rasterize(&list, &FontContext::with_bundled_fonts(), 40, 30, 1.0);
    let left = img.pixel(6, 10);
    let right = img.pixel(23, 10);
    assert!(left[0] > 200 && left[2] < 55, "{left:?}");
    assert!(right[2] > 200 && right[0] < 55, "{right:?}");
    assert_eq!(img.pixel(4, 10), WHITE);
    assert_eq!(img.pixel(26, 10), WHITE);
}

#[test]
fn a_replaced_gradient_is_clipped_by_border_radius_and_hidden_by_visibility() {
    let mut b = replaced_box(r(5.0, 5.0, 20.0, 20.0), None);
    b.replaced.as_mut().unwrap().gradient = Some(Arc::new(linear_gradient()));
    let c = lode_css::CornerRadius {
        horizontal: lode_css::LengthPercentage::Px(10.0),
        vertical: lode_css::LengthPercentage::Px(10.0),
    };
    b.style.border_radius = lode_css::BorderRadius {
        top_left: c.clone(),
        top_right: c.clone(),
        bottom_right: c.clone(),
        bottom_left: c,
    };
    let list = build_display_list(&tree(b));
    let Some(DisplayItem::Gradient { radii, .. }) = list.items.last() else {
        panic!("{:?}", list.items);
    };
    assert!(!radii.is_zero());
    let img = rasterize(&list, &FontContext::with_bundled_fonts(), 40, 30, 1.0);
    assert_eq!(img.pixel(5, 5), WHITE);

    let mut hidden = replaced_box(r(5.0, 5.0, 20.0, 20.0), None);
    hidden.replaced.as_mut().unwrap().gradient = Some(Arc::new(linear_gradient()));
    hidden.style.visibility = lode_css::Visibility::Hidden;
    assert!(build_display_list(&tree(hidden)).items.is_empty());
    let mut empty = replaced_box(r(5.0, 5.0, 0.0, 20.0), None);
    empty.replaced.as_mut().unwrap().gradient = Some(Arc::new(linear_gradient()));
    assert!(build_display_list(&tree(empty)).items.is_empty());
}

#[test]
fn border_radius_rounds_the_content_edge() {
    let mut b = replaced_box(r(5.0, 5.0, 20.0, 20.0), Some(halves(2, 2, RED, RED)));
    let c = lode_css::CornerRadius {
        horizontal: lode_css::LengthPercentage::Px(10.0),
        vertical: lode_css::LengthPercentage::Px(10.0),
    };
    b.style.border_radius = lode_css::BorderRadius {
        top_left: c.clone(),
        top_right: c.clone(),
        bottom_right: c.clone(),
        bottom_left: c,
    };
    let list = build_display_list(&tree(b));
    let Some(DisplayItem::Image { radii, .. }) = list.items.last() else {
        panic!("{:?}", list.items);
    };
    assert!(!radii.is_zero());
}

// ---- object-view-box (DisplayItem::ImageView) ----

const GREEN: [u8; 4] = [0, 255, 0, 255];
const YELLOW: [u8; 4] = [255, 255, 0, 255];

/// A 1-pixel-high strip with the given pixel colours.
fn strip(px: [[u8; 4]; 4]) -> Arc<DecodedImage> {
    let data = px.iter().flat_map(|p| p.iter().copied()).collect();
    Arc::new(DecodedImage::from_premultiplied(px.len() as u32, 1, data).unwrap())
}

fn view_item(
    rect: Rect,
    dest: Rect,
    view: Rect,
    image: Arc<DecodedImage>,
    radii: CornerRadii,
) -> DisplayItem {
    DisplayItem::ImageView {
        rect,
        dest,
        view,
        rendering: lode_css::ImageRendering::Auto,
        image,
        radii,
    }
}

#[test]
fn object_view_box_draws_only_the_source_rectangle() {
    // Four 1 px columns; the view box takes the middle two and stretches them to 2 x 2.
    let im = strip([RED, GREEN, BLUE, YELLOW]);
    let img = paint(
        vec![view_item(
            r(0.0, 0.0, 2.0, 2.0),
            r(0.0, 0.0, 2.0, 2.0),
            r(1.0, 0.0, 2.0, 1.0),
            Arc::clone(&im),
            CornerRadii::ZERO,
        )],
        2,
        2,
    );
    assert_eq!(img.pixel(0, 0), GREEN);
    assert_eq!(img.pixel(0, 1), GREEN);
    assert_eq!(img.pixel(1, 0), BLUE);
    assert_eq!(img.pixel(1, 1), BLUE);
    // At 1:1 the view box shows exactly its pixels.
    let img = paint(
        vec![view_item(
            r(0.0, 0.0, 2.0, 1.0),
            r(0.0, 0.0, 2.0, 1.0),
            r(2.0, 0.0, 2.0, 1.0),
            im,
            CornerRadii::ZERO,
        )],
        2,
        1,
    );
    assert_eq!(img.pixel(0, 0), BLUE);
    assert_eq!(img.pixel(1, 0), YELLOW);
}

#[test]
fn object_view_box_outside_the_image_is_transparent() {
    // 4 x 2 halves (red, blue); the view box starts 2 px left of the image: the first 2 px of
    // `dest` show nothing, the rest shows red then blue.
    let im = halves(4, 2, RED, BLUE);
    let img = paint(
        vec![view_item(
            r(0.0, 0.0, 6.0, 2.0),
            r(0.0, 0.0, 6.0, 2.0),
            r(-2.0, 0.0, 6.0, 2.0),
            im,
            CornerRadii::ZERO,
        )],
        6,
        2,
    );
    assert_eq!(img.pixel(0, 1), WHITE);
    assert_eq!(img.pixel(1, 1), WHITE);
    assert_eq!(img.pixel(2, 1), RED);
    assert_eq!(img.pixel(3, 1), RED);
    assert_eq!(img.pixel(4, 1), BLUE);
    assert_eq!(img.pixel(5, 1), BLUE);
}

#[test]
fn object_view_box_dest_smaller_than_the_box_and_empty_cases() {
    // `dest` 4 x 4 inside an 8 x 8 content box: only `dest` shows the view box (blue).
    let im = halves(4, 2, RED, BLUE);
    let img = paint(
        vec![view_item(
            r(0.0, 0.0, 8.0, 8.0),
            r(2.0, 2.0, 4.0, 4.0),
            r(2.0, 0.0, 2.0, 2.0),
            Arc::clone(&im),
            CornerRadii::ZERO,
        )],
        8,
        8,
    );
    assert_eq!(img.pixel(3, 3), BLUE);
    assert_eq!(img.pixel(5, 5), BLUE);
    assert_eq!(img.pixel(1, 3), WHITE);
    assert_eq!(img.pixel(6, 6), WHITE);
    assert_eq!(img.pixel(0, 0), WHITE);
    // A zero-area or missing view box, and a non-finite one, draw nothing.
    for view in [
        r(0.0, 0.0, 0.0, 2.0),
        r(0.0, 0.0, 2.0, 0.0),
        r(10.0, 0.0, 2.0, 2.0),
        r(0.0, 0.0, f32::NAN, 2.0),
        r(0.0, 0.0, f32::INFINITY, 2.0),
        r(0.0, 0.0, -2.0, 2.0),
    ] {
        let img = paint(
            vec![view_item(
                r(0.0, 0.0, 4.0, 4.0),
                r(0.0, 0.0, 4.0, 4.0),
                view,
                Arc::clone(&im),
                CornerRadii::ZERO,
            )],
            4,
            4,
        );
        assert_eq!(img.pixel(1, 1), WHITE, "{view:?}");
    }
}

#[test]
fn object_view_box_emits_an_image_view_at_the_changed_natural_size() {
    use lode_css::{LengthPercentage as LP, ObjectViewBox};
    let mut b = replaced_box(r(0.0, 0.0, 20.0, 20.0), Some(halves(4, 2, RED, BLUE)));
    // inset(0 2px 0 2px) on 4 x 2: a 2 x 2 view box at x 0.
    b.style.object_view_box = Some(ObjectViewBox::Inset {
        top: LP::Px(0.0),
        right: LP::Px(2.0),
        bottom: LP::Px(0.0),
        left: LP::Px(0.0),
    })
    .into();
    let list = build_display_list(&tree(b));
    let Some(DisplayItem::ImageView { view, .. }) = list.items.last() else {
        panic!("{:?}", list.items);
    };
    assert_eq!(*view, r(0.0, 0.0, 2.0, 2.0));
    // Density 2: the 4 x 2 image is 2 x 1 CSS px; inset(0 1px 0 0) leaves a 1 x 1 view box,
    // which is 2 x 2 image pixels.
    let mut b = replaced_box(r(0.0, 0.0, 20.0, 20.0), Some(halves(4, 2, RED, BLUE)));
    b.replaced.as_mut().unwrap().density = 2.0;
    b.style.object_view_box = Some(ObjectViewBox::Inset {
        top: LP::Px(0.0),
        right: LP::Px(1.0),
        bottom: LP::Px(0.0),
        left: LP::Px(0.0),
    })
    .into();
    let list = build_display_list(&tree(b));
    let Some(DisplayItem::ImageView { view, .. }) = list.items.last() else {
        panic!("{:?}", list.items);
    };
    assert_eq!(*view, r(0.0, 0.0, 2.0, 2.0));
    // An empty view box emits no image item at all.
    let mut b = replaced_box(r(0.0, 0.0, 20.0, 20.0), Some(halves(4, 2, RED, BLUE)));
    b.style.object_view_box = Some(ObjectViewBox::Inset {
        top: LP::Px(0.0),
        right: LP::Px(3.0),
        bottom: LP::Px(0.0),
        left: LP::Px(3.0),
    })
    .into();
    assert!(build_display_list(&tree(b)).items.is_empty());
}
