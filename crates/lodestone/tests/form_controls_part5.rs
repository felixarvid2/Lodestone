//! Form controls part 5 (`progress`, `meter`, `input type=range|color|file` and `<dialog>`),
//! end to end through `View`: pixels of the bars, the slider's thumb and its interaction, the
//! swatch, and submission of the sanitized values.

use std::sync::Arc;

use lode_net::MockFetcher;
use lodestone::{
    AllowAll, Engine, EngineConfig, Frame, InputEvent, Key, Modifiers, NodeHandle, PointerButton,
    Url, View, ViewConfig, ViewEvent, ViewServices,
};

const PAGE: &str = "https://example.test/dir/page.html";

fn view_with(body: &str, mock: Option<Arc<MockFetcher>>) -> View {
    let engine = Engine::new(EngineConfig::default());
    let mut v = engine.create_view_with(
        ViewConfig {
            width: 400,
            height: 200,
            scale_factor: 1.0,
        },
        ViewServices {
            delegate: Box::new(AllowAll),
            fetcher: mock.map(|m| m as Arc<dyn lodestone::Fetcher>),
            policy: None,
        },
    );
    v.load_html(
        &format!("<!DOCTYPE html><style>body{{margin:0;background:#fff}}</style>{body}"),
        Url::parse(PAGE).unwrap(),
    );
    v.set_load_mode(lodestone::LoadMode::Immediate);
    v.drain_events();
    v
}

fn view(body: &str) -> View {
    view_with(body, None)
}

fn px(f: &Frame, x: u32, y: u32) -> [u8; 4] {
    let i = ((y * f.width + x) * 4) as usize;
    [f.rgba[i], f.rgba[i + 1], f.rgba[i + 2], f.rgba[i + 3]]
}

fn near(p: [u8; 4], c: [u8; 3]) -> bool {
    (0..3).all(|i| (i32::from(p[i]) - i32::from(c[i])).abs() <= 6)
}

/// The bounding box `(x0, y0, x1, y1)` (end exclusive) of the pixels `pred` accepts.
fn bbox(f: &Frame, pred: impl Fn([u8; 4]) -> bool) -> Option<(u32, u32, u32, u32)> {
    let (mut x0, mut y0, mut x1, mut y1) = (u32::MAX, u32::MAX, 0, 0);
    for y in 0..f.height {
        for x in 0..f.width {
            if pred(px(f, x, y)) {
                x0 = x0.min(x);
                y0 = y0.min(y);
                x1 = x1.max(x + 1);
                y1 = y1.max(y + 1);
            }
        }
    }
    (x1 > 0).then_some((x0, y0, x1, y1))
}

fn not_white(p: [u8; 4]) -> bool {
    p[0] < 250 || p[1] < 250 || p[2] < 250
}

/// Strong blue (the progress fill and the slider accent).
fn is_blue(p: [u8; 4]) -> bool {
    p[2] > 200 && p[0] < 60 && p[1] > 90
}

fn node(v: &mut View, id: &str) -> NodeHandle {
    v.mutate(|e| e.element_by_id(id)).unwrap().unwrap()
}

fn centre(v: &View, h: NodeHandle) -> (f32, f32) {
    let (mut x0, mut y0, mut x1, mut y1) = (f32::MAX, f32::MAX, 0f32, 0f32);
    for y in 0..200 {
        for x in 0..400 {
            if v.hit_test(x as f32, y as f32).is_some_and(|r| r.node == h) {
                x0 = x0.min(x as f32);
                y0 = y0.min(y as f32);
                x1 = x1.max(x as f32);
                y1 = y1.max(y as f32);
            }
        }
    }
    assert!(x1 > 0.0, "element not hit anywhere");
    ((x0 + x1) / 2.0, (y0 + y1) / 2.0)
}

fn pointer(v: &mut View, down: Option<bool>, x: f32, y: f32) {
    let (button, modifiers) = (PointerButton::Primary, Modifiers::default());
    v.send_input(match down {
        Some(true) => InputEvent::PointerDown {
            x,
            y,
            button,
            modifiers,
        },
        Some(false) => InputEvent::PointerUp {
            x,
            y,
            button,
            modifiers,
        },
        None => InputEvent::PointerMove { x, y },
    });
}

