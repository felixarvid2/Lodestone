//! End to end ruby layout and paint: annotations above, under and beside their bases, centered
//! or aligned by `ruby-align`, with the HTML ruby elements styled by the UA sheet.

use lodestone::{AllowAll, Engine, EngineConfig, Frame, Url, ViewConfig};

fn render(html: &str) -> Frame {
    let engine = Engine::new(EngineConfig::default());
    let mut view = engine.create_view(
        ViewConfig {
            width: 240,
            height: 160,
            scale_factor: 1.0,
        },
        Box::new(AllowAll),
    );
    view.load_html(html, Url::parse("https://example.test/").unwrap());
    view.render()
}

fn is_color(f: &Frame, x: u32, y: u32, rgb: [u8; 3]) -> bool {
    let i = ((y * f.width + x) * 4) as usize;
    let (r, g, b) = (f.rgba[i], f.rgba[i + 1], f.rgba[i + 2]);
    match rgb {
        RED => r > 160 && g < 120 && b < 120,
        BLUE => b > 160 && r < 120 && g < 120,
        GREEN => g > 90 && r < 90 && b < 90,
        _ => false,
    }
}

/// Bounding box `(x0, y0, x1, y1)` of pixels close to `rgb`.
fn color_box(f: &Frame, rgb: [u8; 3]) -> Option<(u32, u32, u32, u32)> {
    let mut b: Option<(u32, u32, u32, u32)> = None;
    for y in 0..f.height {
        for x in 0..f.width {
            if is_color(f, x, y, rgb) {
                b = Some(match b {
                    None => (x, y, x, y),
                    Some((a, c, d, e)) => (a.min(x), c.min(y), d.max(x), e.max(y)),
                });
            }
        }
    }
    b
}

const BLUE: [u8; 3] = [0, 0, 255];
const RED: [u8; 3] = [255, 0, 0];
const GREEN: [u8; 3] = [0, 160, 0];

fn page(decl: &str, inner: &str) -> String {
    format!(
        "<!DOCTYPE html><style>body{{margin:0;background:#fff}}\
         p{{margin:0;font:32px/1.2 sans-serif;color:#00f}}\
         rt{{color:#f00}} {decl}</style>\
         <p><ruby>{inner}</ruby></p>"
    )
}

#[test]
fn annotation_paints_centred_above_the_base() {
    let f = render(&page("", "MMMM<rt>ii</rt>"));
    let base = color_box(&f, BLUE).expect("base ink");
    let ann = color_box(&f, RED).expect("annotation ink");
    assert!(ann.3 < base.1, "annotation {ann:?} not above base {base:?}");
    let bc = (base.0 + base.2) as i32;
    let ac = (ann.0 + ann.2) as i32;
    assert!(
        (bc - ac).abs() <= 3,
        "annotation {ann:?} not centred over {base:?}"
    );
    assert!(
        ann.3 - ann.1 < base.3 - base.1,
        "annotation smaller than base"
    );
}

#[test]
fn several_bases_paint_side_by_side_with_their_annotations() {
    let f = render(&page("", "M<rt>i</rt>M<rt>i</rt>"));
    let base = color_box(&f, BLUE).expect("base ink");
    let ann = color_box(&f, RED).expect("annotation ink");
    assert!(base.2 - base.0 > 30, "two bases expected: {base:?}");
    assert!(ann.3 < base.1, "annotations {ann:?} not above {base:?}");
    // Both annotations are above the two bases, not clustered over one.
    assert!(
        ann.0 < base.0 + 20 && ann.2 > base.2 - 20,
        "ann {ann:?} base {base:?}"
    );
}

#[test]
fn ruby_position_under_and_vertical_rl_place_the_annotation() {
    let under = render(&page("ruby{ruby-position:under}", "MMMM<rt>ii</rt>"));
    let base = color_box(&under, BLUE).expect("base ink");
    let ann = color_box(&under, RED).expect("annotation ink");
    assert!(
        ann.1 > base.3,
        "under annotation {ann:?} not below {base:?}"
    );

    let vert = render(&page(
        "p{writing-mode:vertical-rl;height:140px}",
        "MM<rt>ii</rt>",
    ));
    let base = color_box(&vert, BLUE).expect("base ink");
    let ann = color_box(&vert, RED).expect("annotation ink");
    assert!(
        ann.0 > base.2,
        "vertical-rl annotation {ann:?} not right of {base:?}"
    );
}

#[test]
fn ruby_align_start_and_center_move_the_annotation() {
    let start = render(&page("ruby{ruby-align:start}", "MMMM<rt>ii</rt>"));
    let center = render(&page("ruby{ruby-align:center}", "MMMM<rt>ii</rt>"));
    let sb = color_box(&start, BLUE).unwrap();
    let sa = color_box(&start, RED).unwrap();
    let cb = color_box(&center, BLUE).unwrap();
    let ca = color_box(&center, RED).unwrap();
    assert!(
        (sa.0 as i32 - sb.0 as i32).abs() <= 2,
        "start {sa:?} vs {sb:?}"
    );
    assert!(ca.0 > sa.0 + 10, "center {ca:?} not right of start {sa:?}");
    let bc = (cb.0 + cb.2) as i32;
    let ac = (ca.0 + ca.2) as i32;
    assert!(
        (bc - ac).abs() <= 3,
        "center {ca:?} not centred over {cb:?}"
    );
}

#[test]
fn rp_is_hidden_and_rtc_styles_its_annotations() {
    let f = render(
        "<!DOCTYPE html><style>body{margin:0;background:#fff}\
         p{margin:0;font:32px/1.2 sans-serif;color:#00f} rt{color:#f00} rp{color:#00a000}</style>\
         <p><ruby>M<rp>(</rp><rt>i</rt><rp>)</rp></ruby></p>",
    );
    assert!(color_box(&f, BLUE).is_some(), "base ink");
    assert!(color_box(&f, RED).is_some(), "annotation ink");
    assert!(color_box(&f, GREEN).is_none(), "rp must be hidden");
    let f = render(
        "<!DOCTYPE html><style>body{margin:0;background:#fff}\
         p{margin:0;font:32px/1.2 sans-serif;color:#00f} rt{color:#f00}</style>\
         <p><ruby>M<rtc><rt>i</rt></rtc></ruby></p>",
    );
    assert!(color_box(&f, BLUE).is_some(), "base ink with rtc");
    assert!(color_box(&f, RED).is_some(), "annotation ink in rtc");
}
