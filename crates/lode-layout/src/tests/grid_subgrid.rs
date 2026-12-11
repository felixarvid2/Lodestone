//! Subgrid layout tests (CSS Grid 2 §9): `grid-template-columns: subgrid` and
//! `grid-template-rows: subgrid`, with line names and the subgrid item's own edges.

use super::grid_tests::*;
use super::*;
use lode_css::{Display, GridLine, GridPlacement, TemplateExtra};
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

#[test]
fn a_subgrid_without_a_parent_is_a_plain_auto_grid() {
    // The declaration alone (no parent grid supplying tracks) must not crash or loop: the
    // grid sizes as its items do, as the intrinsic path does.
    let (d, _, n) = grid_of(
        gd(|s| s.grid_template_columns = vec![px(10.0)]),
        vec![it(|s| {
            subgrid_columns()(s);
            s.width = LPA::Px(30.0);
            s.height = LPA::Px(5.0);
        })],
    );
    let t = d.layout();
    near(rect(&t, n[0]), (0.0, 0.0, 30.0, 5.0));
}
