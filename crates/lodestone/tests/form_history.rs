//! Undo and redo in text fields and textareas through `View`: Ctrl / Meta + Z, Ctrl + Y and
//! Ctrl + Shift + Z, the state and selection they restore, the step cap, and clearing by a
//! programmatic value.

use lodestone::{
    AllowAll, Engine, EngineConfig, InputEvent, Key, Modifiers, NodeHandle, PointerButton, Url,
    View, ViewConfig, ViewEvent,
};

const STYLE: &str = "<!DOCTYPE html><style>body{margin:0;background:#fff;color:#000}\
    input,textarea{font:20px monospace;margin:0;display:block;color:#f00}\
    input{line-height:30px}textarea{line-height:24px}</style>";

fn view(body: &str) -> View {
    let engine = Engine::new(EngineConfig::default());
    let mut v = engine.create_view(
        ViewConfig {
            width: 300,
            height: 200,
            scale_factor: 1.0,
        },
        Box::new(AllowAll),
    );
    v.load_html(
        &format!("{STYLE}{body}"),
        Url::parse("https://example.test/").unwrap(),
    );
    v.drain_events();
    v
}

fn node(v: &mut View, id: &str) -> NodeHandle {
    v.mutate(|e| e.element_by_id(id)).unwrap().unwrap()
}

fn mods(ctrl: bool, shift: bool) -> Modifiers {
    Modifiers {
        ctrl,
        shift,
        ..Modifiers::default()
    }
}

fn key_with(v: &mut View, key: Key, modifiers: Modifiers) {
    v.send_input(InputEvent::Key {
        key,
        modifiers,
        pressed: true,
    });
}

fn key(v: &mut View, k: Key) {
    key_with(v, k, Modifiers::default());
}

fn ctrl(v: &mut View, c: char) {
    key_with(v, Key::Char(c), mods(true, false));
}

fn type_text(v: &mut View, t: &str) {
    v.send_input(InputEvent::Text { text: t.into() });
}

