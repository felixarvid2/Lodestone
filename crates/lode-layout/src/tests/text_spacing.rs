//! `text-combine-upright`, `text-autospace` and `text-spacing-trim` layout.
//!
//! FakeText advances every character `0.5 * size` (8px at 16px): two digits are one em and
//! four digits two em, so the combined four-digit run is compressed by half. Ideographs are
//! U+4E00..U+9FFF and break before each other.

use lode_css::{
    LengthPercentageAuto as LPA, TextAutospace, TextCombineUpright, TextSpacingTrim, WritingMode,
};

use super::*;

fn block_with(f: impl FnOnce(&mut ComputedStyle)) -> ComputedStyle {
    let mut s = block();
    f(&mut s);
    s
}

fn inline_with(f: impl FnOnce(&mut ComputedStyle)) -> ComputedStyle {
    let mut s = inline();
    f(&mut s);
    s
}

fn run_vertical(text: &str, combine: TextCombineUpright) -> (f32, Option<f32>, usize) {
    let mut d = Doc::new();
    let (_, body) = d.html_body();
    let c = d.el(
        body,
        "div",
        block_with(|s| {
            s.writing_mode = WritingMode::VerticalRl;
            s.width = LPA::Px(120.0);
            s.height = LPA::Px(200.0);
            s.font_size = 16.0;
        }),
    );
    let span = d.el(
        c,
        "span",
        inline_with(|s| {
            s.writing_mode = WritingMode::VerticalRl;
            s.font_size = 16.0;
            s.text_combine_upright = combine;
        }),
    );
    d.text(span, text);
    let t = d.layout();
    let b = get(&t, c);
    let line = &b.lines[0];
    let f = line
        .fragments
        .iter()
        .find(|f| f.text.as_ref() == text)
        .expect("text fragment");
    let combined = f.vertical.as_ref().and_then(|v| v.combined);
    (f.width, combined, f.glyphs.len())
}

#[test]
fn text_combine_upright_lays_two_and_four_digits_into_one_em_cells() {
    let (two_width, two_combined, two_glyphs) = run_vertical("12", TextCombineUpright::All);
    assert_eq!(two_combined, Some(1.0));
    assert_eq!(two_glyphs, 2);
    // The combined run takes one em (16px) along the vertical line.
    assert!(approx(two_width, 16.0), "{two_width}");
    let (four_width, four_combined, four_glyphs) = run_vertical("1234", TextCombineUpright::All);
    assert_eq!(four_combined, Some(0.5));
    assert_eq!(four_glyphs, 4);
    assert!(approx(four_width, 16.0), "{four_width}");
    // Without combining, four digits are two em (32px at 16px) and no combined scale is set.
    let (none_width, none_combined, _) = run_vertical("1234", TextCombineUpright::None);
    assert_eq!(none_combined, None);
    assert!(approx(none_width, 32.0), "{none_width}");
    // Only ASCII digit runs that fit the requested maximum combine.
    let (digits_width, digits_combined, _) = run_vertical("12", TextCombineUpright::Digits);
    assert_eq!(digits_combined, Some(1.));
    assert_eq!(run_vertical("123", TextCombineUpright::Digits).1, None);
    assert_eq!(
        run_vertical("123", TextCombineUpright::Digits3).1,
        Some(16. / 24.)
    );
    assert_eq!(
        run_vertical("1234", TextCombineUpright::Digits4).1,
        Some(0.5)
    );
    assert_eq!(run_vertical("A4", TextCombineUpright::Digits4).1, None);
    // "12" is one em even without combining with the fake metrics.
    assert!(approx(digits_width, 16.0));
}

#[test]
fn text_autospace_adds_one_eighth_em_between_ideographs_and_letters_or_digits() {
    let width = |text: &str, autospace: TextAutospace| {
        let mut d = Doc::new();
        let (_, body) = d.html_body();
        let p = d.el(
            body,
            "p",
            text_block(400.0, |s| {
                s.font_size = 16.0;
                s.text_autospace = autospace;
            }),
        );
        d.text(p, text);
        let t = d.layout();
        let b = get(&t, p);
        b.lines[0].fragments.iter().map(|f| f.width).sum::<f32>()
    };
    // Four characters at 8px each = 32px without autospace.
    assert!(approx(width("中A中1", TextAutospace::NoAutospace), 32.0));
    // Three boundaries (中/A, A/中, 中/1) each add 1/8 em = 2px.
    assert!(approx(width("中A中1", TextAutospace::Normal), 38.0));
    assert!(approx(width("中A中1", TextAutospace::Numeric), 34.));
    assert!(approx(width("中A中1", TextAutospace::Alpha), 36.));
    // No spacing between ideographs, letters or digits of the same side.
    assert!(approx(width("中文AB12", TextAutospace::Normal), 50.0));
    // Kana count as ideographs; punctuation and spaces do not create a boundary gap.
    assert!(approx(width("あA", TextAutospace::Normal), 18.0));
    assert!(approx(width("中 A", TextAutospace::Normal), 24.0));
}

#[test]
fn text_spacing_trim_trims_adjacent_punctuation_and_line_start_openings() {
    let width = |text: &str, trim: TextSpacingTrim| {
        let mut d = Doc::new();
        let (_, body) = d.html_body();
        let p = d.el(
            body,
            "p",
            text_block(400.0, |s| {
                s.font_size = 16.0;
                s.text_spacing_trim = trim;
            }),
        );
        d.text(p, text);
        let t = d.layout();
        let b = get(&t, p);
        b.lines[0].fragments.iter().map(|f| f.width).sum::<f32>()
    };
    // 「」: two characters at 8px each. Adjacent punctuation trims half of the first
    // closing/opening side: 8 + 4 = 12px.
    assert!(approx(width("「」", TextSpacingTrim::Normal), 12.0));
    assert!(approx(width("「」", TextSpacingTrim::SpaceAll), 16.0));
    // 」（: the opening bracket's leading blank is trimmed: 4 + 8 = 12px.
    assert!(approx(width("」（", TextSpacingTrim::Normal), 12.0));
    // Line-start opening punctuation: normal keeps it full width, trim-start trims half.
    assert!(approx(width("「a", TextSpacingTrim::Normal), 16.0));
    assert!(approx(width("「a", TextSpacingTrim::TrimStart), 12.0));
    // space-first keeps the opening on the block's first line full width.
    assert!(approx(width("「a", TextSpacingTrim::SpaceFirst), 16.0));
    assert!(approx(width("「a", TextSpacingTrim::SpaceAll), 16.0));
    // A non-opening punctuation at line start is not trimmed by trim-start.
    assert!(approx(width("。a", TextSpacingTrim::TrimStart), 16.0));
}
