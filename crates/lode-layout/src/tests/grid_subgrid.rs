//! Subgrid layout tests (CSS Grid 2 §9): `grid-template-columns: subgrid` and
//! `grid-template-rows: subgrid`, with line names and the subgrid item's own edges.

use super::grid_tests::*;
use super::*;
use lode_css::{
    AutoRepeat, Display, GridLine, GridPlacement, GridTemplateAreas, NamedArea, TemplateExtra,
};
use std::sync::Arc;

fn subgrid() -> Option<Arc<TemplateExtra>> {
    Some(Arc::new(TemplateExtra {
        subgrid: true,
        ..TemplateExtra::default()
    }))
}

fn subgrid_columns() -> impl FnOnce(&mut ComputedStyle) {
    |s| {
        s.display = Display::Grid;
        s.grid_columns_extra = subgrid();
    }
}

fn subgrid_rows() -> impl FnOnce(&mut ComputedStyle) {
    |s| {
        s.display = Display::Grid;
        s.grid_rows_extra = subgrid();
    }
}

fn fill(h: f32) -> ComputedStyle {
    it(|s| s.height = LPA::Px(h))
}

// ----------------------------------------------------------------------------------- columns

#[test]
fn column_subgrid_uses_the_parent_tracks() {
    let mut d = Doc::new();
    let (_, body) = d.html_body();
    let c = d.el(
        body,
        "div",
        gd(|s| s.grid_template_columns = vec![px(50.0), px(100.0), px(30.0)]),
    );
    let s = d.el(
        c,
        "div",
        it(|s| {
            subgrid_columns()(s);
            s.grid_column = GridPlacement {
                start: line(1),
                end: span(3),
            };
        }),
    );
    let a = d.el(s, "div", fill(10.0));
    let b = d.el(s, "div", fill(10.0));
    let e = d.el(s, "div", fill(10.0));
    let t = d.layout();
    // The subgrid has exactly the parent's three columns, so each child fills one of them.
    near(rect(&t, a), (0.0, 0.0, 50.0, 10.0));
    near(rect(&t, b), (50.0, 0.0, 100.0, 10.0));
    near(rect(&t, e), (150.0, 0.0, 30.0, 10.0));
}

#[test]
fn column_subgrid_keeps_the_parent_gap() {
    let mut d = Doc::new();
    let (_, body) = d.html_body();
    let c = d.el(
        body,
        "div",
        gd(|s| {
            s.grid_template_columns = vec![px(50.0), px(20.0)];
            s.column_gap = lode_css::Gap::Size(LP::Px(10.0));
        }),
    );
    let s = d.el(
        c,
        "div",
        it(|s| {
            subgrid_columns()(s);
            // The subgrid's own gap is ignored on the subgridded axis.
            s.column_gap = lode_css::Gap::Size(LP::Px(100.0));
            s.grid_column = GridPlacement {
                start: line(1),
                end: span(2),
            };
        }),
    );
    let a = d.el(s, "div", fill(10.0));
    let b = d.el(s, "div", fill(10.0));
    let t = d.layout();
    near(rect(&t, a), (0.0, 0.0, 50.0, 10.0));
    near(rect(&t, b), (60.0, 0.0, 20.0, 10.0));
}

#[test]
fn column_subgrid_sees_the_parent_line_names() {
    // Parent lines: 1 [a] | 2 [b] | 3 [c] | 4 [d]; the subgrid starts at line 2 (b), so its
    // lines are 1 (b) and 2 (c) and `grid-column: b / c` is its first track.
    let mut d = Doc::new();
    let (_, body) = d.html_body();
    let c = d.el(
        body,
        "div",
        gd(|s| {
            s.grid_template_columns = vec![px(50.0), px(80.0), px(30.0)];
            s.grid_columns_extra = Some(Arc::new(TemplateExtra {
                names: vec![
                    (0, Arc::from("a"), false),
                    (1, Arc::from("b"), false),
                    (2, Arc::from("c"), false),
                    (3, Arc::from("d"), false),
                ],
                ..TemplateExtra::default()
            }));
        }),
    );
    let s = d.el(
        c,
        "div",
        it(|s| {
            subgrid_columns()(s);
            s.grid_column = GridPlacement {
                start: GridLine::Ident(Arc::from("b")),
                end: GridLine::Ident(Arc::from("c")),
            };
        }),
    );
    let a = d.el(s, "div", fill(10.0));
    let t = d.layout();
    near(rect(&t, a), (50.0, 0.0, 80.0, 10.0));
}

