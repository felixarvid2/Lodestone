//! End to end, on painted pixels: `visibility: collapse` on flex items (CSS Flexbox 1 §4.4).
//! Collapsed items are removed from the main axis and from rendering (including visible
//! descendants), while a strut preserves the first round's line cross size.

use lodestone::{AllowAll, Engine, EngineConfig, Frame, Url, View, ViewConfig};

fn render(html: &str) -> Frame {
    let engine = Engine::new(EngineConfig::default());
    let mut view: View = engine.create_view(
        ViewConfig {
            width: 400,
            height: 400,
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
const YELLOW: [u8; 4] = [255, 255, 0, 255];
const RED: [u8; 4] = [255, 0, 0, 255];
const LIME: [u8; 4] = [0, 255, 0, 255];
const BLUE: [u8; 4] = [0, 0, 255, 255];
const MAGENTA: [u8; 4] = [255, 0, 255, 255];

fn page(css: &str, body: &str) -> String {
    format!("<!DOCTYPE html><style>body{{margin:0;background:#fff}}{css}</style>{body}")
}

#[test]
fn a_collapsed_item_takes_no_main_space_and_leaves_a_strut() {
    let css = ".f{display:flex;width:200px;background:#ff0;align-items:flex-start} \
         .a{width:50px;height:10px;background:#f00} \
         .c{visibility:collapse;width:100px;height:40px;background:#0f0} \
         .c>div{visibility:visible;width:20px;height:15px;background:#f0f} \
         .b{width:50px;height:10px;background:#00f}";
    let f = render(&page(
        css,
        "<div class=f><div class=a></div><div class=c><div></div></div>\
         <div class=b></div></div>",
    ));
    assert_eq!(px(&f, 10, 5), RED);
    // The collapsed item took no main space: the blue item follows the red one directly.
    assert_eq!(px(&f, 60, 5), BLUE);
    assert_eq!(px(&f, 110, 5), YELLOW, "past the remaining items");
    // Neither the collapsed item nor its visible descendant paints where they would be.
    assert_eq!(px(&f, 60, 15), YELLOW, "visible descendant paints nothing");
    assert_eq!(px(&f, 110, 15), YELLOW);
    for y in 0..40 {
        for x in 0..200 {
            assert_ne!(px(&f, x, y), LIME, "the collapsed background");
            assert_ne!(px(&f, x, y), MAGENTA, "its visible descendant");
        }
    }
    // The line is still as tall as the collapsed item was in the first round.
    assert_eq!(px(&f, 10, 35), YELLOW, "strut keeps the 40px line");
    assert_eq!(px(&f, 10, 41), WHITE);
}

#[test]
fn collapsed_items_are_ignored_by_wrapping_justify_and_gaps() {
    let css = ".f{display:flex;flex-wrap:wrap;width:100px;gap:10px;background:#ff0;\
         justify-content:center;align-items:flex-start;align-content:flex-start} \
         .a{width:30px;height:10px;background:#f00} \
         .c{visibility:collapse;width:40px;height:50px} \
         .b{width:30px;height:20px;background:#00f}";
    let f = render(&page(
        css,
        "<div class=f><div class=a></div><div class=c></div><div class=b></div></div>",
    ));
    // Second round: 30 + 10 gap + 30 = 70 fits one line, centred with 15px on each side.
    assert_eq!(px(&f, 20, 5), RED);
    assert_eq!(
        px(&f, 50, 5),
        YELLOW,
        "one gap, no extra gap by the collapsed item"
    );
    assert_eq!(px(&f, 60, 5), BLUE);
    assert_eq!(px(&f, 20, 45), YELLOW, "the strut keeps the line 50px tall");
    assert_eq!(px(&f, 20, 55), WHITE);
}

#[test]
fn a_nested_flex_container_keeps_its_collapsed_strut() {
    let css = ".o{display:flex;width:200px;background:#ff0;align-items:flex-start} \
         .i{display:flex;width:100px} \
         .x{visibility:collapse;width:40px;height:30px;background:#0f0} \
         .y{width:40px;height:10px;background:#00f} \
         .z{width:50px;height:20px;background:#f0f}";
    let f = render(&page(
        css,
        "<div class=o><div class=i><div class=x></div><div class=y></div></div>\
         <div class=z></div></div>",
    ));
    assert_eq!(
        px(&f, 10, 5),
        BLUE,
        "inner visible item starts at the inner left"
    );
    assert_eq!(px(&f, 45, 25), YELLOW, "inner strut");
    assert_eq!(
        px(&f, 110, 5),
        MAGENTA,
        "the outer item after the 100px inner one"
    );
    assert_eq!(
        px(&f, 10, 25),
        YELLOW,
        "the outer line keeps the inner 30px height"
    );
    assert_eq!(px(&f, 10, 35), WHITE);
}

#[test]
fn collapsed_items_in_a_column_take_no_height() {
    let css = ".f{display:flex;flex-direction:column;width:100px;background:#0f0;height:auto} \
         .a{width:100px;height:10px;background:#f00} \
         .c{visibility:collapse;width:100px;height:40px;background:#00f} \
         .b{width:100px;height:20px;background:#ff0}";
    let f = render(&page(
        css,
        "<div class=f><div class=a></div><div class=c></div><div class=b></div></div>",
    ));
    assert_eq!(px(&f, 10, 5), RED);
    assert_eq!(px(&f, 10, 15), YELLOW, "the item after follows directly");
    assert_eq!(px(&f, 10, 35), WHITE, "the collapsed 40px is gone");
}

/// A wrapping container as wide as its content keeps its items on one line, whatever the sizes of
/// the text round to (the buttons of docs.github.com stood under each other).
#[test]
fn a_wrapping_container_as_wide_as_its_items_has_one_line() {
    let fonts = lode_text::FontContext::with_bundled_fonts();
    let size = lode_layout::Size {
        width: 800.0,
        height: 600.0,
    };
    for step in 0..120 {
        let px = 14.0 + step as f32 * 0.037;
        let doc = lode_html::parse(
            "<!DOCTYPE html><div class=o><section class=g><a>Quickstart</a><a>Overview</a></section></div>",
        );
        let css = format!(
            "body{{margin:0;font:600 {px}px/20px Arial}}\
             .o{{display:flex;flex-direction:column;align-items:flex-start}}\
             .g{{display:inline-flex;gap:8px 16px;flex-flow:wrap}}\
             .g>*{{flex-grow:1;display:inline-flex;padding:0 20px}}"
        );
        let sheet = lode_css::parse_stylesheet(&css, lode_css::Origin::Author);
        let styles = lode_css::compute_styles(&doc, &[lode_css::user_agent_stylesheet(), &sheet]);
        let tree = lode_layout::layout(&doc, &styles, &fonts, size);
        let height = tree.root.as_ref().unwrap().dimensions.content.height;
        assert_eq!(height, 20.0, "font-size: {px}px");
    }
}
