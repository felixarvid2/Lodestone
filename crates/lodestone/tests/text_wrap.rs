//! End to end: `text-wrap` / `text-wrap-mode` / `text-wrap-style` through the HTML parser, the
//! cascade and layout. Line extents are read from the layout tree.

use lode_layout::{LayoutBox, Size};

/// 20px monospace: 12 px per character. "ab" words with one space: n words are 3n - 1 characters.
const BASE: &str = "body{margin:0}.c{width:250px;font:20px/20px monospace}";

fn layout(css: &str, body: &str) -> (lode_dom::Document, lode_layout::LayoutTree) {
    let doc = lode_html::parse(&format!("<!DOCTYPE html><body>{body}"));
    let author = lode_css::parse_stylesheet(&format!("{BASE}{css}"), lode_css::Origin::Author);
    let styles = lode_css::compute_styles(&doc, &[lode_css::user_agent_stylesheet(), &author]);
    let fonts = lode_text::FontContext::with_bundled_fonts();
    let tree = lode_layout::layout(
        &doc,
        &styles,
        &fonts,
        Size {
            width: 800.0,
            height: 600.0,
        },
    )
    // Positions in the layout are parent-relative; these tests assert document px.
    .into_absolute();
    (doc, tree)
}

fn find<'a>(doc: &lode_dom::Document, b: &'a LayoutBox, id: &str) -> Option<&'a LayoutBox> {
    if b.node
        .and_then(|n| doc.element(n))
        .is_some_and(|e| e.id() == Some(id))
    {
        return Some(b);
    }
    b.children.iter().find_map(|c| find(doc, c, id))
}

/// A line's text and horizontal extent `(left, right)`.
#[derive(Debug, Clone, PartialEq)]
struct Line {
    text: String,
    left: f32,
    right: f32,
}

impl Line {
    fn width(&self) -> f32 {
        self.right - self.left
    }
}

/// The lines of the element `a`.
fn lines(css: &str, body: &str) -> Vec<Line> {
    let (doc, tree) = layout(css, body);
    fn collect<'a>(b: &'a LayoutBox, out: &mut Vec<&'a lode_layout::LineBox>) {
        out.extend(&b.lines);
        for c in &b.children {
            collect(c, out);
        }
    }
    let mut found = Vec::new();
    collect(
        find(&doc, tree.root.as_ref().unwrap(), "a").unwrap(),
        &mut found,
    );
    found
        .into_iter()
        .map(|l| Line {
            text: l.fragments.iter().map(|f| f.text.as_ref()).collect(),
            left: l
                .fragments
                .iter()
                .map(|f| f.origin.x)
                .fold(f32::MAX, f32::min),
            right: l
                .fragments
                .iter()
                .map(|f| f.origin.x + f.width)
                .fold(f32::MIN, f32::max),
        })
        .collect()
}

fn ab(n: usize) -> String {
    vec!["ab"; n].join(" ")
}

fn para(style: &str, words: usize) -> String {
    format!("<div class=c id=a style=\"{style}\">{}</div>", ab(words))
}

fn assert_balanced(l: &[Line], count: usize) {
    assert_eq!(l.len(), count, "{l:?}");
    let widest = l.iter().map(Line::width).fold(0.0, f32::max);
    let last = l.last().unwrap().width();
    assert!(
        last >= widest * 0.7,
        "last line {last} much shorter than {widest}: {l:?}"
    );
}

#[test]
fn greedy_wrapping_leaves_a_short_last_line() {
    // 250 px hold 7 words (20 characters = 241 px): 15 words wrap as 7, 7, 1.
    let l = lines("", &para("", 15));
    assert_eq!(l.len(), 3, "{l:?}");
    assert_eq!(&*l[2].text, "ab");
}

