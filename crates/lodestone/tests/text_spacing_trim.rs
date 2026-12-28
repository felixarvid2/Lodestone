//! End to end: the `text-spacing-trim` values through the HTML parser, the cascade and layout
//! with a small test face that advertises the OpenType `halt` feature and fullwidth CJK
//! punctuation (one em per character at 20px; trimming removes half an em).

use lode_layout::{LayoutBox, Size};
use lode_text::FontContext;

/// A minimal TrueType face authored for this test (no third-party data): 1000 units per em,
/// one-em glyphs for `a` and the CJK punctuation the tests use, and a GPOS `halt` feature so
/// that `text-spacing-trim` applies. Built in memory so the test adds no font file.
fn test_font() -> Vec<u8> {
    const CHARS: [Option<u32>; 9] = [
        None,
        Some(0x300C),
        Some(0x300D),
        Some(0x3001),
        Some(0x3002),
        Some(0x30FB),
        Some(0x0061),
        Some(0x3008),
        Some(0x3009),
    ];
    fn u16s(out: &mut Vec<u8>, v: i16) {
        out.extend_from_slice(&v.to_be_bytes());
    }
    fn u32s(out: &mut Vec<u8>, v: u32) {
        out.extend_from_slice(&v.to_be_bytes());
    }
    fn i64s(out: &mut Vec<u8>, v: i64) {
        out.extend_from_slice(&v.to_be_bytes());
    }

    let n = CHARS.len() as u16;
    let mut cmap = Vec::new();
    let mut pairs: Vec<(u32, u16)> = CHARS
        .iter()
        .enumerate()
        .filter_map(|(g, c)| c.map(|c| (c, g as u16)))
        .collect();
    pairs.sort_unstable();
    let mut groups = Vec::new();
    for (c, g) in &pairs {
        u32s(&mut groups, *c);
        u32s(&mut groups, *c);
        u32s(&mut groups, u32::from(*g));
    }
    u16s(&mut cmap, 0);
    u16s(&mut cmap, 1);
    u16s(&mut cmap, 3);
    u16s(&mut cmap, 10);
    u32s(&mut cmap, 12);
    u16s(&mut cmap, 12);
    u16s(&mut cmap, 0);
    u32s(&mut cmap, 16 + groups.len() as u32);
    u32s(&mut cmap, 0);
    u32s(&mut cmap, pairs.len() as u32);
    cmap.extend_from_slice(&groups);

    let mut langsys = Vec::new();
    for v in [0i16, -1, 1, 0] {
        u16s(&mut langsys, v);
    }
    let mut scripts = Vec::new();
    u16s(&mut scripts, 1);
    scripts.extend_from_slice(b"DFLT");
    u16s(&mut scripts, 8);
    u16s(&mut scripts, 4);
    u16s(&mut scripts, 0);
    scripts.extend_from_slice(&langsys);
    let mut features = Vec::new();
    u16s(&mut features, 1);
    features.extend_from_slice(b"halt");
    u16s(&mut features, 8);
    u16s(&mut features, 0);
    u16s(&mut features, 0);
    let feature_offset = (10 + scripts.len()) as i16;
    let lookup_offset = feature_offset + features.len() as i16;
    let mut gpos = Vec::new();
    u16s(&mut gpos, 1);
    u16s(&mut gpos, 0);
    u16s(&mut gpos, 10);
    u16s(&mut gpos, feature_offset);
    u16s(&mut gpos, lookup_offset);
    gpos.extend_from_slice(&scripts);
    gpos.extend_from_slice(&features);
    u16s(&mut gpos, 0);

    let mut records = Vec::new();
    let mut strings = Vec::new();
    for (id, text) in [
        (1u16, "Spacing Trim Test"),
        (2, "Regular"),
        (4, "Spacing Trim Test"),
        (6, "SpacingTrimTest"),
    ] {
        let raw: Vec<u8> = text.encode_utf16().flat_map(|u| u.to_be_bytes()).collect();
        for v in [3u16, 1, 0x409, id] {
            u16s(&mut records, v as i16);
        }
        u16s(&mut records, raw.len() as i16);
        u16s(&mut records, strings.len() as i16);
        strings.extend_from_slice(&raw);
    }
    let mut name = Vec::new();
    u16s(&mut name, 0);
    u16s(&mut name, 4);
    u16s(&mut name, (6 + records.len()) as i16);
    name.extend_from_slice(&records);
    name.extend_from_slice(&strings);

    let mut head = Vec::new();
    for v in [0x10000u32, 0x10000, 0, 0x5F0F3CF5] {
        u32s(&mut head, v);
    }
    for v in [3i16, 1000] {
        u16s(&mut head, v);
    }
    i64s(&mut head, 0);
    i64s(&mut head, 0);
    for v in [0i16, -200, 1000, 800, 0, 8, 2, 0, 0] {
        u16s(&mut head, v);
    }

    let mut hhea = Vec::new();
    u32s(&mut hhea, 0x10000);
    for v in [800i16, -200, 0] {
        u16s(&mut hhea, v);
    }
    u16s(&mut hhea, 2000);
    for v in [0i16, 0, 1000, 1, 0, 0, 0, 0, 0, 0, 0] {
        u16s(&mut hhea, v);
    }
    u16s(&mut hhea, n as i16);

    let mut maxp = Vec::new();
    u32s(&mut maxp, 0x5000);
    u16s(&mut maxp, n as i16);

    let mut hmtx = Vec::new();
    for _ in 0..n {
        u16s(&mut hmtx, 1000);
        u16s(&mut hmtx, 0);
    }

    let mut post = Vec::new();
    u32s(&mut post, 0x30000);
    u32s(&mut post, 0);
    u16s(&mut post, 0);
    u16s(&mut post, 0);
    for _ in 0..5 {
        u32s(&mut post, 0);
    }

    let mut tables: Vec<([u8; 4], Vec<u8>)> = vec![
        (*b"GPOS", gpos),
        (*b"cmap", cmap),
        (*b"head", head),
        (*b"hhea", hhea),
        (*b"hmtx", hmtx),
        (*b"maxp", maxp),
        (*b"name", name),
        (*b"post", post),
    ];
    tables.sort_by_key(|(tag, _)| *tag);
    let mut font = Vec::new();
    u32s(&mut font, 0x10000);
    u16s(&mut font, tables.len() as i16);
    u16s(&mut font, 0);
    u16s(&mut font, 0);
    u16s(&mut font, 0);
    let offset = 12u32 + 16 * tables.len() as u32;
    let mut body = Vec::new();
    for (tag, data) in &tables {
        font.extend_from_slice(tag);
        u32s(&mut font, 0);
        u32s(&mut font, offset + body.len() as u32);
        u32s(&mut font, data.len() as u32);
        body.extend_from_slice(data);
        body.resize((body.len() + 3) & !3, 0);
    }
    font.extend_from_slice(&body);
    font
}

