//! Form controls, part 1 (rendering from attributes), end to end through the `lodestone` API:
//! intrinsic sizes and painted content, checked with pixels (a control's outline and its mark are
//! found by scanning for non-white pixels, so the checks do not depend on the font).

use lodestone::{AllowAll, Engine, EngineConfig, Frame, Url, View, ViewConfig};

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

fn size(body: &str) -> (u32, u32) {
    let (_v, f) = render(body, 700, 300);
    let (x0, y0, x1, y1) = bbox(&f);
    (x1 - x0, y1 - y0)
}

/// The width and height of the painted box in px (the box fills the frame with its background).
fn some_size(f: &Frame) -> (f32, f32) {
    let (x0, y0, x1, y1) = bbox(f);
    ((x1 - x0) as f32, (y1 - y0) as f32)
}

fn count_pixels(f: &Frame, pred: impl Fn([u8; 4]) -> bool) -> usize {
    (0..f.height)
        .flat_map(|y| (0..f.width).map(move |x| (x, y)))
        .filter(|&(x, y)| pred(px(f, x, y)))
        .count()
}

/// Like [`count_pixels`], inside the painted box without its 4px of border and padding.
fn inner_count(f: &Frame, pred: impl Fn([u8; 4]) -> bool) -> usize {
    let (x0, y0, x1, y1) = bbox(f);
    (y0 + 4..y1 - 4)
        .flat_map(|y| (x0 + 4..x1 - 4).map(move |x| (x, y)))
        .filter(|&(x, y)| pred(px(f, x, y)))
        .count()
}

fn dark(p: [u8; 4]) -> bool {
    p[0] < 100 && p[1] < 100 && p[2] < 100
}

fn blue(p: [u8; 4]) -> bool {
    p[2] > 200 && p[0] < 60
}

#[test]
fn text_input_width_follows_the_size_attribute() {
    // Each character of the size adds the average width of one (8px here; the sum is
    // rounded up), to a field that has room for its widest; the default is 20 characters.
    let (w4, h4) = size("<input size=4>");
    let (w8, h8) = size("<input size=8>");
    let (w20, _) = size("<input>");
    let (w20b, _) = size("<input size=20>");
    assert_eq!(w20, w20b);
    assert_eq!((w8 - w4, w20 - w4), (32, 128));
    // One line of text with padding and borders: a normal input height.
    assert_eq!(h4, h8);
    assert!((18..=26).contains(&h4), "height {h4}");
    // Unknown types act as text; zero and garbage sizes fall back to the default.
    assert_eq!(size("<input type=frobnicate>").0, w20);
    assert_eq!(size("<input size=0>").0, w20);
    assert_eq!(size("<input size=abc>").0, w20);
    // Number, password, email, search, url and tel are text fields of the same size.
    for ty in ["number", "password", "email", "search", "url", "tel"] {
        assert_eq!(size(&format!("<input type={ty}>")).0, w20, "{ty}");
    }
}

#[test]
fn textarea_size_follows_cols_and_rows() {
    let (w10, h2) = size("<textarea cols=10 rows=2></textarea>");
    let (w20, h4) = size("<textarea cols=20 rows=4></textarea>");
    assert!(w20 > w10);
    assert!(h4 > h2);
    // Content sizes are proportional (3px of border and padding on each side, and 15px for a
    // scroll bar).
    assert!((i64::from(w20 - 21) - 2 * i64::from(w10 - 21)).abs() <= 1);
    assert!(((h4 - 6) as f32 / (h2 - 6) as f32 - 2.0).abs() < 0.1);
    assert_eq!(
        size("<textarea></textarea>"),
        size("<textarea cols=20 rows=2></textarea>")
    );
}

