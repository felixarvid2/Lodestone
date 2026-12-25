//! Form controls part 4, end to end through `View`: the caret from the click position, selection
//! inside fields (Shift + keys, Shift + click, drag, double click, Ctrl + A / C / X, typing over
//! it), the highlight, exclusivity with the document selection, and scrolling of long values.

use lodestone::{
    AllowAll, Engine, EngineConfig, Frame, InputEvent, Key, Modifiers, NodeHandle, PointerButton,
    Url, View, ViewConfig, ViewEvent,
};

/// A 20 px monospace face (12.04 px per char), no margins: the content box of a field starts at
/// x = 4 (2 px border, 2 px padding); a `textarea` has 24 px lines from y = 4.
const STYLE: &str = "<!DOCTYPE html><style>body{margin:0;background:#fff;color:#000}\
    input,textarea{font:20px monospace;margin:0;display:block;color:#f00}\
    input{line-height:30px}textarea{line-height:24px}p{margin:0;font:16px/20px sans-serif}</style>";
const CHAR_W: f32 = 12.04;
const LEFT: f32 = 4.0;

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

fn shift(v: &mut View, k: Key) {
    key_with(v, k, mods(false, true));
}

fn ctrl(v: &mut View, c: char) {
    key_with(v, Key::Char(c), mods(true, false));
}

fn type_text(v: &mut View, t: &str) {
    v.send_input(InputEvent::Text { text: t.into() });
}

fn press(v: &mut View, x: f32, y: f32) {
    v.send_input(InputEvent::PointerDown {
        x,
        y,
        button: PointerButton::Primary,
        modifiers: Modifiers::default(),
    });
}

fn release(v: &mut View, x: f32, y: f32) {
    v.send_input(InputEvent::PointerUp {
        x,
        y,
        button: PointerButton::Primary,
        modifiers: Modifiers::default(),
    });
}

/// A primary press at `(x, y)` with Shift held.
fn shift_press(v: &mut View, x: f32, y: f32) {
    v.send_input(InputEvent::PointerDown {
        x,
        y,
        button: PointerButton::Primary,
        modifiers: mods(false, true),
    });
}

fn shift_click(v: &mut View, x: f32, y: f32) {
    shift_press(v, x, y);
    release(v, x, y);
}

fn mv(v: &mut View, x: f32, y: f32) {
    v.send_input(InputEvent::PointerMove { x, y });
}

fn click(v: &mut View, x: f32, y: f32) {
    press(v, x, y);
    release(v, x, y);
}

/// The x of char boundary `k` of a monospace field value.
fn bx(k: f32) -> f32 {
    LEFT + CHAR_W * k
}

fn copies(v: &mut View) -> Vec<String> {
    v.drain_events()
        .into_iter()
        .filter_map(|e| match e {
            ViewEvent::CopyRequested { text } => Some(text),
            _ => None,
        })
        .collect()
}

/// Pixels of `frame` that are the translucent selection blue over white.
fn blue(frame: &Frame) -> usize {
    frame
        .rgba
        .chunks_exact(4)
        .filter(|p| p[2] > 200 && p[0] < 220 && p[1] < 235 && p[2] > p[0].saturating_add(40))
        .count()
}

/// The columns holding a tall red vertical run: the caret (red text, glyphs are shorter).
fn caret_columns(frame: &Frame) -> Vec<u32> {
    let mut out = Vec::new();
    for x in 0..frame.width {
        let (mut run, mut best) = (0, 0);
        for y in 0..frame.height {
            let i = ((y * frame.width + x) * 4) as usize;
            let p = &frame.rgba[i..i + 4];
            if p[0] > 200 && p[1] < 80 && p[2] < 80 {
                run += 1;
                best = best.max(run);
            } else {
                run = 0;
            }
        }
        if best >= 22 {
            out.push(x);
        }
    }
    out
}

#[test]
fn a_click_puts_the_caret_at_the_nearest_boundary() {
    // (x of the click, where the inserted `X` ends up)
    let cases = [
        (bx(0.0) - 3.0, 0),
        (bx(1.0) - 4.0, 1),
        (bx(1.0) + 4.0, 1),
        (bx(3.0) - 4.0, 3),
        (bx(3.0) + 4.0, 3),
        (bx(4.0) + 5.0, 4),
        (bx(6.0) - 3.0, 6),
        (bx(6.0) + 40.0, 6),
    ];
    for (x, want) in cases {
        let mut v = view("<input id=a style='width:200px' value=abcdef>");
        let a = node(&mut v, "a");
        click(&mut v, x, 15.0);
        type_text(&mut v, "X");
        let value = v.form_value(a).unwrap();
        assert_eq!(value.find('X'), Some(want), "click at {x}: {value}");
    }
}

