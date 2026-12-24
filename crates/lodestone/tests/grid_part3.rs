//! End to end: the `grid` and `grid-template` shorthands, the legacy `grid-*gap` aliases,
//! percentage row gaps in auto-height grids, out-of-flow children of grid containers (grid area
//! containing block, static position alignment) and the static position after whitespace.

use lodestone::{AllowAll, Engine, EngineConfig, Frame, Url, ViewConfig};

fn render(body: &str) -> Frame {
    let engine = Engine::new(EngineConfig::default());
    let mut view = engine.create_view(
        ViewConfig {
            width: 400,
            height: 300,
            scale_factor: 1.0,
        },
        Box::new(AllowAll),
    );
    view.load_html(
        &format!(
            "<!DOCTYPE html><body style='margin:0;background:#fff'>\
             <style>.g{{background:#0f0}}.b{{background:#00f}}.r{{background:#f00}}</style>{body}"
        ),
        Url::parse("https://example.test/").unwrap(),
    );
    view.render()
}

fn px(f: &Frame, x: u32, y: u32) -> [u8; 3] {
    let i = ((y * f.width + x) * 4) as usize;
    [f.rgba[i], f.rgba[i + 1], f.rgba[i + 2]]
}

const RED: [u8; 3] = [255, 0, 0];
const GREEN: [u8; 3] = [0, 255, 0];
const BLUE: [u8; 3] = [0, 0, 255];
const WHITE: [u8; 3] = [255, 255, 255];

/// (min x, max x, min y, max y) of the pixels of `rgb`.
fn bounds(f: &Frame, rgb: [u8; 3]) -> Option<(u32, u32, u32, u32)> {
    let mut out: Option<(u32, u32, u32, u32)> = None;
    for y in 0..f.height {
        for x in 0..f.width {
            if px(f, x, y) == rgb {
                let (x0, x1, y0, y1) = out.unwrap_or((x, x, y, y));
                out = Some((x0.min(x), x1.max(x), y0.min(y), y1.max(y)));
            }
        }
    }
    out
}

#[test]
fn grid_shorthand_rows_slash_columns() {
    let f = render(
        "<div style='display:grid;grid:20px 30px / 40px 50px'>\
         <div class=g></div><div class=b></div><div class=r></div><div></div></div>",
    );
    assert_eq!(bounds(&f, GREEN), Some((0, 39, 0, 19)));
    assert_eq!(bounds(&f, BLUE), Some((40, 89, 0, 19)));
    assert_eq!(bounds(&f, RED), Some((0, 39, 20, 49)));
}

#[test]
fn grid_template_areas_with_row_sizes_and_columns() {
    let f = render(
        "<style>.t{display:grid;grid-template:'a b' 10px 'a c' 30px / 20px 40px}</style>\
         <div class=t><div class=g style='grid-area:a'></div>\
         <div class=b style='grid-area:b'></div>\
         <div class=r style='grid-area:c'></div></div>",
    );
    assert_eq!(bounds(&f, GREEN), Some((0, 19, 0, 39)));
    assert_eq!(bounds(&f, BLUE), Some((20, 59, 0, 9)));
    assert_eq!(bounds(&f, RED), Some((20, 59, 10, 39)));
}

#[test]
fn grid_template_areas_without_sizes_are_auto_rows() {
    let f = render(
        "<style>.t{display:grid;grid-template:'a' 'b'}</style>\
         <div class=t><div class=g style='grid-area:a;height:10px'></div>\
         <div class=b style='grid-area:b;height:15px'></div></div>",
    );
    assert_eq!(bounds(&f, GREEN), Some((0, 399, 0, 9)));
    assert_eq!(bounds(&f, BLUE), Some((0, 399, 10, 24)));
}

