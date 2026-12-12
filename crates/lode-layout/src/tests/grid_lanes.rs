//! Grid lanes (CSS Grid 3) layout tests: a `grid-lanes` container whose grid axis is the
//! inline axis lays its items out in column lanes. Uses the fake text system of the other
//! layout tests (every character advances `0.5 * size`, so 1em is 16 px).

use super::grid_tests::{bb, grid_of, it, near, px, rect};
use super::*;
use lode_css::{
    AlignItems, FitTolerance, Gap, GridLanesDirection, GridLine, GridPlacement, LanesAxis,
    LengthPercentage,
};

/// A column lanes container styled by `f`.
fn gl(f: impl FnOnce(&mut ComputedStyle)) -> ComputedStyle {
    let mut s = block();
    s.display = Display::GridLanes;
    s.grid_lanes_direction = GridLanesDirection {
        axis: LanesAxis::Column,
        track_reverse: false,
        fill_reverse: false,
    };
    f(&mut s);
    s
}

/// An item `w` x `h` px tall (an auto width stretches to its lane when `w` is `None`).
fn lane_item(w: Option<f32>, h: f32) -> ComputedStyle {
    it(|s| {
        if let Some(w) = w {
            s.width = LPA::Px(w);
        }
        s.height = LPA::Px(h);
    })
}
#[test]
fn column_lanes_place_items_in_the_shortest_lane() {
    let (d, c, n) = grid_of(
        gl(|s| {
            s.grid_template_columns = vec![px(100.0), px(50.0)];
            s.fit_tolerance = FitTolerance::Infinite;
        }),
        vec![
            lane_item(None, 10.0),
            lane_item(None, 20.0),
            lane_item(None, 5.0),
            lane_item(None, 30.0),
        ],
    );
    let t = d.layout();
    // Both lanes start at 0: the first item takes the first lane (a tie).
    near(rect(&t, n[0]), (0.0, 0.0, 100.0, 10.0));
    // The second item takes the empty lane; the third the first lane, below item 1.
    near(rect(&t, n[1]), (100.0, 0.0, 50.0, 20.0));
    near(rect(&t, n[2]), (0.0, 10.0, 100.0, 5.0));
    // The fourth item takes the shortest lane (the first one, at 15).
    near(rect(&t, n[3]), (0.0, 15.0, 100.0, 30.0));
    // The height is the tallest lane.
    assert!(approx(bb(&t, c).height, 45.0));
}

#[test]
fn a_container_without_columns_has_one_lane() {
    // No explicit columns: one auto lane, as wide as the container.
    let (d, c, n) = grid_of(
        gl(|_| {}),
        vec![lane_item(None, 10.0), lane_item(None, 20.0)],
    );
    let t = d.layout();
    near(rect(&t, n[0]), (0.0, 0.0, 800.0, 10.0));
    near(rect(&t, n[1]), (0.0, 10.0, 800.0, 20.0));
    assert!(approx(bb(&t, c).height, 30.0));
}

#[test]
fn the_row_gap_comes_before_each_later_item_of_a_lane() {
    let (d, c, n) = grid_of(
        gl(|s| {
            s.grid_template_columns = vec![px(100.0)];
            s.row_gap = Gap::Size(LengthPercentage::Px(4.0));
        }),
        vec![lane_item(None, 10.0), lane_item(None, 20.0)],
    );
    let t = d.layout();
    near(rect(&t, n[0]), (0.0, 0.0, 100.0, 10.0));
    near(rect(&t, n[1]), (0.0, 14.0, 100.0, 20.0));
    // The gap after the last item is not part of the container.
    assert!(approx(bb(&t, c).height, 34.0));
}

#[test]
fn fit_tolerance_ties_lanes_within_one_em() {
    // `normal` is 1em (16px): a lane 6px behind another still ties, so the first lane wins.
    let (d, _, n) = grid_of(
        gl(|s| {
            s.grid_template_columns = vec![px(100.0), px(100.0)];
            s.fit_tolerance = FitTolerance::Normal;
        }),
        vec![lane_item(None, 6.0), lane_item(None, 12.0)],
    );
    let t = d.layout();
    near(rect(&t, n[0]), (0.0, 0.0, 100.0, 6.0));
    // 0 is within 16px of the first lane's 6: the tie goes to the first lane.
    near(rect(&t, n[1]), (0.0, 6.0, 100.0, 12.0));
    // `infinite` never ties: the empty lane is strictly shorter.
    let (d, _, n) = grid_of(
        gl(|s| {
            s.grid_template_columns = vec![px(100.0), px(100.0)];
            s.fit_tolerance = FitTolerance::Infinite;
        }),
        vec![lane_item(None, 6.0), lane_item(None, 12.0)],
    );
    let t = d.layout();
    near(rect(&t, n[1]), (100.0, 0.0, 100.0, 12.0));
}

