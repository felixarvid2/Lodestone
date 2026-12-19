//! Grid baseline alignment (`align-items` / `align-self: baseline`): first-baseline sharing
//! groups per start row on hand-built DOMs.

use super::grid_tests::*;
use super::*;
use lode_css::AlignItems;

/// Text items with the given font sizes in one auto row, all aligned with `align`.
fn row_of_texts(sizes: &[f32], align: AlignItems) -> (LayoutTree, Vec<NodeId>, NodeId) {
    let mut d = Doc::new();
    let (_, body) = d.html_body();
    let c = d.el(
        body,
        "div",
        gd(|s| {
            s.width = LPA::Px(300.0);
            s.grid_template_columns = vec![px(50.0); sizes.len()];
            s.align_items = align;
        }),
    );
    let ids: Vec<NodeId> = sizes
        .iter()
        .map(|&fs| {
            let a = d.el(c, "div", it(|s| s.font_size = fs));
            d.text(a, "x");
            a
        })
        .collect();
    (d.layout(), ids, c)
}

fn baseline_y(t: &LayoutTree, n: NodeId) -> f32 {
    get_any(t, n).lines[0].baseline
}

/// A grid item whose content is one `x` per line, each line at the given font size.
fn lines_item(
    d: &mut Doc,
    parent: NodeId,
    sizes: &[f32],
    align_self: Option<AlignItems>,
) -> (NodeId, Vec<NodeId>) {
    let item = d.el(parent, "div", it(|s| s.align_self = align_self));
    let lines = sizes
        .iter()
        .map(|&fs| {
            let line = d.el(item, "div", it(|s| s.font_size = fs));
            d.text(line, "x");
            line
        })
        .collect();
    (item, lines)
}

#[test]
fn text_baselines_of_different_font_sizes_line_up() {
    let (t, ids, c) = row_of_texts(&[16.0, 40.0, 24.0], AlignItems::Baseline);
    let b: Vec<f32> = ids.iter().map(|&n| baseline_y(&t, n)).collect();
    assert!(approx(b[0], b[1]) && approx(b[1], b[2]), "{b:?}");
    // The largest item stays at the top; the smaller ones moved down.
    assert!(
        approx(bb(&t, ids[1]).y, bb(&t, c).y),
        "{:?}",
        bb(&t, ids[1])
    );
    assert!(bb(&t, ids[0]).y > bb(&t, ids[1]).y + 1.0);
    // The row grows to hold the shifted items.
    let low = ids
        .iter()
        .map(|&n| bb(&t, n).y + bb(&t, n).height)
        .fold(0.0f32, f32::max);
    assert!(
        approx(bb(&t, c).height, low - bb(&t, c).y),
        "{:?}",
        bb(&t, c)
    );
}

#[test]
fn start_alignment_does_not_share_baselines() {
    let (t, ids, _) = row_of_texts(&[16.0, 40.0], AlignItems::Start);
    assert!(!approx(baseline_y(&t, ids[0]), baseline_y(&t, ids[1])));
}

#[test]
fn an_item_without_text_uses_the_bottom_of_its_border_box() {
    let mut d = Doc::new();
    let (_, body) = d.html_body();
    let c = d.el(
        body,
        "div",
        gd(|s| {
            s.width = LPA::Px(200.0);
            s.grid_template_columns = vec![px(50.0), px(50.0)];
            s.align_items = AlignItems::Baseline;
        }),
    );
    let a = d.el(c, "div", item(20.0, 30.0));
    let b = d.el(c, "div", it(|s| s.font_size = 16.0));
    d.text(b, "x");
    let t = d.layout();
    // The empty box's baseline is its bottom edge, so it sits on the text's baseline.
    let ra = bb(&t, a);
    assert!(approx(ra.y + ra.height, baseline_y(&t, b)), "{ra:?}");
}

#[test]
fn items_in_different_rows_do_not_interact() {
    let mut d = Doc::new();
    let (_, body) = d.html_body();
    let c = d.el(
        body,
        "div",
        gd(|s| {
            s.width = LPA::Px(100.0);
            s.grid_template_columns = vec![px(50.0)];
            s.align_items = AlignItems::Baseline;
        }),
    );
    let a = d.el(c, "div", it(|s| s.font_size = 16.0));
    d.text(a, "x");
    let b = d.el(c, "div", it(|s| s.font_size = 40.0));
    d.text(b, "x");
    let t = d.layout();
    // Each is alone in its row: no shift.
    assert!(approx(bb(&t, a).y, bb(&t, c).y));
    assert!(approx(bb(&t, b).y, bb(&t, a).y + bb(&t, a).height));
}

#[test]
fn a_spanning_item_joins_the_group_of_its_start_row() {
    let mut d = Doc::new();
    let (_, body) = d.html_body();
    let c = d.el(
        body,
        "div",
        gd(|s| {
            s.width = LPA::Px(200.0);
            s.grid_template_columns = vec![px(50.0), px(50.0)];
            s.align_items = AlignItems::Baseline;
        }),
    );
    let big = d.el(
        c,
        "div",
        it(|s| {
            s.font_size = 40.0;
            place((line(1), line(2)), (line(1), span(2)))(s);
        }),
    );
    d.text(big, "x");
    let small = d.el(c, "div", it(|s| s.font_size = 16.0));
    d.text(small, "x");
    let t = d.layout();
    assert!(approx(baseline_y(&t, big), baseline_y(&t, small)));
    assert!(bb(&t, small).y > bb(&t, big).y);
}

