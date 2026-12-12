//! Column lanes layout tests (CSS Grid 3): placement in the shortest lane, the auto-placement
//! cursor, spans, `track-reverse`, `fill-reverse`, the gaps, `align-content` and an
//! `inline-grid-lanes` container's intrinsic width. Row lanes stay a block container.

use super::grid_tests::*;
use super::*;
use lode_css::{
    AlignContent, Display, Gap, GridLanesDirection, GridLine, GridPlacement, LanesAxis, TrackSize,
};

/// A `grid-lanes` container in column lanes.
fn lanes(f: impl FnOnce(&mut ComputedStyle)) -> ComputedStyle {
    let mut s = ComputedStyle {
        display: Display::GridLanes,
        grid_lanes_direction: GridLanesDirection {
            axis: LanesAxis::Column,
            track_reverse: false,
            fill_reverse: false,
        },
        ..ComputedStyle::default()
    };
    f(&mut s);
    s
}

fn columns(v: Vec<TrackSize>) -> impl FnOnce(&mut ComputedStyle) {
    move |s| s.grid_template_columns = v
}

fn height(h: f32) -> impl FnOnce(&mut ComputedStyle) {
    move |s| s.height = LPA::Px(h)
}

#[test]
fn automatic_items_go_into_the_shortest_lane() {
    let mut d = Doc::new();
    let (_, body) = d.html_body();
    let c = d.el(
        body,
        "div",
        lanes(|s| {
            s.width = LPA::Px(100.0);
            columns(vec![px(50.0), px(50.0)])(s);
        }),
    );
    let a = d.el(c, "div", it(height(10.0)));
    let b = d.el(c, "div", it(height(20.0)));
    let e = d.el(c, "div", it(height(5.0)));
    let t = d.layout();
    // `a` opens the first lane, `b` the second (the first tie), and `e` goes back into the
    // first lane below `a`.
    near(rect(&t, a), (0.0, 0.0, 50.0, 10.0));
    near(rect(&t, b), (50.0, 0.0, 50.0, 20.0));
    near(rect(&t, e), (0.0, 10.0, 50.0, 5.0));
    // The container is as tall as its tallest lane.
    near(rect(&t, c), (0.0, 0.0, 100.0, 20.0));
}

#[test]
fn automatic_items_follow_the_auto_placement_cursor() {
    // Zero-height items all tie at the lowest running position, so the cursor decides: the
    // first run at or after it, else the first one (CSS Grid 3 §4.4).
    let mut d = Doc::new();
    let (_, body) = d.html_body();
    let c = d.el(
        body,
        "div",
        lanes(|s| {
            s.width = LPA::Px(150.0);
            columns(vec![px(50.0), px(50.0), px(50.0)])(s);
        }),
    );
    let a = d.el(c, "div", it(height(0.0)));
    let b = d.el(c, "div", it(height(0.0)));
    let e = d.el(c, "div", it(height(0.0)));
    let f = d.el(c, "div", it(height(0.0)));
    let t = d.layout();
    near(rect(&t, a), (0.0, 0.0, 50.0, 0.0));
    near(rect(&t, b), (50.0, 0.0, 50.0, 0.0));
    near(rect(&t, e), (100.0, 0.0, 50.0, 0.0));
    // Past the last lane the cursor wraps: the first run wins again.
    near(rect(&t, f), (0.0, 0.0, 50.0, 0.0));
}

#[test]
fn an_item_spanning_lanes_is_as_wide_as_them() {
    let mut d = Doc::new();
    let (_, body) = d.html_body();
    let c = d.el(
        body,
        "div",
        lanes(|s| {
            s.width = LPA::Px(140.0);
            columns(vec![px(40.0), px(40.0), px(40.0)])(s);
            s.column_gap = Gap::Size(LP::Px(10.0));
        }),
    );
    let a = d.el(
        c,
        "div",
        it(|s| {
            s.height = LPA::Px(10.0);
            s.grid_column = GridPlacement {
                start: span(2),
                end: GridLine::Auto,
            };
        }),
    );
    let b = d.el(c, "div", it(height(10.0)));
    let t = d.layout();
    // The spanning item starts at the first run (the tie) and is as wide as two lanes and the
    // gap between them; the next item goes into the last lane (its position is the lowest).
    near(rect(&t, a), (0.0, 0.0, 90.0, 10.0));
    near(rect(&t, b), (100.0, 0.0, 40.0, 10.0));
}

