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
fn text_combine_upright_paints_two_and_four_digits_horizontally_in_one_em() {
    for (digits, combine) in [("12", "all"), ("1234", "all")] {
        let html = format!(
            "<!DOCTYPE html><style>{BASE} p{{writing-mode:vertical-rl;width:48px;height:160px}}\
             span{{text-combine-upright:{combine}}}</style><p><span>{digits}</span></p>"
        );
        let f = render(&html);
        let b = ink_box(&f, (0, 0, 240, 240)).expect("ink");
        let (w, h) = (b.2 - b.0 + 1, b.3 - b.1 + 1);
        // Combined digits run across the column (horizontal), inside one 32px em cell.
        assert!(w > h, "{digits}: combined ink {b:?} is not horizontal");
        assert!(w <= 34, "{digits}: combined ink {b:?} is wider than one em");
        assert!(
            h <= 34,
            "{digits}: combined ink {b:?} is taller than one em"
        );
        // Without combining, the digits are rotated and advance down the column.
        let none = render(&format!(
            "<!DOCTYPE html><style>{BASE} p{{writing-mode:vertical-rl;width:48px;height:160px}}\
             span{{text-combine-upright:none}}</style><p><span>{digits}</span></p>"
        ));
        let nb = ink_box(&none, (0, 0, 240, 240)).expect("none ink");
        let (nw, nh) = (nb.2 - nb.0 + 1, nb.3 - nb.1 + 1);
        assert!(
            nh > nw,
            "{digits}: uncombined ink {nb:?} should be vertical"
        );
        assert_ne!(f.rgba, none.rgba, "{digits}: combined and none paint alike");
    }
}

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
fn an_orthogonal_box_is_sized_by_the_fallback_available_size() {
    // The body's height is auto, so the vertical box's `height: 50%` (its inline size) resolves
    // against the viewport height (CSS Writing Modes 4 section 7.3.1): 120 of 240 px. Its
    // `width` (the block size) is 40 px; an unsized one fills the fallback minus its margins.
    let f = render(&format!(
        "<!DOCTYPE html><style>{BASE} div{{writing-mode:vertical-rl;background:#000}}\
         #a{{width:40px;height:50%}}\
         #b{{width:20px;margin:10px 0 30px 100px}}</style>\
         <div id=a></div><div id=b></div>"
    ));
    // #a: x 0..40, y 0..120.
    assert!(dark(&f, 20, 5) && dark(&f, 20, 115) && dark(&f, 39, 60));
    assert!(!dark(&f, 20, 125) && !dark(&f, 45, 60));
    // #b starts below #a with a 10px margin (120 + 10), at x 100..120, 240 - 40 = 200px tall
    // (it overflows the viewport; only the visible part is checked).
    assert!(!dark(&f, 110, 125));
    assert!(dark(&f, 110, 135) && dark(&f, 110, 235));
    assert!(!dark(&f, 95, 200) && !dark(&f, 125, 200));
}

#[test]
fn a_horizontal_box_inside_a_vertical_container_paints_in_its_own_axes() {
    for (mode, inside, outside) in [("vertical-lr", 20, 100), ("vertical-rl", 100, 20)] {
        let f = render(&format!(
            "<!DOCTYPE html><style>{BASE}\
             div.v{{writing-mode:{mode};width:160px;height:120px}}\
             div.h{{width:50%;height:40px;background:#000}}</style>\
             <div class=v><div class=h></div></div>"
        ));
        // The horizontal child is 50% of the vertical parent's block size (160): 80 wide and
        // 40 tall, at the left (vertical-lr) or right (vertical-rl) of the parent's 160px width.
        assert!(dark(&f, inside, 20), "{mode}: ink inside the child");
        assert!(!dark(&f, outside, 20), "{mode}: ink outside the child");
        assert!(!dark(&f, inside, 60), "{mode}: child is only 40 tall");
    }
}

// ------------------------------------ decorations and emphasis in vertical text

fn is_col(f: &Frame, x: u32, y: u32, c: [u8; 3]) -> bool {
    let i = ((y * f.width + x) * 4) as usize;
    let d = |a: u8, b: u8| (i32::from(a) - i32::from(b)).abs() < 60;
    d(f.rgba[i], c[0]) && d(f.rgba[i + 1], c[1]) && d(f.rgba[i + 2], c[2])
}

