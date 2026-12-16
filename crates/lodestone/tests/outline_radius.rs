//! End to end: `outline` follows `border-radius` (CSS UI 4): the outline's curve is the border
//! edge grown by `outline-offset` (shrunk, clamped at 0, for a negative one), every outline style
//! works along it, and an inline element gets one ring per line fragment.

use lode_layout::{LayoutBox, Rect, Size};
use lodestone::{AllowAll, Engine, EngineConfig, Frame, Url, ViewConfig};

fn render(html: &str, w: u32, h: u32) -> Frame {
    let engine = Engine::new(EngineConfig::default());
    let mut view = engine.create_view(
        ViewConfig {
            width: w,
            height: h,
            scale_factor: 1.0,
        },
        Box::new(AllowAll),
    );
    view.load_html(html, Url::parse("https://example.test/").unwrap());
    view.render()
}

fn px(f: &Frame, x: i32, y: i32) -> [u8; 4] {
    let (x, y) = (x as u32, y as u32);
    let i = ((y * f.width + x) * 4) as usize;
    let c = [f.rgba[i], f.rgba[i + 1], f.rgba[i + 2], f.rgba[i + 3]];
    // Snap anti-aliased edge pixels that are close to one of the colours the tests look for.
    let dist = |k: [u8; 4]| (0..3).map(|j| c[j].abs_diff(k[j]) as u32).sum::<u32>();
    [RED, BLUE, WHITE]
        .into_iter()
        .find(|&k| dist(k) <= 130)
        .unwrap_or(c)
}

const WHITE: [u8; 4] = [255, 255, 255, 255];
const RED: [u8; 4] = [255, 0, 0, 255];
const BLUE: [u8; 4] = [0, 0, 255, 255];
/// The UA focus colour of `outline-style: auto`.
const FOCUS: [u8; 4] = [0x1A, 0x73, 0xE8, 255];

/// Whether `c` is the focus colour or an anti-aliased blend with white or the grey background.
fn is_focus(c: [u8; 4]) -> bool {
    c[2] > 180 && i32::from(c[2]) > i32::from(c[0]) + 50
}

/// A box at (40, 40), 100x100, `style` on it; the page is 200x200.
fn page(style: &str) -> String {
    format!(
        "<!DOCTYPE html><style>body{{margin:0;background:#fff}}\
         #b{{position:absolute;left:40px;top:40px;width:100px;height:100px;{style}}}</style>\
         <div id=b></div>"
    )
}

fn on_ring(f: &Frame, cx: f32, cy: f32, r: f32, deg: f32) -> [u8; 4] {
    let a = deg.to_radians();
    px(
        f,
        (cx + r * a.cos()).round() as i32,
        (cy + r * a.sin()).round() as i32,
    )
}

#[test]
fn positive_offset_grows_the_radius_and_leaves_a_gap() {
    // Border radius 30, outline 6px at offset 4: the curve has radius 30 + 4 = 34 inside and
    // 40 outside, centred on the corner arc centre (70, 70).
    let f = render(
        &page("border-radius:30px;background:#ccc;outline:6px solid #f00;outline-offset:4px"),
        200,
        200,
    );
    for deg in [200.0, 225.0, 250.0] {
        assert_eq!(on_ring(&f, 70.0, 70.0, 37.0, deg), RED, "{deg}");
        assert_eq!(on_ring(&f, 70.0, 70.0, 42.5, deg), WHITE, "{deg}");
        // The gap between the border edge (radius 30) and the outline (34).
        assert_eq!(on_ring(&f, 70.0, 70.0, 32.0, deg), WHITE, "{deg}");
    }
    // The square corner of the outer rectangle is not painted.
    assert_eq!(px(&f, 31, 31), WHITE);
    // The straight edges: y 30..36 is the ring, 36..40 the gap.
    assert_eq!(px(&f, 90, 33), RED);
    assert_eq!(px(&f, 90, 38), WHITE);
    assert_eq!(px(&f, 33, 90), RED);
    assert_eq!(px(&f, 146 + 3, 90), RED);
    // A square box keeps square corners whatever the offset.
    let sq = render(
        &page("background:#ccc;outline:6px solid #f00;outline-offset:4px"),
        200,
        200,
    );
    assert_eq!(px(&sq, 31, 31), RED);
}

