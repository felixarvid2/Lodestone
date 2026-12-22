//! `font-size-adjust` scales the used font size so that the face's x-height is the adjusted
//! fraction of it (CSS Fonts 5 §7).
//!
//! The fake text system makes every character `0.5 * size` wide and its normal line height
//! `1.2 * size`; it cannot measure an x-height, so `font-size-adjust` leaves its size alone.
//! `ExText` is the fake with an x-height of `0.5 * size` (the bundled sans is about 0.53).

use super::*;
use lode_css::FontSizeAdjust;

struct ExText;

impl TextSystem for ExText {
    fn select(&self, q: &FontQuery) -> FontId {
        FakeText.select(q)
    }
    fn metrics(&self, font: FontId, size: f32) -> FontMetrics {
        FakeText.metrics(font, size)
    }
    fn cap_height(&self, _: FontId, size: f32) -> Option<f32> {
        Some(size * 0.75)
    }
    fn x_height(&self, _font: FontId, size: f32) -> Option<f32> {
        Some(0.5 * size)
    }
    fn decoration_metrics(&self, font: FontId, size: f32) -> DecorationMetrics {
        FakeText.decoration_metrics(font, size)
    }
    fn shape(&self, font: FontId, size: f32, text: &str) -> ShapedRun {
        FakeText.shape(font, size, text)
    }
    fn break_opportunities(&self, text: &str) -> Vec<BreakOpportunity> {
        FakeText.break_opportunities(text)
    }
}

/// `(used font size, fragment width, content height)` of the single line of "abcd" in a 400px
/// block at 16px with `adjust`, using `text` when `x_height`.
fn layout(adjust: FontSizeAdjust, x_height: bool) -> (f32, f32, f32) {
    let mut d = Doc::new();
    let (_, body) = d.html_body();
    let p = d.el(
        body,
        "p",
        text_block(400.0, |s| {
            s.font_size = 16.0;
            s.font_size_adjust = adjust;
        }),
    );
    d.text(p, "abcd");
    let t = if x_height {
        layout_with(&d.doc, &d.styles, &ExText, VIEWPORT, None)
    } else {
        d.layout()
    };
    let b = get(&t, p);
    let f = &b.lines[0].fragments[0];
    (f.font_size, f.width, b.dimensions.content.height)
}

fn near(a: f32, b: f32) -> bool {
    (a - b).abs() < 0.01
}

#[test]
fn the_size_is_scaled_to_the_x_height_ratio() {
    // The x-height is half the size: `0.5` keeps 16px, `1` doubles it, `0.25` halves it, and
    // the shaping, the advances and the line height all follow the used size.
    let (size, width, height) = layout(FontSizeAdjust::ExHeight(0.5), true);
    assert!(near(size, 16.0));
    assert!(near(width, 32.0), "{width}");
    assert!(near(height, 19.2), "{height}");
    let (size, width, height) = layout(FontSizeAdjust::ExHeight(1.0), true);
    assert!(near(size, 32.0));
    assert!(near(width, 64.0), "{width}");
    assert!(near(height, 38.4), "{height}");
    let (size, width, _) = layout(FontSizeAdjust::ExHeight(0.25), true);
    assert!(near(size, 8.0));
    assert!(near(width, 16.0), "{width}");
}

#[test]
fn none_and_text_systems_without_an_x_height_keep_the_size() {
    for adjust in [FontSizeAdjust::None, FontSizeAdjust::ExHeight(1.0)] {
        let (size, width, height) = layout(adjust, false);
        assert!(near(size, 16.0), "{adjust:?}");
        assert!(near(width, 32.0), "{adjust:?}");
        assert!(near(height, 19.2), "{adjust:?}");
    }
    let (size, _, _) = layout(FontSizeAdjust::None, true);
    assert!(near(size, 16.0));
}

#[test]
fn a_zero_ratio_makes_the_used_size_zero() {
    let (size, width, height) = layout(FontSizeAdjust::ExHeight(0.0), true);
    assert_eq!(size, 0.0);
    assert_eq!(width, 0.0);
    assert_eq!(height, 0.0);
}

#[test]
fn the_used_size_is_capped_at_10_000_px() {
    // 16px * 1000 / 0.5 would be 32 000px; the computed font-size cap is 10 000px.
    let (size, width, _) = layout(FontSizeAdjust::ExHeight(1000.0), true);
    assert!(near(size, 10_000.0), "{size}");
    assert!(near(width, 20_000.0), "{width}");
}

#[test]
fn the_computed_font_size_is_unchanged() {
    // Only the used size grows; `em` lengths (`text-indent`) still resolve against 16px.
    let mut d = Doc::new();
    let (_, body) = d.html_body();
    let style = text_block(400.0, |s| {
        s.font_size = 16.0;
        s.font_size_adjust = FontSizeAdjust::ExHeight(1.0);
        s.text_indent = LP::Px(16.0);
    });
    let p = d.el(body, "p", style.clone());
    d.text(p, "abcd");
    let t = layout_with(&d.doc, &d.styles, &ExText, VIEWPORT, None);
    let b = get(&t, p);
    assert_eq!(style.font_size, 16.0);
    // The indent is 16px from the content edge, not 32px.
    assert!(near(b.lines[0].fragments[0].origin.x, 16.0));
}

#[test]
fn metric_adjustments_follow_the_selected_glyph() {
    use lode_css::FontAspect::*;
    for (metric, r) in [
        (CapHeight, 1.5),
        (ChWidth, 1.),
        (IcWidth, 2.),
        (IcHeight, 2.),
    ] {
        let (size, width, _) = layout(FontSizeAdjust::Metric(metric, r), true);
        assert!(
            near(size, 32.) && near(width, 64.),
            "{metric:?} {size} {width}"
        );
    }
}