const RED: [u8; 3] = [255, 0, 0];
const BLUE: [u8; 3] = [0, 0, 255];
const GREEN: [u8; 3] = [0, 128, 0];

/// The bounding box `(x0, y0, x1, y1)` of the pixels of colour `c`.
fn color_box(f: &Frame, c: [u8; 3]) -> Option<(u32, u32, u32, u32)> {
    let mut b: Option<(u32, u32, u32, u32)> = None;
    for y in 0..f.height {
        for x in 0..f.width {
            if is_col(f, x, y, c) {
                b = Some(match b {
                    None => (x, y, x, y),
                    Some((a, c0, d, e)) => (a.min(x), c0.min(y), d.max(x), e.max(y)),
                });
            }
        }
    }
    b
}

fn vpage(mode: &str, pdecl: &str, decoration: &str) -> Frame {
    render(&format!(
        "<!DOCTYPE html><style>body{{margin:0;background:#fff}}\
         p{{margin:10px;width:120px;height:200px;writing-mode:{mode};\
         font:32px sans-serif;color:#000;{pdecl}}}\
         span{{{decoration}}}</style>\
         <p><span>HHH</span></p>"
    ))
}

#[test]
fn vertical_decorations_paint_along_the_column_on_the_line_relative_sides() {
    // Underline red, overline blue, line-through green: under (the left) for the underline,
    // over (the right) for the overline, and across the glyphs for the line-through, in both
    // vertical writing modes.
    for mode in ["vertical-rl", "vertical-lr"] {
        let ink = |f: &Frame| ink_box(f, (0, 0, 240, 240)).expect("glyph ink");
        let underline = vpage(mode, "", "text-decoration:underline red 2px");
        let ink_u = ink(&underline);
        let red = color_box(&underline, RED).expect("underline painted");
        assert!(
            red.2 < ink_u.0,
            "{mode}: underline {red:?} is not left of the ink {ink_u:?}"
        );
        assert!(
            red.1 <= ink_u.1 + 4 && red.3 + 4 >= ink_u.3,
            "{mode}: underline {red:?} does not run along the glyphs {ink_u:?}"
        );
        let overline = vpage(mode, "", "text-decoration:overline blue 2px");
        let ink_o = ink(&overline);
        let blue = color_box(&overline, BLUE).expect("overline painted");
        assert!(
            blue.0 > ink_o.2,
            "{mode}: overline {blue:?} is not right of the ink {ink_o:?}"
        );
        assert!(
            blue.1 <= ink_o.1 + 4 && blue.3 + 4 >= ink_o.3,
            "{mode}: overline {blue:?} does not run along the glyphs {ink_o:?}"
        );
        let through = vpage(mode, "", "text-decoration:line-through green 2px");
        let ink_l = ink(&through);
        let green = color_box(&through, GREEN).expect("line-through painted");
        assert!(
            green.0 > ink_l.0 && green.2 < ink_l.2,
            "{mode}: line-through {green:?} is not across the ink {ink_l:?}"
        );
        // The ink is a column, not a row of horizontal text.
        assert!(
            ink_l.3 - ink_l.1 > ink_l.2 - ink_l.0 + 8,
            "{mode}: ink {ink_l:?}"
        );
    }
}

