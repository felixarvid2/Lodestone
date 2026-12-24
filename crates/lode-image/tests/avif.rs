//! AVIF files against what libavif decodes from them, and damaged ones.

use lode_image::{ImageError, ImageLimits, decode, probe};

type Sample = (u32, u32, [u8; 4]);
type File = (&'static str, (u32, u32), usize, &'static [Sample]);

/// (name, size, bytes, premultiplied pixels of libavif).
const FILES: &[File] = &[
    (
        "photo-420",
        (120, 80),
        3788,
        &[
            (0, 0, [136, 227, 150, 255]),
            (119, 0, [40, 255, 192, 255]),
            (0, 79, [112, 149, 158, 255]),
            (119, 79, [107, 186, 24, 255]),
            (60, 40, [141, 226, 148, 255]),
            (40, 53, [115, 178, 123, 255]),
            (90, 16, [48, 245, 194, 255]),
        ],
    ),
    (
        "alpha",
        (97, 63),
        2856,
        &[
            (0, 0, [0, 0, 0, 0]),
            (96, 0, [252, 58, 116, 255]),
            (0, 62, [0, 0, 0, 0]),
            (96, 62, [181, 0, 175, 255]),
            (48, 31, [126, 25, 126, 127]),
            (32, 42, [75, 13, 67, 85]),
            (72, 12, [189, 71, 181, 191]),
        ],
    ),
    (
        "rotated",
        (50, 90),
        2478,
        &[
            (0, 0, [255, 255, 255, 255]),
            (49, 0, [255, 255, 255, 255]),
            (0, 89, [235, 163, 159, 255]),
            (49, 89, [255, 255, 255, 255]),
            (25, 45, [15, 15, 15, 255]),
            (16, 60, [255, 255, 255, 255]),
            (37, 18, [255, 255, 255, 255]),
        ],
    ),
    (
        "grid",
        (120, 100),
        5650,
        &[
            (0, 0, [92, 60, 133, 255]),
            (119, 0, [70, 251, 138, 255]),
            (0, 99, [202, 137, 255, 255]),
            (119, 99, [172, 136, 84, 255]),
            (60, 50, [78, 118, 120, 255]),
            (40, 66, [109, 112, 191, 255]),
            (90, 20, [52, 254, 186, 255]),
        ],
    ),
    (
        "cropped",
        (40, 30),
        4342,
        &[
            (0, 0, [133, 110, 164, 255]),
            (39, 0, [127, 115, 139, 255]),
            (0, 29, [146, 159, 152, 255]),
            (39, 29, [171, 180, 89, 255]),
            (20, 15, [113, 181, 160, 255]),
            (13, 20, [79, 215, 145, 255]),
            (30, 6, [125, 228, 121, 255]),
        ],
    ),
];

fn read(name: &str) -> Vec<u8> {
    let path = format!("{}/tests/data/{name}.avif", env!("CARGO_MANIFEST_DIR"));
    std::fs::read(path).expect("test image")
}

#[test]
fn files_decode_like_libavif() {
    for &(name, size, len, samples) in FILES {
        let bytes = read(name);
        assert_eq!(bytes.len(), len, "{name}");
        let limits = ImageLimits::default();
        assert_eq!(probe(&bytes, &limits), Ok(size), "{name}");
        let image = decode(&bytes, &limits).expect(name);
        assert_eq!((image.width(), image.height()), size, "{name}");
        for &(x, y, expected) in samples {
            let at = ((y * size.0 + x) * 4) as usize;
            let got = &image.rgba()[at..at + 4];
            // Colour conversion rounds a little differently.
            assert!(
                got.iter().zip(expected).all(|(&a, b)| a.abs_diff(b) <= 3),
                "{name} at ({x}, {y}): {got:?}, libavif {expected:?}"
            );
        }
    }
}

#[test]
fn size_limits_hold() {
    let bytes = read("photo-420");
    let limits = ImageLimits {
        max_side: 100,
        ..ImageLimits::default()
    };
    let too_large = ImageError::TooLarge {
        width: 120,
        height: 80,
    };
    assert_eq!(probe(&bytes, &limits), Err(too_large.clone()));
    assert_eq!(decode(&bytes, &limits).err(), Some(too_large));
}

#[test]
fn damaged_files_neither_panic_nor_hang() {
    let limits = ImageLimits {
        max_encoded_bytes: 1 << 20,
        max_side: 1024,
        max_pixels: 1 << 18,
        max_alloc: 64 << 20,
    };
    let mut state = 0x9e37_79b9_7f4a_7c15_u64;
    let mut random = move |n: usize| {
        state ^= state << 13;
        state ^= state >> 7;
        state ^= state << 17;
        (state % n as u64) as usize
    };
    for &(name, ..) in FILES {
        let bytes = read(name);
        for i in 0..bytes.len().min(200) {
            let _ = decode(&bytes[..i], &limits);
        }
        for _ in 0..60 {
            let mut damaged = bytes.clone();
            // Mostly in the boxes, which are at the start.
            let span = if random(2) == 0 {
                damaged.len().min(500)
            } else {
                damaged.len()
            };
            for _ in 0..=random(4) {
                damaged[random(span)] ^= 1 << random(8);
            }
            let _ = probe(&damaged, &limits);
            let _ = decode(&damaged, &limits);
        }
    }
}
