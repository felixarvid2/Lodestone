//! End to end: `grid-lanes` containers in column and row lanes (CSS Grid 3 §4) through parse,
//! cascade, layout and paint, in particular `fit-tolerance` choosing the lane of an auto item and
//! the item alignment of both axes.

use lodestone::{AllowAll, Engine, EngineConfig, Frame, Url, ViewConfig};

fn render(body: &str, h: u32) -> Frame {
    let engine = Engine::new(EngineConfig::default());
    let mut view = engine.create_view(
        ViewConfig {
            width: 400,
            height: h,
            scale_factor: 1.0,
        },
        Box::new(AllowAll),
    );
    view.load_html(
        &format!("<!DOCTYPE html><body style='margin:0;background:#fff'>{body}"),
        Url::parse("https://example.test/").unwrap(),
    );
    view.render()
}

fn px(f: &Frame, x: u32, y: u32) -> [u8; 4] {
    let i = ((y * f.width + x) * 4) as usize;
    [f.rgba[i], f.rgba[i + 1], f.rgba[i + 2], f.rgba[i + 3]]
}

const RED: [u8; 3] = [255, 0, 0];
const BLUE: [u8; 3] = [0, 0, 255];

/// The (min x, max x, min y, max y) of the pixels of `rgb`.
fn bounds(f: &Frame, rgb: [u8; 3]) -> Option<(u32, u32, u32, u32)> {
    let mut out: Option<(u32, u32, u32, u32)> = None;
    for y in 0..f.height {
        for x in 0..f.width {
            if px(f, x, y)[..3] == rgb {
                let (x0, x1, y0, y1) = out.unwrap_or((x, x, y, y));
                out = Some((x0.min(x), x1.max(x), y0.min(y), y1.max(y)));
            }
        }
    }
    out
}

/// Three 100px lanes ending at 100, 70 and 40; the last item is 10px and red.
fn fourth(tolerance: &str) -> String {
    format!(
        "<div style='display:grid-lanes;grid-lanes-direction:column;{tolerance}\
         width:300px;grid-template-columns:repeat(3,100px)'>\
         <div style='height:100px'></div><div style='height:70px'></div>\
         <div style='height:40px'></div>\
         <div style='height:10px;background:#f00'></div></div>"
    )
}

#[test]
fn row_lanes_place_items_in_the_lowest_row() {
    // Two 50px rows: the 100px wide item takes the first row, the 100px tall one the second;
    // the last item's cursor wrapped past the last row, so it takes the first tied row again.
    let f = render(
        "<div style='display:grid-lanes;grid-template-rows:repeat(2,50px);width:300px'>\
         <div style='width:100px;height:50px'></div>\
         <div style='width:100px;height:100px'></div>\
         <div style='width:60px;height:20px;background:#f00'></div></div>",
        100,
    );
    assert_eq!(bounds(&f, RED), Some((100, 159, 0, 19)));
}

#[test]
fn the_tolerance_ties_the_runs_within_it() {
    // With a 35px tolerance the 70 and 40 lanes tie (100 > 40 + 35), so the 70 lane wins.
    let f = render(&fourth("fit-tolerance:35px;"), 200);
    assert_eq!(bounds(&f, RED), Some((100, 199, 70, 79)));
    // A tolerance of 0 leaves only the lowest lane (40).
    let f = render(&fourth("fit-tolerance:0px;"), 200);
    assert_eq!(bounds(&f, RED), Some((200, 299, 40, 49)));
}

#[test]
fn normal_is_one_em_of_the_container_font() {
    // The initial value: 1em of the 16px font, so only the 40 lane ties (40 + 16 < 70).
    let f = render(&fourth(""), 200);
    assert_eq!(bounds(&f, RED), Some((200, 299, 40, 49)));
    // 1em of a 50px font ties the 70 lane too.
    let f = render(&fourth("font-size:50px;"), 200);
    assert_eq!(bounds(&f, RED), Some((100, 199, 70, 79)));
}

