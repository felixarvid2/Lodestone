//! End to end: `background-image: url()` through parse, loading (`data:` PNGs), sizing,
//! positioning, repeating, clipping and painting. Images are placed at whole pixels, so the
//! pixels checked are exact (a tolerance of 2 covers rounding).

use lodestone::{AllowAll, Engine, EngineConfig, Frame, Url, View, ViewConfig};

const WHITE: [u8; 4] = [255, 255, 255, 255];
const RED: [u8; 4] = [255, 0, 0, 255];
const BLUE: [u8; 4] = [0, 0, 255, 255];
const GREEN: [u8; 4] = [0, 255, 0, 255];

fn px(f: &Frame, x: u32, y: u32) -> [u8; 4] {
    let i = ((y * f.width + x) * 4) as usize;
    [f.rgba[i], f.rgba[i + 1], f.rgba[i + 2], f.rgba[i + 3]]
}

fn assert_px(f: &Frame, x: u32, y: u32, want: [u8; 4]) {
    let got = px(f, x, y);
    assert!(
        got.iter()
            .zip(want)
            .all(|(a, b)| (i32::from(*a) - i32::from(b)).abs() <= 2),
        "({x}, {y}) is {got:?}, want {want:?}"
    );
}

fn png(w: u32, h: u32, color: impl Fn(u32, u32) -> [u8; 4]) -> Vec<u8> {
    let mut out = Vec::new();
    {
        let mut enc = png::Encoder::new(&mut out, w, h);
        enc.set_color(png::ColorType::Rgba);
        enc.set_depth(png::BitDepth::Eight);
        let mut writer = enc.write_header().unwrap();
        let mut data = Vec::new();
        for y in 0..h {
            for x in 0..w {
                data.extend_from_slice(&color(x, y));
            }
        }
        writer.write_image_data(&data).unwrap();
    }
    out
}

fn base64(data: &[u8]) -> String {
    const T: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut s = String::new();
    for chunk in data.chunks(3) {
        let n = (u32::from(chunk[0]) << 16)
            | (u32::from(*chunk.get(1).unwrap_or(&0)) << 8)
            | u32::from(*chunk.get(2).unwrap_or(&0));
        for i in 0..4 {
            if i <= chunk.len() {
                s.push(T[(n >> (18 - 6 * i) & 63) as usize] as char);
            } else {
                s.push('=');
            }
        }
    }
    s
}

/// A CSS `url("data:...")` of the PNG.
fn url(png: &[u8]) -> String {
    format!("url(\"data:image/png;base64,{}\")", base64(png))
}

/// A solid PNG.
fn solid(w: u32, h: u32, c: [u8; 4]) -> String {
    url(&png(w, h, move |_, _| c))
}

/// A PNG whose left half is red and right half blue.
fn halves(w: u32, h: u32) -> String {
    url(&png(w, h, move |x, _| if x < w / 2 { RED } else { BLUE }))
}

fn view(w: u32, h: u32) -> (Engine, View) {
    let engine = Engine::new(EngineConfig::default());
    let view = engine.create_view(
        ViewConfig {
            width: w,
            height: h,
            scale_factor: 1.0,
        },
        Box::new(AllowAll),
    );
    (engine, view)
}

/// A page with a 100x40 box at (10, 10) with `style`, on white; the viewport is 120x60.
fn page(style: &str) -> String {
    format!(
        "<!DOCTYPE html><style>body{{margin:0;background:#fff}}\
         div{{margin:10px;width:100px;height:40px;{style}}}</style><div></div>"
    )
}

fn render(style: &str) -> (View, Frame) {
    let (_e, mut v) = view(120, 60);
    v.load_html(&page(style), Url::parse("https://example.test/").unwrap());
    let f = v.render();
    (v, f)
}

#[test]
fn no_repeat_image_at_a_position() {
    let (_v, f) = render(&format!(
        "background: {} no-repeat 20px 10px",
        solid(10, 10, RED)
    ));
    // The box is at (10, 10); the image covers x 30..40, y 20..30.
    assert_px(&f, 30, 20, RED);
    assert_px(&f, 39, 29, RED);
    assert_px(&f, 29, 25, WHITE);
    assert_px(&f, 40, 25, WHITE);
    assert_px(&f, 35, 19, WHITE);
    assert_px(&f, 35, 30, WHITE);
    assert_px(&f, 12, 12, WHITE);
}

