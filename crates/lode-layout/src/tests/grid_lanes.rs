//! Grid lanes tests (CSS Grid 3, part 5d-2): a `grid-lanes` container whose grid axis is the
//! inline axis takes its lanes from the columns, places every item into the shortest lane and
//! stacks the items of a lane along the block axis.

use super::grid_tests::{bb, fr, gd, grid_of, it, item, near, px, rect, span};
use super::*;
use lode_css::{
    AlignContent, AlignItems, Gap, GridLanesDirection, GridLine, GridPlacement, JustifyContent,
    LanesAxis,
};

/// A column lanes container.
fn ln(f: impl FnOnce(&mut ComputedStyle)) -> ComputedStyle {
    gd(|s| {
        s.display = Display::GridLanes;
        f(s);
    })
}

#[test]
fn items_fill_the_shortest_lane_and_stack_with_the_gap() {
    let (d, c, n) = grid_of(
        ln(|s| {
            s.grid_template_columns = vec![px(80.0), px(80.0)];
            s.column_gap = Gap::Size(LP::Px(4.0));
        }),
        vec![item(40.0, 26.0); 4],
    );
    let t = d.layout();
    near(rect(&t, n[0]), (0.0, 0.0, 40.0, 26.0));
    near(rect(&t, n[1]), (84.0, 0.0, 40.0, 26.0));
    near(rect(&t, n[2]), (0.0, 30.0, 40.0, 26.0));
    near(rect(&t, n[3]), (84.0, 30.0, 40.0, 26.0));
    // The container is block level, so it is as wide as its containing block and as tall as its
    // tallest lane.
    near(rect(&t, c), (0.0, 0.0, 800.0, 56.0));
}

#[test]
fn a_taller_item_pushes_the_items_of_its_lane_down() {
    let (d, c, n) = grid_of(
        ln(|s| s.grid_template_columns = vec![px(80.0), px(80.0)]),
        vec![
            item(40.0, 100.0),
            item(40.0, 20.0),
            item(40.0, 20.0),
            item(40.0, 10.0),
        ],
    );
    let t = d.layout();
    near(rect(&t, n[0]), (0.0, 0.0, 40.0, 100.0));
    near(rect(&t, n[1]), (80.0, 0.0, 40.0, 20.0));
    // The third item goes into the shorter lane, below the second one.
    near(rect(&t, n[2]), (80.0, 20.0, 40.0, 20.0));
    near(rect(&t, n[3]), (80.0, 40.0, 40.0, 10.0));
    assert!(approx(bb(&t, c).height, 100.0));
}

#[test]
fn fill_reverse_stacks_each_lane_from_its_block_end() {
    let (d, c, n) = grid_of(
        ln(|s| {
            s.grid_template_columns = vec![px(80.0), px(80.0)];
            s.height = LPA::Px(100.0);
            s.grid_lanes_direction = GridLanesDirection {
                axis: LanesAxis::Column,
                track_reverse: false,
                fill_reverse: true,
            };
        }),
        vec![item(40.0, 26.0); 4],
    );
    let t = d.layout();
    // The block of two rows is 52 tall at the start of the 100 px content box; the first item
    // of each lane sits at the block-end and the second one above it.
    near(rect(&t, n[0]), (0.0, 26.0, 40.0, 26.0));
    near(rect(&t, n[1]), (80.0, 26.0, 40.0, 26.0));
    near(rect(&t, n[2]), (0.0, 0.0, 40.0, 26.0));
    near(rect(&t, n[3]), (80.0, 0.0, 40.0, 26.0));
    assert!(approx(bb(&t, c).height, 100.0));
}

#[test]
fn align_content_moves_the_whole_block_along_the_stacking_axis() {
    for (align_content, top) in [
        (AlignContent::Start, 0.0),
        (AlignContent::Center, 40.0),
        (AlignContent::End, 80.0),
    ] {
        let (d, _, n) = grid_of(
            ln(|s| {
                s.grid_template_columns = vec![px(80.0), px(80.0)];
                s.height = LPA::Px(132.0);
                s.align_content = align_content;
            }),
            vec![item(40.0, 26.0); 4],
        );
        let t = d.layout();
        near(rect(&t, n[0]), (0.0, top, 40.0, 26.0));
        near(rect(&t, n[2]), (0.0, top + 26.0, 40.0, 26.0));
    }
}

#[test]
fn justify_items_aligns_the_items_in_their_lane() {
    for (justify_items, x) in [
        (AlignItems::Start, 0.0),
        (AlignItems::Center, 25.0),
        (AlignItems::End, 50.0),
    ] {
        let (d, _, n) = grid_of(
            ln(|s| {
                s.grid_template_columns = vec![px(80.0), px(80.0)];
                s.fit_tolerance = lode_css::FitTolerance::Infinite;
                s.justify_items = justify_items;
            }),
            vec![item(30.0, 10.0), item(30.0, 10.0)],
        );
        let t = d.layout();
        near(rect(&t, n[0]), (x, 0.0, 30.0, 10.0));
        near(rect(&t, n[1]), (80.0 + x, 0.0, 30.0, 10.0));
    }
}

