//! Tests for `-webkit-text-stroke` painting (`DisplayItem::TextStroke`): a stroked glyph, a
//! transparent fill with a stroke, a zero width that draws nothing extra, clamping and the
//! display-list emission of the item.

use super::*;
use lode_layout::{BoxKind, Dimensions, LayoutBox, LayoutTree, Size};
use lode_text::{Family, FontContext, FontQuery};

fn shaped(f: &FontContext, s: &str, size: f32) -> (FontId, std::sync::Arc<[ShapedGlyph]>) {
    let font = f.select(&FontQuery {
        family: Family::SansSerif,
        weight: 400,
        italic: false,
    });
    (font, f.shape(font, size, s).glyphs.into())
}

fn text_item(
    font: FontId,
    glyphs: std::sync::Arc<[ShapedGlyph]>,
    origin: Point,
    size: f32,
    color: Color,
) -> DisplayItem {
    DisplayItem::Text {
        origin,
        font,
        font_size: size,
        color,
        glyphs,
        font_palette: Default::default(),
        skew: 0.0,
        vertical: None,
    }
}

#[allow(clippy::too_many_arguments)]
fn stroke_item(
    font_size: f32,
    glyphs: std::sync::Arc<[ShapedGlyph]>,
    origin: Point,
    width: f32,
    color: Color,
) -> DisplayItem {
    DisplayItem::TextStroke {
        origin,
        font_size,
        color,
        width,
        glyphs,
        skew: 0.0,
        vertical: None,
    }
}

fn render(items: Vec<DisplayItem>, f: &FontContext) -> Image {
    let l = DisplayList {
        background: Color::WHITE,
        items,
    };
    rasterize(&l, f, 200, 140, 1.0)
}

fn is_white(p: [u8; 4]) -> bool {
    p[0] > 245 && p[1] > 245 && p[2] > 245
}

fn count(img: &Image, pred: impl Fn([u8; 4]) -> bool) -> usize {
    (0..img.height)
        .flat_map(|y| (0..img.width).map(move |x| (x, y)))
        .filter(|&(x, y)| pred(img.pixel(x, y)))
        .count()
}

fn is_red(p: [u8; 4]) -> bool {
    p[0] > 200 && p[1] < 80 && p[2] < 80
}

fn is_dark(p: [u8; 4]) -> bool {
    p[0] < 80 && p[1] < 80 && p[2] < 80
}

const ORIGIN: Point = Point { x: 30.0, y: 100.0 };
const SIZE: f32 = 80.0;

#[test]
fn a_stroked_glyph_draws_the_outline_around_the_fill() {
    let f = FontContext::with_bundled_fonts();
    let (font, glyphs) = shaped(&f, "H", SIZE);
    let plain = render(
        vec![text_item(font, glyphs.clone(), ORIGIN, SIZE, Color::BLACK)],
        &f,
    );
    assert_eq!(count(&plain, is_red), 0);
    let stroked = render(
        vec![
            text_item(font, glyphs.clone(), ORIGIN, SIZE, Color::BLACK),
            stroke_item(SIZE, glyphs, ORIGIN, 4.0, Color::rgb(255, 0, 0)),
        ],
        &f,
    );
    // The stroke adds red ink and keeps the black fill (a 4px stroke reaches 2px into the
    // 80px glyph's ~9px stems).
    assert!(count(&stroked, is_red) > 100, "a red stroke appears");
    assert!(count(&stroked, is_dark) > 200, "the fill is still painted");
    // The stroke widens the ink around the fill.
    let ink = |img: &Image| count(img, |p| !is_white(p));
    assert!(ink(&stroked) > ink(&plain), "the stroke extends the ink");
    // A red pixel exists left of the fill's leftmost ink column.
    let left = (0..plain.width)
        .find(|&x| (0..plain.height).any(|y| !is_white(plain.pixel(x, y))))
        .unwrap();
    assert!(
        (0..left).any(|x| (0..plain.height).any(|y| is_red(stroked.pixel(x, y)))),
        "stroke outside the fill"
    );
}

#[test]
fn transparent_fill_with_a_stroke_draws_only_the_outline() {
    let f = FontContext::with_bundled_fonts();
    let (font, glyphs) = shaped(&f, "H", SIZE);
    let plain = render(
        vec![text_item(font, glyphs.clone(), ORIGIN, SIZE, Color::BLACK)],
        &f,
    );
    let outline = render(
        vec![
            text_item(font, glyphs.clone(), ORIGIN, SIZE, Color::TRANSPARENT),
            stroke_item(SIZE, glyphs, ORIGIN, 4.0, Color::rgb(255, 0, 0)),
        ],
        &f,
    );
    assert!(count(&outline, is_red) > 100, "the stroke is painted");
    assert_eq!(count(&outline, is_dark), 0, "no fill is painted");
    // An interior pixel of the fill stays white: only the outline is stroked.
    let mut interior = None;
    'search: for y in 3..plain.height - 3 {
        for x in 3..plain.width - 3 {
            if (y - 3..=y + 3).all(|yy| (x - 3..=x + 3).all(|xx| is_dark(plain.pixel(xx, yy)))) {
                interior = Some((x, y));
                break 'search;
            }
        }
    }
    let (x, y) = interior.expect("a fill interior pixel");
    assert!(
        is_white(outline.pixel(x, y)),
        "the interior of the stroke is not filled: {:?}",
        outline.pixel(x, y)
    );
}

