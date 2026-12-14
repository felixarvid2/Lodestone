//! End to end: `image-orientation: from-image | none` (CSS Images 3 §5.2) for an `<img>` with an
//! EXIF-rotated JPEG built in the test. `from-image` (the initial value) paints the upright
//! image at the upright natural size; `none` paints the pixels and the intrinsic size as stored
//! in the file, so a 90° orientation swaps the width and the height.

use image::codecs::jpeg::JpegEncoder;
use image::{ExtendedColorType, ImageEncoder, Rgba, RgbaImage};
use lodestone::{AllowAll, Engine, EngineConfig, Frame, Url, ViewConfig};

const RED: [u8; 4] = [255, 0, 0, 255];
const BLUE: [u8; 4] = [0, 0, 255, 255];

fn px(f: &Frame, x: u32, y: u32) -> [u8; 4] {
    let i = ((y * f.width + x) * 4) as usize;
    [f.rgba[i], f.rgba[i + 1], f.rgba[i + 2], f.rgba[i + 3]]
}

fn near(a: [u8; 4], b: [u8; 4], tol: i32) -> bool {
    a.iter()
        .zip(b)
        .all(|(x, y)| (i32::from(*x) - i32::from(y)).abs() <= tol)
}

#[track_caller]
fn assert_px(f: &Frame, x: u32, y: u32, want: [u8; 4]) {
    let got = px(f, x, y);
    assert!(near(got, want, 16), "({x}, {y}) is {got:?}, want {want:?}");
}

/// A big-endian TIFF/EXIF chunk with one IFD0 entry: the orientation tag 0x0112 set to
/// `orientation` (an EXIF value).
fn exif(orientation: u16) -> Vec<u8> {
    let mut v = Vec::new();
    v.extend_from_slice(b"MM\x00\x2A");
    v.extend_from_slice(&8u32.to_be_bytes());
    v.extend_from_slice(&1u16.to_be_bytes());
    v.extend_from_slice(&0x0112u16.to_be_bytes());
    v.extend_from_slice(&3u16.to_be_bytes());
    v.extend_from_slice(&1u32.to_be_bytes());
    v.extend_from_slice(&orientation.to_be_bytes());
    v.extend_from_slice(&[0, 0]);
    v.extend_from_slice(&0u32.to_be_bytes());
    v
}

/// A 16 x 8 JPEG as stored in the file: the left half red and the right half blue, with the
/// EXIF orientation `orientation` (`None` for no EXIF chunk).
fn jpeg(orientation: Option<u16>) -> Vec<u8> {
    let img = RgbaImage::from_fn(16, 8, |x, _| Rgba(if x < 8 { RED } else { BLUE }));
    let rgb = image::DynamicImage::ImageRgba8(img).to_rgb8();
    let mut out = Vec::new();
    let mut enc = JpegEncoder::new_with_quality(&mut out, 100);
    if let Some(o) = orientation {
        enc.set_exif_metadata(exif(o)).unwrap();
    }
    enc.write_image(&rgb, 16, 8, ExtendedColorType::Rgb8)
        .unwrap();
    out
}

/// The same 16 x 8 JPEG with the EXIF orientation 6 (a 90° clockwise turn).
fn rotated_jpeg() -> Vec<u8> {
    jpeg(Some(6))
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

fn render_html(body: &str, w: u32, h: u32) -> Frame {
    let engine = Engine::new(EngineConfig::default());
    let mut view = engine.create_view(
        ViewConfig {
            width: w,
            height: h,
            scale_factor: 1.0,
        },
        Box::new(AllowAll),
    );
    view.load_html(
        &format!(
            "<!DOCTYPE html><style>body{{margin:0;background:#fff}}img{{display:block}}</style>{body}"
        ),
        Url::parse("https://example.test/").unwrap(),
    );
    view.render()
}

#[test]
fn from_image_is_the_default_and_paints_the_upright_image() {
    // The upright image is 8 x 16: the stored left half (red) is its top half.
    let url = format!("data:image/jpeg;base64,{}", base64(&rotated_jpeg()));
    let f = render_html(&format!("<img src=\"{url}\">"), 40, 40);
    assert_px(&f, 0, 0, RED);
    assert_px(&f, 7, 2, RED);
    assert_px(&f, 7, 13, BLUE);
    assert_px(&f, 0, 15, BLUE);
    // Outside the 8 x 16 image: the white page.
    assert_px(&f, 9, 0, [255, 255, 255, 255]);
    assert_px(&f, 0, 17, [255, 255, 255, 255]);
}

#[test]
fn none_paints_the_pixels_and_intrinsic_size_as_stored() {
    let url = format!("data:image/jpeg;base64,{}", base64(&rotated_jpeg()));
    let f = render_html(
        &format!("<style>img{{image-orientation:none}}</style><img src=\"{url}\">"),
        40,
        40,
    );
    // The file is 16 x 8: the left half red and the right half blue.
    assert_px(&f, 0, 0, RED);
    assert_px(&f, 2, 7, RED);
    assert_px(&f, 13, 0, BLUE);
    assert_px(&f, 15, 7, BLUE);
    assert_px(&f, 0, 9, [255, 255, 255, 255]);
    assert_px(&f, 17, 0, [255, 255, 255, 255]);
    // A lone width takes the stored ratio, 2:1, so 8 px wide is 4 px tall.
    let f = render_html(
        &format!("<style>img{{image-orientation:none;width:8px}}</style><img src=\"{url}\">"),
        40,
        40,
    );
    assert_px(&f, 0, 0, RED);
    assert_px(&f, 7, 3, BLUE);
    assert_px(&f, 0, 5, [255, 255, 255, 255]);
    // The inherited value reaches an image inside a `div`.
    let f = render_html(
        &format!(
            "<style>body>:first-child{{image-orientation:none}}</style><div><img src=\"{url}\"></div>"
        ),
        40,
        40,
    );
    assert_px(&f, 13, 0, BLUE);
    assert_px(&f, 0, 9, [255, 255, 255, 255]);
}

#[test]
fn none_still_paints_an_image_without_an_exif_orientation() {
    // No EXIF chunk: the file is the image, 16 x 8, and `none` neither rotates nor breaks it.
    let url = format!("data:image/jpeg;base64,{}", base64(&jpeg(None)));
    let f = render_html(
        &format!("<style>img{{image-orientation:none}}</style><img src=\"{url}\">"),
        40,
        40,
    );
    assert_px(&f, 0, 0, RED);
    assert_px(&f, 15, 0, BLUE);
    assert_px(&f, 0, 7, RED);
    assert_px(&f, 15, 7, BLUE);
    assert_px(&f, 0, 9, [255, 255, 255, 255]);
    // `from-image` also shows the file, since there is nothing to apply.
    let f = render_html(&format!("<img src=\"{url}\">"), 40, 40);
    assert_px(&f, 15, 0, BLUE);
    assert_px(&f, 0, 9, [255, 255, 255, 255]);
}