fn key(v: &mut View, k: Key) {
    for pressed in [true, false] {
        v.send_input(InputEvent::Key {
            key: k,
            modifiers: Modifiers::default(),
            pressed,
        });
    }
}

fn value(v: &mut View, id: &str) -> String {
    let h = node(v, id);
    v.form_value(h).unwrap()
}

fn changes(v: &mut View) -> usize {
    v.drain_events()
        .iter()
        .filter(|e| matches!(e, ViewEvent::FormControlChanged { .. }))
        .count()
}

// ---- progress ----

fn fill(body: &str) -> Option<(u32, u32, u32, u32)> {
    let mut v = view(body);
    let f = v.render();
    bbox(&f, is_blue)
}

#[test]
fn progress_fill_is_proportional() {
    let width = |b: &str| fill(b).map_or(0, |(x0, _, x1, _)| x1 - x0);
    assert_eq!(width("<progress value=0></progress>"), 0);
    assert!(width("<progress value=0.5></progress>").abs_diff(80) <= 2);
    assert!(width("<progress value=1></progress>").abs_diff(160) <= 2);
    // `max` scales it, values outside 0..max clamp, and `max <= 0` or junk is 1.
    assert!(width("<progress value=2 max=4></progress>").abs_diff(80) <= 2);
    assert!(width("<progress value=9 max=4></progress>").abs_diff(160) <= 2);
    assert_eq!(width("<progress value=-3 max=4></progress>"), 0);
    assert!(width("<progress value=0.5 max=0></progress>").abs_diff(80) <= 2);
    assert!(width("<progress value=0.25 max=junk></progress>").abs_diff(40) <= 2);
}

#[test]
fn the_progress_bar_is_10em_by_1em_with_a_grey_track() {
    let mut v = view("<progress value=0></progress>");
    let f = v.render();
    let (x0, y0, x1, y1) = bbox(&f, not_white).unwrap();
    assert!((x1 - x0).abs_diff(160) <= 1, "{}", x1 - x0);
    // The bar is in the middle half of its box.
    assert!((y1 - y0).abs_diff(8) <= 1, "{}", y1 - y0);
    // The middle of the track is light grey; the ends are rounded (the corner stays white).
    assert!(near(px(&f, x0 + 80, y0 + 4), [239, 239, 239]));
    assert!(!not_white(px(&f, x0, y0)));
    // The size follows the font size.
    let mut v = view("<progress value=0 style='font-size:10px'></progress>");
    let f = v.render();
    let (x0, _, x1, _) = bbox(&f, not_white).unwrap();
    assert!((x1 - x0).abs_diff(100) <= 1);
}

#[test]
fn an_indeterminate_progress_is_a_static_partial_bar() {
    let (x0, _, x1, _) = fill("<progress></progress>").expect("a bar is drawn");
    // The middle 40% in blue, nothing at either end of the track, and the same on every frame.
    assert!((x1 - x0).abs_diff(64) <= 2, "{}", x1 - x0);
    assert!(x0 > 40 && x1 < 120, "{x0}..{x1}");
    let mut v = view("<progress></progress>");
    let a = v.render();
    let b = v.render();
    assert_eq!(a.rgba, b.rgba);
    // A value that is not a number is indeterminate too.
    assert!(fill("<progress value=abc></progress>").is_some());
}

// ---- meter ----

fn meter_colour(body: &str) -> [u8; 4] {
    let mut v = view(body);
    let f = v.render();
    let (x0, y0, _, y1) = bbox(&f, not_white).unwrap();
    // 6 px in from the left edge, in the middle of the bar: inside any non-empty fill.
    px(&f, x0 + 6, (y0 + y1) / 2)
}