#[test]
fn field_sizing_content_input_follows_its_value_and_placeholder() {
    let style = "field-sizing:content;box-sizing:border-box;border:0;padding:0;\
                 background:#00f;color:transparent";
    let (mut v, f) = render(
        &format!("<input id=i placeholder=abc style='{style}'>"),
        400,
        60,
    );
    // The empty input is as wide as its placeholder (three characters).
    let (w0, h0) = some_size(&f);
    let i = v.mutate(|d| d.element_by_id("i")).flatten().unwrap();
    assert!(v.set_form_value(i, "abcdefgh"));
    let f = v.render();
    let (w1, h1) = some_size(&f);
    assert!(w1 > w0 + 20.0, "{w0} then {w1}");
    // The value stays on one line, so the height does not change.
    assert_eq!(h0, h1);
    // `min-width` and `max-width` clamp the content size.
    let (mut v, f) = render(
        &format!("<input id=i value='abcdef' style='{style};min-width:60px;max-width:70px'>"),
        400,
        60,
    );
    assert_eq!(some_size(&f).0, 60.0);
    let i = v.mutate(|d| d.element_by_id("i")).flatten().unwrap();
    assert!(v.set_form_value(i, &"x".repeat(40)));
    let f = v.render();
    assert_eq!(some_size(&f).0, 70.0);
}

#[test]
fn field_sizing_content_textarea_follows_its_lines_within_min_max_height() {
    let style = "field-sizing:content;box-sizing:border-box;border:0;padding:0;\
                 background:#00f;color:transparent;line-height:20px;\
                 min-height:60px;max-height:80px";
    let (mut v, f) = render(
        &format!("<textarea id=t cols=10 rows=4 style='{style}'></textarea>"),
        400,
        200,
    );
    // One line (the no-break space of an empty value) reaches the minimum of 60px,
    // not the rows hint's 4 lines.
    let (_, h0) = some_size(&f);
    assert_eq!(h0, 60.0);
    let t = v.mutate(|d| d.element_by_id("t")).flatten().unwrap();
    assert!(v.set_form_value(t, "a\nb\nc\nd\ne\nf"));
    let f = v.render();
    // Six lines (120px) are clamped by the maximum.
    let (_, h1) = some_size(&f);
    assert_eq!(h1, 80.0);
    // Three lines (60px) fit between the limits.
    assert!(v.set_form_value(t, "a\nb\nc"));
    let f = v.render();
    let (_, h2) = some_size(&f);
    assert_eq!(h2, 60.0);
    // Without the maximum, four lines (80px) are taller than one.
    let style = "field-sizing:content;box-sizing:border-box;border:0;padding:0;\
                 background:#00f;color:transparent;line-height:20px";
    let (mut v, f) = render(
        &format!("<textarea id=t style='{style}'></textarea>"),
        400,
        200,
    );
    let one = some_size(&f).1;
    let t = v.mutate(|d| d.element_by_id("t")).flatten().unwrap();
    assert!(v.set_form_value(t, "a\nb\nc\nd"));
    let f = v.render();
    let four = some_size(&f).1;
    assert!((four - one - 60.0).abs() <= 2.0, "{one} then {four}");
}

#[test]
fn field_sizing_content_select_follows_the_selected_option() {
    let style = "field-sizing:content;border:0;padding:0;border-radius:0;background:#00f;\
                 color:transparent";
    let (mut v, f) = render(
        &format!(
            "<select id=s style='{style}'>\
             <option value=1>One</option><option value=2>Three hundred</option></select>"
        ),
        400,
        60,
    );
    let (w0, _) = some_size(&f);
    let s = v.mutate(|d| d.element_by_id("s")).flatten().unwrap();
    assert!(v.set_form_value(s, "2"));
    let f = v.render();
    let (w1, _) = some_size(&f);
    assert!(w1 > w0 + 20.0, "{w0} then {w1}");
}

#[test]
fn checkbox_and_radio_are_13_by_13() {
    for ty in ["checkbox", "radio"] {
        for extra in ["", " checked", " disabled"] {
            let (w, h) = size(&format!("<input type={ty}{extra}>"));
            assert_eq!((w, h), (13, 13), "{ty}{extra}");
        }
    }
}

