//! `grid-lanes` in column lanes (CSS Grid 3 §4): placement, stacking, item alignment,
//! `fit-tolerance` and robustness. The lanes are the columns of the explicit grid. [`lanes`]
//! sets a zero `fit-tolerance`, so the tests that use it are about the placement order
//! alone; the tests below that set the property themselves cover the tolerance.

use super::grid_tests::{gd, grid_of, it, item, near, px, rect, span};
use super::*;
use lode_css::{
    AlignContent, AlignItems, FitTolerance, Gap, GridLanesDirection, LanesAxis, LengthPercentage,
    TrackSize,
};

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
fn justify_items_align_the_item_in_its_lane() {
    let x = |j: AlignItems| {
        let (d, _, it) = grid_of(
            lanes(|s| {
                s.grid_template_columns = vec![px(100.0), px(100.0)];
                s.justify_items = j;
            }),
            vec![item(20.0, 10.0)],
        );
        let t = d.layout();
        rect(&t, it[0]).0
    };
    assert!(approx(x(AlignItems::Start), 0.0));
    assert!(approx(x(AlignItems::Center), 40.0));
    assert!(approx(x(AlignItems::End), 80.0));
    // `justify-self` wins over `justify-items`.
    let mut style = item(20.0, 10.0);
    style.justify_self = Some(AlignItems::End);
    let (d, _, it) = grid_of(
        lanes(|s| {
            s.grid_template_columns = vec![px(100.0)];
            s.justify_items = AlignItems::Start;
        }),
        vec![style],
    );
    let t = d.layout();
    assert!(approx(rect(&t, it[0]).0, 80.0));
    // `flow-start` follows the lane direction: backwards with `track-reverse`.
    let reverse_start = lanes(|s| {
        reverse(true, false)(s);
        s.grid_template_columns = vec![px(100.0), px(100.0)];
        s.justify_items = AlignItems::FlowStart;
    });
    let (d, _, it) = grid_of(reverse_start, vec![item(20.0, 10.0)]);
    let t = d.layout();
    assert!(approx(rect(&t, it[0]).0, 180.0));
}

#[test]
fn the_last_item_of_a_lane_reaches_the_last_items_edge() {
    // Lane 1 runs to 80 and lane 2 to 84 (40 px items at 0 and 44): `end` moves the first
    // item down by the 4 px its lane is short of the last item of the other lane.
    let (d, _, it) = grid_of(
        lanes(|s| {
            s.grid_template_columns = vec![px(100.0), px(100.0)];
            s.row_gap = Gap::Size(LengthPercentage::Px(4.0));
            s.align_items = AlignItems::End;
        }),
        heights(&[80.0, 40.0, 40.0]),
    );
    let t = d.layout();
    near(rect(&t, it[0]), (0.0, 4.0, 100.0, 80.0));
    near(rect(&t, it[1]), (100.0, 0.0, 100.0, 40.0));
    near(rect(&t, it[2]), (100.0, 44.0, 100.0, 40.0));
}

#[test]
fn an_item_before_a_spanning_item_fills_the_gap_before_it() {
    // The 60 px item pushes the spanning item to 64, so the 10 px item of lane 1 has its
    // box plus the 4 px gutter before the spanning item (from 24 to 64) to move in.
    let mut wide = it(|s| s.height = LPA::Px(10.0));
    wide.grid_column = lode_css::GridPlacement {
        start: span(2),
        end: lode_css::GridLine::Auto,
    };
    let (d, _, it) = grid_of(
        lanes(|s| {
            s.grid_template_columns = vec![px(100.0), px(100.0)];
            s.row_gap = Gap::Size(LengthPercentage::Px(4.0));
            s.align_items = AlignItems::End;
        }),
        vec![
            item(100.0, 10.0),
            item(100.0, 60.0),
            item(100.0, 10.0),
            wide,
        ],
    );
    let t = d.layout();
    // Every other item is followed by its gutter alone, so it stays put.
    near(rect(&t, it[0]), (0.0, 0.0, 100.0, 10.0));
    near(rect(&t, it[1]), (100.0, 0.0, 100.0, 60.0));
    near(rect(&t, it[2]), (0.0, 50.0, 100.0, 10.0));
    near(rect(&t, it[3]), (0.0, 64.0, 200.0, 10.0));
}

