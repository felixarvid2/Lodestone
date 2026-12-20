//! Raster timing at 1920x1080 for a long synthetic page, with and without the display-list
//! index (`docs/design/PHASE6_NETWORK_INPUT.md` M3.11). Run in release mode:
//! `cargo run --release -p lode-paint --example raster_timing`.
//! Prints the median of 15 runs per scroll position; timings are not asserted anywhere.

use lode_css::Color;
use lode_layout::{Point, Rect};
use lode_paint::{
    DisplayIndex, DisplayItem, DisplayList, rasterize_viewport, rasterize_viewport_counted,
    rasterize_viewport_indexed,
};
use lode_text::{Family, FontContext, FontQuery};
use std::time::{Duration, Instant};

const PAGE_H: f32 = 50_000.0;
const ROWS: usize = 1_000;

fn rect(x: f32, y: f32, w: f32, h: f32) -> Rect {
    Rect {
        x,
        y,
        width: w,
        height: h,
    }
}

fn median(mut runs: Vec<Duration>) -> Duration {
    runs.sort();
    runs[runs.len() / 2]
}

fn main() {
    let fonts = FontContext::with_bundled_fonts();
    let font = fonts.select(&FontQuery {
        family: Family::SansSerif,
        weight: 400,
        italic: false,
    });
    // Per row (every 50 px): a card background, a text line, a divider and, for every 10th
    // row, an opacity group with a clip holding two more items: about 4 000 items in total.
    let mut items = Vec::new();
    items.push(DisplayItem::SolidRect {
        rect: rect(0.0, 0.0, 1920.0, PAGE_H),
        color: Color::rgb(245, 245, 250),
    });
    for i in 0..ROWS {
        let y = i as f32 * (PAGE_H / ROWS as f32);
        items.push(DisplayItem::SolidRect {
            rect: rect(200.0, y, 1520.0, 40.0),
            color: Color::rgb((i * 37 % 256) as u8, 200, 230),
        });
        items.push(DisplayItem::Text {
            origin: Point {
                x: 220.0,
                y: y + 26.0,
            },
            font,
            font_size: 18.0,
            color: Color::BLACK,
            glyphs: fonts
                .shape(font, 18.0, "A line of body text for the timing page")
                .glyphs
                .into(),
            font_palette: Default::default(),
            skew: 0.0,
            vertical: None,
        });
        items.push(DisplayItem::SolidRect {
            rect: rect(200.0, y + 44.0, 1520.0, 1.0),
            color: Color::rgb(180, 180, 190),
        });
        if i % 10 == 0 {
            items.push(DisplayItem::PushLayer {
                bounds: rect(300.0, y, 600.0, 40.0),
                opacity: 0.6,
            });
            items.push(DisplayItem::PushClip {
                rect: rect(300.0, y, 600.0, 40.0),
            });
            items.push(DisplayItem::SolidRect {
                rect: rect(300.0, y + 5.0, 500.0, 30.0),
                color: Color::rgb(220, 60, 60),
            });
            items.push(DisplayItem::PopClip);
            items.push(DisplayItem::PopLayer);
        }
    }
    let list = DisplayList {
        background: Color::WHITE,
        items,
    };
    let t = Instant::now();
    let index = DisplayIndex::build(&list);
    let build = t.elapsed();
    println!(
        "{} items over {PAGE_H} px, index build {:.3} ms",
        list.items.len(),
        build.as_secs_f64() * 1e3
    );
    println!("scroll_y   without index   with index   items visited (without/with)");
    for y in [0.0, 12_345.0, 25_000.0, 38_000.5, 48_920.0] {
        let at = Point { x: 0.0, y };
        let time = |f: &dyn Fn()| {
            f(); // warm up
            median(
                (0..15)
                    .map(|_| {
                        let t = Instant::now();
                        f();
                        t.elapsed()
                    })
                    .collect(),
            )
        };
        let a = time(&|| {
            std::hint::black_box(rasterize_viewport(&list, &fonts, 1920, 1080, 1.0, at));
        });
        let b = time(&|| {
            std::hint::black_box(rasterize_viewport_indexed(
                &list, &index, &fonts, 1920, 1080, 1.0, at,
            ));
        });
        let (ia, na) = rasterize_viewport_counted(&list, None, &fonts, 1920, 1080, 1.0, at);
        let (ib, nb) = rasterize_viewport_counted(&list, Some(&index), &fonts, 1920, 1080, 1.0, at);
        assert!(ia == ib, "pixels differ at {y}");
        println!(
            "{y:>8.1}   {:>9.3} ms   {:>7.3} ms   {na} / {nb}",
            a.as_secs_f64() * 1e3,
            b.as_secs_f64() * 1e3
        );
    }
}
