//! `grid-lanes` in column lanes (CSS Grid 3 §4): placement, stacking, `fit-tolerance` and
//! robustness. The lanes are the columns of the explicit grid. [`lanes`] sets a zero
//! `fit-tolerance`, so the tests that use it are about the placement order alone; the tests
//! below that set the property themselves cover the tolerance.

use super::grid_tests::{gd, grid_of, it, item, near, px, rect, span};
use super::*;
use lode_css::{
    AlignContent, AlignItems, FitTolerance, Float, Gap, GridLanesDirection, GridLine,
    GridPlacement, JustifyContent, LanesAxis, LengthPercentage, SizeKeyword, TemplateExtra,
    TrackSize,
};
use std::sync::Arc;

fn lanes(f: impl FnOnce(&mut ComputedStyle)) -> ComputedStyle {
    let mut s = gd(|s| {
        s.display = Display::GridLanes;
        s.width = LPA::Px(300.0);
        s.grid_template_columns = vec![px(100.0); 3];
        s.fit_tolerance = FitTolerance::Size(LengthPercentage::Px(0.0));
    });
    f(&mut s);
    s
}

fn heights(hs: &[f32]) -> Vec<ComputedStyle> {
    hs.iter().map(|&h| item(100.0, h)).collect()
}

fn reverse(track: bool, fill: bool) -> impl FnOnce(&mut ComputedStyle) {
    move |s| {
        s.grid_lanes_direction = GridLanesDirection {
            axis: LanesAxis::Column,
            track_reverse: track,
            fill_reverse: fill,
        }
    }
}

#[test]
fn items_go_to_the_lane_with_the_lowest_position() {
    let (d, _, it) = grid_of(lanes(|_| {}), heights(&[50.0, 30.0, 20.0, 10.0, 40.0]));
    let t = d.layout();
    near(rect(&t, it[0]), (0.0, 0.0, 100.0, 50.0));
    near(rect(&t, it[1]), (100.0, 0.0, 100.0, 30.0));
    near(rect(&t, it[2]), (200.0, 0.0, 100.0, 20.0));
    // Lane 3 is lowest (20); the cursor is past the last lane, so the first lowest wins.
    near(rect(&t, it[3]), (200.0, 20.0, 100.0, 10.0));
    // Lanes 2 and 3 tie at 30; the cursor (3) is past them, so the first of them is taken.
    near(rect(&t, it[4]), (100.0, 30.0, 100.0, 40.0));
}

#[test]
fn ties_take_the_first_run_at_or_after_the_cursor() {
    // After the first item (lane 1) the other lanes are empty; the cursor is 1, lane 2 is next.
    let (d, c, it) = grid_of(lanes(|_| {}), heights(&[10.0, 10.0, 10.0, 10.0]));
    let t = d.layout();
    near(rect(&t, it[1]), (100.0, 0.0, 100.0, 10.0));
    near(rect(&t, it[2]), (200.0, 0.0, 100.0, 10.0));
    // Lanes at 10, 10, 10 all tie, the cursor is at the end, so the first lane.
    near(rect(&t, it[3]), (0.0, 10.0, 100.0, 10.0));
    assert!(approx(rect(&t, c).3, 20.0));
}

fn rows(f: impl FnOnce(&mut ComputedStyle)) -> ComputedStyle {
    let mut s = gd(|s| {
        s.display = Display::GridLanes;
        s.width = LPA::Px(300.0);
        s.grid_template_rows = vec![px(100.0); 3];
        s.grid_lanes_direction = GridLanesDirection {
            axis: LanesAxis::Row,
            track_reverse: false,
            fill_reverse: false,
        };
        // Zero, like [`lanes`]: the tests that do not set the property are about the
        // placement order alone.
        s.fit_tolerance = FitTolerance::Size(LengthPercentage::Px(0.0));
    });
    f(&mut s);
    s
}

#[test]
fn row_lanes_put_items_in_the_row_with_the_lowest_position() {
    let (d, c, n) = grid_of(
        rows(|_| {}),
        vec![
            item(50.0, 20.0),
            item(40.0, 30.0),
            item(60.0, 10.0),
            item(30.0, 25.0),
        ],
    );
    let t = d.layout();
    near(rect(&t, n[0]), (0.0, 0.0, 50.0, 20.0));
    near(rect(&t, n[1]), (0.0, 100.0, 40.0, 30.0));
    near(rect(&t, n[2]), (0.0, 200.0, 60.0, 10.0));
    // The runs' positions are 50, 40 and 60; the second row is lowest, so the item stacks
    // after the first item of that row, at x = 40.
    near(rect(&t, n[3]), (40.0, 100.0, 30.0, 25.0));
    // The container's height is its rows' 3 x 100.
    near(rect(&t, c), (0.0, 0.0, 300.0, 300.0));
}

#[test]
fn row_lanes_track_reverse_runs_the_rows_from_the_block_end() {
    let dir = |s: &mut ComputedStyle| {
        s.grid_template_rows = vec![px(80.0); 2];
        s.grid_lanes_direction = GridLanesDirection {
            axis: LanesAxis::Row,
            track_reverse: true,
            fill_reverse: false,
        };
    };
    let (d, _, n) = grid_of(
        rows(dir),
        vec![item(40.0, 10.0), item(40.0, 10.0), item(40.0, 10.0)],
    );
    let t = d.layout();
    // Lane 1 (the first logical row) is the bottom row, lane 2 the top one.
    near(rect(&t, n[0]), (0.0, 80.0, 40.0, 10.0));
    near(rect(&t, n[1]), (0.0, 0.0, 40.0, 10.0));
    near(rect(&t, n[2]), (40.0, 80.0, 40.0, 10.0));
}

#[test]
fn an_auto_width_item_is_as_wide_as_its_content() {
    let (mut d, _, n) = grid_of(
        rows(|s| s.grid_template_rows = vec![px(60.0)]),
        vec![it(|_| {}), item(30.0, 20.0)],
    );
    d.text(n[0], "abc"); // 3 characters at 8px, one 19.2px line
    let t = d.layout();
    // The lanes axis is the block axis, so `align-items` (default `stretch`) grows the item over
    // its 60 px row while its auto width is its content's.
    near(rect(&t, n[0]), (0.0, 0.0, 24.0, 60.0));
    near(rect(&t, n[1]), (24.0, 0.0, 30.0, 20.0));
}

#[test]
fn row_lanes_stack_a_spanning_item_after_its_row() {
    let (d, _, n) = grid_of(
        rows(|s| s.grid_template_rows = vec![px(40.0); 2]),
        vec![item(30.0, 20.0), item(30.0, 20.0), item(30.0, 20.0)],
    );
    let t = d.layout();
    near(rect(&t, n[0]), (0.0, 0.0, 30.0, 20.0));
    near(rect(&t, n[1]), (0.0, 40.0, 30.0, 20.0));
    near(rect(&t, n[2]), (30.0, 0.0, 30.0, 20.0));
}

#[test]
fn row_gap_goes_between_the_items_of_a_lane() {
    let (d, c, it) = grid_of(
        lanes(|s| {
            s.row_gap = Gap::Size(LengthPercentage::Px(7.0));
            s.grid_template_columns = vec![px(100.0)];
        }),
        heights(&[20.0, 30.0]),
    );
    let t = d.layout();
    near(rect(&t, it[0]), (0.0, 0.0, 100.0, 20.0));
    near(rect(&t, it[1]), (0.0, 27.0, 100.0, 30.0));
    assert!(approx(rect(&t, c).3, 57.0));
}

#[test]
fn row_lanes_the_tolerance_ties_the_runs_within_it() {
    // Items 100, 70 and 40 px wide on rows 1 to 3 put the runs at 100, 70 and 40 and the
    // cursor is past the last row. With a 35 px tolerance the 100 row is out (100 > 40 + 35)
    // while the 70 and 40 rows tie, so the 70 row wins.
    let fourth = |t: FitTolerance| {
        let (d, _, it) = grid_of(
            rows(|s| s.fit_tolerance = t),
            vec![
                item(100.0, 10.0),
                item(70.0, 10.0),
                item(40.0, 10.0),
                item(10.0, 10.0),
            ],
        );
        let layout = d.layout();
        rect(&layout, it[3])
    };
    near(
        fourth(FitTolerance::Size(LengthPercentage::Px(35.0))),
        (70.0, 100.0, 10.0, 10.0),
    );
    // A tolerance of 0 leaves only the lowest row (40).
    near(
        fourth(FitTolerance::Size(LengthPercentage::Px(0.0))),
        (40.0, 200.0, 10.0, 10.0),
    );
}

#[test]
fn a_percentage_row_tolerance_is_of_the_content_height() {
    // The content box is 300 px tall but 600 px wide: 10% is 30 px, so the 70 and 40 rows
    // tie; 20% is 60 px, so the 100 row ties too and the first row wins. A percentage of
    // the width would be 60 px at 10% and tie all three rows.
    let fourth = |t: FitTolerance| {
        let (d, _, it) = grid_of(
            rows(|s| {
                s.width = LPA::Px(600.0);
                s.fit_tolerance = t;
            }),
            vec![
                item(100.0, 10.0),
                item(70.0, 10.0),
                item(40.0, 10.0),
                item(10.0, 10.0),
            ],
        );
        let layout = d.layout();
        rect(&layout, it[3])
    };
    near(
        fourth(FitTolerance::Size(LengthPercentage::Percent(10.0))),
        (70.0, 100.0, 10.0, 10.0),
    );
    near(
        fourth(FitTolerance::Size(LengthPercentage::Percent(20.0))),
        (100.0, 0.0, 10.0, 10.0),
    );
}