#[test]
fn negative_offset_shrinks_the_radius_and_zero_clamps() {
    // Offset -10, width 6: the outer edge is 4px inside the border box with radius 30 - 4 = 26
    // (corner centre (70, 70)), the inner edge has radius 20.
    let f = render(
        &page("border-radius:30px;background:#ccc;outline:6px solid #f00;outline-offset:-10px"),
        200,
        200,
    );
    for deg in [200.0, 225.0, 250.0] {
        assert_eq!(on_ring(&f, 70.0, 70.0, 23.0, deg), RED, "{deg}");
        assert_eq!(
            on_ring(&f, 70.0, 70.0, 28.0, deg),
            [204, 204, 204, 255],
            "{deg}"
        );
        assert_eq!(
            on_ring(&f, 70.0, 70.0, 17.0, deg),
            [204, 204, 204, 255],
            "{deg}"
        );
    }
    assert_eq!(px(&f, 90, 46), RED);
    assert_eq!(px(&f, 90, 42), [204, 204, 204, 255]);
    // A small radius that the negative offset overshoots becomes a square corner (clamped at 0):
    // the outer rectangle starts at (44, 44).
    let clamped = render(
        &page("border-radius:5px;background:#ccc;outline:6px solid #f00;outline-offset:-10px"),
        200,
        200,
    );
    assert_eq!(px(&clamped, 44, 44), RED);
    assert_eq!(px(&clamped, 45, 45), RED);
    // With radius 30 the same corner pixel is not painted.
    assert_ne!(px(&f, 44, 44), RED);
}

/// Circle of radius 50 centred (90, 90); the ring around it of an outline of width 6.
fn ring_samples(f: &Frame, r: f32) -> Vec<bool> {
    (0..360)
        .map(|d| on_ring(f, 90.0, 90.0, r, d as f32) == RED)
        .collect()
}

fn runs(v: &[bool]) -> usize {
    v.windows(2).filter(|w| !w[0] && w[1]).count() + usize::from(v[0] && !v[v.len() - 1])
}

#[test]
fn every_outline_style_follows_the_curve() {
    let circle = |style: &str, offset: i32| {
        render(
            &page(&format!(
                "border-radius:50px;outline:6px {style} #f00;outline-offset:{offset}px"
            )),
            200,
            200,
        )
    };
    // Solid: unbroken all the way round, at the middle of the ring (radius 50 + 3).
    let solid = circle("solid", 0);
    assert!(ring_samples(&solid, 53.0).iter().all(|&b| b));
    assert!(ring_samples(&solid, 47.0).iter().all(|&b| !b));
    assert!(ring_samples(&solid, 59.0).iter().all(|&b| !b));
    // Dashed and dotted have gaps along the curve (also on the diagonals), dotted more pieces.
    let dashed = ring_samples(&circle("dashed", 0), 53.0);
    let dotted = ring_samples(&circle("dotted", 0), 53.0);
    assert!(dashed.iter().any(|&b| b) && dashed.iter().any(|&b| !b));
    assert!(dotted.iter().any(|&b| b) && dotted.iter().any(|&b| !b));
    let (nd, nt) = (runs(&dashed), runs(&dotted));
    assert!((4..=40).contains(&nd), "{nd}");
    assert!(nt > nd, "{nt} {nd}");
    // Double: two rings with a gap between (thirds of the width: radius 51, 53, 55).
    let double = circle("double", 0);
    let share = |v: Vec<bool>| v.iter().filter(|&&b| b).count() as f32 / v.len() as f32;
    assert!(share(ring_samples(&double, 51.0)) > 0.6);
    assert!(share(ring_samples(&double, 53.0)) < 0.15);
    assert!(share(ring_samples(&double, 55.0)) > 0.6);
    // Negative and positive offsets move the ring along (centre radius 50 + offset + 3).
    let inner = circle("solid", -20);
    assert!(ring_samples(&inner, 33.0).iter().all(|&b| b));
    assert!(ring_samples(&inner, 53.0).iter().all(|&b| !b));
    let outer = circle("dashed", 10);
    let outer_ring = ring_samples(&outer, 63.0);
    assert!(outer_ring.iter().any(|&b| b) && outer_ring.iter().any(|&b| !b));
    assert!(ring_samples(&outer, 53.0).iter().all(|&b| !b));
    // Groove, ridge, inset and outset draw solid along the curve.
    for style in ["groove", "ridge", "inset", "outset"] {
        let f = circle(style, 0);
        // The ring is there all the way round (shades may differ from the pure colour).
        assert!(
            (0..360).all(|d| on_ring(&f, 90.0, 90.0, 53.0, d as f32) != WHITE),
            "{style}"
        );
        assert!(ring_samples(&f, 47.0).iter().all(|&b| !b), "{style}");
    }
}

