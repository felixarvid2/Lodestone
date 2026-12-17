//! Vertical block flow: `writing-mode: vertical-rl | vertical-lr` on block containers
//! holding block-level children only (step 1). The viewport is 800 x 600 px.

use lode_css::{
    BorderStyle, ComputedStyle, Direction, Display, Edges, LengthPercentage as LP,
    LengthPercentageAuto as LPA, Overflow, Position, WritingMode,
};

use super::*;
use crate::Rect;

fn vblock(mode: WritingMode) -> ComputedStyle {
    ComputedStyle {
        display: Display::Block,
        writing_mode: mode,
        ..block()
    }
}

/// `html` and `body` both in `mode`, with no margins.
fn vertical_page(d: &mut Doc, mode: WritingMode) -> (NodeId, NodeId) {
    let (html, body) = d.html_body();
    d.styles.set(html, vblock(mode));
    d.styles.set(body, vblock(mode));
    (html, body)
}

fn content(t: &LayoutTree, n: NodeId) -> Rect {
    get(t, n).dimensions.content
}

#[test]
fn vertical_root_stacks_children_along_the_block_axis() {
    // Both modes: html and body wrap their content in physical width (block size) and
    // fill the viewport height (inline size). Children with physical width 100, 50 and
    // physical height auto fill the inline size (600).
    for (mode, xs) in [
        (WritingMode::VerticalLr, [0.0, 100.0]),
        (WritingMode::VerticalRl, [700.0, 650.0]),
    ] {
        let mut d = Doc::new();
        let (html, body) = vertical_page(&mut d, mode);
        let c1 = d.el(
            body,
            "div",
            ComputedStyle {
                width: LPA::Px(100.0),
                ..vblock(mode)
            },
        );
        let c2 = d.el(
            body,
            "div",
            ComputedStyle {
                width: LPA::Px(50.0),
                ..vblock(mode)
            },
        );
        let t = d.layout();
        let html_x = if mode == WritingMode::VerticalLr {
            0.0
        } else {
            650.0
        };
        assert_eq!(
            content(&t, html),
            Rect {
                x: html_x,
                y: 0.0,
                width: 150.0,
                height: 600.0
            },
            "{mode:?}"
        );
        let b = content(&t, body);
        assert_eq!(b.width, 150.0, "{mode:?}");
        assert_eq!(b.height, 600.0, "{mode:?}");
        assert_eq!(b.x, html_x, "{mode:?}");
        let r1 = content(&t, c1);
        let r2 = content(&t, c2);
        assert_eq!([r1.x, r2.x], xs, "{mode:?}");
        for r in [r1, r2] {
            assert_eq!((r.y, r.height), (0.0, 600.0), "{mode:?}");
        }
        assert_eq!((r1.width, r2.width), (100.0, 50.0), "{mode:?}");
    }
}

