//! `<iframe>` end to end (part 3b): `:hover`, `:active`, `:focus`, `:focus-visible` and
//! `:focus-within` inside a frame's document, and the view's focus reporting.

use lodestone::{
    AllowAll, Engine, EngineConfig, Frame, InputEvent, Modifiers, PointerButton, Url, View,
    ViewConfig,
};

const WHITE: [u8; 4] = [255, 255, 255, 255];
const BLUE: [u8; 4] = [0, 0, 255, 255];
const RED: [u8; 4] = [255, 0, 0, 255];
const GREEN: [u8; 4] = [0, 128, 0, 255];

fn config(w: u32, h: u32) -> ViewConfig {
    ViewConfig {
        width: w,
        height: h,
        scale_factor: 1.0,
    }
}

/// A view showing `html` at `https://a.test/`.
fn page(html: &str, w: u32, h: u32) -> View {
    let engine = Engine::new(EngineConfig::default());
    let mut v = engine.create_view(config(w, h), Box::new(AllowAll));
    v.load_html(html, Url::parse("https://a.test/").unwrap());
    v
}

fn px(f: &Frame, x: u32, y: u32) -> [u8; 4] {
    let i = ((y * f.width + x) * 4) as usize;
    [f.rgba[i], f.rgba[i + 1], f.rgba[i + 2], f.rgba[i + 3]]
}

fn is(f: &Frame, x: u32, y: u32, want: [u8; 4]) -> bool {
    px(f, x, y)
        .iter()
        .zip(want)
        .all(|(a, b)| (i32::from(*a) - i32::from(b)).abs() <= 2)
}

#[track_caller]
fn assert_px(f: &Frame, x: u32, y: u32, want: [u8; 4]) {
    assert!(
        is(f, x, y, want),
        "pixel ({x}, {y}) is {:?}, want {want:?}",
        px(f, x, y)
    );
}

fn move_to(v: &mut View, x: f32, y: f32) {
    v.send_input(InputEvent::PointerMove { x, y });
}

fn down(v: &mut View, x: f32, y: f32) {
    v.send_input(InputEvent::PointerDown {
        x,
        y,
        button: PointerButton::Primary,
        modifiers: Modifiers::default(),
    });
}

fn up(v: &mut View, x: f32, y: f32) {
    v.send_input(InputEvent::PointerUp {
        x,
        y,
        button: PointerButton::Primary,
        modifiers: Modifiers::default(),
    });
}

/// A page whose only content is a 100 x 100 borderless iframe showing `doc` as `srcdoc`.
fn framed(doc: &str) -> String {
    let doc = doc.replace('&', "&amp;").replace('"', "&quot;");
    format!(
        "<!DOCTYPE html><style>body{{margin:0}}</style>\
         <iframe style='border:0;width:100px;height:100px;display:block' srcdoc=\"{doc}\"></iframe>"
    )
}

#[test]
fn a_pointer_move_hovers_the_element_inside_the_frame() {
    let v = framed(
        "<!DOCTYPE html><style>body{margin:0}div{width:100px;height:100px;background:blue}\
         div:hover{background:red}</style><div id='d'></div>",
    );
    let mut v = page(&v, 200, 200);
    assert_px(&v.render(), 10, 10, BLUE);
    move_to(&mut v, 10.0, 10.0);
    assert_px(&v.render(), 10, 10, RED);
    // Off the frame: the frame's document loses `:hover`.
    move_to(&mut v, 150.0, 150.0);
    assert_px(&v.render(), 10, 10, BLUE);
    // Back inside: `:hover` again.
    move_to(&mut v, 50.0, 50.0);
    assert_px(&v.render(), 50, 50, RED);
}

#[test]
fn a_frame_without_hover_rules_stores_no_pointer_position() {
    let v = framed(
        "<!DOCTYPE html><style>body{margin:0}div{width:100px;height:100px;background:blue}</style>\
         <div id='d'></div>",
    );
    let mut v = page(&v, 200, 200);
    assert_px(&v.render(), 10, 10, BLUE);
    move_to(&mut v, 10.0, 10.0);
    assert_px(&v.render(), 10, 10, BLUE);
}

#[test]
fn a_primary_press_activates_the_element_inside_the_frame() {
    let v = framed(
        "<!DOCTYPE html><style>body{margin:0}div{width:100px;height:100px;background:blue}\
         div:active{background:green}</style><div id='d'></div>",
    );
    let mut v = page(&v, 200, 200);
    assert_px(&v.render(), 10, 10, BLUE);
    down(&mut v, 10.0, 10.0);
    assert_px(&v.render(), 10, 10, GREEN);
    up(&mut v, 10.0, 10.0);
    assert_px(&v.render(), 10, 10, BLUE);
    // A secondary press never sets `:active`.
    v.send_input(InputEvent::PointerDown {
        x: 10.0,
        y: 10.0,
        button: PointerButton::Secondary,
        modifiers: Modifiers::default(),
    });
    assert_px(&v.render(), 10, 10, BLUE);
    v.send_input(InputEvent::PointerUp {
        x: 10.0,
        y: 10.0,
        button: PointerButton::Secondary,
        modifiers: Modifiers::default(),
    });
    assert_px(&v.render(), 10, 10, BLUE);
}

