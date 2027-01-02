//! Tests for dashed/dotted/double borders and outlines.

use super::*;
use lode_css::ComputedStyle;
use lode_layout::{BoxKind, Dimensions, LayoutBox, LayoutTree, Size};
use lode_text::FontContext;

const BLACK_PX: [u8; 4] = [0, 0, 0, 255];
const WHITE_PX: [u8; 4] = [255, 255, 255, 255];
const RED_PX: [u8; 4] = [255, 0, 0, 255];

fn r(x: f32, y: f32, w: f32, h: f32) -> Rect {
    Rect {
        x,
        y,
        width: w,
        height: h,
    }
}

fn widths(w: f32) -> EdgeSizes {
    EdgeSizes {
        top: w,
        right: w,
        bottom: w,
        left: w,
    }
}

fn border(rect: Rect, w: f32, style: BorderStyle) -> DisplayList {
    DisplayList {
        background: Color::WHITE,
        items: vec![DisplayItem::Border {
            rect,
            widths: widths(w),
            colors: Edges::all(Color::BLACK),
            styles: Edges::all(style),
        }],
    }
}

fn render(l: &DisplayList, w: u32, h: u32) -> Image {
    rasterize(l, &FontContext::with_bundled_fonts(), w, h, 1.0)
}

/// The pixels `x0..x1` of row `y` that are painted (darker than half grey).
fn row(img: &Image, y: u32, x0: u32, x1: u32) -> Vec<bool> {
    (x0..x1).map(|x| img.pixel(x, y)[0] < 128).collect()
}

fn runs(v: &[bool]) -> usize {
    v.windows(2).filter(|w| !w[0] && w[1]).count() + usize::from(v[0])
}

#[test]
fn dashed_has_gaps_and_whole_dashes_at_both_ends() {
    let img = render(
        &border(r(10.0, 10.0, 100.0, 40.0), 4.0, BorderStyle::Dashed),
        130,
        70,
    );
    let top = row(&img, 12, 10, 110);
    assert!(top[0] && top[99]);
    assert!(top.iter().any(|b| !b));
    // 3 x width dashes with equal gaps: (100 + 12) / 24 rounds to 5 dashes.
    assert_eq!(runs(&top), 5);
    let left: Vec<bool> = (10..50).map(|y| img.pixel(12, y)[0] < 128).collect();
    assert!(left[0] && left[39] && left.iter().any(|b| !b));
    assert_eq!(img.pixel(60, 30), WHITE_PX);
}

#[test]
fn dotted_dots_are_round() {
    let img = render(
        &border(r(10.0, 10.0, 100.0, 40.0), 8.0, BorderStyle::Dotted),
        130,
        70,
    );
    // First dot: centre (14, 14), radius 4.
    assert_eq!(img.pixel(14, 14), BLACK_PX);
    assert!(img.pixel(10, 10)[0] > 200, "the corner of its box is empty");
    let top = row(&img, 14, 10, 110);
    assert!(top[0] && top[99], "whole dots at both ends");
    assert!(runs(&top) >= 5);
}

#[test]
fn double_has_two_lines_and_a_transparent_gap() {
    let img = render(
        &border(r(10.0, 10.0, 60.0, 40.0), 9.0, BorderStyle::Double),
        90,
        70,
    );
    let col = |y| img.pixel(40, y);
    assert_eq!(col(11), BLACK_PX);
    assert_eq!(col(14), WHITE_PX);
    assert_eq!(col(15), WHITE_PX);
    assert_eq!(col(16), BLACK_PX);
    assert_eq!(col(18), BLACK_PX);
    assert_eq!(col(19), WHITE_PX);
    // Both lines turn the corner.
    assert_eq!(img.pixel(11, 11), BLACK_PX);
    assert_eq!(img.pixel(14, 14), WHITE_PX);
}

#[test]
fn double_below_three_px_and_3d_styles_are_solid() {
    for (w, style) in [
        (2.0, BorderStyle::Double),
        (4.0, BorderStyle::Groove),
        (4.0, BorderStyle::Ridge),
        (4.0, BorderStyle::Inset),
        (4.0, BorderStyle::Outset),
    ] {
        let solid = render(
            &border(r(5.0, 5.0, 40.0, 30.0), w, BorderStyle::Solid),
            50,
            40,
        );
        let img = render(&border(r(5.0, 5.0, 40.0, 30.0), w, style), 50, 40);
        assert!(img == solid, "{style:?} {w}");
    }
}

fn rounded_radii(r: f32, w: f32, h: f32) -> CornerRadii {
    let c = lode_css::CornerRadius {
        horizontal: LengthPercentage::Px(r),
        vertical: LengthPercentage::Px(r),
    };
    CornerRadii::resolve(
        &lode_css::BorderRadius {
            top_left: c.clone(),
            top_right: c.clone(),
            bottom_right: c.clone(),
            bottom_left: c,
        },
        w,
        h,
    )
}

fn rounded_border(rect: Rect, w: f32, style: BorderStyle, radius: f32) -> DisplayList {
    DisplayList {
        background: Color::WHITE,
        items: vec![DisplayItem::RoundedBorder {
            rect,
            widths: widths(w),
            colors: Edges::all(Color::BLACK),
            styles: Edges::all(style),
            radii: rounded_radii(radius, rect.width, rect.height),
        }],
    }
}

