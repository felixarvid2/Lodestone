//! End to end: page zoom (`View::set_zoom`): reflow at the effective scale, `@media`, scroll
//! position, hit testing, clamping and combination with resize and `srcset`.

use std::time::Instant;

use lodestone::{AllowAll, Engine, EngineConfig, Frame, InputEvent, Url, View, ViewConfig};

fn make(w: u32, h: u32, scale: f32, html: &str) -> (Engine, View) {
    let engine = Engine::new(EngineConfig::default());
    let mut v = engine.create_view(
        ViewConfig {
            width: w,
            height: h,
            scale_factor: scale,
        },
        Box::new(AllowAll),
    );
    v.load_html(html, Url::parse("https://example.test/").unwrap());
    (engine, v)
}

fn px(f: &Frame, x: u32, y: u32) -> [u8; 4] {
    let i = ((y * f.width + x) * 4) as usize;
    [f.rgba[i], f.rgba[i + 1], f.rgba[i + 2], f.rgba[i + 3]]
}

const RED: [u8; 4] = [255, 0, 0, 255];
const GREEN: [u8; 4] = [0, 255, 0, 255];
const BLUE: [u8; 4] = [0, 0, 255, 255];

/// Width in device pixels of the red run on row `y`.
fn red_width(f: &Frame, y: u32) -> u32 {
    (0..f.width).take_while(|&x| px(f, x, y) == RED).count() as u32
}

#[test]
fn zoom_scales_boxes_and_halves_the_css_viewport() {
    let html = "<!DOCTYPE html><style>body{margin:0}div{width:100px;height:20px;background:#f00}\
        #w{background:#00f;width:10px}@media (min-width:300px){#w{background:#0f0}}</style>\
        <div></div><div id=w></div>";
    let (_e, mut v) = make(400, 300, 1.0, html);
    let f = v.render();
    assert_eq!(red_width(&f, 5), 100);
    assert_eq!(px(&f, 2, 25), GREEN, "400 CSS px >= 300");
    v.set_zoom(2.0);
    assert_eq!(v.zoom(), 2.0);
    assert_eq!(v.effective_scale(), 2.0);
    let f = v.render();
    assert_eq!(red_width(&f, 5), 200);
    // 400 device px / 2 = 200 CSS px: the media rule no longer applies.
    assert_eq!(px(&f, 2, 45), BLUE);
    v.set_zoom(1.0);
    assert_eq!(px(&v.render(), 2, 25), GREEN);
    // The embedder's viewport is unchanged by zoom.
    assert_eq!(v.viewport().scale_factor, 1.0);
}

#[test]
fn zoom_applies_to_vw_and_resolution() {
    let html = "<!DOCTYPE html><style>body{margin:0}div{width:50vw;height:20px;background:#f00}\
        p{margin:0;height:20px;background:#00f}\
        @media (min-resolution:2dppx){p{background:#0f0}}</style><div></div><p></p>";
    let (_e, mut v) = make(400, 300, 1.0, html);
    let f = v.render();
    assert_eq!(red_width(&f, 5), 200);
    assert_eq!(px(&f, 2, 25), BLUE);
    v.set_zoom(2.0);
    let f = v.render();
    // 50vw of 200 CSS px = 100 CSS px = 200 device px: vw tracks the zoomed viewport.
    assert_eq!(red_width(&f, 5), 200);
    assert_eq!(px(&f, 2, 45), GREEN);
}

#[test]
fn clamp_and_non_finite() {
    let (_e, mut v) = make(400, 300, 1.0, "<p>x</p>");
    assert_eq!(v.zoom(), 1.0);
    v.set_zoom(100.0);
    assert_eq!(v.zoom(), 5.0);
    v.set_zoom(0.0);
    assert_eq!(v.zoom(), 0.25);
    v.set_zoom(-3.0);
    assert_eq!(v.zoom(), 0.25);
    v.set_zoom(1.5);
    for bad in [f32::NAN, f32::INFINITY, f32::NEG_INFINITY] {
        v.set_zoom(bad);
        assert_eq!(v.zoom(), 1.5);
    }
}

#[test]
fn scroll_position_keeps_its_fraction() {
    let html = "<!DOCTYPE html><style>body{margin:0}div{width:100%;aspect-ratio:2/1}</style>\
        <div></div><div></div><div></div><div></div>";
    let (_e, mut v) = make(400, 200, 1.0, html);
    assert_eq!(v.document_height(), 800.0);
    v.send_input(InputEvent::Wheel { delta_y: 300.0 });
    assert_eq!(v.scroll_y(), 300.0);
    v.set_zoom(2.0);
    // 200 CSS px wide: each box is 100 tall, the document 400; 300/800 of it is 150.
    assert_eq!(v.document_height(), 400.0);
    assert!((v.scroll_y() - 150.0).abs() < 0.01, "{}", v.scroll_y());
    v.set_zoom(1.0);
    assert!((v.scroll_y() - 300.0).abs() < 0.01, "{}", v.scroll_y());
    // At the end of the page it stays at the end (clamped).
    v.send_input(InputEvent::Wheel { delta_y: 10_000.0 });
    v.set_zoom(3.0);
    // The viewport is 200 / 3 CSS px tall now.
    let max = (v.document_height() - 200.0 / 3.0).max(0.0);
    assert!(v.scroll_y() <= max + 0.01);
    assert!(v.scroll_y() >= 0.0);
}