#[test]
fn percentage_position_and_origin_box() {
    let (_v, f) = render(&format!(
        "background: {} no-repeat 100% 100%; padding: 4px; border: 2px solid green;\
         box-sizing: content-box; background-origin: content-box; width: 92px; height: 32px",
        solid(10, 10, RED)
    ));
    // Border box 104 x 44 at (10, 10); content box at (16, 16) size 92 x 32; image bottom right.
    assert_px(&f, 98, 38, RED);
    assert_px(&f, 107, 47, RED);
    assert_px(&f, 97, 38, WHITE);
    assert_px(&f, 98, 37, WHITE);
}

#[test]
fn repeat_tiles_in_both_directions() {
    let (_v, f) = render(&format!("background-image: {}", halves(10, 10)));
    assert_px(&f, 10, 10, RED);
    assert_px(&f, 14, 10, RED);
    assert_px(&f, 15, 10, BLUE);
    assert_px(&f, 19, 10, BLUE);
    assert_px(&f, 20, 10, RED);
    assert_px(&f, 105, 49, BLUE);
    assert_px(&f, 102, 20, RED);
    // Outside the box.
    assert_px(&f, 9, 10, WHITE);
    assert_px(&f, 110, 10, WHITE);
    assert_px(&f, 20, 50, WHITE);
}

#[test]
fn repeat_x_and_repeat_y() {
    let (_v, f) = render(&format!("background: {} repeat-x", solid(10, 10, RED)));
    assert_px(&f, 12, 12, RED);
    assert_px(&f, 105, 12, RED);
    assert_px(&f, 12, 20, WHITE);
    let (_v, f) = render(&format!("background: {} repeat-y", solid(10, 10, RED)));
    assert_px(&f, 12, 12, RED);
    assert_px(&f, 12, 48, RED);
    assert_px(&f, 25, 12, WHITE);
}

#[test]
fn space_leaves_even_gaps() {
    let (_v, f) = render(&format!(
        "background: {} space no-repeat",
        solid(30, 10, RED)
    ));
    // Three 30 px images in 100 px: gaps of 5 px; at x 10..40, 45..75, 80..110 (box coords 0, 35, 70).
    assert_px(&f, 20, 12, RED);
    assert_px(&f, 42, 12, WHITE);
    assert_px(&f, 55, 12, RED);
    assert_px(&f, 77, 12, WHITE);
    assert_px(&f, 100, 12, RED);
    assert_px(&f, 20, 25, WHITE);
}

#[test]
fn round_rescales_to_a_whole_number_of_tiles() {
    let (_v, f) = render(&format!("background: {} round no-repeat", halves(30, 10)));
    // 100 / 30 rounds to 3 tiles of 33.33 px: red 0..16.7, blue 16.7..33.3, ...
    assert_px(&f, 15, 12, RED);
    assert_px(&f, 35, 12, BLUE);
    assert_px(&f, 45, 12, RED);
    assert_px(&f, 105, 12, BLUE);
}

#[test]
fn cover_scales_to_fill_and_crops() {
    // 20x10 -> cover in 100x40 is 100x50 (scale 5), top aligned by default.
    let (_v, f) = render(&format!(
        "background: {} no-repeat; background-size: cover",
        halves(20, 10)
    ));
    assert_px(&f, 12, 12, RED);
    assert_px(&f, 50, 48, RED);
    assert_px(&f, 70, 48, BLUE);
    assert_px(&f, 107, 12, BLUE);
    // Nothing below the box.
    assert_px(&f, 30, 51, WHITE);
    // Centred: the image is 10 px taller than the box, shown from y 5 to 45 of the image.
    let (_v, f) = render(&format!(
        "background: {} no-repeat center / cover",
        halves(20, 10)
    ));
    assert_px(&f, 12, 12, RED);
    assert_px(&f, 107, 47, BLUE);
}