#[test]
fn a_definite_column_places_an_item_in_its_lane() {
    let mut d = Doc::new();
    let (_, body) = d.html_body();
    let c = d.el(
        body,
        "div",
        lanes(|s| {
            s.width = LPA::Px(100.0);
            columns(vec![px(50.0), px(50.0)])(s);
        }),
    );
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
    let b = d.el(c, "div", it(height(10.0)));
    let t = d.layout();
    near(rect(&t, a), (50.0, 0.0, 50.0, 10.0));
    near(rect(&t, b), (0.0, 0.0, 50.0, 10.0));
}

#[test]
fn track_reverse_runs_the_lanes_from_the_end() {
    let mut d = Doc::new();
    let (_, body) = d.html_body();
    let c = d.el(
        body,
        "div",
        lanes(|s| {
            s.width = LPA::Px(100.0);
            columns(vec![px(50.0), px(50.0)])(s);
            s.grid_lanes_direction.track_reverse = true;
        }),
    );
    let a = d.el(c, "div", it(height(10.0)));
    let b = d.el(c, "div", it(height(10.0)));
    let e = d.el(c, "div", it(height(10.0)));
    let t = d.layout();
    // The first lane is the last track: it is the right one in an `ltr` container.
    near(rect(&t, a), (50.0, 0.0, 50.0, 10.0));
    near(rect(&t, b), (0.0, 0.0, 50.0, 10.0));
    // The lane positions are unchanged, so the third item follows the first.
    near(rect(&t, e), (50.0, 10.0, 50.0, 10.0));
}

#[test]
fn fill_reverse_stacks_from_the_block_end() {
    let mut d = Doc::new();
    let (_, body) = d.html_body();
    let c = d.el(
        body,
        "div",
        lanes(|s| {
            s.width = LPA::Px(100.0);
            s.grid_lanes_direction.fill_reverse = true;
        }),
    );
    let a = d.el(c, "div", it(height(10.0)));
    let b = d.el(c, "div", it(height(20.0)));
    let e = d.el(c, "div", it(height(30.0)));
    let t = d.layout();
    // The block is 60 px tall: the first item's bottom edge is the block end, and the
    // following ones stack upwards.
    near(rect(&t, a), (0.0, 50.0, 100.0, 10.0));
    near(rect(&t, b), (0.0, 30.0, 100.0, 20.0));
    near(rect(&t, e), (0.0, 0.0, 100.0, 30.0));
    near(rect(&t, c), (0.0, 0.0, 100.0, 60.0));
}

#[test]
fn align_content_moves_the_block_as_a_whole() {
    // The container is 100 px tall and the block 60 px: `end` moves it down 40 px, and
    // `fill-reverse` stacks within it.
    let mut d = Doc::new();
    let (_, body) = d.html_body();
    let c = d.el(
        body,
        "div",
        lanes(|s| {
            s.width = LPA::Px(100.0);
            s.height = LPA::Px(100.0);
            s.align_content = AlignContent::End;
            s.grid_lanes_direction.fill_reverse = true;
        }),
    );
    let a = d.el(c, "div", it(height(10.0)));
    let b = d.el(c, "div", it(height(20.0)));
    let e = d.el(c, "div", it(height(30.0)));
    let t = d.layout();
    near(rect(&t, a), (0.0, 90.0, 100.0, 10.0));
    near(rect(&t, b), (0.0, 70.0, 100.0, 20.0));
    near(rect(&t, e), (0.0, 40.0, 100.0, 30.0));
    // The container keeps its definite height.
    near(rect(&t, c), (0.0, 0.0, 100.0, 100.0));
}

#[test]
fn the_row_gap_separates_the_items_of_a_lane() {
    let mut d = Doc::new();
    let (_, body) = d.html_body();
    let c = d.el(
        body,
        "div",
        lanes(|s| {
            s.width = LPA::Px(100.0);
            s.row_gap = Gap::Size(LP::Px(5.0));
        }),
    );
    let a = d.el(c, "div", it(height(10.0)));
    let b = d.el(c, "div", it(height(20.0)));
    let t = d.layout();
    near(rect(&t, a), (0.0, 0.0, 100.0, 10.0));
    near(rect(&t, b), (0.0, 15.0, 100.0, 20.0));
    near(rect(&t, c), (0.0, 0.0, 100.0, 35.0));
}

