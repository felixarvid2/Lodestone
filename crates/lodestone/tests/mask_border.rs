//! End to end: `mask-border-*` and `mask-border` nine-slice masks with gradient and `data:` PNG
//! sources, drawn into the mask of the box.

use lodestone::{AllowAll, Engine, EngineConfig, Frame, Url, ViewConfig};

const WHITE: [u8; 4] = [255, 255, 255, 255];
const RED: [u8; 4] = [255, 0, 0, 255];

fn px(f: &Frame, x: u32, y: u32) -> [u8; 4] {
    let i = ((y * f.width + x) * 4) as usize;
    [f.rgba[i], f.rgba[i + 1], f.rgba[i + 2], f.rgba[i + 3]]
}

fn assert_px(f: &Frame, x: u32, y: u32, want: [u8; 4]) {
    let got = px(f, x, y);
    assert!(
        got.iter()
            .zip(want)
            .all(|(a, b)| (i32::from(*a) - i32::from(b)).abs() <= 3),
        "({x}, {y}) is {got:?}, want {want:?}"
    );
}

fn page(style: &str) -> String {
    format!(
        "<!DOCTYPE html><style>body{{margin:0;background:#fff}}\n\
         #b{{width:100px;height:100px;background:red;{style}}}\n\
         </style><div id=b></div>"
    )
}

fn frame(style: &str) -> Frame {
    let engine = Engine::new(EngineConfig::default());
    let mut view = engine.create_view(
        ViewConfig {
            width: 200,
            height: 200,
            scale_factor: 1.0,
        },
        Box::new(AllowAll),
    );
    view.load_html(&page(style), Url::parse("https://example.test/").unwrap());
    view.render()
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

fn data_url(bytes: &[u8]) -> String {
    format!("url(\"data:image/png;base64,{}\")", base64(bytes))
}

const OPAQUE_GRADIENT: &str = "linear-gradient(#000,#000)";

#[test]
fn gradient_mask_border_masks_the_middle_and_keeps_the_edges() {
    let f = frame(&format!(
        "mask-border-source:{OPAQUE_GRADIENT};mask-border-slice:20;mask-border-width:20px"
    ));
    // The nine-slice edges and corners are opaque, the middle (no `fill`) is transparent.
    assert_px(&f, 5, 5, RED);
    assert_px(&f, 5, 50, RED);
    assert_px(&f, 50, 5, RED);
    assert_px(&f, 95, 95, RED);
    assert_px(&f, 50, 50, WHITE);
    assert_px(&f, 25, 50, WHITE);
}

#[test]
fn fill_exposes_the_whole_box_and_shorthand_works() {
    let f = frame(&format!("mask-border:{OPAQUE_GRADIENT} 20 fill / 20px"));
    assert_px(&f, 5, 5, RED);
    assert_px(&f, 50, 50, RED);
    assert_px(&f, 95, 95, RED);
}

#[test]
fn mode_alpha_and_luminance_differ() {
    let alpha = frame("mask-border:linear-gradient(to right,#fff,#000) 0 fill alpha");
    assert_px(&alpha, 5, 50, RED);
    assert_px(&alpha, 95, 50, RED);
    let lum = frame("mask-border:linear-gradient(to right,#fff,#000) 0 fill luminance");
    let near_red = px(&lum, 5, 50);
    assert!(near_red[0] > 240 && near_red[1] < 40, "{near_red:?}");
    let near_white = px(&lum, 95, 50);
    assert!(near_white[1] > 235 && near_white[2] > 235, "{near_white:?}");
}

#[test]
fn png_mask_border_slices_and_fills() {
    let src = data_url(&png(40, 40, |_, _| [255, 255, 255, 255]));
    let f = frame(&format!(
        "mask-border-source:{src};mask-border-slice:10 fill;mask-border-width:10px"
    ));
    assert_px(&f, 5, 5, RED);
    assert_px(&f, 50, 50, RED);
    assert_px(&f, 95, 95, RED);

    // The middle 20 x 20 pixels of the PNG are transparent; with `fill` the middle of the box
    // stays masked out and the outer band is opaque.
    let src = data_url(&png(40, 40, |x, y| {
        if (10..30).contains(&x) && (10..30).contains(&y) {
            [255, 255, 255, 0]
        } else {
            [255, 255, 255, 255]
        }
    }));
    let f = frame(&format!(
        "mask-border-source:{src};mask-border-slice:10 fill;mask-border-width:10px"
    ));
    assert_px(&f, 5, 5, RED);
    assert_px(&f, 50, 5, RED);
    assert_px(&f, 50, 50, WHITE);
    assert_px(&f, 95, 95, RED);
}
