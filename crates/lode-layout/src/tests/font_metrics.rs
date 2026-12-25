//! `@font-face` metric overrides (`ascent-override`, `descent-override`, `line-gap-override`)
//! change the line box and baseline placement in layout.

use super::*;
use lode_text::{FontContext, WebFaceDesc, WebFont, WebStyle};

const SERIF: &[u8] = include_bytes!("../../../lode-text/fonts/DejaVuSerif.ttf");

fn context(
    ascent_override: Option<f32>,
    descent_override: Option<f32>,
    line_gap_override: Option<f32>,
) -> FontContext {
    context_with_size_adjust(1.0, ascent_override, descent_override, line_gap_override)
}

fn context_with_size_adjust(
    size_adjust: f32,
    ascent_override: Option<f32>,
    descent_override: Option<f32>,
    line_gap_override: Option<f32>,
) -> FontContext {
    let ctx = FontContext::with_bundled_fonts();
    let font = WebFont::parse(SERIF.to_vec()).expect("bundled serif parses");
    ctx.add_web_face(
        WebFaceDesc {
            family: "Overridden".into(),
            weight: (400, 400),
            style: WebStyle::Normal,
            auto_weight: false,
            width: None,
            slant: None,
            features: Vec::new(),
            variations: Vec::new(),
            unicode_ranges: Vec::new(),
            order: Default::default(),
            ascent_override,
            descent_override,
            line_gap_override,
            size_adjust,
        },
        &font,
    )
    .unwrap();
    ctx
}

/// `(content height, first baseline)` of one 20px line using the overridden web face.
fn line(ctx: &FontContext) -> (f32, f32) {
    let mut d = Doc::new();
    let (_, body) = d.html_body();
    let p = d.el(
        body,
        "p",
        text_block(400.0, |s| {
            s.font_size = 20.0;
            s.font_family_names = vec!["Overridden".into()].into();
        }),
    );
    d.text(p, "Hg");
    let t = layout_with(&d.doc, &d.styles, ctx, VIEWPORT, None);
    let b = get(&t, p);
    (b.dimensions.content.height, b.lines[0].baseline)
}

/// `(content height, first baseline, text width)` of one line at `font_size` using the web face.
fn line_width(ctx: &FontContext, font_size: f32) -> (f32, f32, f32) {
    let mut d = Doc::new();
    let (_, body) = d.html_body();
    let p = d.el(
        body,
        "p",
        text_block(400.0, |s| {
            s.font_size = font_size;
            s.font_family_names = vec!["Overridden".into()].into();
        }),
    );
    d.text(p, "Hamburge");
    let t = layout_with(&d.doc, &d.styles, ctx, VIEWPORT, None);
    let b = get(&t, p);
    let width = b
        .lines
        .iter()
        .flat_map(|l| &l.fragments)
        .map(|f| f.width)
        .sum();
    (b.dimensions.content.height, b.lines[0].baseline, width)
}

#[test]
fn size_adjust_scales_the_line_box_and_advances() {
    let natural = context(None, None, None);
    let at20 = line_width(&natural, 20.0);
    let at10 = line_width(&natural, 10.0);
    let at40 = line_width(&natural, 40.0);
    assert_ne!(at20, at10);
    // 50% at 20px is the face at 10px (metrics are rounded to whole px by the text system).
    let half = context_with_size_adjust(0.5, None, None, None);
    assert_eq!(line_width(&half, 20.0), at10);
    // 200% at 20px is the face at 40px.
    let double = context_with_size_adjust(2.0, None, None, None);
    assert_eq!(line_width(&double, 20.0), at40);
    // Metric overrides are percentages of the adjusted size: 10 + 2 + 2 = 14px.
    let over = context_with_size_adjust(0.5, Some(1.0), Some(0.2), Some(0.2));
    let (h, b, _) = line_width(&over, 20.0);
    assert_eq!((h, b), (14.0, 11.0));
    // Zero collapses the line box safely.
    let zero = context_with_size_adjust(0.0, None, None, None);
    let (h, b, w) = line_width(&zero, 20.0);
    assert_eq!((h, b, w), (0.0, 0.0, 0.0));
}

#[test]
fn metric_overrides_replace_the_line_box_and_baseline() {
    let natural = context(None, None, None);
    let plain = line(&natural);
    // ascent 100%, descent 20%, line gap 25% of 20px: 20 + 4 + 5 = 29px line box.
    let over = context(Some(1.0), Some(0.2), Some(0.25));
    let (height, baseline) = line(&over);
    assert!((height - 29.0).abs() < 0.01, "{height}");
    assert!(baseline > plain.1 + 0.5, "{baseline} vs {}", plain.1);
    assert!((height - plain.0).abs() > 0.5, "{height} vs {}", plain.0);
    // Each override works on its own and can shrink the line.
    let small = context(Some(0.5), Some(0.1), Some(0.0));
    let (height, baseline) = line(&small);
    assert!((height - 12.0).abs() < 0.01, "{height}");
    assert!(baseline < plain.1, "{baseline} vs {}", plain.1);
    assert!(baseline < 11.0, "{baseline}");
    // Zero percentages are valid overrides.
    let zero = context(Some(0.0), Some(0.0), Some(0.0));
    let (height, baseline) = line(&zero);
    assert_eq!((height, baseline), (0.0, 0.0));
}
