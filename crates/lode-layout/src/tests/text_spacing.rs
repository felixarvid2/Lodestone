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

#[test]
fn text_spacing_trim_both_all_and_punctuation() {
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
    // `trim-both` trims an opening at line start and a closing at line end.
    assert!(approx(width("「a", TextSpacingTrim::TrimBoth), 12.0));
    assert!(approx(width("a」", TextSpacingTrim::TrimBoth), 12.0));
    assert!(approx(width("「a」", TextSpacingTrim::TrimBoth), 16.0));
    assert!(approx(width("「a", TextSpacingTrim::Normal), 16.0));
    assert!(approx(width("a」", TextSpacingTrim::Normal), 16.0));
    // `trim-all` halves every opening, closing and middle dot punctuation anywhere on the
    // line, with no dependence on neighbours or position.
    assert!(approx(width("a「a」a", TextSpacingTrim::TrimAll), 32.0));
    assert!(approx(width("a「a」a", TextSpacingTrim::Normal), 40.0));
    assert!(approx(width("a。a", TextSpacingTrim::TrimAll), 20.0));
    assert!(approx(width("a。a", TextSpacingTrim::Normal), 24.0));
    assert!(approx(width("a\u{30FB}a", TextSpacingTrim::TrimAll), 20.0));
    assert!(approx(width("a\u{30FB}a", TextSpacingTrim::Normal), 24.0));
    assert!(approx(width("「」", TextSpacingTrim::TrimAll), 8.0));
    // Fullwidth letters, digits and letter-like marks are not punctuation: never trimmed.
    for text in ["Ａ", "１", "々", "〆", "〇", "ａ１Ａ"] {
        let normal = width(text, TextSpacingTrim::Normal);
        assert!(approx(width(text, TextSpacingTrim::TrimAll), normal));
        assert!(approx(width(text, TextSpacingTrim::TrimBoth), normal));
    }
    // `punctuation` trims adjacent pairs only, keeping line edges full-width.
    assert!(approx(width("「」", TextSpacingTrim::Punctuation), 12.0));
    assert!(approx(width("「a", TextSpacingTrim::Punctuation), 16.0));
    assert!(approx(width("a」", TextSpacingTrim::Punctuation), 16.0));
    assert!(approx(width("a「a」a", TextSpacingTrim::Punctuation), 40.0));
    // `trim-start` trims the line end only when the line would otherwise not fit (`allow-end`),
    // and `space-all` trims nothing.
    assert!(approx(width("a」", TextSpacingTrim::TrimStart), 16.0));
    assert!(approx(width("「a」", TextSpacingTrim::SpaceAll), 24.0));
    // Curly quotation marks and halfwidth corner brackets are fullwidth punctuation too, on
    // both their opening and closing sides.
    assert!(approx(
        width("\u{201C}a\u{201D}", TextSpacingTrim::TrimBoth),
        16.0
    ));
    assert!(approx(
        width("\u{FF62}a\u{FF63}", TextSpacingTrim::TrimBoth),
        16.0
    ));
    assert!(approx(
        width("a\u{FF62}a\u{FF63}a", TextSpacingTrim::TrimAll),
        32.0
    ));
}

