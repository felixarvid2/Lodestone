//! `scroll-margin` and `scroll-padding` when fragment navigation and Tab focus scroll a
//! target into view (CSS Scroll Snap 1 §3).

use lodestone::{
    AllowAll, Engine, EngineConfig, InputEvent, Key, Modifiers, NodeHandle, Url, View, ViewConfig,
};

fn view_at(html: &str, url: &str) -> View {
    let engine = Engine::new(EngineConfig::default());
    let mut v = engine.create_view(
        ViewConfig {
            width: 200,
            height: 200,
            scale_factor: 1.0,
        },
        Box::new(AllowAll),
    );
    v.load_html(html, Url::parse(url).unwrap());
    v.drain_events();
    v
}

fn view(html: &str) -> View {
    view_at(html, "https://example.test/")
}

fn handle(v: &mut View, id: &str) -> NodeHandle {
    v.mutate(|e| e.element_by_id(id)).flatten().expect(id)
}

fn offset(v: &mut View, id: &str) -> Option<(f32, f32)> {
    let h = handle(v, id);
    v.scroll_offset_of(h)
}

fn key_with(v: &mut View, key: Key, modifiers: Modifiers) {
    for pressed in [true, false] {
        v.send_input(InputEvent::Key {
            key,
            modifiers,
            pressed,
        });
    }
}

fn key(v: &mut View, k: Key) {
    key_with(v, k, Modifiers::default());
}

fn shift() -> Modifiers {
    Modifiers {
        shift: true,
        ..Modifiers::default()
    }
}

/// Three 400 px blocks with `#t` in the middle (top 400) and `extra` added to the `<style>`.
fn blocks(extra: &str) -> String {
    format!(
        "<!DOCTYPE html><style>body{{margin:0}}.s{{height:400px}}{extra}</style>\
         <div class=s></div><div class=s id=t></div><div class=s></div>"
    )
}

// ---- fragment navigation ----

#[test]
fn a_fragment_target_is_aligned_by_its_scroll_margin() {
    // `#t` at 400; its margin box starts at 370.
    let v = view_at(
        &blocks("#t{scroll-margin-top:30px}"),
        "https://example.test/#t",
    );
    assert_eq!(v.scroll_y(), 370.0);
    let v = view_at(&blocks(""), "https://example.test/#t");
    assert_eq!(v.scroll_y(), 400.0, "no margin, no change");
    // A logical margin name works too.
    let v = view_at(
        &blocks("#t{scroll-margin-block-start:30px}"),
        "https://example.test/#t",
    );
    assert_eq!(v.scroll_y(), 370.0);
}

#[test]
fn a_negative_scroll_margin_moves_the_target_up() {
    let v = view_at(
        &blocks("#t{scroll-margin-top:-25px}"),
        "https://example.test/#t",
    );
    assert_eq!(v.scroll_y(), 425.0);
}

#[test]
fn the_root_elements_scroll_padding_moves_the_target() {
    // The viewport's optimal viewing region starts 50 px below the top.
    let v = view_at(
        &blocks("html{scroll-padding-top:50px}"),
        "https://example.test/#t",
    );
    assert_eq!(v.scroll_y(), 350.0);
    // Both apply: the margin box is aligned to the padded edge.
    let v = view_at(
        &blocks("html{scroll-padding-top:50px}#t{scroll-margin-top:30px}"),
        "https://example.test/#t",
    );
    assert_eq!(v.scroll_y(), 320.0);
    // Padding cannot scroll past the top of the document.
    let v = view_at(
        &blocks("html{scroll-padding-top:700px}"),
        "https://example.test/#t",
    );
    assert_eq!(v.scroll_y(), 0.0, "clamped");
}

