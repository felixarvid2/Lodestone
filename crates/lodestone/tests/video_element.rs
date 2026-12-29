//! `<video>` in layout and painting (HTML §4.8.6): a replaced box with the intrinsic size from
//! its `width` / `height` attributes (default 300 x 150), a decoded `poster` image fitted into
//! the content box or a transparent box, and child sources / fallback content not laid out.

use lodestone::{AllowAll, Engine, EngineConfig, Frame, Url, View, ViewConfig};

const WHITE: [u8; 4] = [255, 255, 255, 255];
const RED: [u8; 4] = [255, 0, 0, 255];
const GREEN: [u8; 4] = [0, 255, 0, 255];
const BLUE: [u8; 4] = [0, 0, 255, 255];

fn px(f: &Frame, x: u32, y: u32) -> [u8; 4] {
    let i = ((y * f.width + x) * 4) as usize;
    [f.rgba[i], f.rgba[i + 1], f.rgba[i + 2], f.rgba[i + 3]]
}

fn render(html: &str) -> Frame {
    let engine = Engine::new(EngineConfig::default());
    let mut view: View = engine.create_view(
        ViewConfig {
            width: 400,
            height: 300,
            scale_factor: 1.0,
        },
        Box::new(AllowAll),
    );
    view.load_html(html, Url::parse("https://example.test/").unwrap());
    view.render()
}

/// An RGBA PNG of `w` x `h` where `color(x, y)` gives each pixel.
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

fn data_url(png: &[u8]) -> String {
    format!("data:image/png;base64,{}", base64(png))
}

#[test]
fn a_video_is_a_transparent_replaced_box_without_fallback_content() {
    // The body is blue. A block video paints nothing itself (neither its fallback text nor its
    // background), takes the default 300 x 150 intrinsic size, and the red sibling comes after.
    let f = render(
        "<!DOCTYPE html><style>html,body{margin:0;background:#00f}</style>\
         <video style='display:block'>fallback text</video>\
         <div style='width:10px;height:10px;background:#f00'></div>",
    );
    assert_eq!(px(&f, 10, 10), BLUE);
    assert_eq!(px(&f, 5, 145), BLUE);
    assert_eq!(px(&f, 5, 155), RED);
    assert_eq!(px(&f, 310, 10), BLUE);
    assert_eq!(
        f.rgba
            .chunks_exact(4)
            .filter(|p| *p != BLUE && *p != RED)
            .count(),
        0,
        "no fallback text is painted"
    );

    // An inline video is an atomic inline replaced box as well: its fallback is not on the line.
    let f = render(
        "<!DOCTYPE html><style>html,body{margin:0;background:#fff}</style>\
         <video>fallback</video>",
    );
    assert_eq!(
        f.rgba.chunks_exact(4).filter(|p| *p != WHITE).count(),
        0,
        "no fallback text is painted inline"
    );
}

#[test]
fn video_attributes_and_css_size_the_box() {
    // `width` and `height` attributes are presentational hints and give the intrinsic size.
    let f = render(
        "<!DOCTYPE html><style>html,body{margin:0;background:#00f}</style>\
         <video width=40 height=20 style='display:block;background:#0f0'></video>",
    );
    assert_eq!(px(&f, 39, 19), GREEN);
    assert_eq!(px(&f, 45, 10), BLUE);
    assert_eq!(px(&f, 5, 25), BLUE);

    // HTML non-negative integer parsing also feeds the intrinsic size: a height of `+30` with a
    // width hint is 60 x 30 by the 2:1 ratio.
    let f = render(
        "<!DOCTYPE html><style>html,body{margin:0;background:#00f}</style>\
         <video width=' 60px ' height='+30' style='display:block;background:#0f0'></video>",
    );
    assert_eq!(px(&f, 59, 29), GREEN);
    assert_eq!(px(&f, 65, 10), BLUE);
    assert_eq!(px(&f, 5, 35), BLUE);

    // A lone CSS width keeps the default 300 x 150 ratio; `aspect-ratio` overrides it and
    // `max-width` clamps the width before the ratio gives the height.
    let f = render(
        "<!DOCTYPE html><style>html,body{margin:0;background:#00f}</style>\
         <video style='display:block;width:80px;background:#0f0'></video>",
    );
    assert_eq!(px(&f, 79, 39), GREEN);
    assert_eq!(px(&f, 5, 45), BLUE);
    let f = render(
        "<!DOCTYPE html><style>html,body{margin:0;background:#00f}</style>\
         <video style='display:block;width:80px;aspect-ratio:1;background:#0f0'></video>",
    );
    assert_eq!(px(&f, 79, 79), GREEN);
    assert_eq!(px(&f, 5, 85), BLUE);
    let f = render(
        "<!DOCTYPE html><style>html,body{margin:0;background:#00f}</style>\
         <video width=100 height=50 \
           style='display:block;width:200px;height:auto;max-width:100px;background:#0f0'>\
         </video>",
    );
    assert_eq!(px(&f, 99, 49), GREEN);
    assert_eq!(px(&f, 105, 10), BLUE);
    assert_eq!(px(&f, 5, 55), BLUE);
}

