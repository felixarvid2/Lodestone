//! Layout tests on hand-built DOMs with hand-set computed styles. Most use a
//! deterministic fake text system: every character advances `0.5 * size`,
//! ascent/descent/line gap are `0.8 / 0.2 / 0.2 * size` (normal line height
//! `1.2 * size`), and lines may break after spaces.

use lode_css::{
    BaselineSource, BoxSizing, Color, ComputedStyle, Display, Edges, LengthPercentage as LP,
    LengthPercentageAuto as LPA, LineHeight, Overflow, Position, StyledDocument, TabSize,
    TextAlign, TextAlignLast, TextJustify, TextTransform, WhiteSpace,
};
use lode_dom::{Document, NodeId};
use lode_text::{
    BreakOpportunity, DecorationMetrics, FontId, FontMetrics, FontQuery, ShapedGlyph, ShapedRun,
};

use crate::text_system::TextSystem;
use crate::{BoxKind, LayoutBox, LayoutTree, Size};

// The layout functions of the tests return the tree in document coordinates
// ([`LayoutTree::into_absolute`]): the tests assert absolute geometry, and the converted tree
// carries exactly the same geometry as the parent-relative one (`tests::coords` checks the
// relative contract itself and the round trip).
fn layout_with<T: TextSystem>(
    doc: &Document,
    styles: &lode_css::StyledDocument,
    text: &T,
    viewport: Size,
    cache: Option<&crate::LayoutCache>,
) -> LayoutTree {
    crate::layout_with(doc, styles, text, viewport, cache).into_absolute()
}

fn layout_images<T: TextSystem>(
    doc: &Document,
    styles: &lode_css::StyledDocument,
    text: &T,
    viewport: Size,
    cache: Option<&crate::LayoutCache>,
    images: &crate::replaced::ImageMap,
) -> LayoutTree {
    crate::layout_images(doc, styles, text, viewport, cache, images).into_absolute()
}

mod anchor;
mod aspect;
mod bfc;
mod block_alignment;
mod block_reuse;
mod box_reuse;
mod contain_intrinsic;
mod coords;
mod details_content;
mod emphasis;
mod flex_once;
mod float_lines;
mod floats;
mod font_features;
mod font_metrics;
mod font_size_adjust;
mod font_variations;
mod forms;
mod generated;
mod grid_baseline;
mod grid_calc_size;
mod grid_lanes;
mod grid_part2;
mod grid_subgrid;
mod grid_tests;
mod marks;
mod multicol;
mod replaced;
mod rtl_layout;
mod ruby;
mod scrollbar_gutter;
mod shape_outside;
mod size_keywords;
mod small_caps;
mod stack;
mod table;
mod table_collapse;
mod table_minmax;
mod table_part2;
mod table_part3;
mod text_spacing;
mod text_stroke;
mod vertical;
mod zoom;

struct FakeText;

/// UAX #14 class ID, roughly: breaks are allowed between two of these.
fn is_ideograph(c: char) -> bool {
    ('\u{4E00}'..='\u{9FFF}').contains(&c)
}

impl TextSystem for FakeText {
    fn select(&self, q: &FontQuery) -> FontId {
        FontId(q.weight / 100)
    }
    fn metrics(&self, _font: FontId, size: f32) -> FontMetrics {
        FontMetrics {
            ascent: 0.8 * size,
            descent: 0.2 * size,
            line_gap: 0.2 * size,
        }
    }
    fn decoration_metrics(&self, _font: FontId, size: f32) -> DecorationMetrics {
        DecorationMetrics {
            underline_offset: 0.15 * size,
            underline_thickness: 0.1 * size,
        }
    }
    fn shape(&self, font: FontId, size: f32, text: &str) -> ShapedRun {
        let glyphs: Vec<ShapedGlyph> = text
            .char_indices()
            .map(|(i, _)| ShapedGlyph {
                font,
                glyph_id: 1,
                cluster: i as u32,
                x_advance: 0.5 * size,
                x_offset: 0.0,
                y_offset: 0.0,
            })
            .collect();
        let width = glyphs.len() as f32 * 0.5 * size;
        ShapedRun { glyphs, width }
    }
    fn break_opportunities(&self, text: &str) -> Vec<BreakOpportunity> {
        let mut out = Vec::new();
        let mut prev = None;
        for (i, c) in text.char_indices() {
            let ideographs = prev.is_some_and(is_ideograph) && is_ideograph(c);
            if (prev == Some(' ') && c != ' ') || ideographs {
                out.push(BreakOpportunity {
                    offset: i,
                    mandatory: false,
                });
            }
            prev = Some(c);
        }
        out.push(BreakOpportunity {
            offset: text.len(),
            mandatory: true,
        });
        out
    }
}

const VIEWPORT: Size = Size {
    width: 800.0,
    height: 600.0,
};

struct Doc {
    doc: Document,
    styles: StyledDocument,
}

impl Doc {
    fn new() -> Self {
        Doc {
            doc: Document::new(),
            styles: StyledDocument::default(),
        }
    }

    fn el(&mut self, parent: NodeId, name: &str, style: ComputedStyle) -> NodeId {
        let n = self.doc.create_element(name, vec![]);
        self.doc.append_child(parent, n).unwrap();
        self.styles.set(n, style);
        n
    }

    fn text(&mut self, parent: NodeId, s: &str) -> NodeId {
        let t = self.doc.create_text(s);
        self.doc.append_child(parent, t).unwrap();
        t
    }

    /// `<html><body>` with block styles and no margins; returns (html, body).
    fn html_body(&mut self) -> (NodeId, NodeId) {
        let root = self.doc.root();
        let html = self.el(root, "html", block());
        let body = self.el(html, "body", block());
        (html, body)
    }

    fn layout(&self) -> LayoutTree {
        self.layout_at(VIEWPORT)
    }

    fn layout_at(&self, viewport: Size) -> LayoutTree {
        layout_with(&self.doc, &self.styles, &FakeText, viewport, None)
    }
}

fn block() -> ComputedStyle {
    ComputedStyle {
        display: Display::Block,
        ..ComputedStyle::default()
    }
}

fn inline() -> ComputedStyle {
    ComputedStyle::default()
}

fn sized(height: f32) -> ComputedStyle {
    ComputedStyle {
        height: LPA::Px(height),
        ..block()
    }
}

fn margins(top: f32, bottom: f32) -> Edges<LPA> {
    Edges {
        top: LPA::Px(top),
        right: LPA::Px(0.0),
        bottom: LPA::Px(bottom),
        left: LPA::Px(0.0),
    }
}

/// Finds the box generated by `node`.
fn find(b: &LayoutBox, node: NodeId) -> Option<&LayoutBox> {
    if b.node == Some(node) {
        return Some(b);
    }
    b.children.iter().find_map(|c| find(c, node))
}

fn get(tree: &LayoutTree, node: NodeId) -> &LayoutBox {
    find(tree.root.as_ref().expect("root box"), node).expect("box for node")
}

fn line_texts(b: &LayoutBox) -> Vec<String> {
    b.lines
        .iter()
        .map(|l| {
            l.fragments
                .iter()
                .map(|f| f.text.as_ref())
                .collect::<String>()
        })
        .collect()
}

fn approx(a: f32, b: f32) -> bool {
    (a - b).abs() < 1e-3
}

// ---------------------------------------------------------------- block layout

#[test]
fn block_width_fills_and_height_wraps_children() {
    let mut d = Doc::new();
    let (html, body) = d.html_body();
    d.styles.set(
        body,
        ComputedStyle {
            margin: Edges::all(LPA::Px(8.0)),
            ..block()
        },
    );
    let div = d.el(body, "div", sized(100.0));
    let t = d.layout();
    let b = get(&t, body).dimensions;
    assert_eq!(
        (b.content.x, b.content.y, b.content.width, b.content.height),
        (8.0, 8.0, 784.0, 100.0)
    );
    let dv = get(&t, div).dimensions;
    assert_eq!(
        (dv.content.x, dv.content.y, dv.content.width),
        (8.0, 8.0, 784.0)
    );
    let h = get(&t, html).dimensions;
    assert_eq!((h.content.width, h.content.height), (800.0, 116.0));
    assert_eq!(t.document_height, 600.0);
}

#[test]
fn padding_border_margin_accumulate() {
    let mut d = Doc::new();
    let (_, body) = d.html_body();
    let style = ComputedStyle {
        width: LPA::Px(200.0),
        padding: Edges::all(LP::Px(10.0)),
        border_width: Edges::all(5.0),
        margin: Edges::all(LPA::Px(20.0)),
        height: LPA::Px(50.0),
        ..block()
    };
    let div = d.el(body, "div", style);
    let next = d.el(body, "div", sized(10.0));
    let t = d.layout();
    let dims = get(&t, div).dimensions;
    assert_eq!((dims.content.x, dims.content.y), (35.0, 35.0));
    assert_eq!(dims.border_box().width, 230.0);
    assert_eq!(
        dims.margin_box(),
        crate::Rect {
            x: 0.0,
            y: 0.0,
            width: 800.0,
            height: 120.0
        }
    );
    assert_eq!(
        dims.margin.right, 550.0,
        "over-constrained: margin-right absorbs"
    );
    assert_eq!(get(&t, next).dimensions.content.y, 120.0);
}

#[test]
fn auto_margins_center_a_sized_block() {
    let mut d = Doc::new();
    let (_, body) = d.html_body();
    let style = ComputedStyle {
        width: LPA::Px(200.0),
        margin: Edges {
            left: LPA::Auto,
            right: LPA::Auto,
            ..Edges::all(LPA::Px(0.0))
        },
        ..block()
    };
    let div = d.el(body, "div", style);
    let one_auto = ComputedStyle {
        width: LPA::Px(200.0),
        margin: Edges {
            left: LPA::Auto,
            ..Edges::all(LPA::Px(0.0))
        },
        ..block()
    };
    let right = d.el(body, "div", one_auto);
    let t = d.layout();
    let dims = get(&t, div).dimensions;
    assert_eq!(
        (dims.content.x, dims.margin.left, dims.margin.right),
        (300.0, 300.0, 300.0)
    );
    assert_eq!(get(&t, right).dimensions.content.x, 600.0);
}

#[test]
fn auto_margins_of_an_over_wide_block_are_zero() {
    let mut d = Doc::new();
    let (_, body) = d.html_body();
    let style = ComputedStyle {
        width: LPA::Px(1000.0),
        margin: Edges {
            left: LPA::Auto,
            right: LPA::Auto,
            ..Edges::all(LPA::Px(0.0))
        },
        ..block()
    };
    let div = d.el(body, "div", style);
    let t = d.layout();
    let dims = get(&t, div).dimensions;
    assert_eq!(
        (dims.content.x, dims.content.width, dims.margin.right),
        (0.0, 1000.0, -200.0)
    );
}

#[test]
fn percentages_resolve_against_containing_block_width() {
    let mut d = Doc::new();
    let (_, body) = d.html_body();
    let style = ComputedStyle {
        width: LPA::Percent(50.0),
        padding: Edges {
            top: LP::Percent(10.0),
            left: LP::Percent(10.0),
            ..Edges::all(LP::Px(0.0))
        },
        margin: Edges {
            left: LPA::Percent(25.0),
            ..Edges::all(LPA::Px(0.0))
        },
        ..block()
    };
    let div = d.el(body, "div", style);
    let inner = d.el(
        div,
        "div",
        ComputedStyle {
            width: LPA::Percent(50.0),
            ..block()
        },
    );
    let t = d.layout();
    let dims = get(&t, div).dimensions;
    assert_eq!(dims.content.width, 400.0);
    assert_eq!(dims.padding.left, 80.0);
    assert_eq!(
        dims.padding.top, 80.0,
        "vertical padding uses the width too"
    );
    assert_eq!(dims.margin.left, 200.0);
    assert_eq!(dims.content.x, 280.0);
    assert_eq!(get(&t, inner).dimensions.content.width, 200.0);
}

#[test]
fn explicit_and_percentage_heights() {
    let mut d = Doc::new();
    let (html, body) = d.html_body();
    d.styles.set(
        html,
        ComputedStyle {
            height: LPA::Percent(100.0),
            ..block()
        },
    );
    d.styles.set(
        body,
        ComputedStyle {
            height: LPA::Percent(50.0),
            ..block()
        },
    );
    let half = d.el(
        body,
        "div",
        ComputedStyle {
            height: LPA::Percent(50.0),
            ..block()
        },
    );
    let auto_parent = d.el(body, "div", block());
    let unresolvable = d.el(
        auto_parent,
        "div",
        ComputedStyle {
            height: LPA::Percent(50.0),
            ..block()
        },
    );
    let t = d.layout();
    assert_eq!(get(&t, html).dimensions.content.height, 600.0);
    assert_eq!(get(&t, body).dimensions.content.height, 300.0);
    assert_eq!(get(&t, half).dimensions.content.height, 150.0);
    assert_eq!(
        get(&t, unresolvable).dimensions.content.height,
        0.0,
        "auto parent: % height is auto"
    );
    assert_eq!(get(&t, auto_parent).dimensions.content.y, 150.0);
}

// ---------------------------------------------------------------- margin collapsing

fn sibling_gap(bottom: f32, top: f32) -> f32 {
    let mut d = Doc::new();
    let (_, body) = d.html_body();
    let a = d.el(
        body,
        "div",
        ComputedStyle {
            margin: margins(0.0, bottom),
            ..sized(10.0)
        },
    );
    let b = d.el(
        body,
        "div",
        ComputedStyle {
            margin: margins(top, 0.0),
            ..sized(10.0)
        },
    );
    let t = d.layout();
    let a = get(&t, a).dimensions.border_box();
    get(&t, b).dimensions.border_box().y - (a.y + a.height)
}

#[test]
fn sibling_margins_collapse() {
    assert_eq!(sibling_gap(20.0, 30.0), 30.0);
    assert_eq!(sibling_gap(30.0, 20.0), 30.0);
    assert_eq!(sibling_gap(20.0, -5.0), 15.0);
    assert_eq!(sibling_gap(-10.0, -5.0), -10.0);
    assert_eq!(sibling_gap(-10.0, 0.0), -10.0);
}

#[test]
fn parent_and_first_child_top_margins_collapse() {
    let mut d = Doc::new();
    let (_, body) = d.html_body();
    let parent = d.el(
        body,
        "div",
        ComputedStyle {
            margin: margins(10.0, 0.0),
            ..block()
        },
    );
    let child = d.el(
        parent,
        "div",
        ComputedStyle {
            margin: margins(30.0, 0.0),
            ..sized(10.0)
        },
    );
    let t = d.layout();
    assert_eq!(get(&t, parent).dimensions.border_box().y, 30.0);
    assert_eq!(get(&t, child).dimensions.border_box().y, 30.0);
    assert_eq!(get(&t, parent).dimensions.content.height, 10.0);
    // The body (no border/padding) collapses too, but the root never does.
    assert_eq!(get(&t, body).dimensions.content.y, 30.0);
}

#[test]
fn padding_or_border_prevents_parent_child_collapse() {
    for (padding, border) in [(1.0, 0.0), (0.0, 1.0)] {
        let mut d = Doc::new();
        let (_, body) = d.html_body();
        let parent = d.el(
            body,
            "div",
            ComputedStyle {
                margin: margins(10.0, 10.0),
                padding: Edges::all(LP::Px(padding)),
                border_width: Edges::all(border),
                ..block()
            },
        );
        let child = d.el(
            parent,
            "div",
            ComputedStyle {
                margin: margins(30.0, 20.0),
                ..sized(10.0)
            },
        );
        let next = d.el(body, "div", sized(5.0));
        let t = d.layout();
        let p = get(&t, parent).dimensions;
        assert_eq!(p.border_box().y, 10.0);
        assert_eq!(get(&t, child).dimensions.border_box().y, 41.0);
        assert_eq!(p.content.height, 60.0, "child margins stay inside");
        assert_eq!(get(&t, next).dimensions.border_box().y, 10.0 + 62.0 + 10.0);
    }
}

#[test]
fn last_child_bottom_margin_collapses_only_with_auto_height() {
    let mut d = Doc::new();
    let (_, body) = d.html_body();
    let parent = d.el(
        body,
        "div",
        ComputedStyle {
            margin: margins(0.0, 10.0),
            ..block()
        },
    );
    d.el(
        parent,
        "div",
        ComputedStyle {
            margin: margins(0.0, 25.0),
            ..sized(10.0)
        },
    );
    let next = d.el(body, "div", sized(5.0));
    let fixed = d.el(
        body,
        "div",
        ComputedStyle {
            margin: margins(0.0, 10.0),
            ..sized(40.0)
        },
    );
    d.el(
        fixed,
        "div",
        ComputedStyle {
            margin: margins(0.0, 25.0),
            ..sized(10.0)
        },
    );
    let after_fixed = d.el(body, "div", sized(5.0));
    let t = d.layout();
    assert_eq!(get(&t, parent).dimensions.content.height, 10.0);
    assert_eq!(get(&t, next).dimensions.border_box().y, 35.0);
    assert_eq!(get(&t, fixed).dimensions.border_box().y, 40.0);
    assert_eq!(
        get(&t, after_fixed).dimensions.border_box().y,
        90.0,
        "fixed height: only its own margin"
    );
}

#[test]
fn empty_blocks_collapse_through() {
    let mut d = Doc::new();
    let (_, body) = d.html_body();
    let a = d.el(
        body,
        "div",
        ComputedStyle {
            margin: margins(0.0, 10.0),
            ..sized(10.0)
        },
    );
    let empty = d.el(
        body,
        "div",
        ComputedStyle {
            margin: margins(20.0, 30.0),
            ..block()
        },
    );
    let nested_empty = d.el(body, "div", block());
    d.el(
        nested_empty,
        "div",
        ComputedStyle {
            margin: margins(40.0, 0.0),
            ..block()
        },
    );
    let b = d.el(
        body,
        "div",
        ComputedStyle {
            margin: margins(5.0, 0.0),
            ..sized(10.0)
        },
    );
    let t = d.layout();
    assert_eq!(get(&t, a).dimensions.border_box().y, 0.0);
    assert_eq!(get(&t, empty).dimensions.border_box().height, 0.0);
    assert_eq!(
        get(&t, b).dimensions.border_box().y,
        10.0 + 40.0,
        "max(10, 20, 30, 40, 5)"
    );
}

#[test]
fn empty_block_with_height_does_not_collapse_through() {
    let mut d = Doc::new();
    let (_, body) = d.html_body();
    let a = d.el(
        body,
        "div",
        ComputedStyle {
            margin: margins(10.0, 10.0),
            ..sized(20.0)
        },
    );
    let b = d.el(
        body,
        "div",
        ComputedStyle {
            margin: margins(10.0, 0.0),
            ..sized(10.0)
        },
    );
    let t = d.layout();
    assert_eq!(get(&t, a).dimensions.border_box().y, 10.0);
    assert_eq!(get(&t, b).dimensions.border_box().y, 40.0);
}

#[test]
fn root_margins_do_not_collapse_with_body() {
    let mut d = Doc::new();
    let (html, body) = d.html_body();
    d.styles.set(
        html,
        ComputedStyle {
            margin: margins(5.0, 5.0),
            ..block()
        },
    );
    d.styles.set(
        body,
        ComputedStyle {
            margin: margins(8.0, 8.0),
            ..sized(100.0)
        },
    );
    let t = d.layout();
    assert_eq!(get(&t, body).dimensions.border_box().y, 13.0);
    let root = t.root.as_ref().unwrap().dimensions;
    assert_eq!(root.content.height, 116.0);
    assert_eq!(root.margin_box().height, 126.0);
}

// ---------------------------------------------------------------- box generation

#[test]
fn display_none_and_unstyled_elements_are_skipped() {
    let mut d = Doc::new();
    let (_, body) = d.html_body();
    let hidden = d.el(
        body,
        "div",
        ComputedStyle {
            display: Display::None,
            ..sized(100.0)
        },
    );
    d.el(hidden, "div", sized(100.0));
    let unstyled = d.doc.create_element("div", vec![]);
    d.doc.append_child(body, unstyled).unwrap();
    let c = d.doc.create_comment("comment");
    d.doc.append_child(body, c).unwrap();
    let shown = d.el(body, "div", sized(10.0));
    let t = d.layout();
    let b = get(&t, body);
    assert_eq!(b.children.len(), 1);
    assert_eq!(b.children[0].node, Some(shown));
    assert_eq!(get(&t, shown).dimensions.content.y, 0.0);
}

#[test]
fn root_display_none_or_missing_has_no_box() {
    let mut d = Doc::new();
    let root = d.doc.root();
    d.el(
        root,
        "html",
        ComputedStyle {
            display: Display::None,
            ..block()
        },
    );
    let t = d.layout();
    assert!(t.root.is_none());
    assert_eq!(t.document_height, 600.0);
    let empty = Doc::new().layout();
    assert!(empty.root.is_none());
    assert_eq!(empty.canvas_background, Color::TRANSPARENT);
}

#[test]
fn inline_root_is_blockified() {
    let mut d = Doc::new();
    let root = d.doc.root();
    let html = d.el(root, "html", inline());
    d.el(html, "div", sized(10.0));
    let t = d.layout();
    let r = t.root.as_ref().unwrap();
    assert_eq!(
        (
            r.kind,
            r.dimensions.content.width,
            r.dimensions.content.height
        ),
        (BoxKind::Block, 800.0, 10.0)
    );
}

#[test]
fn mixed_content_gets_anonymous_blocks() {
    let mut d = Doc::new();
    let (_, body) = d.html_body();
    let div = d.el(body, "div", block());
    let t1 = d.text(div, "before");
    d.el(div, "p", block());
    d.text(div, "  \n ");
    d.el(div, "p", block());
    let span = d.el(div, "span", inline());
    d.text(span, "after");
    let t = d.layout();
    let kinds: Vec<_> = get(&t, div).children.iter().map(|c| c.kind).collect();
    assert_eq!(
        kinds,
        [
            BoxKind::AnonymousBlock,
            BoxKind::Block,
            BoxKind::Block,
            BoxKind::AnonymousBlock
        ]
    );
    let anon = &get(&t, div).children[0];
    assert_eq!(anon.node, None);
    assert_eq!(anon.lines[0].fragments[0].node, t1);
    assert_eq!(line_texts(&get(&t, div).children[3]), ["after"]);
}

#[test]
fn block_inside_inline_is_hoisted() {
    let mut d = Doc::new();
    let (_, body) = d.html_body();
    let span = d.el(body, "span", inline());
    d.text(span, "one");
    let inner = d.el(span, "div", sized(10.0));
    d.text(span, "two");
    let t = d.layout();
    let b = get(&t, body);
    assert_eq!(b.children.len(), 3);
    assert_eq!(b.children[1].node, Some(inner));
    assert_eq!(line_texts(&b.children[0]), ["one"]);
    assert_eq!(line_texts(&b.children[2]), ["two"]);
    assert!(approx(b.children[1].dimensions.content.y, 19.2));
    assert!(approx(b.children[2].dimensions.content.y, 29.2));
}

#[test]
fn inherited_text_style_comes_from_nearest_element() {
    let mut d = Doc::new();
    let (_, body) = d.html_body();
    let p = d.el(body, "p", block());
    d.text(p, "plain ");
    let red = Color::rgb(255, 0, 0);
    let span = d.el(
        p,
        "span",
        ComputedStyle {
            color: red,
            font_size: 32.0,
            font_weight: 700,
            ..inline()
        },
    );
    d.text(span, "big");
    let t = d.layout();
    let frags = &get(&t, p).lines[0].fragments;
    assert_eq!(frags.len(), 2);
    assert_eq!((frags[0].color, frags[0].font_size), (Color::BLACK, 16.0));
    assert_eq!(
        (frags[1].color, frags[1].font_size, frags[1].font),
        (red, 32.0, lode_text::FontId(7))
    );
    assert_eq!(frags[1].origin.x, frags[0].width);
}

// ---------------------------------------------------------------- inline layout

#[test]
fn whitespace_collapses_across_inline_boundaries() {
    let mut d = Doc::new();
    let (_, body) = d.html_body();
    let p = d.el(body, "p", block());
    d.text(p, "\n  Hello   ");
    let span = d.el(p, "span", inline());
    d.text(span, "  world \t");
    d.text(p, "  !  ");
    let t = d.layout();
    let pb = get(&t, p);
    assert_eq!(line_texts(pb), ["Hello world !"]);
    let frags = &pb.lines[0].fragments;
    assert_eq!(
        frags.iter().map(|f| f.text.as_ref()).collect::<Vec<_>>(),
        ["Hello ", "world ", "!"]
    );
    assert_eq!(frags[2].width, 8.0, "trailing space removed");
    assert_eq!(frags[2].origin.x, 12.0 * 8.0);
}

#[test]
fn whitespace_only_block_has_no_lines() {
    let mut d = Doc::new();
    let (_, body) = d.html_body();
    let p = d.el(body, "p", block());
    d.text(p, "  \n\t ");
    let empty = d.el(body, "p", block());
    let t = d.layout();
    assert!(get(&t, p).lines.is_empty());
    assert_eq!(get(&t, p).dimensions.content.height, 0.0);
    assert!(get(&t, empty).lines.is_empty());
}

#[test]
fn lines_wrap_at_a_narrow_width() {
    let mut d = Doc::new();
    let (_, body) = d.html_body();
    let p = d.el(
        body,
        "p",
        ComputedStyle {
            width: LPA::Px(100.0),
            ..block()
        },
    );
    // 8px per character: 12 characters fit in 100px.
    d.text(p, "aaa bbb ccc ddd eee fff supercalifragilistic ggg");
    let t = d.layout();
    let pb = get(&t, p);
    assert_eq!(
        line_texts(pb),
        ["aaa bbb ccc", "ddd eee fff", "supercalifragilistic", "ggg"]
    );
    for line in &pb.lines {
        let w: f32 = line.fragments.iter().map(|f| f.width).sum();
        let text: String = line.fragments.iter().map(|f| f.text.as_ref()).collect();
        assert!(w <= 100.0 || !text.contains(' '), "line {text:?} is {w}px");
        assert!(!text.ends_with(' '));
    }
    assert_eq!(
        pb.lines[2].fragments[0].width, 160.0,
        "unbreakable word overflows"
    );
    assert!(approx(pb.dimensions.content.height, 4.0 * 19.2));
    for (i, line) in pb.lines.iter().enumerate() {
        assert!(approx(line.rect.y, i as f32 * 19.2));
        assert!(approx(line.baseline, line.rect.y + 12.8 + 1.6));
    }
}

#[test]
fn zero_width_puts_every_word_on_its_own_line() {
    let mut d = Doc::new();
    let (_, body) = d.html_body();
    let p = d.el(
        body,
        "p",
        ComputedStyle {
            width: LPA::Px(0.0),
            ..block()
        },
    );
    d.text(p, "a b c");
    let t = d.layout();
    assert_eq!(line_texts(get(&t, p)), ["a", "b", "c"]);
}

#[test]
fn br_forces_line_breaks() {
    let mut d = Doc::new();
    let (_, body) = d.html_body();
    let p = d.el(body, "p", block());
    d.text(p, "one ");
    d.el(p, "br", inline());
    d.text(p, " two");
    d.el(p, "br", inline());
    d.el(p, "br", inline());
    d.text(p, "three");
    d.el(p, "br", inline());
    let only_br = d.el(body, "p", block());
    d.el(only_br, "br", inline());
    let t = d.layout();
    assert_eq!(
        line_texts(get(&t, p)),
        ["one", "two", "", "three"],
        "a trailing <br> adds no line"
    );
    let lines = &get(&t, p).lines;
    assert!(
        approx(lines[2].rect.height, 19.2),
        "an empty line keeps the strut height"
    );
    assert_eq!(get(&t, only_br).lines.len(), 1);
}

#[test]
fn pre_preserves_spaces_and_newlines_without_wrapping() {
    let mut d = Doc::new();
    let (_, body) = d.html_body();
    let pre = d.el(
        body,
        "pre",
        ComputedStyle {
            white_space_collapse: WhiteSpace::Pre.collapse(),
            text_wrap_mode: lode_css::TextWrapMode::Nowrap,
            width: LPA::Px(40.0),
            ..block()
        },
    );
    d.text(pre, "a  b c d e f\n\n\tx\n");
    let t = d.layout();
    let pb = get(&t, pre);
    assert_eq!(line_texts(pb), ["a  b c d e f", "", "\tx"]);
    assert_eq!(
        pb.lines[0].fragments[0].width, 96.0,
        "no wrapping, overflows"
    );
}

#[test]
fn nowrap_collapses_but_never_wraps() {
    let mut d = Doc::new();
    let (_, body) = d.html_body();
    let p = d.el(
        body,
        "p",
        ComputedStyle {
            white_space_collapse: WhiteSpace::Nowrap.collapse(),
            text_wrap_mode: lode_css::TextWrapMode::Nowrap,
            width: LPA::Px(40.0),
            ..block()
        },
    );
    d.text(p, "  a   b   c  d ");
    let t = d.layout();
    assert_eq!(line_texts(get(&t, p)), ["a b c d"]);
}

#[test]
fn nowrap_span_inside_normal_text_stays_together() {
    let mut d = Doc::new();
    let (_, body) = d.html_body();
    let p = d.el(
        body,
        "p",
        ComputedStyle {
            width: LPA::Px(72.0),
            ..block()
        },
    );
    d.text(p, "aa ");
    let span = d.el(
        p,
        "span",
        ComputedStyle {
            white_space_collapse: WhiteSpace::Nowrap.collapse(),
            text_wrap_mode: lode_css::TextWrapMode::Nowrap,
            ..inline()
        },
    );
    d.text(span, "b c d e");
    d.text(p, " ff");
    let t = d.layout();
    assert_eq!(line_texts(get(&t, p)), ["aa", "b c d e", "ff"]);
}

#[test]
fn text_align_shifts_lines() {
    let mut d = Doc::new();
    let (_, body) = d.html_body();
    let mk = |align| ComputedStyle {
        text_align: align,
        width: LPA::Px(200.0),
        ..block()
    };
    let center = d.el(body, "p", mk(TextAlign::Center));
    d.text(center, "abcd ");
    let right = d.el(body, "p", mk(TextAlign::Right));
    d.text(right, "abcd");
    let left = d.el(body, "p", mk(TextAlign::Left));
    d.text(left, "abcd");
    let t = d.layout();
    assert_eq!(get(&t, center).lines[0].fragments[0].origin.x, 84.0);
    assert_eq!(get(&t, right).lines[0].fragments[0].origin.x, 168.0);
    assert_eq!(get(&t, left).lines[0].fragments[0].origin.x, 0.0);
}

#[test]
fn line_height_normal_and_px() {
    let mut d = Doc::new();
    let (_, body) = d.html_body();
    let normal = d.el(body, "p", block());
    d.text(normal, "x");
    let px = d.el(
        body,
        "p",
        ComputedStyle {
            line_height: LineHeight::Px(30.0),
            ..block()
        },
    );
    d.text(px, "x");
    let t = d.layout();
    let n = &get(&t, normal).lines[0];
    assert!(approx(n.rect.height, 19.2));
    assert!(approx(n.baseline, 12.8 + 1.6));
    let p = get(&t, px);
    assert!(approx(p.dimensions.content.y, 19.2));
    let l = &p.lines[0];
    assert!(approx(l.rect.height, 30.0));
    assert!(approx(l.baseline - l.rect.y, 12.8 + 7.0));
    assert!(approx(l.fragments[0].origin.y, l.baseline));
}

#[test]
fn mixed_sizes_share_a_baseline() {
    let mut d = Doc::new();
    let (_, body) = d.html_body();
    let p = d.el(body, "p", block());
    d.text(p, "small ");
    let big = d.el(
        p,
        "span",
        ComputedStyle {
            font_size: 32.0,
            ..inline()
        },
    );
    d.text(big, "BIG");
    let t = d.layout();
    let line = &get(&t, p).lines[0];
    // Big text: ascent 25.6 + half gap 3.2 above, 6.4 + 3.2 below.
    assert!(approx(line.baseline, 28.8));
    assert!(approx(line.rect.height, 28.8 + 9.6));
    assert!(line.fragments.iter().all(|f| f.origin.y == line.baseline));
}

#[test]
fn merged_fragment_keeps_glyph_clusters_consistent() {
    let mut d = Doc::new();
    let (_, body) = d.html_body();
    let p = d.el(body, "p", block());
    d.text(p, "ab cd ef");
    let t = d.layout();
    let frags = &get(&t, p).lines[0].fragments;
    assert_eq!(frags.len(), 1);
    let clusters: Vec<u32> = frags[0].glyphs.iter().map(|g| g.cluster).collect();
    assert_eq!(clusters, (0..8).collect::<Vec<u32>>());
    assert_eq!(frags[0].width, 64.0);
}

// ---------------------------------------------------------------- tree-level

#[test]
fn document_height_stops_at_vertical_clips_and_out_of_flow_subtrees() {
    for (position, overflow_y, expected) in [
        (Position::Static, Overflow::Visible, 1400.),
        (Position::Static, Overflow::Clip, 600.),
        (Position::Static, Overflow::Auto, 600.),
        (Position::Static, Overflow::Hidden, 600.),
        (Position::Absolute, Overflow::Visible, 600.),
        (Position::Fixed, Overflow::Visible, 600.),
    ] {
        let mut d = Doc::new();
        let (html, body) = d.html_body();
        d.styles.set(html, sized(600.));
        let section = d.el(
            body,
            "section",
            ComputedStyle {
                position,
                overflow_y,
                ..sized(100.)
            },
        );
        d.el(section, "div", sized(1400.));
        assert_eq!(
            d.layout().document_height,
            expected,
            "{position:?} {overflow_y:?}"
        );
    }
}

#[test]
fn document_height_covers_content() {
    let mut d = Doc::new();
    let (_, body) = d.html_body();
    d.el(
        body,
        "div",
        ComputedStyle {
            margin: margins(0.0, 50.0),
            ..sized(1000.0)
        },
    );
    let t = d.layout();
    assert_eq!(t.document_height, 1050.0);
    assert_eq!(t.viewport, VIEWPORT);
}

#[test]
fn document_width_covers_horizontal_overflow() {
    let mut d = Doc::new();
    let (_, body) = d.html_body();
    // A box's used width fits its containing block, so horizontal overflow comes from a box
    // that is placed past the viewport's right edge (here an out-of-flow one).
    d.el(
        body,
        "div",
        ComputedStyle {
            position: Position::Absolute,
            width: LPA::Px(1000.0),
            height: LPA::Px(10.0),
            inset: Edges {
                left: LPA::Px(250.0),
                ..Edges::all(LPA::Auto)
            },
            ..block()
        },
    );
    let t = d.layout();
    assert_eq!(t.document_width, 1250.0);
    assert_eq!(t.viewport, VIEWPORT);
    // A document that fits has the viewport's width.
    let mut d = Doc::new();
    let (_, body) = d.html_body();
    d.el(body, "div", sized(100.0));
    assert_eq!(d.layout().document_width, 800.0);
}

#[test]
fn nothing_scrolls_to_a_box_fixed_to_the_viewport() {
    let placed = |position| ComputedStyle {
        position,
        width: LPA::Px(100.0),
        height: LPA::Px(10.0),
        inset: Edges {
            left: LPA::Px(1000.0),
            ..Edges::all(LPA::Auto)
        },
        ..block()
    };
    for (held, expected) in [(false, 800.0), (true, 1100.0)] {
        let mut d = Doc::new();
        let (_, body) = d.html_body();
        let mut outer = block();
        if held {
            outer.contain = lode_css::Contain::LAYOUT;
        }
        let outer = d.el(body, "div", outer);
        let fixed = d.el(outer, "div", placed(Position::Fixed));
        assert_eq!(d.layout().document_width, expected, "held {held}");
        // What is in the fixed box goes with it.
        d.el(fixed, "p", placed(Position::Absolute));
        let expected = if held { 2100.0 } else { 800.0 };
        assert_eq!(d.layout().document_width, expected, "inside, held {held}");
    }
}

#[test]
fn canvas_background_propagates() {
    let blue = Color::rgb(0, 0, 255);
    let green = Color::rgb(0, 255, 0);
    let mut d = Doc::new();
    let (html, body) = d.html_body();
    assert_eq!(d.layout().canvas_background, Color::TRANSPARENT);
    d.styles.set(
        body,
        ComputedStyle {
            background_color: green,
            ..block()
        },
    );
    assert_eq!(d.layout().canvas_background, green, "from body");
    d.styles.set(
        html,
        ComputedStyle {
            background_color: blue,
            ..block()
        },
    );
    assert_eq!(d.layout().canvas_background, blue, "root wins");
    // A `display: none` root has no box but still colours the canvas; its body is ignored.
    d.styles.set(
        html,
        ComputedStyle {
            display: Display::None,
            background_color: blue,
            ..block()
        },
    );
    assert!(d.layout().root.is_none());
    assert_eq!(d.layout().canvas_background, blue, "display: none root");
    d.styles.set(
        html,
        ComputedStyle {
            display: Display::None,
            ..block()
        },
    );
    assert_eq!(
        d.layout().canvas_background,
        Color::TRANSPARENT,
        "transparent display: none root"
    );
    d.styles.set(
        html,
        ComputedStyle {
            background_color: blue,
            ..block()
        },
    );

    let mut svg = Doc::new();
    let root = svg.doc.root();
    let r = svg.el(root, "svg", block());
    svg.el(
        r,
        "body",
        ComputedStyle {
            background_color: green,
            ..block()
        },
    );
    assert_eq!(
        svg.layout().canvas_background,
        Color::TRANSPARENT,
        "only an html root uses body"
    );
}

#[test]
fn propagated_root_background_is_not_painted_twice() {
    let blue = Color::rgb(0, 0, 255);
    let green = Color::rgb(0, 255, 0);
    let mut d = Doc::new();
    let (html, body) = d.html_body();
    d.styles.set(
        html,
        ComputedStyle {
            background_color: blue,
            ..block()
        },
    );
    d.styles.set(
        body,
        ComputedStyle {
            background_color: green,
            ..block()
        },
    );
    let t = d.layout();
    assert_eq!(t.canvas_background, blue);
    assert_eq!(get(&t, html).style.background_color, Color::TRANSPARENT);
    assert_eq!(
        get(&t, body).style.background_color,
        green,
        "body paints its own"
    );
}

#[test]
fn propagated_body_background_is_not_painted_twice() {
    let green = Color::rgb(0, 255, 0);
    let mut d = Doc::new();
    let (html, body) = d.html_body();
    d.styles.set(
        body,
        ComputedStyle {
            background_color: green,
            ..block()
        },
    );
    let t = d.layout();
    assert_eq!(t.canvas_background, green);
    assert_eq!(get(&t, body).style.background_color, Color::TRANSPARENT);
    assert_eq!(get(&t, html).style.background_color, Color::TRANSPARENT);
}

#[test]
fn hidden_root_propagates_nothing() {
    let mut d = Doc::new();
    let (html, body) = d.html_body();
    d.styles.set(
        html,
        ComputedStyle {
            display: Display::None,
            ..block()
        },
    );
    d.styles.set(
        body,
        ComputedStyle {
            background_color: Color::rgb(0, 255, 0),
            ..block()
        },
    );
    let t = d.layout();
    assert!(t.root.is_none());
    assert_eq!(t.canvas_background, Color::TRANSPARENT);
}

#[test]
fn many_inline_elements_lay_out_in_linear_time() {
    const N: usize = 20_000;
    let mut d = Doc::new();
    let (_, body) = d.html_body();
    let p = d.el(body, "p", block());
    for _ in 0..N {
        let s = d.el(p, "span", inline());
        d.text(s, "x ");
    }
    let t = d.layout();
    let pb = get(&t, p);
    let chars: usize = pb
        .lines
        .iter()
        .flat_map(|l| &l.fragments)
        .map(|f| f.text.matches('x').count())
        .sum();
    assert_eq!(chars, N, "every word is placed exactly once");
    // 16px font: 8px per char, 800px wide: 100 chars ("x " is 2 chars) -> 50 words/line.
    assert_eq!(pb.lines.len(), N / 50);
}

/// The checks of one box, out of line: [`assert_finite_box`] recurses `MAX_DEPTH` deep and its
/// frame must stay small (see `tests::stack`).
#[inline(never)]
fn assert_finite_own(b: &LayoutBox) {
    let d = &b.dimensions;
    for r in [d.content, d.padding_box(), d.border_box(), d.margin_box()] {
        for v in [r.x, r.y, r.width, r.height] {
            assert!(v.is_finite(), "rect {r:?}");
        }
    }
    for e in [d.padding, d.border, d.margin] {
        for v in [e.top, e.right, e.bottom, e.left] {
            assert!(v.is_finite(), "edge {e:?}");
        }
    }
    for l in &b.lines {
        for v in [l.rect.x, l.rect.y, l.rect.width, l.rect.height, l.baseline] {
            assert!(v.is_finite(), "line {l:?}");
        }
        for f in &l.fragments {
            for v in [f.origin.x, f.origin.y, f.width, f.font_size] {
                assert!(v.is_finite(), "fragment {f:?}");
            }
        }
    }
}

fn assert_finite_box(b: &LayoutBox) {
    assert_finite_own(b);
    for l in &b.lines {
        for a in &l.atomics {
            assert_finite_box(&a.layout);
        }
    }
    for c in &b.children {
        assert_finite_box(c);
    }
}

#[test]
fn huge_geometry_stays_finite() {
    const HUGE: f32 = 3e38;
    let mut d = Doc::new();
    let (html, body) = d.html_body();
    let style = |extra: fn(&mut ComputedStyle)| {
        let mut s = ComputedStyle {
            margin: Edges::all(LPA::Px(HUGE)),
            padding: Edges::all(LP::Px(HUGE)),
            width: LPA::Px(HUGE),
            height: LPA::Px(HUGE),
            line_height: LineHeight::Px(HUGE),
            ..block()
        };
        extra(&mut s);
        s
    };
    d.styles.set(html, style(|_| {}));
    d.styles.set(body, style(|_| {}));
    let a = d.el(body, "div", style(|_| {}));
    d.text(a, "some words that wrap around");
    let b = d.el(body, "div", style(|s| s.width = LPA::Auto));
    d.text(b, "more text here");
    let c = d.el(
        body,
        "div",
        style(|s| {
            s.margin = Edges::all(LPA::Px(-HUGE));
            s.font_size = HUGE;
        }),
    );
    d.text(c, "huge font");
    d.el(body, "div", style(|s| s.height = LPA::Auto));
    for vp in [
        VIEWPORT,
        Size {
            width: HUGE,
            height: HUGE,
        },
    ] {
        let t = d.layout_at(vp);
        assert_finite_box(t.root.as_ref().unwrap());
        assert!(t.document_height.is_finite());
        assert!(t.viewport.width.is_finite() && t.viewport.height.is_finite());
    }
}

#[test]
fn very_deep_nesting_does_not_overflow() {
    let mut d = Doc::new();
    let (_, body) = d.html_body();
    let mut parent = body;
    for i in 0..10_000 {
        let style = if i % 2 == 0 { block() } else { inline() };
        parent = d.el(parent, "div", style);
        if i % 100 == 0 {
            d.text(parent, "deep text ");
        }
    }
    d.text(parent, "bottom");
    let t = d.layout();
    assert!(t.root.is_some());
    // Block-only nesting: boxes stop at the depth cap.
    let mut b = Doc::new();
    let (_, body) = b.html_body();
    let mut parent = body;
    for _ in 0..10_000 {
        parent = b.el(
            parent,
            "div",
            ComputedStyle {
                padding: Edges::all(LP::Px(1.0)),
                ..block()
            },
        );
    }
    let t = b.layout();
    let mut depth = 0;
    let mut at = t.root.as_ref().unwrap();
    while let Some(c) = at.children.first() {
        depth += 1;
        at = c;
    }
    assert_eq!(depth, crate::MAX_DEPTH - 1);
    // Deep span-only nesting as well.
    let mut s = Doc::new();
    let (_, body) = s.html_body();
    let mut parent = body;
    for _ in 0..10_000 {
        parent = s.el(parent, "span", inline());
    }
    s.text(parent, "x");
    let t = s.layout();
    assert!(
        get(&t, body).lines.is_empty(),
        "text beyond the depth cap is dropped"
    );
}

#[test]
fn degenerate_viewports_do_not_panic() {
    let mut d = Doc::new();
    let (_, body) = d.html_body();
    let p = d.el(
        body,
        "p",
        ComputedStyle {
            width: LPA::Percent(50.0),
            height: LPA::Percent(50.0),
            margin: Edges {
                left: LPA::Auto,
                right: LPA::Auto,
                ..Edges::all(LPA::Px(0.0))
            },
            ..block()
        },
    );
    d.text(p, "some words here");
    for (w, h) in [
        (f32::NAN, f32::NAN),
        (-100.0, -50.0),
        (0.0, 0.0),
        (f32::INFINITY, f32::INFINITY),
        (f32::NEG_INFINITY, 1.0),
    ] {
        let t = d.layout_at(Size {
            width: w,
            height: h,
        });
        assert!(t.document_height.is_finite() && t.document_height >= 0.0);
        assert!(t.viewport.width >= 0.0 && t.viewport.height >= 0.0);
        let r = t.root.as_ref().unwrap().dimensions;
        assert!(r.content.width.is_finite() && r.content.height.is_finite());
    }
}

#[test]
fn hostile_style_values_do_not_panic() {
    let mut d = Doc::new();
    let (_, body) = d.html_body();
    let style = ComputedStyle {
        width: LPA::Px(f32::NAN),
        height: LPA::Px(-5.0),
        font_size: f32::NAN,
        font_weight: 0,
        line_height: LineHeight::Px(f32::INFINITY),
        padding: Edges::all(LP::Px(-3.0)),
        border_width: Edges::all(f32::NAN),
        margin: Edges::all(LPA::Percent(f32::INFINITY)),
        ..block()
    };
    let p = d.el(body, "p", style);
    d.text(p, "text");
    let t = d.layout();
    let dims = get(&t, p).dimensions;
    assert!(dims.content.width.is_finite() && dims.content.height.is_finite());
    assert!(dims.margin_box().y.is_finite());
}

// ---------------------------------------------------------------- real fonts

mod real_fonts {
    use super::*;
    use lode_text::FontContext;

    fn layout_real(d: &Doc, fonts: &FontContext, viewport: Size) -> LayoutTree {
        crate::layout(&d.doc, &d.styles, fonts, viewport).into_absolute()
    }

    #[test]
    fn wraps_with_bundled_fonts() {
        let fonts = FontContext::with_bundled_fonts();
        let mut d = Doc::new();
        let (_, body) = d.html_body();
        let p = d.el(
            body,
            "p",
            ComputedStyle {
                width: LPA::Px(150.0),
                ..block()
            },
        );
        d.text(
            p,
            "The quick brown fox jumps over the lazy dog. Pneumonoultramicroscopic words overflow.",
        );
        let t = layout_real(&d, &fonts, VIEWPORT);
        let pb = get(&t, p);
        assert!(pb.lines.len() >= 4, "{:?}", line_texts(pb));
        let joined = line_texts(pb).join(" ");
        assert_eq!(
            joined,
            "The quick brown fox jumps over the lazy dog. Pneumonoultramicroscopic words overflow."
        );
        // The metrics layout uses: the font's, rounded to whole px (as browsers do).
        let m = crate::text_system::TextSystem::metrics(
            &fonts,
            fonts.select(&crate::text_system::font_query(&pb.style)),
            16.0,
        );
        let raw = fonts.metrics(
            fonts.select(&crate::text_system::font_query(&pb.style)),
            16.0,
        );
        assert_eq!(m.ascent, raw.ascent.round());
        assert_eq!(m.descent, raw.descent.round());
        assert_eq!(m.line_gap, raw.line_gap.round());
        let line_height = m.ascent + m.descent + m.line_gap;
        assert_eq!(line_height.fract(), 0.0);
        for (i, line) in pb.lines.iter().enumerate() {
            let w: f32 = line.fragments.iter().map(|f| f.width).sum();
            let text: String = line.fragments.iter().map(|f| f.text.as_ref()).collect();
            assert!(
                w <= 150.0 + 1e-3 || !text.contains(' '),
                "line {text:?} is {w}px"
            );
            assert!(!line.fragments.is_empty() && !line.fragments[0].glyphs.is_empty());
            let advances: f32 = line
                .fragments
                .iter()
                .flat_map(|f| f.glyphs.iter())
                .map(|g| g.x_advance)
                .sum();
            assert!(approx(advances, w));
            assert!(approx(line.rect.height, line_height));
            assert!(approx(line.rect.y, i as f32 * line_height));
            assert!(approx(
                line.baseline - line.rect.y,
                m.ascent + (m.line_gap / 2.0).floor()
            ));
        }
        assert!(approx(
            pb.dimensions.content.height,
            pb.lines.len() as f32 * line_height
        ));
    }

    #[test]
    fn bold_and_monospace_select_faces() {
        let fonts = FontContext::with_bundled_fonts();
        let mut d = Doc::new();
        let (_, body) = d.html_body();
        let p = d.el(body, "p", block());
        let b = d.el(
            p,
            "b",
            ComputedStyle {
                font_weight: 700,
                ..inline()
            },
        );
        d.text(b, "bold");
        let code = d.el(
            p,
            "code",
            ComputedStyle {
                font_family: lode_css::GenericFamily::Monospace,
                ..inline()
            },
        );
        d.text(code, "mono");
        let t = layout_real(&d, &fonts, VIEWPORT);
        let frags = &get(&t, p).lines[0].fragments;
        assert_eq!(frags.len(), 2);
        assert_ne!(frags[0].font, frags[1].font);
        assert!(frags[1].origin.x > frags[0].origin.x);
    }

    #[test]
    fn real_fonts_survive_degenerate_input() {
        let fonts = FontContext::with_bundled_fonts();
        let mut d = Doc::new();
        let (_, body) = d.html_body();
        let p = d.el(
            body,
            "p",
            ComputedStyle {
                font_size: f32::NAN,
                ..block()
            },
        );
        d.text(p, "a\u{2028}b \u{200B}\u{0301} \t\u{FFFF} 漢字かな مرحبا");
        let pre = d.el(
            body,
            "pre",
            ComputedStyle {
                white_space_collapse: WhiteSpace::Pre.collapse(),
                text_wrap_mode: lode_css::TextWrapMode::Nowrap,
                ..block()
            },
        );
        d.text(pre, "\u{2028}\u{000B}x\r\n");
        for w in [0.0, 1.0, f32::NAN, 10_000.0] {
            let t = layout_real(
                &d,
                &fonts,
                Size {
                    width: w,
                    height: 100.0,
                },
            );
            assert!(t.document_height.is_finite());
        }
    }
}

// ---------------------------------------------------------------- list markers

mod list_markers {
    use super::*;
    use crate::{BulletShape, ListMarker};
    use lode_css::ListStyleType;
    use lode_dom::Attribute;

    fn item(ty: ListStyleType) -> ComputedStyle {
        ComputedStyle {
            display: Display::ListItem,
            list_style_type: ty,
            ..ComputedStyle::default()
        }
    }

    fn el_attrs(
        d: &mut Doc,
        parent: NodeId,
        name: &str,
        style: ComputedStyle,
        attrs: &[(&str, &str)],
    ) -> NodeId {
        let a = attrs.iter().map(|(k, v)| Attribute::new(*k, *v)).collect();
        let n = d.doc.create_element(name, a);
        d.doc.append_child(parent, n).unwrap();
        d.styles.set(n, style);
        n
    }

    /// `<ul>` (block, 40px left padding) in the body, with `n` items of `ty`, each with text.
    fn list(
        d: &mut Doc,
        body: NodeId,
        name: &str,
        attrs: &[(&str, &str)],
        ty: ListStyleType,
        n: usize,
    ) -> (NodeId, Vec<NodeId>) {
        let ul = el_attrs(
            d,
            body,
            name,
            ComputedStyle {
                padding: Edges {
                    left: LP::Px(40.0),
                    ..Edges::all(LP::Px(0.0))
                },
                ..block()
            },
            attrs,
        );
        let items = (0..n)
            .map(|i| {
                let li = d.el(ul, "li", item(ty.clone()));
                d.text(li, &format!("item {i}"));
                li
            })
            .collect();
        (ul, items)
    }

    fn marker_text(t: &LayoutTree, n: NodeId) -> Option<String> {
        match &get(t, n).marker {
            Some(ListMarker::Text(f)) => Some(f.text.to_string()),
            _ => None,
        }
    }

    #[test]
    fn numbers_are_text_ending_at_the_content_box() {
        let mut d = Doc::new();
        let (_, body) = d.html_body();
        let (_, lis) = list(&mut d, body, "ol", &[], ListStyleType::Decimal, 3);
        let t = d.layout();
        let texts: Vec<_> = lis.iter().map(|&l| marker_text(&t, l).unwrap()).collect();
        assert_eq!(texts, ["1. ", "2. ", "3. "]);
        let li = get(&t, lis[1]);
        let Some(ListMarker::Text(f)) = &li.marker else {
            panic!("text marker")
        };
        // "2. " is three 8px glyphs at 16px; it ends where the content box starts.
        assert_eq!(f.width, 24.0);
        assert!(approx(f.origin.x + f.width, li.dimensions.content.x));
        assert!(approx(f.origin.x, 40.0 - 24.0));
        // Same baseline as the first line, same font size and colour.
        assert!(approx(f.origin.y, li.lines[0].baseline));
        assert_eq!(f.font_size, 16.0);
        assert_eq!(f.glyphs.len(), 3);
    }

    #[test]
    fn marker_uses_the_principal_boxs_font() {
        let mut d = Doc::new();
        let (_, body) = d.html_body();
        let ul = d.el(body, "ol", block());
        let li = d.el(
            ul,
            "li",
            ComputedStyle {
                font_size: 32.0,
                font_weight: 700,
                color: Color::rgb(1, 2, 3),
                ..item(ListStyleType::Decimal)
            },
        );
        d.text(li, "x");
        let t = d.layout();
        let Some(ListMarker::Text(f)) = &get(&t, li).marker else {
            panic!("text marker")
        };
        assert_eq!(f.font_size, 32.0);
        assert_eq!(f.font, FontId(7));
        assert_eq!(f.color, Color::rgb(1, 2, 3));
        assert_eq!(f.width, 48.0);
    }

    #[test]
    fn bullet_is_sized_from_the_font_and_left_of_the_text() {
        let mut d = Doc::new();
        let (_, body) = d.html_body();
        let (_, lis) = list(&mut d, body, "ul", &[], ListStyleType::Disc, 1);
        let t = d.layout();
        let li = get(&t, lis[0]);
        let Some(ListMarker::Bullet {
            shape, rect, color, ..
        }) = &li.marker
        else {
            panic!("bullet")
        };
        assert_eq!(*shape, BulletShape::Disc);
        assert_eq!(*color, Color::BLACK);
        // The ascent is 13px: 8 (two thirds) are for the bullet, which fills half of them.
        assert_eq!((rect.width, rect.height), (4.0, 4.0));
        let content_x = li.dimensions.content.x;
        assert_eq!(rect.x, content_x - 7.0 - 8.0);
        // Vertically centred between the baseline and the x-height, inside the line.
        let line = &li.lines[0];
        let cy = rect.y + rect.height / 2.0;
        assert!(cy < line.baseline && cy > line.rect.y);

        // Twice the font size: the ascent is 26px.
        let mut d2 = Doc::new();
        let (_, body2) = d2.html_body();
        let ul = d2.el(body2, "ul", block());
        let li2 = d2.el(
            ul,
            "li",
            ComputedStyle {
                font_size: 32.0,
                ..item(ListStyleType::Square)
            },
        );
        d2.text(li2, "x");
        let t2 = d2.layout();
        let Some(ListMarker::Bullet {
            shape, rect: r2, ..
        }) = &get(&t2, li2).marker
        else {
            panic!("bullet")
        };
        assert_eq!(*shape, BulletShape::Square);
        assert_eq!(r2.width, 9.0);
    }

    #[test]
    fn none_and_non_list_items_have_no_marker_but_count() {
        let mut d = Doc::new();
        let (_, body) = d.html_body();
        let ol = d.el(body, "ol", block());
        let a = d.el(ol, "li", item(ListStyleType::None));
        d.text(a, "a");
        let b = d.el(ol, "li", item(ListStyleType::Decimal));
        d.text(b, "b");
        let plain = d.el(ol, "div", block());
        d.text(plain, "c");
        let t = d.layout();
        assert!(get(&t, a).marker.is_none());
        assert_eq!(marker_text(&t, b).as_deref(), Some("2. "));
        assert!(get(&t, plain).marker.is_none());
        assert!(get(&t, body).marker.is_none());
    }

    #[test]
    fn start_value_and_reversed() {
        let mut d = Doc::new();
        let (_, body) = d.html_body();
        let (_, lis) = list(
            &mut d,
            body,
            "ol",
            &[("start", "5")],
            ListStyleType::Decimal,
            3,
        );
        let (_, rev) = list(
            &mut d,
            body,
            "ol",
            &[("reversed", "")],
            ListStyleType::Decimal,
            3,
        );
        let (_, rev_start) = list(
            &mut d,
            body,
            "ol",
            &[("reversed", ""), ("start", "10")],
            ListStyleType::Decimal,
            2,
        );
        let (_, plain_ul) = list(
            &mut d,
            body,
            "ul",
            &[("start", "9")],
            ListStyleType::Decimal,
            1,
        );
        let valued = el_attrs(&mut d, body, "ol", block(), &[]);
        let mut vs = Vec::new();
        for v in [None, Some("10"), None, Some("bogus"), Some("-2"), None] {
            let attrs: Vec<(&str, &str)> = v.map(|v| ("value", v)).into_iter().collect();
            let li = el_attrs(&mut d, valued, "li", item(ListStyleType::Decimal), &attrs);
            d.text(li, "v");
            vs.push(li);
        }
        let t = d.layout();
        let texts = |ids: &[NodeId]| -> Vec<String> {
            ids.iter().map(|&l| marker_text(&t, l).unwrap()).collect()
        };
        assert_eq!(texts(&lis), ["5. ", "6. ", "7. "]);
        assert_eq!(texts(&rev), ["3. ", "2. ", "1. "]);
        assert_eq!(texts(&rev_start), ["10. ", "9. "]);
        // `start` only applies to `ol`.
        assert_eq!(texts(&plain_ul), ["1. "]);
        assert_eq!(texts(&vs), ["1. ", "10. ", "11. ", "12. ", "-2. ", "-1. "]);
    }

    #[test]
    fn huge_numbers_are_clamped() {
        let mut d = Doc::new();
        let (_, body) = d.html_body();
        let (_, lis) = list(
            &mut d,
            body,
            "ol",
            &[("start", "99999999999999999999999999")],
            ListStyleType::Decimal,
            3,
        );
        let t = d.layout();
        let m = i32::MAX.to_string();
        for &l in &lis {
            assert_eq!(marker_text(&t, l).unwrap(), format!("{m}. "));
        }
    }

    #[test]
    fn alpha_and_roman_markers_fall_back_to_decimal() {
        let mut d = Doc::new();
        let (_, body) = d.html_body();
        let (_, a) = list(
            &mut d,
            body,
            "ol",
            &[("start", "0")],
            ListStyleType::LowerAlpha,
            3,
        );
        let (_, r) = list(
            &mut d,
            body,
            "ol",
            &[("start", "3999")],
            ListStyleType::UpperRoman,
            2,
        );
        let t = d.layout();
        let texts = |ids: &[NodeId]| -> Vec<String> {
            ids.iter().map(|&l| marker_text(&t, l).unwrap()).collect()
        };
        assert_eq!(texts(&a), ["0. ", "a. ", "b. "]);
        assert_eq!(texts(&r), ["MMMCMXCIX. ", "4000. "]);
    }

    #[test]
    fn list_items_inside_inline_wrappers_share_the_counter() {
        let mut d = Doc::new();
        let (_, body) = d.html_body();
        let ol = d.el(body, "ol", block());
        let a = d.el(ol, "li", item(ListStyleType::Decimal));
        d.text(a, "a");
        let span = d.el(ol, "span", inline());
        let b = d.el(span, "li", item(ListStyleType::Decimal));
        d.text(b, "b");
        let c = d.el(ol, "li", item(ListStyleType::Decimal));
        d.text(c, "c");
        let t = d.layout();
        assert_eq!(marker_text(&t, a).as_deref(), Some("1. "));
        assert_eq!(marker_text(&t, b).as_deref(), Some("2. "));
        assert_eq!(marker_text(&t, c).as_deref(), Some("3. "));
    }

    #[test]
    fn nested_lists_count_separately() {
        let mut d = Doc::new();
        let (_, body) = d.html_body();
        let ol = d.el(body, "ol", block());
        let a = d.el(ol, "li", item(ListStyleType::Decimal));
        d.text(a, "a");
        let inner = d.el(a, "ol", block());
        let i1 = d.el(inner, "li", item(ListStyleType::LowerAlpha));
        d.text(i1, "x");
        let i2 = d.el(inner, "li", item(ListStyleType::LowerAlpha));
        d.text(i2, "y");
        let b = d.el(ol, "li", item(ListStyleType::Decimal));
        d.text(b, "b");
        let t = d.layout();
        assert_eq!(marker_text(&t, a).as_deref(), Some("1. "));
        assert_eq!(marker_text(&t, i1).as_deref(), Some("a. "));
        assert_eq!(marker_text(&t, i2).as_deref(), Some("b. "));
        assert_eq!(marker_text(&t, b).as_deref(), Some("2. "));
    }

    #[test]
    fn marker_follows_the_first_line_of_a_block_child() {
        let mut d = Doc::new();
        let (_, body) = d.html_body();
        let ul = d.el(body, "ul", block());
        let li = d.el(ul, "li", item(ListStyleType::Disc));
        let empty = d.el(li, "div", sized(0.0));
        let _ = empty;
        let spacer = d.el(li, "div", sized(30.0));
        let _ = spacer;
        let p = d.el(li, "p", block());
        d.text(p, "text");
        let t = d.layout();
        let li_box = get(&t, li);
        assert!(li_box.lines.is_empty());
        let Some(ListMarker::Bullet { rect, .. }) = &li_box.marker else {
            panic!("bullet")
        };
        let baseline = get(&t, p).lines[0].baseline;
        assert!(baseline > 30.0);
        let cy = rect.y + rect.height / 2.0;
        assert!(cy < baseline && cy > baseline - 16.0);
    }

    #[test]
    fn empty_item_still_gets_its_marker_at_its_top() {
        let mut d = Doc::new();
        let (_, body) = d.html_body();
        let before = d.el(body, "div", sized(50.0));
        let _ = before;
        let ol = d.el(body, "ol", block());
        let li = d.el(ol, "li", item(ListStyleType::Decimal));
        let ul = d.el(body, "ul", block());
        let bullet = d.el(ul, "li", item(ListStyleType::Circle));
        let t = d.layout();
        let b = get(&t, li);
        assert!(b.lines.is_empty() && b.children.is_empty());
        let Some(ListMarker::Text(f)) = &b.marker else {
            panic!("text marker")
        };
        assert_eq!(&*f.text, "1. ");
        // Baseline of a would-be first line: top + strut ascent with half-leading.
        assert!(approx(f.origin.y, b.dimensions.content.y + 14.4));
        assert!(approx(f.origin.y, 50.0 + 14.4));
        let Some(ListMarker::Bullet { shape, rect, .. }) = &get(&t, bullet).marker else {
            panic!("bullet")
        };
        assert_eq!(*shape, BulletShape::Circle);
        // The first item is as tall as the line of its marker.
        assert!(approx(b.dimensions.content.height, 19.2));
        assert!(rect.y >= 69.2 && rect.y + rect.height <= 69.2 + 19.2 + 1.0);
    }

    #[test]
    fn marker_does_not_change_the_flow() {
        let flow = |ty| {
            let mut d = Doc::new();
            let (_, body) = d.html_body();
            let (_, lis) = list(&mut d, body, "ul", &[], ty, 4);
            let t = d.layout();
            lis.iter()
                .map(|&l| get(&t, l).dimensions)
                .collect::<Vec<_>>()
        };
        assert_eq!(flow(ListStyleType::None), flow(ListStyleType::Disc));
        assert_eq!(flow(ListStyleType::None), flow(ListStyleType::Decimal));
    }

    #[test]
    fn hundred_thousand_items_are_numbered_in_linear_time() {
        let mut d = Doc::new();
        let (_, body) = d.html_body();
        let n = 100_000;
        let ol = d.el(body, "ol", block());
        let mut last = ol;
        for _ in 0..n {
            let li = d.el(ol, "li", item(ListStyleType::Decimal));
            d.text(li, "x");
            last = li;
        }
        let t = d.layout();
        assert_eq!(marker_text(&t, last).as_deref(), Some("100000. "));
    }

    #[test]
    fn reversed_hundred_thousand_items() {
        let mut d = Doc::new();
        let (_, body) = d.html_body();
        let ol = el_attrs(&mut d, body, "ol", block(), &[("reversed", "")]);
        let mut first = None;
        let mut last = ol;
        for _ in 0..100_000 {
            let li = d.el(ol, "li", item(ListStyleType::UpperRoman));
            first.get_or_insert(li);
            last = li;
        }
        let t = d.layout();
        assert_eq!(marker_text(&t, first.unwrap()).as_deref(), Some("100000. "));
        assert_eq!(marker_text(&t, last).as_deref(), Some("I. "));
    }

    #[test]
    fn deep_nesting_is_bounded_and_does_not_overflow() {
        let mut d = Doc::new();
        let (_, body) = d.html_body();
        let mut parent = body;
        for i in 0..100_000 {
            let name = if i % 2 == 0 { "ul" } else { "li" };
            let style = if i % 2 == 0 {
                block()
            } else {
                item(ListStyleType::Disc)
            };
            parent = d.el(parent, name, style);
        }
        let t = d.layout();
        assert!(t.document_height.is_finite());
        // Content nested deeper than MAX_DEPTH is dropped, the rest keeps its markers.
        let mut b = t.root.as_ref().unwrap();
        let mut markers = 0usize;
        loop {
            markers += usize::from(b.marker.is_some());
            match b.children.first() {
                Some(c) => b = c,
                None => break,
            }
        }
        assert!(markers > 100 && markers <= crate::MAX_DEPTH);
    }

    // ---- `list-style-position: inside`

    fn inside(ty: ListStyleType) -> ComputedStyle {
        ComputedStyle {
            list_style_position: lode_css::ListStylePosition::Inside,
            ..item(ty)
        }
    }

    /// An `ol` (200px wide) with one item of `style` holding `text`.
    fn one_inside(style: ComputedStyle, text: &str) -> (Doc, NodeId) {
        let mut d = Doc::new();
        let (_, body) = d.html_body();
        let ol = d.el(
            body,
            "ol",
            ComputedStyle {
                width: LPA::Px(200.0),
                ..block()
            },
        );
        let li = d.el(ol, "li", style);
        d.text(li, text);
        (d, li)
    }

    #[test]
    fn inside_marker_starts_the_first_line_and_is_not_outside() {
        let (d, li) = one_inside(inside(ListStyleType::Decimal), "abc");
        let t = d.layout();
        let b = get(&t, li);
        assert!(b.marker.is_none());
        assert_eq!(line_texts(b), ["1. abc"]);
        let f = &b.lines[0].fragments;
        assert_eq!(&*f[0].text, "1. ");
        assert_eq!(f[0].origin.x, 0.0);
        assert!(approx(f[1].origin.x, f[0].width));
        assert_eq!(f[0].node, li);
        // Bullets are glyphs followed by a space.
        for (ty, g) in [
            (ListStyleType::Disc, "\u{2022} "),
            (ListStyleType::Circle, "\u{25E6} "),
            (ListStyleType::Square, "\u{25AA} "),
        ] {
            let (d, li) = one_inside(inside(ty), "abc");
            let t = d.layout();
            assert!(get(&t, li).marker.is_none());
            assert_eq!(line_texts(get(&t, li)), [format!("{g}abc")]);
        }
    }

    #[test]
    fn inside_marker_has_the_items_font_and_colour() {
        let red = lode_css::Color {
            r: 255,
            g: 0,
            b: 0,
            a: 255,
        };
        let (d, li) = one_inside(
            ComputedStyle {
                color: red,
                font_size: 32.0,
                ..inside(ListStyleType::Decimal)
            },
            "x",
        );
        let t = d.layout();
        let f = &get(&t, li).lines[0].fragments[0];
        assert_eq!((f.text.as_ref(), f.color, f.font_size), ("1. ", red, 32.0));
    }

    #[test]
    fn inside_marker_follows_text_align_and_text_indent() {
        for align in [TextAlign::Center, TextAlign::Right] {
            let (d, li) = one_inside(
                ComputedStyle {
                    text_align: align,
                    ..inside(ListStyleType::Decimal)
                },
                "ab",
            );
            let t = d.layout();
            // "1. ab": the marker is part of the line that is aligned.
            let line = &get(&t, li).lines[0];
            let w: f32 = line.fragments.iter().map(|f| f.width).sum();
            assert!(approx(w, 5.0 * 8.0));
            let expect = match align {
                TextAlign::Center => (200.0 - w) / 2.0,
                _ => 200.0 - w,
            };
            assert_eq!(&*line.fragments[0].text, "1. ");
            assert!(approx(line.fragments[0].origin.x, expect), "{align:?}");
        }
        let (d, li) = one_inside(
            ComputedStyle {
                text_indent: LP::Px(16.0),
                ..inside(ListStyleType::Decimal)
            },
            "abc",
        );
        let t = d.layout();
        assert_eq!(get(&t, li).lines[0].fragments[0].origin.x, 16.0);
    }

    #[test]
    fn inside_marker_takes_part_in_line_breaking() {
        // 200px = 25 chars: the marker is 3 chars and the word 23, so the word wraps.
        let (d, li) = one_inside(inside(ListStyleType::Decimal), &"w".repeat(23));
        let t = d.layout();
        assert_eq!(line_texts(get(&t, li)), ["1.", &"w".repeat(23)]);
    }

    #[test]
    fn inside_marker_of_a_long_number_is_wider() {
        let mut d = Doc::new();
        let (_, body) = d.html_body();
        let ol = d.el(
            body,
            "ol",
            ComputedStyle {
                width: LPA::Px(200.0),
                ..block()
            },
        );
        let li = el_attrs(
            &mut d,
            ol,
            "li",
            inside(ListStyleType::Decimal),
            &[("value", "1000")],
        );
        d.text(li, "x");
        let t = d.layout();
        let b = get(&t, li);
        assert_eq!(line_texts(b), ["1000. x"]);
        assert!(approx(b.lines[0].fragments[1].origin.x, 6.0 * 8.0));
    }

    #[test]
    fn inside_marker_goes_into_the_first_block_child() {
        let mut d = Doc::new();
        let (_, body) = d.html_body();
        let ul = d.el(body, "ul", block());
        let li = d.el(ul, "li", inside(ListStyleType::Decimal));
        let outer = d.el(li, "div", block());
        let p = d.el(outer, "p", block());
        d.text(p, "one");
        let q = d.el(li, "p", block());
        d.text(q, "two");
        let t = d.layout();
        assert!(get(&t, li).lines.is_empty() && get(&t, li).marker.is_none());
        assert_eq!(line_texts(get(&t, p)), ["1. one"]);
        assert_eq!(line_texts(get(&t, q)), ["two"]);
        assert_eq!(get(&t, li).children.len(), 2);
    }

    #[test]
    fn inside_marker_before_a_scroll_container_gets_its_own_line() {
        let mut d = Doc::new();
        let (_, body) = d.html_body();
        let ul = d.el(body, "ul", block());
        let li = d.el(ul, "li", inside(ListStyleType::Decimal));
        let scroller = d.el(
            li,
            "div",
            ComputedStyle {
                overflow_x: lode_css::Overflow::Hidden,
                overflow_y: lode_css::Overflow::Hidden,
                ..block()
            },
        );
        d.text(scroller, "text");
        let t = d.layout();
        let b = get(&t, li);
        assert_eq!(b.children.len(), 2);
        assert_eq!(line_texts(&b.children[0]), ["1."]);
        assert_eq!(line_texts(get(&t, scroller)), ["text"]);
        assert!(get(&t, scroller).dimensions.content.y > 10.0);
    }

    #[test]
    fn inside_markers_in_nested_lists_count_separately() {
        let mut d = Doc::new();
        let (_, body) = d.html_body();
        let ol = d.el(body, "ol", block());
        let a = d.el(ol, "li", inside(ListStyleType::Decimal));
        d.text(a, "a");
        let inner = d.el(a, "ol", block());
        let i1 = d.el(inner, "li", inside(ListStyleType::Decimal));
        d.text(i1, "i");
        let i2 = d.el(inner, "li", inside(ListStyleType::Disc));
        d.text(i2, "j");
        let b = d.el(ol, "li", inside(ListStyleType::Decimal));
        d.text(b, "b");
        let t = d.layout();
        // The text of `a` sits in an anonymous block above the nested list.
        assert_eq!(line_texts(&get(&t, a).children[0]), ["1. a"]);
        assert_eq!(line_texts(get(&t, i1)), ["1. i"]);
        assert_eq!(line_texts(get(&t, i2)), ["\u{2022} j"]);
        assert_eq!(line_texts(get(&t, b)), ["2. b"]);
    }

    #[test]
    fn inside_none_shows_no_marker_but_counts() {
        let mut d = Doc::new();
        let (_, body) = d.html_body();
        let ol = d.el(body, "ol", block());
        let a = d.el(ol, "li", inside(ListStyleType::None));
        d.text(a, "a");
        let b = d.el(ol, "li", inside(ListStyleType::Decimal));
        d.text(b, "b");
        let t = d.layout();
        assert_eq!(line_texts(get(&t, a)), ["a"]);
        assert!(get(&t, a).marker.is_none());
        assert_eq!(line_texts(get(&t, b)), ["2. b"]);
    }

    #[test]
    fn inside_marker_of_an_empty_item_is_a_line_of_its_own() {
        let mut d = Doc::new();
        let (_, body) = d.html_body();
        let ol = d.el(body, "ol", block());
        let a = d.el(ol, "li", inside(ListStyleType::Decimal));
        let t = d.layout();
        let b = get(&t, a);
        assert_eq!(b.lines.len(), 1);
        // The trailing space of the line is not kept.
        assert_eq!(&*b.lines[0].fragments[0].text, "1.");
        assert!(b.dimensions.content.height > 0.0);
    }

    #[test]
    fn inside_inline_block_item_has_no_marker_and_huge_values_saturate() {
        let mut d = Doc::new();
        let (_, body) = d.html_body();
        let ol = d.el(body, "ol", block());
        let ib = d.el(
            ol,
            "li",
            ComputedStyle {
                display: Display::InlineBlock,
                ..inside(ListStyleType::Decimal)
            },
        );
        d.text(ib, "x");
        let big = el_attrs(
            &mut d,
            ol,
            "li",
            inside(ListStyleType::Decimal),
            &[("value", "2147483647")],
        );
        d.text(big, "y");
        let next = d.el(ol, "li", inside(ListStyleType::Decimal));
        d.text(next, "z");
        let t = d.layout();
        // The inline-block `li` is not a list item: no marker, and it takes no number.
        let ol_box = get(&t, ol);
        let line = &ol_box.children[0].lines[0];
        assert!(line.fragments.is_empty() && line.atomics.len() == 1);
        assert!(get(&t, big).marker.is_none());
        assert_eq!(line_texts(get(&t, big)), ["2147483647. y"]);
        assert_eq!(line_texts(get(&t, next)), ["2147483647. z"]);
    }

    #[test]
    fn degenerate_fonts_do_not_panic() {
        let mut d = Doc::new();
        let (_, body) = d.html_body();
        for size in [0.0, -5.0, f32::NAN, f32::INFINITY, 1e30] {
            let ul = d.el(body, "ol", block());
            for ty in [ListStyleType::Disc, ListStyleType::Decimal] {
                let li = d.el(
                    ul,
                    "li",
                    ComputedStyle {
                        font_size: size,
                        ..item(ty)
                    },
                );
                d.text(li, "x");
            }
        }
        let t = d.layout();
        assert!(t.document_height.is_finite());
    }
}
// ---------- min/max sizes and box-sizing ----------

fn lone_div(style: ComputedStyle) -> LayoutBox {
    let mut d = Doc::new();
    let (_, body) = d.html_body();
    let div = d.el(body, "div", style);
    get(&d.layout(), div).clone()
}

fn w(width: LPA, min: LPA, max: LPA) -> ComputedStyle {
    ComputedStyle {
        width,
        min_width: min,
        max_width: max,
        ..block()
    }
}

fn hh(height: LPA, min: LPA, max: LPA) -> ComputedStyle {
    ComputedStyle {
        height,
        min_height: min,
        max_height: max,
        ..block()
    }
}

fn centred(style: ComputedStyle) -> ComputedStyle {
    ComputedStyle {
        margin: Edges {
            left: LPA::Auto,
            right: LPA::Auto,
            ..Edges::all(LPA::Px(0.0))
        },
        ..style
    }
}

#[test]
fn max_width_limits_width_and_min_width_raises_it() {
    let b = lone_div(w(LPA::Px(500.0), LPA::Auto, LPA::Px(300.0)));
    assert_eq!(b.dimensions.content.width, 300.0);
    // Auto width fills 800 but is capped; margin-right absorbs the rest.
    let b = lone_div(w(LPA::Auto, LPA::Auto, LPA::Px(300.0)));
    assert_eq!(b.dimensions.content.width, 300.0);
    assert_eq!(b.dimensions.margin.right, 500.0);
    let b = lone_div(w(LPA::Px(100.0), LPA::Px(250.0), LPA::Auto));
    assert_eq!(b.dimensions.content.width, 250.0);
    let b = lone_div(w(LPA::Auto, LPA::Px(1000.0), LPA::Auto));
    assert_eq!(b.dimensions.content.width, 1000.0);
    // Constraints that do not bite leave the width alone.
    let b = lone_div(w(LPA::Px(100.0), LPA::Px(50.0), LPA::Px(200.0)));
    assert_eq!(b.dimensions.content.width, 100.0);
}

#[test]
fn min_width_beats_max_width() {
    let b = lone_div(w(LPA::Auto, LPA::Px(400.0), LPA::Px(100.0)));
    assert_eq!(b.dimensions.content.width, 400.0);
    let b = lone_div(w(LPA::Px(50.0), LPA::Px(400.0), LPA::Px(100.0)));
    assert_eq!(b.dimensions.content.width, 400.0);
}

#[test]
fn width_percentages_for_min_and_max() {
    let b = lone_div(w(LPA::Auto, LPA::Auto, LPA::Percent(25.0)));
    assert_eq!(b.dimensions.content.width, 200.0);
    let b = lone_div(w(LPA::Px(10.0), LPA::Percent(50.0), LPA::Auto));
    assert_eq!(b.dimensions.content.width, 400.0);
}

#[test]
fn max_width_with_auto_margins_centres() {
    let b = lone_div(centred(w(LPA::Auto, LPA::Auto, LPA::Px(200.0))));
    assert_eq!(b.dimensions.content.width, 200.0);
    assert_eq!(b.dimensions.content.x, 300.0);
    assert_eq!(b.dimensions.margin.left, 300.0);
    assert_eq!(b.dimensions.margin.right, 300.0);
    // An explicit width capped by max-width centres too.
    let b = lone_div(centred(w(LPA::Px(700.0), LPA::Auto, LPA::Px(400.0))));
    assert_eq!(b.dimensions.content.x, 200.0);
}

#[test]
fn min_and_max_height_clamp_auto_and_specified_heights() {
    let mut d = Doc::new();
    let (_, body) = d.html_body();
    let auto_min = d.el(body, "div", hh(LPA::Auto, LPA::Px(80.0), LPA::Auto));
    let fixed_max = d.el(body, "div", hh(LPA::Px(100.0), LPA::Auto, LPA::Px(60.0)));
    let fixed_min = d.el(body, "div", hh(LPA::Px(10.0), LPA::Px(30.0), LPA::Auto));
    let both = d.el(body, "div", hh(LPA::Auto, LPA::Px(70.0), LPA::Px(20.0)));
    let capped = d.el(body, "div", hh(LPA::Auto, LPA::Auto, LPA::Px(15.0)));
    d.el(capped, "div", sized(50.0));
    let t = d.layout();
    assert_eq!(get(&t, auto_min).dimensions.content.height, 80.0);
    assert_eq!(get(&t, fixed_max).dimensions.content.height, 60.0);
    assert_eq!(get(&t, fixed_min).dimensions.content.height, 30.0);
    assert_eq!(get(&t, both).dimensions.content.height, 70.0);
    assert_eq!(get(&t, capped).dimensions.content.height, 15.0);
    // Stacked: 80 + 60 + 30 + 70 = 240.
    assert_eq!(get(&t, capped).dimensions.content.y, 240.0);
}

#[test]
fn height_percentages_against_indefinite_height_are_ignored() {
    let mut d = Doc::new();
    let (_, body) = d.html_body();
    // Body has auto height, so its child's percentage min/max are 0 / none.
    let child = d.el(
        body,
        "div",
        hh(LPA::Px(40.0), LPA::Percent(50.0), LPA::Percent(10.0)),
    );
    let t = d.layout();
    assert_eq!(get(&t, child).dimensions.content.height, 40.0);

    // Against a definite height they resolve.
    let mut d = Doc::new();
    let (_, body) = d.html_body();
    let parent = d.el(body, "div", sized(200.0));
    let min = d.el(
        parent,
        "div",
        hh(LPA::Px(10.0), LPA::Percent(50.0), LPA::Auto),
    );
    let max = d.el(
        parent,
        "div",
        hh(LPA::Px(500.0), LPA::Auto, LPA::Percent(25.0)),
    );
    let t = d.layout();
    assert_eq!(get(&t, min).dimensions.content.height, 100.0);
    assert_eq!(get(&t, max).dimensions.content.height, 50.0);
}

#[test]
fn min_height_prevents_collapsing_through() {
    let mut d = Doc::new();
    let (_, body) = d.html_body();
    d.el(body, "div", sized(10.0));
    let empty = d.el(
        body,
        "div",
        ComputedStyle {
            margin: margins(20.0, 20.0),
            min_height: LPA::Px(5.0),
            ..block()
        },
    );
    let last = d.el(body, "div", sized(10.0));
    let t = d.layout();
    let e = get(&t, empty).dimensions;
    assert_eq!((e.content.y, e.content.height), (30.0, 5.0));
    assert_eq!(get(&t, last).dimensions.content.y, 55.0);
}

#[test]
fn border_box_width_and_height_subtract_padding_and_border() {
    let style = ComputedStyle {
        width: LPA::Px(200.0),
        height: LPA::Px(100.0),
        padding: Edges::all(LP::Px(10.0)),
        border_width: Edges::all(5.0),
        box_sizing: BoxSizing::BorderBox,
        ..block()
    };
    let b = lone_div(style);
    assert_eq!(b.dimensions.content.width, 170.0);
    assert_eq!(b.dimensions.content.height, 70.0);
    assert_eq!(b.dimensions.border_box().width, 200.0);
    assert_eq!(b.dimensions.border_box().height, 100.0);
}

#[test]
fn border_box_applies_to_min_and_max() {
    let base = ComputedStyle {
        padding: Edges::all(LP::Px(10.0)),
        border_width: Edges::all(5.0),
        box_sizing: BoxSizing::BorderBox,
        ..block()
    };
    let b = lone_div(ComputedStyle {
        max_width: LPA::Px(130.0),
        max_height: LPA::Px(60.0),
        height: LPA::Px(500.0),
        ..base.clone()
    });
    assert_eq!(b.dimensions.content.width, 100.0);
    assert_eq!(b.dimensions.content.height, 30.0);
    let b = lone_div(ComputedStyle {
        width: LPA::Px(40.0),
        min_width: LPA::Px(130.0),
        min_height: LPA::Px(60.0),
        ..base
    });
    assert_eq!(b.dimensions.content.width, 100.0);
    assert_eq!(b.dimensions.border_box().width, 130.0);
    assert_eq!(b.dimensions.content.height, 30.0);
}

#[test]
fn border_box_smaller_than_padding_and_border_floors_at_zero() {
    let style = ComputedStyle {
        width: LPA::Px(10.0),
        height: LPA::Px(10.0),
        padding: Edges::all(LP::Px(20.0)),
        border_width: Edges::all(5.0),
        box_sizing: BoxSizing::BorderBox,
        ..block()
    };
    let b = lone_div(style);
    assert_eq!(b.dimensions.content.width, 0.0);
    assert_eq!(b.dimensions.content.height, 0.0);
    assert_eq!(b.dimensions.border_box().width, 50.0);
    assert_eq!(b.dimensions.border_box().height, 50.0);
}

#[test]
fn content_box_ignores_padding_in_sizes() {
    let style = ComputedStyle {
        width: LPA::Px(200.0),
        padding: Edges::all(LP::Px(10.0)),
        max_width: LPA::Px(150.0),
        ..block()
    };
    let b = lone_div(style);
    assert_eq!(b.dimensions.content.width, 150.0);
    assert_eq!(b.dimensions.border_box().width, 170.0);
}

// ---- calc() ----

fn calc_lp(px: f32, percent: f32) -> lode_css::Calc {
    lode_css::Calc {
        value: lode_css::Linear {
            px,
            percent,
            ..Default::default()
        },
        ..lode_css::Calc::default()
    }
}

#[test]
fn calc_percent_plus_px_resolves_against_containing_block() {
    let mut d = Doc::new();
    let (_, body) = d.html_body();
    let outer = d.el(
        body,
        "div",
        ComputedStyle {
            // 50% - 100px of the 800px viewport.
            width: LPA::calc(calc_lp(-100.0, 50.0)),
            ..block()
        },
    );
    let inner = d.el(
        outer,
        "div",
        ComputedStyle {
            // 100% - 20px of the 300px parent content width.
            width: LPA::calc(calc_lp(-20.0, 100.0)),
            padding: Edges {
                left: LP::calc(calc_lp(5.0, 10.0)),
                ..Edges::all(LP::Px(0.0))
            },
            margin: Edges {
                left: LPA::calc(calc_lp(-10.0, 10.0)),
                ..Edges::all(LPA::Px(0.0))
            },
            ..block()
        },
    );
    let t = d.layout();
    assert_eq!(get(&t, outer).dimensions.content.width, 300.0);
    let dims = get(&t, inner).dimensions;
    assert_eq!(dims.content.width, 280.0);
    assert_eq!(dims.padding.left, 35.0);
    assert_eq!(dims.margin.left, 20.0);
}

#[test]
fn calc_min_max_clamp_use_the_layout_basis() {
    let mut d = Doc::new();
    let (_, body) = d.html_body();
    let lin = |px, percent| lode_css::Linear {
        px,
        percent,
        ..Default::default()
    };
    // min(100%, 500px) on an 800px basis, then on a 300px one.
    let min = lode_css::Calc {
        value: lin(0.0, 100.0),
        hi: [Some(lin(500.0, 0.0)), None],
        ..lode_css::Calc::default()
    };
    let wide = d.el(
        body,
        "div",
        ComputedStyle {
            width: LPA::calc(min.clone()),
            ..block()
        },
    );
    let narrow_parent = d.el(
        body,
        "div",
        ComputedStyle {
            width: LPA::Px(300.0),
            ..block()
        },
    );
    let narrow = d.el(
        narrow_parent,
        "div",
        ComputedStyle {
            width: LPA::calc(min.clone()),
            ..block()
        },
    );
    let t = d.layout();
    assert_eq!(get(&t, wide).dimensions.content.width, 500.0);
    assert_eq!(get(&t, narrow).dimensions.content.width, 300.0);
}

#[test]
fn calc_height_with_percent_is_auto_when_the_basis_is_unknown() {
    let mut d = Doc::new();
    let (_, body) = d.html_body();
    let auto_parent = d.el(body, "div", block());
    let child = d.el(
        auto_parent,
        "div",
        ComputedStyle {
            height: LPA::calc(calc_lp(10.0, 50.0)),
            ..block()
        },
    );
    let t = d.layout();
    assert_eq!(get(&t, child).dimensions.content.height, 0.0);
}

#[test]
fn calc_extremes_never_produce_non_finite_boxes() {
    let mut d = Doc::new();
    let (_, body) = d.html_body();
    let huge = d.el(
        body,
        "div",
        ComputedStyle {
            width: LPA::calc(calc_lp(f32::MAX, f32::MAX)),
            margin: Edges::all(LPA::calc(calc_lp(f32::NAN, f32::INFINITY))),
            padding: Edges::all(LP::calc(calc_lp(-1e30, 1e30))),
            ..block()
        },
    );
    let t = d.layout();
    let dims = get(&t, huge).dimensions;
    assert!(dims.content.width.is_finite() && dims.content.x.is_finite());
    assert!(dims.padding.left.is_finite() && dims.margin.top.is_finite());
}

// ------------------------------------------------- text decoration and opacity

use crate::DecorationKind;
use lode_css::{TextDecoration, TextDecorationLine};

fn deco(u: bool, o: bool, l: bool, color: Color) -> TextDecoration {
    TextDecoration {
        line: TextDecorationLine {
            underline: u,
            overline: o,
            line_through: l,
        },
        color,
        style: lode_css::TextDecorationStyle::Solid,
        thickness: lode_css::TextDecorationThickness::Auto,
        underline_offset: lode_css::TextUnderlineOffset::Auto,
        underline_position: lode_css::TextUnderlinePosition::Auto,
        skip_ink: lode_css::TextDecorationSkipInk::Auto,
    }
}

fn first_fragment(b: &LayoutBox) -> &crate::TextFragment {
    b.lines[0].fragments.first().expect("fragment")
}

#[test]
fn decorations_reach_text_of_a_block_and_are_positioned_from_metrics() {
    let mut d = Doc::new();
    let (_, body) = d.html_body();
    let red = Color::rgb(255, 0, 0);
    let p = d.el(
        body,
        "p",
        ComputedStyle {
            text_decorations: vec![deco(true, true, true, red)],
            ..block()
        },
    );
    d.text(p, "hello");
    let tree = d.layout();
    let f = first_fragment(get(&tree, p));
    assert_eq!(f.decorations.len(), 3);
    let base = f.origin.y;
    let find = |k| f.decorations.iter().find(|l| l.kind == k).unwrap();
    // At 16px: 1.6 thick, drawn as 1 whole px; the underline half of that below the baseline,
    // rounded up, the overline above the ascent (12.8) and the strike through its third.
    let u = find(DecorationKind::Underline);
    assert_eq!(
        (u.y, u.thickness, u.color),
        ((base + 1.0).round(), 1.0, red)
    );
    let s = find(DecorationKind::LineThrough);
    assert_eq!((s.y, s.thickness), ((base - 12.8 / 3.0 - 0.8).round(), 1.0));
    let o = find(DecorationKind::Overline);
    assert_eq!((o.y, o.thickness), ((base - 13.8).round(), 1.0));
}

#[test]
fn a_given_underline_offset_is_added_to_the_place_of_the_font() {
    use lode_css::{TextUnderlineOffset as O, TextUnderlinePosition as P};
    // The font says 2.4px at 16px.
    for (position, offset, down) in [
        (P::Auto, O::Px(4.0), 4.0),
        (P::FromFont, O::Auto, 2.4),
        (P::FromFont, O::Px(4.0), 6.4),
        (P::FromFont, O::Px(-1.0), 1.4),
    ] {
        let mut d = Doc::new();
        let (_, body) = d.html_body();
        let mut line = deco(true, false, false, Color::BLACK);
        line.underline_position = position;
        line.underline_offset = offset;
        let p = d.el(
            body,
            "p",
            ComputedStyle {
                text_decorations: vec![line],
                ..block()
            },
        );
        d.text(p, "hello");
        let tree = d.layout();
        let f = first_fragment(get(&tree, p));
        let base = f.origin.y;
        assert_eq!(f.decorations[0].y, (base + down).round(), "{position:?}");
    }
}

#[test]
fn inline_decoration_applies_to_its_text_only_and_nested_text_keeps_ancestors() {
    let mut d = Doc::new();
    let (_, body) = d.html_body();
    let blue = Color::rgb(0, 0, 255);
    let p = d.el(body, "p", block());
    d.text(p, "plain ");
    let span = d.el(
        p,
        "span",
        ComputedStyle {
            text_decorations: vec![deco(true, false, false, blue)],
            ..inline()
        },
    );
    d.text(span, "under ");
    // A descendant whose own line is `none` still carries the ancestor's decoration.
    let inner = d.el(
        span,
        "b",
        ComputedStyle {
            text_decorations: vec![deco(true, false, false, blue)],
            ..inline()
        },
    );
    d.text(inner, "nested");
    let tree = d.layout();
    let frags = &get(&tree, p).lines[0].fragments;
    let with: Vec<(&str, usize)> = frags
        .iter()
        .map(|f| (f.text.as_ref(), f.decorations.len()))
        .collect();
    assert_eq!(with, vec![("plain ", 0), ("under ", 1), ("nested", 1)]);
    assert!(frags[1].width > 0.0);
}

/// `FakeText` with ink: every glyph's ink spans `0.1` to `0.4` of its advance and from
/// `-0.9` (above the baseline) to `0.25` of the size (below it), which crosses the fake
/// underline (`0.15` to `0.25` of the size below the baseline) and its ascent (`0.8`).
#[derive(Default)]
struct InkText {
    measurements: std::cell::Cell<usize>,
}

impl TextSystem for InkText {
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
    fn break_opportunities(&self, text: &str) -> Vec<BreakOpportunity> {
        FakeText.break_opportunities(text)
    }
    fn glyph_ink(
        &self,
        _font: FontId,
        _glyph: u16,
        size: f32,
        (top, bottom): (f32, f32),
    ) -> Option<(f32, f32)> {
        self.measurements.set(self.measurements.get() + 1);
        (bottom > -0.9 * size && top < 0.25 * size).then_some((0.1 * size, 0.4 * size))
    }
}

/// The segments `(x, width)` of the first fragment's decorations of `kind`, laid out with
/// [`InkText`]; `skip_ink` is the decoration's `text-decoration-skip-ink`.
fn ink_segments(
    skip_ink: lode_css::TextDecorationSkipInk,
    kind: DecorationKind,
) -> Vec<(f32, f32)> {
    let mut d = Doc::new();
    let (_, body) = d.html_body();
    let p = d.el(
        body,
        "p",
        ComputedStyle {
            text_decorations: vec![TextDecoration {
                skip_ink,
                ..deco(
                    kind == DecorationKind::Underline,
                    kind == DecorationKind::Overline,
                    kind == DecorationKind::LineThrough,
                    Color::BLACK,
                )
            }],
            ..block()
        },
    );
    d.text(p, "AB");
    let text = InkText::default();
    let tree = layout_with(&d.doc, &d.styles, &text, VIEWPORT, None).into_absolute();
    // FakeText maps both characters to one glyph. Measure it once when skipping ink,
    // but cut both gaps at their own pen positions. Solid lines do no outline work.
    let skips = match skip_ink {
        lode_css::TextDecorationSkipInk::None => false,
        lode_css::TextDecorationSkipInk::Auto => kind != DecorationKind::LineThrough,
        lode_css::TextDecorationSkipInk::All => true,
    };
    assert_eq!(text.measurements.get(), usize::from(skips));
    let f = first_fragment(get(&tree, p));
    f.decorations
        .iter()
        .filter(|l| l.kind == kind)
        .map(|l| (l.x, l.width))
        .collect()
}

/// Asserts that `got` holds `want` (x, width) pairs, within a small tolerance.
fn assert_segments(got: Vec<(f32, f32)>, want: [(f32, f32); 1]) {
    assert_eq!(got.len(), want.len(), "{got:?}");
    for (g, w) in got.iter().zip(want) {
        assert!(approx(g.0, w.0) && approx(g.1, w.1), "{got:?} != {want:?}");
    }
}

#[test]
fn skip_ink_cuts_underlines_around_the_ink_that_crosses_them() {
    use lode_css::TextDecorationSkipInk as S;
    // Glyphs 8 px wide at 16 px: ink at 1.6 to 6.4 and 9.6 to 14.4; the gaps take the ink
    // and as much on each side as the line is thick (1 px), and the 0.6 px at the ends go.
    assert_segments(
        ink_segments(S::Auto, DecorationKind::Underline),
        [(7.4, 1.2)],
    );
    // `none` draws one line across the fragment.
    assert_eq!(
        ink_segments(S::None, DecorationKind::Underline),
        vec![(0.0, 16.0)]
    );
    // `auto` never skips line-throughs; `all` skips them too.
    assert_eq!(
        ink_segments(S::Auto, DecorationKind::LineThrough),
        vec![(0.0, 16.0)]
    );
    assert_segments(
        ink_segments(S::All, DecorationKind::LineThrough),
        [(7.4, 1.2)],
    );
    // The ink reaches above the overline too, so `auto` cuts it as well.
    assert_segments(
        ink_segments(S::Auto, DecorationKind::Overline),
        [(7.4, 1.2)],
    );
}

#[test]
fn decoration_thickness_is_at_least_one_pixel_and_whole() {
    let mut d = Doc::new();
    let (_, body) = d.html_body();
    let p = d.el(
        body,
        "p",
        ComputedStyle {
            font_size: 4.0,
            text_decorations: vec![deco(true, false, false, Color::BLACK)],
            ..block()
        },
    );
    d.text(p, "tiny");
    let tree = d.layout();
    let l = first_fragment(get(&tree, p)).decorations[0];
    assert_eq!(l.thickness, 1.0);
    assert_eq!(l.y, l.y.round());
}

#[test]
fn undecorated_text_has_no_decorations() {
    let mut d = Doc::new();
    let (_, body) = d.html_body();
    let p = d.el(body, "p", block());
    d.text(p, "text");
    let tree = d.layout();
    assert!(first_fragment(get(&tree, p)).decorations.is_empty());
}

#[test]
fn inline_opacity_multiplies_into_fragments() {
    let mut d = Doc::new();
    let (_, body) = d.html_body();
    let p = d.el(body, "p", block());
    d.text(p, "a");
    let outer = d.el(
        p,
        "span",
        ComputedStyle {
            opacity: 0.5,
            ..inline()
        },
    );
    d.text(outer, "b");
    let inner = d.el(
        outer,
        "i",
        ComputedStyle {
            opacity: 0.5,
            ..inline()
        },
    );
    d.text(inner, "c");
    let tree = d.layout();
    let ops: Vec<f32> = get(&tree, p).lines[0]
        .fragments
        .iter()
        .map(|f| f.opacity)
        .collect();
    assert_eq!(ops, vec![1.0, 0.5, 0.25]);
}

#[test]
fn text_children_of_one_element_share_their_style() {
    use crate::box_gen::{BoxContent, InlineItem, build_root};
    use lode_css::SharedStyle;
    // `<p>a<em>b</em>c<span style="opacity: .5">d</span>e</p>`
    let mut d = Doc::new();
    let (_, body) = d.html_body();
    let p = d.el(body, "p", block());
    d.text(p, "a");
    let em = d.el(p, "em", inline());
    d.text(em, "b");
    d.text(p, "c");
    let faded = d.el(
        p,
        "span",
        ComputedStyle {
            opacity: 0.5,
            ..inline()
        },
    );
    d.text(faded, "d");
    d.text(p, "e");
    let (root, _) = build_root(
        &d.doc,
        &d.styles,
        &crate::replaced::ImageMap::new(),
        None,
        None,
    )
    .unwrap();
    let mut boxes = vec![&root];
    let mut texts = Vec::new();
    while let Some(b) = boxes.pop() {
        match &b.content {
            BoxContent::Blocks(children) => boxes.extend(children),
            BoxContent::Inline(items) => texts.extend(items.iter().filter_map(|i| match i {
                InlineItem::Text { style, .. } => Some(style),
                _ => None,
            })),
        }
    }
    let [a, b, c, dd, e] = texts[..] else {
        panic!("{} text items", texts.len());
    };
    assert!(SharedStyle::ptr_eq(a, c) && SharedStyle::ptr_eq(a, e));
    assert!(!SharedStyle::ptr_eq(a, b) && !SharedStyle::ptr_eq(a, dd));
    assert_eq!((a.opacity, dd.opacity), (1.0, 0.5));
}

#[test]
fn opacity_zero_keeps_layout() {
    let mut d = Doc::new();
    let (_, body) = d.html_body();
    let a = d.el(
        body,
        "div",
        ComputedStyle {
            opacity: 0.0,
            ..sized(30.0)
        },
    );
    let b = d.el(body, "div", sized(10.0));
    let tree = d.layout();
    assert_eq!(get(&tree, a).dimensions.content.height, 30.0);
    assert_eq!(get(&tree, b).dimensions.content.y, 30.0);
}

// ---------------------------------------------------------------- inline-block
//
// Fake metrics at 16px: 8px per character, a line is 19.2px tall with its
// baseline 14.4px below its top (4.8px below the baseline).

fn ib() -> ComputedStyle {
    ComputedStyle {
        display: Display::InlineBlock,
        ..ComputedStyle::default()
    }
}

fn ib_with(f: impl FnOnce(&mut ComputedStyle)) -> ComputedStyle {
    let mut s = ib();
    f(&mut s);
    s
}

/// Finds the box generated by `node`, also inside line boxes (inline-blocks).
fn find_any(b: &LayoutBox, node: NodeId) -> Option<&LayoutBox> {
    if b.node == Some(node) {
        return Some(b);
    }
    b.children
        .iter()
        .find_map(|c| find_any(c, node))
        .or_else(|| {
            b.lines
                .iter()
                .flat_map(|l| &l.atomics)
                .find_map(|a| find_any(&a.layout, node))
        })
}

fn get_any(tree: &LayoutTree, node: NodeId) -> &LayoutBox {
    find_any(tree.root.as_ref().expect("root box"), node).expect("box for node")
}

/// `<p>` (block, no margins) in the body, optionally with a width.
fn para(d: &mut Doc, body: NodeId, width: Option<f32>) -> NodeId {
    let style = ComputedStyle {
        width: width.map_or(LPA::Auto, LPA::Px),
        ..block()
    };
    d.el(body, "p", style)
}

#[test]
fn inline_block_shrinks_to_fit_short_text() {
    let mut d = Doc::new();
    let (_, body) = d.html_body();
    let p = para(&mut d, body, None);
    d.text(p, "a ");
    let b = d.el(p, "span", ib());
    d.text(b, "hello");
    d.text(p, " z");
    let t = d.layout();
    let pb = get(&t, p);
    assert_eq!(pb.lines.len(), 1);
    let line = &pb.lines[0];
    assert_eq!(line.atomics.len(), 1);
    assert_eq!(line.atomics[0].before_fragment, 1, "between 'a ' and ' z'");
    let ibox = &line.atomics[0].layout;
    assert_eq!(ibox.kind, BoxKind::InlineBlock);
    assert_eq!(ibox.node, Some(b));
    let c = ibox.dimensions.content;
    assert_eq!((c.x, c.width), (16.0, 40.0));
    assert!(approx(c.height, 19.2));
    assert_eq!(line_texts(ibox), ["hello"]);
    // The text after the box starts at its right edge.
    let texts: Vec<(&str, f32)> = line
        .fragments
        .iter()
        .map(|f| (f.text.as_ref(), f.origin.x))
        .collect();
    assert_eq!(texts, [("a ", 0.0), (" z", 56.0)]);
}

#[test]
fn inline_block_with_long_text_fills_the_line_and_wraps_inside() {
    let mut d = Doc::new();
    let (_, body) = d.html_body();
    let p = para(&mut d, body, None);
    let b = d.el(p, "span", ib_with(|s| s.padding = Edges::all(LP::Px(10.0))));
    d.text(b, &"word ".repeat(40)); // 200 chars = 1600px max-content
    let t = d.layout();
    let ibox = get_any(&t, b);
    // available = 800 - 2 * 10 padding
    assert_eq!(ibox.dimensions.content.width, 780.0);
    assert_eq!(ibox.dimensions.content.x, 10.0);
    assert!(ibox.lines.len() > 1);
    for l in &ibox.lines {
        let w: f32 = l.fragments.iter().map(|f| f.width).sum();
        assert!(w <= 780.0, "line fits the inline-block: {w}");
    }
    // Narrow container: min-content (the widest word, "word " minus its space).
    let mut n = Doc::new();
    let (_, body) = n.html_body();
    let p = para(&mut n, body, Some(10.0));
    let b = n.el(p, "span", ib());
    n.text(b, "aa bbbb c");
    let t = n.layout();
    let ibox = get_any(&t, b);
    assert_eq!(ibox.dimensions.content.width, 32.0);
    assert_eq!(line_texts(ibox), ["aa", "bbbb", "c"]);
}

#[test]
fn inline_block_with_explicit_width_and_box_sizing() {
    let mut d = Doc::new();
    let (_, body) = d.html_body();
    let p = para(&mut d, body, None);
    let a = d.el(p, "span", ib_with(|s| s.width = LPA::Px(100.0)));
    d.text(a, "hi");
    let b = d.el(
        p,
        "span",
        ib_with(|s| {
            s.width = LPA::Px(100.0);
            s.padding = Edges::all(LP::Px(10.0));
            s.border_width = Edges::all(5.0);
            s.box_sizing = BoxSizing::BorderBox;
        }),
    );
    d.text(b, "hi");
    let c = d.el(p, "span", ib_with(|s| s.width = LPA::Percent(25.0)));
    d.text(c, "hi");
    let t = d.layout();
    assert_eq!(get_any(&t, a).dimensions.content.width, 100.0);
    let bb = get_any(&t, b).dimensions;
    assert_eq!(bb.content.width, 70.0);
    assert_eq!(bb.border_box().width, 100.0);
    assert_eq!(bb.border_box().x, 100.0, "placed after the first box");
    assert_eq!(get_any(&t, c).dimensions.content.width, 200.0);
}

#[test]
fn several_inline_blocks_share_a_line_and_wrap() {
    let mut d = Doc::new();
    let (_, body) = d.html_body();
    let p = para(&mut d, body, Some(200.0));
    let mut boxes = Vec::new();
    for i in 0..5 {
        if i > 0 {
            d.text(p, " ");
        }
        let b = d.el(
            p,
            "span",
            ib_with(|s| {
                s.width = LPA::Px(50.0);
                s.height = LPA::Px(10.0);
            }),
        );
        boxes.push(b);
    }
    let t = d.layout();
    let pb = get(&t, p);
    // 50 + 8 + 50 + 8 + 50 = 166 fits in 200; one more box would not.
    assert_eq!(pb.lines.len(), 2);
    let xs = |l: usize| -> Vec<f32> {
        pb.lines[l]
            .atomics
            .iter()
            .map(|a| a.layout.dimensions.content.x)
            .collect()
    };
    assert_eq!(xs(0), [0.0, 58.0, 116.0]);
    assert_eq!(xs(1), [0.0, 58.0]);
    let l0 = &pb.lines[0];
    assert_eq!(pb.lines[1].rect.y, l0.rect.y + l0.rect.height);
    // A box sits on the baseline: its bottom margin edge is the baseline.
    let b0 = l0.atomics[0].layout.dimensions.margin_box();
    assert!(approx(b0.y + b0.height, l0.baseline));

    // Adjacent boxes with no space between them may still wrap between them.
    let mut a = Doc::new();
    let (_, body) = a.html_body();
    let p = para(&mut a, body, Some(200.0));
    for _ in 0..4 {
        a.el(p, "span", ib_with(|s| s.width = LPA::Px(60.0)));
    }
    let t = a.layout();
    let counts: Vec<usize> = get(&t, p).lines.iter().map(|l| l.atomics.len()).collect();
    assert_eq!(counts, [3, 1]);
    // ...but not under white-space: nowrap.
    let mut n = Doc::new();
    let (_, body) = n.html_body();
    let p = n.el(
        body,
        "p",
        ComputedStyle {
            width: LPA::Px(200.0),
            white_space_collapse: WhiteSpace::Nowrap.collapse(),
            text_wrap_mode: lode_css::TextWrapMode::Nowrap,
            ..block()
        },
    );
    for _ in 0..4 {
        n.el(p, "span", ib_with(|s| s.width = LPA::Px(60.0)));
    }
    let t = n.layout();
    assert_eq!(get(&t, p).lines.len(), 1);
}

#[test]
fn inline_block_clip_keeps_the_line_baseline_but_hidden_scrolls() {
    use lode_css::Overflow;
    for overflow in [
        Overflow::Visible,
        Overflow::Clip,
        Overflow::Hidden,
        Overflow::Auto,
    ] {
        let mut d = Doc::new();
        let (_, body) = d.html_body();
        let p = para(&mut d, body, None);
        let b = d.el(
            p,
            "span",
            ib_with(|s| {
                s.overflow_x = overflow;
                s.overflow_y = overflow;
            }),
        );
        d.text(b, "label");
        let t = d.layout();
        let line = &get(&t, p).lines[0];
        let inner = &line.atomics[0].layout;
        let expected = match overflow {
            Overflow::Visible | Overflow::Clip => inner.lines[0].baseline,
            _ => inner.dimensions.margin_box().y + inner.dimensions.margin_box().height,
        };
        assert!(approx(line.baseline, expected), "{overflow:?}");
    }
}

#[test]
fn an_inline_flex_box_that_scrolls_keeps_the_baseline_of_its_content() {
    use lode_css::Overflow;
    for (display, height, inside) in [
        (Display::InlineFlex, None, true),
        (Display::InlineGrid, None, true),
        (Display::InlineFlex, Some(5.0), false),
    ] {
        let mut d = Doc::new();
        let (_, body) = d.html_body();
        let p = para(&mut d, body, None);
        let b = d.el(
            p,
            "span",
            ib_with(|s| {
                s.display = display;
                s.overflow_x = Overflow::Hidden;
                s.overflow_y = Overflow::Hidden;
                if let Some(h) = height {
                    s.height = LPA::Px(h);
                }
                s.margin.bottom = LPA::Px(7.0);
            }),
        );
        d.text(b, "label");
        let t = d.layout();
        let line = &get(&t, p).lines[0];
        let inner = &line.atomics[0].layout;
        let expected = if inside {
            inner.children[0].lines[0].baseline
        } else {
            // Not outside the box.
            let border = inner.dimensions.border_box();
            border.y + border.height
        };
        assert!(approx(line.baseline, expected), "{display:?} {height:?}");
    }
}

#[test]
fn inline_block_baseline_is_its_last_line() {
    let mut d = Doc::new();
    let (_, body) = d.html_body();
    let p = para(&mut d, body, None);
    d.text(p, "x ");
    let b = d.el(
        p,
        "span",
        ib_with(|s| {
            s.padding = Edges::all(LP::Px(4.0));
            s.margin = Edges::all(LPA::Px(6.0));
        }),
    );
    d.text(b, "one");
    d.el(b, "br", inline());
    d.text(b, "two");
    d.text(p, " y");
    let t = d.layout();
    let line = &get(&t, p).lines[0];
    let ibox = &line.atomics[0].layout;
    assert_eq!(ibox.lines.len(), 2);
    // The inner last line's baseline is the outer line's baseline.
    assert!(approx(ibox.lines[1].baseline, line.baseline));
    for f in &line.fragments {
        assert!(approx(f.origin.y, line.baseline));
    }
    // Above the baseline: margin 6 + padding 4 + one line + 14.4; below: 4.8 + 4 + 6.
    assert!(approx(line.baseline, 6.0 + 4.0 + 19.2 + 14.4));
    assert!(approx(line.rect.height, 6.0 + 4.0 + 38.4 + 4.0 + 6.0));
    assert!(approx(ibox.dimensions.margin_box().y, line.rect.y));
}

#[test]
fn inline_block_without_lines_sits_on_its_bottom_margin_edge() {
    let mut d = Doc::new();
    let (_, body) = d.html_body();
    let p = para(&mut d, body, None);
    d.text(p, "x");
    let e = d.el(
        p,
        "span",
        ib_with(|s| {
            s.height = LPA::Px(30.0);
            s.width = LPA::Px(5.0);
            s.margin = margins(0.0, 2.0);
        }),
    );
    let t = d.layout();
    let line = &get(&t, p).lines[0];
    assert!(approx(line.baseline, 32.0));
    assert!(approx(line.rect.height, 32.0 + 4.8));
    let eb = get_any(&t, e).dimensions;
    assert_eq!((eb.content.y, eb.content.height), (0.0, 30.0));
    assert!(approx(line.fragments[0].origin.y, 32.0));
}

#[test]
fn baseline_source_first_aligns_an_inline_block_by_its_first_line() {
    for (source, line) in [
        (BaselineSource::Auto, 1),
        (BaselineSource::Last, 1),
        (BaselineSource::First, 0),
    ] {
        let mut d = Doc::new();
        let (_, body) = d.html_body();
        let p = para(&mut d, body, None);
        d.text(p, "x ");
        let b = d.el(
            p,
            "span",
            ib_with(|s| {
                s.baseline_source = source;
                s.padding = Edges::all(LP::Px(4.0));
                s.margin = Edges::all(LPA::Px(6.0));
            }),
        );
        d.text(b, "one");
        d.el(b, "br", inline());
        d.text(b, "two");
        let t = d.layout();
        let outer = &get(&t, p).lines[0];
        let ibox = get_any(&t, b);
        assert_eq!(ibox.lines.len(), 2);
        // The chosen line's baseline sits on the outer line's baseline; the box moves
        // against the line by the distance from its margin top to that baseline.
        assert!(
            approx(outer.baseline, ibox.lines[line].baseline),
            "{source:?}: {} vs {}",
            outer.baseline,
            ibox.lines[line].baseline
        );
        let m = ibox.dimensions.margin_box();
        // Margin 6 + padding 4 + the lines above the chosen baseline + 14.4.
        let above = match line {
            0 => 6.0 + 4.0 + 14.4,
            _ => 6.0 + 4.0 + 19.2 + 14.4,
        };
        assert!(
            approx(outer.baseline - m.y, above),
            "{source:?}: {} vs {above}",
            outer.baseline - m.y
        );
    }
}

#[test]
fn baseline_source_without_a_baseline_uses_the_bottom_margin_edge() {
    for source in [BaselineSource::First, BaselineSource::Last] {
        let mut d = Doc::new();
        let (_, body) = d.html_body();
        let p = para(&mut d, body, None);
        d.text(p, "x");
        let b = d.el(
            p,
            "span",
            ib_with(|s| {
                s.width = LPA::Px(10.0);
                s.height = LPA::Px(30.0);
                s.margin = margins(0.0, 2.0);
                s.baseline_source = source;
            }),
        );
        let t = d.layout();
        let line = &get(&t, p).lines[0];
        let eb = get_any(&t, b).dimensions;
        assert!(approx(line.baseline, 32.0), "{source:?}");
        assert!(approx(line.rect.height, 32.0 + 4.8));
        assert_eq!((eb.content.y, eb.content.height), (0.0, 30.0));
    }
}

#[test]
fn baseline_source_chooses_an_inline_flex_containers_baseline() {
    for (source, first) in [
        (BaselineSource::Auto, true),
        (BaselineSource::First, true),
        (BaselineSource::Last, false),
    ] {
        let mut d = Doc::new();
        let (_, body) = d.html_body();
        let p = para(&mut d, body, None);
        d.text(p, "x ");
        let f = d.el(
            p,
            "span",
            ComputedStyle {
                display: Display::InlineFlex,
                baseline_source: source,
                ..ComputedStyle::default()
            },
        );
        let i1 = d.el(f, "div", block());
        d.text(i1, "a");
        let i2 = d.el(
            f,
            "div",
            ComputedStyle {
                font_size: 32.0,
                ..block()
            },
        );
        d.text(i2, "b");
        let t = d.layout();
        let outer = &get(&t, p).lines[0];
        let a = get_any(&t, i1).lines[0].baseline;
        let b = get_any(&t, i2).lines[0].baseline;
        assert!(!approx(a, b));
        let want = if first { a } else { b };
        assert!(
            approx(outer.baseline, want),
            "{source:?}: {} vs {want}",
            outer.baseline
        );
    }
}

#[test]
fn baseline_source_chooses_an_inline_grid_containers_baseline() {
    for (source, first) in [
        (BaselineSource::Auto, true),
        (BaselineSource::First, true),
        (BaselineSource::Last, false),
    ] {
        let mut d = Doc::new();
        let (_, body) = d.html_body();
        let p = para(&mut d, body, None);
        d.text(p, "x ");
        let g = d.el(
            p,
            "span",
            ComputedStyle {
                display: Display::InlineGrid,
                baseline_source: source,
                ..ComputedStyle::default()
            },
        );
        let i1 = d.el(g, "div", block());
        d.text(i1, "a");
        let i2 = d.el(
            g,
            "div",
            ComputedStyle {
                font_size: 32.0,
                ..block()
            },
        );
        d.text(i2, "b");
        let t = d.layout();
        let outer = &get(&t, p).lines[0];
        let a = get_any(&t, i1).lines[0].baseline;
        let b = get_any(&t, i2).lines[0].baseline;
        assert!(!approx(a, b));
        let want = if first { a } else { b };
        assert!(
            approx(outer.baseline, want),
            "{source:?}: {} vs {want}",
            outer.baseline
        );
    }
}

#[test]
fn empty_inline_block() {
    let mut d = Doc::new();
    let (_, body) = d.html_body();
    let p = para(&mut d, body, None);
    let e = d.el(p, "span", ib());
    let q = para(&mut d, body, None);
    let padded = d.el(q, "span", ib_with(|s| s.padding = Edges::all(LP::Px(5.0))));
    let t = d.layout();
    let pb = get(&t, p);
    assert_eq!(
        pb.lines.len(),
        1,
        "an empty inline-block still makes a line"
    );
    assert!(approx(pb.lines[0].rect.height, 19.2));
    let eb = get_any(&t, e).dimensions;
    assert_eq!((eb.content.width, eb.content.height), (0.0, 0.0));
    assert!(approx(eb.content.y, pb.lines[0].baseline));
    let pd = get_any(&t, padded).dimensions;
    assert_eq!(pd.border_box().width, 10.0);
    assert_eq!(pd.border_box().height, 10.0);
    let qb = get(&t, q);
    assert!(approx(pd.border_box().y + 10.0, qb.lines[0].baseline));
}

#[test]
fn inline_block_margins_padding_border_and_no_collapsing() {
    let mut d = Doc::new();
    let (_, body) = d.html_body();
    let p = para(&mut d, body, None);
    d.text(p, "x ");
    let b = d.el(
        p,
        "span",
        ib_with(|s| {
            s.margin = Edges::all(LPA::Px(10.0));
            s.padding = Edges::all(LP::Px(4.0));
            s.border_width = Edges::all(2.0);
        }),
    );
    // A child block's margins stay inside (the box is a BFC root).
    let inner = d.el(
        b,
        "div",
        ComputedStyle {
            margin: margins(7.0, 9.0),
            ..block()
        },
    );
    d.text(inner, "abc");
    d.text(p, "y");
    let t = d.layout();
    let bb = get_any(&t, b).dimensions;
    assert_eq!(bb.margin_box().x, 16.0);
    assert_eq!(bb.border_box().x, 26.0);
    assert_eq!(bb.content.x, 32.0);
    assert_eq!(bb.content.width, 24.0);
    assert!(approx(bb.content.height, 7.0 + 19.2 + 9.0));
    let ib_inner = get_any(&t, inner).dimensions;
    assert!(approx(ib_inner.content.y, bb.content.y + 7.0));
    let line = &get(&t, p).lines[0];
    assert_eq!(line.fragments[1].origin.x, 16.0 + 56.0);
    assert!(
        approx(bb.margin_box().y, line.rect.y),
        "top margin is inside the line"
    );
    assert!(approx(line.rect.height, bb.margin_box().height));
}

#[test]
fn inline_block_min_and_max_width() {
    let mut d = Doc::new();
    let (_, body) = d.html_body();
    let p = para(&mut d, body, None);
    let capped = d.el(p, "span", ib_with(|s| s.max_width = LPA::Px(100.0)));
    d.text(capped, &"long ".repeat(50));
    let floor = d.el(p, "span", ib_with(|s| s.min_width = LPA::Px(50.0)));
    d.text(floor, "ab");
    let min_wins = d.el(
        p,
        "span",
        ib_with(|s| {
            s.width = LPA::Px(30.0);
            s.min_width = LPA::Px(60.0);
            s.max_width = LPA::Px(40.0);
        }),
    );
    let pct = d.el(p, "span", ib_with(|s| s.max_width = LPA::Percent(25.0)));
    d.text(pct, &"long ".repeat(50));
    let border_box = d.el(
        p,
        "span",
        ib_with(|s| {
            s.max_width = LPA::Px(100.0);
            s.padding = Edges::all(LP::Px(10.0));
            s.box_sizing = BoxSizing::BorderBox;
        }),
    );
    d.text(border_box, &"long ".repeat(50));
    let t = d.layout();
    let w = |n| get_any(&t, n).dimensions.content.width;
    assert_eq!(w(capped), 100.0);
    assert_eq!(w(floor), 50.0);
    assert_eq!(w(min_wins), 60.0);
    assert_eq!(w(pct), 200.0);
    assert_eq!(w(border_box), 80.0);
    // The capped box wraps its text to the capped width.
    assert!(get_any(&t, capped).lines.len() > 1);
}

#[test]
fn inline_block_min_and_max_height() {
    let mut d = Doc::new();
    let (_, body) = d.html_body();
    let p = para(&mut d, body, None);
    let tall = d.el(
        p,
        "span",
        ib_with(|s| {
            s.height = LPA::Px(10.0);
            s.min_height = LPA::Px(40.0);
        }),
    );
    let short = d.el(p, "span", ib_with(|s| s.max_height = LPA::Px(20.0)));
    d.text(short, "a");
    d.el(short, "br", inline());
    d.text(short, "b");
    let t = d.layout();
    assert_eq!(get_any(&t, tall).dimensions.content.height, 40.0);
    assert_eq!(get_any(&t, short).dimensions.content.height, 20.0);
}

#[test]
fn inline_block_shrinks_around_block_content() {
    let mut d = Doc::new();
    let (_, body) = d.html_body();
    let p = para(&mut d, body, None);
    let b = d.el(p, "span", ib());
    let first = d.el(b, "div", block());
    d.text(first, "hello world");
    let second = d.el(
        b,
        "div",
        ComputedStyle {
            padding: Edges::all(LP::Px(3.0)),
            ..block()
        },
    );
    d.text(second, "hi");
    let t = d.layout();
    let bb = get_any(&t, b).dimensions;
    assert_eq!(bb.content.width, 88.0, "widest child: 'hello world'");
    assert_eq!(get_any(&t, first).dimensions.content.width, 88.0);
    assert_eq!(get_any(&t, second).dimensions.content.width, 82.0);
    assert!(approx(bb.content.height, 19.2 + 19.2 + 6.0));
}

#[test]
fn nested_inline_blocks() {
    let mut d = Doc::new();
    let (_, body) = d.html_body();
    let p = para(&mut d, body, None);
    d.text(p, "> ");
    let outer = d.el(p, "span", ib_with(|s| s.padding = Edges::all(LP::Px(1.0))));
    d.text(outer, "ab ");
    let inner = d.el(
        outer,
        "span",
        ib_with(|s| s.padding = Edges::all(LP::Px(5.0))),
    );
    d.text(inner, "cdef");
    let t = d.layout();
    let ib_inner = get_any(&t, inner).dimensions;
    let ib_outer = get_any(&t, outer).dimensions;
    assert_eq!(ib_inner.content.width, 32.0);
    assert_eq!(ib_outer.content.width, 24.0 + 42.0);
    assert_eq!(ib_outer.content.x, 16.0 + 1.0);
    assert_eq!(ib_inner.border_box().x, ib_outer.content.x + 24.0);
    // Baselines line up through both levels.
    let outer_line = &get(&t, p).lines[0];
    let inner_line = &get_any(&t, inner).lines[0];
    assert!(approx(inner_line.baseline, outer_line.baseline));
}

#[test]
fn hostile_inline_block_values_stay_finite() {
    const HUGE: f32 = 3e38;
    let mut d = Doc::new();
    let (_, body) = d.html_body();
    let p = para(&mut d, body, None);
    for f in [
        (|s: &mut ComputedStyle| {
            s.width = LPA::Px(f32::NAN);
            s.min_width = LPA::Px(f32::INFINITY);
            s.max_width = LPA::Px(-1.0);
        }) as fn(&mut ComputedStyle),
        |s| {
            s.margin = Edges::all(LPA::Px(-HUGE));
            s.padding = Edges::all(LP::Px(HUGE));
        },
        |s| {
            s.margin = Edges::all(LPA::Px(HUGE));
            s.height = LPA::Px(HUGE);
            s.font_size = HUGE;
        },
        |s| {
            s.border_width = Edges::all(f32::NAN);
            s.min_height = LPA::Percent(f32::INFINITY);
            s.line_height = LineHeight::Px(f32::INFINITY);
        },
    ] {
        let b = d.el(p, "span", ib_with(f));
        d.text(b, "text in a box");
        let inner = d.el(b, "span", ib_with(f));
        d.text(inner, "nested");
    }
    for vp in [
        VIEWPORT,
        Size {
            width: f32::NAN,
            height: 0.0,
        },
        Size {
            width: HUGE,
            height: HUGE,
        },
    ] {
        let t = d.layout_at(vp);
        assert_finite_box(t.root.as_ref().unwrap());
        assert!(t.document_height.is_finite());
    }
}

/// A chain of inline-blocks nested `depth` deep, each with text before and
/// after its child.
fn nested_chain(depth: usize) -> (Doc, NodeId) {
    let mut d = Doc::new();
    let (_, body) = d.html_body();
    let p = para(&mut d, body, None);
    let mut parent = p;
    for _ in 0..depth {
        d.text(parent, "a b ");
        parent = d.el(
            parent,
            "span",
            ib_with(|s| s.padding = Edges::all(LP::Px(1.0))),
        );
        d.text(parent, " c");
    }
    d.text(parent, "bottom");
    (d, p)
}

#[test]
fn deeply_nested_inline_blocks_are_bounded() {
    // Runs on a 2 MiB stack: nesting is capped at MAX_DEPTH and every level's
    // frames stay small. Intrinsic sizing is memoized per box, so the deepest
    // chain completes quickly; an exponential algorithm would never finish.
    let handle = std::thread::Builder::new()
        .stack_size(2 * 1024 * 1024)
        .spawn(|| {
            let (d, p) = nested_chain(10_000);
            let start = std::time::Instant::now();
            let t = d.layout();
            let elapsed = start.elapsed();
            let mut depth = 0;
            let mut at = get(&t, p);
            while let Some(a) = at.lines.iter().flat_map(|l| &l.atomics).next() {
                depth += 1;
                at = &a.layout;
            }
            assert_finite_box(t.root.as_ref().unwrap());
            (depth, elapsed)
        })
        .expect("spawn");
    let (depth, elapsed) = handle.join().expect("no stack overflow");
    // html (1), body (2), p (3): the chain holds the remaining levels.
    assert_eq!(depth, crate::MAX_DEPTH - 3);
    assert!(
        elapsed < std::time::Duration::from_secs(20),
        "took {elapsed:?}"
    );
}

/// Nests `MAX_DEPTH` boxes of `display` (each with a text sibling) and lays them out on a thread
/// with a `stack` byte stack.
fn layout_nested_on_stack(display: Display, stack: usize) -> std::thread::Result<()> {
    layout_nested_on_stack_with(display, stack, None)
}

fn layout_nested_on_stack_with(
    display: Display,
    stack: usize,
    aspect_ratio: Option<f32>,
) -> std::thread::Result<()> {
    std::thread::Builder::new()
        .stack_size(stack)
        .spawn(move || {
            let mut d = Doc::new();
            let (_, body) = d.html_body();
            let mut parent = body;
            for _ in 0..crate::MAX_DEPTH + 1 {
                d.text(parent, "a b ");
                parent = d.el(
                    parent,
                    "div",
                    ComputedStyle {
                        display,
                        padding: Edges::all(LP::Px(1.0)),
                        aspect_ratio,
                        ..ComputedStyle::default()
                    },
                );
            }
            d.text(parent, "bottom");
            assert_finite_box(d.layout().root.as_ref().unwrap());
        })
        .expect("spawn")
        .join()
}

#[test]
fn maximum_nesting_fits_in_a_two_mib_stack() {
    // Library users lay out on ordinary threads (2 MiB by default for spawned ones): a debug
    // build must hold MAX_DEPTH levels of each kind of nesting.
    for display in [
        Display::InlineBlock,
        Display::Flex,
        Display::InlineFlex,
        Display::Grid,
        Display::InlineGrid,
        Display::Block,
        Display::Table,
        Display::InlineTable,
        Display::TableCell,
    ] {
        let kib = 2048;
        layout_nested_on_stack(display, kib * 1024)
            .unwrap_or_else(|_| panic!("{display:?} nesting overflowed a {kib} KiB stack"));
    }
}

#[test]
fn maximum_nesting_with_aspect_ratio_fits_in_a_two_mib_stack() {
    for display in [Display::InlineBlock, Display::Block, Display::InlineFlex] {
        layout_nested_on_stack_with(display, 2048 * 1024, Some(2.0))
            .unwrap_or_else(|_| panic!("{display:?} with aspect-ratio overflowed 2 MiB"));
    }
}

#[test]
fn nested_inline_block_intrinsic_sizing_is_linear() {
    // Doubling the depth must not much more than double the work (quadratic
    // moves of nested boxes are bounded by MAX_DEPTH; intrinsic sizing is
    // linear). Compare a 100-deep and a 200-deep chain.
    let time = |depth| {
        let (d, _) = nested_chain(depth);
        let start = std::time::Instant::now();
        for _ in 0..3 {
            d.layout();
        }
        start.elapsed()
    };
    let small = time(100);
    let big = time(200);
    assert!(
        big < small * 8 + std::time::Duration::from_millis(200),
        "100 deep: {small:?}, 200 deep: {big:?}"
    );
}

#[test]
fn hundred_thousand_inline_blocks_in_one_paragraph() {
    const N: usize = 100_000;
    let mut d = Doc::new();
    let (_, body) = d.html_body();
    let p = para(&mut d, body, None);
    for _ in 0..N {
        let b = d.el(p, "span", ib());
        d.text(b, "x");
        d.text(p, " ");
    }
    let start = std::time::Instant::now();
    let t = d.layout();
    let elapsed = start.elapsed();
    let pb = get(&t, p);
    let placed: usize = pb.lines.iter().map(|l| l.atomics.len()).sum();
    assert_eq!(placed, N, "every inline-block is placed exactly once");
    // 8px box + 8px space: 50 per 800px line (the last space hangs).
    assert_eq!(pb.lines.len(), N / 50);
    let last = pb.lines.last().unwrap();
    // Line tops accumulate in f32, so allow rounding drift over 2000 lines.
    assert!(
        (last.rect.y - (N / 50 - 1) as f32 * 19.2).abs() < 2.0,
        "last line at {} (first lines: {:?})",
        last.rect.y,
        pb.lines.iter().take(3).map(|l| l.rect).collect::<Vec<_>>()
    );
    assert!(
        elapsed < std::time::Duration::from_secs(60),
        "took {elapsed:?}"
    );
}

// ---------------------------------------------------------------- positioning

fn relative(top: LPA, right: LPA, bottom: LPA, left: LPA) -> ComputedStyle {
    ComputedStyle {
        position: Position::Relative,
        inset: Edges {
            top,
            right,
            bottom,
            left,
        },
        ..sized(20.0)
    }
}

/// Body with `a` (10 px), `b` (the box under test, 20 px) and `c` (10 px).
fn abc(style_b: ComputedStyle) -> (LayoutTree, NodeId, NodeId, NodeId, NodeId) {
    let mut d = Doc::new();
    let (_, body) = d.html_body();
    let a = d.el(body, "div", sized(10.0));
    let b = d.el(body, "div", style_b);
    let c = d.el(body, "div", sized(10.0));
    (d.layout(), body, a, b, c)
}

#[test]
fn relative_offsets_the_box_but_not_its_siblings_or_parent() {
    let (t, body, a, b, c) = abc(relative(LPA::Px(7.0), LPA::Auto, LPA::Auto, LPA::Px(5.0)));
    let bb = get(&t, b).dimensions.content;
    assert_eq!((bb.x, bb.y, bb.width, bb.height), (5.0, 17.0, 800.0, 20.0));
    assert_eq!(get(&t, a).dimensions.content.y, 0.0);
    assert_eq!(get(&t, c).dimensions.content.y, 30.0);
    assert_eq!(get(&t, body).dimensions.content.height, 40.0);
}

#[test]
fn right_and_bottom_move_the_box_the_other_way() {
    let (t, _, _, b, _) = abc(relative(LPA::Auto, LPA::Px(12.0), LPA::Px(3.0), LPA::Auto));
    let bb = get(&t, b).dimensions.content;
    assert_eq!((bb.x, bb.y), (-12.0, 7.0));
}

#[test]
fn left_beats_right_and_top_beats_bottom() {
    let (t, _, _, b, _) = abc(relative(
        LPA::Px(1.0),
        LPA::Px(50.0),
        LPA::Px(40.0),
        LPA::Px(2.0),
    ));
    let bb = get(&t, b).dimensions.content;
    assert_eq!((bb.x, bb.y), (2.0, 11.0));
}

#[test]
fn negative_offsets_and_static_ignores_offsets() {
    let (t, _, _, b, _) = abc(relative(LPA::Px(-4.0), LPA::Auto, LPA::Auto, LPA::Px(-6.0)));
    let bb = get(&t, b).dimensions.content;
    assert_eq!((bb.x, bb.y), (-6.0, 6.0));
    let mut st = relative(LPA::Px(9.0), LPA::Auto, LPA::Auto, LPA::Px(9.0));
    st.position = Position::Static;
    let (t, _, _, b, _) = abc(st);
    let bb = get(&t, b).dimensions.content;
    assert_eq!((bb.x, bb.y), (0.0, 10.0));
}

#[test]
fn percentage_offsets_resolve_against_the_containing_block() {
    // Body is 800 wide and has auto height: top/bottom percentages are auto.
    let (t, _, _, b, _) = abc(relative(
        LPA::Percent(50.0),
        LPA::Auto,
        LPA::Auto,
        LPA::Percent(10.0),
    ));
    let bb = get(&t, b).dimensions.content;
    assert_eq!((bb.x, bb.y), (80.0, 10.0));
    let (t, _, _, b, _) = abc(relative(
        LPA::Auto,
        LPA::Auto,
        LPA::Percent(50.0),
        LPA::Auto,
    ));
    assert_eq!(get(&t, b).dimensions.content.y, 10.0);

    // A definite containing-block height resolves top/bottom.
    let mut d = Doc::new();
    let (_, body) = d.html_body();
    let wrap = d.el(
        body,
        "div",
        ComputedStyle {
            width: LPA::Px(200.0),
            ..sized(100.0)
        },
    );
    let inner = d.el(
        wrap,
        "div",
        relative(LPA::Percent(10.0), LPA::Auto, LPA::Auto, LPA::Percent(25.0)),
    );
    let bb = get(&d.layout(), inner).dimensions.content;
    assert_eq!((bb.x, bb.y), (50.0, 10.0));
}

#[test]
fn calc_offsets_resolve_like_other_lengths() {
    let calc = lode_css::Calc {
        value: lode_css::Linear {
            px: 10.0,
            percent: 50.0,
            ..Default::default()
        },
        ..Default::default()
    };
    let (t, _, _, b, _) = abc(relative(
        LPA::calc(calc.clone()),
        LPA::Auto,
        LPA::Auto,
        LPA::calc(calc.clone()),
    ));
    let bb = get(&t, b).dimensions.content;
    // Left: 10 + 50% of 800; top has an indefinite basis and is auto.
    assert_eq!((bb.x, bb.y), (410.0, 10.0));
}

#[test]
fn the_whole_subtree_moves_with_a_relative_box() {
    let build = |position: Position| {
        let mut d = Doc::new();
        let (_, body) = d.html_body();
        let outer = d.el(
            body,
            "div",
            ComputedStyle {
                position,
                inset: Edges {
                    top: LPA::Px(13.0),
                    right: LPA::Auto,
                    bottom: LPA::Auto,
                    left: LPA::Px(21.0),
                },
                ..block()
            },
        );
        let text_box = d.el(
            outer,
            "div",
            ComputedStyle {
                padding: Edges::all(LP::Px(3.0)),
                ..block()
            },
        );
        let p = d.el(
            text_box,
            "p",
            ComputedStyle {
                text_decorations: vec![deco(true, false, false, Color::BLACK)],
                ..block()
            },
        );
        d.text(p, "hello world");
        let after = d.el(body, "div", sized(5.0));
        (d.layout(), outer, text_box, p, after)
    };
    let (moved, outer, text_box, p, after) = build(Position::Relative);
    let (base, ..) = build(Position::Static);
    for n in [outer, text_box, p] {
        let (m, s) = (get(&moved, n), get(&base, n));
        assert!(approx(
            m.dimensions.content.x,
            s.dimensions.content.x + 21.0
        ));
        assert!(approx(
            m.dimensions.content.y,
            s.dimensions.content.y + 13.0
        ));
        assert_eq!(m.dimensions.content.width, s.dimensions.content.width);
    }
    let (m, s) = (get(&moved, p), get(&base, p));
    assert!(!m.lines.is_empty());
    for (ml, sl) in m.lines.iter().zip(&s.lines) {
        assert!(approx(ml.rect.x, sl.rect.x + 21.0));
        assert!(approx(ml.rect.y, sl.rect.y + 13.0));
        assert!(approx(ml.baseline, sl.baseline + 13.0));
        for (mf, sf) in ml.fragments.iter().zip(&sl.fragments) {
            assert!(approx(mf.origin.x, sf.origin.x + 21.0));
            assert!(approx(mf.origin.y, sf.origin.y + 13.0));
            assert!(!mf.decorations.is_empty());
            for (md, sd) in mf.decorations.iter().zip(&sf.decorations) {
                assert!(approx(md.y, sd.y + 13.0));
            }
        }
    }
    assert_eq!(
        get(&moved, after).dimensions.content,
        get(&base, after).dimensions.content
    );
}

#[test]
fn nested_relative_offsets_accumulate() {
    let mut d = Doc::new();
    let (_, body) = d.html_body();
    let outer = d.el(
        body,
        "div",
        relative(LPA::Px(10.0), LPA::Auto, LPA::Auto, LPA::Px(10.0)),
    );
    let inner = d.el(
        outer,
        "div",
        relative(LPA::Px(5.0), LPA::Auto, LPA::Auto, LPA::Px(2.0)),
    );
    let t = d.layout();
    let o = get(&t, outer).dimensions.content;
    let i = get(&t, inner).dimensions.content;
    assert_eq!((o.x, o.y), (10.0, 10.0));
    assert_eq!((i.x, i.y), (12.0, 15.0));
}

#[test]
fn a_relative_root_is_offset_too() {
    let mut d = Doc::new();
    let root = d.doc.root();
    let html = d.el(
        root,
        "html",
        relative(LPA::Px(3.0), LPA::Auto, LPA::Auto, LPA::Px(4.0)),
    );
    let t = d.layout();
    let h = get(&t, html).dimensions.content;
    assert_eq!((h.x, h.y), (4.0, 3.0));
}

#[test]
fn huge_and_non_finite_offsets_stay_finite() {
    for v in [1e30, f32::MAX, f32::INFINITY, f32::NAN, -1e30, f32::MIN] {
        let (t, _, _, b, c) = abc(relative(LPA::Px(v), LPA::Px(v), LPA::Px(v), LPA::Px(v)));
        let bb = get(&t, b).dimensions.content;
        for x in [bb.x, bb.y, bb.width, bb.height] {
            assert!(x.is_finite() && x.abs() <= 1e9, "{v}: {x}");
        }
        assert_eq!(get(&t, c).dimensions.content.y, 30.0);
        assert!(t.document_height.is_finite());
    }
    let calc = lode_css::Calc {
        value: lode_css::Linear {
            px: f32::MAX,
            percent: f32::MAX,
            ..Default::default()
        },
        ..Default::default()
    };
    let (t, _, _, b, _) = abc(relative(
        LPA::calc(calc.clone()),
        LPA::Auto,
        LPA::Auto,
        LPA::calc(calc.clone()),
    ));
    let bb = get(&t, b).dimensions.content;
    assert!(bb.x.is_finite() && bb.y.is_finite());
}

#[test]
fn deeply_nested_relative_boxes_do_not_overflow_the_stack() {
    let mut d = Doc::new();
    let (_, body) = d.html_body();
    let mut parent = body;
    let mut last = body;
    for _ in 0..200 {
        last = d.el(
            parent,
            "div",
            relative(LPA::Px(1e8), LPA::Auto, LPA::Auto, LPA::Px(1e8)),
        );
        parent = last;
    }
    let t = d.layout();
    let b = get(&t, last).dimensions.content;
    assert!(b.x.is_finite() && b.y.is_finite());
    assert!(b.x.abs() <= 1e9 && b.y.abs() <= 1e9);
}

// -------------------------------------------------------------------- overflow

#[test]
fn overflow_on_the_root_and_body_belongs_to_the_viewport() {
    let hidden = |s: ComputedStyle| ComputedStyle {
        overflow_x: Overflow::Hidden,
        overflow_y: Overflow::Hidden,
        ..s
    };
    // Body only: it propagates and the body box does not clip.
    let mut d = Doc::new();
    let (_, body) = d.html_body();
    d.styles.set(body, hidden(block()));
    let div = d.el(body, "div", hidden(sized(10.0)));
    let t = d.layout();
    assert_eq!(get(&t, body).style.overflow_x, Overflow::Visible);
    assert_eq!(get(&t, body).style.overflow_y, Overflow::Visible);
    assert_eq!(get(&t, div).style.overflow_x, Overflow::Hidden);
    assert_eq!(get(&t, div).style.overflow_y, Overflow::Hidden);

    // Root and body: the root's propagates, the body's applies to the body.
    let mut d = Doc::new();
    let (html, body) = d.html_body();
    d.styles.set(html, hidden(block()));
    d.styles.set(body, hidden(block()));
    let t = d.layout();
    assert_eq!(get(&t, html).style.overflow_x, Overflow::Visible);
    assert_eq!(get(&t, html).style.overflow_y, Overflow::Visible);
    assert_eq!(get(&t, body).style.overflow_x, Overflow::Hidden);
    assert_eq!(get(&t, body).style.overflow_y, Overflow::Hidden);
}

#[test]
fn overflow_does_not_change_layout() {
    let build = |o: Overflow| {
        let mut d = Doc::new();
        let (_, body) = d.html_body();
        let div = d.el(
            body,
            "div",
            ComputedStyle {
                overflow_x: o,
                overflow_y: o,
                ..sized(10.0)
            },
        );
        let big = d.el(div, "div", sized(500.0));
        let after = d.el(body, "div", sized(1.0));
        let t = d.layout();
        (
            get(&t, div).dimensions,
            get(&t, big).dimensions,
            get(&t, after).dimensions,
        )
    };
    assert_eq!(build(Overflow::Visible), build(Overflow::Hidden));
    assert_eq!(build(Overflow::Visible), build(Overflow::Clip));
}

#[test]
fn relative_offset_moves_inline_blocks_and_list_markers() {
    use crate::ListMarker;
    use lode_css::ListStyleType;
    let build = |position: Position| {
        let mut d = Doc::new();
        let (_, body) = d.html_body();
        let wrap = d.el(
            body,
            "div",
            ComputedStyle {
                position,
                inset: Edges {
                    top: LPA::Px(9.0),
                    right: LPA::Auto,
                    bottom: LPA::Auto,
                    left: LPA::Px(30.0),
                },
                ..block()
            },
        );
        let p = para(&mut d, wrap, None);
        d.text(p, "a ");
        let b = d.el(p, "span", ib());
        d.text(b, "hello");
        let li = d.el(
            wrap,
            "li",
            ComputedStyle {
                display: Display::ListItem,
                list_style_type: ListStyleType::Decimal,
                margin: Edges {
                    left: LPA::Px(40.0),
                    ..Edges::all(LPA::Px(0.0))
                },
                ..ComputedStyle::default()
            },
        );
        d.text(li, "item");
        let after = d.el(body, "div", sized(5.0));
        (d.layout(), b, li, after)
    };
    let (moved, b, li, after) = build(Position::Relative);
    let (base, ..) = build(Position::Static);
    let (m, s) = (
        get_any(&moved, b).dimensions.content,
        get_any(&base, b).dimensions.content,
    );
    assert!(approx(m.x, s.x + 30.0) && approx(m.y, s.y + 9.0));
    let (Some(ListMarker::Text(mm)), Some(ListMarker::Text(sm))) =
        (&get(&moved, li).marker, &get(&base, li).marker)
    else {
        panic!("text markers");
    };
    assert!(approx(mm.origin.x, sm.origin.x + 30.0));
    assert!(approx(mm.origin.y, sm.origin.y + 9.0));
    assert_eq!(
        get(&moved, after).dimensions.content,
        get(&base, after).dimensions.content
    );
}

// ---------------------------------------------------------------- text-transform,
// letter-spacing, text-indent (fake metrics at 16px: 8px per character)

fn text_block(width: f32, f: impl FnOnce(&mut ComputedStyle)) -> ComputedStyle {
    let mut s = ComputedStyle {
        width: LPA::Px(width),
        ..block()
    };
    f(&mut s);
    s
}

#[test]
fn text_transform_uppercase_changes_length_and_width() {
    let mut d = Doc::new();
    let (_, body) = d.html_body();
    let p = d.el(
        body,
        "p",
        text_block(400.0, |s| s.text_transform = TextTransform::Uppercase),
    );
    d.text(p, "stra\u{df}e  \n ok");
    let t = d.layout();
    let pb = get(&t, p);
    // Applied after white-space collapsing; the sharp s maps to two characters.
    assert_eq!(line_texts(pb), ["STRASSE OK"]);
    assert_eq!(pb.lines[0].fragments[0].width, 10.0 * 8.0);
    assert_eq!(pb.lines[0].fragments[0].glyphs.len(), 10);
}

#[test]
fn text_transform_lowercase_and_none() {
    let mut d = Doc::new();
    let (_, body) = d.html_body();
    let lower = d.el(
        body,
        "p",
        text_block(400.0, |s| s.text_transform = TextTransform::Lowercase),
    );
    d.text(lower, "Hello \u{c9}COLE");
    let none = d.el(body, "p", text_block(400.0, |_| {}));
    d.text(none, "Hello \u{c9}COLE");
    let t = d.layout();
    assert_eq!(line_texts(get(&t, lower)), ["hello \u{e9}cole"]);
    assert_eq!(line_texts(get(&t, none)), ["Hello \u{c9}COLE"]);
}

#[test]
fn text_transform_capitalize_words() {
    let mut d = Doc::new();
    let (_, body) = d.html_body();
    let p = d.el(
        body,
        "p",
        text_block(600.0, |s| s.text_transform = TextTransform::Capitalize),
    );
    d.text(p, "hello wORLD (foo) \"bar\" well-known 3d \u{e9}t\u{e9}");
    let q = d.el(
        body,
        "p",
        text_block(600.0, |s| s.text_transform = TextTransform::Capitalize),
    );
    // A word continues across inline element boundaries.
    d.text(q, "ab");
    let span = d.el(q, "span", inline_with_transform());
    d.text(span, "cd ef");
    d.text(q, "gh ij");
    let t = d.layout();
    assert_eq!(
        line_texts(get(&t, p)),
        ["Hello WORLD (Foo) \"Bar\" Well-known 3d \u{c9}t\u{e9}"]
    );
    assert_eq!(line_texts(get(&t, q)), ["Abcd Efgh Ij"]);
}

fn inline_with_transform() -> ComputedStyle {
    ComputedStyle {
        text_transform: TextTransform::Capitalize,
        ..inline()
    }
}

#[test]
fn text_transform_affects_line_breaking() {
    let mut d = Doc::new();
    let (_, body) = d.html_body();
    // "\u{df} x" is 3 characters (24px) and fits in 24px; uppercased "SS X" is 32px.
    let plain = d.el(body, "p", text_block(24.0, |_| {}));
    d.text(plain, "\u{df} x");
    let upper = d.el(
        body,
        "p",
        text_block(24.0, |s| s.text_transform = TextTransform::Uppercase),
    );
    d.text(upper, "\u{df} x");
    let t = d.layout();
    assert_eq!(line_texts(get(&t, plain)), ["\u{df} x"]);
    assert_eq!(line_texts(get(&t, upper)), ["SS", "X"]);
}

#[test]
fn text_transform_in_pre_keeps_layout_of_spaces() {
    let mut d = Doc::new();
    let (_, body) = d.html_body();
    let p = d.el(
        body,
        "pre",
        text_block(400.0, |s| {
            s.white_space_collapse = WhiteSpace::Pre.collapse();
            s.text_wrap_mode = lode_css::TextWrapMode::Nowrap;
            s.text_transform = TextTransform::Uppercase;
        }),
    );
    d.text(p, "a  b\nc");
    let t = d.layout();
    assert_eq!(line_texts(get(&t, p)), ["A  B", "C"]);
}

#[test]
fn a_space_that_does_not_wrap_allows_no_break_after_it() {
    let nowrap = || ComputedStyle {
        text_wrap_mode: lode_css::TextWrapMode::Nowrap,
        ..inline()
    };
    for (before, held, after, lines) in [
        ("aaaa bb ", "- ", "cccc", ["aaaa bb", "- cccc"]),
        ("aaaa bb", " ", "cccc", ["aaaa", "bb cccc"]),
        // The wrapping space keeps its opportunity when it collapses into the other.
        ("aaaa bb ", "- ", " cccc", ["aaaa bb -", "cccc"]),
        ("aaaa bb ", "-", " cccc", ["aaaa bb -", "cccc"]),
    ] {
        let mut d = Doc::new();
        let (_, body) = d.html_body();
        // Ten characters.
        let p = d.el(body, "p", text_block(80.0, |_| {}));
        d.text(p, before);
        let span = d.el(p, "span", nowrap());
        d.text(span, held);
        d.text(p, after);
        let t = d.layout();
        assert_eq!(line_texts(get(&t, p)), lines, "{before}[{held}]{after}");
    }
}

#[test]
fn letter_spacing_widens_every_character() {
    let mut d = Doc::new();
    let (_, body) = d.html_body();
    let p = d.el(body, "p", text_block(400.0, |s| s.letter_spacing = 2.0));
    d.text(p, "abcd");
    let t = d.layout();
    let f = &get(&t, p).lines[0].fragments[0];
    // 4 characters * (8 + 2); the spacing follows each character including the last.
    assert_eq!(f.width, 40.0);
    assert_eq!(f.glyphs.len(), 4);
    assert!(f.glyphs.iter().all(|g| g.x_advance == 10.0));
    let sum: f32 = f.glyphs.iter().map(|g| g.x_advance).sum();
    assert_eq!(
        sum, f.width,
        "painted advances agree with the measured width"
    );
}

#[test]
fn letter_spacing_negative_and_zero() {
    let mut d = Doc::new();
    let (_, body) = d.html_body();
    let neg = d.el(body, "p", text_block(400.0, |s| s.letter_spacing = -2.0));
    d.text(neg, "abcd");
    let zero = d.el(body, "p", text_block(400.0, |_| {}));
    d.text(zero, "abcd");
    let t = d.layout();
    assert_eq!(get(&t, neg).lines[0].fragments[0].width, 24.0);
    assert_eq!(get(&t, zero).lines[0].fragments[0].width, 32.0);
}

#[test]
fn letter_spacing_changes_line_breaking() {
    let mut d = Doc::new();
    let (_, body) = d.html_body();
    // "ab cd" is 5 * 8 = 40px and fits in 40px; with 4px spacing it is 5 * 12 = 60px.
    let plain = d.el(body, "p", text_block(40.0, |_| {}));
    d.text(plain, "ab cd");
    let spaced = d.el(body, "p", text_block(40.0, |s| s.letter_spacing = 4.0));
    d.text(spaced, "ab cd");
    let t = d.layout();
    assert_eq!(line_texts(get(&t, plain)), ["ab cd"]);
    assert_eq!(line_texts(get(&t, spaced)), ["ab", "cd"]);
}

#[test]
fn letter_spacing_per_run_and_in_intrinsic_width() {
    let mut d = Doc::new();
    let (_, body) = d.html_body();
    let p = d.el(body, "p", text_block(400.0, |_| {}));
    d.text(p, "ab");
    let span = d.el(
        p,
        "span",
        ComputedStyle {
            letter_spacing: 3.0,
            ..inline()
        },
    );
    d.text(span, "cd");
    let ib_box = d.el(p, "span", ib());
    d.text(ib_box, "xy");
    let ib_spaced = d.el(p, "span", ib_with(|s| s.letter_spacing = 4.0));
    d.text(ib_spaced, "xy");
    let t = d.layout();
    let line = &get(&t, p).lines[0];
    assert_eq!(line.fragments[0].width, 16.0);
    assert_eq!(line.fragments[1].width, 22.0);
    assert_eq!(line.fragments[1].origin.x, 16.0);
    // Shrink-to-fit uses the spaced content width: 2 * 8 vs 2 * (8 + 4).
    assert_eq!(
        find_any(get(&t, p), ib_box)
            .unwrap()
            .dimensions
            .content
            .width,
        16.0
    );
    assert_eq!(
        find_any(get(&t, p), ib_spaced)
            .unwrap()
            .dimensions
            .content
            .width,
        24.0
    );
}

#[test]
fn word_spacing_widens_separators_only() {
    let mut d = Doc::new();
    let (_, body) = d.html_body();
    let p = d.el(body, "p", text_block(400.0, |s| s.word_spacing = 5.0));
    // Collapsed whitespace is one space; the NBSP is a separator too.
    d.text(p, "a   b\u{a0}c");
    let t = d.layout();
    let f = &get(&t, p).lines[0].fragments[0];
    assert_eq!(f.width, 5.0 * 8.0 + 2.0 * 5.0);
    let advances: Vec<f32> = f.glyphs.iter().map(|g| g.x_advance).collect();
    assert_eq!(advances, [8.0, 13.0, 8.0, 13.0, 8.0]);
    let sum: f32 = advances.iter().sum();
    assert_eq!(sum, f.width, "painted advances agree with the width");
}

#[test]
fn word_spacing_negative_and_with_letter_spacing() {
    let mut d = Doc::new();
    let (_, body) = d.html_body();
    let neg = d.el(body, "p", text_block(400.0, |s| s.word_spacing = -3.0));
    d.text(neg, "a b c");
    let both = d.el(
        body,
        "p",
        text_block(400.0, |s| {
            s.word_spacing = 4.0;
            s.letter_spacing = 2.0;
        }),
    );
    d.text(both, "a b");
    let t = d.layout();
    assert_eq!(get(&t, neg).lines[0].fragments[0].width, 40.0 - 6.0);
    // 3 clusters * (8 + 2) plus 4 for the one space.
    assert_eq!(get(&t, both).lines[0].fragments[0].width, 34.0);
}

#[test]
fn word_spacing_changes_line_breaking_and_pre_keeps_every_space() {
    let mut d = Doc::new();
    let (_, body) = d.html_body();
    // "ab cd" is 40px and fits in 40px; with 4px word spacing it is 44px.
    let plain = d.el(body, "p", text_block(40.0, |_| {}));
    d.text(plain, "ab cd");
    let spaced = d.el(body, "p", text_block(40.0, |s| s.word_spacing = 4.0));
    d.text(spaced, "ab cd");
    let tight = d.el(body, "p", text_block(32.0, |s| s.word_spacing = -8.0));
    d.text(tight, "ab cd");
    let pre = d.el(
        body,
        "p",
        text_block(400.0, |s| {
            s.white_space_collapse = WhiteSpace::Pre.collapse();
            s.text_wrap_mode = lode_css::TextWrapMode::Nowrap;
            s.word_spacing = 3.0;
        }),
    );
    d.text(pre, "a  b");
    let t = d.layout();
    assert_eq!(line_texts(get(&t, plain)), ["ab cd"]);
    assert_eq!(line_texts(get(&t, spaced)), ["ab", "cd"]);
    // Negative spacing lets "ab cd" (40 - 8 = 32px) fit in 32px.
    assert_eq!(line_texts(get(&t, tight)), ["ab cd"]);
    assert_eq!(get(&t, pre).lines[0].fragments[0].width, 32.0 + 6.0);
}

#[test]
fn word_spacing_in_intrinsic_widths() {
    let mut d = Doc::new();
    let (_, body) = d.html_body();
    let p = d.el(body, "p", text_block(400.0, |_| {}));
    d.text(p, "ab");
    let plain = d.el(p, "span", ib());
    d.text(plain, "x y");
    let wide = d.el(p, "span", ib_with(|s| s.word_spacing = 6.0));
    d.text(wide, "x y");
    let neg = d.el(p, "span", ib_with(|s| s.word_spacing = -4.0));
    d.text(neg, "x y");
    let t = d.layout();
    let w = |n| find_any(get(&t, p), n).unwrap().dimensions.content.width;
    assert_eq!(w(plain), 24.0);
    assert_eq!(w(wide), 30.0);
    assert_eq!(w(neg), 20.0);
}

#[test]
fn text_indent_shifts_only_the_first_line() {
    let mut d = Doc::new();
    let (_, body) = d.html_body();
    // Width 80 holds 10 characters; the indent leaves 64px for the first line.
    let p = d.el(
        body,
        "p",
        text_block(80.0, |s| s.text_indent = LP::Px(16.0)),
    );
    d.text(p, "abcd efgh ijkl");
    let t = d.layout();
    let pb = get(&t, p);
    assert_eq!(line_texts(pb), ["abcd", "efgh ijkl"]);
    assert_eq!(pb.lines[0].fragments[0].origin.x, 16.0);
    assert_eq!(pb.lines[0].rect.x, 16.0);
    assert_eq!(pb.lines[0].rect.width, 64.0);
    assert_eq!(pb.lines[1].fragments[0].origin.x, 0.0);
    assert_eq!(pb.lines[1].rect.width, 80.0);
}

#[test]
fn text_indent_does_not_apply_after_a_forced_break() {
    let mut d = Doc::new();
    let (_, body) = d.html_body();
    let p = d.el(
        body,
        "p",
        text_block(200.0, |s| s.text_indent = LP::Px(20.0)),
    );
    d.text(p, "one");
    d.el(p, "br", inline());
    d.text(p, "two");
    let t = d.layout();
    let pb = get(&t, p);
    assert_eq!(pb.lines[0].fragments[0].origin.x, 20.0);
    assert_eq!(pb.lines[1].fragments[0].origin.x, 0.0);
}

#[test]
fn text_indent_hanging_indents_every_line_but_the_first() {
    let mut d = Doc::new();
    let (_, body) = d.html_body();
    let p = d.el(
        body,
        "p",
        text_block(80.0, |s| {
            s.text_indent = LP::Px(16.0);
            s.text_indent_hanging = true;
        }),
    );
    d.text(p, "abcd efgh ijkl");
    let t = d.layout();
    let pb = get(&t, p);
    assert_eq!(line_texts(pb), ["abcd efgh", "ijkl"]);
    assert_eq!(pb.lines[0].fragments[0].origin.x, 0.0);
    assert_eq!(pb.lines[0].rect.width, 80.0);
    assert_eq!(pb.lines[1].fragments[0].origin.x, 16.0);
    assert_eq!(pb.lines[1].rect.width, 64.0);
}

#[test]
fn text_indent_each_line_indents_the_first_line_after_a_forced_break() {
    let mut d = Doc::new();
    let (_, body) = d.html_body();
    let p = d.el(
        body,
        "p",
        text_block(80.0, |s| {
            s.text_indent = LP::Px(16.0);
            s.text_indent_each_line = true;
        }),
    );
    d.text(p, "abcd efgh ijkl");
    d.el(p, "br", inline());
    d.text(p, "mnop");
    let t = d.layout();
    let pb = get(&t, p);
    // Soft-wrapped lines are not indented; the line after the forced break is.
    assert_eq!(line_texts(pb), ["abcd", "efgh ijkl", "mnop"]);
    assert_eq!(pb.lines[0].fragments[0].origin.x, 16.0);
    assert_eq!(pb.lines[0].rect.width, 64.0);
    assert_eq!(pb.lines[1].fragments[0].origin.x, 0.0);
    assert_eq!(pb.lines[1].rect.width, 80.0);
    assert_eq!(pb.lines[2].fragments[0].origin.x, 16.0);
    assert_eq!(pb.lines[2].rect.width, 64.0);
}

#[test]
fn text_indent_each_line_indents_after_a_preserved_newline() {
    let mut d = Doc::new();
    let (_, body) = d.html_body();
    let p = d.el(
        body,
        "p",
        text_block(200.0, |s| {
            s.text_indent = LP::Px(20.0);
            s.text_indent_each_line = true;
            s.white_space_collapse = WhiteSpace::PreLine.collapse();
        }),
    );
    d.text(p, "one\ntwo\nthree");
    let t = d.layout();
    let pb = get(&t, p);
    assert_eq!(line_texts(pb), ["one", "two", "three"]);
    for line in &pb.lines {
        assert_eq!(line.fragments[0].origin.x, 20.0);
        assert_eq!(line.rect.width, 180.0);
    }
}

#[test]
fn text_indent_hanging_and_each_line_together() {
    let mut d = Doc::new();
    let (_, body) = d.html_body();
    let p = d.el(
        body,
        "p",
        text_block(80.0, |s| {
            s.text_indent = LP::Px(16.0);
            s.text_indent_hanging = true;
            s.text_indent_each_line = true;
        }),
    );
    d.text(p, "one two three");
    d.el(p, "br", inline());
    d.text(p, "four five six");
    let t = d.layout();
    let pb = get(&t, p);
    // The first line of the block and of the paragraph after the break are not indented;
    // lines after a soft wrap (even after a forced break) are.
    assert_eq!(line_texts(pb), ["one two", "three", "four five", "six"]);
    assert_eq!(pb.lines[0].fragments[0].origin.x, 0.0);
    assert_eq!(pb.lines[0].rect.width, 80.0);
    assert_eq!(pb.lines[1].fragments[0].origin.x, 16.0);
    assert_eq!(pb.lines[1].rect.width, 64.0);
    assert_eq!(pb.lines[2].fragments[0].origin.x, 0.0);
    assert_eq!(pb.lines[2].rect.width, 80.0);
    assert_eq!(pb.lines[3].fragments[0].origin.x, 16.0);
    assert_eq!(pb.lines[3].rect.width, 64.0);
}

#[test]
fn text_indent_hanging_and_each_line_with_percentages() {
    let mut d = Doc::new();
    let (_, body) = d.html_body();
    // 25% of 80 is 20.
    let hang = d.el(
        body,
        "p",
        text_block(80.0, |s| {
            s.text_indent = LP::Percent(25.0);
            s.text_indent_hanging = true;
        }),
    );
    d.text(hang, "abcd efgh ijkl");
    let each = d.el(
        body,
        "p",
        text_block(80.0, |s| {
            s.text_indent = LP::Percent(25.0);
            s.text_indent_each_line = true;
        }),
    );
    d.text(each, "one");
    d.el(each, "br", inline());
    d.text(each, "two");
    let both = d.el(
        body,
        "p",
        text_block(80.0, |s| {
            s.text_indent = LP::Percent(25.0);
            s.text_indent_hanging = true;
            s.text_indent_each_line = true;
        }),
    );
    d.text(both, "one");
    d.el(both, "br", inline());
    d.text(both, "two");
    let t = d.layout();
    let hb = get(&t, hang);
    assert_eq!(line_texts(hb), ["abcd efgh", "ijkl"]);
    assert_eq!(hb.lines[0].fragments[0].origin.x, 0.0);
    assert_eq!(hb.lines[1].fragments[0].origin.x, 20.0);
    assert_eq!(hb.lines[1].rect.width, 60.0);
    let eb = get(&t, each);
    assert_eq!(eb.lines[0].fragments[0].origin.x, 20.0);
    assert_eq!(eb.lines[1].fragments[0].origin.x, 20.0);
    let bb = get(&t, both);
    assert_eq!(bb.lines[0].fragments[0].origin.x, 0.0);
    assert_eq!(bb.lines[1].fragments[0].origin.x, 0.0);
}

#[test]
fn text_indent_hanging_and_each_line_in_intrinsic_width() {
    let mut d = Doc::new();
    let (_, body) = d.html_body();
    let wrap = d.el(body, "p", block());
    let ib = |d: &mut Doc, wrap: NodeId, hanging: bool, each_line: bool| {
        let span = d.el(
            wrap,
            "span",
            ib_with(|s| {
                s.text_indent = LP::Px(10.0);
                s.text_indent_hanging = hanging;
                s.text_indent_each_line = each_line;
            }),
        );
        d.text(span, "abcd");
        span
    };
    let plain = ib(&mut d, wrap, false, false);
    let hang = ib(&mut d, wrap, true, false);
    let each = ib(&mut d, wrap, false, true);
    let both = ib(&mut d, wrap, true, true);
    let t = d.layout();
    let w = |n| find_any(get(&t, wrap), n).unwrap().dimensions.content.width;
    // 4 characters = 32px; only the flags that indent the first line widen it to 42px.
    assert_eq!(w(plain), 42.0);
    assert_eq!(w(hang), 32.0);
    assert_eq!(w(each), 42.0);
    assert_eq!(w(both), 32.0);
}

#[test]
fn text_indent_negative_and_percentage() {
    let mut d = Doc::new();
    let (_, body) = d.html_body();
    let neg = d.el(
        body,
        "p",
        text_block(80.0, |s| s.text_indent = LP::Px(-16.0)),
    );
    // 12 characters = 96px fit in 80 + 16 on the first line.
    d.text(neg, "abcdefghijk l");
    let pct = d.el(
        body,
        "p",
        text_block(200.0, |s| s.text_indent = LP::Percent(10.0)),
    );
    d.text(pct, "abcd");
    let calc = d.el(
        body,
        "p",
        text_block(200.0, |s| {
            s.text_indent = LP::calc(lode_css::Calc {
                value: lode_css::Linear {
                    px: 10.0,
                    percent: 5.0,
                    ..Default::default()
                },
                lo: [None, None],
                nl: None,
                hi: [None, None],
                hypot: None,
                term: None,
                anchors: Vec::new(),
            });
        }),
    );
    d.text(calc, "abcd");
    let t = d.layout();
    let nb = get(&t, neg);
    assert_eq!(nb.lines[0].fragments[0].origin.x, -16.0);
    assert_eq!(nb.lines[0].rect.width, 96.0);
    assert_eq!(line_texts(nb), ["abcdefghijk", "l"]);
    assert_eq!(get(&t, pct).lines[0].fragments[0].origin.x, 20.0);
    assert_eq!(get(&t, calc).lines[0].fragments[0].origin.x, 20.0);
}

#[test]
fn text_indent_with_text_align_and_intrinsic_width() {
    let mut d = Doc::new();
    let (_, body) = d.html_body();
    let p = d.el(
        body,
        "p",
        text_block(100.0, |s| {
            s.text_indent = LP::Px(20.0);
            s.text_align = TextAlign::Center;
        }),
    );
    d.text(p, "abcd");
    let wrap = d.el(body, "p", block());
    let ib_box = d.el(wrap, "span", ib_with(|s| s.text_indent = LP::Px(10.0)));
    d.text(ib_box, "abcd");
    let t = d.layout();
    // Centered in the 80px left of the indent: (80 - 32) / 2 + 20.
    assert_eq!(get(&t, p).lines[0].fragments[0].origin.x, 44.0);
    // Shrink-to-fit includes the indent: 32 + 10.
    assert_eq!(
        find_any(get(&t, wrap), ib_box)
            .unwrap()
            .dimensions
            .content
            .width,
        42.0
    );
}

// ---------------------------------------------------------------- inline element boxes

const RED: Color = Color::rgb(255, 0, 0);

/// An inline element with `pad` px padding on every side, `border` px solid border and a red
/// background, in the fake font (16 px: 8 px per character, ascent 12.8, descent 3.2).
fn boxed_inline(pad: f32, border: f32) -> ComputedStyle {
    ComputedStyle {
        background_color: RED,
        padding: Edges {
            top: LP::Px(pad),
            right: LP::Px(pad),
            bottom: LP::Px(pad),
            left: LP::Px(pad),
        },
        border_width: Edges::all(border),
        border_style: Edges::all(lode_css::BorderStyle::Solid),
        ..inline()
    }
}

/// Like [`boxed_inline`] with horizontal padding `pad` and a 2 px border, no vertical padding.
fn wide_edges(pad: f32) -> ComputedStyle {
    ComputedStyle {
        padding: Edges {
            top: LP::Px(0.0),
            right: LP::Px(pad),
            bottom: LP::Px(0.0),
            left: LP::Px(pad),
        },
        ..boxed_inline(0.0, 2.0)
    }
}

/// `<p width><span style>{text}</span></p>`; returns (document, p, span).
fn span_in_p(width: f32, style: ComputedStyle, text: &str) -> (Doc, NodeId, NodeId) {
    let mut d = Doc::new();
    let (_, body) = d.html_body();
    let p = para(&mut d, body, Some(width));
    let s = d.el(p, "span", style);
    d.text(s, text);
    (d, p, s)
}

#[test]
fn inline_box_single_line_geometry() {
    let mut d = Doc::new();
    let (_, body) = d.html_body();
    let p = para(&mut d, body, None);
    d.text(p, "ab ");
    let s = d.el(p, "span", boxed_inline(2.0, 1.0));
    d.text(s, "cd");
    d.text(p, " ef");
    let t = d.layout();
    let line = &get(&t, p).lines[0];
    assert_eq!(line.inline_boxes.len(), 1);
    let b = &line.inline_boxes[0];
    assert_eq!(b.node, s);
    assert_eq!(b.before_fragment, 1);
    // "ab " is 24 px; the box starts there, 3 px of padding + border before "cd" (16 px).
    assert!(approx(b.rect.x, 24.0) && approx(b.rect.width, 3.0 + 16.0 + 3.0));
    let frag = |text: &str| line.fragments.iter().find(|f| &*f.text == text).unwrap();
    assert!(approx(frag("cd").origin.x, 27.0));
    assert!(approx(frag(" ef").origin.x, 46.0));
    // Ascent 12.8 above and descent 3.2 below the baseline, plus padding and border.
    assert!(approx(b.rect.y, line.baseline - 12.8 - 3.0));
    assert!(approx(b.rect.height, 16.0 + 6.0));
    assert_eq!(
        b.border,
        crate::EdgeSizes {
            top: 1.0,
            right: 1.0,
            bottom: 1.0,
            left: 1.0
        }
    );
    // Vertical padding and border do not change the line height.
    assert!(approx(line.rect.height, 19.2));
}

#[test]
fn inline_box_split_over_two_lines_slices_the_edges() {
    // Edges are 10 padding + 2 border = 12 px each side.
    let (d, p, _) = span_in_p(60.0, wide_edges(10.0), "aa bb cc");
    let t = d.layout();
    let lines = &get(&t, p).lines;
    assert_eq!(lines.len(), 2);
    let (a, b) = (&lines[0].inline_boxes[0], &lines[1].inline_boxes[0]);
    // Line 1: start edge only; it ends at the end of "bb" (the space hangs).
    assert!(approx(a.rect.x, 0.0) && approx(a.rect.width, 12.0 + 24.0 + 16.0));
    assert_eq!((a.border.left, a.border.right), (2.0, 0.0));
    // Line 2: end edge only; it starts at the line start.
    assert!(approx(b.rect.x, 0.0) && approx(b.rect.width, 16.0 + 12.0));
    assert_eq!((b.border.left, b.border.right), (0.0, 2.0));
    assert!(
        approx(lines[1].fragments[0].origin.x, 0.0),
        "no start edge on line 2"
    );
    assert!(b.rect.y > a.rect.y);
}

#[test]
fn inline_box_split_over_three_lines_has_a_plain_middle_fragment() {
    let (d, p, _) = span_in_p(40.0, wide_edges(10.0), "aa bb cc dd");
    let t = d.layout();
    let lines = &get(&t, p).lines;
    assert_eq!(lines.len(), 3, "{:?}", line_texts(get(&t, p)));
    let b: Vec<_> = lines.iter().map(|l| &l.inline_boxes[0]).collect();
    assert_eq!((b[0].border.left, b[0].border.right), (2.0, 0.0));
    assert_eq!((b[1].border.left, b[1].border.right), (0.0, 0.0));
    assert!(approx(b[1].rect.width, 40.0), "'bb cc' with no edges");
    assert_eq!((b[2].border.left, b[2].border.right), (0.0, 2.0));
    assert!(approx(b[2].rect.width, 16.0 + 12.0));
}

/// [`wide_edges`] with `box-decoration-break: clone`.
fn cloned(pad: f32) -> ComputedStyle {
    ComputedStyle {
        box_decoration_break: lode_css::BoxDecorationBreak::Clone,
        ..wide_edges(pad)
    }
}

#[test]
fn inline_box_clone_puts_both_edges_on_every_line() {
    // Edges are 10 padding + 2 border = 12 px each side, on both lines.
    let (d, p, _) = span_in_p(80.0, cloned(10.0), "aa bb cc");
    let t = d.layout();
    let lines = &get(&t, p).lines;
    assert_eq!(lines.len(), 2, "{:?}", line_texts(get(&t, p)));
    let (a, b) = (&lines[0].inline_boxes[0], &lines[1].inline_boxes[0]);
    // Line 1: "aa bb" with both edges.
    assert!(approx(a.rect.x, 0.0) && approx(a.rect.width, 12.0 + 40.0 + 12.0));
    assert_eq!((a.border.left, a.border.right), (2.0, 2.0));
    // Line 2: the start edge pushes "cc" right, and the end edge follows it.
    assert!(approx(b.rect.x, 0.0) && approx(b.rect.width, 12.0 + 16.0 + 12.0));
    assert_eq!((b.border.left, b.border.right), (2.0, 2.0));
    assert!(approx(lines[0].fragments[0].origin.x, 12.0));
    assert!(approx(lines[1].fragments[0].origin.x, 12.0));
}

#[test]
fn inline_box_clone_end_edge_makes_the_line_break_earlier() {
    // 60 px fits "aa bb" after one start edge (slice, 12 + 40) but not after both edges
    // (clone: 24 px of edges leave 36 px, so only "aa" fits).
    let (d, p, _) = span_in_p(60.0, wide_edges(10.0), "aa bb cc");
    let t = d.layout();
    assert_eq!(line_texts(get(&t, p)), ["aa bb", "cc"]);

    let (d, p, _) = span_in_p(60.0, cloned(10.0), "aa bb cc");
    let t = d.layout();
    let lines = &get(&t, p).lines;
    assert_eq!(line_texts(get(&t, p)), ["aa", "bb", "cc"]);
    // Every line, including the middle one, has both edges.
    for line in lines {
        let b = &line.inline_boxes[0];
        assert_eq!((b.border.left, b.border.right), (2.0, 2.0), "{:?}", b.rect);
        assert!(approx(b.rect.width, 12.0 + 16.0 + 12.0), "{:?}", b.rect);
    }
}

#[test]
fn inline_box_clone_margin_is_on_every_fragment_but_outside_the_painting() {
    // Start and end edges are 4 margin + 12 padding and border = 16 px each.
    let mut style = cloned(10.0);
    style.margin = Edges {
        top: LPA::Px(0.0),
        right: LPA::Px(4.0),
        bottom: LPA::Px(0.0),
        left: LPA::Px(4.0),
    };
    let (mut d, p, _) = span_in_p(100.0, style, "ab");
    d.text(p, "c");
    let t = d.layout();
    let line = &get(&t, p).lines[0];
    let b = &line.inline_boxes[0];
    // The background and border start after the margin and end before the other one.
    assert!(approx(b.rect.x, 4.0) && approx(b.rect.width, 12.0 + 16.0 + 12.0));
    let frag = |text: &str| line.fragments.iter().find(|f| &*f.text == text).unwrap();
    assert!(approx(frag("ab").origin.x, 16.0));
    assert!(approx(frag("c").origin.x, 48.0));
}

/// [`cloned`] with a 4 px margin on both inline sides.
fn cloned_with_margins(pad: f32) -> ComputedStyle {
    let mut style = cloned(pad);
    style.margin = Edges {
        top: LPA::Px(0.0),
        right: LPA::Px(4.0),
        bottom: LPA::Px(0.0),
        left: LPA::Px(4.0),
    };
    style
}

#[test]
fn inline_box_clone_margins_stay_outside_every_wrapped_fragment() {
    // Edges are 4 margin + 12 padding and border = 16 px per side; "aa bb" needs 40 + 32 = 72.
    let (d, p, _) = span_in_p(80.0, cloned_with_margins(10.0), "aa bb cc");
    let t = d.layout();
    let lines = &get(&t, p).lines;
    assert_eq!(line_texts(get(&t, p)), ["aa bb", "cc"]);
    let (a, b) = (&lines[0].inline_boxes[0], &lines[1].inline_boxes[0]);
    // The box starts after the left margin and ends before the right one, on both lines.
    assert!(approx(a.rect.x, 4.0), "{:?}", a.rect);
    assert!(approx(a.rect.width, 12.0 + 40.0 + 12.0), "{:?}", a.rect);
    assert!(approx(b.rect.x, 4.0), "{:?}", b.rect);
    assert!(approx(b.rect.width, 12.0 + 16.0 + 12.0), "{:?}", b.rect);
    assert!(approx(lines[0].fragments[0].origin.x, 16.0));
    assert!(approx(lines[1].fragments[0].origin.x, 16.0));
}

#[test]
fn inline_box_clone_margins_over_three_lines() {
    let (d, p, _) = span_in_p(60.0, cloned_with_margins(10.0), "aa bb cc");
    let t = d.layout();
    let lines = &get(&t, p).lines;
    assert_eq!(line_texts(get(&t, p)), ["aa", "bb", "cc"]);
    for line in lines {
        let b = &line.inline_boxes[0];
        assert!(approx(b.rect.x, 4.0), "{:?}", b.rect);
        assert!(approx(b.rect.width, 12.0 + 16.0 + 12.0), "{:?}", b.rect);
        assert_eq!((b.border.left, b.border.right), (2.0, 2.0));
        assert!(approx(line.fragments[0].origin.x, 16.0));
    }
}

#[test]
fn inline_box_clone_margins_in_a_right_to_left_block_slice_without_margin_paint() {
    // A right-to-left block slices (see the bidi fallback test); the margins still stay outside
    // the painted boxes of the first and the last fragment.
    let mut d = Doc::new();
    let (_, body) = d.html_body();
    let p = d.el(
        body,
        "p",
        ComputedStyle {
            width: LPA::Px(80.0),
            direction: lode_css::Direction::Rtl,
            ..block()
        },
    );
    let s = d.el(p, "span", cloned_with_margins(10.0));
    d.text(s, "aa bb cc");
    let t = d.layout();
    let lines = &get(&t, p).lines;
    assert!(lines.len() >= 2, "{:?}", line_texts(get(&t, p)));
    let (first, last) = (
        &lines[0].inline_boxes[0],
        &lines[lines.len() - 1].inline_boxes[0],
    );
    // Sliced: the first fragment (start edge on the right) stops 4 px inside the line, the last
    // one (end edge on the left) has its 12 px edge but not the 4 px margin in its width.
    assert!(
        approx(first.rect.x + first.rect.width, 80.0 - 4.0),
        "{:?}",
        first.rect
    );
    assert!(
        approx(last.rect.x + last.rect.width, 80.0),
        "{:?}",
        last.rect
    );
    assert!(approx(last.rect.width, 12.0 + 16.0), "{:?}", last.rect);
}

#[test]
fn inline_box_clone_across_a_forced_break_has_both_edges_on_each_line() {
    let mut d = Doc::new();
    let (_, body) = d.html_body();
    let p = para(&mut d, body, None);
    let s = d.el(p, "span", cloned(10.0));
    d.text(s, "aa");
    d.el(s, "br", inline());
    d.text(s, "bb");
    let t = d.layout();
    let lines = &get(&t, p).lines;
    assert_eq!(line_texts(get(&t, p)), ["aa", "bb"]);
    for line in lines {
        let b = &line.inline_boxes[0];
        assert!(approx(b.rect.x, 0.0) && approx(b.rect.width, 12.0 + 16.0 + 12.0));
        assert_eq!((b.border.left, b.border.right), (2.0, 2.0));
        assert!(approx(line.fragments[0].origin.x, 12.0));
    }
}

#[test]
fn nested_inline_boxes_clone_their_own_edges() {
    let mut d = Doc::new();
    let (_, body) = d.html_body();
    let p = para(&mut d, body, None);
    let outer = d.el(
        p,
        "span",
        ComputedStyle {
            box_decoration_break: lode_css::BoxDecorationBreak::Clone,
            ..boxed_inline(3.0, 0.0)
        },
    );
    let inner = d.el(
        outer,
        "b",
        ComputedStyle {
            box_decoration_break: lode_css::BoxDecorationBreak::Clone,
            ..boxed_inline(5.0, 0.0)
        },
    );
    d.text(inner, "x");
    let t = d.layout();
    let line = &get(&t, p).lines[0];
    assert_eq!(line.inline_boxes.len(), 2);
    // Outer: 3 + 5 + "x" (8) + 5 + 3; inner: 5 + 8 + 5.
    assert!(approx(line.inline_boxes[0].rect.x, 0.0));
    assert!(approx(
        line.inline_boxes[0].rect.width,
        3.0 + 5.0 + 8.0 + 5.0 + 3.0
    ));
    assert!(approx(line.inline_boxes[1].rect.x, 3.0));
    assert!(approx(line.inline_boxes[1].rect.width, 5.0 + 8.0 + 5.0));
    assert!(approx(line.fragments[0].origin.x, 8.0));
}

#[test]
fn inline_box_clone_edges_are_aligned() {
    // Centred: 12 + 8 + 12 px of box in a 100 px line leaves 30 px on the left.
    let mut style = cloned(10.0);
    style.padding = Edges {
        top: LP::Px(0.0),
        right: LP::Px(10.0),
        bottom: LP::Px(0.0),
        left: LP::Px(10.0),
    };
    let mut d = Doc::new();
    let (_, body) = d.html_body();
    let p = d.el(
        body,
        "p",
        ComputedStyle {
            width: LPA::Px(100.0),
            text_align: TextAlign::Center,
            ..block()
        },
    );
    let s = d.el(p, "span", style);
    d.text(s, "ab");
    let t = d.layout();
    let line = &get(&t, p).lines[0];
    let b = &line.inline_boxes[0];
    assert!(approx(b.rect.x, 30.0) && approx(b.rect.width, 12.0 + 16.0 + 12.0));
    assert!(approx(line.fragments[0].origin.x, 42.0));
}

#[test]
fn inline_box_clone_falls_back_to_slice_in_a_bidi_paragraph() {
    // A right-to-left block: the fragment's edges would have to follow the visual order of its
    // content, so `clone` slices the box there (a documented deviation).
    let mut d = Doc::new();
    let (_, body) = d.html_body();
    let p = d.el(
        body,
        "p",
        ComputedStyle {
            width: LPA::Px(60.0),
            direction: lode_css::Direction::Rtl,
            ..block()
        },
    );
    let s = d.el(p, "span", cloned(10.0));
    d.text(s, "aa bb cc");
    let t = d.layout();
    let lines = &get(&t, p).lines;
    // Sliced: the start edge is on the right of the first line and the end edge on the left
    // of the last.
    assert_eq!(
        (
            lines[0].inline_boxes[0].border.left,
            lines[0].inline_boxes[0].border.right
        ),
        (0.0, 2.0)
    );
    assert_eq!(
        (
            lines[1].inline_boxes[0].border.left,
            lines[1].inline_boxes[0].border.right
        ),
        (2.0, 0.0)
    );
}

#[test]
fn inline_box_slice_does_not_reserve_the_end_edge() {
    // The same page as the clone test keeps "aa bb" on the first line when sliced.
    let (d, p, _) = span_in_p(60.0, wide_edges(10.0), "aa bb cc");
    let t = d.layout();
    assert_eq!(line_texts(get(&t, p)), ["aa bb", "cc"]);
    let lines = &get(&t, p).lines;
    assert_eq!(
        (
            lines[0].inline_boxes[0].border.left,
            lines[0].inline_boxes[0].border.right
        ),
        (2.0, 0.0)
    );
    assert_eq!(
        (
            lines[1].inline_boxes[0].border.left,
            lines[1].inline_boxes[0].border.right
        ),
        (0.0, 2.0)
    );
}

#[test]
fn inline_box_fragments_are_capped_and_text_still_lays_out() {
    // 100 nested boxed spans over many lines: lines x depth would be far above the cap.
    let mut d = Doc::new();
    let (_, body) = d.html_body();
    let p = para(&mut d, body, Some(40.0));
    let mut parent = p;
    for _ in 0..100 {
        parent = d.el(parent, "span", boxed_inline(1.0, 1.0));
    }
    d.text(parent, &"ab ".repeat(2500));
    let t = d.layout();
    let lines = &get(&t, p).lines;
    let boxes: usize = lines.iter().map(|l| l.inline_boxes.len()).sum();
    assert!(lines.len() > 1000, "{} lines", lines.len());
    assert!(boxes > 0 && boxes <= crate::inline::MAX_INLINE_BOX_FRAGMENTS);
    // Later lines lost their boxes but keep their text.
    let last = lines.last().unwrap();
    assert!(last.inline_boxes.is_empty());
    assert!(!last.fragments.is_empty());
    assert!(lines.iter().all(|l| !l.fragments.is_empty()));
}

#[test]
fn nested_inline_boxes_are_listed_outer_first() {
    let mut d = Doc::new();
    let (_, body) = d.html_body();
    let p = para(&mut d, body, None);
    let outer = d.el(p, "span", boxed_inline(3.0, 0.0));
    let inner = d.el(outer, "b", boxed_inline(5.0, 0.0));
    d.text(inner, "x");
    let t = d.layout();
    let line = &get(&t, p).lines[0];
    let nodes: Vec<NodeId> = line.inline_boxes.iter().map(|b| b.node).collect();
    assert_eq!(nodes, [outer, inner]);
    assert!(approx(
        line.inline_boxes[0].rect.width,
        3.0 + 5.0 + 8.0 + 5.0 + 3.0
    ));
    assert!(approx(line.inline_boxes[1].rect.x, 3.0));
    assert!(approx(line.inline_boxes[1].rect.width, 18.0));
    // Same font: the inner box is taller by its larger padding.
    assert!(approx(line.inline_boxes[1].rect.height, 16.0 + 10.0));
    assert!(approx(line.inline_boxes[0].rect.height, 16.0 + 6.0));
}

#[test]
fn inline_padding_affects_line_breaking() {
    // "aaaa bb" is 56 px: it fits in 56 px without padding.
    let build = |pad: f32| {
        let mut d = Doc::new();
        let (_, body) = d.html_body();
        let p = para(&mut d, body, Some(56.0));
        d.text(p, "aaaa ");
        let style = ComputedStyle {
            padding: Edges {
                top: LP::Px(0.0),
                right: LP::Px(pad),
                bottom: LP::Px(0.0),
                left: LP::Px(pad),
            },
            ..inline()
        };
        let s = d.el(p, "span", style);
        d.text(s, "bb");
        (d, p)
    };
    let (d, p) = build(0.0);
    assert_eq!(get(&d.layout(), p).lines.len(), 1);
    let (d, p) = build(4.0);
    let t = d.layout();
    assert_eq!(get(&t, p).lines.len(), 2, "padding pushes 'bb' to line 2");
    // The start edge goes with its text: "bb" starts after 4 px of padding on line 2.
    assert!(approx(get(&t, p).lines[1].fragments[0].origin.x, 4.0));
}

#[test]
fn inline_edges_stick_to_their_text() {
    // No break opportunity between "a" and the span's "b", whatever the margin.
    let mut d = Doc::new();
    let (_, body) = d.html_body();
    let p = para(&mut d, body, Some(20.0));
    d.text(p, "a");
    let style = ComputedStyle {
        margin: Edges {
            top: LPA::Px(0.0),
            right: LPA::Px(0.0),
            bottom: LPA::Px(0.0),
            left: LPA::Px(30.0),
        },
        ..inline()
    };
    let s = d.el(p, "span", style);
    d.text(s, "b");
    let t = d.layout();
    let b = get(&t, p);
    assert_eq!(b.lines.len(), 1);
    assert!(approx(b.lines[0].fragments[1].origin.x, 8.0 + 30.0));
}

#[test]
fn inline_edges_widen_inline_block_intrinsic_widths() {
    let mut d = Doc::new();
    let (_, body) = d.html_body();
    let p = para(&mut d, body, None);
    let b = d.el(p, "div", ib());
    let style = ComputedStyle {
        margin: Edges {
            top: LPA::Px(0.0),
            right: LPA::Px(2.0),
            bottom: LPA::Px(0.0),
            left: LPA::Px(2.0),
        },
        ..wide_edges(5.0)
    };
    let s = d.el(b, "span", style);
    d.text(s, "ab");
    let t = d.layout();
    // Max-content: 16 px of text + 2 * (5 padding + 2 border + 2 margin).
    assert!(approx(get_any(&t, b).dimensions.content.width, 34.0));

    // Min-content (the line is far too narrow): "ab" with the start edge, and "cd" with the end.
    let mut d = Doc::new();
    let (_, body) = d.html_body();
    let p = para(&mut d, body, Some(1.0));
    let b = d.el(p, "div", ib());
    let s = d.el(b, "span", boxed_inline(4.0, 0.0));
    d.text(s, "ab cd");
    let t = d.layout();
    assert!(approx(get_any(&t, b).dimensions.content.width, 4.0 + 16.0));
}

#[test]
fn empty_inline_element_with_padding_makes_a_fragment() {
    let mut d = Doc::new();
    let (_, body) = d.html_body();
    let p = para(&mut d, body, None);
    d.text(p, "a");
    let s = d.el(p, "span", boxed_inline(6.0, 0.0));
    d.text(p, "b");
    let t = d.layout();
    let line = &get(&t, p).lines[0];
    assert_eq!(line.inline_boxes.len(), 1);
    assert_eq!(line.inline_boxes[0].node, s);
    assert!(approx(line.inline_boxes[0].rect.x, 8.0));
    assert!(approx(line.inline_boxes[0].rect.width, 12.0));
    assert!(approx(line.fragments[1].origin.x, 8.0 + 12.0));

    // Alone in its paragraph it still makes a line.
    let mut d = Doc::new();
    let (_, body) = d.html_body();
    let p = para(&mut d, body, None);
    d.el(p, "span", boxed_inline(6.0, 0.0));
    let t = d.layout();
    let b = get(&t, p);
    assert_eq!(b.lines.len(), 1);
    assert_eq!(b.lines[0].inline_boxes.len(), 1);
    assert!(b.lines[0].fragments.is_empty());
}

#[test]
fn border_image_gives_inline_and_first_letter_boxes_a_fragment() {
    // A `border-image` alone (no border width, background, outline or padding) still needs a
    // fragment on an inline element, and one for `::first-letter`.
    let mut d = Document::new();
    let root = d.root();
    let html = d.create_element("html", vec![]);
    d.append_child(root, html).unwrap();
    let head = d.create_element("head", vec![]);
    d.append_child(html, head).unwrap();
    let style = d.create_element("style", vec![]);
    d.append_child(head, style).unwrap();
    let css = d.create_text(
        "html,body{margin:0}p,div{margin:0;width:200px;font-size:16px;line-height:16px}\
         span{border-image:linear-gradient(red,red) 0 fill / 4px}\
         p::first-letter{border-image:linear-gradient(red,red) 0 fill / 4px}\
         b{border-image:url(a.png)}",
    );
    d.append_child(style, css).unwrap();
    let body = d.create_element("body", vec![]);
    d.append_child(html, body).unwrap();
    let div = d.create_element("div", vec![]);
    d.append_child(body, div).unwrap();
    let span = d.create_element("span", vec![]);
    d.append_child(div, span).unwrap();
    let t = d.create_text("x");
    d.append_child(span, t).unwrap();
    let p = d.create_element("p", vec![]);
    d.append_child(body, p).unwrap();
    let t = d.create_text("Y");
    d.append_child(p, t).unwrap();
    let b = d.create_element("b", vec![]);
    d.append_child(p, b).unwrap();
    let t = d.create_text("z");
    d.append_child(b, t).unwrap();
    let author = lode_css::author_stylesheets(&d);
    let mut sheets: Vec<&lode_css::Stylesheet> = vec![lode_css::user_agent_stylesheet()];
    sheets.extend(author.iter());
    let styles = lode_css::compute_styles(&d, &sheets);
    let tree = layout_with(&d, &styles, &FakeText, VIEWPORT, None);
    let lb = get(&tree, div).lines[0]
        .inline_boxes
        .iter()
        .find(|b| b.node == span)
        .expect("fragment of the span");
    assert!(!lb.silent);
    let look = lb.look.as_ref().expect("look of the span");
    assert!(look.style.border_image.source.is_some());
    let lb = get(&tree, p).lines[0]
        .inline_boxes
        .iter()
        .find(|b| b.node == p)
        .expect("fragment of ::first-letter");
    assert!(!lb.silent);
    let look = lb.look.as_ref().expect("look of ::first-letter");
    assert!(look.style.border_image.source.is_some());
    // The URL source of an inline element's border image reaches the loader list.
    let urls = crate::background_urls(&tree, 16);
    assert!(urls.iter().any(|u| &**u == "a.png"), "{urls:?}");
}

#[test]
fn br_inside_an_inline_box_splits_its_fragments() {
    let mut d = Doc::new();
    let (_, body) = d.html_body();
    let p = para(&mut d, body, None);
    let s = d.el(p, "span", boxed_inline(3.0, 0.0));
    d.text(s, "aa");
    d.el(s, "br", inline());
    d.text(s, "bb");
    let t = d.layout();
    let lines = &get(&t, p).lines;
    assert_eq!(lines.len(), 2);
    let (a, b) = (&lines[0].inline_boxes[0], &lines[1].inline_boxes[0]);
    // Line 1 has the start edge (3 px padding), line 2 the end edge, after "bb".
    assert!(approx(a.rect.x, 0.0) && approx(a.rect.width, 3.0 + 16.0));
    assert!(approx(b.rect.x, 0.0) && approx(b.rect.width, 16.0 + 3.0));
    assert!(approx(lines[0].fragments[0].origin.x, 3.0));
    assert!(approx(lines[1].fragments[0].origin.x, 0.0));

    // A <br> right before the end of the element adds no line, and the end edge stays on line 1.
    let mut d = Doc::new();
    let (_, body) = d.html_body();
    let p = para(&mut d, body, None);
    let s = d.el(p, "span", boxed_inline(3.0, 0.0));
    d.text(s, "aa");
    d.el(s, "br", inline());
    let t = d.layout();
    let lines = &get(&t, p).lines;
    assert_eq!(lines.len(), 1);
    assert!(approx(
        lines[0].inline_boxes[0].rect.width,
        3.0 + 16.0 + 3.0
    ));
}

#[test]
fn inline_box_opacity_and_unpainted_elements() {
    let mut d = Doc::new();
    let (_, body) = d.html_body();
    let p = para(&mut d, body, None);
    let faded = ComputedStyle {
        opacity: 0.5,
        ..boxed_inline(1.0, 0.0)
    };
    let s = d.el(p, "span", faded);
    d.text(s, "x");
    // Unpainted padding needs a hit fragment, without changing text placement.
    let plain = ComputedStyle {
        padding: Edges {
            top: LP::Px(0.0),
            right: LP::Px(4.0),
            bottom: LP::Px(0.0),
            left: LP::Px(4.0),
        },
        ..inline()
    };
    let q = d.el(p, "span", plain);
    d.text(q, "y");
    let t = d.layout();
    let line = &get(&t, p).lines[0];
    assert_eq!(line.inline_boxes.len(), 2);
    let target = &line.inline_boxes[1];
    assert_eq!(target.node, q);
    assert!(target.hittable);
    assert!(target.background_color.is_transparent());
    assert!(approx(target.rect.width, 4.0 + 8.0 + 4.0));
    assert_eq!(line.inline_boxes[0].opacity, 0.5);
    assert_eq!(line.fragments[0].opacity, 0.5);
    assert!(approx(line.fragments[1].origin.x, 1.0 + 8.0 + 1.0 + 4.0));
}

#[test]
fn inline_box_moves_with_a_relatively_positioned_block() {
    let mut d = Doc::new();
    let (_, body) = d.html_body();
    let style = ComputedStyle {
        display: Display::Block,
        ..relative(LPA::Px(10.0), LPA::Auto, LPA::Auto, LPA::Px(7.0))
    };
    let p = d.el(body, "p", style);
    let s = d.el(p, "span", boxed_inline(0.0, 1.0));
    d.text(s, "x");
    let t = d.layout();
    let line = &get(&t, p).lines[0];
    let b = &line.inline_boxes[0];
    assert!(approx(b.rect.x, 7.0));
    assert!(approx(b.rect.y, line.baseline - 12.8 - 1.0));
    assert!(approx(line.fragments[0].origin.x, 8.0));
}

// ---------------------------------------------------------------- white-space values
//
// Fake metrics at 16px: 8px per character.

mod white_space_values {
    use super::*;

    fn ws_block(ws: WhiteSpace, width: f32, align: TextAlign) -> ComputedStyle {
        ComputedStyle {
            white_space_collapse: ws.collapse(),
            text_wrap_mode: if ws.wraps() {
                lode_css::TextWrapMode::Wrap
            } else {
                lode_css::TextWrapMode::Nowrap
            },
            width: LPA::Px(width),
            text_align: align,
            ..block()
        }
    }

    /// Lines of `text` in a block of `width` px with the given `white-space`.
    fn lines_of(ws: WhiteSpace, width: f32, text: &str) -> Vec<String> {
        let mut d = Doc::new();
        let (_, body) = d.html_body();
        let p = d.el(body, "p", ws_block(ws, width, TextAlign::Left));
        d.text(p, text);
        let t = d.layout();
        line_texts(get(&t, p))
    }

    #[test]
    fn pre_wrap_preserves_spaces_and_wraps() {
        assert_eq!(
            lines_of(WhiteSpace::PreWrap, 80.0, "aa  bb cc dd ee"),
            ["aa  bb cc ", "dd ee"]
        );
        // A word longer than the line overflows alone.
        assert_eq!(
            lines_of(WhiteSpace::PreWrap, 16.0, "abcdef gh"),
            ["abcdef ", "gh"]
        );
        // Leading spaces are kept.
        assert_eq!(lines_of(WhiteSpace::PreWrap, 800.0, "   a"), ["   a"]);
    }

    #[test]
    fn pre_wrap_newlines_force_breaks() {
        assert_eq!(
            lines_of(WhiteSpace::PreWrap, 800.0, "a\nb  c\n\nd\r\ne"),
            ["a", "b  c", "", "d", "e"]
        );
        assert_eq!(
            lines_of(WhiteSpace::PreWrap, 24.0, "aa bb\ncc dd"),
            ["aa ", "bb", "cc ", "dd"]
        );
    }

    #[test]
    fn pre_wrap_trailing_spaces_hang_without_wrapping() {
        // "ab" fits in 3 characters; its 5 trailing spaces hang instead of wrapping.
        assert_eq!(
            lines_of(WhiteSpace::PreWrap, 24.0, "ab     cd"),
            ["ab     ", "cd"]
        );
        // Also before a forced break.
        assert_eq!(
            lines_of(WhiteSpace::PreWrap, 24.0, "ab     \ncd"),
            ["ab     ", "cd"]
        );
    }

    #[test]
    fn pre_wrap_hanging_spaces_do_not_affect_alignment() {
        for (align, x) in [(TextAlign::Center, 32.0), (TextAlign::Right, 64.0)] {
            let mut d = Doc::new();
            let (_, body) = d.html_body();
            let p = d.el(body, "p", ws_block(WhiteSpace::PreWrap, 80.0, align));
            d.text(p, "ab    ");
            let t = d.layout();
            let l = &get(&t, p).lines[0];
            assert_eq!(&*l.fragments[0].text, "ab    ");
            assert!(approx(l.fragments[0].origin.x, x), "{align:?}");
        }
        // Spaces inside the line still count.
        let mut d = Doc::new();
        let (_, body) = d.html_body();
        let p = d.el(
            body,
            "p",
            ws_block(WhiteSpace::PreWrap, 80.0, TextAlign::Center),
        );
        d.text(p, "a  b");
        let t = d.layout();
        assert!(approx(get(&t, p).lines[0].fragments[0].origin.x, 24.0));
    }

    #[test]
    fn pre_wrap_tabs_use_tab_stops() {
        // The text keeps its tab characters; the width is up to the next stop (8 spaces = 64 px).
        assert_eq!(
            lines_of(WhiteSpace::PreWrap, 800.0, "a\tb\n1234567\tc"),
            ["a\tb", "1234567\tc"]
        );
        assert_eq!(
            tab_line_widths(WhiteSpace::PreWrap, 800.0, "a\tb\n1234567\tc", |_| {}),
            [72.0, 72.0]
        );
        assert_eq!(
            tab_line_widths(WhiteSpace::BreakSpaces, 800.0, "a\tb", |_| {}),
            [72.0]
        );
    }

    /// The width of the first fragment of each line, in a `<p>` of `width` px whose style is
    /// adjusted by `f`. Fake metrics: every character is 8 px wide at 16px, a tab included.
    fn tab_line_widths(
        ws: WhiteSpace,
        width: f32,
        text: &str,
        f: impl FnOnce(&mut ComputedStyle),
    ) -> Vec<f32> {
        let mut d = Doc::new();
        let (_, body) = d.html_body();
        let mut style = ws_block(ws, width, TextAlign::Left);
        f(&mut style);
        let p = d.el(body, "p", style);
        d.text(p, text);
        let t = d.layout();
        get(&t, p)
            .lines
            .iter()
            .map(|l| l.fragments.iter().map(|f| f.width).sum())
            .collect()
    }

    #[test]
    fn tab_size_integer_counts_space_advances() {
        for ws in [
            WhiteSpace::Pre,
            WhiteSpace::PreWrap,
            WhiteSpace::BreakSpaces,
        ] {
            let w = |n: f32, text: &str| {
                tab_line_widths(ws, 800.0, text, |s| s.tab_size = TabSize::Count(n))
            };
            // 4 spaces = 32 px per stop: "a" (8) + tab to 32 + "b" (8).
            assert_eq!(w(4.0, "a\tb"), [40.0], "{ws:?}");
            // On a stop the tab is a whole stop wide.
            assert_eq!(w(4.0, "abcd\tx"), [32.0 + 32.0 + 8.0], "{ws:?}");
            assert_eq!(w(1.0, "ab\tc"), [16.0 + 8.0 + 8.0], "{ws:?}");
            // Several tabs.
            assert_eq!(w(2.0, "\t\tx"), [16.0 + 16.0 + 8.0], "{ws:?}");
            // Fractional counts are allowed (CSS Text 3 takes a number).
            assert_eq!(w(2.5, "a\tb"), [20.0 + 8.0], "{ws:?}");
        }
    }

    #[test]
    fn tab_size_zero_has_no_width() {
        for s in [TabSize::Count(0.0), TabSize::Length(0.0)] {
            assert_eq!(
                tab_line_widths(WhiteSpace::Pre, 800.0, "a\tb", |st| st.tab_size = s),
                [16.0],
                "{s:?}"
            );
        }
    }

    #[test]
    fn tab_size_length_is_used_directly() {
        let w = |l: f32, text: &str| {
            tab_line_widths(WhiteSpace::Pre, 800.0, text, |s| {
                s.tab_size = TabSize::Length(l);
            })
        };
        // Stops every 20 px: "a" is 8 px, the tab runs to 20.
        assert_eq!(w(20.0, "a\tb"), [28.0]);
        // "1234567" is 56 px; the next stop is 60.
        assert_eq!(w(20.0, "1234567\tc"), [68.0]);
        // Independent of the font size.
        let big = tab_line_widths(WhiteSpace::Pre, 800.0, "a\tb", |s| {
            s.tab_size = TabSize::Length(20.0);
            s.font_size = 32.0;
        });
        assert_eq!(big, [16.0 + 4.0 + 16.0]);
    }

    #[test]
    fn tab_size_count_scales_with_font_size_and_letter_spacing() {
        // 32px font: a space is 16 px, so 2 spaces = 32 px per stop; "a" is 16 px.
        let big = tab_line_widths(WhiteSpace::Pre, 800.0, "a\tb", |s| {
            s.tab_size = TabSize::Count(2.0);
            s.font_size = 32.0;
        });
        assert_eq!(big, [32.0 + 16.0]);
        // Letter spacing 2 px: a space is 10 px, so 2 spaces = 20 px per stop; "a" is 10 px.
        let spaced = tab_line_widths(WhiteSpace::Pre, 800.0, "a\tb", |s| {
            s.tab_size = TabSize::Count(2.0);
            s.letter_spacing = 2.0;
        });
        assert_eq!(spaced, [20.0 + 10.0]);
    }

    #[test]
    fn tab_size_count_includes_word_spacing() {
        // Word spacing 4 px: a space is 12 px, so 2 spaces = 24 px per stop; "a" (8 px, not a
        // word separator) ends at 8, the tab runs to 24 and "b" adds 8.
        let spaced = tab_line_widths(WhiteSpace::Pre, 800.0, "a\tb", |s| {
            s.tab_size = TabSize::Count(2.0);
            s.word_spacing = 4.0;
        });
        assert_eq!(spaced, [24.0 + 8.0]);
    }

    #[test]
    fn tab_size_follows_the_element_holding_the_tab() {
        let mut d = Doc::new();
        let (_, body) = d.html_body();
        let p = d.el(body, "p", ws_block(WhiteSpace::Pre, 800.0, TextAlign::Left));
        d.text(p, "a\tb ");
        let span = d.el(
            p,
            "span",
            ComputedStyle {
                white_space_collapse: WhiteSpace::Pre.collapse(),
                text_wrap_mode: lode_css::TextWrapMode::Nowrap,
                tab_size: TabSize::Count(2.0),
                ..ComputedStyle::default()
            },
        );
        d.text(span, "c\td");
        let t = d.layout();
        let total: f32 = get(&t, p).lines[0].fragments.iter().map(|f| f.width).sum();
        // "a" + tab to 64 + "b " (16) = 80; "c" (8) at 80 + tab to the next multiple of 16
        // (96) + "d" (8) = 24 more.
        assert_eq!(total, 80.0 + 24.0);
    }

    #[test]
    fn tab_text_indent_counts_towards_tab_stops() {
        let w = tab_line_widths(WhiteSpace::Pre, 800.0, "a\tb", |s| {
            s.tab_size = TabSize::Count(4.0);
            s.text_indent = LP::Px(8.0);
        });
        // Starts 8 px in: "a" ends at 16, the tab runs to 32, "b" 8.
        assert_eq!(w, [(32.0 - 8.0) + 8.0]);
    }

    #[test]
    fn tab_that_wraps_is_measured_from_the_new_line() {
        // "aaa " fits, then "\tb" does not fit after it (at 32 px the tab would be 32 px wide)
        // and moves to the next line, where the tab is a whole 64 px stop.
        let w = tab_line_widths(WhiteSpace::PreWrap, 60.0, "aaa \tb", |_| {});
        assert_eq!(w, [32.0, 72.0]);
    }

    #[test]
    fn trailing_tab_hangs_in_pre_wrap() {
        let mut d = Doc::new();
        let (_, body) = d.html_body();
        let p = d.el(
            body,
            "p",
            ws_block(WhiteSpace::PreWrap, 40.0, TextAlign::Right),
        );
        d.text(p, "ab\t");
        let t = d.layout();
        let l = &get(&t, p).lines[0];
        // "ab" is 16 px; the hanging tab takes no part in alignment: right-aligned at 40 - 16.
        assert_eq!(&*l.fragments[0].text, "ab\t");
        assert!(approx(l.fragments[0].origin.x, 24.0));
    }

    #[test]
    fn huge_tab_size_stays_finite() {
        for s in [
            TabSize::Length(1e30),
            TabSize::Length(f32::MAX),
            TabSize::Length(f32::INFINITY),
            TabSize::Count(1e30),
            TabSize::Count(f32::NAN),
        ] {
            let w = tab_line_widths(WhiteSpace::Pre, 800.0, "a\tb\tc", |st| st.tab_size = s);
            assert!(w[0].is_finite() && w[0] <= 2.1e7, "{s:?}: {w:?}");
        }
        // A 1e7 stop: "a" then the tab to 1e7, "b" then the tab to 2e7, "c".
        let w = tab_line_widths(WhiteSpace::Pre, 800.0, "a\tb\tc", |st| {
            st.tab_size = TabSize::Length(1e7);
        });
        assert!(approx(w[0] / 1e7, 2.0), "{w:?}");
        // Many tabs cost one division each.
        let many = "\t".repeat(50_000);
        let w = tab_line_widths(WhiteSpace::Pre, 800.0, &many, |st| {
            st.tab_size = TabSize::Length(3.0);
        });
        assert!(approx(w[0], 150_000.0), "{w:?}");
    }

    #[test]
    fn tab_widens_inline_block_max_content() {
        let mut d = Doc::new();
        let (_, body) = d.html_body();
        let p = para(&mut d, body, None);
        let b = d.el(
            p,
            "span",
            ComputedStyle {
                white_space_collapse: WhiteSpace::Pre.collapse(),
                text_wrap_mode: lode_css::TextWrapMode::Nowrap,
                tab_size: TabSize::Length(30.0),
                ..ib()
            },
        );
        d.text(b, "a\tb");
        let t = d.layout();
        // "a" 8 + tab to 30 + "b" 8.
        assert_eq!(get_any(&t, b).dimensions.content.width, 38.0);
    }

    #[test]
    fn pre_line_collapses_spaces_and_keeps_newlines() {
        assert_eq!(
            lines_of(WhiteSpace::PreLine, 800.0, "  a   b  \n   c \t \n\n d  "),
            ["a b", "c", "", "d"]
        );
        // Wraps like normal text.
        assert_eq!(
            lines_of(WhiteSpace::PreLine, 24.0, "aa bb\ncc dd"),
            ["aa", "bb", "cc", "dd"]
        );
    }

    #[test]
    fn pre_line_removes_spaces_around_newlines_across_items() {
        let mut d = Doc::new();
        let (_, body) = d.html_body();
        let p = d.el(
            body,
            "p",
            ws_block(WhiteSpace::PreLine, 800.0, TextAlign::Left),
        );
        d.text(p, "ab ");
        let span = d.el(
            p,
            "span",
            ComputedStyle {
                white_space_collapse: WhiteSpace::PreLine.collapse(),
                padding: Edges {
                    left: LP::Px(4.0),
                    right: LP::Px(4.0),
                    ..Edges::all(LP::Px(0.0))
                },
                ..inline()
            },
        );
        d.text(span, "cd ");
        d.text(p, "\n ef");
        let t = d.layout();
        let pb = get(&t, p);
        assert_eq!(line_texts(pb), ["ab cd", "ef"]);
        let f = &pb.lines[0].fragments;
        // "ab " (24) then the start edge (4) then "cd".
        assert!(approx(f[1].origin.x, 28.0), "{:?}", f[1].origin);
    }

    #[test]
    fn break_spaces_wraps_inside_a_space_run() {
        assert_eq!(
            lines_of(WhiteSpace::BreakSpaces, 32.0, "ab        cd"),
            ["ab  ", "    ", "  cd"]
        );
        // pre-wrap hangs the same spaces instead.
        assert_eq!(
            lines_of(WhiteSpace::PreWrap, 32.0, "ab        cd"),
            ["ab        ", "cd"]
        );
        // A space that does not fit moves to the next line.
        assert_eq!(
            lines_of(WhiteSpace::BreakSpaces, 24.0, "ab  cd"),
            ["ab ", " cd"]
        );
    }

    #[test]
    fn break_spaces_trailing_spaces_take_space_in_alignment() {
        let mut d = Doc::new();
        let (_, body) = d.html_body();
        let p = d.el(
            body,
            "p",
            ws_block(WhiteSpace::BreakSpaces, 80.0, TextAlign::Right),
        );
        d.text(p, "ab  ");
        let t = d.layout();
        assert!(approx(get(&t, p).lines[0].fragments[0].origin.x, 48.0));
    }

    /// Lines of `text` with the `white-space-collapse` and `text-wrap-mode` longhands set directly.
    fn lines_cw(
        collapse: lode_css::WhiteSpaceCollapse,
        mode: lode_css::TextWrapMode,
        width: f32,
        text: &str,
    ) -> Vec<String> {
        let mut d = Doc::new();
        let (_, body) = d.html_body();
        let p = d.el(
            body,
            "p",
            ComputedStyle {
                white_space_collapse: collapse,
                text_wrap_mode: mode,
                width: LPA::Px(width),
                ..block()
            },
        );
        d.text(p, text);
        let t = d.layout();
        line_texts(get(&t, p))
    }

    #[test]
    fn each_white_space_collapse_keyword_treats_spaces_tabs_and_newlines_its_way() {
        use lode_css::TextWrapMode::{Nowrap, Wrap};
        use lode_css::WhiteSpaceCollapse::*;
        let text = "  a  b\t\tc \n d";
        // collapse: everything is one space, leading and trailing ones removed.
        assert_eq!(lines_cw(Collapse, Wrap, 800.0, text), ["a b c d"]);
        // preserve: spaces and tabs stay, the newline breaks the line.
        assert_eq!(
            lines_cw(Preserve, Wrap, 800.0, text),
            ["  a  b\t\tc ", " d"]
        );
        // preserve-breaks: spaces and tabs collapse, the newline breaks the line.
        assert_eq!(lines_cw(PreserveBreaks, Wrap, 800.0, text), ["a b c", "d"]);
        // preserve-spaces: spaces and tabs stay, the newline is a (preserved) space.
        assert_eq!(
            lines_cw(PreserveSpaces, Wrap, 800.0, text),
            ["  a  b\t\tc   d"]
        );
        // break-spaces: as preserve for the content.
        assert_eq!(
            lines_cw(BreakSpaces, Wrap, 800.0, text),
            ["  a  b\t\tc ", " d"]
        );
        // The wrap mode is independent: nowrap never wraps, wrap does.
        assert_eq!(
            lines_cw(PreserveSpaces, Nowrap, 8.0, "aa bb\ncc"),
            ["aa bb cc"]
        );
        assert_eq!(
            lines_cw(PreserveSpaces, Wrap, 24.0, "aa bb\ncc"),
            ["aa ", "bb ", "cc"]
        );
        assert_eq!(
            lines_cw(PreserveBreaks, Nowrap, 8.0, "a b\nc"),
            ["a b", "c"]
        );
        assert_eq!(
            lines_cw(Preserve, Wrap, 24.0, "aa bb\ncc"),
            ["aa ", "bb", "cc"]
        );
        // A carriage return is dropped under preserve-spaces too.
        assert_eq!(lines_cw(PreserveSpaces, Wrap, 800.0, "a\r\nb"), ["a b"]);
    }

    #[test]
    fn nowrap_and_pre_are_unchanged() {
        assert_eq!(lines_of(WhiteSpace::Pre, 8.0, "a  b\nc"), ["a  b", "c"]);
        assert_eq!(lines_of(WhiteSpace::Nowrap, 8.0, " a \n b "), ["a b"]);
    }

    #[test]
    fn wrap_values_allow_wraps_around_inline_blocks() {
        for ws in [
            WhiteSpace::PreWrap,
            WhiteSpace::PreLine,
            WhiteSpace::BreakSpaces,
        ] {
            let mut d = Doc::new();
            let (_, body) = d.html_body();
            let p = d.el(body, "p", ws_block(ws, 60.0, TextAlign::Left));
            d.text(p, "aaaa");
            let b = d.el(p, "span", ib());
            d.text(b, "bbbb");
            let t = d.layout();
            assert_eq!(get(&t, p).lines.len(), 2, "{ws:?}");
            assert!(find_any(get(&t, p), b).is_some());
        }
    }

    #[test]
    fn text_transform_and_letter_spacing_apply() {
        let mut d = Doc::new();
        let (_, body) = d.html_body();
        let p = d.el(
            body,
            "p",
            ComputedStyle {
                text_transform: TextTransform::Uppercase,
                ..ws_block(WhiteSpace::PreLine, 800.0, TextAlign::Left)
            },
        );
        d.text(p, "ab \n cd");
        let t = d.layout();
        assert_eq!(line_texts(get(&t, p)), ["AB", "CD"]);
        let mut d = Doc::new();
        let (_, body) = d.html_body();
        let p = d.el(
            body,
            "p",
            ComputedStyle {
                letter_spacing: 2.0,
                ..ws_block(WhiteSpace::PreWrap, 800.0, TextAlign::Left)
            },
        );
        d.text(p, "a  b");
        let t = d.layout();
        let w = get(&t, p).lines[0].fragments[0].width;
        assert!(approx(w, 4.0 * 10.0), "{w}");
    }

    /// Content width of an inline-block holding `text` in a paragraph of `avail` px.
    fn ib_width(ws: WhiteSpace, avail: f32, text: &str) -> f32 {
        let mut d = Doc::new();
        let (_, body) = d.html_body();
        let p = para(&mut d, body, Some(avail));
        let b = d.el(
            p,
            "span",
            ib_with(|s| {
                s.white_space_collapse = ws.collapse();
                s.text_wrap_mode = if ws.wraps() {
                    lode_css::TextWrapMode::Wrap
                } else {
                    lode_css::TextWrapMode::Nowrap
                };
            }),
        );
        d.text(b, text);
        let t = d.layout();
        get_any(&t, b).dimensions.content.width
    }

    #[test]
    fn intrinsic_sizes_pre_wrap() {
        let text = "aaaa  bb\ncc dd   \nz";
        // Max-content: the widest line, hanging spaces excluded ("aaaa  bb" = 8 chars).
        assert_eq!(ib_width(WhiteSpace::PreWrap, 800.0, text), 64.0);
        // Min-content: the widest word; the spaces after it hang.
        assert_eq!(ib_width(WhiteSpace::PreWrap, 10.0, text), 32.0);
    }

    #[test]
    fn intrinsic_sizes_break_spaces() {
        let text = "aaaa  bb\ncc dd   \nz";
        // Trailing spaces count: "cc dd   " = 8 chars, "aaaa  bb" = 8.
        assert_eq!(ib_width(WhiteSpace::BreakSpaces, 800.0, text), 64.0);
        // Min-content: "aaaa " (the space after a word goes with it).
        assert_eq!(ib_width(WhiteSpace::BreakSpaces, 10.0, text), 40.0);
        assert_eq!(ib_width(WhiteSpace::BreakSpaces, 800.0, "ab   "), 40.0);
        assert_eq!(ib_width(WhiteSpace::PreWrap, 800.0, "ab   "), 16.0);
    }

    #[test]
    fn intrinsic_sizes_pre_line() {
        let text = "aaaa  bb  \n  cc   dd   ";
        // Collapsed: "aaaa bb" = 7 chars and "cc dd" = 5.
        assert_eq!(ib_width(WhiteSpace::PreLine, 800.0, text), 56.0);
        assert_eq!(ib_width(WhiteSpace::PreLine, 10.0, text), 32.0);
        // Normal text ignores the newline.
        assert_eq!(ib_width(WhiteSpace::Normal, 800.0, "a\nb"), 24.0);
        assert_eq!(ib_width(WhiteSpace::PreLine, 800.0, "a\nb"), 8.0);
    }
}

// ---------------------------------------------------------------- soft hyphens
//
// Fake metrics at 16px: 8px per character; the fake font has a glyph for U+2010.

mod soft_hyphens {
    use super::*;
    use lode_css::Hyphens;

    fn lines(h: Hyphens, ws: WhiteSpace, w: f32, text: &str) -> Vec<String> {
        let mut d = Doc::new();
        let (_, body) = d.html_body();
        let p = d.el(
            body,
            "p",
            ComputedStyle {
                hyphens: h,
                white_space_collapse: ws.collapse(),
                text_wrap_mode: if ws.wraps() {
                    lode_css::TextWrapMode::Wrap
                } else {
                    lode_css::TextWrapMode::Nowrap
                },
                width: LPA::Px(w),
                ..block()
            },
        );
        d.text(p, text);
        let t = d.layout();
        line_texts(get(&t, p))
    }

    fn manual(w: f32, text: &str) -> Vec<String> {
        lines(Hyphens::Manual, WhiteSpace::Normal, w, text)
    }

    #[test]
    fn breaks_at_a_soft_hyphen_and_shows_the_hyphen() {
        assert_eq!(
            manual(56.0, "extra\u{AD}ordinary"),
            ["extra\u{2010}", "ordinary"]
        );
        assert_eq!(
            manual(40.0, "ab\u{AD}cdef\u{AD}gh"),
            ["ab\u{2010}", "cdef\u{2010}", "gh"]
        );
    }

    #[test]
    fn the_hyphen_counts_towards_the_line_width() {
        // "ab cd-" is exactly 48 wide; "ef" does not follow.
        assert_eq!(manual(48.0, "ab cd\u{AD}ef"), ["ab cd\u{2010}", "ef"]);
        // Only 46 wide: "cd" and its hyphen do not fit after "ab ", so the break moves before
        // "cd", and then "cdef" fits whole without a hyphen.
        assert_eq!(manual(46.0, "ab cd\u{AD}ef"), ["ab", "cdef"]);
    }

    #[test]
    fn an_unbroken_soft_hyphen_is_invisible_and_zero_width() {
        assert_eq!(manual(800.0, "a\u{AD}b"), ["ab"]);
        let mut d = Doc::new();
        let (_, body) = d.html_body();
        let p = para(&mut d, body, Some(800.0));
        let b = d.el(p, "span", ib_with(|_| {}));
        d.text(b, "a\u{AD}b\u{AD}");
        let t = d.layout();
        assert_eq!(get_any(&t, b).dimensions.content.width, 16.0);
    }

    #[test]
    fn none_never_breaks_and_stays_invisible() {
        assert_eq!(
            lines(
                Hyphens::None,
                WhiteSpace::Normal,
                56.0,
                "extra\u{AD}ordinary"
            ),
            ["extraordinary"]
        );
        assert_eq!(
            lines(Hyphens::None, WhiteSpace::Normal, 56.0, "ab\u{AD} cd"),
            ["ab cd"]
        );
    }

    #[test]
    fn pre_and_nowrap_do_not_break_at_soft_hyphens() {
        for ws in [WhiteSpace::Pre, WhiteSpace::Nowrap] {
            assert_eq!(
                lines(Hyphens::Manual, ws, 40.0, "extra\u{AD}ordinary"),
                ["extraordinary"],
                "{ws:?}"
            );
        }
        // `pre-wrap` wraps, so it does.
        assert_eq!(
            lines(
                Hyphens::Manual,
                WhiteSpace::PreWrap,
                56.0,
                "extra\u{AD}ordinary"
            ),
            ["extra\u{2010}", "ordinary"]
        );
    }

    #[test]
    fn soft_hyphens_next_to_spaces_or_edges_are_not_break_points() {
        assert_eq!(manual(8.0, "\u{AD}ab"), ["ab"]);
        assert_eq!(manual(8.0, "ab\u{AD}"), ["ab"]);
        assert_eq!(manual(8.0, "ab\u{AD} cd"), ["ab", "cd"]);
    }

    fn ib_min(h: Hyphens, text: &str) -> f32 {
        let mut d = Doc::new();
        let (_, body) = d.html_body();
        // Available 4px: shrink-to-fit gives the min-content width.
        let p = para(&mut d, body, Some(4.0));
        let b = d.el(p, "span", ib_with(|s| s.hyphens = h));
        d.text(b, text);
        let t = d.layout();
        get_any(&t, b).dimensions.content.width
    }

    #[test]
    fn min_content_splits_at_soft_hyphens_under_manual_only() {
        // "extraor-" is 64 wide, "dinary" 48.
        assert_eq!(ib_min(Hyphens::Manual, "extraor\u{AD}dinary"), 64.0);
        assert_eq!(ib_min(Hyphens::None, "extraor\u{AD}dinary"), 104.0);
    }

    #[test]
    fn max_content_ignores_soft_hyphens() {
        let mut d = Doc::new();
        let (_, body) = d.html_body();
        let p = para(&mut d, body, Some(800.0));
        let b = d.el(p, "span", ib_with(|_| {}));
        d.text(b, "extraor\u{AD}dinary");
        let t = d.layout();
        assert_eq!(get_any(&t, b).dimensions.content.width, 104.0);
    }
}

// ---------------------------------------------------------------- overflow-wrap / word-break
//
// Fake metrics at 16px: 8px per character (also for ideographs).

mod word_breaking {
    use super::*;
    use lode_css::{OverflowWrap, WordBreak};

    fn style(wb: WordBreak, ow: OverflowWrap, ws: WhiteSpace, width: f32) -> ComputedStyle {
        ComputedStyle {
            word_break: wb,
            overflow_wrap: ow,
            white_space_collapse: ws.collapse(),
            text_wrap_mode: if ws.wraps() {
                lode_css::TextWrapMode::Wrap
            } else {
                lode_css::TextWrapMode::Nowrap
            },
            width: LPA::Px(width),
            ..block()
        }
    }

    fn lines_with(
        wb: WordBreak,
        ow: OverflowWrap,
        ws: WhiteSpace,
        w: f32,
        text: &str,
    ) -> Vec<String> {
        let mut d = Doc::new();
        let (_, body) = d.html_body();
        let p = d.el(body, "p", style(wb, ow, ws, w));
        d.text(p, text);
        let t = d.layout();
        line_texts(get(&t, p))
    }

    fn ow_lines(ow: OverflowWrap, w: f32, text: &str) -> Vec<String> {
        lines_with(WordBreak::Normal, ow, WhiteSpace::Normal, w, text)
    }

    fn wb_lines(wb: WordBreak, w: f32, text: &str) -> Vec<String> {
        lines_with(wb, OverflowWrap::Normal, WhiteSpace::Normal, w, text)
    }

    #[test]
    fn normal_overflows_and_break_word_breaks() {
        assert_eq!(
            ow_lines(OverflowWrap::Normal, 40.0, "abcdefghijkl mn"),
            ["abcdefghijkl", "mn"]
        );
        for ow in [OverflowWrap::BreakWord, OverflowWrap::Anywhere] {
            assert_eq!(
                ow_lines(ow, 40.0, "abcdefghijkl mn"),
                ["abcde", "fghij", "kl mn"]
            );
        }
    }

    #[test]
    fn a_word_that_fits_a_line_is_moved_not_broken() {
        for ow in [OverflowWrap::BreakWord, OverflowWrap::Anywhere] {
            assert_eq!(ow_lines(ow, 48.0, "ab cdefgh"), ["ab", "cdefgh"]);
            // Too long for a line of its own: it moves to a fresh line first, then breaks.
            assert_eq!(ow_lines(ow, 40.0, "ab cdefghi"), ["ab", "cdefg", "hi"]);
        }
    }

    #[test]
    fn break_word_as_a_word_break_value_acts_as_anywhere() {
        assert_eq!(
            wb_lines(WordBreak::BreakWord, 40.0, "abcdefghijkl mn"),
            ["abcde", "fghij", "kl mn"]
        );
    }

    #[test]
    fn trailing_spaces_and_exact_fit() {
        assert_eq!(
            ow_lines(OverflowWrap::Anywhere, 40.0, "abcde fghij"),
            ["abcde", "fghij"]
        );
        // A hanging space after the broken word does not count.
        assert_eq!(
            ow_lines(OverflowWrap::BreakWord, 40.0, "abcdefghij  k"),
            ["abcde", "fghij", "k"]
        );
    }

    #[test]
    fn break_all_breaks_between_letters() {
        assert_eq!(
            wb_lines(WordBreak::BreakAll, 40.0, "abcdefgh ij"),
            ["abcde", "fgh i", "j"]
        );
        assert_eq!(
            wb_lines(WordBreak::BreakAll, 40.0, "ab 12345678"),
            ["ab 12", "34567", "8"]
        );
        // Without the keyword words move to the next line instead.
        assert_eq!(
            wb_lines(WordBreak::Normal, 40.0, "ab 12345678"),
            ["ab", "12345678"]
        );
    }

    #[test]
    fn break_all_respects_no_break_classes() {
        // No break before closing punctuation (UAX #14 class CL), as for ideographs.
        let lines = wb_lines(WordBreak::BreakAll, 24.0, "abc)def");
        assert!(!lines.iter().any(|l| l.starts_with(')')), "{lines:?}");
        assert_eq!(lines.concat(), "abc)def");
    }

    #[test]
    fn keep_all_stops_breaks_between_ideographs() {
        let text = "一二三四五六七八九十";
        assert_eq!(
            wb_lines(WordBreak::Normal, 40.0, text),
            ["一二三四五", "六七八九十"]
        );
        assert_eq!(wb_lines(WordBreak::KeepAll, 40.0, text), [text]);
        // Spaces still break.
        assert_eq!(
            wb_lines(WordBreak::KeepAll, 48.0, "一二三 四五六七八"),
            ["一二三", "四五六七八"]
        );
        // An overflowing keep-all word can still be broken by overflow-wrap.
        assert_eq!(
            lines_with(
                WordBreak::KeepAll,
                OverflowWrap::Anywhere,
                WhiteSpace::Normal,
                40.0,
                text
            ),
            ["一二三四五", "六七八九十"]
        );
    }

    #[test]
    fn no_wrapping_when_white_space_forbids_it() {
        for ws in [WhiteSpace::Nowrap, WhiteSpace::Pre] {
            for (wb, ow) in [
                (WordBreak::BreakAll, OverflowWrap::Normal),
                (WordBreak::Normal, OverflowWrap::BreakWord),
                (WordBreak::Normal, OverflowWrap::Anywhere),
                (WordBreak::BreakWord, OverflowWrap::Normal),
            ] {
                assert_eq!(
                    lines_with(wb, ow, ws, 40.0, "abcdefghijkl mn"),
                    ["abcdefghijkl mn"],
                    "{ws:?} {wb:?} {ow:?}"
                );
            }
        }
        // pre-wrap does wrap.
        assert_eq!(
            lines_with(
                WordBreak::Normal,
                OverflowWrap::BreakWord,
                WhiteSpace::PreWrap,
                40.0,
                "abcdefgh"
            ),
            ["abcde", "fgh"]
        );
    }

    #[test]
    fn breaks_across_inline_items_and_with_letter_spacing() {
        let mut d = Doc::new();
        let (_, body) = d.html_body();
        let s = style(
            WordBreak::Normal,
            OverflowWrap::BreakWord,
            WhiteSpace::Normal,
            40.0,
        );
        let p = d.el(body, "p", s.clone());
        d.text(p, "abcd");
        let span = d.el(
            p,
            "span",
            ComputedStyle {
                display: Display::Inline,
                ..s
            },
        );
        d.text(span, "efghijkl");
        let t = d.layout();
        assert_eq!(line_texts(get(&t, p)), ["abcde", "fghij", "kl"]);

        let mut d = Doc::new();
        let (_, body) = d.html_body();
        let p = d.el(
            body,
            "p",
            ComputedStyle {
                letter_spacing: 2.0,
                ..style(
                    WordBreak::Normal,
                    OverflowWrap::Anywhere,
                    WhiteSpace::Normal,
                    40.0,
                )
            },
        );
        d.text(p, "abcdefgh");
        let t = d.layout();
        // 10px per letter: four per line.
        assert_eq!(line_texts(get(&t, p)), ["abcd", "efgh"]);
    }

    #[test]
    fn inline_box_edges_stay_attached_when_a_word_is_broken() {
        let mut d = Doc::new();
        let (_, body) = d.html_body();
        let s = style(
            WordBreak::Normal,
            OverflowWrap::BreakWord,
            WhiteSpace::Normal,
            40.0,
        );
        let p = d.el(body, "p", s.clone());
        d.text(p, "ab");
        let span = d.el(
            p,
            "span",
            ComputedStyle {
                display: Display::Inline,
                padding: Edges {
                    left: LP::Px(4.0),
                    right: LP::Px(4.0),
                    ..Edges::all(LP::Px(0.0))
                },
                background_color: Color::rgb(200, 0, 0),
                ..s
            },
        );
        d.text(span, "cdefghijkl");
        d.text(p, "mn");
        let t = d.layout();
        let b = get(&t, p);
        assert_eq!(line_texts(b).concat(), "abcdefghijklmn");
        assert!(b.lines.len() >= 3, "{:?}", line_texts(b));
        assert!(b.lines.iter().all(|l| !l.fragments.is_empty()));
        // The background box exists on every line the span covers.
        assert!(b.lines[0].inline_boxes.len() == 1 && b.lines[1].inline_boxes.len() == 1);
    }

    #[test]
    fn a_very_long_word_is_broken_in_linear_work() {
        let word = "a".repeat(20_000);
        let lines = ow_lines(OverflowWrap::Anywhere, 40.0, &word);
        assert_eq!(lines.len(), 4_000);
        assert!(lines.iter().all(|l| l.len() == 5));
    }

    #[test]
    fn a_zero_width_container_puts_one_cluster_per_line() {
        assert_eq!(
            ow_lines(OverflowWrap::Anywhere, 0.0, "abc"),
            ["a", "b", "c"]
        );
    }

    // ---- intrinsic sizes

    /// (content width, line count) of an inline-block holding `text` in a paragraph of `avail`.
    fn ib_content(ow: OverflowWrap, wb: WordBreak, avail: f32, text: &str) -> (f32, usize) {
        let mut d = Doc::new();
        let (_, body) = d.html_body();
        let p = para(&mut d, body, Some(avail));
        let b = d.el(
            p,
            "span",
            ib_with(|s| {
                s.overflow_wrap = ow;
                s.word_break = wb;
            }),
        );
        d.text(b, text);
        let t = d.layout();
        let bx = get_any(&t, b);
        (bx.dimensions.content.width, bx.lines.len())
    }

    fn lb_style(lb: lode_css::LineBreak, w: f32) -> ComputedStyle {
        ComputedStyle {
            line_break: lb,
            width: LPA::Px(w),
            ..block()
        }
    }

    #[test]
    fn line_break_anywhere_breaks_between_clusters_and_around_punctuation() {
        use lode_css::LineBreak;
        let lines = |lb, w, text: &str| {
            let mut d = Doc::new();
            let (_, body) = d.html_body();
            let p = d.el(body, "p", lb_style(lb, w));
            d.text(p, text);
            let t = d.layout();
            line_texts(get(&t, p))
        };
        // Unlike `overflow-wrap: anywhere`, a word that fits is still split to fill the line.
        assert_eq!(
            lines(LineBreak::Anywhere, 40.0, "ab cdefgh"),
            ["ab cd", "efgh"]
        );
        assert_eq!(lines(LineBreak::Auto, 40.0, "ab cdefgh"), ["ab", "cdefgh"]);
        // Also between a letter and punctuation, which UAX #14 keeps together.
        assert_eq!(lines(LineBreak::Anywhere, 24.0, "a.b)c"), ["a.b", ")c"]);
        assert_eq!(lines(LineBreak::Auto, 24.0, "a.b)c"), ["a.b)c"]);
        assert_eq!(lines(LineBreak::Strict, 8.0, "きゃ"), ["きゃ"]);
        assert_eq!(lines(LineBreak::Normal, 8.0, "きゃ"), ["き", "ゃ"]);
        assert_eq!(lines(LineBreak::Loose, 8.0, "日々"), ["日", "々"]);
        // Western prose keeps the usual boundaries.
        for lb in [LineBreak::Loose, LineBreak::Normal, LineBreak::Strict] {
            assert_eq!(lines(lb, 40.0, "ab cdefgh"), ["ab", "cdefgh"]);
        }
        // A combining sequence is one cluster.
        assert_eq!(
            lines(LineBreak::Anywhere, 32.0, "e\u{301}e\u{301}e\u{301}"),
            ["e\u{301}e\u{301}", "e\u{301}"]
        );
        // No wrapping, no breaks.
        let mut d = Doc::new();
        let (_, body) = d.html_body();
        let mut s = lb_style(LineBreak::Anywhere, 16.0);
        s.white_space_collapse = WhiteSpace::Nowrap.collapse();
        s.text_wrap_mode = lode_css::TextWrapMode::Nowrap;
        let p = d.el(body, "p", s);
        d.text(p, "abcdef");
        let t = d.layout();
        assert_eq!(line_texts(get(&t, p)), ["abcdef"]);
    }

    #[test]
    fn line_break_anywhere_counts_in_min_content() {
        use lode_css::LineBreak;
        let ib = |lb| {
            let mut d = Doc::new();
            let (_, body) = d.html_body();
            let p = para(&mut d, body, Some(4.0));
            let b = d.el(p, "span", ib_with(|s| s.line_break = lb));
            d.text(b, "abcdefghij klm");
            let t = d.layout();
            let bx = get_any(&t, b);
            (bx.dimensions.content.width, bx.lines.len())
        };
        assert_eq!(ib(LineBreak::Auto).0, 80.0);
        assert_eq!(ib(LineBreak::Strict).0, 80.0);
        assert_eq!(ib(LineBreak::Anywhere), (8.0, 13));
    }

    #[test]
    fn anywhere_counts_in_min_content_but_break_word_does_not() {
        let n = WordBreak::Normal;
        // Available 4px: shrink-to-fit gives the min-content width.
        assert_eq!(
            ib_content(OverflowWrap::Normal, n, 4.0, "abcdefghij"),
            (80.0, 1)
        );
        assert_eq!(
            ib_content(OverflowWrap::BreakWord, n, 4.0, "abcdefghij"),
            (80.0, 1)
        );
        assert_eq!(
            ib_content(OverflowWrap::Anywhere, n, 4.0, "abcdefghij"),
            (8.0, 10)
        );
        assert_eq!(
            ib_content(
                OverflowWrap::Normal,
                WordBreak::BreakWord,
                4.0,
                "abcdefghij"
            ),
            (8.0, 10)
        );
        // With room to spare the preferred width wins in every case.
        assert_eq!(
            ib_content(OverflowWrap::Anywhere, n, 800.0, "abcdefghij"),
            (80.0, 1)
        );
        // Some room: the box is as wide as the space and breaks inside.
        assert_eq!(
            ib_content(OverflowWrap::Anywhere, n, 30.0, "abcdefghij"),
            (30.0, 4)
        );
        assert_eq!(ib_content(OverflowWrap::Anywhere, n, 4.0, "ab cdef").0, 8.0);
    }

    #[test]
    fn break_all_and_keep_all_in_min_content() {
        let n = OverflowWrap::Normal;
        // break-all adds soft wrap opportunities between letters, so min-content is one letter.
        assert_eq!(ib_content(n, WordBreak::BreakAll, 4.0, "abc def").0, 8.0);
        // keep-all removes them between ideographs: the whole run is one unit.
        assert_eq!(ib_content(n, WordBreak::Normal, 4.0, "一二三四").0, 8.0);
        assert_eq!(ib_content(n, WordBreak::KeepAll, 4.0, "一二三四").0, 32.0);
    }
}

// ---------------------------------------------------------------- text-align: justify
// (fake metrics at 16px: 8px per character)

mod justify {
    use super::*;

    fn jblock(width: f32, f: impl FnOnce(&mut ComputedStyle)) -> ComputedStyle {
        text_block(width, |s| {
            s.text_align = TextAlign::Justify;
            f(s);
        })
    }

    /// x of the start of each glyph of a fragment, absolute.
    fn glyph_xs(f: &crate::TextFragment) -> Vec<f32> {
        let mut x = f.origin.x;
        f.glyphs
            .iter()
            .map(|g| {
                let at = x;
                x += g.x_advance;
                at
            })
            .collect()
    }

    /// Right edge of the last glyph of the line, absolute.
    fn right_edge(l: &crate::LineBox) -> f32 {
        let f = l.fragments.last().unwrap();
        f.origin.x + f.glyphs.iter().map(|g| g.x_advance).sum::<f32>()
    }

    #[test]
    fn justifying_shared_cached_glyphs_leaves_the_cache_unchanged() {
        // Repeated words share their cache entry's glyphs; a word holding U+00A0 has a
        // justification opportunity inside its glyphs, so stretching it copies them first.
        let mut d = Doc::new();
        let (_, body) = d.html_body();
        for width in [80.0, 120.0, 200.0] {
            let p = d.el(body, "p", jblock(width, |_| {}));
            d.text(p, "aa bb\u{a0}cc dd aa bb\u{a0}cc dd ee aa bb\u{a0}cc");
        }
        let cache = crate::LayoutCache::new();
        for w in [800.0, 300.0, 800.0] {
            assert_eq!(
                layout_cached_at(&d, w, &cache),
                uncached_at(&d, w),
                "width {w}"
            );
        }
    }

    #[test]
    fn spaces_stretch_and_last_line_stays_at_start() {
        let mut d = Doc::new();
        let (_, body) = d.html_body();
        let p = d.el(body, "p", jblock(80.0, |_| {}));
        d.text(p, "aa bb cc dd");
        let t = d.layout();
        let pb = get(&t, p);
        assert_eq!(line_texts(pb), ["aa bb cc", "dd"]);
        let l0 = &pb.lines[0];
        // "aa bb cc" is 64px: 16px of free space over two spaces, 8px each.
        let f = &l0.fragments[0];
        assert_eq!(f.width, 80.0);
        let xs = glyph_xs(f);
        assert_eq!(xs[3], 24.0 + 8.0, "bb starts after 'aa ' (24) + 8");
        assert_eq!(xs[6], 48.0 + 16.0, "cc starts after 'aa bb ' (48) + 16");
        assert_eq!(right_edge(l0), 80.0);
        // Last line: untouched.
        let f1 = &pb.lines[1].fragments[0];
        assert_eq!(f1.width, 16.0);
        assert!(f1.glyphs.iter().all(|g| g.x_advance == 8.0));
    }

    #[test]
    fn forced_break_line_is_not_justified() {
        let mut d = Doc::new();
        let (_, body) = d.html_body();
        let p = d.el(body, "p", jblock(80.0, |_| {}));
        d.text(p, "aa bb");
        d.el(p, "br", inline());
        d.text(p, "cc dd ee ff");
        let t = d.layout();
        let pb = get(&t, p);
        assert_eq!(line_texts(pb), ["aa bb", "cc dd ee", "ff"]);
        assert_eq!(pb.lines[0].fragments[0].width, 40.0, "before <br>");
        assert!(
            pb.lines[0].fragments[0]
                .glyphs
                .iter()
                .all(|g| g.x_advance == 8.0)
        );
        // "cc dd ee" is 64px and wraps softly: justified to 80px.
        assert_eq!(pb.lines[1].fragments[0].width, 80.0);
        assert_eq!(pb.lines[2].fragments[0].width, 16.0);
    }

    #[test]
    fn single_word_and_overflowing_lines_are_start_aligned() {
        let mut d = Doc::new();
        let (_, body) = d.html_body();
        let p = d.el(body, "p", jblock(40.0, |_| {}));
        d.text(p, "abcd efghijklmn op");
        let t = d.layout();
        let pb = get(&t, p);
        assert_eq!(line_texts(pb), ["abcd", "efghijklmn", "op"]);
        // "abcd" is 32px in a 40px line and has no space inside; the long word overflows.
        assert_eq!(pb.lines[0].fragments[0].width, 32.0);
        assert_eq!(pb.lines[1].fragments[0].width, 80.0);
        assert_eq!(pb.lines[1].fragments[0].origin.x, 0.0);
    }

    #[test]
    fn text_align_last_values() {
        let last_line = |last| {
            let mut d = Doc::new();
            let (_, body) = d.html_body();
            let p = d.el(body, "p", jblock(80.0, |s| s.text_align_last = last));
            d.text(p, "aa bb cc dd");
            let t = d.layout();
            let pb = get(&t, p);
            assert_eq!(pb.lines.len(), 2);
            let f = &pb.lines[1].fragments[0];
            (f.origin.x, f.width)
        };
        assert_eq!(last_line(TextAlignLast::Auto), (0.0, 16.0));
        assert_eq!(last_line(TextAlignLast::Left), (0.0, 16.0));
        assert_eq!(last_line(TextAlignLast::Right), (64.0, 16.0));
        assert_eq!(last_line(TextAlignLast::Center), (32.0, 16.0));
        // A one-word last line has nothing to stretch.
        assert_eq!(last_line(TextAlignLast::Justify), (0.0, 16.0));
    }

    #[test]
    fn text_align_last_justify_stretches_the_last_line() {
        let mut d = Doc::new();
        let (_, body) = d.html_body();
        let p = d.el(
            body,
            "p",
            jblock(80.0, |s| s.text_align_last = TextAlignLast::Justify),
        );
        d.text(p, "aa bb");
        let t = d.layout();
        assert_eq!(get(&t, p).lines[0].fragments[0].width, 80.0);
    }

    #[test]
    fn text_align_last_applies_when_text_align_is_not_justify() {
        let mut d = Doc::new();
        let (_, body) = d.html_body();
        let p = d.el(
            body,
            "p",
            text_block(80.0, |s| s.text_align_last = TextAlignLast::Right),
        );
        d.text(p, "aa bb cc dd");
        let t = d.layout();
        let pb = get(&t, p);
        // The first line is start-aligned (text-align: left), the last is right-aligned.
        assert_eq!(pb.lines[0].fragments[0].origin.x, 0.0);
        assert_eq!(pb.lines[1].fragments[0].origin.x, 64.0);
    }

    #[test]
    fn inline_elements_follow_the_stretched_spaces() {
        let mut d = Doc::new();
        let (_, body) = d.html_body();
        let p = d.el(body, "p", jblock(80.0, |_| {}));
        d.text(p, "aa ");
        let span = d.el(
            p,
            "span",
            ComputedStyle {
                background_color: Color::rgb(255, 0, 0),
                ..inline()
            },
        );
        d.text(span, "bb cc");
        d.text(p, " dd ee");
        let t = d.layout();
        let pb = get(&t, p);
        let l0 = &pb.lines[0];
        // "aa bb cc" is 64px; 16px over its two spaces (the one after the span is the third
        // candidate only if "dd" fit, which it does not).
        assert_eq!(line_texts(pb)[0], "aa bb cc");
        assert_eq!(right_edge(l0), 80.0);
        let b = &l0.inline_boxes[0];
        // The span starts after "aa " (24px + 8 extra) and its own inner space is stretched too.
        assert_eq!(b.rect.x, 32.0);
        assert_eq!(b.rect.x + b.rect.width, 80.0);
        let span_frag = &l0.fragments[1];
        assert_eq!(span_frag.origin.x, b.rect.x);
        assert_eq!(span_frag.width, 48.0);
    }

    #[test]
    fn letter_spacing_is_kept_and_only_spaces_grow() {
        let mut d = Doc::new();
        let (_, body) = d.html_body();
        let p = d.el(body, "p", jblock(60.0, |s| s.letter_spacing = 2.0));
        d.text(p, "ab cd ef");
        let t = d.layout();
        let pb = get(&t, p);
        // Each character is 10px: "ab cd" = 50px, "ab cd ef" = 80px > 60.
        assert_eq!(line_texts(pb), ["ab cd", "ef"]);
        let f = &pb.lines[0].fragments[0];
        assert_eq!(f.width, 60.0);
        let advances: Vec<f32> = f.glyphs.iter().map(|g| g.x_advance).collect();
        assert_eq!(advances, [10.0, 10.0, 20.0, 10.0, 10.0]);
        let sum: f32 = advances.iter().sum();
        assert_eq!(sum, f.width, "painted advances agree with the width");
    }

    #[test]
    fn word_spacing_is_kept_and_justification_adds_on_top() {
        let mut d = Doc::new();
        let (_, body) = d.html_body();
        let p = d.el(body, "p", jblock(60.0, |s| s.word_spacing = 4.0));
        d.text(p, "ab cd ef");
        let t = d.layout();
        let pb = get(&t, p);
        // "ab cd" = 40 + 4 = 44px; "ab cd ef" = 64 + 8 = 72px > 60.
        assert_eq!(line_texts(pb), ["ab cd", "ef"]);
        let f = &pb.lines[0].fragments[0];
        assert_eq!(f.width, 60.0);
        let advances: Vec<f32> = f.glyphs.iter().map(|g| g.x_advance).collect();
        // The space: 8 + 4 word spacing + 16 justification.
        assert_eq!(advances, [8.0, 8.0, 28.0, 8.0, 8.0]);
    }

    #[test]
    fn pre_wrap_inner_spaces_stretch_and_hanging_ones_do_not() {
        let mut d = Doc::new();
        let (_, body) = d.html_body();
        let p = d.el(
            body,
            "p",
            jblock(80.0, |s| {
                s.white_space_collapse = WhiteSpace::PreWrap.collapse()
            }),
        );
        d.text(p, "a  b cc ddd");
        let t = d.layout();
        let pb = get(&t, p);
        assert_eq!(&*pb.lines[0].fragments[0].text, "a  b cc ");
        // "a  b cc" is 56px (the trailing space hangs): 24px over 3 separators.
        let adv: Vec<f32> = pb.lines[0].fragments[0]
            .glyphs
            .iter()
            .map(|g| g.x_advance)
            .collect();
        assert_eq!(adv[1], 16.0);
        assert_eq!(adv[2], 16.0);
        assert_eq!(adv[4], 16.0);
        assert_eq!(adv[7], 8.0, "hanging space");
        assert_eq!(adv[..7].iter().sum::<f32>(), 80.0);
    }

    #[test]
    fn pre_does_not_wrap_and_so_never_justifies_inner_lines() {
        let mut d = Doc::new();
        let (_, body) = d.html_body();
        let p = d.el(
            body,
            "p",
            jblock(80.0, |s| {
                s.white_space_collapse = WhiteSpace::Pre.collapse()
            }),
        );
        d.text(p, "a b\nc d");
        let t = d.layout();
        let pb = get(&t, p);
        // Lines end in forced breaks: text-align-last (auto) applies, i.e. start.
        assert_eq!(line_texts(pb), ["a b", "c d"]);
        assert_eq!(pb.lines[0].fragments[0].width, 24.0);
    }

    /// First-line glyph advances and width for `text` in `width` px with `text-align:
    /// justify` and the given `text_justify` (fake metrics: 8px per character at 16px).
    fn justified_first(justify: TextJustify, width: f32, text: &str) -> (Vec<f32>, f32) {
        let mut d = Doc::new();
        let (_, body) = d.html_body();
        let p = d.el(
            body,
            "p",
            text_block(width, |s| {
                s.text_align = TextAlign::Justify;
                s.text_justify = justify;
            }),
        );
        d.text(p, text);
        let t = d.layout();
        let pb = get(&t, p);
        let f = &pb.lines[0].fragments[0];
        (f.glyphs.iter().map(|g| g.x_advance).collect(), f.width)
    }

    #[test]
    fn inter_character_justifying_shared_cached_glyphs_leaves_the_cache_unchanged() {
        // `inter-character` widens almost every glyph; the shared cache entries must be
        // copied before they are changed, so a later layout at the same width is identical.
        let mut d = Doc::new();
        let (_, body) = d.html_body();
        for width in [80.0, 120.0, 200.0] {
            let p = d.el(
                body,
                "p",
                jblock(width, |s| s.text_justify = TextJustify::InterCharacter),
            );
            d.text(p, "aa bb cc dd aa bb cc dd ee aa bb cc dd");
        }
        let cache = crate::LayoutCache::new();
        for w in [800.0, 300.0, 800.0] {
            assert_eq!(
                layout_cached_at(&d, w, &cache),
                uncached_at(&d, w),
                "width {w}"
            );
        }
    }

    #[test]
    fn text_justify_values_stretch_the_justified_line() {
        // "aa bb cc dd" is 64px in an 80px line: 16px of free space, spread over its two
        // spaces (8px each) by `inter-word` and over the seven gaps between its eight
        // clusters by `inter-character`.
        let inter_word = [8.0, 8.0, 16.0, 8.0, 8.0, 16.0, 8.0, 8.0];
        assert_eq!(
            justified_first(TextJustify::InterWord, 80.0, "aa bb cc dd"),
            (inter_word.to_vec(), 80.0)
        );
        // `auto` behaves as `inter-word` here.
        assert_eq!(
            justified_first(TextJustify::Auto, 80.0, "aa bb cc dd"),
            (inter_word.to_vec(), 80.0)
        );
        // `none` turns justification off: the first line keeps its 64px width and advances.
        assert_eq!(
            justified_first(TextJustify::None, 80.0, "aa bb cc dd"),
            (vec![8.0; 8], 64.0)
        );
        let extra = 16.0 / 7.0;
        let mut character = vec![8.0 + extra; 7];
        character.push(8.0);
        let (advances, width) = justified_first(TextJustify::InterCharacter, 80.0, "aa bb cc dd");
        assert_eq!(advances.len(), 8);
        for (i, (got, want)) in advances.iter().zip(&character).enumerate() {
            assert!((got - want).abs() < 1e-3, "glyph {i}: {got} != {want}");
        }
        assert!((width - 80.0).abs() < 1e-3, "width {width}");
    }

    #[test]
    fn text_justify_inter_character_justifies_the_last_line_too() {
        let mut d = Doc::new();
        let (_, body) = d.html_body();
        let p = d.el(
            body,
            "p",
            jblock(80.0, |s| {
                s.text_justify = TextJustify::InterCharacter;
                s.text_align_last = TextAlignLast::Justify;
            }),
        );
        d.text(p, "aa bb cc");
        let t = d.layout();
        let pb = get(&t, p);
        let f = &pb.lines[0].fragments[0];
        assert!((f.width - 80.0).abs() < 1e-3, "width {}", f.width);
        let extra = 16.0 / 7.0;
        for (i, g) in f.glyphs.iter().enumerate() {
            let want = if i == 7 { 8.0 } else { 8.0 + extra };
            assert!((g.x_advance - want).abs() < 1e-3, "glyph {i}");
        }
    }

    #[test]
    fn text_justify_inter_character_works_between_ideographs() {
        // Break opportunities between ideographs, no word separator at all: both
        // `auto` and `inter-character` stretch "一二" (16px) in the 20px first line of "一二三".
        assert_eq!(
            justified_first(TextJustify::InterWord, 20.0, "一二三"),
            (vec![8.0, 8.0], 16.0)
        );
        assert_eq!(
            justified_first(TextJustify::Auto, 20.0, "一二三"),
            justified_first(TextJustify::InterCharacter, 20.0, "一二三")
        );
        assert_eq!(
            justified_first(TextJustify::InterCharacter, 20.0, "一二三"),
            (vec![12.0, 8.0], 20.0)
        );
    }

    #[test]
    fn text_justify_none_leaves_every_line_at_the_start() {
        let mut d = Doc::new();
        let (_, body) = d.html_body();
        let p = d.el(
            body,
            "p",
            text_block(80.0, |s| {
                s.text_align = TextAlign::Justify;
                s.text_justify = TextJustify::None;
            }),
        );
        d.text(p, "aa bb cc dd");
        let t = d.layout();
        let pb = get(&t, p);
        assert_eq!(line_texts(pb), ["aa bb cc", "dd"]);
        assert_eq!(pb.lines[0].fragments[0].width, 64.0);
        assert_eq!(pb.lines[0].fragments[0].origin.x, 0.0);
    }

    #[test]
    fn text_justify_inter_character_spans_inline_elements() {
        let mut d = Doc::new();
        let (_, body) = d.html_body();
        let p = d.el(
            body,
            "p",
            jblock(80.0, |s| s.text_justify = TextJustify::InterCharacter),
        );
        d.text(p, "aa ");
        let span = d.el(
            p,
            "span",
            ComputedStyle {
                background_color: Color::rgb(255, 0, 0),
                ..inline()
            },
        );
        d.text(span, "bb cc");
        d.text(p, " dd ee");
        let t = d.layout();
        let pb = get(&t, p);
        let l0 = &pb.lines[0];
        // "aa bb cc" is 64px in 80px: eight clusters, seven gaps of 16/7 px.
        assert_eq!(line_texts(pb)[0], "aa bb cc");
        assert_eq!(right_edge(l0), 80.0);
        let extra = 16.0 / 7.0;
        let b = &l0.inline_boxes[0];
        let span_frag = &l0.fragments[1];
        // The span starts at its fragment. Before it are the "aa " piece's three clusters:
        // two gaps inside it and one at the piece boundary (after the space).
        assert_eq!(span_frag.origin.x, b.rect.x);
        assert!(
            (b.rect.x - (24.0 + 3.0 * extra)).abs() < 1e-3,
            "span starts at {}",
            b.rect.x
        );
        // The span's "bb cc" has four internal gaps; it ends at the line's right edge.
        assert!(
            (span_frag.width - (40.0 + 4.0 * extra)).abs() < 1e-3,
            "span width {}",
            span_frag.width
        );
        assert!(
            (b.rect.x + b.rect.width - 80.0).abs() < 1e-3,
            "span ends at {}",
            b.rect.x + b.rect.width
        );
    }

    /// Text system that shapes `e` + U+0301 as one cluster of two glyphs and `fi` as one
    /// ligature glyph: the shaper's clusters and ligatures stay whole for justification.
    struct ClusterText;

    impl TextSystem for ClusterText {
        fn select(&self, q: &FontQuery) -> FontId {
            FakeText.select(q)
        }
        fn metrics(&self, f: FontId, size: f32) -> FontMetrics {
            FakeText.metrics(f, size)
        }
        fn decoration_metrics(&self, f: FontId, size: f32) -> DecorationMetrics {
            FakeText.decoration_metrics(f, size)
        }
        fn break_opportunities(&self, text: &str) -> Vec<BreakOpportunity> {
            FakeText.break_opportunities(text)
        }
        fn shape(&self, font: FontId, size: f32, text: &str) -> ShapedRun {
            let mut glyphs = Vec::new();
            let mut chars = text.char_indices().peekable();
            let mut width = 0.0;
            let mut cluster = 0usize;
            while let Some((i, c)) = chars.next() {
                if c == '\u{0301}' {
                    glyphs.push(ShapedGlyph {
                        font,
                        glyph_id: 1,
                        cluster: cluster as u32,
                        x_advance: 0.0,
                        x_offset: 0.0,
                        y_offset: 0.0,
                    });
                    continue;
                }
                cluster = i;
                if c == 'f' && chars.peek().is_some_and(|&(_, n)| n == 'i') {
                    chars.next();
                    let advance = size;
                    width += advance;
                    glyphs.push(ShapedGlyph {
                        font,
                        glyph_id: 2,
                        cluster: i as u32,
                        x_advance: advance,
                        x_offset: 0.0,
                        y_offset: 0.0,
                    });
                    continue;
                }
                let advance = 0.5 * size;
                width += advance;
                glyphs.push(ShapedGlyph {
                    font,
                    glyph_id: 1,
                    cluster: i as u32,
                    x_advance: advance,
                    x_offset: 0.0,
                    y_offset: 0.0,
                });
            }
            ShapedRun { glyphs, width }
        }
    }

    /// First-line advances and width of `text` in `width` px with [`ClusterText`].
    fn clustered_first(justify: TextJustify, width: f32, text: &str) -> (Vec<f32>, f32) {
        let mut d = Doc::new();
        let (_, body) = d.html_body();
        let p = d.el(
            body,
            "p",
            text_block(width, |s| {
                s.text_align = TextAlign::Justify;
                s.text_justify = justify;
            }),
        );
        d.text(p, text);
        let tree = layout_with(&d.doc, &d.styles, &ClusterText, VIEWPORT, None).into_absolute();
        let pb = get(&tree, p);
        let f = &pb.lines[0].fragments[0];
        (f.glyphs.iter().map(|g| g.x_advance).collect(), f.width)
    }

    #[test]
    fn text_justify_inter_character_keeps_clusters_and_ligatures_whole() {
        // "e\u{301}x e\u{301}x": "e\u{301}" is one cluster (base 8px, mark 0px), "x" one.
        // In a 24px line the first word is 16px: the 8px of free space go after the
        // combining cluster (on the mark), never between the base and its mark.
        assert_eq!(
            clustered_first(TextJustify::InterCharacter, 24.0, "e\u{301}x e\u{301}x"),
            (vec![8.0, 8.0, 8.0], 24.0)
        );
        // "fi" shapes as one 16px ligature glyph. In "fix x" the first line "fix" is 24px
        // in 32px: the 8px go after the ligature, not inside it.
        assert_eq!(
            clustered_first(TextJustify::InterCharacter, 32.0, "fix x"),
            (vec![24.0, 8.0], 32.0)
        );
        // `inter-word` finds no separator on "fix" and leaves the line at 24px.
        assert_eq!(
            clustered_first(TextJustify::InterWord, 32.0, "fix x"),
            (vec![16.0, 8.0], 24.0)
        );
    }

    #[test]
    fn text_indent_first_line_is_justified_to_its_own_width() {
        let mut d = Doc::new();
        let (_, body) = d.html_body();
        let p = d.el(body, "p", jblock(80.0, |s| s.text_indent = LP::Px(24.0)));
        d.text(p, "aa bb cc dd");
        let t = d.layout();
        let pb = get(&t, p);
        // The first line has 64px: "aa bb" (40px), the next word does not fit.
        assert_eq!(line_texts(pb)[0], "aa bb");
        assert_eq!(pb.lines[0].fragments[0].origin.x, 24.0);
        assert_eq!(right_edge(&pb.lines[0]), 80.0);
    }
}

// ---------------------------------------------------------------- vertical-align
//
// Fake metrics at 16px: ascent 12.8, descent 3.2, normal line height 19.2, i.e. 14.4 above and
// 4.8 below the baseline. `sub` is a fifth of the size and 1px (4.2px at 16px) down,
// `super` a third and 1px (6.33px) up.

mod vertical_align {
    use super::*;
    use lode_css::VerticalAlign as VA;

    fn span(va: VA) -> ComputedStyle {
        ComputedStyle {
            vertical_align: va,
            ..inline()
        }
    }

    /// `<p>x<span va>y</span></p>`; returns (tree, p, span).
    fn build(style: ComputedStyle) -> (LayoutTree, NodeId, NodeId) {
        let mut d = Doc::new();
        let (_, body) = d.html_body();
        let p = d.el(body, "p", block());
        d.text(p, "x");
        let s = d.el(p, "span", style);
        d.text(s, "y");
        (d.layout(), p, s)
    }

    /// (line height, baseline - line top, baseline of the span's text - line baseline).
    fn measure(style: ComputedStyle) -> (f32, f32, f32) {
        let (t, p, _) = build(style);
        let pb = get(&t, p);
        assert_eq!(pb.lines.len(), 1);
        let l = &pb.lines[0];
        let (x, y) = (&l.fragments[0], &l.fragments[1]);
        assert_eq!(
            x.origin.y, l.baseline,
            "the plain text stays on the baseline"
        );
        (
            l.rect.height,
            l.baseline - l.rect.y,
            y.origin.y - l.baseline,
        )
    }

    /// Line assembly reuses its buffers from line to line: each line is placed from its own
    /// runs, frames and open elements only. Line 1 has a raised element (a taller line and its
    /// first run raised); line 2 starts inside it; line 3 starts inside it and a second raised
    /// element nested in it; line 4 is plain.
    #[test]
    fn each_line_is_aligned_from_its_own_runs_and_open_elements() {
        let raised = || ComputedStyle {
            background_color: Color::rgb(255, 0, 0),
            ..span(VA::Length(LP::Px(10.0)))
        };
        let mut d = Doc::new();
        let (_, body) = d.html_body();
        let p = d.el(body, "p", block());
        let a = d.el(p, "span", raised());
        d.text(a, "a");
        d.el(a, "br", inline());
        d.text(a, "b");
        let b = d.el(a, "span", raised());
        d.text(b, "c");
        d.el(b, "br", inline());
        d.text(b, "d");
        d.el(p, "br", inline());
        d.text(p, "e");
        let t = d.layout();
        let pb = get(&t, p);
        assert_eq!(pb.lines.len(), 4);
        let rise = |l: usize| pb.lines[l].fragments[0].origin.y - pb.lines[l].baseline;
        let boxes = |l: usize, n: NodeId| -> Vec<f32> {
            pb.lines[l]
                .inline_boxes
                .iter()
                .filter(|f| f.node == n)
                .map(|f| f.rect.y - pb.lines[l].baseline)
                .collect()
        };
        assert!(approx(rise(0), -10.0) && approx(rise(1), -10.0) && approx(rise(2), -20.0));
        // Line 3 starts with both elements open: the inner box is 10px above the outer one.
        let (outer, inner) = (boxes(2, a), boxes(2, b));
        assert!(outer.len() == 1 && inner.len() == 1, "{outer:?} {inner:?}");
        assert!(approx(inner[0], outer[0] - 10.0), "{outer:?} {inner:?}");
        // The plain last line is a plain line, whatever came before.
        let last = &pb.lines[3];
        assert!(approx(rise(3), 0.0), "{}", rise(3));
        assert!(approx(last.rect.height, 19.2), "{}", last.rect.height);
        assert!(approx(last.baseline - last.rect.y, 14.4));
    }

    #[test]
    fn baseline_is_the_default_and_changes_nothing() {
        let (h, above, off) = measure(span(VA::Baseline));
        assert!(approx(h, 19.2) && approx(above, 14.4) && approx(off, 0.0));
        assert_eq!(ComputedStyle::default().vertical_align, VA::Baseline);
    }

    /// How far `super` goes up in a 16px parent.
    const SUPER: f32 = 16.0 / 3.0 + 1.0;

    #[test]
    fn sub_lowers_and_grows_the_line_below() {
        let (h, above, off) = measure(span(VA::Sub));
        assert!(approx(off, 4.2), "{off}");
        assert!(approx(above, 14.4));
        assert!(approx(h, 14.4 + 4.8 + 4.2), "{h}");
    }

    #[test]
    fn super_raises_and_grows_the_line_above() {
        let (h, above, off) = measure(span(VA::Super));
        assert!(approx(off, -SUPER), "{off}");
        assert!(approx(above, 14.4 + SUPER), "{above}");
        assert!(approx(h, 14.4 + SUPER + 4.8), "{h}");
    }

    #[test]
    fn sub_and_super_use_the_parents_font_size() {
        // The span is 32px, the paragraph 16px: the offset is 16 / 3 + 1, not 32 / 3 + 1.
        let mut s = span(VA::Super);
        s.font_size = 32.0;
        let (_, _, off) = measure(s);
        assert!(approx(off, -SUPER), "{off}");
    }

    #[test]
    fn lengths_raise_and_negative_lengths_lower() {
        let (h, above, off) = measure(span(VA::Length(LP::Px(10.0))));
        assert!(approx(off, -10.0));
        assert!(approx(above, 24.4) && approx(h, 29.2), "{above} {h}");
        let (h, above, off) = measure(span(VA::Length(LP::Px(-4.0))));
        assert!(approx(off, 4.0));
        assert!(approx(above, 14.4) && approx(h, 19.2 + 4.0), "{above} {h}");
    }

    #[test]
    fn zero_length_is_baseline() {
        let (h, _, off) = measure(span(VA::Length(LP::Px(0.0))));
        assert!(approx(off, 0.0) && approx(h, 19.2));
    }

    #[test]
    fn percentages_are_of_the_elements_own_line_height() {
        // Normal line height at 16px: 19.2.
        let (_, _, off) = measure(span(VA::Length(LP::Percent(50.0))));
        assert!(approx(off, -9.6), "{off}");
        let mut s = span(VA::Length(LP::Percent(50.0)));
        s.line_height = LineHeight::Px(40.0);
        let (_, _, off) = measure(s);
        assert!(approx(off, -20.0), "{off}");
        let (_, _, off) = measure(span(VA::Length(LP::Percent(-100.0))));
        assert!(approx(off, 19.2), "{off}");
    }

    #[test]
    fn middle_centres_on_baseline_plus_half_the_x_height() {
        // Box midpoint (leading included) at baseline - half the 7.344px x-height: the box is 14.4 above and 4.8
        // below its own baseline, so that baseline is -3.672 + 4.8 = 1.128px below the parent's.
        let (h, _, off) = measure(span(VA::Middle));
        assert!(approx(off, 1.128125), "{off}");
        assert!(approx(h, 14.4 + 4.8 + 1.128125), "{h}");
    }

    #[test]
    fn text_top_and_text_bottom_align_content_areas() {
        let mut s = span(VA::TextTop);
        s.font_size = 8.0; // ascent 6.4, descent 1.6
        let (_, _, off) = measure(s);
        assert!(approx(off, 6.4 - 12.8), "{off}");
        let mut s = span(VA::TextBottom);
        s.font_size = 8.0;
        let (_, _, off) = measure(s);
        assert!(approx(off, 3.2 - 1.6), "{off}");
        // Same font as the parent: nothing moves.
        let (_, _, off) = measure(span(VA::TextTop));
        assert!(approx(off, 0.0));
    }

    #[test]
    fn top_and_bottom_align_with_the_line_box_edges() {
        let mut s = span(VA::Top);
        s.font_size = 8.0; // 7.2 above, 2.4 below the baseline
        let (h, above, off) = measure(s);
        assert!(approx(h, 19.2) && approx(above, 14.4), "fits: no growth");
        assert!(approx(off, 7.2 - 14.4), "top at the line top: {off}");
        let mut s = span(VA::Bottom);
        s.font_size = 8.0;
        let (_, _, off) = measure(s);
        assert!(
            approx(off, 19.2 - 2.4 - 14.4),
            "bottom at the line bottom: {off}"
        );
    }

    #[test]
    fn a_tall_top_aligned_box_grows_the_line() {
        // 32px: 28.8 above + 9.6 below = 38.4 tall; the baseline of the rest stays.
        let mut s = span(VA::Top);
        s.font_size = 32.0;
        let (h, above, off) = measure(s);
        assert!(approx(h, 38.4), "{h}");
        assert!(approx(above, 14.4), "{above}");
        assert!(approx(off, 28.8 - 14.4), "{off}");
        let mut s = span(VA::Bottom);
        s.font_size = 32.0;
        let (h, _, off) = measure(s);
        assert!(approx(h, 38.4), "{h}");
        assert!(approx(off, 38.4 - 9.6 - 14.4), "{off}");
    }

    #[test]
    fn aligned_boxes_are_resolved_after_the_others() {
        // A raised box grows the line first; the bottom box then sits at the resulting bottom.
        let mut d = Doc::new();
        let (_, body) = d.html_body();
        let p = d.el(body, "p", block());
        d.text(p, "x");
        let a = d.el(p, "span", span(VA::Length(LP::Px(20.0))));
        d.text(a, "y");
        let mut s = span(VA::Bottom);
        s.font_size = 8.0;
        let b = d.el(p, "span", s);
        d.text(b, "z");
        let t = d.layout();
        let l = &get(&t, p).lines[0];
        // Root frame: 14.4 + 20 above, 4.8 below.
        assert!(approx(l.rect.height, 34.4 + 4.8), "{}", l.rect.height);
        let z = &l.fragments[2];
        assert!(approx(z.origin.y, l.rect.y + l.rect.height - 2.4));
    }

    #[test]
    fn nested_elements_add_their_offsets() {
        let mut d = Doc::new();
        let (_, body) = d.html_body();
        let p = d.el(body, "p", block());
        d.text(p, "x");
        let mut outer = span(VA::Super);
        outer.font_size = 32.0;
        let o = d.el(p, "span", outer);
        d.text(o, "o");
        let i = d.el(o, "span", span(VA::Sub));
        d.text(i, "i");
        // Back at the outer level after the inner element.
        d.text(o, "q");
        let t = d.layout();
        let l = &get(&t, p).lines[0];
        let ys: Vec<f32> = l
            .fragments
            .iter()
            .map(|f| f.origin.y - l.baseline)
            .collect();
        // Outer: 16 / 3 + 1 up. Inner: its parent is 32px, so 32 / 5 + 1 down from the outer.
        assert!(approx(ys[0], 0.0));
        assert!(approx(ys[1], -SUPER), "{ys:?}");
        assert!(approx(ys[2], -SUPER + 7.4), "{ys:?}");
        assert!(approx(ys[3], -SUPER), "{ys:?}");
    }

    #[test]
    fn backgrounds_and_borders_move_with_the_element() {
        let mut s = span(VA::Length(LP::Px(6.0)));
        s.background_color = Color::rgb(255, 0, 0);
        let (t, p, _) = build(s);
        let l = &get(&t, p).lines[0];
        assert_eq!(l.inline_boxes.len(), 1);
        let b = &l.inline_boxes[0];
        // Content area: ascent above the shifted baseline.
        assert!(approx(b.rect.y, l.baseline - 6.0 - 12.8), "{}", b.rect.y);
        assert!(approx(b.rect.height, 16.0));
    }

    #[test]
    fn an_element_shifts_every_line_it_spans() {
        let mut d = Doc::new();
        let (_, body) = d.html_body();
        let p = d.el(
            body,
            "p",
            ComputedStyle {
                width: LPA::Px(40.0),
                ..block()
            },
        );
        let s = d.el(p, "span", span(VA::Super));
        d.text(s, "aaaa bbbb");
        let t = d.layout();
        let pb = get(&t, p);
        assert_eq!(pb.lines.len(), 2);
        for l in &pb.lines {
            assert!(approx(l.fragments[0].origin.y - l.baseline, -SUPER));
        }
    }

    #[test]
    fn vertical_align_applies_once_to_nested_text() {
        let mut d = Doc::new();
        let (_, body) = d.html_body();
        let p = d.el(body, "p", block());
        let s = d.el(p, "span", span(VA::Super));
        let inner = d.el(s, "em", inline());
        d.text(inner, "z");
        let t = d.layout();
        let l = &get(&t, p).lines[0];
        // Only the outer element shifts: the inner one is `baseline` relative to it.
        assert!(approx(l.fragments[0].origin.y - l.baseline, -SUPER));
    }

    fn ibox(va: VA, f: impl FnOnce(&mut ComputedStyle)) -> (LayoutTree, NodeId, NodeId) {
        let mut d = Doc::new();
        let (_, body) = d.html_body();
        let p = d.el(body, "p", block());
        d.text(p, "x");
        let b = d.el(
            p,
            "span",
            ib_with(|s| {
                s.vertical_align = va;
                f(s);
            }),
        );
        d.text(b, "hi");
        (d.layout(), p, b)
    }

    #[test]
    fn inline_block_baseline_aligns_by_default() {
        let (t, p, b) = ibox(VA::Baseline, |_| {});
        let l = &get(&t, p).lines[0];
        let bx = get_any(&t, b);
        // Its text baseline is on the line's baseline.
        assert!(approx(bx.lines[0].baseline, l.baseline));
        assert!(approx(l.rect.height, 19.2));
    }

    #[test]
    fn inline_block_with_a_length_grows_the_line() {
        let (t, p, b) = ibox(VA::Length(LP::Px(5.0)), |_| {});
        let l = &get(&t, p).lines[0];
        let bx = get_any(&t, b);
        assert!(approx(l.rect.height, 24.2), "{}", l.rect.height);
        assert!(approx(bx.lines[0].baseline, l.baseline - 5.0));
        assert!(approx(bx.dimensions.content.y, l.rect.y), "top of the line");
        // Its contents moved with it.
        assert!(approx(bx.lines[0].fragments[0].origin.y, l.baseline - 5.0));
    }

    #[test]
    fn inline_block_top_and_bottom() {
        let (t, p, b) = ibox(VA::Top, |s| s.height = LPA::Px(50.0));
        let l = &get(&t, p).lines[0];
        let bx = get_any(&t, b);
        assert!(approx(l.rect.height, 50.0), "{}", l.rect.height);
        assert!(approx(bx.dimensions.content.y, l.rect.y));
        assert!(
            approx(l.baseline - l.rect.y, 14.4),
            "baseline stays with the strut"
        );
        let (t, p, b) = ibox(VA::Bottom, |s| s.height = LPA::Px(50.0));
        let l = &get(&t, p).lines[0];
        let bx = get_any(&t, b);
        assert!(approx(l.rect.height, 50.0));
        let c = bx.dimensions.content;
        assert!(approx(c.y + c.height, l.rect.y + l.rect.height));
    }

    #[test]
    fn inline_block_middle_and_text_top() {
        // 19.2 tall, 14.4 above its baseline: middle puts its midpoint half an x-height (16px serif:
        // 7.344 / 2) above the baseline.
        let (t, p, b) = ibox(VA::Middle, |_| {});
        let l = &get(&t, p).lines[0];
        let c = get_any(&t, b).dimensions.content;
        assert!(approx(c.y + c.height / 2.0, l.baseline - 3.671875), "{c:?}");
        let (t, p, b) = ibox(VA::TextTop, |s| s.height = LPA::Px(30.0));
        let l = &get(&t, p).lines[0];
        let bx = get_any(&t, b);
        // Top of the margin box at the parent's content top: baseline - 12.8.
        assert!(approx(bx.dimensions.content.y, l.baseline - 12.8));
    }

    #[test]
    fn inline_block_with_overflow_hidden_sits_on_its_bottom_edge() {
        let (t, p, b) = ibox(VA::Baseline, |s| {
            s.overflow_x = Overflow::Hidden;
            s.overflow_y = Overflow::Hidden;
        });
        let l = &get(&t, p).lines[0];
        let c = get_any(&t, b).dimensions.content;
        assert!(approx(c.y + c.height, l.baseline), "{c:?} {}", l.baseline);
    }

    #[test]
    fn empty_inline_block_sits_on_its_bottom_edge() {
        let mut d = Doc::new();
        let (_, body) = d.html_body();
        let p = d.el(body, "p", block());
        let b = d.el(
            p,
            "span",
            ib_with(|s| {
                s.width = LPA::Px(10.0);
                s.height = LPA::Px(30.0);
            }),
        );
        let t = d.layout();
        let l = &get(&t, p).lines[0];
        let c = get_any(&t, b).dimensions.content;
        assert!(approx(c.y + c.height, l.baseline));
        assert!(approx(l.rect.height, 30.0 + 4.8));
    }

    #[test]
    fn many_aligned_elements_stay_linear() {
        let mut d = Doc::new();
        let (_, body) = d.html_body();
        let p = d.el(body, "p", block());
        for i in 0..2000 {
            let va = [VA::Top, VA::Bottom, VA::Super, VA::Middle][i % 4].clone();
            let s = d.el(p, "span", span(va));
            d.text(s, "a ");
        }
        let t = d.layout();
        assert!(!get(&t, p).lines.is_empty());
        assert_finite_box(get(&t, p));
    }
}

// ---------------------------------------------------------------- alignment-baseline / dominant-baseline

mod baseline_alignment {
    use super::*;
    use lode_css::{AlignmentBaseline as AB, DominantBaseline as DB, VerticalAlign as VA};

    fn span_style(ab: AB, db: DB, font_size: f32) -> ComputedStyle {
        ComputedStyle {
            alignment_baseline: ab,
            dominant_baseline: db,
            font_size,
            ..inline()
        }
    }

    /// `<p>x<span>y</span></p>`; returns (tree, p, span).
    fn build(
        p: ComputedStyle,
        outer: Option<ComputedStyle>,
        inner: Option<ComputedStyle>,
    ) -> (LayoutTree, NodeId, NodeId, NodeId) {
        let mut d = Doc::new();
        let (_, body) = d.html_body();
        let pn = d.el(body, "p", p);
        d.text(pn, "x");
        let (s, sn) = match outer {
            Some(st) => {
                let s = d.el(pn, "span", st);
                let sn = match inner {
                    Some(ist) => {
                        d.text(s, "a");
                        let n = d.el(s, "em", ist);
                        d.text(n, "y");
                        n
                    }
                    None => {
                        d.text(s, "y");
                        s
                    }
                };
                (s, sn)
            }
            None => (pn, pn),
        };
        let t = d.layout();
        (t, pn, s, sn)
    }

    /// (line height, baseline - line top, last run's text baseline - line baseline).
    fn measure(p: ComputedStyle, span: ComputedStyle) -> (f32, f32, f32) {
        let (t, pn, _, _) = build(p, Some(span), None);
        let pb = get(&t, pn);
        assert_eq!(pb.lines.len(), 1);
        let l = &pb.lines[0];
        let plain = &l.fragments[0];
        assert_eq!(
            plain.origin.y, l.baseline,
            "the plain text stays on the baseline"
        );
        let y = l.fragments.last().unwrap();
        (
            l.rect.height,
            l.baseline - l.rect.y,
            y.origin.y - l.baseline,
        )
    }

    #[test]
    fn alignment_baseline_aligns_the_same_baseline_of_the_parent() {
        // A 16px parent and an 8px child: ascent 12.8 / 6.4, descent 3.2 / 1.6,
        // x-height 7.344 / 3.672, hanging fallback 0.6em.
        let want = [
            (AB::Baseline, 0.0),
            (AB::Alphabetic, 0.0),
            (AB::TextTop, -6.4),
            (AB::TextBottom, 1.6),
            (AB::Middle, -1.8359375),
            (AB::Central, -2.4),
            (AB::Mathematical, -1.8359375),
            (AB::Hanging, -4.8),
            (AB::Ideographic, 1.6),
        ];
        for (ab, off) in want {
            let (h, above, got) = measure(block(), span_style(ab, DB::Auto, 8.0));
            assert!(approx(got, off), "{ab:?}: {got} != {off}");
            // The child stays inside the parent's line box here.
            assert!(
                approx(h, 19.2) && approx(above, 14.4),
                "{ab:?}: {h} {above}"
            );
        }
    }

    #[test]
    fn same_font_metrics_move_nothing_for_every_baseline() {
        for ab in [
            AB::Baseline,
            AB::Alphabetic,
            AB::TextTop,
            AB::TextBottom,
            AB::Middle,
            AB::Central,
            AB::Mathematical,
            AB::Hanging,
            AB::Ideographic,
        ] {
            let (h, above, off) = measure(block(), span_style(ab, DB::Auto, 16.0));
            assert!(approx(off, 0.0), "{ab:?}: {off}");
            assert!(
                approx(h, 19.2) && approx(above, 14.4),
                "{ab:?}: {h} {above}"
            );
        }
    }

    #[test]
    fn dominant_baseline_sets_the_default_alignment_baseline_of_the_block() {
        let want = [
            (DB::Auto, 0.0),
            (DB::Alphabetic, 0.0),
            (DB::TextTop, -6.4),
            (DB::TextBottom, 1.6),
            (DB::Middle, -1.8359375),
            (DB::Central, -2.4),
            (DB::Mathematical, -1.8359375),
            (DB::Hanging, -4.8),
            (DB::Ideographic, 1.6),
        ];
        for (db, off) in want {
            let p = ComputedStyle {
                dominant_baseline: db,
                ..block()
            };
            // The inline child inherits `dominant-baseline` in the cascade.
            let (_, _, got) = measure(p, span_style(AB::Baseline, db, 8.0));
            assert!(approx(got, off), "{db:?}: {got} != {off}");
        }
    }

    #[test]
    fn dominant_baseline_on_an_inline_element_aligns_its_contents() {
        let p = block();
        let outer = span_style(AB::Baseline, DB::Middle, 16.0);
        let inner = span_style(AB::Baseline, DB::Middle, 8.0);
        let (t, pn, _, _) = build(p, Some(outer), Some(inner));
        let l = &get(&t, pn).lines[0];
        // The outer span aligns its alphabetic baseline with the block's (parent dominant
        // `auto` is alphabetic): shift 0. The inner span aligns its x-middle with the
        // outer span's x-middle: (3.672 - 7.344) / 2 = -1.8359375.
        assert!(approx(l.fragments[1].origin.y - l.baseline, 0.0));
        assert!(approx(l.fragments[2].origin.y - l.baseline, -1.8359375));
    }

    #[test]
    fn alignment_baseline_overrides_the_parents_dominant_baseline() {
        let p = ComputedStyle {
            dominant_baseline: DB::TextTop,
            ..block()
        };
        // Inherits `text-top`: the 8px child aligns its text-over with the parent's.
        let (_, _, inherited) = measure(p.clone(), span_style(AB::Baseline, DB::TextTop, 8.0));
        assert!(approx(inherited, -6.4), "{inherited}");
        // Explicit `alphabetic` wins over the parent's dominant baseline.
        let (_, _, explicit) = measure(p.clone(), span_style(AB::Alphabetic, DB::TextTop, 8.0));
        assert!(approx(explicit, 0.0), "{explicit}");
        // Explicit `text-bottom` wins too.
        let (_, _, explicit) = measure(p, span_style(AB::TextBottom, DB::TextTop, 8.0));
        assert!(approx(explicit, 1.6), "{explicit}");
    }

    #[test]
    fn vertical_align_keywords_keep_their_css2_offsets_under_a_dominant_baseline() {
        // A non-alphabetic dominant baseline does not take the `vertical-align` keyword
        // offsets away when `alignment-baseline` is `baseline` (its initial value).
        let p = ComputedStyle {
            dominant_baseline: DB::Central,
            ..block()
        };
        let aligned = |va: VA| {
            let mut s = span_style(AB::Baseline, DB::Central, 8.0);
            s.vertical_align = va;
            s
        };
        // text-top: own ascent 6.4 - parent ascent 12.8.
        let (_, _, got) = measure(p.clone(), aligned(VA::TextTop));
        assert!(approx(got, -6.4), "text-top: {got}");
        // text-bottom: parent descent 3.2 - own descent 1.6.
        let (_, _, got) = measure(p.clone(), aligned(VA::TextBottom));
        assert!(approx(got, 1.6), "text-bottom: {got}");
        // middle: CSS 2.1 §10.8.1 midpoint of the parent's baseline plus half its x-height:
        // -7.344 / 2 - (2.4 - 7.2) / 2 = -1.272 (not the x-middle alignment -1.8359375).
        let (_, _, got) = measure(p.clone(), aligned(VA::Middle));
        assert!(approx(got, -1.271875), "middle: {got}");
        // baseline: the box's dominant baseline, central, aligns with the parent's: -2.4.
        let (_, _, got) = measure(p.clone(), aligned(VA::Baseline));
        assert!(approx(got, -2.4), "baseline: {got}");
        // An explicit `alignment-baseline` still overrides the keyword.
        let mut s = span_style(AB::Alphabetic, DB::Central, 8.0);
        s.vertical_align = VA::TextTop;
        let (_, _, got) = measure(p, s);
        assert!(approx(got, 0.0), "explicit: {got}");
    }

    #[test]
    fn vertical_align_shift_adds_to_the_alignment_baseline() {
        let mut s = span_style(AB::TextTop, DB::Auto, 8.0);
        s.vertical_align = VA::Length(LP::Px(4.0));
        let (_, _, off) = measure(block(), s);
        assert!(approx(off, -10.4), "{off}");
        let mut s = span_style(AB::TextTop, DB::Auto, 8.0);
        s.vertical_align = VA::Super;
        let (_, _, off) = measure(block(), s);
        // -6.4 raised by text-top, then 16 / 3 + 1 raised more.
        assert!(approx(off, -6.4 - (16.0 / 3.0 + 1.0)), "{off}");
        // A line-relative `top` / `bottom` still aligns with the line box.
        let mut s = span_style(AB::TextTop, DB::Auto, 8.0);
        s.vertical_align = VA::Bottom;
        let mut d = Doc::new();
        let (_, body) = d.html_body();
        let pn = d.el(body, "p", block());
        d.text(pn, "x");
        let sp = d.el(pn, "span", s);
        d.text(sp, "y");
        let t = d.layout();
        let l = &get(&t, pn).lines[0];
        let y = l.fragments[1].origin.y;
        assert!(
            approx(y, l.rect.y + l.rect.height - 2.4),
            "{y} {}",
            l.rect.height
        );
    }

    #[test]
    fn alignment_baseline_uses_the_parent_inline_box_metrics() {
        // A 16px span inside a 32px span: the child's text-over aligns with its parent
        // inline box's text-over (32px: ascent 25.6), not the block's 16px strut (12.8).
        let outer = span_style(AB::Alphabetic, DB::Auto, 32.0);
        let inner = span_style(AB::TextTop, DB::Auto, 8.0);
        let (t, pn, _, _) = build(block(), Some(outer), Some(inner));
        let l = &get(&t, pn).lines[0];
        // Outer aligns alphabetic with the block: 0. Inner: own ascent 6.4 - parent
        // ascent 25.6 = -19.2.
        assert!(
            approx(l.fragments[1].origin.y - l.baseline, 0.0),
            "{:?}",
            l.fragments
                .iter()
                .map(|f| f.origin.y - l.baseline)
                .collect::<Vec<_>>()
        );
        assert!(
            approx(l.fragments[2].origin.y - l.baseline, -19.2),
            "{:?}",
            l.fragments
                .iter()
                .map(|f| f.origin.y - l.baseline)
                .collect::<Vec<_>>()
        );
    }

    #[test]
    fn atomic_inlines_map_each_alignment_baseline() {
        // An empty 10x30 inline-block: its baselines are synthesized from its margin box
        // (CSS Inline Layout 3 §A.3): alphabetic / text-bottom at the bottom edge, the
        // centre for middle / central / mathematical, text-top / hanging at the top.
        let want = [
            (AB::Alphabetic, 0.0),
            (AB::TextTop, 30.0 - 12.8),
            (AB::TextBottom, 3.2),
            (AB::Middle, -7.34375 / 2.0 + 15.0),
            (AB::Central, (3.2 - 12.8 + 30.0) / 2.0),
            (AB::Mathematical, -7.34375 / 2.0 + 15.0),
            (AB::Hanging, 30.0 - 0.6 * 16.0),
            (AB::Ideographic, 3.2),
        ];
        for (ab, off) in want {
            let mut s = ib_with(|s| {
                s.width = LPA::Px(10.0);
                s.height = LPA::Px(30.0);
                s.alignment_baseline = ab;
            });
            s.alignment_baseline = ab;
            let mut d = Doc::new();
            let (_, body) = d.html_body();
            let p = d.el(body, "p", block());
            d.text(p, "x");
            let b = d.el(p, "span", s);
            let t = d.layout();
            let l = &get(&t, p).lines[0];
            let c = get_any(&t, b).dimensions.content;
            // The top margin edge of the empty inline-block is at baseline - shift.
            let got = l.baseline - c.y;
            assert!(approx(got, 30.0 - off), "{ab:?}: {got} {off}");
        }
    }

    #[test]
    fn legacy_svg_baseline_aliases_in_css_keep_the_layout_baselines() {
        use lode_css::{Origin, compute_styles, parse_stylesheet, user_agent_stylesheet};
        use lode_dom::Attribute;

        // The 8px span's fragment offset from the 16px block's baseline, with CSS-driven
        // styles: ascent 12.8/6.4 and descent 3.2/1.6.
        let offset = |parent: &str, child: &str| -> f32 {
            let mut d = Document::new();
            let root = d.root();
            let html = d.create_element("html", vec![]);
            d.append_child(root, html).unwrap();
            let body = d.create_element("body", vec![]);
            d.append_child(html, body).unwrap();
            let p = d.create_element("p", vec![]);
            d.append_child(body, p).unwrap();
            let x = d.create_text("x");
            d.append_child(p, x).unwrap();
            let s = d.create_element("span", vec![Attribute::new("id", "s")]);
            d.append_child(p, s).unwrap();
            let y = d.create_text("y");
            d.append_child(s, y).unwrap();
            let css = format!(
                "html,body,p{{display:block;margin:0;font-size:16px}} \
                 p{{{parent}}} #s{{font-size:8px;{child}}}"
            );
            let sheet = parse_stylesheet(&css, Origin::Author);
            let styles = compute_styles(&d, &[user_agent_stylesheet(), &sheet]);
            let t = layout_with(&d, &styles, &FakeText, VIEWPORT, None);
            let pb = get(&t, p);
            assert_eq!(pb.lines.len(), 1);
            let l = &pb.lines[0];
            l.fragments.last().unwrap().origin.y - l.baseline
        };

        for (parent, child, want) in [
            ("", "alignment-baseline:text-top", -6.4),
            ("", "alignment-baseline:text-before-edge", -6.4),
            ("", "alignment-baseline:text-bottom", 1.6),
            ("", "alignment-baseline:text-after-edge", 1.6),
            ("dominant-baseline:text-top", "", -6.4),
            ("dominant-baseline:text-before-edge", "", -6.4),
            ("dominant-baseline:text-bottom", "", 1.6),
            ("dominant-baseline:text-after-edge", "", 1.6),
        ] {
            let got = offset(parent, child);
            assert!(
                approx(got, want),
                "{parent} {child}: got {got}, want {want}"
            );
        }
    }

    #[test]
    fn alignment_baseline_is_not_inherited_and_line_stays_finite() {
        let mut d = Doc::new();
        let (_, body) = d.html_body();
        let p = d.el(body, "p", block());
        for i in 0..500 {
            let ab = [
                AB::Baseline,
                AB::TextTop,
                AB::TextBottom,
                AB::Middle,
                AB::Hanging,
                AB::Ideographic,
            ][i % 6];
            let s = span_style(ab, DB::Auto, 8.0 + (i % 5) as f32);
            let e = d.el(p, "span", s);
            d.text(e, "a");
        }
        let t = d.layout();
        assert_finite_box(get(&t, p));
    }
}

// ---------------------------------------------------------------- position: absolute | fixed

mod absolute {
    use super::*;
    use crate::Rect;

    const AUTO: LPA = LPA::Auto;

    fn px(v: f32) -> LPA {
        LPA::Px(v)
    }

    /// An out-of-flow box with the given offsets (top, right, bottom, left) and size.
    fn abs(
        position: Position,
        (top, right, bottom, left): (LPA, LPA, LPA, LPA),
        width: LPA,
        height: LPA,
    ) -> ComputedStyle {
        ComputedStyle {
            position,
            width,
            height,
            inset: Edges {
                top,
                right,
                bottom,
                left,
            },
            ..block()
        }
    }

    fn absolute(offsets: (LPA, LPA, LPA, LPA), width: LPA, height: LPA) -> ComputedStyle {
        abs(Position::Absolute, offsets, width, height)
    }

    /// A relatively positioned box of the given size (a containing block).
    fn container(width: f32, height: f32) -> ComputedStyle {
        ComputedStyle {
            position: Position::Relative,
            width: px(width),
            height: px(height),
            ..block()
        }
    }

    fn content(t: &LayoutTree, n: NodeId) -> Rect {
        get(t, n).dimensions.content
    }

    fn xywh(r: Rect) -> (f32, f32, f32, f32) {
        (r.x, r.y, r.width, r.height)
    }

    /// `<body>` with a 30 px spacer and a 200x100 container (at y = 30) holding one box.
    fn in_container(style: ComputedStyle) -> (LayoutTree, NodeId, NodeId) {
        let mut d = Doc::new();
        let (_, body) = d.html_body();
        d.el(body, "div", sized(30.0));
        let c = d.el(body, "div", container(200.0, 100.0));
        let a = d.el(c, "div", style);
        (d.layout(), c, a)
    }

    #[test]
    fn leaves_normal_flow() {
        let mut d = Doc::new();
        let (_, body) = d.html_body();
        d.el(body, "div", sized(10.0));
        let a = d.el(
            body,
            "div",
            absolute((px(50.0), AUTO, AUTO, px(5.0)), px(30.0), px(40.0)),
        );
        let c = d.el(body, "div", sized(10.0));
        let t = d.layout();
        assert_eq!(content(&t, c).y, 10.0, "the next sibling ignores the box");
        assert_eq!(content(&t, body).height, 20.0, "the parent ignores it too");
        assert_eq!(xywh(content(&t, a)), (5.0, 50.0, 30.0, 40.0));
    }

    #[test]
    fn tree_order_keys_follow_the_document_not_the_layout_order() {
        let mut d = Doc::new();
        let (html, body) = d.html_body();
        let w = d.el(body, "div", container(50.0, 50.0));
        let a = d.el(
            w,
            "div",
            absolute((px(0.0), AUTO, AUTO, px(0.0)), px(10.0), px(10.0)),
        );
        let r = d.el(w, "div", container(10.0, 10.0));
        let inner = d.el(
            r,
            "div",
            absolute((px(0.0), AUTO, AUTO, px(0.0)), px(5.0), px(5.0)),
        );
        let last = d.el(w, "div", container(10.0, 10.0));
        let t = d.layout();
        let key = |n| get(&t, n).order.key;
        // Layout puts `a` after `r` among the container's children; the keys keep the document order.
        let kids = &get(&t, w).children;
        assert_eq!(kids.iter().position(|c| c.node == Some(a)), Some(2));
        assert!(key(html) < key(body) && key(body) < key(w) && key(w) < key(a));
        assert!(key(a) < key(r) && key(r) < key(inner) && key(inner) < key(last));
        assert!(key(a) > 0);
    }

    #[test]
    fn without_positioned_ancestor_uses_the_initial_containing_block() {
        let mut d = Doc::new();
        let (_, body) = d.html_body();
        let wrap = d.el(
            body,
            "div",
            ComputedStyle {
                padding: Edges {
                    top: LP::Px(40.0),
                    right: LP::Px(0.0),
                    bottom: LP::Px(0.0),
                    left: LP::Px(40.0),
                },
                ..sized(10.0)
            },
        );
        let a = d.el(
            wrap,
            "div",
            absolute((AUTO, px(10.0), px(20.0), px(30.0)), AUTO, AUTO),
        );
        let t = d.layout();
        // 800x600 viewport: left 30, right 10 -> width 760; bottom 20 with an auto height of 0.
        assert_eq!(xywh(content(&t, a)), (30.0, 580.0, 760.0, 0.0));
    }

    #[test]
    fn containing_block_is_the_padding_box_of_the_nearest_positioned_ancestor() {
        let mut d = Doc::new();
        let (_, body) = d.html_body();
        d.el(body, "div", sized(30.0));
        let c = d.el(
            body,
            "div",
            ComputedStyle {
                border_width: Edges {
                    top: 4.0,
                    right: 4.0,
                    bottom: 4.0,
                    left: 4.0,
                },
                border_style: Edges {
                    top: lode_css::BorderStyle::Solid,
                    right: lode_css::BorderStyle::Solid,
                    bottom: lode_css::BorderStyle::Solid,
                    left: lode_css::BorderStyle::Solid,
                },
                padding: Edges {
                    top: LP::Px(6.0),
                    right: LP::Px(6.0),
                    bottom: LP::Px(6.0),
                    left: LP::Px(6.0),
                },
                ..container(100.0, 50.0)
            },
        );
        // A non-positioned box in between does not matter.
        let mid = d.el(c, "div", sized(5.0));
        let a = d.el(
            mid,
            "div",
            absolute((px(1.0), px(2.0), AUTO, px(3.0)), AUTO, px(7.0)),
        );
        let t = d.layout();
        let cb = get(&t, c).dimensions.padding_box();
        assert_eq!(xywh(cb), (4.0, 34.0, 112.0, 62.0));
        // left 3, right 2 against the 112 px wide padding box.
        assert_eq!(xywh(content(&t, a)), (7.0, 35.0, 107.0, 7.0));
        // Attached to the containing block, not to the box in between.
        assert!(get(&t, c).children.iter().any(|b| b.node == Some(a)));
        assert!(get(&t, mid).children.is_empty());
    }

    #[test]
    fn nested_positioned_ancestors_use_the_nearest() {
        let mut d = Doc::new();
        let (_, body) = d.html_body();
        let outer = d.el(body, "div", container(300.0, 200.0));
        d.el(outer, "div", sized(20.0));
        let inner = d.el(
            outer,
            "div",
            absolute((px(50.0), AUTO, AUTO, px(60.0)), px(100.0), px(80.0)),
        );
        let deep = d.el(
            inner,
            "div",
            absolute((px(5.0), AUTO, AUTO, px(6.0)), px(10.0), px(10.0)),
        );
        let far = d.el(
            inner,
            "div",
            absolute((AUTO, px(0.0), px(0.0), AUTO), px(10.0), px(10.0)),
        );
        let t = d.layout();
        assert_eq!(xywh(content(&t, inner)), (60.0, 50.0, 100.0, 80.0));
        assert_eq!(xywh(content(&t, deep)), (66.0, 55.0, 10.0, 10.0));
        assert_eq!(xywh(content(&t, far)), (150.0, 120.0, 10.0, 10.0));
    }

    #[test]
    fn horizontal_equations() {
        // left + right, auto width: stretches.
        let (t, _, a) = in_container(absolute((px(0.0), px(20.0), AUTO, px(10.0)), AUTO, px(5.0)));
        assert_eq!(xywh(content(&t, a)), (10.0, 30.0, 170.0, 5.0));
        // left + width.
        let (t, _, a) = in_container(absolute((px(0.0), AUTO, AUTO, px(10.0)), px(50.0), px(5.0)));
        assert_eq!(content(&t, a).x, 10.0);
        // right + width: left is solved.
        let (t, _, a) = in_container(absolute((px(0.0), px(10.0), AUTO, AUTO), px(50.0), px(5.0)));
        assert_eq!(content(&t, a).x, 140.0);
        // left only, width auto, no content: shrink-to-fit is 0.
        let (t, _, a) = in_container(absolute((px(0.0), AUTO, AUTO, px(10.0)), AUTO, px(5.0)));
        assert_eq!(xywh(content(&t, a)), (10.0, 30.0, 0.0, 5.0));
        // percentages resolve against the containing block's width / height.
        let (t, _, a) = in_container(absolute(
            (LPA::Percent(10.0), AUTO, AUTO, LPA::Percent(25.0)),
            LPA::Percent(50.0),
            LPA::Percent(20.0),
        ));
        assert_eq!(xywh(content(&t, a)), (50.0, 40.0, 100.0, 20.0));
    }

    #[test]
    fn auto_margins_center_a_fully_constrained_box() {
        let mut s = absolute((px(0.0), px(0.0), px(0.0), px(0.0)), px(100.0), px(40.0));
        s.margin = Edges {
            top: LPA::Auto,
            right: LPA::Auto,
            bottom: LPA::Auto,
            left: LPA::Auto,
        };
        let (t, _, a) = in_container(s);
        // 200x100 container: (200-100)/2 and (100-40)/2.
        assert_eq!(xywh(content(&t, a)), (50.0, 60.0, 100.0, 40.0));
        assert_eq!(get(&t, a).dimensions.margin.left, 50.0);
        assert_eq!(get(&t, a).dimensions.margin.top, 30.0);
    }

    #[test]
    fn one_auto_margin_absorbs_and_over_constrained_ignores_right() {
        let mut s = absolute((px(0.0), px(10.0), AUTO, px(10.0)), px(100.0), px(5.0));
        s.margin.left = LPA::Auto;
        let (t, _, a) = in_container(s);
        // 200 = 10 + ml + 100 + 10: ml = 80.
        assert_eq!(content(&t, a).x, 90.0);
        let mut s = absolute((px(0.0), px(10.0), AUTO, px(10.0)), px(100.0), px(5.0));
        s.margin.left = px(3.0);
        s.margin.right = px(4.0);
        let (t, _, a) = in_container(s);
        let d = get(&t, a).dimensions;
        assert_eq!((d.content.x, d.margin.right), (13.0, 4.0));
    }

    #[test]
    fn shrink_to_fit_width_follows_the_content() {
        let mut d = Doc::new();
        let (_, body) = d.html_body();
        let c = d.el(body, "div", container(200.0, 100.0));
        let a = d.el(
            c,
            "div",
            absolute((px(0.0), AUTO, AUTO, px(10.0)), AUTO, AUTO),
        );
        d.text(a, "aaaa bbbbbb");
        let t = d.layout();
        // Max-content: 11 chars (8 px each in the fake font) = 88 fits in 190.
        assert_eq!(content(&t, a).width, 88.0);
        assert_eq!(get(&t, a).lines.len(), 1);

        // Right-anchored: left is solved from the shrunk width.
        let mut d = Doc::new();
        let (_, body) = d.html_body();
        let c = d.el(body, "div", container(200.0, 100.0));
        let a = d.el(
            c,
            "div",
            absolute((px(0.0), px(10.0), AUTO, AUTO), AUTO, AUTO),
        );
        d.text(a, "aaaa bbbbbb");
        let t = d.layout();
        assert_eq!((content(&t, a).x, content(&t, a).width), (102.0, 88.0));

        // Not enough room: the available width, but not below min-content.
        let mut d = Doc::new();
        let (_, body) = d.html_body();
        let c = d.el(body, "div", container(60.0, 100.0));
        let a = d.el(
            c,
            "div",
            absolute((px(0.0), AUTO, AUTO, px(0.0)), AUTO, AUTO),
        );
        d.text(a, "aaaa bbbbbb");
        let t = d.layout();
        assert_eq!(content(&t, a).width, 60.0);
        assert_eq!(get(&t, a).lines.len(), 2);
    }

    #[test]
    fn min_and_max_width_apply() {
        let mut s = absolute((px(0.0), px(0.0), AUTO, px(0.0)), AUTO, px(5.0));
        s.max_width = px(120.0);
        let (t, _, a) = in_container(s);
        assert_eq!(content(&t, a).width, 120.0);
        let mut s = absolute((px(0.0), AUTO, AUTO, px(0.0)), px(10.0), px(5.0));
        s.min_width = px(40.0);
        let (t, _, a) = in_container(s);
        assert_eq!(content(&t, a).width, 40.0);
    }

    #[test]
    fn vertical_equations() {
        // top + bottom, auto height: stretches.
        let (t, _, a) = in_container(absolute((px(10.0), AUTO, px(20.0), px(0.0)), px(5.0), AUTO));
        assert_eq!(xywh(content(&t, a)), (0.0, 40.0, 5.0, 70.0));
        // bottom + height: top is solved.
        let (t, _, a) = in_container(absolute((AUTO, AUTO, px(10.0), px(0.0)), px(5.0), px(30.0)));
        assert_eq!(content(&t, a).y, 30.0 + 100.0 - 10.0 - 30.0);
        // top + height.
        let (t, _, a) = in_container(absolute((px(15.0), AUTO, AUTO, px(0.0)), px(5.0), px(30.0)));
        assert_eq!(content(&t, a).y, 45.0);
        // percentage height of the containing block.
        let (t, _, a) = in_container(absolute(
            (px(0.0), AUTO, AUTO, px(0.0)),
            px(5.0),
            LPA::Percent(50.0),
        ));
        assert_eq!(content(&t, a).height, 50.0);
    }

    #[test]
    fn bottom_with_auto_height_uses_the_content_height() {
        let mut d = Doc::new();
        let (_, body) = d.html_body();
        d.el(body, "div", sized(30.0));
        let c = d.el(body, "div", container(200.0, 100.0));
        let a = d.el(
            c,
            "div",
            absolute((AUTO, AUTO, px(10.0), px(0.0)), px(50.0), AUTO),
        );
        let inner = d.el(a, "div", sized(25.0));
        let t = d.layout();
        // Content height 25: top = 30 + 100 - 10 - 25.
        assert_eq!(xywh(content(&t, a)), (0.0, 95.0, 50.0, 25.0));
        assert_eq!(content(&t, inner).y, 95.0, "the content moved with the box");
    }

    #[test]
    fn static_position_when_offsets_are_auto() {
        let mut d = Doc::new();
        let (_, body) = d.html_body();
        let p = d.el(
            body,
            "div",
            ComputedStyle {
                padding: Edges {
                    top: LP::Px(0.0),
                    right: LP::Px(0.0),
                    bottom: LP::Px(0.0),
                    left: LP::Px(7.0),
                },
                ..block()
            },
        );
        d.el(p, "div", sized(10.0));
        let a = d.el(
            p,
            "div",
            absolute((AUTO, AUTO, AUTO, AUTO), px(20.0), px(5.0)),
        );
        let c = d.el(p, "div", sized(10.0));
        // Only `top` set: the horizontal static position still applies.
        let b = d.el(
            p,
            "div",
            absolute((px(100.0), AUTO, AUTO, AUTO), px(20.0), px(5.0)),
        );
        let t = d.layout();
        assert_eq!(xywh(content(&t, a)), (7.0, 10.0, 20.0, 5.0));
        assert_eq!(content(&t, c).y, 10.0);
        assert_eq!(content(&t, b).x, 7.0);
        assert_eq!(content(&t, b).y, 100.0);
        // Everything auto: shrink-to-fit from the static position.
        let mut d = Doc::new();
        let (_, body) = d.html_body();
        d.el(body, "div", sized(12.0));
        let a = d.el(
            body,
            "div",
            absolute((AUTO, AUTO, AUTO, AUTO), AUTO, px(5.0)),
        );
        d.text(a, "abc");
        let t = d.layout();
        assert_eq!(xywh(content(&t, a)), (0.0, 12.0, 24.0, 5.0));
    }

    #[test]
    fn out_of_flow_box_among_inline_content_does_not_split_the_line() {
        let mut d = Doc::new();
        let (_, body) = d.html_body();
        let p = d.el(body, "div", block());
        d.text(p, "ab");
        let a = d.el(
            p,
            "div",
            absolute((AUTO, AUTO, AUTO, AUTO), px(5.0), px(5.0)),
        );
        d.text(p, "cd");
        let t = d.layout();
        let pb = get(&t, p);
        assert_eq!(line_texts(pb), ["abcd"]);
        // Static position: below the lines.
        assert_eq!(
            content(&t, a).y,
            pb.lines[0].rect.y + pb.lines[0].rect.height
        );
    }

    #[test]
    fn static_position_follows_the_balanced_lines() {
        let mut d = Doc::new();
        let (_, body) = d.html_body();
        // 10 px text: every character advances 5 px, so "aaaa bbbb cccc" is exactly 70 px.
        let p = d.el(
            body,
            "div",
            ComputedStyle {
                width: px(70.0),
                font_size: 10.0,
                text_wrap_style: lode_css::TextWrapStyle::Balance,
                ..block()
            },
        );
        d.text(p, "aaaa bbbb cccc ");
        // An originally inline-level box: its static position is the pen on its line.
        let a = d.el(
            p,
            "div",
            ComputedStyle {
                position: Position::Absolute,
                inline_origin: true,
                ..block()
            },
        );
        d.text(p, "dddd");
        let t = d.layout();
        let pb = get(&t, p);
        // Without balancing the first line would hold three words and the marker would sit on
        // it; balancing evens the lines out and the marker moves to the second.
        assert_eq!(line_texts(pb), ["aaaa bbbb", "cccc dddd"]);
        let second = &pb.lines[1];
        assert_eq!(content(&t, a).y, second.rect.y);
        assert_eq!(content(&t, a).x, 25.0);
    }

    #[test]
    fn inline_level_box_with_absolute_position_is_out_of_flow() {
        let mut d = Doc::new();
        let (_, body) = d.html_body();
        let p = d.el(body, "div", block());
        d.text(p, "ab");
        // The cascade blockifies `display: inline` boxes that are positioned.
        let a = d.el(
            p,
            "span",
            absolute((px(3.0), AUTO, AUTO, px(4.0)), px(9.0), px(9.0)),
        );
        d.text(p, "cd");
        let t = d.layout();
        assert_eq!(line_texts(get(&t, p)), ["abcd"]);
        assert_eq!(xywh(content(&t, a)), (4.0, 3.0, 9.0, 9.0));
    }

    #[test]
    fn fixed_uses_the_initial_containing_block() {
        let (t, c, a) = in_container(abs(
            Position::Fixed,
            (px(10.0), px(20.0), AUTO, AUTO),
            px(50.0),
            px(5.0),
        ));
        // Not the 200x100 container at y = 30: the 800x600 viewport.
        assert_eq!(xywh(content(&t, a)), (730.0, 10.0, 50.0, 5.0));
        assert!(!get(&t, c).children.iter().any(|b| b.node == Some(a)));
        let (t, _, a) = in_container(abs(
            Position::Fixed,
            (AUTO, AUTO, px(0.0), px(0.0)),
            px(50.0),
            px(5.0),
        ));
        assert_eq!(content(&t, a).y, 595.0);
    }

    #[test]
    fn out_of_flow_children_of_a_fixed_box_use_it_as_containing_block() {
        let mut d = Doc::new();
        let (_, body) = d.html_body();
        let f = d.el(
            body,
            "div",
            abs(
                Position::Fixed,
                (px(100.0), AUTO, AUTO, px(100.0)),
                px(50.0),
                px(50.0),
            ),
        );
        let a = d.el(
            f,
            "div",
            absolute((px(1.0), AUTO, AUTO, px(2.0)), px(5.0), px(5.0)),
        );
        let t = d.layout();
        assert_eq!(xywh(content(&t, a)), (102.0, 101.0, 5.0, 5.0));
        assert!(get(&t, f).children.iter().any(|b| b.node == Some(a)));
    }

    #[test]
    fn moves_with_a_relatively_offset_containing_block() {
        let mut d = Doc::new();
        let (_, body) = d.html_body();
        let mut cs = container(100.0, 100.0);
        cs.inset.top = px(10.0);
        cs.inset.left = px(20.0);
        let c = d.el(body, "div", cs);
        let a = d.el(
            c,
            "div",
            absolute((px(1.0), AUTO, AUTO, px(2.0)), px(5.0), px(5.0)),
        );
        let t = d.layout();
        assert_eq!(xywh(content(&t, c)), (20.0, 10.0, 100.0, 100.0));
        assert_eq!(xywh(content(&t, a)), (22.0, 11.0, 5.0, 5.0));
    }

    #[test]
    fn empty_positioned_box_still_contains_its_children() {
        let mut d = Doc::new();
        let (_, body) = d.html_body();
        d.el(body, "div", sized(10.0));
        let c = d.el(
            body,
            "div",
            ComputedStyle {
                position: Position::Relative,
                ..block()
            },
        );
        let a = d.el(
            c,
            "div",
            absolute((px(2.0), AUTO, AUTO, px(3.0)), px(5.0), px(5.0)),
        );
        let t = d.layout();
        assert_eq!(xywh(content(&t, a)), (3.0, 12.0, 5.0, 5.0));
    }

    #[test]
    fn a_positioned_inline_block_contains_its_out_of_flow_children() {
        let mut d = Doc::new();
        let (_, body) = d.html_body();
        let p = d.el(body, "div", block());
        let ib = d.el(
            p,
            "span",
            ComputedStyle {
                display: Display::InlineBlock,
                position: Position::Relative,
                width: px(50.0),
                height: px(20.0),
                ..ComputedStyle::default()
            },
        );
        let a = d.el(
            ib,
            "div",
            absolute((px(1.0), AUTO, AUTO, px(2.0)), px(5.0), px(5.0)),
        );
        let t = d.layout();
        let line = &get(&t, p).lines[0];
        let ibb = line.atomics[0].layout.dimensions.content;
        let ab = &line.atomics[0].layout.children[0];
        assert_eq!(ab.node, Some(a));
        assert_eq!(
            xywh(ab.dimensions.content),
            (ibb.x + 2.0, ibb.y + 1.0, 5.0, 5.0),
            "placed with the inline-block"
        );
    }

    #[test]
    fn positioned_descendants_paint_after_in_flow_content() {
        let mut d = Doc::new();
        let (_, body) = d.html_body();
        let c = d.el(body, "div", container(100.0, 100.0));
        let a = d.el(
            c,
            "div",
            absolute((px(0.0), AUTO, AUTO, px(0.0)), px(5.0), px(5.0)),
        );
        let later = d.el(c, "div", sized(10.0));
        let t = d.layout();
        let kids: Vec<_> = get(&t, c).children.iter().map(|b| b.node).collect();
        assert_eq!(kids, [Some(later), Some(a)]);
    }

    #[test]
    fn the_number_of_out_of_flow_boxes_is_capped() {
        let mut d = Doc::new();
        let (_, body) = d.html_body();
        let c = d.el(body, "div", container(100.0, 100.0));
        for _ in 0..crate::block::MAX_ABS_BOXES + 50 {
            d.el(
                c,
                "div",
                absolute((px(0.0), AUTO, AUTO, px(0.0)), px(1.0), px(1.0)),
            );
        }
        let t = d.layout();
        assert_eq!(get(&t, c).children.len(), crate::block::MAX_ABS_BOXES);
    }

    #[test]
    fn deeply_nested_out_of_flow_boxes_do_not_panic() {
        let mut d = Doc::new();
        let (_, body) = d.html_body();
        let mut parent = body;
        for _ in 0..200 {
            parent = d.el(
                parent,
                "div",
                absolute((px(1.0), AUTO, AUTO, px(1.0)), AUTO, AUTO),
            );
        }
        d.text(parent, "x");
        let t = d.layout();
        assert!(t.root.is_some());
    }

    #[test]
    fn hostile_values_stay_finite() {
        let big = px(f32::MAX);
        let (t, _, a) = in_container(absolute(
            (big.clone(), big.clone(), big.clone(), big.clone()),
            big.clone(),
            big,
        ));
        let r = content(&t, a);
        assert!(r.x.is_finite() && r.y.is_finite() && r.width.is_finite() && r.height.is_finite());
        let nan = px(f32::NAN);
        let (t, _, a) = in_container(absolute(
            (nan.clone(), nan.clone(), nan.clone(), nan.clone()),
            nan.clone(),
            nan,
        ));
        let r = content(&t, a);
        assert!(r.x.is_finite() && r.y.is_finite() && r.width.is_finite() && r.height.is_finite());
    }
}

// ---------------------------------------------------------------- flexbox

mod flex_tests {
    use super::*;
    use crate::Rect;
    use lode_css::{AlignItems, FlexBasis, FlexDirection, JustifyContent};

    fn fx(f: impl FnOnce(&mut ComputedStyle)) -> ComputedStyle {
        let mut s = ComputedStyle {
            display: Display::Flex,
            ..ComputedStyle::default()
        };
        f(&mut s);
        s
    }

    fn it(f: impl FnOnce(&mut ComputedStyle)) -> ComputedStyle {
        let mut s = block();
        f(&mut s);
        s
    }

    /// A block of `w` x `h` px.
    fn item(w: f32, h: f32) -> ComputedStyle {
        it(|s| {
            s.width = LPA::Px(w);
            s.height = LPA::Px(h);
        })
    }

    fn bb(t: &LayoutTree, n: NodeId) -> Rect {
        get_any(t, n).dimensions.border_box()
    }

    fn xs(t: &LayoutTree, ns: &[NodeId]) -> Vec<f32> {
        ns.iter().map(|&n| bb(t, n).x).collect()
    }

    fn ws(t: &LayoutTree, ns: &[NodeId]) -> Vec<f32> {
        ns.iter().map(|&n| bb(t, n).width).collect()
    }

    fn near_all(got: &[f32], want: &[f32]) {
        assert_eq!(got.len(), want.len(), "{got:?} vs {want:?}");
        for (g, w) in got.iter().zip(want) {
            assert!(approx(*g, *w), "{got:?} vs {want:?}");
        }
    }

    /// A flex container in the body with items styled by `styles`; returns the item nodes.
    fn row_of(container: ComputedStyle, styles: Vec<ComputedStyle>) -> (Doc, NodeId, Vec<NodeId>) {
        let mut d = Doc::new();
        let (_, body) = d.html_body();
        let c = d.el(body, "div", container);
        let items = styles.into_iter().map(|s| d.el(c, "div", s)).collect();
        (d, c, items)
    }

    #[test]
    fn display_flex_makes_a_row_of_items() {
        let (d, c, n) = row_of(fx(|_| {}), vec![item(100.0, 30.0), item(50.0, 10.0)]);
        let t = d.layout();
        near_all(&xs(&t, &n), &[0.0, 100.0]);
        // align-items: stretch only stretches auto heights; the line is the tallest item.
        assert_eq!(bb(&t, n[0]).height, 30.0);
        assert_eq!(bb(&t, n[1]).height, 10.0);
        assert_eq!(bb(&t, c).height, 30.0);
        assert_eq!(bb(&t, c).width, 800.0);
    }

    #[test]
    fn flex_grow_distributes_free_space_by_factor() {
        let g = |f: f32| {
            item(100.0, 10.0).tap(|s| {
                s.flex_grow = f;
            })
        };
        let (d, _, n) = row_of(fx(|_| {}), vec![g(1.0), g(3.0)]);
        let t = d.layout();
        near_all(&ws(&t, &n), &[250.0, 550.0]);
        near_all(&xs(&t, &n), &[0.0, 250.0]);
    }

    #[test]
    fn fractional_grow_factors_below_one_leave_free_space() {
        let g = |f: f32| item(100.0, 10.0).tap(|s| s.flex_grow = f);
        let (d, _, n) = row_of(fx(|_| {}), vec![g(0.25), g(0.25)]);
        let t = d.layout();
        // Free space 600, sum of factors 0.5: only half of it is distributed.
        near_all(&ws(&t, &n), &[250.0, 250.0]);
    }

    #[test]
    fn flex_one_shorthand_shares_equal_thirds() {
        let third = || {
            it(|s| {
                s.flex_grow = 1.0;
                s.flex_shrink = 1.0;
                s.flex_basis = FlexBasis::Size(LP::Percent(0.0));
            })
        };
        let (d, _, n) = row_of(
            fx(|s| s.height = LPA::Px(50.0)),
            vec![third(), third(), third()],
        );
        let t = d.layout();
        let w = 800.0 / 3.0;
        near_all(&ws(&t, &n), &[w, w, w]);
        near_all(&xs(&t, &n), &[0.0, w, 2.0 * w]);
        // Auto-height items stretch to the container.
        assert_eq!(bb(&t, n[0]).height, 50.0);
    }

    #[test]
    fn flex_shrink_is_weighted_by_base_size() {
        let (d, _, n) = row_of(
            fx(|s| s.width = LPA::Px(200.0)),
            vec![item(300.0, 10.0), item(100.0, 10.0)],
        );
        let t = d.layout();
        near_all(&ws(&t, &n), &[150.0, 50.0]);
        near_all(&xs(&t, &n), &[0.0, 150.0]);
    }

    #[test]
    fn flex_shrink_zero_items_keep_their_size() {
        let rigid = item(100.0, 10.0).tap(|s| s.flex_shrink = 0.0);
        let (d, _, n) = row_of(
            fx(|s| s.width = LPA::Px(150.0)),
            vec![rigid, item(100.0, 10.0)],
        );
        let t = d.layout();
        near_all(&ws(&t, &n), &[100.0, 50.0]);
    }

    #[test]
    fn flex_basis_replaces_width_and_content() {
        let wide = item(100.0, 10.0).tap(|s| s.flex_basis = FlexBasis::Size(LP::Px(200.0)));
        let pct = item(100.0, 10.0).tap(|s| s.flex_basis = FlexBasis::Size(LP::Percent(25.0)));
        let (d, _, n) = row_of(fx(|_| {}), vec![wide, pct]);
        let t = d.layout();
        near_all(&ws(&t, &n), &[200.0, 200.0]);

        // `content` ignores the width and uses the max-content size; `auto` uses the width.
        let mut d = Doc::new();
        let (_, body) = d.html_body();
        let c = d.el(body, "div", fx(|_| {}));
        let a = d.el(
            c,
            "div",
            it(|s| {
                s.width = LPA::Px(300.0);
                s.flex_basis = FlexBasis::Content;
                s.flex_shrink = 0.0;
            }),
        );
        d.text(a, "abcd");
        let b = d.el(c, "div", it(|s| s.width = LPA::Px(300.0)));
        let t = d.layout();
        near_all(&ws(&t, &[a, b]), &[32.0, 300.0]);
    }

    #[test]
    fn auto_basis_without_width_is_the_max_content_width() {
        let mut d = Doc::new();
        let (_, body) = d.html_body();
        let c = d.el(body, "div", fx(|_| {}));
        let a = d.el(c, "div", block());
        d.text(a, "hello world");
        let b = d.el(c, "div", block());
        d.text(b, "xy");
        let t = d.layout();
        near_all(&ws(&t, &[a, b]), &[88.0, 16.0]);
        near_all(&xs(&t, &[a, b]), &[0.0, 88.0]);
        assert!(approx(bb(&t, a).height, 19.2));
    }

    #[test]
    fn max_width_freezes_an_item_and_the_rest_grow() {
        let capped = it(|s| {
            s.flex_grow = 1.0;
            s.flex_basis = FlexBasis::Size(LP::Px(0.0));
            s.max_width = LPA::Px(150.0);
        });
        let free = it(|s| {
            s.flex_grow = 1.0;
            s.flex_basis = FlexBasis::Size(LP::Px(0.0));
        });
        let (d, _, n) = row_of(fx(|_| {}), vec![capped, free]);
        let t = d.layout();
        near_all(&ws(&t, &n), &[150.0, 650.0]);
    }

    #[test]
    fn min_width_freezes_a_shrinking_item() {
        let (d, _, n) = row_of(
            fx(|s| s.width = LPA::Px(300.0)),
            vec![
                item(200.0, 10.0).tap(|s| s.min_width = LPA::Px(180.0)),
                item(200.0, 10.0),
            ],
        );
        let t = d.layout();
        near_all(&ws(&t, &n), &[180.0, 120.0]);
    }

    #[test]
    fn min_wins_over_max() {
        let (d, _, n) = row_of(
            fx(|_| {}),
            vec![item(100.0, 10.0).tap(|s| {
                s.flex_grow = 1.0;
                s.max_width = LPA::Px(50.0);
                s.min_width = LPA::Px(120.0);
            })],
        );
        let t = d.layout();
        near_all(&ws(&t, &n), &[120.0]);
    }

    #[test]
    fn automatic_minimum_size_stops_shrinking_at_the_min_content_width() {
        let build = |tweak: fn(&mut ComputedStyle)| {
            let mut d = Doc::new();
            let (_, body) = d.html_body();
            let c = d.el(body, "div", fx(|s| s.width = LPA::Px(100.0)));
            let a = d.el(c, "div", it(tweak));
            d.text(a, "aaaaaaaaaa"); // 80 px, no break opportunity
            let b = d.el(c, "div", it(tweak));
            d.text(b, "bbbbbbbbbb");
            (d.layout(), [a, b])
        };
        let (t, n) = build(|_| {});
        near_all(&ws(&t, &n), &[80.0, 80.0]);
        near_all(&xs(&t, &n), &[0.0, 80.0]);
        // `min-width: 0` and a non-visible `overflow` lift the automatic minimum.
        let (t, n) = build(|s| s.min_width = LPA::Px(0.0));
        near_all(&ws(&t, &n), &[50.0, 50.0]);
        let (t, n) = build(|s| s.overflow_x = Overflow::Hidden);
        near_all(&ws(&t, &n), &[50.0, 50.0]);
        // A definite width smaller than the content wins over the content size.
        let (t, n) = build(|s| s.width = LPA::Px(40.0));
        near_all(&ws(&t, &n), &[40.0, 40.0]);
    }

    fn justified(j: JustifyContent, dir: FlexDirection, width: f32) -> Vec<f32> {
        let rigid = || item(100.0, 10.0).tap(|s| s.flex_shrink = 0.0);
        let (d, _, n) = row_of(
            fx(|s| {
                s.justify_content = j;
                s.flex_direction = dir;
                s.width = LPA::Px(width);
            }),
            vec![rigid(), rigid()],
        );
        xs(&d.layout(), &n)
    }

    #[test]
    fn justify_content_values() {
        use FlexDirection::Row;
        use JustifyContent::*;
        near_all(&justified(FlexStart, Row, 800.0), &[0.0, 100.0]);
        near_all(&justified(FlexEnd, Row, 800.0), &[600.0, 700.0]);
        near_all(&justified(Center, Row, 800.0), &[300.0, 400.0]);
        near_all(&justified(SpaceBetween, Row, 800.0), &[0.0, 700.0]);
        near_all(&justified(SpaceAround, Row, 800.0), &[150.0, 550.0]);
        near_all(&justified(SpaceEvenly, Row, 800.0), &[200.0, 500.0]);
        near_all(&justified(Start, Row, 800.0), &[0.0, 100.0]);
        near_all(&justified(End, Row, 800.0), &[600.0, 700.0]);
    }

    #[test]
    fn justify_content_in_row_reverse() {
        use FlexDirection::RowReverse;
        use JustifyContent::*;
        // The first item sits at the right end.
        near_all(&justified(FlexStart, RowReverse, 800.0), &[700.0, 600.0]);
        near_all(&justified(FlexEnd, RowReverse, 800.0), &[100.0, 0.0]);
        near_all(&justified(Center, RowReverse, 800.0), &[400.0, 300.0]);
        near_all(&justified(SpaceBetween, RowReverse, 800.0), &[700.0, 0.0]);
        // `start` / `end` are physical: left / right regardless of the direction.
        near_all(&justified(Start, RowReverse, 800.0), &[100.0, 0.0]);
        near_all(&justified(End, RowReverse, 800.0), &[700.0, 600.0]);
    }

    #[test]
    fn justify_content_with_negative_free_space() {
        use FlexDirection::Row;
        use JustifyContent::*;
        near_all(&justified(FlexStart, Row, 150.0), &[0.0, 100.0]);
        near_all(&justified(FlexEnd, Row, 150.0), &[-50.0, 50.0]);
        near_all(&justified(Center, Row, 150.0), &[-25.0, 75.0]);
        // Fallbacks (CSS Box Alignment 3 §5.3): space-between -> flex-start; space-around /
        // -evenly -> `safe center`, which overflows on the end side only.
        near_all(&justified(SpaceBetween, Row, 150.0), &[0.0, 100.0]);
        near_all(&justified(SpaceAround, Row, 150.0), &[0.0, 100.0]);
        near_all(&justified(SpaceEvenly, Row, 150.0), &[0.0, 100.0]);
    }

    #[test]
    fn single_item_justification_fallbacks() {
        let one = |j| {
            let (d, _, n) = row_of(fx(|s| s.justify_content = j), vec![item(100.0, 10.0)]);
            xs(&d.layout(), &n)
        };
        near_all(&one(JustifyContent::SpaceBetween), &[0.0]);
        near_all(&one(JustifyContent::SpaceAround), &[350.0]);
        near_all(&one(JustifyContent::SpaceEvenly), &[350.0]);
    }

    fn aligned(a: AlignItems) -> Vec<(f32, f32)> {
        let (d, _, n) = row_of(
            fx(|s| {
                s.align_items = a;
                s.height = LPA::Px(100.0);
            }),
            vec![it(|s| s.width = LPA::Px(50.0)), item(50.0, 20.0)],
        );
        let t = d.layout();
        n.iter().map(|&i| (bb(&t, i).y, bb(&t, i).height)).collect()
    }

    #[test]
    fn align_items_values() {
        // (y, height) of an auto-height item and of a 20px item in a 100px line.
        assert_eq!(aligned(AlignItems::Stretch), [(0.0, 100.0), (0.0, 20.0)]);
        assert_eq!(aligned(AlignItems::FlexStart), [(0.0, 0.0), (0.0, 20.0)]);
        assert_eq!(aligned(AlignItems::Start), [(0.0, 0.0), (0.0, 20.0)]);
        assert_eq!(aligned(AlignItems::FlexEnd), [(100.0, 0.0), (80.0, 20.0)]);
        assert_eq!(aligned(AlignItems::End), [(100.0, 0.0), (80.0, 20.0)]);
        assert_eq!(aligned(AlignItems::Center), [(50.0, 0.0), (40.0, 20.0)]);
        // A flex container has no placement direction of its own: `flow-start` / `flow-end`
        // act as `start` / `end`.
        assert_eq!(aligned(AlignItems::FlowStart), aligned(AlignItems::Start));
        assert_eq!(aligned(AlignItems::FlowEnd), aligned(AlignItems::End));
    }

    #[test]
    fn align_self_overrides_align_items() {
        let (d, _, n) = row_of(
            fx(|s| {
                s.align_items = AlignItems::Center;
                s.height = LPA::Px(100.0);
            }),
            vec![
                item(10.0, 20.0).tap(|s| s.align_self = Some(AlignItems::FlexEnd)),
                item(10.0, 20.0),
                item(10.0, 20.0).tap(|s| s.align_self = Some(AlignItems::FlexStart)),
            ],
        );
        let t = d.layout();
        let ys: Vec<f32> = n.iter().map(|&i| bb(&t, i).y).collect();
        near_all(&ys, &[80.0, 40.0, 0.0]);
    }

    #[test]
    fn stretch_respects_margins_and_max_height() {
        let (d, _, n) = row_of(
            fx(|s| s.height = LPA::Px(100.0)),
            vec![
                it(|s| {
                    s.width = LPA::Px(10.0);
                    s.margin = Edges {
                        top: LPA::Px(10.0),
                        bottom: LPA::Px(5.0),
                        ..Edges::all(LPA::Px(0.0))
                    };
                }),
                it(|s| {
                    s.width = LPA::Px(10.0);
                    s.max_height = LPA::Px(60.0);
                }),
            ],
        );
        let t = d.layout();
        assert_eq!((bb(&t, n[0]).y, bb(&t, n[0]).height), (10.0, 85.0));
        assert_eq!(bb(&t, n[1]).height, 60.0);
    }

    #[test]
    fn baseline_alignment_lines_up_first_baselines() {
        let mut d = Doc::new();
        let (_, body) = d.html_body();
        let c = d.el(body, "div", fx(|s| s.align_items = AlignItems::Baseline));
        let a = d.el(c, "div", block());
        d.text(a, "a");
        let b = d.el(
            c,
            "div",
            it(|s| {
                s.font_size = 32.0;
            }),
        );
        d.text(b, "b");
        let t = d.layout();
        let (ba, bbx) = (get(&t, a), get(&t, b));
        assert!(approx(ba.lines[0].baseline, bbx.lines[0].baseline));
        // Baseline offsets: 14.4 (16px) and 28.8 (32px); below: 4.8 and 9.6.
        assert!(approx(ba.dimensions.border_box().y, 14.4));
        assert!(approx(bbx.dimensions.border_box().y, 0.0));
        assert!(approx(get(&t, c).dimensions.content.height, 38.4));
        // The container's own baseline is the first item's (aligned) baseline.
        assert!(approx(bbx.lines[0].baseline, 28.8));
    }

    #[test]
    fn column_baseline_text_falls_back_to_self_start() {
        let (mut d, _, n) = row_of(
            fx(|s| {
                s.flex_direction = FlexDirection::Column;
                s.align_items = AlignItems::Baseline;
            }),
            vec![item(30.0, 20.0), item(50.0, 20.0)],
        );
        for &id in &n {
            d.text(id, "x");
        }
        near_all(&xs(&d.layout(), &n), &[0.0, 0.0]);
    }

    #[test]
    fn column_baseline_aligns_the_line_under_edges() {
        // In a column the cross axis is the inline axis. A horizontal-writing item has no
        // baseline there, so one is synthesized from its border edges with an axis-compatible
        // writing mode (Box Alignment 3 §9.1): `vertical-lr` for `ltr` (the line-under edge is
        // the right one), `vertical-rl` for `rtl` (the left one).
        let (d, _, n) = row_of(
            fx(|s| {
                s.flex_direction = FlexDirection::Column;
                s.align_items = AlignItems::Baseline;
            }),
            vec![item(30.0, 10.0), item(50.0, 10.0)],
        );
        let t = d.layout();
        // The first-baseline group falls back to the cross start (self-start): right edges
        // line up at x = 50.
        near_all(&xs(&t, &n), &[20.0, 0.0]);
        for &i in &n {
            assert!(approx(bb(&t, i).x + bb(&t, i).width, 50.0));
        }
        // `last baseline` uses the same synthesized edge, and its group falls back to the
        // cross end (self-end): right edges line up at the container's right edge.
        let (d, c, n) = row_of(
            fx(|s| {
                s.flex_direction = FlexDirection::Column;
                s.align_items = AlignItems::LastBaseline;
            }),
            vec![item(30.0, 10.0), item(50.0, 10.0)],
        );
        let t = d.layout();
        let right = bb(&t, c).x + bb(&t, c).width;
        near_all(&xs(&t, &n), &[right - 30.0, right - 50.0]);
        for &i in &n {
            assert!(approx(bb(&t, i).x + bb(&t, i).width, right));
        }
    }

    #[test]
    fn baseline_of_an_item_without_text_is_its_bottom_edge() {
        let mut d = Doc::new();
        let (_, body) = d.html_body();
        let c = d.el(body, "div", fx(|s| s.align_items = AlignItems::Baseline));
        let boxy = d.el(c, "div", item(10.0, 40.0));
        let text = d.el(c, "div", block());
        d.text(text, "t");
        let t = d.layout();
        // The box's baseline is its bottom (40), the text's is 14.4 below its top.
        assert!(approx(bb(&t, boxy).y, 0.0));
        assert!(approx(bb(&t, text).y, 40.0 - 14.4));
    }

    /// A block item whose content is one `x` per line, each line at the given font size.
    fn lines_item(
        d: &mut Doc,
        parent: NodeId,
        sizes: &[f32],
        align_self: Option<AlignItems>,
    ) -> (NodeId, Vec<NodeId>) {
        let item = d.el(parent, "div", it(|s| s.align_self = align_self));
        let lines = sizes
            .iter()
            .map(|&fs| {
                let line = d.el(item, "div", it(|s| s.font_size = fs));
                d.text(line, "x");
                line
            })
            .collect();
        (item, lines)
    }

    #[test]
    fn last_baseline_aligns_the_last_lines_in_a_row() {
        let mut d = Doc::new();
        let (_, body) = d.html_body();
        let c = d.el(
            body,
            "div",
            fx(|s| s.align_items = AlignItems::LastBaseline),
        );
        let (a, al) = lines_item(&mut d, c, &[16.0, 16.0], None);
        let (b, bl) = lines_item(&mut d, c, &[32.0, 32.0], None);
        let t = d.layout();
        let baseline = |n| get(&t, n).lines[0].baseline;
        // a is 38.4 tall with its last line baseline at 33.6; b is 76.8 tall with its last
        // line baseline at 67.2. The last baselines share the line's cross end (9.6 below).
        assert!(approx(baseline(al[0]), 48.0), "{}", baseline(al[0]));
        assert!(approx(baseline(bl[0]), 28.8), "{}", baseline(bl[0]));
        assert!(approx(baseline(al[1]), 67.2), "{}", baseline(al[1]));
        assert!(approx(baseline(al[1]), baseline(bl[1])));
        // The 32px item stays at the top; the smaller one moves down by 33.6 px.
        assert!(approx(bb(&t, b).y, 0.0));
        assert!(approx(bb(&t, a).y, 33.6), "{}", bb(&t, a).y);
        assert!(approx(bb(&t, c).height, 76.8), "{}", bb(&t, c).height);
    }

    #[test]
    fn align_self_last_baseline_is_a_separate_group() {
        // Container `align-items: baseline`: a (2 lines of 16 px) and b (1 line of 32 px)
        // share their first baselines at the cross start; c (3 lines of 16 px) and d (1 line
        // of 32 px) ask for `last baseline` and share their last baselines at the cross end.
        let mut d = Doc::new();
        let (_, body) = d.html_body();
        let c = d.el(body, "div", fx(|s| s.align_items = AlignItems::Baseline));
        let (a, al) = lines_item(&mut d, c, &[16.0, 16.0], None);
        let (b, bl) = lines_item(&mut d, c, &[32.0], None);
        let (last_c, cl) = lines_item(
            &mut d,
            c,
            &[16.0, 16.0, 16.0],
            Some(AlignItems::LastBaseline),
        );
        let (last_d, dl) = lines_item(&mut d, c, &[32.0], Some(AlignItems::LastBaseline));
        let t = d.layout();
        let baseline = |n| get(&t, n).lines[0].baseline;
        // First-baseline group at the line's cross start: shared baseline 28.8.
        assert!(approx(baseline(al[0]), 28.8) && approx(baseline(bl[0]), 28.8));
        assert!(approx(bb(&t, a).y, 14.4), "{}", bb(&t, a).y);
        assert!(approx(bb(&t, b).y, 0.0));
        // Last-baseline group at the line's cross end: shared last baseline 52.8.
        assert!(approx(baseline(cl[2]), 52.8), "{}", baseline(cl[2]));
        assert!(approx(baseline(cl[2]), baseline(dl[0])));
        assert!(approx(bb(&t, last_c).y, 0.0), "{}", bb(&t, last_c).y);
        assert!(approx(bb(&t, last_d).y, 24.0), "{}", bb(&t, last_d).y);
        // c's first line is not in the first-baseline group.
        assert!(approx(baseline(cl[0]), 14.4), "{}", baseline(cl[0]));
        // The line is as tall as the last-baseline group's extent above and below.
        assert!(approx(bb(&t, c).height, 62.4), "{}", bb(&t, c).height);
    }

    #[test]
    fn column_direction_stacks_and_grows_on_the_main_axis() {
        let (d, c, n) = row_of(
            fx(|s| {
                s.flex_direction = FlexDirection::Column;
                s.height = LPA::Px(300.0);
            }),
            vec![
                it(|s| s.height = LPA::Px(50.0)),
                it(|s| {
                    s.height = LPA::Px(50.0);
                    s.flex_grow = 1.0;
                }),
                it(|s| s.height = LPA::Px(50.0)),
            ],
        );
        let t = d.layout();
        let ys: Vec<f32> = n.iter().map(|&i| bb(&t, i).y).collect();
        let hs: Vec<f32> = n.iter().map(|&i| bb(&t, i).height).collect();
        near_all(&ys, &[0.0, 50.0, 250.0]);
        near_all(&hs, &[50.0, 200.0, 50.0]);
        // Stretched across the container.
        near_all(&ws(&t, &n), &[800.0; 3]);
        assert_eq!(bb(&t, c).height, 300.0);
    }

    #[test]
    fn auto_height_column_is_as_tall_as_its_items() {
        let (d, c, n) = row_of(
            fx(|s| s.flex_direction = FlexDirection::Column),
            vec![item(10.0, 40.0), item(10.0, 60.0)],
        );
        let t = d.layout();
        assert_eq!(bb(&t, c).height, 100.0);
        near_all(&[bb(&t, n[1]).y], &[40.0]);
    }

    #[test]
    fn auto_height_column_grows_to_its_min_height() {
        let (d, c, n) = row_of(
            fx(|s| {
                s.flex_direction = FlexDirection::Column;
                s.min_height = LPA::Px(200.0);
            }),
            vec![
                item(10.0, 40.0).tap(|s| s.flex_grow = 1.0),
                item(10.0, 40.0),
            ],
        );
        let t = d.layout();
        assert_eq!(bb(&t, c).height, 200.0);
        near_all(&[bb(&t, n[0]).height, bb(&t, n[1]).y], &[160.0, 160.0]);
    }

    #[test]
    fn column_items_shrink_only_to_their_content_minimum() {
        let mk = |min0: bool, content: f32| {
            let (mut d, _, n) = row_of(
                fx(|s| {
                    s.flex_direction = FlexDirection::Column;
                    s.height = LPA::Px(100.0);
                }),
                vec![
                    item(10.0, 80.0).tap(|s| {
                        if min0 {
                            s.min_height = LPA::Px(0.0)
                        }
                    }),
                    item(10.0, 80.0).tap(|s| {
                        if min0 {
                            s.min_height = LPA::Px(0.0)
                        }
                    }),
                ],
            );
            for &i in &n {
                d.el(i, "div", item(10.0, content));
            }
            let t = d.layout();
            n.iter().map(|&i| bb(&t, i).height).collect::<Vec<_>>()
        };
        near_all(&mk(false, 70.0), &[70.0, 70.0]);
        near_all(&mk(false, 90.0), &[80.0, 80.0]);
        near_all(&mk(false, 0.0), &[50.0, 50.0]);
        near_all(&mk(true, 70.0), &[50.0, 50.0]);
    }

    #[test]
    fn column_alignment_on_the_cross_axis() {
        let make = |a: AlignItems| {
            let (d, _, n) = row_of(
                fx(|s| {
                    s.flex_direction = FlexDirection::Column;
                    s.align_items = a;
                }),
                vec![item(100.0, 10.0), it(|s| s.height = LPA::Px(10.0))],
            );
            let t = d.layout();
            n.iter()
                .map(|&i| (bb(&t, i).x, bb(&t, i).width))
                .collect::<Vec<_>>()
        };
        assert_eq!(make(AlignItems::Stretch), [(0.0, 100.0), (0.0, 800.0)]);
        assert_eq!(make(AlignItems::FlexStart), [(0.0, 100.0), (0.0, 0.0)]);
        assert_eq!(make(AlignItems::FlexEnd), [(700.0, 100.0), (800.0, 0.0)]);
        assert_eq!(make(AlignItems::Center), [(350.0, 100.0), (400.0, 0.0)]);
    }

    #[test]
    fn column_auto_width_items_use_fit_content_unless_stretched() {
        let mut d = Doc::new();
        let (_, body) = d.html_body();
        let c = d.el(
            body,
            "div",
            fx(|s| {
                s.flex_direction = FlexDirection::Column;
                s.align_items = AlignItems::Center;
            }),
        );
        let a = d.el(c, "div", block());
        d.text(a, "abcd");
        let t = d.layout();
        near_all(&[bb(&t, a).width, bb(&t, a).x], &[32.0, 384.0]);
    }

    #[test]
    fn reverse_directions_place_items_from_the_far_end() {
        let items = || vec![item(100.0, 10.0), item(50.0, 10.0)];
        let (d, _, n) = row_of(
            fx(|s| s.flex_direction = FlexDirection::RowReverse),
            items(),
        );
        near_all(&xs(&d.layout(), &n), &[700.0, 650.0]);
        let (d, _, n) = row_of(
            fx(|s| {
                s.flex_direction = FlexDirection::ColumnReverse;
                s.height = LPA::Px(300.0);
            }),
            vec![item(10.0, 100.0), item(10.0, 50.0)],
        );
        let t = d.layout();
        let ys: Vec<f32> = n.iter().map(|&i| bb(&t, i).y).collect();
        near_all(&ys, &[200.0, 150.0]);
        let _ = items;
    }

    #[test]
    fn grow_works_in_reverse_and_margins_flip_with_the_direction() {
        let (d, _, n) = row_of(
            fx(|s| s.flex_direction = FlexDirection::RowReverse),
            vec![
                it(|s| {
                    s.width = LPA::Px(100.0);
                    s.flex_grow = 1.0;
                    s.margin.left = LPA::Px(7.0);
                    s.margin.right = LPA::Px(3.0);
                }),
                item(100.0, 10.0),
            ],
        );
        let t = d.layout();
        // First item: outer 110 + 590 growth... free = 800 - 110 - 100 = 590.
        let a = get(&t, n[0]).dimensions;
        assert!(approx(a.content.width, 690.0));
        // It sits at the right: margin box right edge at 800, margin-right 3.
        assert!(approx(a.margin_box().x + a.margin_box().width, 800.0));
        assert_eq!((a.margin.left, a.margin.right), (7.0, 3.0));
        assert!(approx(bb(&t, n[1]).x, 0.0));
    }

    #[test]
    fn auto_margins_absorb_free_space_before_justify_content() {
        let (d, _, n) = row_of(
            fx(|s| s.justify_content = JustifyContent::Center),
            vec![
                item(100.0, 10.0),
                item(100.0, 10.0).tap(|s| s.margin.left = LPA::Auto),
            ],
        );
        let t = d.layout();
        near_all(&xs(&t, &n), &[0.0, 700.0]);
        assert_eq!(get(&t, n[1]).dimensions.margin.left, 600.0);

        let (d, _, n) = row_of(
            fx(|_| {}),
            vec![item(100.0, 10.0).tap(|s| {
                s.margin.left = LPA::Auto;
                s.margin.right = LPA::Auto;
            })],
        );
        near_all(&xs(&d.layout(), &n), &[350.0]);
    }

    #[test]
    fn auto_margins_on_the_cross_axis_and_in_columns() {
        let (d, _, n) = row_of(
            fx(|s| s.height = LPA::Px(100.0)),
            vec![
                item(10.0, 20.0).tap(|s| s.margin.top = LPA::Auto),
                item(10.0, 20.0).tap(|s| {
                    s.margin.top = LPA::Auto;
                    s.margin.bottom = LPA::Auto;
                }),
                item(10.0, 20.0).tap(|s| s.align_self = Some(AlignItems::FlexStart)),
            ],
        );
        let t = d.layout();
        let ys: Vec<f32> = n.iter().map(|&i| bb(&t, i).y).collect();
        near_all(&ys, &[80.0, 40.0, 0.0]);

        let (d, _, n) = row_of(
            fx(|s| {
                s.flex_direction = FlexDirection::Column;
                s.height = LPA::Px(200.0);
            }),
            vec![
                item(10.0, 20.0),
                item(10.0, 20.0).tap(|s| s.margin.top = LPA::Auto),
                item(40.0, 20.0).tap(|s| {
                    s.margin.left = LPA::Auto;
                    s.margin.right = LPA::Auto;
                }),
            ],
        );
        let t = d.layout();
        let ys: Vec<f32> = n.iter().map(|&i| bb(&t, i).y).collect();
        // 200 - 60 = 140 free goes above the second item.
        near_all(&ys, &[0.0, 160.0, 180.0]);
        assert!(approx(bb(&t, n[2]).x, 380.0));
    }

    #[test]
    fn auto_margins_are_zero_without_free_space() {
        let (d, _, n) = row_of(
            fx(|s| s.width = LPA::Px(150.0)),
            vec![
                item(100.0, 10.0).tap(|s| {
                    s.flex_shrink = 0.0;
                    s.margin.right = LPA::Auto;
                }),
                item(100.0, 10.0).tap(|s| s.flex_shrink = 0.0),
            ],
        );
        let t = d.layout();
        near_all(&xs(&t, &n), &[0.0, 100.0]);
        assert_eq!(get(&t, n[0]).dimensions.margin.right, 0.0);
    }

    #[test]
    fn text_runs_become_anonymous_flex_items() {
        let mut d = Doc::new();
        let (_, body) = d.html_body();
        let c = d.el(body, "div", fx(|_| {}));
        d.text(c, "abc");
        let mid = d.el(c, "div", item(50.0, 10.0));
        d.text(c, "de");
        let t = d.layout();
        let cb = get(&t, c);
        assert_eq!(cb.children.len(), 3);
        let kinds: Vec<BoxKind> = cb.children.iter().map(|b| b.kind).collect();
        assert_eq!(
            kinds,
            [
                BoxKind::AnonymousBlock,
                BoxKind::Block,
                BoxKind::AnonymousBlock
            ]
        );
        let widths: Vec<f32> = cb
            .children
            .iter()
            .map(|b| b.dimensions.content.width)
            .collect();
        near_all(&widths, &[24.0, 50.0, 16.0]);
        let xs: Vec<f32> = cb.children.iter().map(|b| b.dimensions.content.x).collect();
        near_all(&xs, &[0.0, 24.0, 74.0]);
        assert_eq!(line_texts(&cb.children[0]), ["abc"]);
        assert_eq!(cb.children[1].node, Some(mid));
    }

    #[test]
    fn white_space_between_items_generates_no_items() {
        let mut d = Doc::new();
        let (_, body) = d.html_body();
        let c = d.el(body, "div", fx(|_| {}));
        d.text(c, " ");
        d.el(c, "div", item(10.0, 10.0));
        d.text(c, "\n  ");
        d.el(c, "div", item(10.0, 10.0));
        d.text(c, " ");
        let t = d.layout();
        assert_eq!(get(&t, c).children.len(), 2);
    }

    #[test]
    fn inline_children_are_blockified_into_items() {
        let mut d = Doc::new();
        let (_, body) = d.html_body();
        let c = d.el(body, "div", fx(|_| {}));
        let s = d.el(c, "span", inline());
        d.text(s, "hello");
        let ib_child = d.el(c, "span", ib());
        d.text(ib_child, "xy");
        let br = d.el(c, "br", inline());
        let t = d.layout();
        let cb = get(&t, c);
        // As in browsers the `<br>` is in an anonymous item, with a line and no width.
        assert_eq!(cb.children.len(), 3);
        assert!(cb.children[..2].iter().all(|b| b.kind == BoxKind::Block));
        assert_eq!(cb.children[2].kind, BoxKind::AnonymousBlock);
        assert_eq!(cb.children[2].lines.len(), 1);
        assert_eq!(cb.children[2].dimensions.content.width, 0.0);
        assert!(approx(bb(&t, s).width, 40.0));
        assert!(approx(bb(&t, ib_child).x, 40.0));
        assert!(approx(bb(&t, s).height, 19.2));
        let _ = br;
    }

    #[test]
    fn display_none_children_generate_no_items() {
        let mut d = Doc::new();
        let (_, body) = d.html_body();
        let c = d.el(body, "div", fx(|_| {}));
        d.el(
            c,
            "div",
            ComputedStyle {
                display: Display::None,
                ..ComputedStyle::default()
            },
        );
        let b = d.el(c, "div", item(10.0, 10.0));
        let t = d.layout();
        assert_eq!(get(&t, c).children.len(), 1);
        assert_eq!(bb(&t, b).x, 0.0);
    }

    #[test]
    fn nested_flex_containers_share_space_recursively() {
        let mut d = Doc::new();
        let (_, body) = d.html_body();
        let outer = d.el(body, "div", fx(|_| {}));
        let inner = d.el(outer, "div", fx(|s| s.flex_grow = 1.0));
        let c1 = d.el(inner, "div", item(100.0, 10.0));
        let c2 = d.el(inner, "div", item(100.0, 10.0).tap(|s| s.flex_grow = 1.0));
        let side = d.el(outer, "div", item(200.0, 10.0));
        let t = d.layout();
        // Inner base size = 200 (sum of its items), grows by 400 to 600.
        near_all(&[bb(&t, inner).width, bb(&t, side).x], &[600.0, 600.0]);
        near_all(&ws(&t, &[c1, c2]), &[100.0, 500.0]);
        near_all(&xs(&t, &[c1, c2]), &[0.0, 100.0]);
    }

    #[test]
    fn nested_column_inside_a_stretched_row_item_gets_the_final_height() {
        let mut d = Doc::new();
        let (_, body) = d.html_body();
        let row = d.el(body, "div", fx(|s| s.height = LPA::Px(200.0)));
        let col = d.el(
            row,
            "div",
            fx(|s| {
                s.flex_direction = FlexDirection::Column;
                s.width = LPA::Px(100.0);
            }),
        );
        let top = d.el(col, "div", item(10.0, 20.0));
        let fill = d.el(col, "div", it(|s| s.flex_grow = 1.0));
        let t = d.layout();
        assert_eq!(bb(&t, col).height, 200.0);
        assert_eq!(bb(&t, top).y, 0.0);
        assert_eq!(bb(&t, fill).height, 180.0);
        assert_eq!(bb(&t, fill).y, 20.0);
    }

    #[test]
    fn flex_container_edges_and_item_edges_count_in_the_sums() {
        let mut d = Doc::new();
        let (_, body) = d.html_body();
        let c = d.el(
            body,
            "div",
            fx(|s| {
                s.padding = Edges::all(LP::Px(10.0));
                s.border_width = Edges::all(5.0);
            }),
        );
        let a = d.el(
            c,
            "div",
            item(100.0, 10.0).tap(|s| {
                s.padding = Edges::all(LP::Px(5.0));
                s.flex_grow = 1.0;
            }),
        );
        let t = d.layout();
        let cd = get(&t, c).dimensions;
        assert_eq!((cd.content.x, cd.content.width), (15.0, 770.0));
        let ad = get(&t, a).dimensions;
        assert_eq!((ad.content.x, ad.content.width), (20.0, 760.0));
        assert_eq!(ad.border_box().width, 770.0);
        // Height: 10 + 2 * 5 padding of the item, plus the container's edges.
        assert_eq!(cd.content.height, 20.0);
    }

    #[test]
    fn border_box_sizing_applies_to_flex_basis_and_sizes() {
        let (d, _, n) = row_of(
            fx(|_| {}),
            vec![it(|s| {
                s.box_sizing = BoxSizing::BorderBox;
                s.width = LPA::Px(100.0);
                s.height = LPA::Px(30.0);
                s.padding = Edges::all(LP::Px(10.0));
            })],
        );
        let t = d.layout();
        let r = bb(&t, n[0]);
        assert_eq!((r.width, r.height), (100.0, 30.0));
        let (d, _, n) = row_of(
            fx(|_| {}),
            vec![it(|s| {
                s.box_sizing = BoxSizing::BorderBox;
                s.padding = Edges::all(LP::Px(10.0));
                s.flex_basis = FlexBasis::Size(LP::Px(100.0));
            })],
        );
        assert_eq!(bb(&d.layout(), n[0]).width, 100.0);
    }

    #[test]
    fn percentages_resolve_against_the_container() {
        let (d, _, n) = row_of(
            fx(|s| s.height = LPA::Px(200.0)),
            vec![it(|s| {
                s.width = LPA::Percent(25.0);
                s.height = LPA::Percent(50.0);
                s.margin.left = LPA::Percent(10.0);
                s.padding.top = LP::Percent(5.0);
            })],
        );
        let t = d.layout();
        let b = get(&t, n[0]).dimensions;
        assert_eq!((b.content.width, b.content.height), (200.0, 100.0));
        assert_eq!((b.margin.left, b.padding.top), (80.0, 40.0));
        assert_eq!(b.content.x, 80.0);
    }

    #[test]
    fn percent_height_is_auto_when_the_container_height_is_indefinite() {
        let (d, c, n) = row_of(fx(|_| {}), vec![it(|s| s.height = LPA::Percent(50.0))]);
        let t = d.layout();
        assert_eq!(bb(&t, n[0]).height, 0.0);
        assert_eq!(bb(&t, c).height, 0.0);
    }

    #[test]
    fn empty_flex_container_and_min_height() {
        let (d, c, _) = row_of(fx(|s| s.min_height = LPA::Px(30.0)), vec![]);
        assert_eq!(bb(&d.layout(), c).height, 30.0);
        let (d, c, _) = row_of(fx(|s| s.flex_direction = FlexDirection::Column), vec![]);
        assert_eq!(bb(&d.layout(), c).height, 0.0);
    }

    #[test]
    fn flex_container_margins_do_not_collapse_with_its_items() {
        let mut d = Doc::new();
        let (_, body) = d.html_body();
        let c = d.el(
            body,
            "div",
            fx(|s| {
                s.margin.top = LPA::Px(10.0);
                s.margin.bottom = LPA::Px(10.0);
            }),
        );
        let a = d.el(
            c,
            "div",
            item(10.0, 20.0).tap(|s| {
                s.margin.top = LPA::Px(20.0);
                s.margin.bottom = LPA::Px(20.0);
            }),
        );
        let next = d.el(body, "div", item(10.0, 10.0));
        let t = d.layout();
        assert_eq!(bb(&t, c).y, 10.0);
        assert_eq!(bb(&t, a).y, 30.0, "item margin stays inside the container");
        assert_eq!(bb(&t, c).height, 60.0);
        // The container's own bottom margin still adjoins the next block.
        assert_eq!(bb(&t, next).y, 80.0);
    }

    #[test]
    fn sibling_item_margins_do_not_collapse() {
        let m = |s: &mut ComputedStyle| s.margin = Edges::all(LPA::Px(10.0));
        let (d, _, n) = row_of(
            fx(|s| s.flex_direction = FlexDirection::Column),
            vec![item(10.0, 10.0).tap(m), item(10.0, 10.0).tap(m)],
        );
        let t = d.layout();
        near_all(&[bb(&t, n[0]).y, bb(&t, n[1]).y], &[10.0, 40.0]);
    }

    #[test]
    fn relative_positioning_offsets_a_flex_item() {
        let (d, _, n) = row_of(
            fx(|_| {}),
            vec![
                item(100.0, 10.0).tap(|s| {
                    s.position = Position::Relative;
                    s.inset.left = LPA::Px(7.0);
                    s.inset.top = LPA::Px(3.0);
                }),
                item(100.0, 10.0),
            ],
        );
        let t = d.layout();
        let a = bb(&t, n[0]);
        assert_eq!((a.x, a.y), (7.0, 3.0));
        assert_eq!(bb(&t, n[1]).x, 100.0);
    }

    #[test]
    fn list_item_flex_items_keep_their_marker() {
        let mut d = Doc::new();
        let (_, body) = d.html_body();
        let c = d.el(body, "ul", fx(|_| {}));
        let li = d.el(
            c,
            "li",
            ComputedStyle {
                display: Display::ListItem,
                ..ComputedStyle::default()
            },
        );
        d.text(li, "x");
        let t = d.layout();
        assert!(get(&t, li).marker.is_some());
    }

    #[test]
    fn inline_flex_is_an_atomic_inline_sized_to_its_items() {
        let mut d = Doc::new();
        let (_, body) = d.html_body();
        let p = para(&mut d, body, None);
        d.text(p, "a ");
        let f = d.el(
            p,
            "span",
            ComputedStyle {
                display: Display::InlineFlex,
                ..ComputedStyle::default()
            },
        );
        let i1 = d.el(f, "div", item(30.0, 10.0));
        let i2 = d.el(f, "div", item(20.0, 25.0));
        d.text(p, " z");
        let t = d.layout();
        let pb = get(&t, p);
        assert_eq!(pb.lines.len(), 1);
        let line = &pb.lines[0];
        assert_eq!(line.atomics.len(), 1);
        let fb = &line.atomics[0].layout;
        assert_eq!(fb.kind, BoxKind::InlineBlock);
        assert_eq!(fb.node, Some(f));
        let c = fb.dimensions.content;
        assert_eq!((c.x, c.width), (16.0, 50.0));
        assert_eq!(c.height, 25.0);
        assert_eq!(fb.children.len(), 2);
        assert_eq!(fb.children[0].node, Some(i1));
        assert_eq!(fb.children[1].node, Some(i2));
        assert_eq!(fb.children[1].dimensions.content.x, 46.0);
        // The text after it starts at its right edge.
        assert_eq!(line.fragments[1].origin.x, 66.0);
    }

    /// A style keyword-width/height container.
    fn keyword_box(display: Display, kw: lode_css::SizeKeyword) -> ComputedStyle {
        let mut s = ComputedStyle {
            display,
            ..ComputedStyle::default()
        };
        s.size_keywords.width = kw;
        s
    }

    #[test]
    fn flex_container_min_content_follows_desired_flex_fractions() {
        // CSS Flexbox 1 §9.9.1 and WPT `intrinsic-size/row-008.html`: the ideal algorithm's
        // desired flex fractions, not the plain sum of base sizes or contributions.
        let cases = [
            (0.0, 0.0, 200.0, 100.0, 300.0),
            (0.0, 0.1, 200.0, 101.0, 310.0),
            (0.1, 0.1, 203.0, 103.0, 330.0),
            (0.4, 0.4, 248.0, 148.0, 420.0),
            (0.5, 0.5, 275.0, 175.0, 450.0),
            (0.75, 0.75, 368.75, 268.75, 637.5),
            (1.0, 1.0, 500.0, 400.0, 900.0),
            (0.0, 2.0, 200.0, 200.0, 400.0),
            (0.1, 2.0, 205.0, 200.0, 405.0),
            (0.2, 2.0, 212.0, 220.0, 432.0),
            (2.0, 2.0, 500.0, 400.0, 900.0),
        ];
        for (g1, g2, w1, w2, cw) in cases {
            let mut d = Doc::new();
            let (_, body) = d.html_body();
            let c = d.el(
                body,
                "div",
                keyword_box(Display::Flex, lode_css::SizeKeyword::MinContent),
            );
            let mut s1 = item(500.0, 10.0);
            s1.flex_basis = FlexBasis::Size(LP::Px(200.0));
            s1.flex_grow = g1;
            s1.flex_shrink = 1.0;
            let i1 = d.el(c, "div", s1);
            d.el(i1, "div", item(100.0, 10.0));
            let mut s2 = item(200.0, 10.0);
            s2.flex_basis = FlexBasis::Size(LP::Px(100.0));
            s2.flex_grow = g2;
            s2.flex_shrink = 0.0;
            let i2 = d.el(c, "div", s2);
            d.el(i2, "div", item(100.0, 10.0));
            let t = d.layout();
            near_all(
                &[bb(&t, c).width, bb(&t, i1).width, bb(&t, i2).width],
                &[cw, w1, w2],
            );
        }
    }

    #[test]
    fn flex_row_wrap_min_content_is_the_largest_item_contribution() {
        // WPT `intrinsic-size/row-wrap-001.html`: the cap/floor by the flex base size, the
        // preferred size and the automatic minimum size, then the largest contribution.
        let build = |mut s1: ComputedStyle, mut s2: ComputedStyle| {
            let mut d = Doc::new();
            let (_, body) = d.html_body();
            let mut cs = keyword_box(Display::Flex, lode_css::SizeKeyword::MinContent);
            cs.flex_wrap = FlexWrap::Wrap;
            let c = d.el(body, "div", cs);
            s1.height = LPA::Px(10.0);
            s2.height = LPA::Px(10.0);
            let i1 = d.el(c, "div", s1);
            d.el(i1, "div", item(100.0, 10.0));
            let i2 = d.el(c, "div", s2);
            d.el(i2, "div", item(100.0, 10.0));
            let t = d.layout();
            (c, i1, i2, t)
        };
        let case = |basis: f32, grow: f32, shrink: f32, width: f32| {
            let mut s = item(width, 10.0);
            s.flex_basis = FlexBasis::Size(LP::Px(basis));
            s.flex_grow = grow;
            s.flex_shrink = shrink;
            s
        };
        // Case 1: 100 and 50 -> 100.
        let (c, _, _, t) = build(case(200.0, 1.0, 1.0, 50.0), case(400.0, 1.0, 1.0, 50.0));
        assert_eq!(bb(&t, c).width, 100.0);
        // Case 2: an inflexible 50px base with 200px preferred width and 100px content is
        // clamped up to the automatic minimum of 100px.
        let (c, _, _, t) = build(case(50.0, 0.0, 0.0, 200.0), case(50.0, 0.0, 0.0, 50.0));
        assert_eq!(bb(&t, c).width, 100.0);
        // Case 3: a non-shrinkable item is floored by its 150px base, so the container is 200.
        let (c, _, _, t) = build(case(50.0, 1.0, 0.0, 200.0), case(150.0, 2.0, 0.0, 50.0));
        assert_eq!(bb(&t, c).width, 200.0);
        // A 300px margin-left is part of the contribution; gaps are ignored at min-content.
        let mut s2 = case(150.0, 2.0, 0.0, 50.0);
        s2.margin.left = LPA::Px(300.0);
        let (c, _, _, t) = build(case(50.0, 1.0, 0.0, 200.0), s2);
        assert_eq!(bb(&t, c).width, 450.0);
    }

    #[test]
    fn flex_column_intrinsic_width_is_the_widest_item() {
        let mut d = Doc::new();
        let (_, body) = d.html_body();
        let mut cs = keyword_box(Display::Flex, lode_css::SizeKeyword::MaxContent);
        cs.flex_direction = FlexDirection::Column;
        let c = d.el(body, "div", cs);
        d.el(c, "div", item(40.0, 10.0));
        d.el(c, "div", item(70.0, 10.0));
        let t = d.layout();
        assert_eq!(bb(&t, c).width, 70.0);
    }

    #[test]
    fn flex_column_wrap_max_content_is_the_sum_of_the_line_widths() {
        // WPT `intrinsic-size/col-wrap-002.html` and `inline-flexbox-wrap-vertically-width-
        // calculation.html`: items pack into lines by their outer hypothetical heights.
        let build = |height: Option<f32>, max_height: Option<f32>| {
            let mut d = Doc::new();
            let (_, body) = d.html_body();
            let mut cs = keyword_box(Display::Flex, lode_css::SizeKeyword::MaxContent);
            cs.flex_direction = FlexDirection::Column;
            cs.flex_wrap = FlexWrap::Wrap;
            if let Some(h) = height {
                cs.height = LPA::Px(h);
                cs.size_keywords.height = lode_css::SizeKeyword::None;
            }
            if let Some(h) = max_height {
                cs.max_height = LPA::Px(h);
            }
            let c = d.el(body, "div", cs);
            let mut items = Vec::new();
            for (w, h) in [(50.0, 100.0), (50.0, 100.0)] {
                let mut s = item(w, 0.0);
                s.height = LPA::Auto;
                s.flex_basis = FlexBasis::Size(LP::Px(h));
                s.flex_grow = 0.0;
                s.flex_shrink = 0.0;
                s.min_height = LPA::Px(0.0);
                items.push(d.el(c, "div", s));
            }
            let t = d.layout();
            (c, items, t)
        };
        // A definite height past the item heights: one line, widest item.
        let (c, _, t) = build(Some(200.0), None);
        assert_eq!(bb(&t, c).width, 50.0);
        // Two 100px items do not fit a 100px height: two lines side by side.
        let (c, _, t) = build(Some(100.0), None);
        assert_eq!(bb(&t, c).width, 100.0);
        // `max-height` alone also wraps the lines.
        let (c, _, t) = build(None, Some(100.0));
        assert_eq!(bb(&t, c).width, 100.0);

        // WPT `inline-flexbox-wrap-vertically-width-calculation.html`: a column wrap with four
        // items of differing widths and heights in a 35px height wraps into two lines of 50
        // and 80 pixels.
        let mut d = Doc::new();
        let (_, body) = d.html_body();
        let mut cs = keyword_box(Display::Flex, lode_css::SizeKeyword::MaxContent);
        cs.flex_direction = FlexDirection::Column;
        cs.flex_wrap = FlexWrap::Wrap;
        cs.height = LPA::Px(35.0);
        cs.size_keywords.height = lode_css::SizeKeyword::None;
        let c = d.el(body, "div", cs);
        for (w, h) in [(10.0, 20.0), (50.0, 10.0), (80.0, 10.0), (40.0, 20.0)] {
            let mut s = item(w, h);
            s.flex_grow = 0.0;
            s.flex_shrink = 0.0;
            s.min_height = LPA::Px(0.0);
            d.el(c, "div", s);
        }
        let t = d.layout();
        assert_eq!(bb(&t, c).width, 130.0);
    }

    #[test]
    fn flex_column_wrap_intrinsic_accounts_for_edges_and_percentage_widths() {
        // WPT `intrinsic-size/col-wrap-003.html`: container edges join the line widths.
        let mut d = Doc::new();
        let (_, body) = d.html_body();
        let mut cs = keyword_box(Display::Flex, lode_css::SizeKeyword::MaxContent);
        cs.flex_direction = FlexDirection::Column;
        cs.flex_wrap = FlexWrap::Wrap;
        cs.max_height = LPA::Px(100.0);
        cs.padding.left = LP::Px(5.0);
        cs.border_width.left = 9.0;
        cs.border_width.right = 6.0;
        cs.border_style = Edges::all(lode_css::BorderStyle::Solid);
        let c = d.el(body, "div", cs);
        for _ in 0..2 {
            let mut s = item(40.0, 0.0);
            s.height = LPA::Auto;
            s.flex_basis = FlexBasis::Size(LP::Px(100.0));
            s.flex_grow = 0.0;
            s.flex_shrink = 0.0;
            s.min_height = LPA::Px(0.0);
            d.el(c, "div", s);
        }
        let t = d.layout();
        assert_eq!(bb(&t, c).width, 100.0);

        // WPT `intrinsic-size/col-wrap-004.html` and `col-wrap-005.html`: a percentage width
        // contributes nothing to max-content, and `fit-content` contributes its max-content
        // width with room available.
        let mut d = Doc::new();
        let (_, body) = d.html_body();
        let mut cs = keyword_box(Display::Flex, lode_css::SizeKeyword::MaxContent);
        cs.flex_direction = FlexDirection::Column;
        cs.flex_wrap = FlexWrap::Wrap;
        cs.max_height = LPA::Px(100.0);
        let c = d.el(body, "div", cs);
        let mut percent = item(0.0, 0.0);
        percent.width = LPA::Percent(100.0);
        percent.height = LPA::Auto;
        percent.flex_basis = FlexBasis::Size(LP::Px(100.0));
        percent.flex_grow = 0.0;
        percent.flex_shrink = 0.0;
        percent.min_height = LPA::Px(0.0);
        let p = d.el(c, "div", percent);
        d.el(p, "div", item(100.0, 10.0));
        let mut fit = item(0.0, 0.0);
        fit.width = LPA::Auto;
        fit.size_keywords.width = lode_css::SizeKeyword::FitContent;
        fit.height = LPA::Auto;
        fit.flex_basis = FlexBasis::Size(LP::Px(100.0));
        fit.flex_grow = 0.0;
        fit.flex_shrink = 0.0;
        fit.min_width = LPA::Px(0.0);
        fit.min_height = LPA::Px(0.0);
        let f = d.el(c, "div", fit);
        for _ in 0..2 {
            let mut g = item(75.0, 10.0);
            g.float = lode_css::Float::Left;
            d.el(f, "div", g);
        }
        let t = d.layout();
        assert_eq!(bb(&t, c).width, 250.0);
    }

    #[test]
    fn flex_column_wrap_percentage_max_height_resolves_against_the_containing_block() {
        // WPT `intrinsic-size/col-wrap-dynamic.html`: `max-height: 100%` of a 100px parent
        // splits the two 100px-tall, 50px-min-width items into two lines, so the target's
        // max-content width is 100px, not 50px.
        let mut d = Doc::new();
        let (_, body) = d.html_body();
        let mut ts = keyword_box(Display::Block, lode_css::SizeKeyword::MaxContent);
        ts.height = LPA::Px(100.0);
        let target = d.el(body, "div", ts);
        let mut cs = ComputedStyle {
            display: Display::Flex,
            ..ComputedStyle::default()
        };
        cs.flex_direction = FlexDirection::Column;
        cs.flex_wrap = FlexWrap::Wrap;
        cs.max_height = LPA::Percent(100.0);
        let c = d.el(target, "div", cs);
        for _ in 0..2 {
            let mut s = block();
            s.min_width = LPA::Px(50.0);
            s.min_height = LPA::Px(100.0);
            s.flex_grow = 0.0;
            s.flex_shrink = 0.0;
            d.el(c, "div", s);
        }
        let t = d.layout();
        assert_eq!(bb(&t, target).width, 100.0);
    }

    #[test]
    fn flex_container_contributions_respect_flex_base_and_limits() {
        // WPT `intrinsic-size/row-002.html`, `row-004.html`, `row-006.html` and `row-007.html`.
        let mut d = Doc::new();
        let (_, body) = d.html_body();
        let c = d.el(
            body,
            "div",
            keyword_box(Display::Flex, lode_css::SizeKeyword::MinContent),
        );
        let mut s = item(0.0, 10.0);
        s.width = LPA::Auto;
        s.flex_basis = FlexBasis::Size(LP::Px(100.0));
        s.flex_grow = 1.0;
        s.flex_shrink = 0.0;
        d.el(c, "div", s);
        let t = d.layout();
        assert_eq!(bb(&t, c).width, 100.0);

        // An inflexible item with a smaller base: its content does not widen the container.
        let mut d = Doc::new();
        let (_, body) = d.html_body();
        let c = d.el(
            body,
            "div",
            keyword_box(Display::Flex, lode_css::SizeKeyword::MinContent),
        );
        let mut s = item(0.0, 10.0);
        s.width = LPA::Auto;
        s.flex_basis = FlexBasis::Size(LP::Px(100.0));
        s.flex_grow = 0.0;
        s.flex_shrink = 1.0;
        s.min_width = LPA::Px(0.0);
        let i = d.el(c, "div", s);
        d.el(i, "div", item(200.0, 10.0));
        let t = d.layout();
        assert_eq!(bb(&t, c).width, 100.0);

        // Borders count in `min-width: auto` when it wins over an inflexible basis.
        let mut d = Doc::new();
        let (_, body) = d.html_body();
        let c = d.el(
            body,
            "div",
            keyword_box(Display::Flex, lode_css::SizeKeyword::MaxContent),
        );
        let mut s = item(0.0, 0.0);
        s.width = LPA::Auto;
        s.height = LPA::Auto;
        s.flex_basis = FlexBasis::Size(LP::Px(0.0));
        s.flex_grow = 0.0;
        s.flex_shrink = 0.0;
        s.border_width = Edges::all(10.0);
        s.border_style = Edges::all(lode_css::BorderStyle::Solid);
        let i = d.el(c, "div", s);
        d.el(i, "div", item(80.0, 10.0));
        let t = d.layout();
        assert_eq!(bb(&t, c).width, 100.0);

        // Borders and `box-sizing: border-box` count in `max-width` over an inflexible basis.
        let mut d = Doc::new();
        let (_, body) = d.html_body();
        let c = d.el(
            body,
            "div",
            keyword_box(Display::Flex, lode_css::SizeKeyword::MaxContent),
        );
        let mut s = item(0.0, 0.0);
        s.width = LPA::Auto;
        s.height = LPA::Auto;
        s.flex_basis = FlexBasis::Size(LP::Px(200.0));
        s.flex_grow = 0.0;
        s.flex_shrink = 0.0;
        s.border_width = Edges::all(10.0);
        s.border_style = Edges::all(lode_css::BorderStyle::Solid);
        s.box_sizing = BoxSizing::BorderBox;
        s.max_width = LPA::Px(100.0);
        d.el(c, "div", s);
        let t = d.layout();
        assert_eq!(bb(&t, c).width, 100.0);
    }

    #[test]
    fn inline_flex_baseline_is_its_first_baseline() {
        let mut d = Doc::new();
        let (_, body) = d.html_body();
        let p = para(&mut d, body, None);
        let f = d.el(
            p,
            "span",
            ComputedStyle {
                display: Display::InlineFlex,
                padding: Edges::all(LP::Px(10.0)),
                ..ComputedStyle::default()
            },
        );
        let i = d.el(f, "div", block());
        d.text(i, "hi");
        let t = d.layout();
        let line = &get(&t, p).lines[0];
        let inner = &line.atomics[0].layout.children[0];
        assert!(approx(line.baseline, inner.lines[0].baseline));
    }

    #[test]
    fn inline_flex_with_a_row_inside_a_flex_item_nests_intrinsic_widths() {
        let mut d = Doc::new();
        let (_, body) = d.html_body();
        let c = d.el(body, "div", fx(|_| {}));
        let inner = d.el(c, "div", fx(|_| {}));
        d.el(inner, "div", item(40.0, 5.0));
        d.el(inner, "div", item(60.0, 5.0));
        let after = d.el(c, "div", item(10.0, 5.0));
        let t = d.layout();
        near_all(&[bb(&t, inner).width, bb(&t, after).x], &[100.0, 100.0]);
    }

    #[test]
    fn root_may_be_a_flex_container() {
        let mut d = Doc::new();
        let root = d.doc.root();
        let html = d.el(root, "html", fx(|_| {}));
        let a = d.el(html, "body", item(100.0, 10.0));
        let b = d.el(html, "div", item(100.0, 10.0));
        let t = d.layout();
        near_all(&xs(&t, &[a, b]), &[0.0, 100.0]);
    }

    #[test]
    fn hostile_values_stay_finite() {
        let mut d = Doc::new();
        let (_, body) = d.html_body();
        let c = d.el(
            body,
            "div",
            fx(|s| {
                s.width = LPA::Px(1e7);
                s.justify_content = JustifyContent::SpaceEvenly;
            }),
        );
        for k in 0..6 {
            d.el(
                c,
                "div",
                it(|s| {
                    s.flex_grow = 1e9;
                    s.flex_shrink = 1e9;
                    s.flex_basis = FlexBasis::Size(LP::Px(1e7));
                    s.margin = Edges::all(LPA::Px(if k % 2 == 0 { 1e7 } else { -1e7 }));
                    s.padding = Edges::all(LP::Px(1e7));
                    s.min_width = LPA::Px(1e7);
                    s.max_height = LPA::Px(1e7);
                }),
            );
        }
        let col = d.el(
            body,
            "div",
            fx(|s| {
                s.flex_direction = FlexDirection::ColumnReverse;
                s.height = LPA::Px(1e7);
                s.align_items = AlignItems::Center;
            }),
        );
        for _ in 0..4 {
            d.el(
                col,
                "div",
                it(|s| {
                    s.flex_grow = f32::MAX;
                    s.height = LPA::Px(1e7);
                    s.margin.top = LPA::Auto;
                    s.margin.left = LPA::Auto;
                }),
            );
        }
        let t = d.layout();
        assert_finite_box(t.root.as_ref().unwrap());
        assert!(t.document_height.is_finite());
    }

    #[test]
    fn many_items_with_forced_heights_stay_bounded() {
        // More re-layouts than MAX_FLEX_RELAYOUTS: the rest keep their first layout with the
        // final height set; every item still ends at its final size and place.
        let n = crate::flex::MAX_FLEX_RELAYOUTS + 300;
        let mut d = Doc::new();
        let (_, body) = d.html_body();
        let c = d.el(
            body,
            "div",
            fx(|s| {
                s.flex_direction = FlexDirection::Column;
                s.height = LPA::Px(n as f32 * 10.0);
            }),
        );
        let items: Vec<NodeId> = (0..n)
            .map(|_| {
                let i = d.el(c, "div", it(|s| s.flex_grow = 1.0));
                d.el(i, "div", block());
                i
            })
            .collect();
        let t = d.layout();
        for (k, &i) in items.iter().enumerate().step_by(997) {
            let r = bb(&t, i);
            assert!(approx(r.height, 10.0), "item {k}: {r:?}");
            assert!(approx(r.y, k as f32 * 10.0), "item {k}: {r:?}");
        }
    }

    #[test]
    fn flex_relayouts_stop_when_their_work_budget_is_spent() {
        // Each item is stretched to 10px from a natural height of 0, so it needs a re-layout,
        // and holds 2000 empty boxes, so each re-layout costs about 2000 units of work. Far
        // fewer than MAX_FLEX_RELAYOUTS items exhaust MAX_FLEX_RELAYOUT_WORK: the early items are
        // re-laid out (their `height: 100%` child sees the 10px), the late ones keep their first
        // layout with only their own height set.
        const FILLER: usize = 2000;
        let n = crate::flex::MAX_FLEX_RELAYOUT_WORK / FILLER + 50;
        assert!(n < crate::flex::MAX_FLEX_RELAYOUTS);
        let mut d = Doc::new();
        let (_, body) = d.html_body();
        let c = d.el(
            body,
            "div",
            fx(|s| {
                s.flex_direction = FlexDirection::Column;
                s.height = LPA::Px(n as f32 * 10.0);
            }),
        );
        let mut items = Vec::new();
        let mut fills = Vec::new();
        for _ in 0..n {
            let i = d.el(c, "div", it(|s| s.flex_grow = 1.0));
            let pct = d.el(
                i,
                "div",
                ComputedStyle {
                    height: LPA::Percent(100.0),
                    ..block()
                },
            );
            let filler = d.el(i, "div", block());
            for _ in 0..FILLER {
                d.el(filler, "div", block());
            }
            items.push(i);
            fills.push(pct);
        }
        let t = d.layout();
        for (k, &i) in items.iter().enumerate() {
            let r = bb(&t, i);
            assert!(approx(r.height, 10.0), "item {k}: {r:?}");
            assert!(approx(r.y, k as f32 * 10.0), "item {k}: {r:?}");
        }
        assert!(
            approx(bb(&t, fills[0]).height, 10.0),
            "first item re-laid out"
        );
        assert!(
            approx(bb(&t, fills[n - 1]).height, 0.0),
            "last item kept its first layout"
        );
    }

    #[test]
    fn deeply_nested_flex_containers_are_bounded() {
        let handle = std::thread::Builder::new()
            .stack_size(2 * 1024 * 1024)
            .spawn(|| {
                let mut d = Doc::new();
                let (_, body) = d.html_body();
                let mut parent = body;
                for k in 0..10_000 {
                    parent = d.el(
                        parent,
                        "div",
                        fx(|s| {
                            s.flex_grow = 1.0;
                            if k % 2 == 0 {
                                s.flex_direction = FlexDirection::Column;
                            }
                        }),
                    );
                    d.text(parent, "ab");
                }
                let start = std::time::Instant::now();
                let t = d.layout();
                assert_finite_box(t.root.as_ref().unwrap());
                start.elapsed()
            })
            .expect("spawn");
        let elapsed = handle.join().expect("no stack overflow");
        assert!(
            elapsed < std::time::Duration::from_secs(20),
            "took {elapsed:?}"
        );
    }

    #[test]
    fn nested_stretching_layouts_are_bounded() {
        // A chain of flex containers whose items stretch re-lays out the subtree at every
        // level; the global budget keeps this from going exponential.
        let handle = std::thread::Builder::new()
            .stack_size(2 * 1024 * 1024)
            .spawn(|| {
                let mut d = Doc::new();
                let (_, body) = d.html_body();
                let mut parent = body;
                for _ in 0..60 {
                    parent = d.el(
                        parent,
                        "div",
                        fx(|s| {
                            s.min_height = LPA::Px(100.0);
                        }),
                    );
                    d.el(parent, "div", item(10.0, 5.0));
                }
                let start = std::time::Instant::now();
                let t = d.layout();
                assert_finite_box(t.root.as_ref().unwrap());
                start.elapsed()
            })
            .expect("spawn");
        let elapsed = handle.join().expect("no stack overflow");
        assert!(
            elapsed < std::time::Duration::from_secs(20),
            "took {elapsed:?}"
        );
    }

    // ---------- flex-wrap, align-content, order, gap ----------

    use lode_css::{AlignContent, FlexWrap, Gap, LengthPercentage};

    fn ys(t: &LayoutTree, ns: &[NodeId]) -> Vec<f32> {
        ns.iter().map(|&n| bb(t, n).y).collect()
    }

    fn hs(t: &LayoutTree, ns: &[NodeId]) -> Vec<f32> {
        ns.iter().map(|&n| bb(t, n).height).collect()
    }

    fn wrapping(w: f32, f: impl FnOnce(&mut ComputedStyle)) -> ComputedStyle {
        fx(|s| {
            s.flex_wrap = FlexWrap::Wrap;
            s.width = LPA::Px(w);
            f(s);
        })
    }

    fn gap_px(v: f32) -> Gap {
        Gap::Size(LengthPercentage::Px(v))
    }

    fn three(w: f32, h: f32) -> Vec<ComputedStyle> {
        vec![item(w, h), item(w, h), item(w, h)]
    }

    #[test]
    fn wrap_breaks_items_into_two_lines() {
        let (d, c, n) = row_of(wrapping(700.0, |_| {}), three(300.0, 20.0));
        let t = d.layout();
        near_all(&xs(&t, &n), &[0.0, 300.0, 0.0]);
        near_all(&ys(&t, &n), &[0.0, 0.0, 20.0]);
        assert_eq!(bb(&t, c).height, 40.0);
    }

    #[test]
    fn wrap_breaks_items_into_three_lines() {
        let (d, c, n) = row_of(wrapping(700.0, |_| {}), three(400.0, 20.0));
        let t = d.layout();
        near_all(&xs(&t, &n), &[0.0, 0.0, 0.0]);
        near_all(&ys(&t, &n), &[0.0, 20.0, 40.0]);
        assert_eq!(bb(&t, c).height, 60.0);
        // Without `flex-wrap` the same items shrink into one line.
        let (d, c, n) = row_of(fx(|s| s.width = LPA::Px(700.0)), three(400.0, 20.0));
        let t = d.layout();
        near_all(&ys(&t, &n), &[0.0, 0.0, 0.0]);
        assert_eq!(bb(&t, c).height, 20.0);
    }

    #[test]
    fn an_item_wider_than_the_container_gets_its_own_line() {
        let styles = vec![
            item(100.0, 10.0),
            item(900.0, 10.0).tap(|s| s.flex_shrink = 0.0),
        ];
        let (d, _, n) = row_of(wrapping(500.0, |_| {}), styles);
        let t = d.layout();
        near_all(&ys(&t, &n), &[0.0, 10.0]);
        near_all(&ws(&t, &n), &[100.0, 900.0]);
    }

    #[test]
    fn wrap_reverse_stacks_lines_from_the_cross_end() {
        let (d, c, n) = row_of(
            wrapping(700.0, |s| s.flex_wrap = FlexWrap::WrapReverse),
            three(300.0, 20.0),
        );
        let t = d.layout();
        near_all(&xs(&t, &n), &[0.0, 300.0, 0.0]);
        near_all(&ys(&t, &n), &[20.0, 20.0, 0.0]);
        assert_eq!(bb(&t, c).height, 40.0);
    }

    #[test]
    fn wrap_reverse_swaps_flex_start_and_end_but_not_start_and_end() {
        let at = |ai: AlignItems| {
            let (d, _, n) = row_of(
                wrapping(700.0, |s| {
                    s.flex_wrap = FlexWrap::WrapReverse;
                    s.height = LPA::Px(100.0);
                    s.align_items = ai;
                }),
                vec![item(100.0, 10.0)],
            );
            ys(&d.layout(), &n)[0]
        };
        // One stretched 100px line: `flex-start` is its bottom edge, `start` its top.
        near_all(&[at(AlignItems::FlexStart)], &[90.0]);
        near_all(&[at(AlignItems::FlexEnd)], &[0.0]);
        near_all(&[at(AlignItems::Start)], &[0.0]);
        near_all(&[at(AlignItems::End)], &[90.0]);
        near_all(&[at(AlignItems::Center)], &[45.0]);
    }

    #[test]
    fn column_wrap_starts_a_new_column() {
        let col = |ac: AlignContent| {
            let (d, c, n) = row_of(
                wrapping(800.0, |s| {
                    s.flex_direction = FlexDirection::Column;
                    s.height = LPA::Px(100.0);
                    s.align_content = ac;
                }),
                three(50.0, 40.0),
            );
            let t = d.layout();
            (xs(&t, &n), ys(&t, &n), bb(&t, c).height)
        };
        let (x, y, h) = col(AlignContent::FlexStart);
        near_all(&x, &[0.0, 0.0, 50.0]);
        near_all(&y, &[0.0, 40.0, 0.0]);
        assert_eq!(h, 100.0);
        // The default `align-content: stretch` shares the 700px of free width between the lines.
        near_all(&col(AlignContent::Stretch).0, &[0.0, 0.0, 400.0]);
        near_all(&col(AlignContent::FlexEnd).0, &[700.0, 700.0, 750.0]);
    }

    #[test]
    fn column_wrap_stretches_auto_width_items_to_their_line() {
        let mut d = Doc::new();
        let (_, body) = d.html_body();
        let c = d.el(
            body,
            "div",
            wrapping(800.0, |s| {
                s.flex_direction = FlexDirection::Column;
                s.height = LPA::Px(100.0);
            }),
        );
        let mut n = Vec::new();
        for _ in 0..3 {
            let i = d.el(c, "div", it(|s| s.height = LPA::Px(40.0)));
            d.el(i, "div", item(50.0, 10.0));
            n.push(i);
        }
        let t = d.layout();
        near_all(&ws(&t, &n), &[400.0, 400.0, 400.0]);
        near_all(&xs(&t, &n), &[0.0, 0.0, 400.0]);
    }

    #[test]
    fn column_wrap_breaks_an_auto_height_column_at_max_height() {
        let (d, c, n) = row_of(
            wrapping(800.0, |s| {
                s.flex_direction = FlexDirection::Column;
                s.max_height = LPA::Px(90.0);
                s.align_content = AlignContent::FlexStart;
            }),
            three(50.0, 40.0),
        );
        let t = d.layout();
        near_all(&ys(&t, &n), &[0.0, 40.0, 0.0]);
        near_all(&xs(&t, &n), &[0.0, 0.0, 50.0]);
        assert_eq!(bb(&t, c).height, 80.0);
        // Without a limit everything stays in one column.
        let (d, c, n) = row_of(
            wrapping(800.0, |s| s.flex_direction = FlexDirection::Column),
            three(50.0, 40.0),
        );
        let t = d.layout();
        near_all(&xs(&t, &n), &[0.0, 0.0, 0.0]);
        assert_eq!(bb(&t, c).height, 120.0);
    }

    /// The `y` of the first item of each of the two lines of 20px in a 200px container.
    fn content_ys(ac: AlignContent, reverse: bool) -> Vec<f32> {
        let (d, _, n) = row_of(
            wrapping(700.0, |s| {
                s.height = LPA::Px(200.0);
                s.align_content = ac;
                if reverse {
                    s.flex_wrap = FlexWrap::WrapReverse;
                }
            }),
            three(300.0, 20.0),
        );
        let t = d.layout();
        vec![ys(&t, &n)[0], ys(&t, &n)[2]]
    }

    #[test]
    fn align_content_values() {
        use AlignContent::*;
        // Two lines of 20px in 200px: 160px free.
        near_all(&content_ys(Stretch, false), &[0.0, 100.0]);
        near_all(&content_ys(FlexStart, false), &[0.0, 20.0]);
        near_all(&content_ys(FlexEnd, false), &[160.0, 180.0]);
        near_all(&content_ys(Center, false), &[80.0, 100.0]);
        near_all(&content_ys(SpaceBetween, false), &[0.0, 180.0]);
        near_all(&content_ys(SpaceAround, false), &[40.0, 140.0]);
        let e = 160.0 / 3.0;
        near_all(&content_ys(SpaceEvenly, false), &[e, 2.0 * e + 20.0]);
        near_all(&content_ys(Start, false), &[0.0, 20.0]);
        near_all(&content_ys(End, false), &[160.0, 180.0]);
    }

    #[test]
    fn align_content_in_wrap_reverse() {
        use AlignContent::*;
        // The first line is the lower one; `flex-start` packs at the bottom, `start` at the top.
        near_all(&content_ys(FlexStart, true), &[180.0, 160.0]);
        near_all(&content_ys(FlexEnd, true), &[20.0, 0.0]);
        near_all(&content_ys(Start, true), &[20.0, 0.0]);
        near_all(&content_ys(End, true), &[180.0, 160.0]);
        near_all(&content_ys(Center, true), &[100.0, 80.0]);
        near_all(&content_ys(SpaceBetween, true), &[180.0, 0.0]);
        near_all(&content_ys(Stretch, true), &[180.0, 80.0]);
    }

    #[test]
    fn align_content_with_negative_free_space() {
        use AlignContent::*;
        // 40px of lines in 30px: `center` overflows both ways, the others start-align.
        let ys30 = |ac| {
            let (d, _, n) = row_of(
                wrapping(700.0, |s| {
                    s.height = LPA::Px(30.0);
                    s.align_content = ac;
                }),
                three(300.0, 20.0),
            );
            let t = d.layout();
            vec![ys(&t, &n)[0], ys(&t, &n)[2]]
        };
        near_all(&ys30(Center), &[-5.0, 15.0]);
        near_all(&ys30(SpaceBetween), &[0.0, 20.0]);
        near_all(&ys30(SpaceAround), &[0.0, 20.0]);
        near_all(&ys30(SpaceEvenly), &[0.0, 20.0]);
        near_all(&ys30(Stretch), &[0.0, 20.0]);
        near_all(&ys30(FlexEnd), &[-10.0, 10.0]);
    }

    #[test]
    fn align_content_does_not_apply_to_nowrap() {
        let (d, c, n) = row_of(
            fx(|s| {
                s.height = LPA::Px(200.0);
                s.align_content = AlignContent::Center;
            }),
            vec![item(100.0, 20.0)],
        );
        let t = d.layout();
        near_all(&ys(&t, &n), &[0.0]);
        assert_eq!(bb(&t, c).height, 200.0);
    }

    #[test]
    fn align_content_stretch_grows_auto_height_items_per_line() {
        let mut d = Doc::new();
        let (_, body) = d.html_body();
        let c = d.el(body, "div", wrapping(700.0, |s| s.height = LPA::Px(100.0)));
        let mut n = Vec::new();
        for _ in 0..3 {
            let i = d.el(c, "div", it(|s| s.width = LPA::Px(300.0)));
            d.el(i, "div", item(10.0, 20.0));
            n.push(i);
        }
        let t = d.layout();
        near_all(&hs(&t, &n), &[50.0, 50.0, 50.0]);
        near_all(&ys(&t, &n), &[0.0, 0.0, 50.0]);
        // With `align-content: flex-start` the lines stay at their content size.
        let mut d = Doc::new();
        let (_, body) = d.html_body();
        let c = d.el(
            body,
            "div",
            wrapping(700.0, |s| {
                s.height = LPA::Px(100.0);
                s.align_content = AlignContent::FlexStart;
            }),
        );
        let i = d.el(c, "div", it(|s| s.width = LPA::Px(300.0)));
        d.el(i, "div", item(10.0, 20.0));
        assert_eq!(bb(&d.layout(), i).height, 20.0);
    }

    #[test]
    fn justify_content_applies_per_line() {
        let (d, _, n) = row_of(
            wrapping(700.0, |s| s.justify_content = JustifyContent::Center),
            three(300.0, 20.0),
        );
        near_all(&xs(&d.layout(), &n), &[50.0, 350.0, 200.0]);
    }

    #[test]
    fn grow_works_per_line() {
        let g = |w: f32| item(w, 10.0).tap(|s| s.flex_grow = 1.0);
        let (d, _, n) = row_of(wrapping(700.0, |_| {}), vec![g(300.0), g(300.0), g(300.0)]);
        near_all(&ws(&d.layout(), &n), &[350.0, 350.0, 700.0]);
    }

    #[test]
    fn order_sorts_items_stably_with_negative_values() {
        let o = |v: i32| item(100.0, 10.0).tap(|s| s.order = v);
        let (d, c, n) = row_of(
            fx(|_| {}),
            vec![o(0), o(-1), o(0), o(1), o(-1), o(i32::MIN), o(i32::MAX)],
        );
        let t = d.layout();
        // min, -1 (second), -1 (fifth), 0 (first), 0 (third), 1, max.
        let want = [n[5], n[1], n[4], n[0], n[2], n[3], n[6]];
        near_all(
            &xs(&t, &want),
            &[0.0, 100.0, 200.0, 300.0, 400.0, 500.0, 600.0],
        );
        // The layout tree (and so the paint and hit-test order) follows `order`.
        let nodes: Vec<_> = get(&t, c)
            .children
            .iter()
            .map(|b| b.node.unwrap())
            .collect();
        assert_eq!(nodes, want);
    }

    #[test]
    fn order_applies_in_columns_reversed_directions_and_wrapping() {
        let o = |v: i32| item(100.0, 10.0).tap(|s| s.order = v);
        let (d, _, n) = row_of(
            fx(|s| s.flex_direction = FlexDirection::Column),
            vec![o(2), o(1), o(3)],
        );
        near_all(&ys(&d.layout(), &n), &[10.0, 0.0, 20.0]);
        let (d, _, n) = row_of(
            fx(|s| {
                s.flex_direction = FlexDirection::RowReverse;
                s.width = LPA::Px(300.0);
            }),
            vec![o(2), o(1), o(3)],
        );
        near_all(&xs(&d.layout(), &n), &[100.0, 200.0, 0.0]);
        let (d, _, n) = row_of(wrapping(250.0, |_| {}), vec![o(2), o(1), o(3)]);
        let t = d.layout();
        near_all(&xs(&t, &n), &[100.0, 0.0, 0.0]);
        near_all(&ys(&t, &n), &[0.0, 0.0, 10.0]);
    }

    #[test]
    fn order_does_not_move_out_of_flow_children() {
        let mut d = Doc::new();
        let (_, body) = d.html_body();
        let c = d.el(
            body,
            "div",
            fx(|s| s.position = lode_css::Position::Relative),
        );
        let a = d.el(c, "div", item(100.0, 10.0).tap(|s| s.order = 1));
        let abs = d.el(
            c,
            "div",
            item(30.0, 10.0).tap(|s| {
                s.position = lode_css::Position::Absolute;
                s.order = -5;
            }),
        );
        let b = d.el(c, "div", item(100.0, 10.0));
        let t = d.layout();
        near_all(&xs(&t, &[b, a]), &[0.0, 100.0]);
        // Static position: the start of the content box.
        assert_eq!(bb(&t, abs).x, 0.0);
    }

    #[test]
    fn row_and_column_gaps_separate_items_and_lines() {
        let (d, c, n) = row_of(
            wrapping(700.0, |s| {
                s.column_gap = gap_px(10.0);
                s.row_gap = gap_px(5.0);
            }),
            three(300.0, 20.0),
        );
        let t = d.layout();
        near_all(&xs(&t, &n), &[0.0, 310.0, 0.0]);
        near_all(&ys(&t, &n), &[0.0, 0.0, 25.0]);
        assert_eq!(bb(&t, c).height, 45.0);
        // A gap that makes the second item not fit moves it to the next line.
        let (d, _, n) = row_of(
            wrapping(700.0, |s| s.column_gap = gap_px(101.0)),
            three(300.0, 20.0),
        );
        near_all(&ys(&d.layout(), &n), &[0.0, 20.0, 40.0]);
    }

    #[test]
    fn column_gap_in_a_nowrap_row_and_with_justify_content() {
        let two = || vec![item(100.0, 10.0), item(100.0, 10.0)];
        let (d, _, n) = row_of(fx(|s| s.column_gap = gap_px(20.0)), three(100.0, 10.0));
        near_all(&xs(&d.layout(), &n), &[0.0, 120.0, 240.0]);
        let (d, _, n) = row_of(
            fx(|s| {
                s.column_gap = gap_px(50.0);
                s.justify_content = JustifyContent::SpaceBetween;
            }),
            two(),
        );
        near_all(&xs(&d.layout(), &n), &[0.0, 700.0]);
        let (d, _, n) = row_of(
            fx(|s| {
                s.column_gap = gap_px(50.0);
                s.justify_content = JustifyContent::Center;
            }),
            two(),
        );
        near_all(&xs(&d.layout(), &n), &[275.0, 425.0]);
        // The gaps are taken off the space the flexible items share.
        let g = || item(100.0, 10.0).tap(|s| s.flex_grow = 1.0);
        let (d, _, n) = row_of(fx(|s| s.column_gap = gap_px(20.0)), vec![g(), g()]);
        let t = d.layout();
        near_all(&ws(&t, &n), &[390.0, 390.0]);
        near_all(&xs(&t, &n), &[0.0, 410.0]);
        // Items that overflow shrink by the room left after the gaps.
        let (d, _, n) = row_of(
            fx(|s| {
                s.column_gap = gap_px(100.0);
                s.width = LPA::Px(500.0);
            }),
            vec![item(300.0, 10.0), item(300.0, 10.0)],
        );
        let t = d.layout();
        near_all(&ws(&t, &n), &[200.0, 200.0]);
        near_all(&xs(&t, &n), &[0.0, 300.0]);
    }

    #[test]
    fn row_gap_in_a_column_container() {
        let (d, c, n) = row_of(
            fx(|s| {
                s.flex_direction = FlexDirection::Column;
                s.row_gap = gap_px(10.0);
                s.column_gap = gap_px(99.0);
            }),
            three(50.0, 20.0),
        );
        let t = d.layout();
        near_all(&ys(&t, &n), &[0.0, 30.0, 60.0]);
        assert_eq!(bb(&t, c).height, 80.0);
        // `column-gap` separates the columns of a wrapping column container.
        let (d, _, n) = row_of(
            wrapping(800.0, |s| {
                s.flex_direction = FlexDirection::Column;
                s.height = LPA::Px(100.0);
                s.align_content = AlignContent::FlexStart;
                s.column_gap = gap_px(7.0);
                s.row_gap = gap_px(10.0);
            }),
            three(50.0, 40.0),
        );
        let t = d.layout();
        near_all(&xs(&t, &n), &[0.0, 0.0, 57.0]);
        near_all(&ys(&t, &n), &[0.0, 50.0, 0.0]);
    }

    #[test]
    fn percentage_gaps_resolve_against_the_content_box() {
        let pct = |v: f32| Gap::Size(LengthPercentage::Percent(v));
        let (d, _, n) = row_of(
            wrapping(700.0, |s| {
                s.column_gap = pct(10.0);
                s.row_gap = pct(10.0);
                s.height = LPA::Px(200.0);
                s.align_content = AlignContent::FlexStart;
            }),
            three(300.0, 20.0),
        );
        let t = d.layout();
        // 10% of the 700px width, 10% of the 200px height.
        near_all(&xs(&t, &n), &[0.0, 370.0, 0.0]);
        near_all(&ys(&t, &n), &[0.0, 0.0, 40.0]);
        // An indefinite height makes a row gap percentage 0.
        let (d, _, n) = row_of(
            wrapping(700.0, |s| s.row_gap = pct(10.0)),
            three(300.0, 20.0),
        );
        near_all(&ys(&d.layout(), &n), &[0.0, 0.0, 20.0]);
    }

    #[test]
    fn huge_and_negative_inputs_stay_finite() {
        let big = Gap::Size(LengthPercentage::Px(f32::MAX));
        let (d, c, n) = row_of(
            wrapping(700.0, |s| {
                s.column_gap = big.clone();
                s.row_gap = big.clone();
            }),
            three(300.0, 20.0),
        );
        let t = d.layout();
        for v in xs(&t, &n).into_iter().chain(ys(&t, &n)) {
            assert!(v.is_finite() && v.abs() <= 3e9, "{v}");
        }
        assert!(bb(&t, c).height.is_finite());
        // A negative or NaN gap computes to 0.
        let (d, _, n) = row_of(
            wrapping(700.0, |s| {
                s.column_gap = gap_px(-50.0);
                s.row_gap = gap_px(f32::NAN);
            }),
            three(300.0, 20.0),
        );
        let t = d.layout();
        near_all(&xs(&t, &n), &[0.0, 300.0, 0.0]);
        near_all(&ys(&t, &n), &[0.0, 0.0, 20.0]);
        // Huge items each fill a line.
        let (d, c, n) = row_of(wrapping(700.0, |_| {}), three(1e30, 20.0));
        let t = d.layout();
        assert!(bb(&t, c).height.is_finite());
        assert!(ys(&t, &n).iter().all(|y| y.is_finite()));
        // Many items wrap into many lines without trouble.
        let many: Vec<_> = (0..300).map(|_| item(400.0, 1.0)).collect();
        let (d, c, _) = row_of(wrapping(500.0, |_| {}), many);
        assert_eq!(bb(&d.layout(), c).height, 300.0);
    }

    #[test]
    fn a_wrapping_inline_flex_is_as_wide_as_its_items_and_gaps() {
        let mut d = Doc::new();
        let (_, body) = d.html_body();
        let p = para(&mut d, body, None);
        let f = d.el(
            p,
            "span",
            ComputedStyle {
                display: Display::InlineFlex,
                flex_wrap: FlexWrap::Wrap,
                column_gap: gap_px(10.0),
                ..ComputedStyle::default()
            },
        );
        let n: Vec<_> = (0..3).map(|_| d.el(f, "div", item(100.0, 10.0))).collect();
        let t = d.layout();
        let x0 = bb(&t, n[0]).x;
        near_all(&xs(&t, &n), &[x0, x0 + 110.0, x0 + 220.0]);
        assert_eq!(bb(&t, n[2]).y, bb(&t, n[0]).y);
    }

    /// `Option::tap`-style helper so test styles can be built inline.
    trait Tap: Sized {
        fn tap(self, f: impl FnOnce(&mut Self)) -> Self;
    }
    impl Tap for ComputedStyle {
        fn tap(mut self, f: impl FnOnce(&mut Self)) -> Self {
            f(&mut self);
            self
        }
    }

    // ---------- visibility: collapse on flex items (Flexbox 1 §4.4) ----------

    fn collapsed(style: ComputedStyle) -> ComputedStyle {
        style.tap(|s| s.visibility = lode_css::Visibility::Collapse)
    }

    #[test]
    fn collapsed_row_item_takes_no_main_space_and_leaves_its_strut() {
        let (d, c, n) = row_of(
            fx(|s| s.width = LPA::Px(200.0)),
            vec![
                item(50.0, 10.0),
                collapsed(item(50.0, 40.0)),
                item(50.0, 20.0),
            ],
        );
        let t = d.layout();
        assert!(find(t.root.as_ref().expect("root"), n[1]).is_none());
        near_all(&xs(&t, &[n[0], n[2]]), &[0.0, 50.0]);
        // The visible items keep their own heights; the line keeps the collapsed item's.
        assert_eq!(bb(&t, n[0]).height, 10.0);
        assert_eq!(bb(&t, n[2]).height, 20.0);
        assert_eq!(bb(&t, c).height, 40.0);
    }

    #[test]
    fn collapsed_item_is_ignored_by_justify_content_and_flex_grow() {
        let (d, c, n) = row_of(
            fx(|s| {
                s.width = LPA::Px(300.0);
                s.justify_content = JustifyContent::Center;
            }),
            vec![
                item(50.0, 10.0),
                collapsed(item(100.0, 30.0)),
                item(50.0, 10.0),
            ],
        );
        let t = d.layout();
        // The remaining 100px are centred; the collapsed item's 100px is gone.
        near_all(&xs(&t, &[n[0], n[2]]), &[100.0, 150.0]);
        assert_eq!(bb(&t, c).height, 30.0);

        // A collapsed flexible item takes no share of the free space.
        let (d, c, n) = row_of(
            fx(|s| s.width = LPA::Px(300.0)),
            vec![
                item(50.0, 10.0).tap(|s| s.flex_grow = 1.0),
                collapsed(item(50.0, 30.0).tap(|s| s.flex_grow = 1.0)),
            ],
        );
        let t = d.layout();
        assert_eq!(bb(&t, n[0]).width, 300.0);
        assert!(find(t.root.as_ref().expect("root"), n[1]).is_none());
        assert_eq!(bb(&t, c).width, 300.0);

        // `row-reverse` places the remaining items from the far end too.
        let (d, _, n) = row_of(
            fx(|s| {
                s.width = LPA::Px(200.0);
                s.flex_direction = FlexDirection::RowReverse;
            }),
            vec![
                item(50.0, 10.0),
                collapsed(item(50.0, 40.0)),
                item(50.0, 20.0),
            ],
        );
        let t = d.layout();
        near_all(&xs(&t, &[n[0], n[2]]), &[150.0, 100.0]);
    }

    #[test]
    fn collapsed_items_are_ignored_by_wrapping_and_gaps() {
        // The gap around the collapsed item is gone: 40 + 10 + 50 = 100 fits one line.
        let (d, c, n) = row_of(
            wrapping(100.0, |s| {
                s.column_gap = gap_px(10.0);
                s.align_items = AlignItems::FlexStart;
            }),
            vec![
                item(40.0, 10.0),
                collapsed(item(40.0, 50.0)),
                item(50.0, 20.0),
            ],
        );
        let t = d.layout();
        near_all(&xs(&t, &[n[0], n[2]]), &[0.0, 50.0]);
        assert_eq!(bb(&t, n[2]).y, 0.0);
        // The strut is the first round's line cross size (the collapsed item's 50px).
        assert_eq!(bb(&t, c).height, 50.0);

        // A collapsed item initially alone on a line merges into the previous line after
        // collapsing, carrying the first round's strut size to it.
        let (d, c, n) = row_of(
            wrapping(70.0, |s| s.align_items = AlignItems::FlexStart),
            vec![
                item(60.0, 10.0),
                collapsed(item(60.0, 50.0)),
                item(60.0, 20.0),
            ],
        );
        let t = d.layout();
        // First round: each item on its own line, so the collapsed item's strut is 50.
        // Second round: the collapsed item joins line 1; the last item wraps below it.
        assert_eq!(bb(&t, n[0]).y, 0.0);
        assert_eq!(bb(&t, n[2]).y, 50.0);
        assert_eq!(bb(&t, c).height, 70.0);
        near_all(&xs(&t, &[n[0], n[2]]), &[0.0, 0.0]);
    }

    #[test]
    fn collapsed_item_margins_padding_and_borders_take_no_main_space() {
        let (d, c, n) = row_of(
            fx(|s| s.width = LPA::Px(200.0)),
            vec![
                item(20.0, 10.0),
                collapsed(item(50.0, 40.0).tap(|s| {
                    s.margin = Edges::all(LPA::Px(10.0));
                    s.padding = Edges::all(LP::Px(5.0));
                })),
                item(20.0, 10.0),
            ],
        );
        let t = d.layout();
        near_all(&xs(&t, &[n[0], n[2]]), &[0.0, 20.0]);
        // The strut is the line's outer cross size (40 + 10 padding + 20 margins = 70).
        assert_eq!(bb(&t, c).height, 70.0);
    }

    #[test]
    fn collapsed_item_removes_its_subtree_from_the_layout_tree() {
        let mut d = Doc::new();
        let (_, body) = d.html_body();
        let c = d.el(body, "div", fx(|s| s.width = LPA::Px(200.0)));
        let gone = d.el(c, "div", collapsed(item(50.0, 40.0)));
        let child = d.el(
            gone,
            "div",
            item(30.0, 10.0).tap(|s| s.visibility = lode_css::Visibility::Visible),
        );
        let sibling = d.el(c, "div", item(50.0, 10.0));
        let t = d.layout();
        let root = t.root.clone().expect("root");
        assert!(find(&root, gone).is_none());
        assert!(find(&root, child).is_none());
        assert!(find(&root, sibling).is_some());
        assert_eq!(bb(&t, sibling).height, 10.0);
        // One line of the strut's height.
        assert_eq!(bb(&t, c).height, 40.0);
    }

    #[test]
    fn a_strut_floor_comes_before_align_content_stretch_in_the_second_round() {
        // The first round's second line is stretched to 40px; the collapsed item takes that as
        // its strut and moves to the first line, whose own items are only 10px tall.
        let (d, c, n) = row_of(
            wrapping(25.0, |s| {
                s.height = LPA::Px(60.0);
                s.align_content = AlignContent::Stretch;
                s.align_items = AlignItems::FlexStart;
            }),
            vec![
                item(25.0, 10.0),
                collapsed(item(10.0, 0.0)),
                item(10.0, 30.0),
            ],
        );
        let t = d.layout();
        assert_eq!(bb(&t, c).height, 60.0);
        assert_eq!(bb(&t, n[0]).y, 0.0);
        assert_eq!(bb(&t, n[2]).y, 40.0);
    }

    #[test]
    fn nested_flex_containers_keep_their_collapsed_struts() {
        // A nested flex container with a collapsed item is as tall as its strut.
        let mut d = Doc::new();
        let (_, body) = d.html_body();
        let outer = d.el(body, "div", fx(|s| s.width = LPA::Px(200.0)));
        let inner = d.el(outer, "div", fx(|s| s.width = LPA::Px(100.0)));
        let gone = d.el(inner, "div", collapsed(item(50.0, 30.0)));
        let inner_visible = d.el(inner, "div", item(50.0, 10.0));
        let other = d.el(outer, "div", item(50.0, 20.0));
        let t = d.layout();
        assert_eq!(bb(&t, inner).height, 30.0);
        assert_eq!(bb(&t, inner).y, 0.0);
        near_all(&xs(&t, &[inner_visible, other]), &[0.0, 100.0]);
        assert!(find(t.root.as_ref().expect("root"), gone).is_none());
        assert_eq!(bb(&t, outer).height, 30.0);
    }

    #[test]
    fn a_collapsed_container_is_removed_and_keeps_the_outer_strut() {
        let mut d = Doc::new();
        let (_, body) = d.html_body();
        let outer = d.el(body, "div", fx(|s| s.width = LPA::Px(200.0)));
        let nested = d.el(
            outer,
            "div",
            collapsed(fx(|s| {
                s.width = LPA::Px(100.0);
                s.visibility = lode_css::Visibility::Collapse;
            })),
        );
        let tall = d.el(nested, "div", item(20.0, 30.0));
        let visible = d.el(outer, "div", item(50.0, 10.0));
        let t = d.layout();
        let root = t.root.clone().expect("root");
        assert!(find(&root, nested).is_none());
        assert!(find(&root, tall).is_none());
        near_all(&xs(&t, &[visible]), &[0.0]);
        assert_eq!(bb(&t, outer).height, 30.0);
    }

    #[test]
    fn collapsed_column_items_take_no_height() {
        let (d, c, n) = row_of(
            fx(|s| {
                s.width = LPA::Px(200.0);
                s.flex_direction = FlexDirection::Column;
            }),
            vec![
                item(100.0, 10.0),
                collapsed(item(100.0, 50.0)),
                item(100.0, 20.0),
            ],
        );
        let t = d.layout();
        near_all(&ys(&t, &[n[0], n[2]]), &[0.0, 10.0]);
        assert!(find(t.root.as_ref().expect("root"), n[1]).is_none());
        assert_eq!(bb(&t, c).height, 30.0);
    }

    #[test]
    fn an_auto_height_item_stretches_to_the_collapsed_strut() {
        let auto = it(|s| s.width = LPA::Px(50.0));
        let (d, c, n) = row_of(
            fx(|s| s.width = LPA::Px(200.0)),
            vec![collapsed(item(50.0, 40.0)), auto],
        );
        let t = d.layout();
        assert_eq!(bb(&t, n[1]).height, 40.0);
        assert_eq!(bb(&t, n[1]).x, 0.0);
        assert_eq!(bb(&t, c).height, 40.0);
    }

    #[test]
    fn a_container_of_only_collapsed_items_keeps_its_strut_size() {
        let (d, c, n) = row_of(
            fx(|s| s.width = LPA::Px(200.0)),
            vec![collapsed(item(50.0, 40.0)), collapsed(item(50.0, 15.0))],
        );
        let t = d.layout();
        let root = t.root.as_ref().expect("root");
        assert!(find(root, n[0]).is_none());
        assert!(find(root, n[1]).is_none());
        assert_eq!(bb(&t, c).height, 40.0);
        // The container has no flex items left to place.
        assert!(get(&t, c).children.is_empty());
    }

    #[test]
    fn many_and_deeply_nested_collapsed_items_stay_bounded() {
        let handle = std::thread::Builder::new()
            .stack_size(2 * 1024 * 1024)
            .spawn(|| {
                let mut d = Doc::new();
                let (_, body) = d.html_body();
                // A wide row of many collapsed items.
                let wide = d.el(body, "div", fx(|s| s.width = LPA::Px(500.0)));
                for k in 0..2000 {
                    d.el(
                        wide,
                        "div",
                        collapsed(item(10.0, if k % 2 == 0 { 5.0 } else { 40.0 })),
                    );
                }
                // A deep chain where each flex container has a collapsed sibling, so every
                // level can run a second round at two widths.
                let mut parent = body;
                for k in 0..80 {
                    parent = d.el(
                        parent,
                        "div",
                        fx(|s| {
                            s.flex_direction = if k % 2 == 0 {
                                FlexDirection::Row
                            } else {
                                FlexDirection::Column
                            };
                        }),
                    );
                    d.el(parent, "div", collapsed(item(10.0, 10.0 + k as f32)));
                    d.el(parent, "div", item(5.0, 5.0));
                }
                let start = std::time::Instant::now();
                let t = d.layout();
                assert_finite_box(t.root.as_ref().unwrap());
                start.elapsed()
            })
            .expect("spawn");
        let elapsed = handle.join().expect("no stack overflow");
        assert!(
            elapsed < std::time::Duration::from_secs(20),
            "took {elapsed:?}"
        );
    }
}

// ---------------------------------------------------------------- text-overflow

mod text_overflow {
    use super::*;
    use lode_css::{Direction, TextOverflow};

    /// A clipping block `width` px wide (the fake font is 8 px per character at 16 px, so the
    /// ellipsis is 8 px wide).
    fn clip_block(
        width: f32,
        to: TextOverflow,
        f: impl FnOnce(&mut ComputedStyle),
    ) -> ComputedStyle {
        text_block(width, |s| {
            s.overflow_x = Overflow::Hidden;
            s.overflow_y = Overflow::Hidden;
            s.white_space_collapse = WhiteSpace::Nowrap.collapse();
            s.text_wrap_mode = lode_css::TextWrapMode::Nowrap;
            s.text_overflow = to.into();
            f(s);
        })
    }

    fn lines(style: ComputedStyle, text: &str) -> Vec<String> {
        let mut d = Doc::new();
        let (_, body) = d.html_body();
        let p = d.el(body, "p", style);
        d.text(p, text);
        let t = d.layout();
        line_texts(get(&t, p))
    }

    const LONG: &str = "abcdefghijklmnopqrstuvwxyz";

    /// [`boxed_inline`] with the `nowrap` its clipping parent would pass on.
    fn nowrap_boxed() -> ComputedStyle {
        ComputedStyle {
            white_space_collapse: WhiteSpace::Nowrap.collapse(),
            text_wrap_mode: lode_css::TextWrapMode::Nowrap,
            ..boxed_inline(2.0, 1.0)
        }
    }

    #[test]
    fn overflowing_line_ends_in_an_ellipsis_that_fits() {
        // 80 px: 9 characters (72 px) and the 8 px ellipsis.
        let l = lines(clip_block(80.0, TextOverflow::Ellipsis, |_| {}), LONG);
        assert_eq!(l, ["abcdefghi\u{2026}"]);
        // The line is exactly as wide as the block.
        let mut d = Doc::new();
        let (_, body) = d.html_body();
        let p = d.el(body, "p", clip_block(80.0, TextOverflow::Ellipsis, |_| {}));
        d.text(p, LONG);
        let t = d.layout();
        let line = &get(&t, p).lines[0];
        let e = line.fragments.last().unwrap();
        assert!(approx(e.origin.x + e.width, 80.0), "{e:?}");
        assert!(approx(e.origin.y, line.baseline) && e.visible);
    }

    #[test]
    fn whole_clusters_only_and_odd_widths() {
        // 75 px: 8 characters fit with the ellipsis (64 + 8 = 72), the ninth would need 80.
        let l = lines(clip_block(75.0, TextOverflow::Ellipsis, |_| {}), LONG);
        assert_eq!(l, ["abcdefgh\u{2026}"]);
        // Multi-byte characters are cut at character boundaries.
        let l = lines(
            clip_block(40.0, TextOverflow::Ellipsis, |_| {}),
            "\u{e4}\u{f6}\u{fc}\u{df}\u{e4}\u{f6}\u{fc}\u{df}",
        );
        assert_eq!(l, ["\u{e4}\u{f6}\u{fc}\u{df}\u{2026}"]);
    }

    #[test]
    fn short_text_and_exact_fit_are_untouched() {
        let s = clip_block(80.0, TextOverflow::Ellipsis, |_| {});
        assert_eq!(lines(s.clone(), "abc"), ["abc"]);
        assert_eq!(lines(s, "abcdefghij"), ["abcdefghij"]);
    }

    #[test]
    fn clip_and_visible_overflow_add_no_ellipsis() {
        let clip = clip_block(80.0, TextOverflow::Clip, |_| {});
        assert_eq!(lines(clip, LONG), [LONG]);
        let visible = clip_block(80.0, TextOverflow::Ellipsis, |s| {
            s.overflow_x = Overflow::Visible;
            s.overflow_y = Overflow::Visible;
        });
        assert_eq!(lines(visible, LONG), [LONG]);
        // `scroll`, `auto` and `clip` overflow all qualify.
        for o in [Overflow::Scroll, Overflow::Auto, Overflow::Clip] {
            let s = clip_block(80.0, TextOverflow::Ellipsis, |s| s.overflow_x = o);
            assert_eq!(lines(s, LONG), ["abcdefghi\u{2026}"], "{o:?}");
        }
    }

    #[test]
    fn wrapping_text_only_gets_an_ellipsis_on_lines_that_overflow() {
        let wrap = |s: &mut ComputedStyle| {
            s.white_space_collapse = WhiteSpace::Normal.collapse();
            s.text_wrap_mode = lode_css::TextWrapMode::Wrap;
        };
        let s = clip_block(80.0, TextOverflow::Ellipsis, wrap);
        // Everything wraps and fits: nothing changes.
        assert_eq!(lines(s.clone(), "aaaa bbbb cccc"), ["aaaa bbbb", "cccc"]);
        // The unbreakable word overflows its line; the others do not.
        assert_eq!(
            lines(s, "aa bbbbbbbbbbbbbbbb cc"),
            ["aa", "bbbbbbbbb\u{2026}", "cc"]
        );
    }

    #[test]
    fn every_overflowing_line_after_forced_breaks_gets_one() {
        let s = clip_block(80.0, TextOverflow::Ellipsis, |s| {
            s.white_space_collapse = WhiteSpace::Pre.collapse()
        });
        assert_eq!(
            lines(s, "abcdefghijklmnop\nxy\nabcdefghijklmnop"),
            ["abcdefghi\u{2026}", "xy", "abcdefghi\u{2026}"]
        );
    }

    #[test]
    fn text_of_child_elements_is_cut_too() {
        let mut d = Doc::new();
        let (_, body) = d.html_body();
        let p = d.el(body, "p", clip_block(80.0, TextOverflow::Ellipsis, |_| {}));
        d.text(p, "ab");
        let s = d.el(p, "span", inline());
        d.text(s, "cdefghijklmnop");
        let t = d.layout();
        assert_eq!(line_texts(get(&t, p)), ["abcdefghi\u{2026}"]);
    }

    #[test]
    fn inline_element_boxes_end_where_the_text_ends() {
        let mut d = Doc::new();
        let (_, body) = d.html_body();
        let p = d.el(body, "p", clip_block(80.0, TextOverflow::Ellipsis, |_| {}));
        d.text(p, "ab ");
        let s = d.el(p, "span", nowrap_boxed());
        d.text(s, "cdefghijkl");
        let t = d.layout();
        let line = &get(&t, p).lines[0];
        assert_eq!(line_texts(get(&t, p)), ["ab cdefg\u{2026}"]);
        let b = &line.inline_boxes[0];
        // Starts at 24, text from 27 to 67; the end edge went with the removed text.
        assert!(
            approx(b.rect.x, 24.0) && approx(b.rect.width, 43.0),
            "{b:?}"
        );
        assert_eq!(b.border.right, 0.0);
        let e = line.fragments.last().unwrap();
        assert!(approx(e.origin.x, 67.0));
    }

    #[test]
    fn an_element_that_fits_keeps_its_box_and_end_edge() {
        // "ab " + span "cd" with 3 px edges ends at 46; the text after it is cut.
        let mut d = Doc::new();
        let (_, body) = d.html_body();
        let p = d.el(body, "p", clip_block(80.0, TextOverflow::Ellipsis, |_| {}));
        d.text(p, "ab ");
        let s = d.el(p, "span", nowrap_boxed());
        d.text(s, "cd");
        d.text(p, "efghijklmnopqrstuv");
        let t = d.layout();
        let line = &get(&t, p).lines[0];
        let b = &line.inline_boxes[0];
        assert!(approx(b.rect.width, 22.0), "{b:?}");
        assert_eq!(b.border.right, 1.0);
        assert_eq!(line_texts(get(&t, p)), ["ab cdefg\u{2026}"]);
    }

    #[test]
    fn an_element_that_starts_after_the_cut_loses_its_box() {
        let mut d = Doc::new();
        let (_, body) = d.html_body();
        let p = d.el(body, "p", clip_block(80.0, TextOverflow::Ellipsis, |_| {}));
        d.text(p, "abcdefghijklmnop");
        let s = d.el(p, "span", nowrap_boxed());
        d.text(s, "xyz");
        let t = d.layout();
        let line = &get(&t, p).lines[0];
        assert!(line.inline_boxes.iter().all(|b| b.silent), "{line:?}");
        assert_eq!(line_texts(get(&t, p)), ["abcdefghi\u{2026}"]);
    }

    #[test]
    fn atomic_inlines_that_do_not_fit_are_removed() {
        let mut d = Doc::new();
        let (_, body) = d.html_body();
        let p = d.el(body, "p", clip_block(80.0, TextOverflow::Ellipsis, |_| {}));
        d.text(p, "ab");
        let b = d.el(p, "span", ib_with(|s| s.width = LPA::Px(100.0)));
        d.text(b, "x");
        let t = d.layout();
        assert!(get(&t, p).lines[0].atomics.is_empty());
        assert_eq!(line_texts(get(&t, p)), ["ab\u{2026}"]);
        // One that fits stays, and the text after it is cut.
        let mut d = Doc::new();
        let (_, body) = d.html_body();
        let p = d.el(body, "p", clip_block(80.0, TextOverflow::Ellipsis, |_| {}));
        d.text(p, "ab");
        let b = d.el(p, "span", ib_with(|s| s.width = LPA::Px(20.0)));
        d.text(b, "x");
        d.text(p, "cdefghijklmnop");
        let t = d.layout();
        let line = &get(&t, p).lines[0];
        assert_eq!(line.atomics.len(), 1);
        assert_eq!(line.atomics[0].before_fragment, 1);
        assert_eq!(line_texts(get(&t, p)), ["abcdef\u{2026}"]);
    }

    #[test]
    fn a_block_too_narrow_for_the_ellipsis_still_gets_it_at_the_line_start() {
        let l = lines(clip_block(4.0, TextOverflow::Ellipsis, |_| {}), LONG);
        assert_eq!(l, ["\u{2026}"]);
    }

    #[test]
    fn anonymous_blocks_inside_a_clipping_block_get_the_ellipsis() {
        let mut d = Doc::new();
        let (_, body) = d.html_body();
        let outer = d.el(
            body,
            "div",
            clip_block(80.0, TextOverflow::Ellipsis, |_| {}),
        );
        d.text(outer, LONG);
        let inner = d.el(outer, "div", block());
        d.text(inner, "short");
        let t = d.layout();
        let anon = &get(&t, outer).children[0];
        assert_eq!(anon.kind, crate::BoxKind::AnonymousBlock);
        assert_eq!(line_texts(anon), ["abcdefghi\u{2026}"]);
        // Without a clipping parent the anonymous block is untouched.
        let mut d = Doc::new();
        let (_, body) = d.html_body();
        let outer = d.el(
            body,
            "div",
            text_block(80.0, |s| {
                s.white_space_collapse = WhiteSpace::Nowrap.collapse();
                s.text_wrap_mode = lode_css::TextWrapMode::Nowrap;
                s.text_overflow = TextOverflow::Ellipsis.into();
            }),
        );
        d.text(outer, LONG);
        let inner = d.el(outer, "div", block());
        d.text(inner, "short");
        let t = d.layout();
        assert_eq!(line_texts(&get(&t, outer).children[0]), [LONG]);
    }

    #[test]
    fn two_values_apply_to_the_line_left_and_line_right_edges() {
        use lode_css::TextOverflowSide::{Clip, Ellipsis};
        let pair = |left, right| TextOverflow::Pair { left, right };
        let ltr = |to| clip_block(80.0, to, |_| {});
        // In an ltr block the line overflows its right edge (line-right is the second value).
        assert_eq!(
            lines(ltr(pair(Clip, Ellipsis)), LONG),
            ["abcdefghi\u{2026}"]
        );
        assert_eq!(lines(ltr(pair(Ellipsis, Clip)), LONG), [LONG]);
        assert_eq!(
            lines(ltr(pair(Ellipsis, Ellipsis)), LONG),
            ["abcdefghi\u{2026}"]
        );
        // In an rtl block it overflows its left edge (line-left is the first value).
        let rtl = |to| clip_block(80.0, to, |s| s.direction = Direction::Rtl);
        assert_eq!(
            lines(rtl(pair(Ellipsis, Clip)), LONG),
            ["rstuvwxyz\u{2026}"]
        );
        assert_eq!(lines(rtl(pair(Clip, Ellipsis)), LONG), [LONG]);
        assert_eq!(
            lines(rtl(pair(Ellipsis, Ellipsis)), LONG),
            ["rstuvwxyz\u{2026}"]
        );
    }

    #[test]
    fn string_values_replace_the_end_with_the_given_string() {
        let string = |v: &str| TextOverflow::String(std::sync::Arc::from(v));
        // "..." is 24 px: 7 characters (56 px) and the string (24 px) fit in 80 px.
        assert_eq!(
            lines(clip_block(80.0, string("..."), |_| {}), LONG),
            ["abcdefg..."]
        );
        // "-" is 8 px: 9 characters and "-" fill 80 px.
        assert_eq!(
            lines(clip_block(80.0, string("-"), |_| {}), LONG),
            ["abcdefghi-"]
        );
        // An rtl block puts the string at the left end.
        assert_eq!(
            lines(
                clip_block(80.0, string("<-"), |s| s.direction = Direction::Rtl),
                LONG
            ),
            ["stuvwxyz<-"]
        );
        // An empty string takes no room: 10 characters fit.
        assert_eq!(
            lines(clip_block(80.0, string(""), |_| {}), LONG),
            ["abcdefghij"]
        );
        // Forced breaks collapse to a space, and spaces around them go.
        assert_eq!(
            lines(clip_block(80.0, string("a\n  b"), |_| {}), LONG),
            ["abcdefga b"]
        );
        // Between two East Asian wide characters the break vanishes.
        assert_eq!(
            lines(clip_block(80.0, string("\u{3042}\n\u{3044}"), |_| {}), LONG),
            ["abcdefgh\u{3042}\u{3044}"]
        );
    }

    #[test]
    fn both_line_edges_can_be_marked() {
        use lode_css::TextOverflowSide::Ellipsis;
        let mut d = Doc::new();
        let (_, body) = d.html_body();
        let style = clip_block(
            80.0,
            TextOverflow::Pair {
                left: Ellipsis,
                right: Ellipsis,
            },
            |s| {
                s.hanging_punctuation = lode_css::HangingPunctuation {
                    first: true,
                    ..Default::default()
                };
            },
        );
        let p = d.el(body, "p", style);
        // The opening bracket hangs 8 px left of the line, so both edges overflow.
        d.text(p, "(abcdefghijklmnopqrstuvwxyz");
        let t = d.layout();
        let line = &get(&t, p).lines[0];
        assert_eq!(line_texts(get(&t, p)), ["\u{2026}bcdefghi\u{2026}"]);
        let first = &line.fragments[0];
        let last = line.fragments.last().unwrap();
        assert!(
            approx(first.origin.x, 0.0) && approx(first.width, 8.0),
            "{first:?}"
        );
        assert!(
            approx(last.origin.x, 72.0) && approx(last.width, 8.0),
            "{last:?}"
        );
    }
}

// ---------------------------------------------------------------- synthetic oblique

#[test]
fn italic_text_keeps_its_layout_and_carries_the_skew() {
    use lode_css::FontStyle;
    let frag = |style: FontStyle| {
        let mut d = Doc::new();
        let (_, body) = d.html_body();
        let p = d.el(
            body,
            "p",
            ComputedStyle {
                font_style: style,
                ..block()
            },
        );
        d.text(p, "hello world");
        let tree = d.layout();
        let b = get(&tree, p);
        (b.dimensions.content, first_fragment(b).clone())
    };
    let (rect_n, n) = frag(FontStyle::Normal);
    let (rect_i, i) = frag(FontStyle::Italic);
    assert_eq!(rect_n, rect_i);
    assert_eq!(
        (n.origin, n.width, &n.glyphs),
        (i.origin, i.width, &i.glyphs)
    );
    assert_eq!(n.skew, 0.0);
    assert_eq!(i.skew, FontStyle::Italic.skew());
    assert!(frag(FontStyle::Oblique(-10.0)).1.skew < 0.0);
}

// ---- LayoutCache ----

/// Paragraphs with inline elements, a tab and repeated words, so that nodes shape several
/// segments each. Returns the document, its text nodes and its elements.
fn cache_doc() -> (Doc, Vec<NodeId>, Vec<NodeId>) {
    let mut d = Doc::new();
    let (html, body) = d.html_body();
    let (mut texts, mut els) = (Vec::new(), vec![html, body]);
    for i in 0..6 {
        let p = d.el(body, "p", block());
        els.push(p);
        texts.push(d.text(
            p,
            &format!("alpha beta gamma delta {i} epsilon zeta eta theta iota "),
        ));
        let b = d.el(p, "b", inline());
        els.push(b);
        texts.push(d.text(b, "kappa lambda\tmu nu xi omicron pi rho sigma "));
        texts.push(d.text(p, "tau upsilon phi chi psi omega alpha beta gamma delta"));
    }
    (d, texts, els)
}

fn layout_cached_at(d: &Doc, w: f32, cache: &crate::LayoutCache) -> LayoutTree {
    let size = Size {
        width: w,
        height: 600.0,
    };
    layout_with(&d.doc, &d.styles, &FakeText, size, Some(cache))
}

fn uncached_at(d: &Doc, w: f32) -> LayoutTree {
    d.layout_at(Size {
        width: w,
        height: 600.0,
    })
}

#[test]
fn cached_layout_equals_uncached_at_every_width() {
    let (d, _, _) = cache_doc();
    let cache = crate::LayoutCache::new();
    for w in [800.0, 333.0, 120.0, 800.0, 57.0, 333.0] {
        assert_eq!(
            layout_cached_at(&d, w, &cache),
            uncached_at(&d, w),
            "width {w}"
        );
    }
    assert!(!cache.is_empty());
}

#[test]
fn shrink_to_fit_measuring_shares_the_shaping_cache() {
    // Inline blocks are measured (min/max-content) before they are laid out: both go through
    // the cache, tabs included, and give what a layout without it gives.
    let mut d = Doc::new();
    let (_, body) = d.html_body();
    let p = para(&mut d, body, None);
    for text in [
        "alpha beta gamma",
        "kappa\tlambda mu",
        "alpha beta gamma delta",
    ] {
        let b = d.el(p, "span", ib());
        d.text(b, text);
        d.text(p, " nu ");
    }
    let cache = crate::LayoutCache::new();
    for w in [800.0, 120.0, 57.0, 800.0] {
        assert_eq!(
            layout_cached_at(&d, w, &cache),
            uncached_at(&d, w),
            "width {w}"
        );
    }
    let entries = cache.len();
    assert!(entries > 5, "{entries}");
    layout_cached_at(&d, 333.0, &cache);
    assert_eq!(cache.len(), entries, "measuring again adds nothing");
}

#[test]
fn a_relayout_reuses_the_cache_instead_of_adding_to_it() {
    let (d, _, _) = cache_doc();
    let cache = crate::LayoutCache::new();
    layout_cached_at(&d, 800.0, &cache);
    let (entries, bytes) = (cache.len(), cache.bytes());
    assert!(entries > 20, "{entries}");
    // Every shaped slice of the narrower layout is one of the first layout's.
    layout_cached_at(&d, 200.0, &cache);
    assert_eq!((cache.len(), cache.bytes()), (entries, bytes));
    cache.clear();
    assert!(cache.is_empty());
}

#[test]
fn edited_text_and_restyled_fonts_never_use_stale_entries() {
    let (mut d, texts, els) = cache_doc();
    let cache = crate::LayoutCache::new();
    layout_cached_at(&d, 300.0, &cache);
    // Same node, different text.
    assert!(d.doc.set_text(
        texts[0],
        "completely different words here and some more of them"
    ));
    // Same nodes, different font size and letter spacing.
    for el in els {
        let mut style = d.styles.get(el).cloned().unwrap();
        style.font_size = 23.0;
        style.letter_spacing = 1.5;
        d.styles.set(el, style);
    }
    for w in [300.0, 90.0] {
        assert_eq!(
            layout_cached_at(&d, w, &cache),
            uncached_at(&d, w),
            "width {w}"
        );
    }
}

// ---------------------------------------------------------------- inline-level relative offsets
//
// Fake metrics at 16px: 8px per character, a line is 19.2px tall with its baseline 14.4px below
// its top.

mod inline_relative {
    use super::*;

    fn rel(top: LPA, right: LPA, bottom: LPA, left: LPA, mut s: ComputedStyle) -> ComputedStyle {
        s.position = Position::Relative;
        s.inset = Edges {
            top,
            right,
            bottom,
            left,
        };
        s
    }

    const AUTO: LPA = LPA::Auto;

    /// `<p>ab<span style>cd</span>ef</p>`; returns the tree and p.
    fn spanned(style: ComputedStyle) -> (LayoutTree, NodeId) {
        let mut d = Doc::new();
        let (_, body) = d.html_body();
        let p = para(&mut d, body, None);
        d.text(p, "ab");
        let s = d.el(p, "span", style);
        d.text(s, "cd");
        d.text(p, "ef");
        (d.layout(), p)
    }

    /// The origins of the fragments of the line.
    fn origins(t: &LayoutTree, p: NodeId) -> Vec<(f32, f32)> {
        let l = &get(t, p).lines[0];
        l.fragments
            .iter()
            .map(|f| (f.origin.x, f.origin.y))
            .collect()
    }

    #[test]
    fn a_relative_inline_moves_its_text_only() {
        let (t0, p) = spanned(inline());
        let (t1, p1) = spanned(rel(LPA::Px(5.0), AUTO, AUTO, LPA::Px(10.0), inline()));
        let (a, b) = (origins(&t0, p), origins(&t1, p1));
        assert_eq!(a.len(), 3);
        assert_eq!(b.len(), 3);
        assert_eq!(a[0], b[0], "text before is not moved");
        assert_eq!(a[2], b[2], "text after is not moved");
        assert!(
            approx(b[1].0, a[1].0 + 10.0) && approx(b[1].1, a[1].1 + 5.0),
            "{a:?} {b:?}"
        );
        let (la, lb) = (&get(&t0, p).lines[0], &get(&t1, p1).lines[0]);
        assert!(approx(la.rect.height, lb.rect.height) && approx(la.baseline, lb.baseline));
    }

    #[test]
    fn right_and_bottom_move_the_other_way_and_left_wins() {
        let (t0, p) = spanned(inline());
        let (t1, p1) = spanned(rel(AUTO, LPA::Px(7.0), LPA::Px(3.0), AUTO, inline()));
        let (a, b) = (origins(&t0, p), origins(&t1, p1));
        assert!(
            approx(b[1].0, a[1].0 - 7.0) && approx(b[1].1, a[1].1 - 3.0),
            "{a:?} {b:?}"
        );
        let (t2, p2) = spanned(rel(
            LPA::Px(2.0),
            LPA::Px(7.0),
            LPA::Px(3.0),
            LPA::Px(4.0),
            inline(),
        ));
        let c = origins(&t2, p2);
        assert!(
            approx(c[1].0, a[1].0 + 4.0) && approx(c[1].1, a[1].1 + 2.0),
            "{a:?} {c:?}"
        );
    }

    #[test]
    fn auto_insets_and_static_elements_are_not_moved() {
        let (t0, p) = spanned(inline());
        let (t1, p1) = spanned(rel(AUTO, AUTO, AUTO, AUTO, inline()));
        assert_eq!(origins(&t0, p), origins(&t1, p1));
        let mut s = inline();
        s.inset.left = LPA::Px(10.0);
        let (t2, p2) = spanned(s);
        assert_eq!(origins(&t0, p), origins(&t2, p2), "`left` needs a position");
    }

    #[test]
    fn nested_offsets_add_up_and_the_box_moves_with_the_text() {
        let mut d = Doc::new();
        let (_, body) = d.html_body();
        let p = para(&mut d, body, None);
        let bg = |mut s: ComputedStyle| {
            s.background_color = lode_css::Color::rgb(255, 0, 0);
            s
        };
        let outer = d.el(
            p,
            "span",
            bg(rel(LPA::Px(1.0), AUTO, AUTO, LPA::Px(10.0), inline())),
        );
        let inner = d.el(
            outer,
            "span",
            rel(LPA::Px(2.0), AUTO, AUTO, LPA::Px(20.0), inline()),
        );
        d.text(inner, "xy");
        d.text(outer, "z");
        let t = d.layout();
        let l = &get(&t, p).lines[0];
        assert_eq!(l.fragments.len(), 2);
        let x = l.fragments[0].origin;
        assert!(approx(x.x, 30.0), "{}", x.x);
        assert!(approx(x.y, l.baseline + 3.0));
        // `z` follows `xy` in layout, and only the outer offset applies to it.
        let z = l.fragments[1].origin;
        assert!(approx(z.x, 10.0 + 16.0), "{}", z.x);
        assert!(approx(z.y, l.baseline + 1.0));
        let b = &l.inline_boxes[0];
        assert!(
            approx(b.rect.x, 10.0) && approx(b.rect.width, 24.0),
            "{:?}",
            b.rect
        );
    }

    #[test]
    fn a_relative_atomic_inline_is_moved_without_moving_the_line() {
        let build = |style: ComputedStyle| {
            let mut d = Doc::new();
            let (_, body) = d.html_body();
            let p = para(&mut d, body, None);
            d.text(p, "a ");
            let b = d.el(p, "span", style);
            d.text(b, "hello");
            d.text(p, " z");
            let t = d.layout();
            let l = &get(&t, p).lines[0];
            let c = l.atomics[0].layout.dimensions.content;
            let after = l.fragments.last().unwrap().origin;
            (c.x, c.y, after.x, l.rect.height)
        };
        let plain = build(ib());
        let moved = build(rel(LPA::Px(6.0), AUTO, AUTO, LPA::Px(9.0), ib()));
        assert!(approx(moved.0, plain.0 + 9.0) && approx(moved.1, plain.1 + 6.0));
        assert_eq!(
            (moved.2, moved.3),
            (plain.2, plain.3),
            "siblings and the line stay"
        );
    }
}

// ---------------------------------------------------------------- empty inline boxes

mod empty_inline {
    use super::*;

    fn lh(px: f32) -> ComputedStyle {
        ComputedStyle {
            line_height: LineHeight::Px(px),
            ..inline()
        }
    }

    fn p_lh(px: f32) -> ComputedStyle {
        ComputedStyle {
            line_height: LineHeight::Px(px),
            ..block()
        }
    }

    /// `<p>[<span style></span>]x</p>` with the paragraph's own style; the line height.
    fn height(p_style: ComputedStyle, span: Option<ComputedStyle>) -> f32 {
        let mut d = Doc::new();
        let (_, body) = d.html_body();
        let p = d.el(body, "p", p_style);
        if let Some(s) = span {
            d.el(p, "span", s);
        }
        d.text(p, "x");
        let t = d.layout();
        let b = get(&t, p);
        assert_eq!(b.lines.len(), 1);
        b.lines[0].rect.height
    }

    #[test]
    fn an_empty_inline_with_a_taller_line_height_grows_the_line() {
        assert!(approx(height(p_lh(16.0), None), 16.0));
        assert!(approx(height(p_lh(16.0), Some(lh(48.0))), 48.0));
    }

    #[test]
    fn an_empty_inline_with_a_smaller_line_height_does_not_shrink_it() {
        assert!(approx(height(p_lh(40.0), Some(lh(10.0))), 40.0));
    }

    #[test]
    fn an_empty_inline_with_a_bigger_font_grows_the_line() {
        let big = ComputedStyle {
            font_size: 48.0,
            ..lh(48.0)
        };
        assert!(approx(height(p_lh(16.0), Some(big)), 48.0));
    }

    #[test]
    fn an_empty_inline_on_an_otherwise_empty_line_makes_no_taller_line() {
        let mut d = Doc::new();
        let (_, body) = d.html_body();
        let p = d.el(body, "p", p_lh(16.0));
        d.el(p, "span", lh(48.0));
        let t = d.layout();
        assert!(get(&t, p).lines.iter().all(|l| l.rect.height <= 16.0));
    }

    #[test]
    fn a_boxed_inline_counts_even_when_its_text_has_a_smaller_line_height() {
        // `<p lh16><span bg lh40><span lh8>x</span></span></p>`: the outer inline box is 40 tall.
        let mut d = Doc::new();
        let (_, body) = d.html_body();
        let p = d.el(body, "p", p_lh(16.0));
        let outer = d.el(
            p,
            "span",
            ComputedStyle {
                background_color: lode_css::Color::rgb(0, 0, 255),
                ..lh(40.0)
            },
        );
        let inner = d.el(outer, "span", lh(8.0));
        d.text(inner, "x");
        let t = d.layout();
        assert!(approx(get(&t, p).lines[0].rect.height, 40.0));
    }
}

// ---------- hanging-punctuation (fake metrics at 16px: 8px per character) ----------

fn hang_block(width: f32, hp: lode_css::HangingPunctuation) -> ComputedStyle {
    text_block(width, |s| s.hanging_punctuation = hp)
}

fn hp(first: bool, last: bool, end: lode_css::HangingEnd) -> lode_css::HangingPunctuation {
    lode_css::HangingPunctuation { first, last, end }
}

fn first_line_x(text: &str, width: f32, style: lode_css::HangingPunctuation) -> (f32, f32) {
    let mut d = Doc::new();
    let (_, body) = d.html_body();
    let p = d.el(body, "p", hang_block(width, style));
    d.text(p, text);
    let t = d.layout();
    let f = &get(&t, p).lines[0].fragments[0];
    (f.origin.x, f.width)
}

#[test]
fn first_hangs_an_opening_quote_left_of_the_line_box() {
    use lode_css::HangingEnd::None as N;
    assert_eq!(
        first_line_x("\u{201C}ab", 200.0, hp(false, false, N)).0,
        0.0
    );
    assert_eq!(
        first_line_x("\u{201C}ab", 200.0, hp(true, false, N)).0,
        -8.0
    );
    assert_eq!(first_line_x("(ab", 200.0, hp(true, false, N)).0, -8.0);
    // Not an opening character: nothing hangs.
    assert_eq!(first_line_x("ab(", 200.0, hp(true, false, N)).0, 0.0);
    // A closing quote does not hang at the start.
    assert_eq!(first_line_x("\u{201D}ab", 200.0, hp(true, false, N)).0, 0.0);
}

#[test]
fn first_applies_to_the_first_line_only() {
    use lode_css::HangingEnd::None as N;
    let mut d = Doc::new();
    let (_, body) = d.html_body();
    let p = d.el(body, "p", hang_block(40.0, hp(true, false, N)));
    d.text(p, "\"ab \"cd");
    let t = d.layout();
    let pb = get(&t, p);
    assert_eq!(pb.lines.len(), 2);
    assert_eq!(pb.lines[0].fragments[0].origin.x, -8.0);
    assert_eq!(pb.lines[1].fragments[0].origin.x, 0.0);
}

#[test]
fn first_keeps_a_centered_line_centered_without_the_hanging_glyph() {
    use lode_css::HangingEnd::None as N;
    let mut d = Doc::new();
    let (_, body) = d.html_body();
    let p = d.el(
        body,
        "p",
        text_block(100.0, |s| {
            s.hanging_punctuation = hp(true, false, N);
            s.text_align = TextAlign::Center;
        }),
    );
    d.text(p, "\"abc");
    let t = d.layout();
    // "abc" is 24px wide and centered in 100px: it starts at 38, the quote at 30.
    assert_eq!(get(&t, p).lines[0].fragments[0].origin.x, 30.0);
}

#[test]
fn last_hangs_a_closing_bracket_right_aligned() {
    use lode_css::HangingEnd::None as N;
    let right = |h| {
        let mut d = Doc::new();
        let (_, body) = d.html_body();
        let p = d.el(
            body,
            "p",
            text_block(100.0, |s| {
                s.hanging_punctuation = h;
                s.text_align = TextAlign::Right;
            }),
        );
        d.text(p, "ab)");
        let t = d.layout();
        get(&t, p).lines[0].fragments[0].origin.x
    };
    assert_eq!(right(hp(false, false, N)), 76.0);
    // "ab" ends at the right edge (100); the bracket sticks out.
    assert_eq!(right(hp(false, true, N)), 84.0);
}

#[test]
fn force_end_hangs_a_stop_or_comma_and_allow_end_only_on_overflow() {
    use lode_css::HangingEnd::{Allow, Force};
    let right = |text: &str, width: f32, h| {
        let mut d = Doc::new();
        let (_, body) = d.html_body();
        let p = d.el(
            body,
            "p",
            text_block(width, |s| {
                s.hanging_punctuation = h;
                s.text_align = TextAlign::Right;
            }),
        );
        d.text(p, text);
        let t = d.layout();
        get(&t, p).lines[0].fragments[0].origin.x
    };
    assert_eq!(right("ab,", 100.0, hp(false, false, Force)), 84.0);
    assert_eq!(right("ab.", 100.0, hp(false, false, Force)), 84.0);
    // Fits: `allow-end` does not hang.
    assert_eq!(right("ab,", 100.0, hp(false, false, Allow)), 76.0);
    // An unbreakable word with its comma, 4 characters in 24px: the comma hangs.
    // The fragment origin is 0.0 (the line is 24px wide, the comma hangs outside it).
    assert_eq!(right("abc,", 24.0, hp(false, false, Allow)), 0.0);
    // A letter at the end never hangs.
    assert_eq!(right("abc", 100.0, hp(false, false, Force)), 76.0);
}

#[test]
fn hanging_punctuation_is_ignored_next_to_inline_edges() {
    use lode_css::HangingEnd::None as N;
    let mut d = Doc::new();
    let (_, body) = d.html_body();
    let p = d.el(body, "p", hang_block(200.0, hp(true, false, N)));
    let span = d.el(
        p,
        "span",
        ComputedStyle {
            padding: Edges {
                left: LP::Px(4.0),
                ..Edges::all(LP::Px(0.0))
            },
            ..inline()
        },
    );
    d.text(span, "\"ab");
    let t = d.layout();
    let f = &get(&t, p).lines[0].fragments[0];
    assert_eq!(f.origin.x, 4.0);
}

fn drop_cap_layout_with<T: TextSystem>(
    css: &str,
    text: &str,
    text_system: &T,
) -> (LayoutTree, NodeId) {
    let mut d = Document::new();
    let root = d.root();
    let html = d.create_element("html", vec![]);
    d.append_child(root, html).unwrap();
    let head = d.create_element("head", vec![]);
    d.append_child(html, head).unwrap();
    let style = d.create_element("style", vec![]);
    d.append_child(head, style).unwrap();
    let s = d.create_text(css);
    d.append_child(style, s).unwrap();
    let body = d.create_element("body", vec![]);
    d.append_child(html, body).unwrap();
    let p = d.create_element("p", vec![]);
    d.append_child(body, p).unwrap();
    let t = d.create_text(text);
    d.append_child(p, t).unwrap();
    let author = lode_css::author_stylesheets(&d);
    let mut sheets: Vec<&lode_css::Stylesheet> = vec![lode_css::user_agent_stylesheet()];
    sheets.extend(author.iter());
    let styles = lode_css::compute_styles(&d, &sheets);
    let tree = layout_with(&d, &styles, text_system, VIEWPORT, None);
    (tree, p)
}

fn drop_cap_layout(css: &str, text: &str) -> (LayoutTree, NodeId) {
    drop_cap_layout_with(css, text, &FakeText)
}

const DROP_CAP: &str =
    "html,body{margin:0;padding:0}p{margin:0;width:200px;font-size:16px;line-height:16px}";
const DROP_TEXT: &str =
    "Hello world this is a drop cap paragraph with enough text to wrap over four lines";

/// The font size of an N-line drop cap in the `DROP_CAP` block with `FakeText`'s 0.7 em cap
/// height (CSS Inline Layout 3 §7.5.3): `((N - 1) * line-height + 0.7 * 16px) / 0.7`.
fn cap_font_size(lines: f32) -> f32 {
    ((lines - 1.0) * 16.0 + 0.7 * 16.0) / 0.7
}

#[test]
fn initial_letter_sizes_the_letter_and_wraps_lines_1_to_n() {
    let css = format!("{DROP_CAP}p::first-letter{{initial-letter:3}}");
    let (tree, p) = drop_cap_layout(&css, DROP_TEXT);
    let pb = get(&tree, p);
    // A 3-line cap: cap height = 2 * 16px + 0.7 * 16px = 43.2px, so the font size is
    // 43.2 / 0.7 = 61.71px and the letter is half an em wide.
    let fs = cap_font_size(3.0);
    let width = 0.5 * fs;
    assert_eq!(pb.lines.len(), 4);
    let f = &pb.lines[0].fragments[0];
    assert_eq!(f.text.as_ref(), "H");
    assert!(approx(f.font_size, fs));
    assert!(approx(f.width, width));
    // Under alignment: the cap's baseline is the third line's baseline (12.8 + 2 * 16).
    assert!(approx(f.origin.x, 0.0) && approx(f.origin.y, 44.8));
    // The rest of the first line sits to the right of the cap.
    assert!(approx(pb.lines[0].fragments[1].origin.x, width));
    assert_eq!(pb.lines[0].fragments[1].font_size, 16.0);
    // Lines 2 and 3 start beside the cap; line 4 is full width.
    assert!(approx(pb.lines[1].rect.x, width) && approx(pb.lines[1].rect.width, 200.0 - width));
    assert!(approx(pb.lines[2].rect.x, width) && approx(pb.lines[2].rect.width, 200.0 - width));
    assert!(approx(pb.lines[3].rect.x, 0.0) && approx(pb.lines[3].rect.width, 200.0));
    assert!(approx(pb.lines[1].fragments[0].origin.x, width));
    assert!(approx(pb.lines[3].fragments[0].origin.x, 0.0));
    // The cap does not make line 1 taller: every line is 16px high.
    for l in &pb.lines {
        assert!(approx(l.rect.height, 16.0));
    }
    assert!(approx(pb.dimensions.content.height, 64.0));
}

#[test]
fn initial_letter_sinks_fewer_lines_than_it_spans() {
    // `3 1`: 3 lines tall but sinks 1 line, so it rises 2 lines above the block and only
    // the first line wraps beside it. Its top would be at -30.4px, so the line moves down
    // to put the cap's top at the block's content edge.
    let css = format!("{DROP_CAP}p::first-letter{{initial-letter:3 1}}");
    let (tree, p) = drop_cap_layout(&css, DROP_TEXT);
    let pb = get(&tree, p);
    let f = &pb.lines[0].fragments[0];
    assert!(approx(f.font_size, cap_font_size(3.0)));
    assert!(approx(pb.lines[0].rect.y, 30.4));
    assert!(approx(f.origin.y, 43.2));
    assert!(approx(
        pb.lines[0].fragments[1].origin.x,
        0.5 * cap_font_size(3.0)
    ));
    assert!(approx(pb.lines[1].rect.x, 0.0) && approx(pb.lines[1].rect.width, 200.0));
    for l in &pb.lines {
        assert!(approx(l.rect.height, 16.0));
    }
}

#[test]
fn initial_letter_sunk_and_raised_forms_from_the_full_grammar() {
    // `3 2`: spans 3 lines and sinks 2, so lines 1 and 2 wrap beside it and line 3 is full.
    let css = format!("{DROP_CAP}p::first-letter{{initial-letter:3 2}}");
    let (tree, p) = drop_cap_layout(&css, DROP_TEXT);
    let pb = get(&tree, p);
    let fs = cap_font_size(3.0);
    let width = 0.5 * fs;
    let f = &pb.lines[0].fragments[0];
    assert!(approx(f.font_size, fs));
    // Under alignment puts the baseline on the second line's baseline (12.8 + 16) and
    // shifts it there; the top (-14.4px) is clamped to the block's content edge.
    assert!(approx(pb.lines[0].rect.y, 14.4));
    assert!(approx(f.origin.y, 43.2));
    assert!(approx(pb.lines[0].fragments[1].origin.x, width));
    assert!(approx(pb.lines[1].rect.x, width) && approx(pb.lines[1].rect.width, 200.0 - width));
    assert!(approx(pb.lines[2].rect.x, 0.0) && approx(pb.lines[2].rect.width, 200.0));
    // `raise 3` (keyword first) is a sink of one line, like `3 raise` and `3 1`.
    for decl in ["raise 3", "3 raise", "3 1"] {
        let css = format!("{DROP_CAP}p::first-letter{{initial-letter:{decl}}}");
        let (tree, p) = drop_cap_layout(&css, DROP_TEXT);
        let pb = get(&tree, p);
        let f = &pb.lines[0].fragments[0];
        assert!(approx(f.font_size, fs), "{decl}");
        assert!(approx(pb.lines[0].rect.y, 30.4), "{decl}");
        assert!(approx(f.origin.y, 43.2), "{decl}");
        assert!(approx(pb.lines[0].fragments[1].origin.x, width), "{decl}");
        assert!(approx(pb.lines[1].rect.x, 0.0), "{decl}");
    }
}

#[test]
fn initial_letter_default_sink_is_the_floor_of_its_size() {
    // `2.5` sinks 2 lines (`floor(2.5)`). Its cap height is 1.5 * 16px + 11.2px = 35.2px
    // (font size 50.29px); under alignment puts the baseline on line 2 (12.8 + 16) and the
    // top (-6.4px) is clamped to the block's content edge.
    let css = format!("{DROP_CAP}p::first-letter{{initial-letter:2.5}}");
    let (tree, p) = drop_cap_layout(&css, DROP_TEXT);
    let pb = get(&tree, p);
    let fs = cap_font_size(2.5);
    let width = 0.5 * fs;
    let f = &pb.lines[0].fragments[0];
    assert!(approx(f.font_size, fs));
    assert!(approx(f.width, width));
    assert!(approx(pb.lines[0].rect.y, 6.4));
    assert!(approx(f.origin.y, 35.2));
    assert!(approx(pb.lines[0].fragments[1].origin.x, width));
    assert!(approx(pb.lines[1].rect.x, width) && approx(pb.lines[1].rect.width, 200.0 - width));
    assert!(approx(pb.lines[2].rect.x, 0.0) && approx(pb.lines[2].rect.width, 200.0));
}

#[test]
fn initial_letter_does_not_grow_a_short_block() {
    // A cap taller than the only line overflows the block below; the block stays one line
    // high and the cap's top stays inside its content edge.
    let css = format!("{DROP_CAP}p::first-letter{{initial-letter:4}}");
    let (tree, p) = drop_cap_layout(&css, "Hi");
    let pb = get(&tree, p);
    assert_eq!(pb.lines.len(), 1);
    assert!(approx(pb.dimensions.content.height, 16.0));
    let f = &pb.lines[0].fragments[0];
    assert!(approx(f.font_size, cap_font_size(4.0)));
    // 4-line cap: baseline on the fourth line's baseline (12.8 + 3 * 16).
    assert!(approx(f.origin.y, 60.8));
}

#[test]
fn initial_letter_over_aligns_when_its_size_is_less_than_its_sink() {
    // `2 3`: the size (2) is less than the sink (3), so the cap is positioned by its over
    // alignment (its cap line on the first line's cap line) instead of its under alignment.
    let css = format!("{DROP_CAP}p::first-letter{{initial-letter:2 3}}");
    let (tree, p) = drop_cap_layout(&css, DROP_TEXT);
    let pb = get(&tree, p);
    let fs = cap_font_size(2.0);
    let width = 0.5 * fs;
    let f = &pb.lines[0].fragments[0];
    assert!(approx(f.font_size, fs));
    // Cap top at 1.6px (12.8 - 11.2); baseline 27.2px lower, on line 2's baseline.
    assert!(approx(pb.lines[0].rect.y, 0.0));
    assert!(approx(f.origin.y, 28.8));
    // It spans two lines: lines 1 and 2 wrap beside it, line 3 is full width.
    assert!(approx(pb.lines[1].rect.x, width) && approx(pb.lines[1].rect.width, 200.0 - width));
    assert!(approx(pb.lines[2].rect.x, 0.0) && approx(pb.lines[2].rect.width, 200.0));
}

#[test]
fn initial_letter_top_is_clamped_to_the_block_content_edge() {
    // A raised cap in a block with 8px of top padding: its cap top would be above the
    // content edge (8px), so the line moves down to place the cap there.
    let css = format!("{DROP_CAP}p{{padding-top:8px}}p::first-letter{{initial-letter:3 1}}");
    let (tree, p) = drop_cap_layout(&css, DROP_TEXT);
    let pb = get(&tree, p);
    let f = &pb.lines[0].fragments[0];
    assert!(approx(f.font_size, cap_font_size(3.0)));
    assert!(approx(pb.lines[0].rect.y, 8.0 + 30.4));
    assert!(approx(f.origin.y, 8.0 + 43.2));
    assert!(approx(pb.lines[0].rect.height, 16.0));
    assert!(approx(
        pb.dimensions.content.height,
        30.4 + 16.0 * pb.lines.len() as f32
    ));
}

#[test]
fn initial_letter_uses_the_surrounding_and_letter_font_cap_heights() {
    /// `FakeText` whose normal (400) face has a 0.5 em cap height and bold (700) face 0.8 em.
    struct CapText;
    impl TextSystem for CapText {
        fn select(&self, q: &FontQuery) -> FontId {
            FakeText.select(q)
        }
        fn metrics(&self, f: FontId, size: f32) -> FontMetrics {
            FakeText.metrics(f, size)
        }
        fn decoration_metrics(&self, f: FontId, size: f32) -> DecorationMetrics {
            FakeText.decoration_metrics(f, size)
        }
        fn shape(&self, f: FontId, size: f32, text: &str) -> ShapedRun {
            FakeText.shape(f, size, text)
        }
        fn break_opportunities(&self, text: &str) -> Vec<BreakOpportunity> {
            FakeText.break_opportunities(text)
        }
        fn cap_height(&self, font: FontId, size: f32) -> Option<f32> {
            Some(if font == FontId(7) { 0.8 } else { 0.5 } * size)
        }
    }
    // Surrounding text: 16px normal -> cap height 8px. Desired cap height for 3 lines:
    // 2 * 16px + 8px = 40px. Bold letter face: 40 / 0.8 = 50px; width half an em = 25px.
    let css = format!("{DROP_CAP}p::first-letter{{initial-letter:3;font-weight:700}}");
    let (tree, p) = drop_cap_layout_with(&css, DROP_TEXT, &CapText);
    let pb = get(&tree, p);
    let f = &pb.lines[0].fragments[0];
    assert!(approx(f.font_size, 50.0));
    assert!(approx(f.width, 25.0));
    // Under alignment: baseline on the third line (12.8 + 32); cap top at 4.8px.
    assert!(approx(f.origin.y, 44.8));
    assert!(approx(pb.lines[1].rect.x, 25.0));
    // A normal-weight letter in the same font has a 0.5 em cap, so 40 / 0.5 = 80px.
    let css = format!("{DROP_CAP}p::first-letter{{initial-letter:3}}");
    let (tree, p) = drop_cap_layout_with(&css, DROP_TEXT, &CapText);
    let pb = get(&tree, p);
    let f = &pb.lines[0].fragments[0];
    assert!(approx(f.font_size, 80.0));
    assert!(approx(f.width, 40.0));
    // A one-line initial is the surrounding cap height: 8 / 0.5 = 16px.
    let css = format!("{DROP_CAP}p::first-letter{{initial-letter:1}}");
    let (tree, p) = drop_cap_layout_with(&css, DROP_TEXT, &CapText);
    let pb = get(&tree, p);
    let f = &pb.lines[0].fragments[0];
    assert!(approx(f.font_size, 16.0));
    assert!(approx(f.origin.y, 12.8));
    assert!(approx(pb.lines[0].fragments[1].origin.x, 8.0));
    assert!(approx(pb.lines[1].rect.x, 0.0));
}

#[test]
fn initial_letter_exclusion_covers_glyph_outlines_below_its_lines() {
    /// `FakeText` whose glyphs have ink below their baseline, 0.4 em down.
    struct InkText;
    impl TextSystem for InkText {
        fn select(&self, q: &FontQuery) -> FontId {
            FakeText.select(q)
        }
        fn metrics(&self, f: FontId, size: f32) -> FontMetrics {
            FakeText.metrics(f, size)
        }
        fn decoration_metrics(&self, f: FontId, size: f32) -> DecorationMetrics {
            FakeText.decoration_metrics(f, size)
        }
        fn shape(&self, f: FontId, size: f32, text: &str) -> ShapedRun {
            FakeText.shape(f, size, text)
        }
        fn break_opportunities(&self, text: &str) -> Vec<BreakOpportunity> {
            FakeText.break_opportunities(text)
        }
        fn glyph_bounds(
            &self,
            _font: FontId,
            _glyph_id: u16,
            size: f32,
        ) -> Option<(f32, f32, f32, f32)> {
            Some((0.0, -0.8 * size, 0.5 * size, 0.4 * size))
        }
    }
    // A 2-line cap spans lines 1 and 2 (bottom 32px), but its glyph ink reaches below that
    // (baseline 28.8 + 0.4 em), so line 3 is excluded around the outline too (§7.5.5).
    let css = format!("{DROP_CAP}p::first-letter{{initial-letter:2}}");
    let (tree, p) = drop_cap_layout_with(&css, DROP_TEXT, &InkText);
    let pb = get(&tree, p);
    let width = 0.5 * cap_font_size(2.0);
    assert!(approx(pb.lines[1].rect.x, width));
    assert!(approx(pb.lines[2].rect.x, width));
    assert!(approx(pb.lines[3].rect.x, 0.0));
}

#[test]
fn initial_letter_huge_size_stays_finite() {
    // The font size is capped at MAX_FONT_SIZE and all coordinates stay finite.
    let css = format!("{DROP_CAP}p::first-letter{{initial-letter:1000000 1}}");
    let (tree, p) = drop_cap_layout(&css, "Hi");
    let pb = get(&tree, p);
    let f = &pb.lines[0].fragments[0];
    assert!(f.font_size.is_finite() && f.font_size <= 10_000.0);
    assert!(f.origin.x.is_finite() && f.origin.y.is_finite());
    assert!(pb.lines[0].rect.y.is_finite() && pb.lines[0].rect.height == 16.0);
}

#[test]
fn float_drop_cap_shortens_the_following_lines_and_grows_a_bfc() {
    // A left floated 32px letter (16px wide, 32px tall) beside 16px lines: lines 1 and 2
    // start at x = 16 and are 184 wide; line 3 is full width. A block formatting context
    // grows to include the float.
    let css = format!(
        "{DROP_CAP}p{{overflow:hidden}}p::first-letter{{float:left;font-size:32px;line-height:32px}}"
    );
    let (tree, p) = drop_cap_layout(&css, DROP_TEXT);
    let pb = get(&tree, p);
    let float = &pb.children[0];
    assert_eq!(float.kind, BoxKind::Block);
    assert_eq!(float.style.float, lode_css::Float::Left);
    assert!(approx(float.dimensions.content.width, 16.0));
    assert!(approx(float.dimensions.content.height, 32.0));
    assert!(approx(float.dimensions.border_box().x, 0.0));
    let rest = &pb.children[1];
    assert_eq!(rest.kind, BoxKind::AnonymousBlock);
    assert!(approx(rest.lines[0].rect.x, 16.0) && approx(rest.lines[0].rect.width, 184.0));
    assert!(approx(rest.lines[1].rect.x, 16.0) && approx(rest.lines[1].rect.width, 184.0));
    assert!(approx(rest.lines[2].rect.x, 0.0) && approx(rest.lines[2].rect.width, 200.0));
    assert!(approx(rest.lines[0].fragments[0].origin.x, 16.0));
    assert!(pb.dimensions.content.height >= rest.lines.len() as f32 * 16.0);
}

#[test]
fn a_tall_float_drop_cap_grows_only_a_block_formatting_context() {
    // The letter (32px tall) is taller than the single 16px line beside it: a block formatting
    // context grows to include the float, while a plain block stays as tall as its line.
    let css = format!(
        "{DROP_CAP}p{{overflow:hidden}}p::first-letter{{float:left;font-size:32px;line-height:32px}}"
    );
    let (tree, p) = drop_cap_layout(&css, "Hx");
    let pb = get(&tree, p);
    let float = &pb.children[0];
    assert!(approx(float.dimensions.content.height, 32.0));
    let rest = &pb.children[1];
    assert_eq!(rest.lines.len(), 1);
    assert!(approx(rest.lines[0].rect.height, 16.0));
    assert!(approx(pb.dimensions.content.height, 32.0));
    let css = format!("{DROP_CAP}p::first-letter{{float:left;font-size:32px;line-height:32px}}");
    let (tree, p) = drop_cap_layout(&css, "Hx");
    let pb = get(&tree, p);
    assert!(approx(pb.dimensions.content.height, 16.0));
}

#[test]
fn float_drop_cap_right_floats_the_letter_and_does_not_grow_a_plain_block() {
    let css = format!("{DROP_CAP}p::first-letter{{float:right;font-size:32px;line-height:32px}}");
    let (tree, p) = drop_cap_layout(&css, DROP_TEXT);
    let pb = get(&tree, p);
    let float = &pb.children[0];
    assert_eq!(float.style.float, lode_css::Float::Right);
    assert!(approx(float.dimensions.border_box().x, 184.0));
    assert!(approx(float.dimensions.content.width, 16.0));
    let rest = &pb.children[1];
    assert!(approx(rest.lines[0].rect.x, 0.0) && approx(rest.lines[0].rect.width, 184.0));
    assert!(approx(rest.lines[1].rect.x, 0.0) && approx(rest.lines[1].rect.width, 184.0));
    assert!(approx(rest.lines[2].rect.x, 0.0) && approx(rest.lines[2].rect.width, 200.0));
    // Without a block formatting context the block is as tall as its lines only.
    assert!(approx(
        pb.dimensions.content.height,
        rest.lines.len() as f32 * 16.0
    ));
}

#[test]
fn a_float_drop_cap_alone_and_with_leading_punctuation() {
    // Only the letter: the block has the float child and no anonymous block.
    let css = format!("{DROP_CAP}p::first-letter{{float:left;font-size:32px;line-height:32px}}");
    let (tree, p) = drop_cap_layout(&css, "H");
    let pb = get(&tree, p);
    assert_eq!(pb.children.len(), 1);
    let float = &pb.children[0];
    assert_eq!(float.style.float, lode_css::Float::Left);
    assert_eq!(float.lines[0].fragments[0].text.as_ref(), "H");
    assert!(approx(float.dimensions.content.width, 16.0));
    // Leading punctuation from `::before` is part of the floated letter.
    let css = format!(
        "{DROP_CAP}p::before{{content:'\u{201C}'}}         p::first-letter{{float:right;font-size:32px;line-height:32px}}"
    );
    let (tree, p) = drop_cap_layout(&css, "Hello");
    let pb = get(&tree, p);
    let float = &pb.children[0];
    assert_eq!(float.style.float, lode_css::Float::Right);
    let texts: Vec<&str> = float.lines[0]
        .fragments
        .iter()
        .map(|f| f.text.as_ref())
        .collect();
    assert_eq!(texts, ["\u{201C}", "H"]);
    let rest = &pb.children[1];
    assert_eq!(rest.lines[0].fragments[0].text.as_ref(), "ello");
}

#[test]
fn a_float_drop_cap_in_a_nested_block_floats_in_that_block() {
    let mut d = Document::new();
    let root = d.root();
    let html = d.create_element("html", vec![]);
    d.append_child(root, html).unwrap();
    let head = d.create_element("head", vec![]);
    d.append_child(html, head).unwrap();
    let style = d.create_element("style", vec![]);
    d.append_child(head, style).unwrap();
    let s = d.create_text(
        "html,body{margin:0;padding:0}div{margin:0;width:200px;font-size:16px;line-height:16px}         #o::first-letter{float:left;font-size:32px;line-height:32px}",
    );
    d.append_child(style, s).unwrap();
    let body = d.create_element("body", vec![]);
    d.append_child(html, body).unwrap();
    let o = d.create_element("div", vec![lode_dom::Attribute::new("id", "o")]);
    d.append_child(body, o).unwrap();
    let inner = d.create_element("div", vec![]);
    d.append_child(o, inner).unwrap();
    let t = d.create_text(DROP_TEXT);
    d.append_child(inner, t).unwrap();
    let author = lode_css::author_stylesheets(&d);
    let mut sheets: Vec<&lode_css::Stylesheet> = vec![lode_css::user_agent_stylesheet()];
    sheets.extend(author.iter());
    let styles = lode_css::compute_styles(&d, &sheets);
    let tree = layout_with(&d, &styles, &FakeText, VIEWPORT, None);
    let pb = get(&tree, inner);
    let float = &pb.children[0];
    assert_eq!(float.style.float, lode_css::Float::Left);
    assert!(approx(float.dimensions.content.width, 16.0));
    assert!(approx(pb.children[1].lines[0].rect.x, 16.0));
}

#[test]
fn initial_letter_with_several_pieces_starts_at_the_first_and_spans_all() {
    // A leading quote from `::before` is part of the cap: the float starts at the first
    // piece and is as wide as all of them, not just the last.
    let css =
        format!("{DROP_CAP}p::before{{content:'\u{201C}'}}p::first-letter{{initial-letter:2}}");
    let (tree, p) = drop_cap_layout(&css, DROP_TEXT);
    let pb = get(&tree, p);
    let l = &pb.lines[0];
    let fs = cap_font_size(2.0);
    let piece = 0.5 * fs;
    let cap_width = 2.0 * piece;
    assert_eq!(l.fragments[0].text.as_ref(), "\u{201C}");
    assert_eq!(l.fragments[1].text.as_ref(), "H");
    assert!(approx(l.fragments[0].origin.x, 0.0));
    assert!(approx(l.fragments[1].origin.x, piece));
    assert!(approx(l.fragments[0].font_size, fs));
    assert!(approx(l.fragments[1].font_size, fs));
    // The rest of the first line starts after both pieces.
    let rest_x = l
        .fragments
        .iter()
        .find(|f| f.text.starts_with('e'))
        .unwrap()
        .origin
        .x;
    assert!(approx(rest_x, cap_width));
    // Line 2 wraps beside the whole cap, not past it.
    assert!(approx(pb.lines[1].rect.x, cap_width));
    assert!(approx(pb.lines[1].rect.width, 200.0 - cap_width));
}

#[test]
fn initial_letter_only_applies_in_first_letter_rules() {
    // On the element itself `initial-letter` does not size its text.
    let css = format!("{DROP_CAP}p{{initial-letter:3}}");
    let (tree, p) = drop_cap_layout(&css, DROP_TEXT);
    let pb = get(&tree, p);
    assert_eq!(pb.lines[0].fragments[0].font_size, 16.0);
    assert!(approx(pb.lines[0].rect.x, 0.0));
}

/// Builds a document with `css` and the content `build` adds to `<body>`, and returns the
/// layout tree and the nodes `build` made.
fn layout_dom_page<T: TextSystem>(
    css: &str,
    text_system: &T,
    build: impl FnOnce(&mut Document, NodeId) -> Vec<NodeId>,
) -> (LayoutTree, Vec<NodeId>) {
    let mut d = Document::new();
    let root = d.root();
    let html = d.create_element("html", vec![]);
    d.append_child(root, html).unwrap();
    let head = d.create_element("head", vec![]);
    d.append_child(html, head).unwrap();
    let style = d.create_element("style", vec![]);
    d.append_child(head, style).unwrap();
    let s = d.create_text(css);
    d.append_child(style, s).unwrap();
    let body = d.create_element("body", vec![]);
    d.append_child(html, body).unwrap();
    let nodes = build(&mut d, body);
    let author = lode_css::author_stylesheets(&d);
    let mut sheets: Vec<&lode_css::Stylesheet> = vec![lode_css::user_agent_stylesheet()];
    sheets.extend(author.iter());
    let styles = lode_css::compute_styles(&d, &sheets);
    let tree = layout_with(&d, &styles, text_system, VIEWPORT, None);
    (tree, nodes)
}

#[test]
fn initial_letter_exclusion_continues_into_a_following_block() {
    // A short paragraph's cap extends below it: the following block's lines wrap beside the
    // cap until they are below it (CSS Inline Layout 3 §7.9.2).
    let css = format!("{DROP_CAP}p:first-child::first-letter{{initial-letter:3}}");
    let (tree, nodes) = layout_dom_page(&css, &FakeText, |d, body| {
        let p1 = d.create_element("p", vec![]);
        d.append_child(body, p1).unwrap();
        let t1 = d.create_text("Hi");
        d.append_child(p1, t1).unwrap();
        let p2 = d.create_element("p", vec![]);
        d.append_child(body, p2).unwrap();
        let t2 = d.create_text(DROP_TEXT);
        d.append_child(p2, t2).unwrap();
        vec![p1, p2]
    });
    let pb1 = get(&tree, nodes[0]);
    let pb2 = get(&tree, nodes[1]);
    let width = 0.5 * cap_font_size(3.0);
    assert_eq!(pb1.lines.len(), 1);
    assert!(approx(pb1.dimensions.content.height, 16.0));
    assert!(pb2.lines.len() >= 4);
    // The following block starts at y = 16, inside the cap's 3-line span.
    assert!(approx(pb2.lines[0].rect.x, width));
    assert!(approx(pb2.lines[0].rect.width, 200.0 - width));
    assert!(approx(pb2.lines[0].fragments[0].origin.x, width));
    assert!(approx(pb2.lines[1].rect.x, width) && approx(pb2.lines[1].rect.width, 200.0 - width));
    // Once past the cap's bottom (48px), lines are full width.
    assert!(approx(pb2.lines[2].rect.x, 0.0) && approx(pb2.lines[2].rect.width, 200.0));
}

#[test]
fn initial_letter_in_rtl_sits_at_the_right_edge_and_wraps_there() {
    let css = "html,body{margin:0;padding:0}p{margin:0;width:200px;font-size:16px;line-height:16px;direction:rtl}p::first-letter{initial-letter:3}";
    let word = "\u{5d0}\u{5d1}\u{5d2}\u{5d3}\u{5d4}\u{5d5}\u{5d6}\u{5d7}\u{5d8}\u{5d9}";
    let text = [word; 8].join(" ");
    let (tree, p) = drop_cap_layout(css, &text);
    let pb = get(&tree, p);
    let fs = cap_font_size(3.0);
    let width = 0.5 * fs;
    assert!(pb.lines.len() >= 4);
    let line = &pb.lines[0];
    let cap = line
        .fragments
        .iter()
        .find(|f| approx(f.font_size, fs))
        .expect("the drop cap fragment");
    // The cap is at the right edge of the 200px block.
    assert!(approx(cap.origin.x, 200.0 - width));
    // Line 2 wraps to the left of the cap: its range ends at the cap's left edge.
    assert!(approx(pb.lines[1].rect.x, 0.0));
    assert!(approx(pb.lines[1].rect.width, 200.0 - width));
    for f in &pb.lines[1].fragments {
        assert!(f.origin.x >= -0.01);
        assert!(f.origin.x + f.width <= 200.0 - width + 0.01);
    }
    // After the cap's three lines the line is full width again.
    assert!(approx(pb.lines[3].rect.x, 0.0) && approx(pb.lines[3].rect.width, 200.0));
}

#[test]
fn a_float_on_a_later_line_clears_the_initial_letter() {
    // An inline-start float originating on a later line adjacent to a sunk initial letter clears
    // the cap instead of sitting beside it (CSS Inline Layout 3 §7.9.3).
    let css = format!(
        "{DROP_CAP}span{{float:left;width:20px;height:20px}}p::first-letter{{initial-letter:3}}"
    );
    let (tree, nodes) = layout_dom_page(&css, &FakeText, |d, body| {
        let p = d.create_element("p", vec![]);
        d.append_child(body, p).unwrap();
        let t1 = d.create_text("Hello world");
        d.append_child(p, t1).unwrap();
        let br = d.create_element("br", vec![]);
        d.append_child(p, br).unwrap();
        let span = d.create_element("span", vec![]);
        d.append_child(p, span).unwrap();
        let t2 = d.create_text(DROP_TEXT);
        d.append_child(p, t2).unwrap();
        vec![p, span]
    });
    let pb = get(&tree, nodes[0]);
    let fb = get(&tree, nodes[1]);
    let cap_bottom = 3.0 * 16.0;
    let lines = if pb.lines.is_empty() {
        pb.children
            .iter()
            .find(|c| !c.lines.is_empty())
            .expect("the rest of the paragraph")
    } else {
        pb
    };
    assert!(lines.lines.len() >= 2);
    assert_eq!(fb.style.float, lode_css::Float::Left);
    // The float lands below the cap instead of at the second line's top.
    assert!(
        approx(fb.dimensions.border_box().y, cap_bottom),
        "float {:?} cap_bottom {}",
        fb.dimensions.border_box(),
        cap_bottom
    );
    assert!(approx(fb.dimensions.border_box().x, 0.0));
}

#[test]
fn an_initial_letter_shifts_down_to_clear_a_float() {
    // A right float leaves too little room on line 1 for the 3-line cap box: the cap moves
    // down below the float and its line box moves with it (CSS Inline Layout 3 §7.9.3).
    let css = "html,body{margin:0;padding:0}p{margin:0;width:60px;font-size:16px;line-height:16px}span{float:right;width:40px;height:20px}p::first-letter{initial-letter:3}";
    let (tree, nodes) = layout_dom_page(css, &FakeText, |d, body| {
        let p = d.create_element("p", vec![]);
        d.append_child(body, p).unwrap();
        let span = d.create_element("span", vec![]);
        d.append_child(p, span).unwrap();
        let t = d.create_text(DROP_TEXT);
        d.append_child(p, t).unwrap();
        vec![p]
    });
    let pb = get(&tree, nodes[0]);
    let cap_letter = 0.7 * cap_font_size(3.0);
    let block = if pb.lines.is_empty() {
        pb.children
            .iter()
            .find(|c| !c.lines.is_empty())
            .expect("the paragraph lines")
    } else {
        pb
    };
    let cap = block.lines[0]
        .fragments
        .iter()
        .find(|f| approx(f.font_size, cap_font_size(3.0)))
        .expect("the drop cap fragment");
    assert!(approx(
        block.lines[0].rect.y,
        cap.origin.y - cap_letter - 1.6
    ));
    assert!(cap.origin.y - cap_letter >= 20.0 - 0.01);
}

#[test]
fn content_visibility_auto_omits_contents_only_from_the_distant_paint_tree() {
    let mut d = Doc::new();
    let (_, body) = d.html_body();
    d.el(body, "div", sized(2000.));
    let parent = d.el(
        body,
        "section",
        ComputedStyle {
            content_visibility: lode_css::ContentVisibility::Auto,
            ..block()
        },
    );
    let child = d.el(parent, "div", sized(100.));
    d.text(parent, "searchable");
    let tree = d.layout();
    assert!(crate::has_viewport_effects(&tree));
    assert!(!crate::has_sticky(&tree));
    let far = crate::viewport_for_paint(&tree, crate::Point::default());
    let near = crate::viewport_for_paint(&tree, crate::Point { x: 0., y: 1600. });
    assert_eq!(far.document_height, tree.document_height);
    let root = far.root.as_ref().unwrap();
    let container = find(root, parent).unwrap();
    assert!(container.children.is_empty() && container.lines.is_empty());
    assert!(container.dimensions.content.height >= 100.);
    assert!(find(root, child).is_none());
    assert!(find(near.root.as_ref().unwrap(), child).is_some());
    assert_eq!(tree, near);
    // A compositor's tree keeps the contents at every offset.
    let (kept, shifts) = crate::viewport_for_compositor(&tree, crate::Point::default(), &|_| false)
        .expect("a tree for the compositor");
    assert!(shifts.is_empty());
    assert_eq!(kept, tree);
}

#[test]
fn content_visibility_hidden_preserves_the_principal_box_across_formatting_contexts() {
    for display in [
        Display::Block,
        Display::Flex,
        Display::Grid,
        Display::FlowRoot,
    ] {
        let mut d = Doc::new();
        let (_, body) = d.html_body();
        let parent = d.el(
            body,
            "section",
            ComputedStyle {
                display,
                content_visibility: lode_css::ContentVisibility::Hidden,
                ..sized(24.)
            },
        );
        let child = d.el(parent, "div", sized(700.));
        d.text(parent, "hidden");
        let tree = d.layout();
        let root = tree.root.as_ref().unwrap();
        assert_eq!(find(root, parent).unwrap().dimensions.content.height, 24.);
        assert!(find(root, child).is_none());
        assert!(tree.document_height < 700.);
    }
}

// ---------------------------------------------------------------- text-box-trim

mod text_box {
    use super::*;
    use lode_css::{LineFitEdge, TextBoxEdge, TextBoxOver, TextBoxTrim, TextBoxUnder};

    fn trim(trim: TextBoxTrim, edge: TextBoxEdge) -> ComputedStyle {
        ComputedStyle {
            text_box_trim: trim,
            text_box_edge: edge,
            ..block()
        }
    }

    fn cap_alpha() -> TextBoxEdge {
        TextBoxEdge::Edges {
            over: TextBoxOver::Cap,
            under: TextBoxUnder::Alphabetic,
        }
    }

    /// `FakeText` with distinct ideographic metrics: at 16px, em-box 10 above / 3 below the
    /// baseline and ink 9 / 2.
    struct IdeoText;

    impl TextSystem for IdeoText {
        fn select(&self, q: &FontQuery) -> FontId {
            FakeText.select(q)
        }
        fn metrics(&self, f: FontId, size: f32) -> FontMetrics {
            FakeText.metrics(f, size)
        }
        fn decoration_metrics(&self, f: FontId, size: f32) -> DecorationMetrics {
            FakeText.decoration_metrics(f, size)
        }
        fn shape(&self, f: FontId, size: f32, text: &str) -> ShapedRun {
            FakeText.shape(f, size, text)
        }
        fn break_opportunities(&self, text: &str) -> Vec<BreakOpportunity> {
            FakeText.break_opportunities(text)
        }
        fn ideographic_metrics(
            &self,
            _font: FontId,
            size: f32,
        ) -> Option<lode_text::IdeographicMetrics> {
            Some(lode_text::IdeographicMetrics {
                over: 10.0 / 16.0 * size,
                under: 3.0 / 16.0 * size,
                ink_over: 9.0 / 16.0 * size,
                ink_under: 2.0 / 16.0 * size,
            })
        }
    }

    fn paragraph(d: &mut Doc, parent: NodeId, style: ComputedStyle, text: &str) -> NodeId {
        let p = d.el(parent, "p", style);
        d.text(p, text);
        p
    }

    fn wrapped(d: &mut Doc, parent: NodeId, style: ComputedStyle, text: &str) -> NodeId {
        let p = d.el(
            parent,
            "p",
            ComputedStyle {
                width: LPA::Px(60.0),
                ..style
            },
        );
        d.text(p, text);
        p
    }

    #[test]
    fn trim_start_and_end_remove_the_half_leading() {
        // FakeText at 16px: ascent 12.8, descent 3.2, line-height normal 19.2, half-leading
        // 1.6, so a line is 14.4 above the baseline and 4.8 below it.
        for (t, start, end, height, baseline) in [
            (TextBoxTrim::None, false, false, 38.4, 14.4),
            (TextBoxTrim::TrimStart, true, false, 36.8, 12.8),
            (TextBoxTrim::TrimEnd, false, true, 36.8, 14.4),
            (TextBoxTrim::TrimBoth, true, true, 35.2, 12.8),
        ] {
            let mut d = Doc::new();
            let (_, body) = d.html_body();
            let p = wrapped(&mut d, body, trim(t, TextBoxEdge::Auto), "hello world");
            let tree = d.layout();
            let pb = get(&tree, p);
            assert_eq!(pb.lines.len(), 2, "{t:?}");
            assert!(approx(pb.dimensions.content.height, height), "{t:?}");
            let first = &pb.lines[0];
            assert!(approx(first.rect.y, 0.0), "{t:?}");
            assert!(
                approx(first.rect.height, 19.2 - if start { 1.6 } else { 0.0 }),
                "{t:?}"
            );
            assert!(approx(first.baseline, baseline), "{t:?}");
            assert!(approx(first.fragments[0].origin.y, baseline), "{t:?}");
            let last = &pb.lines[1];
            assert!(
                approx(last.rect.y, 19.2 - if start { 1.6 } else { 0.0 }),
                "{t:?}"
            );
            assert!(
                approx(last.rect.height, 19.2 - if end { 1.6 } else { 0.0 }),
                "{t:?}"
            );
            // The text of the second line moves up with the first line.
            assert!(approx(last.fragments[0].origin.y, last.baseline), "{t:?}");
            assert!(
                approx(last.baseline, 33.6 - if start { 1.6 } else { 0.0 }),
                "{t:?}"
            );
        }
    }

    #[test]
    fn trim_both_removes_the_space_above_the_edge_metric_and_below_the_baseline() {
        // FakeText cap height (0.7 em) is 11.2, x-height (940/2048 em) is 7.34375.
        let cases = [
            (TextBoxEdge::Auto, 16.0, 12.8),
            (
                TextBoxEdge::Edges {
                    over: TextBoxOver::Cap,
                    under: TextBoxUnder::Alphabetic,
                },
                11.2,
                11.2,
            ),
            (
                TextBoxEdge::Edges {
                    over: TextBoxOver::Ex,
                    under: TextBoxUnder::Alphabetic,
                },
                7.34375,
                7.34375,
            ),
            (
                TextBoxEdge::Edges {
                    over: TextBoxOver::Text,
                    under: TextBoxUnder::Alphabetic,
                },
                12.8,
                12.8,
            ),
            (
                TextBoxEdge::Edges {
                    over: TextBoxOver::Cap,
                    under: TextBoxUnder::Text,
                },
                14.4,
                11.2,
            ),
        ];
        for (edge, height, baseline) in cases {
            let mut d = Doc::new();
            let (_, body) = d.html_body();
            let p = paragraph(&mut d, body, trim(TextBoxTrim::TrimBoth, edge), "x");
            let tree = d.layout();
            let pb = get(&tree, p);
            assert_eq!(pb.lines.len(), 1, "{edge:?}");
            assert!(
                approx(pb.dimensions.content.height, height),
                "{edge:?}: got {} want {height}",
                pb.dimensions.content.height
            );
            let l = &pb.lines[0];
            assert!(approx(l.rect.height, height), "{edge:?}");
            assert!(approx(l.rect.y, 0.0), "{edge:?}");
            assert!(approx(l.baseline, baseline), "{edge:?}");
            assert!(approx(l.fragments[0].origin.y, baseline), "{edge:?}");
        }
    }

    #[test]
    fn a_following_sibling_moves_up_by_the_trimmed_amount() {
        let mut d = Doc::new();
        let (_, body) = d.html_body();
        let p = paragraph(
            &mut d,
            body,
            trim(TextBoxTrim::TrimBoth, TextBoxEdge::Auto),
            "x",
        );
        let next = d.el(body, "div", sized(10.0));
        let tree = d.layout();
        assert!(approx(get(&tree, p).dimensions.content.height, 16.0));
        assert!(approx(get(&tree, next).dimensions.content.y, 16.0));
    }

    #[test]
    fn trim_propagates_to_the_first_and_last_formatted_line_of_children() {
        let mut d = Doc::new();
        let (_, body) = d.html_body();
        let parent = d.el(body, "div", trim(TextBoxTrim::TrimBoth, cap_alpha()));
        let edge = ComputedStyle {
            text_box_edge: cap_alpha(),
            ..block()
        };
        let first = paragraph(&mut d, parent, edge.clone(), "x");
        let middle = paragraph(&mut d, parent, edge.clone(), "y");
        let last = paragraph(&mut d, parent, edge, "z");
        let tree = d.layout();
        let f = &get(&tree, first);
        let m = &get(&tree, middle);
        let l = &get(&tree, last);
        // The first line trims to the cap height (11.2 above the baseline) and keeps its
        // descender; the last keeps its ascender and trims to the baseline.
        assert!(
            approx(f.dimensions.content.height, 16.0),
            "first {}",
            f.dimensions.content.height
        );
        assert!(
            approx(f.lines[0].baseline, 11.2),
            "first base {}",
            f.lines[0].baseline
        );
        assert!(approx(m.dimensions.content.height, 19.2));
        assert!(approx(l.dimensions.content.height, 14.4));
        assert!(approx(l.lines[0].baseline - l.dimensions.content.y, 14.4));
        assert!(approx(m.dimensions.content.y, 16.0));
        assert!(approx(l.dimensions.content.y, 35.2));
        assert!(approx(get(&tree, parent).dimensions.content.height, 49.6));
    }

    #[test]
    fn an_empty_first_child_does_not_consume_trim_start() {
        let mut d = Doc::new();
        let (_, body) = d.html_body();
        let parent = d.el(body, "div", trim(TextBoxTrim::TrimStart, TextBoxEdge::Auto));
        d.el(parent, "div", block());
        let p = paragraph(&mut d, parent, block(), "x");
        let tree = d.layout();
        assert!(approx(get(&tree, p).dimensions.content.height, 17.6));
        assert!(approx(get(&tree, p).lines[0].baseline, 12.8));
    }

    #[test]
    fn intervening_padding_or_a_border_blocks_a_propagated_trim() {
        for (name, style) in [
            (
                "padding",
                ComputedStyle {
                    padding: Edges {
                        top: LP::Px(5.0),
                        ..Edges::all(LP::Px(0.0))
                    },
                    ..block()
                },
            ),
            (
                "border",
                ComputedStyle {
                    border_width: Edges {
                        top: 5.0,
                        ..Edges::all(0.0)
                    },
                    ..block()
                },
            ),
        ] {
            let mut d = Doc::new();
            let (_, body) = d.html_body();
            let parent = d.el(body, "div", trim(TextBoxTrim::TrimStart, TextBoxEdge::Auto));
            let child = d.el(parent, "div", style);
            let p = paragraph(&mut d, child, block(), "x");
            let tree = d.layout();
            assert!(
                approx(get(&tree, p).dimensions.content.height, 19.2),
                "{name}: {}",
                get(&tree, p).dimensions.content.height
            );
            let bp = get(&tree, p);
            assert!(
                approx(bp.lines[0].baseline - bp.dimensions.content.y, 14.4),
                "{name}"
            );
            assert!(
                approx(get(&tree, child).dimensions.content.height, 19.2),
                "{name}"
            );
        }
    }

    #[test]
    fn own_trim_applies_with_padding() {
        let mut d = Doc::new();
        let (_, body) = d.html_body();
        let p = d.el(
            body,
            "p",
            ComputedStyle {
                padding: Edges {
                    top: LP::Px(5.0),
                    ..Edges::all(LP::Px(0.0))
                },
                ..trim(TextBoxTrim::TrimStart, TextBoxEdge::Auto)
            },
        );
        d.text(p, "x");
        let tree = d.layout();
        let pb = get(&tree, p);
        assert!(approx(pb.dimensions.content.height, 17.6));
        assert!(approx(pb.lines[0].baseline - pb.dimensions.content.y, 12.8));
    }

    #[test]
    fn trim_does_not_apply_to_flex_items_or_containers() {
        let mut d = Doc::new();
        let (_, body) = d.html_body();
        let flex = d.el(
            body,
            "div",
            ComputedStyle {
                display: Display::Flex,
                width: LPA::Px(300.0),
                ..trim(TextBoxTrim::TrimBoth, TextBoxEdge::Auto)
            },
        );
        let item = paragraph(&mut d, flex, block(), "x");
        let tree = d.layout();
        assert!(approx(get(&tree, item).dimensions.content.height, 19.2));
        // A plain block sets its trim on its flex item's lines? No: the flex item is laid
        // out by the flex algorithm, so the trim does not apply to it.
        let mut d = Doc::new();
        let (_, body) = d.html_body();
        let flex = d.el(
            body,
            "div",
            ComputedStyle {
                display: Display::Flex,
                width: LPA::Px(300.0),
                ..block()
            },
        );
        let item = paragraph(
            &mut d,
            flex,
            trim(TextBoxTrim::TrimBoth, TextBoxEdge::Auto),
            "x",
        );
        let tree = d.layout();
        assert!(approx(get(&tree, item).dimensions.content.height, 19.2));
    }

    #[test]
    fn ideographic_and_ink_edges_trim_to_their_metrics() {
        let cases = [
            (
                TextBoxEdge::Edges {
                    over: TextBoxOver::Ideographic,
                    under: TextBoxUnder::Ideographic,
                },
                13.0,
                10.0,
            ),
            (
                TextBoxEdge::Edges {
                    over: TextBoxOver::IdeographicInk,
                    under: TextBoxUnder::IdeographicInk,
                },
                11.0,
                9.0,
            ),
            (
                TextBoxEdge::Edges {
                    over: TextBoxOver::Ideographic,
                    under: TextBoxUnder::Alphabetic,
                },
                10.0,
                10.0,
            ),
            (
                TextBoxEdge::Edges {
                    over: TextBoxOver::IdeographicInk,
                    under: TextBoxUnder::Text,
                },
                12.2,
                9.0,
            ),
            (
                TextBoxEdge::Edges {
                    over: TextBoxOver::Text,
                    under: TextBoxUnder::IdeographicInk,
                },
                14.8,
                12.8,
            ),
        ];
        for (edge, height, baseline) in cases {
            let mut d = Doc::new();
            let (_, body) = d.html_body();
            let p = paragraph(&mut d, body, trim(TextBoxTrim::TrimBoth, edge), "x");
            let tree = layout_with(&d.doc, &d.styles, &IdeoText, VIEWPORT, None);
            let pb = get(&tree, p);
            assert!(
                approx(pb.dimensions.content.height, height),
                "{edge:?}: got {} want {height}",
                pb.dimensions.content.height
            );
            assert!(approx(pb.lines[0].baseline, baseline), "{edge:?}");
        }
    }

    #[test]
    fn line_fit_edge_is_the_default_edge_for_auto_trimming() {
        // With no `line-fit-edge`, auto reads as text (the existing behavior).
        let plain = trim(TextBoxTrim::TrimBoth, TextBoxEdge::Auto);
        // `line-fit-edge: cap alphabetic` makes auto trim to cap height and the baseline.
        let cap = ComputedStyle {
            line_fit_edge: LineFitEdge::Edges {
                over: TextBoxOver::Cap,
                under: TextBoxUnder::Alphabetic,
            },
            ..trim(TextBoxTrim::TrimBoth, TextBoxEdge::Auto)
        };
        // An explicit text-box-edge wins over line-fit-edge.
        let explicit = ComputedStyle {
            line_fit_edge: LineFitEdge::Edges {
                over: TextBoxOver::Cap,
                under: TextBoxUnder::Alphabetic,
            },
            ..trim(
                TextBoxTrim::TrimBoth,
                TextBoxEdge::Edges {
                    over: TextBoxOver::Cap,
                    under: TextBoxUnder::Text,
                },
            )
        };
        // `leading` reads as text for trimming.
        let leading = ComputedStyle {
            line_fit_edge: LineFitEdge::Leading,
            ..trim(TextBoxTrim::TrimBoth, TextBoxEdge::Auto)
        };
        for (style, height, baseline) in [
            (plain, 16.0, 12.8),
            (cap, 11.2, 11.2),
            (explicit, 14.4, 11.2),
            (leading, 16.0, 12.8),
        ] {
            let mut d = Doc::new();
            let (_, body) = d.html_body();
            let p = paragraph(&mut d, body, style, "x");
            let tree = d.layout();
            let pb = get(&tree, p);
            assert!(
                approx(pb.dimensions.content.height, height),
                "got {} want {height}",
                pb.dimensions.content.height
            );
            assert!(approx(pb.lines[0].baseline, baseline));
        }
    }

    #[test]
    fn line_fit_edge_ideographic_trims_through_inherited_children() {
        let mut d = Doc::new();
        let (_, body) = d.html_body();
        let parent = d.el(
            body,
            "div",
            ComputedStyle {
                line_fit_edge: LineFitEdge::Edges {
                    over: TextBoxOver::IdeographicInk,
                    under: TextBoxUnder::IdeographicInk,
                },
                ..trim(TextBoxTrim::TrimBoth, TextBoxEdge::Auto)
            },
        );
        let p = paragraph(
            &mut d,
            parent,
            ComputedStyle {
                line_fit_edge: LineFitEdge::Edges {
                    over: TextBoxOver::IdeographicInk,
                    under: TextBoxUnder::IdeographicInk,
                },
                ..block()
            },
            "x",
        );
        let tree = layout_with(&d.doc, &d.styles, &IdeoText, VIEWPORT, None);
        let pb = get(&tree, p);
        assert!(approx(pb.dimensions.content.height, 11.0));
        assert!(approx(pb.lines[0].baseline, 9.0));
    }
}

// ---------------------------------------------------------------- white-space-trim

fn ws_trim(before: bool, after: bool, inner: bool) -> lode_css::WhiteSpaceTrim {
    lode_css::WhiteSpaceTrim {
        discard_before: before,
        discard_after: after,
        discard_inner: inner,
    }
}

fn trim_style(trim: lode_css::WhiteSpaceTrim) -> ComputedStyle {
    ComputedStyle {
        white_space_trim: trim,
        ..inline()
    }
}

fn trim_block(width: f32, trim: lode_css::WhiteSpaceTrim) -> ComputedStyle {
    ComputedStyle {
        width: LPA::Px(width),
        white_space_trim: trim,
        ..block()
    }
}

fn pre_block(width: f32, trim: lode_css::WhiteSpaceTrim) -> ComputedStyle {
    ComputedStyle {
        white_space_collapse: WhiteSpace::Pre.collapse(),
        text_wrap_mode: lode_css::TextWrapMode::Nowrap,
        white_space_trim: trim,
        ..trim_block(width, trim)
    }
}

#[test]
fn white_space_trim_discard_before_and_after_trim_collapsible_spaces() {
    let mut d = Doc::new();
    let (_, body) = d.html_body();
    let before = d.el(body, "p", text_block(400.0, |_| {}));
    d.text(before, "a ");
    let s = d.el(before, "span", trim_style(ws_trim(true, false, false)));
    d.text(s, "b");
    let after = d.el(body, "p", text_block(400.0, |_| {}));
    let s = d.el(after, "span", trim_style(ws_trim(false, true, false)));
    d.text(s, "a");
    d.text(after, " b");
    // `discard-after` on an inner box discards the space after an enclosing box too.
    let nested = d.el(body, "p", text_block(400.0, |_| {}));
    d.text(nested, "p");
    let outer = d.el(nested, "span", inline());
    let inner = d.el(outer, "b", trim_style(ws_trim(false, true, false)));
    d.text(inner, "q");
    d.text(nested, " r");
    let t = d.layout();
    for p in [before, after, nested] {
        assert_eq!(
            line_texts(get(&t, p)).join(""),
            ["ab", "ab", "pqr"][[before, after, nested]
                .iter()
                .position(|&n| n == p)
                .unwrap()]
        );
    }
    let width = |n| {
        get(&t, n).lines[0]
            .fragments
            .iter()
            .map(|f| f.width)
            .sum::<f32>()
    };
    assert_eq!(width(before), 16.0);
    assert_eq!(width(nested), 24.0);
}

#[test]
fn white_space_trim_discard_inner_trims_the_element_and_keeps_outside_spaces() {
    let mut d = Doc::new();
    let (_, body) = d.html_body();
    let p = d.el(body, "p", text_block(400.0, |_| {}));
    d.text(p, "g ");
    let only = d.el(p, "span", trim_style(ws_trim(false, false, true)));
    d.text(only, " ");
    d.text(p, "h");
    // Nested inline elements: the outer `discard-inner` trims whitespace inside a nested
    // whitespace-only box and around the content.
    let q = d.el(body, "p", text_block(400.0, |_| {}));
    d.text(q, "[");
    let outer = d.el(q, "span", trim_style(ws_trim(false, false, true)));
    let inner = d.el(outer, "span", trim_style(ws_trim(false, false, true)));
    d.text(inner, " ");
    d.text(outer, " k ");
    d.text(q, "]");
    // A transparent nested box is crossed by the outer `discard-inner`.
    let r = d.el(body, "p", text_block(400.0, |_| {}));
    d.text(r, "m");
    let s = d.el(r, "span", trim_style(ws_trim(false, false, true)));
    let b = d.el(s, "b", inline());
    d.text(b, " n ");
    d.text(r, "o");
    let t = d.layout();
    assert_eq!(line_texts(get(&t, p)), ["g h"]);
    assert_eq!(line_texts(get(&t, q)), ["[k]"]);
    assert_eq!(line_texts(get(&t, r)), ["mno"]);
}

#[test]
fn white_space_trim_preserved_spaces_only_trim_for_discard_inner() {
    // `discard-before` and `discard-after` leave preserved spaces.
    let build = |trim: lode_css::WhiteSpaceTrim| {
        let mut d = Doc::new();
        let (_, body) = d.html_body();
        let p = d.el(body, "p", pre_block(400.0, lode_css::WhiteSpaceTrim::NONE));
        d.text(p, "a ");
        let s = d.el(
            p,
            "span",
            ComputedStyle {
                white_space_collapse: WhiteSpace::Pre.collapse(),
                text_wrap_mode: lode_css::TextWrapMode::Nowrap,
                ..trim_style(trim)
            },
        );
        d.text(s, "b");
        d.text(p, " c");
        let t = d.layout();
        line_texts(get(&t, p)).join("\n")
    };
    assert_eq!(build(ws_trim(true, false, false)), "a b c");
    assert_eq!(build(ws_trim(false, true, false)), "a b c");
    // An inline `discard-inner` discards all whitespace at its start and end, preserved
    // segment breaks included.
    let mut d = Doc::new();
    let (_, body) = d.html_body();
    let p = d.el(body, "p", pre_block(400.0, lode_css::WhiteSpaceTrim::NONE));
    d.text(p, "[");
    let s = d.el(
        p,
        "span",
        ComputedStyle {
            white_space_collapse: WhiteSpace::Pre.collapse(),
            text_wrap_mode: lode_css::TextWrapMode::Nowrap,
            ..trim_style(ws_trim(false, false, true))
        },
    );
    d.text(s, "\n\n  b\n  c\n\n");
    d.text(p, "]");
    let t = d.layout();
    assert_eq!(line_texts(get(&t, p)), ["[b", "  c]"]);
    // A collapsible space before an element whose own `white-space` is `pre` is trimmed.
    let mut d = Doc::new();
    let (_, body) = d.html_body();
    let p = d.el(body, "p", text_block(400.0, |_| {}));
    d.text(p, "a ");
    let s = d.el(
        p,
        "span",
        ComputedStyle {
            white_space_collapse: WhiteSpace::Pre.collapse(),
            text_wrap_mode: lode_css::TextWrapMode::Nowrap,
            ..trim_style(ws_trim(true, false, false))
        },
    );
    d.text(s, "b");
    d.text(p, "c");
    let t = d.layout();
    assert_eq!(line_texts(get(&t, p)), ["abc"]);
}

#[test]
fn white_space_trim_block_container_discard_inner_uses_segment_breaks() {
    let mut d = Doc::new();
    let (_, body) = d.html_body();
    let p = d.el(body, "p", pre_block(400.0, ws_trim(false, false, true)));
    d.text(p, "\n\n  some\npreformatted\n\n  text\n\n");
    // No segment break at an edge: nothing is discarded.
    let q = d.el(body, "p", pre_block(400.0, ws_trim(false, false, true)));
    d.text(q, "  some text  ");
    // Trailing spaces before the first segment break stay.
    let r = d.el(body, "p", pre_block(400.0, ws_trim(false, false, true)));
    d.text(r, "  some text  \t\n  \t\n");
    // Only whitespace with segment breaks: everything is discarded.
    let s = d.el(body, "p", pre_block(400.0, ws_trim(false, false, true)));
    d.text(s, "\n   \n");
    let t = d.layout();
    assert_eq!(
        line_texts(get(&t, p)),
        ["  some", "preformatted", "", "  text"]
    );
    assert_eq!(line_texts(get(&t, q)), ["  some text  "]);
    assert_eq!(line_texts(get(&t, r)), ["  some text  \t"]);
    assert!(get(&t, s).lines.is_empty());
}

#[test]
fn white_space_trim_stops_at_atomic_inlines_and_affects_intrinsic_widths() {
    let mut d = Doc::new();
    let (_, body) = d.html_body();
    let p = d.el(body, "p", text_block(400.0, |_| {}));
    d.text(p, "a ");
    let atom = d.el(p, "span", ib_with(|s| s.width = LPA::Px(8.0)));
    d.text(atom, "");
    d.text(p, " ");
    let s = d.el(p, "span", trim_style(ws_trim(true, false, false)));
    d.text(s, "b");
    d.text(p, "c");
    let t = d.layout();
    let line = &get(&t, p).lines[0];
    // The space before the atomic inline is kept; the one after it before the
    // `discard-before` box is discarded.
    assert_eq!(
        line.fragments
            .iter()
            .map(|f| f.text.as_ref())
            .collect::<Vec<_>>(),
        ["a ", "b", "c"]
    );
    assert_eq!(line.atomics.len(), 1);
    assert_eq!(
        line.fragments.iter().map(|f| f.width).collect::<Vec<_>>(),
        [16.0, 8.0, 8.0]
    );
    // Max-content and min-content widths merge the words when the space is discarded.
    let intrinsic = |trim: lode_css::WhiteSpaceTrim, avail: f32| {
        let mut d = Doc::new();
        let (_, body) = d.html_body();
        let p = para(&mut d, body, Some(avail));
        let box_ = d.el(p, "span", ib());
        d.text(box_, "X ");
        let s = d.el(box_, "span", trim_style(trim));
        d.text(s, "YYYY");
        let t = d.layout();
        get_any(&t, box_).dimensions.content.width
    };
    // Max-content: "X YYYY" is 48px; "XYYYY" is 40px.
    assert_eq!(intrinsic(lode_css::WhiteSpaceTrim::NONE, 800.0), 48.0);
    assert_eq!(intrinsic(ws_trim(true, false, false), 800.0), 40.0);
    // Min-content: "X YYYY" breaks at the space (widest word 32px); "XYYYY" is one word (40px).
    assert_eq!(intrinsic(lode_css::WhiteSpaceTrim::NONE, 4.0), 32.0);
    assert_eq!(intrinsic(ws_trim(true, false, false), 4.0), 40.0);
    // `discard-after` at the end merges the same way.
    let intrinsic_after = |trim: lode_css::WhiteSpaceTrim, avail: f32| {
        let mut d = Doc::new();
        let (_, body) = d.html_body();
        let p = para(&mut d, body, Some(avail));
        let box_ = d.el(p, "span", ib());
        let s = d.el(box_, "span", trim_style(trim));
        d.text(s, "YYYY");
        d.text(box_, " X");
        let t = d.layout();
        get_any(&t, box_).dimensions.content.width
    };
    assert_eq!(intrinsic_after(lode_css::WhiteSpaceTrim::NONE, 800.0), 48.0);
    assert_eq!(intrinsic_after(ws_trim(false, true, false), 800.0), 40.0);
    assert_eq!(intrinsic_after(lode_css::WhiteSpaceTrim::NONE, 4.0), 32.0);
    assert_eq!(intrinsic_after(ws_trim(false, true, false), 4.0), 40.0);
}

#[test]
fn white_space_trim_applies_to_inline_block_atomics_only() {
    let build = |atom: ComputedStyle, space_before: bool, space_after: bool| {
        let mut d = Doc::new();
        let (_, body) = d.html_body();
        let p = d.el(body, "p", text_block(400.0, |_| {}));
        if space_before {
            d.text(p, "a ");
        } else {
            d.text(p, "a");
        }
        let b = d.el(p, "span", atom);
        d.text(b, "b");
        if space_after {
            d.text(p, " c");
        } else {
            d.text(p, "c");
        }
        let t = d.layout();
        line_texts(get(&t, p)).into_iter().collect::<String>()
    };
    let ib_trim = |trim| ComputedStyle {
        white_space_trim: trim,
        ..ib()
    };
    assert_eq!(
        build(ib_trim(ws_trim(true, false, false)), true, false),
        "ac"
    );
    assert_eq!(
        build(ib_trim(ws_trim(false, true, false)), false, true),
        "ac"
    );
    assert_eq!(build(ib_trim(ws_trim(true, true, false)), true, true), "ac");
    // Inline-flex is not a block container.
    let flex_trim = ComputedStyle {
        display: Display::InlineFlex,
        white_space_trim: ws_trim(true, false, false),
        ..inline()
    };
    assert_eq!(build(flex_trim, true, false), "a c");
    // A replaced inline-block image is not a block container either.
    let mut d = Doc::new();
    let (_, body) = d.html_body();
    let p = d.el(body, "p", text_block(400.0, |_| {}));
    d.text(p, "a ");
    let img = d.el(
        p,
        "img",
        ComputedStyle {
            display: Display::InlineBlock,
            width: LPA::Px(8.0),
            height: LPA::Px(8.0),
            white_space_trim: ws_trim(true, false, false),
            ..inline()
        },
    );
    d.text(p, "c");
    let t = d.layout();
    assert_eq!(
        get(&t, p).lines[0].fragments[0].width,
        16.0,
        "space before a replaced inline-block is kept"
    );
    assert!(find_any(get(&t, p), img).is_some());
}

#[test]
fn hanging_final_bracket_does_not_wrap_the_last_word() {
    for (last, count) in [(false, 2), (true, 1)] {
        let mut d = Doc::new();
        let (_, body) = d.html_body();
        let p = d.el(
            body,
            "p",
            text_block(40.0, |s| {
                s.hanging_punctuation = hp(false, last, lode_css::HangingEnd::None)
            }),
        );
        d.text(p, "aa bb)");
        let t = d.layout();
        assert_eq!(get(&t, p).lines.len(), count);
    }
}

#[test]
fn hanging_punctuation_discounts_both_edges_when_fitting_words() {
    use lode_css::HangingEnd::{Allow, Force, None as N};
    for (text, style, lines) in [
        ("(aa bb", hp(true, false, N), 1),
        ("(aa bb)", hp(true, true, N), 1),
        ("aa bb,", hp(false, false, Allow), 1),
        ("aa bb.", hp(false, false, Force), 1),
        ("aa bb.", hp(true, true, N), 2),
    ] {
        let mut d = Doc::new();
        let (_, body) = d.html_body();
        let p = d.el(body, "p", hang_block(40., style));
        d.text(p, text);
        let t = d.layout();
        assert_eq!(get(&t, p).lines.len(), lines, "{text}");
    }
}

#[test]
fn rtl_and_mixed_lines_hang_at_the_visual_edges() {
    use lode_css::HangingEnd::None as N;
    for text in ["(אב גד)", "(אב cd)"] {
        let mut d = Doc::new();
        let (_, body) = d.html_body();
        let p = d.el(
            body,
            "p",
            text_block(40., |s| {
                s.direction = lode_css::Direction::Rtl;
                s.hanging_punctuation = hp(true, true, N);
            }),
        );
        d.text(p, text);
        let t = d.layout();
        let lines = &get(&t, p).lines;
        assert_eq!(lines.len(), 1, "{text}");
        let fs = &lines[0].fragments;
        assert_eq!(
            fs.iter().map(|f| f.origin.x).fold(f32::INFINITY, f32::min),
            -8.0
        );
        assert_eq!(
            fs.iter()
                .map(|f| f.origin.x + f.width)
                .fold(f32::NEG_INFINITY, f32::max),
            48.0
        );
    }
}

/// The cap's baseline is the sink-th column's baseline in a vertical block (`dir` -1 in
/// `vertical-rl`, +1 in `vertical-lr`), and the columns after the cap are shortened beside it.
#[test]
fn initial_letter_in_vertical_writing_modes_spans_and_excludes_columns() {
    use lode_css::WritingMode;
    for (mode, keyword) in [
        (WritingMode::VerticalRl, "vertical-rl"),
        (WritingMode::VerticalLr, "vertical-lr"),
    ] {
        let dir = if mode == WritingMode::VerticalRl {
            -1.0f32
        } else {
            1.0
        };
        let css = format!(
            "html,body{{margin:0;padding:0}}div{{margin:0;width:80px;height:200px;font-size:16px;line-height:16px;writing-mode:{keyword}}}div::first-letter{{initial-letter:3}}"
        );
        let (tree, nodes) = layout_dom_page(&css, &FakeText, |d, body| {
            let p = d.create_element("div", vec![]);
            d.append_child(body, p).unwrap();
            let t = d.create_text(DROP_TEXT);
            d.append_child(p, t).unwrap();
            vec![p]
        });
        let b = get(&tree, nodes[0]);
        let fs = cap_font_size(3.0);
        let cap_w = 0.5 * fs;
        assert!(b.lines.iter().all(|l| l.vertical), "{keyword}");
        assert_eq!(b.lines.len(), 4, "{keyword}");
        let line0 = &b.lines[0];
        let cap = &line0.fragments[0];
        assert_eq!(cap.text.as_ref(), "H", "{keyword}");
        assert!(approx(cap.font_size, fs), "{keyword}");
        assert!(approx(cap.width, cap_w), "{keyword}");
        assert!(approx(cap.origin.y, 0.0), "{keyword}");
        // Under alignment: the cap's baseline is the first column's baseline shifted two line
        // heights toward the block end.
        assert!(
            approx(cap.origin.x, line0.baseline + dir * 2.0 * 16.0),
            "{keyword}: cap {:?} line baseline {}",
            cap.origin,
            line0.baseline
        );
        // The rest of the first column starts below the cap's advance.
        assert!(
            approx(line0.fragments[1].origin.y, cap_w),
            "{keyword}: {:?}",
            line0.fragments[1].origin
        );
        // The next two columns are shortened beside the cap; the fourth is full height.
        for l in &b.lines[1..3] {
            assert!(approx(l.rect.y, cap_w), "{keyword}: {:?}", l.rect);
            assert!(
                approx(l.rect.height, 200.0 - cap_w),
                "{keyword}: {:?}",
                l.rect
            );
            assert!(approx(l.fragments[0].origin.y, cap_w), "{keyword}");
        }
        let full = &b.lines[3];
        assert!(
            approx(full.rect.y, 0.0) && approx(full.rect.height, 200.0),
            "{keyword}"
        );
        assert!(approx(full.fragments[0].origin.y, 0.0), "{keyword}");
    }
}

#[test]
fn initial_letter_in_vertical_modes_honours_the_sink() {
    use lode_css::WritingMode;
    for (mode, keyword) in [
        (WritingMode::VerticalRl, "vertical-rl"),
        (WritingMode::VerticalLr, "vertical-lr"),
    ] {
        let dir = if mode == WritingMode::VerticalRl {
            -1.0f32
        } else {
            1.0
        };
        let css = format!(
            "html,body{{margin:0;padding:0}}div{{margin:0;width:80px;height:200px;font-size:16px;line-height:16px;writing-mode:{keyword}}}div::first-letter{{initial-letter:3 2}}"
        );
        let (tree, nodes) = layout_dom_page(&css, &FakeText, |d, body| {
            let p = d.create_element("div", vec![]);
            d.append_child(body, p).unwrap();
            let t = d.create_text(DROP_TEXT);
            d.append_child(p, t).unwrap();
            vec![p]
        });
        let b = get(&tree, nodes[0]);
        let fs = cap_font_size(3.0);
        let cap_w = 0.5 * fs;
        let line0 = &b.lines[0];
        let cap = &line0.fragments[0];
        assert!(approx(cap.font_size, fs), "{keyword}");
        // `3 2`: sinks two columns (one line height toward the block end).
        assert!(
            approx(cap.origin.x, line0.baseline + dir * 16.0),
            "{keyword}: cap {:?} line baseline {}",
            cap.origin,
            line0.baseline
        );
        // Only the second column is shortened; the third is full height.
        assert!(approx(b.lines[1].rect.y, cap_w), "{keyword}");
        assert!(approx(b.lines[1].rect.height, 200.0 - cap_w), "{keyword}");
        assert!(
            approx(b.lines[2].rect.y, 0.0) && approx(b.lines[2].rect.height, 200.0),
            "{keyword}"
        );
    }
}

/// A ruby annotation that makes the first line taller shifts its baseline; the initial letter
/// follows that baseline, while its sink shift still uses the containing block's line-height
/// (CSS Inline Layout 3 §7.6.1).
#[test]
fn initial_letter_follows_the_ruby_raised_first_line_baseline() {
    let build = |under: bool| {
        let pos = if under {
            "ruby{ruby-position:under}"
        } else {
            ""
        };
        let css = format!(
            "html,body{{margin:0;padding:0}}p{{margin:0;width:160px;font-size:16px;line-height:16px}}p::first-letter{{initial-letter:3}}rt{{font-size:40px}}{pos}"
        );
        layout_dom_page(&css, &FakeText, |d, body| {
            let p = d.create_element("p", vec![]);
            d.append_child(body, p).unwrap();
            let t1 = d.create_text("Abc ");
            d.append_child(p, t1).unwrap();
            let ruby = d.create_element("ruby", vec![]);
            d.append_child(p, ruby).unwrap();
            let rt = d.create_element("rt", vec![]);
            d.append_child(ruby, rt).unwrap();
            let t2 = d.create_text("xyz");
            d.append_child(ruby, t2).unwrap();
            let t3 = d.create_text("ann");
            d.append_child(rt, t3).unwrap();
            let t4 = d.create_text(" def ghi jkl mno pqr stu vwx yz");
            d.append_child(p, t4).unwrap();
            vec![p]
        })
    };
    for under in [false, true] {
        let (tree, nodes) = build(under);
        let b = get(&tree, nodes[0]);
        assert!(b.lines.len() >= 3);
        let line0 = &b.lines[0];
        let cap = &line0.fragments[0];
        assert_eq!(cap.text.as_ref(), "A");
        assert!(line0.rect.height > 16.0, "under={under}: {:?}", line0.rect);
        // The cap's baseline is the first line's baseline plus `sink - 1` containing-block
        // line-heights, unaffected by the taller line or by later lines.
        assert!(
            approx(cap.origin.y, line0.baseline + 2.0 * 16.0),
            "under={under}: cap {:?} line baseline {} height {}",
            cap.origin,
            line0.baseline,
            line0.rect.height
        );
        let fs = cap_font_size(3.0);
        assert!(approx(cap.font_size, fs), "under={under}");
        assert!(approx(cap.width, 0.5 * fs), "under={under}");
    }
}