#[test]
fn vertical_text_underline_position_left_and_right_paint_on_that_side() {
    let ink = |f: &Frame| ink_box(f, (0, 0, 240, 240)).expect("glyph ink");
    for mode in ["vertical-rl", "vertical-lr"] {
        // Default (auto): underline on the left, overline on the right.
        for (pdecl, underline_right, overline_right) in [
            ("", false, true),
            ("text-underline-position: left;", false, true),
            ("text-underline-position: right;", true, false),
        ] {
            let u = vpage(mode, pdecl, "text-decoration:underline red 2px");
            let iu = ink(&u);
            let red = color_box(&u, RED).expect("underline painted");
            if underline_right {
                assert!(
                    red.0 > iu.2,
                    "{mode} {pdecl}: underline {red:?} not right of ink {iu:?}"
                );
            } else {
                assert!(
                    red.2 < iu.0,
                    "{mode} {pdecl}: underline {red:?} not left of ink {iu:?}"
                );
            }
            let o = vpage(mode, pdecl, "text-decoration:overline blue 2px");
            let io = ink(&o);
            let blue = color_box(&o, BLUE).expect("overline painted");
            if overline_right {
                assert!(
                    blue.0 > io.2,
                    "{mode} {pdecl}: overline {blue:?} not right of ink {io:?}"
                );
            } else {
                assert!(
                    blue.2 < io.0,
                    "{mode} {pdecl}: overline {blue:?} not left of ink {io:?}"
                );
            }
        }
    }
}

#[test]
fn vertical_emphasis_marks_paint_beside_each_character() {
    let ink = |f: &Frame| ink_box(f, (0, 0, 240, 240)).expect("glyph ink");
    for mode in ["vertical-rl", "vertical-lr"] {
        for (position, on_left) in [("", false), ("text-emphasis-position: over left;", true)] {
            let f = vpage(
                mode,
                &format!(
                    "text-emphasis-style: filled circle; text-emphasis-color: red; {position}"
                ),
                "",
            );
            let i = ink(&f);
            let red = color_box(&f, RED).expect("marks painted");
            if on_left {
                assert!(
                    red.2 < i.0,
                    "{mode} {position}: marks {red:?} not left of ink {i:?}"
                );
            } else {
                assert!(
                    red.0 > i.2,
                    "{mode} {position}: marks {red:?} not right of ink {i:?}"
                );
            }
            // Three marks beside the three characters: three separate bands along y, spanning
            // the same length as the glyph column.
            let mut bands = 0;
            let mut in_band = false;
            for y in 0..f.height {
                let has = (0..f.width).any(|x| is_col(&f, x, y, RED));
                if has && !in_band {
                    bands += 1;
                }
                in_band = has;
            }
            assert_eq!(
                bands, 3,
                "{mode} {position}: mark bands along y, box {red:?}"
            );
            assert!(
                red.1 <= i.1 + 8 && red.3 + 8 >= i.3,
                "{mode} {position}: marks {red:?} do not run beside the glyphs {i:?}"
            );
        }
    }
}

#[test]
fn vertical_emphasis_triangle_marks_stay_upright() {
    // A filled triangle points up: upright in vertical text, the wide base is at the bottom
    // (larger y) of each mark; rotated 90° clockwise it would point right.
    for mode in ["vertical-rl", "vertical-lr"] {
        let f = render(&format!(
            "<!DOCTYPE html><style>body{{margin:0;background:#fff}}\
             p{{margin:10px;width:120px;height:120px;writing-mode:{mode};font:32px sans-serif;\
             color:#fff;text-emphasis:filled triangle red}}</style><p>H</p>"
        ));
        let (x0, y0, x1, y1) = color_box(&f, RED).expect("mark painted");
        let count = |rows: std::ops::RangeInclusive<u32>| -> u32 {
            rows.map(|y| (x0..=x1).filter(|&x| is_col(&f, x, y, RED)).count() as u32)
                .sum()
        };
        let h = y1 - y0 + 1;
        assert!(h >= 4, "{mode}: mark box {x0}..{x1} x {y0}..{y1}");
        let top = count(y0..=y0 + h / 4);
        let bottom = count(y1 - h / 4..=y1);
        assert!(
            bottom > top,
            "{mode}: upright triangle has a wider base at the bottom (top {top}, bottom {bottom})"
        );
    }
}

/// The columns (x) of `f` that hold pixels of colour `c` inside `box`.
fn color_columns(f: &Frame, (x0, _y0, x1, _y1): (u32, u32, u32, u32), c: [u8; 3]) -> Vec<u32> {
    (x0..=x1)
        .filter(|&x| (0..f.height).any(|y| is_col(f, x, y, c)))
        .collect()
}

