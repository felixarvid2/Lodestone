//! End to end: `float: left | right` shortens the lines beside it through parse, cascade,
//! layout and paint (CSS 2.1 §9.5).

use lodestone::{AllowAll, Engine, EngineConfig, Frame, Url, View, ViewConfig};

fn render(html: &str) -> Frame {
    let engine = Engine::new(EngineConfig::default());
    let mut view: View = engine.create_view(
        ViewConfig {
            width: 400,
            height: 200,
            scale_factor: 1.0,
        },
        Box::new(AllowAll),
    );
    view.load_html(html, Url::parse("https://example.test/").unwrap());
    view.render()
}

fn px(f: &Frame, x: u32, y: u32) -> [u8; 4] {
    let i = ((y * f.width + x) * 4) as usize;
    [f.rgba[i], f.rgba[i + 1], f.rgba[i + 2], f.rgba[i + 3]]
}

const BLUE: [u8; 4] = [0, 0, 255, 255];

fn is_ink(p: [u8; 4]) -> bool {
    p[0] < 128 && p[1] < 128 && p[2] < 128
}

/// Whether any pixel in `x..x + w` x `y..y + h` is ink.
fn has_ink(f: &Frame, x: u32, y: u32, w: u32, h: u32) -> bool {
    (y..y + h).any(|y| (x..x + w).any(|x| is_ink(px(f, x, y))))
}

/// 40px monospace text: 24px per character, 4 characters per word, a 40px line.
fn page(float: &str, text: &str) -> String {
    format!(
        "<!DOCTYPE html><style>body{{margin:0;font:40px monospace;line-height:40px}}\
         #f{{float:{float};width:200px;height:100px;background:#00f}}</style>\
         <div id=f></div><div>{text}</div>"
    )
}

#[test]
fn text_paints_beside_a_left_float_not_over_it() {
    let f = render(&page("left", "MMMM MMMM MMMM MMMM"));
    // Nothing paints over the float: its whole box keeps its colour.
    for y in [5, 50, 95] {
        for x in [5, 100, 195] {
            assert_eq!(px(&f, x, y), BLUE, "the float at ({x}, {y})");
        }
    }
    // The first three lines start at its right edge (x = 200) and hold the text.
    for y in [5, 45, 85] {
        assert!(has_ink(&f, 200, y, 100, 40), "a line beside the float");
        assert!(
            !has_ink(&f, 0, y, 200, 40),
            "no text over the float at y {y}"
        );
    }
    // Below it (y = 120) the line is full width again and starts at the content edge.
    assert!(has_ink(&f, 0, 125, 100, 40), "a line below the float");
    assert!(
        !has_ink(&f, 100, 125, 300, 40),
        "the last line holds only its four characters"
    );
}

#[test]
fn text_paints_left_of_a_right_float() {
    let f = render(&page("right", "MMMM MMMM"));
    // The lines end before it: the text starts at the content edge.
    assert!(has_ink(&f, 0, 5, 100, 40), "a line left of the float");
    assert!(
        !has_ink(&f, 100, 0, 100, 100),
        "no text between the text and the float"
    );
    assert_eq!(px(&f, 300, 50), BLUE, "the float keeps its box");
}

#[test]
fn a_word_that_does_not_fit_beside_a_float_paints_below_it() {
    // 300px of float leave 100px, less than the 120px word: the line moves below it.
    let f = render(
        "<!DOCTYPE html><style>body{margin:0;font:40px monospace;line-height:40px}\
         #f{float:left;width:300px;height:40px;background:#00f}</style>\
         <div id=f></div><div>MMMMM</div>",
    );
    assert_eq!(px(&f, 150, 20), BLUE, "the float keeps its box");
    assert!(!has_ink(&f, 300, 0, 100, 40), "no text beside the float");
    // Below it the whole width is available.
    assert!(has_ink(&f, 0, 45, 150, 40), "the word below the float");
}
