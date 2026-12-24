//! OpenType features (`font-feature-settings`, `font-variant-ligatures`, `font-variant-numeric`,
//! `font-variant-east-asian`, `font-variant-position`) reach the text system, change what is
//! shaped, and are part of the shaping cache key.
//!
//! The recording text system makes every character `0.5 * size` wide like the fake one, except
//! that a run shaped with `tnum` is `0.75 * size` per character; it records the features of every
//! call.

use std::cell::RefCell;

use super::*;
use lode_css::{
    EastAsianVariant, EastAsianWidth, FontFeatureSetting, FontKerning, FontVariantEastAsian,
    FontVariantEmoji, FontVariantLigatures, FontVariantNumeric, FontVariantPosition,
    NumericSpacing,
};

type Features = Vec<([u8; 4], u32)>;

struct Recorder {
    calls: RefCell<Vec<Features>>,
    emoji: RefCell<Vec<lode_text::EmojiVariant>>,
    ranged: RefCell<Vec<Vec<FontFeatureSetting>>>,
}

impl Recorder {
    fn new() -> Self {
        Recorder {
            calls: RefCell::new(Vec::new()),
            emoji: RefCell::new(Vec::new()),
            ranged: RefCell::new(Vec::new()),
        }
    }
}

impl TextSystem for Recorder {
    fn select(&self, q: &FontQuery) -> FontId {
        FakeText.select(q)
    }
    fn metrics(&self, font: FontId, size: f32) -> FontMetrics {
        FakeText.metrics(font, size)
    }
    fn decoration_metrics(&self, font: FontId, size: f32) -> DecorationMetrics {
        FakeText.decoration_metrics(font, size)
    }
    fn shape(&self, font: FontId, size: f32, text: &str) -> ShapedRun {
        FakeText.shape(font, size, text)
    }
    fn shape_features(
        &self,
        font: FontId,
        size: f32,
        text: &str,
        rtl: bool,
        features: &[([u8; 4], u32)],
    ) -> ShapedRun {
        let _ = rtl;
        self.calls.borrow_mut().push(features.to_vec());
        // The last value for a tag wins, as in the shaper.
        let value = |tag: &[u8; 4]| features.iter().rev().find(|f| &f.0 == tag).map(|f| f.1);
        let advance = if value(b"tnum") == Some(1) { 0.75 } else { 0.5 } * size;
        let mut run = FakeText.shape(font, size, text);
        for g in &mut run.glyphs {
            g.x_advance = advance;
        }
        run.width = run.glyphs.len() as f32 * advance;
        run
    }
    fn shape_features_emoji(
        &self,
        font: FontId,
        size: f32,
        text: &str,
        rtl: bool,
        features: &[([u8; 4], u32)],
        emoji: lode_text::EmojiVariant,
    ) -> ShapedRun {
        self.emoji.borrow_mut().push(emoji);
        self.shape_features(font, size, text, rtl, features)
    }
    fn shape_features_ranged(
        &self,
        font: FontId,
        size: f32,
        text: &str,
        rtl: bool,
        features: &[FontFeatureSetting],
        emoji: lode_text::EmojiVariant,
    ) -> ShapedRun {
        self.ranged.borrow_mut().push(features.to_vec());
        let flat: Vec<([u8; 4], u32)> = features.iter().map(|f| (f.tag, f.value)).collect();
        self.shape_features_emoji(font, size, text, rtl, &flat, emoji)
    }
    fn break_opportunities(&self, text: &str) -> Vec<BreakOpportunity> {
        FakeText.break_opportunities(text)
    }
}

fn page(f: impl FnOnce(&mut ComputedStyle)) -> (Doc, NodeId) {
    let mut d = Doc::new();
    let (_, body) = d.html_body();
    let p = d.el(body, "p", text_block(400.0, f));
    d.text(p, "12:30 pm");
    (d, p)
}

fn first_width(d: &Doc, p: NodeId, text: &Recorder) -> f32 {
    let t = layout_with(&d.doc, &d.styles, text, VIEWPORT, None);
    get(&t, p).lines[0].fragments[0].width
}

fn tabular() -> FontVariantNumeric {
    FontVariantNumeric {
        spacing: Some(NumericSpacing::Tabular),
        ..FontVariantNumeric::default()
    }
}

#[test]
fn no_features_means_the_plain_shaping_path() {
    let (d, p) = page(|_| {});
    let rec = Recorder::new();
    // Initial values: the feature entry point is never called, the width is the default one.
    assert_eq!(first_width(&d, p, &rec), 8.0 * 8.0);
    assert!(rec.calls.borrow().is_empty());
}

#[test]
fn tabular_nums_reach_the_shaper_and_change_the_advances() {
    let (d, p) = page(|s| s.font_variant_numeric = tabular());
    let rec = Recorder::new();
    // 8 characters at 0.75 * 16 instead of 0.5 * 16.
    assert_eq!(first_width(&d, p, &rec), 8.0 * 12.0);
    assert!(!rec.calls.borrow().is_empty());
    assert!(rec.calls.borrow().iter().all(|c| c == &[(*b"tnum", 1)]));
}