#[test]
fn text_spacing_trim_crosses_inline_element_boundaries() {
    let run = |trim: TextSpacingTrim, inner: &str, outer: &str, span_trim: TextSpacingTrim| {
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
        let span = d.el(
            p,
            "span",
            inline_with(|s| {
                s.font_size = 16.0;
                s.text_spacing_trim = span_trim;
            }),
        );
        d.text(span, inner);
        d.text(p, outer);
        let t = d.layout();
        let b = get(&t, p);
        b.lines[0].fragments.iter().map(|f| f.width).sum::<f32>()
    };
    // The opening and closing punctuation are different pieces but adjacent on the line.
    assert!(approx(
        run(TextSpacingTrim::Normal, "「", "」", TextSpacingTrim::Normal),
        12.0
    ));
    assert!(approx(
        run(TextSpacingTrim::Normal, "」", "「", TextSpacingTrim::Normal),
        12.0
    ));
    // The style of the glyph being trimmed decides: a `space-all` span keeps its opening
    // full-width even after a closing punctuation in the parent.
    assert!(approx(
        run(
            TextSpacingTrim::Normal,
            "「",
            "」",
            TextSpacingTrim::SpaceAll
        ),
        16.0
    ));
    // `trim-all` trims punctuation in each piece regardless of the boundary.
    assert!(approx(
        run(
            TextSpacingTrim::TrimAll,
            "「",
            "」",
            TextSpacingTrim::TrimAll
        ),
        8.0
    ));
    // `trim-both` trims a closing punctuation that ends a line after an inline boundary.
    assert!(approx(
        run(
            TextSpacingTrim::TrimBoth,
            "a",
            "」",
            TextSpacingTrim::TrimBoth
        ),
        12.0
    ));
    assert!(approx(
        run(
            TextSpacingTrim::TrimBoth,
            "「",
            "a",
            TextSpacingTrim::TrimBoth
        ),
        12.0
    ));
}

#[test]
fn text_spacing_trim_applies_across_forced_breaks() {
    let widths = |trim: TextSpacingTrim, first: &str, second: &str| {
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
        d.text(p, first);
        d.el(
            p,
            "br",
            inline_with(|s| {
                s.font_size = 16.0;
                s.text_spacing_trim = trim;
            }),
        );
        d.text(p, second);
        let t = d.layout();
        let b = get(&t, p);
        assert_eq!(b.lines.len(), 2, "{trim:?} {first:?} {second:?}");
        b.lines
            .iter()
            .map(|l| l.fragments.iter().map(|f| f.width).sum::<f32>())
            .collect::<Vec<_>>()
    };
    // Opening punctuation at the start of both the first line and the line after a forced
    // break is trimmed by `trim-start` and `trim-both`.
    assert_eq!(
        widths(TextSpacingTrim::TrimStart, "「a", "「b"),
        [12.0, 12.0]
    );
    assert_eq!(
        widths(TextSpacingTrim::TrimBoth, "「a", "「b"),
        [12.0, 12.0]
    );
    // `space-first` keeps the opening full-width on both lines.
    assert_eq!(
        widths(TextSpacingTrim::SpaceFirst, "「a", "「b"),
        [16.0, 16.0]
    );
    // Closing punctuation before a forced break and at the last line is trimmed by
    // `trim-both`.
    assert_eq!(
        widths(TextSpacingTrim::TrimBoth, "a」", "b」"),
        [12.0, 12.0]
    );
    assert_eq!(widths(TextSpacingTrim::Normal, "a」", "b」"), [16.0, 16.0]);
}

#[test]
fn text_spacing_trim_handles_long_punctuation_runs_in_linear_time() {
    let mut d = Doc::new();
    let (_, body) = d.html_body();
    let p = d.el(
        body,
        "p",
        text_block(1_000_000.0, |s| {
            s.font_size = 16.0;
            s.text_spacing_trim = TextSpacingTrim::TrimAll;
        }),
    );
    let text = "「」。\u{30FB}".repeat(1024);
    d.text(p, &text);
    let t = d.layout();
    let b = get(&t, p);
    let width: f32 = b.lines[0].fragments.iter().map(|f| f.width).sum();
    assert!(width.is_finite());
    assert!(width > 0.0);
    // Every character is two bytes or three bytes; the trimmed width is half the untrimmed
    // one for all of them (the ideographic full stop included).
    assert!(approx(width, text.chars().count() as f32 * 4.0));
}

