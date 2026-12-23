//! Tests for pixel snapping of box edges (see "Pixel snapping" in the module docs): the
//! straight edges of boxes and the border widths land on whole device pixels, so a border and
//! the background under it agree and boxes that abut or overlap leave no blended fringe.

use std::collections::BTreeSet;

use super::*;
use lode_css::{BorderRadius, CornerRadius, LengthPercentage};
use lode_text::FontContext;

const CANVAS: Color = Color::rgb(0, 255, 0);
const CANVAS_PX: [u8; 4] = [0, 255, 0, 255];
const BLACK_PX: [u8; 4] = [0, 0, 0, 255];
const WHITE_PX: [u8; 4] = [255, 255, 255, 255];
const BLUE: Color = Color::rgb(0, 0, 255);
const BLUE_PX: [u8; 4] = [0, 0, 255, 255];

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

fn solid(rect: Rect, color: Color) -> DisplayItem {
    DisplayItem::SolidRect { rect, color }
}

fn framed(rect: Rect, w: EdgeSizes, color: Color) -> DisplayItem {
    DisplayItem::Border {
        rect,
        widths: w,
        colors: Edges::all(color),
        styles: Edges::all(BorderStyle::Solid),
    }
}

fn rounded(rect: Rect, radius: f32, color: Color) -> DisplayItem {
    let c = CornerRadius {
        horizontal: LengthPercentage::Px(radius),
        vertical: LengthPercentage::Px(radius),
    };
    DisplayItem::RoundedRect {
        rect,
        color,
        radii: CornerRadii::resolve(
            &BorderRadius {
                top_left: c.clone(),
                top_right: c.clone(),
                bottom_right: c.clone(),
                bottom_left: c,
            },
            rect.width,
            rect.height,
        ),
    }
}

fn render_at(items: Vec<DisplayItem>, w: u32, h: u32, scale: f32) -> Image {
    rasterize_viewport(
        &DisplayList {
            background: CANVAS,
            items,
        },
        &FontContext::with_bundled_fonts(),
        w,
        h,
        scale,
        Point { x: 0.0, y: 0.0 },
    )
}

fn render(items: Vec<DisplayItem>, w: u32, h: u32) -> Image {
    render_at(items, w, h, 1.0)
}

/// Every distinct pixel colour of the image.
fn colors(img: &Image) -> BTreeSet<[u8; 4]> {
    let mut set = BTreeSet::new();
    for y in 0..img.height {
        for x in 0..img.width {
            set.insert(img.pixel(x, y));
        }
    }
    set
}

#[test]
fn a_rectangle_snaps_its_edges_to_whole_device_pixels() {
    // 10.4 rounds to 10, 10.4 + 40.2 = 50.6 to 51 and 10.4 + 20.6 = 31.0 to 31.
    let img = render(vec![solid(r(10.4, 10.4, 40.2, 20.6), Color::BLACK)], 70, 50);
    assert_eq!(img.pixel(9, 20), CANVAS_PX);
    assert_eq!(img.pixel(10, 20), BLACK_PX);
    assert_eq!(img.pixel(50, 20), BLACK_PX);
    assert_eq!(img.pixel(51, 20), CANVAS_PX);
    assert_eq!(img.pixel(20, 9), CANVAS_PX);
    assert_eq!(img.pixel(20, 10), BLACK_PX);
    assert_eq!(img.pixel(20, 30), BLACK_PX);
    assert_eq!(img.pixel(20, 31), CANVAS_PX);
    // Every pixel is either the rectangle or the canvas: no anti-aliased edge is left.
    assert_eq!(colors(&img), BTreeSet::from([BLACK_PX, CANVAS_PX]));
}

#[test]
fn a_border_and_the_background_under_it_cover_the_same_pixels() {
    let rect = r(10.4, 10.4, 40.2, 20.6);
    let img = render(
        vec![
            solid(rect, Color::BLACK),
            framed(rect, widths(4.0), Color::WHITE),
        ],
        70,
        50,
    );
    // The box snaps to 10..51 x 10..31 and its inner (padding) edges to 14..47 x 14..27.
    assert_eq!(img.pixel(13, 20), WHITE_PX);
    assert_eq!(img.pixel(14, 20), BLACK_PX);
    assert_eq!(img.pixel(46, 20), BLACK_PX);
    assert_eq!(img.pixel(47, 20), WHITE_PX);
    assert_eq!(img.pixel(30, 13), WHITE_PX);
    assert_eq!(img.pixel(30, 14), BLACK_PX);
    assert_eq!(img.pixel(30, 26), BLACK_PX);
    assert_eq!(img.pixel(30, 27), WHITE_PX);
    // The border ring and the background meet on whole pixels: no blend between them.
    assert_eq!(
        colors(&img),
        BTreeSet::from([BLACK_PX, WHITE_PX, CANVAS_PX])
    );
}