/// The width of each line of the first block, in tree order.
fn line_widths(style: &str, body: &str) -> Vec<f32> {
    let doc = lode_html::parse(&format!("<!DOCTYPE html><body>{body}"));
    let css = format!("p{{margin:0;font:20px 'Spacing Trim Test'}}{style}");
    let author = lode_css::parse_stylesheet(&css, lode_css::Origin::Author);
    let styles = lode_css::compute_styles(&doc, &[lode_css::user_agent_stylesheet(), &author]);
    let fonts = FontContext::with_font_data(vec![test_font()]);
    let tree = lode_layout::layout(
        &doc,
        &styles,
        &fonts,
        Size {
            width: 800.0,
            height: 600.0,
        },
    );
    fn walk(b: &LayoutBox, out: &mut Option<Vec<f32>>) {
        if out.is_none() && !b.lines.is_empty() {
            *out = Some(
                b.lines
                    .iter()
                    .map(|l| l.fragments.iter().map(|f| f.width).sum())
                    .collect(),
            );
        }
        for c in &b.children {
            walk(c, out);
        }
    }
    let mut out = None;
    if let Some(r) = &tree.root {
        walk(r, &mut out);
    }
    out.expect("a line")
}

fn approx(a: f32, b: f32) -> bool {
    (a - b).abs() < 1e-3
}