#[test]
fn subgrid_own_edges_are_taken_off_its_tracks() {
    // The subgrid spans two 100px columns and has 20px / 10px of left / right padding: its
    // tracks are 80px and 90px, starting at its content edge, so its inner line is the parent's.
    let mut d = Doc::new();
    let (_, body) = d.html_body();
    let c = d.el(
        body,
        "div",
        gd(|s| s.grid_template_columns = vec![px(100.0), px(100.0)]),
    );
    let s = d.el(
        c,
        "div",
        it(|s| {
            subgrid_columns()(s);
            s.padding.left = LP::Px(20.0);
            s.padding.right = LP::Px(10.0);
            s.grid_column = GridPlacement {
                start: line(1),
                end: span(2),
            };
        }),
    );
    let a = d.el(s, "div", fill(10.0));
    let b = d.el(s, "div", fill(10.0));
    let t = d.layout();
    near(rect(&t, a), (20.0, 0.0, 80.0, 10.0));
    near(rect(&t, b), (100.0, 0.0, 90.0, 10.0));
}

// -------------------------------------------------------------------------------------- rows

#[test]
fn row_subgrid_uses_the_parent_rows() {
    let mut d = Doc::new();
    let (_, body) = d.html_body();
    let c = d.el(
        body,
        "div",
        gd(|s| {
            s.grid_template_columns = vec![px(100.0)];
            s.grid_template_rows = vec![px(20.0), px(40.0)];
        }),
    );
    let s = d.el(
        c,
        "div",
        it(|s| {
            subgrid_rows()(s);
            s.grid_row = GridPlacement {
                start: line(1),
                end: span(2),
            };
        }),
    );
    let a = d.el(
        s,
        "div",
        it(|s| {
            s.grid_row = GridPlacement {
                start: line(1),
                end: line(2),
            };
        }),
    );
    let b = d.el(
        s,
        "div",
        it(|s| {
            s.grid_row = GridPlacement {
                start: line(2),
                end: line(3),
            };
        }),
    );
    let t = d.layout();
    near(rect(&t, a), (0.0, 0.0, 100.0, 20.0));
    near(rect(&t, b), (0.0, 20.0, 100.0, 40.0));
}

#[test]
fn row_subgrid_takes_its_edges_off_the_first_and_last_row() {
    let mut d = Doc::new();
    let (_, body) = d.html_body();
    let c = d.el(
        body,
        "div",
        gd(|s| {
            s.grid_template_columns = vec![px(100.0)];
            s.grid_template_rows = vec![px(20.0), px(40.0)];
        }),
    );
    let s = d.el(
        c,
        "div",
        it(|s| {
            subgrid_rows()(s);
            s.padding.top = LP::Px(5.0);
            s.padding.bottom = LP::Px(5.0);
            s.grid_row = GridPlacement {
                start: line(1),
                end: span(2),
            };
        }),
    );
    let a = d.el(
        s,
        "div",
        it(|s| {
            s.grid_row = GridPlacement {
                start: line(1),
                end: line(2),
            };
        }),
    );
    let b = d.el(
        s,
        "div",
        it(|s| {
            s.grid_row = GridPlacement {
                start: line(2),
                end: line(3),
            };
        }),
    );
    let t = d.layout();
    near(rect(&t, a), (0.0, 5.0, 100.0, 15.0));
    near(rect(&t, b), (0.0, 20.0, 100.0, 35.0));
}

// ----------------------------------------------------------------------------------- nesting

#[test]
fn nested_subgrids_share_the_outer_tracks() {
    let mut d = Doc::new();
    let (_, body) = d.html_body();
    let c = d.el(
        body,
        "div",
        gd(|s| s.grid_template_columns = vec![px(40.0), px(60.0)]),
    );
    let outer = d.el(
        c,
        "div",
        it(|s| {
            subgrid_columns()(s);
            s.grid_column = GridPlacement {
                start: line(1),
                end: span(2),
            };
        }),
    );
    let inner = d.el(
        outer,
        "div",
        it(|s| {
            subgrid_columns()(s);
            s.grid_column = GridPlacement {
                start: line(1),
                end: span(2),
            };
        }),
    );
    let a = d.el(inner, "div", fill(10.0));
    let b = d.el(inner, "div", fill(10.0));
    let t = d.layout();
    near(rect(&t, a), (0.0, 0.0, 40.0, 10.0));
    near(rect(&t, b), (40.0, 0.0, 60.0, 10.0));
}

fn ident(n: &str) -> GridLine {
    GridLine::Ident(Arc::from(n))
}

