//! COLR v0 colour glyphs drawn with the CPAL palette that `font-palette` and
//! `@font-palette-values` choose (CSS Fonts 4 §7.4), and the monochrome fallback.
//!
//! The test font `lode-text/fonts/ColrV0Test.ttf` has 1000 units per em, advance 600 and these
//! glyphs: 0 `.notdef`, 1 `A` (COLR v0 base glyph with no outline: layers 2 in palette entry 0,
//! 3 in entry 1 and 4 in `0xFFFF` = currentColor), 2 a 600 x 700 box from the baseline, 3 a
//! 200 x 300 box at (100, 100), 4 a 150 x 150 stripe at (350, 100), and 5 `B` (a 400 x 600 box
//! with no COLR layers). CPAL has 4 entries and 3 palettes: 0 untagged (red, blue, green,
//! gray), 1 typed light (orange, navy, lime, white), 2 typed dark (yellow, purple, cyan,
//! black). At 32px the pen starts at x = 0 and the baseline is at y = 26.

use lodestone::{AllowAll, Engine, EngineConfig, Frame, Url, ViewConfig};

const COLR: &[u8] = include_bytes!("../../lode-text/fonts/ColrV0Test.ttf");
const SERIF: &[u8] = include_bytes!("../../lode-text/fonts/DejaVuSerif.ttf");

fn base64(data: &[u8]) -> String {
    let t = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::new();
    for c in data.chunks(3) {
        let n = (u32::from(c[0]) << 16)
            | (u32::from(*c.get(1).unwrap_or(&0)) << 8)
            | u32::from(*c.get(2).unwrap_or(&0));
        for k in 0..4 {
            out.push(if k <= c.len() {
                t[(n >> (18 - 6 * k) & 63) as usize] as char
            } else {
                '='
            });
        }
    }
    out
}

fn data_url(font: &[u8]) -> String {
    format!("data:font/ttf;base64,{}", base64(font))
}

fn render(html: &str) -> Frame {
    let engine = Engine::new(EngineConfig::default());
    let mut view = engine.create_view(
        ViewConfig {
            width: 48,
            height: 80,
            scale_factor: 1.0,
        },
        Box::new(AllowAll),
    );
    view.load_html(html, Url::parse("https://example.test/").unwrap());
    view.render()
}

/// A page with the COLR test font as `Colr`, white background, no margins, 32px text in
/// `#00c864` (0, 200, 100).
fn page(css: &str, text: &str) -> Frame {
    render(&format!(
        "<!DOCTYPE html><style>\
         @font-face{{font-family:Colr;src:url({})}}\
         body{{margin:0;background:#fff}}\
         p{{margin:0;font:32px/32px Colr;color:#00c864}}\n         {css}\n         </style><p>{text}</p>",
        data_url(COLR)
    ))
}

fn px(f: &Frame, x: u32, y: u32) -> [u8; 4] {
    let i = ((y * f.width + x) * 4) as usize;
    [f.rgba[i], f.rgba[i + 1], f.rgba[i + 2], f.rgba[i + 3]]
}

/// Pixels the test font's layers cover: inside the big box (layer 2) only, inside the small
/// box (layer 3, over the big one) and inside the currentColor stripe (layer 4, over both).
const BIG: (u32, u32) = (17, 10);
const SMALL: (u32, u32) = (6, 18);
const STRIPE: (u32, u32) = (13, 20);

const RED: [u8; 4] = [255, 0, 0, 255];
const BLUE: [u8; 4] = [0, 0, 255, 255];
const ORANGE: [u8; 4] = [255, 128, 0, 255];
const NAVY: [u8; 4] = [0, 0, 128, 255];
const YELLOW: [u8; 4] = [255, 255, 0, 255];
const PURPLE: [u8; 4] = [128, 0, 128, 255];
const TEXT: [u8; 4] = [0, 200, 100, 255];
const WHITE: [u8; 4] = [255, 255, 255, 255];

#[test]
fn normal_palette_draws_the_colr_layers_and_current_color() {
    let f = page("", "A");
    assert_eq!(px(&f, BIG.0, BIG.1), RED, "layer 2, palette entry 0");
    assert_eq!(px(&f, SMALL.0, SMALL.1), BLUE, "layer 3, palette entry 1");
    assert_eq!(px(&f, STRIPE.0, STRIPE.1), TEXT, "layer 4, currentColor");
    assert_eq!(px(&f, 30, 20), WHITE, "background");
    // The base glyph has no monochrome outline: without the layers nothing would draw.
    assert_eq!(px(&f, 40, 40), WHITE);
}

#[test]
fn light_and_dark_palettes_pick_the_typed_palette() {
    let light = page("p{font-palette:light}", "A");
    assert_eq!(px(&light, BIG.0, BIG.1), ORANGE, "light palette entry 0");
    assert_eq!(px(&light, SMALL.0, SMALL.1), NAVY, "light palette entry 1");
    assert_eq!(px(&light, STRIPE.0, STRIPE.1), TEXT, "currentColor");
    let dark = page("p{font-palette:dark}", "A");
    assert_eq!(px(&dark, BIG.0, BIG.1), YELLOW, "dark palette entry 0");
    assert_eq!(px(&dark, SMALL.0, SMALL.1), PURPLE, "dark palette entry 1");
    assert_eq!(px(&dark, STRIPE.0, STRIPE.1), TEXT, "currentColor");
}