#[test]
fn grid_shorthand_auto_flow_column_and_row() {
    // `<rows> / auto-flow <auto-columns>`: items flow into new columns of 30px.
    let f = render(
        "<div style='display:grid;grid:10px 10px / auto-flow 30px'>\
         <div class=g></div><div class=b></div><div class=r></div></div>",
    );
    assert_eq!(bounds(&f, GREEN), Some((0, 29, 0, 9)));
    assert_eq!(bounds(&f, BLUE), Some((0, 29, 10, 19)));
    assert_eq!(bounds(&f, RED), Some((30, 59, 0, 9)));
    // `auto-flow <auto-rows> / <columns>`: rows of 7px.
    let f = render(
        "<div style='display:grid;grid:auto-flow 7px / 20px 20px'>\
         <div class=g></div><div class=b></div><div class=r></div></div>",
    );
    assert_eq!(bounds(&f, GREEN), Some((0, 19, 0, 6)));
    assert_eq!(bounds(&f, BLUE), Some((20, 39, 0, 6)));
    assert_eq!(bounds(&f, RED), Some((0, 19, 7, 13)));
}

#[test]
fn grid_shorthand_resets_the_auto_longhands() {
    let f = render(
        "<div style='display:grid;grid-auto-rows:50px;grid:20px / 40px'>\
         <div class=g></div><div class=b></div></div>",
    );
    // The second row is `auto` again (empty item: 0px).
    assert_eq!(bounds(&f, GREEN), Some((0, 39, 0, 19)));
    assert_eq!(bounds(&f, BLUE), None);
}

#[test]
fn invalid_grid_shorthands_are_dropped() {
    // Each declaration is invalid, so the earlier valid one stays.
    for bad in [
        "grid:20px",
        "grid:20px / 40px / 10px",
        "grid:auto-flow / auto-flow",
        "grid:20px / repeat(auto-fill, 10px)",
        "grid-template:'a' 'bb'",
        "grid-template:'a' 10px 20px",
        "grid-template:none / none / none",
        "grid:auto-flow dense dense / 10px",
    ] {
        let f = render(&format!(
            "<div style='display:grid;grid:20px / 40px;{bad}'><div class=g></div></div>"
        ));
        assert_eq!(bounds(&f, GREEN), Some((0, 39, 0, 19)), "{bad}");
    }
}

#[test]
fn legacy_grid_gap_aliases() {
    for gap in [
        "grid-gap:5px 10px",
        "grid-row-gap:5px;grid-column-gap:10px",
        "gap:5px 10px",
    ] {
        let f = render(&format!(
            "<div style='display:grid;grid-template:10px 10px / 10px 10px;{gap}'>\
             <div></div><div></div><div></div><div class=g></div></div>"
        ));
        assert_eq!(bounds(&f, GREEN), Some((20, 29, 15, 24)), "{gap}");
    }
}

#[test]
fn percentage_row_gap_resolves_against_the_content_height() {
    // Auto height: the rows size with a 0 gap (height 80), then the gap is 20% of 80 = 16.
    let f = render(
        "<div style='display:grid;grid-template:40px 40px / 40px;row-gap:20%;width:40px'>\
         <div class=b></div><div class=g></div></div>",
    );
    assert_eq!(bounds(&f, BLUE), Some((0, 39, 0, 39)));
    assert_eq!(bounds(&f, GREEN), Some((0, 39, 56, 95)));
    // A definite height resolves the gap against it: 10% of 200 = 20.
    let f = render(
        "<div style='display:grid;grid-template:40px 40px / 40px;row-gap:10%;height:200px'>\
         <div class=b></div><div class=g></div></div>",
    );
    assert_eq!(bounds(&f, GREEN), Some((0, 39, 60, 99)));
}

#[test]
fn out_of_flow_child_uses_its_grid_area_when_the_container_is_positioned() {
    let f = render(
        "<div style='display:grid;grid:50px 60px / 70px 80px;position:relative;margin:10px'>\
         <div class=g style='position:absolute;grid-area:2/2;top:0;left:0;width:10px;height:10px'>\
         </div></div>",
    );
    assert_eq!(bounds(&f, GREEN), Some((80, 89, 60, 69)));
    // `auto` lines are the padding edges; a line past the grid (9) is `auto` too.
    let f = render(
        "<div style='display:grid;grid:50px 60px / 70px 80px;position:relative;margin:10px'>\
         <div class=g style='position:absolute;grid-column:2/9;grid-row:1/2;top:0;right:0;\
         width:10px;height:10px'></div></div>",
    );
    assert_eq!(bounds(&f, GREEN), Some((380, 389, 10, 19)));
    // Without `position` on the grid, the area is not the containing block.
    let f = render(
        "<div style='display:grid;grid:50px 60px / 70px 80px;margin:10px'>\
         <div class=g style='position:absolute;grid-area:2/2;top:0;left:0;width:10px;height:10px'>\
         </div></div>",
    );
    assert_eq!(bounds(&f, GREEN), Some((0, 9, 0, 9)));
}

