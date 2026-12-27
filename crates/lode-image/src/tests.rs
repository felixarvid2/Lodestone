use super::*;
use image::codecs::jpeg::JpegEncoder;
use image::codecs::png::PngEncoder;
use image::codecs::webp::WebPEncoder;
use image::{ExtendedColorType, ImageEncoder, Rgba, RgbaImage};

fn solid(w: u32, h: u32, px: [u8; 4]) -> RgbaImage {
    RgbaImage::from_pixel(w, h, Rgba(px))
}

fn png(img: &RgbaImage) -> Vec<u8> {
    let mut out = Vec::new();
    PngEncoder::new(&mut out)
        .write_image(img, img.width(), img.height(), ExtendedColorType::Rgba8)
        .unwrap();
    out
}

/// The palette of the GIFs built by the tests: 0 red, 1 blue, 2 green, 3 black (used for
/// transparent pixels).
const GIF_PALETTE: &[u8] = &[255, 0, 0, 0, 0, 255, 0, 128, 0, 0, 0, 0];

/// One frame of an indexed GIF: `w` x `h` palette `pixels` at (`left`, `top`) of a larger
/// canvas, with `dispose`, a delay in centiseconds and no transparent index.
fn gif_frame(
    w: u16,
    h: u16,
    pixels: Vec<u8>,
    left: u16,
    top: u16,
    dispose: gif::DisposalMethod,
    centiseconds: u16,
) -> gif::Frame<'static> {
    let mut f = gif::Frame::from_indexed_pixels(w, h, pixels, None);
    f.left = left;
    f.top = top;
    f.dispose = dispose;
    f.delay = centiseconds;
    f
}

/// [`gif_frame`] whose palette index 3 (black) is transparent.
fn gif_frame_transparent(
    w: u16,
    h: u16,
    pixels: Vec<u8>,
    left: u16,
    top: u16,
    dispose: gif::DisposalMethod,
    centiseconds: u16,
) -> gif::Frame<'static> {
    let mut f = gif::Frame::from_indexed_pixels(w, h, pixels, Some(3));
    f.left = left;
    f.top = top;
    f.dispose = dispose;
    f.delay = centiseconds;
    f
}

/// Encodes `frames` in a `w` x `h` GIF with [`GIF_PALETTE`] and the given loop extension.
fn gif_bytes(w: u16, h: u16, frames: &[gif::Frame], repeat: Option<gif::Repeat>) -> Vec<u8> {
    let mut out = Vec::new();
    {
        let mut enc = gif::Encoder::new(&mut out, w, h, GIF_PALETTE).unwrap();
        if let Some(r) = repeat {
            enc.set_repeat(r).unwrap();
        }
        for f in frames {
            enc.write_frame(f).unwrap();
        }
    }
    out
}

fn pixel(d: &DecodedImage, x: u32, y: u32) -> [u8; 4] {
    let i = ((y * d.width() + x) * 4) as usize;
    d.rgba()[i..i + 4].try_into().unwrap()
}

#[test]
fn png_decodes_with_exact_colours() {
    let mut img = solid(3, 2, [10, 20, 30, 255]);
    img.put_pixel(2, 1, Rgba([200, 100, 50, 255]));
    let d = decode(&png(&img), &ImageLimits::DEFAULT).unwrap();
    assert_eq!((d.width(), d.height()), (3, 2));
    assert_eq!(d.byte_len(), 24);
    assert_eq!(pixel(&d, 0, 0), [10, 20, 30, 255]);
    assert_eq!(pixel(&d, 2, 1), [200, 100, 50, 255]);
}

#[test]
fn alpha_is_premultiplied_and_rounded() {
    let d = decode(
        &png(&solid(1, 1, [255, 100, 0, 128])),
        &ImageLimits::DEFAULT,
    )
    .unwrap();
    assert_eq!(pixel(&d, 0, 0), [128, 50, 0, 128]);
    let d = decode(
        &png(&solid(1, 1, [255, 255, 255, 0])),
        &ImageLimits::DEFAULT,
    )
    .unwrap();
    assert_eq!(pixel(&d, 0, 0), [0, 0, 0, 0]);
}

#[test]
fn jpeg_decodes_close_to_the_source_colour() {
    let img = RgbaImage::from_pixel(16, 16, Rgba([200, 30, 30, 255]));
    let rgb = image::DynamicImage::ImageRgba8(img).to_rgb8();
    let mut out = Vec::new();
    JpegEncoder::new_with_quality(&mut out, 95)
        .write_image(&rgb, 16, 16, ExtendedColorType::Rgb8)
        .unwrap();
    let d = decode(&out, &ImageLimits::DEFAULT).unwrap();
    assert_eq!((d.width(), d.height()), (16, 16));
    let p = pixel(&d, 8, 8);
    assert!(
        p[0].abs_diff(200) < 8 && p[1].abs_diff(30) < 8 && p[3] == 255,
        "{p:?}"
    );
}