#[test]
fn row_lanes_normal_is_one_em_of_the_container_font() {
    // 1em of the default 16 px font is 16 px, so only the 40 row ties (70 > 40 + 16); at
    // 50 px the 70 row ties too.
    let fourth = |font: f32| {
        let (d, _, it) = grid_of(
            rows(|s| {
                s.font_size = font;
                s.fit_tolerance = FitTolerance::Normal;
            }),
            vec![
                item(100.0, 10.0),
                item(70.0, 10.0),
                item(40.0, 10.0),
                item(10.0, 10.0),
            ],
        );
        let layout = d.layout();
        rect(&layout, it[3])
    };
    near(fourth(16.0), (40.0, 200.0, 10.0, 10.0));
    near(fourth(50.0), (70.0, 100.0, 10.0, 10.0));
}

#[test]
fn row_lanes_infinite_places_the_items_strictly_in_order() {
    // Every row ties, so each item takes the run at the cursor, wrapping to the first row.
    let (d, _, it) = grid_of(
        rows(|s| s.fit_tolerance = FitTolerance::Infinite),
        vec![
            item(100.0, 10.0),
            item(10.0, 10.0),
            item(10.0, 10.0),
            item(10.0, 10.0),
        ],
    );
    let t = d.layout();
    near(rect(&t, it[0]), (0.0, 0.0, 100.0, 10.0));
    near(rect(&t, it[1]), (0.0, 100.0, 10.0, 10.0));
    near(rect(&t, it[2]), (0.0, 200.0, 10.0, 10.0));
    near(rect(&t, it[3]), (100.0, 0.0, 10.0, 10.0));
}

#[test]
fn row_lanes_dense_packing_fills_a_skipped_space() {
    // Item 0 fills row 1 up to 100 px and the spanning item 1 sits at 100, so row 2 skips
    // 0..100. Item 2's normal run is 300 (after item 1), but it fits the skipped space, so
    // it goes there instead.
    let mut wide = item(200.0, 10.0);
    wide.grid_row = lode_css::GridPlacement {
        start: span(2),
        end: lode_css::GridLine::Auto,
    };
    let (d, _, it) = grid_of(
        rows(|s| {
            dense(s);
            s.grid_template_rows = vec![px(100.0); 2];
        }),
        vec![item(100.0, 10.0), wide, item(100.0, 10.0)],
    );
    let t = d.layout();
    near(rect(&t, it[0]), (0.0, 0.0, 100.0, 10.0));
    near(rect(&t, it[1]), (100.0, 0.0, 200.0, 10.0));
    near(rect(&t, it[2]), (0.0, 100.0, 100.0, 10.0));
}

#[test]
fn row_lanes_dense_packing_does_not_pack_into_the_open_end_of_a_lane() {
    // Row 2 is empty, so item 1's normal run is the open end of its lane: there is no
    // skipped space and the item stays at 100, and item 2 stacks after item 0.
    let (d, _, it) = grid_of(
        rows(|s| {
            dense(s);
            s.grid_template_rows = vec![px(100.0); 2];
        }),
        vec![item(100.0, 10.0), item(100.0, 10.0), item(100.0, 10.0)],
    );
    let t = d.layout();
    near(rect(&t, it[0]), (0.0, 0.0, 100.0, 10.0));
    near(rect(&t, it[1]), (0.0, 100.0, 100.0, 10.0));
    near(rect(&t, it[2]), (100.0, 0.0, 100.0, 10.0));
}

#[test]
fn row_lanes_dense_packing_over_many_rows_is_bounded() {
    // 10 000 rows with many mixed spans and `dense`: the search for a skipped space is
    // charged to the work budget by the openings and lanes it inspects, so it stops early
    // and the remaining items keep their normal run.
    let styles: Vec<ComputedStyle> = (0..1000)
        .map(|i| {
            let mut s = item(1.0 + (i % 7) as f32, 1.0);
            if i % 3 == 0 {
                s.grid_row = lode_css::GridPlacement {
                    start: span(50),
                    end: lode_css::GridLine::Auto,
                };
            }
            s
        })
        .collect();
    let (d, _, _) = grid_of(
        rows(|s| {
            dense(s);
            s.grid_template_rows = vec![px(1.0); 10_000];
        }),
        styles,
    );
    let start = std::time::Instant::now();
    let t = d.layout();
    finite_boxes(t.root.as_ref().unwrap());
    assert!(start.elapsed() < std::time::Duration::from_secs(20));
}

#[test]
fn a_spanning_item_stacks_below_the_tallest_lane_it_spans() {
    let mut wide = item(200.0, 10.0);
    wide.grid_column = lode_css::GridPlacement {
        start: span(2),
        end: lode_css::GridLine::Auto,
    };
    let mut styles = heights(&[50.0, 20.0, 30.0]);
    styles.insert(0, item(100.0, 5.0));
    styles.push(wide);
    let (d, _, it) = grid_of(lanes(|_| {}), styles);
    let t = d.layout();
    // The lanes end at 35, 50 and 20 (the 5 px, 30 px items share lane 0), so the runs (0, 1)
    // and (1, 2) both sit at 50; the cursor is at lane 1 (after the 30 px item), so run (1, 2).
    near(rect(&t, it[4]), (100.0, 50.0, 200.0, 10.0));
}

#[test]
fn track_reverse_runs_the_lanes_from_the_end() {
    let (d, _, it) = grid_of(lanes(reverse(true, false)), heights(&[10.0, 10.0]));
    let t = d.layout();
    near(rect(&t, it[0]), (200.0, 0.0, 100.0, 10.0));
    near(rect(&t, it[1]), (100.0, 0.0, 100.0, 10.0));
}

#[test]
fn fill_reverse_stacks_from_the_block_end() {
    let (d, _, it) = grid_of(
        lanes(|s| {
            reverse(false, true)(s);
            s.height = LPA::Px(200.0);
            s.grid_template_columns = vec![px(100.0)];
        }),
        heights(&[50.0, 30.0]),
    );
    let t = d.layout();
    near(rect(&t, it[0]), (0.0, 150.0, 100.0, 50.0));
    near(rect(&t, it[1]), (0.0, 120.0, 100.0, 30.0));
}

#[test]
fn align_content_moves_the_block_as_a_whole() {
    let (d, _, it) = grid_of(
        lanes(|s| {
            s.height = LPA::Px(100.0);
            s.align_content = AlignContent::Center;
            s.grid_template_columns = vec![px(100.0)];
        }),
        heights(&[20.0, 20.0]),
    );
    let t = d.layout();
    near(rect(&t, it[0]), (0.0, 30.0, 100.0, 20.0));
    near(rect(&t, it[1]), (0.0, 50.0, 100.0, 20.0));
}

#[test]
fn the_tolerance_ties_the_runs_within_it() {
    // Lanes at 100, 70 and 40 and the cursor past the last lane. With a 35 px tolerance the
    // 100 lane is out (100 > 40 + 35) while the 70 and 40 lanes tie, so the 70 lane wins.
    let fourth = |t: FitTolerance| {
        let (d, _, it) = grid_of(
            lanes(|s| s.fit_tolerance = t),
            heights(&[100.0, 70.0, 40.0, 10.0]),
        );
        let layout = d.layout();
        rect(&layout, it[3])
    };
    near(
        fourth(FitTolerance::Size(LengthPercentage::Px(35.0))),
        (100.0, 70.0, 100.0, 10.0),
    );
    // A tolerance of 0 leaves only the lowest lane (40).
    near(
        fourth(FitTolerance::Size(LengthPercentage::Px(0.0))),
        (200.0, 40.0, 100.0, 10.0),
    );
}

#[test]
fn normal_is_one_em_of_the_container_font() {
    // The same lanes. 1em of the default 16 px font is 16 px, so only the 40 lane ties
    // (40 + 16 < 70); at 50 px it is 50 px, so the 70 lane ties too.
    let fourth = |font: f32| {
        let (d, _, it) = grid_of(
            lanes(|s| {
                s.font_size = font;
                s.fit_tolerance = FitTolerance::Normal;
            }),
            heights(&[100.0, 70.0, 40.0, 10.0]),
        );
        let layout = d.layout();
        rect(&layout, it[3])
    };
    near(fourth(16.0), (200.0, 40.0, 100.0, 10.0));
    near(fourth(50.0), (100.0, 70.0, 100.0, 10.0));
}

#[test]
fn infinite_places_the_items_strictly_in_order() {
    // Every lane ties, so each item takes the run at the cursor, wrapping to the first lane.
    let (d, _, it) = grid_of(
        lanes(|s| s.fit_tolerance = FitTolerance::Infinite),
        heights(&[100.0, 10.0, 10.0, 10.0]),
    );
    let t = d.layout();
    near(rect(&t, it[0]), (0.0, 0.0, 100.0, 100.0));
    near(rect(&t, it[1]), (100.0, 0.0, 100.0, 10.0));
    near(rect(&t, it[2]), (200.0, 0.0, 100.0, 10.0));
    near(rect(&t, it[3]), (0.0, 100.0, 100.0, 10.0));
}

#[test]
fn a_percentage_tolerance_is_of_the_content_width() {
    // The same lanes in a 300 px content box: 10% is 30 px, so the 70 and 40 lanes tie; 20%
    // is 60 px, so the 100 lane ties too and the first lane wins.
    let fourth = |t: FitTolerance| {
        let (d, _, it) = grid_of(
            lanes(|s| s.fit_tolerance = t),
            heights(&[100.0, 70.0, 40.0, 10.0]),
        );
        let layout = d.layout();
        rect(&layout, it[3])
    };
    near(
        fourth(FitTolerance::Size(LengthPercentage::Percent(10.0))),
        (100.0, 70.0, 100.0, 10.0),
    );
    near(
        fourth(FitTolerance::Size(LengthPercentage::Px(30.0))),
        (100.0, 70.0, 100.0, 10.0),
    );
    near(
        fourth(FitTolerance::Size(LengthPercentage::Percent(20.0))),
        (0.0, 100.0, 100.0, 10.0),
    );
}