#[test]
fn a_video_poster_is_painted_with_object_fit_contain() {
    // 20 x 10, red on the left half and blue on the right. An `<img>` loads the URL so the
    // poster can reuse the decoded image (posters do not start a request of their own).
    let poster = data_url(&png(20, 10, |x, _| if x < 10 { RED } else { BLUE }));
    // `object-fit: contain` (the UA rule for video) fits it in 100 x 50 at y 25..75, with each
    // half 50 px wide; the rest of the 100 x 100 box shows the video's background.
    let f = render(&format!(
        "<!DOCTYPE html><style>html,body{{margin:0;background:#fff}}video{{display:block}}</style>\
         <img src=\"{poster}\" style='display:none'>\
         <video poster=\"{poster}\" style='width:100px;height:100px;background:#0f0'></video>"
    ));
    assert_eq!(px(&f, 25, 50), RED);
    assert_eq!(px(&f, 75, 50), BLUE);
    assert_eq!(px(&f, 50, 10), GREEN);
    assert_eq!(px(&f, 50, 90), GREEN);
    assert_eq!(px(&f, 110, 10), WHITE);

    // The poster does not change the intrinsic size: the box is still the default 300 x 150.
    let f = render(&format!(
        "<!DOCTYPE html><style>html,body{{margin:0;background:#fff}}video{{display:block}}</style>\
         <img src=\"{poster}\" style='display:none'>\
         <video poster=\"{poster}\" style='background:#0f0'></video>\
         <div style='width:10px;height:10px;background:#f00'></div>"
    ));
    assert_eq!(px(&f, 75, 75), RED);
    assert_eq!(px(&f, 225, 75), BLUE);
    assert_eq!(px(&f, 305, 10), WHITE);
    assert_eq!(px(&f, 5, 155), RED);
}

#[test]
fn video_children_and_display_contents_are_not_laid_out() {
    // A block video with a block fallback: the fallback is not laid out or painted and does
    // not size the box.
    let f = render(
        "<!DOCTYPE html><style>html,body{margin:0;background:#fff}</style>\
         <video style='display:block;width:100px;height:60px'>\
           <div style='width:100px;height:60px;background:#0f0'></div></video>\
         <div style='width:100px;height:20px;background:#f00'></div>",
    );
    assert_eq!(px(&f, 10, 10), WHITE);
    assert_eq!(px(&f, 10, 65), RED);
    assert_eq!(f.rgba.chunks_exact(4).filter(|p| *p == GREEN).count(), 0);

    // `<source>` children and an `src` URL do not lay out or fetch.
    let f = render(
        "<!DOCTYPE html><style>html,body{margin:0;background:#fff}</style>\
         <video style='display:block;width:40px;height:20px'>\
           <source src='https://blocked.test/a.mp4'><p>fallback</p></video>",
    );
    assert_eq!(px(&f, 10, 10), WHITE);
    assert_eq!(f.rgba.chunks_exact(4).filter(|p| *p != WHITE).count(), 0);

    // CSS Display 3 §2.5.1: `display: contents` on a replaced element has no box and does not
    // promote its children.
    let f = render(
        "<!DOCTYPE html><style>html,body{margin:0;background:#fff}</style>\
         <video style='display:contents'>\
           <div style='width:10px;height:10px;background:#0f0'></div></video>",
    );
    assert_eq!(f.rgba.chunks_exact(4).filter(|p| *p != WHITE).count(), 0);
}

#[test]
fn an_unloaded_video_poster_leaves_the_box_transparent() {
    // No image is loaded for the poster URL, so nothing is painted inside the box.
    let f = render(
        "<!DOCTYPE html><style>html,body{margin:0;background:#00f}</style>\
         <video poster='https://blocked.test/p.png' style='display:block'></video>\
         <div style='width:10px;height:10px;background:#f00'></div>",
    );
    assert_eq!(px(&f, 10, 10), BLUE);
    assert_eq!(px(&f, 5, 145), BLUE);
    assert_eq!(px(&f, 5, 155), RED);
}
