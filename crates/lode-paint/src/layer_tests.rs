//! Tests for [`rasterize_layer`]: the item range, the transparent and premultiplied surface a
//! compositor layer is painted on, and the viewport offset of fixed content.

use super::*;
use lode_text::FontContext;

fn r(x: f32, y: f32, w: f32, h: f32) -> Rect {
    Rect {
        x,
        y,
        width: w,
        height: h,
    }
}

fn solid(rect: Rect, color: Color) -> DisplayItem {
    DisplayItem::SolidRect { rect, color }
}

fn px(img: &Image, x: u32, y: u32) -> [u8; 4] {
    let i = ((y * img.width + x) * 4) as usize;
    [
        img.rgba[i],
        img.rgba[i + 1],
        img.rgba[i + 2],
        img.rgba[i + 3],
    ]
}

fn origin() -> Point {
    Point { x: 0.0, y: 0.0 }
}

fn list() -> DisplayList {
    DisplayList {
        background: Color::rgb(0, 0, 255),
        items: vec![
            solid(r(0.0, 0.0, 10.0, 10.0), Color::rgb(255, 0, 0)),
            solid(
                r(10.0, 0.0, 10.0, 10.0),
                Color {
                    r: 0,
                    g: 255,
                    b: 0,
                    a: 128,
                },
            ),
            DisplayItem::PushFixed,
            solid(r(0.0, 0.0, 4.0, 4.0), Color::rgb(0, 0, 0)),
            DisplayItem::PopFixed,
        ],
    }
}

#[test]
fn the_frame_scope_is_the_frame() {
    let fonts = FontContext::with_bundled_fonts();
    let l = list();
    let scroll = Point { x: 3.0, y: 2.0 };
    let frame = rasterize_viewport(&l, &fonts, 30, 20, 1.0, scroll);
    let layer = rasterize_layer(&l, None, &fonts, 30, 20, 1.0, scroll, &RasterScope::FRAME);
    assert_eq!(frame.rgba, layer.rgba);
}

#[test]
fn a_range_without_background_is_transparent_and_premultiplied() {
    let fonts = FontContext::with_bundled_fonts();
    let l = list();
    let scope = RasterScope {
        items: 1..2,
        background: false,
        premultiplied: true,
        canvas_offset: origin(),
        opens: Vec::new(),
    };
    let img = rasterize_layer(&l, None, &fonts, 30, 20, 1.0, origin(), &scope);
    // Outside the item: nothing at all (the first item and the background are not painted).
    assert_eq!(px(&img, 2, 2), [0, 0, 0, 0]);
    assert_eq!(px(&img, 25, 15), [0, 0, 0, 0]);
    // The half-transparent green, premultiplied.
    let [r, g, b, a] = px(&img, 15, 5);
    assert_eq!((r, b, a), (0, 0, 128));
    assert!(g.abs_diff(128) <= 1, "{g}");
    let straight = RasterScope {
        premultiplied: false,
        ..scope
    };
    let img = rasterize_layer(&l, None, &fonts, 30, 20, 1.0, origin(), &straight);
    assert_eq!(px(&img, 15, 5), [0, 255, 0, 128]);
}

#[test]
fn a_range_past_the_end_is_clamped() {
    let fonts = FontContext::with_bundled_fonts();
    let l = list();
    let scope = RasterScope {
        items: 3..usize::MAX,
        background: false,
        premultiplied: true,
        canvas_offset: origin(),
        opens: Vec::new(),
    };
    // Starting inside the fixed group (its push skipped) paints its leaf like a plain item and
    // ignores the unmatched pop.
    let img = rasterize_layer(&l, None, &fonts, 30, 20, 1.0, origin(), &scope);
    assert_eq!(px(&img, 1, 1), [0, 0, 0, 255]);
    let empty = RasterScope {
        items: 40..50,
        ..scope
    };
    let img = rasterize_layer(&l, None, &fonts, 30, 20, 1.0, origin(), &empty);
    assert!(img.rgba.iter().all(|&b| b == 0));
}

#[test]
fn the_canvas_offset_places_fixed_content_in_the_viewport() {
    let fonts = FontContext::with_bundled_fonts();
    let l = list();
    // A surface with a 5 px margin around a viewport scrolled to y = 30: its top-left is the
    // document point (-5, 25), and the viewport starts 5 px into it.
    let scope = RasterScope {
        canvas_offset: Point { x: -5.0, y: -5.0 },
        ..RasterScope::FRAME
    };
    let img = rasterize_layer(
        &l,
        None,
        &fonts,
        40,
        30,
        1.0,
        Point { x: -5.0, y: 25.0 },
        &scope,
    );
    // The fixed black square is at the viewport's top-left, 5 px into the surface.
    assert_eq!(px(&img, 5, 5), [0, 0, 0, 255]);
    assert_eq!(px(&img, 8, 8), [0, 0, 0, 255]);
    assert_ne!(px(&img, 2, 2), [0, 0, 0, 255]);
    assert_ne!(px(&img, 9, 9), [0, 0, 0, 255]);
    // The same viewport without the margin agrees pixel for pixel.
    let frame = rasterize_viewport(&l, &fonts, 30, 20, 1.0, Point { x: 0.0, y: 30.0 });
    for y in 0..20 {
        for x in 0..30 {
            assert_eq!(px(&img, x + 5, y + 5), px(&frame, x, y), "({x}, {y})");
        }
    }
}
