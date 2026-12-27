//! End to end: `calc-size()` on `width`, `height` and their `min-` / `max-` forms
//! (CSS Values 5 §10.5), checked on painted pixels. Two 40px x 10px inline-blocks side by
//! side have a min-content width of 40px and a max-content width of 80px; a 40px tall child
//! gives a 40px content height.

use std::time::{Duration, Instant};

use lodestone::{AllowAll, Engine, EngineConfig, Frame, Url, View, ViewConfig};

fn render(html: &str) -> Frame {
    let engine = Engine::new(EngineConfig::default());
    let mut view: View = engine.create_view(
        ViewConfig {
            width: 400,
            height: 400,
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
const RED: [u8; 4] = [255, 0, 0, 255];

fn ms(n: u64) -> Duration {
    Duration::from_millis(n)
}

fn view(html: &str) -> View {
    let engine = Engine::new(EngineConfig::default());
    let mut view = engine.create_view(
        ViewConfig {
            width: 400,
            height: 400,
            scale_factor: 1.0,
        },
        Box::new(AllowAll),
    );
    view.load_html(html, Url::parse("https://example.test/").unwrap());
    view.drain_events();
    view
}

fn set_style(view: &mut View, id: &str, style: &str) {
    view.mutate(|d| {
        let el = d.element_by_id(id).unwrap();
        assert!(d.set_attribute(el, "style", style));
    });
}

fn red_width_of(f: &Frame) -> u32 {
    (0..f.width).take_while(|&x| px(f, x, 1) == RED).count() as u32
}

fn red_height_of(f: &Frame) -> u32 {
    (0..f.height).take_while(|&y| px(f, 10, y) == RED).count() as u32
}

/// A red block holding two 40x10 inline-blocks in a 200px container, with `extra` CSS.
fn width_transition_page(extra: &str, style: &str) -> String {
    format!(
        "<!DOCTYPE html><style>body{{margin:0;background:#fff}}\
         .b{{background:red;font-size:0;line-height:0}}\
         .i{{display:inline-block;width:40px;height:10px;vertical-align:top}}\
         {extra}</style>\
         <div style='width:200px'><div id=b class=b style='{style}'>\
         <span class=i></span><span class=i></span></div></div>"
    )
}

/// A red block holding a 40px tall child in a 200px tall wrapper, with `extra` CSS.
fn height_transition_page(extra: &str, style: &str) -> String {
    format!(
        "<!DOCTYPE html><style>body{{margin:0;background:#fff}}\
         .b{{background:red;font-size:0;line-height:0}}\
         {extra}</style>\
         <div style='width:200px;height:200px'><div id=b class=b style='{style}'>\
         <div style='height:40px'></div></div></div>"
    )
}

/// A red block (`style` on it) holding two 40x10 inline-blocks, in a 200px wide container.
fn width_page(style: &str) -> String {
    format!(
        "<!DOCTYPE html><style>body{{margin:0;background:#fff}}\
         .b{{background:red;font-size:0;line-height:0}}\
         .i{{display:inline-block;width:40px;height:10px;vertical-align:top}}</style>\
         <div style='width:200px'><div class=b style='{style}'>\
         <span class=i></span><span class=i></span></div></div>"
    )
}

/// The red block's width, found by scanning the first row of its first line.
fn red_width(style: &str) -> u32 {
    let f = render(&width_page(style));
    (0..f.width).take_while(|&x| px(&f, x, 1) == RED).count() as u32
}

/// A red block (`style` on it) holding a 40px tall child, in a 200px tall wrapper.
fn height_page(style: &str) -> String {
    format!(
        "<!DOCTYPE html><style>body{{margin:0;background:#fff}}\
         .b{{background:red;font-size:0;line-height:0}}</style>\
         <div style='width:200px;height:200px'><div class=b style='{style}'>\
         <div style='height:40px'></div></div></div>"
    )
}

/// The red block's height, found by scanning down the column at x = 10.
fn red_height(style: &str) -> u32 {
    let f = render(&height_page(style));
    (0..f.height).take_while(|&y| px(&f, 10, y) == RED).count() as u32
}

#[test]
fn width_calc_size_with_each_basis() {
    // `auto` is the available content width: the 200px container.
    assert_eq!(red_width("width:calc-size(auto, size / 2)"), 100);
    assert_eq!(red_width("width:calc-size(auto, size - 20px)"), 180);
    // Intrinsic keywords use the content measure: 40px min-content, 80px max-content.
    assert_eq!(red_width("width:calc-size(min-content, size + 10px)"), 50);
    assert_eq!(red_width("width:calc-size(max-content, size * 2)"), 160);
    assert_eq!(red_width("width:calc-size(fit-content, size - 10px)"), 70);
    // A length basis is a calc() with size replaced.
    assert_eq!(red_width("width:calc-size(100px, size + 20px)"), 120);
    // Percentages in the calculation are of the containing block width.
    assert_eq!(red_width("width:calc-size(auto, size + 10%)"), 220);
    assert_eq!(
        red_width("width:calc-size(min-content, size + 50px - 10%)"),
        70
    );
    // min/max inside the calculation.
    assert_eq!(red_width("width:calc-size(auto, min(size, 50px))"), 50);
    assert_eq!(red_width("width:calc-size(auto, max(size / 4, 60px))"), 60);
    // A negative result is clamped to 0.
    assert_eq!(red_width("width:calc-size(min-content, size - 100px)"), 0);
}

#[test]
fn width_calc_size_with_any_basis() {
    // `any` takes the calculation as a definite length; percentages in it are of the
    // containing block width (200px).
    assert_eq!(red_width("width:calc-size(any, size)"), 200);
    assert_eq!(red_width("width:calc-size(any, 100px + 10%)"), 120);
}

#[test]
fn nested_width_calc_size() {
    // auto = 200, / 2 = 100, then + 10 = 110.
    assert_eq!(
        red_width("width:calc-size(calc-size(auto, size / 2), size + 10px)"),
        110
    );
    // min-content = 40, + 10 = 50, then * 2 = 100.
    assert_eq!(
        red_width("width:calc-size(calc-size(min-content, size + 10px), size * 2)"),
        100
    );
}

#[test]
fn min_and_max_width_calc_size() {
    assert_eq!(
        red_width("width:10px;min-width:calc-size(min-content, size + 5px)"),
        45
    );
    assert_eq!(
        red_width("width:200px;max-width:calc-size(max-content, size - 10px)"),
        70
    );
    assert_eq!(
        red_width("width:10px;min-width:calc-size(auto, size / 2)"),
        100
    );
    assert_eq!(
        red_width("width:200px;max-width:calc-size(auto, size * 0.5)"),
        100
    );
}

#[test]
fn height_calc_size_with_each_basis() {
    // The content's block size is 40px for every content-based basis.
    assert_eq!(red_height("height:calc-size(auto, size + 10px)"), 50);
    assert_eq!(red_height("height:calc-size(min-content, size + 10px)"), 50);
    assert_eq!(red_height("height:calc-size(max-content, size / 4)"), 10);
    assert_eq!(red_height("height:calc-size(fit-content, size * 1.5)"), 60);
    // A length basis resolves at computed-value time.
    assert_eq!(red_height("height:calc-size(100px, size + 20px)"), 120);
    // A percentage in the calculation is of the containing block height (200px).
    assert_eq!(red_height("height:calc-size(auto, size + 50%)"), 140);
    assert_eq!(red_height("height:calc-size(auto, min(size, 30px))"), 30);
    // `stretch` is the containing block height less margins and edges (200px).
    assert_eq!(red_height("height:calc-size(stretch, size / 2)"), 100);
    assert_eq!(red_height("height:calc-size(stretch, size - 20px)"), 180);
    // Nested: stretch / 2 = 100, + 10 = 110.
    assert_eq!(
        red_height("height:calc-size(calc-size(stretch, size / 2), size + 10px)"),
        110
    );
    // A negative result clamps to 0; the content still paints over it.
    assert_eq!(red_height("height:calc-size(min-content, size - 100px)"), 0);
}

#[test]
fn min_and_max_height_calc_size() {
    assert_eq!(
        red_height("height:auto;min-height:calc-size(auto, size + 50px)"),
        90
    );
    assert_eq!(
        red_height("height:200px;max-height:calc-size(max-content, size - 10px)"),
        30
    );
    assert_eq!(
        red_height("height:10px;min-height:calc-size(min-content, size + 10px)"),
        50
    );
    // `auto` for `max-height` is the box's auto (content) height: 40px / 2 = 20px.
    assert_eq!(
        red_height("height:200px;max-height:calc-size(auto, size / 2)"),
        20
    );
}

#[test]
fn inline_block_and_line_flow_use_calc_size_width() {
    let html = "<!DOCTYPE html><style>body{margin:0;background:#fff}\
        .o{display:inline-block;background:red;font-size:0;line-height:0;\
        width:calc-size(max-content, size / 2);vertical-align:top}\
        .i{display:inline-block;width:40px;height:10px;vertical-align:top}</style>\
        <div style='width:60px'><span class=o><span class=i></span><span class=i></span></span></div>";
    let f = render(html);
    let w = (0..f.width).take_while(|&x| px(&f, x, 1) == RED).count();
    assert_eq!(w, 40, "max-content 80px / 2");
    // The 40px wide inline-block wraps its two 40px children onto two 10px lines (20px);
    // it would be 80px wide (one line, 10px) at its max-content width.
    assert_eq!(px(&f, 20, 5), RED);
    assert_eq!(px(&f, 20, 15), RED);
    assert_eq!(px(&f, 20, 25), WHITE);
}

// ---------- transitions ----------

#[test]
fn a_length_transitions_to_and_from_auto_with_allow_keywords() {
    let extra = ":root { interpolate-size: allow-keywords }";
    for (from, to, half) in [
        ("width:100px", "width:auto", 150),
        ("width:auto", "width:100px", 150),
    ] {
        let mut v = view(&width_transition_page(
            extra,
            &format!("{from};transition:width 1s linear"),
        ));
        let t0 = Instant::now();
        assert_eq!(
            red_width_of(&v.render()),
            if from.contains("auto") { 200 } else { 100 }
        );
        v.pump(t0);
        set_style(&mut v, "b", &format!("{to};transition:width 1s linear"));
        v.pump(t0);
        assert_eq!(
            red_width_of(&v.render()),
            if from.contains("auto") { 200 } else { 100 }
        );
        v.pump(t0 + ms(500));
        assert_eq!(red_width_of(&v.render()), half, "{from} -> {to}");
        v.pump(t0 + ms(1000));
        assert_eq!(
            red_width_of(&v.render()),
            if to.contains("auto") { 200 } else { 100 }
        );
    }
}

#[test]
fn a_length_transitions_to_intrinsic_width_keywords_with_allow_keywords() {
    let extra = ":root { interpolate-size: allow-keywords }";
    // min-content is 40px, max-content 80px and fit-content 80px (in 200px).
    for (to, half, end) in [
        ("width:min-content", 70, 40),
        ("width:max-content", 90, 80),
        ("width:fit-content", 90, 80),
    ] {
        let mut v = view(&width_transition_page(
            extra,
            "width:100px;transition:width 1s linear",
        ));
        let t0 = Instant::now();
        v.pump(t0);
        set_style(&mut v, "b", &format!("{to};transition:width 1s linear"));
        v.pump(t0);
        assert_eq!(red_width_of(&v.render()), 100, "{to}");
        v.pump(t0 + ms(500));
        assert_eq!(red_width_of(&v.render()), half, "{to}");
        v.pump(t0 + ms(1000));
        assert_eq!(red_width_of(&v.render()), end, "{to}");
    }
}

#[test]
fn a_length_transitions_to_and_from_auto_height_with_allow_keywords() {
    let extra = ":root { interpolate-size: allow-keywords }";
    let mut v = view(&height_transition_page(
        extra,
        "height:100px;transition:height 1s linear",
    ));
    let t0 = Instant::now();
    v.pump(t0);
    set_style(&mut v, "b", "height:auto;transition:height 1s linear");
    v.pump(t0);
    assert_eq!(red_height_of(&v.render()), 100);
    // Half way between 100px and the 40px content height.
    v.pump(t0 + ms(500));
    assert_eq!(red_height_of(&v.render()), 70);
    v.pump(t0 + ms(1000));
    assert_eq!(red_height_of(&v.render()), 40);

    let mut v = view(&height_transition_page(
        extra,
        "height:auto;transition:height 1s linear",
    ));
    let t0 = Instant::now();
    v.pump(t0);
    set_style(&mut v, "b", "height:100px;transition:height 1s linear");
    v.pump(t0);
    assert_eq!(red_height_of(&v.render()), 40);
    v.pump(t0 + ms(500));
    assert_eq!(red_height_of(&v.render()), 70);
    v.pump(t0 + ms(1000));
    assert_eq!(red_height_of(&v.render()), 100);
}

#[test]
fn numeric_only_keeps_the_discrete_jump() {
    // Without `allow-discrete`, a keyword and a length do not transition: the new value
    // applies at once.
    let mut v = view(&width_transition_page(
        "",
        "width:100px;transition:width 1s linear",
    ));
    let t0 = Instant::now();
    v.pump(t0);
    set_style(&mut v, "b", "width:auto;transition:width 1s linear");
    v.pump(t0);
    assert_eq!(red_width_of(&v.render()), 200);
    v.pump(t0 + ms(500));
    assert_eq!(red_width_of(&v.render()), 200);
    assert_eq!(v.pump(t0 + ms(1000)).next_wakeup, None);

    // With `allow-discrete` it flips half way.
    let style = "transition:width 1s linear allow-discrete";
    let mut v = view(&width_transition_page("", &format!("width:100px;{style}")));
    let t0 = Instant::now();
    v.pump(t0);
    set_style(&mut v, "b", &format!("width:auto;{style}"));
    v.pump(t0);
    assert_eq!(red_width_of(&v.render()), 100);
    v.pump(t0 + ms(400));
    assert_eq!(red_width_of(&v.render()), 100);
    v.pump(t0 + ms(600));
    assert_eq!(red_width_of(&v.render()), 200);
    v.pump(t0 + ms(1000));
    assert_eq!(red_width_of(&v.render()), 200);
}

#[test]
fn calc_size_interpolates_with_lengths_regardless_of_interpolate_size() {
    // A `calc-size()` and a length interpolate with numeric-only: half way 50px.
    let mut v = view(&width_transition_page(
        "",
        "width:calc-size(min-content, 0px);transition:width 1s linear",
    ));
    let t0 = Instant::now();
    v.pump(t0);
    set_style(&mut v, "b", "width:100px;transition:width 1s linear");
    v.pump(t0);
    assert_eq!(red_width_of(&v.render()), 0);
    v.pump(t0 + ms(500));
    assert_eq!(red_width_of(&v.render()), 50);
    v.pump(t0 + ms(1000));
    assert_eq!(red_width_of(&v.render()), 100);

    // A keyword and a compatible `calc-size()`: min-content (40px) to twice it (80px),
    // half way 60px, also with numeric-only.
    let mut v = view(&width_transition_page(
        "",
        "width:min-content;transition:width 1s linear",
    ));
    let t0 = Instant::now();
    v.pump(t0);
    set_style(
        &mut v,
        "b",
        "width:calc-size(min-content, size * 2);transition:width 1s linear",
    );
    v.pump(t0);
    assert_eq!(red_width_of(&v.render()), 40);
    v.pump(t0 + ms(500));
    assert_eq!(red_width_of(&v.render()), 60);
    v.pump(t0 + ms(1000));
    assert_eq!(red_width_of(&v.render()), 80);

    // `calc-size(auto, size / 2)` (100px in a 200px container) to 50px: half way 75px.
    let mut v = view(&width_transition_page(
        "",
        "width:calc-size(auto, size / 2);transition:width 1s linear",
    ));
    let t0 = Instant::now();
    v.pump(t0);
    set_style(&mut v, "b", "width:50px;transition:width 1s linear");
    v.pump(t0);
    assert_eq!(red_width_of(&v.render()), 100);
    v.pump(t0 + ms(500));
    assert_eq!(red_width_of(&v.render()), 75);
    v.pump(t0 + ms(1000));
    assert_eq!(red_width_of(&v.render()), 50);
}

#[test]
fn the_after_change_interpolate_size_is_used_and_later_changes_do_not_stop_it() {
    // The after-change style sets `allow-keywords` together with `width: auto`: the transition
    // starts and interpolates.
    let mut v = view(&width_transition_page(
        "",
        "interpolate-size:numeric-only;width:100px;transition:width 1s linear",
    ));
    let t0 = Instant::now();
    v.pump(t0);
    set_style(
        &mut v,
        "b",
        "interpolate-size:allow-keywords;width:auto;transition:width 1s linear",
    );
    v.pump(t0);
    assert_eq!(red_width_of(&v.render()), 100);
    // Changing `interpolate-size` during the transition does not stop or change it.
    set_style(
        &mut v,
        "b",
        "interpolate-size:numeric-only;width:auto;transition:width 1s linear",
    );
    v.pump(t0 + ms(500));
    assert_eq!(red_width_of(&v.render()), 150);
    v.pump(t0 + ms(1000));
    assert_eq!(red_width_of(&v.render()), 200);
}

#[test]
fn min_and_max_width_transitions_through_calc_size() {
    let extra = ":root { interpolate-size: allow-keywords }";
    // min-width: 10px to min-content (40px): half way 25px.
    let mut v = view(&width_transition_page(
        extra,
        "width:10px;min-width:10px;transition:min-width 1s linear",
    ));
    let t0 = Instant::now();
    v.pump(t0);
    set_style(
        &mut v,
        "b",
        "width:10px;min-width:min-content;transition:min-width 1s linear",
    );
    v.pump(t0);
    assert_eq!(red_width_of(&v.render()), 10);
    v.pump(t0 + ms(500));
    assert_eq!(red_width_of(&v.render()), 25);
    v.pump(t0 + ms(1000));
    assert_eq!(red_width_of(&v.render()), 40);

    // max-width: max-content (80px) to 40px: half way 60px.
    let mut v = view(&width_transition_page(
        extra,
        "max-width:max-content;transition:max-width 1s linear",
    ));
    let t0 = Instant::now();
    v.pump(t0);
    set_style(&mut v, "b", "max-width:40px;transition:max-width 1s linear");
    v.pump(t0);
    assert_eq!(red_width_of(&v.render()), 80);
    v.pump(t0 + ms(500));
    assert_eq!(red_width_of(&v.render()), 60);
    v.pump(t0 + ms(1000));
    assert_eq!(red_width_of(&v.render()), 40);
}

#[test]
fn calc_size_with_a_percentage_basis_transitions_to_a_length() {
    // `calc-size(50%, size)` is 100px in the 200px container; to 60px, half way is 80px.
    let mut v = view(&width_transition_page(
        "",
        "width:calc-size(50%, size);transition:width 1s linear",
    ));
    let t0 = Instant::now();
    v.pump(t0);
    set_style(&mut v, "b", "width:60px;transition:width 1s linear");
    v.pump(t0);
    assert_eq!(red_width_of(&v.render()), 100);
    v.pump(t0 + ms(500));
    assert_eq!(red_width_of(&v.render()), 80);
    v.pump(t0 + ms(1000));
    assert_eq!(red_width_of(&v.render()), 60);
}

#[test]
fn stretch_basis_uses_available_content_width_once() {
    assert_eq!(red_width("width:calc-size(stretch, size / 2)"), 100);
    assert_eq!(
        red_width("width:calc-size(calc-size(stretch, size - 20px), size / 2)"),
        90
    );
    assert_eq!(
        red_width("width:calc-size(stretch, size / 2);margin-right:40px"),
        80
    );
}

#[test]
fn intrinsic_fallback_height_in_item_and_positioned_layout() {
    for parent in [
        "display:flex;align-items:start",
        "display:grid;align-items:start",
        "position:relative",
    ] {
        let pos = if parent.starts_with("position") {
            "position:absolute;top:0;left:0;"
        } else {
            ""
        };
        for (extra, expected) in [("", 25), ("height:12px", 12), ("max-height:18px", 18)] {
            let frame = render(&format!(
                "<!doctype html><style>body{{margin:0}}div{{{parent}}}section{{{pos}background:red;width:50px;container-type:size;contain-intrinsic-size:auto 25px;{extra}}}</style><div><section></section></div>"
            ));
            assert_eq!(red_height_of(&frame), expected, "{parent} {extra}");
        }
    }
}

// ---------- flex-basis and grid tracks ----------

#[test]
fn flex_basis_calc_size_is_used_in_flex_layout() {
    // `stretch` is the 400px flex container, 10% is 40px: 400 / 2 - 40 = 160.
    let frame = render(
        "<!doctype html><style>body{margin:0;background:#fff}\
         .f{display:flex;width:400px}\
         .i{background:red;height:10px;flex:0 0 calc-size(stretch, size / 2 - 10%)}\
         </style><div class=f><div class=i></div></div>",
    );
    assert_eq!(red_width_of(&frame), 160);
    // `content` is the 80px max-content width of the two inline-block children; its half is
    // 40px and overrides the item's 300px width.
    let frame = render(
        "<!doctype html><style>body{margin:0;background:#fff}\
         .f{display:flex;width:400px}\
         .i{background:red;height:10px;width:300px;font-size:0;line-height:0;\
         flex:0 0 calc-size(content, size / 2)}\
         .c{display:inline-block;width:40px;height:10px;vertical-align:top}\
         </style><div class=f><div class=i><span class=c></span><span class=c></span></div></div>",
    );
    assert_eq!(red_width_of(&frame), 40);
}

#[test]
fn grid_track_calc_size_is_used_in_layout() {
    // `stretch` is the 400px grid container; half of it is the 200px first track, and the item
    // stretches to that track.
    let frame = render(
        "<!doctype html><style>body{margin:0;background:#fff}\
         .g{display:grid;width:400px;\
         grid-template-columns:calc-size(stretch, size / 2) 100px}\
         .i{background:red;height:10px}\
         </style><div class=g><div class=i></div><div></div></div>",
    );
    assert_eq!(red_width_of(&frame), 200);
    // The item's 80px max-content contribution is the track's basis; half of it is 40px.
    let frame = render(
        "<!doctype html><style>body{margin:0;background:#fff}\
         .g{display:grid;width:400px;\
         grid-template-columns:calc-size(max-content, size / 2) 100px}\
         .i{background:red;height:10px;font-size:0;line-height:0}\
         .c{display:inline-block;width:80px;height:10px;vertical-align:top}\
         </style><div class=g><div class=i><span class=c></span></div><div></div></div>",
    );
    assert_eq!(red_width_of(&frame), 40);
}
