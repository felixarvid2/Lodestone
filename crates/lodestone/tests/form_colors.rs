//! `accent-color` and `caret-color` (CSS Basic User Interface 4 §7.2, §7.3), end to end through
//! `View`: `accent-color` recolours the accent parts of the checkbox, radio button, `range`
//! slider and `progress` bar (disabled controls stay grey and the `meter` keeps its colours);
//! `caret-color` colours the text caret in a field and of a contenteditable host, `auto` using
//! the text colour.

use lodestone::{
    AllowAll, Engine, EngineConfig, Frame, InputEvent, PointerButton, Url, View, ViewConfig,
};

fn view(body: &str) -> View {
    let engine = Engine::new(EngineConfig::default());
    let mut v = engine.create_view(
        ViewConfig {
            width: 200,
            height: 60,
            scale_factor: 1.0,
        },
        Box::new(AllowAll),
    );
    v.load_html(
        &format!("<!DOCTYPE html><style>body{{margin:0;background:#fff}}</style>{body}"),
        Url::parse("https://example.test/").unwrap(),
    );
    v.drain_events();
    v
}

fn render(body: &str) -> Frame {
    view(body).render()
}

fn px(f: &Frame, x: u32, y: u32) -> [u8; 4] {
    let i = ((y * f.width + x) * 4) as usize;
    [f.rgba[i], f.rgba[i + 1], f.rgba[i + 2], f.rgba[i + 3]]
}

fn count_pixels(f: &Frame, pred: impl Fn([u8; 4]) -> bool) -> usize {
    (0..f.height)
        .flat_map(|y| (0..f.width).map(move |x| (x, y)))
        .filter(|&(x, y)| pred(px(f, x, y)))
        .count()
}

fn green(p: [u8; 4]) -> bool {
    p[1] > 200 && p[0] < 60 && p[2] < 60
}

fn blue(p: [u8; 4]) -> bool {
    p[2] > 200 && p[0] < 60 && p[1] > 90
}

fn pure_blue(p: [u8; 4]) -> bool {
    p[2] > 200 && p[0] < 60 && p[1] < 60
}

fn red(p: [u8; 4]) -> bool {
    p[0] > 240 && p[1] < 30 && p[2] < 30
}

fn click(v: &mut View, x: f32, y: f32) {
    for down in [true, false] {
        let button = PointerButton::Primary;
        v.send_input(if down {
            InputEvent::PointerDown {
                x,
                y,
                button,
                modifiers: Default::default(),
            }
        } else {
            InputEvent::PointerUp {
                x,
                y,
                button,
                modifiers: Default::default(),
            }
        });
    }
}

#[test]
fn accent_color_recolours_the_checkbox_and_radio_marks() {
    for ty in ["checkbox", "radio"] {
        // The accent mark is green and the default blue is gone.
        let body = format!("<input type={ty} checked style='accent-color:#0f0'>");
        let f = render(&body);
        assert!(count_pixels(&f, green) > 0, "{ty}: accent mark");
        assert_eq!(count_pixels(&f, blue), 0, "{ty}: default accent");
        // Inherited from an ancestor.
        let body = format!("<div style='accent-color:#0f0'><input type={ty} checked></div>");
        let f = render(&body);
        assert!(count_pixels(&f, green) > 0, "{ty}: inherited");
        // An unchecked one keeps its grey border: no accent.
        let body = format!("<input type={ty} style='accent-color:#0f0'>");
        let f = render(&body);
        assert_eq!(count_pixels(&f, green), 0, "{ty}: unchecked");
        // A disabled one stays grey.
        let body = format!("<input type={ty} checked disabled style='accent-color:#0f0'>");
        let f = render(&body);
        assert_eq!(count_pixels(&f, green), 0, "{ty}: disabled");
        assert_eq!(count_pixels(&f, blue), 0, "{ty}: disabled default");
    }
}