/// Samples of `r` on the ring around (90, 90) that look red (the 3D outline styles paint
/// shades, so they are not the pure colour of the outline).
fn reddish(f: &Frame, r: f32) -> Vec<bool> {
    (0..360)
        .map(|d| {
            let c = on_ring(f, 90.0, 90.0, r, d as f32);
            let (r, g, b) = (i32::from(c[0]), i32::from(c[1]), i32::from(c[2]));
            r > 100 && r > g + 40 && r > b + 40
        })
        .collect()
}

fn share(v: &[bool]) -> f32 {
    v.iter().filter(|&&b| b).count() as f32 / v.len() as f32
}

#[test]
fn auto_outline_follows_the_curve_and_is_two_focus_pixels() {
    // `outline-style: auto` is the focus ring: two pixels in the UA focus colour, whatever
    // the author's width and colour, following border-radius 20 (the box is 40..140 x 40..140).
    let f = render(
        &page("border-radius:20px;background:#ccc;outline:6px auto #f00"),
        200,
        200,
    );
    // The straight top edge: the ring spans y 38..40, not the author's 6 px ring (y 34..40).
    assert_eq!(px(&f, 90, 38), FOCUS);
    assert_eq!(px(&f, 90, 39), FOCUS);
    assert_eq!(px(&f, 90, 36), WHITE);
    assert_eq!(px(&f, 90, 20), WHITE);
    // The curve around the top-left corner (centre 60, 60): radii 20..22, so the square
    // corner (39, 39) is not painted and the ring passes near (45, 45).
    assert_eq!(px(&f, 39, 39), WHITE);
    let a = 225.0_f32.to_radians();
    let at = |r: f32| {
        let x = (60.0 + r * a.cos()).round() as i32;
        let y = (60.0 + r * a.sin()).round() as i32;
        (x, y)
    };
    // Some pixel on the diagonal inside the 20..22 band is the focus colour (anti-aliased).
    let near: Vec<[u8; 4]> = (-2..=2)
        .map(|d| {
            let (x, y) = at(21.0);
            px(&f, x + d, y + d)
        })
        .collect();
    assert!(near.iter().any(|&c| is_focus(c)), "{near:?}");
    // Beyond the outer radius (22) on the diagonal is the white page.
    assert_eq!(px(&f, 43, 43), WHITE);
}

#[test]
fn an_inline_auto_outline_is_the_focus_ring_on_each_fragment() {
    let html = INLINE.replace("outline:3px solid #00f;XX", "outline:6px auto #f00;XX");
    let boxes = inline_boxes(&html);
    assert_eq!(boxes.len(), 2, "{boxes:?}");
    let f = render(&html, 400, 300);
    for r in &boxes {
        let cy = (r.y + r.height / 2.0) as i32;
        // The ring is two pixels immediately outside the fragment's border box, in the UA
        // focus colour (the fragment's x is fractional, so the pixels are anti-aliased).
        let left = |d: f32| {
            let inside = (r.x - 2.0..r.x).contains(&(d + 0.5));
            (d, inside)
        };
        for x in (r.x - 4.0).floor() as i32..=(r.x + 1.0).ceil() as i32 {
            let (_, inside) = left(x as f32);
            let c = px(&f, x, cy);
            if inside {
                assert!(is_focus(c), "{r:?} left x {x}: {c:?}");
            } else {
                assert!(!is_focus(c), "{r:?} outside x {x}: {c:?}");
            }
        }
        let right = r.x + r.width;
        for x in (right - 1.0).floor() as i32..=(right + 4.0).ceil() as i32 {
            let inside = (right..right + 2.0).contains(&(x as f32 + 0.5));
            let c = px(&f, x, cy);
            if inside {
                assert!(is_focus(c), "{r:?} right x {x}: {c:?}");
            } else {
                assert!(!is_focus(c), "{r:?} right outside x {x}: {c:?}");
            }
        }
    }
}

