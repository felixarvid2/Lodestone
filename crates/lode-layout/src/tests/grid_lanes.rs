//! `grid-lanes` layout tests (CSS Grid 3): the column lanes layout, on hand-built DOMs and
//! computed styles. The fake text system advances every character by `0.5 * size`.

use super::*;
use lode_css::{AlignItems, FitTolerance, Gap, GridLanesDirection, LanesAxis, LengthPercentage};

use super::grid_tests::{bb, gd, it, item, near, px, rect};

/// A `grid-lanes` container whose grid axis is the inline axis, with items styled by `styles`.
fn lanes_of(c: ComputedStyle, styles: Vec<ComputedStyle>) -> (Doc, NodeId, Vec<NodeId>) {
    let mut d = Doc::new();
    let (_, body) = d.html_body();
    let c = d.el(body, "div", c);
    let items = styles.into_iter().map(|s| d.el(c, "div", s)).collect();
    (d, c, items)
}

/// A `grid-lanes` container with `lanes` fixed lanes `w` px wide, styled further by `f`.
fn lanes(lanes: usize, w: f32, f: impl FnOnce(&mut ComputedStyle)) -> ComputedStyle {
    gd(move |s| {
        s.display = Display::GridLanes;
        s.grid_template_columns = vec![px(w); lanes];
        f(s);
    })
}

#[test]
fn column_lanes_fill_the_shortest_lane() {
    let (d, c, n) = lanes_of(
        lanes(2, 100.0, |_| {}),
        vec![item(100.0, 20.0), item(100.0, 50.0), item(100.0, 20.0)],
    );
    let t = d.layout();
    // The first item goes into the first lane, the second into the empty other one.
    near(rect(&t, n[0]), (0.0, 0.0, 100.0, 20.0));
    near(rect(&t, n[1]), (100.0, 0.0, 100.0, 50.0));
    // The third goes below the first in the shortest lane.
    near(rect(&t, n[2]), (0.0, 20.0, 100.0, 20.0));
    // The container is block level: its height is the tallest lane.
    near(rect(&t, c), (0.0, 0.0, 800.0, 50.0));
}

#[test]
fn a_column_lanes_container_without_columns_has_one_lane() {
    for axis in [LanesAxis::Normal, LanesAxis::Column] {
        let c = gd(move |s| {
            s.display = Display::GridLanes;
            s.grid_lanes_direction = GridLanesDirection {
                axis,
                ..GridLanesDirection::default()
            };
        });
        let (d, c, n) = lanes_of(c, vec![item(100.0, 10.0), item(50.0, 20.0)]);
        let t = d.layout();
        // One auto lane as wide as its widest item: the items stack in it.
        near(rect(&t, n[0]), (0.0, 0.0, 100.0, 10.0));
        near(rect(&t, n[1]), (0.0, 10.0, 50.0, 20.0));
        near(rect(&t, c), (0.0, 0.0, 800.0, 30.0));
    }
}

#[test]
fn row_lanes_stay_a_block_container() {
    let c = gd(|s| {
        s.display = Display::GridLanes;
        s.grid_template_columns = vec![px(100.0)];
        s.grid_template_rows = vec![];
        s.grid_lanes_direction = GridLanesDirection {
            axis: LanesAxis::Row,
            ..GridLanesDirection::default()
        };
    });
    let (d, c, n) = lanes_of(c, vec![item(100.0, 10.0), item(100.0, 10.0)]);
    let t = d.layout();
    // A block container: the items are blocks in normal flow, not grid items.
    near(rect(&t, n[0]), (0.0, 0.0, 100.0, 10.0));
    near(rect(&t, n[1]), (0.0, 10.0, 100.0, 10.0));
    near(rect(&t, c), (0.0, 0.0, 800.0, 20.0));
}

#[test]
fn only_the_rows_have_tracks_so_the_lanes_are_the_rows() {
    let c = gd(|s| {
        s.display = Display::GridLanes;
        s.grid_template_rows = vec![px(100.0), px(100.0)];
    });
    let (d, _, n) = lanes_of(c, vec![item(10.0, 10.0), item(10.0, 10.0)]);
    let t = d.layout();
    // `normal` with no column tracks: a block container for now (row lanes, part 5d-3).
    near(rect(&t, n[0]), (0.0, 0.0, 10.0, 10.0));
    near(rect(&t, n[1]), (0.0, 10.0, 10.0, 10.0));
}

#[test]
fn the_row_gap_is_between_items_of_a_lane_only() {
    let c = lanes(2, 100.0, |s| s.row_gap = Gap::Size(LP::Px(5.0)));
    let (d, c, n) = lanes_of(c, vec![item(100.0, 20.0); 3]);
    let t = d.layout();
    near(rect(&t, n[0]), (0.0, 0.0, 100.0, 20.0));
    near(rect(&t, n[1]), (100.0, 0.0, 100.0, 20.0));
    // There is a gap before the second item of the first lane, not before the first.
    near(rect(&t, n[2]), (0.0, 25.0, 100.0, 20.0));
    near(rect(&t, c), (0.0, 0.0, 800.0, 45.0));
}