#[test]
fn border_widths_snap_and_a_thin_border_keeps_a_hairline() {
    // A 1.2px border snaps to one device pixel: 10.4 -> 10, so the inner edge is 11.
    let img = render(
        vec![framed(r(10.4, 10.4, 30.2, 10.2), widths(1.2), Color::BLACK)],
        60,
        40,
    );
    assert_eq!(img.pixel(20, 10), BLACK_PX);
    assert_eq!(img.pixel(20, 11), CANVAS_PX);
    assert_eq!(img.pixel(20, 19), CANVAS_PX);
    assert_eq!(img.pixel(20, 20), BLACK_PX);
    // A 0.4px border is narrower than a device pixel but still paints one (no vanishing).
    let img = render(
        vec![framed(r(10.6, 10.6, 30.8, 10.8), widths(0.4), Color::BLACK)],
        60,
        40,
    );
    assert_eq!(img.pixel(20, 10), CANVAS_PX);
    assert_eq!(img.pixel(20, 11), BLACK_PX);
    assert_eq!(img.pixel(20, 12), CANVAS_PX);
    // A zero width paints nothing.
    let img = render(
        vec![framed(r(10.6, 10.6, 30.8, 10.8), widths(0.0), Color::BLACK)],
        60,
        40,
    );
    assert_eq!(colors(&img), BTreeSet::from([CANVAS_PX]));
}

#[test]
fn a_border_width_rounds_down_to_whole_device_pixels() {
    // CSS Values 4 "snap a length as a line width": under one device pixel becomes one, a
    // wider one rounds down. The painted width does not depend on where the box sits.
    for (w, px) in [
        (0.2, 1),
        (0.5, 1),
        (1.0, 1),
        (1.5, 1),
        (1.9, 1),
        (2.0, 2),
        (2.7, 2),
    ] {
        for pos in [10.0_f32, 10.2, 10.4, 10.5, 10.6, 10.9] {
            let img = render(
                vec![framed(r(pos, pos, 30.0, 20.0), widths(w), Color::BLACK)],
                60,
                50,
            );
            let x0 = pos.round() as u32;
            assert_eq!(img.pixel(x0 - 1, 25), CANVAS_PX, "{w} at {pos}");
            for x in x0..x0 + px {
                assert_eq!(img.pixel(x, 25), BLACK_PX, "{w} at {pos}, column {x}");
            }
            assert_eq!(img.pixel(x0 + px, 25), CANVAS_PX, "{w} at {pos}");
            assert_eq!(colors(&img), BTreeSet::from([BLACK_PX, CANVAS_PX]));
        }
    }
    // In device pixels at any scale: 1.3px at two device pixels per px is 2.6, so two.
    let snap = Snap {
        scale: 2.0,
        scroll: (0.0, 0.0),
    };
    assert_eq!(snap.width(1.3), 1.0);
    assert_eq!(snap.width(0.2), 0.5);
    // A whole number of device pixels up to float error stays that number: 0.7px at ten
    // device pixels per px is seven, not six.
    let snap = Snap {
        scale: 10.0,
        scroll: (0.0, 0.0),
    };
    assert!((snap.width(0.7) - 0.7).abs() < 1e-6);
    assert!((snap.width(0.75) - 0.7).abs() < 1e-6);
}

#[test]
fn the_cascade_snaps_border_widths_with_the_same_function() {
    // Layout allocates the widths the cascade computed, and paint draws the widths `Snap`
    // gives: the two must agree, so a computed width snapping again is a no-op.
    for scale in [
        0.0,
        f32::NAN,
        f32::INFINITY,
        -1.0,
        0.5,
        1.0,
        1.5,
        2.0,
        3.25,
        10.0,
    ] {
        let snap = Snap {
            scale,
            scroll: (3.7, -1.2),
        };
        for w in [
            0.0,
            -1.0,
            f32::NAN,
            0.01,
            0.2,
            0.4,
            0.5,
            0.7,
            0.75,
            1.0,
            1.2,
            1.6,
            2.0,
            1e7,
        ] {
            let a = snap.width(w);
            let b = lode_css::snap_line_width(w, scale);
            assert_eq!(a.to_bits(), b.to_bits(), "{w} at {scale}");
            // A width above zero is a whole number of device pixels, at least one, and a
            // fixed point of snapping.
            if w > 0.0 && w.is_finite() {
                let d = a * if scale.is_finite() && scale > 0.0 {
                    scale
                } else {
                    1.0
                };
                assert!((d - d.round()).abs() < 1e-3, "{w} at {scale}: {d}");
                assert!(d >= 1.0, "{w} at {scale}: {d}");
                let again = lode_css::snap_line_width(a, scale);
                assert!((again - a).abs() < 1e-4, "{w} at {scale}: {a} -> {again}");
            }
        }
    }
}

