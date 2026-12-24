//! Embedded colour bitmap glyphs and emoji face selection, with the generated
//! `fonts/CbdtTest.ttf` and `fonts/SbixTest.ttf` (see `fonts/README.md`). The fonts are
//! supplied as data, so nothing depends on the machine's fonts.

use crate::*;

const CBDT: &[u8] = include_bytes!("../fonts/CbdtTest.ttf");
const SBIX: &[u8] = include_bytes!("../fonts/SbixTest.ttf");

fn context(data: &[u8]) -> (FontContext, FontId) {
    let ctx = FontContext::with_font_data(vec![data.to_vec()]);
    let font = ctx.select(&FontQuery {
        family: Family::SansSerif,
        weight: 400,
        italic: false,
    });
    (ctx, font)
}

/// `(glyph id, whether a colour face)` of each glyph of `text`.
fn glyphs(ctx: &FontContext, font: FontId, text: &str) -> Vec<(u16, bool)> {
    ctx.shape(font, 16.0, text)
        .glyphs
        .iter()
        .map(|g| (g.glyph_id, g.font.is_system_face()))
        .collect()
}

#[test]
fn emoji_presentation_takes_the_colour_face_and_text_does_not() {
    for data in [CBDT, SBIX] {
        let (ctx, font) = context(data);
        for (text, id) in [
            ("\u{1f389}", 1),
            ("\u{26a1}", 2),
            ("\u{a9}\u{fe0f}", 3),
            ("1\u{fe0f}", 4),
        ] {
            assert_eq!(glyphs(&ctx, font, text)[0], (id, true), "{text:?}");
        }
        // Text presentation: the bundled faces, although the emoji face has the character.
        for text in ["\u{a9}", "1", "\u{260e}", "\u{26a1}\u{fe0e}", "\u{2192}"] {
            assert!(!glyphs(&ctx, font, text)[0].1, "{text:?}");
        }
        let forced =
            ctx.shape_features_emoji(font, 16.0, "\u{a9}", false, &[], EmojiVariant::Emoji);
        assert!(forced.glyphs[0].font.is_system_face());
        let text = ctx.shape_features_emoji(font, 16.0, "\u{26a1}", false, &[], EmojiVariant::Text);
        assert!(!text.glyphs[0].font.is_system_face());
    }
}

#[test]
fn sequences_shape_to_one_glyph() {
    let (ctx, font) = context(CBDT);
    for (text, id) in [
        ("\u{1f44d}\u{1f3fd}", 8),
        ("\u{1f468}\u{200d}\u{1f469}", 12),
        ("\u{1f1f8}\u{1f1ea}", 15),
    ] {
        assert_eq!(glyphs(&ctx, font, text), [(id, true)], "{text:?}");
    }
}

#[test]
fn a_space_after_an_emoji_is_the_text_faces() {
    let (ctx, font) = context(CBDT);
    let run = ctx.shape(font, 16.0, "\u{1f389} a");
    assert!(!run.glyphs[1].font.is_system_face());
    assert_eq!(run.glyphs[0].x_advance, 16.0);
}

#[test]
fn the_smallest_strike_at_or_above_the_size_else_the_largest() {
    for data in [CBDT, SBIX] {
        let (ctx, font) = context(data);
        let g = ctx.shape(font, 16.0, "\u{1f389}").glyphs[0];
        for (size, scale, ppem) in [
            (4.0, 1.0, 8.0),
            (8.0, 1.0, 8.0),
            (9.0, 1.0, 32.0),
            (8.0, 2.0, 32.0),
            (200.0, 1.0, 32.0),
        ] {
            let (got, per_px) = ctx
                .with_glyph_bitmap(g.font, g.glyph_id, size, scale, |b| (b.ppem, b.scale))
                .unwrap();
            assert_eq!(got, ppem, "{size} at {scale}");
            assert_eq!(per_px, size / ppem);
        }
        // The top left of the 32 ppem image of a 32 px glyph.
        ctx.with_glyph_bitmap(g.font, g.glyph_id, 32.0, 1.0, |b| {
            assert!(b.png.starts_with(b"\x89PNG"));
            let top = if b.bottom_origin {
                b.edge - 32.0
            } else {
                b.edge
            };
            assert_eq!((b.left, top), (0.0, -28.0));
        })
        .unwrap();
    }
}

#[test]
fn no_bitmap_for_outline_faces_spaces_and_bad_sizes() {
    let (ctx, font) = context(CBDT);
    let a = ctx.shape(font, 16.0, "a").glyphs[0];
    assert!(!ctx.has_glyph_bitmap(a.font, a.glyph_id));
    let g = ctx.shape(font, 16.0, "\u{1f389}").glyphs[0];
    assert!(!ctx.has_glyph_bitmap(g.font, 5));
    assert!(!ctx.has_glyph_bitmap(g.font, 9999));
    for size in [0.0, -1.0, f32::NAN, f32::INFINITY] {
        // Sizes are sanitized or refused, never a panic.
        ctx.with_glyph_bitmap(g.font, g.glyph_id, size, 1.0, |b| {
            assert!(b.scale.is_finite());
        });
    }
}

#[test]
fn malformed_fonts_never_panic() {
    for data in [CBDT, SBIX] {
        let poke = |data: Vec<u8>| {
            let (ctx, font) = context(&data);
            let run = ctx.shape(font, 16.0, "\u{1f389}\u{1f44d}\u{1f3fd} \u{1f4a3}\u{1f41b}");
            for g in run.glyphs {
                for id in [g.glyph_id, 1, 8, u16::MAX] {
                    ctx.with_glyph_bitmap(g.font, id, 16.0, 1.0, |b| assert!(b.ppem > 0.0));
                }
            }
        };
        for len in (0..data.len()).step_by(37) {
            poke(data[..len].to_vec());
        }
        for at in (0..data.len()).step_by(7) {
            let mut bad = data.to_vec();
            bad[at] = 0xff;
            poke(bad);
        }
    }
}