#[test]
fn contain_scales_to_fit() {
    // 20x10 -> contain in 100x40 is 80x40 (scale 4) at the top left.
    let (_v, f) = render(&format!(
        "background: {} no-repeat; background-size: contain",
        halves(20, 10)
    ));
    assert_px(&f, 12, 12, RED);
    assert_px(&f, 40, 48, RED);
    assert_px(&f, 60, 48, BLUE);
    assert_px(&f, 85, 48, BLUE);
    assert_px(&f, 92, 30, WHITE);
    // With repeat, contain tiles: the second tile starts at x 80.
    let (_v, f) = render(&format!(
        "background: {}; background-size: contain",
        halves(20, 10)
    ));
    assert_px(&f, 92, 30, RED);
    assert_px(&f, 107, 30, RED);
}

#[test]
fn explicit_sizes() {
    // Both given.
    let (_v, f) = render(&format!(
        "background: {} no-repeat; background-size: 40px 20px",
        halves(4, 4)
    ));
    assert_px(&f, 12, 12, RED);
    assert_px(&f, 22, 28, RED);
    assert_px(&f, 38, 28, BLUE);
    assert_px(&f, 52, 28, WHITE);
    assert_px(&f, 30, 32, WHITE);
    // Width only: the height follows the 2:1 ratio (a 40x20 image), a percentage is of the area.
    let (_v, f) = render(&format!(
        "background: {} no-repeat; background-size: 50%",
        halves(40, 20)
    ));
    // 50 px wide, 25 px tall.
    assert_px(&f, 12, 12, RED);
    assert_px(&f, 50, 12, BLUE);
    assert_px(&f, 50, 32, BLUE);
    assert_px(&f, 55, 36, WHITE);
    assert_px(&f, 62, 12, WHITE);
    // Height only: 20 px tall keeps the ratio, 40 px wide.
    let (_v, f) = render(&format!(
        "background: {} no-repeat; background-size: auto 20px",
        halves(40, 20)
    ));
    assert_px(&f, 12, 12, RED);
    assert_px(&f, 48, 12, BLUE);
    assert_px(&f, 52, 12, WHITE);
    assert_px(&f, 12, 32, WHITE);
    // Natural size by default.
    let (_v, f) = render(&format!("background: {} no-repeat", halves(40, 20)));
    assert_px(&f, 12, 12, RED);
    assert_px(&f, 48, 28, BLUE);
    assert_px(&f, 52, 12, WHITE);
}

#[test]
fn layers_stack_in_order() {
    // The image (first, on top) over a blue gradient; a second image below it.
    let (v, f) = render(&format!(
        "background-image: {}, {}, linear-gradient(blue, blue); \
         background-repeat: no-repeat; background-size: 20px 20px, 40px 40px, auto",
        solid(4, 4, RED),
        solid(4, 4, GREEN)
    ));
    assert_px(&f, 15, 15, RED);
    assert_px(&f, 35, 15, GREEN);
    assert_px(&f, 15, 35, GREEN);
    assert_px(&f, 70, 30, BLUE);
    assert_px(&f, 55, 35, BLUE);
    assert_eq!(v.image_stats().decoded, 2);
}

#[test]
fn image_over_background_colour() {
    let (_v, f) = render(&format!(
        "background: {} no-repeat, #0f0",
        solid(10, 10, RED)
    ));
    // The colour belongs to the last layer, as does the layer syntax: "red, #0f0" is two
    // layers, the second only a colour.
    assert_px(&f, 12, 12, RED);
    assert_px(&f, 60, 30, GREEN);
}

#[test]
fn border_radius_clips_the_image() {
    let (_v, f) = render(&format!(
        "background: {}; border-radius: 20px",
        solid(10, 10, RED)
    ));
    assert_px(&f, 60, 30, RED);
    assert_px(&f, 10, 10, WHITE);
    assert_px(&f, 109, 10, WHITE);
    assert_px(&f, 10, 49, WHITE);
    assert_px(&f, 109, 49, WHITE);
    assert_px(&f, 30, 10, RED);
    assert_px(&f, 10, 30, RED);
}

#[test]
fn background_clip_content_box() {
    let (_v, f) = render(&format!(
        "background: {} content-box; padding: 10px; width: 80px; height: 20px",
        solid(10, 10, RED)
    ));
    // Border box at (10, 10) 100x40; content box (20, 20) 80x20.
    assert_px(&f, 25, 25, RED);
    assert_px(&f, 15, 15, WHITE);
    assert_px(&f, 25, 45, WHITE);
}