#[test]
fn text_spacing_trim_allow_end_trims_only_when_the_line_does_not_fit() {
    let layout = |text: &str, width: f32, trim: TextSpacingTrim| {
        let mut d = Doc::new();
        let (_, body) = d.html_body();
        let p = d.el(
            body,
            "p",
            text_block(width, |s| {
                s.font_size = 16.0;
                s.text_spacing_trim = trim;
            }),
        );
        d.text(p, text);
        let t = d.layout();
        let b = get(&t, p);
        (
            line_texts(b),
            b.lines
                .iter()
                .map(|l| l.fragments.iter().map(|f| f.width).sum::<f32>())
                .collect::<Vec<_>>(),
        )
    };
    // Each character is 8px; `中中中」` is 32px full-width, or 28px with its trailing
    // closing punctuation half-width.
    let (lines, widths) = layout("中中中」", 32.0, TextSpacingTrim::Normal);
    assert_eq!(lines, ["中中中」"]);
    assert!(approx(widths[0], 32.0), "{widths:?}");
    // `allow-end`: at 28px the closing punctuation is trimmed so the run fits on one line.
    for trim in [
        TextSpacingTrim::Normal,
        TextSpacingTrim::SpaceFirst,
        TextSpacingTrim::TrimStart,
        TextSpacingTrim::TrimBoth,
    ] {
        let (lines, widths) = layout("中中中」", 28.0, trim);
        assert_eq!(lines, ["中中中」"], "{trim:?}");
        assert!(approx(widths[0], 28.0), "{trim:?} {widths:?}");
    }
    // At 20px trimming is not enough: the line breaks before the last segment, and the
    // closing punctuation that still ends the second line fits, so it stays full-width.
    for trim in [TextSpacingTrim::Normal, TextSpacingTrim::TrimStart] {
        let (lines, widths) = layout("中中中」", 20.0, trim);
        assert_eq!(lines, ["中中", "中」"], "{trim:?}");
        assert!(
            approx(widths[0], 16.0) && approx(widths[1], 16.0),
            "{widths:?}"
        );
    }
    // An unbreakable last segment overflows: `allow-end` trims its closing punctuation.
    for trim in [TextSpacingTrim::Normal, TextSpacingTrim::SpaceFirst] {
        let (lines, widths) = layout("中中中」", 12.0, trim);
        assert_eq!(lines, ["中", "中", "中」"], "{trim:?}");
        assert!(approx(widths[0], 8.0) && approx(widths[1], 8.0));
        assert!(approx(widths[2], 12.0), "{trim:?} {widths:?}");
    }
    // `space-all` and `punctuation` have no line-end trimming.
    for trim in [TextSpacingTrim::SpaceAll, TextSpacingTrim::Punctuation] {
        let (lines, widths) = layout("中中中」", 28.0, trim);
        assert_eq!(lines, ["中中", "中」"], "{trim:?}");
        assert!(
            approx(widths[0], 16.0) && approx(widths[1], 16.0),
            "{widths:?}"
        );
    }
    // `trim-both` trims a closing punctuation at the line end even when the line fits.
    let (_, widths) = layout("中中中」", 32.0, TextSpacingTrim::TrimBoth);
    assert!(approx(widths[0], 28.0), "{widths:?}");
    // A segment with a trailing hanging space still sees its closing punctuation as the line
    // end and trims it to fit.
    let (lines, widths) = layout("中中中」 中", 28.0, TextSpacingTrim::Normal);
    assert_eq!(lines, ["中中中」", "中"]);
    assert!(
        approx(widths[0], 28.0) && approx(widths[1], 8.0),
        "{widths:?}"
    );
}