/// Three 100px rows ending at 100, 70 and 40; the last item is 10px wide and red.
fn fourth_rows(tolerance: &str) -> String {
    format!(
        "<div style='display:grid-lanes;{tolerance}\
         width:300px;grid-template-rows:repeat(3,100px)'>\
         <div style='width:100px;height:100px'></div>\
         <div style='width:70px;height:70px'></div>\
         <div style='width:40px;height:40px'></div>\
         <div style='width:10px;height:10px;background:#f00'></div></div>"
    )
}

#[test]
fn row_lanes_read_the_fit_tolerance() {
    // The runs end at 100, 70 and 40 and the cursor is past the last row: with a 35px
    // tolerance the 70 and 40 rows tie, so the 70 row wins.
    let f = render(&fourth_rows("fit-tolerance:35px;"), 320);
    assert_eq!(bounds(&f, RED), Some((70, 79, 100, 109)));
    // A tolerance of 0 leaves only the lowest row (40).
    let f = render(&fourth_rows("fit-tolerance:0px;"), 320);
    assert_eq!(bounds(&f, RED), Some((40, 49, 200, 209)));
}

#[test]
fn row_lanes_dense_pack_into_a_skipped_space() {
    // The spanning item leaves row 2 open up to 100, and the last item's normal run is
    // 200 (after it): `dense` packs it into the skipped space instead.
    let html = |dense: &str| {
        format!(
            "<div style='display:grid-lanes;{dense}width:300px;\
             grid-template-rows:repeat(2,100px)'>\
             <div style='width:100px;height:40px'></div>\
             <div style='width:100px;height:20px;background:#f00;grid-row:span 2'></div>\
             <div style='width:100px;height:10px;background:#00f'></div></div>"
        )
    };
    let f = render(&html("grid-auto-flow:dense;"), 200);
    assert_eq!(bounds(&f, RED), Some((100, 199, 0, 19)));
    assert_eq!(bounds(&f, BLUE), Some((0, 99, 100, 109)));
    // Without `dense` the item stacks after the spanning item in row 1, at 200.
    let f = render(&html(""), 200);
    assert_eq!(bounds(&f, BLUE), Some((200, 299, 0, 9)));
}

#[test]
fn flow_start_follows_the_fill_direction() {
    // Two 100px lanes and a 40px and a 10px item in an 100px block. With `fill-reverse`
    // the stack starts at the block end (60..100), so the block sits at 60 and the first
    // items at the bottom (60..100 and 90..100).
    let lanes = |align: &str| {
        format!(
            "<div style='display:grid-lanes;grid-lanes-direction:column fill-reverse;\
             align-items:{align};width:200px;height:100px;\
             grid-template-columns:repeat(2,100px)'>\
             <div style='height:40px;background:#f00'></div>\
             <div style='height:10px;background:#00f'></div></div>"
        )
    };
    // `flow-start` is the start of the fill (the block end): the last item of the shallow
    // lane stays at the bottom.
    let f = render(&lanes("flow-start"), 150);
    assert_eq!(bounds(&f, RED), Some((0, 99, 60, 99)));
    assert_eq!(bounds(&f, BLUE), Some((100, 199, 90, 99)));
    // `flow-end` is its end: the item moves up to the block start of its extended
    // alignment container (which reaches the last item of the other lane at 60).
    let f = render(&lanes("flow-end"), 150);
    assert_eq!(bounds(&f, RED), Some((0, 99, 60, 99)));
    assert_eq!(bounds(&f, BLUE), Some((100, 199, 60, 69)));
}

#[test]
fn infinite_places_the_items_strictly_in_order() {
    // Every lane ties: the items go into lanes 1, 2, 3 and then 1 again.
    let f = render(
        "<div style='display:grid-lanes;grid-lanes-direction:column;fit-tolerance:infinite;\
         width:300px;grid-template-columns:repeat(3,100px)'>\
         <div style='height:100px;background:#f00'></div>\
         <div style='height:10px'></div><div style='height:10px'></div>\
         <div style='height:10px;background:#00f'></div></div>",
        200,
    );
    assert_eq!(bounds(&f, RED), Some((0, 99, 0, 99)));
    assert_eq!(bounds(&f, BLUE), Some((0, 99, 100, 109)));
}