#[test]
fn a_click_in_a_textarea_picks_the_line_and_column() {
    let cases = [
        // (x, y, expected value)
        (bx(1.0) + 2.0, 4.0 + 12.0, "aXb\ncde\nfgh"),
        (bx(2.0) + 3.0, 4.0 + 24.0 + 12.0, "ab\ncdXe\nfgh"),
        (bx(1.0) - 3.0, 4.0 + 48.0 + 12.0, "ab\ncde\nfXgh"),
        // Past the end of a line: its end; below the last line: the last line.
        (bx(9.0), 4.0 + 12.0, "abX\ncde\nfgh"),
        (bx(1.0), 4.0 + 72.0, "ab\ncde\nfXgh"),
    ];
    for (x, y, want) in cases {
        let mut v = view("<textarea id=t rows=3 style='width:200px'>ab\ncde\nfgh</textarea>");
        let t = node(&mut v, "t");
        click(&mut v, x, y);
        type_text(&mut v, "X");
        assert_eq!(v.form_value(t).unwrap(), want, "click at ({x}, {y})");
    }
}

#[test]
fn a_click_puts_the_caret_on_a_cluster_boundary() {
    // `e` + combining acute is one cluster of two chars: no caret between them.
    for x in [bx(1.0) + 1.0, bx(1.5), bx(2.0) - 1.0] {
        let mut v = view("<input id=a style='width:200px' value='ae&#769;b'>");
        let a = node(&mut v, "a");
        click(&mut v, x, 15.0);
        type_text(&mut v, "X");
        let value = v.form_value(a).unwrap();
        assert!(
            value == "aXe\u{301}b" || value == "ae\u{301}Xb",
            "click at {x}: {value:?}"
        );
    }
}

#[test]
fn shift_arrows_select_and_typing_replaces_the_selection() {
    let mut v = view("<input id=a style='width:200px' value=hello>");
    let a = node(&mut v, "a");
    click(&mut v, 150.0, 15.0);
    key(&mut v, Key::Home);
    shift(&mut v, Key::ArrowRight);
    shift(&mut v, Key::ArrowRight);
    assert_eq!(v.selected_text(), "he");
    assert!(v.has_selection());
    shift(&mut v, Key::ArrowLeft);
    assert_eq!(v.selected_text(), "h");
    shift(&mut v, Key::End);
    assert_eq!(v.selected_text(), "hello");
    shift(&mut v, Key::ArrowLeft);
    assert_eq!(v.selected_text(), "hell");
    key(&mut v, Key::Home);
    assert!(!v.has_selection());
    shift(&mut v, Key::ArrowRight);
    shift(&mut v, Key::ArrowRight);
    type_text(&mut v, "X");
    assert_eq!(v.form_value(a).unwrap(), "Xllo");
    assert!(!v.has_selection());
    // Backspace and Delete remove the selection.
    key(&mut v, Key::Home);
    shift(&mut v, Key::End);
    key(&mut v, Key::Backspace);
    assert_eq!(v.form_value(a).unwrap(), "");
    type_text(&mut v, "abcd");
    key(&mut v, Key::Home);
    key(&mut v, Key::ArrowRight);
    shift(&mut v, Key::ArrowRight);
    shift(&mut v, Key::ArrowRight);
    key(&mut v, Key::Delete);
    assert_eq!(v.form_value(a).unwrap(), "ad");
    // Left and Right collapse a selection to its ends.
    key(&mut v, Key::Home);
    shift(&mut v, Key::End);
    key(&mut v, Key::ArrowLeft);
    type_text(&mut v, "[");
    assert_eq!(v.form_value(a).unwrap(), "[ad");
}

#[test]
fn shift_up_and_down_select_lines_in_a_textarea() {
    let mut v = view("<textarea id=t rows=3 style='width:200px'>ab\ncd\nef</textarea>");
    let t = node(&mut v, "t");
    click(&mut v, 150.0, 4.0 + 12.0);
    key(&mut v, Key::Home);
    shift(&mut v, Key::ArrowDown);
    assert_eq!(v.selected_text(), "ab\n");
    shift(&mut v, Key::ArrowDown);
    assert_eq!(v.selected_text(), "ab\ncd\n");
    shift(&mut v, Key::ArrowUp);
    assert_eq!(v.selected_text(), "ab\n");
    type_text(&mut v, "Z");
    assert_eq!(v.form_value(t).unwrap(), "Zcd\nef");
}

