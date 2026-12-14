use super::*;
use image::codecs::gif::GifEncoder;
use image::codecs::jpeg::JpegEncoder;
use image::codecs::png::PngEncoder;
use image::codecs::webp::WebPEncoder;
use image::{ExtendedColorType, Frame, ImageEncoder, Rgba, RgbaImage};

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
fn gif_animation_gives_the_first_frame() {
    let mut out = Vec::new();
    {
        let mut enc = GifEncoder::new(&mut out);
        let f1 = Frame::new(solid(4, 4, [255, 0, 0, 255]));
        let f2 = Frame::new(solid(4, 4, [0, 0, 255, 255]));
        enc.encode_frames([f1, f2]).unwrap();
    }
    let d = decode(&out, &ImageLimits::DEFAULT).unwrap();
    assert_eq!((d.width(), d.height()), (4, 4));
    let p = pixel(&d, 1, 1);
    assert!(p[0] > 200 && p[2] < 50, "first frame is red: {p:?}");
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
        probe(&png_header_only(16385, 1), &ImageLimits::DEFAULT),
        Err(ImageError::TooLarge { .. })
    ));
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
fn other_formats_are_unsupported() {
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
fn from_premultiplied_checks_the_length() {
    assert!(DecodedImage::from_premultiplied(2, 2, vec![0; 16]).is_some());
    assert!(DecodedImage::from_premultiplied(2, 2, vec![0; 15]).is_none());
    assert!(DecodedImage::from_premultiplied(0, 2, vec![]).is_none());
}

/// The JPEG encoding of `img`, with no EXIF segment.
fn jpeg(img: &RgbaImage) -> Vec<u8> {
    let rgb = image::DynamicImage::ImageRgba8(img.clone()).to_rgb8();
    let mut out = Vec::new();
    JpegEncoder::new_with_quality(&mut out, 100)
        .write_image(&rgb, rgb.width(), rgb.height(), ExtendedColorType::Rgb8)
        .unwrap();
    out
}

/// `jpeg`-encoded `img` with an EXIF APP1 segment that names `orientation` (an EXIF value, 1
/// to 8), inserted after the SOI marker as a camera writes it.
fn jpeg_with_exif(img: &RgbaImage, orientation: u8) -> Vec<u8> {
    let out = jpeg(img);
    // A little-endian TIFF header with IFD0 at offset 8 and one entry: the orientation tag
    // (0x0112, SHORT, one value), then a zero next-IFD offset.
    let mut tiff = Vec::new();
    tiff.extend_from_slice(b"II*\0");
    tiff.extend_from_slice(&8u32.to_le_bytes());
    tiff.extend_from_slice(&1u16.to_le_bytes());
    tiff.extend_from_slice(&0x0112u16.to_le_bytes());
    tiff.extend_from_slice(&3u16.to_le_bytes());
    tiff.extend_from_slice(&1u32.to_le_bytes());
    tiff.extend_from_slice(&u16::from(orientation).to_le_bytes());
    tiff.extend_from_slice(&[0, 0]);
    tiff.extend_from_slice(&0u32.to_le_bytes());
    let mut app1 = vec![0xFF, 0xE1];
    app1.extend_from_slice(&((2 + 6 + tiff.len()) as u16).to_be_bytes());
    app1.extend_from_slice(b"Exif\0\0");
    app1.extend_from_slice(&tiff);
    let mut whole = Vec::with_capacity(out.len() + app1.len());
    whole.extend_from_slice(&out[..2]);
    whole.extend_from_slice(&app1);
    whole.extend_from_slice(&out[2..]);
    whole
}

/// A 4 x 2 image whose left half is red and right half blue, so a rotated one is telling.
fn halves() -> RgbaImage {
    RgbaImage::from_fn(4, 2, |x, _| {
        if x < 2 {
            Rgba([255, 0, 0, 255])
        } else {
            Rgba([0, 0, 255, 255])
        }
    })
}

#[test]
fn jpeg_exif_orientation_is_applied_by_default() {
    let raw = halves();
    let stored = decode(&jpeg(&raw), &ImageLimits::DEFAULT).unwrap();
    let upright = decode(&jpeg_with_exif(&raw, 6), &ImageLimits::DEFAULT).unwrap();
    // EXIF 6 is a quarter turn clockwise: the sides swap.
    assert_eq!((upright.width(), upright.height()), (2, 4));
    assert_eq!(
        upright.orientation(),
        image::metadata::Orientation::Rotate90
    );
    assert_eq!(upright.stored_size(), (4, 2));
    // The top-right of the stored image is the top-left of the upright one.
    assert_eq!(pixel(&upright, 0, 0), pixel(&stored, 0, 0));
    assert_eq!(pixel(&upright, 0, 3), pixel(&stored, 3, 0));
    // `stored` gives the image as encoded, exactly the decode without an EXIF segment.
    let as_stored = upright.stored();
    assert_eq!((as_stored.width(), as_stored.height()), (4, 2));
    assert_eq!(as_stored.rgba(), stored.rgba());
    assert_eq!(
        as_stored.orientation(),
        image::metadata::Orientation::NoTransforms
    );
}

#[test]
fn stored_undoes_every_exif_orientation() {
    let raw = halves();
    let plain = decode(&jpeg(&raw), &ImageLimits::DEFAULT).unwrap();
    for exif in 2..=8u8 {
        let upright = decode(&jpeg_with_exif(&raw, exif), &ImageLimits::DEFAULT).unwrap();
        let expected = image::metadata::Orientation::from_exif(exif).unwrap();
        assert_eq!(upright.orientation(), expected, "EXIF {exif}");
        let stored = upright.stored();
        assert_eq!(stored.stored_size(), (4, 2), "EXIF {exif}");
        assert_eq!(stored.rgba(), plain.rgba(), "EXIF {exif}");
        // The upright size swaps the sides exactly for the quarter turns.
        let swaps = matches!(
            expected,
            image::metadata::Orientation::Rotate90
                | image::metadata::Orientation::Rotate90FlipH
                | image::metadata::Orientation::Rotate270
                | image::metadata::Orientation::Rotate270FlipH
        );
        let upright_size = (upright.width(), upright.height());
        assert_eq!(
            upright_size,
            if swaps { (2, 4) } else { (4, 2) },
            "EXIF {exif}"
        );
    }
}

#[test]
fn from_stored_applies_the_orientation() {
    use image::metadata::Orientation;
    let raw = vec![
        10, 20, 30, 255, 40, 50, 60, 255, 70, 80, 90, 255, 100, 110, 120, 255,
    ];
    let upright = DecodedImage::from_stored(4, 1, raw.clone(), Orientation::Rotate90).unwrap();
    assert_eq!((upright.width(), upright.height()), (1, 4));
    assert_eq!(upright.orientation(), Orientation::Rotate90);
    assert_eq!(upright.stored_size(), (4, 1));
    assert_eq!(upright.rgba(), raw);
    // The identity keeps the pixels and reports itself.
    let plain = DecodedImage::from_stored(4, 1, raw.clone(), Orientation::NoTransforms).unwrap();
    assert_eq!(plain.rgba(), raw);
    assert_eq!(plain.stored().rgba(), raw);
    // A buffer that does not match its size is refused, for every orientation.
    for o in [
        Orientation::NoTransforms,
        Orientation::Rotate90,
        Orientation::Rotate180,
        Orientation::Rotate270,
        Orientation::FlipHorizontal,
        Orientation::FlipVertical,
        Orientation::Rotate90FlipH,
        Orientation::Rotate270FlipH,
    ] {
        assert!(
            DecodedImage::from_stored(3, 2, raw.clone(), o).is_none(),
            "{o:?}"
        );
        let img = DecodedImage::from_stored(1, 4, raw.clone(), o).unwrap();
        assert_eq!(img.stored_size(), (1, 4), "{o:?}");
        assert_eq!(img.stored().rgba(), raw, "{o:?}");
    }
}