#[test]
fn zero_width_and_transparent_stroke_draw_nothing_extra() {
    let f = FontContext::with_bundled_fonts();
    let (font, glyphs) = shaped(&f, "H", SIZE);
    let plain = render(
        vec![text_item(font, glyphs.clone(), ORIGIN, SIZE, Color::BLACK)],
        &f,
    );
    let zero = render(
        vec![
            text_item(font, glyphs.clone(), ORIGIN, SIZE, Color::BLACK),
            stroke_item(SIZE, glyphs.clone(), ORIGIN, 0.0, Color::rgb(255, 0, 0)),
        ],
        &f,
    );
    assert_eq!(zero, plain, "a zero-width stroke draws nothing");
    let transparent = render(
        vec![
            text_item(font, glyphs.clone(), ORIGIN, SIZE, Color::BLACK),
            stroke_item(SIZE, glyphs, ORIGIN, 8.0, Color::TRANSPARENT),
        ],
        &f,
    );
    assert_eq!(transparent, plain, "a transparent stroke draws nothing");
    assert_eq!(count(&plain, is_red), 0);
}

#[test]
fn hostile_widths_and_colours_never_panic() {
    let f = FontContext::with_bundled_fonts();
    let (font, glyphs) = shaped(&f, "H", SIZE);
    for width in [
        f32::NAN,
        f32::INFINITY,
        f32::NEG_INFINITY,
        -5.0,
        1e30,
        MAX_STROKE,
    ] {
        let img = render(
            vec![
                text_item(font, glyphs.clone(), ORIGIN, SIZE, Color::TRANSPARENT),
                stroke_item(SIZE, glyphs.clone(), ORIGIN, width, Color::rgb(255, 0, 0)),
            ],
            &f,
        );
        if width.is_finite() && width > 0.0 {
            assert!(count(&img, is_red) > 0, "width {width} paints");
        } else {
            assert_eq!(count(&img, is_red), 0, "width {width} paints nothing");
        }
    }
}

const MAX_STROKE: f32 = lode_css::MAX_TEXT_STROKE_WIDTH;

fn box_with_fragment(
    f: &FontContext,
    stroke_width: f32,
    stroke_color: Color,
    paint_order: lode_css::PaintOrder,
) -> LayoutBox {
    let (font, glyphs) = shaped(f, "H", SIZE);
    let style = lode_css::ComputedStyle::default();
    let mut b = LayoutBox {
        order: Default::default(),
        kind: BoxKind::Block,
        node: None,
        style: lode_css::SharedStyle::new(style),
        dimensions: Dimensions {
            content: Rect {
                x: 0.0,
                y: 0.0,
                width: 200.0,
                height: 140.0,
            },
            ..Default::default()
        },
        children: Default::default(),
        lines: Default::default(),
        marker: None,
        replaced: None,
        tracks: None,
    };
    *b.lines = vec![lode_layout::LineBox {
        rect: Rect {
            x: 30.0,
            y: 20.0,
            width: 80.0,
            height: 100.0,
        },
        baseline: 100.0,
        fragments: vec![lode_layout::TextFragment {
            node: lode_dom::Document::new().root(),
            text: "H".into(),
            font,
            font_size: SIZE,
            color: Color::BLACK,
            stroke_width,
            stroke_color,
            paint_order,
            font_palette: Default::default(),
            origin: ORIGIN,
            glyphs,
            width: 80.0,
            decorations: vec![],
            shadows: vec![],
            opacity: 1.0,
            visible: true,
            hittable: true,
            skew: 0.0,
            emphasis: None,
            selection: None,
            find: Vec::new(),
            custom: None,
            option_selected: false,
            option_hovered: false,
            vertical: None,
        }],
        atomics: vec![],
        inline_boxes: vec![],
        vertical: false,
    }];
    b
}