/// The rows (y) of `f` that hold pixels of colour `c` inside `box`.
fn color_rows(f: &Frame, (x0, y0, x1, y1): (u32, u32, u32, u32), c: [u8; 3]) -> Vec<u32> {
    (y0..=y1)
        .filter(|&y| (x0..=x1).any(|x| is_col(f, x, y, c)))
        .collect()
}

/// The number of contiguous runs of rows in `rows`.
fn row_runs(rows: &[u32]) -> usize {
    if rows.is_empty() {
        0
    } else {
        1 + rows.windows(2).filter(|w| w[1] != w[0] + 1).count()
    }
}

/// The count of pixels of colour `c` in `f`.
fn color_count(f: &Frame, c: [u8; 3]) -> usize {
    (0..f.width)
        .flat_map(|x| (0..f.height).map(move |y| (x, y)))
        .filter(|&(x, y)| is_col(f, x, y, c))
        .count()
}

#[test]
fn vertical_decoration_styles_and_thickness_paint_along_the_column() {
    for mode in ["vertical-rl", "vertical-lr"] {
        let paint = |deco: &str| -> Frame {
            render(&format!(
                "<!DOCTYPE html><style>body{{margin:0;background:#fff}}\
                 p{{margin:10px;width:120px;height:200px;writing-mode:{mode};\
                 font:32px sans-serif;color:#fff}}\
                 span{{{deco}}}</style><p><span>HgH</span></p>"
            ))
        };
        let solid = paint("text-decoration:underline red 2px solid");
        let sb = color_box(&solid, RED).expect("solid underline");
        let solid_count = color_count(&solid, RED);
        let solid_cols = color_columns(&solid, sb, RED);
        assert_eq!(solid_cols.len(), 2, "{mode}: solid columns {solid_cols:?}");
        assert!(
            sb.3 - sb.1 > 40 && solid_count > 80,
            "{mode}: solid line {sb:?} count {solid_count} does not run along the column"
        );

        // Thickness is the width across the column (physical x), not along it.
        let thick = paint("text-decoration:underline red 6px solid");
        let tb = color_box(&thick, RED).expect("thick underline");
        assert!(
            tb.2 - tb.0 >= sb.2 - sb.0 + 4,
            "{mode}: 6px line {tb:?} vs 2px line {sb:?}"
        );
        assert!(
            color_count(&thick, RED) > solid_count * 2,
            "{mode}: thick line has too few pixels"
        );

        // Dotted and dashed cut the line into pieces along the column (physical y).
        let dotted = paint("text-decoration:underline red 2px dotted");
        let dashed = paint("text-decoration:underline red 2px dashed");
        let db = color_box(&dotted, RED).expect("dotted underline");
        let hab = color_box(&dashed, RED).expect("dashed underline");
        let dc = color_count(&dotted, RED);
        let hc = color_count(&dashed, RED);
        assert!(dc > 0 && hc > 0, "{mode}: no dotted/dashed pixels");
        assert!(
            dc < solid_count && hc < solid_count,
            "{mode}: dotted {dc} / dashed {hc} vs solid {solid_count}"
        );
        assert!(
            row_runs(&color_rows(&dotted, db, RED)) >= 4,
            "{mode}: dotted line is not broken along the column"
        );
        assert!(
            row_runs(&color_rows(&dashed, hab, RED)) >= 4,
            "{mode}: dashed line is not broken along the column"
        );

        // Double draws two strokes across the column with a gap between them.
        let double = paint("text-decoration:underline red 2px double");
        let bb = color_box(&double, RED).expect("double underline");
        let cols = color_columns(&double, bb, RED);
        assert!(
            cols.len() >= solid_cols.len() + 2 && cols.len() < bb.2 as usize - bb.0 as usize + 1,
            "{mode}: double line columns {cols:?} in {bb:?}"
        );
        let gap = (bb.0 + 1..bb.2).find(|&x| !cols.contains(&x));
        assert!(gap.is_some(), "{mode}: double line {cols:?} has no gap");

        // Wavy steps across the column, so it reaches more than one side of its centre.
        let wavy = paint("text-decoration:underline red 2px wavy");
        let wb = color_box(&wavy, RED).expect("wavy underline");
        let wcols = color_columns(&wavy, wb, RED);
        assert!(
            wcols.len() >= solid_cols.len() + 2,
            "{mode}: wavy line columns {wcols:?} vs solid {solid_cols:?}"
        );
    }
}