#[test]
fn physical_width_height_margins_borders_and_padding_map_through_the_writing_mode() {
    // vertical-lr: physical width = block size, height = inline size. The margins,
    // borders and padding are physical edges; top/bottom are inline edges, left/right
    // block edges.
    let mut d = Doc::new();
    let (html, body) = vertical_page(&mut d, WritingMode::VerticalLr);
    let b = d.el(
        body,
        "div",
        ComputedStyle {
            width: LPA::Px(200.0),
            height: LPA::Px(300.0),
            margin: Edges {
                top: LPA::Px(5.0),
                right: LPA::Px(20.0),
                bottom: LPA::Px(7.0),
                left: LPA::Px(10.0),
            },
            border_width: Edges {
                top: 4.0,
                right: 3.0,
                bottom: 5.0,
                left: 2.0,
            },
            border_style: Edges::all(BorderStyle::Solid),
            padding: Edges {
                top: LP::Px(6.0),
                right: LP::Px(4.0),
                bottom: LP::Px(8.0),
                left: LP::Px(3.0),
            },
            ..vblock(WritingMode::VerticalLr)
        },
    );
    let t = d.layout();
    let r = content(&t, b);
    // x = html content x (0) + left margin 10 + left border 2 + left padding 3.
    // y = top margin 5 + top border 4 + top padding 6.
    assert_eq!(
        r,
        Rect {
            x: 15.0,
            y: 15.0,
            width: 200.0,
            height: 300.0
        }
    );
    // html's physical width (block size) wraps body's border box and block-axis
    // margins (FlowRoot, so body's block-start/end margins do not collapse with it).
    let h = content(&t, html);
    assert_eq!(
        h.width,
        10.0 + 2.0 + 3.0 + 200.0 + 4.0 + 3.0 + 20.0,
        "wraps border box and margins"
    );
    assert_eq!(h.height, 600.0);
    // The border box of body in physical coordinates.
    let dims = get(&t, b).dimensions;
    assert_eq!(
        dims.border_box(),
        Rect {
            x: 10.0,
            y: 5.0,
            width: 212.0,
            height: 323.0
        }
    );
    // The physical height (inline size) is over-constrained in the 600 px inline size:
    // under `ltr` the inline-end (bottom) margin absorbs the rest (600 - 300 - 23 - 5).
    assert_eq!(
        dims.margin_box(),
        Rect {
            x: 0.0,
            y: 0.0,
            width: 242.0,
            height: 600.0
        }
    );
}

#[test]
fn vertical_rl_maps_the_edges_from_the_right() {
    let mut d = Doc::new();
    let (html, body) = vertical_page(&mut d, WritingMode::VerticalRl);
    let b = d.el(
        body,
        "div",
        ComputedStyle {
            width: LPA::Px(200.0),
            height: LPA::Px(300.0),
            margin: Edges {
                top: LPA::Px(5.0),
                right: LPA::Px(20.0),
                bottom: LPA::Px(7.0),
                left: LPA::Px(10.0),
            },
            border_width: Edges {
                top: 4.0,
                right: 3.0,
                bottom: 5.0,
                left: 2.0,
            },
            padding: Edges {
                top: LP::Px(6.0),
                right: LP::Px(4.0),
                bottom: LP::Px(8.0),
                left: LP::Px(3.0),
            },
            ..vblock(WritingMode::VerticalRl)
        },
    );
    let t = d.layout();
    // html wraps body in width: block-start right margin 20 + right border 3 + right
    // padding 4 + width 200 + left padding 3 + left border 2 + block-end left margin 10.
    let h = content(&t, html);
    assert_eq!(h.width, 20.0 + 3.0 + 4.0 + 200.0 + 3.0 + 2.0 + 10.0);
    assert_eq!(h.height, 600.0);
    // html itself starts at the right side of the 800 px viewport.
    assert_eq!(h.x, 800.0 - 242.0);
    // Body starts at html's block-start (right edge) minus its block-start margin and
    // border and padding.
    let r = content(&t, b);
    let right_edge = 800.0 - 20.0 - 3.0 - 4.0;
    assert_eq!(
        r,
        Rect {
            x: right_edge - 200.0,
            y: 15.0,
            width: 200.0,
            height: 300.0
        }
    );
}

