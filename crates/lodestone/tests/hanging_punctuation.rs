//! End to end: `hanging-punctuation` through the HTML parser, the cascade and layout. Glyph
//! positions and fragment widths are read from the layout tree (`f.origin.x` and `f.width`).

use lode_layout::{LayoutBox, Size};

const CSS: &str = "body{margin:0}div{width:100px;font:20px monospace}";

fn layout_tree(css: &str, body: &str) -> lode_layout::LayoutTree {
    let doc = lode_html::parse(&format!("<!DOCTYPE html><body>{body}"));
    let author = lode_css::parse_stylesheet(css, lode_css::Origin::Author);
    let styles = lode_css::compute_styles(&doc, &[lode_css::user_agent_stylesheet(), &author]);
    let fonts = lode_text::FontContext::with_bundled_fonts();
    lode_layout::layout(
        &doc,
        &styles,
        &fonts,
        Size {
            width: 800.0,
            height: 600.0,
        },
    )
    .into_absolute()
}

/// `(text, x, width)` of every fragment of every line, in tree order.
#[derive(Debug, Clone, PartialEq)]
struct Frag {
    text: String,
    x: f32,
    width: f32,
}

fn lines(css: &str, body: &str) -> Vec<Vec<Frag>> {
    fn walk(b: &LayoutBox, out: &mut Vec<Vec<Frag>>) {
        for l in &b.lines {
            out.push(
                l.fragments
                    .iter()
                    .map(|f| Frag {
                        text: f.text.to_string(),
                        x: f.origin.x,
                        width: f.width,
                    })
                    .collect(),
            );
        }
        for c in &b.children {
            walk(c, out);
        }
    }
    let mut out = Vec::new();
    if let Some(r) = &layout_tree(css, body).root {
        walk(r, &mut out);
    }
    out
}

/// 20px monospace is about 12.04px per character (48.16 for four).
const EM: f32 = 12.041_016;

fn assert_frags(l: &[Frag], want: &[(&str, f32, f32)]) {
    assert_eq!(l.len(), want.len(), "{l:?}");
    for (f, (text, x, width)) in l.iter().zip(want) {
        assert_frag(f, text, *x, *width);
    }
}

fn close(a: f32, b: f32) -> bool {
    (a - b).abs() < 0.5
}

fn assert_frag(f: &Frag, text: &str, x: f32, width: f32) {
    assert_eq!(f.text, text, "{f:?}");
    assert!(close(f.x, x), "{f:?}: x != {x}");
    assert!(close(f.width, width), "{f:?}: width != {width}");
}

#[test]
fn first_hangs_an_opening_bracket_before_the_line() {
    // The bracket is not part of the line's width, so it is drawn 12px before the line's
    // start; the text after it starts at the line's start, as without hanging.
    let l = lines(
        &format!("{CSS}div{{hanging-punctuation:first}}"),
        "<div>(abc</div>",
    );
    assert_eq!(l.len(), 1);
    let f = &l[0];
    assert_eq!(f.len(), 2, "{f:?}");
    assert_frag(&f[0], "(", -EM, EM);
    assert_frag(&f[1], "abc", 0.0, 3.0 * EM);
}

#[test]
fn without_first_the_bracket_takes_width() {
    let l = lines(CSS, "<div>(abc</div>");
    assert_eq!(l.len(), 1);
    assert_frags(&l[0], &[("(abc", 0.0, 4.0 * EM)]);
}

#[test]
fn first_applies_to_the_first_line_only() {
    // The second line starts with a bracket too (after the soft wrap), but only the block's
    // first formatted line hangs.
    let l = lines(
        &format!("{CSS}div{{hanging-punctuation:first}}"),
        "<div>abc (defg</div>",
    );
    assert_eq!(l.len(), 2, "{l:?}");
    assert_frags(&l[0], &[("abc", 0.0, 3.0 * EM)]);
    assert_frags(&l[1], &[("(defg", 0.0, 5.0 * EM)]);
}

#[test]
fn first_does_not_hang_mid_line_punctuation() {
    let l = lines(
        &format!("{CSS}div{{hanging-punctuation:first}}"),
        "<div>a(b</div>",
    );
    assert_frags(&l[0], &[("a(b", 0.0, 3.0 * EM)]);
}

#[test]
fn first_is_not_measured_for_fitting() {
    // "(abc defg": the bracket's 12px do not count, so " defg" fits the 100px line and
    // the text stays on one line.
    let l = lines(
        &format!("{CSS}div{{hanging-punctuation:first}}"),
        "<div>(abc defg</div>",
    );
    assert_eq!(l.len(), 1, "{l:?}");
    // Without the bracket hanging the line breaks before "defg".
    let l = lines(CSS, "<div>(abc defg</div>");
    assert_eq!(l.len(), 2, "{l:?}");
}

#[test]
fn first_hangs_an_ideographic_space_and_quotes() {
    for (text, tail) in [
        ("\u{3000}abc", "abc"),
        ("\u{201C}abc", "abc"),
        ("\u{00AB}abc", "abc"),
        ("\"abc", "abc"),
        ("'abc", "abc"),
    ] {
        let l = lines(
            &format!("{CSS}div{{hanging-punctuation:first}}"),
            &format!("<div>{text}</div>"),
        );
        assert_eq!(l.len(), 1, "{text:?}");
        let f = &l[0];
        assert_eq!(f.len(), 2, "{text:?}: {f:?}");
        let head = &text[..text.chars().next().unwrap().len_utf8()];
        // The ideographic space is one em wide, the brackets and quotes as wide as a digit.
        let width = if head == "\u{3000}" { 20.0 } else { EM };
        assert_frag(&f[0], head, -width, width);
        assert_frag(&f[1], tail, 0.0, 3.0 * EM);
    }
}