#[test]
fn gif_frames_delays_loop_count_and_clock() {
    let frames = vec![
        gif_frame(4, 4, vec![0; 16], 0, 0, gif::DisposalMethod::Keep, 10),
        gif_frame(4, 4, vec![1; 16], 0, 0, gif::DisposalMethod::Keep, 4),
        gif_frame(4, 4, vec![2; 16], 0, 0, gif::DisposalMethod::Keep, 0),
    ];
    let bytes = gif_bytes(4, 4, &frames, Some(gif::Repeat::Finite(1)));
    let d = decode(&bytes, &ImageLimits::DEFAULT).unwrap();
    assert_eq!((d.width(), d.height()), (4, 4));
    assert_eq!(d.frame_count(), 3);
    assert!(d.is_animated());
    // A wire loop count of 1 repeats once: two plays in total, as browsers show it.
    assert_eq!(d.loop_count(), LoopCount::Times(2));
    assert_eq!(d.frame_delay(0), Some(Duration::from_millis(100)));
    assert_eq!(d.frame_delay(1), Some(Duration::from_millis(40)));
    // A delay under 20 ms is 10 ms (a 0 cs and a 1 cs delay).
    assert_eq!(d.frame_delay(2), Some(Duration::from_millis(10)));
    assert_eq!(d.frame_delay(3), None);
    assert_eq!(d.byte_len(), 3 * 4 * 4 * 4);
    // The first frame is what `decode` gave before.
    assert_eq!(d.current_frame(), 0);
    assert_eq!(pixel(&d, 0, 0), [255, 0, 0, 255]);
    assert!(d.set_current_frame(1));
    assert_eq!(pixel(&d, 1, 1), [0, 0, 255, 255]);
    assert!(!d.set_current_frame(1), "same frame: nothing changed");
    assert!(d.set_current_frame(9), "clamped to the last frame");
    assert_eq!(d.current_frame(), 2);
    assert_eq!(pixel(&d, 0, 0), [0, 128, 0, 255]);
    assert!(d.set_current_frame(0));
    assert_eq!(d.current_frame(), 0);
    // The clock: frame at each time and how long until the next change.
    let ms = Duration::from_millis;
    assert_eq!(
        d.animation_frame_at(Duration::ZERO),
        Some((0, Some(ms(100))))
    );
    assert_eq!(d.animation_frame_at(ms(99)), Some((0, Some(ms(1)))));
    assert_eq!(d.animation_frame_at(ms(100)), Some((1, Some(ms(40)))));
    assert_eq!(d.animation_frame_at(ms(139)), Some((1, Some(ms(1)))));
    assert_eq!(d.animation_frame_at(ms(140)), Some((2, Some(ms(10)))));
    assert_eq!(d.animation_frame_at(ms(149)), Some((2, Some(ms(1)))));
    // Loop count 1: a second play starts at 150 ms (one play is 150 ms), then the last frame
    // rests (no further wakeup).
    assert_eq!(d.animation_frame_at(ms(150)), Some((0, Some(ms(100)))));
    assert_eq!(d.animation_frame_at(ms(299)), Some((2, Some(ms(1)))));
    assert_eq!(d.animation_frame_at(ms(300)), Some((2, None)));
    assert_eq!(
        d.animation_frame_at(Duration::from_secs(3600)),
        Some((2, None))
    );
    // A GIF without the loop block plays once (150 ms), then rests on its last frame.
    let once = gif_bytes(4, 4, &frames, None);
    let o = decode(&once, &ImageLimits::DEFAULT).unwrap();
    assert_eq!(o.loop_count(), LoopCount::Times(1));
    assert_eq!(o.animation_frame_at(ms(149)), Some((2, Some(ms(1)))));
    assert_eq!(o.animation_frame_at(ms(150)), Some((2, None)));
    assert_eq!(
        o.animation_frame_at(Duration::from_secs(3600)),
        Some((2, None))
    );
}

#[test]
fn gif_infinite_loop_wraps_and_a_huge_loop_count_is_harmless() {
    let frames = vec![
        gif_frame(4, 4, vec![0; 16], 0, 0, gif::DisposalMethod::Keep, 10),
        gif_frame(4, 4, vec![1; 16], 0, 0, gif::DisposalMethod::Keep, 5),
    ];
    let bytes = gif_bytes(4, 4, &frames, Some(gif::Repeat::Infinite));
    let d = decode(&bytes, &ImageLimits::DEFAULT).unwrap();
    assert_eq!(d.frame_count(), 2);
    assert_eq!(d.loop_count(), LoopCount::Forever);
    let ms = Duration::from_millis;
    assert_eq!(d.animation_frame_at(ms(149)), Some((1, Some(ms(1)))));
    assert_eq!(d.animation_frame_at(ms(150)), Some((0, Some(ms(100)))));
    assert_eq!(
        d.animation_frame_at(Duration::from_secs(3600 * 24)),
        Some((0, Some(ms(100))))
    );
    // A huge finite count (wire 65535 = 65536 plays): saturating arithmetic, still settles on
    // the last frame.
    let bytes = gif_bytes(4, 4, &frames, Some(gif::Repeat::Finite(u16::MAX)));
    let d = decode(&bytes, &ImageLimits::DEFAULT).unwrap();
    assert_eq!(d.loop_count(), LoopCount::Times(65536));
    assert!(matches!(
        d.animation_frame_at(Duration::from_secs(3600 * 24 * 365)),
        Some((1, None))
    ));
    // The frame at 150 ms of each play is frame 0.
    assert_eq!(d.animation_frame_at(ms(150)), Some((0, Some(ms(100)))));
}

