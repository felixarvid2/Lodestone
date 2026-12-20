//! `overscroll-behavior` end to end: a scroll container at its end keeps a wheel or key
//! scroll with `contain` or `none` instead of chaining to its ancestors and the page; `auto`
//! chains as before (CSS Overscroll 1 §3).

use lodestone::{
    AllowAll, Engine, EngineConfig, InputEvent, Key, Modifiers, NodeHandle, Url, View, ViewConfig,
};

fn cfg(h: u32) -> ViewConfig {
    ViewConfig {
        width: 200,
        height: h,
        scale_factor: 1.0,
    }
}

fn view(html: &str) -> View {
    let engine = Engine::new(EngineConfig::default());
    let mut v = engine.create_view(cfg(200), Box::new(AllowAll));
    v.load_html(html, Url::parse("https://example.test/").unwrap());
    v.drain_events();
    v
}

fn handle(v: &mut View, id: &str) -> NodeHandle {
    v.mutate(|e| e.element_by_id(id)).flatten().expect(id)
}

fn offset(v: &mut View, id: &str) -> Option<(f32, f32)> {
    let h = handle(v, id);
    v.scroll_offset_of(h)
}

fn wheel(v: &mut View, x: f32, y: f32, dx: f32, dy: f32) {
    v.send_input(InputEvent::WheelAt {
        x,
        y,
        delta_x: dx,
        delta_y: dy,
    });
}

fn press(v: &mut View, k: Key) {
    for pressed in [true, false] {
        v.send_input(InputEvent::Key {
            key: k,
            modifiers: Modifiers::default(),
            pressed,
        });
    }
}

/// A 100x100 scroll container (`#box`, content 300x300, so it scrolls 200 on each axis)
/// at the top left of a 900 px tall page.
fn page(decl: &str) -> String {
    format!(
        "<!DOCTYPE html><style>body{{margin:0}}\
         #box{{width:100px;height:100px;overflow:auto;{decl}}}\
         #a{{width:300px;height:300px;background:#f00}}\
         #tail{{height:900px}}</style>\
         <div id=box><div id=a></div></div><div id=tail></div>"
    )
}

#[test]
fn auto_chains_past_the_end_to_the_page() {
    let mut v = view(&page("overscroll-behavior: auto"));
    wheel(&mut v, 10.0, 10.0, 0.0, 1000.0);
    assert_eq!(offset(&mut v, "box"), Some((0.0, 200.0)));
    assert_eq!(v.scroll_y(), 0.0, "the box took the whole delta");
    wheel(&mut v, 10.0, 10.0, 0.0, 40.0);
    assert_eq!(offset(&mut v, "box"), Some((0.0, 200.0)));
    assert_eq!(v.scroll_y(), 40.0);
    // At the start too.
    wheel(&mut v, 10.0, 10.0, 0.0, -1000.0);
    assert_eq!(offset(&mut v, "box"), Some((0.0, 0.0)));
    wheel(&mut v, 10.0, 10.0, 0.0, -30.0);
    assert_eq!(v.scroll_y(), 10.0);
}

#[test]
fn contain_and_none_keep_the_delta_at_the_end() {
    for value in ["contain", "none"] {
        let mut v = view(&page(&format!("overscroll-behavior: {value}")));
        // The box scrolls normally until its end.
        wheel(&mut v, 10.0, 10.0, 0.0, 1000.0);
        assert_eq!(offset(&mut v, "box"), Some((0.0, 200.0)), "{value}");
        assert_eq!(v.scroll_y(), 0.0, "{value}");
        // Then the delta is kept and the page does not scroll.
        wheel(&mut v, 10.0, 10.0, 0.0, 40.0);
        assert_eq!(offset(&mut v, "box"), Some((0.0, 200.0)), "{value}");
        assert_eq!(v.scroll_y(), 0.0, "{value}");
        // At the start, upward deltas do not chain either.
        wheel(&mut v, 10.0, 10.0, 0.0, -1000.0);
        assert_eq!(offset(&mut v, "box"), Some((0.0, 0.0)), "{value}");
        wheel(&mut v, 10.0, 10.0, 0.0, -40.0);
        assert_eq!(offset(&mut v, "box"), Some((0.0, 0.0)), "{value}");
        assert_eq!(v.scroll_y(), 0.0, "{value}");
        // Outside the box the page still scrolls.
        wheel(&mut v, 150.0, 10.0, 0.0, 25.0);
        assert_eq!(v.scroll_y(), 25.0, "{value}");
    }
}