#[test]
fn a_press_inside_a_frame_focuses_the_nearest_focusable_element_there() {
    let v = framed(
        "<!DOCTYPE html><style>body{margin:0}\
         a{display:block;width:100px;height:100px;background:blue}a:focus{background:red}</style>\
         <div style='padding:0'><a id='in' href='https://b.test/'></a></div>",
    );
    let mut v = page(&v, 200, 200);
    assert!(!v.has_focus());
    assert_px(&v.render(), 10, 10, BLUE);
    down(&mut v, 10.0, 10.0);
    assert_eq!(v.focused_id().as_deref(), Some("in"));
    assert!(v.has_focus());
    // Pointer focus never matches `:focus-visible`.
    assert_px(&v.render(), 10, 10, RED);
    // A press on the page clears the frame's focus.
    down(&mut v, 150.0, 150.0);
    assert!(!v.has_focus());
    assert_eq!(v.focused_id(), None);
    assert_px(&v.render(), 10, 10, BLUE);
}

#[test]
fn a_press_inside_a_frame_clears_the_pages_focus() {
    let html = "<!DOCTYPE html><style>body{margin:0}\
        a{position:absolute;left:150px;top:0;width:50px;height:50px;background:green}\
        a:focus{background:red}</style>\
        <a id='out' href='https://b.test/'></a>\
        <iframe style='border:0;width:100px;height:100px;display:block' srcdoc=\
        \"<!DOCTYPE html><style>body{margin:0}a{display:block;width:100px;height:100px;\
        background:blue}a:focus{background:red}</style><a id='in' href='https://b.test/'></a>\">\
        </iframe>";
    let mut v = page(html, 200, 200);
    down(&mut v, 150.0, 10.0);
    assert_eq!(v.focused_id().as_deref(), Some("out"));
    assert_px(&v.render(), 150, 10, RED);
    down(&mut v, 10.0, 10.0);
    assert_eq!(v.focused_id().as_deref(), Some("in"));
    assert!(!is(&v.render(), 150, 10, RED), "the page's link lost focus");
    assert_px(&v.render(), 10, 10, RED);
}

#[test]
fn focus_moves_between_frames_and_the_page() {
    let html = "<!DOCTYPE html><style>body{margin:0}\
        iframe{border:0;width:100px;height:100px;display:inline-block;vertical-align:top}\
        a{display:block;width:100px;height:100px;background:green}a:focus{background:red}</style>\
        <iframe srcdoc=\"<!DOCTYPE html><style>body{margin:0}\
        a{display:block;width:100px;height:100px;background:blue}a:focus{background:red}</style>\
        <a id='a' href='https://b.test/'></a>\"></iframe>\
        <iframe srcdoc=\"<!DOCTYPE html><style>body{margin:0}\
        a{display:block;width:100px;height:100px;background:blue}a:focus{background:red}</style>\
        <a id='b' href='https://b.test/'></a>\"></iframe>\
        <a id='page' href='https://b.test/' style='position:absolute;left:0;top:120px'></a>";
    let mut v = page(html, 200, 200);
    down(&mut v, 10.0, 10.0);
    assert_eq!(v.focused_id().as_deref(), Some("a"));
    assert_px(&v.render(), 10, 10, RED);
    down(&mut v, 110.0, 10.0);
    assert_eq!(v.focused_id().as_deref(), Some("b"));
    let f = v.render();
    assert_px(&f, 110, 10, RED);
    assert!(!is(&f, 10, 10, RED), "the first frame lost focus");
    down(&mut v, 10.0, 140.0);
    assert_eq!(v.focused_id().as_deref(), Some("page"));
    let f = v.render();
    assert_px(&f, 10, 140, RED);
    assert!(!is(&f, 110, 10, RED), "the second frame lost focus");
}

#[test]
fn a_press_inside_a_frame_with_no_focusable_element_clears_focus() {
    let v = framed(
        "<!DOCTYPE html><style>body{margin:0}\
         div{width:100px;height:100px;background:blue}</style><div></div>",
    );
    let mut v = page(&v, 200, 200);
    down(&mut v, 10.0, 10.0);
    assert!(!v.has_focus());
    assert_eq!(v.focused_id(), None);
}

#[test]
fn focus_within_matches_the_container_of_the_focused_element() {
    let v = framed(
        "<!DOCTYPE html><style>body{margin:0}\
         div{width:100px;height:100px;background:blue}div:focus-within{background:red}\
         a{display:block;width:100px;height:100px}</style>\
         <div><a id='in' href='https://b.test/'></a></div>",
    );
    let mut v = page(&v, 200, 200);
    assert_px(&v.render(), 10, 10, BLUE);
    down(&mut v, 10.0, 10.0);
    assert_eq!(v.focused_id().as_deref(), Some("in"));
    assert_px(&v.render(), 10, 10, RED);
}

#[test]
fn hover_reaches_a_nested_frame() {
    let inner = "<!DOCTYPE html><style>body{margin:0}\
        div{width:50px;height:50px;background:blue}div:hover{background:red}</style>\
        <div></div>";
    let inner = inner.replace('"', "&quot;");
    let outer = format!(
        "<!DOCTYPE html><style>body{{margin:0}}</style>\
         <iframe style='border:0;width:50px;height:50px;display:block' srcdoc=\"{inner}\"></iframe>"
    );
    let mut v = page(&framed(&outer), 200, 200);
    assert_px(&v.render(), 10, 10, BLUE);
    move_to(&mut v, 10.0, 10.0);
    assert_px(&v.render(), 10, 10, RED);
    move_to(&mut v, 150.0, 150.0);
    assert_px(&v.render(), 10, 10, BLUE);
}

#[test]
fn a_new_document_of_the_frame_starts_without_state() {
    let html = "<!DOCTYPE html><style>body{margin:0}\
        iframe{border:0;width:100px;height:100px;display:block}</style>\
        <iframe id='f' src='https://a.test/one'></iframe>";
    let mut v = page(html, 200, 200);
    // No fetcher: the frame stays empty and has no document to restyle.
    down(&mut v, 10.0, 10.0);
    assert!(!v.has_focus());
    assert_px(&v.render(), 10, 10, WHITE);
}
