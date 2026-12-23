//! Sticky boxes with a `left` or `right` inset follow the page's horizontal scroll. The list of a
//! page whose sticky boxes the rasterizer moves is right at any vertical offset, but not at another
//! horizontal one.

use lodestone::{AllowAll, Engine, EngineConfig, InputEvent, View, ViewConfig};
use url::Url;

const PAGE: &str = "<!DOCTYPE html><body style='margin:0;width:900px;height:900px'>\
    <div style='position:sticky;top:1px;right:3px;width:20px;height:20px;float:right;\
    background:blue'>x</div>";

fn view() -> View {
    let engine = Engine::new(EngineConfig::default());
    let mut v = engine.create_view(
        ViewConfig {
            width: 200,
            height: 100,
            scale_factor: 1.0,
        },
        Box::new(AllowAll),
    );
    v.load_html(PAGE, Url::parse("https://a.test/").unwrap());
    let _ = v.drain_events();
    v
}

/// The first and last column of blue pixels in row 10.
fn blue(v: &mut View) -> Option<(u32, u32)> {
    let img = v.render();
    let blue = |x: &u32| {
        let i = ((10 * img.width + x) * 4) as usize;
        img.rgba[i..i + 3] == [0, 0, 255]
    };
    let first = (0..img.width).find(|x| blue(x))?;
    (0..img.width).rev().find(|x| blue(x)).map(|l| (first, l))
}

fn wheel(v: &mut View, delta_x: f32, delta_y: f32) {
    v.send_input(InputEvent::WheelAt {
        x: 50.0,
        y: 50.0,
        delta_x,
        delta_y,
    });
}

#[test]
fn a_right_inset_follows_the_pages_horizontal_wheel() {
    let mut v = view();
    // 20 px wide, 3 px from the right edge of the viewport, wherever the page is scrolled.
    let at = |v: &mut View| {
        v.debug_check_incremental_layout().unwrap();
        blue(v)
    };
    let start = at(&mut v);
    for (dx, dy) in [(5.0, 0.0), (45.0, 20.0), (0.0, 30.0), (-20.0, 0.0)] {
        wheel(&mut v, dx, dy);
        assert_eq!(at(&mut v), start, "after a wheel by {dx}, {dy}");
    }
    assert_eq!(v.scroll_x(), 30.0);
    assert_eq!(start, Some((177, 196)));
}