#[test]
fn a_spanning_item_takes_the_shortest_run_of_lanes() {
    let (d, c, n) = grid_of(
        gl(|s| {
            s.grid_template_columns = vec![px(100.0), px(100.0), px(100.0)];
            s.fit_tolerance = FitTolerance::Infinite;
        }),
        vec![
            lane_item(None, 20.0),
            it(|s| {
                s.height = LPA::Px(10.0);
                s.grid_column = GridPlacement {
                    start: GridLine::Span(2),
                    end: GridLine::Auto,
                };
            }),
            lane_item(None, 5.0),
        ],
    );
    let t = d.layout();
    // The first item takes the first lane; the spanning item takes the empty run of the
    // second and third lanes; the third item then goes below it, in the second lane.
    near(rect(&t, n[1]), (100.0, 0.0, 200.0, 10.0));
    near(rect(&t, n[2]), (100.0, 10.0, 100.0, 5.0));
    // The height is the tallest lane (the first one).
    assert!(approx(bb(&t, c).height, 20.0));
}

#[test]
fn a_definite_column_places_the_item_in_its_lane() {
    let (d, c, n) = grid_of(
        gl(|s| s.grid_template_columns = vec![px(100.0), px(100.0)]),
        vec![
            lane_item(None, 10.0),
            it(|s| {
                s.height = LPA::Px(5.0);
                s.grid_column = GridPlacement {
                    start: GridLine::Line(2),
                    end: GridLine::Auto,
                };
            }),
            lane_item(None, 20.0),
        ],
    );
    let t = d.layout();
    near(rect(&t, n[0]), (0.0, 0.0, 100.0, 10.0));
    // The second item is in the second lane at 0; the third goes into the first lane.
    near(rect(&t, n[1]), (100.0, 0.0, 100.0, 5.0));
    near(rect(&t, n[2]), (0.0, 10.0, 100.0, 20.0));
    assert!(approx(bb(&t, c).height, 30.0));
}

#[test]
fn a_line_before_the_explicit_grid_adds_a_lane_in_front() {
    let (d, _, n) = grid_of(
        gl(|s| s.grid_template_columns = vec![px(100.0)]),
        vec![
            lane_item(None, 10.0),
            it(|s| {
                s.height = LPA::Px(5.0);
                s.grid_column = GridPlacement {
                    start: GridLine::Line(-3),
                    end: GridLine::Auto,
                };
            }),
        ],
    );
    let t = d.layout();
    // The implicit lane is the first one and stretches to the free space; both items go into
    // it (the auto one above the definite one).
    near(rect(&t, n[0]), (0.0, 0.0, 700.0, 10.0));
    near(rect(&t, n[1]), (0.0, 10.0, 700.0, 5.0));
}

#[test]
fn track_reverse_starts_at_the_last_lane() {
    let (d, _, n) = grid_of(
        gl(|s| {
            s.grid_template_columns = vec![px(100.0), px(100.0)];
            s.grid_lanes_direction.track_reverse = true;
            s.fit_tolerance = FitTolerance::Infinite;
        }),
        vec![
            lane_item(None, 10.0),
            lane_item(None, 10.0),
            lane_item(None, 10.0),
        ],
    );
    let t = d.layout();
    near(rect(&t, n[0]), (100.0, 0.0, 100.0, 10.0));
    near(rect(&t, n[1]), (0.0, 0.0, 100.0, 10.0));
    near(rect(&t, n[2]), (100.0, 10.0, 100.0, 10.0));
}

#[test]
fn justify_items_aligns_an_item_in_its_lane() {
    let (d, _, n) = grid_of(
        gl(|s| {
            s.grid_template_columns = vec![px(100.0)];
            s.justify_items = AlignItems::Center;
        }),
        vec![lane_item(Some(20.0), 10.0)],
    );
    let t = d.layout();
    near(rect(&t, n[0]), (40.0, 0.0, 20.0, 10.0));
    // `justify-self` overrides the container's `justify-items`; `end` puts it at the end.
    let (d, _, n) = grid_of(
        gl(|s| {
            s.grid_template_columns = vec![px(100.0)];
            s.justify_items = AlignItems::Center;
        }),
        vec![it(|s| {
            s.width = LPA::Px(20.0);
            s.height = LPA::Px(10.0);
            s.justify_self = Some(AlignItems::End);
        })],
    );
    let t = d.layout();
    near(rect(&t, n[0]), (80.0, 0.0, 20.0, 10.0));
}

#[test]
fn a_stretched_item_fills_its_lane() {
    // `normal` aligns items as `stretch`: an auto width fills the lane.
    let (d, _, n) = grid_of(
        gl(|s| s.grid_template_columns = vec![px(100.0)]),
        vec![lane_item(None, 10.0)],
    );
    let t = d.layout();
    near(rect(&t, n[0]), (0.0, 0.0, 100.0, 10.0));
}