#[test]
fn vertical_skip_ink_cuts_the_underline_around_the_glyph_ink() {
    let page = |mode: &str, skip: &str| -> Frame {
        render(&format!(
            "<!DOCTYPE html><style>body{{margin:0;background:#fff}}\
             p{{margin:10px;width:120px;height:200px;writing-mode:{mode};\
             font:32px sans-serif;color:transparent;text-underline-offset:-6px;\
             text-decoration-skip-ink:{skip}}}\
             span{{text-decoration:underline red 2px}}</style>\
             <p><span>HHHH</span></p>"
        ))
    };
    for mode in ["vertical-rl", "vertical-lr"] {
        // With skip-ink off the underline is one continuous line along the column.
        let none = page(mode, "none");
        let nb = color_box(&none, RED).expect("underline painted");
        let nrows = color_rows(&none, nb, RED);
        assert!(
            row_runs(&nrows) == 1 && nrows.len() > 80,
            "{mode}: underline without skip-ink {nb:?} is not continuous"
        );
        // With skip-ink auto the glyph ink cuts gaps along the column, leaving only the small
        // pieces between the four characters.
        let auto = page(mode, "auto");
        let ab = color_box(&auto, RED).expect("skipped underline pieces painted");
        let arows = color_rows(&auto, ab, RED);
        let ac = color_count(&auto, RED);
        let nc = color_count(&none, RED);
        assert!(
            ac * 4 < nc,
            "{mode}: skip-ink painted {ac} px, without it {nc} px"
        );
        assert!(
            row_runs(&arows) >= 2 && arows.len() < nrows.len() / 4,
            "{mode}: skip-ink rows {arows:?} vs none {nrows:?}"
        );
    }
}

#[test]
fn text_combine_upright_combines_across_inline_element_boundaries_when_painted() {
    let page = |inner: &str| {
        format!(
            "<!DOCTYPE html><style>{BASE} p{{writing-mode:vertical-rl;width:48px;height:160px}}\
             span{{text-combine-upright:all}}</style><p>{inner}</p>"
        )
    };
    let single = render(&page("<span>123</span>"));
    for markup in [
        "<span>1<span>2</span>3</span>",
        "<span>1</span><span>2</span><span>3</span>",
    ] {
        let split = render(&page(markup));
        assert_eq!(
            split.rgba, single.rgba,
            "digits across inline element boundaries do not paint as one composition: {markup}"
        );
    }
    let nested = render(&page("<span>1<span>2</span>3</span>"));
    let b = ink_box(&nested, (0, 0, 240, 240)).expect("ink");
    let (w, h) = (b.2 - b.0 + 1, b.3 - b.1 + 1);
    assert!(w > h, "combined ink {b:?} is not horizontal");
    assert!(
        w <= 34 && h <= 34,
        "combined ink {b:?} is wider than one em"
    );
}

#[test]
fn text_combine_upright_has_no_effect_in_horizontal_writing_modes() {
    let page = |combine: &str| {
        format!(
            "<!DOCTYPE html><style>{BASE} p{{writing-mode:horizontal-tb}}\
             span{{text-combine-upright:{combine}}}</style><p><span>12</span></p>"
        )
    };
    let all = render(&page("all"));
    let none = render(&page("none"));
    assert_eq!(
        all.rgba, none.rgba,
        "text-combine-upright changed horizontal writing-mode text"
    );
    // A horizontal (orthogonal) inline-block inside a vertical paragraph inherits the property
    // but its own writing mode is horizontal, so it does not combine either.
    let orth = |combine: &str| {
        format!(
            "<!DOCTYPE html><style>{BASE} p{{writing-mode:vertical-rl;width:48px;height:160px}}\
             span{{display:inline-block;writing-mode:horizontal-tb;\
             text-combine-upright:{combine}}}</style><p><span>12</span></p>"
        )
    };
    let all = render(&orth("all"));
    let none = render(&orth("none"));
    assert_eq!(
        all.rgba, none.rgba,
        "text-combine-upright changed a horizontal inline-block's text"
    );
}