#[test]
fn gif_frames_use_disposal_methods() {
    // Frame 1: red screen. Frame 2: blue 2x2 at (1,1), disposed to the background. Frame 3:
    // green 1x1 at (0,0).
    let frames = vec![
        gif_frame(4, 4, vec![0; 16], 0, 0, gif::DisposalMethod::Keep, 10),
        gif_frame(2, 2, vec![1; 4], 1, 1, gif::DisposalMethod::Background, 10),
        gif_frame(1, 1, vec![2], 0, 0, gif::DisposalMethod::Keep, 10),
    ];
    let bytes = gif_bytes(4, 4, &frames, None);
    let d = decode(&bytes, &ImageLimits::DEFAULT).unwrap();
    assert_eq!(d.frame_count(), 3);
    d.set_current_frame(0);
    assert_eq!(pixel(&d, 0, 0), [255, 0, 0, 255]);
    d.set_current_frame(1);
    assert_eq!(pixel(&d, 0, 0), [255, 0, 0, 255]);
    assert_eq!(pixel(&d, 1, 1), [0, 0, 255, 255]);
    assert_eq!(pixel(&d, 2, 2), [0, 0, 255, 255]);
    assert_eq!(pixel(&d, 3, 3), [255, 0, 0, 255]);
    d.set_current_frame(2);
    assert_eq!(pixel(&d, 0, 0), [0, 128, 0, 255]);
    // The blue rectangle was restored to the background, which is transparent here.
    assert_eq!(pixel(&d, 1, 1), [0, 0, 0, 0]);
    assert_eq!(pixel(&d, 0, 1), [255, 0, 0, 255], "kept from frame 1");
    // Disposal `previous`: the frame before the disposed one shows again.
    let frames = vec![
        gif_frame(4, 4, vec![0; 16], 0, 0, gif::DisposalMethod::Keep, 10),
        gif_frame(2, 2, vec![1; 4], 1, 1, gif::DisposalMethod::Previous, 10),
        gif_frame(1, 1, vec![2], 0, 0, gif::DisposalMethod::Keep, 10),
    ];
    let bytes = gif_bytes(4, 4, &frames, None);
    let d = decode(&bytes, &ImageLimits::DEFAULT).unwrap();
    d.set_current_frame(2);
    assert_eq!(pixel(&d, 0, 0), [0, 128, 0, 255]);
    assert_eq!(
        pixel(&d, 1, 1),
        [255, 0, 0, 255],
        "the red screen shows again where frame 2 was"
    );
    // A transparent pixel of a frame shows the screen below it (frame 1 with palette index 3
    // transparent over frame 0).
    let frames = vec![
        gif_frame(4, 4, vec![0; 16], 0, 0, gif::DisposalMethod::Keep, 10),
        gif_frame_transparent(4, 4, vec![3; 16], 0, 0, gif::DisposalMethod::Keep, 10),
    ];
    let bytes = gif_bytes(4, 4, &frames, None);
    let d = decode(&bytes, &ImageLimits::DEFAULT).unwrap();
    d.set_current_frame(1);
    assert_eq!(pixel(&d, 2, 2), [255, 0, 0, 255], "transparent over red");
}

#[test]
fn gif_over_the_frame_or_pixel_budget_is_the_first_frame() {
    // Four 4x4 frames: 64 px over all frames together.
    let frames: Vec<_> = (0..4)
        .map(|i| gif_frame(4, 4, vec![i % 3; 16], 0, 0, gif::DisposalMethod::Keep, 10))
        .collect();
    let bytes = gif_bytes(4, 4, &frames, Some(gif::Repeat::Finite(2)));
    let exact = ImageLimits {
        max_pixels: 64,
        ..ImageLimits::DEFAULT
    };
    let d = decode(&bytes, &exact).unwrap();
    assert_eq!(d.frame_count(), 4);
    assert_eq!(d.loop_count(), LoopCount::Times(3));
    let over = ImageLimits {
        max_pixels: 63,
        ..ImageLimits::DEFAULT
    };
    let d = decode(&bytes, &over).unwrap();
    assert_eq!(d.frame_count(), 1, "cut down to the first frame");
    assert!(!d.is_animated());
    assert_eq!(pixel(&d, 0, 0), [255, 0, 0, 255]);
    assert_eq!(d.loop_count(), LoopCount::Times(1));
    assert_eq!(d.animation_frame_at(Duration::ZERO), None);
    assert_eq!(d.byte_len(), 64);
    // A frame count over MAX_ANIMATION_FRAMES is cut to the first frame; exactly the cap is kept.
    let tiny: Vec<_> = (0..MAX_ANIMATION_FRAMES + 1)
        .map(|_| gif_frame(1, 1, vec![0], 0, 0, gif::DisposalMethod::Keep, 10))
        .collect();
    let bytes = gif_bytes(1, 1, &tiny, None);
    let d = decode(&bytes, &ImageLimits::DEFAULT).unwrap();
    assert_eq!(d.frame_count(), 1);
    let tiny: Vec<_> = tiny
        .into_iter()
        .take(MAX_ANIMATION_FRAMES as usize)
        .collect();
    let bytes = gif_bytes(1, 1, &tiny, None);
    let d = decode(&bytes, &ImageLimits::DEFAULT).unwrap();
    assert_eq!(d.frame_count(), MAX_ANIMATION_FRAMES);
    // A huge declared frame count stops at the cap (the iterator is dropped early): 2048 tiny
    // frames decode in bounded time and give the first frame only.
    let huge: Vec<_> = (0..MAX_ANIMATION_FRAMES * 2)
        .map(|_| gif_frame(1, 1, vec![1], 0, 0, gif::DisposalMethod::Keep, 10))
        .collect();
    let bytes = gif_bytes(1, 1, &huge, None);
    let d = decode(&bytes, &ImageLimits::DEFAULT).unwrap();
    assert_eq!(d.frame_count(), 1);
    assert_eq!(pixel(&d, 0, 0), [0, 0, 255, 255]);
}

