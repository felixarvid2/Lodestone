//! Embedded colour bitmap glyphs in `DisplayItem::Text` and `TextShadow`, with lode-text's
//! generated `CbdtTest.ttf` and `SbixTest.ttf`: at 32 px the emoji image is a solid red (green
//! for a sequence) square from x 0 to 32 and from 28 px above the baseline to 4 px below it.

use super::*;
use lode_text::{Family, FontContext, FontQuery};

const CBDT: &[u8] = include_bytes!("../../lode-text/fonts/CbdtTest.ttf");
const SBIX: &[u8] = include_bytes!("../../lode-text/fonts/SbixTest.ttf");
const RED: [u8; 4] = [255, 0, 0, 255];
const WHITE: [u8; 4] = [255, 255, 255, 255];

fn context(data: &[u8]) -> FontContext {
    FontContext::with_font_data(vec![data.to_vec()])
}

fn shape(f: &FontContext, text: &str, size: f32) -> std::sync::Arc<[ShapedGlyph]> {
    let font = f.select(&FontQuery {
        family: Family::SansSerif,
        weight: 400,
        italic: false,
    });
    f.shape(font, size, text).glyphs.into()
}

/// Text with its origin at (10, 40).
fn text(f: &FontContext, s: &str, size: f32, color: Color) -> DisplayItem {
    let glyphs = shape(f, s, size);
    DisplayItem::Text {
        origin: Point { x: 10.0, y: 40.0 },
        font: glyphs[0].font,
        font_size: size,
        color,
        glyphs,
        font_palette: Default::default(),
        skew: 0.0,
        vertical: None,
    }
}

fn render(f: &FontContext, items: Vec<DisplayItem>, scale: f32) -> Image {
    let list = DisplayList {
        background: Color::rgb(255, 255, 255),
        items,
    };
    let side = (60.0 * scale) as u32;
    rasterize(&list, f, side, side, scale)
}

#[test]
fn bitmap_glyphs_paint_in_colour_where_the_strike_says() {
    for data in [CBDT, SBIX] {
        let f = context(data);
        let img = render(&f, vec![text(&f, "\u{1f389}", 32.0, Color::BLACK)], 1.0);
        for (x, y) in [(11, 13), (26, 28), (40, 42)] {
            assert_eq!(img.pixel(x, y), RED, "{x},{y}");
        }
        for (x, y) in [(8, 28), (44, 28), (26, 10), (26, 46)] {
            assert_eq!(img.pixel(x, y), WHITE, "{x},{y}");
        }
        // A sequence is one glyph with its own picture.
        let img = render(
            &f,
            vec![text(&f, "\u{1f1f8}\u{1f1ea}", 32.0, Color::BLACK)],
            1.0,
        );
        assert_eq!(img.pixel(26, 28), [0, 160, 0, 255]);
    }
}

#[test]
fn the_strike_follows_the_device_size_and_is_scaled() {
    let f = context(CBDT);
    // 8 CSS px: the blue strike at scale 1, the red one at scale 2.
    let small = render(&f, vec![text(&f, "\u{1f389}", 8.0, Color::BLACK)], 1.0);
    assert_eq!(small.pixel(14, 36), [0, 0, 255, 255]);
    let dense = render(&f, vec![text(&f, "\u{1f389}", 8.0, Color::BLACK)], 2.0);
    assert_eq!(dense.pixel(28, 72), RED);
    // 16 px: the 32 ppem image at half size.
    let half = render(&f, vec![text(&f, "\u{1f389}", 16.0, Color::BLACK)], 1.0);
    assert_eq!(half.pixel(18, 33), RED);
    assert_eq!(half.pixel(29, 33), WHITE);
}

#[test]
fn the_text_colour_alpha_clips_and_transforms_apply() {
    let f = context(CBDT);
    let faded = Color {
        r: 0,
        g: 0,
        b: 0,
        a: 128,
    };
    let img = render(&f, vec![text(&f, "\u{1f389}", 32.0, faded)], 1.0);
    let p = img.pixel(26, 28);
    assert!(p[0] == 255 && (120..=135).contains(&p[1]), "{p:?}");
    let img = render(
        &f,
        vec![text(&f, "\u{1f389}", 32.0, Color::TRANSPARENT)],
        1.0,
    );
    assert_eq!(img.pixel(26, 28), WHITE);
    let clip = DisplayItem::PushClip {
        rect: Rect {
            x: 0.0,
            y: 0.0,
            width: 20.0,
            height: 60.0,
        },
    };
    let img = render(
        &f,
        vec![
            clip,
            text(&f, "\u{1f389}", 32.0, Color::BLACK),
            DisplayItem::PopClip,
        ],
        1.0,
    );
    assert_eq!((img.pixel(15, 28), img.pixel(26, 28)), (RED, WHITE));
    let shift = DisplayItem::PushTransform {
        bounds: Rect {
            x: 0.0,
            y: 0.0,
            width: 60.0,
            height: 60.0,
        },
        matrix: [1.0, 0.0, 0.0, 1.0, 14.0, 0.0],
    };
    let img = render(
        &f,
        vec![
            shift,
            text(&f, "\u{1f389}", 32.0, Color::BLACK),
            DisplayItem::PopTransform,
        ],
        1.0,
    );
    assert_eq!((img.pixel(15, 28), img.pixel(50, 28)), (WHITE, RED));
}

#[test]
fn a_text_shadow_takes_the_shape_of_the_bitmap() {
    let f = context(CBDT);
    let glyphs = shape(&f, "\u{1f389}", 16.0);
    let shadow = DisplayItem::TextShadow {
        vertical: None,
        stroke_width: 0.0,
        origin: Point { x: 10.0, y: 40.0 },
        font: glyphs[0].font,
        font_size: 16.0,
        glyphs,
        lines: Vec::new(),
        color: Color::BLACK,
        offset: Point { x: 30.0, y: 0.0 },
        blur: 0.0,
        skew: 0.0,
    };
    let img = render(&f, vec![shadow], 1.0);
    assert_eq!(img.pixel(48, 33), [0, 0, 0, 255]);
    assert_eq!(img.pixel(18, 33), WHITE);
}

#[test]
fn oversized_broken_and_damaged_bitmaps_draw_nothing_or_something_but_never_panic() {
    let f = context(CBDT);
    for s in ["\u{1f4a3}", "\u{1f41b}"] {
        let img = render(&f, vec![text(&f, s, 32.0, Color::BLACK)], 1.0);
        assert_eq!(img.pixel(26, 28), WHITE, "{s:?}");
    }
    for at in (0..CBDT.len()).step_by(61) {
        let mut bad = CBDT.to_vec();
        bad[at] ^= 0xff;
        let f = context(&bad);
        let glyphs = shape(&f, "\u{1f389}", 32.0);
        if !glyphs.is_empty() {
            render(&f, vec![text(&f, "\u{1f389}", 32.0, Color::BLACK)], 1.0);
        }
    }
}
