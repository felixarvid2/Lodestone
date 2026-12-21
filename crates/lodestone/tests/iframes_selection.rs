//! `<iframe>` part 3e-1: a text selection inside a frame's document. A primary
//! press or drag in a frame's document selects its rendered text (a double click
//! a word, a triple click a block); only one document selects at a time; Ctrl or
//! Meta + A selects all of the document that has a selection or the focus and
//! Ctrl or Meta + C copies it; the highlight is painted in the frame.

use lodestone::{
    AllowAll, Engine, EngineConfig, InputEvent, Key, Modifiers, PointerButton, Url, View,
    ViewConfig, ViewEvent,
};

fn config() -> ViewConfig {
    ViewConfig {
        width: 200,
        height: 200,
        scale_factor: 1.0,
    }
}

fn view(html: &str) -> View {
    let engine = Engine::new(EngineConfig::default());
    let mut v = engine.create_view(config(), Box::new(AllowAll));
    v.load_html(html, Url::parse("https://example.test/page").unwrap());
    v.pump(std::time::Instant::now());
    v.render();
    v.pump(std::time::Instant::now());
    v.render();
    v.drain_events();
    v
}

/// A 200 x 100 borderless iframe at the top-left whose document is `body`.
fn frame(body: &str) -> String {
    format!(
        "<!DOCTYPE html><style>body{{margin:0}}</style>\
         <iframe style='border:0;width:200px;height:100px;display:block' srcdoc=\"{}\"></iframe>",
        doc(body)
    )
}

/// The frame's own document: a red canvas with 20 px lines.
fn doc(body: &str) -> String {
    format!("<body style='margin:0;background:red'>{body}")
}