#[test]
fn broken_urls_paint_nothing_but_the_colour_and_other_layers() {
    // Not loadable (http has no transport), not an image, and not found.
    for src in [
        "url(\"https://example.test/a.png\")",
        "url(\"data:image/png;base64,AAAA\")",
        "url(\"data:text/plain,hello\")",
        "url(missing.png)",
    ] {
        let (v, f) = render(&format!("background: {src} #0f0"));
        assert_px(&f, 12, 12, GREEN);
        assert_px(&f, 60, 30, GREEN);
        assert_eq!(v.image_stats().decoded, 0, "{src}");
        // Another layer above and below still paints.
        let (_v, f) = render(&format!(
            "background: {src} no-repeat, {} 0 0 no-repeat, linear-gradient(blue, blue) #0f0",
            solid(10, 10, RED)
        ));
        assert_px(&f, 12, 12, RED);
        assert_px(&f, 60, 30, BLUE);
    }
}

#[test]
fn transparent_pixels_show_what_is_below() {
    let (_v, f) = render(&format!(
        "background: {} no-repeat, #0f0",
        url(&png(10, 10, |x, _| if x < 5 { RED } else { [0, 0, 0, 0] }))
    ));
    assert_px(&f, 12, 12, RED);
    assert_px(&f, 17, 12, GREEN);
}

#[test]
fn the_same_url_in_img_and_background_decodes_once() {
    let src = png(8, 8, |_, _| RED);
    let data = format!("data:image/png;base64,{}", base64(&src));
    let (_e, mut v) = view(120, 60);
    v.load_html(
        &format!(
            "<!DOCTYPE html><style>body{{margin:0}}\
             div{{margin:20px;width:50px;height:20px;background-image:url({data})}}</style>\
             <img src=\"{data}\" style=\"display:block\"><div></div><div style=\"background:url('{data}')\"></div>"
        ),
        Url::parse("https://example.test/").unwrap(),
    );
    let f = v.render();
    assert_px(&f, 2, 2, RED);
    assert_px(&f, 30, 30, RED);
    let s = v.image_stats();
    assert_eq!((s.urls, s.decoded, s.failed), (1, 1, 0));
    assert_eq!(s.decoded_bytes, 8 * 8 * 4);
}

#[test]
fn each_document_loads_its_own_background_images() {
    let (_e, mut v) = view(120, 60);
    v.load_html(
        &page("background: #0f0"),
        Url::parse("https://example.test/").unwrap(),
    );
    assert_px(&v.render(), 12, 12, GREEN);
    // A second document with an image.
    v.load_html(
        &page(&format!("background: {}", solid(10, 10, RED))),
        Url::parse("https://example.test/").unwrap(),
    );
    assert_px(&v.render(), 12, 12, RED);
}

#[test]
fn images_inherit_through_the_inherit_keyword() {
    let (_e, mut v) = view(120, 60);
    v.load_html(
        &format!(
            "<!DOCTYPE html><style>body{{margin:0}}\
             #a{{width:100px;height:80px;background:{} no-repeat}}\
             #b{{width:100px;height:40px;background-image:inherit}}</style>\
             <div id=a><div id=b></div></div>",
            solid(10, 10, RED)
        ),
        Url::parse("https://example.test/").unwrap(),
    );
    let f = v.render();
    // `#b` inherits the image only: its other properties are initial, so it repeats.
    assert_px(&f, 50, 20, RED);
    // `#a` is a single image at the top left.
    assert_px(&f, 50, 50, WHITE);
}

#[test]
fn many_tiny_tiles_do_not_hang() {
    // A 1x1 image tiled over a huge box and with `space`: bounded work.
    let (_e, mut v) = view(120, 60);
    v.load_html(
        &format!(
            "<!DOCTYPE html><style>body{{margin:0}}\
             div{{width:100000px;height:40px;background:{} space}}</style><div></div>",
            solid(1, 1, RED)
        ),
        Url::parse("https://example.test/").unwrap(),
    );
    let f = v.render();
    assert_px(&f, 0, 0, RED);
    let (_e, mut v) = view(120, 60);
    v.load_html(
        &format!(
            "<!DOCTYPE html><style>body{{margin:0}}\
             div{{width:100000px;height:40px;background:{}}}</style><div></div>",
            solid(1, 1, RED)
        ),
        Url::parse("https://example.test/").unwrap(),
    );
    assert_px(&v.render(), 50, 20, RED);
}

