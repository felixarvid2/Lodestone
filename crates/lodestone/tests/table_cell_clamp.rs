//! A table cell whose padding and border exceed its column (a `table-layout: fixed` column of
//! width 0, for instance) keeps its border box at the column's width: the content box is 0 and
//! the padding and borders give way (padding first).

use lodestone::{AllowAll, Engine, EngineConfig, Frame, Url, View, ViewConfig};

fn render(html: &str) -> Frame {
    let engine = Engine::new(EngineConfig::default());
    let mut view: View = engine.create_view(
        ViewConfig {
            width: 200,
            height: 150,
            scale_factor: 1.0,
        },
        Box::new(AllowAll),
    );
    view.load_html(html, Url::parse("https://example.test/").unwrap());
    view.render()
}

fn px(f: &Frame, x: u32, y: u32) -> [u8; 4] {
    let i = ((y * f.width + x) * 4) as usize;
    [f.rgba[i], f.rgba[i + 1], f.rgba[i + 2], f.rgba[i + 3]]
}

const GREEN: [u8; 4] = [0, 128, 0, 255];
const WHITE: [u8; 4] = [255, 255, 255, 255];

const TABLE: &str = "<!DOCTYPE html><style>body{margin:0}\
    table{border-spacing:0;table-layout:fixed;width:100px}\
    td{padding:50px 25px}\
    #m{background:green;width:50%}\
    #l,#r{background:red}</style>\
    <table><tr><td id=l></td><td id=m></td><td id=r></td></tr></table>";

#[test]
fn zero_width_columns_do_not_paint_their_padding_over_the_neighbours() {
    // Columns 0, 100, 0: only the green cell (50px content + 2 x 25px padding) shows.
    let f = render(TABLE);
    for (x, y) in [(0, 0), (50, 50), (99, 99), (1, 99), (98, 1)] {
        assert_eq!(px(&f, x, y), GREEN, "({x}, {y})");
    }
    assert_eq!(px(&f, 100, 50), WHITE);
    assert_eq!(px(&f, 50, 100), WHITE);
}

#[test]
fn a_cell_wider_than_its_column_in_a_fixed_table_stays_inside_it() {
    // The first row sets the columns: 40px each; the second row's cell has 30px padding on
    // each side, which leaves a content box of 0 and a border box of 40.
    let f = render(
        "<!DOCTYPE html><style>body{margin:0}\
         table{border-spacing:0;table-layout:fixed;width:80px}\
         .w{width:40px;height:5px;padding:0}\
         .p{padding:0 30px;background:#00f;height:10px}</style>\
         <table><tr><td class=w></td><td class=w></td></tr>\
         <tr><td class=p></td><td></td></tr></table>",
    );
    assert_eq!(px(&f, 39, 7), [0, 0, 255, 255]);
    assert_eq!(px(&f, 40, 7), WHITE);
}

#[test]
fn borders_alone_wider_than_the_column_are_clamped_too() {
    let f = render(
        "<!DOCTYPE html><style>body{margin:0}\
         table{border-spacing:0;table-layout:fixed;width:30px}\
         td{border:20px solid #00f;padding:0;height:5px}\
         #a{width:10px}</style>\
         <table><tr><td id=a></td><td></td></tr></table>",
    );
    // 10px column: the two 20px borders shrink to 5px each; nothing paints beyond x = 10.
    assert_eq!(px(&f, 4, 30), [0, 0, 255, 255]);
    assert_eq!(px(&f, 9, 30), [0, 0, 255, 255]);
}
