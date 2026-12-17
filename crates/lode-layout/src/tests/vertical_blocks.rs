//! Vertical block flow, step 1: `writing-mode: vertical-rl | vertical-lr` on a block
//! container with block-level children only. The viewport is 800 x 600.

use lode_css::{
    BorderStyle, BoxSizing, Edges, LengthPercentage as LP, LengthPercentageAuto as LPA, WritingMode,
};

use super::*;
use crate::Rect;

fn vert(mode: WritingMode) -> ComputedStyle {
    ComputedStyle {
        writing_mode: mode,
        ..block()
    }
}

fn v_tree(mode: WritingMode) -> (Doc, NodeId, NodeId) {
    let mut d = Doc::new();
    let root = d.doc.root();
    let html = d.el(root, "html", vert(mode));
    let body = d.el(html, "body", vert(mode));
    (d, html, body)
}

fn bb(t: &LayoutTree, n: NodeId) -> Rect {
    get(t, n).dimensions.border_box()
}

fn xs(t: &LayoutTree, ns: &[NodeId]) -> Vec<f32> {
    ns.iter().map(|&n| bb(t, n).x).collect()
}

fn widths(t: &LayoutTree, ns: &[NodeId]) -> Vec<f32> {
    ns.iter().map(|&n| bb(t, n).width).collect()
}

#[test]
fn vertical_rl_stacks_children_right_to_left_and_sizes_auto_blocks() {
    let (mut d, html, body) = v_tree(WritingMode::VerticalRl);
    let a = d.el(
        body,
        "div",
        ComputedStyle {
            width: LPA::Px(100.0),
            ..vert(WritingMode::VerticalRl)
        },
    );
    let b = d.el(
        body,
        "div",
        ComputedStyle {
            width: LPA::Px(50.0),
            ..vert(WritingMode::VerticalRl)
        },
    );
    let c = d.el(
        body,
        "div",
        ComputedStyle {
            width: LPA::Px(30.0),
            ..vert(WritingMode::VerticalRl)
        },
    );
    let t = d.layout();
    let h = get(&t, html).dimensions;
    let bd = get(&t, body).dimensions;
    // The inline size (height) fills the viewport height; the block size (width) wraps the
    // children (180 px), placed from the right edge.
    assert_eq!(
        (h.content.x, h.content.y, h.content.width, h.content.height),
        (620.0, 0.0, 180.0, 600.0)
    );
    assert_eq!(
        (
            bd.content.x,
            bd.content.y,
            bd.content.width,
            bd.content.height
        ),
        (620.0, 0.0, 180.0, 600.0)
    );
    assert_eq!(xs(&t, &[a, b, c]), vec![700.0, 650.0, 620.0]);
    assert_eq!(widths(&t, &[a, b, c]), vec![100.0, 50.0, 30.0]);
    // Each child's auto height (inline size) fills the body's content height.
    for n in [a, b, c] {
        let d = get(&t, n).dimensions;
        assert_eq!((d.content.y, d.content.height), (0.0, 600.0));
    }
}

#[test]
fn vertical_lr_stacks_children_left_to_right() {
    let (mut d, html, body) = v_tree(WritingMode::VerticalLr);
    let a = d.el(
        body,
        "div",
        ComputedStyle {
            width: LPA::Px(100.0),
            ..vert(WritingMode::VerticalLr)
        },
    );
    let b = d.el(
        body,
        "div",
        ComputedStyle {
            width: LPA::Px(50.0),
            ..vert(WritingMode::VerticalLr)
        },
    );
    let c = d.el(
        body,
        "div",
        ComputedStyle {
            width: LPA::Px(30.0),
            ..vert(WritingMode::VerticalLr)
        },
    );
    let t = d.layout();
    let h = get(&t, html).dimensions;
    assert_eq!(
        (h.content.x, h.content.y, h.content.width, h.content.height),
        (0.0, 0.0, 180.0, 600.0)
    );
    assert_eq!(xs(&t, &[a, b, c]), vec![0.0, 100.0, 150.0]);
}

