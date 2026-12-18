//! `anchor()` with implicit anchors (`position-anchor`), the logical and inset-relative
//! `<anchor-side>` values, and `anchor-scope` (CSS Anchor Positioning 1 §2.2, §3.1, §3.2).
//!
//! The viewport is 800 x 600. Boxes have no backgrounds: the tests check where the
//! positioned box's border box lands.

use std::sync::Arc;

use lode_css::{AnchorFunction, AnchorScope, AnchorSide, Direction, WritingMode};

use super::*;
use crate::Rect;

const AUTO: LPA = LPA::Auto;

fn px(v: f32) -> LPA {
    LPA::Px(v)
}

fn anchor(name: Option<&str>, side: AnchorSide) -> LPA {
    LPA::Anchor(Arc::new(AnchorFunction {
        name: name.map(Arc::from),
        side,
        fallback: None,
    }))
}

/// A block-level anchor 40 x 20 at (20, 30) named `--a`.
fn anchor_style() -> ComputedStyle {
    ComputedStyle {
        anchor_name: vec![Arc::from("--a")],
        width: px(40.0),
        height: px(20.0),
        margin: Edges {
            top: px(30.0),
            // An auto right margin keeps the anchor at x = 20 in an rtl containing block.
            right: AUTO,
            bottom: px(0.0),
            left: px(20.0),
        },
        ..block()
    }
}

/// An absolutely positioned 10 x 10 box with the given inset properties.
fn absolute(inset: (LPA, LPA, LPA, LPA)) -> ComputedStyle {
    let (top, right, bottom, left) = inset;
    ComputedStyle {
        position: Position::Absolute,
        width: px(10.0),
        height: px(10.0),
        inset: Edges {
            top,
            right,
            bottom,
            left,
        },
        ..block()
    }
}

fn rect(t: &LayoutTree, n: NodeId) -> Rect {
    get(t, n).dimensions.border_box()
}

fn origin(t: &LayoutTree, n: NodeId) -> (f32, f32) {
    let r = rect(t, n);
    (r.x, r.y)
}

fn relative_cb() -> ComputedStyle {
    ComputedStyle {
        display: Display::FlowRoot,
        position: Position::Relative,
        width: px(200.0),
        height: px(100.0),
        ..block()
    }
}

/// A 200 x 100 containing block (`position: relative`) holding the anchor `#a` and the
/// positioned box `#t`; returns the boxes' origins.
fn in_cb(cb: &ComputedStyle, t_style: ComputedStyle) -> ((f32, f32), (f32, f32)) {
    let mut d = Doc::new();
    let (_, body) = d.html_body();
    let c = d.el(body, "div", cb.clone());
    let a = d.el(c, "div", anchor_style());
    let t = d.el(c, "div", t_style);
    let tree = d.layout();
    (origin(&tree, a), origin(&tree, t))
}

/// The origin of an absolutely positioned 10 x 10 box in the 200 x 100 containing block
/// with `position-anchor: --a` and the given insets.
fn placed(inset: (LPA, LPA, LPA, LPA)) -> (f32, f32) {
    let s = ComputedStyle {
        position_anchor: Some(Arc::from("--a")),
        ..absolute(inset)
    };
    in_cb(&relative_cb(), s).1
}

#[test]
fn an_omitted_name_uses_position_anchor() {
    // `left: anchor(right)` aligns the left edge with the anchor's right edge (x = 60).
    assert_eq!(
        placed((px(0.0), AUTO, AUTO, anchor(None, AnchorSide::Right))),
        (60.0, 0.0)
    );
    // `position-anchor: auto` has no default anchor: the fallback is used.
    let s = ComputedStyle {
        position_anchor: None,
        ..absolute((
            px(0.0),
            AUTO,
            AUTO,
            LPA::Anchor(Arc::new(AnchorFunction {
                name: None,
                side: AnchorSide::Right,
                fallback: Some(px(7.0)),
            })),
        ))
    };
    let (_, t) = in_cb(&relative_cb(), s);
    assert_eq!(t, (7.0, 0.0));
}

