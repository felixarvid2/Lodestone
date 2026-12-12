//! End to end: `grid-lanes` containers in column lanes (CSS Grid 3 §4) through parse, cascade,
//! layout and paint, in particular `fit-tolerance` choosing the lane of an auto item and the
//! item alignment of the two axes (`flow-start` / `flow-end` included).

use lodestone::{AllowAll, Engine, EngineConfig, Frame, Url, ViewConfig};

fn render(body: &str, h: u32) -> Frame {
    let engine = Engine::new(EngineConfig::default());
    let mut view = engine.create_view(
        ViewConfig {
            width: 400,
            height: h,
            scale_factor: 1.0,
        },
        Box::new(AllowAll),
    );
    view.load_html(
        &format!("<!DOCTYPE html><body style='margin:0;background:#fff'>{body}"),
        Url::parse("https://example.test/").unwrap(),
    );
    view.render()
}

fn px(f: &Frame, x: u32, y: u32) -> [u8; 4] {
    let i = ((y * f.width + x) * 4) as usize;
    [f.rgba[i], f.rgba[i + 1], f.rgba[i + 2], f.rgba[i + 3]]
}

const RED: [u8; 3] = [255, 0, 0];
const BLUE: [u8; 3] = [0, 0, 255];

/// The (min x, max x, min y, max y) of the pixels of `rgb`.
fn bounds(f: &Frame, rgb: [u8; 3]) -> Option<(u32, u32, u32, u32)> {
    let mut out: Option<(u32, u32, u32, u32)> = None;
    for y in 0..f.height {
        for x in 0..f.width {
            if px(f, x, y)[..3] == rgb {
                let (x0, x1, y0, y1) = out.unwrap_or((x, x, y, y));
                out = Some((x0.min(x), x1.max(x), y0.min(y), y1.max(y)));
            }
        }
    }
    out
}

/// Three 100px lanes ending at 100, 70 and 40; the last item is 10px and red.
fn fourth(tolerance: &str) -> String {
    format!(
        "<div style='display:grid-lanes;grid-lanes-direction:column;{tolerance}\
         width:300px;grid-template-columns:repeat(3,100px)'>\
         <div style='height:100px'></div><div style='height:70px'></div>\
         <div style='height:40px'></div>\
         <div style='height:10px;background:#f00'></div></div>"
    )
}

#[test]
fn the_tolerance_ties_the_runs_within_it() {
    // With a 35px tolerance the 70 and 40 lanes tie (100 > 40 + 35), so the 70 lane wins.
    let f = render(&fourth("fit-tolerance:35px;"), 200);
    assert_eq!(bounds(&f, RED), Some((100, 199, 70, 79)));
    // A tolerance of 0 leaves only the lowest lane (40).
    let f = render(&fourth("fit-tolerance:0px;"), 200);
    assert_eq!(bounds(&f, RED), Some((200, 299, 40, 49)));
}

#[test]
fn normal_is_one_em_of_the_container_font() {
    // The initial value: 1em of the 16px font, so only the 40 lane ties (40 + 16 < 70).
    let f = render(&fourth(""), 200);
    assert_eq!(bounds(&f, RED), Some((200, 299, 40, 49)));
    // 1em of a 50px font ties the 70 lane too.
    let f = render(&fourth("font-size:50px;"), 200);
    assert_eq!(bounds(&f, RED), Some((100, 199, 70, 79)));
}

#[test]
fn infinite_places_the_items_strictly_in_order() {
    // Every lane ties: the items go into lanes 1, 2, 3 and then 1 again.
    let f = render(
        "<div style='display:grid-lanes;grid-lanes-direction:column;fit-tolerance:infinite;\
         width:300px;grid-template-columns:repeat(3,100px)'>\
         <div style='height:100px;background:#f00'></div>\
         <div style='height:10px'></div><div style='height:10px'></div>\
         <div style='height:10px;background:#00f'></div></div>",
        200,
    );
    assert_eq!(bounds(&f, RED), Some((0, 99, 0, 99)));
    assert_eq!(bounds(&f, BLUE), Some((0, 99, 100, 109)));
}

#[test]
fn justify_items_align_the_item_in_its_lane() {
    let body = |j: &str| {
        format!(
            "<div style='display:grid-lanes;grid-lanes-direction:column;width:300px;\
             grid-template-columns:repeat(3,100px);justify-items:{j}'>\
             <div style='width:20px;height:20px;background:#f00'></div></div>"
        )
    };
    assert_eq!(
        bounds(&render(&body("start"), 40), RED),
        Some((0, 19, 0, 19))
    );
    assert_eq!(
        bounds(&render(&body("center"), 40), RED),
        Some((40, 59, 0, 19))
    );
    assert_eq!(
        bounds(&render(&body("end"), 40), RED),
        Some((80, 99, 0, 19))
    );
}

#[test]
fn a_min_content_item_is_not_stretched() {
    // `width: min-content` is the width of the longest word, not the lane's, so `end` puts
    // the item's end at the lane's end while the item stays narrower than the lane.
    let body = "<div style='display:grid-lanes;grid-lanes-direction:column;width:200px;\
        grid-template-columns:repeat(2,100px);justify-items:end'>\
        <div style='width:min-content;height:20px;background:#f00'>mmmmmm</div></div>";
    let (x0, x1, _, _) = bounds(&render(body, 40), RED).expect("the item is painted");
    assert_eq!(x1, 99);
    assert!(x0 > 0, "the item fills the lane ({x0}..{x1})");
}

#[test]
fn flow_start_follows_the_fill_direction() {
    // Two 100px lanes in a 100px box stacked from the block end. The red item (lane 1, 40px)
    // is the last of its lane and 24px short of lane 2's last item (64px), so `flow-start`
    // (the block end) keeps it at the bottom while `flow-end` moves it up by 24px.
    let body = |a: &str| {
        format!(
            "<div style='display:grid-lanes;grid-lanes-direction:column fill-reverse;\
             width:200px;height:100px;grid-template-columns:repeat(2,100px);\
             row-gap:4px;align-items:{a}'>\
             <div style='height:40px;background:#f00'></div>\
             <div style='height:20px'></div><div style='height:40px'></div></div>"
        )
    };
    assert_eq!(
        bounds(&render(&body("flow-start"), 120), RED),
        Some((0, 99, 60, 99))
    );
    assert_eq!(
        bounds(&render(&body("flow-end"), 120), RED),
        Some((0, 99, 36, 75))
    );
    // `start` / `end` stay on their physical edge: the block start is the flow end.
    assert_eq!(
        bounds(&render(&body("start"), 120), RED),
        Some((0, 99, 36, 75))
    );
    assert_eq!(
        bounds(&render(&body("end"), 120), RED),
        Some((0, 99, 60, 99))
    );
}