#[test]
fn nested_vertical_blocks_size_and_stack() {
    for mode in [WritingMode::VerticalLr, WritingMode::VerticalRl] {
        let mut d = Doc::new();
        let (_, body) = vertical_page(&mut d, mode);
        d.styles.set(
            body,
            ComputedStyle {
                width: LPA::Px(400.0),
                height: LPA::Px(200.0),
                ..vblock(mode)
            },
        );
        let outer = d.el(
            body,
            "div",
            ComputedStyle {
                width: LPA::Px(120.0),
                height: LPA::Px(100.0),
                ..vblock(mode)
            },
        );
        let inner = d.el(
            outer,
            "div",
            ComputedStyle {
                width: LPA::Px(60.0),
                ..vblock(mode)
            },
        );
        let leaf = d.el(
            inner,
            "div",
            ComputedStyle {
                width: LPA::Px(30.0),
                height: LPA::Px(20.0),
                ..vblock(mode)
            },
        );
        let t = d.layout();
        let o = content(&t, outer);
        let i = content(&t, inner);
        let l = content(&t, leaf);
        // Outer is 120 wide and 100 high at body's block-start.
        if mode == WritingMode::VerticalLr {
            assert_eq!(
                o,
                Rect {
                    x: 0.0,
                    y: 0.0,
                    width: 120.0,
                    height: 100.0
                }
            );
            assert_eq!(
                i,
                Rect {
                    x: 0.0,
                    y: 0.0,
                    width: 60.0,
                    height: 100.0
                }
            );
            assert_eq!(
                l,
                Rect {
                    x: 0.0,
                    y: 0.0,
                    width: 30.0,
                    height: 20.0
                }
            );
        } else {
            // html (and body) are 400 wide and start at the right edge of the 800 px
            // viewport: the outer starts at body's block-start right edge, 800 - 120.
            assert_eq!(
                o,
                Rect {
                    x: 680.0,
                    y: 0.0,
                    width: 120.0,
                    height: 100.0
                }
            );
            assert_eq!(
                i,
                Rect {
                    x: 740.0,
                    y: 0.0,
                    width: 60.0,
                    height: 100.0
                }
            );
            assert_eq!(
                l,
                Rect {
                    x: 770.0,
                    y: 0.0,
                    width: 30.0,
                    height: 20.0
                }
            );
        }
    }
}

#[test]
fn block_axis_margins_collapse_between_vertical_siblings() {
    for mode in [WritingMode::VerticalLr, WritingMode::VerticalRl] {
        let mut d = Doc::new();
        let (_, body) = vertical_page(&mut d, mode);
        d.styles.set(
            body,
            ComputedStyle {
                width: LPA::Px(400.0),
                height: LPA::Px(200.0),
                ..vblock(mode)
            },
        );
        let (m1, m2) = match mode {
            WritingMode::VerticalLr => {
                ((LPA::Px(20.0), LPA::Px(0.0)), (LPA::Px(0.0), LPA::Px(30.0)))
            }
            _ => ((LPA::Px(0.0), LPA::Px(20.0)), (LPA::Px(30.0), LPA::Px(0.0))),
        };
        let a = d.el(
            body,
            "div",
            ComputedStyle {
                width: LPA::Px(100.0),
                height: LPA::Px(50.0),
                margin: Edges {
                    top: LPA::Px(0.0),
                    right: m1.0,
                    bottom: LPA::Px(0.0),
                    left: m1.1,
                },
                ..vblock(mode)
            },
        );
        let b = d.el(
            body,
            "div",
            ComputedStyle {
                width: LPA::Px(80.0),
                height: LPA::Px(50.0),
                margin: Edges {
                    top: LPA::Px(0.0),
                    right: m2.0,
                    bottom: LPA::Px(0.0),
                    left: m2.1,
                },
                ..vblock(mode)
            },
        );
        let t = d.layout();
        let ra = content(&t, a);
        let rb = content(&t, b);
        if mode == WritingMode::VerticalLr {
            // a at the left; b starts after a's width + the collapsed max(20, 30).
            assert_eq!(
                ra,
                Rect {
                    x: 0.0,
                    y: 0.0,
                    width: 100.0,
                    height: 50.0
                }
            );
            assert_eq!(
                rb,
                Rect {
                    x: 130.0,
                    y: 0.0,
                    width: 80.0,
                    height: 50.0
                }
            );
        } else {
            // html, body and the 400 px body start at the right edge: a is at 800 - 100
            // = 700; its left (block-end) margin 20 and b's right (block-start) margin
            // 30 collapse to 30, so b's right edge is 670 and b starts at 590.
            assert_eq!(
                ra,
                Rect {
                    x: 700.0,
                    y: 0.0,
                    width: 100.0,
                    height: 50.0
                }
            );
            assert_eq!(
                rb,
                Rect {
                    x: 590.0,
                    y: 0.0,
                    width: 80.0,
                    height: 50.0
                }
            );
        }
    }
}