#[test]
fn every_outline_style_follows_a_positive_and_a_negative_offset() {
    let circle = |style: &str, offset: i32| {
        render(
            &page(&format!(
                "border-radius:50px;outline:6px {style} #f00;outline-offset:{offset}px"
            )),
            200,
            200,
        )
    };
    // Offset +10: the ring runs from radius 60 to 66. Offset -20: from 30 to 36, inside the
    // border box (the ring's centre is at 50 + offset + 3).
    for (offset, centre) in [(10, 63.0), (-20, 33.0)] {
        for style in [
            "solid", "dashed", "dotted", "double", "groove", "ridge", "inset", "outset",
        ] {
            let f = circle(style, offset);
            // The unshifted ring (radius 50 + 3) is empty, as are the 6 px either side of
            // the ring at its new radius.
            assert!(
                ring_samples(&f, 53.0).iter().all(|&b| !b),
                "{style} {offset} unshifted"
            );
            assert!(
                ring_samples(&f, centre - 6.0).iter().all(|&b| !b),
                "{style} {offset} inner"
            );
            assert!(
                ring_samples(&f, centre + 6.0).iter().all(|&b| !b),
                "{style} {offset} outer"
            );
            let ring = reddish(&f, centre);
            match style {
                // Solid and the 3D styles paint the whole ring (solid exactly, the others
                // with shades).
                "solid" => assert_eq!(ring_samples(&f, centre), vec![true; 360], "solid {offset}"),
                "groove" | "ridge" | "inset" | "outset" => {
                    assert!(share(&ring) > 0.95, "{style} {offset} {}", share(&ring));
                }
                // Dashed and dotted keep their gaps along the curve, dotted in more pieces.
                "dashed" | "dotted" => {
                    assert!(
                        ring.iter().any(|&b| b) && ring.iter().any(|&b| !b),
                        "{style}"
                    );
                    assert!((4..=40).contains(&runs(&ring)), "{style} {offset}");
                }
                // Double is two rings at the thirds of the width with a gap between them.
                "double" => {
                    assert!(
                        share(&reddish(&f, centre - 2.0)) > 0.6,
                        "double {offset} inner"
                    );
                    assert!(share(&reddish(&f, centre)) < 0.3, "double {offset} middle");
                    assert!(
                        share(&reddish(&f, centre + 2.0)) > 0.6,
                        "double {offset} outer"
                    );
                }
                _ => unreachable!(),
            }
        }
    }
}

// ---- inline elements ----

fn inline_boxes(html: &str) -> Vec<Rect> {
    fn walk(b: &LayoutBox, out: &mut Vec<Rect>) {
        for l in &b.lines {
            out.extend(l.inline_boxes.iter().map(|i| i.rect));
        }
        for c in &b.children {
            walk(c, out);
        }
    }
    let doc = lode_html::parse(html);
    let author = lode_css::author_stylesheets(&doc);
    let mut sheets = vec![lode_css::user_agent_stylesheet()];
    sheets.extend(author.iter());
    let styles = lode_css::compute_styles(&doc, &sheets);
    let fonts = lode_text::FontContext::with_bundled_fonts();
    let tree = lode_layout::layout(
        &doc,
        &styles,
        &fonts,
        Size {
            width: 400.0,
            height: 300.0,
        },
    )
    // The layout is parent-relative; the assertions are about document px.
    .into_absolute();
    let mut out = Vec::new();
    if let Some(r) = &tree.root {
        walk(r, &mut out);
    }
    out
}

const INLINE: &str = "<!DOCTYPE html><style>body{margin:0;background:#fff}\
    p{position:absolute;left:20px;top:20px;width:150px;margin:0;font:20px/40px sans-serif}\
    span{outline:3px solid #00f;XX}</style>\
    <p>aa <span>bbbbbb bbbbbb bbbb</span> cc";

#[test]
fn an_inline_outline_is_one_ring_per_line_fragment() {
    let html = INLINE.replace("XX", "");
    let boxes = inline_boxes(&html);
    assert_eq!(boxes.len(), 2, "{boxes:?}");
    let f = render(&html, 400, 300);
    for r in &boxes {
        let (cx, cy) = ((r.x + r.width / 2.0) as i32, (r.y + r.height / 2.0) as i32);
        // The ring is drawn outside the fragment's border box, closed on both ends (each line
        // fragment has its own left and right edge), and nothing in between at the middle.
        assert_eq!(px(&f, r.x as i32 - 2, cy), BLUE, "{r:?} left");
        assert_eq!(px(&f, (r.x + r.width) as i32 + 1, cy), BLUE, "{r:?} right");
        assert_eq!(px(&f, cx, r.y as i32 - 2), BLUE, "{r:?} top");
        assert_eq!(
            px(&f, cx, (r.y + r.height) as i32 + 1),
            BLUE,
            "{r:?} bottom"
        );
        // Outside the ring: white.
        assert_eq!(px(&f, r.x as i32 - 5, cy), WHITE, "{r:?}");
    }
    // Without an outline nothing of that is painted.
    let plain = render(&INLINE.replace("outline:3px solid #00f;XX", ""), 400, 300);
    assert!(plain.rgba.chunks(4).all(|p| p[2] == p[0]));
}

