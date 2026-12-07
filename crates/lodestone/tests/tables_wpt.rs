//! End to end, found with the WPT reftests (`tests/wpt`): the presentational table attributes,
//! the table box of a collapsed-borders table, anonymous tables inside inline elements, tables
//! beside floats, and percentage cell widths in `table-layout: fixed`.

use lodestone::{AllowAll, Engine, EngineConfig, Frame, Url, ViewConfig};

fn render(body: &str) -> Frame {
    let engine = Engine::new(EngineConfig::default());
    let mut view = engine.create_view(
        ViewConfig {
            width: 300,
            height: 200,
            scale_factor: 1.0,
        },
        Box::new(AllowAll),
    );
    let html = format!(
        "<!DOCTYPE html><style>body{{margin:0;background:#fff}}\
         .b{{width:20px;height:20px;background:#00f}}</style>{body}"
    );
    view.load_html(&html, Url::parse("https://example.test/").unwrap());
    view.render()
}

fn px(f: &Frame, x: u32, y: u32) -> [u8; 4] {
    let i = ((y * f.width + x) * 4) as usize;
    [f.rgba[i], f.rgba[i + 1], f.rgba[i + 2], f.rgba[i + 3]]
}

const WHITE: [u8; 4] = [255, 255, 255, 255];
const RED: [u8; 4] = [255, 0, 0, 255];
const BLUE: [u8; 4] = [0, 0, 255, 255];
const GREEN: [u8; 4] = [0, 128, 0, 255];
const YELLOW: [u8; 4] = [255, 255, 0, 255];

#[test]
fn cellspacing_and_cellpadding_attributes_set_spacing_and_cell_padding() {
    let f = render(
        "<table cellspacing=\"10\" cellpadding=\"5\"><tr>\
         <td style=\"background:#f00\"><div class=\"b\"></div></td></tr></table>",
    );
    // Spacing 10: the cell starts at 10; padding 5: the 20px box starts at 15.
    assert_eq!(px(&f, 9, 20), WHITE);
    assert_eq!(px(&f, 11, 20), RED);
    assert_eq!(px(&f, 14, 20), RED);
    assert_eq!(px(&f, 16, 20), BLUE);
    assert_eq!(px(&f, 34, 20), BLUE);
    assert_eq!(px(&f, 36, 20), RED);
    assert_eq!(px(&f, 41, 20), WHITE);
    assert_eq!(px(&f, 20, 11), RED);
    assert_eq!(px(&f, 20, 41), WHITE);
}

#[test]
fn zero_cellspacing_and_cellpadding_remove_the_default_gaps() {
    let f = render(
        "<table cellspacing=\"0\" cellpadding=\"0\"><tr>\
         <td style=\"background:#f00\"><div class=\"b\"></div></td></tr></table>",
    );
    assert_eq!(px(&f, 0, 0), BLUE);
    assert_eq!(px(&f, 19, 19), BLUE);
    assert_eq!(px(&f, 20, 19), WHITE);
}

#[test]
fn invalid_table_attributes_are_ignored_and_css_wins() {
    // Not a number: the UA defaults (2px spacing, 1px padding) stay.
    let f = render(
        "<table cellspacing=\"x\" cellpadding=\"-3\"><tr>\
         <td style=\"background:#f00\"><div class=\"b\"></div></td></tr></table>",
    );
    assert_eq!(px(&f, 1, 5), WHITE);
    assert_eq!(px(&f, 2, 5), RED);
    assert_eq!(px(&f, 3, 5), BLUE);
    // Author CSS beats the hints.
    let f = render(
        "<style>table{border-spacing:0}td{padding:0}</style>\
         <table cellspacing=\"9\" cellpadding=\"9\"><tr>\
         <td style=\"background:#f00\"><div class=\"b\"></div></td></tr></table>",
    );
    assert_eq!(px(&f, 0, 0), BLUE);
}

