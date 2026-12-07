//! End to end: `background-attachment: scroll | fixed | local` (CSS Backgrounds 3 §3.4) on
//! gradient and `url()` layers, with the page and a scroll container scrolled.

use lodestone::{
    AllowAll, Engine, EngineConfig, Frame, InputEvent, NodeHandle, Url, View, ViewConfig,
};

const WHITE: [u8; 4] = [255, 255, 255, 255];
const RED: [u8; 4] = [255, 0, 0, 255];
const BLUE: [u8; 4] = [0, 0, 255, 255];

const R: &str = "linear-gradient(red,red)";
const B: &str = "linear-gradient(blue,blue)";

fn px(f: &Frame, x: u32, y: u32) -> [u8; 4] {
    let i = ((y * f.width + x) * 4) as usize;
    [f.rgba[i], f.rgba[i + 1], f.rgba[i + 2], f.rgba[i + 3]]
}

/// A 200x100 viewport showing `html`.
fn view(html: &str) -> View {
    view_sized(html, 100)
}

fn view_sized(html: &str, height: u32) -> View {
    let engine = Engine::new(EngineConfig::default());
    let mut v = engine.create_view(
        ViewConfig {
            width: 200,
            height,
            scale_factor: 1.0,
        },
        Box::new(AllowAll),
    );
    v.load_html(html, Url::parse("https://example.test/").unwrap());
    v.drain_events();
    v
}

fn scroll_page_to(v: &mut View, y: f32) {
    let by = y - v.scroll_y();
    v.send_input(InputEvent::WheelAt {
        x: 150.0,
        y: 50.0,
        delta_x: 0.0,
        delta_y: by,
    });
    assert_eq!(v.scroll_y(), y);
}

fn handle(v: &mut View, id: &str) -> NodeHandle {
    v.mutate(|e| e.element_by_id(id)).flatten().expect(id)
}

/// A 400px tall box on a white page, 100px wide at the left, with `style`.
fn tall(style: &str) -> String {
    format!(
        "<!DOCTYPE html><style>body{{margin:0}}#b{{width:100px;height:400px;{style}}}</style>\
         <div id=b></div>"
    )
}

/// A 20x20 tile at the bottom left of its positioning area.
const BOTTOM: &str = "0 100%/20px 20px no-repeat";

#[test]
fn fixed_layer_stays_put_while_the_page_scrolls() {
    let mut v = view(&tall(&format!("background:{R} {BOTTOM} fixed")));
    // The positioning area is the viewport: the tile is at its bottom, y 80..100.
    for y in [0.0, 50.0, 300.0] {
        scroll_page_to(&mut v, y);
        let f = v.render();
        assert_eq!(px(&f, 5, 90), RED, "scroll {y}");
        assert_eq!(px(&f, 19, 99), RED, "scroll {y}");
        assert_eq!(px(&f, 5, 79), WHITE, "scroll {y}");
        assert_eq!(px(&f, 20, 90), WHITE, "scroll {y}");
        // Clipped to the element's border box (100px wide).
        assert_eq!(px(&f, 150, 90), WHITE, "scroll {y}");
    }
}

#[test]
fn scroll_layer_moves_with_the_box() {
    let mut v = view(&tall(&format!("background:{R} {BOTTOM} scroll")));
    // The tile is at the bottom of the 400px box: y 380..400.
    let f = v.render();
    assert_eq!(px(&f, 5, 90), WHITE);
    scroll_page_to(&mut v, 300.0);
    let f = v.render();
    assert_eq!(px(&f, 5, 90), RED);
    assert_eq!(px(&f, 5, 79), WHITE);
}