#[test]
fn balance_keeps_the_line_count_and_evens_out_the_lines() {
    // 15 words: greedy is 7, 7, 1; balanced is 5, 5, 5 (14 characters = 168 px).
    let plain = lines("", &para("", 15));
    let bal = lines("", &para("text-wrap: balance", 15));
    assert_eq!(plain.len(), 3);
    assert_eq!(bal.len(), 3);
    assert!(plain[2].width() < 30.0, "{plain:?}");
    assert_balanced(&bal, 3);
    assert_eq!(bal[0].text, ab(5));
    assert_eq!(bal[1].text, ab(5));
    assert_eq!(bal[2].text, ab(5));
    // The width is found to within 1/4096 of the block: the lines are not wider than needed.
    assert!(bal[0].width() <= 168.0 + 1.0, "{bal:?}");
}

#[test]
fn balance_works_through_the_longhand_and_inheritance() {
    let bal = lines("", &para("text-wrap-style: balance", 15));
    assert_balanced(&bal, 3);
    // Inherited from the parent into an anonymous block / inline content.
    let body = format!(
        "<section style=\"text-wrap:balance\"><div class=c id=a>{}</div></section>",
        ab(15)
    );
    assert_balanced(&lines("", &body), 3);
    // `text-wrap: wrap` on the child switches it off again.
    let body = format!(
        "<section style=\"text-wrap:balance\"><div class=c id=a style=\"text-wrap:wrap\">{}</div></section>",
        ab(15)
    );
    assert_eq!(lines("", &body)[2].text, "ab");
}

#[test]
fn balance_aligns_within_the_full_width() {
    // The balanced lines are 14 characters (168 px) wide in a 250 px block.
    let right = lines("", &para("text-wrap:balance;text-align:right", 15));
    for l in &right {
        assert!((l.right - 250.0).abs() < 0.5, "{right:?}");
    }
    assert_balanced(&right, 3);
    let center = lines("", &para("text-wrap:balance;text-align:center", 15));
    assert!(
        (center[0].left - (250.0 - 168.0) / 2.0).abs() < 0.5,
        "{center:?}"
    );
    assert_balanced(&center, 3);
    let left = lines("", &para("text-wrap:balance", 15));
    assert!(left.iter().all(|l| l.left == 0.0));
}

#[test]
fn balance_in_a_right_to_left_block_is_flush_right() {
    let l = lines("", &para("text-wrap:balance;direction:rtl", 15));
    assert_balanced(&l, 3);
    for line in &l {
        assert!((line.right - 250.0).abs() < 0.5, "{l:?}");
    }
}

#[test]
fn balance_applies_up_to_six_lines_and_not_beyond() {
    // 36 words: greedy 7,7,7,7,7,1 (six lines); balanced 6 each (17 characters = 204 px).
    let plain = lines("", &para("", 36));
    assert_eq!(plain.len(), 6);
    let bal = lines("", &para("text-wrap:balance", 36));
    assert_balanced(&bal, 6);
    assert!(bal.iter().all(|l| l.width() <= 204.0 + 1.0), "{bal:?}");
    // 43 words need seven lines: over the cap the layout is the unbalanced one.
    let plain = lines("", &para("", 43));
    assert_eq!(plain.len(), 7);
    assert_eq!(lines("", &para("text-wrap:balance", 43)), plain);
    // A single line has nothing to balance.
    assert_eq!(
        lines("", &para("text-wrap:balance", 3)),
        lines("", &para("", 3))
    );
}

#[test]
fn balance_stops_at_a_forced_break() {
    // Two paragraphs: 15 words, <br>, 15 words. The first is balanced, the second is filled (as in
    // Chromium).
    let body = format!(
        "<div class=c id=a style=\"text-wrap:balance\">{}<br>{}</div>",
        ab(15),
        ab(15)
    );
    let l = lines("", &body);
    assert_eq!(l.len(), 6, "{l:?}");
    assert_eq!(
        l.iter().map(|x| x.text.clone()).collect::<Vec<_>>(),
        vec![ab(5), ab(5), ab(5), ab(7), ab(7), ab(1)]
    );
}