#[test]
fn text_spacing_trim_allow_end_uses_the_punctuation_style_across_inline_boundaries() {
    let run = |para_trim: TextSpacingTrim, span_trim: TextSpacingTrim| {
        let mut d = Doc::new();
        let (_, body) = d.html_body();
        let p = d.el(
            body,
            "p",
            text_block(28.0, |s| {
                s.font_size = 16.0;
                s.text_spacing_trim = para_trim;
            }),
        );
        d.text(p, "中中中");
        let span = d.el(
            p,
            "span",
            inline_with(|s| {
                s.font_size = 16.0;
                s.text_spacing_trim = span_trim;
            }),
        );
        d.text(span, "」");
        let t = d.layout();
        let b = get(&t, p);
        line_texts(b)
    };
    // The closing punctuation's own `normal` style allows the fit trimming at 28px.
    assert_eq!(
        run(TextSpacingTrim::SpaceAll, TextSpacingTrim::Normal),
        ["中中中」"]
    );
    // A `space-all` span keeps its closing punctuation full-width, so the line breaks.
    assert_eq!(
        run(TextSpacingTrim::Normal, TextSpacingTrim::SpaceAll),
        ["中中", "中」"]
    );
}

#[test]
fn text_spacing_trim_allow_end_handles_long_lines_and_punctuation_runs() {
    let mut d = Doc::new();
    let (_, body) = d.html_body();
    let p = d.el(
        body,
        "p",
        text_block(12.0, |s| {
            s.font_size = 16.0;
            s.text_spacing_trim = TextSpacingTrim::Normal;
        }),
    );
    let text = "中」 ".repeat(256);
    d.text(p, &text);
    let t = d.layout();
    let b = get(&t, p);
    assert!(b.lines.len() > 1);
    for line in &b.lines {
        let width: f32 = line.fragments.iter().map(|f| f.width).sum();
        assert!(width.is_finite(), "{width}");
        // Every line trims its trailing closing punctuation to fit the 12px line.
        assert!(width <= 12.0 + 1e-3, "{width}");
    }
}

/// One fragment of the cross-boundary helper: `(width, combined scale, glyph count, origin y)`.
type BoundaryFragment = (f32, Option<f32>, usize, f32);

/// A vertical block of 16px text holding an outer `all` span with pieces `"1"`, a nested span
/// `"2"` (also `all`, or `digits` as given), and `"3"`. Returns the line's total width and
/// fragments.
fn boundary_fragments(
    outer: TextCombineUpright,
    inner: TextCombineUpright,
) -> (f32, Vec<BoundaryFragment>) {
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
    let style = |combine| {
        inline_with(|s| {
            s.writing_mode = WritingMode::VerticalRl;
            s.font_size = 16.0;
            s.text_combine_upright = combine;
        })
    };
    let outer_el = d.el(c, "span", style(outer));
    d.text(outer_el, "1");
    let inner_el = d.el(outer_el, "span", style(inner));
    d.text(inner_el, "2");
    d.text(outer_el, "3");
    let t = d.layout();
    let b = get(&t, c);
    let line = &b.lines[0];
    let total: f32 = line.fragments.iter().map(|f| f.width).sum();
    let fragments = line
        .fragments
        .iter()
        .map(|f| {
            (
                f.width,
                f.vertical.as_ref().and_then(|v| v.combined),
                f.glyphs.len(),
                f.origin.y,
            )
        })
        .collect();
    (total, fragments)
}

#[test]
fn text_combine_upright_combines_across_inline_element_boundaries() {
    let (total, fragments) = boundary_fragments(TextCombineUpright::All, TextCombineUpright::All);
    // "123" is 24px raw at 8px a digit, compressed into one 16px em cell.
    assert!(approx(total, 16.0), "{total}");
    assert_eq!(fragments.len(), 3);
    for (width, combined, glyphs, y) in &fragments {
        assert_eq!(*combined, Some(16.0 / 24.0));
        assert_eq!(*glyphs, 1);
        assert!(approx(*y, fragments[0].3), "{y}");
        assert!(
            *width == 0.0 || approx(*width, 16.0),
            "the last piece advances the cell: {fragments:?}"
        );
    }
    assert!(fragments.iter().filter(|f| f.0 != 0.0).count() == 1);
    // The same declaration on one span produces the same one-em cell.
    let (plain, plain_combined, plain_glyphs) = run_vertical("123", TextCombineUpright::All);
    assert!(approx(plain, total));
    assert_eq!(plain_combined, Some(16.0 / 24.0));
    assert_eq!(plain_glyphs, 3);
}