#[test]
fn axes_are_independent() {
    // The block axis (vertical) blocks chaining; the inline axis still chains to the page's
    // vertical scroll only through vertical deltas, so test a horizontal ancestor container.
    let html = "<!DOCTYPE html><style>body{margin:0}\
        #outer{width:150px;height:100px;overflow:auto}\
        #box{width:100px;height:100px;overflow:auto;overscroll-behavior-x: none}\
        #w{width:400px;height:100px}\
        #tail{height:900px}</style>\
        <div id=outer><div id=box><div id=w></div></div>        <div id=wide style=\"width:400px;height:1px\"></div></div><div id=tail></div>";
    let mut v = view(html);
    wheel(&mut v, 10.0, 10.0, 1000.0, 0.0);
    assert_eq!(offset(&mut v, "box"), Some((300.0, 0.0)));
    assert_eq!(offset(&mut v, "outer"), Some((0.0, 0.0)));
    wheel(&mut v, 10.0, 10.0, 40.0, 0.0);
    assert_eq!(offset(&mut v, "box"), Some((300.0, 0.0)));
    assert_eq!(offset(&mut v, "outer"), Some((0.0, 0.0)));

    // Without overscroll-behavior-x the outer container takes the rest.
    let html = html.replace(";overscroll-behavior-x: none", "");
    let mut v = view(&html);
    wheel(&mut v, 10.0, 10.0, 1000.0, 0.0);
    assert_eq!(offset(&mut v, "box"), Some((300.0, 0.0)));
    wheel(&mut v, 10.0, 10.0, 40.0, 0.0);
    assert_eq!(offset(&mut v, "outer"), Some((40.0, 0.0)));

    // `overscroll-behavior-x: none` leaves the vertical axis chaining to the page.
    let mut v = view(&page("overscroll-behavior-x: none"));
    wheel(&mut v, 10.0, 10.0, 0.0, 1000.0);
    wheel(&mut v, 10.0, 10.0, 0.0, 25.0);
    assert_eq!(v.scroll_y(), 25.0);
    // `overscroll-behavior-y: none` blocks the vertical axis to the page.
    let mut v = view(&page("overscroll-behavior-y: none"));
    wheel(&mut v, 10.0, 10.0, 0.0, 1000.0);
    wheel(&mut v, 10.0, 10.0, 0.0, 25.0);
    assert_eq!(v.scroll_y(), 0.0);
}

#[test]
fn chains_to_the_nearest_ancestor_only_with_auto() {
    // The inner box chains to the outer container while the outer is not at its end, and the
    // outer's `contain` keeps the delta at the outer's end.
    let html = "<!DOCTYPE html><style>body{margin:0}\
        #outer{width:120px;height:120px;overflow:auto;overscroll-behavior:contain}\
        #box{width:100px;height:100px;overflow:auto}\
        #inner{height:300px}\
        #tail{height:900px}</style>\
        <div id=outer><div id=box><div id=inner></div></div><div style=height:300px></div></div>\
        <div id=tail></div>";
    let mut v = view(html);
    // Inner takes the delta to its end (content 300 - port 100 = 200).
    wheel(&mut v, 10.0, 10.0, 0.0, 1000.0);
    assert_eq!(offset(&mut v, "box"), Some((0.0, 200.0)));
    assert_eq!(offset(&mut v, "outer"), Some((0.0, 0.0)));
    // At its end the inner box chains to the outer (content 100 + 300 - 120 = 280).
    wheel(&mut v, 10.0, 10.0, 0.0, 1000.0);
    assert_eq!(offset(&mut v, "outer"), Some((0.0, 280.0)));
    assert_eq!(v.scroll_y(), 0.0);
    // Both are at their ends: the outer's `contain` stops the page.
    wheel(&mut v, 10.0, 10.0, 0.0, 25.0);
    assert_eq!(v.scroll_y(), 0.0);
    // With `auto` on the outer the page takes it.
    let html = html.replace(";overscroll-behavior:contain", "");
    let mut v = view(&html);
    wheel(&mut v, 10.0, 10.0, 0.0, 1000.0);
    wheel(&mut v, 10.0, 10.0, 0.0, 1000.0);
    wheel(&mut v, 10.0, 10.0, 0.0, 25.0);
    assert_eq!(v.scroll_y(), 25.0);
}

#[test]
fn a_box_without_overflow_still_contains_scroll_chaining() {
    let html = "<!DOCTYPE html><style>body{margin:0}\
        #box{width:100px;height:100px;overflow:auto;overscroll-behavior:contain}\
        #tail{height:900px}</style>\
        <div id=box><p>short</p></div><div id=tail></div>";
    let mut v = view(html);
    wheel(&mut v, 10.0, 10.0, 0.0, 40.0);
    assert_eq!(offset(&mut v, "box"), Some((0.0, 0.0)));
    assert_eq!(v.scroll_y(), 0.0);
    let html = html.replace(";overscroll-behavior:contain", "");
    let mut v = view(&html);
    wheel(&mut v, 10.0, 10.0, 0.0, 40.0);
    assert_eq!(v.scroll_y(), 40.0);
}

#[test]
fn scroll_keys_respect_overscroll_behavior() {
    for value in ["auto", "contain", "none"] {
        let html = format!(
            "<!DOCTYPE html><style>body{{margin:0}}\
             #box{{width:100px;height:100px;overflow:auto;overscroll-behavior:{value}}}\
             #l{{display:block;height:20px}}#s{{height:400px}}\
             #tail{{height:900px}}</style>\
             <div id=box><a id=l href=\"#x\">link</a><div id=s></div></div>\
             <div id=tail></div>"
        );
        let mut v = view(&html);
        press(&mut v, Key::Tab);
        assert_eq!(v.focused_id().as_deref(), Some("l"), "{value}");
        // The container scrolls to its end (content 420, port 100).
        for _ in 0..10 {
            press(&mut v, Key::End);
        }
        assert_eq!(offset(&mut v, "box"), Some((0.0, 320.0)), "{value}");
        assert_eq!(v.scroll_y(), 0.0, "{value}");
        press(&mut v, Key::ArrowDown);
        assert_eq!(
            v.scroll_y(),
            if value == "auto" { 40.0 } else { 0.0 },
            "{value}"
        );
    }
}