#[test]
fn balance_beside_a_float_stays_in_the_shortened_range() {
    // A 50 px float on the left leaves 200 px: greedy 5, 5, 1 words; balanced 4, 4, 3.
    let body = format!(
        "<div class=c id=a style=\"text-wrap:balance\"><div style=\"float:left;width:50px;\
         height:1000px\"></div>{}</div>",
        ab(11)
    );
    let l = lines("", &body);
    assert_balanced(&l, 3);
    for line in &l {
        assert!(
            line.left >= 50.0 - 0.01 && line.right <= 250.0 + 0.01,
            "{l:?}"
        );
    }
    let plain = lines(
        "",
        &format!(
            "<div class=c id=a><div style=\"float:left;width:50px;height:1000px\"></div>{}</div>",
            ab(11)
        ),
    );
    assert_eq!(plain.len(), 3);
    assert!(plain[2].width() < 30.0, "{plain:?}");
}

#[test]
fn balance_uses_the_full_alignment_width_and_counts_atomic_inlines() {
    let plain = lines("", &para("text-align:justify", 15));
    let bal = lines("", &para("text-wrap:balance;text-align:justify", 15));
    assert_eq!(bal.len(), plain.len());
    assert_eq!(bal[0].text, ab(5));
    assert!((bal[0].width() - 250.).abs() < 0.5);
    let body = |style: &str| {
        format!(
            "<div class=c id=a style=\"{style}\">{} <span style=\"display:inline-block\">x</span></div>",
            ab(15)
        )
    };
    let bal = lines("", &body("text-wrap:balance"));
    let plain = lines("", &body(""));
    assert_eq!(bal.len(), plain.len());
    assert!(bal[0].text.len() < plain[0].text.len(), "{bal:?}");
    assert!(bal.last().unwrap().text.len() > plain.last().unwrap().text.len());
}

#[test]
fn balance_with_nowrap_is_one_line() {
    let l = lines("", &para("text-wrap:nowrap balance", 15));
    assert_eq!(l.len(), 1);
    let l = lines("", &para("white-space:nowrap;text-wrap-style:balance", 15));
    assert_eq!(l.len(), 1);
}

#[test]
fn nowrap_keeps_everything_on_one_line() {
    assert_eq!(lines("", &para("text-wrap: nowrap", 15)).len(), 1);
    assert_eq!(lines("", &para("text-wrap-mode: nowrap", 15)).len(), 1);
    assert_eq!(lines("", &para("white-space: nowrap", 15)).len(), 1);
    // The line overflows the 250 px block.
    let l = lines("", &para("text-wrap: nowrap", 15));
    assert!(l[0].width() > 250.0);
    // Inherited into inline content.
    let body = format!(
        "<div class=c id=a style=\"text-wrap:nowrap\"><span>{}</span></div>",
        ab(15)
    );
    assert_eq!(lines("", &body).len(), 1);
}

#[test]
fn white_space_and_text_wrap_mode_interact_as_in_text_4() {
    // `white-space: nowrap` collapses and does not wrap; `text-wrap-mode: wrap` after it wraps
    // again while the spaces still collapse.
    let text = "ab   ab   ab   ab   ab   ab   ab   ab   ab   ab";
    let body = |style: &str| format!("<div class=c id=a style=\"{style}\">{text}</div>");
    assert_eq!(lines("", &body("white-space:nowrap")).len(), 1);
    let l = lines("", &body("white-space:nowrap;text-wrap-mode:wrap"));
    assert!(l.len() > 1, "{l:?}");
    assert!(l.iter().all(|x| !x.text.contains("  ")), "{l:?}");
    // `pre-wrap` preserves spaces; `text-wrap-mode: nowrap` stops it wrapping.
    let l = lines("", &body("white-space:pre-wrap"));
    assert!(l.len() > 1);
    let l = lines("", &body("white-space:pre-wrap;text-wrap-mode:nowrap"));
    assert_eq!(l.len(), 1);
    assert!(l[0].text.contains("ab   ab"), "{l:?}");
    // `pre` is `nowrap` for wrapping but keeps the spaces; a later `text-wrap-mode: wrap` wraps.
    let l = lines("", &body("white-space:pre;text-wrap-mode:wrap"));
    assert!(l.len() > 1, "{l:?}");
    assert!(l[0].text.contains("ab   ab"), "{l:?}");
    // A later `white-space` resets the mode.
    let l = lines("", &body("text-wrap-mode:nowrap;white-space:normal"));
    assert!(l.len() > 1);
    // The initial `text-wrap: wrap` after `white-space: nowrap` wraps too.
    let l = lines("", &body("white-space:nowrap;text-wrap:wrap"));
    assert!(l.len() > 1);
}