#[test]
fn checked_checkbox_paints_accent_and_a_check_unchecked_does_not() {
    let (_v, on) = render("<input type=checkbox checked>", 40, 30);
    let (_v, off) = render("<input type=checkbox>", 40, 30);
    // Checked: an accent-coloured square with a white check inside it.
    let accent = count_pixels(&on, blue);
    assert!(accent > 80, "accent pixels {accent}");
    let (x0, y0, x1, y1) = bbox(&on);
    let mut whites_inside = 0;
    for y in y0 + 2..y1 - 2 {
        for x in x0 + 2..x1 - 2 {
            whites_inside += usize::from(is_white(px(&on, x, y)));
        }
    }
    assert!(whites_inside > 6, "the check mark is white on the accent");
    assert_eq!(count_pixels(&off, blue), 0);
    // Unchecked: grey outline, white face.
    let (x0, y0, x1, y1) = bbox(&off);
    assert_eq!(px(&off, (x0 + x1) / 2, (y0 + y1) / 2), [255, 255, 255, 255]);
    let edge = px(&off, x0 + 6, y0);
    assert!(edge[0] > 100 && edge[0] < 140, "outline is grey: {edge:?}");
}

#[test]
fn radio_checked_has_a_dot() {
    let (_v, on) = render("<input type=radio checked>", 40, 30);
    let (_v, off) = render("<input type=radio>", 40, 30);
    let (x0, y0, x1, y1) = bbox(&on);
    let centre = px(&on, (x0 + x1) / 2, (y0 + y1) / 2);
    assert!(blue(centre), "the dot is accent coloured: {centre:?}");
    let (x0, y0, x1, y1) = bbox(&off);
    assert!(is_white(px(&off, (x0 + x1) / 2, (y0 + y1) / 2)));
    // The corners of the box stay unpainted: it is a circle.
    assert!(is_white(px(&off, x0, y0)));
}

#[test]
fn disabled_controls_are_greyed() {
    let (_v, enabled) = render("<input type=checkbox checked>", 40, 30);
    let (_v, disabled) = render("<input type=checkbox checked disabled>", 40, 30);
    assert!(count_pixels(&enabled, blue) > 0);
    assert_eq!(count_pixels(&disabled, blue), 0);
    // A disabled text field has a grey face and grey text.
    let (_v, f) = render("<input value='abc' disabled>", 200, 40);
    let (x0, y0, _, y1) = bbox(&f);
    let inside = px(&f, x0 + 120, (y0 + y1) / 2);
    assert_eq!(inside, [250, 250, 250, 255]);
    assert_eq!(
        inner_count(&f, |p| p[0] < 60),
        0,
        "no black text on a disabled field"
    );
    let (_v, g) = render("<input value='abc'>", 200, 40);
    assert!(inner_count(&g, |p| p[0] < 60) > 5, "enabled text is black");
    let (x0, y0, _, y1) = bbox(&g);
    assert_eq!(px(&g, x0 + 120, (y0 + y1) / 2), [255, 255, 255, 255]);
}

#[test]
fn value_is_painted_and_placeholder_is_grey() {
    let (_v, with_value) = render("<input value='Hello' placeholder='Name'>", 200, 40);
    let (_v, placeholder) = render("<input placeholder='Name'>", 200, 40);
    let (_v, empty) = render("<input>", 200, 40);
    assert!(count_pixels(&with_value, dark) > 10);
    // The placeholder is grey (117), not black.
    assert_eq!(count_pixels(&placeholder, dark), 0);
    let grey = |p: [u8; 4]| (100..180).contains(&p[0]) && p[0] == p[1] && p[1] == p[2];
    assert!(count_pixels(&placeholder, grey) > count_pixels(&empty, grey) + 5);
    assert_ne!(with_value.rgba, empty.rgba);
    assert_ne!(placeholder.rgba, empty.rgba);
    // A password shows the same number of bullets whatever the characters.
    let (_v, a) = render("<input type=password value='abcd'>", 200, 40);
    let (_v, b) = render("<input type=password value='wxyz'>", 200, 40);
    assert_eq!(a.rgba, b.rgba);
    let (_v, c) = render("<input type=password value='abcdef'>", 200, 40);
    assert_ne!(a.rgba, c.rgba);
}