#[test]
fn fit_tolerance_decides_the_lane_the_items_take() {
    // A definite item makes the second lane 2 px tall; the first lane is 10 px tall. Within
    // 1em (16 px) the two tie, so the third item prefers the first lane; with `infinite` or a
    // tolerance of 0 the shortest lane wins.
    let styles = || {
        let mut first = item(100.0, 2.0);
        first.grid_column = lode_css::GridPlacement {
            start: lode_css::GridLine::Line(2),
            end: lode_css::GridLine::Auto,
        };
        vec![first, item(100.0, 10.0), item(100.0, 10.0)]
    };
    let (d, _, n) = lanes_of(lanes(2, 100.0, |_| {}), styles());
    let t = d.layout();
    near(rect(&t, n[1]), (0.0, 0.0, 100.0, 10.0));
    near(rect(&t, n[2]), (0.0, 10.0, 100.0, 10.0));
    for tol in [
        FitTolerance::Infinite,
        FitTolerance::Size(LengthPercentage::Px(0.0)),
    ] {
        let (d, _, n) = lanes_of(lanes(2, 100.0, move |s| s.fit_tolerance = tol), styles());
        let t = d.layout();
        near(rect(&t, n[2]), (100.0, 2.0, 100.0, 10.0));
    }
}

#[test]
fn a_spanning_item_starts_below_every_lane_it_spans() {
    let mut styles = vec![item(100.0, 20.0), item(100.0, 40.0)];
    styles.push(it(|s| {
        s.grid_column = lode_css::GridPlacement {
            start: lode_css::GridLine::Span(2),
            end: lode_css::GridLine::Auto,
        };
        s.width = LPA::Px(200.0);
        s.height = LPA::Px(10.0);
    }));
    let (d, c, n) = lanes_of(lanes(2, 100.0, |_| {}), styles);
    let t = d.layout();
    near(rect(&t, n[0]), (0.0, 0.0, 100.0, 20.0));
    near(rect(&t, n[1]), (100.0, 0.0, 100.0, 40.0));
    // Below the taller lane, across both of them.
    near(rect(&t, n[2]), (0.0, 40.0, 200.0, 10.0));
    near(rect(&t, c), (0.0, 0.0, 800.0, 50.0));
}

#[test]
fn a_definite_grid_column_fixes_the_lane() {
    let mut styles = vec![item(100.0, 10.0)];
    styles.push(it(|s| {
        s.grid_column = lode_css::GridPlacement {
            start: lode_css::GridLine::Line(2),
            end: lode_css::GridLine::Auto,
        };
        s.width = LPA::Px(50.0);
        s.height = LPA::Px(10.0);
    }));
    let (d, c, n) = lanes_of(lanes(3, 100.0, |_| {}), styles);
    let t = d.layout();
    near(rect(&t, n[0]), (0.0, 0.0, 100.0, 10.0));
    // Column line 2 is the start of the second lane.
    near(rect(&t, n[1]), (100.0, 0.0, 50.0, 10.0));
    near(rect(&t, c), (0.0, 0.0, 800.0, 10.0));
}

#[test]
fn items_align_in_their_lane_with_justify_items() {
    let c = lanes(1, 100.0, |s| s.justify_items = AlignItems::Center);
    let (d, _, n) = lanes_of(c, vec![item(40.0, 10.0)]);
    let t = d.layout();
    near(rect(&t, n[0]), (30.0, 0.0, 40.0, 10.0));
}

#[test]
fn stretched_items_fill_their_lane() {
    let (d, _, n) = lanes_of(lanes(2, 100.0, |_| {}), vec![it(|_| {})]);
    let t = d.layout();
    near(rect(&t, n[0]), (0.0, 0.0, 100.0, 0.0));
}

#[test]
fn margins_and_padding_stack_inside_the_lane() {
    let styled = it(|s| {
        s.margin = Edges::all(LPA::Px(5.0));
        s.padding = Edges::all(LP::Px(3.0));
    });
    let (d, c, n) = lanes_of(lanes(1, 100.0, |_| {}), vec![styled.clone(), styled]);
    let t = d.layout();
    // The margin box fills the lane; the second item stacks below the first margin box.
    near(rect(&t, n[0]), (5.0, 5.0, 90.0, 6.0));
    near(rect(&t, n[1]), (5.0, 21.0, 90.0, 6.0));
    near(rect(&t, c), (0.0, 0.0, 800.0, 32.0));
}

#[test]
fn an_inline_column_lanes_container_is_an_atomic_inline() {
    let mut d = Doc::new();
    let (_, body) = d.html_body();
    let mut c = lanes(1, 50.0, |_| {});
    c.display = Display::InlineGridLanes;
    let c = d.el(body, "span", c);
    d.el(c, "item", item(100.0, 10.0));
    d.el(c, "item", item(100.0, 10.0));
    let t = d.layout();
    let r = bb(&t, c);
    // Atomic in the body's line, as wide as its lane and as tall as both items.
    assert!(approx(r.x, 0.0) && approx(r.width, 50.0) && approx(r.height, 20.0));
}

#[test]
fn the_lanes_of_an_empty_container_are_empty() {
    let (d, c, _) = lanes_of(lanes(3, 100.0, |_| {}), Vec::new());
    let t = d.layout();
    near(rect(&t, c), (0.0, 0.0, 800.0, 0.0));
}

#[test]
fn huge_spans_are_bounded() {
    // Every item spans every lane; 300 of them still lay out in the lanes' order.
    let styles = (0..300)
        .map(|_| {
            it(|s| {
                s.grid_column = lode_css::GridPlacement {
                    start: lode_css::GridLine::Span(10_000),
                    end: lode_css::GridLine::Auto,
                };
                s.height = LPA::Px(10.0);
            })
        })
        .collect();
    let (d, c, n) = lanes_of(lanes(3, 100.0, |_| {}), styles);
    let t = d.layout();
    near(rect(&t, n[0]), (0.0, 0.0, 300.0, 10.0));
    near(rect(&t, n[299]), (0.0, 2990.0, 300.0, 10.0));
    near(rect(&t, c), (0.0, 0.0, 800.0, 3000.0));
}
