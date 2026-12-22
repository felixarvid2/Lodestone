//! End to end: CSS Color 4/5 colour functions through parse, style, layout and paint.

use lodestone::{AllowAll, Engine, EngineConfig, Frame, Url, ViewConfig};

fn render(html: &str) -> Frame {
    let engine = Engine::new(EngineConfig::default());
    let mut view = engine.create_view(
        ViewConfig {
            width: 120,
            height: 40,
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

fn close(got: [u8; 4], want: [u8; 4], tol: i32) -> bool {
    got.iter()
        .zip(want)
        .all(|(g, w)| (i32::from(*g) - i32::from(w)).abs() <= tol)
}

/// Three 40x40 blocks side by side with the given backgrounds.
fn blocks(a: &str, b: &str, c: &str) -> Frame {
    render(&format!(
        "<!DOCTYPE html><style>body{{margin:0;display:flex}}div{{width:40px;height:40px}}\
         .a{{background:{a}}}.b{{background:{b}}}.c{{background:{c}}}</style>\
         <div class=a></div><div class=b></div><div class=c></div>"
    ))
}

#[test]
fn new_colour_functions_paint() {
    let f = blocks(
        "hwb(120 0% 0%)",
        "oklch(62.8% 0.2577 29.23)",
        "color-mix(in srgb, red 50%, blue)",
    );
    assert_eq!(px(&f, 20, 20), [0, 255, 0, 255]);
    assert!(
        close(px(&f, 60, 20), [255, 0, 0, 255], 2),
        "{:?}",
        px(&f, 60, 20)
    );
    assert_eq!(px(&f, 100, 20), [128, 0, 128, 255]);
}

#[test]
fn invalid_colour_functions_leave_the_page_background() {
    // Each declaration is invalid, so the blocks stay transparent over the white canvas.
    let f = blocks(
        "color-mix(in srgb, currentcolor 125%, blue)",
        "lab(50%, 0, 0)",
        "color(srgb 1 0)",
    );
    for x in [20, 60, 100] {
        assert_eq!(px(&f, x, 20), [255, 255, 255, 255]);
    }
}

#[test]
fn colour_mix_with_transparency_blends_over_the_canvas() {
    let f = blocks(
        "color-mix(in srgb, blue, transparent)",
        "lab(50% 0 0 / 50%)",
        "hwb(0 0% 0% / 0)",
    );
    // Blue at half alpha over white.
    assert!(close(px(&f, 20, 20), [127, 127, 255, 255], 2));
    // Mid gray at half alpha over white.
    assert!(close(px(&f, 60, 20), [187, 187, 187, 255], 3));
    assert_eq!(px(&f, 100, 20), [255, 255, 255, 255]);
}

#[test]
fn color_function_spaces_and_system_colours_paint() {
    let f = blocks(
        "color(display-p3 26.374% 59.085% 16.434%)",
        "color(srgb-linear 1 1 1)",
        "ButtonBorder",
    );
    assert!(
        close(px(&f, 20, 20), [0, 153, 0, 255], 1),
        "{:?}",
        px(&f, 20, 20)
    );
    assert_eq!(px(&f, 60, 20), [255, 255, 255, 255]);
    assert_eq!(px(&f, 100, 20), [118, 118, 118, 255]);
    // The deprecated names are aliases.
    let g = blocks("ThreeDShadow", "ActiveBorder", "Canvas");
    assert_eq!(px(&g, 20, 20), px(&f, 100, 20));
    assert_eq!(px(&g, 60, 20), px(&f, 100, 20));
}

#[test]
fn out_of_gamut_colours_are_gamut_mapped() {
    // Lightness 100% is white whatever the chroma; a saturated P3 green stays green.
    let f = blocks("lch(100% 110 60)", "color(display-p3 0 1 0)", "red");
    assert_eq!(px(&f, 20, 20), [255, 255, 255, 255]);
    let g = px(&f, 60, 20);
    assert!(g[1] > 200 && g[0] < 120 && g[2] < 120, "{g:?}");
}

#[test]
fn revert_layer_and_all_paint() {
    let f = render(
        "<!DOCTYPE html><style>body{margin:0}\
         @layer a{#t{background:green}} @layer b{#t{background:red;background:revert-layer}}\
         #t{width:40px;height:20px}\
         #u{width:40px;height:20px;background:red;all:initial;display:block;background:blue;\
         width:40px;height:20px}</style>\
         <div id=t></div><div id=u></div>",
    );
    assert_eq!(px(&f, 20, 10), [0, 128, 0, 255]);
    assert_eq!(px(&f, 20, 30), [0, 0, 255, 255]);
}

#[test]
fn unsupported_colour_syntaxes_are_invalid() {
    // Malformed relative colours and unknown predefined spaces are dropped, not guessed at.
    let f = blocks(
        "color(from red srgb r g)",
        "color(unknown 1 0 0)",
        "rgb(from red r g b b)",
    );
    for x in [20, 60, 100] {
        assert_eq!(px(&f, x, 20), [255, 255, 255, 255]);
    }
}

#[test]
fn relative_colours_paint() {
    let f = blocks(
        "rgb(from #336699 b g r)",
        "oklch(from red calc(l + 0.2) c h / 0.5)",
        "color(from lime srgb r calc(g / 2) b)",
    );
    assert_eq!(px(&f, 20, 20), [0x99, 0x66, 0x33, 255]);
    // Half-transparent over the white canvas: the red is lighter, not pure.
    let p = px(&f, 60, 20);
    assert!(
        p[0] > 200 && p[1] > 100 && p[2] > 100 && p[3] == 255,
        "{p:?}"
    );
    assert!(
        close(px(&f, 100, 20), [0, 128, 0, 255], 1),
        "{:?}",
        px(&f, 100, 20)
    );
}

#[test]
fn nested_currentcolor_mixes_paint_the_computed_channels() {
    let f = blocks(
        "color-mix(in srgb, currentcolor, blue)",
        "color-mix(in srgb, red, rgb(from currentColor r g b))",
        "color-mix(in xyz, white, currentcolor)",
    );
    assert_eq!(px(&f, 20, 20), [0, 0, 128, 255]);
    assert_eq!(px(&f, 60, 20), [128, 0, 0, 255]);
    assert_eq!(px(&f, 100, 20), [188, 188, 188, 255]);
}