#[test]
fn fixed_layer_is_clipped_to_the_background_clip_area() {
    // A 50px box at document y 120: the page scrolled to 100 shows it at y 20..70. The fixed
    // tile is at viewport (10, 10)..(30, 30): only the part inside the box paints.
    let mut v = view(&format!(
        "<!DOCTYPE html><style>body{{margin:0}}#s{{height:120px}}\
         #b{{margin-left:5px;width:50px;height:50px;\
         background:{R} 10px 10px/20px 20px no-repeat fixed}}#t{{height:400px}}</style>\
         <div id=s></div><div id=b></div><div id=t></div>"
    ));
    scroll_page_to(&mut v, 100.0);
    let f = v.render();
    assert_eq!(px(&f, 15, 25), RED);
    assert_eq!(px(&f, 29, 29), RED);
    // Above the box: inside the tile but outside the clip.
    assert_eq!(px(&f, 15, 15), WHITE);
    // Right of the box's 5..55 span.
    assert_eq!(px(&f, 60, 25), WHITE);
    // Scrolled less, the box is at y 60..110 and the tile (y 10..30) is outside it.
    scroll_page_to(&mut v, 60.0);
    let f = v.render();
    assert_eq!(px(&f, 15, 25), WHITE);
    assert_eq!(px(&f, 15, 70), WHITE);
}

#[test]
fn fixed_layer_in_a_list_and_the_shorthand() {
    // The red layer is fixed, the blue one (below it) scrolls with the box.
    let mut v = view(&tall(&format!(
        "background:{R} {BOTTOM} fixed,{B} 40px 100%/20px 20px no-repeat scroll"
    )));
    let f = v.render();
    assert_eq!(px(&f, 5, 90), RED);
    assert_eq!(px(&f, 45, 90), WHITE);
    scroll_page_to(&mut v, 300.0);
    let f = v.render();
    assert_eq!(px(&f, 5, 90), RED);
    assert_eq!(px(&f, 45, 90), BLUE);
    // The longhand list.
    let mut v = view(&tall(&format!(
        "background-image:{R},{B};background-repeat:no-repeat;\
         background-size:20px 20px;background-position:0 100%,40px 100%;\
         background-attachment:fixed,scroll"
    )));
    scroll_page_to(&mut v, 300.0);
    let f = v.render();
    assert_eq!(px(&f, 5, 90), RED);
    assert_eq!(px(&f, 45, 90), BLUE);
    // A shorter list repeats.
    let mut v = view(&tall(&format!(
        "background-image:{R},{B};background-repeat:no-repeat;\
         background-size:20px 20px;background-position:0 100%,40px 100%;\
         background-attachment:fixed"
    )));
    scroll_page_to(&mut v, 100.0);
    let f = v.render();
    assert_eq!(px(&f, 5, 90), RED);
    assert_eq!(px(&f, 45, 90), BLUE);
}

#[test]
fn fixed_layer_repeats_over_the_viewport() {
    // 50px tiles from the viewport's origin: the page scrolled by 10 still shows the tiles at
    // multiples of 50 on screen.
    let mut v = view(&tall(
        "background:linear-gradient(to right,red 50%,blue 50%) 0 0/50px 50px repeat fixed",
    ));
    scroll_page_to(&mut v, 10.0);
    let f = v.render();
    assert_eq!(px(&f, 10, 10), RED);
    assert_eq!(px(&f, 30, 10), BLUE);
    assert_eq!(px(&f, 60, 60), RED);
    assert_eq!(px(&f, 80, 60), BLUE);
}

#[test]
fn fixed_layer_behaves_like_scroll_inside_a_transformed_ancestor() {
    let mut v = view(&format!(
        "<!DOCTYPE html><style>body{{margin:0}}#w{{transform:translate(0,0)}}\
         #b{{width:100px;height:400px;background:{R} {BOTTOM} fixed}}</style>\
         <div id=w><div id=b></div></div>"
    ));
    // The tile is at the bottom of the box (y 380..400), not of the viewport.
    let f = v.render();
    assert_eq!(px(&f, 5, 90), WHITE);
    scroll_page_to(&mut v, 300.0);
    let f = v.render();
    assert_eq!(px(&f, 5, 90), RED);
    // The same on the transformed box itself.
    let mut v = view(&tall(&format!(
        "transform:translate(0,0);background:{R} {BOTTOM} fixed"
    )));
    let f = v.render();
    assert_eq!(px(&f, 5, 90), WHITE);
    scroll_page_to(&mut v, 300.0);
    let f = v.render();
    assert_eq!(px(&f, 5, 90), RED);
}