#[test]
fn lanes_without_explicit_columns_are_one_lane() {
    let (d, _, it) = grid_of(
        lanes(|s| s.grid_template_columns = Vec::new()),
        heights(&[10.0, 10.0]),
    );
    let t = d.layout();
    assert!(approx(rect(&t, it[0]).0, rect(&t, it[1]).0));
    assert!(approx(rect(&t, it[1]).1, 10.0));
}

/// A row subgrid item whose own line names are `names` (`[x]` at the lines listed, written
/// after a name repeat when flagged).
fn subgrid_rows(names: &[(usize, &str, bool)]) -> ComputedStyle {
    it(|s| {
        s.display = Display::Grid;
        s.grid_rows_extra = Some(Arc::new(TemplateExtra {
            subgrid: true,
            names: names
                .iter()
                .map(|&(line, name, after)| (line, Arc::from(name), after))
                .collect(),
            ..TemplateExtra::default()
        }));
    })
}

/// An item of `w` x `h` px placed between the `x` lines `start` and `end`.
fn placed_item(w: f32, h: f32, (start, end): (i32, i32)) -> ComputedStyle {
    let line = |n| GridLine::Named {
        name: Arc::from("x"),
        n,
    };
    it(|s| {
        s.width = LPA::Px(w);
        s.height = LPA::Px(h);
        s.grid_row = GridPlacement {
            start: line(start),
            end: line(end),
        };
    })
}

/// A row subgrid of a column lanes container whose item is placed between the `x` lines:
/// the subgrid's and the item's rects (in that order).
fn row_subgrid_lane(
    names: &[(usize, &str, bool)],
    (start, end): (i32, i32),
) -> [(f32, f32, f32, f32); 2] {
    let mut d = Doc::new();
    let (_, body) = d.html_body();
    let c = d.el(body, "div", lanes(|_| {}));
    let s = d.el(c, "div", subgrid_rows(names));
    let a = d.el(s, "div", placed_item(100.0, 10.0, (start, end)));
    let t = d.layout();
    [rect(&t, s), rect(&t, a)]
}

#[test]
fn a_row_subgrid_of_column_lanes_is_sized_by_its_subgridded_content() {
    // §11.5 through the subgrid: the item in the subgridded row sizes it, so the lane row
    // and the subgrid are 10 px tall.
    let names = [(0, "x", false), (1, "x", false), (2, "x", true)];
    let [sub, item] = row_subgrid_lane(&names, (-2, -1));
    near(sub, (0.0, 0.0, 100.0, 10.0));
    near(item, (0.0, 0.0, 100.0, 10.0));
}

#[test]
fn a_row_subgrid_item_outside_its_rows_overflows_without_growing_them() {
    // Only the `[x]` written after the name repeat names line 2, so `x -2` is a line past
    // the end: the item spans a leading implicit row and the subgridded row, and its whole
    // contribution is dropped, so the lane row (and the subgrid) keeps its 0 height.
    let [sub, item] = row_subgrid_lane(&[(1, "x", true)], (-2, -1));
    near(sub, (0.0, 0.0, 100.0, 0.0));
    near(item, (0.0, 0.0, 100.0, 10.0));
}

#[test]
fn row_lanes_place_items_in_their_rows() {
    let (d, _, it) = grid_of(
        lanes(|s| {
            s.grid_template_columns = Vec::new();
            s.grid_template_rows = vec![px(50.0)];
        }),
        heights(&[10.0, 10.0]),
    );
    let t = d.layout();
    // The first item's row is 50 px tall: the second item stacks beside it in that row.
    near(rect(&t, it[1]), (100.0, 0.0, 100.0, 10.0));
}

#[test]
fn the_direction_decides_the_axis() {
    let mut s = lanes(|_| {});
    assert!(s.is_column_lanes() && s.is_grid_layout());
    s.grid_template_columns = Vec::new();
    s.grid_template_rows = vec![px(10.0)];
    assert!(!s.is_column_lanes() && s.is_row_lanes() && s.is_grid_layout());
    reverse(false, false)(&mut s);
    assert!(s.is_column_lanes() && !s.is_row_lanes());
    s.grid_lanes_direction.axis = LanesAxis::Row;
    assert!(!s.is_column_lanes() && s.is_row_lanes());
}

fn finite_boxes(b: &LayoutBox) {
    let d = &b.dimensions.content;
    assert!(d.x.is_finite() && d.y.is_finite() && d.width.is_finite() && d.height.is_finite());
    for c in &b.children {
        finite_boxes(c);
    }
}

#[test]
fn many_lanes_and_items_are_bounded() {
    let styles: Vec<ComputedStyle> = (0..3000)
        .map(|i| {
            let mut s = item(1.0, 1.0 + (i % 7) as f32);
            if i % 3 == 0 {
                s.grid_column = lode_css::GridPlacement {
                    start: span(50),
                    end: lode_css::GridLine::Auto,
                };
            }
            s
        })
        .collect();
    let (d, _, _) = grid_of(
        lanes(|s| s.grid_template_columns = vec![px(1.0); 10_000]),
        styles,
    );
    let start = std::time::Instant::now();
    let t = d.layout();
    finite_boxes(t.root.as_ref().unwrap());
    assert!(start.elapsed() < std::time::Duration::from_secs(20));
}

#[test]
fn an_infinite_tolerance_over_many_lanes_is_bounded() {
    // Every run ties, so each auto item takes the run at the cursor: one linear scan of the
    // lanes per item, all charged to the work budget, and no box is left non-finite.
    let styles: Vec<ComputedStyle> = (0..100)
        .map(|i| {
            let mut s = item(1.0, 1.0 + (i % 7) as f32);
            if i % 10 == 0 {
                s.grid_column = lode_css::GridPlacement {
                    start: span(5),
                    end: lode_css::GridLine::Auto,
                };
            }
            s
        })
        .collect();
    let (d, _, it) = grid_of(
        lanes(|s| {
            s.grid_template_columns = vec![px(1.0); 10_000];
            s.fit_tolerance = FitTolerance::Infinite;
        }),
        styles,
    );
    let start = std::time::Instant::now();
    let t = d.layout();
    finite_boxes(t.root.as_ref().unwrap());
    assert!(start.elapsed() < std::time::Duration::from_secs(20));
    assert!(approx(rect(&t, it[0]).0, 0.0));
}

#[test]
fn track_reverse_mirrors_the_place_of_the_lanes() {
    // Two 100 px lanes in an 800 px box: `justify-content` places the block of lanes as
    // usual and `track-reverse` runs them from the inline end, so the lanes land at the
    // mirrored positions and inside the container.
    let x = |justify: JustifyContent, i: usize| {
        let (d, _, it) = grid_of(
            lanes(|s| {
                reverse(true, false)(s);
                s.justify_content = justify;
                s.width = LPA::Px(800.0);
                s.grid_template_columns = vec![px(100.0), px(100.0)];
            }),
            heights(&[10.0, 10.0]),
        );
        let t = d.layout();
        rect(&t, it[i])
    };
    // `end` puts the block at 600..800: lane 0 is at the inline end (700), lane 1 at 600.
    near(x(JustifyContent::End, 0), (700.0, 0.0, 100.0, 10.0));
    near(x(JustifyContent::End, 1), (600.0, 0.0, 100.0, 10.0));
    near(x(JustifyContent::Center, 0), (400.0, 0.0, 100.0, 10.0));
    near(x(JustifyContent::Center, 1), (300.0, 0.0, 100.0, 10.0));
    near(
        x(JustifyContent::SpaceBetween, 0),
        (700.0, 0.0, 100.0, 10.0),
    );
    near(x(JustifyContent::SpaceBetween, 1), (0.0, 0.0, 100.0, 10.0));
}

#[test]
fn justify_items_aligns_an_item_in_its_lane() {
    // A 40 px item in the first of three 100 px lanes.
    let x = |j: AlignItems| {
        let (d, _, it) = grid_of(lanes(|s| s.justify_items = j), vec![item(40.0, 10.0)]);
        let t = d.layout();
        rect(&t, it[0]).0
    };
    near((x(AlignItems::Start), 0.0, 0.0, 0.0), (0.0, 0.0, 0.0, 0.0));
    near(
        (x(AlignItems::Center), 0.0, 0.0, 0.0),
        (30.0, 0.0, 0.0, 0.0),
    );
    near((x(AlignItems::End), 0.0, 0.0, 0.0), (60.0, 0.0, 0.0, 0.0));
    // `flow-start` / `flow-end` follow the placement direction, which is the inline
    // direction here.
    near(
        (x(AlignItems::FlowStart), 0.0, 0.0, 0.0),
        (0.0, 0.0, 0.0, 0.0),
    );
    near(
        (x(AlignItems::FlowEnd), 0.0, 0.0, 0.0),
        (60.0, 0.0, 0.0, 0.0),
    );
}

#[test]
fn flow_start_follows_the_track_direction() {
    // `track-reverse` runs the lanes from the inline end, so the first logical lane is the
    // last physical one (at 200): its `flow-start` is its inline end.
    let x = |j: AlignItems| {
        let (d, _, it) = grid_of(
            lanes(|s| {
                reverse(true, false)(s);
                s.justify_items = j;
            }),
            vec![item(40.0, 10.0)],
        );
        let t = d.layout();
        rect(&t, it[0]).0
    };
    near(
        (x(AlignItems::Start), 0.0, 0.0, 0.0),
        (200.0, 0.0, 0.0, 0.0),
    );
    near((x(AlignItems::End), 0.0, 0.0, 0.0), (260.0, 0.0, 0.0, 0.0));
    near(
        (x(AlignItems::FlowStart), 0.0, 0.0, 0.0),
        (260.0, 0.0, 0.0, 0.0),
    );
    near(
        (x(AlignItems::FlowEnd), 0.0, 0.0, 0.0),
        (200.0, 0.0, 0.0, 0.0),
    );
}

