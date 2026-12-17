//! `<select multiple>` and `<select size=N>` (N > 1) list boxes: their height in rows, one
//! line per option, the highlight of selected options, click / Shift+click / Ctrl+click /
//! arrow-key selection and form submission of every selected option.

use std::sync::Arc;

use lode_net::{Method, MockFetcher};
use lodestone::{
    AllowAll, Engine, EngineConfig, Frame, InputEvent, Key, LoadMode, Modifiers, NodeHandle,
    PointerButton, Url, View, ViewConfig, ViewEvent, ViewServices,
};

const PAGE: &str = "https://example.test/dir/page.html";

fn render(body: &str, w: u32, h: u32) -> (View, Frame) {
    let engine = Engine::new(EngineConfig::default());
    let mut view = engine.create_view(
        ViewConfig {
            width: w,
            height: h,
            scale_factor: 1.0,
        },
        Box::new(AllowAll),
    );
    view.load_html(
        &format!("<!DOCTYPE html><style>body{{margin:0;background:#fff}}</style>{body}"),
        Url::parse("https://example.test/").unwrap(),
    );
    let f = view.render();
    (view, f)
}

fn setup(body: &str) -> (View, Arc<MockFetcher>) {
    let mock = Arc::new(MockFetcher::new());
    let engine = Engine::new(EngineConfig::default());
    let mut v = engine.create_view_with(
        ViewConfig {
            width: 400,
            height: 300,
            scale_factor: 1.0,
        },
        ViewServices {
            delegate: Box::new(AllowAll),
            fetcher: Some(mock.clone()),
            policy: None,
        },
    );
    v.load_html(
        &format!("<!DOCTYPE html><style>body{{margin:0;background:#fff}}</style>{body}"),
        Url::parse(PAGE).unwrap(),
    );
    v.set_load_mode(LoadMode::Immediate);
    v.drain_events();
    (v, mock)
}

fn px(f: &Frame, x: u32, y: u32) -> [u8; 4] {
    let i = ((y * f.width + x) * 4) as usize;
    [f.rgba[i], f.rgba[i + 1], f.rgba[i + 2], f.rgba[i + 3]]
}

fn is_white(p: [u8; 4]) -> bool {
    p[0] > 250 && p[1] > 250 && p[2] > 250
}

/// The bounding box `(x0, y0, x1, y1)` (exclusive end) of the non-white pixels.
fn bbox(f: &Frame) -> (u32, u32, u32, u32) {
    let (mut x0, mut y0, mut x1, mut y1) = (u32::MAX, u32::MAX, 0, 0);
    for y in 0..f.height {
        for x in 0..f.width {
            if !is_white(px(f, x, y)) {
                x0 = x0.min(x);
                y0 = y0.min(y);
                x1 = x1.max(x + 1);
                y1 = y1.max(y + 1);
            }
        }
    }
    assert!(x1 > 0, "nothing was painted");
    (x0, y0, x1, y1)
}

fn near(p: [u8; 4], c: [u8; 3]) -> bool {
    (0..3).all(|i| (i32::from(p[i]) - i32::from(c[i])).abs() <= 3)
}

fn is_highlight(p: [u8; 4]) -> bool {
    near(p, [51, 144, 255])
}

fn node(v: &mut View, id: &str) -> NodeHandle {
    v.mutate(|e| e.element_by_id(id)).unwrap().unwrap()
}

