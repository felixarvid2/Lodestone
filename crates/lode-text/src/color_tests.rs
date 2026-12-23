//! COLR v0 colour glyphs and CPAL palettes, with the bundled `fonts/ColrV0Test.ttf` test font.
//!
//! The test font has 1000 units per em, advance 600, and six glyphs:
//! 0 `.notdef` (box), 1 `A` (COLR v0 base glyph, no outline: layers 2 in palette entry 0,
//! 3 in entry 1, 4 in `0xFFFF` = currentColor), 2 a big box, 3 a small box, 4 a stripe, and
//! 5 `B` (a box with no COLR layers). CPAL has 4 entries and 3 palettes: 0 untagged
//! (red, blue, green, gray), 1 typed light (orange, navy, lime, white), 2 typed dark
//! (yellow, purple, cyan, black).

use crate::*;

const COLR: &[u8] = include_bytes!("../fonts/ColrV0Test.ttf");

fn context_with(data: &[u8]) -> Option<(FontContext, FontId)> {
    let ctx = FontContext::with_bundled_fonts();
    let face = WebFont::parse(data.to_vec()).ok()?;
    ctx.add_web_face(
        WebFaceDesc {
            family: "ColrTest".into(),
            weight: (100, 900),
            style: WebStyle::Normal,
            auto_weight: false,
            width: None,
            slant: None,
            features: Vec::new(),
            variations: Vec::new(),
            unicode_ranges: Vec::new(),
            order: 0,
            ascent_override: None,
            descent_override: None,
            line_gap_override: None,
            size_adjust: 1.0,
        },
        &face,
    )
    .ok()?;
    let names = ["ColrTest".to_string()];
    let font = ctx.select_named(
        &FontQuery {
            family: Family::SansSerif,
            weight: 400,
            italic: false,
        },
        &names,
    );
    Some((ctx, font))
}

fn context() -> (FontContext, FontId) {
    context_with(COLR).expect("the COLR test font registers and selects")
}

/// `(offset, length)` of the sfnt table `tag` in `data`.
fn table(data: &[u8], tag: &[u8; 4]) -> Option<(usize, usize)> {
    let n = usize::from(u16::from_be_bytes(data.get(4..6)?.try_into().ok()?));
    for i in 0..n {
        let e = 12 + i * 16;
        if data.get(e..e + 4)? == tag {
            let off = u32::from_be_bytes(data.get(e + 8..e + 12)?.try_into().ok()?) as usize;
            let len = u32::from_be_bytes(data.get(e + 12..e + 16)?.try_into().ok()?) as usize;
            return Some((off, len));
        }
    }
    None
}

#[test]
fn colr_v0_layers_in_order_and_monochrome_fallback() {
    let (ctx, font) = context();
    assert!(ctx.is_web(font));
    let run = ctx.shape(font, 100.0, "A");
    assert_eq!(run.glyphs.len(), 1);
    assert_eq!(run.glyphs[0].glyph_id, 1);
    let layers = ctx.color_layers(font, 1).expect("A is a COLR v0 glyph");
    assert_eq!(
        layers,
        vec![
            ColorLayer {
                glyph_id: 2,
                palette_index: 0,
            },
            ColorLayer {
                glyph_id: 3,
                palette_index: 1,
            },
            ColorLayer {
                glyph_id: 4,
                palette_index: 0xFFFF,
            },
        ]
    );
    // The base glyph has no monochrome outline of its own; the layers do.
    assert!(ctx.glyph_outline(font, 1, 100.0).is_none());
    assert!(ctx.glyph_outline(font, 2, 100.0).is_some());
    assert!(ctx.glyph_outline(font, 4, 100.0).is_some());
    // `B` has an outline but no COLR layers: it falls back to the monochrome glyph.
    let b = ctx.shape(font, 100.0, "B").glyphs[0].glyph_id;
    assert_eq!(b, 5);
    assert!(ctx.color_layers(font, b).is_none());
    assert!(ctx.glyph_outline(font, b, 100.0).is_some());
    // A face without a COLR table (the bundled DejaVu Sans) has no colour glyphs.
    assert!(ctx.color_layers(FontId(0), 36).is_none());
    assert!(ctx.color_layers(FontId(0), 0).is_none());
    // Out-of-range glyph ids are `None`, never a panic.
    assert!(ctx.color_layers(font, 0).is_none());
    assert!(ctx.color_layers(font, 500).is_none());
    assert!(ctx.color_layers(font, u16::MAX).is_none());
    assert!(ctx.color_layers(FontId(9999), 1).is_none());
}