#[test]
fn a_spanning_item_goes_below_every_lane_it_spans() {
    let mut wide = it(|s| {
        s.height = LPA::Px(20.0);
        s.grid_column = GridPlacement {
            start: GridLine::Line(1),
            end: span(2),
        };
    });
    wide.width = LPA::Auto;
    let (d, _, n) = grid_of(
        ln(|s| s.grid_template_columns = vec![px(80.0), px(80.0)]),
        vec![item(40.0, 100.0), item(40.0, 40.0), wide],
    );
    let t = d.layout();
    near(rect(&t, n[0]), (0.0, 0.0, 40.0, 100.0));
    near(rect(&t, n[1]), (80.0, 0.0, 40.0, 40.0));
    // It spans both lanes, so it starts below both (its width is auto, so its content width).
    near(rect(&t, n[2]), (0.0, 100.0, 160.0, 20.0));
}

#[test]
fn an_auto_placed_item_never_overlaps_a_spanning_one() {
    let mut wide = it(|_| {});
    wide.grid_column = GridPlacement {
        start: GridLine::Line(1),
        end: span(2),
    };
    wide.height = LPA::Px(30.0);
    let (d, _, n) = grid_of(
        ln(|s| s.grid_template_columns = vec![px(80.0), px(80.0)]),
        vec![item(40.0, 10.0), wide, item(40.0, 10.0)],
    );
    let t = d.layout();
    near(rect(&t, n[0]), (0.0, 0.0, 40.0, 10.0));
    near(rect(&t, n[1]), (0.0, 10.0, 160.0, 30.0));
    near(rect(&t, n[2]), (0.0, 40.0, 40.0, 10.0));
}

#[test]
fn the_lanes_are_sized_like_grid_columns() {
    let (d, _, n) = grid_of(
        ln(|s| {
            s.grid_template_columns = vec![px(50.0), fr(1.0)];
            s.fit_tolerance = lode_css::FitTolerance::Infinite;
        }),
        vec![item(10.0, 10.0), item(10.0, 10.0)],
    );
    let t = d.layout();
    near(rect(&t, n[0]), (0.0, 0.0, 10.0, 10.0));
    // The flexible lane takes the rest of the 800 px.
    assert!(approx(bb(&t, n[1]).x, 50.0));
    near(rect(&t, n[1]), (50.0, 0.0, 10.0, 10.0));
}

#[test]
fn a_column_lanes_container_is_as_wide_as_its_lanes() {
    let mut style = ln(|s| {
        s.grid_template_columns = vec![px(80.0), px(80.0)];
        s.column_gap = Gap::Size(LP::Px(4.0));
        s.display = Display::InlineGridLanes;
    });
    style.display = Display::InlineGridLanes;
    let (d, c, _) = grid_of(style, vec![item(40.0, 26.0); 2]);
    let t = d.layout();
    // An `inline-grid-lanes` box is as wide as its lanes and the gap.
    near(rect(&t, c), (0.0, 0.0, 164.0, 26.0));
}

#[test]
fn the_stacking_axis_does_not_move_an_out_of_flow_child_with_align_content() {
    let mut style = ln(|s| {
        s.grid_template_columns = vec![px(80.0)];
        s.height = LPA::Px(100.0);
        s.align_content = AlignContent::End;
    });
    style.position = Position::Relative;
    let mut d = Doc::new();
    let (_, body) = d.html_body();
    let c = d.el(body, "div", style);
    d.el(c, "div", item(40.0, 26.0));
    let mut oof = item(20.0, 10.0);
    oof.position = Position::Absolute;
    oof.inset.left = LPA::Px(0.0);
    let o = d.el(c, "div", oof);
    let t = d.layout();
    // The static position stays at the start of the content box.
    near(rect(&t, o), (0.0, 0.0, 20.0, 10.0));
}

#[test]
fn fill_reverse_puts_the_static_position_at_the_block_end() {
    let mut style = ln(|s| {
        s.grid_template_columns = vec![px(80.0)];
        s.height = LPA::Px(100.0);
        s.grid_lanes_direction = GridLanesDirection {
            axis: LanesAxis::Column,
            track_reverse: false,
            fill_reverse: true,
        };
    });
    style.position = Position::Relative;
    let mut d = Doc::new();
    let (_, body) = d.html_body();
    let c = d.el(body, "div", style);
    d.el(c, "div", item(40.0, 26.0));
    let mut oof = item(20.0, 10.0);
    oof.position = Position::Absolute;
    oof.inset.left = LPA::Px(0.0);
    let o = d.el(c, "div", oof);
    let t = d.layout();
    // The stacking flow starts at the block-end of the content box: the box's top is one box
    // height above it.
    assert!(approx(bb(&t, o).y, 90.0), "abs y {}", bb(&t, o).y);
}

#[test]
fn justify_content_places_the_lanes_in_the_inline_axis() {
    let (d, _, n) = grid_of(
        ln(|s| {
            s.grid_template_columns = vec![px(80.0), px(80.0)];
            s.justify_content = JustifyContent::Center;
        }),
        vec![item(40.0, 10.0)],
    );
    let t = d.layout();
    // 800 - 160 px of free space, half of it on the start side.
    near(rect(&t, n[0]), (320.0, 0.0, 40.0, 10.0));
}

#[test]
fn a_row_lanes_container_stays_a_block_container() {
    let (d, _, n) = grid_of(
        ln(|s| s.grid_template_rows = vec![px(80.0), px(80.0)]),
        vec![item(40.0, 10.0), item(40.0, 10.0)],
    );
    let t = d.layout();
    // The block container stacks the items like blocks (the lanes are not laid out yet).
    near(rect(&t, n[0]), (0.0, 0.0, 40.0, 10.0));
    near(rect(&t, n[1]), (0.0, 10.0, 40.0, 10.0));
}