#[test]
fn an_item_intrinsic_width_is_its_content_measure() {
    // The lanes are 100 px wide and the item holds "aa bbbb c" (8 px per character): its
    // min-content width is 32 px ("bbbb") and its max-content width 72 px.
    let width = |kw: SizeKeyword, j: AlignItems| {
        let mut d = Doc::new();
        let (_, body) = d.html_body();
        let c = d.el(body, "div", lanes(|s| s.justify_items = j));
        let mut s = item(0.0, 10.0);
        s.width = LPA::Auto;
        s.size_keywords.width = kw;
        let it = d.el(c, "div", s);
        d.text(it, "aa bbbb c");
        let t = d.layout();
        let r = get(&t, it).dimensions.content;
        (r.x, r.width)
    };
    let start = AlignItems::Stretch;
    near(
        (width(SizeKeyword::MinContent, start).0, 0.0, 0.0, 0.0),
        (0.0, 0.0, 0.0, 0.0),
    );
    assert!(approx(width(SizeKeyword::MinContent, start).1, 32.0));
    assert!(approx(width(SizeKeyword::MaxContent, start).1, 72.0));
    assert!(approx(width(SizeKeyword::FitContent, start).1, 72.0));
    // `auto` and `stretch` (no keyword) fill the lane.
    assert!(
        approx(width(SizeKeyword::None, start).1, 100.0),
        "{:?}",
        width(SizeKeyword::None, start)
    );
    // A `min-content` item is aligned in its lane like any other.
    near(
        (
            width(SizeKeyword::MinContent, AlignItems::Center).0,
            0.0,
            0.0,
            0.0,
        ),
        (34.0, 0.0, 0.0, 0.0),
    );
}

#[test]
fn stacking_axis_alignment_extends_a_last_item_to_the_lowest_lane() {
    // Lane 1 ends at 50 px and lane 2 at 20 px, so only the last item of lane 2 has free
    // space: its alignment container reaches the lowest bottom edge of the last items (50).
    let y = |a: AlignItems| {
        let (d, _, it) = grid_of(
            lanes(|s| {
                s.height = LPA::Px(200.0);
                s.align_items = a;
                s.grid_template_columns = vec![px(100.0), px(100.0)];
            }),
            heights(&[50.0, 20.0]),
        );
        let t = d.layout();
        (rect(&t, it[0]).1, rect(&t, it[1]).1)
    };
    for (align, first, second) in [
        (AlignItems::Start, 0.0, 0.0),
        (AlignItems::End, 0.0, 30.0),
        (AlignItems::Center, 0.0, 15.0),
        (AlignItems::FlexEnd, 0.0, 30.0),
    ] {
        let (a, b) = y(align);
        assert!(approx(a, first) && approx(b, second), "{align:?}: {a}, {b}");
    }
}

#[test]
fn stacking_axis_alignment_moves_only_the_last_item_of_a_lane() {
    // Two 100 px lanes: items 0 and 2 are packed between other items of lane 1, so only item
    // 3 (its last item) and item 1 (the last item of lane 2) can move.
    let r = |a: AlignItems| {
        let (d, _, it) = grid_of(
            lanes(|s| {
                s.align_items = a;
                s.grid_template_columns = vec![px(100.0), px(100.0)];
            }),
            heights(&[10.0, 40.0, 10.0, 10.0]),
        );
        let t = d.layout();
        let r: Vec<(f32, f32, f32, f32)> = it.iter().map(|&n| rect(&t, n)).collect();
        r
    };
    let start = r(AlignItems::Start);
    near(start[0], (0.0, 0.0, 100.0, 10.0));
    near(start[1], (100.0, 0.0, 100.0, 40.0));
    near(start[2], (0.0, 10.0, 100.0, 10.0));
    near(start[3], (0.0, 20.0, 100.0, 10.0));
    // Lane 1 ends at 30 px and lane 2 at 40 px: item 3 has 10 px of free space, item 1 is
    // already at the lowest bottom edge.
    let end = r(AlignItems::End);
    near(end[0], start[0]);
    near(end[1], start[1]);
    near(end[2], start[2]);
    near(end[3], (0.0, 30.0, 100.0, 10.0));
}

#[test]
fn the_row_gap_is_not_free_space_in_the_stacking_axis() {
    // Item 0 is immediately before the spanning item 1, and the 7 px row gap is between
    // them. The gap is placed before the self alignment, so item 0 has no free space and
    // stays where it is, and the spanning item stacks below the gap.
    let y = |a: AlignItems| {
        let mut wide = item(200.0, 10.0);
        wide.grid_column = lode_css::GridPlacement {
            start: span(2),
            end: lode_css::GridLine::Auto,
        };
        let (d, _, it) = grid_of(
            lanes(|s| {
                s.align_items = a;
                s.row_gap = Gap::Size(LengthPercentage::Px(7.0));
                s.grid_template_columns = vec![px(100.0), px(100.0)];
            }),
            vec![item(100.0, 20.0), wide],
        );
        let t = d.layout();
        (rect(&t, it[0]).1, rect(&t, it[1]).1)
    };
    for align in [AlignItems::Start, AlignItems::End, AlignItems::Center] {
        let (a, b) = y(align);
        assert!(approx(a, 0.0) && approx(b, 27.0), "{align:?}: {a}, {b}");
    }
}

fn dense(s: &mut ComputedStyle) {
    s.grid_auto_flow = lode_css::GridAutoFlow::RowDense;
}

#[test]
fn dense_packing_fills_a_skipped_space() {
    // Item 0 fills lane 1 up to 10 and the spanning item 1 sits at 10, so lane 2 skips 0..10.
    // Item 2's normal run is 10 (after item 0), but it fits the skipped space, so it goes
    // there instead.
    let mut wide = item(200.0, 10.0);
    wide.grid_column = lode_css::GridPlacement {
        start: span(2),
        end: lode_css::GridLine::Auto,
    };
    let (d, _, it) = grid_of(
        lanes(|s| {
            dense(s);
            s.grid_template_columns = vec![px(100.0), px(100.0)];
        }),
        vec![item(100.0, 10.0), wide, item(100.0, 10.0)],
    );
    let t = d.layout();
    near(rect(&t, it[0]), (0.0, 0.0, 100.0, 10.0));
    near(rect(&t, it[1]), (0.0, 10.0, 200.0, 10.0));
    near(rect(&t, it[2]), (100.0, 0.0, 100.0, 10.0));
}

#[test]
fn dense_packing_keeps_the_total_size_of_the_tracks() {
    // Item 3 spans all three lanes at 50, which leaves lane 2 (10..50) and lane 3 (10..50)
    // open. Item 4 spans two lanes: over lanes 1 and 2 the used size is 200, like the span
    // it would take normally, so it is packed at 10. When lane 3 is only 50 px wide, the
    // span over lanes 2 and 3 is 150 px instead, and item 4 keeps its normal run at 60.
    let run = |cols: Vec<lode_css::TrackSize>| {
        let mut wide = item(200.0, 10.0);
        wide.grid_column = lode_css::GridPlacement {
            start: span(3),
            end: lode_css::GridLine::Auto,
        };
        let mut two = item(200.0, 10.0);
        two.grid_column = lode_css::GridPlacement {
            start: span(2),
            end: lode_css::GridLine::Auto,
        };
        let mut first = item(100.0, 50.0);
        first.grid_column = lode_css::GridPlacement {
            start: lode_css::GridLine::Line(1),
            end: lode_css::GridLine::Auto,
        };
        let mut second = item(100.0, 10.0);
        second.grid_column = lode_css::GridPlacement {
            start: lode_css::GridLine::Line(2),
            end: lode_css::GridLine::Auto,
        };
        let mut third = item(100.0, 10.0);
        third.grid_column = lode_css::GridPlacement {
            start: lode_css::GridLine::Line(3),
            end: lode_css::GridLine::Auto,
        };
        let (d, _, it) = grid_of(
            lanes(|s| {
                dense(s);
                s.grid_template_columns = cols;
            }),
            vec![first, second, third, wide, two],
        );
        let t = d.layout();
        rect(&t, it[4])
    };
    near(
        run(vec![px(100.0), px(100.0), px(50.0)]),
        (0.0, 60.0, 200.0, 10.0),
    );
    near(
        run(vec![px(100.0), px(100.0), px(100.0)]),
        (100.0, 10.0, 200.0, 10.0),
    );
}

#[test]
fn dense_packing_does_not_pack_into_the_open_end_of_a_lane() {
    // Lane 2 is empty, so item 1's normal run (10) is also the open end of the lane: there
    // is no skipped space and the item stays at 10.
    let (d, _, it) = grid_of(
        lanes(|s| {
            dense(s);
            s.grid_template_columns = vec![px(100.0), px(100.0)];
        }),
        vec![item(100.0, 10.0), item(100.0, 10.0), item(100.0, 10.0)],
    );
    let t = d.layout();
    near(rect(&t, it[0]), (0.0, 0.0, 100.0, 10.0));
    near(rect(&t, it[1]), (100.0, 0.0, 100.0, 10.0));
    near(rect(&t, it[2]), (0.0, 10.0, 100.0, 10.0));
}

#[test]
fn stacking_axis_alignment_of_a_dense_item_fills_its_opening() {
    // Item 3 spans both lanes at 100, and item 4 fits the space above it in lane 2
    // (20..100): the space is the item's alignment container, so `end` moves it to its
    // bottom (90) and `center` to its middle (60).
    let y = |a: AlignItems| {
        let mut wide = item(200.0, 40.0);
        wide.grid_column = lode_css::GridPlacement {
            start: span(2),
            end: lode_css::GridLine::Auto,
        };
        let (d, _, it) = grid_of(
            lanes(|s| {
                dense(s);
                s.align_items = a;
                s.grid_template_columns = vec![px(100.0), px(100.0)];
            }),
            vec![
                item(100.0, 100.0),
                item(100.0, 20.0),
                wide,
                item(100.0, 10.0),
            ],
        );
        let t = d.layout();
        (rect(&t, it[2]).1, rect(&t, it[3]).1)
    };
    assert_eq!(y(AlignItems::Start), (100.0, 20.0));
    assert_eq!(y(AlignItems::End), (100.0, 90.0));
    assert_eq!(y(AlignItems::Center), (100.0, 55.0));
}

