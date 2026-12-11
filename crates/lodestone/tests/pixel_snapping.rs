//! End to end: box edges snap to whole device pixels (see "Pixel snapping" in
//! `lode-paint`), through parse, the UA style sheet, layout and paint. Boxes that abut at a
//! fractional position and a border over its own background then leave no anti-aliased fringe:
//! every pixel is one of the colours the page paints.

use std::collections::BTreeSet;

use lodestone::{AllowAll, Engine, EngineConfig, Frame, Url, ViewConfig};

const WHITE: [u8; 4] = [255, 255, 255, 255];
const GREEN: [u8; 4] = [0, 255, 0, 255];
const BLACK: [u8; 4] = [0, 0, 0, 255];
const BLUE: [u8; 4] = [0, 0, 255, 255];
const RED: [u8; 4] = [255, 0, 0, 255];

fn px(f: &Frame, x: u32, y: u32) -> [u8; 4] {
    let i = ((y * f.width + x) * 4) as usize;
    [f.rgba[i], f.rgba[i + 1], f.rgba[i + 2], f.rgba[i + 3]]
}

/// The colours of the frame: one entry per distinct pixel.
fn colors(f: &Frame) -> BTreeSet<[u8; 4]> {
    let mut set = BTreeSet::new();
    for y in 0..f.height {
        for x in 0..f.width {
            set.insert(px(f, x, y));
        }
    }
    set
}

fn render_at_scale(body: &str, width: u32, height: u32, scale_factor: f32) -> Frame {
    let engine = Engine::new(EngineConfig::default());
    let mut view = engine.create_view(
        ViewConfig {
            width,
            height,
            scale_factor,
        },
        Box::new(AllowAll),
    );
    view.load_html(
        &format!("<!DOCTYPE html><style>body{{margin:0;background:#0f0}}</style>{body}"),
        Url::parse("https://example.test/").unwrap(),
    );
    view.render()
}

fn render_at(body: &str, width: u32, height: u32) -> Frame {
    render_at_scale(body, width, height, 1.0)
}

fn render(body: &str) -> Frame {
    render_at(body, 40, 20)
}

#[test]
fn floats_that_abut_at_a_fractional_position_leave_no_fringe() {
    // Both boxes are 10.5px wide, so they meet at 10.5: each snaps its edge to 11.
    let frame = render(
        "<div style='float:left;width:10.5px;height:10px;background:#000'></div>\
         <div style='float:left;width:10.5px;height:10px;background:#00f'></div>",
    );
    assert_eq!(px(&frame, 10, 5), BLACK, "the last pixel of the black box");
    assert_eq!(px(&frame, 11, 5), BLUE, "the first pixel of the blue box");
    assert_eq!(px(&frame, 21, 5), GREEN, "the boxes are 21px wide together");
    assert_eq!(colors(&frame), BTreeSet::from([BLACK, BLUE, GREEN]));
}

#[test]
fn a_border_over_its_background_has_no_fringe_at_a_fractional_position() {
    // The border box is at (10.4, 10.4) and 30.2 x 20.6, so it snaps from 10..40.6 to
    // 10..41 and from 10..31 to 10..31; its 4px border leaves 14..37 x 14..27.
    let frame = render_at(
        "<div style='position:absolute;left:10.4px;top:10.4px;width:30.2px;height:20.6px;\
         box-sizing:border-box;background:#000;border:4px solid #fff'></div>",
        50,
        40,
    );
    assert_eq!(px(&frame, 9, 20), GREEN, "left of the border box");
    assert_eq!(px(&frame, 10, 20), WHITE, "the left border");
    assert_eq!(px(&frame, 13, 20), WHITE);
    assert_eq!(px(&frame, 14, 20), BLACK, "the background");
    assert_eq!(px(&frame, 36, 20), BLACK);
    assert_eq!(px(&frame, 37, 20), WHITE, "the right border");
    assert_eq!(px(&frame, 40, 20), WHITE);
    assert_eq!(px(&frame, 41, 20), GREEN, "right of the border box");
    assert_eq!(px(&frame, 25, 9), GREEN, "above the border box");
    assert_eq!(px(&frame, 25, 13), WHITE);
    assert_eq!(px(&frame, 25, 14), BLACK);
    assert_eq!(px(&frame, 25, 26), BLACK);
    assert_eq!(px(&frame, 25, 27), WHITE);
    assert_eq!(px(&frame, 25, 30), WHITE);
    assert_eq!(px(&frame, 25, 31), GREEN, "below the border box");
    assert_eq!(colors(&frame), BTreeSet::from([BLACK, WHITE, GREEN]));
}