#[test]
fn invalid_values_leave_the_wrapping_alone() {
    for bad in [
        "text-wrap:nonsense",
        "text-wrap-mode:balance",
        "text-wrap:pretty stable",
        "text-wrap-style:nonsense",
    ] {
        let l = lines("", &para(bad, 15));
        assert_eq!(l.len(), 3, "{bad}");
        assert_eq!(&*l[2].text, "ab", "{bad}");
    }
    // An invalid declaration after a valid one does not undo it.
    assert_balanced(
        &lines("", &para("text-wrap:balance;text-wrap:nonsense", 15)),
        3,
    );
}

#[test]
fn pretty_lengthens_the_last_line() {
    // 15 words: greedy is 7, 7, 1 (24 px on the last line, under a quarter of 250 px). Moving
    // the word before it down gives 7, 6, 2 (60 px, still short), and one more 7, 5, 3 (96 px).
    let plain = lines("", &para("", 15));
    let pretty = lines("", &para("text-wrap: pretty", 15));
    assert_eq!(plain.len(), 3);
    assert_eq!(pretty.len(), 3, "{pretty:?}");
    assert_eq!(plain[2].text, "ab");
    assert_eq!(pretty[0].text, ab(7));
    assert_eq!(pretty[1].text, ab(5));
    assert_eq!(pretty[2].text, ab(3));
    assert!(pretty[2].width() >= 250.0 / 4.0, "{pretty:?}");
    assert!(pretty[2].width() < 250.0 / 4.0 + 48.0, "{pretty:?}");
    // 8 words: greedy 7, 1; one word down is 6, 2 (60 px, still short), two 5, 3 (96 px).
    let plain = lines("", &para("", 8));
    assert_eq!(plain.len(), 2);
    assert_eq!(&*plain[1].text, "ab");
    let pretty = lines("", &para("text-wrap: pretty", 8));
    assert_eq!(pretty.len(), 2, "{pretty:?}");
    assert_eq!(pretty[0].text, ab(5));
    assert_eq!(pretty[1].text, ab(3));
}

#[test]
fn pretty_counts_atomic_inlines_and_skips_nowrap() {
    let body = |style: &str| {
        format!(
            "<div class=c id=a style=\"{style}\">{} <span style=\"display:inline-block\">x</span></div>",
            ab(15)
        )
    };
    let pretty = lines("", &body("text-wrap:pretty"));
    let plain = lines("", &body(""));
    assert_eq!(pretty.len(), plain.len());
    assert!(
        pretty.last().unwrap().text.len() > plain.last().unwrap().text.len(),
        "{pretty:?}"
    );
    assert_eq!(lines("", &para("text-wrap:nowrap pretty", 15)).len(), 1);
}

#[test]
fn pretty_leaves_a_long_last_line_alone() {
    // 10 words: greedy 7, 3 (96 px, a quarter of 250 px is 62.5) needs no words.
    let plain = lines("", &para("", 10));
    assert_eq!(plain.len(), 2);
    assert!(plain[1].width() >= 250.0 / 4.0);
    assert_eq!(lines("", &para("text-wrap: pretty", 10)), plain);
    // A single line is already everything there is.
    assert_eq!(
        lines("", &para("text-wrap: pretty", 3)),
        lines("", &para("", 3))
    );
}