#[test]
fn maxlength_applies_to_text_replacing_a_selection() {
    let mut v = view("<input id=a maxlength=5 style='width:200px'>");
    let a = node(&mut v, "a");
    click(&mut v, 150.0, 15.0);
    type_text(&mut v, "abcde");
    type_text(&mut v, "x");
    assert_eq!(v.form_value(a).unwrap(), "abcde");
    key(&mut v, Key::Home);
    shift(&mut v, Key::ArrowRight);
    shift(&mut v, Key::ArrowRight);
    // Pasted text (sent as `Text`) replaces the selection, inside the limit.
    type_text(&mut v, "123456");
    assert_eq!(v.form_value(a).unwrap(), "12cde");
}

#[test]
fn ctrl_a_and_ctrl_c_act_on_the_field_not_the_document() {
    let mut v = view("<p id=p>document words</p><input id=a style='width:200px' value=secret>");
    // A document selection first: focusing the field and Ctrl+A replaces it.
    v.select_all();
    assert!(v.has_selection());
    click(&mut v, 100.0, 20.0 + 15.0);
    assert_eq!(v.focused_id().as_deref(), Some("a"));
    assert!(!v.has_selection(), "the press in the field cleared it");
    ctrl(&mut v, 'a');
    assert_eq!(v.selected_text(), "secret");
    v.drain_events();
    ctrl(&mut v, 'c');
    assert_eq!(copies(&mut v), vec!["secret".to_owned()]);
    // Without a field selection the copy is the document's (nothing there).
    key(&mut v, Key::ArrowLeft);
    assert!(!v.has_selection());
    ctrl(&mut v, 'c');
    assert!(copies(&mut v).is_empty());
}

#[test]
fn nothing_is_copied_or_cut_from_a_password_field() {
    let mut v = view("<input id=a type=password style='width:200px' value=hunter2>");
    let a = node(&mut v, "a");
    click(&mut v, 150.0, 15.0);
    ctrl(&mut v, 'a');
    v.drain_events();
    ctrl(&mut v, 'c');
    ctrl(&mut v, 'x');
    assert!(copies(&mut v).is_empty());
    assert_eq!(v.selected_text(), "");
    assert_eq!(v.form_value(a).unwrap(), "hunter2", "cut does not delete");
}

#[test]
fn drag_selects_inside_a_field() {
    let mut v = view("<input id=a style='width:200px' value='hello world'>");
    let a = node(&mut v, "a");
    press(&mut v, bx(1.0) + 1.0, 15.0);
    mv(&mut v, bx(3.0), 15.0);
    mv(&mut v, bx(4.0) + 2.0, 15.0);
    release(&mut v, bx(4.0) + 2.0, 15.0);
    assert_eq!(v.selected_text(), "ell");
    // Dragging back past the anchor reverses the selection.
    press(&mut v, bx(4.0), 15.0);
    mv(&mut v, bx(2.0), 15.0);
    release(&mut v, bx(2.0), 15.0);
    assert_eq!(v.selected_text(), "ll");
    type_text(&mut v, "_");
    assert_eq!(v.form_value(a).unwrap(), "he_o world");
}

#[test]
fn a_drag_from_a_field_into_the_text_selects_nothing_in_the_document() {
    let mut v = view("<p>document words</p><input id=a style='width:200px' value=abc>");
    press(&mut v, bx(1.0), 20.0 + 15.0);
    mv(&mut v, 60.0, 10.0);
    release(&mut v, 60.0, 10.0);
    // The press belongs to the field: its caret follows the pointer (to the end of its line,
    // the paragraph above is not selected).
    assert_eq!(v.selected_text(), "bc");
    v.clear_selection();
    assert_eq!(v.selected_text(), "bc", "the field's selection is its own");
    key(&mut v, Key::ArrowLeft);
    assert!(!v.has_selection());
}

#[test]
fn a_double_click_selects_the_word() {
    let mut v = view("<input id=a style='width:290px' value='foo bar baz'>");
    click(&mut v, bx(5.0), 15.0);
    click(&mut v, bx(5.0), 15.0);
    assert_eq!(v.selected_text(), "bar");
    // A triple click selects the whole field.
    click(&mut v, bx(5.0), 15.0);
    assert_eq!(v.selected_text(), "foo bar baz");
}

#[test]
fn a_triple_click_selects_a_line_of_a_textarea() {
    let mut v = view("<textarea id=t rows=3 style='width:200px'>ab cd\nef gh\nij</textarea>");
    let (x, y) = (bx(1.0), 4.0 + 24.0 + 12.0);
    click(&mut v, x, y);
    click(&mut v, x, y);
    assert_eq!(v.selected_text(), "ef");
    click(&mut v, x, y);
    assert_eq!(v.selected_text(), "ef gh");
}