#[test]
fn cellpadding_comes_from_the_nearest_table() {
    let f = render(
        "<table cellspacing=\"0\" cellpadding=\"10\"><tr><td style=\"padding:0\">\
         <table cellspacing=\"0\" cellpadding=\"0\"><tr>\
         <td style=\"background:#f00\"><div class=\"b\"></div></td></tr></table></td></tr></table>",
    );
    // The outer cell has CSS padding 0 and the inner table says 0: nothing around the box.
    assert_eq!(px(&f, 0, 0), BLUE);
    // A cell of the outer table without CSS padding gets the outer attribute.
    let f = render(
        "<table cellspacing=\"0\" cellpadding=\"10\"><tr><td>\
         <table cellspacing=\"0\"><tr><td style=\"padding:0;background:#f00\">\
         <div class=\"b\"></div></td></tr></table></td></tr></table>",
    );
    assert_eq!(px(&f, 9, 15), WHITE);
    assert_eq!(px(&f, 11, 15), BLUE);
}

#[test]
fn table_width_attribute_sets_the_width() {
    let f = render(
        "<table width=\"120\" cellspacing=\"0\"><tr><td style=\"padding:0;height:10px;background:#f00\">\
         </td></tr></table>",
    );
    assert_eq!(px(&f, 119, 0), RED);
    assert_eq!(px(&f, 121, 0), WHITE);
}

/// A collapsed table with a `10px` cell border around a `20 x 20` empty cell, a yellow table
/// background and a `10px` green caption on top or at the bottom.
fn collapsed_with_caption(side: &str) -> Frame {
    render(&format!(
        "<style>table{{border-collapse:collapse;background:#ff0}}\
         td{{padding:0;width:20px;height:20px;border:10px solid #00f}}\
         caption{{height:10px;background:#008000;padding:0;caption-side:{side}}}</style>\
         <table><caption></caption><tr><td></td></tr></table>"
    ))
}

#[test]
fn a_collapsed_table_box_includes_the_outer_half_of_its_border() {
    let f = render(
        "<style>table{border-collapse:collapse;background:#ff0}\
         td{padding:0;width:20px;height:20px;border:10px solid #00f}</style>\
         <table><tr><td></td></tr></table>",
    );
    // The box is 40 x 40: the 10px lines are centred on the grid, 5px of each outside the
    // cell and inside the table's border.
    assert_eq!(px(&f, 0, 20), BLUE);
    assert_eq!(px(&f, 39, 20), BLUE);
    assert_eq!(px(&f, 40, 20), WHITE);
    assert_eq!(px(&f, 20, 39), BLUE);
    assert_eq!(px(&f, 20, 40), WHITE);
    assert_eq!(
        px(&f, 20, 20),
        YELLOW,
        "the table background shows through the cell"
    );
}

#[test]
fn captions_of_a_collapsed_table_lie_outside_its_border_and_span_its_border_box() {
    let f = collapsed_with_caption("top");
    // Caption on top over the whole 40px border box, then the table box (40 x 40).
    assert_eq!(px(&f, 0, 5), GREEN);
    assert_eq!(px(&f, 39, 5), GREEN);
    assert_eq!(px(&f, 40, 5), WHITE);
    assert_eq!(
        px(&f, 20, 12),
        BLUE,
        "the top line starts right below the caption"
    );
    assert_eq!(px(&f, 20, 30), YELLOW);
    assert_eq!(px(&f, 20, 49), BLUE);
    assert_eq!(px(&f, 20, 50), WHITE);

    let f = collapsed_with_caption("bottom");
    assert_eq!(px(&f, 20, 5), BLUE);
    assert_eq!(px(&f, 20, 39), BLUE);
    assert_eq!(px(&f, 0, 45), GREEN);
    assert_eq!(px(&f, 39, 45), GREEN);
    assert_eq!(px(&f, 20, 50), WHITE);
}

