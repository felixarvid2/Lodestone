//! End to end, on painted pixels: `position: relative` on inline-level boxes (inline elements,
//! `inline-block`, replaced elements; CSS 2.1 §9.4.3) and empty inline elements that influence
//! the height of their line (CSS 2.1 §10.8.1).

use lodestone::{AllowAll, Engine, EngineConfig, Frame, Url, View, ViewConfig};

fn render(html: &str) -> Frame {
    let engine = Engine::new(EngineConfig::default());
    let mut view: View = engine.create_view(
        ViewConfig {
            width: 200,
            height: 200,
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

/// A data URL of a 1x1 black PNG.
fn black_png() -> String {
    let mut out = Vec::new();
    {
        let mut enc = png::Encoder::new(&mut out, 1, 1);
        enc.set_color(png::ColorType::Rgba);
        enc.set_depth(png::BitDepth::Eight);
        let mut writer = enc.write_header().unwrap();
        writer.write_image_data(&[0, 0, 0, 255]).unwrap();
    }
    const T: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut s = String::from("data:image/png;base64,");
    for chunk in out.chunks(3) {
        let n = (u32::from(chunk[0]) << 16)
            | (u32::from(*chunk.get(1).unwrap_or(&0)) << 8)
            | u32::from(*chunk.get(2).unwrap_or(&0));
        for i in 0..4 {
            s.push(if i <= chunk.len() {
                T[(n >> (18 - 6 * i) & 63) as usize] as char
            } else {
                '='
            });
        }
    }
    s
}

const WHITE: [u8; 4] = [255, 255, 255, 255];
const GREEN: [u8; 4] = [0, 128, 0, 255];
const BLUE: [u8; 4] = [0, 0, 255, 255];

fn solid(f: &Frame, (x0, x1): (u32, u32), (y0, y1): (u32, u32), c: [u8; 4]) -> bool {
    (y0..y1).all(|y| (x0..x1).all(|x| px(f, x, y) == c))
}

/// Two 20x20 blue inline-blocks side by side; the second one is moved by `style`.
fn blocks(style: &str) -> Frame {
    render(&format!(
        "<!DOCTYPE html><style>body{{margin:0;font-size:0}}\
         .b{{display:inline-block;width:20px;height:20px;background:#00f}}\
         #m{{{style}}}</style><div><span class=b></span><span class=b id=m></span></div>"
    ))
}

#[test]
fn a_relative_inline_block_is_painted_at_its_offset() {
    let plain = blocks("");
    assert!(solid(&plain, (0, 40), (0, 20), BLUE));
    let f = blocks("position:relative;left:30px;top:10px");
    assert!(solid(&f, (0, 20), (0, 20), BLUE), "the first is in place");
    assert!(
        solid(&f, (20, 50), (0, 10), WHITE),
        "its old place is empty"
    );
    assert!(solid(&f, (50, 70), (10, 30), BLUE), "moved right and down");
}

#[test]
fn right_and_bottom_move_an_inline_block_back() {
    let f = blocks("position:relative;right:10px;bottom:5px");
    assert!(solid(&f, (10, 30), (0, 15), BLUE), "{:?}", px(&f, 25, 2));
    assert!(solid(&f, (30, 40), (0, 20), WHITE));
}

#[test]
fn a_static_inline_block_ignores_offsets() {
    let f = blocks("left:30px;top:10px");
    assert!(solid(&f, (0, 40), (0, 20), BLUE));
}

#[test]
fn a_relative_inline_moves_its_background_with_its_text() {
    // `font: 20px/1 sans-serif`, the span's box is 20px (line-height 1) tall at the top of the line.
    let f = render(
        "<!DOCTYPE html><style>body{margin:0;font:20px/1 sans-serif}\
         span{background:#008000;position:relative;left:60px;top:40px}</style>\
         <div><span>&nbsp;&nbsp;&nbsp;</span></div>",
    );
    // Not where the unmoved span would be, but at the offset.
    assert_ne!(px(&f, 5, 10), GREEN);
    let moved = (60..120).any(|x| (40..60).any(|y| px(&f, x, y) == GREEN));
    assert!(moved, "the background is painted at the offset");
    assert!(
        !(0..60).any(|x| (0..30).any(|y| px(&f, x, y) == GREEN)),
        "and not at the static position"
    );
}

#[test]
fn a_relative_replaced_element_is_moved() {
    // A black 1x1 PNG scaled to 20x20: a data URL, so nothing is fetched.
    let png = black_png();
    let f = render(&format!(
        "<!DOCTYPE html><style>body{{margin:0;font-size:0}}\
         img{{width:20px;height:20px}}#m{{position:relative;left:2px}}</style>\
         <div><img src=\"{png}\"><img id=m src=\"{png}\"></div>"
    ));
    // The second image starts at 22 instead of 20: the pixels 20 and 21 stay white.
    assert_ne!(px(&f, 10, 10), WHITE);
    assert_eq!(px(&f, 20, 10), WHITE);
    assert_eq!(px(&f, 21, 10), WHITE);
    assert_ne!(px(&f, 22, 10), WHITE);
    assert_ne!(px(&f, 41, 10), WHITE);
    assert_eq!(px(&f, 42, 10), WHITE);
}

#[test]
fn an_empty_inline_with_a_taller_line_height_grows_its_line() {
    // The first block's line is 10px tall; the empty span makes it 50px. The block below it
    // therefore starts at 50 (and at 10 without the span).
    let page = |span: &str| {
        render(&format!(
            "<!DOCTYPE html><style>body{{margin:0;background:#fff}}\
             .t{{font:10px/1 sans-serif;color:#fff}}\
             .s{{line-height:5}}.m{{height:10px;background:#00f}}</style>\
             <div class=t>{span}X</div><div class=m></div>"
        ))
    };
    let with = page("<span class=s></span>");
    assert!(solid(&with, (60, 100), (50, 60), BLUE), "pushed down to 50");
    assert!(solid(&with, (60, 100), (10, 50), WHITE));
    let without = page("");
    assert!(solid(&without, (60, 100), (10, 20), BLUE), "10 without it");
}

#[test]
fn a_block_in_an_inline_takes_the_inline_opacity() {
    // The block is laid out beside the span's line (block-in-inline), but it is still inside
    // the span's `opacity` group: half of the black square over white.
    let f = render(
        "<!DOCTYPE html><style>body{margin:0;font-size:0}</style>\
         <span style=\"opacity:0.5\"><div style=\"width:20px;height:20px;background:#000\"></div></span>",
    );
    assert_eq!(px(&f, 5, 5), [128, 128, 128, 255], "faded black");
    assert_eq!(px(&f, 5, 21), WHITE, "nothing below the square");
}

#[test]
fn a_block_in_a_positioned_inline_is_painted_in_its_z_layer() {
    // The red box is a positioned sibling at layer 1; the span is at layer 2 and the block it
    // holds joins that layer (it is moved up by the span's own offset).
    let f = render(
        "<!DOCTYPE html><style>body{margin:0;font-size:0}</style>\
         <div style=\"position:relative;z-index:1;width:20px;height:20px;background:#f00\"></div>\
         <span style=\"position:relative;z-index:2;top:-20px\">\
         <div style=\"width:20px;height:20px;background:#008000\"></div></span>",
    );
    assert!(solid(&f, (0, 20), (0, 20), GREEN), "{:?}", px(&f, 5, 5));
    assert!(solid(&f, (0, 20), (20, 40), WHITE));
}

#[test]
fn a_static_block_in_a_relative_inline_still_paints_in_the_flow() {
    // No `z-index` on the span: the block is positioned (the span's static position applies)
    // but not a layer of its own, so a positioned sibling at layer 1 still paints above it.
    let f = render(
        "<!DOCTYPE html><style>body{margin:0;font-size:0}</style>\
         <div style=\"position:relative;z-index:1;width:20px;height:20px;background:#f00\"></div>\
         <span style=\"position:relative;top:-20px\">\
         <div style=\"width:20px;height:20px;background:#008000\"></div></span>",
    );
    assert!(
        solid(&f, (0, 20), (0, 20), [255, 0, 0, 255]),
        "{:?}",
        px(&f, 5, 5)
    );
}