#[test]
fn stretch_grows_a_dense_item_over_its_opening() {
    // The same items with `stretch`: item 4 has an auto height, so it grows from 20 to the
    // bottom of its opening (100).
    let mut wide = item(200.0, 40.0);
    wide.grid_column = lode_css::GridPlacement {
        start: span(2),
        end: lode_css::GridLine::Auto,
    };
    let mut last = item(100.0, 0.0);
    last.height = LPA::Auto;
    let (d, _, it) = grid_of(
        lanes(|s| {
            dense(s);
            s.grid_template_columns = vec![px(100.0), px(100.0)];
        }),
        vec![item(100.0, 100.0), item(100.0, 20.0), wide, last],
    );
    let t = d.layout();
    near(rect(&t, it[3]), (100.0, 20.0, 100.0, 80.0));
}

#[test]
fn dense_packing_over_many_lanes_is_bounded() {
    // 10 000 lanes with many mixed spans and `dense`: the search for a skipped space is
    // charged to the work budget by the openings and lanes it inspects, so it stops early
    // and the remaining items keep their normal run.
    let styles: Vec<ComputedStyle> = (0..1000)
        .map(|i| {
            let mut s = item(1.0, 1.0 + (i % 7) as f32);
            if i % 3 == 0 {
                s.grid_column = lode_css::GridPlacement {
                    start: span(50),
                    end: lode_css::GridLine::Auto,
                };
            }
            s
        })
        .collect();
    let (d, _, _) = grid_of(
        lanes(|s| {
            dense(s);
            s.grid_template_columns = vec![px(1.0); 10_000];
        }),
        styles,
    );
    let start = std::time::Instant::now();
    let t = d.layout();
    finite_boxes(t.root.as_ref().unwrap());
    assert!(start.elapsed() < std::time::Duration::from_secs(20));
}

#[test]
fn stacking_axis_alignment_follows_the_fill_direction() {
    // `fill-reverse` stacks the items from the block end, so `flow-start` is the end of the
    // fill (the block end) and `flow-end` its start. Item 1, the last item of the shallow
    // lane, reaches the lowest bottom edge of the last items (50 px): 30 px of free space.
    let y = |a: AlignItems| {
        let (d, _, it) = grid_of(
            lanes(|s| {
                reverse(false, true)(s);
                s.height = LPA::Px(200.0);
                s.align_items = a;
                s.grid_template_columns = vec![px(100.0), px(100.0)];
            }),
            heights(&[50.0, 20.0]),
        );
        let t = d.layout();
        (rect(&t, it[0]).1, rect(&t, it[1]).1)
    };
    // The block sits at the block end (150 px) and the first items at the bottom.
    for (align, first, second) in [
        // The start of the fill is the block end, so `flow-start` and `end` leave item 1
        // at the bottom and `flow-end` and `start` move it up to the block start.
        (AlignItems::FlowStart, 150.0, 180.0),
        (AlignItems::End, 150.0, 180.0),
        (AlignItems::FlowEnd, 150.0, 150.0),
        (AlignItems::Start, 150.0, 150.0),
        (AlignItems::Center, 150.0, 165.0),
    ] {
        let (a, b) = y(align);
        assert!(approx(a, first) && approx(b, second), "{align:?}: {a}, {b}");
    }
}

#[test]
fn stacking_axis_alignment_over_many_lanes_is_bounded() {
    // 10 000 lanes with mixed spans: the pass looks at the item after each item and the
    // last item of every lane once, so it stays linear in the items and the lanes.
    let styles: Vec<ComputedStyle> = (0..1000)
        .map(|i| {
            let mut s = item(1.0, 1.0 + (i % 7) as f32);
            if i % 10 == 0 {
                s.grid_column = lode_css::GridPlacement {
                    start: span(5),
                    end: lode_css::GridLine::Auto,
                };
            }
            s
        })
        .collect();
    let (d, _, _) = grid_of(
        lanes(|s| {
            s.grid_template_columns = vec![px(1.0); 10_000];
            s.align_items = AlignItems::Center;
        }),
        styles,
    );
    let start = std::time::Instant::now();
    let t = d.layout();
    finite_boxes(t.root.as_ref().unwrap());
    assert!(start.elapsed() < std::time::Duration::from_secs(20));
}

#[test]
fn an_item_align_self_overrides_the_stacking_axis_alignment() {
    let mut centred = item(100.0, 20.0);
    centred.align_self = Some(AlignItems::Center);
    let (d, _, it) = grid_of(
        lanes(|s| {
            s.align_items = AlignItems::End;
            s.grid_template_columns = vec![px(100.0), px(100.0)];
        }),
        vec![item(100.0, 50.0), centred],
    );
    let t = d.layout();
    near(rect(&t, it[0]), (0.0, 0.0, 100.0, 50.0));
    near(rect(&t, it[1]), (100.0, 15.0, 100.0, 20.0));
}

#[test]
fn wide_spans_over_many_lanes_are_bounded() {
    // 1000 items with a span of 5000 (or all 10 000) lanes: the run of a candidate is the
    // largest position of its lanes, so a scan must cost one sliding-window pass, not one
    // pass per lane of the span (about 10^10 steps with 10 000 lanes).
    for (tolerance, cols) in [
        (FitTolerance::Size(LengthPercentage::Px(0.0)), 5000),
        (FitTolerance::Size(LengthPercentage::Px(0.0)), 10_000),
        (FitTolerance::Normal, 5000),
        (FitTolerance::Infinite, 5000),
    ] {
        let styles: Vec<ComputedStyle> = (0..1000)
            .map(|i| {
                let mut s = item(1.0, 1.0 + (i % 7) as f32);
                s.grid_column = lode_css::GridPlacement {
                    start: span(cols),
                    end: lode_css::GridLine::Auto,
                };
                s
            })
            .collect();
        let (d, _, _) = grid_of(
            lanes(|s| {
                s.grid_template_columns = vec![px(1.0); 10_000];
                s.fit_tolerance = tolerance.clone();
            }),
            styles,
        );
        let start = std::time::Instant::now();
        let t = d.layout();
        finite_boxes(t.root.as_ref().unwrap());
        assert!(
            start.elapsed() < std::time::Duration::from_secs(20),
            "{tolerance:?} / {cols}: {:?}",
            start.elapsed()
        );
    }
}

#[test]
fn a_floated_lanes_container_sizes_and_places_like_a_float() {
    // A floated column lanes container of a 100 px and a 50 px lane holding 10 and 20 px
    // items shrinks to its lanes (150 px wide) and stacks them; one in row lanes is a block
    // container and shrinks to its widest item (100 px, 30 tall). Both floats sit at the flow
    // position, beside each other.
    let floated = |column: bool| {
        gd(|s| {
            s.display = Display::GridLanes;
            s.float = Float::Left;
            if column {
                s.grid_template_columns = vec![px(100.0), px(50.0)];
            } else {
                s.grid_template_rows = vec![px(50.0)];
            }
        })
    };
    let mut d = Doc::new();
    let (_, body) = d.html_body();
    let a = d.el(body, "div", floated(true));
    let a0 = d.el(a, "div", item(100.0, 10.0));
    let a1 = d.el(a, "div", item(50.0, 20.0));
    let b = d.el(body, "div", floated(false));
    let b0 = d.el(b, "div", item(100.0, 10.0));
    let b1 = d.el(b, "div", item(50.0, 20.0));
    let t = d.layout();
    assert_eq!(rect(&t, a), (0.0, 0.0, 150.0, 20.0));
    assert_eq!(rect(&t, a0), (0.0, 0.0, 100.0, 10.0));
    assert_eq!(rect(&t, a1), (100.0, 0.0, 50.0, 20.0));
    // A row lanes container puts its items in its one 50 px row: the 100 px and 50 px items
    // side by side, so the float shrinks to their 150 px.
    assert_eq!(rect(&t, b), (150.0, 0.0, 150.0, 50.0));
    assert_eq!(rect(&t, b0), (150.0, 0.0, 100.0, 10.0));
    assert_eq!(rect(&t, b1), (250.0, 0.0, 50.0, 20.0));
}

#[test]
fn nested_lanes_are_bounded() {
    let handle = std::thread::Builder::new()
        .stack_size(2 * 1024 * 1024)
        .spawn(|| {
            let mut d = Doc::new();
            let (_, body) = d.html_body();
            let mut parent = body;
            for _ in 0..60 {
                parent = d.el(
                    parent,
                    "div",
                    lanes(|s| s.grid_template_columns = vec![TrackSize::AUTO; 2]),
                );
                d.el(parent, "div", item(10.0, 10.0));
            }
            d.text(parent, "x");
            let start = std::time::Instant::now();
            let t = d.layout();
            finite_boxes(t.root.as_ref().unwrap());
            start.elapsed()
        })
        .expect("spawn");
    let elapsed = handle.join().expect("no stack overflow");
    assert!(elapsed < std::time::Duration::from_secs(20), "{elapsed:?}");
}

/// Row lanes of two 50 px rows, a 5 px column gap and `justify-items` `a`.
fn row_gap_lanes(a: AlignItems) -> ComputedStyle {
    rows(|s| {
        s.grid_template_rows = vec![px(50.0); 2];
        s.column_gap = Gap::Size(LengthPercentage::Px(5.0));
        s.justify_items = a;
    })
}

