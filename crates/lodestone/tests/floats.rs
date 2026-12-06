//! End to end: `float: left | right` shortens the lines beside it through parse, cascade,
//! layout and paint (CSS 2.1 §9.5).

use lodestone::{AllowAll, Engine, EngineConfig, Frame, Url, View, ViewConfig};

fn render(html: &str, w: u32, h: u32) -> Frame {
    let engine = Engine::new(EngineConfig::default());
    let mut view: View = engine.create_view(
        ViewConfig {
            width: w,
            height: h,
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

const WHITE: [u8; 4] = [255, 255, 255, 255];
const GREEN: [u8; 4] = [0, 255, 0, 255];

/// Whether any pixel of column `x` in rows `y0..y1` is text ink (not white, not the float).
fn column_has_ink(f: &Frame, x: u32, y0: u32, y1: u32) -> bool {
    (y0..y1).any(|y| {
        let p = px(f, x, y);
        p != WHITE && p != GREEN
    })
}

/// Leftmost x with text ink in rows `y0..y1`.
fn left_ink(f: &Frame, y0: u32, y1: u32) -> Option<u32> {
    (0..f.width).find(|&x| column_has_ink(f, x, y0, y1))
}

/// Rightmost x with text ink in rows `y0..y1`.
fn right_ink(f: &Frame, y0: u32, y1: u32) -> Option<u32> {
    (0..f.width).rev().find(|&x| column_has_ink(f, x, y0, y1))
}

const BODY: &str = "<p>MM MM MM MM MM MM MM MM MM MM MM MM MM MM MM</p>";

/// A 100px-wide, `height`-tall float of `side`, followed by the paragraph.
fn page(side: &str, height: u32) -> String {
    format!(
        "<!DOCTYPE html><style>body{{margin:0;font-size:16px}}p{{margin:0}}\
         .f{{float:{side};width:100px;height:{height}px;background:#00ff00}}</style>\
         <div class=\"f\"></div>{BODY}"
    )
}

/// The paragraph with no float before it.
fn plain() -> String {
    format!("<!DOCTYPE html><style>body{{margin:0;font-size:16px}}p{{margin:0}}</style>{BODY}")
}

#[test]
fn text_starts_beside_a_left_float_and_not_over_it() {
    let plain = render(&plain(), 300, 120);
    let floated = render(&page("left", 60), 300, 120);
    // Without a float the first line starts at the left edge, where the float's column is.
    assert!(left_ink(&plain, 2, 16).is_some_and(|x| x < 10));
    // With the float the first line starts after its 100px width.
    let left = left_ink(&floated, 2, 16).expect("ink beside the float");
    assert!(
        (100..110).contains(&left),
        "text starts after the float: {left}"
    );
    // The float paints its background, and no text ink lies on top of it.
    assert_eq!(px(&floated, 50, 20), GREEN);
    assert!(!column_has_ink(&floated, 50, 2, 36));
}

#[test]
fn text_ends_before_a_right_float() {
    let plain = render(&plain(), 300, 120);
    let floated = render(&page("right", 60), 300, 120);
    let plain_right = right_ink(&plain, 2, 16).expect("ink");
    let floated_right = right_ink(&floated, 2, 16).expect("ink beside the float");
    assert!(plain_right > 200, "{plain_right:?}");
    // The right float occupies 200..300; the text stays left of it.
    assert!(
        floated_right <= 200,
        "text ends before the float: {floated_right:?}"
    );
    assert_eq!(px(&floated, 250, 20), GREEN);
}

#[test]
fn lines_below_the_float_use_the_whole_width() {
    // A 20px-tall float: the first line is beside it, the later ones are below it.
    let floated = render(&page("left", 20), 300, 160);
    let beside = left_ink(&floated, 2, 16).expect("a line beside the float");
    assert!(beside >= 100, "{beside}");
    let below = left_ink(&floated, 40, 60).expect("a line below the float");
    assert!(below < 10, "{below}");
}