#[test]
fn fixed_width_and_height_map_through_the_writing_mode() {
    for mode in [WritingMode::VerticalRl, WritingMode::VerticalLr] {
        let (mut d, _, body) = v_tree(mode);
        d.styles.set(
            body,
            ComputedStyle {
                display: Display::FlowRoot,
                ..vert(mode)
            },
        );
        let style = ComputedStyle {
            width: LPA::Px(100.0),
            height: LPA::Auto,
            margin: Edges {
                top: LPA::Px(5.0),
                right: LPA::Px(10.0),
                bottom: LPA::Px(15.0),
                left: LPA::Px(20.0),
            },
            padding: Edges {
                top: LP::Px(2.0),
                right: LP::Px(3.0),
                bottom: LP::Px(4.0),
                left: LP::Px(6.0),
            },
            border_width: Edges {
                top: 1.0,
                right: 2.0,
                bottom: 3.0,
                left: 4.0,
            },
            border_style: Edges::all(BorderStyle::Solid),
            ..vert(mode)
        };
        let div = d.el(body, "div", style);
        let t = d.layout();
        let dims = get(&t, div).dimensions;
        // Physical top/bottom are the inline edges; left/right the block edges. The auto
        // height fills the body's inline size (600 px) less the margins and edges.
        assert_eq!((dims.content.width, dims.content.height), (100.0, 570.0));
        assert_eq!(
            (
                dims.padding.top,
                dims.padding.bottom,
                dims.padding.left,
                dims.padding.right
            ),
            (2.0, 4.0, 6.0, 3.0)
        );
        assert_eq!(
            (
                dims.border.top,
                dims.border.bottom,
                dims.border.left,
                dims.border.right
            ),
            (1.0, 3.0, 4.0, 2.0)
        );
        assert_eq!(
            (
                dims.margin.top,
                dims.margin.bottom,
                dims.margin.left,
                dims.margin.right
            ),
            (5.0, 15.0, 20.0, 10.0)
        );
        // y = top margin + border + padding; x = block start (right under rl): right margin,
        // border, padding from the block-start edge of the 145 px wide body.
        let body = get(&t, body).dimensions;
        assert_eq!(
            (body.content.width, body.content.x),
            (
                145.0,
                if mode == WritingMode::VerticalRl {
                    655.0
                } else {
                    0.0
                }
            )
        );
        assert_eq!(
            (dims.content.y, dims.content.x),
            (
                8.0,
                if mode == WritingMode::VerticalRl {
                    685.0
                } else {
                    30.0
                }
            )
        );
    }
}

#[test]
fn nested_vertical_blocks_wrap_their_children() {
    for mode in [WritingMode::VerticalRl, WritingMode::VerticalLr] {
        let (mut d, html, body) = v_tree(mode);
        let outer = d.el(
            body,
            "div",
            ComputedStyle {
                width: LPA::Px(200.0),
                ..vert(mode)
            },
        );
        let a = d.el(
            outer,
            "div",
            ComputedStyle {
                width: LPA::Px(50.0),
                ..vert(mode)
            },
        );
        let b = d.el(
            outer,
            "div",
            ComputedStyle {
                width: LPA::Px(70.0),
                ..vert(mode)
            },
        );
        let t = d.layout();
        let h = get(&t, html).dimensions;
        assert_eq!((h.content.width, h.content.height), (200.0, 600.0));
        let o = get(&t, outer).dimensions;
        assert_eq!((o.content.width, o.content.height), (200.0, 600.0));
        let a_dims = get(&t, a).dimensions;
        let b_dims = get(&t, b).dimensions;
        match mode {
            WritingMode::VerticalRl => {
                assert_eq!((a_dims.content.x, b_dims.content.x), (750.0, 680.0));
            }
            WritingMode::VerticalLr => {
                assert_eq!((a_dims.content.x, b_dims.content.x), (0.0, 50.0));
            }
            WritingMode::HorizontalTb => unreachable!(),
        }
        assert_eq!(
            (a_dims.content.height, b_dims.content.height),
            (600.0, 600.0)
        );
    }
}

#[test]
fn vertical_block_in_a_horizontal_parent_is_placed_and_sized() {
    let mut d = Doc::new();
    let (_, body) = d.html_body();
    let div = d.el(
        body,
        "div",
        ComputedStyle {
            width: LPA::Px(200.0),
            height: LPA::Px(300.0),
            ..vert(WritingMode::VerticalRl)
        },
    );
    let t = d.layout();
    let dims = get(&t, div).dimensions;
    // The vertical box's block start is its right edge, aligned with the body's right edge.
    assert_eq!(
        (
            dims.content.x,
            dims.content.y,
            dims.content.width,
            dims.content.height
        ),
        (600.0, 0.0, 200.0, 300.0)
    );
}

