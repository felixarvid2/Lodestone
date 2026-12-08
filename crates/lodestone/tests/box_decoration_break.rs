//! End to end: `box-decoration-break` (CSS Fragmentation 3 §6.1) on an inline element split
//! over two lines. `slice` draws one box (its start edge on the first line and its end edge on
//! the last), `clone` draws a box on every line, with its own borders, padding and background.

use lodestone::{AllowAll, Engine, EngineConfig, Frame, Url, ViewConfig};

fn render(html: &str) -> Frame {
    let engine = Engine::new(EngineConfig::default());
    let mut view = engine.create_view(
        ViewConfig {
            width: 200,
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
    let c = [f.rgba[i], f.rgba[i + 1], f.rgba[i + 2], f.rgba[i + 3]];
    // Snap anti-aliased edge pixels that are close to one of the colours below.
    let dist = |k: [u8; 4]| (0..3).map(|j| c[j].abs_diff(k[j]) as u32).sum::<u32>();
    [RED, BLUE, WHITE]
        .into_iter()
        .find(|&k| dist(k) <= 130)
        .unwrap_or(c)
}

const WHITE: [u8; 4] = [255, 255, 255, 255];
const RED: [u8; 4] = [255, 0, 0, 255];
const BLUE: [u8; 4] = [0, 0, 255, 255];

/// A 200 px wide paragraph with 40 px lines and an inline element with 10 px padding, a 4 px
/// blue border and a red background over two lines (an `a` on each, a forced break between).
fn page(break_value: &str) -> String {
    format!(
        "<!DOCTYPE html><style>body{{margin:0;background:#fff}}\
         p{{width:200px;margin:0;line-height:40px;font-size:16px}}\
         span{{padding:10px;border:4px solid #0000ff;background:#ff0000;\
         box-decoration-break:{break_value}}}</style>\
         <p><span>a<br>a</span></p>"
    )
}

/// The rightmost painted pixel of the row `y` (the row is not blank).
fn right_edge(f: &Frame, y: u32) -> u32 {
    (0..f.width)
        .rev()
        .find(|&x| px(f, x, y) != WHITE)
        .expect("a painted row")
}

#[test]
fn clone_paints_both_edges_on_every_line() {
    // Lines: y 0..40 and 40..80; the 44 px tall boxes overlap them.
    let f = render(&page("clone"));
    let (first, second) = (10, 50);
    assert_eq!(px(&f, 2, first), BLUE, "start edge on line 1");
    assert_eq!(px(&f, 2, second), BLUE, "start edge on line 2");
    assert_eq!(px(&f, 20, first), RED, "background on line 1");
    assert_eq!(px(&f, 20, second), RED, "background on line 2");
    // Both lines end with their own end edge, past the content.
    let (a, b) = (right_edge(&f, first), right_edge(&f, second));
    assert!(a > 30 && b > 30, "end edges: {a} and {b}");
    assert!(
        a.abs_diff(b) <= 2,
        "the same box on both lines: {a} and {b}"
    );
    assert_eq!(px(&f, a - 2, first), BLUE, "end edge on line 1");
    assert_eq!(px(&f, b - 2, second), BLUE, "end edge on line 2");
}

#[test]
fn slice_paints_the_start_edge_on_the_first_line_and_the_end_edge_on_the_last() {
    let f = render(&page("slice"));
    let (first, second) = (10, 50);
    assert_eq!(px(&f, 2, first), BLUE, "start edge on line 1");
    // Line 2 has no start edge: its background starts at the line start.
    assert_eq!(px(&f, 2, second), RED, "no start edge on line 2");
    // Line 1 has no end edge: the background ends with the content.
    let a = right_edge(&f, first);
    assert!(a <= 30, "no end edge on line 1: {a}");
    // Line 2 has the end edge, past its content.
    let b = right_edge(&f, second);
    assert!(b > 20, "end edge on line 2: {b}");
    assert_eq!(px(&f, b - 2, second), BLUE, "end edge on line 2");
}

#[test]
fn clone_reserves_the_end_edge_in_line_breaking() {
    // "aa bb cc" is 64 px: with one start edge (slice) "aa bb" fits in 60 px, with both edges
    // of a clone (24 px) only "aa" does, so the clone makes three lines.
    let page = |value: &str| {
        format!(
            "<!DOCTYPE html><style>body{{margin:0;background:#fff}}\
             p{{width:60px;margin:0;line-height:40px;font-size:16px}}\
             span{{padding:0 10px;border:0 solid;background:#ff0000;\
             box-decoration-break:{value}}}</style>\
             <p><span>aa bb cc</span></p>"
        )
    };
    let lines = |f: &Frame| (0..f.height).filter(|&y| px(f, 1, y) == RED).count();
    let slice = render(&page("slice"));
    let clone = render(&page("clone"));
    // Two red lines (32 rows) when sliced, three (48) when cloned.
    let (a, b) = (lines(&slice), lines(&clone));
    assert!((24..40).contains(&a), "{a} rows");
    assert!(b >= a + 8, "{a} rows sliced, {b} cloned");
}

/// An inline element with 4 px margins, 10 px padding, a 4 px border and a red background over
/// two lines.
fn margin_page() -> String {
    "<!DOCTYPE html><style>body{margin:0;background:#fff}\
     p{width:200px;margin:0;line-height:40px;font-size:16px}\
     span{margin:0 20px;padding:10px;border:4px solid #0000ff;background:#ff0000;\
     box-decoration-break:clone}</style>\
     <p><span>a<br>a</span></p>"
        .to_string()
}

#[test]
fn clone_leaves_the_margins_of_every_fragment_unpainted() {
    let f = render(&margin_page());
    for y in [10, 50] {
        // The 20 px left margin is unpainted, then the 4 px border starts.
        assert_eq!(px(&f, 5, y), WHITE, "left margin on row {y}");
        assert_eq!(px(&f, 19, y), WHITE, "left margin on row {y}");
        assert_eq!(px(&f, 22, y), BLUE, "start edge on row {y}");
        // The painting ends with the border; nothing is painted in the right margin.
        let right = right_edge(&f, y);
        assert_eq!(px(&f, right - 2, y), BLUE, "end edge on row {y}");
        assert_eq!(px(&f, right + 5, y), WHITE, "right margin on row {y}");
    }
}