#[test]
fn rounded_groove_ridge_inset_outset_paint_as_solid() {
    let rect = r(5.0, 5.0, 40.0, 30.0);
    let solid = render(&rounded_border(rect, 4.0, BorderStyle::Solid, 8.0), 50, 40);
    for s in [
        BorderStyle::Groove,
        BorderStyle::Ridge,
        BorderStyle::Inset,
        BorderStyle::Outset,
    ] {
        assert!(render(&rounded_border(rect, 4.0, s, 8.0), 50, 40) == solid);
    }
}

#[test]
fn rounded_patterned_borders_differ_from_solid_and_keep_the_corner_clear() {
    let rect = r(5.0, 5.0, 40.0, 30.0);
    let solid = render(&rounded_border(rect, 4.0, BorderStyle::Solid, 12.0), 50, 40);
    for s in [
        BorderStyle::Dashed,
        BorderStyle::Dotted,
        BorderStyle::Double,
    ] {
        let img = render(&rounded_border(rect, 4.0, s, 12.0), 50, 40);
        assert!(img != solid, "{s:?} differs from solid");
        // The pixel in the very corner is outside the radius, the middle is unpainted.
        assert_eq!(img.pixel(5, 5), WHITE_PX, "{s:?} corner");
        assert_eq!(img.pixel(25, 20), WHITE_PX, "{s:?} inside");
    }
}

#[test]
fn rounded_dashed_border_dashes_follow_the_curve() {
    // A circle of diameter 80 (radius 40), 6px dashed: sample the centre line (radius 37).
    let rect = r(10.0, 10.0, 80.0, 80.0);
    let img = render(
        &rounded_border(rect, 6.0, BorderStyle::Dashed, 40.0),
        100,
        100,
    );
    let ring: Vec<bool> = (0..720)
        .map(|d| {
            let a = (d as f32 / 2.0).to_radians();
            img.pixel(
                (50.0 + 37.0 * a.cos()).round() as u32,
                (50.0 + 37.0 * a.sin()).round() as u32,
            ) == BLACK_PX
        })
        .collect();
    let n = runs(&ring);
    // Perimeter of the centre line is 2*pi*37 = 232px; dash + gap is about 36px.
    assert!((5..=8).contains(&n), "{n} dashes");
    let painted = ring.iter().filter(|&&b| b).count();
    assert!(
        (250..=470).contains(&painted),
        "about half the ring is painted: {painted} of 720"
    );
}

#[test]
fn rounded_dotted_border_dots_are_round_and_evenly_spaced() {
    let rect = r(10.0, 10.0, 80.0, 80.0);
    let img = render(
        &rounded_border(rect, 6.0, BorderStyle::Dotted, 40.0),
        100,
        100,
    );
    let ring: Vec<bool> = (0..720)
        .map(|d| {
            let a = (d as f32 / 2.0).to_radians();
            img.pixel(
                (50.0 + 37.0 * a.cos()).round() as u32,
                (50.0 + 37.0 * a.sin()).round() as u32,
            ) == BLACK_PX
        })
        .collect();
    // Pitch 12px on a 232px circle: about 19 dots.
    let n = runs(&ring);
    assert!((17..=21).contains(&n), "{n} dots");
}

#[test]
fn rounded_double_border_has_two_rings_with_a_gap() {
    let rect = r(10.0, 10.0, 80.0, 80.0);
    let img = render(
        &rounded_border(rect, 9.0, BorderStyle::Double, 40.0),
        100,
        100,
    );
    // Along the horizontal through the centre, left edge: x 10..13 line, 13..16 gap, 16..19 line.
    assert_eq!(img.pixel(11, 50), BLACK_PX);
    assert_eq!(img.pixel(14, 50), WHITE_PX);
    assert_eq!(img.pixel(17, 50), BLACK_PX);
    assert_eq!(img.pixel(25, 50), WHITE_PX);
}

#[test]
fn rounded_double_under_three_px_and_huge_perimeters_paint_solid() {
    let rect = r(5.0, 5.0, 40.0, 30.0);
    let solid = |w| render(&rounded_border(rect, w, BorderStyle::Solid, 8.0), 50, 40);
    assert!(render(&rounded_border(rect, 2.0, BorderStyle::Double, 8.0), 50, 40) == solid(2.0));
    // Direct: more segments than the cap along the perimeter is `None` (solid).
    let g = RoundedGeometry {
        outer: (0.0, 0.0, 100_000.0, 100_000.0),
        radii: rounded_radii(10.0, 100_000.0, 100_000.0),
        widths: widths(1.0),
    };
    assert!(rounded_side_pattern(BorderStyle::Dotted, 1.0, &g).is_none());
    assert!(rounded_side_pattern(BorderStyle::Dashed, 1.0, &g).is_none());
    let small = RoundedGeometry {
        outer: (0.0, 0.0, 100.0, 100.0),
        radii: rounded_radii(10.0, 100.0, 100.0),
        widths: widths(4.0),
    };
    assert!(rounded_side_pattern(BorderStyle::Dotted, 4.0, &small).is_some());
    assert!(rounded_side_pattern(BorderStyle::Double, 2.0, &small).is_none());
    assert!(rounded_side_pattern(BorderStyle::Solid, 4.0, &small).is_none());
    assert!(rounded_side_pattern(BorderStyle::Dashed, f32::NAN, &small).is_none());
}