/// A 20 px line of text on a cyan block in the frame's document.
fn line(text: &str) -> String {
    format!(
        "<div style='margin:0;font-size:16px;line-height:20px;height:20px;\
         background:#00ffff'>{text}</div>"
    )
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

fn mv(v: &mut View, x: f32, y: f32) {
    v.send_input(InputEvent::PointerMove { x, y });
}

fn drag(v: &mut View, from: (f32, f32), to: (f32, f32)) {
    press(v, from.0, from.1);
    mv(v, to.0, to.1);
    release(v, to.0, to.1);
}

fn key(v: &mut View, k: Key, modifiers: Modifiers) {
    for pressed in [true, false] {
        v.send_input(InputEvent::Key {
            key: k,
            modifiers,
            pressed,
        });
    }
}

fn ctrl(c: char) -> (Key, Modifiers) {
    (
        Key::Char(c),
        Modifiers {
            ctrl: true,
            ..Modifiers::default()
        },
    )
}

/// Pixels of the rendered frame matching `f`.
fn count(v: &mut View, f: impl Fn(u8, u8, u8) -> bool) -> usize {
    let frame = v.render();
    frame
        .rgba
        .chunks_exact(4)
        .filter(|p| f(p[0], p[1], p[2]))
        .count()
}

/// The selection highlight over the frame's cyan block, not the cyan itself.
fn bluish(r: u8, g: u8, b: u8) -> bool {
    b > 200 && r < 220 && g < 235 && b > r.saturating_add(40)
}

#[test]
fn a_drag_in_a_frame_selects_its_text() {
    let mut v = view(&frame(&line("hello world")));
    assert_eq!(v.selected_text(), "");
    drag(&mut v, (1.0, 10.0), (199.0, 10.0));
    assert_eq!(v.selected_text(), "hello world");
    assert!(v.has_selection());
}

#[test]
fn dragging_backwards_in_a_frame_selects_the_same_text() {
    let mut v = view(&frame(&line("hello")));
    drag(&mut v, (35.0, 10.0), (1.0, 10.0));
    let t = v.selected_text();
    assert!(!t.is_empty() && "hello".starts_with(&t), "{t:?}");
}

#[test]
fn a_double_click_selects_a_word_and_a_triple_click_the_block_in_a_frame() {
    let mut v = view(&frame(&line("one two three")));
    // x = 10 is in "one".
    press(&mut v, 10.0, 10.0);
    release(&mut v, 10.0, 10.0);
    press(&mut v, 10.0, 10.0);
    release(&mut v, 10.0, 10.0);
    assert_eq!(v.selected_text(), "one");
    // A third press in the same place selects the block.
    press(&mut v, 10.0, 10.0);
    release(&mut v, 10.0, 10.0);
    assert_eq!(v.selected_text(), "one two three");
}

#[test]
fn a_selection_in_a_frame_replaces_the_pages_and_vice_versa() {
    let html = format!(
        "<!DOCTYPE html><style>body{{margin:0}}iframe{{border:0;width:200px;\
         height:100px;display:block}}</style>{}\
         <iframe style='border:0;width:200px;height:100px;display:block' \
         srcdoc=\"{}\"></iframe>",
        line("page text"),
        doc(&line("frame text"))
    );
    let mut v = view(&html);
    // The page's line is y = 0..20; the iframe starts at y = 20.
    drag(&mut v, (1.0, 10.0), (199.0, 10.0));
    assert_eq!(v.selected_text(), "page text");
    drag(&mut v, (1.0, 30.0), (199.0, 30.0));
    assert_eq!(v.selected_text(), "frame text", "only the frame selects");
    // Selecting the page again clears the frame.
    drag(&mut v, (1.0, 10.0), (199.0, 10.0));
    assert_eq!(v.selected_text(), "page text");
}

#[test]
fn ctrl_a_selects_a_frames_document_and_ctrl_c_copies_it() {
    let mut v = view(&frame(&line("hello")));
    // A press focuses the frame's document (and starts a collapsed selection).
    press(&mut v, 10.0, 10.0);
    release(&mut v, 10.0, 10.0);
    v.drain_events();
    let (a, m) = ctrl('a');
    key(&mut v, a, m);
    assert_eq!(v.selected_text(), "hello");
    let (c, m) = ctrl('c');
    key(&mut v, c, m);
    let events = v.drain_events();
    assert!(
        events
            .iter()
            .any(|e| matches!(e, ViewEvent::CopyRequested { text } if text == "hello"))
    );
}

#[test]
fn ctrl_a_without_focus_still_targets_the_page() {
    let mut v = view(&frame(&line("hello")));
    let (a, m) = ctrl('a');
    key(&mut v, a, m);
    // Nothing has focus and nothing is selected: the page's document (no text).
    assert_eq!(v.selected_text(), "");
    assert!(!v.has_selection());
}

#[test]
fn context_info_reports_the_selection_inside_the_frame() {
    let mut v = view(&frame(&line("hello")));
    drag(&mut v, (1.0, 10.0), (199.0, 10.0));
    let info = v.context_info(1.0, 10.0);
    assert_eq!(info.selection.as_deref(), Some("hello"));
    v.clear_selection();
    assert_eq!(v.context_info(1.0, 10.0).selection, None);
}

#[test]
fn a_frame_selection_is_highlighted() {
    let mut v = view(&frame(&line("hello")));
    let before = count(&mut v, bluish);
    assert!(before < 50, "only anti-aliased block edges: {before}");
    drag(&mut v, (1.0, 10.0), (199.0, 10.0));
    let after = count(&mut v, bluish);
    assert!(after > before + 100, "the highlight paints: {after}");
    v.clear_selection();
    assert_eq!(count(&mut v, bluish), before);
}

#[test]
fn a_drag_that_leaves_the_frame_stops_extending() {
    let html = format!(
        "<!DOCTYPE html><style>body{{margin:0}}iframe{{border:0;width:100px;\
         height:50px;display:block}}</style>{}\
         <iframe style='border:0;width:100px;height:50px;display:block;background:blue' \
         srcdoc=\"{}\"></iframe>",
        line("outside"),
        doc(&line("inside"))
    );
    let mut v = view(&html);
    // The page text is y = 0..20; the iframe is y = 20..70 with x = 0..100.
    press(&mut v, 1.0, 30.0);
    mv(&mut v, 99.0, 30.0);
    // Still inside the frame: "inside".
    assert_eq!(v.selected_text(), "inside");
    // Leaving the frame does not extend into the page's text.
    mv(&mut v, 150.0, 10.0);
    release(&mut v, 150.0, 10.0);
    assert_eq!(v.selected_text(), "inside");
}

#[test]
fn a_selection_inside_a_nested_frame_uses_the_innermost_document() {
    let inner = format!(
        "<iframe style='border:0;width:100px;height:50px;display:block;background:blue' \
         srcdoc=\"{}\"></iframe>",
        doc(&line("hello"))
    );
    let mut v = view(&frame(&inner.replace('"', "&quot;")));
    drag(&mut v, (1.0, 10.0), (99.0, 10.0));
    assert_eq!(v.selected_text(), "hello");
    assert!(v.has_selection());
}

#[test]
fn hostile_points_inside_frames_do_not_panic() {
    let mut v = view(&frame(&line("hello")));
    let points = [
        (f32::NAN, 10.0),
        (1.0, f32::INFINITY),
        (f32::NEG_INFINITY, f32::NAN),
        (1e30, -1e30),
        (-1.0, -1.0),
        (199.0, 10.0),
    ];
    for &(x, y) in &points {
        press(&mut v, x, y);
        mv(&mut v, x, y);
        release(&mut v, x, y);
        let _ = v.hit_test(x, y);
        let info = v.context_info(x, y);
        assert!(info.selection.is_none_or(|s| s.chars().count() <= 5));
    }
    assert!(v.selected_text().chars().count() <= 5);
}

#[test]
fn a_frame_selection_is_dropped_by_a_navigation() {
    let mut v = view(&frame(&line("hello")));
    drag(&mut v, (1.0, 10.0), (199.0, 10.0));
    assert!(v.has_selection());
    v.load_html(
        "<!DOCTYPE html><div>other</div>",
        Url::parse("https://example.test/next").unwrap(),
    );
    assert!(!v.has_selection());
    assert_eq!(v.selected_text(), "");
}

#[test]
fn word_drag_and_shift_click_stay_in_the_frame() {
    let mut v = view(&frame(&(line("alpha") + &line("beta") + &line("gamma"))));
    press(&mut v, 2., 30.);
    release(&mut v, 2., 30.);
    press(&mut v, 2., 30.);
    mv(&mut v, 2., 50.);
    assert_eq!(v.selected_text(), "beta\ngamma");
    mv(&mut v, 2., 10.);
    assert_eq!(v.selected_text(), "alpha\nbeta");
    release(&mut v, 2., 10.);
    v.send_input(InputEvent::PointerDown {
        x: 1.,
        y: 50.,
        button: PointerButton::Primary,
        modifiers: Modifiers {
            shift: true,
            ..Default::default()
        },
    });
    release(&mut v, 1., 50.);
    assert_eq!(v.selected_text(), "");
    assert_eq!(v.scroll_y(), 0.);
}

#[test]
fn user_select_all_in_frame_uses_only_that_document() {
    let mut v = view(&frame(&format!(
        "<section style='user-select:all'>{}{}</section>{}",
        line("one"),
        line("two"),
        line("other")
    )));
    press(&mut v, 3., 30.);
    release(&mut v, 3., 30.);
    assert_eq!(v.selected_text(), "one\ntwo");
}