fn scaled_view(css_w: u32, css_h: u32, scale: f32) -> (Engine, View) {
    let engine = Engine::new(EngineConfig::default());
    let view = engine.create_view(
        ViewConfig {
            width: (css_w as f32 * scale) as u32,
            height: (css_h as f32 * scale) as u32,
            scale_factor: scale,
        },
        Box::new(AllowAll),
    );
    (engine, view)
}

#[test]
fn image_set_picks_by_the_device_pixel_ratio_and_scales_the_intrinsic_size() {
    let red = solid(20, 20, RED);
    let blue = solid(40, 40, BLUE);
    let css =
        format!("background-image: image-set({red} 1x, {blue} 2x); background-repeat: no-repeat");
    // At DPR 1 the 20 x 20 red image is chosen and keeps its 20 CSS px intrinsic size.
    let (_e, mut v) = view(120, 60);
    v.load_html(&page(&css), Url::parse("https://example.test/").unwrap());
    let f = v.render();
    assert_px(&f, 15, 15, RED);
    assert_px(&f, 29, 29, RED);
    assert_px(&f, 31, 15, WHITE);
    assert_eq!(v.image_stats().decoded, 1);
    // At DPR 2 the 40 x 40 blue image is chosen: its intrinsic size is 40 / 2 = 20 CSS
    // px, painted as 40 x 40 device px, not 80 x 80.
    let (_e, mut v) = scaled_view(120, 60, 2.0);
    v.load_html(&page(&css), Url::parse("https://example.test/").unwrap());
    let f = v.render();
    assert_eq!((f.width, f.height), (240, 120));
    assert_px(&f, 30, 30, BLUE);
    assert_px(&f, 59, 59, BLUE);
    assert_px(&f, 61, 30, WHITE);
    assert_px(&f, 30, 61, WHITE);
    assert_eq!(v.image_stats().decoded, 1);
}

fn close(a: [u8; 4], b: [u8; 4]) -> bool {
    a.iter()
        .zip(b)
        .all(|(x, y)| (i32::from(*x) - i32::from(y)).abs() <= 2)
}

#[test]
fn image_set_in_content_and_list_style_image() {
    let red = solid(12, 12, RED);
    let blue = solid(24, 24, BLUE);
    for (scale, want, other) in [(1.0f32, RED, BLUE), (2.0, BLUE, RED)] {
        let css = format!(
            "#gen::before {{ content: image-set({red} 1x, {blue} 2x); display: block; \
             width: 12px; height: 12px }}\
             li {{ margin: 0 0 0 24px; list-style-image: image-set({red} 1x, {blue} 2x); \
             line-height: 12px; font-size: 12px }}"
        );
        let html = format!(
            "<!DOCTYPE html><style>body{{margin:0}}{css}</style>\
             <div id=gen></div><ul><li>x</li></ul>"
        );
        let (_e, mut v) = if scale == 1.0 {
            view(120, 60)
        } else {
            scaled_view(120, 60, scale)
        };
        v.load_html(&html, Url::parse("https://example.test/").unwrap());
        let f = v.render();
        let (mut found, mut wrong) = (false, false);
        for y in 0..f.height {
            for x in 0..f.width {
                let p = px(&f, x, y);
                if close(p, want) {
                    found = true;
                }
                if close(p, other) {
                    wrong = true;
                }
            }
        }
        assert!(found, "the chosen image is painted at {scale}x");
        assert!(!wrong, "another candidate is not painted at {scale}x");
        assert_eq!(v.image_stats().decoded, 1, "one candidate is loaded");
    }
}