#[test]
fn cut_copies_and_deletes_and_paste_is_text_input() {
    let mut v = view("<input id=a style='width:200px' value='one two three'>");
    let a = node(&mut v, "a");
    click(&mut v, 190.0, 15.0);
    key(&mut v, Key::Home);
    for _ in 0..4 {
        shift(&mut v, Key::ArrowRight);
    }
    v.drain_events();
    ctrl(&mut v, 'x');
    assert_eq!(copies(&mut v), vec!["one ".to_owned()]);
    assert_eq!(v.form_value(a).unwrap(), "two three");
    // Ctrl+V does nothing by itself; the embedder pastes its clipboard as text.
    ctrl(&mut v, 'v');
    assert_eq!(v.form_value(a).unwrap(), "two three");
    key(&mut v, Key::End);
    type_text(&mut v, " pasted");
    assert_eq!(v.form_value(a).unwrap(), "two three pasted");
    // Cut with an empty selection does nothing, and a read-only field copies but keeps its text.
    v.drain_events();
    ctrl(&mut v, 'x');
    assert!(copies(&mut v).is_empty());
    let mut v = view("<input id=r readonly style='width:200px' value=fixed>");
    let r = node(&mut v, "r");
    click(&mut v, 150.0, 15.0);
    ctrl(&mut v, 'a');
    v.drain_events();
    ctrl(&mut v, 'x');
    assert_eq!(copies(&mut v), vec!["fixed".to_owned()]);
    assert_eq!(v.form_value(r).unwrap(), "fixed");
}

#[test]
fn a_long_value_scrolls_so_the_caret_stays_visible() {
    let long = "0123456789".repeat(5);
    let mut v = view(&format!(
        "<input id=a style='outline:0;width:100px;box-sizing:border-box' value={long}>"
    ));
    let a = node(&mut v, "a");
    assert_eq!(v.scroll_offset_of(a), Some((0.0, 0.0)));
    click(&mut v, 50.0, 15.0);
    key(&mut v, Key::End);
    let end = v.render();
    let carets = caret_columns(&end);
    assert_eq!(carets.len(), 1, "one caret column: {carets:?}");
    assert!(
        (4..=97).contains(&carets[0]),
        "the caret is inside the box: {carets:?}"
    );
    let (ox, _) = v.scroll_offset_of(a).unwrap();
    assert!(ox > 100.0, "scrolled by {ox}");
    // Home goes back.
    key(&mut v, Key::Home);
    assert_eq!(v.scroll_offset_of(a), Some((0.0, 0.0)));
    let start = caret_columns(&v.render());
    assert_eq!(start.len(), 1);
    assert!(start[0] <= 6, "caret at the start: {start:?}");
    // Typing at the end keeps following the caret, and the text beyond the box is clipped.
    key(&mut v, Key::End);
    type_text(&mut v, "XYZ");
    let carets = caret_columns(&v.render());
    assert_eq!(carets.len(), 1);
    assert!((4..=97).contains(&carets[0]), "{carets:?}");
    // A press in the scrolled field maps the pointer through the offset.
    click(&mut v, 20.0, 15.0);
    type_text(&mut v, "_");
    let value = v.form_value(a).unwrap();
    let at = value.find('_').unwrap();
    assert!((40..=53).contains(&at), "inserted at {at}: {value}");
    // Nothing is painted outside the box.
    let frame = v.render();
    let outside = (100..frame.width)
        .flat_map(|x| (0..40).map(move |y| (x, y)))
        .filter(|&(x, y)| {
            let i = ((y * frame.width + x) * 4) as usize;
            frame.rgba[i + 1] < 200
        })
        .count();
    assert_eq!(outside, 0, "the text is clipped to the field");
}

#[test]
fn a_textarea_keeps_the_caret_line_visible() {
    let lines: Vec<String> = (0..8).map(|i| format!("line{i}")).collect();
    let mut v = view(&format!(
        "<textarea id=t rows=3 style='width:200px'>{}</textarea>",
        lines.join("\n")
    ));
    let t = node(&mut v, "t");
    click(&mut v, 100.0, 20.0);
    key(&mut v, Key::ArrowUp);
    assert_eq!(v.scroll_offset_of(t).unwrap().1, 0.0);
    for _ in 0..7 {
        key(&mut v, Key::ArrowDown);
    }
    let (_, oy) = v.scroll_offset_of(t).unwrap();
    assert!(oy > 80.0, "scrolled by {oy}");
    let carets = caret_columns(&v.render());
    assert!(!carets.is_empty(), "the caret line is painted in the box");
    key(&mut v, Key::ArrowDown);
    for _ in 0..7 {
        key(&mut v, Key::ArrowUp);
    }
    assert_eq!(v.scroll_offset_of(t).unwrap().1, 0.0);
    // Typing new lines at the end follows them.
    key(&mut v, Key::End);
    ctrl(&mut v, 'a');
    key(&mut v, Key::ArrowRight);
    type_text(&mut v, "\n\n\nlast");
    assert!(v.scroll_offset_of(t).unwrap().1 > 100.0);
    assert!(!caret_columns(&v.render()).is_empty());
}