#[test]
fn a_name_repeat_names_the_lines_between_the_named_ends() {
    // A subgrid spanning three 10 / 20 / 30 px columns names its first line `first`, its last
    // `last`, and the lines between them `mid` with a name repeat.
    let mut d = Doc::new();
    let (_, body) = d.html_body();
    let c = d.el(
        body,
        "div",
        gd(|s| s.grid_template_columns = vec![px(10.0), px(20.0), px(30.0)]),
    );
    let s = d.el(
        c,
        "div",
        it(|s| {
            subgrid_columns()(s);
            s.grid_columns_extra = Some(Arc::new(TemplateExtra {
                subgrid: true,
                names: vec![(0, Arc::from("first"), false), (0, Arc::from("last"), true)],
                auto_names: vec![vec![Arc::from("mid")]],
                ..TemplateExtra::default()
            }));
            s.grid_column = GridPlacement {
                start: line(1),
                end: span(3),
            };
        }),
    );
    let a = d.el(
        s,
        "div",
        it(|s| {
            s.grid_column = GridPlacement {
                start: ident("first"),
                end: ident("mid"),
            };
        }),
    );
    let b = d.el(
        s,
        "div",
        it(|s| {
            s.grid_column = GridPlacement {
                start: ident("mid"),
                end: ident("last"),
            };
        }),
    );
    let t = d.layout();
    near(rect(&t, a), (0.0, 0.0, 10.0, 0.0));
    near(rect(&t, b), (10.0, 0.0, 50.0, 0.0));
}

#[test]
fn an_rtl_subgrid_maps_its_lines_to_the_parents() {
    let mut d = Doc::new();
    let (_, body) = d.html_body();
    let c = d.el(
        body,
        "div",
        gd(|s| {
            s.grid_template_columns = vec![px(50.0), px(100.0)];
            s.direction = lode_css::Direction::Rtl;
        }),
    );
    let s = d.el(
        c,
        "div",
        it(|s| {
            subgrid_columns()(s);
            s.direction = lode_css::Direction::Rtl;
            s.grid_column = GridPlacement {
                start: line(1),
                end: span(2),
            };
        }),
    );
    let a = d.el(s, "div", fill(10.0));
    let b = d.el(s, "div", fill(10.0));
    let t = d.layout();
    // Column line 1 is the rightmost line, so the subgrid's first item is on the right.
    near(rect(&t, a), (750.0, 0.0, 50.0, 10.0));
    near(rect(&t, b), (650.0, 0.0, 100.0, 10.0));
}

#[test]
fn very_deeply_nested_subgrids_terminate() {
    // Every level is a column subgrid of its parent, and the re-layouts of row subgrids would
    // make this exponential without the budgets (see MAX_FLEX_RELAYOUTS).
    let mut d = Doc::new();
    let (_, body) = d.html_body();
    let c = d.el(
        body,
        "div",
        gd(|s| s.grid_template_columns = vec![px(100.0)]),
    );
    let mut parent = c;
    for _ in 0..30 {
        parent = d.el(
            parent,
            "div",
            it(|s| {
                subgrid_columns()(s);
                s.grid_column = GridPlacement {
                    start: line(1),
                    end: span(1),
                };
            }),
        );
    }
    let a = d.el(parent, "div", fill(10.0));
    let t = d.layout();
    near(rect(&t, a), (0.0, 0.0, 100.0, 10.0));
}

/// The rectangle of a subgrid styled by `f` over three columns (100, 50, 200) and two rows (40, 30).
fn subgrid_rect(f: impl FnOnce(&mut ComputedStyle)) -> (f32, f32, f32, f32) {
    let (d, _, n) = grid_of(
        gd(|s| {
            s.grid_template_columns = vec![px(100.0), px(50.0), px(200.0)];
            s.grid_template_rows = vec![px(40.0), px(30.0)];
        }),
        vec![it(|s| {
            subgrid_columns()(s);
            s.grid_column = GridPlacement {
                start: line(1),
                end: span(3),
            };
            s.grid_row = GridPlacement {
                start: line(1),
                end: span(2),
            };
            f(s);
        })],
    );
    rect(&d.layout(), n[0])
}

#[test]
fn a_subgrid_fills_its_area() {
    // CSS Grid 2 §9: alignment, sizes and `auto` margins of its own do nothing in an axis whose
    // tracks are the parent's. The numbers are those of Chromium.
    use lode_css::AlignItems;
    let all = (0.0, 0.0, 350.0, 70.0);
    near(
        subgrid_rect(|s| s.justify_self = Some(AlignItems::Start)),
        all,
    );
    near(
        subgrid_rect(|s| s.justify_self = Some(AlignItems::End)),
        all,
    );
    near(subgrid_rect(|s| s.width = LPA::Px(50.0)), all);
    near(subgrid_rect(|s| s.min_width = LPA::Px(380.0)), all);
    near(
        subgrid_rect(|s| {
            s.margin.left = LPA::Auto;
            s.margin.right = LPA::Auto;
        }),
        all,
    );
    near(
        subgrid_rect(|s| {
            s.justify_self = Some(AlignItems::Start);
            s.margin.left = LPA::Px(10.0);
        }),
        (10.0, 0.0, 340.0, 70.0),
    );
    // The rows are its own here, and so is the height.
    near(
        subgrid_rect(|s| s.height = LPA::Px(10.0)),
        (0.0, 0.0, 350.0, 10.0),
    );
    near(
        subgrid_rect(|s| {
            s.grid_rows_extra = subgrid();
            s.height = LPA::Px(10.0);
            s.align_self = Some(AlignItems::Center);
        }),
        all,
    );
}