#[test]
fn a_box_narrower_than_a_device_pixel_keeps_a_hairline() {
    // 0.4px wide from 10.6: both edges round to 11, so the box keeps one device pixel
    // (11..12) instead of vanishing; 20.8px tall from 10.6 snaps to 11..31.
    let img = render(vec![solid(r(10.6, 10.6, 0.4, 20.8), Color::BLACK)], 40, 40);
    assert_eq!(img.pixel(10, 20), CANVAS_PX);
    assert_eq!(img.pixel(11, 20), BLACK_PX);
    assert_eq!(img.pixel(12, 20), CANVAS_PX);
    assert_eq!(img.pixel(11, 10), CANVAS_PX);
    assert_eq!(img.pixel(11, 11), BLACK_PX);
    assert_eq!(img.pixel(11, 30), BLACK_PX);
    assert_eq!(img.pixel(11, 31), CANVAS_PX);
    assert_eq!(colors(&img), BTreeSet::from([BLACK_PX, CANVAS_PX]));
}

#[test]
fn abutting_boxes_cover_every_pixel_between_them_in_any_order() {
    // Two boxes that meet at 10.5: both snap their shared edge to 11, so no pixel is shared
    // or left over, whichever paints last.
    let a = solid(r(0.0, 0.0, 10.5, 10.0), Color::BLACK);
    let b = solid(r(10.5, 0.0, 10.5, 10.0), BLUE);
    for order in [[a.clone(), b.clone()], [b.clone(), a.clone()]] {
        let img = render(order.to_vec(), 30, 20);
        assert_eq!(img.pixel(10, 5), BLACK_PX);
        assert_eq!(img.pixel(11, 5), BLUE_PX);
        assert_eq!(colors(&img), BTreeSet::from([BLACK_PX, BLUE_PX, CANVAS_PX]));
    }
    // Edges that round down (10.4) agree the same way.
    let img = render(
        vec![
            solid(r(0.0, 0.0, 10.4, 10.0), Color::BLACK),
            solid(r(10.4, 0.0, 10.4, 10.0), BLUE),
        ],
        30,
        20,
    );
    assert_eq!(img.pixel(9, 5), BLACK_PX);
    assert_eq!(img.pixel(10, 5), BLUE_PX);
}

#[test]
fn overlapping_fractional_rects_leave_no_fringe() {
    // The blue rectangle overlaps the black one from 10.2 to 10.5 and both snap: pixel 10 is
    // wholly blue, not a blend.
    let img = render(
        vec![
            solid(r(0.0, 0.0, 10.5, 10.0), Color::BLACK),
            solid(r(10.2, 0.0, 10.8, 10.0), BLUE),
        ],
        30,
        20,
    );
    assert_eq!(img.pixel(9, 5), BLACK_PX);
    assert_eq!(img.pixel(10, 5), BLUE_PX);
    assert_eq!(img.pixel(20, 5), BLUE_PX);
    assert_eq!(img.pixel(21, 5), CANVAS_PX);
    assert_eq!(colors(&img), BTreeSet::from([BLACK_PX, BLUE_PX, CANVAS_PX]));
}