#[test]
fn a_container_without_explicit_columns_has_one_lane() {
    let mut d = Doc::new();
    let (_, body) = d.html_body();
    let c = d.el(body, "div", lanes(|s| s.width = LPA::Px(100.0)));
    let a = d.el(c, "div", it(height(10.0)));
    let b = d.el(c, "div", it(height(10.0)));
    let t = d.layout();
    near(rect(&t, a), (0.0, 0.0, 100.0, 10.0));
    near(rect(&t, b), (0.0, 10.0, 100.0, 10.0));
    near(rect(&t, c), (0.0, 0.0, 100.0, 20.0));
}

#[test]
fn row_lanes_still_lay_out_as_a_block_container() {
    // A `grid-lanes` container whose grid axis is the block axis lays out as a block
    // container for now (part 5d-3): its children are blocks, not items.
    let mut d = Doc::new();
    let (_, body) = d.html_body();
    let c = d.el(
        body,
        "div",
        ComputedStyle {
            display: Display::GridLanes,
            grid_template_rows: vec![px(30.0)],
            width: LPA::Px(100.0),
            ..ComputedStyle::default()
        },
    );
    let a = d.el(c, "div", it(height(30.0)));
    let b = d.el(c, "div", it(height(30.0)));
    let t = d.layout();
    near(rect(&t, a), (0.0, 0.0, 100.0, 30.0));
    near(rect(&t, b), (0.0, 30.0, 100.0, 30.0));
}

#[test]
fn an_inline_grid_lanes_container_is_as_wide_as_its_lanes() {
    // An atomic `inline-grid-lanes` container is as wide as its lanes' max-content widths.
    let mut d = Doc::new();
    let (_, body) = d.html_body();
    let p = d.el(body, "p", block());
    d.text(p, "x");
    let c = d.el(
        p,
        "span",
        ComputedStyle {
            display: Display::InlineGridLanes,
            grid_lanes_direction: GridLanesDirection {
                axis: LanesAxis::Column,
                track_reverse: false,
                fill_reverse: false,
            },
            column_gap: Gap::Size(LP::Px(10.0)),
            grid_template_columns: vec![auto(), auto()],
            ..ComputedStyle::default()
        },
    );
    d.el(c, "div", item(20.0, 10.0));
    d.el(c, "div", item(30.0, 10.0));
    let t = d.layout();
    let box_ = get_any(&t, c).dimensions.border_box();
    assert!(approx(box_.width, 60.0), "{box_:?}");
}

#[test]
fn a_definite_item_leaves_the_auto_placement_cursor_alone() {
    // Three lanes and zero-height items: the definite item in the second lane must not move
    // the cursor, so the automatic item takes the first run at or after lane 0.
    let mut d = Doc::new();
    let (_, body) = d.html_body();
    let c = d.el(
        body,
        "div",
        lanes(|s| {
            s.width = LPA::Px(150.0);
            columns(vec![px(50.0), px(50.0), px(50.0)])(s);
        }),
    );
    d.el(
        c,
        "div",
        it(|s| {
            s.height = LPA::Px(0.0);
            s.grid_column = GridPlacement {
                start: line(2),
                end: GridLine::Auto,
            };
        }),
    );
    let b = d.el(c, "div", it(height(0.0)));
    let t = d.layout();
    near(rect(&t, b), (0.0, 0.0, 50.0, 0.0));
}

#[test]
fn a_negative_line_adds_a_lane_in_front() {
    // `grid-column: -4` is one line before the explicit grid of two columns: it creates one
    // leading implicit lane, and the explicit lanes move one to the right.
    let mut d = Doc::new();
    let (_, body) = d.html_body();
    let c = d.el(
        body,
        "div",
        lanes(|s| {
            s.width = LPA::Px(150.0);
            columns(vec![px(50.0), px(50.0)])(s);
        }),
    );
    let a = d.el(
        c,
        "div",
        it(|s| {
            s.height = LPA::Px(10.0);
            s.grid_column = GridPlacement {
                start: line(-4),
                end: GridLine::Auto,
            };
        }),
    );
    let b = d.el(c, "div", it(height(0.0)));
    let t = d.layout();
    near(rect(&t, a), (0.0, 0.0, 50.0, 10.0));
    // The automatic item goes into the first explicit lane.
    near(rect(&t, b), (50.0, 0.0, 50.0, 0.0));
}