#[test]
fn placeholder_pseudo_element_styles_the_placeholder_text() {
    let red = |p: [u8; 4]| p[0] > 180 && p[1] < 80 && p[2] < 80;
    let (_v, f) = render(
        "<style>input{width:200px;color:#000}\
         input::placeholder{color:#f00}</style>\
         <input placeholder='Name'>",
        240,
        40,
    );
    assert!(count_pixels(&f, red) > 5, "the placeholder is red");
    assert_eq!(count_pixels(&f, dark), 0, "the element colour is not used");
    // The element's own colour still paints its value.
    let (_v, f) = render(
        "<style>input{width:200px;color:#000}\
         input::placeholder{color:#f00}</style>\
         <input value='Name' placeholder='Name'>",
        240,
        40,
    );
    assert_eq!(count_pixels(&f, red), 0, "a value is not red");
    assert!(count_pixels(&f, dark) > 5, "the value is black");
    // `textarea::placeholder` styles a textarea's placeholder too.
    let (_v, f) = render(
        "<style>textarea{width:200px;height:40px}\
         textarea::placeholder{color:#f00}</style>\
         <textarea placeholder='Name'></textarea>",
        240,
        60,
    );
    assert!(count_pixels(&f, red) > 5, "the textarea placeholder is red");
    // Without a rule the placeholder keeps the UA grey.
    let (_v, f) = render("<input placeholder='Name' style='width:200px'>", 240, 40);
    let grey = |p: [u8; 4]| (100..180).contains(&p[0]) && p[0] == p[1] && p[1] == p[2];
    assert!(count_pixels(&f, grey) > 5);
    assert_eq!(count_pixels(&f, red), 0);
}

#[test]
fn placeholder_pseudo_element_font_size_changes_the_text() {
    let dark = |p: [u8; 4]| p[0] < 60 && p[1] < 60 && p[2] < 60;
    let (_v, small) = render(
        "<style>input{width:200px} input::placeholder{color:#000}</style>\
         <input placeholder='MMMM'>",
        240,
        100,
    );
    let (_v, big) = render(
        "<style>input{width:200px} input::placeholder{color:#000;font-size:32px}</style>\
         <input placeholder='MMMM'>",
        240,
        100,
    );
    let (s, b) = (inner_count(&small, dark), inner_count(&big, dark));
    assert!(b > s * 2, "32px text covers more: {b} vs {s}");
    // The value keeps the element's font size.
    let (_v, value) = render(
        "<style>input{width:200px;font-size:13.333px}\
         input::placeholder{color:#000;font-size:32px}</style>\
         <input value='MMMM' placeholder='MMMM'>",
        240,
        100,
    );
    assert_eq!(inner_count(&value, dark), s);
}

#[test]
fn placeholder_pseudo_element_opacity_fades_the_text() {
    let black = |p: [u8; 4]| p[0] < 100 && p[1] < 100 && p[2] < 100;
    let (_v, solid) = render(
        "<style>input{width:200px} input::placeholder{color:#000}</style>\
         <input placeholder='Name'>",
        240,
        40,
    );
    let (_v, half) = render(
        "<style>input{width:200px}\
         input::placeholder{color:#000;opacity:0.5}</style>\
         <input placeholder='Name'>",
        240,
        40,
    );
    // Black at 0.5 over white is grey 128: no dark pixels, many mid grey ones.
    let mid = |p: [u8; 4]| (110..150).contains(&p[0]) && p[0] == p[1] && p[1] == p[2];
    assert!(count_pixels(&solid, black) > 5);
    assert_eq!(count_pixels(&half, black), 0);
    assert!(count_pixels(&half, mid) > 5);
    // The control's own opacity multiplies with the placeholder's: 0.5 * 0.5 leaves grey 191.
    let (_v, both) = render(
        "<style>input{width:200px;opacity:0.5}\
         input::placeholder{color:#000;opacity:0.5}</style>\
         <input placeholder='Name'>",
        240,
        40,
    );
    let quarter = |p: [u8; 4]| (175..210).contains(&p[0]) && p[0] == p[1] && p[1] == p[2];
    assert_eq!(count_pixels(&both, black), 0);
    assert!(count_pixels(&both, quarter) > 5, "0.25 opacity over white");
}

#[test]
fn text_is_clipped_to_the_content_box() {
    let long = "W".repeat(500);
    let (_v, f) = render(&format!("<input size=5 value='{long}'>"), 400, 40);
    let (x0, _, x1, _) = bbox(&f);
    let (w5, _) = size("<input size=5>");
    assert_eq!(x1 - x0, w5, "nothing paints outside the border box");
}