#[test]
fn meter_colours_follow_the_regions() {
    let good = [16, 124, 16];
    let warn = [255, 185, 0];
    let bad = [216, 59, 1];
    // Optimum in the high region: a value there is good, the middle suboptimal, the low bad.
    let m =
        |value: &str| format!("<meter min=0 max=10 low=3 high=7 optimum=9 value={value}></meter>");
    assert!(near(meter_colour(&m("9")), good));
    assert!(near(meter_colour(&m("5")), warn));
    assert!(near(meter_colour(&m("2")), bad));
    // Optimum in the low region mirrors it.
    let l =
        |value: &str| format!("<meter min=0 max=10 low=3 high=7 optimum=1 value={value}></meter>");
    assert!(near(meter_colour(&l("1")), good));
    assert!(near(meter_colour(&l("5")), warn));
    assert!(near(meter_colour(&l("9")), bad));
    // Optimum in the middle: both ends are suboptimal.
    let c =
        |value: &str| format!("<meter min=0 max=10 low=3 high=7 optimum=5 value={value}></meter>");
    assert!(near(meter_colour(&c("5")), good));
    assert!(near(meter_colour(&c("1")), warn));
    assert!(near(meter_colour(&c("9")), warn));
    // Defaults: min 0, max 1, no low / high: everything is the optimum region.
    assert!(near(meter_colour("<meter value=0.7></meter>"), good));
}

#[test]
fn meter_fill_is_proportional_and_clamped() {
    let w = |body: &str| {
        let mut v = view(body);
        let f = v.render();
        let (x0, _, x1, _) = bbox(&f, |p| {
            near(p, [16, 124, 16]) || near(p, [255, 185, 0]) || near(p, [216, 59, 1])
        })
        .map_or((0, 0, 0, 0), |b| b);
        x1 - x0
    };
    assert!(w("<meter value=0.5></meter>").abs_diff(40) <= 2);
    assert!(w("<meter min=10 max=20 value=15></meter>").abs_diff(40) <= 2);
    assert!(w("<meter value=7></meter>").abs_diff(76) <= 2);
    assert_eq!(w("<meter value=-1></meter>"), 0);
    // A meter without a value is empty.
    assert_eq!(w("<meter></meter>"), 0);
}

// ---- range ----

const SLIDER: &str = "<input type=range id=r>";

/// The `(x0, x1)` columns of the thumb: the columns with a tall run of accent pixels.
fn thumb(f: &Frame) -> (u32, u32) {
    let cols: Vec<u32> = (0..f.width)
        .filter(|&x| (0..f.height).filter(|&y| is_blue(px(f, x, y))).count() >= 8)
        .collect();
    (*cols.first().expect("a thumb"), *cols.last().unwrap() + 1)
}

fn thumb_centre(v: &mut View) -> f32 {
    let f = v.render();
    let (a, b) = thumb(&f);
    (a + b) as f32 / 2.0
}

#[test]
fn range_defaults_to_the_midpoint_and_draws_a_thumb() {
    let mut v = view(SLIDER);
    assert_eq!(value(&mut v, "r"), "50");
    // 2 px margin, 129 px wide: the thumb (16 px) is centred in the middle of the box.
    let f = v.render();
    let (a, b) = thumb(&f);
    assert!((b - a).abs_diff(16) <= 4, "{}", b - a);
    assert!(((a + b) as f32 / 2.0 - 66.5).abs() <= 1.5, "{a} {b}");
    // The track left of the thumb is the accent colour, right of it grey.
    let (_, y0, _, y1) = bbox(&f, is_blue).unwrap();
    let mid = (y0 + y1) / 2;
    assert!(is_blue(px(&f, a - 10, mid)));
    assert!(near(px(&f, b + 10, mid), [239, 239, 239]));
    assert!(!not_white(px(&f, 140, mid)));
}

#[test]
fn the_thumb_follows_the_value() {
    let centre_of = |attrs: &str| {
        let mut v = view(&format!("<input type=range id=r {attrs}>"));
        thumb_centre(&mut v)
    };
    // The centre runs from 2 + 8 to 2 + 129 - 8.
    assert!((centre_of("value=0") - 10.0).abs() <= 1.5);
    assert!((centre_of("value=100") - 123.0).abs() <= 1.5);
    assert!((centre_of("value=25") - (10.0 + 113.0 * 0.25)).abs() <= 1.5);
    assert!((centre_of("min=10 max=20 value=15") - 66.5).abs() <= 1.5);
    // Out of range and junk values are sanitized.
    assert!((centre_of("value=900") - 123.0).abs() <= 1.5);
    assert!((centre_of("value=abc") - 66.5).abs() <= 1.5);
}

