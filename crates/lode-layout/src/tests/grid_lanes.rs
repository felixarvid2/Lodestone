//! Column lanes layout tests (CSS Grid 3 `grid-lanes`): lanes from `grid-template-columns`,
//! shortest-lane placement, stacking, `track-reverse`, `fill-reverse`, `align-content`,
//! `justify-items` / `justify-self` and the block container of row lanes.

use super::grid_tests::*;
use super::*;
use lode_css::{
    AlignContent, AlignItems, Gap, GridAutoFlow, GridLine, GridPlacement, JustifyContent, TrackSize,
};

/// A column lanes container.
fn lanes(f: impl FnOnce(&mut ComputedStyle)) -> ComputedStyle {
    let mut s = ComputedStyle {
        display: Display::GridLanes,
        ..ComputedStyle::default()
    };
    f(&mut s);
    s
}

/// The lanes `s` of a column lanes container.
fn cols(s: Vec<TrackSize>) -> impl FnOnce(&mut ComputedStyle) {
    move |c| c.grid_template_columns = s
}

#[test]
fn items_fill_the_lanes_in_order_and_stack_below_the_tallest() {
    let (d, c, n) = grid_of(
        lanes(tracks(vec![px(100.0), px(50.0)])),
        vec![item(50.0, 10.0), item(20.0, 20.0), item(30.0, 5.0)],
    );
    let t = d.layout();
    // The first two items fill the two empty lanes; the third starts below the first one.
    near(rect(&t, n[0]), (0.0, 0.0, 50.0, 10.0));
    near(rect(&t, n[1]), (100.0, 0.0, 20.0, 20.0));
    near(rect(&t, n[2]), (0.0, 10.0, 30.0, 5.0));
    // The container is as tall as its tallest lane.
    assert!(approx(bb(&t, c).height, 20.0));
}

#[test]
fn an_item_goes_into_the_shortest_lane() {
    let (d, c, n) = grid_of(
        lanes(tracks(vec![px(100.0), px(50.0), px(50.0)])),
        vec![
            item(10.0, 50.0),
            item(10.0, 10.0),
            item(10.0, 10.0),
            item(10.0, 10.0),
        ],
    );
    let t = d.layout();
    near(rect(&t, n[0]), (0.0, 0.0, 10.0, 50.0));
    near(rect(&t, n[1]), (100.0, 0.0, 10.0, 10.0));
    near(rect(&t, n[2]), (150.0, 0.0, 10.0, 10.0));
    // The shortest lane among the ones at 10 px is the first one at or after the cursor.
    near(rect(&t, n[3]), (100.0, 10.0, 10.0, 10.0));
    assert!(approx(bb(&t, c).height, 50.0));
}

#[test]
fn a_spanning_item_stacks_below_every_lane_it_spans() {
    let (d, c, n) = grid_of(
        lanes(tracks(vec![px(100.0), px(100.0)])),
        vec![
            it(|s| {
                s.height = LPA::Px(20.0);
                s.grid_column = GridPlacement {
                    start: GridLine::Span(2),
                    end: GridLine::Auto,
                };
            }),
            it(|s| s.height = LPA::Px(10.0)),
            it(|s| s.height = LPA::Px(10.0)),
            it(|s| s.height = LPA::Px(10.0)),
        ],
    );
    let t = d.layout();
    // The spanning item is as wide as both lanes and stacks at the top of each.
    near(rect(&t, n[0]), (0.0, 0.0, 200.0, 20.0));
    near(rect(&t, n[1]), (0.0, 20.0, 100.0, 10.0));
    near(rect(&t, n[2]), (100.0, 20.0, 100.0, 10.0));
    near(rect(&t, n[3]), (0.0, 30.0, 100.0, 10.0));
    assert!(approx(bb(&t, c).height, 40.0));
}

#[test]
fn a_definite_column_fixes_the_items_lane() {
    let (d, _, n) = grid_of(
        lanes(tracks(vec![px(100.0), px(100.0)])),
        vec![
            it(|s| {
                s.height = LPA::Px(10.0);
                s.grid_column = GridPlacement {
                    start: GridLine::Line(2),
                    end: GridLine::Auto,
                };
            }),
            it(|s| s.height = LPA::Px(10.0)),
            it(|s| s.height = LPA::Px(5.0)),
        ],
    );
    let t = d.layout();
    // A definite item stacks in its lane first and leaves the cursor alone.
    near(rect(&t, n[0]), (100.0, 0.0, 100.0, 10.0));
    near(rect(&t, n[1]), (0.0, 0.0, 100.0, 10.0));
    near(rect(&t, n[2]), (100.0, 10.0, 100.0, 5.0));
}