#[test]
fn dense_packing_fills_a_skipped_space() {
    // Item 3 spans both lanes at 100, and item 4 fits the space above it in lane 2
    // (20..100). `dense` packs it there, and `align-items: end` moves it to the bottom of
    // that space: 90..100.
    let html = |align: &str| {
        format!(
            "<div style='display:grid-lanes;grid-lanes-direction:column;grid-auto-flow:dense;\
             align-items:{align};width:200px;grid-template-columns:repeat(2,100px)'>\
             <div style='height:100px'></div>\
             <div style='height:20px'></div>\
             <div style='height:40px;background:#f00;grid-column:span 2'></div>\
             <div style='height:10px;background:#00f'></div></div>"
        )
    };
    let f = render(&html("end"), 200);
    assert_eq!(bounds(&f, RED), Some((0, 199, 100, 139)));
    assert_eq!(bounds(&f, BLUE), Some((100, 199, 90, 99)));
    // Without `dense` the item stacks below the spanning item at 140 in lane 1 (the cursor
    // is past the lanes, so the first run wins).
    let f = render(
        "<div style='display:grid-lanes;grid-lanes-direction:column;align-items:end;\
         width:200px;grid-template-columns:repeat(2,100px)'>\
         <div style='height:100px'></div>\
         <div style='height:20px'></div>\
         <div style='height:40px;background:#f00;grid-column:span 2'></div>\
         <div style='height:10px;background:#00f'></div></div>",
        200,
    );
    assert_eq!(bounds(&f, BLUE), Some((0, 99, 140, 149)));
}

#[test]
fn row_lanes_justify_items_aligns_an_item_in_the_inline_axis() {
    // A (40 px) and B (60 px) stack from the inline start with a 5 px gutter between them, so
    // only B (last in its lane) has free space: `justify-items: end` moves it to the end of the
    // 300 px content box (to 240).
    let f = render(
        "<div style='display:grid-lanes;grid-lanes-direction:row;width:300px;\
         grid-template-rows:50px;gap:5px;justify-items:end'>\
         <div style='width:40px;height:10px;background:#f00'></div>\
         <div style='width:60px;height:10px;background:#00f'></div></div>",
        100,
    );
    assert_eq!(bounds(&f, RED), Some((0, 39, 0, 9)));
    assert_eq!(bounds(&f, BLUE), Some((240, 299, 0, 9)));
}

#[test]
fn row_lanes_baseline_items_line_up() {
    // A 32 px item and a 16 px item in one row lane: `align-items: first baseline` moves the
    // smaller one down, so its box no longer starts at the top of the row.
    let body = |a: &str| {
        format!(
            "<div style='display:grid-lanes;grid-template-rows:100px;width:300px;\
             align-items:{a}'>\
             <div style='width:100px;font-size:32px;background:#f00'>x</div>\
             <div style='width:100px;font-size:16px;background:#00f'>x</div></div>"
        )
    };
    let top = |f: &Frame, rgb: [u8; 3]| bounds(f, rgb).map(|b| b.2);
    let f = render(&body("first baseline"), 200);
    assert_eq!(top(&f, RED), Some(0));
    assert!(top(&f, BLUE) > Some(0));
    // `start` leaves both at the top of the row.
    let f = render(&body("start"), 200);
    assert_eq!(top(&f, RED), Some(0));
    assert_eq!(top(&f, BLUE), Some(0));
}

#[test]
fn a_track_reverse_row_lanes_container_puts_out_of_flow_children_at_the_block_end() {
    // The lanes run from the block end, so the static position of the out-of-flow child is at
    // the bottom of the 200 px content box.
    let f = render(
        "<div style='display:grid-lanes;grid-lanes-direction:row track-reverse;\
         grid-template-rows:80px;width:200px;height:200px;position:relative'>\
         <div style='position:absolute;left:0;width:20px;height:20px;background:#f00'></div>\
         </div>",
        300,
    );
    assert_eq!(bounds(&f, RED), Some((0, 19, 180, 199)));
}