#[test]
fn container_offsets_are_kept_in_css_px_and_clamped() {
    // The container is 100 CSS px tall at every zoom; its content is 200 red then 200 blue.
    let html = "<!DOCTYPE html><style>body{margin:0}#s{width:150px;height:100px;overflow:auto}\
        #r{height:200px;background:#f00}#b{height:200px;background:#00f}</style>\
        <div id=s><div id=r></div><div id=b></div></div>";
    let (_e, mut v) = make(400, 300, 1.0, html);
    v.send_input(InputEvent::WheelAt {
        x: 10.0,
        y: 10.0,
        delta_x: 0.0,
        delta_y: 150.0,
    });
    assert_eq!(v.scroll_y(), 0.0);
    // Offset 150: rows 0..50 red, 50..100 blue.
    let f = v.render();
    assert_eq!(px(&f, 10, 25), RED);
    assert_eq!(px(&f, 10, 75), BLUE);
    v.set_zoom(2.0);
    // Same CSS offset at twice the scale: red for 100 device rows, then blue.
    let f = v.render();
    assert_eq!(px(&f, 10, 50), RED);
    assert_eq!(px(&f, 10, 150), BLUE);
}

#[test]
fn clicks_hit_the_zoomed_element() {
    let html = "<!DOCTYPE html><style>body{margin:0}#a{width:100px;height:100px}\
        #b{width:100px;height:100px}</style><div id=a></div><div id=b></div>";
    let (_e, mut v) = make(400, 300, 1.0, html);
    assert_eq!(v.hit_test(50.0, 150.0).unwrap().id.as_deref(), Some("b"));
    v.set_zoom(2.0);
    // Coordinates are CSS px of the zoomed layout: device (100, 280) is CSS (50, 140).
    assert_eq!(v.hit_test(50.0, 140.0).unwrap().id.as_deref(), Some("b"));
    assert_eq!(v.hit_test(50.0, 90.0).unwrap().id.as_deref(), Some("a"));
    // The viewport is now 200x150 CSS px.
    assert!(v.hit_test(250.0, 10.0).is_none());
    assert!(v.hit_test(10.0, 160.0).is_none());
}

#[test]
fn zoom_survives_resize_and_combines_with_scale_factor() {
    let html = "<!DOCTYPE html><style>body{margin:0}div{width:100px;height:20px;background:#f00}\
        </style><div></div>";
    let (_e, mut v) = make(400, 300, 1.0, html);
    v.set_zoom(2.0);
    v.resize(ViewConfig {
        width: 800,
        height: 600,
        scale_factor: 1.5,
    });
    assert_eq!(v.zoom(), 2.0);
    assert_eq!(v.effective_scale(), 3.0);
    assert_eq!(v.viewport().scale_factor, 1.5);
    assert_eq!(red_width(&v.render(), 5), 300);
    v.resize(ViewConfig {
        width: 800,
        height: 600,
        scale_factor: 1.0,
    });
    assert_eq!(red_width(&v.render(), 5), 200);
}

fn png(w: u32, c: [u8; 4]) -> Vec<u8> {
    let mut out = Vec::new();
    {
        let mut enc = png::Encoder::new(&mut out, w, w);
        enc.set_color(png::ColorType::Rgba);
        enc.set_depth(png::BitDepth::Eight);
        let mut wr = enc.write_header().unwrap();
        let data: Vec<u8> = (0..w * w).flat_map(|_| c).collect();
        wr.write_image_data(&data).unwrap();
    }
    out
}

fn base64(data: &[u8]) -> String {
    const T: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut s = String::new();
    for chunk in data.chunks(3) {
        let n = (u32::from(chunk[0]) << 16)
            | (u32::from(*chunk.get(1).unwrap_or(&0)) << 8)
            | u32::from(*chunk.get(2).unwrap_or(&0));
        for i in 0..4 {
            s.push(if i <= chunk.len() {
                T[(n >> (18 - 6 * i) & 63) as usize] as char
            } else {
                '='
            });
        }
    }
    s
}

#[test]
fn srcset_is_reselected_on_zoom() {
    let url = |w, c| format!("data:image/png;base64,{}", base64(&png(w, c)));
    let html = format!(
        "<!DOCTYPE html><style>body{{margin:0}}img{{display:block}}</style>\
         <img srcset=\"{} 1x, {} 2x\">",
        url(10, RED),
        url(40, GREEN)
    );
    let (_e, mut v) = make(400, 300, 1.0, &html);
    assert_eq!(px(&v.render(), 2, 2), RED);
    v.set_zoom(2.0);
    let t = Instant::now();
    let mut f = v.render();
    while px(&f, 2, 2) != GREEN && t.elapsed().as_secs() < 5 {
        v.pump(Instant::now());
        f = v.render();
    }
    assert_eq!(px(&f, 2, 2), GREEN);
    // The 40 px image at 2x density is 20 CSS px = 40 device px at zoom 2.
    assert_eq!(px(&f, 39, 2), GREEN);
    assert_ne!(px(&f, 41, 2), GREEN);
}

