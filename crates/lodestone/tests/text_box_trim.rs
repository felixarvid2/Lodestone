//! End to end: `text-box-trim`, `text-box-edge` and `text-box` through parse, style,
//! layout and paint on a button label.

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

fn page(css: &str) -> String {
    format!(
        "<!DOCTYPE html><style>@font-face{{font-family:Ahem;src:url(data:font/ttf;base64,{})}}\
         body{{margin:0;background:#fff}}\
         button{{display:block;width:100px;box-sizing:border-box;margin:0;padding:0;border:0;\
         background:#f00;color:#000;font:40px/80px Ahem;appearance:none;{css}}}</style>\
         <button>A</button>",
        base64(AHEM)
    )
}

fn render(html: &str) -> Frame {
    let engine = Engine::new(EngineConfig::default());
    let mut view = engine.create_view(
        ViewConfig {
            width: 120,
            height: 120,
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

fn red_rows(f: &Frame) -> (u32, u32) {
    let first = (0..f.height)
        .find(|&y| {
            let p = px(f, 90, y);
            p[0] > 200 && p[1] < 60 && p[2] < 60
        })
        .expect("red background");
    let last = (0..f.height)
        .rev()
        .find(|&y| {
            let p = px(f, 90, y);
            p[0] > 200 && p[1] < 60 && p[2] < 60
        })
        .expect("red background");
    (first, last)
}

fn black_rows(f: &Frame) -> (u32, u32) {
    let first = (0..f.height)
        .find(|&y| {
            (0..60).any(|x| {
                let p = px(f, x, y);
                p[0] < 60 && p[1] < 60 && p[2] < 60
            })
        })
        .expect("black glyph");
    let last = (0..f.height)
        .rev()
        .find(|&y| {
            (0..60).any(|x| {
                let p = px(f, x, y);
                p[0] < 60 && p[1] < 60 && p[2] < 60
            })
        })
        .expect("black glyph");
    (first, last)
}

#[test]
fn trimmed_button_label_is_as_tall_as_its_text() {
    // Ahem at 40px in an 80px line box: content 40px, half-leading 20px. Trimming both
    // text edges removes the half-leading: the button is 40px high instead of 80px, and
    // the glyph moves up with the trimmed line.
    let plain = render(&page(""));
    let trimmed = render(&page("text-box: trim-both text"));
    let (a0, a1) = red_rows(&plain);
    let (b0, b1) = red_rows(&trimmed);
    assert_eq!((a0, a1 - a0 + 1), (0, 80));
    assert_eq!((b0, b1 - b0 + 1), (0, 40));
    // The glyph keeps its position relative to the trimmed text edge.
    let (g0, g1) = black_rows(&plain);
    let (t0, t1) = black_rows(&trimmed);
    assert!((18..=22).contains(&g0), "untrimmed glyph top {g0}");
    assert!(t0 <= 1, "trimmed glyph top {t0}");
    assert!(g1 - g0 < 42 && t1 - t0 < 42);
    // A trim on just one side keeps half the line box.
    let start = render(&page("text-box-trim: trim-start; text-box-edge: text"));
    let (s0, s1) = red_rows(&start);
    assert_eq!((s0, s1 - s0 + 1), (0, 60));
    let end = render(&page("text-box-trim: trim-end; text-box-edge: text"));
    let (e0, e1) = red_rows(&end);
    assert_eq!((e0, e1 - e0 + 1), (0, 60));
}

#[test]
fn trim_start_uses_the_first_line_style_metric() {
    // `::first-line { font-size: 200% }` makes the first line's root inline box 40px: the
    // first line is 80px high and its trim removes its 20px half-leading (leaving 60px); the
    // second line is 40px high. Untrimmed the two lines are 120px.
    let html = format!(
        "<!DOCTYPE html><style>@font-face{{font-family:Ahem;src:url(data:font/ttf;base64,{})}}\
         body{{margin:0;background:#fff}}\
         div{{width:100px;background:#f00;color:#000;font:20px/2 Ahem;{}}}\
         div::first-line{{font-size:200%}}</style><div>A<br>B</div>",
        base64(AHEM),
        "text-box: trim-start text"
    );
    let f = render(&html);
    let (y0, y1) = red_rows(&f);
    assert_eq!((y0, y1 - y0 + 1), (0, 100));
    let untrimmed = html.replace("text-box: trim-start text", "");
    let u = render(&untrimmed);
    let (u0, u1) = red_rows(&u);
    assert_eq!((u0, u1 - u0 + 1), (0, 120));
}

#[test]
fn invalid_text_box_values_leave_the_button_untrimmed() {
    for css in [
        "text-box-trim: cap; text-box-edge: text",
        "text-box: trim-start trim-end",
        "text-box-edge: alphabetic",
    ] {
        let f = render(&page(css));
        let (y0, y1) = red_rows(&f);
        assert_eq!((y0, y1 - y0 + 1), (0, 80), "{css}");
    }
}
