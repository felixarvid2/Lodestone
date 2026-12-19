//! End to end: `background-blend-mode` blends each background image layer with the layers
//! below it and the background colour (never with the content behind the element).

use lodestone::{AllowAll, Engine, EngineConfig, Frame, Url, ViewConfig};

fn render(html: &str) -> Frame {
    let engine = Engine::new(EngineConfig::default());
    let mut view = engine.create_view(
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

fn near(got: [u8; 4], want: [u8; 3]) -> bool {
    got[3] == 255
        && got[..3]
            .iter()
            .zip(want)
            .all(|(g, w)| (i32::from(*g) - i32::from(w)).abs() <= 3)
}

const WHITE: [u8; 4] = [255, 255, 255, 255];
const SRC: [u8; 3] = [100, 200, 150];

fn solid(c: [u8; 3]) -> String {
    format!(
        "linear-gradient(rgb({},{},{}), rgb({},{},{}))",
        c[0], c[1], c[2], c[0], c[1], c[2]
    )
}

/// A blue backdrop at (0, 0, 120, 120) and a (20, 20, 60, 60) box over it with the given
/// background colour and image (empty for none), plus `extra` declarations after them.
fn page(color: &str, image: &str, extra: &str) -> String {
    format!(
        "<!DOCTYPE html><style>body{{margin:0;background:#fff}}\
         #back{{position:absolute;left:0;top:0;width:120px;height:120px;\
         background:rgb(0,0,255)}}\
         #s{{position:absolute;left:20px;top:20px;width:60px;height:60px;\
         background-color:{color};background-image:{image};{extra}}}</style>\
         <div id=back></div><div id=s></div>"
    )
}

fn over(blend: &str) -> Frame {
    render(&page(
        "rgb(200,100,50)",
        &solid(SRC),
        &format!("background-blend-mode:{blend}"),
    ))
}

#[test]
fn multiply_screen_and_difference_against_known_values() {
    let f = over("multiply");
    assert!(near(px(&f, 50, 50), [78, 78, 29]), "{:?}", px(&f, 50, 50));
    let f = over("screen");
    assert!(
        near(px(&f, 50, 50), [222, 222, 171]),
        "{:?}",
        px(&f, 50, 50)
    );
    let f = over("difference");
    assert!(
        near(px(&f, 50, 50), [100, 100, 100]),
        "{:?}",
        px(&f, 50, 50)
    );
    // Outside the box only the blue backdrop shows.
    assert_eq!(px(&f, 5, 5), [0, 0, 255, 255]);
    assert_eq!(px(&f, 150, 150), WHITE);
}

#[test]
fn luminosity_against_known_values() {
    // Backdrop (200, 100, 50) with the source's luminosity (100, 200, 150): each channel
    // moves by the difference of the two luma values.
    let f = over("luminosity");
    assert!(near(px(&f, 50, 50), [240, 140, 90]), "{:?}", px(&f, 50, 50));
}

#[test]
fn normal_and_invalid_values_paint_normally() {
    for v in ["normal", "plus-lighter", "bogus", "multiply screen"] {
        let f = over(v);
        assert!(near(px(&f, 50, 50), SRC), "{v}: {:?}", px(&f, 50, 50));
    }
}

#[test]
fn layers_never_blend_with_the_content_behind_the_element() {
    // A transparent background colour and one blended layer: the blue backdrop behind the
    // element is not part of the blend, so `difference` leaves the layer unchanged.
    let f = render(&page(
        "transparent",
        &solid(SRC),
        "background-blend-mode:difference",
    ));
    assert!(near(px(&f, 50, 50), SRC), "{:?}", px(&f, 50, 50));
    // With a background colour the layer blends with that colour, not the backdrop.
    let f = over("multiply");
    assert!(near(px(&f, 50, 50), [78, 78, 29]), "{:?}", px(&f, 50, 50));
}

#[test]
fn blend_list_repeats_and_truncates_to_the_layer_count() {
    // Two solid layers (top first) over the colour (100, 100, 100).
    let two = format!("{}, {}", solid([200, 100, 50]), solid([100, 200, 150]));
    // One value repeats over both layers: multiply equals (100*100*200/255^2, ...).
    let f = render(&page(
        "rgb(100,100,100)",
        &two,
        "background-blend-mode:multiply",
    ));
    assert!(near(px(&f, 50, 50), [31, 31, 12]), "{:?}", px(&f, 50, 50));
    // Two values: the top layer multiplies and the bottom layer screens.
    let f = render(&page(
        "rgb(100,100,100)",
        &two,
        "background-blend-mode:multiply, screen",
    ));
    assert!(near(px(&f, 50, 50), [126, 87, 37]), "{:?}", px(&f, 50, 50));
    // Extra values are truncated: the same result as two values.
    let f = render(&page(
        "rgb(100,100,100)",
        &two,
        "background-blend-mode:multiply, screen, difference, hue",
    ));
    assert!(near(px(&f, 50, 50), [126, 87, 37]), "{:?}", px(&f, 50, 50));
}

#[test]
fn the_shorthand_resets_the_blend_mode() {
    let f = render(&page(
        "rgb(200,100,50)",
        &solid(SRC),
        "background-blend-mode:multiply; background: linear-gradient(rgb(100,200,150), rgb(100,200,150)) rgb(200,100,50)",
    ));
    assert!(near(px(&f, 50, 50), SRC), "{:?}", px(&f, 50, 50));
}

#[test]
fn the_root_and_body_canvas_backgrounds_blend_their_layers() {
    // The root box's background is propagated to the canvas; its image blends with its
    // colour (multiply), not with the white canvas.
    let html = format!(
        "<!DOCTYPE html><style>html{{background-color:rgb(200,100,50);\
         background-image:{};background-blend-mode:multiply}}body{{margin:0;height:200px}}</style><body></body>",
        solid(SRC)
    );
    let f = render(&html);
    assert!(near(px(&f, 50, 50), [78, 78, 29]), "{:?}", px(&f, 50, 50));
    // The same from `<body>` propagated to the canvas.
    let html = format!(
        "<!DOCTYPE html><style>body{{margin:0;height:200px;background-color:rgb(200,100,50);\
         background-image:{};background-blend-mode:multiply}}</style><body></body>",
        solid(SRC)
    );
    let f = render(&html);
    assert!(near(px(&f, 50, 50), [78, 78, 29]), "{:?}", px(&f, 50, 50));
    // A transparent root colour with one `difference` layer: the white canvas is not part
    // of the blend, so the layer is unchanged.
    let html = format!(
        "<!DOCTYPE html><style>html{{background-image:{};\
         background-blend-mode:difference}}body{{margin:0;height:200px}}</style><body></body>",
        solid(SRC)
    );
    let f = render(&html);
    assert!(near(px(&f, 50, 50), SRC), "{:?}", px(&f, 50, 50));
}

#[test]
fn background_clip_text_blends_its_layers() {
    let html = page(
        "rgb(200,100,50)",
        &solid(SRC),
        "background-blend-mode:multiply;background-clip:text;color:transparent",
    );
    let f = render(&html);
    // No text: the text-clipped layer paints nowhere, and the colour follows the last layer.
    assert_eq!(px(&f, 50, 50), [0, 0, 255, 255]);
}

#[test]
fn hostile_many_blended_backgrounds_render() {
    let mut items = String::new();
    for _ in 0..400 {
        items.push_str("<div>");
    }
    for _ in 0..400 {
        items.push_str("</div>");
    }
    let html = format!(
        "<!DOCTYPE html><style>body{{margin:0}}div{{width:100%;height:4px;\
         background-color:rgb(200,100,50);background-image:{};\
         background-blend-mode:difference}}</style>{items}",
        solid(SRC)
    );
    let f = render(&html);
    assert_eq!(f.width, 200);
    assert!(near(px(&f, 50, 2), [100, 100, 100]), "{:?}", px(&f, 50, 2));
}
