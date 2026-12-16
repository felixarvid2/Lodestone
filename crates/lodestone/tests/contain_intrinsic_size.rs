//! End to end: `contain-intrinsic-size` with `content-visibility: hidden` through parse,
//! layout and paint.

use lodestone::{AllowAll, Engine, EngineConfig, Frame, InputEvent, Url, View, ViewConfig};

fn view(html: &str, w: u32, h: u32) -> View {
    let engine = Engine::new(EngineConfig::default());
    let mut view = engine.create_view(
        ViewConfig {
            width: w,
            height: h,
            scale_factor: 1.0,
        },
        Box::new(AllowAll),
    );
    view.load_html(html, Url::parse("https://example.test/").unwrap());
    view
}

fn render(html: &str, w: u32, h: u32) -> Frame {
    view(html, w, h).render()
}

fn px(f: &Frame, x: u32, y: u32) -> [u8; 4] {
    let i = ((y * f.width + x) * 4) as usize;
    [f.rgba[i], f.rgba[i + 1], f.rgba[i + 2], f.rgba[i + 3]]
}

const WHITE: [u8; 4] = [255, 255, 255, 255];
const RED: [u8; 4] = [255, 0, 0, 255];
const GREEN: [u8; 4] = [0, 128, 0, 255];
const BLUE: [u8; 4] = [0, 0, 255, 255];

#[test]
fn hidden_uses_the_intrinsic_size_and_paints_only_its_own_background() {
    let f = render(
        "<!DOCTYPE html><style>body{margin:0}\
         #hidden{content-visibility:hidden;contain-intrinsic-size:120px 60px;background:red}\
         #child{height:200px;background:blue}\
         #after{height:20px;background:green}</style>\
         <section id=hidden><div id=child></div>NOT PAINTED</section>\
         <div id=after></div>",
        200,
        120,
    );
    // The box is 60px tall (its intrinsic height) and paints its own background.
    assert_eq!(px(&f, 50, 30), RED, "hidden background");
    assert_eq!(px(&f, 50, 59), RED, "hidden background bottom");
    // The child (200px blue) and the text are not laid out or painted.
    assert_eq!(
        px(&f, 50, 60),
        GREEN,
        "following block at the intrinsic height"
    );
    assert_eq!(px(&f, 50, 79), GREEN, "following block bottom");
    assert_eq!(px(&f, 50, 80), WHITE, "after the following block");
    assert_eq!(px(&f, 50, 100), WHITE, "the 200px child did not paint");
    assert!(f.rgba.chunks(4).all(|p| p != BLUE), "child not painted");
}

#[test]
fn auto_length_is_used_as_the_fallback_intrinsic_size() {
    let f = render(
        "<!DOCTYPE html><style>body{margin:0}\
         #hidden{content-visibility:hidden;contain-intrinsic-size:auto 50px;\
         padding:5px;border:2px solid black;background:red}\
         #after{height:20px;background:green}</style>\
         <section id=hidden><div style='height:300px'></div></section>\
         <div id=after></div>",
        200,
        120,
    );
    // Content height 50 + padding 10 + border 4 = 64.
    assert_eq!(px(&f, 50, 30), RED, "padding box background");
    assert_eq!(px(&f, 50, 60), RED, "padding box bottom");
    assert_eq!(px(&f, 50, 65), GREEN, "after the 64px box");
    assert_eq!(px(&f, 1, 30), [0, 0, 0, 255], "border");
    assert_eq!(px(&f, 50, 110), WHITE, "the 300px child did not paint");
}

#[test]
fn no_containment_ignores_the_intrinsic_size() {
    let f = render(
        "<!DOCTYPE html><style>body{margin:0}\
         #box{contain-intrinsic-size:10px 10px;background:red}\
         #after{height:20px;background:green}</style>\
         <div id=box><div style='height:40px'></div></div>\
         <div id=after></div>",
        200,
        120,
    );
    assert_eq!(px(&f, 50, 20), RED);
    assert_eq!(px(&f, 50, 45), GREEN, "the 40px content decides the height");
}

#[test]
fn auto_content_is_laid_out_at_its_content_size_and_painted_when_near() {
    let mut v = view(
        "<!DOCTYPE html><style>body{margin:0}\
         #spacer{height:2000px}\
         #auto{content-visibility:auto;contain-intrinsic-size:100px 120px;background:red}\
         #child{height:300px;background:blue}\
         #after{height:20px;background:green}</style>\
         <div id=spacer></div>\
         <section id=auto><div id=child></div></section><div id=after></div>",
        200,
        400,
    );
    // Before scrolling the section is skipped by paint (it is outside the viewport).
    let far = v.render();
    assert!(
        far.rgba.chunks(4).all(|p| p != BLUE),
        "distant auto content is not painted"
    );
    v.send_input(InputEvent::Wheel { delta_y: 2000.0 });
    // The document is 2320px tall: the scroll clamps to 1920px, so the section starts at
    // frame y = 80px.
    assert_eq!(v.scroll_y(), 1920.0);
    let near = v.render();
    // `auto` does not apply size containment here: the 300px child decides the height, not
    // the 120px intrinsic height (the section spans frame y 80..380, then green 380..400).
    assert_eq!(px(&near, 50, 130), BLUE, "near auto content paints");
    assert_eq!(px(&near, 50, 370), BLUE);
    assert_eq!(px(&near, 50, 390), GREEN, "the 300px content height");
}