#[test]
fn vertical_box_in_a_horizontal_parent_is_placed_by_the_parents_rules() {
    // body is 800 x 600 horizontal; the vertical child is 200 x 100 with auto left/right
    // margins: the parent's rules centre it (CSS 2.1 §10.3.3 in the parent's mode).
    let mut d = Doc::new();
    let (_, body) = d.html_body();
    let child = d.el(
        body,
        "div",
        ComputedStyle {
            writing_mode: WritingMode::VerticalRl,
            width: LPA::Px(200.0),
            height: LPA::Px(100.0),
            margin: Edges {
                top: LPA::Px(0.0),
                right: LPA::Auto,
                bottom: LPA::Px(0.0),
                left: LPA::Auto,
            },
            ..block()
        },
    );
    let nested = d.el(
        child,
        "div",
        ComputedStyle {
            width: LPA::Px(50.0),
            height: LPA::Px(20.0),
            ..vblock(WritingMode::VerticalRl)
        },
    );
    let t = d.layout();
    let c = content(&t, child);
    assert_eq!(
        c,
        Rect {
            x: 300.0,
            y: 0.0,
            width: 200.0,
            height: 100.0
        }
    );
    // Inside the vertical child its own vertical-rl block flow starts at the right edge.
    let n = content(&t, nested);
    assert_eq!(
        n,
        Rect {
            x: 450.0,
            y: 0.0,
            width: 50.0,
            height: 20.0
        }
    );
}

#[test]
fn over_constrained_orthogonal_box_uses_the_parents_direction() {
    let run = |dir: Direction| {
        let mut d = Doc::new();
        let (_, body) = d.html_body();
        d.styles.set(
            body,
            ComputedStyle {
                direction: dir,
                ..block()
            },
        );
        let child = d.el(
            body,
            "div",
            ComputedStyle {
                writing_mode: WritingMode::VerticalLr,
                width: LPA::Px(200.0),
                height: LPA::Px(100.0),
                margin: Edges {
                    top: LPA::Px(0.0),
                    right: LPA::Px(20.0),
                    bottom: LPA::Px(0.0),
                    left: LPA::Px(10.0),
                },
                ..block()
            },
        );
        let t = d.layout();
        let dims = get(&t, child).dimensions;
        (dims.content.x, dims.margin.left, dims.margin.right)
    };
    // ltr: the right margin gives way (800 - 200 - 10 = 590).
    assert_eq!(run(Direction::Ltr), (10.0, 10.0, 590.0));
    // rtl: the left margin gives way (800 - 200 - 20 = 580).
    assert_eq!(run(Direction::Rtl), (580.0, 580.0, 20.0));
}

#[test]
fn orthogonal_root_establishes_an_independent_formatting_context() {
    // body is horizontal (800 wide): the vertical child is 20 + 740 + 40 wide
    // (width auto fills the space left by its horizontal margins). Its block-axis
    // margins (physical right 40 and left 20) must not collapse with its first child's
    // physical right margin 30: the child is placed 30 from the outer content's right
    // edge instead of 0.
    let mut d = Doc::new();
    let (_, body) = d.html_body();
    let outer = d.el(
        body,
        "div",
        ComputedStyle {
            writing_mode: WritingMode::VerticalRl,
            height: LPA::Px(100.0),
            margin: Edges {
                top: LPA::Px(0.0),
                right: LPA::Px(40.0),
                bottom: LPA::Px(0.0),
                left: LPA::Px(20.0),
            },
            ..block()
        },
    );
    let inner = d.el(
        outer,
        "div",
        ComputedStyle {
            width: LPA::Px(40.0),
            height: LPA::Px(50.0),
            margin: Edges {
                top: LPA::Px(0.0),
                right: LPA::Px(30.0),
                bottom: LPA::Px(0.0),
                left: LPA::Px(0.0),
            },
            ..vblock(WritingMode::VerticalRl)
        },
    );
    let t = d.layout();
    let o = content(&t, outer);
    assert_eq!(
        o,
        Rect {
            x: 20.0,
            y: 0.0,
            width: 740.0,
            height: 100.0
        }
    );
    // Outer content right edge = 760; inner starts 30 left of it, 40 wide.
    let i = content(&t, inner);
    assert_eq!(
        i,
        Rect {
            x: 690.0,
            y: 0.0,
            width: 40.0,
            height: 50.0
        }
    );
}