#[test]
fn kerning_reaches_the_shaper() {
    let kerned = |f: FontKerning| {
        let (d, p) = page(|s| s.font_kerning = f);
        let rec = Recorder::new();
        assert_eq!(first_width(&d, p, &rec), 8.0 * 8.0);
        rec.calls.borrow().last().cloned()
    };
    // `auto` (the initial value) asks for nothing: the font's own kerning.
    assert_eq!(kerned(FontKerning::Auto), None);
    assert_eq!(kerned(FontKerning::Normal), Some(vec![(*b"kern", 1)]));
    assert_eq!(kerned(FontKerning::None), Some(vec![(*b"kern", 0)]));
}

#[test]
fn font_kerning_comes_first_so_settings_win() {
    let (d, p) = page(|s| {
        s.font_kerning = FontKerning::None;
        s.font_feature_settings = vec![FontFeatureSetting {
            tag: *b"kern",
            value: 1,
            range: None,
        }];
    });
    let rec = Recorder::new();
    assert_eq!(first_width(&d, p, &rec), 8.0 * 8.0);
    assert!(
        rec.calls
            .borrow()
            .iter()
            .all(|c| c == &[(*b"kern", 0), (*b"kern", 1)])
    );
}

#[test]
fn feature_settings_apply_after_the_variants_and_win() {
    let (d, p) = page(|s| {
        s.font_variant_numeric = tabular();
        s.font_feature_settings = vec![FontFeatureSetting {
            tag: *b"tnum",
            value: 0,
            range: None,
        }];
    });
    let rec = Recorder::new();
    assert_eq!(first_width(&d, p, &rec), 8.0 * 8.0);
    assert!(
        rec.calls
            .borrow()
            .iter()
            .all(|c| c == &[(*b"tnum", 1), (*b"tnum", 0)])
    );
}

#[test]
fn features_are_part_of_the_shaping_cache_key() {
    let (mut d, p) = page(|s| {
        s.font_variant_ligatures = FontVariantLigatures {
            common: Some(false),
            ..FontVariantLigatures::default()
        };
    });
    let rec = Recorder::new();
    let cache = crate::LayoutCache::new();
    let width = |d: &Doc| {
        let t = layout_with(&d.doc, &d.styles, &rec, VIEWPORT, Some(&cache));
        get(&t, p).lines[0].fragments[0].width
    };
    assert_eq!(width(&d), 8.0 * 8.0);
    // The same node, text and font with another feature list must not reuse the entry.
    let mut style = d.styles.get(p).cloned().unwrap();
    style.font_variant_numeric = tabular();
    d.styles.set(p, style.clone());
    assert_eq!(width(&d), 8.0 * 12.0);
    style.font_variant_numeric = FontVariantNumeric::default();
    d.styles.set(p, style);
    assert_eq!(width(&d), 8.0 * 8.0);
}

#[test]
fn feature_keys_separate_lists() {
    let cache = crate::LayoutCache::new();
    let features_key = |f: &[FontFeatureSetting]| cache.features_key(f);
    let s = |tag, value, range| FontFeatureSetting { tag, value, range };
    let a = [s(*b"liga", 0, None)];
    let b = [s(*b"liga", 1, None)];
    let c = [s(*b"liga", 0, None), s(*b"clig", 0, None)];
    let swapped = [s(*b"clig", 0, None), s(*b"liga", 0, None)];
    let ranged = [s(*b"liga", 0, Some((65, 90)))];
    let ranged2 = [s(*b"liga", 0, Some((65, 91)))];
    assert_eq!(features_key(&[]), 0);
    let keys = [
        features_key(&a),
        features_key(&b),
        features_key(&c),
        features_key(&swapped),
        features_key(&ranged),
        features_key(&ranged2),
    ];
    for i in 0..keys.len() {
        assert_ne!(keys[i], 0);
        for j in i + 1..keys.len() {
            assert_ne!(keys[i], keys[j], "{i} {j}");
        }
    }
}

#[test]
fn features_reach_intrinsic_widths() {
    // A shrink-to-fit box measures with the same features it paints with.
    let mut d = Doc::new();
    let (_, body) = d.html_body();
    let p = d.el(body, "p", block());
    let b = d.el(
        p,
        "span",
        ComputedStyle {
            display: Display::InlineBlock,
            font_variant_numeric: tabular(),
            ..ComputedStyle::default()
        },
    );
    d.text(b, "1234");
    let rec = Recorder::new();
    let t = layout_with(&d.doc, &d.styles, &rec, VIEWPORT, None);
    let inner = &get(&t, p).lines[0].atomics[0].layout;
    assert_eq!(inner.dimensions.content.width, 4.0 * 12.0);
}