#[test]
fn fill_reverse_points_flow_start_at_the_block_end() {
    // Lanes of 100 px in a 100 px box. Lane 1's last item ends at 40 and lane 2's at 64
    // (its second item at 24), so lane 1 is 24 px short: `flow-start` (the block end,
    // which the last item is already on) keeps it, `flow-end` (the block start) moves it
    // to the end of its container, and `start` / `end` stay on their physical edge.
    let y = |a: AlignItems| {
        let mut styles = heights(&[40.0, 20.0, 40.0]);
        styles[0].align_self = Some(a);
        let (d, _, it) = grid_of(
            lanes(|s| {
                reverse(false, true)(s);
                s.grid_template_columns = vec![px(100.0), px(100.0)];
                s.row_gap = Gap::Size(LengthPercentage::Px(4.0));
                s.height = LPA::Px(100.0);
            }),
            styles,
        );
        let t = d.layout();
        rect(&t, it[0]).1
    };
    assert!(approx(y(AlignItems::FlowStart), 60.0));
    assert!(approx(y(AlignItems::FlowEnd), 36.0));
    assert!(approx(y(AlignItems::Start), 36.0));
    assert!(approx(y(AlignItems::End), 60.0));
    assert!(approx(y(AlignItems::Center), 48.0));
    // `normal` / `stretch` act as the flow start.
    assert!(approx(y(AlignItems::Stretch), 60.0));
}

#[test]
fn auto_margins_keep_their_item_in_place() {
    // The free space of an auto margin takes precedence over the alignment (CSS Box
    // Alignment 3 §4.2), and layout measures such a margin as 0.
    let mut styles = heights(&[80.0, 40.0, 40.0]);
    styles[0].margin = Edges::all(LPA::Px(0.0));
    styles[0].margin.top = LPA::Auto;
    let (d, _, it) = grid_of(
        lanes(|s| {
            s.grid_template_columns = vec![px(100.0), px(100.0)];
            s.row_gap = Gap::Size(LengthPercentage::Px(4.0));
            s.align_items = AlignItems::End;
        }),
        styles,
    );
    let t = d.layout();
    near(rect(&t, it[0]), (0.0, 0.0, 100.0, 80.0));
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

#[test]
fn row_lanes_stay_a_block_container() {
    let (d, _, it) = grid_of(
        lanes(|s| {
            s.grid_template_columns = Vec::new();
            s.grid_template_rows = vec![px(50.0)];
        }),
        heights(&[10.0, 10.0]),
    );
    let t = d.layout();
    near(rect(&t, it[1]), (0.0, 10.0, 100.0, 10.0));
}

#[test]
fn the_direction_decides_the_axis() {
    let mut s = lanes(|_| {});
    assert!(s.is_column_lanes() && s.is_grid_layout());
    s.grid_template_columns = Vec::new();
    s.grid_template_rows = vec![px(10.0)];
    assert!(!s.is_column_lanes() && !s.is_grid_layout());
    reverse(false, false)(&mut s);
    assert!(s.is_column_lanes());
    s.grid_lanes_direction.axis = LanesAxis::Row;
    assert!(!s.is_column_lanes());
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
fn aligning_many_items_over_many_lanes_is_bounded() {
    // The pass over the items and their spans is charged to the work budget; whatever it
    // skips, no box is left non-finite and the layout stays fast.
    let styles: Vec<ComputedStyle> = (0..3000)
        .map(|i| {
            let mut s = item(1.0, 1.0 + (i % 7) as f32);
            if i % 3 == 0 {
                s.grid_column = lode_css::GridPlacement {
                    start: span(50),
                    end: lode_css::GridLine::Auto,
                };
            }
            s.align_self = Some(AlignItems::Center);
            s
        })
        .collect();
    let (d, _, _) = grid_of(
        lanes(|s| {
            reverse(false, true)(s);
            s.grid_template_columns = vec![px(1.0); 10_000];
            s.align_items = AlignItems::End;
        }),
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