// ------------------------------------------------------------------------------ track sizing

#[test]
fn a_column_subgrid_contributes_per_track_to_auto_parent_tracks() {
    // The parent's columns are `auto`, so they are sized by what a subgrid's items need in
    // each track (§11.5 through the subgrid), not by the subgrid's whole intrinsic width.
    let mut d = Doc::new();
    let (_, body) = d.html_body();
    let c = d.el(
        body,
        "div",
        gd(|s| {
            // `start` keeps the `auto` tracks at their content sizes (no stretching).
            s.justify_content = lode_css::JustifyContent::Start;
            s.grid_template_columns = vec![auto(), auto()];
        }),
    );
    let s = d.el(
        c,
        "div",
        it(|s| {
            subgrid_columns()(s);
            s.grid_column = GridPlacement {
                start: line(1),
                end: span(2),
            };
        }),
    );
    let a = d.el(s, "div", item(100.0, 10.0));
    let b = d.el(s, "div", item(20.0, 10.0));
    let t = d.layout();
    near(rect(&t, a), (0.0, 0.0, 100.0, 10.0));
    near(rect(&t, b), (100.0, 0.0, 20.0, 10.0));
}

#[test]
fn a_column_subgrid_contributes_its_own_edges_to_the_edge_tracks() {
    // The subgrid has 20px of left and 10px of right padding: the parent's edge tracks grow
    // by them, and the subgrid's own tracks take them off again (CSS Grid 2 §9), so its
    // content starts at its padding edge.
    let mut d = Doc::new();
    let (_, body) = d.html_body();
    let c = d.el(
        body,
        "div",
        gd(|s| {
            // `start` keeps the `auto` tracks at their content sizes (no stretching).
            s.justify_content = lode_css::JustifyContent::Start;
            s.grid_template_columns = vec![auto(), auto()];
        }),
    );
    let s = d.el(
        c,
        "div",
        it(|s| {
            subgrid_columns()(s);
            s.padding.left = LP::Px(20.0);
            s.padding.right = LP::Px(10.0);
            s.grid_column = GridPlacement {
                start: line(1),
                end: span(2),
            };
        }),
    );
    let a = d.el(s, "div", item(100.0, 10.0));
    let b = d.el(s, "div", item(30.0, 10.0));
    let t = d.layout();
    near(rect(&t, a), (20.0, 0.0, 100.0, 10.0));
    near(rect(&t, b), (120.0, 0.0, 30.0, 10.0));
}

#[test]
fn a_subgrids_edges_size_an_empty_edge_track() {
    // Nothing of the subgrid starts in its first track, but its 25px of left padding still
    // needs room there.
    let mut d = Doc::new();
    let (_, body) = d.html_body();
    let c = d.el(
        body,
        "div",
        gd(|s| {
            // `start` keeps the `auto` tracks at their content sizes (no stretching).
            s.justify_content = lode_css::JustifyContent::Start;
            s.grid_template_columns = vec![auto(), auto()];
        }),
    );
    let s = d.el(
        c,
        "div",
        it(|s| {
            subgrid_columns()(s);
            s.padding.left = LP::Px(25.0);
            s.grid_column = GridPlacement {
                start: line(1),
                end: span(2),
            };
        }),
    );
    let b = d.el(
        s,
        "div",
        it(|s| {
            s.width = LPA::Px(40.0);
            s.height = LPA::Px(10.0);
            s.grid_column = GridPlacement {
                start: line(2),
                end: span(1),
            };
        }),
    );
    let t = d.layout();
    near(rect(&t, b), (25.0, 0.0, 40.0, 10.0));
}

#[test]
fn nested_column_subgrids_contribute_per_track() {
    // The outer and the inner subgrid span both of the parent's `auto` columns: the parent's
    // tracks are sized by the innermost items, one track each.
    let mut d = Doc::new();
    let (_, body) = d.html_body();
    let c = d.el(
        body,
        "div",
        gd(|s| {
            // `start` keeps the `auto` tracks at their content sizes (no stretching).
            s.justify_content = lode_css::JustifyContent::Start;
            s.grid_template_columns = vec![auto(), auto()];
        }),
    );
    let outer = d.el(
        c,
        "div",
        it(|s| {
            subgrid_columns()(s);
            s.grid_column = GridPlacement {
                start: line(1),
                end: span(2),
            };
        }),
    );
    let inner = d.el(
        outer,
        "div",
        it(|s| {
            subgrid_columns()(s);
            s.grid_column = GridPlacement {
                start: line(1),
                end: span(2),
            };
        }),
    );
    let a = d.el(inner, "div", item(60.0, 10.0));
    let b = d.el(inner, "div", item(40.0, 10.0));
    let t = d.layout();
    near(rect(&t, a), (0.0, 0.0, 60.0, 10.0));
    near(rect(&t, b), (60.0, 0.0, 40.0, 10.0));
}