#[test]
fn accent_color_recolours_range_and_progress_but_not_meter() {
    for body in [
        "<input type=range value=0.5>",
        "<progress value=0.5></progress>",
    ] {
        let base = render(body);
        assert!(count_pixels(&base, blue) > 0, "{body}: default blue");
        let green_body = body.replace('>', " style='accent-color:#0f0'>");
        let f = render(&green_body);
        assert!(count_pixels(&f, green) > 0, "{body}: accent green");
        assert_eq!(count_pixels(&f, blue), 0, "{body}: default blue gone");
    }
    // A disabled range stays grey.
    let body = "<input type=range value=0.5 disabled style='accent-color:#0f0'>";
    let f = render(body);
    assert_eq!(count_pixels(&f, green), 0);
    assert_eq!(count_pixels(&f, blue), 0);
    // The meter keeps its own colours.
    let base = render("<meter value=0.5></meter>");
    let f = render("<meter value=0.5 style='accent-color:#f00'></meter>");
    assert_eq!(f.rgba, base.rgba);
    // So does the colour swatch and the select arrow.
    for body in [
        "<input type=color value='#0000ff'>",
        "<select><option>One</option></select>",
    ] {
        let base = render(body);
        let f = render(&body.replace('>', " style='accent-color:#f00'>"));
        assert_eq!(f.rgba, base.rgba, "{body}");
    }
}

#[test]
fn caret_color_colours_the_text_caret() {
    // In a text field: red caret, no blue caret or text pixels (the field is empty).
    let mut v = view("<input id=a style='width:120px;color:#00f;caret-color:#f00'>");
    click(&mut v, 20.0, 10.0);
    let f = v.render();
    assert!(count_pixels(&f, red) > 0, "red caret");
    assert_eq!(count_pixels(&f, pure_blue), 0);
    // Inherited from an ancestor.
    let mut v =
        view("<div style='caret-color:#f00'><input id=a style='width:120px;color:#00f'></div>");
    click(&mut v, 20.0, 10.0);
    let f = v.render();
    assert!(count_pixels(&f, red) > 0, "inherited red caret");
    assert_eq!(count_pixels(&f, pure_blue), 0);
    // `auto` (and the initial value) uses the text colour.
    let mut v = view("<input id=a style='width:120px;color:#00f;caret-color:auto'>");
    click(&mut v, 20.0, 10.0);
    let f = v.render();
    assert_eq!(count_pixels(&f, red), 0);
    assert!(count_pixels(&f, pure_blue) > 0, "auto uses the text colour");
}

fn big_stack(body: impl FnOnce() + Send + 'static) {
    std::thread::Builder::new()
        .stack_size(256 << 20)
        .spawn(body)
        .expect("spawn the script thread")
        .join()
        .unwrap_or_else(|e| std::panic::resume_unwind(e));
}

fn scripted_view(body: &str) -> View {
    let engine = Engine::new(EngineConfig {
        scripting: true,
        ..Default::default()
    });
    let mut v = engine.create_view(
        ViewConfig {
            width: 200,
            height: 60,
            scale_factor: 1.0,
        },
        Box::new(AllowAll),
    );
    v.load_html(
        &format!("<!DOCTYPE html><style>body{{margin:0;background:#fff}}</style>{body}"),
        Url::parse("https://example.test/").unwrap(),
    );
    v.pump(std::time::Instant::now());
    v.drain_events();
    v
}

#[test]
fn the_caret_of_a_field_in_a_fixed_box_stays_with_it() {
    let field = "<input id=a style='width:120px;color:#00f;caret-color:#f00;outline:0'>";
    for (what, css, moves) in [
        ("fixed", "position:fixed;top:0;left:0", 0),
        (
            "fixed in a box that holds it",
            "position:fixed;top:0;left:0;width:150px",
            30,
        ),
    ] {
        let hold = if moves > 0 {
            "transform:translateX(0)"
        } else {
            ""
        };
        let mut v = view(&format!(
            "<div style='{hold}'><div style='{css}'>{field}</div></div>\
             <div style='height:2000px'></div>"
        ));
        click(&mut v, 20.0, 10.0);
        let rows = |f: &Frame| {
            let n = f.rgba.chunks(4).position(|p| p == [255, 0, 0, 255]);
            n.map(|i| (i as u32 / f.width) as i32)
        };
        let before = rows(&v.render()).expect("a caret");
        v.scroll_page_to(moves.max(3) as f32);
        let after = rows(&v.render());
        if moves == 0 {
            assert_eq!(after, Some(before), "{what}");
        } else {
            assert_ne!(after, Some(before), "{what}");
        }
    }
}

