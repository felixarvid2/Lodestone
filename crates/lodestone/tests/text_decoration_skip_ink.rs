//! End to end: `text-decoration-skip-ink` through parse, style, layout and paint. The text is
//! monospace at 40px: `g` advances 24.08px, so "g g" has its glyphs at x centers 22, 46 and 70
//! from its origin 10.

use lodestone::{AllowAll, Engine, EngineConfig, Frame, Url, ViewConfig};

fn render(css: &str, body: &str) -> Frame {
    let engine = Engine::new(EngineConfig::default());
    let mut view = engine.create_view(
        ViewConfig {
            width: 300,
            height: 160,
            scale_factor: 1.0,
        },
        Box::new(AllowAll),
    );
    view.load_html(
        &format!(
            "<!DOCTYPE html><style>body{{margin:0;background:#fff}}\
             p{{margin:30px 10px;font-size:40px;color:#fff;font-family:monospace;{css}}}\
             u{{text-decoration:underline red 2px}}</style>{body}"
        ),
        Url::parse("https://example.test/").unwrap(),
    );
    view.render()
}

const RED: [u8; 3] = [255, 0, 0];

fn is_red(f: &Frame, x: u32, y: u32) -> bool {
    let i = ((y * f.width + x) * 4) as usize;
    let d = |a: u8, b: u8| (i32::from(a) - i32::from(b)).abs() < 40;
    d(f.rgba[i], RED[0]) && d(f.rgba[i + 1], RED[1]) && d(f.rgba[i + 2], RED[2])
}

/// The first row with a red pixel (the top of the underline).
fn top(f: &Frame) -> u32 {
    (0..f.height)
        .find(|&y| (0..f.width).any(|x| is_red(f, x, y)))
        .expect("the line is painted")
}

/// The red pixels in row `y`.
fn red_count(f: &Frame, y: u32) -> usize {
    (0..f.width).filter(|&x| is_red(f, x, y)).count()
}

fn page(skip: &str) -> Frame {
    render(skip, "<p><u>g g</u></p>")
}

#[test]
fn auto_and_all_skip_the_underline_under_a_descender_but_none_does_not() {
    let auto_page = page("text-decoration-skip-ink: auto");
    let default_page = page("");
    let none_page = page("text-decoration-skip-ink: none");
    let all_page = page("text-decoration-skip-ink: all");
    let (ya, yd, yn, yl) = (
        top(&auto_page),
        top(&default_page),
        top(&none_page),
        top(&all_page),
    );
    // The property moves nothing: the lines are on the same row.
    assert_eq!((ya, yd, yl), (yn, yn, yn));
    // The line is drawn under the space in every case.
    for (f, y) in [
        (&auto_page, ya),
        (&default_page, yd),
        (&none_page, yn),
        (&all_page, yl),
    ] {
        assert!(is_red(f, 46, y), "under the space at {y}");
    }
    // Under the two `g` descenders `none` is solid; `auto` (the default) and `all` are not.
    for x in [22, 70] {
        assert!(is_red(&none_page, x, yn), "none at {x}");
        assert!(!is_red(&auto_page, x, ya), "auto at {x}");
        assert!(!is_red(&all_page, x, yl), "all at {x}");
        assert!(!is_red(&default_page, x, yd), "default at {x}");
    }
    // The interruption removes red pixels but leaves the line under the space.
    assert!(red_count(&auto_page, ya) > 0);
    assert!(red_count(&auto_page, ya) < red_count(&none_page, yn));
    assert_eq!(red_count(&auto_page, ya), red_count(&all_page, yl));
}

#[test]
fn a_run_of_descenders_loses_almost_the_whole_line() {
    // Every one of "gjpqy" descends below the baseline: `auto` keeps, at most, a sliver of the
    // line at its ends, while `none` draws it whole.
    let none = render("text-decoration-skip-ink: none", "<p><u>gjpqy</u></p>");
    let auto = render("text-decoration-skip-ink: auto", "<p><u>gjpqy</u></p>");
    let y = top(&none);
    let (whole, cut) = (red_count(&none, y), red_count(&auto, y));
    assert!(whole > 100, "a solid line of {whole} px");
    assert!(cut * 2 < whole, "{cut} of {whole} px left");
}

#[test]
fn skip_ink_is_inherited_from_the_decorating_element() {
    // Set on the block; the underline of the `u` inside it follows it.
    let inherited = render("text-decoration-skip-ink: none", "<p><u>g g</u></p>");
    let direct = page("text-decoration-skip-ink: none");
    assert_eq!(top(&inherited), top(&direct));
    for x in [22, 46, 70] {
        assert!(is_red(&inherited, x, top(&inherited)), "{x}");
    }
    // On the `u` itself it also applies.
    let own = render(
        "text-decoration-skip-ink: auto",
        "<p><u style=\"text-decoration-skip-ink:none\">g g</u></p>",
    );
    assert!(is_red(&own, 22, top(&own)));
}

#[test]
fn line_throughs_are_always_continuous() {
    let f = render(
        "text-decoration-skip-ink: auto",
        "<p><u style=\"text-decoration:line-through red 2px\">g g</u></p>",
    );
    let y = top(&f);
    for x in [22, 46, 70] {
        assert!(is_red(&f, x, y), "line-through at {x}");
    }
}