#[test]
fn east_asian_and_position_features_reach_the_shaper() {
    let (d, p) = page(|s| {
        s.font_variant_east_asian = FontVariantEastAsian {
            variant: Some(EastAsianVariant::Traditional),
            width: Some(EastAsianWidth::ProportionalWidth),
            ruby: true,
        };
        s.font_variant_position = FontVariantPosition::Super;
    });
    let rec = Recorder::new();
    assert!((first_width(&d, p, &rec) - 8.0 * 8.0 * 0.7).abs() < 0.001);
    assert!(
        rec.calls
            .borrow()
            .iter()
            .all(|c| { c == &[(*b"trad", 1), (*b"pwid", 1), (*b"ruby", 1), (*b"sups", 1),] })
    );
}

#[test]
fn each_position_keyword_maps_to_its_feature_before_settings() {
    let last = |f: FontVariantPosition| {
        let (d, p) = page(|s| {
            s.font_variant_east_asian = FontVariantEastAsian {
                variant: Some(EastAsianVariant::Jis04),
                width: Some(EastAsianWidth::FullWidth),
                ruby: false,
            };
            s.font_variant_position = f;
            s.font_feature_settings = vec![FontFeatureSetting {
                tag: *b"subs",
                value: 0,
                range: None,
            }];
        });
        let rec = Recorder::new();
        let _ = first_width(&d, p, &rec);
        rec.calls.borrow().last().cloned()
    };
    assert_eq!(
        last(FontVariantPosition::Sub),
        Some(vec![
            (*b"jp04", 1),
            (*b"fwid", 1),
            (*b"subs", 1),
            (*b"subs", 0)
        ])
    );
    assert_eq!(
        last(FontVariantPosition::Super),
        Some(vec![
            (*b"jp04", 1),
            (*b"fwid", 1),
            (*b"sups", 1),
            (*b"subs", 0)
        ])
    );
    // `normal` adds no position feature.
    assert_eq!(
        last(FontVariantPosition::Normal),
        Some(vec![(*b"jp04", 1), (*b"fwid", 1), (*b"subs", 0)])
    );
}

#[test]
fn position_without_the_feature_scales_the_advances() {
    // The fake text system has no `sups`/`subs`: synthesis uses a reduced size.
    let (d, p) = page(|s| s.font_variant_position = FontVariantPosition::Super);
    let rec = Recorder::new();
    assert!((first_width(&d, p, &rec) - 8.0 * 8.0 * 0.7).abs() < 0.001);
    assert!(rec.calls.borrow().iter().all(|c| c == &[(*b"sups", 1)]));
}

#[test]
fn font_variant_emoji_reaches_the_shaper_and_is_part_of_the_cache_key() {
    let (mut d, p) = page(|s| s.font_variant_emoji = FontVariantEmoji::Emoji);
    let rec = Recorder::new();
    let cache = crate::LayoutCache::new();
    let width = |d: &Doc| {
        let t = layout_with(&d.doc, &d.styles, &rec, VIEWPORT, Some(&cache));
        get(&t, p).lines[0].fragments[0].width
    };
    assert_eq!(width(&d), 8.0 * 8.0);
    assert!(!rec.emoji.borrow().is_empty());
    assert!(
        rec.emoji
            .borrow()
            .iter()
            .all(|&e| e == lode_text::EmojiVariant::Emoji)
    );
    // `text` and `emoji` add a selector even without OpenType features: the entry point is used.
    assert!(!rec.calls.borrow().is_empty());
    let calls = rec.calls.borrow().len();
    // The same node, text and font with another variant must not reuse the cached entry.
    let mut style = d.styles.get(p).cloned().unwrap();
    style.font_variant_emoji = FontVariantEmoji::Text;
    d.styles.set(p, style);
    assert_eq!(width(&d), 8.0 * 8.0);
    assert!(
        rec.calls.borrow().len() > calls,
        "a new cache entry is shaped"
    );
    assert!(rec.emoji.borrow().contains(&lode_text::EmojiVariant::Text));
    // The initial value keeps the plain shaping path with no features.
    let (d, p) = page(|_| {});
    let rec = Recorder::new();
    assert_eq!(first_width(&d, p, &rec), 8.0 * 8.0);
    assert!(rec.calls.borrow().is_empty());
    assert!(rec.emoji.borrow().is_empty());
}

#[test]
fn feature_ranges_reach_the_shaper() {
    let (d, p) = page(|s| {
        s.font_feature_settings = vec![FontFeatureSetting {
            tag: *b"ss01",
            value: 1,
            range: Some((48, 57)),
        }];
    });
    let rec = Recorder::new();
    assert_eq!(first_width(&d, p, &rec), 8.0 * 8.0);
    let calls = rec.ranged.borrow();
    assert!(!calls.is_empty());
    assert!(calls.iter().all(|c| c.len() == 1
        && c[0].tag == *b"ss01"
        && c[0].value == 1
        && c[0].range == Some((48, 57))));
}