#[test]
fn a_negative_line_adds_a_leading_lane() {
    let (d, _, n) = grid_of(
        lanes(|s| {
            s.grid_template_columns = vec![px(100.0)];
            s.grid_auto_columns = vec![px(100.0)];
        }),
        vec![
            it(|s| {
                s.height = LPA::Px(10.0);
                s.grid_column = GridPlacement {
                    start: GridLine::Line(-3),
                    end: GridLine::Auto,
                };
            }),
            it(|s| s.height = LPA::Px(5.0)),
        ],
    );
    let t = d.layout();
    // Line -1 is the line before the explicit grid: the item goes to the lane in front of it,
    // which is 100 px wide (the auto columns' initial size).
    assert!(approx(bb(&t, n[0]).x, 0.0));
    // The auto item goes into the empty lane after it.
    near(rect(&t, n[1]), (100.0, 0.0, 100.0, 5.0));
}

#[test]
fn a_gap_sits_between_the_items_of_a_lane() {
    let (d, c, n) = grid_of(
        lanes(|s| {
            s.grid_template_columns = vec![px(100.0)];
            s.row_gap = Gap::Size(LP::Px(5.0));
        }),
        vec![
            it(|s| s.height = LPA::Px(10.0)),
            it(|s| s.height = LPA::Px(20.0)),
        ],
    );
    let t = d.layout();
    near(rect(&t, n[0]), (0.0, 0.0, 100.0, 10.0));
    near(rect(&t, n[1]), (0.0, 15.0, 100.0, 20.0));
    // The last item's gap is not part of the content height.
    assert!(approx(bb(&t, c).height, 35.0));
}

#[test]
fn track_reverse_runs_the_lanes_from_the_inline_end() {
    let (d, _, n) = grid_of(
        lanes(|s| {
            s.grid_template_columns = vec![px(100.0), px(60.0)];
            s.grid_lanes_direction.track_reverse = true;
        }),
        vec![
            it(|s| s.height = LPA::Px(10.0)),
            it(|s| s.height = LPA::Px(10.0)),
        ],
    );
    let t = d.layout();
    // Lane 1 is the last track.
    near(rect(&t, n[0]), (60.0, 0.0, 100.0, 10.0));
    near(rect(&t, n[1]), (0.0, 0.0, 60.0, 10.0));
}

#[test]
fn fill_reverse_stacks_from_the_block_end() {
    let (d, c, n) = grid_of(
        lanes(|s| {
            s.grid_template_columns = vec![px(100.0), px(100.0)];
            s.grid_lanes_direction.fill_reverse = true;
        }),
        vec![
            it(|s| s.height = LPA::Px(10.0)),
            it(|s| s.height = LPA::Px(20.0)),
            it(|s| s.height = LPA::Px(5.0)),
        ],
    );
    let t = d.layout();
    // The first item of every lane sits at the block end.
    near(rect(&t, n[0]), (0.0, 10.0, 100.0, 10.0));
    near(rect(&t, n[1]), (100.0, 0.0, 100.0, 20.0));
    // The item below the first one of a lane follows it towards the block start.
    near(rect(&t, n[2]), (0.0, 5.0, 100.0, 5.0));
    assert!(approx(bb(&t, c).height, 20.0));
}

#[test]
fn align_content_moves_the_block_within_a_definite_height() {
    let (d, _, n) = grid_of(
        lanes(|s| {
            s.grid_template_columns = vec![px(100.0)];
            s.height = LPA::Px(100.0);
            s.align_content = AlignContent::Center;
        }),
        vec![it(|s| s.height = LPA::Px(20.0))],
    );
    let t = d.layout();
    near(rect(&t, n[0]), (0.0, 40.0, 100.0, 20.0));
}

#[test]
fn justify_items_align_an_item_in_its_lane() {
    let (d, _, n) = grid_of(
        lanes(|s| {
            s.grid_template_columns = vec![px(100.0)];
            s.justify_items = AlignItems::Center;
        }),
        vec![
            item(20.0, 10.0),
            it(|s| {
                s.height = LPA::Px(10.0);
                s.justify_self = Some(AlignItems::Stretch);
            }),
        ],
    );
    let t = d.layout();
    near(rect(&t, n[0]), (40.0, 0.0, 20.0, 10.0));
    // A stretch item fills the lane.
    near(rect(&t, n[1]), (0.0, 10.0, 100.0, 10.0));
}

