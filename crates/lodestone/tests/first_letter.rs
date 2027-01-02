//! End to end: `::first-letter` through the HTML parser, the cascade, layout and paint. Fragment
//! texts and sizes are read from the layout tree; colours from the rendered frame.

use lode_layout::{LayoutBox, Size};
use lodestone::{AllowAll, Engine, EngineConfig, Frame, Url, ViewConfig};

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
}

/// `(text, font size, width)` of every fragment of the page, in tree order.
fn frags(css: &str, body: &str) -> Vec<(String, f32, f32)> {
    fn walk(b: &LayoutBox, out: &mut Vec<(String, f32, f32)>) {
        for l in &b.lines {
            for f in &l.fragments {
                out.push((f.text.to_string(), f.font_size, f.width));
            }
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

fn texts(css: &str, body: &str) -> Vec<String> {
    frags(css, body).into_iter().map(|f| f.0).collect()
}

/// `(text, font size)` pairs.
fn sized(css: &str, body: &str) -> Vec<(String, f32)> {
    frags(css, body).into_iter().map(|f| (f.0, f.1)).collect()
}

const BIG: &str = "body{margin:0}p{margin:0}p::first-letter{font-size:40px}";

#[test]
fn the_first_letter_is_its_own_larger_fragment() {
    let f = frags(BIG, "<p>Hello world</p>");
    assert_eq!(f.len(), 2, "{f:?}");
    assert_eq!((f[0].0.as_str(), f[0].1), ("H", 40.0));
    assert_eq!((f[1].0.as_str(), f[1].1), ("ello world", 16.0));
    // The letter is wider than the same letter at 16px.
    let plain = frags("body{margin:0}p{margin:0}", "<p>H</p>");
    assert!(f[0].2 > plain[0].2 * 2.0, "{} vs {}", f[0].2, plain[0].2);
}

#[test]
fn the_legacy_single_colon_form_works() {
    let f = frags("p:first-letter{font-size:40px}", "<p>Hello</p>");
    assert_eq!((f[0].0.as_str(), f[0].1), ("H", 40.0));
}

#[test]
fn no_rule_no_split() {
    assert_eq!(texts("", "<p>Hello</p>"), ["Hello"]);
}

#[test]
fn punctuation_goes_with_the_letter() {
    assert_eq!(texts(BIG, "<p>\"Hello\"</p>"), ["\"H", "ello\""]);
    assert_eq!(texts(BIG, "<p>A. B</p>"), ["A.", " B"]);
    assert_eq!(
        texts(BIG, "<p>\u{201C}\u{BF}Hi</p>"),
        ["\u{201C}\u{BF}H", "i"]
    );
    // Digits count as the letter.
    assert_eq!(texts(BIG, "<p>1984</p>"), ["1", "984"]);
}

#[test]
fn preceding_white_space_is_skipped() {
    assert_eq!(texts(BIG, "<p>\n   Hello</p>"), ["H", "ello"]);
    assert_eq!(texts(BIG, "<p> <b>Hello</b></p>"), ["H", "ello"]);
}

#[test]
fn punctuation_alone_has_no_first_letter() {
    assert_eq!(texts(BIG, "<p>...</p>"), ["..."]);
    // A space between preceding punctuation and the letter is an intervening typographic space
    // (Zs), so it belongs to the first-letter text (CSS Pseudo-Elements 4 §2.2).
    assert_eq!(texts(BIG, "<p>\" Hello</p>"), ["\" H", "ello"]);
}

#[test]
fn punctuation_of_every_unicode_class_joins_the_letter() {
    // One character from each P* class, including scripts and planes the old table missed.
    // Following punctuation excludes Ps and Pd, so those stay after the letter.
    for (c, follows) in [
        ('\u{203F}', true),  // Pc
        ('-', false),        // Pd
        ('\u{2986}', true),  // Pe
        ('\u{FE3A}', true),  // Pe presentation form for vertical
        ('\u{00BB}', true),  // Pf
        ('\u{2E03}', true),  // Pf
        ('\u{00AB}', true),  // Pi
        ('\u{2E02}', true),  // Pi
        ('\u{055A}', true),  // Po, Armenian apostrophe
        ('\u{10100}', true), // Po, Aegean word separator (supplementary plane)
        ('(', false),        // Ps
        ('\u{2E42}', false), // Ps
    ] {
        let body = format!("<p>{c}T{c}est</p>");
        let expected = if follows {
            vec![format!("{c}T{c}"), "est".to_string()]
        } else {
            vec![format!("{c}T"), format!("{c}est")]
        };
        assert_eq!(texts(BIG, &body), expected, "U+{:04X}", c as u32);
    }
}

#[test]
fn intervening_typographic_space_joins_the_letter() {
    assert_eq!(texts(BIG, "<p>\u{2003}Hello</p>"), ["\u{2003}H", "ello"]);
    assert_eq!(texts(BIG, "<p>T\u{2003}\"est</p>"), ["T\u{2003}\"", "est"]);
    // U+0020 is a word separator after the letter, so it stays outside.
    assert_eq!(texts(BIG, "<p>T \"est</p>"), ["T", " \"est"]);
}

#[test]
fn before_content_counts() {
    let css = format!("{BIG}p::before{{content:'Q'}}");
    let f = sized(&css, "<p>Hello</p>");
    assert_eq!((f[0].0.as_str(), f[0].1), ("Q", 40.0));
    assert_eq!(f[1].0, "Hello");
    // Leading punctuation in ::before continues into the text that follows.
    let css = format!("{BIG}p::before{{content:'\u{201C}'}}");
    let f = sized(&css, "<p>Hello</p>");
    assert_eq!(
        f.iter().map(|x| (x.0.as_str(), x.1)).collect::<Vec<_>>(),
        [("\u{201C}", 40.0), ("H", 40.0), ("ello", 16.0)]
    );
}

#[test]
fn it_descends_into_inline_elements_and_inherits_from_them() {
    let css = format!("{BIG}p{{font-family:DejaVu Sans}}b{{font-weight:700}}");
    let f = frags(&css, "<p><b>Hello</b> there</p>");
    assert_eq!(f[0].0, "H");
    assert_eq!(f[1].0, "ello");
    // The letter is bold (inherited from <b>): wider than a regular one of the same size.
    let plain = frags(
        &format!("{BIG}p{{font-family:DejaVu Sans}}"),
        "<p>Hello there</p>",
    );
    assert!(f[0].2 > plain[0].2, "{} vs {}", f[0].2, plain[0].2);
}

#[test]
fn it_descends_into_the_first_block_child() {
    let css = "body{margin:0}div{margin:0}#o::first-letter{font-size:40px}";
    let f = sized(
        css,
        "<div id=o><div><div>Hello</div></div><div>World</div></div>",
    );
    assert_eq!(
        f.iter().map(|x| (x.0.as_str(), x.1)).collect::<Vec<_>>(),
        [("H", 40.0), ("ello", 16.0), ("World", 16.0)]
    );
    // Empty blocks and white space are skipped.
    let f = sized(css, "<div id=o><div></div> <div>  Hello</div></div>");
    assert_eq!((f[0].0.as_str(), f[0].1), ("H", 40.0));
}

#[test]
fn it_does_not_descend_into_inline_blocks_tables_or_flex() {
    let css = "body{margin:0}#o::first-letter{font-size:40px}";
    for body in [
        "<div id=o><span style='display:inline-block'>Hello</span> world</div>",
        "<div id=o><table><tr><td>Hello</table></div>",
        "<div id=o><div style='display:flex'><div>Hello</div></div></div>",
        "<div id=o><br>Hello</div>",
    ] {
        let f = sized(css, body);
        assert!(!f.is_empty(), "{body}");
        assert!(
            f.iter().all(|f| f.1 == 16.0),
            "no big letter in {body}: {f:?}"
        );
    }
}

#[test]
fn it_descends_into_list_items_and_ignores_their_markers() {
    // A list item is the first in-flow block child of the div: its marker is ignored when
    // finding the first letter (CSS Pseudo-Elements 4 §2.2.2).
    let css = "body{margin:0}ul,li{margin:0;padding:0}\
               div{list-style-position:inside}#o::first-letter{font-size:40px}";
    let f = sized(css, "<div id=o><ul><li>Hello</li></ul></div>");
    assert!(
        f.iter().any(|(text, size)| text == "H" && *size == 40.0),
        "{f:?}"
    );
    assert!(
        f.iter()
            .any(|(text, size)| text.contains('•') && *size == 16.0),
        "the inside marker keeps its size: {f:?}"
    );
    // A nested list item with an inside marker: the marker of the child is skipped and the
    // first letter of the child's content is styled (CSS Pseudo-Elements 4 §2.2.2).
    let css = "body{margin:0}li{margin:0;padding:0;list-style-position:inside}\
               li::first-letter{font-size:40px}";
    let f = sized(
        css,
        "<ol><li><span style='display:list-item;list-style-position:inside;\
         list-style-type:\"marker \"'>item</span>after</li></ol>",
    );
    assert!(
        f.iter().any(|(text, size)| text == "i" && *size == 40.0),
        "{f:?}"
    );
    assert!(
        f.iter()
            .any(|(text, size)| text == "marker " && *size == 16.0),
        "the child's inside marker keeps its size: {f:?}"
    );
}

#[test]
fn an_empty_block_has_no_first_letter() {
    assert!(frags(BIG, "<p></p>").is_empty());
    assert!(sized(BIG, "<p>   </p>").iter().all(|f| f.1 == 16.0));
}

#[test]
fn the_inherited_properties_stay_inherited() {
    let css = "body{margin:0}p{margin:0;font-size:20px}p::first-letter{color:red}";
    let f = sized(css, "<p>Hello</p>");
    assert_eq!((f[0].0.as_str(), f[0].1), ("H", 20.0));
}

#[test]
fn text_transform_applies_to_the_letter_only() {
    let css = "p::first-letter{text-transform:uppercase}";
    assert_eq!(texts(css, "<p>hello</p>"), ["H", "ello"]);
}

#[test]
fn properties_that_do_not_apply_are_ignored() {
    // `width` and `display` do not apply to ::first-letter: the letter stays inline text.
    let f = frags("p::first-letter{width:300px;display:block}", "<p>Hello</p>");
    assert_eq!(f[0].0, "H");
    assert!(f[0].2 < 100.0);
    assert_eq!(f.len(), 2);
}

fn render(css: &str, body: &str) -> Frame {
    let engine = Engine::new(EngineConfig::default());
    let mut view = engine.create_view(
        ViewConfig {
            width: 300,
            height: 100,
            scale_factor: 1.0,
        },
        Box::new(AllowAll),
    );
    view.load_html(
        &format!("<!DOCTYPE html><style>body{{margin:0;background:#fff}}{css}</style>{body}"),
        Url::parse("https://example.test/").unwrap(),
    );
    view.render()
}

fn red_columns(f: &Frame) -> Option<(u32, u32)> {
    let mut min = u32::MAX;
    let mut max = 0;
    for y in 0..f.height {
        for x in 0..f.width {
            let i = ((y * f.width + x) * 4) as usize;
            if f.rgba[i] > 200 && f.rgba[i + 1] < 60 && f.rgba[i + 2] < 60 {
                min = min.min(x);
                max = max.max(x);
            }
        }
    }
    (min != u32::MAX).then_some((min, max))
}

#[test]
fn only_the_letter_is_red() {
    let f = render(
        "p{margin:0;font-size:40px;color:#000}p::first-letter{color:red}",
        "<p>HHHH</p>",
    );
    let (a, b) = red_columns(&f).expect("a red letter");
    // One 40px "H" is about 29px wide; four of them would be four times as wide.
    assert!(a < 5 && b - a < 45, "{a}..{b}");
    let none = render("p{margin:0;font-size:40px;color:#000}", "<p>HHHH</p>");
    assert!(red_columns(&none).is_none());
}

#[test]
fn background_and_padding_make_a_box_around_the_letter() {
    let f = render(
        "p{margin:0;font-size:20px;color:#000}p::first-letter{background:red;padding:0 10px}",
        "<p>HHHH</p>",
    );
    let (a, b) = red_columns(&f).expect("a red box");
    // The box is the letter plus 10px of padding on both sides.
    assert!(a == 0 && (30..60).contains(&b), "{a}..{b}");
}

#[test]
fn first_letter_underline_offset_applies_to_its_own_underline() {
    // The letter's own underline takes the offset from the `::first-letter` rule.
    let css = "p { font-size: 40px; color: black }
               p::first-letter { text-decoration: underline red; text-underline-offset: 12px }";
    let shifted = layout_tree(css, "<p>Abc</p>");
    let plain = layout_tree(
        "p { font-size: 40px; color: black }
         p::first-letter { text-decoration: underline red }",
        "<p>Abc</p>",
    );
    fn first_underline(b: &LayoutBox) -> Option<f32> {
        for l in &b.lines {
            for f in &l.fragments {
                if let Some(d) = f.decorations.first() {
                    return Some(d.y);
                }
            }
        }
        b.children.iter().find_map(first_underline)
    }
    let a = first_underline(shifted.root.as_ref().unwrap()).expect("underline");
    let b = first_underline(plain.root.as_ref().unwrap()).expect("underline");
    assert!(
        a > b,
        "offset underline {a} should sit below the default {b}"
    );
}

const AHEM: &[u8] = include_bytes!("../../../tests/wpt/fonts/Ahem.ttf");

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

fn first_black_x(f: &Frame, y: u32) -> Option<u32> {
    (0..f.width).find(|&x| {
        let i = ((y * f.width + x) * 4) as usize;
        f.rgba[i] < 60 && f.rgba[i + 1] < 60 && f.rgba[i + 2] < 60
    })
}

#[test]
fn initial_letter_drop_cap_sizes_the_letter_and_wraps_three_lines() {
    // Ahem at 20px/20px has a 0.8 em cap height (16px). A 3-line cap's cap height is
    // 2 * 20px + 16px = 56px, so its font size is 56 / 0.8 = 70px and its glyph is 70px
    // (1em) wide. Lines 1 to 3 start at x = 70; line 4 starts at x = 0. The cap is red,
    // the text black.
    let page = format!(
        "<!DOCTYPE html><style>@font-face{{font-family:Ahem;src:url(data:font/ttf;base64,{})}}\
         body{{margin:0;font:20px/20px Ahem;background:#fff}}\
         p{{margin:0;width:200px}}\
         p::first-letter{{initial-letter:3;color:red}}</style>\
         <p>AA AA AA AA AA AA AA AA AA AA AA AA AA AA AA AA AA AA AA AA</p>",
        base64(AHEM)
    );
    let engine = Engine::new(EngineConfig::default());
    let mut view = engine.create_view(
        ViewConfig {
            width: 250,
            height: 120,
            scale_factor: 1.0,
        },
        Box::new(AllowAll),
    );
    view.load_html(&page, Url::parse("https://example.test/").unwrap());
    let f = view.render();
    let (a, b) = red_columns(&f).expect("a red cap");
    assert!(a < 2, "cap starts at the line start: {a}");
    assert!((68..=71).contains(&b), "cap is about 70px wide: {a}..{b}");
    // The cap's cap height (0..56) is filled: its baseline is the third line's baseline.
    for y in 0..56 {
        let i = ((y * f.width + 5) * 4) as usize;
        assert!(
            f.rgba[i] > 200 && f.rgba[i + 1] < 60 && f.rgba[i + 2] < 60,
            "cap covers row {y}: {:?}",
            &f.rgba[i..i + 4]
        );
    }
    // Lines 1 to 3 (rows 10, 30, 50) and line 4 (row 70, inside the Ahem glyph's ink,
    // which reaches 0.2em below its baseline at row 70): the black text starts beside the
    // cap at x = 70 (CSS Inline Layout 3 §7.5.5 excludes lines the glyph outlines reach).
    for y in [10, 30, 50, 70] {
        let x = first_black_x(&f, y).expect("black text");
        assert!((68..=72).contains(&x), "row {y} starts beside the cap: {x}");
    }
    // Line 5 (row 90): below the glyph's ink, the text wraps under the cap at x = 0.
    let x = first_black_x(&f, 90).expect("black text");
    assert!(x < 2, "line 5 starts at the block start: {x}");
}

#[test]
fn float_drop_cap_shortens_the_lines_on_both_sides() {
    let page = |side: &str| {
        format!(
            "<!DOCTYPE html><style>@font-face{{font-family:Ahem;src:url(data:font/ttf;base64,{})}}\
             body{{margin:0;font:20px/20px Ahem;background:#fff}}\
             p{{margin:0;width:200px}}\
             p::first-letter{{float:{};font-size:40px;line-height:40px;color:red}}</style>\
             <p>AA AA AA AA AA AA AA AA AA AA AA AA AA AA AA</p>",
            base64(AHEM),
            side
        )
    };
    let render_page = |side: &str| {
        let engine = Engine::new(EngineConfig::default());
        let mut view = engine.create_view(
            ViewConfig {
                width: 220,
                height: 120,
                scale_factor: 1.0,
            },
            Box::new(AllowAll),
        );
        view.load_html(&page(side), Url::parse("https://example.test/").unwrap());
        view.render()
    };
    // Left: the red 40x40 letter sits at x = 0..40 and the next two lines start beside it.
    let f = render_page("left");
    let (a, b) = red_columns(&f).expect("a red letter");
    assert!(a < 2 && (38..=42).contains(&b), "{a}..{b}");
    let red_rows = (0..f.height)
        .filter(|&y| {
            let i = ((y * f.width + 5) * 4) as usize;
            f.rgba[i] > 200 && f.rgba[i + 1] < 60 && f.rgba[i + 2] < 60
        })
        .count();
    assert!((38..=42).contains(&red_rows), "{red_rows}");
    for y in [10, 30] {
        let x = first_black_x(&f, y).expect("black text");
        assert!(
            (38..=42).contains(&x),
            "row {y} starts beside the letter: {x}"
        );
    }
    let x = first_black_x(&f, 50).expect("black text");
    assert!(x < 2, "line 3 starts at the block start: {x}");
    // Right: the red letter sits at x = 160..200 and the following lines wrap before it.
    let f = render_page("right");
    let (a, b) = red_columns(&f).expect("a red letter");
    assert!((158..=162).contains(&a) && b >= 199, "{a}..{b}");
    for y in [10, 30] {
        let last = (0..f.width)
            .rfind(|&x| {
                let i = ((y * f.width + x) * 4) as usize;
                f.rgba[i] < 60 && f.rgba[i + 1] < 60 && f.rgba[i + 2] < 60
            })
            .expect("black text");
        assert!(last < 160, "row {y} stays clear of the letter: {last}");
        let x = first_black_x(&f, y).expect("black text");
        assert!(x < 2, "row {y} starts at the block start: {x}");
    }
    let row = &f.rgba[(50 * f.width * 4) as usize..(51 * f.width * 4) as usize];
    assert!(row.chunks(4).any(|p| p[0] < 60 && p[1] < 60 && p[2] < 60));
}