#[test]
fn form_value_is_sanitized() {
    let mut v = view(
        "<input type=range id=a min=0 max=10 step=3 value=5>\
         <input type=range id=b min=20 max=10 value=99>\
         <input type=range id=c step=any value=33.3>\
         <input type=range id=d min=0 max=1 step=0.1 value=0.30000000000000004>\
         <input type=range id=e value=-5>",
    );
    // Steps from 0 are 0, 3, 6, 9: 5 is nearest 6.
    assert_eq!(value(&mut v, "a"), "6");
    // max < min makes max = min.
    assert_eq!(value(&mut v, "b"), "20");
    assert_eq!(value(&mut v, "c"), "33.3");
    assert_eq!(value(&mut v, "d"), "0.3");
    assert_eq!(value(&mut v, "e"), "0");
}

#[test]
fn a_press_sets_the_value_from_x_and_a_drag_follows() {
    let mut v = view(SLIDER);
    let r = node(&mut v, "r");
    let (_, y) = centre(&v, r);
    pointer(&mut v, Some(true), 100.5, y);
    assert_eq!(value(&mut v, "r"), "80");
    assert_eq!(changes(&mut v), 1);
    let f = v.render();
    let (a, b) = thumb(&f);
    assert!(((a + b) as f32 / 2.0 - 100.5).abs() <= 1.5);
    // Dragging updates the value, also beyond the ends and with the pointer off the control.
    pointer(&mut v, None, 40.5, y + 60.0);
    assert_eq!(value(&mut v, "r"), "27");
    pointer(&mut v, None, 390.0, y);
    assert_eq!(value(&mut v, "r"), "100");
    pointer(&mut v, None, 0.0, y);
    assert_eq!(value(&mut v, "r"), "0");
    pointer(&mut v, Some(false), 0.0, y);
    // After the release the pointer no longer changes it.
    pointer(&mut v, None, 60.0, y);
    assert_eq!(value(&mut v, "r"), "0");
    // A press on the thumb itself keeps the value that sits under the pointer.
    pointer(&mut v, Some(true), 10.0, y);
    pointer(&mut v, Some(false), 10.0, y);
    assert_eq!(value(&mut v, "r"), "0");
}

#[test]
fn a_press_snaps_to_the_step() {
    let mut v = view("<input type=range id=r min=0 max=10 step=5>");
    let r = node(&mut v, "r");
    let (_, y) = centre(&v, r);
    // 70% of the way: nearest of 0, 5, 10 is 5 (7 rounds to 5).
    pointer(&mut v, Some(true), 2.0 + 8.0 + 113.0 * 0.7, y);
    assert_eq!(value(&mut v, "r"), "5");
    pointer(&mut v, Some(false), 0.0, y);
}

#[test]
fn arrow_page_home_and_end_keys() {
    let mut v = view("<input type=range id=r style='outline:0' min=0 max=100 step=5 value=50>");
    let r = node(&mut v, "r");
    let (x, y) = centre(&v, r);
    // Focus it with a click that lands on the current value.
    pointer(&mut v, Some(true), x, y);
    pointer(&mut v, Some(false), x, y);
    assert_eq!(value(&mut v, "r"), "50");
    v.drain_events();
    for (k, want) in [
        (Key::ArrowRight, "55"),
        (Key::ArrowUp, "60"),
        (Key::PageUp, "70"),
        (Key::ArrowLeft, "65"),
        (Key::ArrowDown, "60"),
        (Key::PageDown, "50"),
        (Key::End, "100"),
        (Key::ArrowRight, "100"),
        (Key::Home, "0"),
        (Key::ArrowLeft, "0"),
    ] {
        key(&mut v, k);
        assert_eq!(value(&mut v, "r"), want, "{k:?}");
    }
    // Eight of the ten keys changed the value; the two at an end did not.
    assert_eq!(changes(&mut v), 8);
    // The thumb moved to the start.
    assert!((thumb_centre(&mut v) - 10.0).abs() <= 1.5);
}

