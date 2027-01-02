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

fn green(p: [u8; 4]) -> bool {
    p[1] > 160 && p[0] < 120 && p[2] < 120
}

#[test]
fn mspace_paints_its_box_and_ignores_its_children() {
    let f = render(
        "<!DOCTYPE html><style>body{margin:0;background:#fff}</style>\
         <math><mspace width=\"120px\" height=\"80px\" style=\"background:#0f0\">\
         Text Node <mtext style=\"color:#f00\">x</mtext></mspace></math>",
    );
    let g = ink_box(&f, green).expect("green mspace box");
    assert_eq!(g.0, 0);
    assert_eq!(g.1, 0);
    assert_eq!(g.2, 119);
    assert_eq!(g.3, 79);
    assert!(ink_box(&f, red).is_none(), "mspace children must not paint");
}

#[test]
fn mspace_width_shifts_the_next_box_and_baselines_align() {
    let f = render(
        "<!DOCTYPE html><style>body{margin:0;background:#fff}</style>\
         <math><mspace width=\"40px\" height=\"20px\" style=\"background:#f00\"/>\
         <mspace width=\"30px\" height=\"10px\" depth=\"20px\" style=\"background:#00f\"/>\
         </math>",
    );
    let r = ink_box(&f, red).expect("red");
    let b = ink_box(&f, blue).expect("blue");
    // Widths are the attributes, side by side with no spacing.
    assert_eq!(r.2 - r.0 + 1, 40);
    assert_eq!(b.2 - b.0 + 1, 30);
    assert_eq!(b.0, r.2 + 1);
    // Baselines align: the second box has a 10px ascent and a 20px depth, so its top is 10px
    // below the 20px-tall first box and its bottom 20px below it.
    assert_eq!(b.1, r.1 + 10);
    assert_eq!(b.3 - b.1 + 1, 30);
}

#[test]
fn mrow_unknown_and_grouping_elements_lay_children_in_a_row() {
    let f = render(
        "<!DOCTYPE html><style>body{margin:0;background:#fff}</style>\
         <math><unknownEl><mspace width=\"30px\" height=\"10px\" style=\"background:#f00\"/>\
         <mspace width=\"25px\" height=\"10px\" style=\"background:#00f\"/></unknownEl></math>",
    );
    let r = ink_box(&f, red).expect("red");
    let b = ink_box(&f, blue).expect("blue");
    assert_eq!(r.2 - r.0 + 1, 30);
    assert_eq!(b.0, r.2 + 1);
    assert_eq!(b.2 - b.0 + 1, 25);
    assert_eq!(r.1, b.1);
}

#[test]
fn semantics_and_maction_show_only_their_first_child() {
    for tag in ["semantics", "maction"] {
        let html = format!(
            "<!DOCTYPE html><style>body{{margin:0;background:#fff}}</style>\
             <math><{tag}><mspace width=\"30px\" height=\"10px\" style=\"background:#00f\"/>\
             <mspace width=\"30px\" height=\"10px\" style=\"background:#f00\"/>\
             </{tag}></math>"
        );
        let f = render(&html);
        let b = ink_box(&f, blue).unwrap_or_else(|| panic!("blue in {tag}"));
        assert_eq!(b.2 - b.0 + 1, 30, "{tag}");
        assert!(ink_box(&f, red).is_none(), "{tag} painted a later child");
    }
}

#[test]
fn rows_paint_in_tree_order_across_overlapping_margins() {
    let f = render(
        "<!DOCTYPE html><style>body{margin:0;background:#fff}</style>\
         <math><mrow><mspace width=\"40px\" height=\"20px\" style=\"background:#f00\"/>\
         <mspace width=\"40px\" height=\"20px\" style=\"background:#00f;margin-left:-20px\"/>\
         </mrow></math>",
    );
    let r = ink_box(&f, red).expect("red");
    let b = ink_box(&f, blue).expect("blue");
    // The blue box overlaps the last 20px of the red one and paints above it.
    assert_eq!(r.0, 0);
    assert_eq!(r.2, 19);
    assert_eq!(b.0, 20);
    assert_eq!(b.2, 59);
}

#[test]
fn inline_math_preferred_width_is_the_sum_of_its_rows() {
    let f = render(
        "<!DOCTYPE html><style>body{margin:0;background:#fff}</style>\
         <div style=\"width:200px\"><math><mrow><mspace width=\"60px\" height=\"10px\" style=\"background:#f00\"/>\
         <mspace width=\"60px\" height=\"10px\" style=\"background:#00f\"/></mrow></math></div>",
    );
    let r = ink_box(&f, red).expect("red");
    let b = ink_box(&f, blue).expect("blue");
    assert_eq!(r.2 - r.0 + 1, 60);
    assert_eq!(b.0, r.2 + 1);
    assert_eq!(b.2 - b.0 + 1, 60);
    // No line break between the two mspace boxes.
    assert_eq!(r.1, b.1);
}

#[test]
fn block_math_centers_its_content_and_keeps_full_width() {
    let f = render(
        "<!DOCTYPE html><style>body{margin:0;background:#fff}math{background:#0f0}</style>\
         <math display=\"block\"><mspace width=\"100px\" height=\"20px\" style=\"background:#f00\"/></math>",
    );
    // The viewport is 240px wide; the 100px math content is centered: x = 70..169.
    let r = ink_box(&f, red).expect("red");
    assert_eq!(r.0, 70);
    assert_eq!(r.2, 169);
    // The math element itself is block-level and fills the viewport width.
    let g = ink_box(&f, green).expect("green math background");
    assert_eq!(g.0, 0);
    assert_eq!(g.2, 239);
}

#[test]
fn mspace_without_size_or_children_paints_nothing() {
    let f = render(
        "<!DOCTYPE html><style>body{margin:0;background:#fff}</style>\
         <math><mspace style=\"background:#f00\"/><mspace width=\"10px\" height=\"10px\" style=\"background:#00f\"/></math>",
    );
    assert!(ink_box(&f, red).is_none(), "zero-size mspace painted");
    assert!(ink_box(&f, blue).is_some());
}
