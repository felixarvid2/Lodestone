//! End to end: `font-size-adjust` and `font-kerning` through the HTML parser, the cascade,
//! layout (real bundled fonts) and paint.

use lode_layout::{LayoutBox, Size};
use lode_text::{Family, FontContext, FontQuery};

fn layout_tree(css: &str, body: &str) -> lode_layout::LayoutTree {
    let doc = lode_html::parse(&format!("<!DOCTYPE html><body>{body}"));
    let author = lode_css::parse_stylesheet(css, lode_css::Origin::Author);
    let styles = lode_css::compute_styles(&doc, &[lode_css::user_agent_stylesheet(), &author]);
    let fonts = FontContext::with_bundled_fonts();
    lode_layout::layout(
        &doc,
        &styles,
        &fonts,
        Size {
            width: 800.0,
            height: 600.0,
        },
    )
}

/// `(text, font size, width, origin)` of every text fragment of the page, in tree order.
fn fragments(css: &str, body: &str) -> Vec<(String, f32, f32, f32)> {
    fn walk(b: &LayoutBox, out: &mut Vec<(String, f32, f32, f32)>) {
        for l in &b.lines {
            for f in &l.fragments {
                out.push((f.text.clone(), f.font_size, f.width, f.origin.x));
            }
        }
        for c in &b.children {
            walk(c, out);
        }
    }
    let mut out = Vec::new();
    if let Some(r) = &layout_tree(css, body).root {
        walk(r, &mut out);
    }
    out
}

fn width(css: &str, body: &str) -> f32 {
    fragments(css, body).iter().map(|f| f.2).sum()
}

fn sans() -> (FontContext, lode_text::FontId) {
    let ctx = FontContext::with_bundled_fonts();
    let font = ctx.select(&FontQuery {
        family: Family::SansSerif,
        weight: 400,
        italic: false,
    });
    (ctx, font)
}

const BASE: &str = "body{margin:0}p{margin:0;font-size:40px}";

#[test]
fn the_used_size_matches_the_x_height_ratio() {
    let (ctx, font) = sans();
    let ratio = ctx.x_height(font, 40.0) / 40.0;
    assert!(ratio > 0.3 && ratio < 0.8, "{ratio}");
    let want = 40.0 * 0.5 / ratio;
    let f = fragments(&format!("{BASE}p{{font-size-adjust:0.5}}"), "<p>Hello");
    assert_eq!(f.len(), 1);
    assert!((f[0].1 - want).abs() < 0.01, "{f:?} {want}");
    // Shaped at the used size: the same width as the face's own shaping there.
    let shaped = ctx.shape(font, want, "Hello").width;
    assert!((f[0].2 - shaped).abs() < 0.01 * shaped, "{f:?} {shaped}");
}

#[test]
fn none_and_the_initial_value_keep_the_size() {
    for css in ["", "font-size-adjust:none"] {
        let f = fragments(&format!("{BASE}p{{{css}}}"), "<p>Hello");
        assert_eq!(f[0].1, 40.0, "{css}");
    }
}

#[test]
fn em_lengths_keep_the_computed_size() {
    let css = format!("{BASE}p{{font-size-adjust:0.5;text-indent:1em}}");
    let f = fragments(&css, "<p>Hello");
    // `text-indent: 1em` is 40 px (the computed `font-size`), not the used size.
    assert!((f[0].3 - 40.0).abs() < 0.01, "{f:?}");
    assert!(f[0].1 < 40.0, "{f:?}");
}

#[test]
fn kerning_reaches_the_shaper() {
    // The bundled face kerns "AV"; `auto` (the initial value) keeps that.
    let auto = width(BASE, "<p>AV");
    let normal = width(&format!("{BASE}p{{font-kerning:normal}}"), "<p>AV");
    let none = width(&format!("{BASE}p{{font-kerning:none}}"), "<p>AV");
    assert!((auto - normal).abs() < 0.01, "auto {auto} normal {normal}");
    assert!(none > normal, "none {none} normal {normal}");
}