/// The centre of the painted area of the element `h` found by hit testing.
fn centre(v: &View, h: NodeHandle) -> (f32, f32) {
    let (mut x0, mut y0, mut x1, mut y1) = (f32::MAX, f32::MAX, 0f32, 0f32);
    for y in 0..300 {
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

fn click_with(v: &mut View, x: f32, y: f32, modifiers: Modifiers) {
    let button = PointerButton::Primary;
    v.send_input(InputEvent::PointerDown {
        x,
        y,
        button,
        modifiers,
    });
    v.send_input(InputEvent::PointerUp {
        x,
        y,
        button,
        modifiers,
    });
}

fn click(v: &mut View, x: f32, y: f32) {
    click_with(v, x, y, Modifiers::default());
}

fn key_with(v: &mut View, k: Key, modifiers: Modifiers) {
    for pressed in [true, false] {
        v.send_input(InputEvent::Key {
            key: k,
            modifiers,
            pressed,
        });
    }
}

fn key(v: &mut View, k: Key) {
    key_with(v, k, Modifiers::default());
}

fn selected(v: &View, ids: &[(&str, NodeHandle)]) -> Vec<bool> {
    ids.iter().map(|(_, h)| v.is_checked(*h).unwrap()).collect()
}

#[test]
fn list_box_height_is_its_rows() {
    // 10px font, line-height 1.2 (12px rows), border 1px top and bottom: 3 rows are 38px.
    for (attrs, options, rows) in [
        ("size=3", 3, 3),
        ("size=5", 5, 5),
        ("multiple", 4, 4),
        ("multiple size=2", 2, 2),
        ("multiple size=1", 4, 1),
    ] {
        let mut body = format!("<select style='font-size:10px;width:120px' {attrs}>");
        for i in 0..options + 5 {
            // White space between the options generates no line of its own.
            body.push_str(&format!("\n  <option>Option {i}</option>"));
        }
        body.push_str("\n</select>");
        let (_v, f) = render(&body, 200, 200);
        let (x0, y0, x1, y1) = bbox(&f);
        assert_eq!(x1 - x0, 120, "{attrs}");
        assert_eq!(y1 - y0, rows * 12 + 2, "{attrs}");
        assert_eq!(x0, 0, "{attrs}");
    }
    // A `size` of 0, garbage or 1 without `multiple` is a drop-down (one line, with an arrow).
    for attrs in ["size=1", "size=0", "size=abc"] {
        let (_v, f) = render(
            &format!(
                "<select style='font-size:10px;width:120px' {attrs}><option>One</option></select>"
            ),
            200,
            100,
        );
        let (_, y0, _, y1) = bbox(&f);
        assert!(y1 - y0 < 30, "{attrs}: {}", y1 - y0);
    }
}

#[test]
fn each_option_is_a_line_and_selected_options_are_highlighted() {
    let (mut v, f) = render(
        "<select id=s name=s size=3 style='font-size:10px;width:120px'>\
         <option> One </option><option selected>Two</option><option>Three</option></select>",
        200,
        120,
    );
    let (x0, y0, x1, y1) = bbox(&f);
    assert_eq!((x1 - x0, y1 - y0), (120, 38));
    // Row 1 (`Two`, the second option) is highlighted across the select's content width.
    let row = |i: u32| y0 + 1 + i * 12 + 6;
    assert!(is_highlight(px(&f, x0 + 100, row(1))), "row 1 highlight");
    assert!(is_white(px(&f, x0 + 100, row(0))), "row 0 white");
    assert!(is_white(px(&f, x0 + 100, row(2))), "row 2 white");
    // The selected option's text is white on the highlight; unselected text is dark.
    let white_text = (x0 + 1..x1 - 1)
        .filter(|&x| {
            let p = px(&f, x, row(1));
            p[0] > 250 && p[1] > 250 && p[2] > 250
        })
        .count();
    assert!(white_text > 3, "white glyph pixels: {white_text}");
    let dark = (x0 + 1..x1 - 1)
        .filter(|&x| {
            let p = px(&f, x, row(0));
            p[0] < 100 && p[1] < 100 && p[2] < 100
        })
        .count();
    assert!(dark > 3, "dark glyph pixels: {dark}");
    // Options are one line each: options 4 and 5 are clipped by the fixed height.
    let (_v2, f2) = render(
        "<select size=3 style='font-size:10px;width:120px'>\
         <option>One</option><option selected>Two</option>\
         <option>Three</option><option selected>Four</option>\
         <option selected>Five</option></select>",
        200,
        120,
    );
    let (_, _, _, y1) = bbox(&f2);
    assert_eq!(y1, 38);
    // Selecting another option moves the highlight (a single-selection list box).
    let s = node(&mut v, "s");
    assert!(v.set_form_value(s, "Three"));
    let f = v.render();
    assert!(is_white(px(&f, x0 + 100, row(1))), "old row cleared");
    assert!(is_highlight(px(&f, x0 + 100, row(2))), "new row");
    // The same for a `multiple` list box: the default is 4 rows.
    let (_v, f) = render(
        "<select multiple style='font-size:10px;width:120px'>\
         <option selected>One</option><option>Two</option></select>",
        200,
        120,
    );
    let (x0, y0, x1, y1) = bbox(&f);
    assert_eq!((x1 - x0, y1 - y0), (120, 50));
    assert!(is_highlight(px(&f, x0 + 100, y0 + 1 + 6)), "first row");
    assert!(is_white(px(&f, x0 + 100, y0 + 1 + 12 + 6)), "second row");
    // An author `display: none` still hides an option; an author height wins over the hint.
    let (_v, f) = render(
        "<style>option.hide{display:none}select{height:20px}</style>\
         <select size=3 style='font-size:10px;width:120px'>\
         <option>One</option><option class=hide>Two</option><option>Three</option></select>",
        200,
        120,
    );
    let (_, _, _, y1) = bbox(&f);
    assert_eq!(y1, 20);
}

#[test]
fn multiple_list_box_selects_by_click_ctrl_shift_and_arrows() {
    let (mut v, _mock) = setup(
        "<form action=/go method=get>\
         <select id=s name=s multiple size=4 style='font-size:10px;width:120px'>\
         <option id=a value=a>A</option><option id=b value=b>B</option>\
         <option id=c value=c disabled>C</option><option id=d value=d>D</option>\
         </select><button id=go>Go</button></form>",
    );
    let a = node(&mut v, "a");
    let b = node(&mut v, "b");
    let c = node(&mut v, "c");
    let d = node(&mut v, "d");
    let all = [("a", a), ("b", b), ("c", c), ("d", d)];
    assert_eq!(selected(&v, &all), [false, false, false, false]);
    let ca = centre(&v, a);
    let cb = centre(&v, b);
    let cd = centre(&v, d);
    // A plain click selects only the clicked option.
    click(&mut v, ca.0, ca.1);
    assert_eq!(selected(&v, &all), [true, false, false, false]);
    // Ctrl + click adds an option.
    let ctrl = Modifiers {
        ctrl: true,
        ..Modifiers::default()
    };
    click_with(&mut v, cb.0, cb.1, ctrl);
    assert_eq!(selected(&v, &all), [true, true, false, false]);
    // Ctrl + click again removes it.
    click_with(&mut v, cb.0, cb.1, ctrl);
    assert_eq!(selected(&v, &all), [true, false, false, false]);
    // Shift + click extends from the anchor to the clicked option, skipping disabled ones.
    click_with(&mut v, cb.0, cb.1, ctrl);
    assert_eq!(selected(&v, &all), [true, true, false, false]);
    let shift = Modifiers {
        shift: true,
        ..Modifiers::default()
    };
    click_with(&mut v, cd.0, cd.1, shift);
    assert_eq!(selected(&v, &all), [false, true, false, true]);
    // A disabled option ignores clicks.
    let cc = centre(&v, c);
    click(&mut v, cc.0, cc.1);
    click_with(&mut v, cc.0, cc.1, ctrl);
    assert_eq!(selected(&v, &all), [false, true, false, true]);
    // ArrowUp / ArrowDown select one option (a multiple list box without Shift).
    key(&mut v, Key::ArrowUp);
    assert_eq!(selected(&v, &all), [false, true, false, false]);
    key(&mut v, Key::ArrowUp);
    assert_eq!(selected(&v, &all), [true, false, false, false]);
    key(&mut v, Key::ArrowDown);
    assert_eq!(selected(&v, &all), [false, true, false, false]);
    // Shift + ArrowDown extends the range from the anchor.
    key_with(&mut v, Key::ArrowDown, shift);
    assert_eq!(selected(&v, &all), [false, true, false, true]);
    assert_eq!(v.scroll_y(), 0.0, "the keys were consumed");
}

#[test]
fn single_selection_list_box_selects_one_option_and_submits_it() {
    let (mut v, mock) = setup(
        "<form action=/go method=get>\
         <select id=s name=s size=3 style='font-size:10px;width:120px'>\
         <option id=a value=a>A</option><option id=b value=b>B</option>\
         <option id=c value=c>C</option></select>\
         <button id=go>Go</button></form>",
    );
    let a = node(&mut v, "a");
    let b = node(&mut v, "b");
    let c = node(&mut v, "c");
    let all = [("a", a), ("b", b), ("c", c)];
    // A list box has no implicit first selection.
    assert_eq!(selected(&v, &all), [false, false, false]);
    let ca = centre(&v, a);
    let cb = centre(&v, b);
    click(&mut v, cb.0, cb.1);
    assert_eq!(selected(&v, &all), [false, true, false]);
    // Ctrl + click and Shift + click keep a single selection.
    let ctrl = Modifiers {
        ctrl: true,
        ..Modifiers::default()
    };
    let shift = Modifiers {
        shift: true,
        ..Modifiers::default()
    };
    click_with(&mut v, ca.0, ca.1, ctrl);
    assert_eq!(selected(&v, &all), [true, false, false]);
    click_with(&mut v, cb.0, cb.1, shift);
    assert_eq!(selected(&v, &all), [false, true, false]);
    // ArrowDown / ArrowUp move the single selection.
    key(&mut v, Key::ArrowDown);
    assert_eq!(selected(&v, &all), [false, false, true]);
    key(&mut v, Key::ArrowUp);
    assert_eq!(selected(&v, &all), [false, true, false]);
    // A GET submission sends the one selected option.
    ok_page(&mock, "https://example.test/go?s=b", "Done");
    let go = node(&mut v, "go");
    let cg = centre(&v, go);
    click(&mut v, cg.0, cg.1);
    let seen = mock.calls();
    assert_eq!(seen.len(), 1);
    assert_eq!(seen[0].method, Method::Get);
    assert_eq!(
        seen[0].url.as_str(),
        "https://example.test/go?s=b",
        "{:?}",
        seen[0].url
    );
}

#[test]
fn forms_submit_every_selected_option_of_a_multiple_list_box() {
    let (mut v, mock) = setup(
        "<form action=/submit method=post>\
         <select id=s name=s multiple size=4 style='font-size:10px;width:120px'>\
         <option id=a value=one selected>A</option><option id=b value=two>B</option>\
         <option id=c value=three selected disabled>C</option>\
         <option id=d value='four x' selected>D</option></select>\
         <button id=go>Go</button></form>",
    );
    let a = node(&mut v, "a");
    let b = node(&mut v, "b");
    let d = node(&mut v, "d");
    let initial = [("a", a), ("b", b), ("d", d)];
    assert_eq!(selected(&v, &initial), [true, false, true]);
    // Ctrl + click adds option B: the submission sends every selected option in tree order.
    let cb = centre(&v, b);
    click_with(
        &mut v,
        cb.0,
        cb.1,
        Modifiers {
            ctrl: true,
            ..Modifiers::default()
        },
    );
    assert_eq!(selected(&v, &initial), [true, true, true]);
    ok_page(&mock, "https://example.test/submit", "Posted");
    let go = node(&mut v, "go");
    let cg = centre(&v, go);
    click(&mut v, cg.0, cg.1);
    let seen = mock.calls();
    assert_eq!(seen.len(), 1);
    assert_eq!(seen[0].method, Method::Post);
    assert_eq!(seen[0].body.as_deref(), Some(&b"s=one&s=two&s=four+x"[..]));
    let events = v.drain_events();
    assert!(
        events
            .iter()
            .any(|e| matches!(e, ViewEvent::NavigationStarted { url, .. } if url.as_str() == "https://example.test/submit"))
    );
}

#[test]
fn a_disabled_list_box_ignores_clicks_and_keys() {
    let (mut v, _mock) = setup(
        "<select id=s name=s multiple size=3 disabled style='font-size:10px;width:120px'>\
         <option id=a value=a>A</option><option id=b value=b>B</option></select>",
    );
    let a = node(&mut v, "a");
    let b = node(&mut v, "b");
    let all = [("a", a), ("b", b)];
    let ca = centre(&v, a);
    click(&mut v, ca.0, ca.1);
    assert_eq!(selected(&v, &all), [false, false]);
    key(&mut v, Key::ArrowDown);
    assert_eq!(selected(&v, &all), [false, false]);
}

fn ok_page(mock: &MockFetcher, url: &str, title: &str) {
    mock.respond(
        url,
        200,
        &[("Content-Type", "text/html")],
        format!("<!DOCTYPE html><title>{title}</title><p>{title}</p>").as_bytes(),
    );
}

#[test]
fn a_hostile_list_box_stays_bounded() {
    let mut body = String::from("<select id=s multiple size=99999>");
    for i in 0..600 {
        body.push_str(&format!("<option value={i}>Option {i}</option>"));
    }
    body.push_str("</select>");
    let (mut v, f) = render(&body, 200, 200);
    assert_eq!(f.width, 200);
    // Clicks and arrows on a huge list box stay bounded (the height is capped at 1000
    // rows, and the option scans at 512 nodes).
    click(&mut v, 20.0, 20.0);
    key(&mut v, Key::ArrowDown);
    key(&mut v, Key::ArrowDown);
}