#[test]
fn corrupt_and_truncated_animated_gifs_never_panic() {
    let frames = vec![
        gif_frame(4, 4, vec![0; 16], 0, 0, gif::DisposalMethod::Keep, 10),
        gif_frame(4, 4, vec![1; 16], 0, 0, gif::DisposalMethod::Keep, 10),
        gif_frame(2, 2, vec![2; 4], 1, 1, gif::DisposalMethod::Background, 10),
    ];
    let bytes = gif_bytes(4, 4, &frames, Some(gif::Repeat::Finite(3)));
    let d = decode(&bytes, &ImageLimits::DEFAULT).unwrap();
    assert_eq!(d.frame_count(), 3);
    for cut in (0..bytes.len()).step_by(3) {
        if let Ok(d) = decode(&bytes[..cut], &ImageLimits::DEFAULT) {
            assert!((1..=3).contains(&d.frame_count()));
            assert_eq!(pixel(&d, 0, 0), [255, 0, 0, 255]);
        }
    }
    for i in (6..bytes.len()).step_by(7) {
        let mut bad = bytes.clone();
        bad[i] ^= 0x5A;
        if let Ok(d) = decode(&bad, &ImageLimits::DEFAULT) {
            assert!((1..=3).contains(&d.frame_count()));
        }
    }
    assert!(decode(&bytes, &ImageLimits::DEFAULT).is_ok());
    let small = ImageLimits {
        max_encoded_bytes: 8,
        ..ImageLimits::DEFAULT
    };
    assert_eq!(
        decode(&bytes, &small),
        Err(ImageError::EncodedTooLarge { limit: 8 })
    );
}

#[test]
fn gif_loop_extension_walk_is_bounded_and_ignores_lookalikes() {
    let frames = vec![
        gif_frame(4, 4, vec![0; 16], 0, 0, gif::DisposalMethod::Keep, 10),
        gif_frame(4, 4, vec![1; 16], 0, 0, gif::DisposalMethod::Keep, 10),
    ];
    let finite = gif_bytes(4, 4, &frames, Some(gif::Repeat::Finite(7)));
    assert_eq!(gif_loop_extension(&finite), Some(7));
    let forever = gif_bytes(4, 4, &frames, Some(gif::Repeat::Infinite));
    assert_eq!(gif_loop_extension(&forever), Some(0));
    let none = gif_bytes(4, 4, &frames, None);
    assert_eq!(gif_loop_extension(&none), None);
    // Every prefix and many single-byte corruptions end the walk without a panic.
    for cut in 0..finite.len() {
        let _ = gif_loop_extension(&finite[..cut]);
    }
    for i in 0..finite.len() {
        for x in [0x01u8, 0x03, 0x21, 0x2C, 0x80, 0xF7, 0xFF] {
            let mut bad = finite.clone();
            bad[i] ^= x;
            let _ = gif_loop_extension(&bad);
        }
    }
    // A header claiming the largest colour table in a 13-byte file reads nothing past the end.
    let stub = [0x47, 0x49, 0x46, 0x38, 0x39, 0x61, 4, 0, 4, 0, 0xF7, 0, 0];
    assert_eq!(gif_loop_extension(&stub), None);
    assert_eq!(gif_loop_extension(&stub[..10]), None);
    // The NETSCAPE2.0 bytes inside a comment extension or inside pixel sub-blocks are not a
    // loop block.
    let mut comment = b"GIF89a\x04\x00\x04\x00\x81\x00\x00".to_vec();
    comment.extend_from_slice(&[0; 12]);
    comment.extend_from_slice(&[0x21, 0xFE, 16]);
    comment.extend_from_slice(b"NETSCAPE2.0");
    comment.extend_from_slice(&[3, 1, 0, 0, 0, 0, 0x3B]);
    assert_eq!(gif_loop_extension(&comment), None);
    let mut pixels = b"GIF89a\x04\x00\x04\x00\x81\x00\x00".to_vec();
    pixels.extend_from_slice(&[0; 12]);
    pixels.extend_from_slice(&[0x2C]);
    pixels.extend_from_slice(&[0; 8]);
    pixels.extend_from_slice(&[0x00, 2, 16]);
    pixels.extend_from_slice(b"NETSCAPE2.0");
    pixels.extend_from_slice(&[3, 1, 0, 0, 0, 0, 0x3B]);
    assert_eq!(gif_loop_extension(&pixels), None);
}