#[test]
fn text_in_a_column_lanes_container_is_one_anonymous_item() {
    // A run of text is one anonymous item (CSS Grid 1 §6); it fills its lane.
    let mut d = Doc::new();
    let (_, body) = d.html_body();
    let c = d.el(
        body,
        "div",
        lanes(|s| {
            s.width = LPA::Px(100.0);
            columns(vec![px(50.0), px(50.0)])(s);
        }),
    );
    let a = d.el(c, "div", item(20.0, 10.0));
    d.text(c, "hello");
    let t = d.layout();
    near(rect(&t, a), (0.0, 0.0, 20.0, 10.0));
    let items = &get_any(&t, c).children;
    assert_eq!(items.len(), 2);
    let text = items[1].dimensions.border_box();
    assert!(approx(text.x, 50.0) && approx(text.width, 50.0), "{text:?}");
    // One line of the 16 px font.
    assert!(approx(text.height, 19.2), "{text:?}");
}

#[test]
fn hostile_lane_counts_are_bounded() {
    // 10 000 lanes and thousands of items with huge spans exhaust the work budget; the rest
    // of the items are placed in the first lane without scanning.
    let elapsed = on_small_stack(|| {
        let mut d = Doc::new();
        let (_, body) = d.html_body();
        let c = d.el(
            body,
            "div",
            lanes(|s| {
                s.width = LPA::Px(100.0);
                s.grid_template_columns = vec![px(1.0); 1000];
            }),
        );
        let wide = GridPlacement {
            start: line(1),
            end: line(10_000),
        };
        for i in 0..2000 {
            let s = if i < 2 {
                it(|s| {
                    s.height = LPA::Px(1.0);
                    s.grid_column = wide.clone();
                })
            } else {
                it(|s| {
                    s.height = LPA::Px(1.0);
                    s.grid_column = GridPlacement {
                        start: span(1000),
                        end: GridLine::Auto,
                    };
                })
            };
            d.el(c, "div", s);
        }
        d
    });
    assert!(elapsed < std::time::Duration::from_secs(20), "{elapsed:?}");
}

#[test]
fn nested_column_lanes_are_bounded() {
    // Every level stretches its item to a lane sized by a sibling, so each level lays the
    // subtree out again; the shared budgets keep this from going exponential.
    let elapsed = on_small_stack(|| {
        let mut d = Doc::new();
        let (_, body) = d.html_body();
        let mut parent = body;
        for _ in 0..60 {
            parent = d.el(
                parent,
                "div",
                lanes(|s| {
                    columns(vec![fr(1.0)])(s);
                    s.min_height = LPA::Px(100.0);
                }),
            );
            d.el(parent, "div", item(10.0, 40.0));
        }
        d.text(parent, "x");
        d
    });
    assert!(elapsed < std::time::Duration::from_secs(20), "{elapsed:?}");
}

#[test]
fn the_container_position_offsets_its_items() {
    // The items are placed relative to the container's content box (its margin, border and
    // padding included), like grid items, so an offset container moves them.
    let mut d = Doc::new();
    let (_, body) = d.html_body();
    d.styles.set(
        body,
        ComputedStyle {
            display: Display::Block,
            margin: Edges::all(LPA::Px(8.0)),
            ..ComputedStyle::default()
        },
    );
    let c = d.el(
        body,
        "div",
        lanes(|s| {
            s.width = LPA::Px(200.0);
            s.height = LPA::Px(180.0);
            s.border_width = Edges::all(1.0);
            s.padding = Edges::all(LP::Px(3.0));
            s.column_gap = Gap::Size(LP::Px(4.0));
            s.row_gap = Gap::Size(LP::Px(4.0));
            s.grid_lanes_direction.fill_reverse = true;
            columns(vec![px(200.0)])(s);
        }),
    );
    let a = d.el(
        c,
        "div",
        it(|s| {
            s.width = LPA::Px(40.0);
            s.height = LPA::Px(26.0);
        }),
    );
    let b = d.el(
        c,
        "div",
        it(|s| {
            s.width = LPA::Px(40.0);
            s.height = LPA::Px(26.0);
        }),
    );
    let t = d.layout();
    // The body's margin (8) collapses with the container's (0), so the container starts at
    // 8 and its content at 8 + 1 border + 3 padding = 12: `fill-reverse` puts the first
    // item's bottom edge at the block end, 12 + 2 * 26 + 4 = 68, so it starts at 42.
    near(rect(&t, c), (8.0, 8.0, 208.0, 188.0));
    near(rect(&t, a), (12.0, 42.0, 40.0, 26.0));
    near(rect(&t, b), (12.0, 12.0, 40.0, 26.0));
}
