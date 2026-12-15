//! End to end: `initial-letter` on `::first-letter` through the HTML parser, the cascade,
//! layout and paint. The page uses Ahem (a `data:` font), whose metrics are known: the first
//! letter is red `initial-letter` lines tall, and the following lines wrap at its advance
//! width.

use lodestone::{AllowAll, Engine, EngineConfig, Frame, Url, ViewConfig};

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

fn ahem_page(css: &str, body: &str) -> String {
    format!(
        "<!DOCTYPE html><style>@font-face{{font-family:Ahem;src:url(data:font/ttf;base64,{})}}\
         body{{margin:0;font:20px/20px Ahem}}{css}</style>{body}",
        base64(AHEM)
    )
}

const W: u32 = 300;
const H: u32 = 200;

fn render(html: &str) -> Frame {
    let engine = Engine::new(EngineConfig::default());
    let mut view = engine.create_view(
        ViewConfig {
            width: W,
            height: H,
            scale_factor: 1.0,
        },
        Box::new(AllowAll),
    );
    view.load_html(html, Url::parse("https://example.test/").unwrap());
    view.render()
}

fn is_red(f: &Frame, x: u32, y: u32) -> bool {
    let i = ((y * f.width + x) * 4) as usize;
    f.rgba[i] > 200 && f.rgba[i + 1] < 60 && f.rgba[i + 2] < 60
}

fn is_black(f: &Frame, x: u32, y: u32) -> bool {
    let i = ((y * f.width + x) * 4) as usize;
    f.rgba[i] < 60 && f.rgba[i + 1] < 60 && f.rgba[i + 2] < 60
}

/// The rows and columns holding red pixels, as `(top, bottom, left, right)` (inclusive).
fn red_bounds(f: &Frame) -> Option<(u32, u32, u32, u32)> {
    let mut b: Option<(u32, u32, u32, u32)> = None;
    for y in 0..f.height {
        for x in 0..f.width {
            if !is_red(f, x, y) {
                continue;
            }
            b = Some(match b {
                None => (y, y, x, x),
                Some((t, bo, l, r)) => (t.min(y), bo.max(y), l.min(x), r.max(x)),
            });
        }
    }
    b
}

/// The first black pixel of row `y`.
fn first_black(f: &Frame, y: u32) -> Option<u32> {
    (0..f.width).find(|&x| is_black(f, x, y))
}

#[test]
fn a_three_line_drop_cap_shortens_the_first_three_lines() {
    let page = ahem_page(
        "p{margin:0;width:200px} p::first-letter{color:#f00;initial-letter:3}",
        "<p>Hello world this is a test of the drop cap in lodestone</p>",
    );
    let f = render(&page);
    // The letter is a red square three lines (60px) tall and 60px wide (Ahem's glyphs fill
    // the em, and its ascent plus descent is 1em). Its top is at 8px: the first line's
    // baseline (16px) is `sink` - 1 lines (40px) below the letter's, whose ascent is 48px.
    assert_eq!(red_bounds(&f), Some((8, 67, 0, 59)));
    // The first three lines of text start after the letter's advance; the fourth starts at
    // the content edge (the letter spans three lines, not four).
    for y in [10, 30, 50] {
        assert_eq!(first_black(&f, y), Some(60), "row {y}");
    }
    for y in [70, 90] {
        assert_eq!(first_black(&f, y), Some(0), "row {y}");
    }
}
