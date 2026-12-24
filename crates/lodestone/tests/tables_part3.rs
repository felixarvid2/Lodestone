//! End to end: tables, part 3: `table-layout: fixed`, percentage columns, `<col>` / `<colgroup>`
//! and the background layers of a table, through parse, the UA style sheet, layout and paint.

use lodestone::{AllowAll, Engine, EngineConfig, Frame, Url, View, ViewConfig};

fn view(html: &str, w: u32, h: u32) -> View {
    let engine = Engine::new(EngineConfig::default());
    let mut view = engine.create_view(
        ViewConfig {
            width: w,
            height: h,
            scale_factor: 1.0,
        },
        Box::new(AllowAll),
    );
    view.load_html(html, Url::parse("https://example.test/").unwrap());
    view
}

fn px(f: &Frame, x: u32, y: u32) -> [u8; 4] {
    let i = ((y * f.width + x) * 4) as usize;
    [f.rgba[i], f.rgba[i + 1], f.rgba[i + 2], f.rgba[i + 3]]
}

const WHITE: [u8; 4] = [255, 255, 255, 255];
const RED: [u8; 4] = [255, 0, 0, 255];
const BLUE: [u8; 4] = [0, 0, 255, 255];
const GREEN: [u8; 4] = [0, 128, 0, 255];

/// Cells 50 x 20 with no padding, no spacing.
const BASE: &str = "<!DOCTYPE html><style>body{margin:0;background:#fff}\
    table{border-spacing:0}td{width:50px;height:20px;padding:0}</style>";

fn render(body: &str) -> Frame {
    view(&format!("{BASE}{body}"), 300, 120).render()
}

#[test]
fn a_col_background_paints_under_the_cells_of_its_column() {
    let f = render(
        "<table><col style='background:red'><col style='background:blue'>\
         <tr><td></td><td></td></tr><tr><td></td><td></td></tr></table>",
    );
    assert_eq!(px(&f, 10, 10), RED);
    assert_eq!(px(&f, 10, 30), RED, "second row");
    assert_eq!(px(&f, 60, 10), BLUE);
    assert_eq!(px(&f, 60, 30), BLUE);
    assert_eq!(px(&f, 110, 10), WHITE, "right of the table");
    assert_eq!(px(&f, 10, 45), WHITE, "below the table");
}

#[test]
fn a_cell_background_paints_over_its_column() {
    let f = render(
        "<table><col style='background:red'>\
         <tr><td style='background:blue'></td></tr><tr><td></td></tr></table>",
    );
    assert_eq!(px(&f, 10, 10), BLUE);
    assert_eq!(px(&f, 10, 30), RED);
}

#[test]
fn a_col_paints_over_its_colgroup_and_a_row_over_both() {
    let f = render(
        "<table><colgroup style='background:green'><col style='background:red'><col></colgroup>\
         <tr><td></td><td></td></tr>\
         <tr style='background:blue'><td></td><td></td></tr></table>",
    );
    assert_eq!(px(&f, 10, 10), RED, "column over column group");
    assert_eq!(px(&f, 60, 10), GREEN, "column group alone");
    assert_eq!(px(&f, 10, 30), BLUE, "row over column");
    assert_eq!(px(&f, 60, 30), BLUE);
}

#[test]
fn col_span_and_colgroup_span_cover_several_columns() {
    let f = render(
        "<table><col span=2 style='background:red'>\
         <colgroup span=1 style='background:blue'></colgroup>\
         <tr><td></td><td></td><td></td></tr></table>",
    );
    assert_eq!(px(&f, 10, 10), RED);
    assert_eq!(px(&f, 60, 10), RED);
    assert_eq!(px(&f, 110, 10), BLUE);
}

#[test]
fn the_spacing_and_empty_slots_show_the_table_not_the_column() {
    let f = view(
        "<!DOCTYPE html><style>body{margin:0;background:#fff}\
         table{border-spacing:10px;background:#00f}td{width:50px;height:20px;padding:0}</style>\
         <table><col style='background:red'><col>\
         <tr><td></td><td></td></tr><tr><td></td></tr></table>",
        300,
        120,
    )
    .render();
    assert_eq!(px(&f, 20, 20), RED, "cell of the first row");
    assert_eq!(px(&f, 20, 35), BLUE, "spacing between the rows");
    assert_eq!(px(&f, 65, 20), BLUE, "spacing between the columns");
    assert_eq!(px(&f, 20, 50), RED, "cell of the second row");
    assert_eq!(
        px(&f, 80, 50),
        BLUE,
        "no cell in the second column: the table shows"
    );
}