#[test]
fn inline_content_in_a_vertical_block_falls_back_to_horizontal() {
    let (mut d, _, body) = v_tree(WritingMode::VerticalRl);
    let div = d.el(body, "div", vert(WritingMode::VerticalRl));
    d.text(div, "hello");
    let t = d.layout();
    let box_ = get(&t, div);
    assert_eq!(box_.lines.len(), 1);
    // Horizontal fallback: width fills, height is the line height.
    assert!(box_.dimensions.content.width > 0.0);
    assert!(box_.dimensions.content.height > 0.0);
}

#[test]
fn block_axis_margins_collapse_along_the_horizontal_axis() {
    for mode in [WritingMode::VerticalRl, WritingMode::VerticalLr] {
        let (mut d, _, body) = v_tree(mode);
        d.styles.set(
            body,
            ComputedStyle {
                display: Display::FlowRoot,
                ..vert(mode)
            },
        );
        let style = |left: f32, right: f32| ComputedStyle {
            width: LPA::Px(50.0),
            margin: Edges {
                left: LPA::Px(left),
                right: LPA::Px(right),
                ..Edges::all(LPA::Px(0.0))
            },
            ..vert(mode)
        };
        // vertical-lr: block start is left. The 20 px end margin of the first child collapses
        // with the 10 px start margin of the second (20 px between them).
        let a = d.el(body, "div", style(10.0, 20.0));
        let b = d.el(body, "div", style(10.0, 30.0));
        let t = d.layout();
        let bd = get(&t, body).dimensions;
        // 10 + 50 + max(20, 10) + 50 + 30 = 160 px.
        assert_eq!(bd.content.width, 160.0);
        let (ax, bx) = (
            get(&t, a).dimensions.content.x,
            get(&t, b).dimensions.content.x,
        );
        match mode {
            WritingMode::VerticalLr => {
                assert_eq!((bd.content.x, ax, bx), (0.0, 10.0, 80.0));
            }
            WritingMode::VerticalRl => {
                // The block start is right: the first child has its 20 px start margin on the
                // right, then 50, then max(10, 30) = 30 between the children, then 50.
                assert_eq!((bd.content.x, ax, bx), (640.0, 730.0, 650.0));
            }
            WritingMode::HorizontalTb => unreachable!(),
        }
    }
}

#[test]
fn inline_axis_auto_margins_center_and_block_axis_auto_margins_are_zero() {
    for mode in [WritingMode::VerticalRl, WritingMode::VerticalLr] {
        let (mut d, _, body) = v_tree(mode);
        d.styles.set(
            body,
            ComputedStyle {
                display: Display::FlowRoot,
                ..vert(mode)
            },
        );
        // Inline axis (top/bottom): auto margins centre the 100 px height in 600 px.
        let centred = d.el(
            body,
            "div",
            ComputedStyle {
                width: LPA::Px(50.0),
                height: LPA::Px(100.0),
                margin: Edges {
                    top: LPA::Auto,
                    bottom: LPA::Auto,
                    left: LPA::Px(0.0),
                    right: LPA::Px(0.0),
                },
                ..vert(mode)
            },
        );
        // Block axis (left/right): auto margins are 0, so the box starts at the block start.
        let at_start = d.el(
            body,
            "div",
            ComputedStyle {
                width: LPA::Px(50.0),
                height: LPA::Px(100.0),
                margin: Edges {
                    top: LPA::Px(0.0),
                    bottom: LPA::Px(0.0),
                    left: LPA::Auto,
                    right: LPA::Auto,
                },
                ..vert(mode)
            },
        );
        let t = d.layout();
        let c = get(&t, centred).dimensions;
        assert_eq!(
            (c.content.y, c.margin.top, c.margin.bottom),
            (250.0, 250.0, 250.0)
        );
        let s = get(&t, at_start).dimensions;
        assert_eq!((s.margin.left, s.margin.right), (0.0, 0.0));
        let bd = get(&t, body).dimensions;
        assert_eq!(bd.content.width, 100.0);
        match mode {
            WritingMode::VerticalLr => {
                assert_eq!((bd.content.x, c.content.x, s.content.x), (0.0, 0.0, 50.0))
            }
            WritingMode::VerticalRl => assert_eq!(
                (bd.content.x, c.content.x, s.content.x),
                (700.0, 750.0, 700.0)
            ),
            WritingMode::HorizontalTb => unreachable!(),
        }
    }
}