#[test]
fn an_rtl_container_mirrors_the_lanes() {
    let (d, _, n) = grid_of(
        gl(|s| {
            s.direction = lode_css::Direction::Rtl;
            s.grid_template_columns = vec![px(100.0), px(50.0)];
            s.fit_tolerance = FitTolerance::Infinite;
        }),
        vec![lane_item(None, 10.0), lane_item(None, 20.0)],
    );
    let t = d.layout();
    // Lane 1 is the rightmost: the first item is at the right edge.
    near(rect(&t, n[0]), (700.0, 0.0, 100.0, 10.0));
    near(rect(&t, n[1]), (650.0, 0.0, 50.0, 20.0));
}

#[test]
fn an_inline_grid_lanes_is_as_wide_as_its_lanes() {
    let (d, c, n) = grid_of(
        gl(|s| {
            s.display = Display::InlineGridLanes;
            s.grid_template_columns = vec![px(100.0), px(50.0)];
        }),
        vec![lane_item(None, 10.0)],
    );
    let t = d.layout();
    assert!(approx(bb(&t, c).width, 150.0));
    // In an inline formatting context it is an atomic inline at the body's content edge.
    let r = rect(&t, n[0]);
    assert!(
        approx(r.0, 0.0) && approx(r.2, 100.0) && approx(r.3, 10.0),
        "{r:?}"
    );
}

#[test]
fn a_row_lanes_container_stays_a_block_container() {
    // Only the rows have tracks and the axis is `normal`: the block axis is the grid axis,
    // and row lanes are not laid out yet, so the container stays a block container.
    let (d, _, n) = grid_of(
        gl(|s| {
            s.grid_lanes_direction = GridLanesDirection::default();
            s.grid_template_rows = vec![px(10.0), px(10.0)];
            s.grid_template_columns = Vec::new();
        }),
        vec![
            it(|s| {
                s.height = LPA::Px(5.0);
                s.grid_column = GridPlacement {
                    start: GridLine::Line(2),
                    end: GridLine::Auto,
                };
            }),
            lane_item(None, 5.0),
        ],
    );
    let t = d.layout();
    // Blocks: the items stack at their own heights and `grid-column` does nothing.
    near(rect(&t, n[0]), (0.0, 0.0, 800.0, 5.0));
    near(rect(&t, n[1]), (0.0, 5.0, 800.0, 5.0));
}

#[test]
fn out_of_flow_children_take_their_grid_column() {
    let (d, c, n) = grid_of(
        gl(|s| {
            s.grid_template_columns = vec![px(100.0), px(50.0)];
            s.position = Position::Relative;
        }),
        vec![
            lane_item(None, 10.0),
            it(|s| {
                s.position = Position::Absolute;
                s.width = LPA::Percent(100.0);
                s.grid_column = GridPlacement {
                    start: GridLine::Line(1),
                    end: GridLine::Line(2),
                };
            }),
        ],
    );
    let t = d.layout();
    // The area of line 1 to line 2 is the first lane: 100% of it is its width.
    let w = bb(&t, n[1]).width;
    assert!(approx(w, 100.0), "{w}");
    // It does not take part in the lanes.
    assert!(approx(bb(&t, c).height, 10.0));
}

#[test]
fn fit_tolerance_percentages_resolve_against_the_content_width() {
    // A 10% tolerance of an 800px content box is 80px: the second item ties into the first
    // lane even though the empty lane is 10px ahead.
    let (d, _, n) = grid_of(
        gl(|s| {
            s.grid_template_columns = vec![px(100.0), px(100.0)];
            s.fit_tolerance = FitTolerance::Size(LengthPercentage::Percent(10.0));
        }),
        vec![lane_item(None, 10.0), lane_item(None, 20.0)],
    );
    let t = d.layout();
    near(rect(&t, n[1]), (0.0, 10.0, 100.0, 20.0));
    // Without the tolerance the empty lane is taken.
    let (d, _, n) = grid_of(
        gl(|s| {
            s.grid_template_columns = vec![px(100.0), px(100.0)];
            s.fit_tolerance = FitTolerance::Size(LengthPercentage::Percent(0.0));
        }),
        vec![lane_item(None, 10.0), lane_item(None, 20.0)],
    );
    let t = d.layout();
    near(rect(&t, n[1]), (100.0, 0.0, 100.0, 20.0));
}

#[test]
fn lane_searches_stay_within_the_work_budget() {
    // 400 items and 10000 lanes: each item scans the lanes for the shortest run, so the
    // budget stops the scans and the layout still finishes.
    let mut styles = vec![lane_item(None, 1.0)];
    for _ in 0..400 {
        styles.push(it(|s| {
            s.height = LPA::Px(1.0);
            s.grid_column = GridPlacement {
                start: GridLine::Span(2),
                end: GridLine::Auto,
            };
        }));
    }
    let cols = (0..10_000).map(|_| px(1.0)).collect();
    let (d, c, _) = grid_of(gl(move |s| s.grid_template_columns = cols), styles);
    let t = d.layout();
    assert!(bb(&t, c).height > 0.0);
}
