//! End to end scroll-driven animations: `animation-timeline: scroll(...)`, named
//! `scroll-timeline` and an inactive timeline.

use lodestone::{AllowAll, Engine, EngineConfig, Frame, Url, View, ViewConfig};

fn view(html: &str) -> View {
    let engine = Engine::new(EngineConfig::default());
    let mut view = engine.create_view(
        ViewConfig {
            width: 200,
            height: 200,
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

fn near(a: [u8; 4], b: [u8; 4], tol: i32) -> bool {
    a.iter()
        .zip(b)
        .all(|(&x, y)| (i32::from(x) - i32::from(y)).abs() <= tol)
}

const WHITE: [u8; 4] = [255, 255, 255, 255];
const RED: [u8; 4] = [255, 0, 0, 255];
const BLUE: [u8; 4] = [0, 0, 255, 255];

#[test]
fn scroll_root_timeline_drives_opacity_from_zero_to_one() {
    let html = "<!DOCTYPE html><style>\
        html,body{margin:0;background:#fff} body{height:600px}\
        @keyframes fade { from { opacity: 0 } to { opacity: 1 } }\
        #box{position:fixed;left:0;top:0;width:100px;height:100px;background:red;\
             opacity:.5;animation:fade linear;animation-timeline:scroll(root)}\
        </style><div id=box></div>";
    let mut v = view(html);
    let f = v.render();
    assert!(near(px(&f, 50, 50), WHITE, 3), "{:?}", px(&f, 50, 50));

    v.scroll_page_to(200.0);
    let f = v.render();
    let mid = px(&f, 50, 50);
    assert!(
        mid[0] > 240 && (110..=145).contains(&mid[1]) && (110..=145).contains(&mid[2]),
        "{mid:?}"
    );

    v.scroll_page_to(400.0);
    let f = v.render();
    assert!(near(px(&f, 50, 50), RED, 3), "{:?}", px(&f, 50, 50));
}

#[test]
fn inactive_timeline_leaves_the_base_style() {
    let html = "<!DOCTYPE html><style>\
        html,body{margin:0;background:#fff} body{height:600px}\
        @keyframes fade { from { opacity: 0 } to { opacity: 1 } }\
        #box{position:fixed;left:0;top:0;width:100px;height:100px;background:red;\
             animation:fade linear;animation-timeline:none}\
        </style><div id=box></div>";
    let mut v = view(html);
    for y in [0.0, 200.0, 400.0] {
        v.scroll_page_to(y);
        let f = v.render();
        assert!(
            near(px(&f, 50, 50), RED, 3),
            "offset {y}: {:?}",
            px(&f, 50, 50)
        );
    }
}

#[test]
fn named_scroll_timeline_on_a_scroll_container_updates_on_scroll() {
    let html = "<!DOCTYPE html><style>\
        html,body{margin:0;background:#fff}\
        @keyframes swap { from { background-color: rgb(0,0,255) } to { background-color: rgb(255,0,0) } }\
        #s{width:100px;height:100px;overflow:auto;scroll-timeline-name:--t;\
           scroll-timeline-axis:y;animation:swap linear;animation-timeline:--t}\
        #content{height:300px}\
        </style><div id=s><div id=content></div></div>";
    let mut v = view(html);
    let s = v
        .mutate(|e| e.element_by_id("s"))
        .flatten()
        .expect("scroller handle");
    let f = v.render();
    assert!(near(px(&f, 50, 50), BLUE, 3), "{:?}", px(&f, 50, 50));

    assert_eq!(v.set_scroll_offset_of(s, 0.0, 100.0), Some((0.0, 100.0)));
    let f = v.render();
    let mid = px(&f, 50, 50);
    assert!(
        (110..=145).contains(&mid[0]) && mid[1] < 10 && (110..=145).contains(&mid[2]),
        "{mid:?}"
    );

    v.set_scroll_offset_of(s, 0.0, 200.0);
    let f = v.render();
    assert!(near(px(&f, 50, 50), RED, 3), "{:?}", px(&f, 50, 50));
}

fn assert_tint(f: &Frame, x: u32, y: u32, progress: f32) {
    let p = px(f, x, y);
    let r = (255.0 * progress).round() as i32;
    let b = (255.0 * (1.0 - progress)).round() as i32;
    assert!(
        (i32::from(p[0]) - r).abs() <= 8
            && i32::from(p[1]) <= 8
            && (i32::from(p[2]) - b).abs() <= 8
            && p[3] == 255,
        "progress {progress} at ({x}, {y}): {p:?}"
    );
}

fn view_page(range: &str) -> String {
    format!(
        "<!DOCTYPE html><style>\
         html,body{{margin:0;background:#fff}} body{{height:700px}}\
         @keyframes tint{{from{{background-color:rgb(0,0,255)}} to{{background-color:rgb(255,0,0)}}}}\
         #box{{position:absolute;left:0;top:300px;width:100px;height:100px;background:green;\
         animation:tint linear;animation-timeline:view(y);animation-range:{range}}}\
         </style><div id=box></div>"
    )
}

/// A view-timeline range name and the points sampled in it.
type RangeCase<'a> = (&'a str, &'a [(f32, f32, u32, u32)]);

#[test]
fn view_timeline_ranges_drive_the_animation_from_subject_position() {
    // Viewport 200px high; the subject is at document y 300..400 and the page scrolls to 500.
    // cover 100..400, entry 100..200, contain 200..300, exit 300..400.
    let cases: [RangeCase; 4] = [
        (
            "cover",
            &[
                (175.0, 0.25, 50, 150),
                (250.0, 0.5, 50, 75),
                (300.0, 2.0 / 3.0, 50, 25),
            ],
        ),
        (
            "entry",
            &[
                (125.0, 0.25, 50, 185),
                (150.0, 0.5, 50, 175),
                (200.0, 1.0, 50, 150),
            ],
        ),
        (
            "contain",
            &[
                (200.0, 0.0, 50, 150),
                (250.0, 0.5, 50, 75),
                (300.0, 1.0, 50, 25),
            ],
        ),
        (
            "exit",
            &[
                (300.0, 0.0, 50, 25),
                (340.0, 0.4, 50, 25),
                (380.0, 0.8, 50, 10),
            ],
        ),
    ];
    for (range, points) in cases {
        let mut v = view(&view_page(range));
        for &(offset, progress, x, y) in points {
            v.scroll_page_to(offset);
            let f = v.render();
            assert_tint(&f, x, y, progress);
        }
    }
}

#[test]
fn inactive_view_timeline_leaves_the_base_style() {
    // The document does not scroll, so the view timeline has no scroll range.
    let html = "<!DOCTYPE html><style>\
        html,body{margin:0;background:#fff} body{height:200px}\
        @keyframes tint{from{background-color:rgb(0,0,255)} to{background-color:rgb(255,0,0)}}\
        #box{position:absolute;left:0;top:50px;width:100px;height:100px;background:rgb(0,128,0);\
        animation:tint linear;animation-timeline:view()}\
        </style><div id=box></div>";
    let mut v = view(html);
    let f = v.render();
    let p = px(&f, 50, 100);
    assert!(
        p[1] > 100 && p[0] < 20 && p[2] < 20,
        "base style expected: {p:?}"
    );
}

#[test]
fn named_view_timeline_on_an_inner_scroller_follows_the_subject() {
    let html = "<!DOCTYPE html><style>\
        html,body{margin:0;background:#fff}\
        @keyframes tint{from{background-color:rgb(0,0,255)} to{background-color:rgb(255,0,0)}}\
        #s{width:100px;height:100px;overflow:auto}\
        #box{width:100px;height:50px;background:green;view-timeline-name:--v;\
        view-timeline-axis:y;animation:tint linear;animation-timeline:--v;animation-range:cover}\
        </style><div id=s><div style=\"height:100px\"></div><div id=box></div>\
        <div style=\"height:300px\"></div></div>";
    let mut v = view(html);
    let s = v
        .mutate(|e| e.element_by_id("s"))
        .flatten()
        .expect("scroller handle");
    // Subject at content y 100..150 in a 100px port: cover is scroll 0..150.
    assert_eq!(v.set_scroll_offset_of(s, 0.0, 75.0), Some((0.0, 75.0)));
    let f = v.render();
    assert_tint(&f, 50, 40, 0.5);
    v.set_scroll_offset_of(s, 0.0, 100.0);
    let f = v.render();
    assert_tint(&f, 50, 25, 100.0 / 150.0);
}