#[test]
fn the_field_selection_is_painted_with_the_document_highlight() {
    let mut v = view("<input id=a style='width:200px;color:#000;outline:0' value='hello world'>");
    click(&mut v, 190.0, 15.0);
    assert_eq!(blue(&v.render()), 0);
    ctrl(&mut v, 'a');
    let frame = v.render();
    let n = blue(&frame);
    assert!(n > 800, "the selected text is highlighted: {n} px");
    // The highlight covers the selected chars only: 5 of 11 chars.
    key(&mut v, Key::Home);
    for _ in 0..5 {
        shift(&mut v, Key::ArrowRight);
    }
    let part = blue(&v.render());
    assert!(
        part > 300 && part < n * 6 / 10,
        "5 of 11 chars: {part} of {n}"
    );
    // The highlight colour is the document one: #3390FF at alpha 0.4 over white.
    let frame = v.render();
    let (x, y) = (bx(1.0) as u32, 20);
    let i = ((y * frame.width + x) * 4) as usize;
    let p = &frame.rgba[i..i + 4];
    assert!(
        (p[0] as i32 - 0xAD).abs() <= 6 && (p[1] as i32 - 0xD0).abs() <= 6 && p[2] >= 0xF8,
        "{p:?}"
    );
    // No caret while a selection exists; a click clears the highlight.
    assert!(caret_columns(&frame).is_empty());
    click(&mut v, 100.0, 15.0);
    assert_eq!(blue(&v.render()), 0);
}

#[test]
fn a_field_selection_and_a_document_selection_exclude_each_other() {
    let mut v = view("<p>document words</p><input id=a style='width:200px' value=abcdef>");
    // Document selection by drag, then a field selection replaces it.
    press(&mut v, 1.0, 10.0);
    mv(&mut v, 60.0, 10.0);
    release(&mut v, 60.0, 10.0);
    assert!(v.selected_text().starts_with("doc"));
    click(&mut v, 100.0, 20.0 + 15.0);
    ctrl(&mut v, 'a');
    assert_eq!(v.selected_text(), "abcdef");
    let frame = v.render();
    assert!(blue(&frame) > 300);
    // A document drag clears the field selection (and its highlight) and the focus.
    press(&mut v, 1.0, 10.0);
    mv(&mut v, 60.0, 10.0);
    release(&mut v, 60.0, 10.0);
    assert!(v.selected_text().starts_with("doc"));
    assert!(!v.has_focus());
    // Back in the field by Tab: its old selection is gone.
    key(&mut v, Key::Tab);
    assert_eq!(v.focused_id().as_deref(), Some("a"));
    assert!(v.selected_text().starts_with("doc"));
    // Select-all through the API clears the field's selection as well.
    ctrl(&mut v, 'a');
    assert_eq!(v.selected_text(), "abcdef");
    v.select_all();
    assert!(v.selected_text().starts_with("doc"));
}

#[test]
fn caret_placement_in_a_read_only_field_selects_but_does_not_edit() {
    let mut v = view("<input id=r readonly style='width:200px' value=fixed>");
    let r = node(&mut v, "r");
    click(&mut v, bx(1.0), 15.0);
    shift(&mut v, Key::ArrowRight);
    shift(&mut v, Key::ArrowRight);
    assert_eq!(v.selected_text(), "ix");
    type_text(&mut v, "Q");
    key(&mut v, Key::Backspace);
    assert_eq!(v.form_value(r).unwrap(), "fixed");
}

#[test]
fn shift_click_extends_the_selection_from_the_anchor() {
    let mut v = view("<input id=a style='width:200px' value=abcdef>");
    let a = node(&mut v, "a");
    click(&mut v, bx(2.0), 15.0);
    assert!(!v.has_selection());
    shift_click(&mut v, bx(5.0), 15.0);
    assert_eq!(v.selected_text(), "cde");
    assert_eq!(v.focused_id().as_deref(), Some("a"));
    // The anchor stays where the selection began; a Shift + click on the other side moves only
    // the caret.
    shift_click(&mut v, bx(1.0), 15.0);
    assert_eq!(v.selected_text(), "b");
    type_text(&mut v, "_");
    assert_eq!(v.form_value(a).unwrap(), "a_cdef");
    assert!(!v.has_selection());
}