#[test]
fn a_container_without_explicit_columns_has_one_lane() {
    let (d, c, n) = grid_of(
        lanes(|s| {
            // Only the rows have tracks: `normal` makes them the lanes, unless the direction
            // says the columns are.
            s.grid_template_rows = vec![px(20.0)];
            s.grid_lanes_direction.axis = lode_css::LanesAxis::Column;
        }),
        vec![item(20.0, 10.0), item(30.0, 10.0)],
    );
    let t = d.layout();
    near(rect(&t, n[0]), (0.0, 0.0, 20.0, 10.0));
    near(rect(&t, n[1]), (0.0, 10.0, 30.0, 10.0));
    assert!(approx(bb(&t, c).height, 20.0));
}

#[test]
fn row_lanes_stay_a_block_container() {
    let (d, c, n) = grid_of(
        lanes(|s| {
            s.grid_template_rows = vec![px(20.0), px(30.0)];
            s.row_gap = Gap::Size(LP::Px(5.0));
        }),
        vec![item(20.0, 10.0), item(30.0, 10.0)],
    );
    let t = d.layout();
    // `grid-lanes-direction: normal` with only row tracks is row lanes: a block container.
    near(rect(&t, n[0]), (0.0, 0.0, 20.0, 10.0));
    near(rect(&t, n[1]), (0.0, 10.0, 30.0, 10.0));
    assert!(approx(bb(&t, c).height, 20.0));
}

#[test]
fn justify_content_distributes_the_lanes() {
    let (d, _, n) = grid_of(
        lanes(|s| {
            s.grid_template_columns = vec![px(100.0), px(100.0)];
            s.justify_content = JustifyContent::End;
        }),
        vec![
            it(|s| s.height = LPA::Px(10.0)),
            it(|s| s.height = LPA::Px(10.0)),
        ],
    );
    let t = d.layout();
    // The free space of the 800 px wide container is consumed on the inline start side.
    near(rect(&t, n[0]), (600.0, 0.0, 100.0, 10.0));
    near(rect(&t, n[1]), (700.0, 0.0, 100.0, 10.0));
}

#[test]
fn columns_flow_is_a_plain_lane_order() {
    // `grid-auto-flow: column` places items in the implicit lanes of the inline axis, not
    // across rows: the lanes are the columns either way.
    let (d, _, n) = grid_of(
        lanes(|s| {
            s.grid_template_columns = vec![px(100.0)];
            s.grid_auto_flow = GridAutoFlow::Column;
        }),
        vec![
            it(|s| s.height = LPA::Px(10.0)),
            it(|s| s.height = LPA::Px(10.0)),
        ],
    );
    let t = d.layout();
    near(rect(&t, n[0]), (0.0, 0.0, 100.0, 10.0));
    near(rect(&t, n[1]), (0.0, 10.0, 100.0, 10.0));
}

#[test]
fn hostile_lanes_and_items_are_bounded() {
    let many: Vec<TrackSize> = (0..10_000).map(|_| px(1.0)).collect();
    let styles: Vec<ComputedStyle> = (0..1_000)
        .map(|_| it(|s| s.height = LPA::Px(1.0)))
        .collect();
    let (d, c, n) = grid_of(lanes(cols(many)), styles);
    let t = d.layout();
    // Past `MAX_GRID_WORK` candidate scans the remaining items go into the first run.
    let last = bb(&t, n[n.len() - 1]);
    assert!(approx(last.x, 0.0));
    let h = bb(&t, c).height;
    assert!(h.is_finite() && h > 0.0 && h <= 1_000.0);
}

#[test]
fn nested_column_lanes_are_bounded() {
    // A column lanes container inside a column lanes container: each lays out its own items
    // once, and the inner one's height is its items' total.
    let mut d = Doc::new();
    let (_, body) = d.html_body();
    let outer = d.el(
        body,
        "div",
        lanes(|s| s.grid_template_columns = vec![auto()]),
    );
    let inner = d.el(
        outer,
        "div",
        lanes(|s| s.grid_template_columns = vec![px(100.0)]),
    );
    let a = d.el(inner, "div", item(50.0, 10.0));
    let b = d.el(inner, "div", item(50.0, 10.0));
    let t = d.layout();
    near(rect(&t, a), (0.0, 0.0, 50.0, 10.0));
    near(rect(&t, b), (0.0, 10.0, 50.0, 10.0));
    assert!(approx(bb(&t, inner).height, 20.0));
}