#[test]
fn auto_tracks_take_the_larger_of_a_subgrid_item_and_a_plain_item() {
    // The first column holds a plain 80px item and the subgrid's first item (120px): the
    // column is as wide as the larger one.
    let mut d = Doc::new();
    let (_, body) = d.html_body();
    let c = d.el(
        body,
        "div",
        gd(|s| {
            // `start` keeps the `auto` tracks at their content sizes (no stretching).
            s.justify_content = lode_css::JustifyContent::Start;
            s.grid_template_columns = vec![auto(), auto()];
        }),
    );
    let p = d.el(
        c,
        "div",
        it(|s| {
            s.width = LPA::Px(80.0);
            s.height = LPA::Px(10.0);
            s.grid_column = GridPlacement {
                start: line(1),
                end: span(1),
            };
        }),
    );
    let s = d.el(
        c,
        "div",
        it(|s| {
            subgrid_columns()(s);
            s.grid_column = GridPlacement {
                start: line(2),
                end: span(1),
            };
        }),
    );
    // The subgrid spans the second column, and its own grid only has that one track; its
    // items therefore fill it.
    let a = d.el(s, "div", item(120.0, 10.0));
    let t = d.layout();
    near(rect(&t, p), (0.0, 0.0, 80.0, 10.0));
    near(rect(&t, a), (80.0, 0.0, 120.0, 10.0));
}

#[test]
fn a_column_subgrid_keeps_a_definite_parent_track() {
    // Definite tracks are not sized by their items, so the subgrid's items just fill them.
    let mut d = Doc::new();
    let (_, body) = d.html_body();
    let c = d.el(
        body,
        "div",
        gd(|s| s.grid_template_columns = vec![px(50.0), px(30.0)]),
    );
    let s = d.el(
        c,
        "div",
        it(|s| {
            subgrid_columns()(s);
            s.grid_column = GridPlacement {
                start: line(1),
                end: span(2),
            };
        }),
    );
    let a = d.el(s, "div", fill(10.0));
    let b = d.el(s, "div", fill(10.0));
    let t = d.layout();
    near(rect(&t, a), (0.0, 0.0, 50.0, 10.0));
    near(rect(&t, b), (50.0, 0.0, 30.0, 10.0));
}

#[test]
fn a_column_subgrid_with_more_items_than_the_budget_stays_bounded() {
    // 600 items of one subgrid: past MAX_SUBGRID_ITEMS they stop contributing to the
    // parent's tracks, and everything is still laid out.
    let mut d = Doc::new();
    let (_, body) = d.html_body();
    let c = d.el(
        body,
        "div",
        gd(|s| {
            s.justify_content = lode_css::JustifyContent::Start;
            s.grid_template_columns = vec![auto()];
        }),
    );
    let s = d.el(
        c,
        "div",
        it(|s| {
            subgrid_columns()(s);
            s.grid_column = GridPlacement {
                start: line(1),
                end: span(1),
            };
        }),
    );
    let items: Vec<NodeId> = (0..600).map(|_| d.el(s, "div", item(10.0, 5.0))).collect();
    let t = d.layout();
    near(rect(&t, items[0]), (0.0, 0.0, 10.0, 5.0));
    near(rect(&t, items[599]), (0.0, 2995.0, 10.0, 5.0));
}

#[test]
fn a_row_subgrid_contributes_per_track_to_auto_parent_rows() {
    // The parent's rows are `auto`, so they are sized by what a subgrid's items need in each
    // track (§11.5 through the subgrid), not by the subgrid's whole intrinsic height (110px
    // over both rows, i.e. 55px each).
    let mut d = Doc::new();
    let (_, body) = d.html_body();
    let c = d.el(
        body,
        "div",
        gd(|s| {
            // `start` keeps the `auto` rows at their content sizes (no stretching).
            s.align_content = lode_css::AlignContent::Start;
            s.grid_template_columns = vec![px(100.0)];
            s.grid_template_rows = vec![auto(), auto()];
        }),
    );
    let s = d.el(
        c,
        "div",
        it(|s| {
            subgrid_rows()(s);
            s.grid_row = GridPlacement {
                start: line(1),
                end: span(2),
            };
        }),
    );
    let a = d.el(s, "div", item(100.0, 40.0));
    let b = d.el(s, "div", item(100.0, 70.0));
    let t = d.layout();
    near(rect(&t, a), (0.0, 0.0, 100.0, 40.0));
    near(rect(&t, b), (0.0, 40.0, 100.0, 70.0));
}

