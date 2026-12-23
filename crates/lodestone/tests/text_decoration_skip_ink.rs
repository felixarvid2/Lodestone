//! End to end: `text-decoration-skip-ink` through parse, style, layout and paint. With `auto`
//! (the initial value) the underline is interrupted where it crosses the descenders of
//! "gjpqy"; `none` draws one line across the whole text. The text itself is transparent, so
//! only the decoration paints and only its pixels show.

use lodestone::{AllowAll, Engine, EngineConfig, Frame, Url, ViewConfig};

const W: u32 = 400;
const H: u32 = 120;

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

/// A page whose only painted pixels are a red decoration `kind` of `text` (the text itself is
/// transparent and the page white).
fn page(kind: &str, decl: &str, text: &str) -> Frame {
    render(&format!(
        "<!DOCTYPE html><style>body{{margin:0;background:#fff}}\
         p{{margin:10px;font-size:40px;color:transparent;\
         text-decoration:{kind} red 4px;{decl}}}</style><p>{text}</p>"
    ))
}

/// The rows holding red pixels, as `(y, first x, last x, count)`.
fn red_rows(f: &Frame) -> Vec<(u32, u32, u32, u32)> {
    (0..f.height)
        .filter_map(|y| {
            let xs: Vec<u32> = (0..f.width).filter(|&x| is_red(f, x, y)).collect();
            xs.first()
                .map(|&a| (y, a, *xs.last().expect("first"), xs.len() as u32))
        })
        .collect()
}

/// The runs of red pixels on the row `y`: `(first x, last x)` of each contiguous run.
fn red_runs(f: &Frame, y: u32) -> Vec<(u32, u32)> {
    let mut runs: Vec<(u32, u32)> = Vec::new();
    for x in (0..f.width).filter(|&x| is_red(f, x, y)) {
        match runs.last_mut() {
            Some(last) if last.1 + 1 == x => last.1 = x,
            _ => runs.push((x, x)),
        }
    }
    runs
}

/// The row in the middle of the decoration's rows.
fn middle(f: &Frame) -> u32 {
    let rows = red_rows(f);
    assert!(!rows.is_empty(), "no decoration painted");
    rows[rows.len() / 2].0
}

#[test]
fn auto_interrupts_the_underline_under_descenders() {
    let auto = page("underline", "", "HgjpqyH");
    let none = page("underline", "text-decoration-skip-ink: none", "HgjpqyH");
    let y = middle(&auto);
    let runs = red_runs(&auto, y);
    let solid = red_runs(&none, middle(&none));
    // `none`: one bar across the whole text.
    assert_eq!(solid.len(), 1, "{solid:?}");
    // `auto`: the bar under the H on each side, cut around the five descenders between them.
    assert!(runs.len() > 1, "{runs:?}");
    let (a, b) = (runs[0].0, runs[runs.len() - 1].1);
    let (a0, b0) = (solid[0].0, solid[0].1);
    // The same line over the same text, lost where the ink crosses it.
    assert_eq!((a, b), (a0, b0), "{runs:?} {solid:?}");
    let covered: u32 = runs.iter().map(|r| r.1 - r.0 + 1).sum();
    assert!(
        covered + 20 < b0 - a0 + 1,
        "gaps under the descenders: {covered} of {}",
        b0 - a0 + 1
    );
}

#[test]
fn text_without_descenders_keeps_the_whole_line() {
    for text in ["HHH", "MMMM"] {
        let auto = page("underline", "", text);
        let none = page("underline", "text-decoration-skip-ink: none", text);
        let runs = red_runs(&auto, middle(&auto));
        assert_eq!(runs, red_runs(&none, middle(&none)), "{text} {runs:?}");
    }
}

#[test]
fn the_overline_stays_whole_above_the_ascenders() {
    let auto = page("overline", "", "gjpqy");
    let none = page("overline", "text-decoration-skip-ink: none", "gjpqy");
    let rows = red_rows(&auto);
    assert_eq!(rows.len(), 4, "{rows:?}");
    // No glyph ink reaches above the font's ascent, where the overline sits: it stays whole.
    let runs = red_runs(&auto, middle(&auto));
    assert_eq!(runs, red_runs(&none, middle(&none)), "{runs:?}");
}

#[test]
fn auto_keeps_line_throughs_and_all_interrupts_them() {
    let auto = page("line-through", "", "H.H");
    let all = page("line-through", "text-decoration-skip-ink: all", "H.H");
    let solid = red_runs(&auto, middle(&auto));
    assert_eq!(solid.len(), 1, "{solid:?}");
    // The line crosses each H; the rest is around the period, which is lower.
    let runs = red_runs(&all, middle(&all));
    assert!(!runs.is_empty(), "{runs:?}");
    let covered: u32 = runs.iter().map(|r| r.1 - r.0 + 1).sum();
    assert!(covered + 20 < solid[0].1 - solid[0].0 + 1, "{runs:?}");
}
