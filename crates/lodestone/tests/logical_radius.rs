//! End to end: a logical `border-*-radius` corner (`border-start-start-radius`, CSS Logical
//! Properties 1 §3) through parse, computed values, layout and paint (CSS Backgrounds 3 §5.1).
//!
//! The corner is the block-start and inline-start one, so it is the top-left corner under
//! `direction: ltr` and the top-right one under `direction: rtl`; the other three corners stay
//! square. `border-start-start-radius: 30px` on a 100 x 100 box rounds one corner with radius
//! 30.

use lodestone::{AllowAll, Engine, EngineConfig, Frame, Url, ViewConfig};

const WHITE: [u8; 4] = [255, 255, 255, 255];
const RED: [u8; 4] = [255, 0, 0, 255];

fn render(html: &str) -> Frame {
    let engine = Engine::new(EngineConfig::default());
    let mut view = engine.create_view(
        ViewConfig {
            width: 160,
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

fn assert_px(f: &Frame, x: u32, y: u32, want: [u8; 4]) {
    let got = px(f, x, y);
    assert!(
        got.iter()
            .zip(want)
            .all(|(a, b)| (i32::from(*a) - i32::from(b)).abs() <= 2),
        "({x}, {y}) is {got:?}, want {want:?}"
    );
}

/// A 100 x 100 red box at (20, 20) with `style` applied.
fn page(style: &str) -> String {
    format!(
        "<!DOCTYPE html><style>body{{margin:0;background:#fff}}\
         div{{box-sizing:border-box;position:relative;left:20px;top:20px;\
         width:100px;height:100px;background:#f00;{style}}}</style><div></div>"
    )
}

#[test]
fn start_start_radius_rounds_the_top_left_corner_in_ltr() {
    let f = render(&page("border-start-start-radius:30px"));
    // The box spans x, y = 20..120. The top-left corner (radius 30, centre (50, 50)) is cut:
    // (22, 22) is outside the curve and (48, 22) is inside it.
    assert_px(&f, 20, 20, WHITE);
    assert_px(&f, 22, 22, WHITE);
    assert_px(&f, 48, 22, RED);
    assert_px(&f, 22, 48, RED);
    // The other three corners are square.
    assert_px(&f, 118, 22, RED);
    assert_px(&f, 22, 118, RED);
    assert_px(&f, 118, 118, RED);
    // The middle of the box is painted.
    assert_px(&f, 70, 70, RED);
}

#[test]
fn start_start_radius_rounds_the_top_right_corner_in_rtl() {
    let f = render(&page("direction:rtl;border-start-start-radius:30px"));
    // The corner is now the top-right one: its centre is (90, 50), so (118, 22) is cut off and
    // (118, 92) is painted.
    assert_px(&f, 20, 20, RED);
    assert_px(&f, 118, 22, WHITE);
    assert_px(&f, 92, 22, RED);
    assert_px(&f, 118, 48, RED);
    assert_px(&f, 22, 118, RED);
    assert_px(&f, 118, 118, RED);
}