fn click(v: &mut View, x: f32, y: f32) {
    let button = PointerButton::Primary;
    let modifiers = Modifiers::default();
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

#[test]
fn ctrl_z_undoes_and_ctrl_y_or_shift_z_redoes() {
    let mut v = view("<input id=a style='width:200px'>");
    let a = node(&mut v, "a");
    click(&mut v, 150.0, 15.0);
    type_text(&mut v, "abc");
    assert_eq!(v.form_value(a).unwrap(), "abc");
    v.drain_events();
    ctrl(&mut v, 'z');
    assert_eq!(v.form_value(a).unwrap(), "");
    assert!(
        v.drain_events()
            .iter()
            .any(|e| matches!(e, ViewEvent::FormControlChanged { node } if *node == a))
    );
    ctrl(&mut v, 'y');
    assert_eq!(v.form_value(a).unwrap(), "abc");
    ctrl(&mut v, 'z');
    assert_eq!(v.form_value(a).unwrap(), "");
    key_with(&mut v, Key::Char('z'), mods(true, true));
    assert_eq!(v.form_value(a).unwrap(), "abc");
    // A new edit after undo clears the redo steps.
    ctrl(&mut v, 'z');
    type_text(&mut v, "x");
    assert_eq!(v.form_value(a).unwrap(), "x");
    ctrl(&mut v, 'y');
    assert_eq!(v.form_value(a).unwrap(), "x");
}

#[test]
fn undo_restores_the_selection_it_replaced() {
    let mut v = view("<input id=a style='width:200px' value='hello world'>");
    let a = node(&mut v, "a");
    click(&mut v, 190.0, 15.0);
    ctrl(&mut v, 'a');
    assert_eq!(v.selected_text(), "hello world");
    type_text(&mut v, "X");
    assert_eq!(v.form_value(a).unwrap(), "X");
    assert_eq!(v.selected_text(), "");
    ctrl(&mut v, 'z');
    assert_eq!(v.form_value(a).unwrap(), "hello world");
    assert_eq!(v.selected_text(), "hello world");
    ctrl(&mut v, 'y');
    assert_eq!(v.form_value(a).unwrap(), "X");
    assert_eq!(v.selected_text(), "");
}

#[test]
fn delete_backspace_cut_and_textarea_enter_are_undoable() {
    let mut v = view("<input id=a style='width:200px' value=abc>");
    let a = node(&mut v, "a");
    click(&mut v, 190.0, 15.0);
    key(&mut v, Key::Backspace);
    assert_eq!(v.form_value(a).unwrap(), "ab");
    ctrl(&mut v, 'z');
    assert_eq!(v.form_value(a).unwrap(), "abc");
    key(&mut v, Key::Home);
    key(&mut v, Key::Delete);
    assert_eq!(v.form_value(a).unwrap(), "bc");
    ctrl(&mut v, 'z');
    assert_eq!(v.form_value(a).unwrap(), "abc");
    ctrl(&mut v, 'a');
    ctrl(&mut v, 'x');
    assert_eq!(v.form_value(a).unwrap(), "");
    ctrl(&mut v, 'z');
    assert_eq!(v.form_value(a).unwrap(), "abc");

    let mut v = view("<textarea id=t rows=3 style='width:200px'>ab</textarea>");
    let t = node(&mut v, "t");
    click(&mut v, 150.0, 15.0);
    type_text(&mut v, "cd");
    key(&mut v, Key::Enter);
    type_text(&mut v, "ef");
    assert_eq!(v.form_value(t).unwrap(), "abcd\nef");
    ctrl(&mut v, 'z');
    assert_eq!(v.form_value(t).unwrap(), "abcd\n");
    ctrl(&mut v, 'z');
    assert_eq!(v.form_value(t).unwrap(), "abcd");
    ctrl(&mut v, 'z');
    assert_eq!(v.form_value(t).unwrap(), "ab");
    ctrl(&mut v, 'y');
    assert_eq!(v.form_value(t).unwrap(), "abcd");
    ctrl(&mut v, 'y');
    assert_eq!(v.form_value(t).unwrap(), "abcd\n");
    ctrl(&mut v, 'y');
    assert_eq!(v.form_value(t).unwrap(), "abcd\nef");
}

#[test]
fn the_history_keeps_sixty_four_steps_and_a_programmatic_value_clears_it() {
    let mut v = view("<input id=a style='width:200px'>");
    let a = node(&mut v, "a");
    click(&mut v, 150.0, 15.0);
    for _ in 0..70 {
        type_text(&mut v, "a");
    }
    assert_eq!(v.form_value(a).unwrap().chars().count(), 70);
    for _ in 0..64 {
        ctrl(&mut v, 'z');
    }
    assert_eq!(v.form_value(a).unwrap().chars().count(), 6);
    ctrl(&mut v, 'z');
    assert_eq!(v.form_value(a).unwrap().chars().count(), 6);
    for _ in 0..64 {
        ctrl(&mut v, 'y');
    }
    assert_eq!(v.form_value(a).unwrap().chars().count(), 70);
    assert!(v.set_form_value(a, "zzz"));
    ctrl(&mut v, 'z');
    assert_eq!(v.form_value(a).unwrap(), "zzz");
    ctrl(&mut v, 'y');
    assert_eq!(v.form_value(a).unwrap(), "zzz");
}

#[test]
fn password_readonly_and_number_fields() {
    let mut v = view("<input id=p type=password style='width:200px'>");
    let p = node(&mut v, "p");
    click(&mut v, 150.0, 15.0);
    type_text(&mut v, "ab");
    ctrl(&mut v, 'z');
    assert_eq!(v.form_value(p).unwrap(), "");
    ctrl(&mut v, 'y');
    assert_eq!(v.form_value(p).unwrap(), "ab");

    let mut v = view("<input id=r readonly style='width:200px' value=fixed>");
    let r = node(&mut v, "r");
    click(&mut v, 150.0, 15.0);
    ctrl(&mut v, 'z');
    assert_eq!(v.form_value(r).unwrap(), "fixed");

    let mut v = view("<input id=n type=number value=1 style='width:100px'>");
    let n = node(&mut v, "n");
    click(&mut v, 80.0, 15.0);
    key(&mut v, Key::ArrowUp);
    assert_eq!(v.form_value(n).unwrap(), "2");
    ctrl(&mut v, 'z');
    assert_eq!(v.form_value(n).unwrap(), "1");
    ctrl(&mut v, 'y');
    assert_eq!(v.form_value(n).unwrap(), "2");
}