#[test]
fn scroll_padding_of_a_container_moves_the_padding_box_edge() {
    let html = "<!DOCTYPE html><style>body{margin:0}\
        #box{width:100px;height:100px;overflow:auto;scroll-padding-top:10px}\
        #s1{height:150px}#t{height:20px}#s2{height:200px}#tail{height:500px}</style>\
        <div id=box><div id=s1></div><div id=t></div><div id=s2></div></div>\
        <div id=tail></div>";
    // The target at content 150 aligns to the container's padded top edge (10).
    let mut v = view_at(html, "https://example.test/#t");
    assert_eq!(offset(&mut v, "box"), Some((0.0, 140.0)));
    // The page then aligns the target's margin box (at 10) to its top.
    assert_eq!(v.scroll_y(), 10.0);
    // A percentage is of the scrollport height (100 px).
    let html = html.replace("scroll-padding-top:10px", "scroll-padding-top:50%");
    let mut v = view_at(&html, "https://example.test/#t");
    assert_eq!(offset(&mut v, "box"), Some((0.0, 100.0)));
    assert_eq!(v.scroll_y(), 50.0);
}

// ---- focus ----

fn links(extra: &str) -> String {
    let mut s = String::from(
        "<!DOCTYPE html><style>body{margin:0}a{display:block;height:40px;margin-bottom:60px}",
    );
    s.push_str(extra);
    s.push_str("</style>");
    for i in 0..10 {
        s.push_str(&format!("<a id=l{i} href='/{i}'>{i}</a>"));
    }
    s
}

fn focused(v: &View) -> String {
    v.focused_id().unwrap_or_default()
}

#[test]
fn focus_scrolls_the_scroll_margin_box_into_view() {
    // l2 at 200..240 with a 30 px bottom margin: its margin box ends at 270.
    let mut v = view(&links("#l2{scroll-margin-bottom:30px}"));
    for _ in 0..3 {
        key(&mut v, Key::Tab);
    }
    assert_eq!(focused(&v), "l2");
    assert_eq!(v.scroll_y(), 70.0);
    // Going up, its 20 px top margin is aligned: after l5 (scroll 340) and back down to l3
    // (top-aligned at 300), l2's margin box (180..240) puts the page at 180.
    let mut v = view(&links("#l2{scroll-margin-top:20px}"));
    for _ in 0..6 {
        key(&mut v, Key::Tab);
    }
    assert_eq!(focused(&v), "l5");
    for _ in 0..3 {
        key_with(&mut v, Key::Tab, shift());
    }
    assert_eq!(focused(&v), "l2");
    assert_eq!(v.scroll_y(), 180.0);
}

#[test]
fn the_viewports_scroll_padding_sets_the_visible_region() {
    // With 50 px of top padding, scrolling up to l1 (100..140) aligns its top to the padded
    // edge, which is the page offset 50.
    let mut v = view(&links("html{scroll-padding-top:50px}"));
    for _ in 0..3 {
        key(&mut v, Key::Tab);
    }
    assert_eq!(focused(&v), "l2");
    key(&mut v, Key::End);
    key_with(&mut v, Key::Tab, shift());
    assert_eq!(focused(&v), "l1");
    assert_eq!(v.scroll_y(), 50.0);
}

#[test]
fn focus_honours_the_scroll_padding_of_the_container() {
    let mut v = view(
        "<!DOCTYPE html><style>body{margin:0}\
         #box{width:100px;height:100px;overflow:auto;scroll-padding-bottom:10px}\
         #s1{height:300px}#l{display:block;height:20px}#s2{height:200px}</style>\
         <div id=box><div id=s1></div><a id=l href=\"#x\">link</a><div id=s2></div></div>\
         <div style=\"height:900px\"></div>",
    );
    key(&mut v, Key::Tab);
    assert_eq!(focused(&v), "l");
    // Link at 300..320: bottom-aligned to the padded bottom edge (90).
    assert_eq!(offset(&mut v, "box"), Some((0.0, 230.0)));
    assert_eq!(v.scroll_y(), 0.0);
}

#[test]
fn scroll_margin_does_not_change_key_scrolling() {
    let mut v = view(
        "<!DOCTYPE html><style>body{margin:0}\
         div{height:1000px;scroll-margin-top:500px}</style><div></div>",
    );
    key(&mut v, Key::ArrowDown);
    assert_eq!(v.scroll_y(), 40.0);
}
