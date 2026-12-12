//! Grid-lanes layout tests (CSS Grid 3, column lanes) on hand-built DOMs and computed styles.
//! The fake text system advances every character by `0.5 * size` (8 px at the default 16 px).

use super::grid_tests::{bb, gd, it, item, near, px, rect, tracks};
use super::*;
use lode_css::{
    AlignContent, Gap, GridLanesDirection, GridLine, GridPlacement, JustifyContent, LanesAxis,
};

/// A `grid-lanes` container in column lanes, styled by `f`.
fn lanes(f: impl FnOnce(&mut ComputedStyle)) -> ComputedStyle {
    gd(|s| {
        s.display = Display::GridLanes;
        s.grid_lanes_direction = GridLanesDirection {
            axis: LanesAxis::Column,
            track_reverse: false,
            fill_reverse: false,
        };
        f(s)
    })
}

/// An item `w` x `h` at line `line` of the lanes.
fn at_line(w: f32, h: f32, line: i32) -> ComputedStyle {
    it(|s| {
        s.width = LPA::Px(w);
        s.height = LPA::Px(h);
        s.grid_column = GridPlacement {
            start: GridLine::Line(line),
            end: GridLine::Auto,
        };
    })
}

/// An item `w` x `h` spanning `span` lanes from the first one.
fn spanning(w: f32, h: f32, span: u32) -> ComputedStyle {
    it(|s| {
        s.width = LPA::Px(w);
        s.height = LPA::Px(h);
        s.grid_column = GridPlacement {
            start: GridLine::Line(1),
            end: GridLine::Span(span),
        };
    })
}

fn grid_of(container: ComputedStyle, styles: Vec<ComputedStyle>) -> (Doc, NodeId, Vec<NodeId>) {
    let mut d = Doc::new();
    let (_, body) = d.html_body();
    let c = d.el(body, "div", container);
    let items = styles.into_iter().map(|s| d.el(c, "div", s)).collect();
    (d, c, items)
}

#[test]
fn column_lanes_stack_items_in_the_shortest_lane() {
    let (d, c, n) = grid_of(
        lanes(tracks(vec![px(100.0), px(100.0)])),
        vec![item(100.0, 20.0), item(100.0, 30.0), item(100.0, 40.0)],
    );
    let t = d.layout();
    // The first two items fill the lanes; the third starts in the lane that ends first.
    near(rect(&t, n[0]), (0.0, 0.0, 100.0, 20.0));
    near(rect(&t, n[1]), (100.0, 0.0, 100.0, 30.0));
    near(rect(&t, n[2]), (0.0, 20.0, 100.0, 40.0));
    // The container is block level: full width, as tall as its tallest lane.
    near(rect(&t, c), (0.0, 0.0, 800.0, 60.0));
}

#[test]
fn column_lanes_place_a_spanning_item_below_all_its_lanes() {
    let (d, c, n) = grid_of(
        lanes(tracks(vec![px(100.0), px(100.0)])),
        vec![
            item(100.0, 20.0),
            spanning(200.0, 30.0, 2),
            item(100.0, 10.0),
        ],
    );
    let t = d.layout();
    near(rect(&t, n[0]), (0.0, 0.0, 100.0, 20.0));
    // It spans both lanes, so it starts below the first item and grows both of them.
    near(rect(&t, n[1]), (0.0, 20.0, 200.0, 30.0));
    near(rect(&t, n[2]), (100.0, 50.0, 100.0, 10.0));
    assert!(approx(bb(&t, c).height, 60.0));
}

#[test]
fn column_lanes_place_a_definite_item_in_its_lane() {
    let (d, c, n) = grid_of(
        lanes(tracks(vec![px(100.0), px(100.0)])),
        vec![at_line(100.0, 10.0, 2), item(100.0, 20.0)],
    );
    let t = d.layout();
    near(rect(&t, n[0]), (100.0, 0.0, 100.0, 10.0));
    // A definite item leaves the auto-placement cursor alone: the next item takes lane 1.
    near(rect(&t, n[1]), (0.0, 0.0, 100.0, 20.0));
    assert!(approx(bb(&t, c).height, 20.0));
}

#[test]
fn column_lanes_track_reverse_starts_from_the_last_lane() {
    let (d, c, n) = grid_of(
        lanes(|s| {
            s.grid_lanes_direction.track_reverse = true;
            s.grid_template_columns = vec![px(100.0), px(100.0)];
        }),
        vec![item(100.0, 20.0), item(100.0, 10.0)],
    );
    let t = d.layout();
    near(rect(&t, n[0]), (100.0, 0.0, 100.0, 20.0));
    near(rect(&t, n[1]), (0.0, 0.0, 100.0, 10.0));
    assert!(approx(bb(&t, c).height, 20.0));
}

