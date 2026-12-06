//! `scroll-margin` and `scroll-padding` end to end (CSS Scroll Snap 1 §3): fragment
//! navigation and Tab focus scroll the target's scroll snap area into the padded viewing
//! region of each scroll container and of the viewport.

use lodestone::{
    AllowAll, Engine, EngineConfig, InputEvent, Key, Modifiers, Url, View, ViewConfig,
};

fn view_at(html: &str, url: &str) -> View {
    let engine = Engine::new(EngineConfig::default());
    let config = ViewConfig {
        width: 200,
        height: 200,
        scale_factor: 1.0,
    };
    let mut v = engine.create_view(config, Box::new(AllowAll));
    v.load_html(html, Url::parse(url).unwrap());
    v.drain_events();
    v
}

fn view(html: &str) -> View {
    view_at(html, "https://example.test/")
}

/// The fragment page with the style `value` (widened by the 900 px block after it).
fn page(value: &str) -> String {
    format!(
        "<!DOCTYPE html><style>{value}</style>\
         <div class=s id=a></div><div class=s id=t></div><div class=s id=b></div>\
         <div style=\"height:900px\"></div>"
    )
}

fn class() -> &'static str {
    "body{margin:0}.s{height:400px}"
}

fn scroll_to(html: &str) -> f32 {
    view_at(html, "https://example.test/#t").scroll_y()
}

#[test]
fn a_fragment_target_is_aligned_by_its_scroll_margin() {
    // The target is at 400..800 in a 200 px viewport; aligned to the top without a margin.
    assert_eq!(scroll_to(&page(class())), 400.0);
    // `scroll-margin-top` moves it down by that much instead (the snap area starts higher).
    let css = format!("{}#t{{scroll-margin-top:30px}}", class());
    assert_eq!(scroll_to(&page(&css)), 370.0);
    // A negative margin still aligns the border box.
    let css = format!("{}#t{{scroll-margin-top:-20px}}", class());
    assert_eq!(scroll_to(&page(&css)), 420.0);
    // The shorthand takes one to four values like `margin`.
    let css = format!("{}#t{{scroll-margin:10px 20px 30px 40px}}", class());
    assert_eq!(scroll_to(&page(&css)), 390.0);
    let css = format!("{}#t{{scroll-margin:10px}}", class());
    assert_eq!(scroll_to(&page(&css)), 390.0);
    // A percentage is invalid and the declaration dropped: no margin.
    let css = format!("{}#t{{scroll-margin-top:10%}}", class());
    assert_eq!(scroll_to(&page(&css)), 400.0);
}

#[test]
fn a_fragment_target_is_aligned_to_the_viewports_scroll_padding() {
    // The root element's `scroll-padding` insets the viewport's top edge.
    let css = format!("{}html{{scroll-padding-top:50px}}", class());
    assert_eq!(scroll_to(&page(&css)), 350.0);
    // Percentages are of the viewport height (200 px).
    let css = format!("{}html{{scroll-padding-top:10%}}", class());
    assert_eq!(scroll_to(&page(&css)), 380.0);
    // A negative value is invalid.
    let css = format!("{}html{{scroll-padding-top:-10px}}", class());
    assert_eq!(scroll_to(&page(&css)), 400.0);
    // `scroll-margin` and `scroll-padding` add up.
    let css = format!(
        "{}html{{scroll-padding-top:50px}}#t{{scroll-margin-top:30px}}",
        class()
    );
    assert_eq!(scroll_to(&page(&css)), 320.0);
    // The offset is still clamped to the document.
    let css = format!("{}html{{scroll-padding-top:1500px}}", class());
    assert_eq!(scroll_to(&page(&css)), 0.0);
}

const CONTAINER: &str = "<!DOCTYPE html><style>body{margin:0}\
    #box{width:100px;height:100px;overflow:auto;%1}\
    #s1{height:150px}#t{height:20px;%2}#s2{height:200px}#tail{height:500px}\
    </style>\
    <div id=box><div id=s1></div><div id=t></div><div id=s2></div></div><div id=tail></div>";