#[test]
fn cpal_palettes_pick_default_typed_index_and_overrides() {
    let (ctx, font) = context();
    let colors = |base: PaletteBase, overrides: &[(u32, [u8; 4])]| -> Vec<[u8; 4]> {
        let palette = ctx
            .color_palette(font, base, overrides)
            .expect("the test font has a CPAL table");
        (0..4)
            .map(|i| palette.color(i).expect("four palette entries"))
            .collect()
    };
    assert_eq!(
        colors(PaletteBase::Default, &[]),
        [
            [255, 0, 0, 255],
            [0, 0, 255, 255],
            [0, 255, 0, 255],
            [128, 128, 128, 255],
        ]
    );
    assert_eq!(
        colors(PaletteBase::Light, &[]),
        [
            [255, 128, 0, 255],
            [0, 0, 128, 255],
            [0, 200, 0, 255],
            [255, 255, 255, 255],
        ]
    );
    assert_eq!(
        colors(PaletteBase::Dark, &[]),
        [
            [255, 255, 0, 255],
            [128, 0, 128, 255],
            [0, 255, 255, 255],
            [0, 0, 0, 255],
        ]
    );
    // An index past the last palette is palette 0, as a missing typed palette is.
    assert_eq!(colors(PaletteBase::Index(2), &[])[0], [255, 255, 0, 255]);
    assert_eq!(colors(PaletteBase::Index(7), &[])[0], [255, 0, 0, 255]);
    // Overrides replace entries in order; the last for an entry wins and out-of-range
    // indexes (and 0xFFFF) are ignored.
    let overridden = colors(
        PaletteBase::Default,
        &[
            (0, [1, 2, 3, 4]),
            (1, [9, 8, 7, 255]),
            (1, [10, 11, 12, 13]),
            (4, [99, 99, 99, 99]),
            (0xFFFF, [99, 99, 99, 99]),
            (u32::MAX, [99, 99, 99, 99]),
        ],
    );
    assert_eq!(overridden[0], [1, 2, 3, 4]);
    assert_eq!(overridden[1], [10, 11, 12, 13]);
    assert_eq!(overridden[2], [0, 255, 0, 255]);
    // `0xFFFF` is the text colour, not a palette entry; past the end is `None`.
    let palette = ctx
        .color_palette(font, PaletteBase::Default, &[])
        .expect("palette");
    assert!(palette.color(0xFFFF).is_none());
    assert!(palette.color(4).is_none());
    assert_eq!(palette.len(), 4);
    assert!(!palette.is_empty());
    // The bundled faces have no CPAL table.
    assert!(
        ctx.color_palette(FontId(0), PaletteBase::Default, &[])
            .is_none()
    );
    assert!(
        ctx.color_palette(FontId(9999), PaletteBase::Default, &[])
            .is_none()
    );
}

#[test]
fn malformed_colr_and_cpal_tables_are_safe() {
    // Every truncation of the font either fails to parse or answers within the caps.
    for cut in 0..COLR.len() {
        if let Some((ctx, font)) = context_with(&COLR[..cut]) {
            let layers = ctx.color_layers(font, 1);
            assert!(layers.is_none_or(|l| !l.is_empty() && l.len() <= MAX_COLOR_LAYERS));
            if let Some(p) = ctx.color_palette(font, PaletteBase::Dark, &[]) {
                assert!(p.len() <= MAX_COLOR_PALETTE_ENTRIES);
            }
        }
    }
    let (co, clen) = table(COLR, b"COLR").expect("COLR table");
    let (po, plen) = table(COLR, b"CPAL").expect("CPAL table");
    // Corruptions of the COLR and CPAL table bytes: no panic, bounded results.
    let mut edits: Vec<(usize, u8)> = Vec::new();
    for i in [0, 1, 2, 3, 4, 5, 6, 8, 10, 12, 14, 16, 18, 20, 22, 24, 26] {
        if i < clen {
            edits.push((co + i, 0xFF));
            edits.push((co + i, 0x00));
        }
    }
    for i in [0, 1, 2, 3, 4, 5, 6, 8, 10, 12, 14, 16, 18, 20, 30, 60] {
        if i < plen {
            edits.push((po + i, 0xFF));
            edits.push((po + i, 0x00));
        }
    }
    for (at, value) in edits {
        let mut data = COLR.to_vec();
        data[at] = value;
        if let Some((ctx, font)) = context_with(&data) {
            let layers = ctx.color_layers(font, 1);
            assert!(
                layers.is_none_or(|l| !l.is_empty() && l.len() <= MAX_COLOR_LAYERS),
                "layers at byte {at} = {value}"
            );
            if let Some(p) = ctx.color_palette(font, PaletteBase::Light, &[]) {
                assert!(p.len() <= MAX_COLOR_PALETTE_ENTRIES);
            }
            // Every glyph id answers, whatever the tables say.
            for gid in [0u16, 1, 2, 3, 4, 5, 6, 100, 0xFFFF] {
                let _ = ctx.color_layers(font, gid);
            }
        }
    }
    // A base glyph record claiming 0xFFFF layers stays within the layer cap.
    let mut data = COLR.to_vec();
    data[co + 18] = 0xFF;
    data[co + 19] = 0xFF;
    if let Some((ctx, font)) = context_with(&data) {
        let layers = ctx.color_layers(font, 1);
        assert!(layers.is_none_or(|l| l.len() <= MAX_COLOR_LAYERS));
    }
}