#[test]
fn buttons_size_to_their_label() {
    let (w_short, h) = size("<button>Hi</button>");
    let (w_long, h2) = size("<button>Hi there, friend</button>");
    assert!(w_long > w_short + 40);
    assert_eq!(h, h2);
    // `input type=submit` shows "Submit" unless it has a value; reset shows "Reset".
    let (ws, _) = size("<input type=submit>");
    let (ws2, _) = size("<input type=submit value='Submit'>");
    assert_eq!(ws, ws2);
    assert_ne!(
        size("<input type=reset>").0,
        size("<input type=reset value='x'>").0
    );
    assert!(
        size("<input type=button value='a much longer label'>").0
            > size("<input type=button value='a'>").0
    );
    // The label is painted dark on the grey face.
    let (_v, f) = render("<button>Click me</button>", 200, 40);
    assert!(count_pixels(&f, dark) > 20);
    let (x0, y0, _, _) = bbox(&f);
    let face = px(&f, x0 + 3, y0 + 3);
    assert_eq!(face, [239, 239, 239, 255]);
}

#[test]
fn select_shows_the_selected_option() {
    // Closed state: only the selected option's label; the options themselves paint nothing.
    let (_v, picked) = render("<select><option>One<option selected>Two</select>", 200, 40);
    // (The box is as wide as the widest option, so the other pages have the same ones.)
    let (_v, only) = render("<select><option>Two<option>One</select>", 200, 40);
    assert_eq!(picked.rgba, only.rgba);
    let (_v, first) = render("<select><option>One<option>Two</select>", 200, 40);
    let (_v, only_first) = render("<select><option>One<option>Two</select>", 200, 40);
    assert_eq!(first.rgba, only_first.rgba);
    assert_ne!(first.rgba, picked.rgba);
    // The last `selected` wins; an optgroup's options count.
    let (_v, last) = render(
        "<select><option selected>One<optgroup label=g><option>Two<option selected>Three</select>",
        200,
        40,
    );
    let (_v, three) = render(
        "<select><option>Three<optgroup label=g><option>Two<option>Three</select>",
        200,
        40,
    );
    assert_eq!(last.rgba, three.rgba);
    // Text and arrow are painted.
    assert!(count_pixels(&picked, dark) > 10);
    // An empty select is still a box.
    let (w, h) = size("<select></select>");
    assert!(w > 20 && h > 10);
}

#[test]
fn hidden_inputs_and_unknown_content_paint_nothing_and_hit_test_reports_controls() {
    let (_v, f) = render("<input type=hidden value=x><input type=HIDDEN>", 100, 40);
    assert!(f.rgba.chunks(4).all(|p| is_white([p[0], p[1], p[2], p[3]])));
    let (v, _f) = render(
        "<input id=a type=checkbox><button id=b>go</button>",
        200,
        40,
    );
    let hit = v.hit_test(9.0, 9.0).expect("a hit");
    assert_eq!((hit.tag.as_str(), hit.id.as_deref()), ("input", Some("a")));
    let hit = v.hit_test(35.0, 10.0).expect("a hit");
    assert_eq!(hit.id.as_deref(), Some("b"));
}

#[test]
fn hostile_markup_stays_bounded() {
    let mut body = String::from("<select>");
    for i in 0..5000 {
        body.push_str(&format!("<option>{i}"));
    }
    body.push_str("</select><form>");
    for _ in 0..3000 {
        body.push_str("<input type=radio name=g>");
    }
    body.push_str("</form>");
    let (_v, f) = render(&body, 300, 200);
    assert_eq!(f.width, 300);
    let huge = "x".repeat(300_000);
    let (_v, f) = render(
        &format!(
            "<input value='{huge}' size=999999999><textarea rows=99999999 cols=99999999>{huge}</textarea>"
        ),
        300,
        200,
    );
    assert_eq!(f.height, 200);
}

/// The y bands (first to last row) of dark text pixels inside the painted box.
fn text_bands(f: &Frame) -> Vec<(u32, u32)> {
    let (x0, y0, x1, y1) = bbox(f);
    let mut bands = Vec::new();
    let mut start = None;
    for y in y0 + 2..y1.saturating_sub(2) {
        let has = (x0 + 2..x1.saturating_sub(2)).any(|x| dark(px(f, x, y)));
        match (has, start) {
            (true, None) => start = Some(y),
            (false, Some(s)) => {
                bands.push((s, y));
                start = None;
            }
            _ => {}
        }
    }
    if let Some(s) = start {
        bands.push((s, y1.saturating_sub(2)));
    }
    bands
}