#[test]
fn out_of_flow_child_static_position_follows_the_alignment() {
    let f = render(
        "<div style='display:grid;width:100px;height:100px;align-items:center;justify-items:end'>\
         <div class=g style='position:absolute;width:20px;height:10px'></div></div>",
    );
    assert_eq!(bounds(&f, GREEN), Some((80, 99, 45, 54)));
    // The child's own `align-self` / `justify-self` win; `normal` is `start`.
    let f = render(
        "<div style='display:grid;width:100px;height:100px;align-items:center'>\
         <div class=g style='position:absolute;width:20px;height:10px;align-self:end;\
         justify-self:center'></div></div>",
    );
    assert_eq!(bounds(&f, GREEN), Some((40, 59, 90, 99)));
    let f = render(
        "<div style='display:grid;width:100px;height:100px'>\
         <div class=g style='position:absolute;width:20px;height:10px'></div></div>",
    );
    assert_eq!(bounds(&f, GREEN), Some((0, 19, 0, 9)));
}

#[test]
fn absolute_box_after_whitespace_sits_before_the_following_inline_content() {
    // The red box is out of flow before an inline-level sibling: its static position is the top
    // of that sibling's line, not below it, so the green box covers it.
    let f = render(
        "<p style='margin:0;height:10px'></p>\n\
         <div class=r style='position:absolute;width:20px;height:20px;z-index:-1'></div>\n\
         <div style='display:inline-grid;grid-template:20px / 20px' class=g></div>",
    );
    assert_eq!(bounds(&f, RED), None);
    assert_eq!(px(&f, 5, 15), GREEN);
    assert_eq!(px(&f, 5, 35), WHITE);
}

#[test]
fn absolute_box_after_text_stays_below_the_line() {
    // After real inline content the static position is still below the lines (unchanged).
    let f = render(
        "<div style='font:10px/10px sans-serif'>x<div class=r \
         style='position:absolute;width:20px;height:20px'></div></div>",
    );
    assert_eq!(bounds(&f, RED).map(|b| b.0), Some(0));
    assert!(bounds(&f, RED).is_some_and(|b| b.2 >= 10));
}

#[test]
fn rtl_grid_with_out_of_flow_child_does_not_panic() {
    let f = render(
        "<div style='display:grid;direction:rtl;grid:50px / 70px 80px;position:relative'>\
         <div class=g style='position:absolute;grid-column:2;width:10px;height:10px;\
         top:0;left:0'></div></div>",
    );
    assert!(bounds(&f, GREEN).is_some());
    assert_eq!(px(&f, 390, 290), WHITE);
}

#[test]
fn many_out_of_flow_children_in_a_grid_are_bounded() {
    let kids = "<div style='position:absolute;grid-area:99999/99999'></div>".repeat(2000);
    let f = render(&format!(
        "<div style='display:grid;position:relative;grid:10px / 10px'>{kids}</div>"
    ));
    assert_eq!(px(&f, 399, 299), WHITE);
    assert_eq!(BLUE, [0, 0, 255]);
}

/// A percentage height is known only once the rows are: the item is aligned with the height it
/// then has, not with that of its content.
#[test]
fn percentage_height_items_are_aligned_with_their_used_height() {
    let f = render(
        "<div style='display:grid;grid-template-columns:50px 50px 50px;align-items:center'>\
         <div style='height:90px'></div>\
         <div class=b style='height:100%;margin:16px 0'></div>\
         <div class=g style='height:50%;align-self:end'></div></div>",
    );
    assert_eq!(bounds(&f, BLUE), Some((50, 99, 0, 89)));
    assert_eq!(bounds(&f, GREEN), Some((100, 149, 45, 89)));
}