#[test]
fn a_border_or_padding_before_the_punctuation_prevents_the_hang() {
    let l = lines(
        &format!("{CSS}div{{hanging-punctuation:first}}"),
        "<div><span style='padding-left:2px'>(</span>abc</div>",
    );
    assert_eq!(l.len(), 1);
    // One fragment of the bracket and one of the text: neither moves before the line.
    let bracket = &l[0][0];
    assert_eq!(bracket.text, "(");
    assert!(bracket.x >= 0.0, "{bracket:?}");
}

#[test]
fn last_hangs_a_closing_quote_past_the_line_end() {
    // A centred line of 8 characters plus the closing quote: the quote is not measured, so
    // the 8 characters are centred and the quote hangs past the line's end.
    let css = format!("{CSS}div{{text-align:center;hanging-punctuation:last}}");
    let l = lines(&css, "<div>abcdefgh\u{201D}</div>");
    assert_eq!(l.len(), 1, "{l:?}");
    let f = &l[0];
    assert_eq!(f.len(), 2, "{f:?}");
    let start = (100.0 - 8.0 * EM) / 2.0;
    assert_frag(&f[0], "abcdefgh", start, 8.0 * EM);
    assert_frag(&f[1], "\u{201D}", start + 8.0 * EM, EM);
    assert!(f[1].x + f[1].width > 100.0);
}

#[test]
fn without_last_the_quote_is_measured() {
    let css = format!("{CSS}div{{text-align:center}}");
    let l = lines(&css, "<div>abc\u{201D}</div>");
    // Four characters, centred, as one piece.
    assert_frags(
        &l[0],
        &[("abc\u{201D}", (100.0 - 4.0 * EM) / 2.0, 4.0 * EM)],
    );
}

#[test]
fn last_applies_to_the_last_line_only() {
    let css = format!("{CSS}div{{text-align:right;hanging-punctuation:last}}");
    let l = lines(&css, "<div>abc\u{201D} defg</div>");
    assert_eq!(l.len(), 2, "{l:?}");
    // The first line ends in a closing quote, but it is not the block's last line.
    assert_frags(&l[0], &[("abc\u{201D}", 100.0 - 4.0 * EM, 4.0 * EM)]);
    // The last line ends in a letter: nothing hangs there either.
    assert_frags(&l[1], &[("defg", 100.0 - 4.0 * EM, 4.0 * EM)]);
}

#[test]
fn force_end_hangs_a_comma_at_a_line_end() {
    let css = format!("{CSS}div{{hanging-punctuation:force-end}}");
    let l = lines(&css, "<div>abc, defgh</div>");
    assert_eq!(l.len(), 2, "{l:?}");
    // The comma is split off and follows the text (at the line's end, inside a line with
    // slack); it is not part of the line's width.
    let f = &l[0];
    assert_eq!(f.len(), 2, "{f:?}");
    assert_frag(&f[0], "abc", 0.0, 3.0 * EM);
    assert_frag(&f[1], ",", 3.0 * EM, EM);
    assert_frags(&l[1], &[("defgh", 0.0, 5.0 * EM)]);
}

#[test]
fn without_force_end_the_comma_stays_in_the_text() {
    let l = lines(CSS, "<div>abc, defgh</div>");
    assert_eq!(l.len(), 2);
    assert_frags(&l[0], &[("abc,", 0.0, 4.0 * EM)]);
}

#[test]
fn allow_end_hangs_only_when_the_line_overflows() {
    // "abcdefghij," is 11 characters: the line overflows, so the comma hangs.
    let css = format!("{CSS}div{{hanging-punctuation:allow-end}}");
    // A block of 100px holds 8 characters: the 11 do not fit.
    let l = lines(&css, "<div>abcdefghij,</div>");
    let f = &l[0];
    assert_eq!(f.len(), 2, "{f:?}");
    assert_frag(&f[0], "abcdefghij", 0.0, 10.0 * EM);
    assert_frag(&f[1], ",", 10.0 * EM, EM);
    // A line that fits is left alone.
    let l = lines(&css, "<div>abc,</div>");
    assert_frags(&l[0], &[("abc,", 0.0, 4.0 * EM)]);
}

#[test]
fn hanging_punctuation_is_inherited() {
    let css = format!("{CSS}div{{hanging-punctuation:first}}");
    let l = lines(&css, "<div><span>(abc</span></div>");
    assert_eq!(l.len(), 1);
    let f = &l[0];
    assert_eq!(f.len(), 2, "{f:?}");
    assert_frag(&f[0], "(", -EM, EM);
    assert_frag(&f[1], "abc", 0.0, 3.0 * EM);
}

#[test]
fn a_right_to_left_line_does_not_hang() {
    // Documented deviation: hanging punctuation applies to left-to-right lines only.
    let css = format!("{CSS}div{{direction:rtl;hanging-punctuation:first last}}");
    let l = lines(&css, "<div>(abc</div>");
    assert_eq!(l.len(), 1);
    // Nothing hangs: the bracket takes its width at the right end, the text before it.
    assert_frags(
        &l[0],
        &[("(", 100.0 - EM, EM), ("abc", 100.0 - 4.0 * EM, 3.0 * EM)],
    );
}