#[test]
fn list_boxes_are_rows_high_with_one_option_per_line() {
    let style = "<style>select{font-size:10px}</style>";
    // Three rows of 1.2em and 1px (13px) plus the 1px border above and below: 41px.
    let (_, f) = render(
        &format!("{style}<select size=3><option>A<option>B<option>E</select>"),
        200,
        120,
    );
    assert_eq!(some_size(&f).1, 41.0);
    assert_eq!(text_bands(&f).len(), 3, "one line per option");
    // `multiple` defaults to 4 rows (54px); `size` overrides the default (28px for 2).
    let (_, f) = render(
        &format!("{style}<select multiple><option>A</select>"),
        200,
        120,
    );
    assert_eq!(some_size(&f).1, 54.0);
    let (_, f) = render(
        &format!("{style}<select multiple size=2><option>A</select>"),
        200,
        120,
    );
    assert_eq!(some_size(&f).1, 28.0);
    // The box is N rows high even with a single option; the rest is clipped, not painted.
    let (_, f) = render(
        &format!("{style}<select size=5><option>A</select>"),
        200,
        120,
    );
    assert_eq!(some_size(&f).1, 67.0);
    // A drop-down (no `multiple`, size 1) is one line high with only its selected label.
    let (_, f) = render(
        &format!("{style}<select><option>A<option>B</select>"),
        200,
        120,
    );
    assert!(some_size(&f).1 < 38.0);
    assert_eq!(text_bands(&f).len(), 1);
    // An empty list box has no text bands but keeps its rows.
    let (_, f) = render(&format!("{style}<select size=3></select>"), 200, 120);
    assert_eq!(some_size(&f).1, 41.0);
    assert!(text_bands(&f).is_empty());
}

/// Pixels of `f` that are the selection blue over white (`#3390FF` at alpha 0.4).
fn is_highlight_blue(p: [u8; 4]) -> bool {
    let (r, g, b) = (u16::from(p[0]), u16::from(p[1]), u16::from(p[2]));
    b > 200 && b > r + 20 && b > g + 10
}

fn highlight_rows(f: &Frame) -> Vec<u32> {
    (0..f.height)
        .filter(|&y| (0..f.width).any(|x| is_highlight_blue(px(f, x, y))))
        .collect()
}

#[test]
fn list_boxes_highlight_selected_options() {
    let style = "<style>select{font-size:10px}</style>";
    // A list box without `multiple` has no implicit selection and no highlight.
    let (_, none) = render(
        &format!("{style}<select size=3><option>One<option>Two<option>Three</select>"),
        200,
        120,
    );
    assert_eq!(count_pixels(&none, is_highlight_blue), 0);
    // A `selected` option is highlighted over the whole line (13px high, in its row).
    let (_, first) = render(
        &format!("{style}<select size=3><option selected>One<option>Two<option>Three</select>"),
        200,
        120,
    );
    let (_, y0, _, _) = bbox(&first);
    let rows = highlight_rows(&first);
    assert!(!rows.is_empty());
    assert!(rows[0] > y0 && *rows.last().unwrap() <= y0 + 13);
    assert!(count_pixels(&first, is_highlight_blue) > 50);
    // Highlighting the second option moves the highlight to its row.
    let (_, second) = render(
        &format!("{style}<select size=3><option>One<option selected>Two<option>Three</select>"),
        200,
        120,
    );
    let rows = highlight_rows(&second);
    assert!(!rows.is_empty());
    assert!(rows[0] >= y0 + 14 && *rows.last().unwrap() <= y0 + 26);
    // A `multiple` list box highlights every selected option.
    let (_, both) = render(
        &format!(
            "{style}<select multiple size=3><option selected>One<option>Two<option selected>Three</select>"
        ),
        200,
        120,
    );
    let (_, y0, _, _) = bbox(&both);
    let rows = highlight_rows(&both);
    assert!(rows.iter().any(|&y| (y0 + 1..=y0 + 13).contains(&y)));
    assert!(!rows.iter().any(|&y| (y0 + 14..=y0 + 26).contains(&y)));
    assert!(rows.iter().any(|&y| (y0 + 27..=y0 + 39).contains(&y)));
    // A drop-down shows only the selected label, never a row highlight.
    let (_, drop) = render(
        &format!("{style}<select><option selected>One<option>Two</select>"),
        200,
        120,
    );
    assert_eq!(count_pixels(&drop, is_highlight_blue), 0);
}