#[test]
fn named_palette_applies_its_base_palette_and_overrides() {
    let f = page(
        "@font-palette-values --Mine { font-family: Colr; base-palette: 1; \
         override-colors: 0 #123456, 1 #abcdef } p{font-palette:--Mine}",
        "A",
    );
    assert_eq!(px(&f, BIG.0, BIG.1), [0x12, 0x34, 0x56, 255], "override 0");
    assert_eq!(
        px(&f, SMALL.0, SMALL.1),
        [0xab, 0xcd, 0xef, 255],
        "override 1"
    );
    assert_eq!(
        px(&f, STRIPE.0, STRIPE.1),
        TEXT,
        "currentColor is not overridden"
    );
    // The rule's `font-family` is matched against the element's family list (ASCII
    // case-insensitive); a rule for another family does not apply, so the palette is normal.
    let other = page(
        "@font-palette-values --No { font-family: Other; base-palette: dark; \
         override-colors: 0 #010203 } p{font-palette:--No}",
        "A",
    );
    assert_eq!(px(&other, BIG.0, BIG.1), RED, "normal palette");
    assert_eq!(px(&other, SMALL.0, SMALL.1), BLUE, "normal palette");
    let named_default = page(
        "@font-palette-values --Base { font-family: Colr; base-palette: 2 } \
         p{font-palette:--Base}",
        "A",
    );
    assert_eq!(px(&named_default, BIG.0, BIG.1), YELLOW, "base-palette: 2");
    assert_eq!(
        px(&named_default, SMALL.0, SMALL.1),
        PURPLE,
        "base-palette: 2"
    );
}

#[test]
fn current_color_layers_follow_the_text_color() {
    let f = render(&format!(
        "<!DOCTYPE html><style>\
         @font-face{{font-family:Colr;src:url({})}}\
         body{{margin:0;background:#fff}}\
         p{{margin:0;font:32px/32px Colr}}\
         .a{{color:#00c864}}\
         .b{{color:#ff00ff}}\
         </style><p class=a>A</p><p class=b>A</p>",
        data_url(COLR)
    ));
    // The two paragraphs are 32px tall each: the second baseline is at y = 58.
    assert_eq!(px(&f, BIG.0, BIG.1), RED);
    assert_eq!(px(&f, STRIPE.0, STRIPE.1), [0, 200, 100, 255]);
    assert_eq!(px(&f, BIG.0, BIG.1 + 32), RED, "palette colour is the same");
    assert_eq!(px(&f, STRIPE.0, STRIPE.1 + 32), [255, 0, 255, 255]);
}

#[test]
fn monochrome_glyphs_when_the_face_or_glyph_has_no_colr_layers() {
    // `B` on the COLR face: the face has a COLR table but no entry for glyph 5, so the
    // monochrome outline draws in the text colour (a 400 x 600 box from the baseline).
    let b = page("", "B");
    assert_eq!(px(&b, 8, 16), TEXT);
    assert_eq!(px(&b, 20, 16), WHITE);
    // A face with no COLR table at all (DejaVu Serif as `Plain`) draws its monochrome glyph.
    let plain = render(&format!(
        "<!DOCTYPE html><style>\
         @font-face{{font-family:Plain;src:url({})}}\
         @font-palette-values --P {{ font-family: Plain; base-palette: 1 }}\
         body{{margin:0;background:#fff}}\
         p{{margin:0;font:32px/32px Plain;color:#00c864;font-palette:--P}}\
         </style><p>A</p>",
        data_url(SERIF)
    ));
    let inked = (0..plain.height)
        .flat_map(|y| (0..plain.width).map(move |x| (x, y)))
        .filter(|&(x, y)| px(&plain, x, y) != WHITE)
        .count();
    assert!(inked > 30, "the monochrome letter draws ({inked} pixels)");
    // The letter is painted in the text colour (red channel 0, green 200, blue 100).
    assert!(
        (0..plain.height).any(|y| (0..plain.width).any(|x| {
            let p = px(&plain, x, y);
            p[3] == 255 && p[1] > p[0] && p[1] > p[2]
        })),
        "no text-coloured pixels"
    );
}

#[test]
fn stroke_respects_colr_layers_without_a_monochrome_outline() {
    let reference = page(
        "p{-webkit-text-fill-color:purple;text-decoration:underline;text-shadow:1px 2px black}",
        "A",
    );
    let colr = page(
        "p{-webkit-text-fill-color:purple;-webkit-text-stroke:2px yellow;text-decoration:underline;text-shadow:1px 2px black}",
        "A",
    );
    assert!(reference.rgba != colr.rgba);
    assert_eq!(px(&colr, 0, 10), YELLOW);
    assert_eq!(px(&colr, BIG.0, BIG.1), RED);
    assert_eq!(px(&colr, SMALL.0, SMALL.1), BLUE);
    assert!(page("", "B").rgba != page("p{-webkit-text-stroke:2px yellow}", "B").rgba);
}

#[test]
fn layer_only_glyph_casts_shadow_and_strokes_each_outline() {
    let plain = page("", "A");
    let ink = page(
        "p{-webkit-text-stroke:2px navy;text-shadow:0 40px purple}",
        "A",
    );
    assert_eq!(px(&ink, BIG.0, BIG.1 + 40), PURPLE);
    assert_eq!(px(&plain, BIG.0, BIG.1 + 40), WHITE);
    assert!((0..32).any(|x| (0..32).any(|y| px(&ink, x, y) == NAVY)));
}