#[test]
fn keys_on_a_slider_without_step_use_one_percent() {
    let mut v = view("<input type=range id=r step=any min=0 max=10 value=5>");
    let r = node(&mut v, "r");
    let (x, y) = centre(&v, r);
    pointer(&mut v, Some(true), x, y);
    pointer(&mut v, Some(false), x, y);
    let before: f64 = value(&mut v, "r").parse().unwrap();
    key(&mut v, Key::ArrowRight);
    let after: f64 = value(&mut v, "r").parse().unwrap();
    assert!((after - before - 0.1).abs() < 0.02, "{before} {after}");
}

#[test]
fn a_disabled_slider_ignores_input() {
    let mut v = view("<input type=range id=r value=30 disabled>");
    let r = node(&mut v, "r");
    let (_, y) = centre(&v, r);
    pointer(&mut v, Some(true), 100.0, y);
    pointer(&mut v, None, 20.0, y);
    pointer(&mut v, Some(false), 20.0, y);
    key(&mut v, Key::ArrowRight);
    key(&mut v, Key::End);
    assert_eq!(value(&mut v, "r"), "30");
    assert_eq!(changes(&mut v), 0);
    // It is drawn grey, not in the accent colour.
    let f = v.render();
    assert!(bbox(&f, is_blue).is_none());
    // In a disabled fieldset too.
    let mut v = view("<fieldset disabled><input type=range id=r value=30></fieldset>");
    let r = node(&mut v, "r");
    let (_, y) = centre(&v, r);
    pointer(&mut v, Some(true), 100.0, y);
    pointer(&mut v, Some(false), 100.0, y);
    assert_eq!(value(&mut v, "r"), "30");
}

#[test]
fn set_form_value_sanitizes_a_slider() {
    let mut v = view("<input type=range id=r min=0 max=10 step=2>");
    let r = node(&mut v, "r");
    assert!(v.set_form_value(r, "7"));
    assert_eq!(value(&mut v, "r"), "8");
    assert!(v.set_form_value(r, "junk"));
    assert_eq!(value(&mut v, "r"), "6");
    assert!(v.set_form_value(r, "400"));
    assert_eq!(value(&mut v, "r"), "10");
}

#[test]
fn the_sanitized_values_are_submitted() {
    let mock = Arc::new(MockFetcher::new());
    mock.respond(
        "https://example.test/go?r=75&c=%23ff8000&k=%23000000&f=1",
        200,
        &[("Content-Type", "text/html")],
        b"<!DOCTYPE html><title>Done</title>",
    );
    let mut v = view_with(
        "<form action=/go>\
         <input type=range id=r name=r value=40>\
         <input type=color name=c value=#FF8000>\
         <input type=color name=k value=orange>\
         <input type=file name=file>\
         <input type=hidden name=f value=1>\
         <input type=range name=off value=3 disabled></form>",
        Some(mock),
    );
    let r = node(&mut v, "r");
    let (_, y) = centre(&v, r);
    // Press at 75% and release, then Enter in the slider submits the form.
    pointer(&mut v, Some(true), 2.0 + 8.0 + 113.0 * 0.75, y);
    pointer(&mut v, Some(false), 0.0, y);
    assert_eq!(value(&mut v, "r"), "75");
    key(&mut v, Key::Enter);
    let events = v.drain_events();
    let urls: Vec<&Url> = events
        .iter()
        .filter_map(|e| match e {
            ViewEvent::NavigationStarted { url, .. } => Some(url),
            _ => None,
        })
        .collect();
    assert_eq!(
        urls.len(),
        1,
        "the form was not submitted exactly once: {events:?}"
    );
    assert_eq!(
        urls[0].as_str(),
        "https://example.test/go?r=75&c=%23ff8000&k=%23000000&f=1"
    );
}

// ---- color ----