#[test]
fn text_combine_upright_digits_combines_across_inline_element_boundaries() {
    let (total, fragments) =
        boundary_fragments(TextCombineUpright::Digits3, TextCombineUpright::Digits3);
    assert!(approx(total, 16.0), "{total}");
    assert_eq!(fragments.len(), 3);
    for (_, combined, _, _) in &fragments {
        assert_eq!(*combined, Some(16.0 / 24.0));
    }
    // A run of three digits exceeds `digits` (maximum two), so it stays uncombined.
    let (total, fragments) =
        boundary_fragments(TextCombineUpright::Digits, TextCombineUpright::Digits);
    assert!(approx(total, 24.0), "{total}");
    for (_, combined, _, _) in &fragments {
        assert_eq!(*combined, None);
    }
}

#[test]
fn text_combine_upright_is_ignored_in_horizontal_writing_modes() {
    let mut d = Doc::new();
    let (_, body) = d.html_body();
    let p = d.el(
        body,
        "p",
        text_block(400.0, |s| {
            s.font_size = 16.0;
        }),
    );
    let span = d.el(
        p,
        "span",
        inline_with(|s| {
            s.font_size = 16.0;
            s.text_combine_upright = TextCombineUpright::All;
        }),
    );
    d.text(span, "123");
    let t = d.layout();
    let b = get(&t, p);
    let line = &b.lines[0];
    let total: f32 = line.fragments.iter().map(|f| f.width).sum();
    // No vertical cell: the three characters keep their 24px advance and no combined scale.
    assert!(approx(total, 24.0), "{total}");
    assert!(line.fragments.iter().all(|f| f.vertical.is_none()));
    // A horizontal box (an inline-block) inside a vertical paragraph likewise has no effect,
    // while vertical text in the same paragraph still combines.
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
    d.text(c, "x");
    let h = d.el(
        c,
        "span",
        inline_with(|s| {
            s.display = lode_css::Display::InlineBlock;
            s.writing_mode = WritingMode::HorizontalTb;
            s.font_size = 16.0;
            s.text_combine_upright = TextCombineUpright::All;
        }),
    );
    d.text(h, "123");
    let t = d.layout();
    let b = get(&t, c);
    assert_eq!(b.lines[0].atomics.len(), 1);
    let ib = &b.lines[0].atomics[0].layout;
    let total: f32 = if ib.lines.is_empty() {
        ib.dimensions.content.width
    } else {
        ib.lines[0].fragments.iter().map(|f| f.width).sum()
    };
    assert!(approx(total, 24.0), "horizontal inline-block text: {total}");
    assert!(
        ib.lines
            .iter()
            .flat_map(|l| &l.fragments)
            .all(|f| f.vertical.is_none())
    );
}

#[test]
fn text_combine_upright_cap_applies_to_the_whole_cross_boundary_run() {
    for (count, combined_width) in [(256usize, Some(16.0f32)), (257, None)] {
        let mut d = Doc::new();
        let (_, body) = d.html_body();
        let c = d.el(
            body,
            "div",
            block_with(|s| {
                s.writing_mode = WritingMode::VerticalRl;
                s.width = LPA::Px(120.0);
                s.height = LPA::Px(100_000.0);
                s.font_size = 16.0;
            }),
        );
        for _ in 0..count {
            let span = d.el(
                c,
                "span",
                inline_with(|s| {
                    s.writing_mode = WritingMode::VerticalRl;
                    s.font_size = 16.0;
                    s.text_combine_upright = TextCombineUpright::All;
                }),
            );
            d.text(span, "1");
        }
        let t = d.layout();
        let b = get(&t, c);
        let line = &b.lines[0];
        let total: f32 = line.fragments.iter().map(|f| f.width).sum();
        assert!(total.is_finite());
        if let Some(expected) = combined_width {
            assert!(approx(total, expected), "{count} bytes: {total}");
            assert!(
                line.fragments
                    .iter()
                    .all(|f| f.vertical.as_ref().is_some_and(|v| v.combined.is_some()))
            );
        } else {
            // A longer run stays uncombined: 257 characters at 8px each.
            assert!(approx(total, 257.0 * 8.0), "{count} bytes: {total}");
            assert!(
                line.fragments
                    .iter()
                    .all(|f| f.vertical.as_ref().is_some_and(|v| v.combined.is_none()))
            );
        }
    }
}

