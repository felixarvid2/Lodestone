//! Column lanes layout tests (CSS Grid 3): `display: grid-lanes` with the inline axis as the grid
//! axis. Placement into the shortest lane, spans, definite columns, `fit-tolerance`,
//! `track-reverse`, `fill-reverse`, `align-content` and robustness.

use super::grid_tests::*;
use super::*;
use lode_css::{
    AlignContent, Display, FitTolerance, GridLanesDirection, GridLine, GridPlacement, LanesAxis,
};

fn lanes(f: impl FnOnce(&mut ComputedStyle)) -> ComputedStyle {
    gd(|s| {
        s.display = Display::GridLanes;
        s.grid_lanes_direction = GridLanesDirection {
            axis: LanesAxis::Column,
            ..GridLanesDirection::default()
        };
        s.fit_tolerance = FitTolerance::Size(LP::Px(0.0));
        f(s);
    })
}

fn two_lanes(s: &mut ComputedStyle) {
    s.grid_template_columns = vec![px(50.0), px(50.0)];
}

#[test]
fn items_go_into_the_shortest_lane() {
    let mut d = Doc::new();
    let (_, body) = d.html_body();
    let c = d.el(body, "div", lanes(two_lanes));
    let a = d.el(c, "div", item(50.0, 30.0));
    let b = d.el(c, "div", item(50.0, 10.0));
    let e = d.el(c, "div", item(50.0, 10.0));
    let f = d.el(c, "div", item(50.0, 10.0));
    let t = d.layout();
    near(rect(&t, a), (0.0, 0.0, 50.0, 30.0));
    near(rect(&t, b), (50.0, 0.0, 50.0, 10.0));
    // Lane 2 (10px) is shorter than lane 1 (30px) until it reaches 20px, then 30px ties.
    near(rect(&t, e), (50.0, 10.0, 50.0, 10.0));
    near(rect(&t, f), (50.0, 20.0, 50.0, 10.0));
    assert_eq!(bb(&t, c).height, 30.0);
}

#[test]
fn the_row_gap_separates_items_in_a_lane() {
    let mut d = Doc::new();
    let (_, body) = d.html_body();
    let c = d.el(
        body,
        "div",
        lanes(|s| {
            s.grid_template_columns = vec![px(50.0)];
            s.row_gap = lode_css::Gap::Size(LP::Px(5.0));
        }),
    );
    let a = d.el(c, "div", item(50.0, 10.0));
    let b = d.el(c, "div", item(50.0, 10.0));
    let t = d.layout();
    near(rect(&t, a), (0.0, 0.0, 50.0, 10.0));
    near(rect(&t, b), (0.0, 15.0, 50.0, 10.0));
    assert_eq!(bb(&t, c).height, 25.0);
}

#[test]
fn fit_tolerance_keeps_the_first_lane_on_a_near_tie() {
    let mut d = Doc::new();
    let (_, body) = d.html_body();
    let c = d.el(
        body,
        "div",
        lanes(|s| {
            two_lanes(s);
            s.fit_tolerance = FitTolerance::Size(LP::Px(10.0));
        }),
    );
    let a = d.el(c, "div", item(50.0, 15.0));
    let b = d.el(c, "div", item(50.0, 10.0));
    // Lanes are 15 and 0 tall; 15 is more than 10 away, so the second lane takes `b`; then
    // 15 and 10 are within 10 of each other, so `e` stays in the first lane.
    let e = d.el(c, "div", item(50.0, 10.0));
    let t = d.layout();
    near(rect(&t, a), (0.0, 0.0, 50.0, 15.0));
    near(rect(&t, b), (50.0, 0.0, 50.0, 10.0));
    near(rect(&t, e), (0.0, 15.0, 50.0, 10.0));
}

#[test]
fn a_spanning_item_starts_below_every_lane_it_spans() {
    let mut d = Doc::new();
    let (_, body) = d.html_body();
    let c = d.el(body, "div", lanes(two_lanes));
    let a = d.el(c, "div", item(50.0, 30.0));
    let b = d.el(
        c,
        "div",
        it(|s| {
            s.height = LPA::Px(10.0);
            s.grid_column = GridPlacement {
                start: line(1),
                end: span(2),
            };
        }),
    );
    let t = d.layout();
    near(rect(&t, a), (0.0, 0.0, 50.0, 30.0));
    near(rect(&t, b), (0.0, 30.0, 100.0, 10.0));
}