#[test]
fn row_lanes_justify_items_moves_an_item_through_its_opening() {
    // A (lane 1, 10 px), B (lane 2, 30 px) and the spanning C (30 px at 35) leave lane 1 open
    // from 15 to 35, so A has 20 px of alignment space; D is last at 70, so its alignment
    // container reaches the 300 px content width.
    let case = |a: AlignItems| {
        let (d, _, it) = grid_of(
            row_gap_lanes(a),
            vec![
                item(10.0, 10.0),
                item(30.0, 40.0),
                {
                    let mut c = item(30.0, 30.0);
                    c.grid_row = lode_css::GridPlacement {
                        start: span(2),
                        end: lode_css::GridLine::Auto,
                    };
                    c
                },
                item(10.0, 10.0),
            ],
        );
        let t = d.layout();
        (rect(&t, it[0]).0, rect(&t, it[3]).0)
    };
    assert_eq!(case(AlignItems::Start), (0.0, 70.0));
    assert_eq!(case(AlignItems::Center), (10.0, 180.0));
    assert_eq!(case(AlignItems::End), (20.0, 290.0));
    assert_eq!(case(AlignItems::FlowEnd), (20.0, 290.0));
    assert_eq!(case(AlignItems::FlowStart), (0.0, 70.0));
}

#[test]
fn row_lanes_fill_reverse_stacks_from_the_inline_end() {
    // The items are mirrored within the 300 px content width (A at 280), and `justify-items:
    // start` moves B away from the fill start (the inline end) by the 235 px after it.
    let (d, _, it) = grid_of(
        rows(|s| {
            s.grid_template_rows = vec![px(50.0)];
            s.column_gap = Gap::Size(LengthPercentage::Px(5.0));
            s.grid_lanes_direction.fill_reverse = true;
            s.justify_items = AlignItems::Start;
        }),
        vec![item(20.0, 10.0), item(40.0, 10.0)],
    );
    let t = d.layout();
    near(rect(&t, it[0]), (280.0, 0.0, 20.0, 10.0));
    near(rect(&t, it[1]), (0.0, 0.0, 40.0, 10.0));
}

#[test]
fn row_lanes_align_items_align_an_item_in_its_lane() {
    // The lanes are the block axis: `align-items` moves the 10 px item through its 50 px row
    // and grows it over the row (`stretch`), and `align-self` overrides the container.
    let y = |a: AlignItems| {
        let (d, _, it) = grid_of(
            rows(|s| {
                s.grid_template_rows = vec![px(50.0)];
                s.align_items = a;
            }),
            vec![item(10.0, 10.0)],
        );
        let t = d.layout();
        rect(&t, it[0]).1
    };
    assert_eq!(y(AlignItems::Start), 0.0);
    assert_eq!(y(AlignItems::Center), 20.0);
    assert_eq!(y(AlignItems::End), 40.0);
    let (d, _, it) = grid_of(
        rows(|s| {
            s.grid_template_rows = vec![px(50.0)];
            s.align_items = AlignItems::End;
        }),
        vec![it(|s| {
            s.width = LPA::Px(10.0);
            s.height = LPA::Px(10.0);
            s.align_self = Some(AlignItems::Start);
        })],
    );
    let t = d.layout();
    near(rect(&t, it[0]), (0.0, 0.0, 10.0, 10.0));
}

#[test]
fn row_lanes_justify_self_overrides_the_container() {
    // `justify-items: start` leaves both at the inline start; B (last in the second row) moves
    // to the end of its alignment space, which reaches the 300 px content width.
    let mut b = item(20.0, 10.0);
    b.justify_self = Some(AlignItems::End);
    let (d, _, it) = grid_of(row_gap_lanes(AlignItems::Start), vec![item(10.0, 10.0), b]);
    let t = d.layout();
    near(rect(&t, it[0]), (0.0, 0.0, 10.0, 10.0));
    near(rect(&t, it[1]), (280.0, 50.0, 20.0, 10.0));
}

#[test]
fn row_lanes_stretch_grows_an_auto_item_over_its_rows() {
    let height = |a: AlignItems| {
        let (mut d, _, it) = grid_of(
            rows(|s| {
                s.grid_template_rows = vec![px(50.0)];
                s.align_items = a;
            }),
            vec![it(|_| {})],
        );
        d.text(it[0], "abc"); // 3 characters at 8px, one 19.2px line
        let t = d.layout();
        rect(&t, it[0]).3
    };
    assert_eq!(height(AlignItems::Stretch), 50.0);
    assert_eq!(height(AlignItems::Start), 19.2);
}

#[test]
fn row_lanes_align_items_flow_follows_track_reverse() {
    // The lanes run from the block end with `track-reverse`, so `flow-start` is the bottom of a
    // row and `flow-end` the top, the other way round from the default placement direction.
    let y = |reverse: bool, a: AlignItems| {
        let (d, _, it) = grid_of(
            rows(|s| {
                s.grid_template_rows = vec![px(50.0)];
                s.grid_lanes_direction.track_reverse = reverse;
                s.align_items = a;
            }),
            vec![item(10.0, 10.0)],
        );
        let t = d.layout();
        rect(&t, it[0]).1
    };
    assert_eq!(y(false, AlignItems::FlowStart), 0.0);
    assert_eq!(y(false, AlignItems::FlowEnd), 40.0);
    assert_eq!(y(true, AlignItems::FlowStart), 40.0);
    assert_eq!(y(true, AlignItems::FlowEnd), 0.0);
}

#[test]
fn row_lanes_alignment_over_many_rows_is_bounded() {
    // 1 000 items over 10 000 rows with mixed spans: the openings of every lane and the
    // alignment pass are linear in the items and the lanes, so this stays fast.
    let styles: Vec<ComputedStyle> = (0..1000)
        .map(|i| {
            let mut s = item(1.0 + (i % 7) as f32, 1.0);
            if i % 3 == 0 {
                s.grid_row = lode_css::GridPlacement {
                    start: span(50),
                    end: lode_css::GridLine::Auto,
                };
            }
            s
        })
        .collect();
    let (d, _, _) = grid_of(
        rows(|s| {
            s.grid_template_rows = vec![px(1.0); 10_000];
            s.justify_items = AlignItems::End;
        }),
        styles,
    );
    let start = std::time::Instant::now();
    let t = d.layout();
    finite_boxes(t.root.as_ref().unwrap());
    assert!(start.elapsed() < std::time::Duration::from_secs(20));
}

/// A row lanes container of `lanes` lanes, each `lane` px tall, with items styled by `styles`
/// (their font sizes differ for the baseline tests).
fn row_lanes_texts(
    lanes: f32,
    lane: f32,
    f: impl FnOnce(&mut ComputedStyle),
    sizes: &[f32],
) -> (LayoutTree, Vec<NodeId>, NodeId) {
    let mut d = Doc::new();
    let (_, body) = d.html_body();
    let c = d.el(
        body,
        "div",
        rows(|s| {
            s.grid_template_rows = vec![px(lane); lanes as usize];
            f(s);
        }),
    );
    let ids: Vec<NodeId> = sizes
        .iter()
        .map(|&fs| {
            let n = d.el(c, "div", it(|s| s.font_size = fs));
            d.text(n, "x");
            n
        })
        .collect();
    (d.layout(), ids, c)
}

fn line_baseline(t: &LayoutTree, n: NodeId) -> f32 {
    get_any(t, n).lines[0].baseline
}

#[test]
fn row_lanes_align_items_baseline_shares_the_first_baseline() {
    // Font sizes 16 and 40 px in one 100 px lane: the first baseline of the 40 px item is
    // lower, so the 16 px item is shifted down to it.
    let (t, n, c) = row_lanes_texts(
        1.0,
        100.0,
        |s| s.align_items = AlignItems::Baseline,
        &[16.0, 40.0],
    );
    assert!(approx(line_baseline(&t, n[0]), line_baseline(&t, n[1])));
    // The larger item stays at the top of the lane and the smaller one moved down.
    assert!(approx(rect(&t, n[1]).1, 0.0));
    assert!(rect(&t, n[0]).1 > 1.0);
    // The definite lane stays 100 px tall; the block of items is the lanes'.
    assert!(approx(rect(&t, c).3, 100.0));
}

#[test]
fn row_lanes_last_baseline_aligns_text_from_the_lane_end() {
    let (t, n, _) = row_lanes_texts(
        1.0,
        100.0,
        |s| s.align_items = AlignItems::LastBaseline,
        &[16.0, 40.0],
    );
    assert!(approx(line_baseline(&t, n[0]), line_baseline(&t, n[1])));
    let (_, y, _, h) = rect(&t, n[1]);
    assert!(approx(y + h, 100.0));
    let (_, y, _, h) = rect(&t, n[0]);
    assert!(y > 0.0 && y + h < 100.0);
}

#[test]
fn row_lanes_align_items_baseline_ignores_other_lanes() {
    // One item per lane: a first-baseline sharing group is a start lane, so neither moves.
    let (t, n, _) = row_lanes_texts(
        2.0,
        100.0,
        |s| s.align_items = AlignItems::Baseline,
        &[16.0, 40.0],
    );
    assert!(approx(rect(&t, n[0]).1, 0.0) && approx(rect(&t, n[1]).1, 100.0));
}

#[test]
fn row_lanes_an_auto_block_margin_leaves_the_baseline_group() {
    // A baseline item with an auto block margin takes the free space of its lane instead.
    let (mut d, _, n) = grid_of(
        rows(|s| {
            s.grid_template_rows = vec![px(100.0)];
            s.align_items = AlignItems::Baseline;
        }),
        vec![
            it(|s| {
                s.font_size = 16.0;
                s.margin.top = LPA::Auto;
                s.margin.bottom = LPA::Auto;
            }),
            it(|s| s.font_size = 40.0),
        ],
    );
    d.text(n[0], "x");
    d.text(n[1], "x");
    let t = d.layout();
    assert!(!approx(line_baseline(&t, n[0]), line_baseline(&t, n[1])));
}

