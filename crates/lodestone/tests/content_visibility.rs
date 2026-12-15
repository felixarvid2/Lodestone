//! End to end: `content-visibility`, `contain-intrinsic-size` and size containment
//! (CSS Containment 2 §3, §4; CSS Sizing 4 §5.1), checked on painted pixels.

use lodestone::{AllowAll, Engine, EngineConfig, Frame, InputEvent, Url, View, ViewConfig};

fn page(css: &str, body: &str) -> String {
    format!("<!DOCTYPE html><style>body{{margin:0;background:#fff}}{css}</style>{body}")
}

fn view(html: &str) -> View {
    let engine = Engine::new(EngineConfig::default());
    let mut v: View = engine.create_view(
        ViewConfig {
            width: 200,
            height: 120,
            scale_factor: 1.0,
        },
        Box::new(AllowAll),
    );
    v.load_html(html, Url::parse("https://example.test/").unwrap());
    v.drain_events();
    v
}

fn render(html: &str) -> Frame {
    view(html).render()
}

fn px(f: &Frame, x: u32, y: u32) -> [u8; 4] {
    let i = ((y * f.width + x) * 4) as usize;
    [f.rgba[i], f.rgba[i + 1], f.rgba[i + 2], f.rgba[i + 3]]
}

const WHITE: [u8; 4] = [255, 255, 255, 255];
const RED: [u8; 4] = [255, 0, 0, 255];
const LIME: [u8; 4] = [0, 255, 0, 255];
const BLUE: [u8; 4] = [0, 0, 255, 255];

#[test]
fn content_visibility_hidden_skips_its_content_and_uses_contain_intrinsic_size() {
    let css = ".c{content-visibility:hidden;width:100px;height:auto;background:#f00;\
               contain-intrinsic-size:100px 60px} \
               .c>div{height:80px;background:#00f} \
               .after{height:10px;background:#0f0}";
    let f = render(&page(
        css,
        "<div class=c><div></div></div><div class=after></div>",
    ));
    // The hidden box paints its own background and is 60px high (its inner height):
    // its 80px child is not painted and does not size it.
    assert_eq!(px(&f, 5, 30), RED);
    assert_eq!(px(&f, 5, 59), RED);
    assert_eq!(px(&f, 5, 61), LIME, "the next box starts at y 60");
    // The content is not painted anywhere.
    assert!(
        (0..f.height).all(|y| (0..f.width).all(|x| px(&f, x, y) != BLUE)),
        "no blue child"
    );
}

#[test]
fn contain_intrinsic_size_sizes_the_inline_and_block_axes_and_auto_uses_its_length() {
    // A hidden float is as wide and tall as its explicit inner sizes, not its 80px child.
    let css = ".c{content-visibility:hidden;float:left;background:#f00;\
               contain-intrinsic-inline-size:120px;contain-intrinsic-block-size:40px} \
               .c>div{height:80px;background:#00f}";
    let f = render(&page(css, "<div class=c><div></div></div>"));
    assert_eq!(px(&f, 118, 38), RED);
    assert_eq!(px(&f, 122, 5), WHITE, "120px wide");
    assert_eq!(px(&f, 5, 42), WHITE, "40px tall");
    // `auto <length>` uses the length (no last remembered size is kept).
    let css = ".c{content-visibility:hidden;float:left;background:#f00;\
               contain-intrinsic-size:auto 50px auto 30px} \
               .c>div{height:80px;background:#00f}";
    let f = render(&page(css, "<div class=c><div></div></div>"));
    assert_eq!(px(&f, 48, 28), RED);
    assert_eq!(px(&f, 52, 5), WHITE, "50px wide");
    assert_eq!(px(&f, 5, 32), WHITE, "30px tall");
}

#[test]
fn a_size_contained_box_uses_contain_intrinsic_size_and_still_lays_out_its_content() {
    let css = ".s{container-type:size;width:100px;contain-intrinsic-size:100px 45px;\
               background:#f00} .s>div{height:80px;background:#00f} \
               .after{height:10px;background:#0f0}";
    let f = render(&page(
        css,
        "<div class=s><div></div></div><div class=after></div>",
    ));
    // The box is 45px tall, so the next box's background starts at y 45 (seen past the
    // 100px container); the child still lays out and overflows.
    assert_eq!(px(&f, 110, 44), WHITE);
    assert_eq!(px(&f, 110, 46), LIME);
    assert_eq!(
        px(&f, 5, 30),
        BLUE,
        "the 80px child paints over the container"
    );
}

#[test]
fn content_visibility_auto_paints_the_content_when_scrolled_near_the_viewport() {
    let mut v = view(&page(
        ".sp{height:300px}.a{content-visibility:auto;height:40px;background:#f00}\
         .a>div{height:40px;background:#00f}",
        "<div class=sp></div><div class=a><div></div></div>",
    ));
    // At the top the auto box is far below the viewport.
    let f = v.render();
    assert_eq!(px(&f, 5, 5), WHITE);
    // Scrolled to it (clamped to the page end), the box intersects the viewport and paints
    // its content.
    v.send_input(InputEvent::Wheel { delta_y: 1000.0 });
    assert_eq!(v.scroll_y(), 220.0);
    let f = v.render();
    assert_eq!(px(&f, 5, 85), BLUE);
}