#[test]
fn text_combine_upright_does_not_cross_box_spacing_or_horizontal_text() {
    // An inline box with padding takes space and interrupts the combined run: each piece
    // beside it combines on its own.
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
    let outer = d.el(
        c,
        "span",
        inline_with(|s| {
            s.writing_mode = WritingMode::VerticalRl;
            s.font_size = 16.0;
            s.text_combine_upright = TextCombineUpright::All;
        }),
    );
    d.text(outer, "1");
    let padded = d.el(
        outer,
        "span",
        inline_with(|s| {
            s.writing_mode = WritingMode::VerticalRl;
            s.font_size = 16.0;
            s.text_combine_upright = TextCombineUpright::All;
            s.padding.top = LP::Px(4.0);
        }),
    );
    d.text(padded, "2");
    d.text(outer, "3");
    let t = d.layout();
    let b = get(&t, c);
    let total: f32 = b.lines[0].fragments.iter().map(|f| f.width).sum();
    // Three separate em cells (16 each) plus the 4px padding on both sides of the middle span.
    assert!(total >= 48.0, "{total}");
    assert!(total.is_finite());
    for f in &b.lines[0].fragments {
        if let Some(v) = &f.vertical
            && let Some(scale) = v.combined
        {
            // Each piece is a cell of its own, not compressed with its neighbours.
            assert!(approx(scale, 1.0), "scale {scale}");
        }
    }
}

#[test]
fn text_combine_upright_across_inline_boundaries_never_breaks_inside_the_cell() {
    let mut d = Doc::new();
    let (_, body) = d.html_body();
    // The height is the inline size in vertical text: two 16px cells do not fit on one line.
    let c = d.el(
        body,
        "div",
        block_with(|s| {
            s.writing_mode = WritingMode::VerticalRl;
            s.width = LPA::Px(120.0);
            s.height = LPA::Px(20.0);
            s.font_size = 16.0;
        }),
    );
    let style = |s: &mut ComputedStyle| {
        s.writing_mode = WritingMode::VerticalRl;
        s.font_size = 16.0;
        s.text_combine_upright = TextCombineUpright::All;
    };
    d.text(c, "AA ");
    let outer = d.el(c, "span", inline_with(style));
    d.text(outer, "1");
    let inner = d.el(outer, "span", inline_with(style));
    d.text(inner, "2");
    let t = d.layout();
    let b = get(&t, c);
    assert_eq!(b.lines.len(), 2);
    let first: f32 = b.lines[0].fragments.iter().map(|f| f.width).sum();
    let second: f32 = b.lines[1].fragments.iter().map(|f| f.width).sum();
    assert!(approx(first, 16.0), "first line {first}");
    assert!(approx(second, 16.0), "second line {second}");
    let combined: Vec<_> = b.lines[1]
        .fragments
        .iter()
        .filter(|f| f.vertical.as_ref().and_then(|v| v.combined).is_some())
        .collect();
    assert_eq!(combined.len(), 2, "both pieces on the same cell");
    assert!(
        combined
            .iter()
            .all(|f| approx(f.origin.y, combined[0].origin.y))
    );
    assert_eq!(b.lines[1].fragments.len(), 2);
}