#[test]
fn row_lanes_baseline_sharing_grows_an_auto_lane() {
    // The 16 px item wraps over three lines (57.6 px tall) and the 40 px item's first
    // baseline is 21.6 px lower, so the shifted item is 79.2 px tall: the auto lane grows.
    let (mut d, c, n) = grid_of(
        rows(|s| {
            s.grid_template_rows = vec![];
            s.align_items = AlignItems::Baseline;
        }),
        vec![
            it(|s| {
                s.font_size = 16.0;
                s.width = LPA::Px(8.0);
            }),
            it(|s| s.font_size = 40.0),
        ],
    );
    d.text(n[0], "x x x");
    d.text(n[1], "x");
    let t = d.layout();
    assert!(approx(line_baseline(&t, n[0]), line_baseline(&t, n[1])));
    assert!(approx(rect(&t, n[0]).1, 21.6), "{:?}", rect(&t, n[0]));
    assert!(approx(rect(&t, c).3, 79.2), "{:?}", rect(&t, c));
}

/// A positioned container styled by `container` with an out-of-flow child styled by `oof`.
fn lanes_oof(container: ComputedStyle, oof: ComputedStyle) -> (LayoutTree, NodeId, NodeId) {
    let mut d = Doc::new();
    let (_, body) = d.html_body();
    let c = d.el(body, "div", container);
    let n = d.el(c, "div", oof);
    (d.layout(), n, c)
}

/// A 20 x 20 px positioned child.
fn oof() -> ComputedStyle {
    it(|s| {
        s.position = Position::Absolute;
        s.width = LPA::Px(20.0);
        s.height = LPA::Px(20.0);
    })
}

#[test]
fn a_track_reverse_row_lanes_container_starts_its_out_of_flow_children_at_the_block_end() {
    // The lanes run from the block end, so the static position is at the bottom of the
    // 200 px content box (`align-self` `start` is the start of that direction).
    let (t, n, _) = lanes_oof(
        rows(|s| {
            s.width = LPA::Px(200.0);
            s.height = LPA::Px(200.0);
            s.position = Position::Relative;
            s.grid_lanes_direction.track_reverse = true;
        }),
        oof(),
    );
    near(rect(&t, n), (0.0, 180.0, 20.0, 20.0));
}

#[test]
fn a_track_reverse_row_lanes_static_position_follows_align_self() {
    // `start` and `end` swap with the placement direction; `center` keeps the middle.
    let y = |a: AlignItems| {
        let (t, n, _) = lanes_oof(
            rows(|s| {
                s.width = LPA::Px(200.0);
                s.height = LPA::Px(200.0);
                s.position = Position::Relative;
                s.grid_lanes_direction.track_reverse = true;
                s.align_items = a;
            }),
            oof(),
        );
        rect(&t, n).1
    };
    assert_eq!(y(AlignItems::Start), 180.0);
    assert_eq!(y(AlignItems::FlowStart), 180.0);
    assert_eq!(y(AlignItems::End), 0.0);
    assert_eq!(y(AlignItems::FlowEnd), 0.0);
    assert_eq!(y(AlignItems::Center), 90.0);
}

#[test]
fn a_track_reverse_column_lanes_container_starts_its_out_of_flow_children_at_the_inline_end() {
    let (t, n, _) = lanes_oof(
        lanes(|s| {
            s.height = LPA::Px(200.0);
            s.position = Position::Relative;
            s.grid_lanes_direction.track_reverse = true;
        }),
        oof(),
    );
    near(rect(&t, n), (280.0, 0.0, 20.0, 20.0));
}

#[test]
fn a_row_lanes_static_position_ignores_the_lanes_direction_without_track_reverse() {
    let (t, n, _) = lanes_oof(
        rows(|s| {
            s.width = LPA::Px(200.0);
            s.height = LPA::Px(200.0);
            s.position = Position::Relative;
            s.grid_lanes_direction.fill_reverse = true;
        }),
        oof(),
    );
    near(rect(&t, n), (0.0, 0.0, 20.0, 20.0));
}

/// A row subgrid of a row lanes container: the parent has the `rows` px lanes at a 4 px
/// gap and the `names` line names, and the subgrid (`display`, its own row line names
/// `own`) takes `span` lanes from its 2nd line. `items` are its items, each with its
/// `grid-row` placement in the subgrid's lines.
fn row_subgrid_of_row_lanes(
    display: Display,
    rows: &[f32],
    names: &[(usize, &str)],
    own: &[(usize, &str)],
    span: u32,
    items: Vec<(ComputedStyle, Option<(i32, i32)>)>,
) -> (Doc, NodeId, Vec<NodeId>) {
    let mut d = Doc::new();
    let (_, body) = d.html_body();
    let mut p = block();
    p.display = Display::GridLanes;
    p.width = LPA::Px(300.0);
    p.grid_template_rows = rows.iter().copied().map(px).collect();
    p.row_gap = Gap::Size(LengthPercentage::Px(4.0));
    p.grid_rows_extra = (!names.is_empty()).then(|| {
        Arc::new(TemplateExtra {
            names: names
                .iter()
                .map(|&(line, name)| (line, Arc::from(name), false))
                .collect(),
            ..TemplateExtra::default()
        })
    });
    let c = d.el(body, "div", p);
    let sub = it(|s| {
        s.display = display;
        s.grid_rows_extra = Some(Arc::new(TemplateExtra {
            subgrid: true,
            names: own
                .iter()
                .map(|&(line, name)| (line, Arc::from(name), false))
                .collect(),
            ..TemplateExtra::default()
        }));
        s.grid_row = GridPlacement {
            start: GridLine::Line(2),
            end: GridLine::Span(span),
        };
    });
    let sg = d.el(c, "div", sub);
    let nodes = items
        .into_iter()
        .map(|(mut st, placed)| {
            if let Some((start, end)) = placed {
                st.grid_row = GridPlacement {
                    start: GridLine::Line(start),
                    end: GridLine::Line(end),
                };
            }
            d.el(sg, "div", st)
        })
        .collect();
    (d, sg, nodes)
}

fn stretched_item() -> ComputedStyle {
    it(|s| s.width = LPA::Px(24.0))
}

#[test]
fn a_row_subgrid_of_row_lanes_takes_the_parents_rows() {
    // The subgrid spans the parent's lanes 2 and 3 (60 and 80 px) at the parent's 4 px gap,
    // so it is 144 px tall; its items fill their lane row.
    for display in [Display::GridLanes, Display::Grid] {
        let (d, sub, n) = row_subgrid_of_row_lanes(
            display,
            &[40.0, 60.0, 80.0],
            &[],
            &[],
            2,
            vec![
                (stretched_item(), Some((1, 2))),
                (stretched_item(), Some((2, 3))),
            ],
        );
        let t = d.layout();
        // Its auto width is stretched over the lane run (the container's inline content
        // size), and its rows are the parent's rows across its span.
        near(rect(&t, sub), (0.0, 44.0, 300.0, 144.0));
        near(rect(&t, n[0]), (0.0, 44.0, 24.0, 60.0));
        near(rect(&t, n[1]), (0.0, 108.0, 24.0, 80.0));
    }
}

#[test]
fn a_row_subgrid_merges_its_own_row_line_names_with_the_parents() {
    // The subgrid spans the parent's lines 2 to 6, where `[a]` names line 2, `[b]` line 4 and
    // `[a]` line 6; its own `[local] [b] [] [] [b]` names its lines 0 to 4. `local / b` is
    // its first row, `b / b 2` its second, and `b -2 / b -1` its last two.
    let names = [(1, "a"), (3, "b"), (5, "a")];
    let own = [(0, "local"), (1, "b"), (4, "b")];
    let b = |n: i32| GridLine::Named {
        name: Arc::from("b"),
        n,
    };
    let placement = |start: GridLine, end: GridLine| {
        it(|s| {
            s.width = LPA::Px(24.0);
            s.grid_row = GridPlacement { start, end };
        })
    };
    for display in [Display::GridLanes, Display::Grid] {
        let (d, sub, n) = row_subgrid_of_row_lanes(
            display,
            &[20.0, 40.0, 60.0, 80.0, 100.0, 120.0],
            &names,
            &own,
            4,
            vec![
                (placement(GridLine::Ident(Arc::from("local")), b(1)), None),
                (placement(b(1), b(2)), None),
                (placement(b(-2), b(-1)), None),
            ],
        );
        let t = d.layout();
        // The parent's rows 2 to 5 (40, 60, 80 and 100 px) at 4 px gaps.
        near(rect(&t, sub), (0.0, 24.0, 300.0, 292.0));
        near(rect(&t, n[0]), (0.0, 24.0, 24.0, 40.0));
        near(rect(&t, n[1]), (0.0, 68.0, 24.0, 60.0));
        near(rect(&t, n[2]), (0.0, 132.0, 24.0, 184.0));
    }
}

#[test]
fn a_row_subgrid_without_a_parent_grid_is_one_implicit_lane() {
    // `grid-template-rows: subgrid` on a lanes container that no grid lays out has no rows:
    // its items share one implicit lane and nothing panics.
    let (d, c, n) = grid_of(
        lanes(|s| {
            s.grid_template_rows = vec![px(50.0)];
            s.grid_template_columns = Vec::new();
        }),
        vec![],
    );
    let _ = (d, c, n);
}

#[test]
fn a_row_subgrid_is_as_wide_as_its_widest_item() {
    // The subgrid's lanes are its parent's rows, which the intrinsic sizing does not have:
    // its inline size is the largest of its items' (a documented deviation).
    let mut d = Doc::new();
    let (_, body) = d.html_body();
    let c = d.el(
        body,
        "div",
        lanes(|s| {
            s.grid_template_columns = Vec::new();
            s.grid_template_rows = vec![px(50.0)];
            s.size_keywords.width = SizeKeyword::MaxContent;
        }),
    );
    let sub = d.el(
        c,
        "div",
        it(|s| {
            s.display = Display::GridLanes;
            s.grid_rows_extra = Some(Arc::new(TemplateExtra {
                subgrid: true,
                ..TemplateExtra::default()
            }));
        }),
    );
    d.el(sub, "div", item(24.0, 10.0));
    d.el(sub, "div", item(40.0, 10.0));
    let t = d.layout();
    near(rect(&t, sub), (0.0, 0.0, 40.0, 50.0));
}