#[test]
fn implicit_anchor_works_in_every_inset_property() {
    // The anchor covers x 20..60, y 30..50.
    assert_eq!(
        placed((px(0.0), AUTO, AUTO, anchor(None, AnchorSide::Right))),
        (60.0, 0.0)
    );
    assert_eq!(
        placed((px(0.0), anchor(None, AnchorSide::Left), AUTO, AUTO)),
        (10.0, 0.0)
    );
    assert_eq!(
        placed((anchor(None, AnchorSide::Bottom), AUTO, AUTO, px(0.0))),
        (0.0, 50.0)
    );
    assert_eq!(
        placed((AUTO, AUTO, anchor(None, AnchorSide::Top), px(0.0))),
        (0.0, 20.0)
    );
}

#[test]
fn inside_and_outside_follow_the_inset_side() {
    // The anchor covers x 20..60, y 30..50; the box is 10 x 10.
    assert_eq!(
        placed((px(0.0), AUTO, AUTO, anchor(None, AnchorSide::Inside))),
        (20.0, 0.0)
    );
    assert_eq!(
        placed((px(0.0), AUTO, AUTO, anchor(None, AnchorSide::Outside))),
        (60.0, 0.0)
    );
    // `right: anchor(inside)` puts the box's right edge at the anchor's right (60).
    assert_eq!(
        placed((px(0.0), anchor(None, AnchorSide::Inside), AUTO, AUTO)),
        (50.0, 0.0)
    );
    assert_eq!(
        placed((px(0.0), anchor(None, AnchorSide::Outside), AUTO, AUTO)),
        (10.0, 0.0)
    );
    assert_eq!(
        placed((anchor(None, AnchorSide::Inside), AUTO, AUTO, px(0.0))),
        (0.0, 30.0)
    );
    assert_eq!(
        placed((anchor(None, AnchorSide::Outside), AUTO, AUTO, px(0.0))),
        (0.0, 50.0)
    );
    assert_eq!(
        placed((AUTO, AUTO, anchor(None, AnchorSide::Inside), px(0.0))),
        (0.0, 40.0)
    );
    assert_eq!(
        placed((AUTO, AUTO, anchor(None, AnchorSide::Outside), px(0.0))),
        (0.0, 20.0)
    );
}

#[test]
fn start_and_end_resolve_in_the_containing_blocks_writing_mode() {
    let run = |wm: WritingMode, dir: Direction, inset: (LPA, LPA, LPA, LPA)| {
        let cb = ComputedStyle {
            writing_mode: wm,
            direction: dir,
            ..relative_cb()
        };
        let s = ComputedStyle {
            position_anchor: Some(Arc::from("--a")),
            ..absolute(inset)
        };
        in_cb(&cb, s).1
    };
    // Horizontal-tb, ltr: start/end on left are left/right; on top they are top/bottom.
    assert_eq!(
        run(
            WritingMode::HorizontalTb,
            Direction::Ltr,
            (px(0.0), AUTO, AUTO, anchor(None, AnchorSide::Start))
        ),
        (20.0, 0.0)
    );
    assert_eq!(
        run(
            WritingMode::HorizontalTb,
            Direction::Ltr,
            (px(0.0), AUTO, AUTO, anchor(None, AnchorSide::End))
        ),
        (60.0, 0.0)
    );
    assert_eq!(
        run(
            WritingMode::HorizontalTb,
            Direction::Ltr,
            (anchor(None, AnchorSide::Start), AUTO, AUTO, px(0.0))
        ),
        (0.0, 30.0)
    );
    assert_eq!(
        run(
            WritingMode::HorizontalTb,
            Direction::Ltr,
            (anchor(None, AnchorSide::End), AUTO, AUTO, px(0.0))
        ),
        (0.0, 50.0)
    );
    // Horizontal-tb, rtl: the inline start is the right side, the block start is still top.
    assert_eq!(
        run(
            WritingMode::HorizontalTb,
            Direction::Rtl,
            (px(0.0), AUTO, AUTO, anchor(None, AnchorSide::Start))
        ),
        (60.0, 0.0)
    );
    assert_eq!(
        run(
            WritingMode::HorizontalTb,
            Direction::Rtl,
            (anchor(None, AnchorSide::Start), AUTO, AUTO, px(0.0))
        ),
        (0.0, 30.0)
    );
    // Vertical-rl: top/bottom are the inline axis (start = top); left/right are the block
    // axis (start = right).
    assert_eq!(
        run(
            WritingMode::VerticalRl,
            Direction::Ltr,
            (anchor(None, AnchorSide::Start), AUTO, AUTO, px(0.0))
        ),
        (0.0, 30.0)
    );
    assert_eq!(
        run(
            WritingMode::VerticalRl,
            Direction::Ltr,
            (anchor(None, AnchorSide::End), AUTO, AUTO, px(0.0))
        ),
        (0.0, 50.0)
    );
    assert_eq!(
        run(
            WritingMode::VerticalRl,
            Direction::Ltr,
            (px(0.0), AUTO, AUTO, anchor(None, AnchorSide::Start))
        ),
        (60.0, 0.0)
    );
    assert_eq!(
        run(
            WritingMode::VerticalRl,
            Direction::Ltr,
            (px(0.0), AUTO, AUTO, anchor(None, AnchorSide::End))
        ),
        (20.0, 0.0)
    );
    // Vertical-lr: the block axis runs left to right, so its start is the left side.
    assert_eq!(
        run(
            WritingMode::VerticalLr,
            Direction::Ltr,
            (px(0.0), AUTO, AUTO, anchor(None, AnchorSide::Start))
        ),
        (20.0, 0.0)
    );
    assert_eq!(
        run(
            WritingMode::VerticalLr,
            Direction::Ltr,
            (px(0.0), AUTO, AUTO, anchor(None, AnchorSide::End))
        ),
        (60.0, 0.0)
    );
}