#[test]
fn row_group_and_row_backgrounds_paint_under_the_cells() {
    let f = render(
        "<table><tbody style='background:green'>\
         <tr style='background:blue'><td></td><td style='background:red'></td></tr>\
         <tr><td></td></tr></tbody></table>",
    );
    assert_eq!(px(&f, 10, 10), BLUE, "row over group");
    assert_eq!(px(&f, 60, 10), RED, "cell over row");
    assert_eq!(px(&f, 10, 30), GREEN, "group");
    // The group's box covers the empty slot (no cell), as the row's would.
    assert_eq!(px(&f, 60, 30), GREEN, "empty slot");
    assert_eq!(px(&f, 110, 30), WHITE, "outside the grid");
}

#[test]
fn borders_and_padding_on_rows_and_groups_do_nothing_when_separated() {
    let f = render(
        "<table><tbody style='border:6px solid red;padding:9px'>\
         <tr style='border:6px solid red;padding:9px'><td style='background:blue'></td></tr>\
         </tbody></table>",
    );
    assert_eq!(px(&f, 0, 0), BLUE, "the cell is at the corner");
    assert_eq!(px(&f, 49, 19), BLUE);
    assert_eq!(px(&f, 50, 10), WHITE);
    assert_eq!(px(&f, 10, 20), WHITE);
}

#[test]
fn a_row_border_paints_when_collapsed() {
    let f = render(
        "<table style='border-collapse:collapse'>\
         <tr style='border:4px solid red'><td style='background:blue'></td></tr></table>",
    );
    // The 4px row border is centred on the cell edge: 2px of it inside the table's top-left.
    assert_eq!(px(&f, 0, 10), RED);
    assert_eq!(px(&f, 10, 0), RED);
    assert_eq!(px(&f, 10, 10), BLUE);
}

#[test]
fn collapsed_column_borders_paint() {
    let f = render(
        "<table style='border-collapse:collapse'><col style='border-left:4px solid green'>\
         <tr><td style='background:blue'></td></tr></table>",
    );
    assert_eq!(px(&f, 0, 10), GREEN);
    assert_eq!(px(&f, 20, 10), BLUE);
}

#[test]
fn fixed_layout_ignores_the_content_of_later_rows() {
    let f = render(
        "<style>table{table-layout:fixed;width:200px}td{width:auto}</style>\
         <table><tr><td style='background:red'></td><td style='background:blue'></td></tr>\
         <tr><td>aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa</td><td></td></tr></table>",
    );
    assert_eq!(px(&f, 99, 5), RED);
    assert_eq!(px(&f, 100, 5), BLUE);
    assert_eq!(px(&f, 199, 5), BLUE);
    assert_eq!(px(&f, 200, 5), WHITE);
}

#[test]
fn automatic_layout_with_the_same_content_is_wider() {
    // Without `table-layout: fixed` the long word widens the first column.
    let f = render(
        "<style>td{width:auto}</style><table style='width:200px'>\
         <tr><td style='background:red'></td><td style='background:blue'></td></tr>\
         <tr><td>aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa</td><td></td></tr></table>",
    );
    assert_eq!(px(&f, 150, 5), RED);
}

#[test]
fn fixed_layout_takes_the_first_row_widths_and_col_widths() {
    let f = render(
        "<style>table{table-layout:fixed;width:200px}td{width:auto}</style>\
         <table><col style='width:30px'>\
         <tr><td style='background:red'></td><td style='width:60px;background:blue'></td>\
         <td style='background:green'></td></tr></table>",
    );
    assert_eq!(px(&f, 29, 5), RED);
    assert_eq!(px(&f, 30, 5), BLUE);
    assert_eq!(px(&f, 89, 5), BLUE);
    assert_eq!(px(&f, 90, 5), GREEN);
    assert_eq!(px(&f, 199, 5), GREEN);
}

#[test]
fn table_layout_fixed_needs_a_width_and_bad_values_are_ignored() {
    // `width: auto`: automatic layout, so the cell widths of 50px win.
    let auto = render(
        "<style>table{table-layout:fixed}</style>\
         <table><tr><td style='background:red'></td><td style='background:blue'></td></tr></table>",
    );
    assert_eq!(px(&auto, 49, 5), RED);
    assert_eq!(px(&auto, 50, 5), BLUE);
    assert_eq!(px(&auto, 100, 5), WHITE);
    // An invalid value is dropped: automatic layout (the cells' 50px widths are kept).
    let bad = render(
        "<style>table{width:200px;table-layout:bogus}</style>\
         <table><tr><td style='background:red'></td><td style='background:blue'></td></tr></table>",
    );
    assert_eq!(px(&bad, 99, 5), RED);
    assert_eq!(px(&bad, 100, 5), BLUE);
}

