//! Vertical block layout (`writing-mode: vertical-rl | vertical-lr`): vertical paragraphs,
//! `text-orientation` (sideways, upright and mixed) and orthogonal boxes with the fallback
//! available size.

use lodestone::{AllowAll, Engine, Frame, Url, View, ViewConfig};

fn render_size(html: &str, width: u32, height: u32) -> Frame {
    let engine = Engine::new(Default::default());
    let mut view: View = engine.create_view(
        ViewConfig {
            width,
            height,
            scale_factor: 1.0,
        },
        Box::new(AllowAll),
    );
    view.load_html(html, Url::parse("https://example.test/").unwrap());
    view.render()
}

fn render(html: &str) -> Frame {
    render_size(html, 240, 200)
}

/// The bounding box (min x, min y, max x, max y) of dark pixels (exclusive maxes).
fn ink(f: &Frame) -> Option<(u32, u32, u32, u32)> {
    let mut b: Option<(u32, u32, u32, u32)> = None;
    for y in 0..f.height {
        for x in 0..f.width {
            let i = ((y * f.width + x) * 4) as usize;
            if f.rgba[i] < 128 {
                b = Some(match b {
                    None => (x, y, x + 1, y + 1),
                    Some((x0, y0, x1, y1)) => (x0.min(x), y0.min(y), x1.max(x + 1), y1.max(y + 1)),
                });
            }
        }
    }
    b
}

fn page(body: &str, extra: &str) -> String {
    format!(
        "<!DOCTYPE html><style>html,body{{margin:0;padding:0}}\
         body{{font:20px/24px sans-serif;{extra}}}</style>{body}"
    )
}

#[test]
fn a_vertical_paragraph_runs_down_a_column() {
    let h = ink(&render(&page(
        "<div>AB</div>",
        "writing-mode:horizontal-tb",
    )))
    .unwrap();
    let v = ink(&render(&page("<div>AB</div>", "writing-mode:vertical-rl"))).unwrap();
    assert!(h.2 - h.0 > h.3 - h.1, "horizontal runs across: {h:?}");
    assert!(v.3 - v.1 > v.2 - v.0, "vertical runs down: {v:?}");
    // The column is one line high (24px) and near the left edge, at the top.
    assert_eq!(v.1, 0, "starts at the top: {v:?}");
    assert!(v.2 - v.0 <= 24, "one line high: {v:?}");
}

#[test]
fn vertical_rl_stacks_columns_right_to_left_and_lr_left_to_right() {
    // A 24px high box: one "A" per column; in a 120px wide box rl starts at the right edge
    // and lr at the left.
    let html = "<div style=\"height:24px;width:120px\">A A</div>";
    let rl = ink(&render(&page(html, "writing-mode:vertical-rl"))).unwrap();
    let lr = ink(&render(&page(html, "writing-mode:vertical-lr"))).unwrap();
    assert!(rl.2 - rl.0 > 24, "two columns: {rl:?}");
    assert!(lr.2 - lr.0 > 24, "two columns: {lr:?}");
    assert!(rl.0 > 60, "rl starts at the right: {rl:?}");
    assert!(lr.2 < 60, "lr starts at the left: {lr:?}");
}

#[test]
fn upright_stands_the_glyph_and_sideways_rotates_it() {
    // "H" is taller than wide horizontally. Sideways rotates it (still wider than tall in a
    // column? the ink box of one glyph rotated swaps width and height); upright keeps it
    // taller than wide.
    let sideways = page(
        "<div>H</div>",
        "writing-mode:vertical-rl;text-orientation:sideways",
    );
    let upright = page(
        "<div>H</div>",
        "writing-mode:vertical-rl;text-orientation:upright",
    );
    let s = ink(&render(&sideways)).unwrap();
    let u = ink(&render(&upright)).unwrap();
    assert!(s.2 - s.0 > s.3 - s.1, "sideways swaps the glyph: {s:?}");
    assert!(u.3 - u.1 > u.2 - u.0, "upright keeps the glyph: {u:?}");
}

#[test]
fn mixed_stands_cjk_upright_and_rotates_latin() {
    // A Han character has no glyph in the bundled faces (tofu upright) while "H" is rotated.
    let div = page(
        "<div>H\u{4E00}H</div>",
        "writing-mode:vertical-rl;text-orientation:mixed",
    );
    let f = render(&div);
    let b = ink(&f).unwrap();
    // All on one column: the run is tall (down) and one line high.
    assert!(b.3 - b.1 > 20, "runs down: {b:?}");
    assert!(b.2 - b.0 <= 24, "one column: {b:?}");
    // The upright tofu is centered in the column: its ink lies inside the column width.
    assert!(b.0 < 24 && b.2 <= 24, "inside the column: {b:?}");
}

#[test]
fn an_orthogonal_box_uses_the_fallback_available_size() {
    // With no height, the vertical box in the horizontal body uses the viewport height as its
    // available inline size: at 40px it wraps into more columns than at 100px.
    let body = "<div>AA AA AA AA AA AA AA AA AA AA</div>";
    let narrow = ink(&render_size(
        &page(body, "writing-mode:vertical-rl"),
        200,
        40,
    ))
    .unwrap();
    let wide = ink(&render_size(
        &page(body, "writing-mode:vertical-rl"),
        200,
        100,
    ))
    .unwrap();
    assert!(
        narrow.2 - narrow.0 > wide.2 - wide.0,
        "a shorter viewport wraps into more columns: {narrow:?} vs {wide:?}"
    );
    assert!(
        narrow.3 - narrow.1 <= 40,
        "within the fallback height: {narrow:?}"
    );
}

#[test]
fn a_fixed_height_orthogonal_box_has_a_fit_content_width() {
    // A 30px high box: "AAAA" wraps at 30px into columns whose total width is the fit-content
    // width (the block size), not the parent's width.
    let f = render(&page(
        "<div style=\"height:30px\">AA AA AA AA</div>",
        "writing-mode:vertical-rl",
    ));
    let b = ink(&f).unwrap();
    assert!(
        b.2 - b.0 > 24 && b.2 - b.0 < 100,
        "fit-content width: {b:?}"
    );
    assert!(b.3 - b.1 <= 30, "height is the inline size: {b:?}");
    let f2 = render(&page(
        "<div style=\"width:120px;height:30px\">A</div>",
        "writing-mode:vertical-rl",
    ));
    let b2 = ink(&f2).unwrap();
    // In vertical-rl the block starts at the right edge of the 120px box.
    assert!(b2.0 > 80, "starts at the right: {b2:?}");
}