#[test]
fn fixed_root_background_covers_the_canvas_and_stays() {
    let mut v = view(&format!(
        "<!DOCTYPE html><style>html{{background:{R} {BOTTOM} fixed}}body{{margin:0;height:500px}}\
         </style>"
    ));
    for y in [0.0, 200.0] {
        scroll_page_to(&mut v, y);
        let f = v.render();
        assert_eq!(px(&f, 5, 90), RED, "scroll {y}");
        assert_eq!(px(&f, 5, 70), WHITE, "scroll {y}");
        assert_eq!(px(&f, 100, 90), WHITE, "scroll {y}");
    }
}

fn container(style: &str) -> String {
    format!(
        "<!DOCTYPE html><style>body{{margin:0}}\
         #b{{width:100px;height:100px;overflow:auto;{style}}}#c{{height:300px}}</style>\
         <div id=b><div id=c></div></div>"
    )
}

#[test]
fn local_layer_scrolls_with_the_content_of_a_container() {
    let mut v = view(&container(&format!(
        "background:{R} 0 0/20px 20px no-repeat local,{B} {BOTTOM} local"
    )));
    let b = handle(&mut v, "b");
    let f = v.render();
    assert_eq!(px(&f, 5, 5), RED);
    assert_eq!(
        px(&f, 5, 90),
        WHITE,
        "the blue tile is at the end of the content"
    );
    assert_eq!(v.set_scroll_offset_of(b, 0.0, 200.0), Some((0.0, 200.0)));
    let f = v.render();
    assert_eq!(px(&f, 5, 5), WHITE);
    assert_eq!(px(&f, 5, 90), BLUE);
    assert_eq!(px(&f, 5, 79), WHITE);
    // Ten px down: the red tile (y 0..20) has moved up to -10..10.
    v.set_scroll_offset_of(b, 0.0, 10.0);
    let f = v.render();
    assert_eq!(px(&f, 5, 5), RED);
    assert_eq!(px(&f, 5, 12), WHITE);
}

#[test]
fn scroll_layer_stays_with_the_box_of_a_container() {
    let mut v = view(&container(&format!(
        "background:{R} 0 0/20px 20px no-repeat scroll,{B} {BOTTOM}"
    )));
    let b = handle(&mut v, "b");
    v.set_scroll_offset_of(b, 0.0, 200.0);
    let f = v.render();
    assert_eq!(px(&f, 5, 5), RED);
    assert_eq!(px(&f, 5, 90), BLUE);
}

#[test]
fn local_layer_repeats_over_the_scrollable_area() {
    // 100px tiles of red over blue in the 300px tall content: the tile edge scrolls.
    let mut v = view(&container(
        "background:linear-gradient(red 50px,blue 50px) 0 0/100px 100px repeat local",
    ));
    let b = handle(&mut v, "b");
    v.set_scroll_offset_of(b, 0.0, 25.0);
    let f = v.render();
    assert_eq!(px(&f, 5, 10), RED);
    assert_eq!(px(&f, 5, 30), BLUE);
    assert_eq!(px(&f, 5, 80), RED);
}

#[test]
fn local_layer_is_a_scroll_layer_without_a_scroll_container() {
    let mut v = view(&format!(
        "<!DOCTYPE html><style>body{{margin:0}}#b{{width:100px;height:100px;\
         background:{R} {BOTTOM} local}}</style><div id=b></div><div style='height:400px'></div>"
    ));
    let f = v.render();
    assert_eq!(px(&f, 5, 90), RED);
    scroll_page_to(&mut v, 50.0);
    let f = v.render();
    assert_eq!(px(&f, 5, 40), RED);
    assert_eq!(px(&f, 5, 90), WHITE);
}

