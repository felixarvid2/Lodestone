//! `calc-size()` in grid track breadths (CSS Box Sizing 4 §7): keyword and bounded-length
//! bases, `minmax()` breadth separation, auto columns and repeats, on CSS-driven layouts.
//!
//! The fake text system makes every character 8px wide at 16px, so `"ab cd"` is 16px
//! min-content and 40px max-content.

use lode_css::{Origin, compute_styles, parse_stylesheet, user_agent_stylesheet};
use lode_dom::{Attribute, Document};

use super::{FakeText, VIEWPORT, get, layout_with};
use crate::Rect;

/// A grid container `width` px wide with CSS `track`, one item holding `text` and CSS `item`;
/// returns the item's border box.
fn grid_item(track: &str, item: &str, text: &str, width: f32) -> Rect {
    let mut d = Document::new();
    let root = d.root();
    let html = d.create_element("html", vec![]);
    d.append_child(root, html).unwrap();
    let body = d.create_element("body", vec![]);
    d.append_child(html, body).unwrap();
    let g = d.create_element("div", vec![Attribute::new("id", "g")]);
    d.append_child(body, g).unwrap();
    let i = d.create_element("div", vec![Attribute::new("id", "i")]);
    d.append_child(g, i).unwrap();
    if !text.is_empty() {
        let t = d.create_text(text);
        d.append_child(i, t).unwrap();
    }
    let css = format!(
        "html,body,div{{display:block;margin:0}} \
         #g{{display:grid;width:{width}px;{track}}} #i{{{item}}}"
    );
    let sheet = parse_stylesheet(&css, Origin::Author);
    let styles = compute_styles(&d, &[user_agent_stylesheet(), &sheet]);
    let tree = layout_with(&d, &styles, &FakeText, VIEWPORT, None);
    let b = get(&tree, i).dimensions.border_box();
    Rect {
        x: b.x,
        y: b.y,
        width: b.width,
        height: b.height,
    }
}

fn width_of(track: &str, width: f32) -> f32 {
    grid_item(track, "height:10px", "ab cd", width).width
}

fn near(a: f32, b: f32) -> bool {
    (a - b).abs() < 0.01
}

#[test]
fn definite_calc_size_bases_apply_once() {
    // A bounded length basis stays a calc-size() to layout and is calculated once: 100 + 5,
    // not 100 + 5 + 5.
    let w = width_of(
        "grid-template-columns:calc-size(100px, max(size, 10px) + 5px)",
        200.0,
    );
    assert!(near(w, 105.0), "{w}");
    // A bounded percentage basis resolves against the grid container width: min(20, 20) + 5.
    let w = width_of(
        "grid-template-columns:calc-size(min(10%, 20px), size + 5px)",
        200.0,
    );
    assert!(near(w, 25.0), "{w}");
}

#[test]
fn keyword_bases_resolve_in_grid_tracks() {
    // min-content basis (16px) + 10px.
    assert!(near(
        width_of(
            "grid-template-columns:calc-size(min-content, size + 10px)",
            200.0
        ),
        26.0
    ));
    // max-content basis (40px) doubled.
    let w = width_of(
        "grid-template-columns:calc-size(max-content, size * 2)",
        200.0,
    );
    assert!(near(w, 80.0), "{w}");
    // Percentages in the calculation resolve against the grid container width.
    let w = width_of(
        "grid-template-columns:calc-size(min-content, size + 10%)",
        200.0,
    );
    assert!(near(w, 36.0), "{w}");
    // `auto` and `stretch` take the grid container's content box (200 / 2).
    let w = width_of("grid-template-columns:calc-size(auto, size / 2)", 200.0);
    assert!(near(w, 100.0), "{w}");
    let w = width_of("grid-template-columns:calc-size(stretch, size / 2)", 200.0);
    assert!(near(w, 100.0), "{w}");
    // Nested bases compose innermost first: (16 + 10) * 2.
    let w = width_of(
        "grid-template-columns:calc-size(calc-size(min-content, size + 10px), size * 2)",
        200.0,
    );
    assert!(near(w, 52.0), "{w}");
}

#[test]
fn fit_content_basis_is_capped_by_the_available_space() {
    // `fit-content(100%)`: max-content 40 clamped to 50 stays 40, clamped to 30 becomes 30.
    let w = width_of("grid-template-columns:calc-size(fit-content, size)", 50.0);
    assert!(near(w, 40.0), "{w}");
    let w = width_of("grid-template-columns:calc-size(fit-content, size)", 30.0);
    assert!(near(w, 30.0), "{w}");
}

#[test]
fn minmax_applies_each_breadths_calculation_to_its_own_part() {
    // Minimum breadth computes 16 + 10 = 26 and the fixed maximum is 60; the maximum must
    // stay 60 (not 70). Maximize grows the track to 60.
    let w = width_of(
        "grid-template-columns:minmax(calc-size(min-content, size + 10px), 60px)",
        200.0,
    );
    assert!(near(w, 60.0), "{w}");
    // Maximum breadth computes 40 + 10 = 50; the fixed minimum is 20.
    let w = width_of(
        "grid-template-columns:minmax(20px, calc-size(max-content, size + 10px))",
        200.0,
    );
    assert!(near(w, 50.0), "{w}");
}

#[test]
fn calc_size_works_in_auto_repeats_and_auto_columns() {
    // min(50% of 200, 30) + 5 = 35 per track; floor(200 / 35) = 5 repetitions.
    let w = width_of(
        "grid-template-columns:repeat(auto-fill, calc-size(min(50%, 30px), size + 5px))",
        200.0,
    );
    assert!(near(w, 35.0), "{w}");
    // An implicit column uses grid-auto-columns: max-content 40 + 10 = 50.
    let r = grid_item(
        "grid-template-columns:none;grid-auto-columns:calc-size(max-content, size + 10px)",
        "grid-column:2;height:10px",
        "ab cd",
        200.0,
    );
    assert!(near(r.width, 50.0), "{r:?}");
}

#[test]
fn many_calc_size_tracks_stay_bounded_and_finite() {
    let r = grid_item(
        "grid-template-columns:repeat(1000, calc-size(min-content, size + 1px))",
        "height:10px",
        "ab cd",
        200.0,
    );
    assert!(r.width.is_finite() && near(r.width, 17.0), "{r:?}");
}
