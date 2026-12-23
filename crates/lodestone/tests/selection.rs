//! Text selection and copy: pointer selection (drag, double and triple click), Ctrl+A and Ctrl+C,
//! `View::selected_text`, the highlight in the frame, `::selection`, `user-select` and the
//! selection being cleared by a navigation.

use lodestone::{
    AllowAll, Engine, EngineConfig, InputEvent, Key, Modifiers, PointerButton, Url, View,
    ViewConfig, ViewEvent,
};

fn view(html: &str) -> View {
    let engine = Engine::new(EngineConfig::default());
    let config = ViewConfig {
        width: 200,
        height: 200,
        scale_factor: 1.0,
    };
    let mut v = engine.create_view(config, Box::new(AllowAll));
    v.load_html(html, Url::parse("https://example.test/page").unwrap());
    v.drain_events();
    v
}

/// Fixed 20 px lines, no margins: line `n` (from 0) spans y = 20n .. 20n + 20.
const BASE: &str = "<!DOCTYPE html><style>body{margin:0}p,div,pre{margin:0;font-size:16px;\
                    line-height:20px}</style>";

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

fn click(v: &mut View, x: f32, y: f32) {
    press(v, x, y);
    release(v, x, y);
}

fn ctrl(v: &mut View, c: char) {
    v.send_input(InputEvent::Key {
        key: Key::Char(c),
        modifiers: Modifiers {
            ctrl: true,
            ..Modifiers::default()
        },
        pressed: true,
    });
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

fn bluish(r: u8, g: u8, b: u8) -> bool {
    b > 200 && r < 220 && g < 235 && b > r.saturating_add(40)
}

#[test]
fn drag_selects_the_text_between_the_points() {
    let mut v = view(&format!("{BASE}<p>hello world</p>"));
    assert_eq!(v.selected_text(), "");
    drag(&mut v, (1.0, 10.0), (199.0, 10.0));
    assert_eq!(v.selected_text(), "hello world");
    assert!(v.has_selection());
}

#[test]
fn a_partial_drag_selects_a_growing_prefix() {
    let mut v = view(&format!("{BASE}<p>hello world</p>"));
    let mut last = 0;
    let mut saw_partial = false;
    for x in (2..120).step_by(3) {
        drag(&mut v, (1.0, 10.0), (x as f32, 10.0));
        let t = v.selected_text();
        assert!("hello world".starts_with(&t), "{t:?} at {x}");
        assert!(t.len() >= last, "shrank at {x}");
        saw_partial |= !t.is_empty() && t.len() < "hello world".len();
        last = t.len();
        // Clear between runs so a stale click count cannot turn the drag into a word select.
        v.clear_selection();
        std::thread::sleep(std::time::Duration::from_millis(1));
    }
    assert!(saw_partial);
}

#[test]
fn dragging_backwards_selects_the_same_text() {
    let mut v = view(&format!("{BASE}<p>hello world</p>"));
    drag(&mut v, (199.0, 10.0), (1.0, 10.0));
    // The press is past the end of the text.
    assert_eq!(v.selected_text(), "hello world");
    let mut v = view(&format!("{BASE}<p>hello world</p>"));
    let mut right = None;
    for x in (1..199).rev() {
        press(&mut v, x as f32, 10.0);
        if v.has_selection() || v.selected_text().is_empty() && right.is_none() {
            // A press that landed on text keeps the drag state.
        }
        mv(&mut v, 0.0, 10.0);
        release(&mut v, 0.0, 10.0);
        if !v.selected_text().is_empty() {
            right = Some(x);
            break;
        }
    }
    assert!(right.is_some());
    assert!("hello world".starts_with(&v.selected_text()));
}

#[test]
fn a_drag_over_several_blocks_joins_them_with_newlines() {
    let mut v = view(&format!("{BASE}<p>one two</p><p>three</p><div>four</div>"));
    drag(&mut v, (1.0, 10.0), (199.0, 50.0));
    assert_eq!(v.selected_text(), "one two\nthree\nfour");
    // Ending between lines, past the end of the text: nearest line and fragment.
    let mut v = view(&format!("{BASE}<p>one two</p><p>three</p><div>four</div>"));
    drag(&mut v, (1.0, 10.0), (199.0, 30.0));
    assert_eq!(v.selected_text(), "one two\nthree");
}

#[test]
fn a_press_that_is_not_on_text_clears_the_selection() {
    let mut v = view(&format!("{BASE}<p>hello</p>"));
    v.select_all();
    assert!(v.has_selection());
    click(&mut v, 150.0, 150.0);
    assert!(!v.has_selection());
    assert_eq!(v.selected_text(), "");
}

#[test]
fn a_simple_click_collapses_the_selection() {
    let mut v = view(&format!("{BASE}<p>hello world</p>"));
    v.select_all();
    click(&mut v, 3.0, 10.0);
    assert_eq!(v.selected_text(), "");
    assert!(!v.has_selection());
}

#[test]
fn double_click_selects_a_word_and_triple_click_the_block() {
    // One word per line (the box is 1 px wide), so a point on a line picks its word.
    let html = format!("{BASE}<p style='width:1px'>alpha beta gamma</p><p>other block</p>");
    let mut v = view(&html);
    click(&mut v, 2.0, 30.0);
    click(&mut v, 2.0, 30.0);
    assert_eq!(v.selected_text(), "beta");
    // The third click of the series selects the block's text.
    click(&mut v, 2.0, 30.0);
    assert_eq!(v.selected_text(), "alpha beta gamma");

    // A double click on the first word.
    let mut v = view(&html);
    click(&mut v, 2.0, 10.0);
    click(&mut v, 2.0, 10.0);
    assert_eq!(v.selected_text(), "alpha");
}

#[test]
fn double_click_in_one_line_picks_the_word_under_the_pointer() {
    let mut v = view(&format!("{BASE}<p>aaaa bbbb</p>"));
    // Left edge: first word; far right (still on text, found by scanning): second word.
    click(&mut v, 2.0, 10.0);
    click(&mut v, 2.0, 10.0);
    assert_eq!(v.selected_text(), "aaaa");
    let x = (2..199)
        .rev()
        .find(|&x| v.hit_test(x as f32, 10.0).is_some_and(|h| h.text))
        .expect("text") as f32;
    std::thread::sleep(std::time::Duration::from_millis(600));
    click(&mut v, x - 1.0, 10.0);
    click(&mut v, x - 1.0, 10.0);
    assert_eq!(v.selected_text(), "bbbb");
}

#[test]
fn clicks_far_apart_or_late_do_not_make_a_double_click() {
    let mut v = view(&format!("{BASE}<p>aaaa bbbb</p>"));
    click(&mut v, 2.0, 10.0);
    std::thread::sleep(std::time::Duration::from_millis(600));
    click(&mut v, 2.0, 10.0);
    assert_eq!(v.selected_text(), "");
}

#[test]
fn ctrl_a_selects_everything_and_ctrl_c_requests_a_copy() {
    let mut v = view(&format!(
        "{BASE}<p>one</p><p>two</p><div>three <b>four</b></div>"
    ));
    ctrl(&mut v, 'a');
    assert_eq!(v.selected_text(), "one\ntwo\nthree four");
    v.drain_events();
    ctrl(&mut v, 'c');
    let copies: Vec<String> = v
        .drain_events()
        .into_iter()
        .filter_map(|e| match e {
            ViewEvent::CopyRequested { text } => Some(text),
            _ => None,
        })
        .collect();
    assert_eq!(copies, vec!["one\ntwo\nthree four".to_owned()]);
}

#[test]
fn meta_works_like_ctrl_and_other_modifiers_do_not() {
    let mut v = view(&format!("{BASE}<p>one</p>"));
    v.send_input(InputEvent::Key {
        key: Key::Char('A'),
        modifiers: Modifiers {
            ctrl: true,
            shift: true,
            ..Modifiers::default()
        },
        pressed: true,
    });
    assert!(!v.has_selection());
    v.send_input(InputEvent::Key {
        key: Key::Char('a'),
        modifiers: Modifiers {
            meta: true,
            ..Modifiers::default()
        },
        pressed: true,
    });
    assert_eq!(v.selected_text(), "one");
    // A plain `a` does nothing.
    v.clear_selection();
    v.send_input(InputEvent::Key {
        key: Key::Char('a'),
        modifiers: Modifiers::default(),
        pressed: true,
    });
    assert!(!v.has_selection());
}

#[test]
fn ctrl_c_without_a_selection_sends_nothing() {
    let mut v = view(&format!("{BASE}<p>one</p>"));
    ctrl(&mut v, 'c');
    assert!(
        !v.drain_events()
            .iter()
            .any(|e| matches!(e, ViewEvent::CopyRequested { .. }))
    );
}

#[test]
fn serialisation_keeps_collapsed_whitespace_breaks_and_pre_lines() {
    let mut v = view(&format!("{BASE}<p>a    b\n c</p>"));
    v.select_all();
    assert_eq!(v.selected_text(), "a b c");

    let mut v = view(&format!("{BASE}<p>x<br>y<br><br>z</p>"));
    v.select_all();
    assert_eq!(v.selected_text(), "x\ny\n\nz");

    let mut v = view(&format!("{BASE}<pre>l1\n  l2\nl3</pre>"));
    v.select_all();
    assert_eq!(v.selected_text(), "l1\n  l2\nl3");

    // A soft wrap is a space; inline elements join without one.
    let mut v = view(&format!(
        "{BASE}<p style='width:1px'>one <b>two</b>three</p>"
    ));
    v.select_all();
    assert_eq!(v.selected_text(), "one twothree");
}

#[test]
fn user_select_none_is_not_selected_or_copied() {
    let html = format!("{BASE}<p>a</p><p style='user-select:none'>b <i>inner</i></p><p>c</p>");
    let mut v = view(&html);
    v.select_all();
    assert_eq!(v.selected_text(), "a\nc");
    // A press on it starts nothing.
    let mut v = view(&html);
    drag(&mut v, (1.0, 30.0), (100.0, 30.0));
    assert_eq!(v.selected_text(), "");
    // A descendant can opt back in. Unsupported values leave the preceding declaration alone.
    let html = format!(
        "{BASE}<div style='user-select:none'>x <span style='user-select:text'>y</span></div>\
         <p style='user-select:none;user-select:contain'>z</p>"
    );
    let mut v = view(&html);
    v.select_all();
    assert_eq!(v.selected_text(), "y");
}

#[test]
fn the_selection_paints_a_default_highlight() {
    let mut v = view(&format!("{BASE}<p>hello world</p>"));
    assert_eq!(count(&mut v, bluish), 0);
    v.drain_events();
    v.select_all();
    assert!(
        v.drain_events()
            .iter()
            .any(|e| matches!(e, ViewEvent::FrameInvalidated))
    );
    let on = count(&mut v, bluish);
    assert!(on > 300, "highlight pixels: {on}");
    v.clear_selection();
    assert_eq!(count(&mut v, bluish), 0);
}

#[test]
fn a_partial_selection_highlights_less_than_all() {
    let mut v = view(&format!("{BASE}<p>hello world</p>"));
    v.select_all();
    let all = count(&mut v, bluish);
    v.clear_selection();
    drag(&mut v, (1.0, 10.0), (30.0, 10.0));
    let part = count(&mut v, bluish);
    assert!(part > 0 && part < all, "{part} of {all}");
}

#[test]
fn highlight_follows_a_scrolled_page() {
    let mut v = view(&format!(
        "{BASE}<div style='height:300px'></div><p>below</p>"
    ));
    v.send_input(InputEvent::Wheel { delta_y: 250.0 });
    ctrl(&mut v, 'a');
    assert_eq!(v.selected_text(), "below");
    assert!(count(&mut v, bluish) > 50);
}

#[test]
fn selection_pseudo_element_sets_the_colours() {
    let html = format!(
        "{BASE}<style>p::selection{{background-color:#ff0000;color:#00ff00}}</style>\
         <p>hello world</p>"
    );
    let mut v = view(&html);
    v.select_all();
    let red = count(&mut v, |r, g, b| r > 240 && g < 20 && b < 20);
    assert!(red > 300, "red: {red}");
    let green = count(&mut v, |r, g, b| g > 240 && r < 20 && b < 20);
    assert!(green > 20, "green text: {green}");
    // The default highlight is gone.
    assert_eq!(count(&mut v, bluish), 0);
}

#[test]
fn selection_colours_inherit_from_ancestors_and_can_be_partial() {
    let html = format!(
        "{BASE}<style>div::selection{{background-color:#ff0000}}\
         b::selection{{background-color:#0000ff}}</style><div>aaa <b>bbb</b></div>"
    );
    let mut v = view(&html);
    v.select_all();
    let red = count(&mut v, |r, g, b| r > 240 && g < 20 && b < 20);
    let blue = count(&mut v, |r, g, b| b > 240 && r < 20 && g < 20);
    assert!(red > 100 && blue > 100, "red {red}, blue {blue}");
}

#[test]
fn invalid_selection_declarations_are_ignored() {
    // Only `color` and `background-color` apply; other declarations have no effect.
    let html = format!(
        "{BASE}<style>p::selection{{background-color:#ff0000;font-size:50px;\
         background-color:nonsense}}</style><p>hello</p>"
    );
    let mut v = view(&html);
    v.select_all();
    assert!(count(&mut v, |r, g, b| r > 240 && g < 20 && b < 20) > 100);
}

#[test]
fn navigation_clears_the_selection() {
    let mut v = view(&format!("{BASE}<p>hello</p>"));
    v.select_all();
    assert!(v.has_selection());
    v.load_html(
        &format!("{BASE}<p>hello</p>"),
        Url::parse("https://example.test/other").unwrap(),
    );
    assert!(!v.has_selection());
    assert_eq!(v.selected_text(), "");
    assert_eq!(count(&mut v, bluish), 0);
}

#[test]
fn a_changed_document_keeps_the_selection_safe() {
    let mut v = view(&format!("{BASE}<p id=p>hello</p><p>tail</p>"));
    v.select_all();
    assert_eq!(v.selected_text(), "hello\ntail");
    v.send_input(InputEvent::PointerLeave);
    v.send_input(InputEvent::PointerMove {
        x: f32::NAN,
        y: 3.0,
    });
    assert_eq!(v.selected_text(), "hello\ntail");
}

#[test]
fn hidden_and_empty_documents_select_nothing() {
    let mut v = view("<!DOCTYPE html><div style='display:none'>secret</div>");
    v.select_all();
    assert!(!v.has_selection());
    assert_eq!(v.selected_text(), "");
    let engine = Engine::new(EngineConfig::default());
    let mut empty = engine.create_view(
        ViewConfig {
            width: 10,
            height: 10,
            scale_factor: 1.0,
        },
        Box::new(AllowAll),
    );
    empty.select_all();
    assert_eq!(empty.selected_text(), "");
}

fn caret(v: &mut View, key: Key, shift: bool, ctrl: bool) {
    v.send_input(InputEvent::Key {
        key,
        modifiers: Modifiers {
            shift,
            ctrl,
            ..Default::default()
        },
        pressed: true,
    });
}

#[test]
fn caret_browsing_is_opt_in_and_the_caret_is_not_a_selection() {
    let mut v = view(&format!("{BASE}<p>ABC</p>"));
    let plain = v.render().rgba;
    assert!(!v.caret_browsing());
    caret(&mut v, Key::ArrowRight, true, false);
    assert!(!v.has_selection());
    v.set_caret_browsing(true);
    let at_start = v.render().rgba;
    assert!(plain != at_start);
    assert!(!v.has_selection());
    assert_eq!(v.selected_text(), "");
    caret(&mut v, Key::ArrowRight, false, false);
    assert!(at_start != v.render().rgba);
    v.set_caret_browsing(false);
    assert!(plain == v.render().rgba);
    v.set_caret_browsing(true);
    caret(&mut v, Key::ArrowRight, true, false);
    assert_eq!(v.selected_text(), "B");
    v.set_caret_browsing(false);
    assert_eq!(v.selected_text(), "B");
    v.set_caret_browsing(true);
    v.load_html(
        "<p>other</p>",
        Url::parse("https://example.test/other").unwrap(),
    );
    assert!(!v.caret_browsing());
    assert_eq!(v.selected_text(), "");
}

#[test]
fn caret_browsing_graphemes_inline_boundaries_and_copy() {
    let mut v = view(&format!(
        "{BASE}<p>e\u{301}<b>f</b><span style='user-select:none'>skip</span>g</p>"
    ));
    v.set_caret_browsing(true);
    for want in ["e\u{301}", "e\u{301}f", "e\u{301}fg"] {
        caret(&mut v, Key::ArrowRight, true, false);
        assert_eq!(v.selected_text(), want);
    }
    ctrl(&mut v, 'c');
    assert!(
        v.drain_events()
            .iter()
            .any(|e| matches!(e,ViewEvent::CopyRequested{text} if text=="e\u{301}fg"))
    );
    caret(&mut v, Key::ArrowLeft, false, false);
    assert_eq!(v.selected_text(), "");
    caret(&mut v, Key::ArrowRight, true, false);
    assert_eq!(v.selected_text(), "e\u{301}");
}

#[test]
fn caret_browsing_vertical_motion_keeps_a_column_and_handles_line_edges() {
    let mut v = view(&format!("{BASE}<pre>12345\n6\n78901</pre>"));
    v.set_caret_browsing(true);
    for _ in 0..3 {
        caret(&mut v, Key::ArrowRight, false, false);
    }
    caret(&mut v, Key::ArrowDown, false, false);
    caret(&mut v, Key::ArrowDown, false, false);
    caret(&mut v, Key::End, true, false);
    assert_eq!(v.selected_text(), "01");
    caret(&mut v, Key::Home, false, false);
    caret(&mut v, Key::End, true, false);
    assert_eq!(v.selected_text(), "78901");
    caret(&mut v, Key::Home, false, true);
    caret(&mut v, Key::End, true, true);
    assert_eq!(v.selected_text(), "12345\n6\n78901");
}

#[test]
fn caret_browsing_reveals_nested_scrollport_and_document() {
    let mut v = view(&format!(
        "{BASE}<p>here</p><div style='height:410px'></div><div id='port' style='height:40px;overflow:auto'><div style='height:200px'></div><p>end</p></div>"
    ));
    let port = v.mutate(|e| e.element_by_id("port")).flatten().unwrap();
    v.set_caret_browsing(true);
    caret(&mut v, Key::End, false, true);
    assert!(v.scroll_y() > 200.);
    assert!(v.scroll_offset_of(port).unwrap().1 > 100.);
    caret(&mut v, Key::Home, true, false);
    assert_eq!(v.selected_text(), "end");
    caret(&mut v, Key::Home, false, true);
    assert_eq!(v.scroll_y(), 0.);
}

#[test]
fn caret_browsing_respects_form_keyboard_and_pointer_placement() {
    let mut v = view(&format!(
        "{BASE}<p>before</p><p>second</p><input id=x value=test>"
    ));
    v.set_caret_browsing(true);
    click(&mut v, 1., 28.);
    caret(&mut v, Key::End, true, false);
    assert_eq!(v.selected_text(), "second");
    caret(&mut v, Key::Tab, false, false);
    caret(&mut v, Key::Home, false, false);
    caret(&mut v, Key::ArrowRight, true, false);
    v.send_input(InputEvent::Text { text: "b".into() });
    let x = v.mutate(|e| e.element_by_id("x")).flatten().unwrap();
    assert_eq!(v.form_value(x).as_deref(), Some("best"));
}

#[test]
fn caret_document_edges_include_nearby_margins_and_skip_inert_content() {
    let mut v = view(
        "<!doctype html><style>body{margin:40px}</style><div inert>skip</div><div>first</div><div style='height:650px'></div><div>last</div>",
    );
    v.set_caret_browsing(true);
    caret(&mut v, Key::End, false, true);
    assert!((v.scroll_y() + 200. - v.document_height()).abs() < 1.);
    caret(&mut v, Key::Home, false, true);
    assert_eq!(v.scroll_y(), 0.);
    caret(&mut v, Key::End, true, false);
    assert_eq!(v.selected_text(), "first");
    caret(&mut v, Key::End, true, true);
    assert_eq!(v.selected_text(), "first\nlast");
}

#[test]
fn caret_movement_survives_reflow_and_removed_text() {
    let mut v = view(&format!(
        "{BASE}<p id=a>one two three four five</p><p>last</p>"
    ));
    v.set_caret_browsing(true);
    caret(&mut v, Key::ArrowRight, true, true);
    assert_eq!(v.selected_text(), "one");
    v.set_zoom(2.);
    caret(&mut v, Key::Home, false, true);
    caret(&mut v, Key::End, true, false);
    assert!(!v.selected_text().contains("five"));
    v.mutate(|e| {
        let p = e.element_by_id("a").unwrap();
        e.detach(p);
    });
    caret(&mut v, Key::End, true, false);
    assert_eq!(v.selected_text(), "last");
}

fn extend_click(v: &mut View, x: f32, y: f32) {
    v.send_input(InputEvent::PointerDown {
        x,
        y,
        button: PointerButton::Primary,
        modifiers: Modifiers {
            shift: true,
            ..Default::default()
        },
    });
    release(v, x, y);
}

#[test]
fn shift_click_keeps_the_anchor_and_can_reverse_across_blocks() {
    let mut v = view(&format!("{BASE}<p>first</p><p>second</p><p>third</p>"));
    click(&mut v, 1., 30.);
    extend_click(&mut v, 1., 50.);
    assert_eq!(v.selected_text(), "second");
    extend_click(&mut v, 1., 10.);
    assert_eq!(v.selected_text(), "first");
    extend_click(&mut v, 1., 30.);
    assert!(!v.has_selection());
    // Shift with no previous selection still places a new anchor.
    v.clear_selection();
    extend_click(&mut v, 1., 50.);
    assert!(!v.has_selection());
}

#[test]
fn word_drag_can_cross_its_origin_in_both_directions() {
    let mut v = view(&format!("{BASE}<p style='width:1px'>alpha beta gamma</p>"));
    click(&mut v, 2., 30.);
    press(&mut v, 2., 30.);
    assert_eq!(v.selected_text(), "beta");
    for (y, want) in [
        (50., "beta gamma"),
        (10., "alpha beta"),
        (30., "beta"),
        (50., "beta gamma"),
    ] {
        mv(&mut v, 2., y);
        assert_eq!(v.selected_text(), want);
    }
    release(&mut v, 2., 50.);
    mv(&mut v, 2., 10.);
    assert_eq!(v.selected_text(), "beta gamma");
}

#[test]
fn triple_press_drags_whole_blocks() {
    let mut v = view(&format!(
        "{BASE}<p>first block</p><p>second block</p><p>last block</p>"
    ));
    click(&mut v, 2., 30.);
    click(&mut v, 2., 30.);
    press(&mut v, 2., 30.);
    mv(&mut v, 2., 10.);
    assert_eq!(v.selected_text(), "first block\nsecond block");
    mv(&mut v, 2., 50.);
    assert_eq!(v.selected_text(), "second block\nlast block");
    release(&mut v, 2., 50.);
}

#[test]
fn dragging_at_the_page_edge_scrolls_once_per_frame_and_stops() {
    use std::time::{Duration, Instant};
    let mut v = view(&format!("{BASE}{}", "<p>more</p>".repeat(40)));
    let now = Instant::now();
    press(&mut v, 1., 10.);
    mv(&mut v, 4., 199.);
    let before = v.selected_text();
    let due = v.pump(now).next_wakeup.unwrap();
    assert!(due > now);
    assert_eq!(v.scroll_y(), 0.);
    mv(&mut v, 6., 198.);
    assert_eq!(v.pump(now).next_wakeup, Some(due));
    v.pump(due);
    assert!((1.0..=16.).contains(&v.scroll_y()));
    let late = due + Duration::from_secs(60);
    v.pump(late);
    assert!(v.scroll_y() <= 32.);
    assert!(v.selected_text().len() > before.len());
    let pos = v.scroll_y();
    mv(&mut v, 5., 90.);
    v.pump(late + Duration::from_secs(1));
    assert_eq!(v.scroll_y(), pos);
    mv(&mut v, 5., 1.);
    let wake = v.pump(late + Duration::from_secs(2)).next_wakeup.unwrap();
    v.pump(wake);
    assert!(v.scroll_y() < pos);
    release(&mut v, 5., 1.);
    let stopped = v.scroll_y();
    v.pump(wake + Duration::from_secs(1));
    assert_eq!(v.scroll_y(), stopped);
}

#[test]
fn selection_scroll_stops_on_leave_hide_clear_or_navigation() {
    use std::time::{Duration, Instant};
    let html = format!("{BASE}{}", "<p>more</p>".repeat(40));
    for action in 0..4 {
        let mut v = view(&html);
        let now = Instant::now();
        press(&mut v, 1., 10.);
        mv(&mut v, 4., 199.);
        v.pump(now);
        match action {
            0 => v.send_input(InputEvent::PointerLeave),
            1 => v.set_visible(false),
            2 => v.clear_selection(),
            _ => {
                v.load_html(&html, Url::parse("https://example.test/next").unwrap());
            }
        }
        v.pump(now + Duration::from_secs(1));
        assert_eq!(v.scroll_y(), 0.);
        v.set_visible(true);
        v.pump(now + Duration::from_secs(2));
        assert_eq!(v.scroll_y(), 0.);
    }
}

#[test]
fn growing_a_nonempty_drag_repaints_each_extent() {
    let mut v = view(&format!("{BASE}<p>first second third</p>"));
    press(&mut v, 1., 10.);
    mv(&mut v, 20., 10.);
    let small = count(&mut v, bluish);
    assert!(small > 0);
    mv(&mut v, 110., 10.);
    let large = count(&mut v, bluish);
    assert!(large > small);
    mv(&mut v, 20., 10.);
    assert_eq!(count(&mut v, bluish), small);
}

#[test]
fn user_select_all_selects_the_highest_unit_and_excludes_none_and_inert() {
    let html = format!(
        "{BASE}<p>before</p><div style='user-select:all'><p>alpha <b>beta</b></p><p style='user-select:auto'>gamma</p><div inert>skip</div><div style='user-select:none'>skip</div></div><p>after</p>"
    );
    let mut v = view(&html);
    click(&mut v, 3., 50.);
    assert_eq!(v.selected_text(), "alpha beta\ngamma");
    click(&mut v, 3., 50.);
    assert_eq!(v.selected_text(), "alpha beta\ngamma");
    click(&mut v, 3., 70.);
    assert_eq!(v.selected_text(), "");
    click(&mut v, 3., 90.);
    assert_eq!(v.selected_text(), "");
    press(&mut v, 1., 110.);
    mv(&mut v, 2., 50.);
    assert_eq!(v.selected_text(), "alpha beta\ngamma");
    release(&mut v, 2., 50.);
}

#[test]
fn user_select_all_expands_a_drag_in_either_direction() {
    let html =
        format!("{BASE}<p>before</p><p style='-webkit-user-select:all'>whole line</p><p>after</p>");
    let mut v = view(&html);
    press(&mut v, 20., 30.);
    mv(&mut v, 1., 10.);
    assert_eq!(v.selected_text(), "before\nwhole line");
    mv(&mut v, 190., 50.);
    assert_eq!(v.selected_text(), "whole line\nafter");
    release(&mut v, 190., 50.);
    click(&mut v, 1., 50.);
    extend_click(&mut v, 20., 30.);
    assert_eq!(v.selected_text(), "whole line");
}

#[test]
fn user_select_all_keyboard_can_extend_and_shrink_by_unit() {
    let mut v = view(&format!(
        "{BASE}<p style='user-select:all'>first <span>group</span></p><p>last</p>"
    ));
    v.set_caret_browsing(true);
    caret(&mut v, Key::ArrowRight, true, false);
    assert_eq!(v.selected_text(), "first group");
    caret(&mut v, Key::ArrowLeft, true, false);
    assert!(!v.has_selection());
    caret(&mut v, Key::End, false, false);
    caret(&mut v, Key::ArrowLeft, true, false);
    assert_eq!(v.selected_text(), "first group");
    caret(&mut v, Key::ArrowRight, true, false);
    assert!(!v.has_selection());
}

#[test]
fn selection_inherits_and_can_cancel_text_shadows() {
    for (override_rule, visible) in [("", true), ("p::selection{text-shadow:none}", false)] {
        let html = format!(
            "{BASE}<style>div::selection{{text-shadow:2px 6px 0 red;background:white}}{override_rule}</style><div><p>hello</p></div>"
        );
        let mut v = view(&html);
        let red = |r, g, b| r > 200 && g < 70 && b < 70;
        assert_eq!(count(&mut v, red), 0);
        v.select_all();
        assert_eq!(count(&mut v, red) > 8, visible);
    }
}

#[test]
fn a_press_beside_the_text_starts_at_the_nearest_place_of_the_block() {
    let html = format!(
        "{BASE}<div style='padding:20px'><p style='width:120px'>one two<br>three</p>\
         <p><a href=x style='display:block'>link</a></p><p><img style='width:9px;height:9px'></p>\
         <p style='user-select:none'>none</p></div>"
    );
    let mut v = view(&html);
    let mut from = |x: f32, y: f32, to: (f32, f32)| {
        v.clear_selection();
        std::thread::sleep(std::time::Duration::from_millis(1));
        drag(&mut v, (x, y), to);
        v.selected_text()
    };
    // Right of the first line, in the paragraph and in the box around it.
    assert_eq!(from(110., 30., (199., 50.)), "three");
    assert_eq!(from(170., 30., (199., 50.)), "three");
    // Left of the second line, and above the first one.
    assert_eq!(from(5., 50., (199., 50.)), "three");
    assert_eq!(from(21., 5., (199., 30.)), "one two");
    // Beside a link, on an image and beside text that cannot be selected: nothing.
    assert_eq!(from(150., 70., (21., 30.)), "");
    assert_eq!(from(24., 92., (21., 30.)), "");
    assert_eq!(from(150., 110., (21., 30.)), "");
}

#[test]
fn a_double_click_after_the_end_of_a_line_selects_no_word() {
    let mut v = view(&format!("{BASE}<p>hello world</p>"));
    for _ in 0..2 {
        click(&mut v, 190., 10.);
    }
    assert_eq!(v.selected_text(), "");
    click(&mut v, 190., 10.);
    assert_eq!(v.selected_text(), "hello world");
}