#[test]
fn pretty_applies_up_to_sixteen_lines() {
    // 15 lines of 7 words and 1: greedy 16 lines with 24 px on the last line; the words move
    // down to 3 of them (96 px).
    let plain = lines("", &para("", 106));
    assert_eq!(plain.len(), 16);
    assert_eq!(&*plain[15].text, "ab");
    let pretty = lines("", &para("text-wrap: pretty", 106));
    assert_eq!(pretty.len(), 16, "{pretty:?}");
    assert_eq!(&*pretty[15].text, ab(3));
    // 17 lines are over the cap: the layout stays the greedy one.
    let plain = lines("", &para("", 113));
    assert_eq!(plain.len(), 17);
    assert_eq!(&*plain[16].text, "ab");
    assert_eq!(lines("", &para("text-wrap: pretty", 113)), plain);
}

#[test]
fn pretty_does_not_move_words_across_a_forced_break() {
    // The last line ("ab" after the <br>) is short, but the words before a forced break are
    // another paragraph: nothing moves down across the break.
    let body = |style: &str| format!("<div class=c id=a style=\"{style}\">{}<br>ab</div>", ab(15));
    let plain = lines("", &body(""));
    assert_eq!(plain.len(), 4, "{plain:?}");
    assert_eq!(&*plain[3].text, "ab");
    assert_eq!(lines("", &body("text-wrap: pretty")), plain);
}

#[test]
fn pretty_works_up_to_a_trailing_forced_break() {
    // "15 words<br>": the line before the forced break is the last line of the block, and its
    // words move down as they do without the <br> (a forced break only ends the line).
    let body = format!(
        "<div class=c id=a style=\"text-wrap:pretty\">{}<br></div>",
        ab(15)
    );
    let l = lines("", &body);
    assert_eq!(l.len(), 3, "{l:?}");
    assert_eq!(l[2].text, ab(3));
}

#[test]
fn pretty_works_through_the_longhand_and_inheritance() {
    let pretty = lines("", &para("text-wrap-style: pretty", 15));
    assert_eq!(pretty[2].text, ab(3));
    // Inherited from the parent into an anonymous block / inline content.
    let body = format!(
        "<section style=\"text-wrap-style:pretty\"><div class=c id=a>{}</div></section>",
        ab(15)
    );
    assert_eq!(lines("", &body)[2].text, ab(3));
    // `text-wrap: wrap` on the child switches it off again.
    let body = format!(
        "<section style=\"text-wrap:pretty\"><div class=c id=a style=\"text-wrap:wrap\">{}</div></section>",
        ab(15)
    );
    assert_eq!(&*lines("", &body)[2].text, "ab");
}

#[test]
fn stable_wraps_like_auto() {
    // `stable` is a hint against re-flowing a rendered block; the engine never re-flows, so it
    // lays out as `auto` (and not as `pretty` or `balance`).
    let plain = lines("", &para("", 15));
    assert_eq!(lines("", &para("text-wrap: stable", 15)), plain);
    assert_eq!(lines("", &para("text-wrap-style: stable", 15)), plain);
    // The shorthand takes the mode too: `nowrap` keeps everything on one line.
    assert_eq!(lines("", &para("text-wrap: nowrap stable", 15)).len(), 1);
}

#[test]
fn pretty_keeps_the_middle_lines_justified() {
    // The line before the last one stays a justified middle line (not a `text-align-last` one).
    let l = lines("", &para("text-wrap:pretty;text-align:justify", 15));
    assert_eq!(l.len(), 3, "{l:?}");
    assert_eq!(l[1].text, ab(5));
    assert!((l[1].width() - 250.0).abs() < 0.5, "{l:?}");
    assert_eq!(l[2].text, ab(3));
}

#[test]
fn stable_last_word_edit_keeps_the_earlier_breaks() {
    let before = lines("", &para("text-wrap:stable", 15));
    let after = lines(
        "",
        &para("text-wrap:stable", 15).replace("ab</div>", "ac</div>"),
    );
    assert!(before.len() > 1);
    assert_eq!(before.len(), after.len());
    assert_ne!(before.last().unwrap().text, after.last().unwrap().text);
    assert_eq!(before[..before.len() - 1], after[..after.len() - 1]);
}