#[test]
fn align_self_baseline_overrides_the_container() {
    let mut d = Doc::new();
    let (_, body) = d.html_body();
    let c = d.el(
        body,
        "div",
        gd(|s| {
            s.width = LPA::Px(200.0);
            s.grid_template_columns = vec![px(50.0), px(50.0), px(50.0)];
        }),
    );
    let mut ids = Vec::new();
    for (fs, al) in [
        (16.0, Some(AlignItems::Baseline)),
        (40.0, Some(AlignItems::Baseline)),
        (30.0, None),
    ] {
        let a = d.el(
            c,
            "div",
            it(|s| {
                s.font_size = fs;
                s.align_self = al;
            }),
        );
        d.text(a, "x");
        ids.push(a);
    }
    let t = d.layout();
    assert!(approx(baseline_y(&t, ids[0]), baseline_y(&t, ids[1])));
    assert!(
        approx(bb(&t, ids[2]).y, bb(&t, c).y),
        "the start item stays at the top"
    );
}

#[test]
fn last_baselines_of_items_with_several_lines_line_up() {
    let mut d = Doc::new();
    let (_, body) = d.html_body();
    let c = d.el(
        body,
        "div",
        gd(|s| {
            s.width = LPA::Px(200.0);
            s.grid_template_columns = vec![px(50.0), px(50.0)];
            s.align_items = AlignItems::LastBaseline;
        }),
    );
    let (a, al) = lines_item(&mut d, c, &[16.0, 16.0], None);
    let (b, bl) = lines_item(&mut d, c, &[32.0, 32.0], None);
    let t = d.layout();
    // a is 38.4 tall with its last line baseline at 33.6; b is 76.8 tall with its last line
    // baseline at 67.2. The row is 76.8 tall and the group sits against its block end, 9.6 px
    // below the shared baseline (b's descent).
    assert!(
        approx(baseline_y(&t, al[0]), 48.0),
        "{}",
        baseline_y(&t, al[0])
    );
    assert!(
        approx(baseline_y(&t, bl[0]), 28.8),
        "{}",
        baseline_y(&t, bl[0])
    );
    assert!(
        approx(baseline_y(&t, al[1]), 67.2),
        "{}",
        baseline_y(&t, al[1])
    );
    assert!(approx(baseline_y(&t, al[1]), baseline_y(&t, bl[1])));
    assert!(approx(bb(&t, b).y, 0.0));
    assert!(approx(bb(&t, a).y, 33.6), "{}", bb(&t, a).y);
    assert!(approx(bb(&t, c).height, 76.8), "{}", bb(&t, c).height);
}

#[test]
fn align_self_last_baseline_forms_a_last_baseline_group() {
    // Container `align-items: baseline`: a (2 lines of 16 px) and b (1 line of 32 px) share
    // their first baselines; c (3 lines of 16 px) and d (1 line of 32 px) ask for `last
    // baseline` and share their last baselines against the row's block end.
    let mut d = Doc::new();
    let (_, body) = d.html_body();
    let c = d.el(
        body,
        "div",
        gd(|s| {
            s.width = LPA::Px(300.0);
            s.grid_template_columns = vec![px(50.0); 4];
            s.align_items = AlignItems::Baseline;
        }),
    );
    let (a, al) = lines_item(&mut d, c, &[16.0, 16.0], None);
    let (b, bl) = lines_item(&mut d, c, &[32.0], None);
    let (last_c, cl) = lines_item(
        &mut d,
        c,
        &[16.0, 16.0, 16.0],
        Some(AlignItems::LastBaseline),
    );
    let (last_d, dl) = lines_item(&mut d, c, &[32.0], Some(AlignItems::LastBaseline));
    let t = d.layout();
    // First-baseline group at the row's block start: shared baseline 28.8.
    assert!(approx(baseline_y(&t, al[0]), 28.8) && approx(baseline_y(&t, bl[0]), 28.8));
    assert!(approx(bb(&t, a).y, 14.4), "{}", bb(&t, a).y);
    assert!(approx(bb(&t, b).y, 0.0));
    // Last-baseline group at the row's block end: shared last baseline 52.8; the row grows to
    // 62.4 so that the last-baseline group's descent (9.6) fits below it.
    assert!(
        approx(baseline_y(&t, cl[2]), 52.8),
        "{}",
        baseline_y(&t, cl[2])
    );
    assert!(approx(baseline_y(&t, cl[2]), baseline_y(&t, dl[0])));
    assert!(approx(bb(&t, last_c).y, 0.0), "{}", bb(&t, last_c).y);
    assert!(approx(bb(&t, last_d).y, 24.0), "{}", bb(&t, last_d).y);
    // c's first line is not in the first-baseline group.
    assert!(
        approx(baseline_y(&t, cl[0]), 14.4),
        "{}",
        baseline_y(&t, cl[0])
    );
    assert!(approx(bb(&t, c).height, 62.4), "{}", bb(&t, c).height);
}

#[test]
fn an_auto_block_margin_opts_out_of_the_group() {
    let mut d = Doc::new();
    let (_, body) = d.html_body();
    let c = d.el(
        body,
        "div",
        gd(|s| {
            s.width = LPA::Px(200.0);
            s.grid_template_columns = vec![px(50.0), px(50.0)];
            s.align_items = AlignItems::Baseline;
        }),
    );
    let a = d.el(c, "div", it(|s| s.font_size = 40.0));
    d.text(a, "x");
    let b = d.el(c, "div", it(|s| s.margin.top = LPA::Auto));
    d.text(b, "x");
    let t = d.layout();
    assert!(approx(bb(&t, a).y, bb(&t, c).y));
}