#[test]
fn caret_color_colours_the_editing_caret() {
    big_stack(|| {
        // A contenteditable host: red caret beside the blue text.
        let mut v = scripted_view(
            "<div id=e contenteditable style='display:inline-block;color:#00f;\
             caret-color:#f00'>abc</div><script></script>",
        );
        click(&mut v, 1.0, 7.0);
        let f = v.render();
        assert!(count_pixels(&f, red) > 0, "red editing caret");
        assert!(count_pixels(&f, pure_blue) > 0, "blue text");
        // `auto` on the host uses its text colour: no red pixels.
        let mut v = scripted_view(
            "<div id=e contenteditable style='display:inline-block;color:#00f'>abc</div>\
             <script></script>",
        );
        click(&mut v, 1.0, 7.0);
        let f = v.render();
        assert_eq!(count_pixels(&f, red), 0);
    });
}

#[test]
fn login_controls_follow_their_own_scheme_and_author_overrides() {
    let field = |style: &str, state: &str| {
        render(&format!(
            "<form style='color-scheme:dark'><input style='display:block;width:60px;height:26px;{style}' {state}></form>"
        ))
    };
    assert_eq!(px(&field("", ""), 15, 15), [59, 59, 59, 255]);
    assert_eq!(px(&field("", "disabled"), 15, 15), [59, 59, 59, 255]);
    assert_eq!(px(&field("color-scheme:light", ""), 15, 15), [255; 4]);
    assert_eq!(
        px(&field("background:#123456", ""), 15, 15),
        [18, 52, 86, 255]
    );
    assert!(
        count_pixels(&field("", "value='Login'"), |p| p[0] > 200
            && p[1] > 200
            && p[2] > 200)
            > count_pixels(&field("", ""), |p| p[0] > 200 && p[1] > 200 && p[2] > 200)
    );
}

/// The colours are those of Chromium.
#[test]
fn a_dark_page_has_a_dark_canvas_and_light_text() {
    big_stack(dark_page);
}

fn dark_page() {
    const DARK: [u8; 4] = [0x12, 0x12, 0x12, 255];
    let sample = |head: &str, body: &str| {
        let text = "<div style='width:20px;height:20px;background:currentcolor'>";
        let engine = Engine::new(EngineConfig {
            scripting: true,
            ..EngineConfig::default()
        });
        let config = ViewConfig {
            width: 200,
            height: 100,
            scale_factor: 1.0,
        };
        let mut v = engine.create_view(config, Box::new(AllowAll));
        let html = format!(
            "<!DOCTYPE html>{head}<body style='margin:0'>{text}</div><a href=x>{text}</div></a>{body}"
        );
        v.load_html(&html, Url::parse("https://example.test/").unwrap());
        let f = v.render();
        [px(&f, 10, 10), px(&f, 10, 30), px(&f, 100, 90)]
    };
    let light = [[0, 0, 0, 255], [0, 0, 0xEE, 255], [255; 4]];
    let dark = [[255; 4], [0x9E, 0x9E, 0xFF, 255], DARK];
    let meta = |content: &str| format!("<meta name=Color-Scheme content='{content}'>");
    assert_eq!(sample("", ""), light);
    assert_eq!(sample("<style>:root{color-scheme:dark}</style>", ""), dark);
    assert_eq!(
        sample("<style>:root{color-scheme:light dark}</style>", ""),
        light
    );
    assert_eq!(sample(&meta("dark"), ""), dark);
    assert_eq!(sample(&meta("light dark"), ""), light);
    // The first valid one counts, a rule counts more, and no other declaration comes in.
    assert_eq!(
        sample(&format!("{}{}", meta("dark;color:red"), meta("dark")), ""),
        dark
    );
    assert_eq!(
        sample(
            &format!("{}<style>html{{color-scheme:light}}</style>", meta("dark")),
            ""
        ),
        light
    );
    // Below text that a script changes later, with half of a background over it.
    let script = "<script>document.querySelector('meta').content='dark'</script>";
    assert_eq!(sample(&meta("light"), script), dark);
    let half = sample(
        "<style>:root{color-scheme:dark;background:rgb(255 255 255/50%)}</style>",
        "",
    );
    assert!(matches!(half[2], [0x88..=0x8A, ..]), "{half:?}");
}