#[test]
fn cursor_candidates_use_loaded_images_and_clamp_hotspots() {
    use lodestone::{Cursor, InputEvent, ViewEvent};
    let (mut v, _) = render(&format!(
        "cursor:{} 1 1, {} 8 -1, crosshair",
        solid(129, 2, RED),
        solid(3, 2, GREEN)
    ));
    v.send_input(InputEvent::PointerMove { x: 20., y: 20. });
    assert!(v.drain_events().iter().any(|e| matches!(
        e,
        ViewEvent::CursorChanged {
            cursor: Cursor::Crosshair
        }
    )));
    let bitmap = v.cursor_image().unwrap();
    assert_eq!(
        (bitmap.width, bitmap.height, bitmap.hotspot),
        (3, 2, (2, 0))
    );
    assert_eq!(bitmap.rgba, GREEN.repeat(6));
    v.send_input(InputEvent::PointerLeave);
    assert!(v.cursor_image().is_none());
}
#[test]
fn cursor_loader_obeys_csp() {
    let (_e, mut v) = view(120, 60);
    let html = page(&format!("cursor:{}, pointer", solid(2, 2, RED))).replace(
        "<style>",
        r#"<meta http-equiv=Content-Security-Policy content="img-src 'none'"><style>"#,
    );
    v.load_html(&html, Url::parse("https://example.test/").unwrap());
    v.render();
    v.send_input(lodestone::InputEvent::PointerMove { x: 20., y: 20. });
    assert!(v.cursor_image().is_none());
}

#[test]
fn a_list_image_has_its_natural_size_above_the_baseline() {
    let red = solid(6, 8, RED);
    let blue = solid(12, 16, BLUE);
    let boxes = |css: &str, want: [u8; 4], scale: f32| {
        let html = format!(
            "<!DOCTYPE html><style>body{{margin:0}}ul{{margin:0;padding:0 40px;font:30px sans-serif;\
             color:#0f0;{css}}}</style><ul><li>&nbsp;</li></ul>"
        );
        let (_e, mut v) = scaled_view(120, 60, scale);
        v.load_html(&html, Url::parse("https://example.test/").unwrap());
        let f = v.render();
        let hits: Vec<(u32, u32)> = (0..f.width * f.height)
            .map(|i| (i % f.width, i / f.width))
            .filter(|&(x, y)| close(px(&f, x, y), want))
            .collect();
        let xs = || hits.iter().map(|h| h.0);
        let ys = || hits.iter().map(|h| h.1);
        (
            xs().min().expect("the image is drawn"),
            xs().max().unwrap() + 1,
            ys().max().unwrap() + 1 - ys().min().unwrap(),
        )
    };
    // 7 px beside the content, whatever the size of the font.
    let one = format!("list-style-image:{red}");
    assert_eq!(boxes(&one, RED, 1.0), (27, 33, 8));
    assert_eq!(
        boxes(&format!("{one};direction:rtl"), RED, 1.0),
        (87, 93, 8)
    );
    // The denser image of a set takes the same place.
    let set = format!("list-style-image:image-set({red} 1x, {blue} 2x)");
    assert_eq!(boxes(&set, BLUE, 2.0), (54, 66, 16));
    assert_eq!(boxes(&format!("{one};zoom:2"), RED, 1.0).2, 16);
    // An image that does not load leaves the bullet of the font.
    let missing = "list-style-image:url(data:,)";
    assert_eq!(
        boxes(missing, [0, 255, 0, 255], 1.0),
        boxes("list-style-image:none", [0, 255, 0, 255], 1.0)
    );
}

#[test]
fn density_selected_mask_fetches_just_one_source_and_scales_its_natural_size() {
    let clear = solid(20, 20, [0; 4]);
    let opaque = solid(40, 40, BLUE);
    let css = format!(
        "background:red;mask-image:image-set({clear} 1x,{opaque} 2x);mask-repeat:no-repeat"
    );
    let url = Url::parse("https://example.test/").unwrap();
    let (_e, mut v) = scaled_view(120, 60, 2.);
    v.load_html(&page(&css), url.clone());
    let f = v.render();
    assert_px(&f, 30, 30, RED);
    assert_px(&f, 61, 30, WHITE);
    assert_eq!(v.image_stats().decoded, 1);
    let (_e, mut v) = view(120, 60);
    v.load_html(&page(&css), url.clone());
    assert_px(&v.render(), 15, 15, WHITE);
    assert_eq!(v.image_stats().decoded, 1);
    let (_e, mut v) = view(120, 60);
    v.load_html(
        &page(&format!(
            "background:red;mask-image:image-set({opaque} type('image/unknown'))"
        )),
        url,
    );
    assert_px(&v.render(), 15, 15, WHITE);
    assert_eq!(v.image_stats().decoded, 0);
}

