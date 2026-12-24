//! Whole streams against what dav1d decodes from them, and damaged ones.
//!
//! The streams in `data/` were encoded with libaom, SVT-AV1 and rav1e from generated pictures.

use std::time::{Duration, Instant};

use lode_av1::{Limits, Picture, decode};

/// (name, width, height, bit depth, FNV-1a of the planes as dav1d decodes them: one byte a
/// sample at 8 bits, two little-endian bytes above).
const STREAMS: &[(&str, u32, u32, u32, u64)] = &[
    ("restoration-10bit", 192, 128, 10, 0x17f5_5a72_d7f2_e285),
    ("superres-cdef", 320, 192, 8, 0xe6d9_5fed_5d42_ef63),
    ("screen-444", 256, 192, 8, 0x41e5_4405_9fad_d8ac),
    ("palette-422", 160, 120, 8, 0x7775_ab84_7464_8081),
    ("lossless-12bit", 67, 45, 12, 0x49a8_e3ee_bb14_83ea),
    ("grain-10bit", 128, 96, 10, 0xb901_cccd_751c_17e7),
    ("gray-sb128-tiles", 300, 180, 8, 0x9ab5_9009_2cdf_972a),
    ("segments", 160, 120, 8, 0xb340_2e6c_e2b5_3dca),
];

fn read(name: &str) -> Vec<u8> {
    let path = format!("{}/tests/data/{name}.obu", env!("CARGO_MANIFEST_DIR"));
    std::fs::read(path).expect("test stream")
}

fn hash(picture: &Picture) -> u64 {
    let mut hash = 0xcbf2_9ce4_8422_2325_u64;
    let mut byte = |b: u8| hash = (hash ^ u64::from(b)).wrapping_mul(0x0100_0000_01b3);
    for plane in &picture.planes {
        for &sample in &plane.data {
            let [low, high] = sample.to_le_bytes();
            byte(low);
            if picture.bit_depth > 8 {
                byte(high);
            }
        }
    }
    hash
}

#[test]
fn streams_decode_exactly() {
    for &(name, width, height, bit_depth, expected) in STREAMS {
        let picture = decode(&read(name), &Limits::default()).expect(name);
        assert_eq!(
            (picture.width, picture.height, picture.bit_depth),
            (width, height, bit_depth),
            "{name}"
        );
        assert_eq!(hash(&picture), expected, "{name}");
    }
}

#[test]
fn limits_are_checked_before_decoding() {
    let data = read("palette-422");
    let limits = Limits {
        max_pixels: 100,
        ..Limits::default()
    };
    assert_eq!(
        decode(&data, &limits).err(),
        Some(lode_av1::Error::TooLarge(160, 120))
    );
    let limits = Limits {
        max_alloc: 1000,
        ..Limits::default()
    };
    assert!(decode(&data, &limits).is_err());
}

/// Truncated and bit-flipped streams give a picture or an error, and in bounded time.
#[test]
fn damaged_streams_neither_panic_nor_hang() {
    let limits = Limits {
        max_width: 1024,
        max_height: 1024,
        max_pixels: 1 << 18,
        max_alloc: 64 << 20,
    };
    let start = Instant::now();
    let mut state = 0x2545_f491_4f6c_dd1d_u64;
    let mut random = move |n: usize| {
        state ^= state << 13;
        state ^= state >> 7;
        state ^= state << 17;
        (state % n as u64) as usize
    };
    for &(name, ..) in STREAMS {
        let data = read(name);
        for i in 0..12 {
            let _ = decode(&data[..data.len() * i / 12], &limits);
        }
        for _ in 0..24 {
            let mut damaged = data.clone();
            for _ in 0..=random(4) {
                let at = random(damaged.len());
                damaged[at] ^= 1 << random(8);
            }
            let _ = decode(&damaged, &limits);
        }
    }
    assert!(start.elapsed() < Duration::from_secs(60));
}