#[test]
fn trim_both_trim_all_and_punctuation_values_lay_out() {
    let one = |trim: &str, text: &str| {
        let v = line_widths(
            &format!("p{{text-spacing-trim:{trim}}}"),
            &format!("<p>{text}</p>"),
        );
        assert_eq!(v.len(), 1);
        v[0]
    };
    // `normal`: line edges stay full-width.
    assert!(approx(one("normal", "「a"), 40.0));
    assert!(approx(one("normal", "a」"), 40.0));
    // `trim-both`: opening at start and closing at end are half-width.
    assert!(approx(one("trim-both", "「a"), 30.0));
    assert!(approx(one("trim-both", "a」"), 30.0));
    // `trim-all`: every opening, closing and middle dot is half-width everywhere.
    assert!(approx(one("trim-all", "a「a」a"), 80.0));
    assert!(approx(one("trim-all", "a\u{30FB}a"), 50.0));
    // `punctuation`: adjacent pairs only; no line-boundary trimming.
    assert!(approx(one("punctuation", "「」"), 30.0));
    assert!(approx(one("punctuation", "「a"), 40.0));
    assert!(approx(one("punctuation", "a」"), 40.0));
    // `trim-start` only trims the line-start opening; `space-all` trims nothing.
    assert!(approx(one("trim-start", "「a」"), 50.0));
    assert!(approx(one("space-all", "「a」"), 60.0));
}

#[test]
fn trimming_crosses_inline_boundaries_and_forced_breaks() {
    let one = |trim: &str, body: &str| line_widths(&format!("p{{text-spacing-trim:{trim}}}"), body);
    // Adjacent punctuation in different inline boxes is trimmed.
    assert!(approx(one("normal", "<p>「<span>」</span></p>")[0], 30.0));
    assert!(approx(one("normal", "<p><span>」</span>「</p>")[0], 30.0));
    // A forced break starts a new line: trim-start/trim-both trim the next opening,
    // space-first keeps it full-width.
    assert!(approx(one("trim-both", "<p>「a<br>「a</p>")[1], 30.0));
    assert!(approx(one("trim-start", "<p>「a<br>「a</p>")[1], 30.0));
    assert!(approx(one("space-first", "<p>「a<br>「a</p>")[0], 40.0));
    assert!(approx(one("space-first", "<p>「a<br>「a</p>")[1], 40.0));
    // A closing punctuation just before the forced break is trimmed by trim-both.
    assert!(approx(one("trim-both", "<p>a」<br>a「</p>")[0], 30.0));
}

#[test]
fn normal_allow_end_trims_a_closing_punctuation_only_when_the_line_does_not_fit() {
    // Each test-face character is 20px wide. `「a」` is one unbreakable 60px run; trimming its
    // trailing closing punctuation removes 10px.
    let one = |trim: &str, width: f32| {
        let v = line_widths(
            &format!("p{{text-spacing-trim:{trim};width:{width}px}}"),
            "<p>「a」</p>",
        );
        assert_eq!(v.len(), 1, "{trim} {width}");
        v[0]
    };
    // It fits: `normal` keeps both punctuation full-width.
    assert!(approx(one("normal", 60.0), 60.0));
    // At 50px the trailing closing punctuation is trimmed (`allow-end`) so the line fits.
    for trim in ["normal", "space-first"] {
        assert!(approx(one(trim, 50.0), 50.0), "{trim}");
        assert!(approx(one(trim, 60.0), 60.0), "{trim}");
    }
    // `trim-start` always trims the opening punctuation at the line start (50px either way);
    // at 60px the line now fits, so its closing punctuation stays full-width.
    assert!(approx(one("trim-start", 50.0), 50.0));
    assert!(approx(one("trim-start", 60.0), 50.0));
    // `space-all` and `punctuation` keep the line end full-width: the run overflows.
    assert!(approx(one("space-all", 50.0), 60.0));
    assert!(approx(one("punctuation", 50.0), 60.0));
    // `trim-both` trims both punctuation at the line edges even when the run fits.
    assert!(approx(one("trim-both", 60.0), 40.0));
    // Lines separated by a forced break get the same fit trimming.
    let forced = line_widths(
        "p{text-spacing-trim:normal;width:50px}",
        "<p>「a」<br>「a」</p>",
    );
    assert_eq!(forced.len(), 2);
    assert!(approx(forced[0], 50.0) && approx(forced[1], 50.0));
}