#[test]
fn a_colour_input_shows_a_swatch_and_sanitizes_its_value() {
    let mut v = view(
        "<input type=color id=a value=#FF8000>\
         <input type=color id=b value=red>\
         <input type=color id=c>\
         <input type=color id=d value='#12345'>",
    );
    assert_eq!(value(&mut v, "a"), "#ff8000");
    assert_eq!(value(&mut v, "b"), "#000000");
    assert_eq!(value(&mut v, "c"), "#000000");
    assert_eq!(value(&mut v, "d"), "#000000");
    let f = v.render();
    // The first control is 50 x 27 px at the origin; its swatch is in the middle.
    assert!(near(px(&f, 25, 13), [255, 128, 0]));
    // The second one (50 px further, plus inline spacing) is black.
    let b = node(&mut v, "b");
    let (bx, by) = centre(&v, b);
    assert!(near(px(&f, bx as u32, by as u32), [0, 0, 0]));
    // The border of the box is grey and the box is 50 px wide.
    let (x0, _, x1, _) = bbox(&f, |p| near(p, [255, 128, 0])).unwrap();
    assert!(x0 > 2 && x1 < 48, "{x0}..{x1}");
}

#[test]
fn clicking_a_colour_input_does_nothing() {
    let mut v = view("<input type=color id=a value=#00ff00>");
    let a = node(&mut v, "a");
    let (x, y) = centre(&v, a);
    pointer(&mut v, Some(true), x, y);
    pointer(&mut v, Some(false), x, y);
    key(&mut v, Key::Space);
    key(&mut v, Key::Enter);
    assert_eq!(value(&mut v, "a"), "#00ff00");
    assert_eq!(changes(&mut v), 0);
    let f = v.render();
    assert!(near(px(&f, 25, 13), [0, 255, 0]));
}

// ---- file ----

#[test]
fn a_file_input_has_a_button_and_the_name_of_its_file() {
    let mut v = view("<input type=file id=f name=f>");
    let f = v.render();
    let h = node(&mut v, "f");
    let (_, cy) = centre(&v, h);
    // A grey button face, and no face behind the text after it.
    assert!(near(px(&f, 8, cy as u32 - 8), [239, 239, 239]));
    assert!(near(px(&f, 200, cy as u32 - 8), [255, 255, 255]));
    // It has room for 34 digits.
    let width = (0..400u32)
        .filter(|&x| v.hit_test(x as f32, cy).is_some_and(|r| r.node == h))
        .count();
    assert_eq!(width, 253);
    // It has no value, never takes focus and is never submitted.
    assert_eq!(v.form_value(h), None);
    let (x, y) = centre(&v, h);
    pointer(&mut v, Some(true), x, y);
    pointer(&mut v, Some(false), x, y);
    key(&mut v, Key::Space);
    assert_eq!(changes(&mut v), 0);
}

// ---- dialog ----

#[test]
fn a_closed_dialog_is_hidden_and_an_open_one_is_shown() {
    let mut v = view("<p>before</p><dialog id=d><p style='color:#f00'>closed</p></dialog>");
    let f = v.render();
    assert!(
        bbox(&f, |p| p[0] > 200 && p[1] < 60).is_none(),
        "closed dialog painted"
    );
    let mut v = view(
        "<dialog id=d open style='font-size:20px'><div style='background:#f00;width:40px;height:30px'></div></dialog>",
    );
    let f = v.render();
    let (x0, y0, x1, y1) = bbox(&f, |p| p[0] > 200 && p[1] < 60).expect("open dialog is painted");
    assert_eq!((x1 - x0, y1 - y0), (40, 30));
    // Padding of 1em (20px) and a 3px medium border around the content: the box is
    // 40 + 2*20 + 2*3 wide and centred horizontally (`margin: auto` with both insets 0).
    let d = node(&mut v, "d");
    let (cx, _) = centre(&v, d);
    assert!((cx - 200.0).abs() <= 2.0, "{cx}");
    // White background with a black border.
    assert!(near(px(&f, x0 - 10, y0 + 5), [255, 255, 255]));
    assert!(near(px(&f, x0 - 20 - 2, y0 + 5), [0, 0, 0]));
}