#[test]
fn percentage_columns_take_their_share() {
    let f = render(
        "<style>td{width:auto}</style><table style='width:200px'>\
         <tr><td style='width:25%;background:red'></td><td style='background:blue'></td></tr></table>",
    );
    assert_eq!(px(&f, 49, 5), RED);
    assert_eq!(px(&f, 50, 5), BLUE);
    assert_eq!(px(&f, 199, 5), BLUE);
    assert_eq!(px(&f, 200, 5), WHITE);
}

#[test]
fn hostile_columns_render() {
    // Nothing panics and the page still paints.
    let f = render(
        "<table style='table-layout:fixed;width:1e30px'><col span=99999999999999999999 \
         style='width:1e30%'><colgroup span=-5 style='width:-3px;background:red'></colgroup>\
         <tr><td style='width:-50%;background:red'></td></tr></table>",
    );
    assert_eq!(f.width, 300);
}

#[test]
fn a_colgroup_image_is_positioned_in_the_whole_group_not_per_column() {
    // A 50 x 20 red tile at the bottom right of a two column, two row group: only the cell at
    // the right of the second row shows it (a per column area would show it in the first
    // column too).
    let f = render(
        "<table><colgroup style='background:linear-gradient(red,red) no-repeat right bottom \
         / 50px 20px'><col><col></colgroup>\
         <tr><td></td><td></td></tr><tr><td></td><td></td></tr></table>",
    );
    assert_eq!(px(&f, 75, 30), RED, "bottom right of the group");
    assert_eq!(px(&f, 25, 30), WHITE, "bottom of the first column");
    assert_eq!(px(&f, 75, 10), WHITE, "top of the second column");
    assert_eq!(px(&f, 25, 10), WHITE);
}

#[test]
fn a_col_image_is_positioned_in_the_whole_column() {
    let f = render(
        "<table><col style='background:linear-gradient(red,red) no-repeat 0 100% / 50px 20px'>\
         <tr><td></td></tr><tr><td></td></tr></table>",
    );
    assert_eq!(px(&f, 25, 30), RED, "bottom of the column");
    assert_eq!(px(&f, 25, 10), WHITE, "top of the column");
}

/// The baseline of a row is that of its cells aligned to it, else the lowest bottom content edge
/// of its cells (CSS 2.1 §17.5.3). An inline-block has none from a table in it.
#[test]
fn the_baseline_of_a_table_is_that_of_its_first_row() {
    // The bottom of an empty `i` is on the baseline of the line, here measured from the top of
    // the table. Lines are 20px high and the text is 16px.
    let baseline = |table: &str| -> f32 {
        let html = format!(
            "<!DOCTYPE html><style>body{{margin:0;font:16px/20px Arial}}i{{display:inline-block}}
            table{{border-spacing:0}}td{{padding:0}}.t{{display:inline-table}}
            .b{{display:inline-block}}.l{{vertical-align:baseline}}</style>
            <div>x<i></i>{table}</div><script>const y=q=>document.querySelector(q).getBoundingClientRect();
            console.log(y('i').bottom-y('table').top)</script>"
        );
        let engine = lodestone::Engine::new(lodestone::EngineConfig {
            scripting: true,
            ..Default::default()
        });
        let mut v = engine.create_view(Default::default(), Box::new(lodestone::AllowAll));
        v.load_html(&html, lodestone::Url::parse("https://a.test/").unwrap());
        v.pump(std::time::Instant::now());
        let logged = v.drain_events().into_iter().find_map(|e| match e {
            lodestone::ViewEvent::Console { message, .. } => message.parse().ok(),
            _ => None,
        });
        logged.expect("a number")
    };
    let text = baseline("<table class=t><td class=l>a</table>");
    assert!(text > 10.0 && text < 18.0, "{text}");
    for (table, want) in [
        // A cell is aligned to the middle unless its style says otherwise.
        ("<table class=t><td>a</table>", 20.0),
        ("<table class=t><td>a<br>b<td>c</table>", 40.0),
        (
            "<table class=t><td style='padding:3px 0'>a<td>b</table>",
            26.0,
        ),
        ("<table class=t><td>a<br>b<td class=l>c</table>", text),
        ("<table class=t><td class=l><td>c</table>", 20.0),
        (
            "<table class=t><tr><td class=l rowspan=2>a<td>b<tr><td>c</table>",
            text,
        ),
        ("<table class=t><tr><td>a<tr><td>b</table>", 20.0),
        ("<table class=t><tr><tr><td class=l>b</table>", 0.0),
        (
            "<div class=b><table><tr><td class=l>a<tr><td class=l>b</table></div>",
            40.0,
        ),
        (
            "<div class=b>x<table><td class=l>a</table></div>",
            text - 20.0,
        ),
        (
            "<div class=b style='baseline-source:first'><table><td class=l>a</table></div>",
            text,
        ),
    ] {
        let got = baseline(table);
        assert!((got - want).abs() < 0.6, "{table}: {got}, not {want}");
    }
}