#[test]
fn a_background_layer_snaps_its_painting_area() {
    // A gradient and a border image over the same fractional area as a solid rectangle: the
    // area's edges snap, so the layer stops on the pixel and does not blend into the canvas.
    let tile = r(10.4, 10.4, 30.2, 10.6);
    let stops = vec![
        ColorStop {
            offset: 0.0,
            color: Color::BLACK,
        },
        ColorStop {
            offset: 1.0,
            color: Color::BLACK,
        },
    ];
    let linear = GradientShape::Linear {
        start: Point {
            x: tile.x,
            y: tile.y,
        },
        end: Point {
            x: tile.x + tile.width,
            y: tile.y,
        },
    };
    let gradient = DisplayItem::Gradient {
        rect: tile,
        tile,
        tiling: Tiling::both(tile),
        radii: CornerRadii::ZERO,
        shape: linear,
        repeat: false,
        stops: stops.clone(),
        fixed: false,
    };
    let image = DisplayItem::BorderImage {
        rect: tile,
        slice: [5.0; 4],
        widths: [3.0; 4],
        fill: true,
        repeat: [lode_css::BorderImageRepeat::Stretch; 2],
        shape: linear,
        gradient_repeat: false,
        stops,
    };
    for (name, item) in [("gradient", gradient), ("border image", image)] {
        let img = render(vec![item], 60, 40);
        assert_eq!(img.pixel(9, 20), CANVAS_PX);
        assert_eq!(img.pixel(10, 20), BLACK_PX);
        assert_eq!(img.pixel(40, 20), BLACK_PX);
        assert_eq!(img.pixel(41, 20), CANVAS_PX);
        assert_eq!(img.pixel(20, 9), CANVAS_PX);
        assert_eq!(img.pixel(20, 10), BLACK_PX, "{name}");
        assert_eq!(img.pixel(20, 20), BLACK_PX, "{name}");
        assert_eq!(img.pixel(20, 21), CANVAS_PX);
        assert_eq!(colors(&img), BTreeSet::from([BLACK_PX, CANVAS_PX]));
    }
}

#[test]
fn a_rounded_rectangle_snaps_its_straight_edges() {
    // 10.4 -> 10 and 30.6 -> 31, with 4px corners; the straight edges are crisp, the corners
    // are curved.
    let img = render(
        vec![rounded(r(10.4, 10.4, 20.2, 10.2), 4.0, Color::BLACK)],
        50,
        40,
    );
    assert_eq!(img.pixel(20, 9), CANVAS_PX);
    assert_eq!(img.pixel(20, 10), BLACK_PX);
    assert_eq!(img.pixel(20, 20), BLACK_PX);
    assert_eq!(img.pixel(20, 21), CANVAS_PX);
    assert_eq!(img.pixel(9, 15), CANVAS_PX);
    assert_eq!(img.pixel(10, 15), BLACK_PX);
    assert_eq!(img.pixel(30, 15), BLACK_PX);
    assert_eq!(img.pixel(31, 15), CANVAS_PX);
    assert!(
        colors(&img).len() > 3,
        "the rounded corners are anti-aliased"
    );
}

#[test]
fn a_rounded_border_snaps_its_outer_and_inner_edges() {
    let rect = r(10.3, 10.3, 30.4, 20.4);
    let c = CornerRadius {
        horizontal: LengthPercentage::Px(5.0),
        vertical: LengthPercentage::Px(5.0),
    };
    let radii = CornerRadii::resolve(
        &BorderRadius {
            top_left: c.clone(),
            top_right: c.clone(),
            bottom_right: c.clone(),
            bottom_left: c,
        },
        rect.width,
        rect.height,
    );
    let img = render(
        vec![
            solid(rect, BLUE),
            DisplayItem::RoundedBorder {
                rect,
                widths: widths(2.0),
                colors: Edges::all(Color::BLACK),
                styles: Edges::all(BorderStyle::Solid),
                radii,
            },
        ],
        60,
        50,
    );
    // The box snaps to 10..41 x 10..31 and the inner edges to 12..39 x 12..29.
    assert_eq!(img.pixel(25, 9), CANVAS_PX);
    assert_eq!(img.pixel(25, 10), BLACK_PX);
    assert_eq!(img.pixel(25, 11), BLACK_PX);
    assert_eq!(img.pixel(25, 12), BLUE_PX);
    assert_eq!(img.pixel(25, 28), BLUE_PX);
    assert_eq!(img.pixel(25, 29), BLACK_PX);
    assert_eq!(img.pixel(11, 20), BLACK_PX);
    assert_eq!(img.pixel(12, 20), BLUE_PX);
    assert_eq!(img.pixel(38, 20), BLUE_PX);
    assert_eq!(img.pixel(39, 20), BLACK_PX);
    assert_eq!(img.pixel(40, 20), BLACK_PX);
    assert_eq!(img.pixel(41, 20), CANVAS_PX);
}