#[test]
fn webp_lossless_decodes() {
    let mut img = solid(5, 5, [1, 2, 3, 255]);
    img.put_pixel(0, 0, Rgba([250, 251, 252, 255]));
    let mut out = Vec::new();
    WebPEncoder::new_lossless(&mut out)
        .write_image(&img, 5, 5, ExtendedColorType::Rgba8)
        .unwrap();
    let d = decode(&out, &ImageLimits::DEFAULT).unwrap();
    assert_eq!(pixel(&d, 0, 0), [250, 251, 252, 255]);
    assert_eq!(pixel(&d, 4, 4), [1, 2, 3, 255]);
}

fn crc32(data: &[u8]) -> u32 {
    let mut c = 0xFFFF_FFFFu32;
    for &b in data {
        c ^= u32::from(b);
        for _ in 0..8 {
            c = if c & 1 != 0 {
                0xEDB8_8320 ^ (c >> 1)
            } else {
                c >> 1
            };
        }
    }
    !c
}

/// A PNG whose header claims `w` x `h` and that carries no pixel data at all.
fn png_header_only(w: u32, h: u32) -> Vec<u8> {
    let mut v = vec![0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A];
    let mut chunk = b"IHDR".to_vec();
    chunk.extend_from_slice(&w.to_be_bytes());
    chunk.extend_from_slice(&h.to_be_bytes());
    chunk.extend_from_slice(&[8, 6, 0, 0, 0]);
    v.extend_from_slice(&13u32.to_be_bytes());
    v.extend_from_slice(&chunk);
    v.extend_from_slice(&crc32(&chunk).to_be_bytes());
    v
}

#[test]
fn huge_header_is_rejected_before_allocating() {
    let bytes = png_header_only(100_000, 100_000);
    assert!(matches!(
        decode(&bytes, &ImageLimits::DEFAULT),
        Err(ImageError::TooLarge { .. })
    ));
    assert!(matches!(
        probe(&bytes, &ImageLimits::DEFAULT),
        Err(ImageError::TooLarge { .. })
    ));
}

#[test]
fn side_and_pixel_limits_apply_separately() {
    // 6000 x 6000 is within the side limit but over 2^25 px (a real, tiny-when-compressed file).
    let gray = image::GrayImage::new(6000, 6000);
    let mut bytes = Vec::new();
    PngEncoder::new(&mut bytes)
        .write_image(&gray, 6000, 6000, ExtendedColorType::L8)
        .unwrap();
    assert_eq!(
        probe(&bytes, &ImageLimits::DEFAULT),
        Err(ImageError::TooLarge {
            width: 6000,
            height: 6000
        })
    );
    assert!(matches!(
        decode(&bytes, &ImageLimits::DEFAULT),
        Err(ImageError::TooLarge { .. })
    ));
    // One pixel over the side limit.
    assert!(matches!(
        probe(&png_header_only(65536, 1), &ImageLimits::DEFAULT),
        Err(ImageError::TooLarge { .. })
    ));
    // A long strip under it.
    let strip = png(&solid(1, 40000, [0, 0, 0, 255]));
    assert_eq!(probe(&strip, &ImageLimits::DEFAULT), Ok((1, 40000)));
    assert_eq!(
        decode(&strip, &ImageLimits::DEFAULT).unwrap().height(),
        40000
    );
    // A small limit set by the caller (the per-page budget).
    let small = ImageLimits {
        max_pixels: 10,
        ..ImageLimits::DEFAULT
    };
    let ok = png(&solid(3, 3, [0, 0, 0, 255]));
    assert_eq!(probe(&ok, &small), Ok((3, 3)));
    let big = png(&solid(4, 3, [0, 0, 0, 255]));
    assert!(matches!(
        decode(&big, &small),
        Err(ImageError::TooLarge { .. })
    ));
}

#[test]
fn encoded_size_is_limited_first() {
    let bytes = png(&solid(2, 2, [0; 4]));
    let l = ImageLimits {
        max_encoded_bytes: 10,
        ..ImageLimits::DEFAULT
    };
    assert_eq!(
        decode(&bytes, &l),
        Err(ImageError::EncodedTooLarge { limit: 10 })
    );
}

#[test]
fn corrupt_and_truncated_files_are_errors() {
    let good = png(&solid(8, 8, [9, 8, 7, 255]));
    for cut in [0, 1, 7, 8, 20, good.len() / 2, good.len() - 16] {
        let r = decode(&good[..cut], &ImageLimits::DEFAULT);
        assert!(r.is_err(), "truncated at {cut} must fail");
    }
    // A flipped byte in the compressed data: an error or a decode, never a panic.
    let mut bad = good.clone();
    let mid = bad.len() - 20;
    bad[mid] ^= 0xFF;
    let _ = decode(&bad, &ImageLimits::DEFAULT);
    assert!(decode(b"not an image at all", &ImageLimits::DEFAULT).is_err());
    assert_eq!(
        decode(b"", &ImageLimits::DEFAULT),
        Err(ImageError::UnsupportedFormat)
    );
    // JPEG, GIF and WebP magic with no content.
    for magic in [&b"\xFF\xD8\xFF\xE0"[..], b"GIF89a", b"RIFF\0\0\0\0WEBPVP8 "] {
        assert!(decode(magic, &ImageLimits::DEFAULT).is_err());
    }
}