#[test]
fn collapsed_table_borders_leave_no_fringe() {
    // 20.5px cells make every grid line land on a fractional position: without snapping,
    // each cell's border halves would blend with the next cell's at the shared line.
    let frame = render(
        "<table style='border-collapse:collapse;border-spacing:0'><tr>\
         <td style='width:20.5px;height:10px;background:#000;border:1px solid #00f'></td>\
         <td style='width:20.5px;height:10px;background:#f00;border:1px solid #00f'></td>\
         </tr></table>",
    );
    let colors = colors(&frame);
    assert!(colors.contains(&BLACK), "the first cell's background");
    assert!(colors.contains(&RED), "the second cell's background");
    assert!(
        colors.is_subset(&BTreeSet::from([BLACK, RED, BLUE, GREEN])),
        "a border edge blended into a fringe: {colors:?}"
    );
}

#[test]
fn a_sub_pixel_border_takes_one_device_pixel_of_layout_space() {
    // The cascade snaps a computed border width as a line width, so layout allocates the
    // width paint draws. Each box is 19px of content plus its border, and the blue float
    // starts after that: at 21 (CSS) with a 1px border, at 20 with the unsnapped 0.5px border,
    // whose ring paint still drew one device pixel wide.
    let boxes = "<div style='float:left;width:19px;height:10px;background:#000;\
                 border:0.5px solid #fff'></div>\
                 <div style='float:left;width:10px;height:10px;background:#00f'></div>";
    let frame = render_at(boxes, 40, 10);
    assert_eq!(px(&frame, 19, 5), BLACK, "the first box's background");
    assert_eq!(
        px(&frame, 20, 5),
        WHITE,
        "one CSS px (one device px) of border"
    );
    assert_eq!(px(&frame, 21, 5), BLUE, "the second box starts at 21");
    assert_eq!(colors(&frame), BTreeSet::from([BLACK, WHITE, BLUE, GREEN]));

    // At two device pixels per CSS px the same 0.5px border is already one device pixel of
    // layout space, so the second box starts at 20 CSS px (device 40).
    let frame = render_at_scale(boxes, 80, 20, 2.0);
    assert_eq!(px(&frame, 38, 10), BLACK, "the first box's background");
    assert_eq!(px(&frame, 39, 10), WHITE, "its right border");
    assert_eq!(
        px(&frame, 40, 10),
        BLUE,
        "the second box starts at device 40"
    );
    assert_eq!(colors(&frame), BTreeSet::from([BLACK, WHITE, BLUE, GREEN]));

    // A 1.7px border is one pixel at scale 1: the second box starts at 21, not at 22.
    let frame = render_at(
        "<div style='float:left;width:19px;height:10px;background:#000;\
         border:1.7px solid #fff'></div>\
         <div style='float:left;width:10px;height:10px;background:#00f'></div>",
        40,
        10,
    );
    assert_eq!(px(&frame, 19, 5), BLACK);
    assert_eq!(
        px(&frame, 20, 5),
        WHITE,
        "one CSS px (one device px) of border"
    );
    assert_eq!(px(&frame, 21, 5), BLUE, "the second box starts at 21");
    assert_eq!(colors(&frame), BTreeSet::from([BLACK, WHITE, BLUE, GREEN]));
}