#[test]
fn direction_rtl_starts_the_vertical_inline_axis_at_the_bottom() {
    let mut d = Doc::new();
    let (html, body) = vertical_page(&mut d, WritingMode::VerticalRl);
    d.styles.set(
        html,
        ComputedStyle {
            direction: Direction::Rtl,
            ..vblock(WritingMode::VerticalRl)
        },
    );
    d.styles.set(
        body,
        ComputedStyle {
            direction: Direction::Rtl,
            ..vblock(WritingMode::VerticalRl)
        },
    );
    let child = d.el(
        body,
        "div",
        ComputedStyle {
            width: LPA::Px(100.0),
            height: LPA::Px(100.0),
            ..vblock(WritingMode::VerticalRl)
        },
    );
    let t = d.layout();
    // html fills the 600 px inline size; body does too. The child is 100 high and the
    // inline-start is the bottom: it sits at y = 500.
    let r = content(&t, child);
    assert_eq!(
        r,
        Rect {
            x: 700.0,
            y: 500.0,
            width: 100.0,
            height: 100.0
        }
    );
}

#[test]
fn unsupported_vertical_subtrees_fall_back_without_panicking() {
    // Inline content (text) is step 2: a vertical root with text lays out horizontally
    // (documented) and produces a box.
    let mut d = Doc::new();
    let (_, body) = vertical_page(&mut d, WritingMode::VerticalRl);
    d.text(body, "hello");
    let t = d.layout();
    assert!(t.root.is_some());
    // Floats are unsupported: fall back horizontally.
    let mut d = Doc::new();
    let (_, body) = vertical_page(&mut d, WritingMode::VerticalLr);
    d.el(
        body,
        "div",
        ComputedStyle {
            float: lode_css::Float::Left,
            width: LPA::Px(50.0),
            ..vblock(WritingMode::VerticalLr)
        },
    );
    let t = d.layout();
    assert!(t.root.is_some());
    // An overlapping/scroll container falls back too.
    let mut d = Doc::new();
    let (_, body) = vertical_page(&mut d, WritingMode::VerticalLr);
    d.styles.set(
        body,
        ComputedStyle {
            overflow_x: Overflow::Auto,
            overflow_y: Overflow::Auto,
            ..vblock(WritingMode::VerticalLr)
        },
    );
    let t = d.layout();
    assert!(t.root.is_some());
    // Relative positioning is not supported in the vertical flow either.
    let mut d = Doc::new();
    let (_, body) = vertical_page(&mut d, WritingMode::VerticalRl);
    d.el(
        body,
        "div",
        ComputedStyle {
            position: Position::Relative,
            ..vblock(WritingMode::VerticalRl)
        },
    );
    let t = d.layout();
    assert!(t.root.is_some());
}

#[test]
fn deeply_nested_vertical_boxes_are_bounded() {
    // Box generation stops descending past its depth limit; the mapped tree must not add
    // unbounded recursion (a test-only robustness check).
    let mut d = Doc::new();
    let (_, body) = vertical_page(&mut d, WritingMode::VerticalLr);
    let mut p = body;
    for _ in 0..300 {
        p = d.el(
            p,
            "div",
            ComputedStyle {
                width: LPA::Px(10.0),
                ..vblock(WritingMode::VerticalLr)
            },
        );
    }
    let t = d.layout();
    assert!(t.root.is_some());
}