#[test]
fn shift_click_extends_a_keyboard_selection_across_textarea_lines() {
    let mut v = view("<textarea id=t rows=3 style='width:200px'>ab\ncde\nfgh</textarea>");
    let t = node(&mut v, "t");
    click(&mut v, bx(1.0), 4.0 + 12.0);
    shift(&mut v, Key::ArrowRight);
    assert_eq!(v.selected_text(), "b");
    shift_click(&mut v, bx(2.0), 4.0 + 24.0 + 12.0);
    assert_eq!(v.selected_text(), "b\ncd");
    shift_click(&mut v, bx(0.0), 4.0 + 12.0);
    assert_eq!(v.selected_text(), "a");
    // A plain click collapses the selection.
    click(&mut v, bx(2.0), 4.0 + 48.0 + 12.0);
    assert!(!v.has_selection());
    type_text(&mut v, "X");
    assert_eq!(v.form_value(t).unwrap(), "ab\ncde\nfgXh");
}

#[test]
fn shift_click_that_moves_focus_is_a_plain_click() {
    let mut v = view("<input id=a style='width:200px' value=abcdef>");
    let a = node(&mut v, "a");
    shift_click(&mut v, bx(3.0), 15.0);
    assert!(!v.has_selection());
    assert_eq!(v.focused_id().as_deref(), Some("a"));
    type_text(&mut v, "X");
    assert_eq!(v.form_value(a).unwrap(), "abcXdef");
}

#[test]
fn a_read_only_field_selects_with_shift_click() {
    let mut v = view("<input id=a readonly style='width:200px' value=abcdef>");
    let a = node(&mut v, "a");
    click(&mut v, bx(1.0), 15.0);
    shift_click(&mut v, bx(4.0), 15.0);
    assert_eq!(v.selected_text(), "bcd");
    type_text(&mut v, "X");
    assert_eq!(v.form_value(a).unwrap(), "abcdef");
}

#[test]
fn soft_wrapped_textarea_arrows_follow_visual_lines() {
    let value = "abcdefghijklmnopqrstuvwxyz";
    // 16 chars fit on each visual line at width 200px (20 px monospace).
    let mut v = view(&format!(
        "<textarea id=t style='width:200px'>{value}</textarea>"
    ));
    let t = node(&mut v, "t");
    click(&mut v, bx(4.0), 4.0 + 12.0);
    key(&mut v, Key::ArrowDown);
    type_text(&mut v, "X");
    assert_eq!(
        v.form_value(t).unwrap(),
        "abcdefghijklmnopqrstXuvwxyz",
        "Down moves to the same column on the wrapped line"
    );

    let mut v = view(&format!(
        "<textarea id=t style='width:200px'>{value}</textarea>"
    ));
    let t = node(&mut v, "t");
    click(&mut v, bx(10.0), 4.0 + 24.0 + 12.0);
    key(&mut v, Key::ArrowUp);
    type_text(&mut v, "X");
    assert_eq!(v.form_value(t).unwrap(), "abcdefghijXklmnopqrstuvwxyz");

    // Down on the last visual line goes to the end of the value.
    let mut v = view(&format!(
        "<textarea id=t style='width:200px'>{value}</textarea>"
    ));
    let t = node(&mut v, "t");
    click(&mut v, bx(2.0), 4.0 + 24.0 + 12.0);
    key(&mut v, Key::ArrowDown);
    type_text(&mut v, "X");
    assert_eq!(v.form_value(t).unwrap(), format!("{value}X"));
}

#[test]
fn textarea_arrows_keep_the_preferred_column_across_lines() {
    let mut v = view("<textarea id=t style='width:200px'>abcdefghij\nabc\nabcdefghij</textarea>");
    let t = node(&mut v, "t");
    click(&mut v, bx(8.0), 4.0 + 12.0);
    key(&mut v, Key::ArrowDown);
    key(&mut v, Key::ArrowDown);
    type_text(&mut v, "X");
    assert_eq!(
        v.form_value(t).unwrap(),
        "abcdefghij\nabc\nabcdefghXij",
        "the column is kept after a shorter line clamps it"
    );

    let mut v = view("<textarea id=t style='width:200px'>abcdefghij\nabc\nabcdefghij</textarea>");
    let t = node(&mut v, "t");
    click(&mut v, bx(8.0), 4.0 + 12.0);
    key(&mut v, Key::ArrowDown);
    key(&mut v, Key::ArrowDown);
    key(&mut v, Key::ArrowUp);
    key(&mut v, Key::ArrowUp);
    type_text(&mut v, "X");
    assert_eq!(
        v.form_value(t).unwrap(),
        "abcdefghXij\nabc\nabcdefghij",
        "Up restores the preferred column after a shorter line"
    );
}

