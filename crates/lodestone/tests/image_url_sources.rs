//! End to end: `url()` image sources in `border-image` and `mask-image` (CSS Backgrounds 3 §6,
//! CSS Masking 1 §6): loaded through the image resource map (`data:` URLs, asynchronous `http(s)`
//! with `MockFetcher`), drawn with the nine-slice and mask code, failed loads, CSP and mixed
//! content.

use std::sync::Arc;
use std::time::{Duration, Instant};

use lode_net::MockFetcher;
use lodestone::{
    AllowAll, Destination, Engine, EngineConfig, Fetcher, Frame, Url, View, ViewConfig, ViewEvent,
    ViewServices,
};

const WHITE: [u8; 4] = [255, 255, 255, 255];
const RED: [u8; 4] = [255, 0, 0, 255];
const GREEN: [u8; 4] = [0, 255, 0, 255];
const BLUE: [u8; 4] = [0, 0, 255, 255];
const CYAN: [u8; 4] = [0, 255, 255, 255];
const YELLOW: [u8; 4] = [255, 255, 0, 255];
const MAGENTA: [u8; 4] = [255, 0, 255, 255];
const ORANGE: [u8; 4] = [255, 128, 0, 255];
const PURPLE: [u8; 4] = [128, 0, 128, 255];
const BLACK: [u8; 4] = [0, 0, 0, 255];

fn px(f: &Frame, x: u32, y: u32) -> [u8; 4] {
    let i = ((y * f.width + x) * 4) as usize;
    [f.rgba[i], f.rgba[i + 1], f.rgba[i + 2], f.rgba[i + 3]]
}

