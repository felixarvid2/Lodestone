//! End to end: vertical inline flow (`writing-mode: vertical-rl | vertical-lr`) through the
//! parser, the cascade, layout (real fonts) and paint (pixels).

use lodestone::{AllowAll, Engine, EngineConfig, Frame, Url, ViewConfig};

fn render(html: &str) -> Frame {
    let engine = Engine::new(EngineConfig::default());
    let mut view = engine.create_view(
        ViewConfig {
            width: 240,
            height: 240,
            scale_factor: 1.0,
        },
        Box::new(AllowAll),
    );
    view.load_html(html, Url::parse("https://example.test/").unwrap());
    view.render()
}

fn dark(f: &Frame, x: u32, y: u32) -> bool {
    let i = ((y * f.width + x) * 4) as usize;
    f.rgba[i] < 128 && f.rgba[i + 1] < 128 && f.rgba[i + 2] < 128
}

/// The bounding box `(x0, y0, x1, y1)` of the dark pixels in `region`, if any.
fn ink_box(f: &Frame, (x0, y0, x1, y1): (u32, u32, u32, u32)) -> Option<(u32, u32, u32, u32)> {
    let mut b: Option<(u32, u32, u32, u32)> = None;
    for y in y0..y1.min(f.height) {
        for x in x0..x1.min(f.width) {
            if dark(f, x, y) {
                b = Some(match b {
                    None => (x, y, x, y),
                    Some((a, c, d, e)) => (a.min(x), c.min(y), d.max(x), e.max(y)),
                });
            }
        }
    }
    b
}

const BASE: &str = "body{margin:0;background:#fff}p{margin:0;font:32px sans-serif;color:#000}";

#[test]
fn a_vertical_paragraph_paints_a_vertical_column() {
    let f = render(&format!(
        "<!DOCTYPE html><style>{BASE} p{{writing-mode:vertical-rl;width:48px;height:160px}}</style>\
         <p>aa</p>"
    ));
    let b = ink_box(&f, (0, 0, 240, 240)).expect("ink");
    // The two letters advance down the column: much taller than wide.
    let (w, h) = (b.2 - b.0 + 1, b.3 - b.1 + 1);
    assert!(h > w + 8, "ink {b:?} is not a vertical column");
    assert!(h > 30 && w > 8, "ink {b:?}");
    // The column sits at the block-start (right) edge of the 48px box.
    assert!(b.0 >= 8 && b.2 < 48, "ink {b:?} outside the box");
}

#[test]
fn vertical_lines_paint_as_columns_stacked_along_the_block_axis() {
    for (mode, first_is_right) in [("vertical-rl", true), ("vertical-lr", false)] {
        let f = render(&format!(
            "<!DOCTYPE html><style>{BASE} p{{writing-mode:{mode};width:160px;height:60px}}</style>\
             <p>aa aa aa</p>"
        ));
        // Bands of columns that have ink across x (0..96): more than one column.
        let bands = |x0: u32, x1: u32| -> Vec<(u32, u32)> {
            let mut out = Vec::new();
            let mut start = None;
            for x in x0..x1 {
                let has = (0..240).any(|y| dark(&f, x, y));
                match (has, start) {
                    (true, None) => start = Some(x),
                    (false, Some(s)) => {
                        out.push((s, x - 1));
                        start = None;
                    }
                    _ => {}
                }
            }
            if let Some(s) = start {
                out.push((s, x1 - 1));
            }
            out
        };
        let b = bands(0, 160);
        assert!(b.len() >= 3, "{mode}: bands {b:?}");
        let ink = ink_box(&f, (0, 0, 160, 240)).expect("ink");
        if first_is_right {
            assert!(ink.2 > 100, "{mode}: first column should be right: {ink:?}");
        } else {
            assert!(ink.0 < 20, "{mode}: first column should be left: {ink:?}");
        }
    }
}

#[test]
fn mixed_text_orientation_paints_upright_characters_unrotated() {
    // U+26A1 (high voltage) is upright in `mixed` and rotated 90° clockwise in `sideways`.
    for orientation in ["mixed", "sideways"] {
        let f = render(&format!(
            "<!DOCTYPE html><style>{BASE} p{{writing-mode:vertical-rl;width:48px;height:120px;\
             text-orientation:{orientation}}}</style><p>A\u{26A1}</p>"
        ));
        let b = ink_box(&f, (0, 0, 240, 240)).expect("ink");
        assert!(b.3 - b.1 > 20, "{orientation}: ink {b:?}");
        let mixed = render(&format!(
            "<!DOCTYPE html><style>{BASE} p{{writing-mode:vertical-rl;width:48px;height:120px;\
             text-orientation:mixed}}</style><p>A\u{26A1}</p>"
        ));
        let mb = ink_box(&mixed, (0, 0, 240, 240)).expect("mixed ink");
        if orientation == "mixed" {
            // The upright lightning bolt has the same shape as a horizontal one: compare its
            // ink box with the sideways run's, which differs.
            let side = render(&format!(
                "<!DOCTYPE html><style>{BASE} p{{writing-mode:vertical-rl;width:48px;height:120px;\
                 text-orientation:sideways}}</style><p>A\u{26A1}</p>"
            ));
            let sb = ink_box(&side, (0, 0, 240, 240)).expect("sideways ink");
            assert_ne!(mb, sb, "mixed and sideways paint alike");
        }
        let _ = b;
    }
}

#[test]
fn an_orthogonal_box_paints_its_fallback_sized_box() {
    // A vertical box in a horizontal parent with height 50%: the parent's height is auto, so
    // the percentage resolves against the ICB height (240) and the box is 120 tall.
    let f = render(&format!(
        "<!DOCTYPE html><style>{BASE} div{{writing-mode:vertical-rl;width:40px;height:50%;\
         background:#000}}</style><div></div>"
    ));
    let b = ink_box(&f, (0, 0, 240, 240)).expect("ink");
    assert!(b.0 <= 1 && b.2 >= 38 && b.2 <= 42, "ink {b:?}");
    assert!(b.1 <= 1 && b.3 >= 118 && b.3 <= 122, "ink {b:?}");
    // The reverse: a horizontal box in a vertical parent with width 50% resolves against
    // the ICB width (240) and is 120 wide and 40 tall.
    let f = render(&format!(
        "<!DOCTYPE html><style>{BASE} #v{{writing-mode:vertical-lr;height:240px}} \
         #c{{writing-mode:horizontal-tb;width:50%;height:40px;background:#000}}</style>\
         <div id=v><div id=c></div></div>"
    ));
    let b = ink_box(&f, (0, 0, 240, 240)).expect("ink");
    assert!(b.0 <= 1 && b.2 >= 118 && b.2 <= 122, "ink {b:?}");
    assert!(b.1 <= 1 && b.3 >= 38 && b.3 <= 42, "ink {b:?}");
}