#[test]
fn rounded_perimeter_matches_known_shapes() {
    let c = rounded_radii(50.0, 100.0, 100.0);
    let p = rounded_perimeter(100.0, 100.0, &c);
    assert!((p - 2.0 * std::f64::consts::PI * 50.0).abs() < 0.01, "{p}");
    let sq = rounded_perimeter(40.0, 30.0, &CornerRadii::ZERO);
    assert!((sq - 140.0).abs() < 1e-9);
}

#[test]
fn rounded_mixed_sides_split_at_the_corner_diagonal() {
    let rect = r(10.0, 10.0, 60.0, 40.0);
    let radii = rounded_radii(14.0, 60.0, 40.0);
    let blue = Color::rgb(0, 0, 255);
    let l = DisplayList {
        background: Color::WHITE,
        items: vec![DisplayItem::RoundedBorder {
            rect,
            widths: widths(6.0),
            colors: Edges {
                top: Color::BLACK,
                right: blue,
                bottom: Color::BLACK,
                left: blue,
            },
            styles: Edges {
                top: BorderStyle::Dashed,
                right: BorderStyle::Solid,
                bottom: BorderStyle::Dotted,
                left: BorderStyle::Double,
            },
            radii,
        }],
    };
    let img = render(&l, 80, 60);
    // Right edge solid blue along its straight run.
    assert_eq!(img.pixel(66, 30), [0, 0, 255, 255]);
    assert_eq!(img.pixel(66, 24), [0, 0, 255, 255]);
    // Left edge double: outer line, gap, inner line.
    assert_eq!(img.pixel(11, 30), [0, 0, 255, 255]);
    assert_eq!(img.pixel(13, 30), WHITE_PX);
    assert_eq!(img.pixel(15, 30), [0, 0, 255, 255]);
    // Top is dashed: gaps exist along the straight middle of its centre line.
    let top = row(&img, 13, 26, 55);
    assert!(top.iter().any(|&b| b) && top.iter().any(|&b| !b), "{top:?}");
    // Corners outside the radius stay clear.
    assert_eq!(img.pixel(10, 10), WHITE_PX);
    assert_eq!(img.pixel(69, 49), WHITE_PX);
}

#[test]
fn rounded_corner_with_one_square_corner_pattern_is_bounded() {
    // Radii on only one corner: sharp corners elsewhere still paint inside the ring.
    let rect = r(5.0, 5.0, 40.0, 30.0);
    let c = lode_css::CornerRadius {
        horizontal: LengthPercentage::Px(12.0),
        vertical: LengthPercentage::Px(12.0),
    };
    let radii = CornerRadii::resolve(
        &lode_css::BorderRadius {
            top_left: c,
            ..lode_css::BorderRadius::ZERO
        },
        40.0,
        30.0,
    );
    let l = DisplayList {
        background: Color::WHITE,
        items: vec![DisplayItem::RoundedBorder {
            rect,
            widths: widths(4.0),
            colors: Edges::all(Color::BLACK),
            styles: Edges::all(BorderStyle::Dashed),
            radii,
        }],
    };
    let img = render(&l, 50, 40);
    assert_eq!(img.pixel(5, 5), WHITE_PX, "rounded corner clear");
    assert_eq!(img.pixel(25, 20), WHITE_PX, "inside clear");
    let any_dark = (5..45).any(|x| img.pixel(x, 33)[0] < 128);
    assert!(any_dark, "the bottom edge paints");
}

#[test]
fn mixed_styles_and_colours_per_side() {
    let blue = Color::rgb(0, 0, 255);
    let l = DisplayList {
        background: Color::WHITE,
        items: vec![DisplayItem::Border {
            rect: r(10.0, 10.0, 80.0, 40.0),
            widths: widths(6.0),
            colors: Edges {
                top: Color::rgb(255, 0, 0),
                right: blue,
                bottom: Color::rgb(255, 0, 0),
                left: blue,
            },
            styles: Edges {
                top: BorderStyle::Solid,
                right: BorderStyle::Dashed,
                bottom: BorderStyle::Dotted,
                left: BorderStyle::None,
            },
        }],
    };
    let img = render(&l, 100, 60);
    assert_eq!(img.pixel(50, 12), RED_PX, "solid top");
    let right: Vec<[u8; 4]> = (16..44).map(|y| img.pixel(87, y)).collect();
    assert!(right.contains(&[0, 0, 255, 255]) && right.contains(&WHITE_PX));
    assert_eq!(img.pixel(12, 30), WHITE_PX, "left side is none");
    let bottom: Vec<[u8; 4]> = (10..90).map(|x| img.pixel(x, 47)).collect();
    assert!(bottom.contains(&RED_PX) && bottom.contains(&WHITE_PX));
}

#[test]
fn pattern_segments_are_capped() {
    let big = (0.0, 0.0, 1.0e6, 10.0);
    let small = (0.0, 0.0, 1000.0, 10.0);
    assert!(side_pattern(0, BorderStyle::Dotted, 1.0, small, false).is_some());
    assert!(side_pattern(0, BorderStyle::Dotted, 1.0, big, false).is_none());
    assert!(side_pattern(0, BorderStyle::Dashed, 1.0, big, false).is_none());
    assert!(side_pattern(0, BorderStyle::Dashed, 1.0, small, false).is_some());
    assert!(side_pattern(0, BorderStyle::Double, 2.0, small, false).is_none());
    // Degenerate input paints solid instead of failing.
    let nan = (0.0, 0.0, f32::NAN, 10.0);
    assert!(side_pattern(0, BorderStyle::Dashed, 1.0, nan, false).is_none());
    // A giant box still rasterizes.
    let _ = render(
        &border(r(0.0, 0.0, 1.0e6, 1.0e6), 2.0, BorderStyle::Dotted),
        20,
        20,
    );
}