#[test]
fn textarea_arrows_cross_soft_wraps_and_preserved_newlines() {
    // The first logical line (18 chars) wraps after 15; the newline then starts "xy".
    let mut v = view("<textarea id=t style='width:200px'>abcdefghijklmnopqr\nxy</textarea>");
    let t = node(&mut v, "t");
    click(&mut v, bx(10.0), 4.0 + 12.0);
    key(&mut v, Key::ArrowDown);
    key(&mut v, Key::ArrowDown);
    key(&mut v, Key::ArrowUp);
    key(&mut v, Key::ArrowUp);
    type_text(&mut v, "X");
    assert_eq!(v.form_value(t).unwrap(), "abcdefghijXklmnopqr\nxy");
}

#[test]
fn shift_arrows_select_across_soft_wrapped_lines() {
    let value = "abcdefghijklmnopqrstuvwxyz";
    let mut v = view(&format!(
        "<textarea id=t style='width:200px'>{value}</textarea>"
    ));
    click(&mut v, bx(4.0), 4.0 + 12.0);
    shift(&mut v, Key::ArrowDown);
    assert_eq!(v.selected_text(), "efghijklmnopqrst");
    assert!(v.has_selection());
    shift(&mut v, Key::ArrowDown);
    assert_eq!(v.selected_text(), "efghijklmnopqrstuvwxyz");
    // Shrinking back to the start of the visual selection leaves nothing selected.
    let mut v = view(&format!(
        "<textarea id=t style='width:200px'>{value}</textarea>"
    ));
    let t = node(&mut v, "t");
    click(&mut v, bx(4.0), 4.0 + 12.0);
    shift(&mut v, Key::ArrowDown);
    assert_eq!(v.selected_text(), "efghijklmnopqrst");
    shift(&mut v, Key::ArrowUp);
    assert!(!v.has_selection());
    shift(&mut v, Key::ArrowDown);
    type_text(&mut v, "Z");
    assert_eq!(v.form_value(t).unwrap(), "abcdZuvwxyz");
    assert!(!v.has_selection());
}

#[test]
fn textarea_visual_arrows_keep_clusters_and_cross_empty_lines() {
    // A combining mark is one cluster: moving up lands after it, never inside it.
    let mut v = view("<textarea id=t style='width:200px'>e\u{301}\nab</textarea>");
    let t = node(&mut v, "t");
    click(&mut v, bx(1.0), 4.0 + 24.0 + 12.0);
    key(&mut v, Key::ArrowUp);
    type_text(&mut v, "X");
    assert_eq!(v.form_value(t).unwrap(), "e\u{301}X\nab");

    // Empty lines are visual lines of their own and typing lays out before the next arrow.
    let mut v = view("<textarea id=t style='width:200px'>ab\n\ncd</textarea>");
    let t = node(&mut v, "t");
    click(&mut v, bx(0.0), 4.0 + 24.0 + 12.0);
    type_text(&mut v, "X");
    assert_eq!(v.form_value(t).unwrap(), "ab\nX\ncd");
    key(&mut v, Key::ArrowUp);
    type_text(&mut v, "Y");
    assert_eq!(v.form_value(t).unwrap(), "aYb\nX\ncd");
}

#[test]
fn dragging_a_field_outside_its_box_auto_scrolls_horizontally() {
    use std::time::{Duration, Instant};
    let value = "0123456789".repeat(5);
    let mut v = view(&format!(
        "<input id=a style='width:100px;box-sizing:border-box' value={value}>"
    ));
    let a = node(&mut v, "a");
    let now = Instant::now();
    press(&mut v, bx(1.0), 15.0);
    // The pointer is outside the content box on the right: the caret goes to the nearest
    // visible boundary, not to the end of the value.
    mv(&mut v, 250.0, 15.0);
    let first = v.selected_text();
    assert!(!first.is_empty(), "a selection from the press anchor");
    assert!(
        first.len() < value.len(),
        "clamped to the visible text: {first:?}"
    );
    assert_eq!(v.scroll_offset_of(a), Some((0.0, 0.0)));
    let due = v.pump(now).next_wakeup.unwrap();
    assert!(due > now);
    assert_eq!(v.scroll_offset_of(a), Some((0.0, 0.0)));
    v.pump(due);
    let (ox, _) = v.scroll_offset_of(a).unwrap();
    assert!(ox > 0.0 && ox <= 16.0, "one bounded step: {ox}");
    let second = v.selected_text();
    assert!(
        second.len() > first.len(),
        "selection follows the visible edge"
    );
    assert!(second.len() < value.len());
    // A late tick takes at most one more bounded step (no catch-up).
    v.pump(due + Duration::from_secs(60));
    let (ox2, _) = v.scroll_offset_of(a).unwrap();
    assert!(ox2 > ox && ox2 - ox <= 16.0, "{ox} -> {ox2}");
    // Moving back inside the content box stops scrolling.
    mv(&mut v, 50.0, 15.0);
    v.pump(due + Duration::from_secs(61));
    assert_eq!(v.scroll_offset_of(a).unwrap().0, ox2);
    // Moving outside on the left scrolls back toward the pointer.
    mv(&mut v, -50.0, 15.0);
    let wake = v.pump(due + Duration::from_secs(62)).next_wakeup.unwrap();
    v.pump(wake);
    let back = v.scroll_offset_of(a).unwrap().0;
    assert!(back < ox2 && ox2 - back <= 16.0, "{ox2} -> {back}");
    // Release stops the timer.
    release(&mut v, -50.0, 15.0);
    let stopped = v.scroll_offset_of(a).unwrap().0;
    v.pump(wake + Duration::from_secs(1));
    assert_eq!(v.scroll_offset_of(a).unwrap().0, stopped);
}