#[test]
fn inline_outline_has_rounded_corners_and_follows_offset_and_style() {
    let html = INLINE.replace("XX", "border-radius:10px;outline-offset:2px");
    let boxes = inline_boxes(&html);
    let f = render(&html, 400, 300);
    for r in &boxes {
        // The square outer corner is cut off by the curve.
        let (ox, oy) = (r.x as i32 - 5, r.y as i32 - 5);
        assert_eq!(px(&f, ox, oy), WHITE, "{r:?}");
        // The ring (offset 2, width 3) is 2..5 px outside the edge in the middle of the side.
        let cy = (r.y + r.height / 2.0) as i32;
        assert_eq!(px(&f, r.x as i32 - 4, cy), BLUE);
        assert_eq!(px(&f, r.x as i32 - 1, cy), WHITE);
    }
    // A dashed ring has gaps along each fragment's top edge.
    let dashed = INLINE.replace("outline:3px solid #00f;XX", "outline:3px dashed #00f");
    let b = &inline_boxes(&dashed)[1];
    let f = render(&dashed, 400, 300);
    let y = b.y as i32 - 2;
    let row: Vec<bool> = (b.x as i32 + 4..(b.x + b.width) as i32 - 4)
        .map(|x| px(&f, x, y) == BLUE)
        .collect();
    assert!(row.iter().any(|&p| p) && row.iter().any(|&p| !p), "{row:?}");
}

#[test]
fn an_inline_outline_negative_offset_shrinks_its_ring() {
    let html = INLINE.replace("XX", "outline-offset:-2px");
    let boxes = inline_boxes(&html);
    assert_eq!(boxes.len(), 2, "{boxes:?}");
    let f = render(&html, 400, 300);
    for r in &boxes {
        let cy = (r.y + r.height / 2.0) as i32;
        // Offset -2 and width 3: the ring runs from 1px outside the edge to 2px inside it.
        assert_eq!(px(&f, r.x as i32, cy), BLUE, "{r:?} left");
        assert_eq!(px(&f, r.x as i32 + 1, r.y as i32 + 1), BLUE, "{r:?} top");
        assert_eq!(px(&f, (r.x + r.width) as i32, cy), BLUE, "{r:?} right");
        // Outside the ring, the white page.
        assert_eq!(px(&f, r.x as i32 - 4, cy), WHITE, "{r:?} left outside");
    }
}

#[test]
fn inline_outline_follows_visibility_and_opacity() {
    let hidden = render(&INLINE.replace("XX", "visibility:hidden"), 400, 300);
    assert!(hidden.rgba.chunks(4).all(|p| p[2] == p[0]));
    let faded = render(
        &INLINE
            .replace("XX", "")
            .replace("<p>", "<p style=opacity:.5>"),
        400,
        300,
    );
    assert!(
        faded
            .rgba
            .chunks(4)
            .any(|p| u16::from(p[2]) > u16::from(p[0]) + 50 && p[0] > 100)
    );
}

#[test]
fn outline_ring_count_of_inline_fragments_is_capped() {
    // One word per line in a 1px wide paragraph: far more fragments than the cap.
    let words = "w ".repeat(lode_paint::MAX_INLINE_OUTLINES + 500);
    let html = format!(
        "<!DOCTYPE html><style>p{{width:1px;margin:0}}span{{outline:1px solid #00f}}</style>\
         <p><span>{words}</span>"
    );
    let doc = lode_html::parse(&html);
    let author = lode_css::author_stylesheets(&doc);
    let mut sheets = vec![lode_css::user_agent_stylesheet()];
    sheets.extend(author.iter());
    let styles = lode_css::compute_styles(&doc, &sheets);
    let fonts = lode_text::FontContext::with_bundled_fonts();
    let tree = lode_layout::layout(
        &doc,
        &styles,
        &fonts,
        Size {
            width: 400.0,
            height: 300.0,
        },
    );
    let list = lode_paint::build_display_list(&tree);
    let rings = list
        .items
        .iter()
        .filter(|i| {
            matches!(
                i,
                lode_paint::DisplayItem::Border { .. }
                    | lode_paint::DisplayItem::RoundedBorder { .. }
            )
        })
        .count();
    assert_eq!(rings, lode_paint::MAX_INLINE_OUTLINES);
}