#[test]
fn cells_in_an_inline_element_make_an_inline_table_that_stays_on_the_line() {
    let f = render(
        "<div style=\"line-height:0\"><span>\
         <span style=\"display:inline-block;width:10px;height:10px;background:#f00\"></span>\
         <span style=\"display:table-cell;width:10px;height:10px;background:#008000\"></span>\
         <span style=\"display:table-cell;width:10px;height:10px;background:#00f\"></span>\
         <span style=\"display:inline-block;width:10px;height:10px;background:#f00\"></span>\
         </span></div>",
    );
    // The two cells share one anonymous inline-table: the line is not broken around them and
    // the white space around the table stays (the table is not flush with the first box).
    let on_one_line = (0..30).any(|y| {
        let row: Vec<[u8; 4]> = (0..60).map(|x| px(&f, x, y)).collect();
        let first = |c: [u8; 4]| row.iter().position(|p| *p == c);
        let green = first(GREEN);
        let blue = first(BLUE);
        matches!((green, blue), (Some(g), Some(b)) if b == g + 10)
            && first(RED).is_some_and(|r| r < green.unwrap_or(0))
    });
    assert!(
        on_one_line,
        "the cells are on the line of the boxes around them"
    );
    // Nothing is pushed to a second line.
    assert!((40..200).all(|y| (0..300).all(|x| px(&f, x, y) == WHITE)));
}

#[test]
fn a_table_that_does_not_fit_beside_a_float_moves_below_it() {
    let f = render(
        "<div style=\"width:300px\"><div style=\"float:left;width:100px;height:100px;\
         background:#f00\"></div>\
         <table style=\"border-spacing:0\"><tr><td style=\"padding:0\">\
         <div style=\"width:250px;height:50px;background:#00f\"></div></td></tr></table></div>",
    );
    // 250px does not fit in the 200px beside the float: the table goes below it.
    assert_eq!(px(&f, 50, 50), RED);
    assert_eq!(px(&f, 150, 50), WHITE);
    assert_eq!(px(&f, 5, 110), BLUE);
    assert_eq!(px(&f, 245, 110), BLUE);
    // One that fits stays beside it.
    let f = render(
        "<div style=\"width:300px\"><div style=\"float:left;width:100px;height:100px;\
         background:#f00\"></div>\
         <table style=\"border-spacing:0\"><tr><td style=\"padding:0\">\
         <div style=\"width:150px;height:50px;background:#00f\"></div></td></tr></table></div>",
    );
    assert_eq!(px(&f, 50, 50), RED);
    assert_eq!(px(&f, 150, 20), BLUE);
}

#[test]
fn huge_cellspacing_and_cellpadding_are_clamped() {
    // 10 000px at most: the page renders (no overflow or hang), the cell is far off screen.
    let f = render(
        "<table cellspacing=\"999999999999\" cellpadding=\"4294967296\"><tr>\
         <td style=\"background:#f00\"><div class=\"b\"></div></td></tr></table>",
    );
    assert_eq!(px(&f, 5, 5), WHITE);
    assert_eq!(px(&f, 250, 150), WHITE);
}

#[test]
fn a_percentage_cell_width_in_fixed_layout_adds_the_cell_padding() {
    let f = render(
        "<style>table{border-spacing:0;table-layout:fixed;width:200px}\
         td{padding:0 5px;height:10px}</style>\
         <table><tr><td style=\"width:50%;background:#008000\"></td>\
         <td style=\"background:#f00\"></td><td style=\"background:#00f\"></td></tr></table>",
    );
    // The first column is 50% of 200 plus its 10px of padding; the others share the rest.
    assert_eq!(px(&f, 109, 5), GREEN);
    assert_eq!(px(&f, 111, 5), RED);
    assert_eq!(px(&f, 154, 5), RED);
    assert_eq!(px(&f, 156, 5), BLUE);
    assert_eq!(px(&f, 199, 5), BLUE);
    assert_eq!(px(&f, 201, 5), WHITE);
}