#[test]
fn snapping_is_to_device_pixels_at_any_scale() {
    // At two device pixels per CSS px, 10.25 CSS px is device 20.5, which rounds to 21: the
    // box covers device columns 21..41 (CSS 10.5..20.5).
    let img = render_at(
        vec![solid(r(10.25, 10.25, 10.0, 10.0), Color::BLACK)],
        60,
        60,
        2.0,
    );
    assert_eq!(img.pixel(20, 25), CANVAS_PX);
    assert_eq!(img.pixel(21, 25), BLACK_PX);
    assert_eq!(img.pixel(40, 25), BLACK_PX);
    assert_eq!(img.pixel(41, 25), CANVAS_PX);
    // At 1.5 device pixels per CSS px an edge at 10 CSS px is device 15 exactly (and 20 is
    // 30), with no anti-aliasing left.
    let img = render_at(
        vec![solid(r(10.0, 10.0, 10.0, 10.0), Color::BLACK)],
        60,
        60,
        1.5,
    );
    assert_eq!(img.pixel(14, 20), CANVAS_PX);
    assert_eq!(img.pixel(15, 20), BLACK_PX);
    assert_eq!(img.pixel(29, 20), BLACK_PX);
    assert_eq!(img.pixel(30, 20), CANVAS_PX);
}

#[test]
fn snapping_follows_the_document_scroll() {
    // At two device pixels per CSS px and a scroll of 0.5 CSS px, the left edge 10.4 is at
    // device 19.8 and snaps to 20, and the right edge 15.4 (device 29.8) to 30. The 2px left
    // border is four device pixels: columns 20..24, with the background from 24.
    let rect = r(10.4, 0.0, 5.0, 10.0);
    let img = rasterize_viewport(
        &DisplayList {
            background: CANVAS,
            items: vec![
                solid(rect, BLUE),
                framed(
                    rect,
                    EdgeSizes {
                        top: 0.0,
                        right: 0.0,
                        bottom: 0.0,
                        left: 2.0,
                    },
                    Color::BLACK,
                ),
            ],
        },
        &FontContext::with_bundled_fonts(),
        40,
        20,
        2.0,
        Point { x: 0.5, y: 0.0 },
    );
    assert_eq!(img.pixel(19, 10), CANVAS_PX);
    assert_eq!(img.pixel(20, 10), BLACK_PX);
    assert_eq!(img.pixel(23, 10), BLACK_PX);
    assert_eq!(img.pixel(24, 10), BLUE_PX);
    assert_eq!(img.pixel(29, 10), BLUE_PX);
    assert_eq!(img.pixel(30, 10), CANVAS_PX);
    assert_eq!(colors(&img), BTreeSet::from([BLACK_PX, BLUE_PX, CANVAS_PX]));
}

#[test]
fn a_decoration_line_snaps() {
    let img = render(
        vec![DisplayItem::Decoration {
            kind: DecorationKind::Underline,
            rect: r(10.4, 20.4, 30.1, 1.2),
            color: Color::BLACK,
        }],
        60,
        40,
    );
    // 10.4..40.5 snaps to 10..41 and 20.4..21.6 to 20..22.
    assert_eq!(img.pixel(20, 19), CANVAS_PX);
    assert_eq!(img.pixel(20, 20), BLACK_PX);
    assert_eq!(img.pixel(20, 21), BLACK_PX);
    assert_eq!(img.pixel(20, 22), CANVAS_PX);
    assert_eq!(img.pixel(39, 20), BLACK_PX);
    assert_eq!(img.pixel(40, 20), BLACK_PX);
    assert_eq!(img.pixel(41, 20), CANVAS_PX);
    assert_eq!(colors(&img), BTreeSet::from([BLACK_PX, CANVAS_PX]));
}