#[test]
fn many_lanes_of_a_row_subgrid_are_bounded() {
    // 1000 parent rows and 200 items: the subgrid takes 200 of them and its contributions
    // are all charged to the budgets, so no box is left non-finite.
    let rows: Vec<f32> = (0..1000).map(|_| 1.0).collect();
    let items: Vec<(ComputedStyle, Option<(i32, i32)>)> = (0..200)
        .map(|i| (it(|s| s.width = LPA::Px(1.0)), Some((1 + i, 2 + i))))
        .collect();
    let (d, sub, _) = row_subgrid_of_row_lanes(Display::GridLanes, &rows, &[], &[], 200, items);
    let start = std::time::Instant::now();
    let t = d.layout();
    finite_boxes(t.root.as_ref().unwrap());
    assert!(rect(&t, sub).2.is_finite());
    assert!(start.elapsed() < std::time::Duration::from_secs(20));
}

#[test]
fn row_lanes_apply_the_items_block_margins() {
    // The item's 15 px margin-block-start moves it below the lane's start, as in a grid.
    let (d, c, n) = grid_of(
        rows(|s| s.grid_template_rows = vec![px(100.0)]),
        vec![it(|s| {
            s.width = LPA::Px(30.0);
            s.height = LPA::Px(20.0);
            s.margin.top = LPA::Px(15.0);
        })],
    );
    let t = d.layout();
    near(rect(&t, n[0]), (0.0, 15.0, 30.0, 20.0));
    // The margin stays inside the lane: the container is still 100 px tall.
    near(rect(&t, c), (0.0, 0.0, 300.0, 100.0));
}

/// A flex container aligned by `first baseline` holding a row lanes container of `lanes`
/// 50 px rows (styled by `f`), one 16 px text item per row and a 32 px text block after
/// it: the row lanes container, its items and the text block.
fn row_lanes_in_a_baseline_flex(
    lanes: usize,
    f: impl FnOnce(&mut ComputedStyle),
    sizes: &[f32],
) -> (LayoutTree, NodeId, Vec<NodeId>, NodeId) {
    let mut d = Doc::new();
    let (_, body) = d.html_body();
    let flex = d.el(
        body,
        "div",
        it(|s| {
            s.display = Display::Flex;
            s.align_items = AlignItems::Baseline;
        }),
    );
    let c = d.el(
        flex,
        "div",
        rows(|s| {
            s.grid_template_rows = vec![px(50.0); lanes];
            f(s);
        }),
    );
    let ids: Vec<NodeId> = sizes
        .iter()
        .map(|&fs| {
            let n = d.el(
                c,
                "div",
                it(|s| {
                    s.font_size = fs;
                }),
            );
            d.text(n, "x");
            n
        })
        .collect();
    let text = d.el(
        flex,
        "div",
        it(|s| {
            s.font_size = 32.0;
            s.width = LPA::Px(50.0);
        }),
    );
    d.text(text, "x");
    (d.layout(), c, ids, text)
}

#[test]
fn a_row_lanes_container_baseline_is_its_first_lane() {
    // The 16 px item (first baseline 14.4) is in the first lane and the 32 px one (28.8)
    // in the second: the container's first baseline is the first lane's, so against the
    // 32 px sibling (28.8) only the container moves down by 14.4.
    let (t, c, n, text) = row_lanes_in_a_baseline_flex(2, |_| {}, &[16.0, 32.0]);
    near(rect(&t, c), (0.0, 14.4, 300.0, 100.0));
    assert!(approx(rect(&t, n[0]).1, 14.4));
    assert!(approx(rect(&t, n[1]).1, 64.4));
    assert!(approx(rect(&t, text).0, 300.0) && approx(rect(&t, text).1, 0.0));
}

#[test]
fn a_row_lanes_container_baseline_comes_from_a_subgrids_items() {
    // The subgrid spans both 50 px lanes and holds a 16 px item in the first and a 32 px
    // one in the second: the container's first baseline is the subgrid's first item's
    // (14.4), as for a plain grid of the same content.
    let mut d = Doc::new();
    let (_, body) = d.html_body();
    let flex = d.el(
        body,
        "div",
        it(|s| {
            s.display = Display::Flex;
            s.align_items = AlignItems::Baseline;
        }),
    );
    let c = d.el(
        flex,
        "div",
        rows(|s| s.grid_template_rows = vec![px(50.0); 2]),
    );
    let sub = d.el(
        c,
        "div",
        it(|s| {
            s.display = Display::Grid;
            s.grid_rows_extra = Some(Arc::new(TemplateExtra {
                subgrid: true,
                ..TemplateExtra::default()
            }));
            s.grid_row = GridPlacement {
                start: GridLine::Line(1),
                end: GridLine::Line(-1),
            };
        }),
    );
    let a = d.el(
        sub,
        "div",
        it(|s| {
            s.font_size = 16.0;
        }),
    );
    d.text(a, "x");
    let b = d.el(
        sub,
        "div",
        it(|s| {
            s.font_size = 32.0;
        }),
    );
    d.text(b, "x");
    let text = d.el(
        flex,
        "div",
        it(|s| {
            s.font_size = 32.0;
            s.width = LPA::Px(50.0);
        }),
    );
    d.text(text, "x");
    let t = d.layout();
    assert!(approx(rect(&t, a).1, 14.4));
    assert!(approx(rect(&t, b).1, 64.4));
    near(rect(&t, c), (0.0, 14.4, 300.0, 100.0));
    assert!(approx(rect(&t, text).1, 0.0));
}

#[test]
fn row_lanes_align_items_last_baseline_shares_the_last_baseline() {
    // Font sizes 16 and 40 px in one 100 px lane: the last-baseline group sits against the
    // lane's block end, so the shared last baseline is 100 - 12 = 88 (the 40 px item's
    // descent), and the 16 px item moves down to 73.6.
    let (t, n, _) = row_lanes_texts(
        1.0,
        100.0,
        |s| s.align_items = AlignItems::LastBaseline,
        &[16.0, 40.0],
    );
    assert!(
        approx(line_baseline(&t, n[0]), 88.0),
        "{}",
        line_baseline(&t, n[0])
    );
    assert!(approx(line_baseline(&t, n[0]), line_baseline(&t, n[1])));
    assert!(approx(rect(&t, n[0]).1, 73.6), "{:?}", rect(&t, n[0]));
    assert!(approx(rect(&t, n[1]).1, 52.0), "{:?}", rect(&t, n[1]));
}

#[test]
fn a_row_lanes_container_last_baseline_is_its_last_lane() {
    // Items in two 50 px lanes: the 32 px item (last baseline 28.8) is in the last lane, so
    // the container's last baseline is 50 + 28.8 = 78.8; against a 32 px sibling (28.8) in
    // a line 100 px tall, the group sits at the line's block end, so only the sibling moves
    // down by 50.
    let mut d = Doc::new();
    let (_, body) = d.html_body();
    let flex = d.el(
        body,
        "div",
        it(|s| {
            s.display = Display::Flex;
            s.align_items = AlignItems::LastBaseline;
        }),
    );
    let c = d.el(
        flex,
        "div",
        rows(|s| s.grid_template_rows = vec![px(50.0); 2]),
    );
    let a = d.el(c, "div", it(|s| s.font_size = 16.0));
    d.text(a, "x");
    let b = d.el(c, "div", it(|s| s.font_size = 32.0));
    d.text(b, "x");
    let text = d.el(
        flex,
        "div",
        it(|s| {
            s.font_size = 32.0;
            s.width = LPA::Px(50.0);
        }),
    );
    d.text(text, "x");
    let t = d.layout();
    assert!(approx(rect(&t, a).1, 0.0), "{:?}", rect(&t, a));
    assert!(approx(rect(&t, b).1, 50.0), "{:?}", rect(&t, b));
    near(rect(&t, c), (0.0, 0.0, 300.0, 100.0));
    assert!(approx(rect(&t, text).1, 50.0), "{:?}", rect(&t, text));
}

#[test]
fn row_lanes_pack_the_stack_with_justify_content() {
    for (justify, reverse, a, b) in [
        (JustifyContent::Center, false, 115., 145.),
        (JustifyContent::End, false, 230., 260.),
        (JustifyContent::Start, true, 50., 0.),
        (JustifyContent::Center, true, 165., 115.),
    ] {
        let (d, _, ids) = grid_of(
            rows(|s| {
                s.grid_template_rows = vec![px(50.0)];
                s.column_gap = Gap::Size(LengthPercentage::Px(10.));
                s.grid_lanes_direction.fill_reverse = reverse;
                s.justify_content = justify;
            }),
            vec![item(20., 10.), item(40., 10.)],
        );
        let t = d.layout();
        near(rect(&t, ids[0]), (a, 0., 20., 10.));
        near(rect(&t, ids[1]), (b, 0., 40., 10.));
    }
}

#[test]
fn row_lanes_make_room_for_the_largest_span() {
    // One explicit row and an item that spans three: two implicit rows, also with sizes that
    // depend on the items, where a span past the last lane once was out of bounds.
    for auto in [false, true] {
        let mut style = lanes(|s| {
            s.grid_lanes_direction.axis = LanesAxis::Row;
            s.grid_template_columns = vec![];
            s.grid_template_rows = vec![if auto { TrackSize::AUTO } else { px(20.0) }];
            s.grid_auto_rows = vec![px(20.0)];
        });
        style.height = LPA::Auto;
        let mut items = heights(&[20.0, 20.0, 60.0]);
        items[2].grid_row = GridPlacement {
            start: span(3),
            end: GridLine::Auto,
        };
        let (d, _, it) = grid_of(style, items);
        let t = d.layout();
        near(rect(&t, it[2]), (100.0, 0.0, 100.0, 60.0));
    }
}