#[test]
fn a_row_subgrid_of_a_column_lanes_container_is_sized_like_a_grid_parents() {
    // The subgrid's rows are the lanes' stacking rows, so only its item in the subgridded row
    // sizes that row (§11.5 through the subgrid). Here only the `[x]` written after the name
    // repeat names the subgrid's last line, so `x -2 / x -1` spans a leading implicit row and
    // the subgridded row: its contribution is dropped and the row keeps its 0 height, exactly
    // as when the parent is a grid.
    let page = |display: &str| {
        format!(
            "<div style='display:{display};width:120px;\
             grid-template-columns:repeat(6,20px);background:#ddd'>\
             <div style='display:grid;grid-column:2 / span 4;background:#000;\
             grid-template-rows:subgrid [] [] repeat(auto-fill,[]) [] [x]'>\
             <div style='height:10px;background:#f00;grid-row:x -2 / x -1'></div>\
             </div></div>"
        )
    };
    let lanes = render(&page("grid-lanes"), 60);
    let grid = render(&page("grid"), 60);
    assert_eq!(lanes.rgba, grid.rgba);
    // The 10 px item overflows the 0 px high subgrid and paints over its black background.
    assert_eq!(bounds(&lanes, RED), Some((20, 99, 0, 9)));
}

#[test]
fn an_auto_fit_repeat_counts_its_auto_lanes_from_the_items() {
    // CSS Grid 3 §3.1.1: 300px of inline space, a 100px lane and 100px items give two `auto`
    // repetitions (100 + 100 + 100). The items are placed at column 3, so the first repetition
    // (column 2) stays empty and `auto-fit` collapses it.
    let f = render(
        "<div style='display:grid-lanes;width:300px;height:200px;fit-tolerance:0;\
         grid-template-columns:100px repeat(auto-fit,auto)'>\
         <div style='width:100px;height:100px;background:#f00;grid-column:3'></div>\
         <div style='width:100px;height:100px;background:#00f;grid-column:3'></div>\
         </div>",
        300,
    );
    assert_eq!(bounds(&f, RED), Some((100, 199, 0, 99)));
    assert_eq!(bounds(&f, BLUE), Some((100, 199, 100, 199)));
}

#[test]
fn an_auto_fill_repeat_counts_its_auto_lanes_from_the_items() {
    // The same for the lanes of row lanes: 210px of block space and 10px gaps give two 100px
    // `auto` lanes, so the third item goes beside the first instead of into a lane of its own.
    let f = render(
        "<div style='display:grid-lanes;width:300px;height:210px;row-gap:10px;\
         grid-template-rows:repeat(auto-fill,auto)'>\
         <div style='width:50px;height:100px;background:#f00'></div>\
         <div style='width:50px;height:100px;background:#00f'></div>\
         <div style='width:50px;height:100px;background:#0f0'></div>\
         </div>",
        400,
    );
    assert_eq!(bounds(&f, RED), Some((0, 49, 0, 99)));
    assert_eq!(bounds(&f, BLUE), Some((0, 49, 110, 209)));
    let green = bounds(&f, [0, 255, 0]);
    assert_eq!(green, Some((50, 99, 0, 99)));
}

#[test]
fn a_row_subgrid_takes_the_parents_rows() {
    // `grid-template-rows: subgrid` on a lanes container takes the parent's rows as its
    // lanes, at the parent's gap, exactly as on a `grid`; the items fill their rows.
    let page = |display: &str| {
        format!(
            "<div style='display:grid-lanes;grid-template-rows:40px 60px;gap:4px;width:100px'>\
             <div style='display:{display};grid-template-rows:subgrid;\
             grid-row:1 / span 2'>\
             <div style='width:20px;height:10px;background:#f00;grid-row:1'></div>\
             <div style='width:20px;height:10px;background:#00f;grid-row:2'></div>\
             </div></div>"
        )
    };
    let lanes = render(&page("grid-lanes"), 200);
    // The subgrid's rows are the parent's 40 and 60 px rows at a 4 px gap, so its second
    // item starts at 44; a `grid` subgrid of the same parent renders the same.
    let grid = render(&page("grid"), 200);
    assert_eq!(bounds(&grid, RED), Some((0, 19, 0, 9)));
    assert_eq!(bounds(&grid, BLUE), Some((0, 19, 44, 53)));
    assert_eq!(bounds(&lanes, RED), Some((0, 19, 0, 9)));
    assert_eq!(bounds(&lanes, BLUE), Some((0, 19, 44, 53)));
}