#[test]
fn self_start_and_self_end_resolve_in_the_positioned_boxs_writing_mode() {
    let run = |own: (WritingMode, Direction), inset: (LPA, LPA, LPA, LPA)| {
        let s = ComputedStyle {
            writing_mode: own.0,
            direction: own.1,
            position_anchor: Some(Arc::from("--a")),
            ..absolute(inset)
        };
        in_cb(&relative_cb(), s).1
    };
    // The containing block is ltr horizontal-tb, so `start` is the left side; the
    // positioned box is vertical-rl, so its own block start is the right side.
    assert_eq!(
        run(
            (WritingMode::VerticalRl, Direction::Ltr),
            (px(0.0), AUTO, AUTO, anchor(None, AnchorSide::Start))
        ),
        (20.0, 0.0)
    );
    assert_eq!(
        run(
            (WritingMode::VerticalRl, Direction::Ltr),
            (px(0.0), AUTO, AUTO, anchor(None, AnchorSide::SelfStart))
        ),
        (60.0, 0.0)
    );
    assert_eq!(
        run(
            (WritingMode::VerticalRl, Direction::Ltr),
            (px(0.0), AUTO, AUTO, anchor(None, AnchorSide::SelfEnd))
        ),
        (20.0, 0.0)
    );
    // An rtl positioned box in a ltr containing block: its own inline start is the right.
    assert_eq!(
        run(
            (WritingMode::HorizontalTb, Direction::Rtl),
            (px(0.0), AUTO, AUTO, anchor(None, AnchorSide::SelfStart))
        ),
        (60.0, 0.0)
    );
    assert_eq!(
        run(
            (WritingMode::HorizontalTb, Direction::Rtl),
            (px(0.0), AUTO, AUTO, anchor(None, AnchorSide::Start))
        ),
        (20.0, 0.0)
    );
}

/// A block-level 10 px tall box in normal flow with `style`.
fn ten_px_anchor(style: impl FnOnce(&mut ComputedStyle)) -> ComputedStyle {
    let mut s = ComputedStyle {
        height: px(10.0),
        ..block()
    };
    style(&mut s);
    s
}

fn scoped_positioned() -> ComputedStyle {
    // `top: anchor(bottom)` with the default anchor `--a` at x = 0.
    ComputedStyle {
        position_anchor: Some(Arc::from("--a")),
        ..absolute((anchor(None, AnchorSide::Bottom), AUTO, AUTO, px(0.0)))
    }
}