#[test]
fn percentages_resolve_against_the_writing_mode_axes() {
    let (mut d, _, body) = v_tree(WritingMode::VerticalLr);
    d.styles.set(
        body,
        ComputedStyle {
            display: Display::FlowRoot,
            width: LPA::Px(400.0),
            height: LPA::Px(500.0),
            ..vert(WritingMode::VerticalLr)
        },
    );
    let div = d.el(
        body,
        "div",
        ComputedStyle {
            // The block size (width) is 50% of the parent's width; the inline size (height)
            // is 50% of the parent's height.
            width: LPA::Percent(50.0),
            height: LPA::Percent(50.0),
            padding: Edges {
                top: LP::Percent(10.0),
                left: LP::Percent(10.0),
                ..Edges::all(LP::Px(0.0))
            },
            ..vert(WritingMode::VerticalLr)
        },
    );
    let t = d.layout();
    let dims = get(&t, div).dimensions;
    // Margins and padding percentages resolve against the inline size (height, 500 px).
    assert_eq!((dims.content.width, dims.content.height), (200.0, 250.0));
    assert_eq!((dims.padding.top, dims.padding.left), (50.0, 50.0));
    // Height (inline size) 50% of 500 + 50 top padding = 300; width 200 + 50 left padding.
    assert_eq!((dims.content.y, dims.content.x), (50.0, 50.0));
    let bd = get(&t, body).dimensions;
    assert_eq!((bd.content.width, bd.content.height), (400.0, 500.0));
}

#[test]
fn border_box_sizing_subtracts_the_mapped_edges() {
    let (mut d, _, body) = v_tree(WritingMode::VerticalRl);
    d.styles.set(
        body,
        ComputedStyle {
            display: Display::FlowRoot,
            ..vert(WritingMode::VerticalRl)
        },
    );
    let div = d.el(
        body,
        "div",
        ComputedStyle {
            box_sizing: BoxSizing::BorderBox,
            width: LPA::Px(120.0),
            height: LPA::Px(80.0),
            padding: Edges {
                top: LP::Px(5.0),
                right: LP::Px(10.0),
                bottom: LP::Px(15.0),
                left: LP::Px(20.0),
            },
            border_width: Edges {
                top: 1.0,
                right: 2.0,
                bottom: 3.0,
                left: 4.0,
            },
            border_style: Edges::all(BorderStyle::Solid),
            ..vert(WritingMode::VerticalRl)
        },
    );
    let t = d.layout();
    let dims = get(&t, div).dimensions;
    // width 120 border-box less left padding 20, right 10 and border 4, 2 = 84 content width;
    // height 80 border-box less top padding 5, bottom 15 and border 1, 3 = 56 content height.
    assert_eq!((dims.content.width, dims.content.height), (84.0, 56.0));
    assert_eq!(dims.border_box().width, 120.0);
    assert_eq!(dims.border_box().height, 80.0);
}

#[test]
fn relative_offset_maps_through_the_writing_mode() {
    let (mut d, _, body) = v_tree(WritingMode::VerticalRl);
    d.styles.set(
        body,
        ComputedStyle {
            display: Display::FlowRoot,
            ..vert(WritingMode::VerticalRl)
        },
    );
    let div = d.el(
        body,
        "div",
        ComputedStyle {
            width: LPA::Px(100.0),
            height: LPA::Px(50.0),
            position: lode_css::Position::Relative,
            inset: Edges {
                top: LPA::Auto,
                right: LPA::Px(10.0),
                bottom: LPA::Auto,
                left: LPA::Px(20.0),
            },
            ..vert(WritingMode::VerticalRl)
        },
    );
    let t = d.layout();
    let c = get(&t, div).dimensions.content;
    // Both block-axis insets are set: the block-start one wins. Under vertical-rl the block
    // start is the right side, so `right: 10` moves the box 10 px left from x = 700.
    assert_eq!((c.x, c.y), (690.0, 0.0));
}

#[test]
fn deeply_nested_vertical_blocks_are_bounded() {
    for mode in [WritingMode::VerticalRl, WritingMode::VerticalLr] {
        let (mut d, _, body) = v_tree(mode);
        let mut parent = body;
        // More than the box tree's depth cap; deeper content generates no boxes.
        for _ in 0..400 {
            parent = d.el(
                parent,
                "div",
                ComputedStyle {
                    width: LPA::Px(10.0),
                    ..vert(mode)
                },
            );
        }
        let t = d.layout();
        let root = t.root.as_ref().expect("root box");
        assert!(root.dimensions.content.width >= 0.0);
        assert_eq!(get(&t, body).dimensions.content.height, 600.0);
    }
}