#[test]
fn a_row_lanes_container_baseline_comes_from_a_subgrid_child() {
    // The outer flex aligns its items by their first baselines. The row lanes container's
    // first baseline is that of the first item of its subgrid child (a `grid` subgrid), as
    // for a plain grid container, even though the subgrid and its items have a margin, a
    // border and padding; the same content in a `grid` renders the same.
    let page = |display: &str| {
        format!(
            "<div style='display:flex;align-items:first baseline;gap:20px;font:16px/1 monospace;\
             width:600px;border:2px solid #00f;padding:10px'>\
             <div style='width:60px'>Reference text</div>\
             <div style='display:{display};grid-template-rows:repeat(2,60px);gap:10px;\
             border:1px solid #f00'>\
             <div style='display:grid;grid-template-rows:subgrid;grid-row:1 / -1;\
             grid-auto-flow:column;column-gap:10px;margin-block-start:15px;\
             border:9px solid #0f0;padding:6px'>\
             <div style='margin-block-start:12px;width:40px;height:20px;background:#00f'></div>\
             <div style='margin-block-start:12px;width:40px;height:20px;background:#0f0'></div>\
             </div></div>\
             <div style='width:60px'>Reference text</div></div>"
        )
    };
    let lanes = render(&page("grid-lanes"), 600);
    let grid = render(&page("grid"), 600);
    // The subgrid's 15px margin-block-start is applied inside the lanes, so its border
    // starts 15px below the lanes' content top (12 + 15 + 1).
    assert_eq!(bounds(&grid, [0, 255, 0]).map(|b| b.2), Some(28));
    assert_eq!(bounds(&lanes, [0, 255, 0]).map(|b| b.2), Some(28));
    for rgb in [RED, BLUE, [0, 255, 0]] {
        assert_eq!(bounds(&lanes, rgb), bounds(&grid, rgb), "{rgb:?}");
    }
}

#[test]
fn legacy_masonry_axes_use_the_same_packing_as_explicit_grid_lanes() {
    for (axis, lanes, tracks) in [("rows", "column", "columns"), ("columns", "row", "rows")] {
        let body = |display: &str| {
            format!(
                "<div style='{display};width:120px;height:120px;grid-template-{tracks}:60px 60px;fit-tolerance:0'><div style='width:55px;height:55px;background:red'></div><div style='width:20px;height:20px'></div><div style='width:25px;height:25px;background:blue'></div></div>"
            )
        };
        let legacy = render(
            &body(&format!("display:grid;grid-template-{axis}:masonry")),
            130,
        );
        let explicit = render(
            &body(&format!("display:grid-lanes;grid-lanes-direction:{lanes}")),
            130,
        );
        assert!(bounds(&legacy, BLUE).is_some());
        assert_eq!(bounds(&legacy, BLUE), bounds(&explicit, BLUE), "{axis}");
        let grid = render(&body("display:grid"), 130);
        assert_ne!(bounds(&legacy, BLUE), bounds(&grid, BLUE), "{axis}");
    }
}

#[test]
fn inline_baselines_align_border_ends_in_the_same_column() {
    for (align, x) in [("first baseline", 40), ("last baseline", 100)] {
        let f = render(
            &format!(
                "<div style='display:grid;grid-template-columns:100px;justify-items:{align}'><div style='background:red;width:40px;height:15px'></div><div style='background:blue;width:20px;height:15px'></div></div>"
            ),
            50,
        );
        assert_eq!(bounds(&f, RED), Some((x - 40, x - 1, 0, 14)));
        assert_eq!(bounds(&f, BLUE), Some((x - 20, x - 1, 15, 29)));
    }
}