#[test]
fn a_sibling_cannot_match_an_anchor_inside_anchor_scope() {
    let mut d = Doc::new();
    let (_, body) = d.html_body();
    d.el(body, "div", ten_px_anchor(|_| {}));
    d.el(
        body,
        "div",
        ten_px_anchor(|s| s.anchor_name = vec![Arc::from("--a")]),
    );
    d.el(
        body,
        "div",
        ten_px_anchor(|s| {
            s.anchor_name = vec![Arc::from("--a")];
            s.anchor_scope = AnchorScope::Names(vec![Arc::from("--a")]);
        }),
    );
    let t = d.el(body, "div", scoped_positioned());
    let tree = d.layout();
    // The anchor at y = 10 has its bottom at 20; the scoped one at y = 20 is skipped.
    assert_eq!(origin(&tree, t), (0.0, 20.0));
}

#[test]
fn an_anchor_in_scope_is_visible_to_descendants() {
    let mut d = Doc::new();
    let (_, body) = d.html_body();
    // An unscoped sibling anchor before the scope must lose to the scoped anchor.
    d.el(
        body,
        "div",
        ten_px_anchor(|s| s.anchor_name = vec![Arc::from("--a")]),
    );
    let scope = d.el(
        body,
        "div",
        ten_px_anchor(|s| s.anchor_scope = AnchorScope::Names(vec![Arc::from("--a")])),
    );
    d.el(
        scope,
        "div",
        ten_px_anchor(|s| s.anchor_name = vec![Arc::from("--a")]),
    );
    let t = d.el(scope, "div", scoped_positioned());
    let tree = d.layout();
    // Inside the scope (which starts at y = 10), the anchor spans y 10..20; the box
    // starts at its bottom.
    assert_eq!(origin(&tree, t), (0.0, 20.0));
}

#[test]
fn anchor_scope_all_scopes_every_name() {
    let mut d = Doc::new();
    let (_, body) = d.html_body();
    d.el(
        body,
        "div",
        ten_px_anchor(|s| s.anchor_name = vec![Arc::from("--a")]),
    );
    d.el(
        body,
        "div",
        ten_px_anchor(|s| s.anchor_name = vec![Arc::from("--b")]),
    );
    let scope = d.el(
        body,
        "div",
        ten_px_anchor(|s| s.anchor_scope = AnchorScope::All),
    );
    d.el(
        scope,
        "div",
        ten_px_anchor(|s| s.anchor_name = vec![Arc::from("--a")]),
    );
    d.el(
        scope,
        "div",
        ten_px_anchor(|s| s.anchor_name = vec![Arc::from("--b")]),
    );
    let t = d.el(
        body,
        "div",
        ComputedStyle {
            position_anchor: Some(Arc::from("--b")),
            ..scoped_positioned()
        },
    );
    let tree = d.layout();
    // The --b anchor at y = 10 (bottom 20) is the last in scope; the scoped ones are hidden.
    assert_eq!(origin(&tree, t), (0.0, 20.0));
}

#[test]
fn anchor_scope_names_only_limit_the_names_they_list() {
    let mut d = Doc::new();
    let (_, body) = d.html_body();
    d.el(
        body,
        "div",
        ten_px_anchor(|s| s.anchor_name = vec![Arc::from("--b")]),
    );
    d.el(
        body,
        "div",
        ten_px_anchor(|s| s.anchor_name = vec![Arc::from("--a")]),
    );
    let scope = d.el(
        body,
        "div",
        ten_px_anchor(|s| s.anchor_scope = AnchorScope::Names(vec![Arc::from("--a")])),
    );
    d.el(
        scope,
        "div",
        ten_px_anchor(|s| s.anchor_name = vec![Arc::from("--b")]),
    );
    d.el(
        scope,
        "div",
        ten_px_anchor(|s| s.anchor_name = vec![Arc::from("--a")]),
    );
    d.el(
        scope,
        "div",
        ten_px_anchor(|s| s.anchor_name = vec![Arc::from("--a")]),
    );
    let a = d.el(body, "div", scoped_positioned());
    let b = d.el(
        body,
        "div",
        ComputedStyle {
            position_anchor: Some(Arc::from("--b")),
            ..scoped_positioned()
        },
    );
    let tree = d.layout();
    // --a: scoped anchors are hidden, so the unscoped sibling at y = 10 (bottom 20) wins.
    assert_eq!(origin(&tree, a), (0.0, 20.0));
    // --b: only --a is scoped; the scope's --b child is at y = 20 (bottom 30).
    assert_eq!(origin(&tree, b), (0.0, 30.0));
}
