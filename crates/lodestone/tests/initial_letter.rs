//! End to end: `initial-letter` drop caps on `::first-letter`, with Ahem (every glyph a solid
//! em square, a space blank) so that the pixels show the letter's box and where the lines sit.

use lodestone::{AllowAll, Engine, EngineConfig, Frame, Url, View, ViewConfig};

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

/// 200 x 120 view; 20px Ahem with a 20px line height; the letter is red, the rest black.
fn render(css: &str, body: &str) -> Frame {
    let engine = Engine::new(EngineConfig::default());
    let mut view: View = engine.create_view(
        ViewConfig {
            width: 200,
            height: 120,
            scale_factor: 1.0,
        },
        Box::new(AllowAll),
    );
    let html = format!(
        "<!DOCTYPE html><style>@font-face{{font-family:Ahem;src:url(data:font/ttf;base64,{})}}\
         body{{margin:0;font:20px/20px Ahem}}p{{margin:0}}p::first-letter{{color:#f00}}\
         {css}</style>{body}",
        base64(AHEM)
    );
    view.load_html(&html, Url::parse("https://example.test/").unwrap());
    view.render()
}

fn px(f: &Frame, x: u32, y: u32) -> [u8; 4] {
    let i = ((y * f.width + x) * 4) as usize;
    [f.rgba[i], f.rgba[i + 1], f.rgba[i + 2], f.rgba[i + 3]]
}
fn red(f: &Frame, x: u32, y: u32) -> bool {
    px(f, x, y) == [255, 0, 0, 255]
}
fn black(f: &Frame, x: u32, y: u32) -> bool {
    px(f, x, y) == [0, 0, 0, 255]
}
/// The x of the first black pixel in the row `y`, if any.
fn first_black(f: &Frame, y: u32) -> Option<u32> {
    (0..f.width).find(|&x| black(f, x, y))
}
fn red_count(f: &Frame) -> usize {
    (0..f.height)
        .flat_map(|y| (0..f.width).map(move |x| (x, y)))
        .filter(|&(x, y)| red(f, x, y))
        .count()
}

/// Ten words of four `x`; a full line is 10 characters wide, 8 beside the letter.
const TEXT: &str = "<p>Axxx xxxx xxxx xxxx xxxx xxxx xxxx xxxx</p>";

#[test]
fn a_two_line_drop_cap_is_a_square_beside_two_shortened_lines() {
    let f = render("p::first-letter{initial-letter:2}", TEXT);
    // The letter: 40px (2 lines) square at the top left.
    assert_eq!(red_count(&f), 40 * 40);
    assert!(red(&f, 0, 0) && red(&f, 39, 39));
    assert!(!red(&f, 40, 0) && !red(&f, 0, 40));
    // Lines 1 and 2 start right of it, line 3 below it starts at the left edge.
    assert_eq!(first_black(&f, 10), Some(40));
    assert_eq!(first_black(&f, 30), Some(40));
    assert_eq!(first_black(&f, 50), Some(0));
}

#[test]
fn without_initial_letter_the_letter_stays_inline() {
    let f = render("", TEXT);
    assert_eq!(red_count(&f), 20 * 20);
    assert_eq!(first_black(&f, 10), Some(20));
    assert_eq!(first_black(&f, 30), Some(0));
}

#[test]
fn a_larger_sink_than_size_sinks_the_letter_and_shortens_more_lines() {
    let f = render("p::first-letter{initial-letter:2 3}", TEXT);
    // Still 2 lines tall, but its bottom is on the third line: y 20 to 60.
    assert_eq!(red_count(&f), 40 * 40);
    assert!(!red(&f, 5, 10) && red(&f, 5, 25) && red(&f, 5, 59) && !red(&f, 5, 60));
    // Three lines are shortened, the fourth is not.
    assert_eq!(first_black(&f, 50), Some(40));
    assert_eq!(first_black(&f, 70), Some(0));
}

#[test]
fn a_taller_letter_than_its_sink_shortens_the_lines_it_spans() {
    let f = render("p::first-letter{initial-letter:3 2}", TEXT);
    assert_eq!(red_count(&f), 60 * 60);
    assert_eq!(first_black(&f, 50), Some(60));
    assert_eq!(first_black(&f, 70), Some(0));
}

#[test]
fn the_margin_gives_the_following_text_room() {
    let f = render("p::first-letter{initial-letter:2;margin-right:10px}", TEXT);
    assert_eq!(first_black(&f, 10), Some(50));
}

#[test]
fn rtl_puts_the_letter_on_the_right() {
    let f = render(
        "p::first-letter{initial-letter:2}p{direction:rtl}",
        "<p>Axxx xxxx xxxx xxxx xxxx xxxx</p>",
    );
    assert!(red(&f, 199, 0) && red(&f, 160, 39) && !red(&f, 159, 0));
}

#[test]
fn a_short_block_lets_the_letter_overflow_and_hostile_values_are_bounded() {
    // A one-line paragraph: the letter is a float, so it overflows the paragraph (which stays one
    // line tall) over the block that follows, as any float would.
    let f = render(
        "p::first-letter{initial-letter:3}",
        "<p>Ax</p><div style='background:#0f0;height:5px'></div>",
    );
    assert!(red(&f, 5, 59));
    assert_eq!(px(&f, 100, 21), [0, 255, 0, 255]);
    // Huge values do not blow up (clamped to 100 lines).
    let f = render(
        "p::first-letter{initial-letter:1e9 99999999999}",
        "<p>Ax</p>",
    );
    assert!(red(&f, 5, 5));
}

#[test]
fn non_letters_and_other_boxes_are_untouched() {
    // `initial-letter` without a `::first-letter` match does nothing, and `normal` is inline.
    let f = render(
        "p{initial-letter:2}p::first-letter{initial-letter:normal}",
        TEXT,
    );
    assert_eq!(red_count(&f), 20 * 20);
}

#[test]
fn it_works_in_a_nested_block_and_with_out_of_flow_children() {
    let f = render(
        "p::first-letter{initial-letter:2}",
        "<div><p style='position:relative'>Axxx xxxx xxxx xxxx<span style='position:absolute;\
         left:100px;top:0;width:10px;height:10px;background:#00f'></span></p></div>",
    );
    assert_eq!(red_count(&f), 40 * 40);
    assert_eq!(px(&f, 105, 5), [0, 0, 255, 255]);
    assert_eq!(first_black(&f, 10), Some(40));
}