#[test]
fn truncated_core_bmp_and_unsupported_formats_fail() {
    let bmp = b"BM\x1a\0\0\0\0\0\0\0\x1a\0\0\0\x0c\0\0\0\x01\0\x01\0\x01\0\x18\0\0\0\xff";
    assert!(decode(bmp, &ImageLimits::DEFAULT).is_err());
    assert!(
        decode(
            b"<svg xmlns='http://www.w3.org/2000/svg'/>",
            &ImageLimits::DEFAULT
        )
        .is_err()
    );
}

#[test]
fn the_file_size_in_a_bmp_does_not_matter() {
    // Two pixels in a row, and two bytes of padding that `bfSize` forgets.
    let mut bmp =
        b"BM\x3c\0\0\0\0\0\0\0\x36\0\0\0\x28\0\0\0\x02\0\0\0\x01\0\0\0\x01\0\x18\0".to_vec();
    bmp.resize(54, 0);
    bmp.extend_from_slice(&[0, 0, 255, 255, 0, 0, 0, 0]);
    for size in [60u32, 1, 0, 62, u32::MAX] {
        bmp[2..6].copy_from_slice(&size.to_le_bytes());
        let image = decode(&bmp, &ImageLimits::DEFAULT).unwrap();
        assert_eq!(image.rgba(), [255, 0, 0, 255, 0, 0, 255, 255]);
    }
}

#[test]
fn from_premultiplied_checks_the_length() {
    assert!(DecodedImage::from_premultiplied(2, 2, vec![0; 16]).is_some());
    assert!(DecodedImage::from_premultiplied(2, 2, vec![0; 15]).is_none());
    assert!(DecodedImage::from_premultiplied(0, 2, vec![]).is_none());
}

/// A big-endian TIFF/EXIF chunk with one IFD0 entry: the orientation tag `0x0112` set to
/// `orientation` (the 8 EXIF values).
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

/// A JPEG of `w` x `h` where `color(x, y)` gives each stored pixel, with the EXIF orientation
/// `orientation` (an EXIF value, `None` for no chunk).
fn jpeg_with_exif(
    w: u32,
    h: u32,
    color: impl Fn(u32, u32) -> [u8; 4],
    orientation: Option<u16>,
) -> Vec<u8> {
    let img = RgbaImage::from_fn(w, h, |x, y| Rgba(color(x, y)));
    let rgb = image::DynamicImage::ImageRgba8(img).to_rgb8();
    let mut out = Vec::new();
    let mut enc = JpegEncoder::new_with_quality(&mut out, 100);
    if let Some(o) = orientation {
        enc.set_exif_metadata(exif(o)).unwrap();
    }
    enc.write_image(&rgb, w, h, ExtendedColorType::Rgb8)
        .unwrap();
    out
}

#[test]
fn jpeg_exif_orientation_rotates_the_pixels_and_the_size() {
    // Stored 16 x 8: the left half red and the right half blue. EXIF 6 is a 90° clockwise
    // rotation, so the stored left half is the top half of an 8 x 16 upright image.
    let red = [255, 0, 0, 255];
    let blue = [0, 0, 255, 255];
    let bytes = jpeg_with_exif(16, 8, |x, _| if x < 8 { red } else { blue }, Some(6));
    let d = decode(&bytes, &ImageLimits::DEFAULT).unwrap();
    assert_eq!((d.width(), d.height()), (8, 16));
    assert_eq!(d.orientation(), Orientation::Rotate90);
    assert_eq!(d.stored_size(), (16, 8));
    let p = pixel(&d, 4, 2);
    assert!(p[0] > 200 && p[2] < 60, "upright top is red: {p:?}");
    let p = pixel(&d, 4, 13);
    assert!(p[2] > 200 && p[0] < 60, "upright bottom is blue: {p:?}");
    // The pixels as stored in the file: the same colours in the file's layout.
    let s = d.stored().expect("the file has an orientation");
    assert_eq!((s.width(), s.height()), (16, 8));
    assert_eq!(s.orientation(), Orientation::NoTransforms);
    let p = pixel(&s, 2, 4);
    assert!(p[0] > 200 && p[2] < 60, "stored left is red: {p:?}");
    let p = pixel(&s, 13, 4);
    assert!(p[2] > 200 && p[0] < 60, "stored right is blue: {p:?}");
    // The stored image is kept: the second call is the same allocation.
    let again = d.stored().unwrap();
    assert!(Arc::ptr_eq(&s, &again));
    // Without an EXIF chunk the pixels are already the stored ones.
    let plain = decode(
        &jpeg_with_exif(4, 2, |_, _| [9, 8, 7, 255], None),
        &ImageLimits::DEFAULT,
    )
    .unwrap();
    assert_eq!(plain.orientation(), Orientation::NoTransforms);
    assert_eq!(plain.stored_size(), (4, 2));
    assert!(plain.stored().is_none());
}