#[test]
fn vertical_sliders_paint_and_drag_along_the_inline_axis() {
    for mode in ["vertical-lr", "vertical-rl"] {
        for (dir, lo, hi) in [("ltr", "0", "100"), ("rtl", "100", "0")] {
            let mut v = view(&format!(
                "<input type=range id=r value=50 style='display:block;width:16px;height:120px;margin:0;writing-mode:{mode};direction:{dir}'>"
            ));
            let f = v.render();
            assert_eq!(is_blue(px(&f, 8, 24)), dir == "ltr", "{mode} {dir}");
            assert_eq!(is_blue(px(&f, 8, 96)), dir == "rtl");
            pointer(&mut v, Some(true), 8., 2.);
            assert_eq!(value(&mut v, "r"), lo);
            pointer(&mut v, None, 8., 118.);
            assert_eq!(value(&mut v, "r"), hi);
            pointer(&mut v, Some(false), 8., 118.);
        }
    }
}

// ---- `::file-selector-button` (CSS Pseudo-Elements 4 §3.5) ----

fn blue_pixels(v: &mut View) -> usize {
    v.render()
        .rgba
        .chunks(4)
        .filter(|p| p[2] > 200 && p[0] < 60 && p[1] < 60)
        .count()
}

#[test]
fn a_file_selector_button_takes_its_author_style_and_hover_state() {
    let css = "body{margin:0;background:#fff} #f{width:300px} \
        input::file-selector-button{background-color:#00ff00;color:#fff;border:0;padding:4px 10px} \
        input::file-selector-button:hover{background-color:#0000ff} \
        input:disabled::file-selector-button{color:#ff0000}";
    let mut v = view(&format!(
        "<style>{css}</style><input type=file id=f><input type=file id=x disabled>"
    ));
    let h = node(&mut v, "f");
    let (_, cy) = centre(&v, h);
    let y = cy as u32;
    let f = v.render();
    // The button face is the author's green (not the UA's grey).
    assert!(near(px(&f, 4, y), [0, 255, 0]), "{:?}", px(&f, 4, y));
    // Hovering the input matches `::file-selector-button:hover` on its button.
    pointer(&mut v, None, 20.0, cy);
    assert!(blue_pixels(&mut v) > 100);
    // Moving the pointer away restores the green face.
    v.send_input(InputEvent::PointerLeave);
    let f = v.render();
    assert!(near(px(&f, 4, y), [0, 255, 0]), "{:?}", px(&f, 4, y));
    assert_eq!(blue_pixels(&mut v), 0);
}

#[test]
fn a_file_selector_button_restyles_after_a_class_change() {
    let mut v = view(
        "<style>body{margin:0;background:#fff} #f{width:300px} \
         input::file-selector-button{background-color:#00ff00;border:0;padding:4px 10px} \
         .hot::file-selector-button{background-color:#0000ff}</style>\
         <input type=file id=f>",
    );
    assert_eq!(blue_pixels(&mut v), 0);
    let h = node(&mut v, "f");
    let (_, cy) = centre(&v, h);
    v.mutate(|e| {
        e.set_attribute(h, "class", "hot");
    });
    let f = v.render();
    assert!(blue_pixels(&mut v) > 100);
    assert!(
        near(px(&f, 4, cy as u32), [0, 0, 255]),
        "{:?}",
        px(&f, 4, cy as u32)
    );
}

#[test]
fn a_file_selector_button_can_be_hidden() {
    let mut v = view(
        "<style>body{margin:0;background:#fff} \
         input::file-selector-button{display:none}</style><input type=file id=f>",
    );
    let f = v.render();
    // No button box: the file name text stays, on the white page.
    assert!(near(px(&f, 20, 10), [255, 255, 255]));
    let h = node(&mut v, "f");
    let (cx, cy) = centre(&v, h);
    assert!(cx > 20.0, "the input is still hit-testable");
    assert!(v.hit_test(cx, cy).is_some_and(|r| r.node == h));
}