#[test]
fn an_image_in_content_has_its_natural_size() {
    let red = solid(6, 8, RED);
    let blue = solid(12, 16, BLUE);
    // The width of the red (or blue) box, then where the green box after the text begins.
    let measure = |css: &str, scale: f32| {
        let html = format!(
            "<!DOCTYPE html><style>body{{margin:0;font:10px/20px sans-serif}}\
             i{{display:inline-block;width:5px;height:20px;vertical-align:top;background:green}}\
             p{{margin:0}}{css}</style><p><i></i></p>"
        );
        let (_e, mut v) = scaled_view(120, 60, scale);
        v.load_html(&html, Url::parse("https://example.test/").unwrap());
        let f = v.render();
        let width = |c: &[[u8; 4]]| {
            let xs = (0..f.width)
                .filter(|&x| (0..f.height).any(|y| c.iter().any(|c| close(px(&f, x, y), *c))));
            let xs: Vec<u32> = xs.collect();
            (xs.first().copied(), xs.len())
        };
        (width(&[RED, BLUE]).1, width(&[[0, 128, 0, 255]]).0.unwrap())
    };
    let one = |css: &str| {
        measure(
            &format!("p::before{{content:url({}){css}}}", &red[4..red.len() - 1]),
            1.0,
        )
    };
    assert_eq!(one(""), (6, 6));
    // The box of the pseudo-element can have another size; the image keeps its own.
    assert_eq!(one(";width:20px;height:20px"), (6, 6));
    assert_eq!(one(";width:20px;height:20px;display:inline-block"), (6, 20));
    assert_eq!(one(";width:20px;height:20px;display:block"), (6, 0));
    assert_eq!(one(";padding:0 4px;margin-right:3px"), (6, 17));
    assert_eq!(one(";position:absolute"), (6, 0));
    assert_eq!(one(";zoom:2"), (12, 12));
    let two = format!("p::before{{content:{red} {blue}}}");
    assert_eq!(measure(&two, 1.0), (18, 18));
    let alt = format!("p::before{{content:{red} / 'alt'}}");
    assert_eq!(measure(&alt, 1.0), (6, 6));
    // The denser image of a set, in device pixels.
    let set = format!("p::before{{content:image-set({red} 1x, {blue} 2x)}}");
    assert_eq!(measure(&set, 2.0), (12, 12));
    // The item of a flex container, an image that does not load and a replaced element.
    let flex = format!("p{{display:flex}}p::before{{content:{red}}}");
    assert_eq!(measure(&flex, 1.0), (6, 6));
    assert_eq!(measure("p::before{content:url(data:,)}", 1.0), (0, 0));
    // An inside marker is 7 px from the text.
    let inside = format!("p{{display:list-item;list-style:inside {red}}}");
    assert_eq!(measure(&inside, 1.0), (6, 13));
}

#[test]
fn an_element_with_an_image_as_content_is_replaced_and_can_change() {
    let red = solid(6, 8, RED);
    let blue = solid(12, 16, BLUE);
    let (_e, mut v) = view(60, 60);
    v.load_html(
        &format!(
            "<!DOCTYPE html><style>body{{margin:0;line-height:0}}#a{{content:{red}}}\
             #a.b{{content:{blue}}}#a.c{{content:{blue};width:30px;height:20px}}</style>\
             <div id=a>text<b>s</b></div>"
        ),
        Url::parse("https://example.test/").unwrap(),
    );
    let mut extent = |class: &str, want: [u8; 4]| {
        v.mutate(|d| {
            let a = d.element_by_id("a").unwrap();
            d.set_attribute(a, "class", class);
        });
        let f = v.render();
        let n = |along: &dyn Fn(u32) -> [u8; 4]| (0..60).filter(|&i| close(along(i), want)).count();
        (n(&|x| px(&f, x, 2)), n(&|y| px(&f, 2, y)))
    };
    assert_eq!(extent("", RED), (6, 8));
    assert_eq!(extent("b", BLUE), (12, 16));
    assert_eq!(extent("c", BLUE), (30, 20));
    assert_eq!(extent("", RED), (6, 8));
}