/// The decoder's type for our orientation, to compare the two transforms.
fn exif_of(o: Orientation) -> ExifOrientation {
    match o {
        Orientation::NoTransforms => ExifOrientation::NoTransforms,
        Orientation::Rotate90 => ExifOrientation::Rotate90,
        Orientation::Rotate180 => ExifOrientation::Rotate180,
        Orientation::Rotate270 => ExifOrientation::Rotate270,
        Orientation::FlipHorizontal => ExifOrientation::FlipHorizontal,
        Orientation::FlipVertical => ExifOrientation::FlipVertical,
        Orientation::Rotate90FlipH => ExifOrientation::Rotate90FlipH,
        Orientation::Rotate270FlipH => ExifOrientation::Rotate270FlipH,
    }
}

#[test]
fn from_stored_and_stored_round_trip_every_orientation() {
    // Stored 3 x 2, one distinct colour per pixel.
    let (w, h) = (3u32, 2u32);
    let stored: Vec<u8> = (0..w * h)
        .flat_map(|i| [i as u8 * 10, i as u8 * 5, i as u8 * 2, 255])
        .collect();
    for (o, swaps) in [
        (Orientation::NoTransforms, false),
        (Orientation::Rotate90, true),
        (Orientation::Rotate180, false),
        (Orientation::Rotate270, true),
        (Orientation::FlipHorizontal, false),
        (Orientation::FlipVertical, false),
        (Orientation::Rotate90FlipH, true),
        (Orientation::Rotate270FlipH, true),
    ] {
        let d = DecodedImage::from_stored(w, h, stored.clone(), o).unwrap();
        assert_eq!(d.orientation(), o);
        assert_eq!(d.stored_size(), (w, h));
        assert_eq!(o.swaps_axes(), swaps);
        let (dw, dh) = if swaps { (h, w) } else { (w, h) };
        assert_eq!((d.width(), d.height()), (dw, dh), "{o:?}");
        // The same transform as the decoder's (`image` applies it to a decoded image).
        let mut want =
            image::DynamicImage::ImageRgba8(RgbaImage::from_raw(w, h, stored.clone()).unwrap());
        want.apply_orientation(exif_of(o));
        assert_eq!(want.to_rgba8().into_raw(), d.rgba(), "{o:?}");
        // A pixel permutation, so the channels are unchanged everywhere.
        let mut sorted = d.rgba().chunks_exact(4).collect::<Vec<_>>();
        sorted.sort();
        assert_eq!(sorted, stored.chunks_exact(4).collect::<Vec<_>>(), "{o:?}");
        match d.stored() {
            None => assert_eq!(o, Orientation::NoTransforms),
            Some(back) => {
                assert_eq!((back.width(), back.height()), (w, h));
                assert_eq!(back.rgba(), &stored[..], "{o:?}");
            }
        }
    }
    // A bad length or an empty side is rejected.
    assert!(DecodedImage::from_stored(3, 2, vec![0; 23], Orientation::Rotate90).is_none());
    assert!(DecodedImage::from_stored(0, 2, vec![], Orientation::Rotate90).is_none());
}

fn bitmap(bits: u16, h: i32, compression: u32, data: &[u8]) -> Vec<u8> {
    let offset = if bits <= 8 { 62 } else { 54 };
    let mut b = vec![0u8; offset];
    b[..2].copy_from_slice(b"BM");
    b[2..6].copy_from_slice(&((offset + data.len()) as u32).to_le_bytes());
    b[10..14].copy_from_slice(&(offset as u32).to_le_bytes());
    b[14] = 40;
    b[18] = 3;
    b[22..26].copy_from_slice(&h.to_le_bytes());
    b[26] = 1;
    b[28..30].copy_from_slice(&bits.to_le_bytes());
    b[30..34].copy_from_slice(&compression.to_le_bytes());
    if bits <= 8 {
        b[46] = 2;
        b[60] = 255
    }
    b.extend_from_slice(data);
    b
}

#[test]
fn bmp_depths_padding_order_and_reserved_bytes() {
    for (bits, line) in [
        (1, vec![0xa0, 0, 0, 0]),
        (4, vec![0x10, 0x10, 0, 0]),
        (8, vec![1, 0, 1, 0]),
        (24, vec![0, 0, 255, 0, 0, 0, 0, 0, 255, 0, 0, 0]),
        (32, vec![0, 0, 255, 0, 0, 0, 0, 99, 0, 0, 255, 32]),
    ] {
        let mut bytes = line.clone();
        bytes.resize(line.len() * 2, 0);
        for h in [2, -2] {
            let b = bitmap(bits, h, 0, &bytes);
            assert_eq!(probe(&b, &ImageLimits::DEFAULT), Ok((3, 2)));
            let decoded = decode(&b, &ImageLimits::DEFAULT).unwrap();
            let start = if h < 0 { 0 } else { 12 };
            assert_eq!(
                &decoded.rgba()[start..start + 12],
                &[255, 0, 0, 255, 0, 0, 0, 255, 255, 0, 0, 255]
            );
            assert_eq!(decoded.rgba()[12 - start], 0);
        }
    }
}