#[test]
fn column_lanes_fill_reverse_stacks_from_the_block_end() {
    let (d, c, n) = grid_of(
        lanes(|s| {
            s.grid_lanes_direction.fill_reverse = true;
            s.grid_template_columns = vec![px(100.0)];
        }),
        vec![item(100.0, 20.0), item(100.0, 30.0)],
    );
    let t = d.layout();
    // The first item in the lane ends at the lanes' block-end.
    near(rect(&t, n[0]), (0.0, 30.0, 100.0, 20.0));
    near(rect(&t, n[1]), (0.0, 0.0, 100.0, 30.0));
    assert!(approx(bb(&t, c).height, 50.0));
}

#[test]
fn column_lanes_put_the_row_gap_between_the_items_of_a_lane() {
    let (d, c, n) = grid_of(
        lanes(|s| {
            s.grid_template_columns = vec![px(100.0)];
            s.row_gap = Gap::Size(LP::Px(10.0));
        }),
        vec![item(100.0, 20.0), item(100.0, 30.0)],
    );
    let t = d.layout();
    near(rect(&t, n[0]), (0.0, 0.0, 100.0, 20.0));
    near(rect(&t, n[1]), (0.0, 30.0, 100.0, 30.0));
    assert!(approx(bb(&t, c).height, 60.0));
}

#[test]
fn column_lanes_align_content_moves_the_lanes_block() {
    let (d, c, n) = grid_of(
        lanes(|s| {
            s.grid_template_columns = vec![px(100.0)];
            s.height = LPA::Px(100.0);
            s.align_content = AlignContent::Center;
        }),
        vec![item(100.0, 20.0)],
    );
    let t = d.layout();
    near(rect(&t, n[0]), (0.0, 40.0, 100.0, 20.0));
    assert!(approx(bb(&t, c).height, 100.0));
}

#[test]
fn column_lanes_justify_content_moves_the_lanes() {
    let (d, _c, n) = grid_of(
        lanes(|s| {
            s.grid_template_columns = vec![px(100.0), px(100.0)];
            s.justify_content = JustifyContent::Center;
        }),
        vec![item(100.0, 20.0), item(100.0, 20.0)],
    );
    let t = d.layout();
    near(rect(&t, n[0]), (300.0, 0.0, 100.0, 20.0));
    near(rect(&t, n[1]), (400.0, 0.0, 100.0, 20.0));
}

#[test]
fn column_lanes_column_gap_separates_the_lanes() {
    let (d, _c, n) = grid_of(
        lanes(|s| {
            s.grid_template_columns = vec![px(100.0), px(100.0)];
            s.column_gap = Gap::Size(LP::Px(10.0));
        }),
        vec![item(100.0, 20.0), item(100.0, 20.0)],
    );
    let t = d.layout();
    near(rect(&t, n[0]), (0.0, 0.0, 100.0, 20.0));
    near(rect(&t, n[1]), (110.0, 0.0, 100.0, 20.0));
}

#[test]
fn column_lanes_direction_normal_takes_the_axis_from_the_templates() {
    // `normal` with column tracks is column lanes; only row tracks would make it row lanes.
    let (d, _c, n) = grid_of(
        gd(|s| {
            s.display = Display::GridLanes;
            s.grid_template_columns = vec![px(100.0), px(100.0)];
        }),
        vec![item(100.0, 20.0), item(100.0, 30.0)],
    );
    let t = d.layout();
    near(rect(&t, n[0]), (0.0, 0.0, 100.0, 20.0));
    near(rect(&t, n[1]), (100.0, 0.0, 100.0, 30.0));
}

#[test]
fn row_lanes_stay_a_block_container() {
    // Row lanes are a follow-up: the container lays out as a block, so its children stack.
    let (d, c, n) = grid_of(
        gd(|s| {
            s.display = Display::GridLanes;
            s.grid_lanes_direction = GridLanesDirection {
                axis: LanesAxis::Row,
                ..GridLanesDirection::default()
            };
            s.grid_template_rows = vec![px(20.0), px(30.0)];
            s.grid_template_columns = vec![px(100.0), px(100.0)];
        }),
        vec![
            it(|s| s.height = LPA::Px(20.0)),
            it(|s| s.height = LPA::Px(30.0)),
        ],
    );
    let t = d.layout();
    near(rect(&t, n[0]), (0.0, 0.0, 800.0, 20.0));
    near(rect(&t, n[1]), (0.0, 20.0, 800.0, 30.0));
    assert!(approx(bb(&t, c).height, 50.0));
}

#[test]
fn column_lanes_with_many_lanes_and_items_are_bounded() {
    // 10 000 lanes and 300 items: every item scans the runs of lanes for its running
    // position, which the work budget bounds; the rest take the first run.
    let (d, c, n) = grid_of(
        lanes(|s| s.grid_template_columns = vec![px(0.1); 10_000]),
        vec![item(0.1, 1.0); 300],
    );
    let t = d.layout();
    for &i in &n {
        let r = bb(&t, i);
        assert!(r.x.is_finite() && r.y.is_finite() && r.width.is_finite());
    }
    assert!(approx(bb(&t, c).height, 1.0));
}