#[test]
fn images_between_pixels_are_drawn_on_whole_ones() {
    // Stripes one pixel wide show any mixing of neighbours.
    let stripes = png(4, 4, |x, _| if x % 2 == 0 { RED } else { BLUE });
    let src = format!("data:image/png;base64,{}", base64(&stripes));
    let engine = Engine::new(EngineConfig::default());
    let mut view = engine.create_view(
        ViewConfig {
            width: 40,
            height: 20,
            scale_factor: 1.0,
        },
        Box::new(AllowAll),
    );
    view.load_html(
        &format!(
            "<!DOCTYPE html><style>body{{margin:0}}img,div{{position:absolute;top:2.4px}}\
             div{{left:20.4px;width:4px;height:4px;background:url({src})}}</style>\
             <img src=\"{src}\" style=left:4.4px><div></div>"
        ),
        Url::parse("https://example.test/").unwrap(),
    );
    let f = view.render();
    for left in [4, 20] {
        for (x, want) in [
            (0, WHITE),
            (1, RED),
            (2, BLUE),
            (3, RED),
            (4, BLUE),
            (5, WHITE),
        ] {
            for y in [2, 5] {
                assert_px(&f, left - 1 + x, y, want);
            }
            assert_px(&f, left - 1 + x, 1, WHITE);
            assert_px(&f, left - 1 + x, 6, WHITE);
        }
    }
}

#[test]
fn a_picture_shown_much_smaller_is_averaged() {
    // One column in eight is red: a pixel that stands for eight columns has an eighth of it.
    let stripes = png(128, 128, |x, _| if x % 8 == 3 { RED } else { WHITE });
    let src = format!("data:image/png;base64,{}", base64(&stripes));
    let engine = Engine::new(EngineConfig::default());
    let mut view = engine.create_view(
        ViewConfig {
            width: 80,
            height: 20,
            scale_factor: 1.0,
        },
        Box::new(AllowAll),
    );
    view.load_html(
        &format!(
            "<!DOCTYPE html><style>body{{margin:0}}img,div{{position:absolute;top:0;width:16px;\
             height:16px}}div{{background:url({src}) 0 0/16px 16px}}</style><img src=\"{src}\">\
             <div style=left:20px></div><div style='left:40px;width:32px'></div>"
        ),
        Url::parse("https://example.test/").unwrap(),
    );
    let f = view.render();
    // The first and last column of the picture have no neighbour to mix with.
    for x in (2..14).chain(22..34).chain(42..54).chain(58..70) {
        assert_px(&f, x, 8, [255, 223, 223, 255]);
    }
}

#[test]
fn canvas_url_layer_follows_the_root_background_clip() {
    let tile = solid(10, 10, RED);
    let page = |clip: &str| {
        format!(
            "<!DOCTYPE html><style>html{{margin:0;box-sizing:border-box;width:100px;\
             height:100px;border:10px solid transparent;padding:10px;\
             background-image:{tile};background-size:10px 10px;background-repeat:repeat;\
             background-clip:{clip}}}body{{margin:0}}</style><body></body>"
        )
    };
    let render = |clip: &str| {
        let (_e, mut v) = view(100, 100);
        v.load_html(&page(clip), Url::parse("https://example.test/").unwrap());
        v.render()
    };
    let f = render("border-box");
    assert_px(&f, 5, 5, RED);
    assert_px(&f, 50, 50, RED);
    assert_px(&f, 99, 99, RED);
    let f = render("padding-box");
    assert_px(&f, 5, 5, WHITE);
    assert_px(&f, 15, 15, RED);
    assert_px(&f, 50, 50, RED);
    assert_px(&f, 95, 95, WHITE);
    let f = render("content-box");
    assert_px(&f, 5, 5, WHITE);
    assert_px(&f, 15, 15, WHITE);
    assert_px(&f, 25, 25, RED);
    assert_px(&f, 75, 75, RED);
    assert_px(&f, 85, 85, WHITE);
}