#[test]
fn hostile_list_box_stays_bounded() {
    let mut body = String::from("<select multiple>");
    for i in 0..5000 {
        body.push_str(&format!("<option>Option {i}</option>"));
    }
    body.push_str("</select>");
    let (_v, f) = render(&body, 300, 200);
    assert_eq!(f.width, 300);
    assert_eq!(some_size(&f).1, 70.0);
    // A 300 KB option label is cut at MAX_CONTROL_CHARS; the box is clipped to the view.
    let huge = "x".repeat(300_000);
    let (_v, f) = render(
        &format!("<select multiple size=3><option selected>{huge}</select>"),
        300,
        200,
    );
    assert_eq!(f.height, 200);
}

#[test]
fn selectors_style_controls_from_their_attributes() {
    let (_v, f) = render(
        "<style>input{display:block;width:20px;height:20px;border:0;padding:4px;background:#00f;margin:0}\
         input:checked{background:#f00}input:disabled{background:#0f0}</style>\
         <input type=checkbox checked><input type=checkbox disabled><input type=checkbox>",
        60,
        120,
    );
    // The mark is drawn in the content box: the padding shows the box's own background (the
    // boxes are 28px high with the content-box sizing of the rule above).
    assert_eq!(px(&f, 1, 1), [255, 0, 0, 255]);
    assert_eq!(px(&f, 1, 29), [0, 255, 0, 255]);
    assert_eq!(px(&f, 1, 57), [0, 0, 255, 255]);
}

#[test]
fn empty_field_reserves_a_caret_and_keeps_line_height() {
    let (mut v, f) = render(
        "<input id=i style='field-sizing:content;border:0;padding:0;background:blue;color:transparent;max-width:60px'>",
        200,
        60,
    );
    let initial = some_size(&f);
    assert_eq!(initial.0, 1.0);
    let i = v.mutate(|d| d.element_by_id("i")).flatten().unwrap();
    assert!(v.set_form_value(i, "W"));
    let typed = some_size(&v.render());
    assert!(typed.0 > initial.0);
    assert_eq!(typed.1, initial.1);
    assert!(v.set_form_value(i, ""));
    assert_eq!(some_size(&v.render()), initial);
}

#[test]
fn placeholder_background_and_spacing_only_affect_the_hint() {
    let red = |p: [u8; 4]| p[0] > 200 && p[1] < 40 && p[2] < 40;
    let hint = |value: &str, spacing: u32| {
        let (_, f) = render(
            &format!(
                "<style>input{{width:200px}}input::placeholder{{background:red;letter-spacing:{spacing}px}}</style><input placeholder='Name' value='{value}'>"
            ),
            240,
            40,
        );
        count_pixels(&f, red)
    };
    assert!(hint("", 0) > 30);
    assert!(hint("", 8) > hint("", 0));
    assert_eq!(hint("Name", 8), 0);
}

/// The text of a control is inside it whatever `display` says about its children: only the
/// outer half of the value counts.
#[test]
fn a_control_with_a_flex_grid_or_table_display_keeps_its_text() {
    for (control, attrs) in [
        ("input", "placeholder=Search"),
        ("input", "value=text"),
        ("input", "type=submit value=Go"),
        ("select", ""),
        ("textarea", ""),
    ] {
        let page = |display: &str| {
            let html = format!(
                "<{control} {attrs} style='display:{display}'><option>one</option></{control}>"
            );
            render(&html, 240, 80).1
        };
        let (block, inline) = (page("block"), page("inline-block"));
        assert!(count_pixels(&block, dark) > 0 || attrs.contains("placeholder"));
        for display in ["flex", "grid", "table"] {
            assert!(
                page(display).rgba == block.rgba,
                "{control} {attrs} {display}"
            );
            let display = format!("inline-{display}");
            assert!(
                page(&display).rgba == inline.rgba,
                "{control} {attrs} {display}"
            );
        }
    }
}