#[test]
fn a_row_subgrid_contributes_its_own_edges_to_the_edge_rows() {
    // The subgrid has 5px of top and bottom padding: the parent's first and last rows grow by
    // them, and the subgrid's own rows take them off again (CSS Grid 2 §9).
    let mut d = Doc::new();
    let (_, body) = d.html_body();
    let c = d.el(
        body,
        "div",
        gd(|s| {
            s.align_content = lode_css::AlignContent::Start;
            s.grid_template_columns = vec![px(100.0)];
            s.grid_template_rows = vec![auto(), auto()];
        }),
    );
    let s = d.el(
        c,
        "div",
        it(|s| {
            subgrid_rows()(s);
            s.padding.top = LP::Px(5.0);
            s.padding.bottom = LP::Px(5.0);
            s.grid_row = GridPlacement {
                start: line(1),
                end: span(2),
            };
        }),
    );
    let a = d.el(s, "div", item(100.0, 40.0));
    let b = d.el(s, "div", item(100.0, 70.0));
    let t = d.layout();
    near(rect(&t, a), (0.0, 5.0, 100.0, 40.0));
    near(rect(&t, b), (0.0, 45.0, 100.0, 70.0));
}

#[test]
fn a_row_subgrids_edge_sizes_an_empty_edge_row() {
    // Nothing of the subgrid starts in its first row, but its 25px of top padding still needs
    // room there.
    let mut d = Doc::new();
    let (_, body) = d.html_body();
    let c = d.el(
        body,
        "div",
        gd(|s| {
            s.align_content = lode_css::AlignContent::Start;
            s.grid_template_columns = vec![px(100.0)];
            s.grid_template_rows = vec![auto(), auto()];
        }),
    );
    let s = d.el(
        c,
        "div",
        it(|s| {
            subgrid_rows()(s);
            s.padding.top = LP::Px(25.0);
            s.grid_row = GridPlacement {
                start: line(1),
                end: span(2),
            };
        }),
    );
    let b = d.el(
        s,
        "div",
        it(|s| {
            s.width = LPA::Px(100.0);
            s.height = LPA::Px(10.0);
            s.grid_row = GridPlacement {
                start: line(2),
                end: span(1),
            };
        }),
    );
    let t = d.layout();
    near(rect(&t, b), (0.0, 25.0, 100.0, 10.0));
}

#[test]
fn a_row_subgrid_item_spanning_rows_contributes_to_each() {
    // The subgrid's item spans both of the parent's `auto` rows: its second item needs 70px in
    // the second row, and the spanning item's remaining 20px go to the row without an item.
    let mut d = Doc::new();
    let (_, body) = d.html_body();
    let c = d.el(
        body,
        "div",
        gd(|s| {
            s.align_content = lode_css::AlignContent::Start;
            s.grid_template_columns = vec![px(100.0)];
            s.grid_template_rows = vec![auto(), auto()];
        }),
    );
    let s = d.el(
        c,
        "div",
        it(|s| {
            subgrid_rows()(s);
            s.grid_row = GridPlacement {
                start: line(1),
                end: span(2),
            };
        }),
    );
    let a = d.el(
        s,
        "div",
        it(|s| {
            s.width = LPA::Px(100.0);
            s.height = LPA::Px(90.0);
            s.grid_column = GridPlacement {
                start: line(1),
                end: span(1),
            };
            s.grid_row = GridPlacement {
                start: line(1),
                end: span(2),
            };
        }),
    );
    let b = d.el(
        s,
        "div",
        it(|s| {
            s.width = LPA::Px(100.0);
            s.height = LPA::Px(70.0);
            s.grid_column = GridPlacement {
                start: line(1),
                end: span(1),
            };
            s.grid_row = GridPlacement {
                start: line(2),
                end: span(1),
            };
        }),
    );
    let t = d.layout();
    // The 70px item sizes its own row first (§11.5), up to its growth limit; the first row has
    // none, so it gets the spanning item's remaining 20px (as in Chromium).
    near(rect(&t, a), (0.0, 0.0, 100.0, 90.0));
    near(rect(&t, b), (0.0, 20.0, 100.0, 70.0));
}