fn list_kinds(b: LayoutBox) -> Vec<&'static str> {
    let tree = LayoutTree {
        root: Some(b),
        viewport: Size {
            width: 200.0,
            height: 140.0,
        },
        document_height: 140.0,
        document_width: 200.0,
        canvas_background: Color::WHITE,
        scroll_offsets: Default::default(),
        tree_order: Default::default(),
    };
    build_display_list(&tree)
        .items
        .iter()
        .filter_map(|i| match i {
            DisplayItem::Text { .. } => Some("text"),
            DisplayItem::TextStroke { .. } => Some("stroke"),
            _ => None,
        })
        .collect()
}

#[test]
fn display_list_emits_the_stroke_after_the_fill_and_not_at_zero_width() {
    let f = FontContext::with_bundled_fonts();
    let normal = lode_css::PaintOrder::NORMAL;
    assert_eq!(
        list_kinds(box_with_fragment(&f, 5.0, Color::rgb(255, 0, 0), normal)),
        ["text", "stroke"]
    );
    // Zero width and a transparent stroke colour emit no stroke item.
    assert_eq!(
        list_kinds(box_with_fragment(&f, 0.0, Color::rgb(255, 0, 0), normal)),
        ["text"]
    );
    assert_eq!(
        list_kinds(box_with_fragment(&f, 5.0, Color::TRANSPARENT, normal)),
        ["text"]
    );
    // Hostile widths are clamped, never dropped for a finite positive value.
    assert_eq!(
        list_kinds(box_with_fragment(&f, 1e9, Color::rgb(255, 0, 0), normal)),
        ["text", "stroke"]
    );
    assert_eq!(
        list_kinds(box_with_fragment(
            &f,
            f32::NAN,
            Color::rgb(255, 0, 0),
            normal
        )),
        ["text"]
    );
}

fn render_box(b: LayoutBox, f: &FontContext) -> Image {
    let tree = LayoutTree {
        root: Some(b),
        viewport: Size {
            width: 200.0,
            height: 140.0,
        },
        document_height: 140.0,
        document_width: 200.0,
        canvas_background: Color::WHITE,
        scroll_offsets: Default::default(),
        tree_order: Default::default(),
    };
    let list = build_display_list(&tree);
    rasterize(&list, f, 200, 140, 1.0)
}

fn paint_order(decl: &str) -> lode_css::PaintOrder {
    use lode_dom::{Attribute, Document};
    let mut doc = Document::new();
    let root = doc.root();
    let el = doc.create_element(
        "div",
        vec![Attribute::new("style", format!("paint-order: {decl}"))],
    );
    doc.append_child(root, el).unwrap();
    lode_css::compute_styles(&doc, &[])
        .get(el)
        .unwrap()
        .paint_order
}

#[test]
fn paint_order_decides_whether_the_stroke_is_under_or_over_the_fill() {
    let f = FontContext::with_bundled_fonts();
    // A thick stroke (20px) covers the stems of an 80px H entirely: with the stroke over the
    // fill the stem pixels are red, with the stroke under the fill they are black.
    let plain = render_box(
        box_with_fragment(&f, 0.0, Color::rgb(255, 0, 0), lode_css::PaintOrder::NORMAL),
        &f,
    );
    let (x, y) = (32..198)
        .flat_map(|x| (2..138).map(move |y| (x, y)))
        .find(|&(x, y)| {
            (y - 1..=y + 1).all(|yy| (x - 1..=x + 1).all(|xx| is_dark(plain.pixel(xx, yy))))
        })
        .expect("a stem interior pixel");
    let over = render_box(
        box_with_fragment(&f, 20.0, Color::rgb(255, 0, 0), paint_order("normal")),
        &f,
    );
    let under = render_box(
        box_with_fragment(&f, 20.0, Color::rgb(255, 0, 0), paint_order("stroke")),
        &f,
    );
    assert!(
        is_red(over.pixel(x, y)),
        "normal paints the stroke over the fill: {:?}",
        over.pixel(x, y)
    );
    assert!(
        is_dark(under.pixel(x, y)),
        "paint-order: stroke paints the fill over the stroke: {:?}",
        under.pixel(x, y)
    );
    // Both orders paint the stroke outside the fill.
    let left = (0..80)
        .find(|&x| (0..140).any(|y| is_dark(plain.pixel(x, y))))
        .unwrap();
    assert!((0..left).any(|x| (0..140).any(|y| is_red(over.pixel(x, y)))));
    assert!((0..left).any(|x| (0..140).any(|y| is_red(under.pixel(x, y)))));
    // `markers` does not change the order of fill and stroke.
    assert_eq!(
        list_kinds(box_with_fragment(
            &f,
            5.0,
            Color::rgb(255, 0, 0),
            paint_order("markers fill stroke")
        )),
        ["text", "stroke"]
    );
    assert_eq!(
        list_kinds(box_with_fragment(
            &f,
            5.0,
            Color::rgb(255, 0, 0),
            paint_order("markers stroke fill")
        )),
        ["stroke", "text"]
    );
}
