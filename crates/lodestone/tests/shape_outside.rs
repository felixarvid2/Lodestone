//! End to end: text wraps around a `shape-outside: circle()` float (CSS Shapes 1 §3), checked
//! on painted pixels: ink stays out of the circle and can sit inside the float's margin box
//! outside the circle, and the text returns to the left edge below the float.

use lodestone::{AllowAll, Engine, EngineConfig, Frame, Url, View, ViewConfig};

fn render(html: &str) -> Frame {
    let engine = Engine::new(EngineConfig::default());
    let mut view: View = engine.create_view(
        ViewConfig {
            width: 300,
            height: 160,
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

const WHITE: [u8; 4] = [255, 255, 255, 255];

fn has_ink(f: &Frame, (x0, x1): (u32, u32), (y0, y1): (u32, u32)) -> bool {
    (y0..y1).any(|y| (x0..x1).any(|x| px(f, x, y) != WHITE))
}

fn solid_white(f: &Frame, (x0, x1): (u32, u32), (y0, y1): (u32, u32)) -> bool {
    (y0..y1).all(|y| (x0..x1).all(|x| px(f, x, y) == WHITE))
}

const TEXT: &str = "HH HH HH HH HH HH HH HH HH HH HH HH HH HH HH HH HH HH HH HH HH HH HH HH \
                    HH HH HH HH HH HH HH HH HH HH HH HH HH HH HH HH HH HH HH HH HH HH HH HH \
                    HH HH HH HH HH HH HH HH HH HH HH HH HH HH HH HH HH HH HH HH HH HH HH HH \
                    HH HH HH HH HH HH HH HH HH HH HH HH HH HH HH HH HH HH HH HH HH HH HH HH \
                    HH HH HH HH HH HH HH HH HH HH HH HH HH HH HH HH HH HH HH HH HH HH HH HH \
                    HH HH HH HH HH HH HH HH HH HH HH HH HH HH HH HH HH HH HH HH HH HH HH HH";

#[test]
fn text_wraps_around_a_circle_shape_and_stays_out_of_it() {
    // A 200 x 100 float; a 50px-radius circle centred at (100, 50). The circle reaches x = 150
    // at y = 50, so lines beside the middle of the float start at 150, inside the float's
    // 200px margin box.
    let html = format!(
        "<!DOCTYPE html><style>body{{margin:0;background:#fff}}\
         p{{margin:0;font-size:16px;line-height:20px}}\
         .f{{float:left;width:200px;height:100px;\
         shape-outside:circle(50px at 100px 50px)}}</style>\
         <div class=f></div><p>{TEXT}</p>"
    );
    let f = render(&html);
    // No ink inside the circle (and to its left): lines start at its right edge.
    assert!(solid_white(&f, (0, 55), (0, 100)), "ink left of the circle");
    assert!(
        solid_white(&f, (55, 139), (0, 100)),
        "ink inside the circle"
    );
    // Ink sits in the float's margin box outside the circle (x 150 .. 200 at y 20 .. 60).
    assert!(
        has_ink(&f, (150, 200), (20, 60)),
        "text did not use the space beside the circle"
    );
    // Below the float the lines return to the left edge.
    assert!(has_ink(&f, (0, 100), (100, 140)), "text below the float");
}

#[test]
fn text_wraps_around_a_polygon_shape_and_stays_out_of_it() {
    // A 200 x 100 float; a triangle (0,0) (200,50) (0,100) reaches x = 200 at y = 50.
    let html = format!(
        "<!DOCTYPE html><style>body{{margin:0;background:#fff}}\
         p{{margin:0;font-size:16px;line-height:20px}}\
         .f{{float:left;width:200px;height:100px;\
         shape-outside:polygon(0 0, 200px 50px, 0 100px)}}</style>\
         <div class=f></div><p>{TEXT}</p>"
    );
    let f = render(&html);
    // No ink inside the triangle around its widest part.
    assert!(
        solid_white(&f, (0, 100), (40, 60)),
        "ink inside the triangle"
    );
    // Ink sits in the float's margin box beside the triangle (x 100 .. 200 at y 0 .. 20).
    assert!(
        has_ink(&f, (100, 200), (0, 20)),
        "text did not use the space beside the triangle"
    );
    // Below the float the lines return to the left edge.
    assert!(has_ink(&f, (0, 100), (100, 140)), "text below the float");
}

#[test]
fn text_wraps_around_a_path_shape_and_stays_out_of_it() {
    // The same triangle as the polygon test, written as SVG path data on the float.
    let html = format!(
        "<!DOCTYPE html><style>body{{margin:0;background:#fff}}\
         p{{margin:0;font-size:16px;line-height:20px}}\
         .f{{float:left;width:200px;height:100px;\
         shape-outside:path('M0 0 L200 50 L0 100 Z')}}</style>\
         <div class=f></div><p>{TEXT}</p>"
    );
    let f = render(&html);
    assert!(solid_white(&f, (0, 100), (40, 60)), "ink inside the path");
    assert!(
        has_ink(&f, (100, 200), (0, 20)),
        "text did not use the space beside the path"
    );
    assert!(has_ink(&f, (0, 100), (100, 140)), "text below the float");
}

#[test]
fn text_wraps_around_an_empty_path_shape_without_shortening() {
    // 50 quadratic curves flatten to 1200 points, past the 1024-point exclusion budget, so the
    // exclusion is empty and the text starts at the left edge.
    let mut data = String::from("M0 0");
    for i in 0..50 {
        let (x, y) = ((i % 2) * 200, if i % 2 == 0 { 100 } else { 0 });
        data.push_str(&format!(" Q100 100 {x} {y}"));
    }
    let html = format!(
        "<!DOCTYPE html><style>body{{margin:0;background:#fff}}\
         p{{margin:0;font-size:16px;line-height:20px}}\
         .f{{float:left;width:200px;height:100px;\
         shape-outside:path('{data}')}}</style>\
         <div class=f></div><p>{TEXT}</p>"
    );
    let f = render(&html);
    assert!(
        has_ink(&f, (0, 40), (0, 20)),
        "text should start at the left edge beside an empty path shape"
    );
}

#[test]
fn shape_excludes_two_contours_without_a_bridge() {
    let html = format!(
        "<style>body,p{{margin:0;background:white;line-height:20px}} .f{{float:left;width:200px;height:120px;shape-outside:shape(from 0 0, hline to 100%, vline to 30px, hline to 0, close, move to 0 90px, hline by 100%, vline to 100%, hline to 0, close)}}</style><div class=f></div><p>{TEXT}</p>"
    );
    let f = render(&html);
    assert!(solid_white(&f, (0, 150), (0, 20)));
    assert!(has_ink(&f, (0, 80), (40, 80)));
    assert!(solid_white(&f, (0, 150), (100, 120)));
}

#[test]
fn rectangle_and_edge_coordinates_exclude_the_same_ink() {
    for shape in [
        "rect(auto 50% auto 0)",
        "xywh(20px 0 80px 100% round 2px)",
        "ellipse(50px 50px at right 150px bottom 50px)",
    ] {
        let html = format!(
            "<!doctype html><style>body{{margin:0;background:white;font-size:16px;line-height:20px}}div{{float:left;width:200px;height:100px;shape-outside:{shape}}}</style><div></div>{TEXT}"
        );
        let f = render(&html);
        assert!(solid_white(&f, (0, 90), (40, 60)), "{shape}");
        assert!(has_ink(&f, (102, 160), (40, 60)), "{shape}");
    }
}

#[test]
fn text_wraps_around_a_gradient_image_shape_and_threshold() {
    for (stop, threshold, edge) in [
        ("rgba(0, 0, 0, 1) 0%, rgba(0, 0, 0, 0) 100%", "0.5", 100),
        ("rgba(0, 0, 0, 1) 0%, rgba(0, 0, 0, 0) 100%", "0.25", 150),
        ("black 50%, transparent 50%", "0", 100),
    ] {
        let html = format!(
            "<!DOCTYPE html><style>body{{margin:0;background:#fff}}\
             p{{margin:0;font-size:16px;line-height:20px}}\
             .f{{float:left;width:200px;height:100px;\
             shape-outside:linear-gradient(to right, {stop});\
             shape-image-threshold:{threshold}}}</style>\
             <div class=f></div><p>{TEXT}</p>"
        );
        let f = render(&html);
        assert!(
            solid_white(&f, (0, edge - 3), (0, 100)),
            "{stop} at {threshold}: ink inside the opaque shape"
        );
        assert!(
            has_ink(&f, (edge + 3, 200), (0, 100)),
            "{stop} at {threshold}: text did not use the transparent part"
        );
        assert!(
            has_ink(&f, (0, 100), (100, 150)),
            "{stop} at {threshold}: text below the float"
        );
    }
}

#[test]
fn text_wraps_around_a_url_image_shape() {
    // A 2 x 1 PNG: opaque on the left pixel, transparent on the right, scaled to 200 x 100.
    let url = "data:image/png;base64,\
        iVBORw0KGgoAAAANSUhEUgAAAAIAAAABCAYAAAD0In+KAAAAD0lEQVR4nGNgYGD4D8QMAAUEAQCwBUiSAAAAAElFTkSuQmCC";
    let html = format!(
        "<!DOCTYPE html><style>body{{margin:0;background:#fff}}\
         p{{margin:0;font-size:16px;line-height:20px}}\
         .f{{float:left;width:200px;height:100px;\
         shape-outside:url(\"{url}\");shape-image-threshold:0.5}}</style>\
         <div class=f></div><p>{TEXT}</p>"
    );
    let f = render(&html);
    // No ink inside the opaque left half of the image.
    assert!(
        solid_white(&f, (0, 95), (0, 100)),
        "ink inside the image shape"
    );
    // Text uses the transparent right half of the float's box.
    assert!(
        has_ink(&f, (105, 200), (0, 100)),
        "text did not use the transparent half"
    );
    // Below the float the lines return to the left edge.
    assert!(has_ink(&f, (0, 100), (100, 150)), "text below the float");
}