#[test]
fn snapping_an_edge_again_changes_nothing() {
    for scale in [0.5, 1.0, 1.5, 2.0, 3.25] {
        let snap = Snap {
            scale,
            scroll: (7.3, -2.7),
        };
        for rect in [
            r(10.4, 10.4, 40.2, 20.6),
            r(0.5, 0.5, 0.0, 0.0),
            r(-0.2, -0.7, 1.0, 1.0),
        ] {
            let once = snap.rect(rect);
            let twice = snap.rect(once);
            assert!((once.x - twice.x).abs() < 1e-4, "{scale} {once:?}");
            assert!((once.y - twice.y).abs() < 1e-4);
            assert!((once.width - twice.width).abs() < 1e-4);
            assert!((once.height - twice.height).abs() < 1e-4);
        }
        // A box above zero never snaps to nothing.
        for w in [0.01, 0.2, 0.4] {
            let a = snap.rect(r(0.0, 0.0, w, w));
            assert!(
                a.width * scale >= 0.5 && a.height * scale >= 0.5,
                "{w} at {scale}"
            );
        }
        // Boxes that abut at the same value snap to the same edge, and a width above zero
        // keeps at least one device pixel.
        let a = snap.rect(r(0.0, 0.0, 10.5, 10.0));
        let b = snap.rect(r(10.5, 0.0, 10.5, 10.0));
        assert!((a.x + a.width - b.x).abs() < 1e-4);
        for w in [0.01, 0.4, 0.6, 1.0, 1.2, 1.6, 2.0] {
            let d = (snap.width(w) * scale).round();
            assert!(
                d >= 1.0 && d <= (w * scale).round().max(1.0),
                "{w} at {scale}"
            );
        }
        assert_eq!(snap.width(0.0), 0.0);
        assert!(snap.width(f32::NAN).is_nan());
    }
}

#[test]
fn hostile_geometry_does_not_panic() {
    let items = vec![
        solid(r(f32::NAN, 0.0, 10.0, 10.0), Color::BLACK),
        solid(r(0.0, f32::INFINITY, 10.0, 10.0), Color::BLACK),
        solid(r(1e30, 1e30, 1e30, 1e30), Color::BLACK),
        framed(
            r(5.0, 5.0, f32::NAN, 10.0),
            EdgeSizes {
                top: f32::NAN,
                right: f32::INFINITY,
                bottom: -1.0,
                left: 0.0,
            },
            Color::BLACK,
        ),
        rounded(r(3.3, 3.3, 20.0, 20.0), f32::NAN, Color::BLACK),
    ];
    for scale in [1.0, f32::INFINITY, f32::NAN, 0.0] {
        let img = render_at(items.clone(), 40, 40, scale);
        assert_eq!(img.width, 40);
    }
    // Out-of-range scroll offsets are handled the same way.
    let img = rasterize_viewport(
        &DisplayList {
            background: CANVAS,
            items: vec![solid(r(10.4, 10.4, 20.2, 10.6), Color::BLACK)],
        },
        &FontContext::with_bundled_fonts(),
        40,
        40,
        1.0,
        Point {
            x: f32::NAN,
            y: f32::INFINITY,
        },
    );
    assert_eq!(img.width, 40);
}

/// A repeating layer whose box starts between two device pixels: the first row is the start of its own
/// tile, not a sliver of the tile before it nor a blend with the tile's other edge.
#[test]
fn a_repeating_tile_does_not_show_its_other_edge() {
    let at = |y: f32| r(0.0, y, 20.0, 20.0);
    let last_row_black = lode_image::DecodedImage::from_premultiplied(
        10,
        10,
        (0..100)
            .flat_map(|i| if i < 90 { [255; 4] } else { [0, 0, 0, 255] })
            .collect::<Vec<u8>>(),
    )
    .expect("image");
    let image = std::sync::Arc::new(last_row_black);
    for y in [10.0, 10.3, 9.498, 10.49, 10.6] {
        let stop = |offset, color| crate::ColorStop { offset, color };
        let gradient = DisplayItem::Gradient {
            rect: at(y),
            tile: at(y),
            tiling: crate::Tiling::both(at(y)),
            radii: CornerRadii::default(),
            shape: crate::GradientShape::Linear {
                start: Point { x: 0.0, y },
                end: Point {
                    x: 0.0,
                    y: y + 20.0,
                },
            },
            repeat: false,
            stops: vec![stop(0.0, Color::WHITE), stop(1.0, Color::BLACK)],
            fixed: false,
        };
        let picture = DisplayItem::BackgroundImage {
            rect: at(y),
            tile: at(y),
            tiling: crate::Tiling::both(at(y)),
            radii: CornerRadii::default(),
            image: image.clone(),
            fixed: false,
        };
        for (name, item) in [("gradient", gradient), ("image", picture)] {
            let img = render_at(vec![item], 20, 40, 1.0);
            let top = y.round() as u32;
            assert!(
                img.pixel(5, top)[0] > 240,
                "{name} at {y}: {:?}",
                img.pixel(5, top)
            );
            assert!(img.pixel(5, top + 19)[0] < 30, "{name} at {y}");
            assert_eq!(img.pixel(5, top + 20), CANVAS_PX, "{name} at {y}");
        }
    }
}