#[test]
fn a_row_subgrid_sizes_its_items_at_their_used_widths() {
    // The subgrid's rows are sized from its items' heights at their used widths. The item is a
    // grid of `repeat(auto-fill, 50px)` columns: at the subgrid's 150px it has three tracks,
    // so six 10px items take two rows (20px tall); at an intrinsic width (one repetition) they
    // would take six.
    let mut d = Doc::new();
    let (_, body) = d.html_body();
    let c = d.el(
        body,
        "div",
        gd(|s| {
            s.align_content = lode_css::AlignContent::Start;
            s.grid_template_columns = vec![px(150.0)];
            s.grid_template_rows = vec![auto()];
        }),
    );
    let s = d.el(
        c,
        "div",
        it(|s| {
            subgrid_rows()(s);
            s.grid_row = GridPlacement {
                start: line(1),
                end: span(1),
            };
        }),
    );
    let a = d.el(
        s,
        "div",
        gd(|s| {
            s.grid_template_columns = vec![px(50.0)];
            s.grid_columns_extra = Some(Arc::new(TemplateExtra {
                repeat: Some(AutoRepeat {
                    fit: false,
                    at: 0,
                    tracks: vec![px(50.0)],
                    names: Vec::new(),
                }),
                ..TemplateExtra::default()
            }));
        }),
    );
    for _ in 0..6 {
        d.el(a, "div", item(10.0, 10.0));
    }
    let t = d.layout();
    near(rect(&t, a), (0.0, 0.0, 150.0, 20.0));
}

#[test]
fn nested_row_subgrids_contribute_per_track() {
    // The outer and the inner subgrid span both of the parent's `auto` rows: the parent's rows
    // are sized by the innermost items, one row each.
    let mut d = Doc::new();
    let (_, body) = d.html_body();
    let c = d.el(
        body,
        "div",
        gd(|s| {
            s.align_content = lode_css::AlignContent::Start;
            s.grid_template_columns = vec![px(100.0)];
            s.grid_template_rows = vec![auto(), auto()];
        }),
    );
    let outer = d.el(
        c,
        "div",
        it(|s| {
            subgrid_rows()(s);
            s.grid_row = GridPlacement {
                start: line(1),
                end: span(2),
            };
        }),
    );
    let inner = d.el(
        outer,
        "div",
        it(|s| {
            subgrid_rows()(s);
            s.grid_row = GridPlacement {
                start: line(1),
                end: span(2),
            };
        }),
    );
    let a = d.el(inner, "div", item(100.0, 40.0));
    let b = d.el(inner, "div", item(100.0, 70.0));
    let t = d.layout();
    near(rect(&t, a), (0.0, 0.0, 100.0, 40.0));
    near(rect(&t, b), (0.0, 40.0, 100.0, 70.0));
}

#[test]
fn auto_rows_take_the_larger_of_a_row_subgrid_item_and_a_plain_item() {
    // The first row holds a plain 30px item (in the second column) and the subgrid's first
    // item (40px): the row is as tall as the larger one, and the second row is the subgrid's
    // second item (70px).
    let mut d = Doc::new();
    let (_, body) = d.html_body();
    let c = d.el(
        body,
        "div",
        gd(|s| {
            s.align_content = lode_css::AlignContent::Start;
            s.grid_template_columns = vec![px(100.0), px(100.0)];
            s.grid_template_rows = vec![auto(), auto()];
        }),
    );
    let p = d.el(
        c,
        "div",
        it(|s| {
            s.height = LPA::Px(30.0);
            s.grid_column = GridPlacement {
                start: line(2),
                end: span(1),
            };
            s.grid_row = GridPlacement {
                start: line(1),
                end: span(1),
            };
        }),
    );
    let s = d.el(
        c,
        "div",
        it(|s| {
            subgrid_rows()(s);
            s.grid_row = GridPlacement {
                start: line(1),
                end: span(2),
            };
        }),
    );
    let a = d.el(
        s,
        "div",
        it(|s| {
            s.width = LPA::Px(100.0);
            s.height = LPA::Px(40.0);
            s.grid_column = GridPlacement {
                start: line(1),
                end: span(1),
            };
        }),
    );
    let b = d.el(s, "div", item(100.0, 70.0));
    let t = d.layout();
    near(rect(&t, p), (100.0, 0.0, 100.0, 30.0));
    near(rect(&t, a), (0.0, 0.0, 100.0, 40.0));
    near(rect(&t, b), (0.0, 40.0, 100.0, 70.0));
}

#[test]
fn a_row_subgrid_keeps_a_definite_parent_row() {
    // Definite rows are not sized by their items, so the subgrid's items just fill them.
    let mut d = Doc::new();
    let (_, body) = d.html_body();
    let c = d.el(
        body,
        "div",
        gd(|s| {
            s.grid_template_columns = vec![px(100.0)];
            s.grid_template_rows = vec![px(20.0), px(40.0)];
        }),
    );
    let s = d.el(
        c,
        "div",
        it(|s| {
            subgrid_rows()(s);
            s.grid_row = GridPlacement {
                start: line(1),
                end: span(2),
            };
        }),
    );
    let a = d.el(s, "div", it(|s| s.width = LPA::Px(100.0)));
    let b = d.el(s, "div", it(|s| s.width = LPA::Px(100.0)));
    let t = d.layout();
    near(rect(&t, a), (0.0, 0.0, 100.0, 20.0));
    near(rect(&t, b), (0.0, 20.0, 100.0, 40.0));
}