#[test]
fn reading_reflow_uses_responsive_rules_and_keeps_user_zoom() {
    let (_, mut view) = make(
        800,
        600,
        1.,
        r#"<!doctype html><style>
      body {margin:0} h1 {margin:0; font-size:42px}
      .cover {position:absolute; top:0; left:0; width:350px; height:100px;
        background:navy; transform:rotate(3deg)}
      @media(max-width:750px) { .cover {display:none} }
      </style><h1>Read this heading</h1><div class="cover"></div>"#,
    );
    assert_eq!(view.hit_test(70., 20.).unwrap().tag, "div");
    assert!(view.fit_reading());
    assert_eq!(view.zoom(), 1.1);
    assert_eq!(view.hit_test(70., 20.).unwrap().tag, "h1");
    assert!(!view.fit_reading());
    view.set_zoom(0.9);
    assert!(!view.fit_reading());
    assert_eq!(view.zoom(), 0.9);
}

#[test]
fn reading_reflow_does_not_hide_text_or_remove_controls() {
    for (attr, rule) in [
        ("", ""),
        ("", "h1{display:none}"),
        ("role=button", "div{display:none}"),
        ("tabindex=0", "div{display:none}"),
    ] {
        let (_, mut view) = make(
            800,
            600,
            1.,
            &format!(
                r#"<!doctype html><style>
        body,h1{{margin:0}} h1{{font-size:42px}}
        div{{position:absolute;inset:0;background:red;transform:translateX(1px)}}
        @media(max-width:750px){{{rule}}}</style><h1>Readable words</h1><div {attr}></div>"#
            ),
        );
        assert!(!view.fit_reading());
        assert_eq!(view.zoom(), 1.);
    }
}

#[test]
fn reading_reflow_preserves_the_label_and_exposes_the_heading() {
    let (_, mut view) = make(
        800,
        600,
        1.,
        r#"<!doctype html><style>
      body,h1 {margin:0} header {height:25px} img,h1 {font-size:44px;line-height:50px}
      @media(max-width:600px) {header {height:100px}}
      </style><header><img alt="Missing label"></header><h1>Another heading</h1>"#,
    );
    assert!(view.fit_reading());
    assert_eq!(view.zoom(), 1.5);
    assert_eq!(view.hit_test(50., 20.).unwrap().tag, "img");
    assert_eq!(view.hit_test(50., 120.).unwrap().tag, "h1");
}

#[test]
fn responsive_menu_tracks_zoom_and_container_breakpoints() {
    let (_, mut v) = make(480, 200, 1., "<!doctype html><style>
        body{margin:0}main{display:grid;grid-template-columns:1fr}
        section{container-type:inline-size;display:flex}
        nav{height:20px;background:red;width:clamp(80px,calc(50% - 10px),180px)}
        @media (display-mode:browser) and (update:fast) and (prefers-reduced-transparency:no-preference) {
            @container (width < 300px) { nav{background:blue} }
        }</style><main><section><nav></nav></section></main>");
    assert_eq!(red_width(&v.render(), 4), 180);
    v.set_zoom(2.);
    let small = v.render();
    assert_eq!(px(&small, 219, 4), BLUE);
    assert_eq!(px(&small, 220, 4), [255; 4]);
    v.set_zoom(1.);
    assert_eq!(red_width(&v.render(), 4), 180);
}

#[test]
fn product_image_keeps_space_and_clamped_title_leaves_action_reachable() {
    let (_, mut v) = make(480,300,1., "<!doctype html><style>
        body{margin:0}article{display:flex}aside{align-self:start;width:80px;aspect-ratio:2/1;background:red;flex:none}
        main{display:grid;grid-template-columns:minmax(0,1fr);flex:1;min-width:0}
        header{font:16px/20px monospace;line-clamp:2;overflow:hidden}
        a{display:block;width:fit-content;background:blue;height:20px}
        </style><article><aside></aside><main><header>one two three four five six seven eight nine ten eleven twelve thirteen fourteen fifteen</header><a id=buy>Buy</a></main></article>");
    for zoom in [1., 2.] {
        v.set_zoom(zoom);
        let frame = v.render();
        assert_eq!(px(&frame, 10, (39. * zoom) as u32), RED);
        assert_ne!(px(&frame, 10, (41. * zoom) as u32), RED);
        assert_eq!(v.hit_test(84., 50.).unwrap().id.as_deref(), Some("buy"));
        assert_ne!(v.hit_test(155., 50.).unwrap().id.as_deref(), Some("buy"));
    }
}
