//! `font-optical-sizing` and `font-variation-settings` reach the text system: `auto` adds the
//! used font size as `opsz` unless the variation settings set `opsz` themselves, `none` adds no
//! implicit axis, and `font-size-adjust` scales the size used for `opsz`.

use std::cell::RefCell;

use super::*;
use lode_css::{FontOpticalSizing, FontSizeAdjust, FontVariationSetting};

type Settings = Vec<([u8; 4], f32)>;

struct Recorder {
    calls: RefCell<Vec<Settings>>,
}

impl Recorder {
    fn new() -> Self {
        Recorder {
            calls: RefCell::new(Vec::new()),
        }
    }
}

impl TextSystem for Recorder {
    fn select(&self, q: &FontQuery) -> FontId {
        FakeText.select(q)
    }
    fn vary_font(&self, _font: FontId, settings: &[([u8; 4], f32)]) -> FontId {
        self.calls.borrow_mut().push(settings.to_vec());
        // A distinct id so shaping and metrics use the varied font.
        FontId(60)
    }
    fn metrics(&self, font: FontId, size: f32) -> FontMetrics {
        FakeText.metrics(font, size)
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

fn settings(text: &[([u8; 4], f32)]) -> Vec<FontVariationSetting> {
    text.iter()
        .map(|&(tag, value)| FontVariationSetting { tag, value })
        .collect()
}

/// Every variation list the text system receives for one laid-out line.
fn calls(
    optical: FontOpticalSizing,
    size: f32,
    adjust: FontSizeAdjust,
    explicit: &[([u8; 4], f32)],
) -> Vec<Settings> {
    let mut d = Doc::new();
    let (_, body) = d.html_body();
    let style = text_block(400.0, |s| {
        s.font_size = size;
        s.font_optical_sizing = optical;
        s.font_size_adjust = adjust;
        s.font_variation_settings = settings(explicit);
    });
    let p = d.el(body, "p", style);
    d.text(p, "abc");
    let rec = Recorder::new();
    let _ = layout_with(&d.doc, &d.styles, &rec, VIEWPORT, None);
    rec.calls.into_inner()
}

fn unique(calls: Vec<Settings>) -> Settings {
    let first = calls.first().cloned().unwrap_or_default();
    assert!(
        calls.iter().all(|c| *c == first),
        "one setting list expected: {calls:?}"
    );
    first
}

#[test]
fn auto_passes_the_used_font_size_as_opsz() {
    let got = unique(calls(
        FontOpticalSizing::Auto,
        32.0,
        FontSizeAdjust::None,
        &[],
    ));
    assert_eq!(got, vec![(*b"opsz", 32.0)]);
}

#[test]
fn none_leaves_opsz_alone() {
    let got = calls(FontOpticalSizing::None, 32.0, FontSizeAdjust::None, &[]);
    assert!(got.is_empty(), "{got:?}");
}

#[test]
fn an_explicit_opsz_wins_over_optical_sizing() {
    let got = unique(calls(
        FontOpticalSizing::Auto,
        32.0,
        FontSizeAdjust::None,
        &[(*b"opsz", 60.0)],
    ));
    assert_eq!(got, vec![(*b"opsz", 60.0)]);
}

#[test]
fn other_axes_keep_the_automatic_opsz() {
    let got = unique(calls(
        FontOpticalSizing::Auto,
        32.0,
        FontSizeAdjust::None,
        &[(*b"wght", 500.0)],
    ));
    assert_eq!(got, vec![(*b"wght", 500.0), (*b"opsz", 32.0)]);
}

#[test]
fn opsz_uses_the_size_adjusted_used_font_size() {
    // x-height is 0.5 * size, so font-size-adjust: 1 doubles the 16px specified size to 32px.
    let got = unique(calls(
        FontOpticalSizing::Auto,
        16.0,
        FontSizeAdjust::ExHeight(1.0),
        &[],
    ));
    assert_eq!(got, vec![(*b"opsz", 32.0)]);
}