fn assert_px(f: &Frame, x: u32, y: u32, want: [u8; 4]) {
    let got = px(f, x, y);
    assert!(
        got.iter()
            .zip(want)
            .all(|(a, b)| (i32::from(*a) - i32::from(b)).abs() <= 16),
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

/// A CSS `url("data:...")` of the PNG bytes.
fn data_url(png: &[u8]) -> String {
    format!("url(\"data:image/png;base64,{}\")", base64(png))
}

/// A 3x3 image whose nine pixels are nine different colours:
/// `red green blue / yellow black magenta / cyan purple orange`.
fn slices() -> String {
    data_url(&png(3, 3, |x, y| match (x, y) {
        (0, 0) => RED,
        (1, 0) => GREEN,
        (2, 0) => BLUE,
        (0, 1) => YELLOW,
        (1, 1) => BLACK,
        (2, 1) => MAGENTA,
        (0, 2) => CYAN,
        (1, 2) => PURPLE,
        _ => ORANGE,
    }))
}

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

/// A 100x60 box at (20, 20) with `style`, on a white 200x200 page.
fn box_page(style: &str) -> String {
    format!(
        "<!DOCTYPE html><style>body{{margin:0;background:#fff}}\n\
         #b{{position:absolute;left:20px;top:20px;width:100px;height:60px;box-sizing:border-box;{style}}}</style>\
         <div id=b></div>"
    )
}

#[test]
fn border_image_url_draws_the_nine_slices() {
    let image = slices();
    let f = render(&box_page(&format!(
        "border:20px solid lime;border-image:{image} 1 / 20px"
    )));
    // The four corners are the four corner pixels, stretched.
    assert_px(&f, 25, 25, RED);
    assert_px(&f, 110, 25, BLUE);
    assert_px(&f, 25, 70, CYAN);
    assert_px(&f, 110, 70, ORANGE);
    // The four edges are the middle pixels of the image's edges.
    assert_px(&f, 70, 30, GREEN);
    assert_px(&f, 30, 50, YELLOW);
    assert_px(&f, 110, 50, MAGENTA);
    assert_px(&f, 70, 70, PURPLE);
    // Without `fill` the middle is not drawn; the border style (green) is not painted either.
    assert_px(&f, 70, 50, WHITE);
    assert_px(&f, 30, 30, RED);
    // Outside the border box nothing is drawn.
    assert_px(&f, 15, 50, WHITE);
    assert_px(&f, 125, 50, WHITE);
    // With `fill` the middle slice is the image's centre pixel.
    let f = render(&box_page(&format!(
        "border:20px solid lime;border-image:{image} 1 fill / 20px"
    )));
    assert_px(&f, 70, 50, BLACK);
    assert_px(&f, 25, 25, RED);
}

#[test]
fn border_image_url_percentage_slices_and_auto_widths() {
    let image = slices();
    // `33.33%` slices of the 3x3 image are 1 px each; `auto` widths are the slice sizes (1 px).
    let f = render(&box_page(&format!(
        "border:1px none;border-image:{image} 33.33% / auto"
    )));
    // The box is at (20, 20)..(120, 80); with a 1 px border area only the corners show:
    // top-left is at (20, 20), the top edge starts at x 21.
    assert_px(&f, 20, 20, RED);
    assert_px(&f, 119, 20, BLUE);
    assert_px(&f, 20, 79, CYAN);
    assert_px(&f, 119, 79, ORANGE);
    assert_px(&f, 70, 50, WHITE);
}

#[test]
fn border_image_url_on_an_inline_fragment() {
    let image = slices();
    let html = format!(
        "<!DOCTYPE html><style>body{{margin:0;background:#fff}}\
         p{{width:300px;margin:0;padding:20px 0 0 20px;font:16px/40px DejaVu Sans}}\
         span{{border:20px solid transparent;border-image:{image} 1 / 20px}}</style>\
         <p><span></span></p>"
    );
    let f = render(&html);
    // The empty inline box is its own 20 px border ring at x 20..60, y about 10..69: the four
    // corners are the image's corners and the sides its middle pixels.
    assert_px(&f, 30, 20, RED);
    assert_px(&f, 50, 20, BLUE);
    assert_px(&f, 30, 60, CYAN);
    assert_px(&f, 50, 60, ORANGE);
    assert_px(&f, 30, 39, YELLOW);
    assert_px(&f, 50, 39, MAGENTA);
    // The border style is transparent, not painted.
    assert_px(&f, 10, 39, WHITE);
}

#[test]
fn mask_image_url_uses_alpha() {
    // A 2x1 image: opaque black on the left, fully transparent on the right.
    let left_opaque = data_url(&png(2, 1, |x, _| {
        if x == 0 { [0, 0, 0, 255] } else { [0, 0, 0, 0] }
    }));
    let page = |style: &str| {
        format!(
            "<!DOCTYPE html><style>body{{margin:0;background:#fff}}\n\
             #b{{width:100px;height:100px;background:red;{style}}}</style><div id=b></div>"
        )
    };
    let f = render(&page(&format!(
        "mask-image:{left_opaque};mask-size:100px 100px;mask-repeat:no-repeat"
    )));
    // Alpha (the default for an image, also with `match-source`): the left half shows the box.
    assert_px(&f, 10, 50, RED);
    assert_px(&f, 90, 50, WHITE);
    // The mask still multiplies the whole box, outside is the page.
    assert_px(&f, 150, 50, WHITE);
}

#[test]
fn mask_image_url_uses_luminance() {
    // A 2x1 opaque image: white on the left, black on the right.
    let luma = data_url(&png(2, 1, |x, _| if x == 0 { WHITE } else { BLACK }));
    let page = format!(
        "<!DOCTYPE html><style>body{{margin:0;background:#fff}}\n\
         #b{{width:100px;height:100px;background:red;\
         mask-mode:luminance;mask-image:{luma};mask-size:100px 100px;mask-repeat:no-repeat}}\
         </style><div id=b></div>"
    );
    let f = render(&page);
    assert_px(&f, 10, 50, RED);
    assert_px(&f, 90, 50, WHITE);
    // Without `mask-mode: luminance` the alpha of the same opaque image shows the whole box.
    let page = page.replace("mask-mode:luminance;", "");
    let f = render(&page);
    assert_px(&f, 90, 50, RED);
}

#[test]
fn failed_image_urls_draw_nothing() {
    let bad = "url(\"data:image/png;base64,AAAA\")";
    // A failed `border-image` source is `none`: with `border-style: none` no border paints.
    let f = render(&box_page(&format!(
        "border-width:20px;border-style:none;box-sizing:border-box;border-image:{bad} 1 / 20px"
    )));
    assert_px(&f, 25, 25, WHITE);
    assert_px(&f, 70, 50, WHITE);
    assert_px(&f, 25, 70, WHITE);
    // With a painted border style, the failed image leaves the border style showing.
    let f = render(&box_page(&format!(
        "border:20px solid lime;border-image:{bad} 1 / 20px"
    )));
    assert_px(&f, 25, 25, GREEN);
    // A failed `mask-image` layer is transparent black: the box is not drawn.
    let page = format!(
        "<!DOCTYPE html><style>body{{margin:0;background:#fff}}\n\
         #b{{width:100px;height:100px;background:red;mask-image:{bad}}}</style><div id=b></div>"
    );
    let f = render(&page);
    assert_px(&f, 10, 50, WHITE);
    assert_px(&f, 50, 50, WHITE);
}

/// Pumps until `done` holds (5 s at most).
fn pump_until(v: &mut View, mut done: impl FnMut(&View) -> bool) {
    let end = Instant::now() + Duration::from_secs(5);
    while Instant::now() < end {
        v.pump(Instant::now());
        if done(v) {
            return;
        }
        std::thread::sleep(Duration::from_millis(2));
    }
    panic!("timed out");
}

fn view_with_fetcher(fetcher: Option<Arc<dyn Fetcher>>) -> View {
    let engine = Engine::new(EngineConfig::default());
    engine.create_view_with(
        ViewConfig {
            width: 200,
            height: 220,
            scale_factor: 1.0,
        },
        ViewServices {
            delegate: Box::new(AllowAll),
            fetcher,
            policy: None,
        },
    )
}

#[test]
fn http_border_and_mask_urls_load_asynchronously_and_restyle() {
    let border = png(3, 3, |x, y| match (x, y) {
        (0, 0) => RED,
        (1, 0) => GREEN,
        (2, 0) => BLUE,
        (0, 1) => YELLOW,
        (1, 1) => BLACK,
        (2, 1) => MAGENTA,
        (0, 2) => CYAN,
        (1, 2) => PURPLE,
        _ => ORANGE,
    });
    let mask = png(
        2,
        1,
        |x, _| {
            if x == 0 { [0, 0, 0, 255] } else { [0, 0, 0, 0] }
        },
    );
    let fetcher = Arc::new(MockFetcher::new());
    // The page is https, so the `http:` references are upgraded to `https:` (mixed content).
    fetcher.respond(
        "https://example.test/border.png",
        200,
        &[("Content-Type", "image/png")],
        &border,
    );
    fetcher.respond(
        "https://cdn.test/mask.png",
        200,
        &[("Content-Type", "image/png")],
        &mask,
    );
    let mut v = view_with_fetcher(Some(fetcher.clone()));
    v.load_html(
        "<!DOCTYPE html><style>body{margin:0;background:#fff}\n\
         #b{position:absolute;left:0;top:0;width:60px;height:60px;border-width:20px;\
         border-style:none;box-sizing:border-box;\
         border-image:url(http://example.test/border.png) 1 / 20px}\n\
         #m{position:absolute;left:0;top:100px;width:100px;height:100px;background:red;\
         mask-image:url(http://cdn.test/mask.png);mask-size:100px 100px;mask-repeat:no-repeat}\
         </style><div id=b></div><div id=m></div>",
        Url::parse("https://example.test/").unwrap(),
    );
    // Pending: the box has no border image (treated as `none`) and no mask coverage yet.
    let before = v.render();
    assert_px(&before, 5, 5, WHITE);
    assert_px(&before, 25, 150, WHITE);
    assert!(
        v.pending_subresources() >= 2,
        "{}",
        v.pending_subresources()
    );

    pump_until(&mut v, |v| v.pending_subresources() == 0);
    let after = v.render();
    // Border image: 60x60 box at (0, 0), 20 px slices: corners and edges from the 3x3 image.
    assert_px(&after, 5, 5, RED);
    assert_px(&after, 55, 5, BLUE);
    assert_px(&after, 5, 55, CYAN);
    assert_px(&after, 55, 55, ORANGE);
    assert_px(&after, 30, 10, GREEN);
    assert_px(&after, 10, 30, YELLOW);
    assert_px(&after, 50, 30, MAGENTA);
    assert_px(&after, 30, 50, PURPLE);
    // Mask image: the red box shows only its left half.
    assert_px(&after, 25, 150, RED);
    assert_px(&after, 75, 150, WHITE);
    // The requests went to the upgraded https URLs.
    let calls: Vec<String> = fetcher.calls().iter().map(|c| c.url.to_string()).collect();
    assert!(
        calls.iter().any(|u| u == "https://example.test/border.png"),
        "{calls:?}"
    );
    assert!(
        calls.iter().any(|u| u == "https://cdn.test/mask.png"),
        "{calls:?}"
    );
    assert!(!calls.iter().any(|u| u.starts_with("http://")), "{calls:?}");
}

#[test]
fn csp_img_src_none_blocks_border_and_mask_urls() {
    let image = slices();
    let html = format!(
        "<!DOCTYPE html><html><head>\
         <meta http-equiv=\"Content-Security-Policy\" content=\"img-src 'none'\"></head>\
         <body style=\"margin:0;background:#fff\"><style>\n\
         #b{{position:absolute;left:0;top:0;width:60px;height:60px;border-width:20px;\
         border-style:none;box-sizing:border-box;border-image:{image} 1 / 20px}}\n\
         #m{{position:absolute;left:0;top:100px;width:100px;height:100px;background:red;\
         mask-image:{image}}}\
         </style><div id=b></div><div id=m></div></body></html>"
    );
    let mut v = view_with_fetcher(None);
    v.load_html(&html, Url::parse("https://example.test/").unwrap());
    pump_until(&mut v, |v| v.pending_subresources() == 0);
    let blocked: Vec<String> = v
        .drain_events()
        .iter()
        .filter_map(|e| match e {
            ViewEvent::ResourceBlocked {
                url, destination, ..
            } if *destination == Destination::Image => Some(url.to_string()),
            _ => None,
        })
        .collect();
    // The border image and the mask share one URL, so there is one resource and one block.
    assert_eq!(blocked.len(), 1, "{blocked:?}");
    let f = v.render();
    // Blocked: the border image draws nothing and the mask hides its box.
    assert_px(&f, 5, 5, WHITE);
    assert_px(&f, 30, 10, WHITE);
    assert_px(&f, 25, 150, WHITE);
}

#[test]
fn mask_url_honours_origin_clip_size_position_and_shorthand() {
    let tile = data_url(&png(1, 1, |_, _| BLACK));
    let page = |style: &str| {
        format!(
            "<!DOCTYPE html><style>body{{margin:0;background:#fff}}\n\
             #b{{box-sizing:border-box;width:100px;height:100px;padding:20px;\
             background:red;{style}}}</style><div id=b></div>"
        )
    };
    let longhand = format!(
        "mask-image:{tile};mask-origin:content-box;mask-clip:content-box;\
         mask-size:20px 20px;mask-position:20px 20px;mask-repeat:no-repeat"
    );
    let shorthand = format!("mask:{tile} 20px 20px / 20px 20px no-repeat content-box");
    let a = render(&page(&longhand));
    let b = render(&page(&shorthand));
    assert_eq!(a.rgba, b.rgba);
    // The tile is placed 20 px from the content box's origin and is 20 x 20; `mask-clip:
    // content-box` hides the padding.
    assert_px(&a, 10, 10, WHITE);
    assert_px(&a, 30, 30, WHITE);
    assert_px(&a, 50, 50, RED);
    assert_px(&a, 70, 70, WHITE);
}

#[test]
fn mask_url_layers_compose_with_composites() {
    let left = data_url(&png(2, 1, |x, _| if x == 0 { BLACK } else { [0, 0, 0, 0] }));
    let top = data_url(&png(1, 2, |_, y| if y == 0 { BLACK } else { [0, 0, 0, 0] }));
    let page = |style: &str| {
        format!(
            "<!DOCTYPE html><style>body{{margin:0;background:#fff}}\n\
             #b{{width:100px;height:100px;background:red;{style}}}</style><div id=b></div>"
        )
    };
    let base = format!(
        "mask-image:{left},{top};mask-size:100px 100px;mask-repeat:no-repeat;\
         mask-composite:"
    );
    let f = render(&page(&format!("{base}intersect,add")));
    assert_px(&f, 25, 25, RED);
    assert_px(&f, 75, 25, WHITE);
    assert_px(&f, 25, 75, WHITE);
    assert_px(&f, 75, 75, WHITE);
    let f = render(&page(&format!("{base}subtract,add")));
    assert_px(&f, 25, 25, WHITE);
    assert_px(&f, 25, 75, RED);
    assert_px(&f, 75, 25, WHITE);
    // A `url()` layer composes with a gradient layer too.
    let f = render(&page(&format!(
        "mask-image:{top},linear-gradient(to right,#000 50%,transparent 50%);\
         mask-size:100px 100px;mask-repeat:no-repeat;mask-composite:intersect,add"
    )));
    assert_px(&f, 25, 25, RED);
    assert_px(&f, 75, 25, WHITE);
    assert_px(&f, 25, 75, WHITE);
}

#[test]
fn mask_url_tile_cap_paints_only_the_first_tile() {
    let tile = data_url(&png(1, 1, |_, _| BLACK));
    // 5000 tiles fit the 5000 px wide box; over `MAX_MASK_TILES` (4096) only the first paints.
    let html = format!(
        "<!DOCTYPE html><style>body{{margin:0;background:#fff}}\n\
         #b{{width:5000px;height:100px;background:red;\
         mask-image:{tile};mask-size:1px 1px;mask-repeat:space no-repeat}}\
         </style><div id=b></div>"
    );
    let f = render(&html);
    assert_px(&f, 0, 0, RED);
    assert_px(&f, 50, 50, WHITE);
}

#[test]
fn mask_url_does_not_affect_hit_testing() {
    let left = data_url(&png(2, 1, |x, _| if x == 0 { BLACK } else { [0, 0, 0, 0] }));
    let html = format!(
        "<!DOCTYPE html><style>body{{margin:0;background:#fff}}\n\
         #b{{position:absolute;left:0;top:0;width:100px;height:100px;background:red;\
         mask-image:{left};mask-size:100px 100px;mask-repeat:no-repeat}}\
         </style><div id=b></div>"
    );
    let mut v = view_with_fetcher(None);
    v.load_html(&html, Url::parse("https://example.test/").unwrap());
    let hit = |x, y| v.hit_test(x, y).map(|h| h.id.unwrap_or(h.tag));
    assert_eq!(hit(25.0, 50.0).as_deref(), Some("b"));
    // CSS Masking 1 §6.1: the transparent half is still part of the box.
    assert_eq!(hit(75.0, 50.0).as_deref(), Some("b"));
}
