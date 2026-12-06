//! `font-size-adjust` scales the used font size so that the face's x-height ratio matches the
//! given aspect value, for shaping, metrics and decorations (also for the ellipsis and list
//! markers); `em` lengths keep the computed `font-size`.
//!
//! The fake text system's x-height is half the font size, so `ex-height 0.4` at 16px uses
//! `16 * 0.4 / 0.5 = 12.8` px.

use super::*;
use lode_css::FontSizeAdjust;

fn page(value: FontSizeAdjust, f: impl FnOnce(&mut ComputedStyle)) -> (Doc, NodeId) {
    let mut d = Doc::new();
    let (_, body) = d.html_body();
    let p = d.el(
        body,
        "p",
        text_block(400.0, |s| {
            s.font_size_adjust = value;
            f(s);
        }),
    );
    d.text(p, "abcd");
    (d, p)
}

#[test]
fn none_keeps_the_specified_size() {
    let (d, p) = page(FontSizeAdjust::None, |_| {});
    let t = d.layout();
    let line = &get(&t, p).lines[0];
    assert_eq!(line.fragments[0].font_size, 16.0);
    // Four characters at 0.5 * 16.
    assert_eq!(line.fragments[0].width, 32.0);
    // The normal line height is 1.2 * 16.
    assert_eq!(line.rect.height, 19.2);
}

#[test]
fn the_used_size_matches_the_x_height_ratio() {
    let (d, p) = page(FontSizeAdjust::ExHeight(0.4), |_| {});
    let t = d.layout();
    let line = &get(&t, p).lines[0];
    assert!((line.fragments[0].font_size - 12.8).abs() < 1e-4);
    // Shaped (four characters at 0.5 * 12.8) and measured (ascent + descent + line gap, so
    // 1.2 * 12.8) at the used size.
    assert!((line.fragments[0].width - 25.6).abs() < 1e-4);
    assert!((line.rect.height - 15.36).abs() < 1e-4);
}

#[test]
fn a_zero_aspect_value_uses_no_size() {
    let (d, p) = page(FontSizeAdjust::ExHeight(0.0), |_| {});
    let t = d.layout();
    assert_eq!(get(&t, p).lines[0].fragments[0].font_size, 0.0);
}

#[test]
fn the_used_size_is_capped() {
    // 16 * 1000 / 0.5 would be 32 000 px; the used size is capped at 10 000 px.
    let (d, p) = page(FontSizeAdjust::ExHeight(1000.0), |_| {});
    let t = d.layout();
    assert_eq!(get(&t, p).lines[0].fragments[0].font_size, 10_000.0);
}

#[test]
fn em_lengths_keep_the_computed_size() {
    // `text-indent: 2em` is 2 * 16 px, not 2 * 12.8.
    let (d, p) = page(FontSizeAdjust::ExHeight(0.4), |s| {
        s.text_indent = LP::Px(32.0);
    });
    let t = d.layout();
    let line = &get(&t, p).lines[0];
    assert!((line.fragments[0].origin.x - 32.0).abs() < 1e-4);
    // The glyphs themselves are still laid out at the adjusted size.
    assert!((line.fragments[0].font_size - 12.8).abs() < 1e-4);
}

#[test]
fn the_ellipsis_uses_the_adjusted_size() {
    let mut d = Doc::new();
    let (_, body) = d.html_body();
    let p = d.el(
        body,
        "p",
        text_block(30.0, |s| {
            s.font_size_adjust = FontSizeAdjust::ExHeight(0.4);
            s.overflow_x = Overflow::Hidden;
            s.overflow_y = Overflow::Hidden;
            s.white_space_collapse = WhiteSpace::Nowrap.collapse();
            s.text_wrap_mode = lode_css::TextWrapMode::Nowrap;
            s.text_overflow = lode_css::TextOverflow::Ellipsis;
        }),
    );
    d.text(p, "abcdef");
    let t = d.layout();
    let line = &get(&t, p).lines[0];
    // 6.4 px per character and a 6.4 px ellipsis at the used size: three fit in 30 px.
    let texts: String = line.fragments.iter().map(|f| f.text.as_str()).collect();
    assert_eq!(texts, "abc\u{2026}");
    let last = line.fragments.last().expect("ellipsis");
    assert!((last.font_size - 12.8).abs() < 1e-4);
}

#[test]
fn the_list_marker_uses_the_adjusted_size() {
    let mut d = Doc::new();
    let (_, body) = d.html_body();
    let li = d.el(
        body,
        "li",
        ComputedStyle {
            display: Display::ListItem,
            font_size_adjust: FontSizeAdjust::ExHeight(0.4),
            list_style_type: lode_css::ListStyleType::Decimal,
            ..ComputedStyle::default()
        },
    );
    d.text(li, "a");
    let t = d.layout();
    let marker = get(&t, li).marker.as_ref().expect("marker");
    match marker {
        crate::ListMarker::Text(f) => assert!((f.font_size - 12.8).abs() < 1e-4),
        other => panic!("unexpected marker {other:?}"),
    }
}