#[test]
fn a_definite_column_picks_its_lane() {
    let mut d = Doc::new();
    let (_, body) = d.html_body();
    let c = d.el(body, "div", lanes(two_lanes));
    let a = d.el(
        c,
        "div",
        it(|s| {
            s.height = LPA::Px(10.0);
            s.grid_column = GridPlacement {
                start: line(2),
                end: GridLine::Auto,
            };
        }),
    );
    let b = d.el(c, "div", item(50.0, 10.0));
    let t = d.layout();
    near(rect(&t, a), (50.0, 0.0, 50.0, 10.0));
    near(rect(&t, b), (0.0, 0.0, 50.0, 10.0));
}

#[test]
fn track_reverse_starts_in_the_last_lane() {
    let mut d = Doc::new();
    let (_, body) = d.html_body();
    let c = d.el(
        body,
        "div",
        lanes(|s| {
            two_lanes(s);
            s.grid_lanes_direction.track_reverse = true;
        }),
    );
    let a = d.el(c, "div", item(50.0, 10.0));
    let b = d.el(c, "div", item(50.0, 10.0));
    let t = d.layout();
    near(rect(&t, a), (50.0, 0.0, 50.0, 10.0));
    near(rect(&t, b), (0.0, 0.0, 50.0, 10.0));
}

#[test]
fn fill_reverse_stacks_from_the_block_end() {
    let mut d = Doc::new();
    let (_, body) = d.html_body();
    let c = d.el(
        body,
        "div",
        lanes(|s| {
            s.grid_template_columns = vec![px(50.0)];
            s.grid_lanes_direction.fill_reverse = true;
            s.height = LPA::Px(100.0);
        }),
    );
    let a = d.el(c, "div", item(50.0, 10.0));
    let b = d.el(c, "div", item(50.0, 20.0));
    let t = d.layout();
    // The block of lanes is 30px tall and `align-content: start` keeps it at the top; in it the
    // first item is at the end.
    near(rect(&t, a), (0.0, 20.0, 50.0, 10.0));
    near(rect(&t, b), (0.0, 0.0, 50.0, 20.0));
}

#[test]
fn align_content_moves_the_block_of_lanes() {
    let mut d = Doc::new();
    let (_, body) = d.html_body();
    let c = d.el(
        body,
        "div",
        lanes(|s| {
            s.grid_template_columns = vec![px(50.0)];
            s.height = LPA::Px(100.0);
            s.align_content = AlignContent::End;
        }),
    );
    let a = d.el(c, "div", item(50.0, 10.0));
    let t = d.layout();
    near(rect(&t, a), (0.0, 90.0, 50.0, 10.0));
}

#[test]
fn row_lanes_stay_a_block_container() {
    let mut d = Doc::new();
    let (_, body) = d.html_body();
    let c = d.el(
        body,
        "div",
        lanes(|s| {
            s.grid_lanes_direction.axis = LanesAxis::Row;
        }),
    );
    let a = d.el(c, "div", item(50.0, 10.0));
    let b = d.el(c, "div", item(50.0, 10.0));
    let t = d.layout();
    near(rect(&t, a), (0.0, 0.0, 50.0, 10.0));
    near(rect(&t, b), (0.0, 10.0, 50.0, 10.0));
}

#[test]
fn many_items_and_wide_spans_stay_bounded() {
    let mut d = Doc::new();
    let (_, body) = d.html_body();
    let c = d.el(
        body,
        "div",
        lanes(|s| s.grid_template_columns = vec![px(1.0); 200]),
    );
    for _ in 0..300 {
        d.el(
            c,
            "div",
            it(|s| {
                s.height = LPA::Px(1.0);
                s.grid_column = GridPlacement {
                    start: GridLine::Auto,
                    end: span(10_000),
                };
            }),
        );
    }
    let t = d.layout();
    assert!(bb(&t, c).height >= 300.0);
}

#[test]
fn an_empty_lanes_container_has_no_height() {
    let mut d = Doc::new();
    let (_, body) = d.html_body();
    let c = d.el(body, "div", lanes(two_lanes));
    let t = d.layout();
    assert_eq!(bb(&t, c).height, 0.0);
}