#[test]
fn local_layer_origin_boxes_follow_the_scrollable_area() {
    // With a 10px padding and a 5px border the scrollable area is the padding box extended to
    // the content (and its end padding): `border-box` origin adds the border, `content-box`
    // removes the padding. Bottom of the area at scroll offset 0 is below the box; scroll to
    // the end to see it.
    // The tile's rows once scrolled to the end (the area ends 10px below the content, which
    // ends at the padding box's bottom edge, y 115): padding-box 95..115, border-box
    // 100..120 (the border paints over its last 5 rows), content-box 85..105.
    for (origin, top) in [
        ("padding-box", 95),
        ("border-box", 100),
        ("content-box", 85),
    ] {
        let mut v = view_sized(
            &format!(
                "<!DOCTYPE html><style>body{{margin:0}}\
             #b{{box-sizing:border-box;width:120px;height:120px;border:5px solid #fff;\
             padding:10px;overflow:auto;background:{R} {BOTTOM} local;\
             background-origin:{origin};background-clip:border-box}}\
             #c{{height:300px}}</style><div id=b><div id=c></div></div>"
            ),
            150,
        );
        let b = handle(&mut v, "b");
        assert_eq!(v.set_scroll_offset_of(b, 0.0, 1e6), Some((0.0, 210.0)));
        let f = v.render();
        assert_eq!(px(&f, 15, top + 5), RED, "{origin}");
        assert_eq!(px(&f, 15, top - 1), WHITE, "{origin}");
    }
}

#[test]
fn fixed_url_image_stays_put() {
    let png = {
        let mut out = Vec::new();
        {
            let mut enc = png::Encoder::new(&mut out, 20, 20);
            enc.set_color(png::ColorType::Rgba);
            enc.set_depth(png::BitDepth::Eight);
            let mut w = enc.write_header().unwrap();
            let data: Vec<u8> = (0..400).flat_map(|_| RED).collect();
            w.write_image_data(&data).unwrap();
        }
        out
    };
    let b64 = {
        const T: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
        let mut s = String::new();
        for chunk in png.chunks(3) {
            let n = (u32::from(chunk[0]) << 16)
                | (u32::from(*chunk.get(1).unwrap_or(&0)) << 8)
                | u32::from(*chunk.get(2).unwrap_or(&0));
            for i in 0..4 {
                if i <= chunk.len() {
                    s.push(T[(n >> (18 - 6 * i) & 63) as usize] as char);
                } else {
                    s.push('=');
                }
            }
        }
        s
    };
    let mut v = view(&tall(&format!(
        "background:url(\"data:image/png;base64,{b64}\") {BOTTOM} fixed"
    )));
    for y in [0.0, 120.0] {
        scroll_page_to(&mut v, y);
        let f = v.render();
        assert_eq!(px(&f, 5, 90), RED, "scroll {y}");
        assert_eq!(px(&f, 5, 79), WHITE, "scroll {y}");
    }
}

#[test]
fn invalid_attachment_values_are_ignored() {
    // An invalid declaration is dropped: the earlier valid `fixed` stays.
    for bad in [
        "background-attachment:sticky",
        "background-attachment:fixed local",
        "background-attachment:fixed,",
        "background-attachment:1px",
    ] {
        let mut v = view(&tall(&format!(
            "background:{R} {BOTTOM};background-attachment:fixed;{bad}"
        )));
        // Fixed to the viewport: at the bottom of it (not of the box) at any scroll.
        let f = v.render();
        assert_eq!(px(&f, 5, 90), RED, "{bad}");
        scroll_page_to(&mut v, 100.0);
        let f = v.render();
        assert_eq!(px(&f, 5, 90), RED, "{bad}");
    }
}