#[test]
fn a_row_subgrid_with_more_items_than_the_budget_stays_bounded() {
    // 600 items of one subgrid: past MAX_SUBGRID_ITEMS they stop contributing to the
    // parent's rows, and everything is still laid out.
    let mut d = Doc::new();
    let (_, body) = d.html_body();
    let c = d.el(
        body,
        "div",
        gd(|s| {
            s.align_content = lode_css::AlignContent::Start;
            s.grid_template_columns = vec![px(100.0)];
            s.grid_template_rows = vec![auto()];
        }),
    );
    let s = d.el(
        c,
        "div",
        it(|s| {
            subgrid_rows()(s);
            s.grid_row = GridPlacement {
                start: line(1),
                end: span(1),
            };
        }),
    );
    // The subgrid's rows are the parent's: every item goes into its one row.
    let items: Vec<NodeId> = (0..600).map(|_| d.el(s, "div", item(100.0, 5.0))).collect();
    let t = d.layout();
    near(rect(&t, items[0]), (0.0, 0.0, 100.0, 5.0));
    near(rect(&t, items[599]), (0.0, 0.0, 100.0, 5.0));
}

#[test]
fn a_subgrid_template_areas_name_its_lines() {
    // The subgrid's own `grid-template-areas` names its lines (no tracks): `a` covers its
    // first two columns and `b` the third one.
    let mut d = Doc::new();
    let (_, body) = d.html_body();
    let c = d.el(
        body,
        "div",
        gd(|s| {
            s.grid_template_columns = vec![px(50.0), px(60.0), px(30.0)];
            s.grid_template_rows = vec![px(20.0)];
        }),
    );
    let s = d.el(
        c,
        "div",
        it(|s| {
            subgrid_columns()(s);
            s.grid_column = GridPlacement {
                start: line(1),
                end: span(3),
            };
            s.grid_template_areas = Some(Arc::new(GridTemplateAreas {
                rows: 1,
                cols: 3,
                areas: vec![
                    NamedArea {
                        name: Arc::from("a"),
                        row_start: 0,
                        row_end: 1,
                        col_start: 0,
                        col_end: 2,
                    },
                    NamedArea {
                        name: Arc::from("b"),
                        row_start: 0,
                        row_end: 1,
                        col_start: 2,
                        col_end: 3,
                    },
                ],
            }));
        }),
    );
    let a = d.el(
        s,
        "div",
        it(|s| {
            s.grid_column = GridPlacement {
                start: ident("a"),
                end: ident("a"),
            };
        }),
    );
    let b = d.el(
        s,
        "div",
        it(|s| {
            s.grid_column = GridPlacement {
                start: ident("b"),
                end: ident("b"),
            };
        }),
    );
    let t = d.layout();
    near(rect(&t, a), (0.0, 0.0, 110.0, 20.0));
    near(rect(&t, b), (110.0, 0.0, 30.0, 20.0));
}

#[test]
fn a_subgrid_template_areas_add_no_tracks() {
    // The areas of a subgrid name no line past its own tracks: its two tracks are the
    // parent's first two columns, so `c` (a third area column) is ignored and the plain
    // auto-placed item is in the first track.
    let mut d = Doc::new();
    let (_, body) = d.html_body();
    let c = d.el(
        body,
        "div",
        gd(|s| s.grid_template_columns = vec![px(50.0), px(60.0), px(30.0)]),
    );
    let s = d.el(
        c,
        "div",
        it(|s| {
            subgrid_columns()(s);
            s.grid_column = GridPlacement {
                start: line(1),
                end: span(2),
            };
            s.grid_template_areas = Some(Arc::new(GridTemplateAreas {
                rows: 1,
                cols: 3,
                areas: vec![NamedArea {
                    name: Arc::from("c"),
                    row_start: 0,
                    row_end: 1,
                    col_start: 2,
                    col_end: 3,
                }],
            }));
        }),
    );
    let a = d.el(
        s,
        "div",
        it(|s| {
            s.grid_column = GridPlacement {
                start: ident("c"),
                end: ident("c"),
            };
        }),
    );
    let t = d.layout();
    // The name resolves to the first implicit line after the subgrid's two tracks, which
    // has no room (the parent's third column is not part of the subgrid).
    near(rect(&t, a), (110.0, 0.0, 0.0, 0.0));
}
