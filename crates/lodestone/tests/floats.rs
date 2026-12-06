//! End to end: `float` blockifies `display` through parse, cascade, layout and paint.
//! Floats are not placed out of flow yet (backlog part 1b), so a float is an ordinary block
//! at the top of the content box; this only checks the box that blockification creates.

use lodestone::{AllowAll, Engine, EngineConfig, Frame, Url, View, ViewConfig};

fn render(html: &str) -> Frame {
    let engine = Engine::new(EngineConfig::default());
    let mut view: View = engine.create_view(
        ViewConfig {
            width: 120,
            height: 120,
            scale_factor: 1.0,
        },
        Box::new(AllowAll),
    );
    view.load_html(html, Url::parse("https://example.test/").unwrap());
    view.render()
}

fn px(f: &Frame, x: u32, y: u32) -> [u8; 4] {
    let i = ((y * f.width + x) * 4) as usize;
    [f.rgba[i], f.rgba[i + 1], f.rgba[i + 2], f.rgba[i + 3]]
}

const WHITE: [u8; 4] = [255, 255, 255, 255];
const BLUE: [u8; 4] = [0, 0, 255, 255];

#[test]
fn float_blockifies_the_display_of_an_inline_box() {
    // `width` and `height` do not apply to an inline box and an empty inline box paints no
    // background, so the 20x20 box exists only because `float` blockifies `display`.
    let f = render(
        "<!DOCTYPE html><style>body{margin:0}p{margin:0}\
         #x{float:left;width:20px;height:20px;background:#00f}</style>\
         <p><span id=x></span></p>",
    );
    assert_eq!(px(&f, 10, 10), BLUE);
    assert_eq!(px(&f, 10, 19), BLUE);
    assert_eq!(px(&f, 19, 19), BLUE);
    assert_eq!(px(&f, 30, 10), WHITE);
    assert_eq!(px(&f, 10, 30), WHITE);
}

#[test]
fn inline_start_is_an_invalid_float() {
    // The declaration is invalid, so the box stays inline and paints no background box.
    let f = render(
        "<!DOCTYPE html><style>body{margin:0}p{margin:0}\
         #x{float:inline-start;width:20px;height:20px;background:#f00}</style>\
         <p><span id=x></span></p>",
    );
    assert_eq!(px(&f, 10, 10), WHITE);
}