#[test]
fn bmp_rle_encoded_literal_delta_and_end_markers() {
    for (bits, mode, literal, encoded) in
        [(4, 2, vec![0x10, 0x10], 0x11), (8, 1, vec![1, 0, 1, 0], 1)]
    {
        let mut commands = vec![0, 3];
        commands.extend(literal);
        commands.extend([0, 0, 0, 2, 1, 0, 2, encoded, 0, 1]);
        for h in [-2, 2] {
            let img = decode(&bitmap(bits, h, mode, &commands), &ImageLimits::DEFAULT).unwrap();
            let red: Vec<_> = img.rgba().chunks_exact(4).map(|p| p[0]).collect();
            assert_eq!(
                red,
                if h < 0 {
                    [255, 0, 255, 0, 255, 255]
                } else {
                    [0, 255, 255, 255, 0, 255]
                }
            );
        }
    }
    let b = bitmap(4, 1, 2, &[3, 0x10, 0, 1]);
    let img = decode(&b, &ImageLimits::DEFAULT).unwrap();
    assert_eq!(img.rgba(), &[255, 0, 0, 255, 0, 0, 0, 255, 255, 0, 0, 255]);
}

#[test]
fn bmp_rejects_bad_headers_limits_and_malformed_runs() {
    let caps = ImageLimits::DEFAULT;
    for b in [bitmap(24, 1, 0, &[0; 12]), bitmap(8, -1, 1, &[3, 1, 0, 1])] {
        for n in 0..b.len() {
            assert!(decode(&b[..n], &caps).is_err());
        }
        // Not the size of the file, at 2.
        for at in [10, 14, 18, 22] {
            let mut bad = b.clone();
            bad[at..at + 4].copy_from_slice(&i32::MAX.to_le_bytes());
            assert!(probe(&bad, &caps).is_err());
        }
        for limit in [
            ImageLimits {
                max_alloc: 11,
                ..caps
            },
            ImageLimits {
                max_pixels: 2,
                ..caps
            },
            ImageLimits {
                max_side: 2,
                ..caps
            },
            ImageLimits {
                max_encoded_bytes: 5,
                ..caps
            },
        ] {
            assert!(decode(&b, &limit).is_err());
            assert!(probe(&b, &limit).is_err());
        }
    }
    for bytes in [
        &[0, 2, 1][..],
        &[0, 2, 3, 0, 0, 1],
        &[0, 3, 1, 0, 1],
        &[4, 1, 0, 1],
        &[1, 2, 0, 1],
        &[3, 1],
        &[0, 0, 1, 1, 0, 1],
    ] {
        assert!(decode(&bitmap(8, 1, 1, bytes), &caps).is_err());
    }
}

#[test]
fn a_gif_without_a_color_table_is_black_where_it_is_not_transparent() {
    // The pixels are of the colours 1 and 0; the first image makes 1 transparent.
    let gif = |control: &[u8], data: &[u8]| {
        let mut b = b"GIF89a\x01\0\x01\0\0\0\0".to_vec();
        b.extend_from_slice(control);
        b.extend_from_slice(b"\x2c\0\0\0\0\x01\0\x01\0\0\x02\x02");
        b.extend_from_slice(data);
        b.extend_from_slice(b"\0;");
        decode(&b, &ImageLimits::default()).unwrap()
    };
    let clear = b"\x21\xf9\x04\x01\x0a\0\x01\0";
    assert_eq!(gif(clear, b"\x4c\x01").rgba()[..], [0; 4]);
    assert_eq!(gif(clear, b"\x44\x01").rgba()[..], [0, 0, 0, 255]);
    assert_eq!(gif(b"", b"\x4c\x01").rgba()[..], [0, 0, 0, 255]);
}

#[test]
fn reductions_are_kept_and_take_a_twelfth_of_the_image_at_most() {
    let (w, h) = (67, 40);
    let rgba: Vec<u8> = (0..w * h * 4).map(|i| (i * 31 % 251) as u8).collect();
    let image = DecodedImage::from_premultiplied(w, h, rgba.clone()).unwrap();
    // The halves themselves are too large to keep.
    assert!(image.reduction(0).is_none() && image.reduction(1).is_none());
    // Asked for in any order, each is the one before it halved.
    let last = image.reduction(7).unwrap();
    assert_eq!((last.width, last.height), (1, 1));
    let mut want = halve(w as usize, h as usize, &rgba);
    let mut bytes = 0;
    for level in 2..=7 {
        want = halve(want.width, want.height, &want.rgba);
        let r = image.reduction(level).unwrap();
        assert_eq!((r.width, r.height), (want.width, want.height));
        assert!(r.rgba == want.rgba, "level {level}");
        assert!(Arc::ptr_eq(&r, &image.reduction(level).unwrap()));
        bytes += r.rgba.len();
    }
    // Odd sides are rounded up, hence the few pixels more.
    assert!(bytes <= rgba.len() / 12 + 40 * 4, "{bytes}");
}

#[test]
fn an_animated_image_keeps_no_reductions() {
    let frames = [0, 1].map(|color| {
        let keep = gif::DisposalMethod::Keep;
        gif_frame(8, 8, vec![color; 64], 0, 0, keep, 10)
    });
    let bytes = gif_bytes(8, 8, &frames, None);
    let image = decode(&bytes, &ImageLimits::DEFAULT).unwrap();
    assert!(image.is_animated() && image.reduction(2).is_none());
}
