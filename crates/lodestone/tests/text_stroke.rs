//! End to end: `-webkit-text-stroke-*`, the `-webkit-text-stroke` shorthand and
//! `-webkit-text-fill-color` through parse, style, layout and paint with the bundled faces.

use lodestone::{AllowAll, Engine, EngineConfig, Frame, Url, ViewConfig};

fn render(html: &str, w: u32, h: u32) -> Frame {
    let engine = Engine::new(EngineConfig::default());
    let mut view = engine.create_view(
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

/// Number of pixels that satisfy `pred`.
fn count(f: &Frame, pred: impl Fn([u8; 4]) -> bool) -> usize {
    (0..f.height)
        .flat_map(|y| (0..f.width).map(move |x| (x, y)))
        .filter(|&(x, y)| pred(px(f, x, y)))
        .count()
}

fn is_red(p: [u8; 4]) -> bool {
    p[0] > 200 && p[1] < 80 && p[2] < 80
}

fn is_blue(p: [u8; 4]) -> bool {
    p[2] > 200 && p[0] < 80 && p[1] < 80
}

fn is_dark(p: [u8; 4]) -> bool {
    p[0] < 80 && p[1] < 80 && p[2] < 80
}

fn page(style: &str, text: &str) -> String {
    format!(
        "<!DOCTYPE html><style>body{{margin:0;background:#fff}}\n         p{{margin:10px;font-size:48px;color:#000;{style}}}</style><p>{text}</p>"
    )
}

#[test]
fn a_stroked_glyph_draws_a_stroke_around_the_fill() {
    let plain = render(&page("", "HH"), 200, 120);
    assert_eq!(count(&plain, is_red), 0);
    let f = render(&page("-webkit-text-stroke: 2px red", "HH"), 200, 120);
    assert!(count(&f, is_red) > 100, "a red stroke appears");
    assert!(count(&f, is_dark) > 100, "the black fill stays");
    // Without a stroke the same text has fewer ink pixels.
    let ink = |img: &Frame| count(img, |p| p[0] < 240 || p[1] < 240 || p[2] < 240);
    assert!(ink(&f) > ink(&plain), "the stroke widens the ink");
}

#[test]
fn transparent_fill_with_a_stroke_draws_only_the_outline() {
    let f = render(
        &page(
            "-webkit-text-fill-color: transparent; -webkit-text-stroke: 1px red",
            "HH",
        ),
        200,
        120,
    );
    assert!(count(&f, is_red) > 100, "the red stroke is painted");
    assert_eq!(count(&f, is_dark), 0, "the fill is transparent");
    // A pixel deep inside a filled glyph stays white: only the outline is stroked.
    let filled = render(&page("", "HH"), 200, 120);
    let mut interior = None;
    'search: for y in 2..filled.height - 2 {
        for x in 2..filled.width - 2 {
            if (y - 1..=y + 1).all(|yy| (x - 1..=x + 1).all(|xx| is_dark(px(&filled, xx, yy)))) {
                interior = Some((x, y));
                break 'search;
            }
        }
    }
    let (x, y) = interior.expect("a fill interior pixel");
    let p = px(&f, x, y);
    assert!(
        p[0] > 200 && p[1] > 200 && p[2] > 200,
        "the glyph interior is not filled: {p:?}"
    );
}

#[test]
fn zero_width_and_a_width_only_shorthand_draw_nothing_extra() {
    let plain = render(&page("", "HH"), 200, 120);
    let zero = render(
        &page(
            "-webkit-text-stroke-width: 0; -webkit-text-stroke-color: red",
            "HH",
        ),
        200,
        120,
    );
    assert_eq!(count(&zero, is_red), 0);
    assert!(zero.rgba == plain.rgba, "zero width paints the plain text");
    // The shorthand with a colour alone has a zero width.
    let shorthand = render(&page("-webkit-text-stroke: red", "HH"), 200, 120);
    assert_eq!(count(&shorthand, is_red), 0);
    assert!(shorthand.rgba == plain.rgba);
    // A transparent stroke colour with a width draws nothing either.
    let clear = render(
        &page("-webkit-text-stroke: 4px transparent", "HH"),
        200,
        120,
    );
    assert!(clear.rgba == plain.rgba);
}

#[test]
fn stroke_and_fill_are_inherited_and_currentcolor_follows_the_child() {
    // The parent sets the stroke; the span inherits it.
    let html = "<!DOCTYPE html><style>body{margin:0;background:#fff}\n         div{font-size:48px;color:#000;-webkit-text-stroke:5px red}</style><div><span>HH</span></div>";
    let f = render(html, 200, 120);
    assert!(count(&f, is_red) > 100);
    // The child resets it with `initial`.
    let html = "<!DOCTYPE html><style>body{margin:0;background:#fff}\n         div{font-size:48px;color:#000;-webkit-text-stroke:5px red}\n         span{-webkit-text-stroke:initial}</style><div><span>HH</span></div>";
    let f = render(html, 200, 120);
    assert_eq!(count(&f, is_red), 0);
    // A currentcolor stroke is inherited as currentcolor: the child's blue shows.
    let html = "<!DOCTYPE html><style>body{margin:0;background:#fff}\n         div{font-size:48px;color:#000;-webkit-text-stroke:5px currentcolor}\n         span{color:#00f}</style><div><span>HH</span></div>";
    let f = render(html, 200, 120);
    assert!(count(&f, is_blue) > 100, "the child's color strokes");
    assert_eq!(count(&f, is_red), 0);
    // `-webkit-text-fill-color` is inherited too and currentcolor follows the child.
    let html = "<!DOCTYPE html><style>body{margin:0;background:#fff}\n         div{font-size:48px;color:#000;-webkit-text-fill-color:#00f}\n         span{color:#f00}</style><div><span>HH</span></div>";
    let f = render(html, 200, 120);
    assert!(count(&f, is_blue) > 100, "the inherited fill color paints");
    assert_eq!(
        count(&f, is_red),
        0,
        "the child's color does not replace it"
    );
}

#[test]
fn fill_color_replaces_only_the_glyph_fill_and_keeps_the_text_color_when_currentcolor() {
    let f = render(
        &page("color:#00f; -webkit-text-fill-color:currentcolor", "HH"),
        200,
        120,
    );
    assert!(count(&f, is_blue) > 100);
    assert_eq!(count(&f, is_dark), 0);
    let f = render(
        &page("color:#00f; -webkit-text-fill-color:#f00", "HH"),
        200,
        120,
    );
    assert!(count(&f, is_red) > 100);
    assert_eq!(count(&f, is_blue), 0);
}

fn big_page(style: &str, text: &str) -> String {
    format!(
        "<!DOCTYPE html><style>body{{margin:0;background:#fff}}\n         p{{margin:10px;font-size:80px;color:#000;{style}}}</style><p>{text}</p>"
    )
}

#[test]
fn paint_order_puts_a_thick_stroke_under_or_over_the_fill() {
    // A 20px stroke on an 80px H covers the stems completely when it paints over the fill, so
    // `paint-order: stroke` leaves black stem pixels while `normal` leaves none.
    let over = render(
        &big_page("-webkit-text-stroke: 20px red; paint-order: normal", "H"),
        300,
        160,
    );
    let under = render(
        &big_page("-webkit-text-stroke: 20px red; paint-order: stroke", "H"),
        300,
        160,
    );
    let dark_over = count(&over, is_dark);
    let dark_under = count(&under, is_dark);
    assert!(
        dark_under > 200,
        "the fill shows over the stroke: {dark_under}"
    );
    assert!(
        dark_under > dark_over * 2,
        "the fill is covered when the stroke paints over it: {dark_under} vs {dark_over}"
    );
    assert!(count(&over, is_red) > 500 && count(&under, is_red) > 500);
    // `fill stroke` is the same order as `normal`; `markers` changes nothing.
    let normal = render(&big_page("-webkit-text-stroke: 20px red", "H"), 300, 160);
    let explicit = render(
        &big_page(
            "-webkit-text-stroke: 20px red; paint-order: fill stroke",
            "H",
        ),
        300,
        160,
    );
    let markers = render(
        &big_page(
            "-webkit-text-stroke: 20px red; paint-order: markers fill stroke",
            "H",
        ),
        300,
        160,
    );
    assert!(normal.rgba == explicit.rgba, "fill stroke equals normal");
    assert!(
        normal.rgba == markers.rgba,
        "markers has no effect on HTML text"
    );
    let under_markers = render(
        &big_page(
            "-webkit-text-stroke: 20px red; paint-order: markers stroke fill",
            "H",
        ),
        300,
        160,
    );
    assert!(
        under.rgba == under_markers.rgba,
        "markers does not change the stroke-before-fill order"
    );
    // paint-order is inherited: the span gets the stroke-under-fill order from the div.
    let inherited = render(
        "<!DOCTYPE html><style>body{margin:0;background:#fff}\n         div{font-size:80px;color:#000;-webkit-text-stroke:20px red;paint-order:stroke}</style><div><span>H</span></div>",
        300,
        160,
    );
    assert!(
        count(&inherited, is_dark) > 200,
        "the inherited paint-order keeps the fill on top"
    );
}

#[test]
fn stroke_expands_the_shadow_mask() {
    let plain = render(&page("text-shadow:80px 0 red", "H"), 200, 120);
    let stroked = render(
        &page("text-shadow:80px 0 red;-webkit-text-stroke:4px black", "H"),
        200,
        120,
    );
    assert!(count(&stroked, is_red) > count(&plain, is_red));
}