fn outline_box(style: ComputedStyle, rect: Rect) -> LayoutBox {
    LayoutBox {
        order: Default::default(),
        kind: BoxKind::Block,
        node: None,
        style: lode_css::SharedStyle::new(style),
        dimensions: Dimensions {
            content: rect,
            ..Default::default()
        },
        children: Default::default(),
        lines: Default::default(),
        marker: None,
        replaced: None,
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

fn outlined(w: f32, off: f32, style: BorderStyle) -> ComputedStyle {
    ComputedStyle {
        outline_width: w,
        outline_offset: off,
        outline_style: style,
        outline_color: Color::rgb(255, 0, 0),
        ..Default::default()
    }
}

#[test]
fn outline_item_is_inflated_and_paints_after_children() {
    let mut root = outline_box(
        ComputedStyle {
            background_color: Color::rgb(0, 255, 0),
            ..outlined(4.0, 2.0, BorderStyle::Dashed)
        },
        r(20.0, 20.0, 40.0, 30.0),
    );
    root.children = vec![outline_box(
        ComputedStyle {
            background_color: Color::rgb(0, 0, 255),
            ..Default::default()
        },
        r(25.0, 25.0, 10.0, 10.0),
    )]
    .into();
    let l = build_display_list(&tree(root));
    assert_eq!(l.items.len(), 3, "{:?}", l.items);
    assert!(matches!(l.items[0], DisplayItem::SolidRect { .. }));
    assert!(matches!(l.items[1], DisplayItem::SolidRect { .. }));
    let DisplayItem::Border {
        rect,
        widths: w,
        styles,
        colors,
    } = &l.items[2]
    else {
        panic!("outline last: {:?}", l.items[2]);
    };
    assert_eq!(*rect, r(14.0, 14.0, 52.0, 42.0));
    assert_eq!(*w, widths(4.0));
    assert_eq!(*styles, Edges::all(BorderStyle::Dashed));
    assert_eq!(*colors, Edges::all(Color::rgb(255, 0, 0)));
}

#[test]
fn auto_outline_is_a_two_pixel_focus_ring() {
    let rect = r(20.0, 20.0, 40.0, 30.0);
    let l = build_display_list(&tree(outline_box(
        outlined(6.0, 0.0, BorderStyle::Auto),
        rect,
    )));
    let DisplayItem::Border {
        rect: outer,
        widths: w,
        styles,
        colors,
    } = &l.items[0]
    else {
        panic!("auto outline: {:?}", l.items);
    };
    // 2 px wide (not the 6 px `outline-width`), grown by the offset, in the UA focus colour
    // (not the red `outline-color`), painted solid so it follows the rounded corner.
    assert_eq!(*outer, r(18.0, 18.0, 44.0, 34.0));
    assert_eq!(*w, widths(2.0));
    assert_eq!(*styles, Edges::all(BorderStyle::Solid));
    assert_eq!(*colors, Edges::all(lode_css::FOCUS_RING_COLOR));
    // Zero width and a transparent colour do not hide the focus ring.
    let c = build_display_list(&tree(outline_box(
        ComputedStyle {
            outline_color: Color::TRANSPARENT,
            ..outlined(0.0, 0.0, BorderStyle::Auto)
        },
        rect,
    )));
    assert_eq!(c.items.len(), 1, "{:?}", c.items);
}

#[test]
fn no_outline_item_when_none_zero_transparent_or_collapsed() {
    let b = r(20.0, 20.0, 40.0, 30.0);
    let count = |s: ComputedStyle| build_display_list(&tree(outline_box(s, b))).items.len();
    assert_eq!(count(outlined(4.0, 0.0, BorderStyle::None)), 0);
    assert_eq!(count(outlined(0.0, 0.0, BorderStyle::Solid)), 0);
    assert_eq!(
        count(ComputedStyle {
            outline_color: Color::TRANSPARENT,
            ..outlined(4.0, 0.0, BorderStyle::Solid)
        }),
        0
    );
    // An inward offset larger than the box leaves no ring geometry.
    assert_eq!(count(outlined(1.0, -30.0, BorderStyle::Solid)), 0);
    assert_eq!(count(outlined(1.0, 0.0, BorderStyle::Solid)), 1);
}

#[test]
fn outline_is_outside_overflow_clip_and_inside_opacity_layer() {
    let mut root = outline_box(
        ComputedStyle {
            overflow_x: lode_css::Overflow::Hidden,
            overflow_y: lode_css::Overflow::Hidden,
            opacity: 0.5,
            ..outlined(3.0, 0.0, BorderStyle::Solid)
        },
        r(20.0, 20.0, 40.0, 30.0),
    );
    root.children = vec![outline_box(
        ComputedStyle {
            background_color: Color::BLACK,
            ..Default::default()
        },
        r(25.0, 25.0, 10.0, 10.0),
    )]
    .into();
    let kinds: Vec<&str> = build_display_list(&tree(root))
        .items
        .iter()
        .map(|i| match i {
            DisplayItem::PushLayer { .. } => "layer",
            DisplayItem::PopLayer => "/layer",
            DisplayItem::PushClip { .. } => "clip",
            DisplayItem::PopClip => "/clip",
            DisplayItem::SolidRect { .. } => "rect",
            DisplayItem::Border { .. } => "outline",
            _ => "?",
        })
        .collect();
    assert_eq!(
        kinds,
        ["layer", "clip", "rect", "/clip", "outline", "/layer"]
    );
}

#[test]
fn outline_pixels_positive_and_negative_offset() {
    let rect = r(30.0, 30.0, 40.0, 30.0);
    // Offset 3, width 4: ring x in 23..27, gap 27..30.
    let l = build_display_list(&tree(outline_box(
        outlined(4.0, 3.0, BorderStyle::Solid),
        rect,
    )));
    let img = render(&l, 100, 100);
    assert_eq!(img.pixel(25, 45), RED_PX);
    assert_eq!(img.pixel(28, 45), WHITE_PX);
    assert_eq!(img.pixel(45, 45), WHITE_PX);
    assert_eq!(img.pixel(45, 25), RED_PX);
    // Offset -2, width 2: the ring sits inside the box edge (x 30..32).
    let l = build_display_list(&tree(outline_box(
        outlined(2.0, -2.0, BorderStyle::Solid),
        rect,
    )));
    let img = render(&l, 100, 100);
    assert_eq!(img.pixel(30, 45), RED_PX);
    assert_eq!(img.pixel(31, 45), RED_PX);
    assert_eq!(img.pixel(32, 45), WHITE_PX);
    assert_eq!(img.pixel(29, 45), WHITE_PX);
}

#[test]
fn culling_equivalence_with_outlines_near_the_viewport_edge() {
    let f = FontContext::with_bundled_fonts();
    let styles = [
        BorderStyle::Solid,
        BorderStyle::Dashed,
        BorderStyle::Dotted,
        BorderStyle::Double,
    ];
    let mut items = Vec::new();
    for i in 0..40 {
        let y = i as f32 * 30.0 + 5.0;
        let style = styles[i % 4];
        let offset = (i % 5) as f32 * 3.0 - 3.0;
        items.extend(outline_item(
            &outlined(5.0, offset, style),
            r(10.0, y, 60.0, 15.0),
        ));
        items.push(DisplayItem::Border {
            rect: r(80.0, y, 30.0, 15.0),
            widths: widths(3.0),
            colors: Edges::all(Color::BLACK),
            styles: Edges::all(style),
        });
    }
    let l = DisplayList {
        background: Color::WHITE,
        items,
    };
    let ix = DisplayIndex::build(&l);
    for scroll in [
        0.0, 1.0, 4.0, 5.5, 17.0, 29.0, 30.0, 61.0, 100.0, 333.0, 700.0, 1199.0,
    ] {
        for scale in [1.0, 2.0] {
            let at = Point { x: 0.0, y: scroll };
            let a = rasterize_viewport(&l, &f, 120, 60, scale, at);
            let b = rasterize_viewport_indexed(&l, &ix, &f, 120, 60, scale, at);
            assert!(a == b, "differs at scroll {scroll} scale {scale}");
        }
    }
    // An outline reaching into the viewport from above is visible: the box starts at y 100,
    // the ring's outer edge at 94, and the viewport starts at 96.
    let one = DisplayList {
        background: Color::WHITE,
        items: outline_item(
            &outlined(6.0, 0.0, BorderStyle::Solid),
            r(10.0, 100.0, 50.0, 20.0),
        )
        .into_iter()
        .collect(),
    };
    let ix = DisplayIndex::build(&one);
    let at = Point { x: 0.0, y: 96.0 };
    let img = rasterize_viewport_indexed(&one, &ix, &f, 80, 10, 1.0, at);
    assert_eq!(img.pixel(30, 0), RED_PX);
    assert_eq!(img.pixel(30, 5), WHITE_PX);
}

// ---------------------------------------------------------------- corner shapes

/// All four corners of `radii` with the same radius `r` and shape `k`.
fn shaped_radii(r: f32, k: CornerShape) -> CornerRadii {
    let c = lode_css::CornerRadius {
        horizontal: LengthPercentage::Px(r),
        vertical: LengthPercentage::Px(r),
    };
    let shapes = CornerShapes {
        top_left: k,
        top_right: k,
        bottom_right: k,
        bottom_left: k,
    };
    CornerRadii::resolve_shaped(
        &lode_css::BorderRadius {
            top_left: c.clone(),
            top_right: c.clone(),
            bottom_right: c.clone(),
            bottom_left: c,
        },
        &shapes,
        200.0,
        200.0,
    )
}

fn filled_shape(shape: CornerShape) -> DisplayList {
    DisplayList {
        background: Color::WHITE,
        items: vec![DisplayItem::RoundedRect {
            rect: r(0.0, 0.0, 60.0, 60.0),
            color: Color::BLACK,
            radii: shaped_radii(20.0, shape),
        }],
    }
}

#[test]
fn corner_shapes_cut_the_corners_by_their_superellipse() {
    // Pixel probes in the top-left corner square of a 40px box with radius 20. A point with
    // p = (20 - x)/20 and q = (20 - y)/20 is inside the kept part when p^n + q^n <= 1,
    // n = 2^K (CSS Borders 4 §3.7). The probes are at least ~1.8px away from every boundary.
    let probes: [((u32, u32), [bool; 6]); 5] = [
        // (pixel), [square, squircle, round, bevel, scoop, notch]
        ((1, 1), [true, false, false, false, false, false]),
        ((4, 4), [true, true, false, false, false, false]),
        ((7, 7), [true, true, true, false, false, false]),
        ((12, 12), [true, true, true, true, false, false]),
        ((18, 18), [true, true, true, true, true, false]),
    ];
    let shapes = [
        CornerShape::Square,
        CornerShape::Superellipse(2.0),
        CornerShape::ROUND,
        CornerShape::Superellipse(0.0),
        CornerShape::Superellipse(-1.0),
        CornerShape::Notch,
    ];
    let names = ["square", "squircle", "round", "bevel", "scoop", "notch"];
    let images: Vec<Image> = shapes
        .iter()
        .map(|&k| render(&filled_shape(k), 60, 60))
        .collect();
    for ((x, y), want) in probes {
        for (i, img) in images.iter().enumerate() {
            let got = img.pixel(x, y) == BLACK_PX;
            assert_eq!(got, want[i], "{name} at ({x}, {y})", name = names[i]);
        }
    }
    // The interior and the middle of each side are painted by every shape.
    for img in &images {
        assert_eq!(img.pixel(30, 30), BLACK_PX);
        assert_eq!(img.pixel(30, 1), BLACK_PX);
    }
}

#[test]
fn in_rounded_matches_the_superellipse_parameter() {
    let s = |k: f32| shaped_radii(40.0, CornerShape::Superellipse(k));
    let rr = r(0.0, 0.0, 100.0, 100.0);
    // Coordinates for normalized (p, q) in the top-left corner: the centre is (40, 40).
    let at = |p: f32, q: f32| (40.0 - p * 40.0, 40.0 - q * 40.0);

    // K=3 (n=8) keeps the diagonal point p=q=0.9 that K=2 (squircle, n=4) cuts away; K=0.5
    // (n=sqrt 2) cuts it too.
    let (x, y) = at(0.9, 0.9);
    assert!(in_rounded(rr, &s(3.0), x, y));
    assert!(!in_rounded(rr, &s(2.0), x, y));
    assert!(!in_rounded(rr, &s(0.5), x, y));
    // Negative parameters interpolate between bevel and scoop: p=q=0.3 is inside bevel and
    // K=-0.5 but outside scoop.
    let (x, y) = at(0.3, 0.3);
    assert!(in_rounded(rr, &s(0.0), x, y));
    assert!(in_rounded(rr, &s(-0.5), x, y));
    assert!(!in_rounded(rr, &s(-1.0), x, y));
    // Asymmetric point p=0.75, q=0.3: inside round and K=0.5, outside bevel and K=-0.5.
    let (x, y) = at(0.75, 0.3);
    assert!(in_rounded(rr, &s(1.0), x, y));
    assert!(in_rounded(rr, &s(0.5), x, y));
    assert!(!in_rounded(rr, &s(0.0), x, y));
    assert!(!in_rounded(rr, &s(-0.5), x, y));
    // Keywords: square keeps the whole corner square, notch cuts all of it.
    let (x, y) = at(0.9, 0.9);
    assert!(in_rounded(rr, &s(30.0), x, y));
    assert!(!in_rounded(rr, &s(-30.0), x, y));
}

#[test]
fn shaped_border_paints_inner_and_outer_curves() {
    let border = |shape: CornerShape| DisplayList {
        background: Color::WHITE,
        items: vec![DisplayItem::RoundedBorder {
            rect: r(10.0, 10.0, 60.0, 60.0),
            widths: widths(10.0),
            colors: Edges::all(Color::BLACK),
            styles: Edges::all(BorderStyle::Solid),
            radii: shaped_radii(20.0, shape),
        }],
    };
    let round = render(&border(CornerShape::ROUND), 80, 80);
    let bevel = render(&border(CornerShape::Superellipse(0.0)), 80, 80);
    // The outer curve: pixel (18, 18) is inside round's border (the corner arc passes closer
    // to the corner) but outside the bevel's straight cut.
    assert_eq!(round.pixel(18, 18), BLACK_PX);
    assert_eq!(bevel.pixel(18, 18), WHITE_PX);
    // The inner (padding) curve: pixel (24, 24) is inside round's padding box but in bevel's
    // border ring, because the bevel cuts more of the rounded corner.
    assert_eq!(round.pixel(24, 24), WHITE_PX);
    assert_eq!(bevel.pixel(24, 24), BLACK_PX);
    // Both have the border along the middle of the top side and empty padding inside.
    for img in [&round, &bevel] {
        assert_eq!(img.pixel(30, 12), BLACK_PX);
        assert_eq!(img.pixel(40, 40), WHITE_PX);
    }
}

#[test]
fn shaped_border_uses_each_sides_width_for_the_inner_curve() {
    // Left border 4px, the others 10px: the inner top-left radius is (16, 10), so the inner
    // curve keeps the point (24, 24) that the symmetric 10px border cuts away.
    let sym = DisplayList {
        background: Color::WHITE,
        items: vec![DisplayItem::RoundedBorder {
            rect: r(10.0, 10.0, 60.0, 60.0),
            widths: widths(10.0),
            colors: Edges::all(Color::BLACK),
            styles: Edges::all(BorderStyle::Solid),
            radii: shaped_radii(20.0, CornerShape::Superellipse(0.0)),
        }],
    };
    let asym = DisplayList {
        background: Color::WHITE,
        items: vec![DisplayItem::RoundedBorder {
            rect: r(10.0, 10.0, 60.0, 60.0),
            widths: EdgeSizes {
                top: 10.0,
                right: 10.0,
                bottom: 10.0,
                left: 4.0,
            },
            colors: Edges::all(Color::BLACK),
            styles: Edges::all(BorderStyle::Solid),
            radii: shaped_radii(20.0, CornerShape::Superellipse(0.0)),
        }],
    };
    assert_eq!(render(&sym, 80, 80).pixel(24, 24), BLACK_PX);
    assert_eq!(render(&asym, 80, 80).pixel(24, 24), WHITE_PX);
    // The outer bevel is unchanged on both, and the wide top border is painted.
    assert_eq!(render(&asym, 80, 80).pixel(18, 18), WHITE_PX);
    assert_eq!(render(&asym, 80, 80).pixel(30, 12), BLACK_PX);
    assert_eq!(render(&asym, 80, 80).pixel(12, 30), BLACK_PX);
}

#[test]
fn shaped_overflow_and_clip_paths_cut_the_corner() {
    let clipped = |shape: CornerShape| DisplayList {
        background: Color::WHITE,
        items: vec![
            DisplayItem::PushClipPath {
                bounds: r(0.0, 0.0, 60.0, 60.0),
                shape: Box::new(ClipShape::Rect {
                    rect: r(0.0, 0.0, 60.0, 60.0),
                    radii: shaped_radii(20.0, shape),
                }),
            },
            DisplayItem::SolidRect {
                rect: r(0.0, 0.0, 60.0, 60.0),
                color: Color::rgb(255, 0, 0),
            },
            DisplayItem::PopClipPath,
        ],
    };
    for (shape, want_corner) in [
        (CornerShape::ROUND, WHITE_PX),
        (CornerShape::Superellipse(0.0), WHITE_PX),
        (CornerShape::Square, RED_PX),
        (CornerShape::Notch, WHITE_PX),
    ] {
        let img = render(&clipped(shape), 60, 60);
        assert_eq!(img.pixel(4, 4), want_corner, "{shape:?}");
        assert_eq!(img.pixel(30, 30), RED_PX, "{shape:?}");
        // A notch leaves the inner corner (18, 18) empty; the others fill it.
        let want_inner = if shape == CornerShape::Notch {
            WHITE_PX
        } else {
            RED_PX
        };
        assert_eq!(img.pixel(18, 18), want_inner, "{shape:?}");
    }
}

#[test]
fn shaped_outline_follows_the_corner_shape() {
    let outline = |shape: CornerShape| {
        let style = ComputedStyle {
            border_radius: lode_css::BorderRadius {
                top_left: lode_css::CornerRadius {
                    horizontal: LengthPercentage::Px(20.0),
                    vertical: LengthPercentage::Px(20.0),
                },
                ..lode_css::BorderRadius::ZERO
            },
            corner_shape: CornerShapes {
                top_left: shape,
                top_right: shape,
                bottom_right: shape,
                bottom_left: shape,
            },
            ..outlined(6.0, 0.0, BorderStyle::Solid)
        };
        let item = outline_item(&style, r(20.0, 20.0, 40.0, 40.0)).unwrap();
        render(
            &DisplayList {
                background: Color::WHITE,
                items: vec![item],
            },
            80,
            80,
        )
    };
    let round = outline(CornerShape::ROUND);
    let bevel = outline(CornerShape::Superellipse(0.0));
    // The bevel's outer curve is cut away at (24, 24); round paints its ring there.
    assert_eq!(bevel.pixel(24, 24), WHITE_PX);
    assert_eq!(round.pixel(24, 24), RED_PX);
    // Its inner curve cuts more: (28, 28) is in the bevel ring but inside round's padding.
    assert_eq!(bevel.pixel(28, 28), RED_PX);
    assert_eq!(round.pixel(28, 28), WHITE_PX);
    assert_eq!(bevel.pixel(40, 15), RED_PX);
    assert_eq!(bevel.pixel(40, 40), WHITE_PX);
    // The outline keeps the shape's full border radius, resolved per corner: opposite
    // corners may differ.
    let mixed = ComputedStyle {
        border_radius: lode_css::BorderRadius {
            top_left: lode_css::CornerRadius {
                horizontal: LengthPercentage::Px(20.0),
                vertical: LengthPercentage::Px(20.0),
            },
            top_right: lode_css::CornerRadius {
                horizontal: LengthPercentage::Px(20.0),
                vertical: LengthPercentage::Px(20.0),
            },
            bottom_right: lode_css::CornerRadius {
                horizontal: LengthPercentage::Px(20.0),
                vertical: LengthPercentage::Px(20.0),
            },
            bottom_left: lode_css::CornerRadius {
                horizontal: LengthPercentage::Px(20.0),
                vertical: LengthPercentage::Px(20.0),
            },
        },
        corner_shape: CornerShapes {
            top_left: CornerShape::Square,
            top_right: CornerShape::Superellipse(0.0),
            bottom_right: CornerShape::Notch,
            bottom_left: CornerShape::ROUND,
        },
        ..outlined(6.0, 0.0, BorderStyle::Solid)
    };
    let item = outline_item(&mixed, r(20.0, 20.0, 40.0, 40.0)).unwrap();
    assert!(matches!(item, DisplayItem::RoundedBorder { .. }));
}

#[test]
fn skewed_and_hostile_corner_shapes_stay_bounded() {
    let rr = r(0.0, 0.0, 60.0, 60.0);
    // Every parameter (including non-finite and NaN hand-built values) renders, paints the
    // interior, and puts the top-left corner where the shape says.
    for (k, corner_painted) in [
        (CornerShape::Square, true),
        (CornerShape::Notch, false),
        (CornerShape::Superellipse(f32::NAN), false),
        (CornerShape::Superellipse(f32::INFINITY), true),
        (CornerShape::Superellipse(f32::NEG_INFINITY), false),
        (CornerShape::Superellipse(f32::MAX), true),
        (CornerShape::Superellipse(f32::MIN), false),
        (CornerShape::Superellipse(-0.0), false),
        (CornerShape::ROUND, false),
    ] {
        let img = render(&filled_shape(k), 60, 60);
        assert_eq!(img.pixel(30, 30), BLACK_PX, "{k:?}");
        assert_eq!(img.pixel(1, 1) == BLACK_PX, corner_painted, "{k:?}");
    }
    // Hostile radii handed straight to the rasterizer: no panic, and the box still paints.
    let c = lode_css::CornerRadius {
        horizontal: LengthPercentage::Px(20.0),
        vertical: LengthPercentage::Px(20.0),
    };
    let shape = CornerShapes {
        top_left: CornerShape::Superellipse(-1.0),
        top_right: CornerShape::Superellipse(f32::NAN),
        bottom_right: CornerShape::Notch,
        bottom_left: CornerShape::Square,
    };
    let radii = CornerRadii::resolve_shaped(
        &lode_css::BorderRadius {
            top_left: c.clone(),
            top_right: c.clone(),
            bottom_right: c.clone(),
            bottom_left: c,
        },
        &shape,
        1e30,
        1e30,
    );
    let img = render(
        &DisplayList {
            background: Color::WHITE,
            items: vec![DisplayItem::RoundedRect {
                rect: rr,
                color: Color::BLACK,
                radii,
            }],
        },
        60,
        60,
    );
    assert_eq!(img.pixel(30, 30), BLACK_PX);
    // A huge radius with a curved shape stays within the segment cap.
    let huge = shaped_radii(1e6, CornerShape::Superellipse(-1.0)).scaled_to_fit(2e6, 2e6);
    let path = rounded_rect_path(r(0.0, 0.0, 2e6, 2e6), &huge).unwrap();
    let count = path.segments().count();
    assert!(count > 4, "segments {count}");
    assert!(count <= 4 * MAX_CORNER_SEGMENTS + 10, "segments {count}");
    // The resolution itself keeps the shape through scaling and insetting.
    let scaled = shaped_radii(80.0, CornerShape::Superellipse(2.0)).scaled_to_fit(100.0, 100.0);
    assert_eq!(scaled.top_left.shape, CornerShape::Superellipse(2.0));
    assert_eq!(scaled.top_left.x, 50.0);
    let inset = scaled.inset(widths(10.0));
    assert_eq!(inset.top_left.shape, CornerShape::Superellipse(2.0));
    assert_eq!(inset.top_left.x, 40.0);
    let _ = in_rounded(rr, &huge, 30.0, 30.0);
}

#[test]
fn build_display_list_resolves_corner_shape_for_borders_and_backgrounds() {
    let style = |shape: CornerShape| ComputedStyle {
        background_color: Color::rgb(255, 0, 0),
        border_width: Edges::all(10.0),
        border_style: Edges::all(BorderStyle::Solid),
        border_color: Edges::all(Color::BLACK),
        border_radius: lode_css::BorderRadius {
            top_left: lode_css::CornerRadius {
                horizontal: LengthPercentage::Px(20.0),
                vertical: LengthPercentage::Px(20.0),
            },
            top_right: lode_css::CornerRadius {
                horizontal: LengthPercentage::Px(20.0),
                vertical: LengthPercentage::Px(20.0),
            },
            bottom_right: lode_css::CornerRadius {
                horizontal: LengthPercentage::Px(20.0),
                vertical: LengthPercentage::Px(20.0),
            },
            bottom_left: lode_css::CornerRadius {
                horizontal: LengthPercentage::Px(20.0),
                vertical: LengthPercentage::Px(20.0),
            },
        },
        corner_shape: CornerShapes {
            top_left: shape,
            top_right: shape,
            bottom_right: shape,
            bottom_left: shape,
        },
        ..Default::default()
    };
    let render_style = |shape: CornerShape| {
        let mut b = outline_box(style(shape), r(20.0, 20.0, 40.0, 40.0));
        b.dimensions.border = widths(10.0);
        let l = build_display_list(&tree(b));
        let rounded = l.items.iter().any(|i| match i {
            DisplayItem::RoundedRect { radii, .. } | DisplayItem::RoundedBorder { radii, .. } => {
                radii.top_left.shape == shape
            }
            _ => false,
        });
        assert!(rounded, "{shape:?} radii not shaped: {:?}", l.items);
        render(&l, 80, 80)
    };
    let bevel = render_style(CornerShape::Superellipse(0.0));
    let round = render_style(CornerShape::ROUND);
    assert_eq!(round.pixel(18, 18), BLACK_PX);
    assert_eq!(bevel.pixel(18, 18), WHITE_PX);
    assert_eq!(bevel.pixel(24, 24), BLACK_PX);
    assert_eq!(round.pixel(24, 24), RED_PX);
    assert_eq!(bevel.pixel(40, 40), RED_PX);
}
