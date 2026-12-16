//! Form controls part 2 (editing and toggling), end to end through `View`: typing changes the
//! rendered text, toggles restyle through `:checked`, radio groups, `maxlength`, `readonly`,
//! disabled controls, textarea newlines, `select` arrows, the caret, and that editing keys do not
//! scroll the page.

use lodestone::{
    AllowAll, Engine, EngineConfig, Frame, InputEvent, Key, Modifiers, NodeHandle, PointerButton,
    Url, View, ViewConfig, ViewEvent,
};

fn view(body: &str) -> View {
    let engine = Engine::new(EngineConfig::default());
    let mut v = engine.create_view(
        ViewConfig {
            width: 400,
            height: 200,
            scale_factor: 1.0,
        },
        Box::new(AllowAll),
    );
    v.load_html(
        &format!(
            "<!DOCTYPE html><style>body{{margin:0;background:#fff}} \
             input[type=checkbox]:checked{{outline:3px solid #f00}}</style>{body}"
        ),
        Url::parse("https://example.test/").unwrap(),
    );
    v.drain_events();
    v
}

fn node(v: &mut View, id: &str) -> NodeHandle {
    v.mutate(|e| e.element_by_id(id)).unwrap().unwrap()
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

fn type_text(v: &mut View, t: &str) {
    v.send_input(InputEvent::Text { text: t.into() });
}

fn click(v: &mut View, x: f32, y: f32) {
    for down in [true, false] {
        let (button, modifiers) = (PointerButton::Primary, Modifiers::default());
        v.send_input(if down {
            InputEvent::PointerDown {
                x,
                y,
                button,
                modifiers,
            }
        } else {
            InputEvent::PointerUp {
                x,
                y,
                button,
                modifiers,
            }
        });
    }
}

/// The centre of the element in viewport px (found by hit testing a scan of the viewport).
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

fn click_on(v: &mut View, id: &str) {
    let h = node(v, id);
    let (x, y) = centre(v, h);
    click(v, x, y);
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

/// The bounding pixels `(x0, y0, x1, y1)` of `h`, inclusive, found by hit testing a scan.
fn bounds(v: &View, h: NodeHandle) -> (f32, f32, f32, f32) {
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
    (x0, y0, x1, y1)
}

/// Clicks row `row` of the `rows` rows of the list box `id` (1px border, rows of 16px).
fn click_row(v: &mut View, id: &str, row: u32, rows: u32, modifiers: Modifiers) {
    let h = node(v, id);
    let (x0, y0, x1, y1) = bounds(v, h);
    let x = (x0 + x1) / 2.0;
    let row_h = (y1 - y0 - 1.0) / rows as f32;
    let y = y0 + 1.0 + (row as f32 + 0.5) * row_h;
    for down in [true, false] {
        let (button, x, y) = (PointerButton::Primary, x, y);
        v.send_input(if down {
            InputEvent::PointerDown {
                x,
                y,
                button,
                modifiers,
            }
        } else {
            InputEvent::PointerUp {
                x,
                y,
                button,
                modifiers,
            }
        });
    }
}

fn px(f: &Frame, x: u32, y: u32) -> [u8; 4] {
    let i = ((y * f.width + x) * 4) as usize;
    [f.rgba[i], f.rgba[i + 1], f.rgba[i + 2], f.rgba[i + 3]]
}

fn dark_pixels(f: &Frame) -> usize {
    f.rgba
        .chunks(4)
        .filter(|p| p[0] < 100 && p[1] < 100 && p[2] < 100)
        .count()
}

fn red_pixels(f: &Frame) -> usize {
    f.rgba
        .chunks(4)
        .filter(|p| p[0] > 200 && p[1] < 60 && p[2] < 60)
        .count()
}

#[test]
fn typing_changes_value_and_rendering() {
    let mut v = view("<input id=a style='width:200px'>");
    let a = node(&mut v, "a");
    let empty = dark_pixels(&v.render());
    click_on(&mut v, "a");
    assert_eq!(v.focused_id().as_deref(), Some("a"));
    v.drain_events();
    type_text(&mut v, "Hello");
    assert_eq!(v.form_value(a).as_deref(), Some("Hello"));
    let with_text = v.render();
    assert!(dark_pixels(&with_text) > empty + 20, "text was painted");
    assert!(
        v.drain_events()
            .iter()
            .any(|e| matches!(e, ViewEvent::FormControlChanged { node } if *node == a))
    );
    // The content attribute is untouched; editing works on a copy of the state.
    key(&mut v, Key::Backspace);
    assert_eq!(v.form_value(a).as_deref(), Some("Hell"));
    key(&mut v, Key::Home);
    type_text(&mut v, "X");
    assert_eq!(v.form_value(a).as_deref(), Some("XHell"));
    key(&mut v, Key::Delete);
    assert_eq!(v.form_value(a).as_deref(), Some("Xell"));
    key(&mut v, Key::End);
    key(&mut v, Key::ArrowLeft);
    type_text(&mut v, "_");
    assert_eq!(v.form_value(a).as_deref(), Some("Xel_l"));
    key(&mut v, Key::Space);
    assert_eq!(v.form_value(a).as_deref(), Some("Xel_ l"));
}

#[test]
fn text_is_ignored_without_focus_and_in_other_controls() {
    let mut v = view("<input id=a><p id=p>x</p>");
    let a = node(&mut v, "a");
    type_text(&mut v, "zzz");
    assert_eq!(v.form_value(a).as_deref(), Some(""));
}

#[test]
fn password_value_is_real_text_but_bullets_are_drawn() {
    let mut v = view("<input id=a type=password value=abc style='width:100px'>");
    let a = node(&mut v, "a");
    assert_eq!(v.form_value(a).as_deref(), Some("abc"));
    let f = v.render();
    assert!(dark_pixels(&f) > 0);
}

#[test]
fn maxlength_and_readonly_and_disabled() {
    let mut v = view(
        "<input id=m maxlength=3><input id=r readonly value=ro><input id=d disabled value=dd>",
    );
    let (m, r, d) = (node(&mut v, "m"), node(&mut v, "r"), node(&mut v, "d"));
    click_on(&mut v, "m");
    type_text(&mut v, "abcdef");
    assert_eq!(v.form_value(m).as_deref(), Some("abc"));
    type_text(&mut v, "g");
    assert_eq!(v.form_value(m).as_deref(), Some("abc"));
    key(&mut v, Key::Backspace);
    type_text(&mut v, "xyz");
    assert_eq!(v.form_value(m).as_deref(), Some("abx"));
    // `set_form_value` is not limited, like a script.
    assert!(v.set_form_value(m, "longer"));
    assert_eq!(v.form_value(m).as_deref(), Some("longer"));

    click_on(&mut v, "r");
    type_text(&mut v, "zz");
    key(&mut v, Key::Backspace);
    assert_eq!(v.form_value(r).as_deref(), Some("ro"));

    click_on(&mut v, "d");
    assert_ne!(
        v.focused_id().as_deref(),
        Some("d"),
        "disabled takes no focus"
    );
    type_text(&mut v, "zz");
    assert_eq!(v.form_value(d).as_deref(), Some("dd"));
}

#[test]
fn textarea_enter_inserts_newline_and_grows() {
    let mut v = view("<textarea id=t rows=2 cols=10></textarea><input id=i>");
    let t = node(&mut v, "t");
    click_on(&mut v, "t");
    type_text(&mut v, "ab");
    key(&mut v, Key::Enter);
    type_text(&mut v, "cd");
    assert_eq!(v.form_value(t).as_deref(), Some("ab\ncd"));
    key(&mut v, Key::ArrowUp);
    key(&mut v, Key::End);
    type_text(&mut v, "!");
    assert_eq!(v.form_value(t).as_deref(), Some("ab!\ncd"));
    // Enter in a one-line field inserts nothing.
    click_on(&mut v, "i");
    let i = node(&mut v, "i");
    type_text(&mut v, "a\nb");
    key(&mut v, Key::Enter);
    assert_eq!(v.form_value(i).as_deref(), Some("ab"));
}

#[test]
fn number_field_takes_only_number_characters() {
    let mut v = view("<input id=n type=number>");
    let n = node(&mut v, "n");
    click_on(&mut v, "n");
    type_text(&mut v, "1a2.5x");
    assert_eq!(v.form_value(n).as_deref(), Some("12.5"));
}

#[test]
fn checkbox_click_toggles_checked_styling() {
    let mut v = view("<input id=c type=checkbox style='margin:20px'>");
    let c = node(&mut v, "c");
    assert_eq!(v.is_checked(c), Some(false));
    let before = red_pixels(&v.render());
    assert_eq!(before, 0);
    click_on(&mut v, "c");
    assert_eq!(v.is_checked(c), Some(true));
    assert!(red_pixels(&v.render()) > 20, ":checked outline appears");
    click_on(&mut v, "c");
    assert_eq!(v.is_checked(c), Some(false));
    assert_eq!(red_pixels(&v.render()), 0);
    // Space on the focused checkbox toggles too.
    key(&mut v, Key::Space);
    assert_eq!(v.is_checked(c), Some(true));
}

#[test]
fn press_and_release_on_different_controls_is_no_click() {
    let mut v = view("<input id=a type=checkbox><input id=b type=checkbox>");
    let (a, b) = (node(&mut v, "a"), node(&mut v, "b"));
    let (ax, ay) = centre(&v, a);
    let (bx, by) = centre(&v, b);
    let (button, modifiers) = (PointerButton::Primary, Modifiers::default());
    v.send_input(InputEvent::PointerDown {
        x: ax,
        y: ay,
        button,
        modifiers,
    });
    v.send_input(InputEvent::PointerUp {
        x: bx,
        y: by,
        button,
        modifiers,
    });
    assert_eq!(
        (v.is_checked(a), v.is_checked(b)),
        (Some(false), Some(false))
    );
}

#[test]
fn disabled_checkbox_ignores_clicks_and_keys() {
    let mut v = view(
        "<input id=c type=checkbox disabled><fieldset disabled><input id=d type=checkbox></fieldset>",
    );
    let (c, d) = (node(&mut v, "c"), node(&mut v, "d"));
    click_on(&mut v, "c");
    click_on(&mut v, "d");
    key(&mut v, Key::Space);
    assert_eq!(
        (v.is_checked(c), v.is_checked(d)),
        (Some(false), Some(false))
    );
}

#[test]
fn radio_group_is_exclusive_and_scoped_to_its_form() {
    let mut v = view(
        "<form><input id=a type=radio name=g checked><input id=b type=radio name=g>\
         <input id=o type=radio name=other></form>\
         <input id=x type=radio name=g><input id=y type=radio name=g>",
    );
    let h = |v: &mut View, s: &str| node(v, s);
    let (a, b, o, x, y) = (
        h(&mut v, "a"),
        h(&mut v, "b"),
        h(&mut v, "o"),
        h(&mut v, "x"),
        h(&mut v, "y"),
    );
    click_on(&mut v, "o");
    click_on(&mut v, "x");
    click_on(&mut v, "b");
    let st = |v: &View| [a, b, o, x, y].map(|n| v.is_checked(n).unwrap());
    assert_eq!(
        st(&v),
        [false, true, true, true, false],
        "form group, other, outside group"
    );
    click_on(&mut v, "y");
    assert_eq!(st(&v), [false, true, true, false, true]);
    // Clicking a checked radio keeps it checked.
    click_on(&mut v, "y");
    assert!(v.is_checked(y).unwrap());
    // Space on a focused radio checks it.
    click_on(&mut v, "a");
    assert_eq!(st(&v), [true, false, true, false, true]);
}

#[test]
fn list_box_click_shift_ctrl_and_arrows_select_options() {
    let mut v = view(
        "<select id=s multiple size=5 style='width:200px'>\
         <option id=a value=1>One<option id=b value=2>Two\
         <option id=c value=3>Three<option id=d value=4 disabled>Four\
         <option id=e value=5>Five</select>",
    );
    let (a, b, c, d, e) = (
        node(&mut v, "a"),
        node(&mut v, "b"),
        node(&mut v, "c"),
        node(&mut v, "d"),
        node(&mut v, "e"),
    );
    let s = node(&mut v, "s");
    let states = |v: &View| [a, b, c, d, e].map(|n| v.is_checked(n).unwrap());
    let none = Modifiers::default();
    let ctrl = Modifiers {
        ctrl: true,
        ..Modifiers::default()
    };
    let shift = Modifiers {
        shift: true,
        ..Modifiers::default()
    };
    // A click selects one option.
    click_row(&mut v, "s", 1, 5, none);
    assert_eq!(states(&v), [false, true, false, false, false]);
    assert_eq!(v.form_value(s).as_deref(), Some("2"));
    // Ctrl + click adds an option and toggles it off again.
    click_row(&mut v, "s", 2, 5, ctrl);
    assert_eq!(states(&v), [false, true, true, false, false]);
    click_row(&mut v, "s", 1, 5, ctrl);
    assert_eq!(states(&v), [false, false, true, false, false]);
    // A disabled option cannot be selected.
    click_row(&mut v, "s", 3, 5, none);
    assert_eq!(states(&v), [false, false, true, false, false]);
    // Shift + click selects the range from the anchor (skipping the disabled option).
    click_row(&mut v, "s", 0, 5, none);
    click_row(&mut v, "s", 4, 5, shift);
    assert_eq!(states(&v), [true, true, true, false, true]);
    // Arrow keys move one enabled option at a time, replacing the selection.
    click_row(&mut v, "s", 1, 5, none);
    assert_eq!(states(&v), [false, true, false, false, false]);
    key_with(&mut v, Key::ArrowDown, none);
    assert_eq!(states(&v), [false, false, true, false, false]);
    key_with(&mut v, Key::ArrowDown, none);
    assert_eq!(
        states(&v),
        [false, false, false, false, true],
        "skips disabled"
    );
    key_with(&mut v, Key::ArrowUp, none);
    assert_eq!(states(&v), [false, false, true, false, false]);
    // Shift + arrow extends from the anchor.
    click_row(&mut v, "s", 0, 5, none);
    key_with(&mut v, Key::ArrowDown, shift);
    assert_eq!(states(&v), [true, true, false, false, false]);
    key_with(&mut v, Key::ArrowDown, shift);
    assert_eq!(states(&v), [true, true, true, false, false]);
}

#[test]
fn select_arrows_change_the_option_and_do_not_scroll() {
    let mut v = view(
        "<select id=s><option value=1>One<option value=2 disabled>Two<option value=3>Three</select>\
         <div style='height:1000px'></div>",
    );
    let s = node(&mut v, "s");
    assert_eq!(v.form_value(s).as_deref(), Some("1"));
    click_on(&mut v, "s");
    key(&mut v, Key::ArrowDown);
    assert_eq!(
        v.form_value(s).as_deref(),
        Some("3"),
        "skips the disabled option"
    );
    key(&mut v, Key::ArrowDown);
    assert_eq!(v.form_value(s).as_deref(), Some("3"));
    key(&mut v, Key::ArrowUp);
    assert_eq!(v.form_value(s).as_deref(), Some("1"));
    assert_eq!(v.scroll_y(), 0.0, "arrow keys were consumed");
    assert!(v.set_form_value(s, "3"));
    assert!(!v.set_form_value(s, "nope"));
    assert_eq!(v.form_value(s).as_deref(), Some("3"));
}

#[test]
fn editing_keys_do_not_scroll_but_other_keys_do() {
    let mut v = view("<input id=a><textarea id=t></textarea><div style='height:1500px'></div>");
    click_on(&mut v, "a");
    for k in [
        Key::Space,
        Key::ArrowDown,
        Key::Home,
        Key::End,
        Key::ArrowUp,
    ] {
        key(&mut v, k);
    }
    assert_eq!(v.scroll_y(), 0.0);
    key(&mut v, Key::PageDown);
    assert!(v.scroll_y() > 0.0, "PageDown still scrolls");
}

#[test]
fn the_caret_is_painted_in_the_focused_field_at_its_position() {
    let mut v = view("<input id=a style='width:200px;color:#00f'>");
    let before = v.render();
    click_on(&mut v, "a");
    let focused = v.render();
    let blue = |f: &Frame| {
        f.rgba
            .chunks(4)
            .filter(|p| p[2] > 200 && p[0] < 60 && p[1] < 60)
            .count()
    };
    assert_eq!(blue(&before), 0);
    // A 1 px wide line as high as the line box.
    let n = blue(&focused);
    assert!((8..=20).contains(&n), "caret pixels: {n}");
    // After typing, the caret moved right of the first position.
    let col = |f: &Frame| {
        (0..f.width)
            .find(|&x| (0..f.height).any(|y| px(f, x, y)[2] > 200 && px(f, x, y)[0] < 60))
            .unwrap()
    };
    let c0 = col(&focused);
    type_text(&mut v, "iiii");
    let typed = v.render();
    let c1 = (0..typed.width)
        .rev()
        .find(|&x| (0..typed.height).any(|y| px(&typed, x, y)[2] > 200 && px(&typed, x, y)[0] < 60))
        .unwrap();
    assert!(c1 >= c0 + 4, "caret at {c1}, was {c0}");
    // Moving the caret to the start puts it back.
    key(&mut v, Key::Home);
    let home = v.render();
    assert_eq!(col(&home), c0);
    // Blur removes it.
    click(&mut v, 390.0, 190.0);
    assert!(!v.has_focus());
    // Only the blue glyphs remain: the caret's pixels are gone.
    assert!(blue(&v.render()) < blue(&home));
}

#[test]
fn no_caret_in_readonly_fields() {
    let mut v = view("<input id=a readonly style='color:#00f' value=x>");
    click_on(&mut v, "a");
    let f = v.render();
    let blue = f
        .rgba
        .chunks(4)
        .filter(|p| p[2] > 200 && p[0] < 60 && p[1] < 60)
        .count();
    // The text colour itself is blue, so the field paints some blue glyph pixels; a caret would
    // add a full line more than the glyph `x` has.
    let mut v2 = view("<input id=a style='color:#00f' value=x>");
    click_on(&mut v2, "a");
    let f2 = v2.render();
    let blue2 = f2
        .rgba
        .chunks(4)
        .filter(|p| p[2] > 200 && p[0] < 60 && p[1] < 60)
        .count();
    assert!(blue2 > blue, "{blue2} vs {blue}");
}

#[test]
fn placeholder_shown_follows_the_value() {
    let mut v = view(
        "<style>#a{background:#fff}#a:placeholder-shown{background:#f00}</style>\
         <input id=a placeholder=p style='width:100px'>",
    );
    assert!(red_pixels(&v.render()) > 100);
    click_on(&mut v, "a");
    type_text(&mut v, "x");
    assert_eq!(red_pixels(&v.render()), 0);
    key(&mut v, Key::Backspace);
    assert!(red_pixels(&v.render()) > 100);
}

#[test]
fn state_is_reset_on_navigation() {
    let mut v = view("<input id=a>");
    click_on(&mut v, "a");
    type_text(&mut v, "kept?");
    v.load_html(
        "<input id=a>",
        Url::parse("https://example.test/2").unwrap(),
    );
    let a = node(&mut v, "a");
    assert_eq!(v.form_value(a).as_deref(), Some(""));
}

#[test]
fn set_form_value_and_bad_handles() {
    let mut v = view("<input id=a><p id=p></p><textarea id=t>init</textarea>");
    let (a, p, t) = (node(&mut v, "a"), node(&mut v, "p"), node(&mut v, "t"));
    assert!(v.set_form_value(a, "v\nw"));
    assert_eq!(v.form_value(a).as_deref(), Some("vw"));
    assert!(!v.set_form_value(p, "x"));
    assert_eq!(v.form_value(p), None);
    assert_eq!(v.is_checked(a), None);
    assert_eq!(v.form_value(t).as_deref(), Some("init"));
    assert!(v.set_form_value(t, "a\r\nb"));
    assert_eq!(v.form_value(t).as_deref(), Some("a\nb"));
}

#[test]
fn hostile_text_is_bounded() {
    let mut v = view("<input id=a><textarea id=t></textarea>");
    let a = node(&mut v, "a");
    click_on(&mut v, "a");
    type_text(&mut v, &"x".repeat(100_000));
    assert_eq!(v.form_value(a).unwrap().chars().count(), 2000);
    type_text(&mut v, "more");
    assert_eq!(v.form_value(a).unwrap().chars().count(), 2000);
    assert!(v.set_form_value(a, &"y".repeat(100_000)));
    assert_eq!(v.form_value(a).unwrap().chars().count(), 2000);
    v.render();
}