#[test]
fn dragging_a_textarea_outside_its_box_auto_scrolls_vertically() {
    use std::time::{Duration, Instant};
    let lines: Vec<String> = (0..10).map(|i| format!("line{i}")).collect();
    let value = lines.join("\n");
    let mut v = view(&format!(
        "<textarea id=t rows=3 style='width:200px'>{value}</textarea>"
    ));
    let t = node(&mut v, "t");
    let now = Instant::now();
    press(&mut v, bx(1.0), 4.0 + 12.0);
    mv(&mut v, bx(1.0), 190.0);
    let first = v.selected_text();
    assert!(!first.is_empty());
    assert!(
        first.len() < value.len(),
        "only the visible lines: {first:?}"
    );
    let due = v.pump(now).next_wakeup.unwrap();
    assert!(due > now);
    assert_eq!(v.scroll_offset_of(t).unwrap().1, 0.0);
    v.pump(due);
    let (_, oy) = v.scroll_offset_of(t).unwrap();
    assert!(oy > 0.0 && oy <= 16.0, "one bounded step: {oy}");
    let second = v.selected_text();
    assert!(second.len() > first.len(), "selection reaches further");
    assert!(second.len() < value.len());
    v.pump(due + Duration::from_secs(60));
    let (_, oy2) = v.scroll_offset_of(t).unwrap();
    assert!(oy2 > oy && oy2 - oy <= 16.0, "{oy} -> {oy2}");
    // Moving above the content box scrolls back toward the pointer, one bounded step.
    mv(&mut v, bx(1.0), -30.0);
    let wake = v.pump(due + Duration::from_secs(61)).next_wakeup.unwrap();
    let (_, back) = v.scroll_offset_of(t).unwrap();
    assert!(back < oy2 && oy2 - back <= 16.0, "{oy2} -> {back}");
    release(&mut v, bx(1.0), -30.0);
    let stopped = v.scroll_offset_of(t).unwrap().1;
    v.pump(wake + Duration::from_secs(1));
    assert_eq!(v.scroll_offset_of(t).unwrap().1, stopped);
}

#[test]
fn field_auto_scroll_is_bounded_and_ignores_bad_points() {
    use std::time::{Duration, Instant};
    let value = "0123456789".repeat(5);
    let mut v = view(&format!(
        "<input id=a style='width:100px;box-sizing:border-box' value={value}>"
    ));
    let a = node(&mut v, "a");
    let now = Instant::now();
    press(&mut v, bx(1.0), 15.0);
    // Many pointer moves outside the box still arm one step per frame.
    for x in [200.0, 300.0, 400.0, 500.0, 1.0e30] {
        mv(&mut v, x, 15.0);
    }
    let due = v.pump(now).next_wakeup.unwrap();
    v.pump(due);
    let (ox, _) = v.scroll_offset_of(a).unwrap();
    assert!(ox > 0.0 && ox <= 16.0, "one step after many moves: {ox}");
    // A non-finite point stops auto-scroll without panicking.
    mv(&mut v, f32::NAN, 15.0);
    v.pump(due + Duration::from_secs(1));
    assert_eq!(v.scroll_offset_of(a).unwrap().0, ox);
    // Hiding stops it too.
    mv(&mut v, 400.0, 15.0);
    let wake = v.pump(due + Duration::from_secs(2)).next_wakeup.unwrap();
    v.set_visible(false);
    v.pump(wake);
    assert_eq!(v.scroll_offset_of(a).unwrap().0, ox);
    v.set_visible(true);
    v.pump(wake + Duration::from_secs(1));
    assert_eq!(v.scroll_offset_of(a).unwrap().0, ox);
    release(&mut v, 400.0, 15.0);
}
