//! `initial-letter` drop caps on `::first-letter` (CSS Inline Layout 3 §3.1).
//!
//! Fake metrics at 16px: 8px per character, ascent 12.8, descent 3.2, line gap 3.2 (a line is
//! 19.2px tall; the baseline is 14.4px below the line top). The cap's content height is scaled
//! to `size` lines of the block's `line-height`; its top is `(sink - size)` lines from the
//! block's top, so `sink` following lines are shortened like a left float.

use super::*;

fn drop_doc(css: &str, text: &str) -> (Doc, NodeId) {
    let mut d = Doc::new();
    let (_, body) = d.html_body();
    let p = d.el(body, "p", ComputedStyle::default());
    d.text(p, text);
    let ua = lode_css::user_agent_stylesheet();
    let author = lode_css::parse_stylesheet(css, lode_css::Origin::Author);
    d.styles = lode_css::compute_styles(&d.doc, &[ua, &author]);
    (d, p)
}

const TEXT: &str = "H一二三四五六七八九十甲乙丙丁戊己庚辛壬癸子丑寅卯辰";
const CSS: &str = "body{margin:0}p{margin:0;width:100px}p::first-letter{initial-letter:2}";

fn approx_eq(a: f32, b: f32) -> bool {
    (a - b).abs() < 1e-3
}

#[test]
fn drop_cap_spans_two_lines_and_shortens_them() {
    let (d, p) = drop_doc(CSS, TEXT);
    let t = d.layout();
    let pb = get(&t, p);
    assert_eq!(pb.lines.len(), 3);
    // Line 1 and line 2 are shortened by the 19.2px cap advance; line 3 is not.
    let letter = &pb.lines[0].fragments[0];
    assert_eq!(letter.text.as_ref(), "H");
    assert!(approx_eq(letter.font_size, 38.4), "{}", letter.font_size);
    assert!(approx_eq(letter.width, 19.2), "{}", letter.width);
    assert!(approx_eq(letter.origin.x, 0.0), "{}", letter.origin.x);
    // The cap's top is the first line's top; its baseline is its scaled ascent (30.72).
    assert!(approx_eq(letter.origin.y, 30.72), "{}", letter.origin.y);
    // The line box keeps the normal 19.2px height and 14.4px baseline.
    assert!(approx_eq(pb.lines[0].rect.height, 19.2));
    assert!(approx_eq(pb.lines[0].baseline, 14.4));
    assert!(approx_eq(pb.lines[1].fragments[0].origin.x, 19.2));
    assert!(approx_eq(pb.lines[2].fragments[0].origin.x, 0.0));
    // The block height is the three lines, not grown by the cap.
    assert!(
        approx_eq(pb.dimensions.content.height, 57.6),
        "{}",
        pb.dimensions.content.height
    );
}

#[test]
fn drop_cap_sink_shortens_only_that_many_lines() {
    // size 3, sink 2: the cap is one line above the block top.
    let (d, p) = drop_doc(
        "body{margin:0}p{margin:0;width:100px}p::first-letter{initial-letter:3 2}",
        TEXT,
    );
    let t = d.layout();
    let pb = get(&t, p);
    assert!(pb.lines.len() >= 3);
    let letter = &pb.lines[0].fragments[0];
    // 3 lines tall: font size 57.6, advance 28.8; top at -19.2, baseline 26.88.
    assert!(approx_eq(letter.font_size, 57.6), "{}", letter.font_size);
    assert!(approx_eq(letter.width, 28.8), "{}", letter.width);
    assert!(approx_eq(letter.origin.y, 26.88), "{}", letter.origin.y);
    assert!(approx_eq(pb.lines[1].fragments[0].origin.x, 28.8));
    assert!(approx_eq(pb.lines[2].fragments[0].origin.x, 0.0));
}

#[test]
fn fractional_size_defaults_the_sink_to_its_ceiling() {
    // 1.5 lines, sink 2: the cap is 28.8px high and shortens lines 1 and 2.
    let (d, p) = drop_doc(
        "body{margin:0}p{margin:0;width:100px}p::first-letter{initial-letter:1.5}",
        TEXT,
    );
    let t = d.layout();
    let pb = get(&t, p);
    let letter = &pb.lines[0].fragments[0];
    assert!(approx_eq(letter.font_size, 28.8), "{}", letter.font_size);
    assert!(approx_eq(letter.width, 14.4), "{}", letter.width);
    // Top at 0.5 line below the block top (9.6), baseline 9.6 + 0.8 * 28.8 = 32.64.
    assert!(approx_eq(letter.origin.y, 32.64), "{}", letter.origin.y);
    assert!(approx_eq(pb.lines[1].fragments[0].origin.x, 14.4));
    assert!(approx_eq(pb.lines[2].fragments[0].origin.x, 0.0));
}

#[test]
fn normal_or_no_rule_is_not_a_drop_cap() {
    for css in [
        "body{margin:0}p{margin:0;width:100px}p::first-letter{initial-letter:normal}",
        "body{margin:0}p{margin:0;width:100px}",
    ] {
        let (d, p) = drop_doc(css, TEXT);
        let t = d.layout();
        let pb = get(&t, p);
        let letter = &pb.lines[0].fragments[0];
        assert!(approx_eq(letter.font_size, 16.0));
        assert!(approx_eq(pb.lines[1].fragments[0].origin.x, 0.0));
    }
}

#[test]
fn a_short_block_does_not_grow_to_contain_the_cap() {
    let (d, p) = drop_doc(
        "body{margin:0}p{margin:0;width:100px}p::first-letter{initial-letter:5}",
        "H",
    );
    let t = d.layout();
    let pb = get(&t, p);
    assert_eq!(pb.lines.len(), 1);
    assert!(approx_eq(pb.dimensions.content.height, 19.2));
    let letter = &pb.lines[0].fragments[0];
    assert!(approx_eq(letter.font_size, 96.0), "{}", letter.font_size);
    assert!(approx_eq(letter.origin.y, 76.8), "{}", letter.origin.y);
}
