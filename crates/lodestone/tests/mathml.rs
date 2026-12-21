//! End to end: the MathML UA rules (`math-style: compact` on `math`, the script-depth rules
//! for `msup`, `msub` and `mfrac` children and `font-size: math`) through parse, cascade,
//! layout and paint. MathML layout itself (raising the superscript) is not implemented: the
//! superscript is painted on the baseline at the smaller script font size.

use lodestone::{AllowAll, Engine, EngineConfig, Frame, Url, ViewConfig};

fn render(html: &str) -> Frame {
    let engine = Engine::new(EngineConfig::default());
    let mut view = engine.create_view(
        ViewConfig {
            width: 240,
            height: 120,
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

/// Bounding box `(x0, y0, x1, y1)` of the pixels matching `f`.
fn ink_box(f: &Frame, color: fn([u8; 4]) -> bool) -> Option<(u32, u32, u32, u32)> {
    let mut b: Option<(u32, u32, u32, u32)> = None;
    for y in 0..f.height {
        for x in 0..f.width {
            if color(px(f, x, y)) {
                b = Some(match b {
                    None => (x, y, x, y),
                    Some((a, c, d, e)) => (a.min(x), c.min(y), d.max(x), e.max(y)),
                });
            }
        }
    }
    b
}

fn red(p: [u8; 4]) -> bool {
    p[0] > 160 && p[1] < 120 && p[2] < 120
}

fn blue(p: [u8; 4]) -> bool {
    p[2] > 160 && p[0] < 120 && p[1] < 120
}

#[test]
fn msup_superscript_paints_at_the_script_size_on_the_baseline() {
    let f = render(
        "<!DOCTYPE html><style>body{margin:0;background:#fff}math{font-size:64px}\
         mi{color:#00f}mn{color:#f00}</style><math><msup><mi>M</mi><mn>2</mn></msup></math>",
    );
    let base = ink_box(&f, blue).expect("base ink");
    let sup = ink_box(&f, red).expect("superscript ink");
    let (bh, sh) = (base.3 - base.1 + 1, sup.3 - sup.1 + 1);
    // The superscript is at 0.71 of the base size (the digit is about 0.71 as tall as "M").
    assert!(
        sh * 100 >= bh * 55 && sh * 100 <= bh * 82,
        "superscript {sup:?} ({sh}px) vs base {base:?} ({bh}px)"
    );
    // It follows the base and shares its baseline (MathML layout does not raise it yet).
    assert!(
        sup.0 > base.2,
        "superscript {sup:?} not after base {base:?}"
    );
    assert!(
        sup.3.abs_diff(base.3) <= 2,
        "superscript {sup:?} not on the base baseline {base:?}"
    );
}