fn in_container(pad: &str, margin: &str) -> (f32, f32) {
    let html = CONTAINER.replace("%1", pad).replace("%2", margin);
    let mut v = view_at(&html, "https://example.test/#t");
    let h = v.mutate(|e| e.element_by_id("box")).flatten().unwrap();
    let offset = v.scroll_offset_of(h).unwrap();
    // The page then aligns what the container shows of the target (the padded top) to its own
    // top: `scroll_y` is the target's displayed y, which is the container's `scroll-padding`.
    (offset.0, offset.1)
}

#[test]
fn a_fragment_target_is_aligned_to_its_containers_scroll_padding() {
    // `#t` is at 150..170 in the container's content; the container is 100 px tall.
    assert_eq!(in_container("", "").1, 150.0);
    assert_eq!(in_container("scroll-padding-top:10px", "").1, 140.0);
    // Percentages are of the scrollport height.
    assert_eq!(in_container("scroll-padding-top:20%", "").1, 130.0);
    // The target's `scroll-margin` adds to it.
    assert_eq!(in_container("", "scroll-margin-top:15px").1, 135.0);
    assert_eq!(
        in_container("scroll-padding-top:10px", "scroll-margin-top:15px").1,
        125.0
    );
    // The offset is still clamped to the container's scrollable overflow.
    assert_eq!(in_container("scroll-padding-top:500px", "").1, 0.0);
}

const LINKS: &str = "<!DOCTYPE html><style>body{margin:0}\
    a{display:block;height:40px;margin-bottom:60px}%1\
    </style><a id=l0 href=/0>0</a><a id=l1 href=/1>1</a><a id=l2 href=/2>2</a>\
    <div style=\"height:900px\"></div>";

fn tab(v: &mut View, n: usize) {
    for _ in 0..n {
        for pressed in [true, false] {
            v.send_input(InputEvent::Key {
                key: Key::Tab,
                modifiers: Modifiers::default(),
                pressed,
            });
        }
    }
}

#[test]
fn tab_focus_uses_the_scroll_margin_of_the_target() {
    // l0 at 0..40, l1 at 100..140, l2 at 200..240 in a 200 px viewport.
    let mut v = view(&LINKS.replace("%1", ""));
    tab(&mut v, 2);
    assert_eq!(v.focused_id().as_deref(), Some("l1"));
    assert_eq!(v.scroll_y(), 0.0);
    // `scroll-margin-bottom` grows l1 to 100..240, so its bottom edge is aligned.
    let mut v = view(&LINKS.replace("%1", "#l1{scroll-margin-bottom:100px}"));
    tab(&mut v, 2);
    assert_eq!(v.focused_id().as_deref(), Some("l1"));
    assert_eq!(v.scroll_y(), 40.0);
}

#[test]
fn tab_focus_uses_the_viewports_scroll_padding() {
    // The root element's `scroll-padding` insets the region to 20..180.
    let mut v = view(&LINKS.replace("%1", "html{scroll-padding:20px 0}"));
    // l0 and l1 (100..140) are inside 20..180: no scrolling.
    tab(&mut v, 2);
    assert_eq!(v.focused_id().as_deref(), Some("l1"));
    assert_eq!(v.scroll_y(), 0.0);
    // l2 at 200..240 is below 180: its bottom edge is aligned (240 - 180).
    tab(&mut v, 1);
    assert_eq!(v.focused_id().as_deref(), Some("l2"));
    assert_eq!(v.scroll_y(), 60.0);
    // l0 at 0..40 is above the padded top: its top edge is aligned (as far as possible).
    tab(&mut v, 1);
    assert_eq!(v.focused_id().as_deref(), Some("l0"));
    assert_eq!(v.scroll_y(), 0.0);
}
