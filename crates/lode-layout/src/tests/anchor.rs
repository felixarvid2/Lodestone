//! `anchor()` with implicit anchors (`position-anchor`), the logical and inset-relative
//! `<anchor-side>` values, and `anchor-scope` (CSS Anchor Positioning 1 §2.2, §3.1, §3.2).
//!
//! The viewport is 800 x 600. Boxes have no backgrounds: the tests check where the
//! positioned box's border box lands.

use std::sync::Arc;

use lode_css::{
    AlignItems, AnchorFunction, AnchorScope, AnchorSide, AnchorSize, AnchorSizeFunction, Direction,
    Origin, PositionArea, PositionAreaAxis as PA, WritingMode, compute_styles, parse_stylesheet,
    user_agent_stylesheet,
};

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
        anchor_name: vec![Arc::from("--a")].into(),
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
        let (origin, target) = in_cb(&cb, s);
        // In vertical-rl the auto right margin is a block-axis margin.
        // The 40px anchor starts at the right edge of the 200px block.
        let x = if wm == WritingMode::VerticalRl {
            160.0
        } else {
            20.0
        };
        assert_eq!(origin, (x, 30.0));
        target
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
        (200.0, 0.0)
    );
    assert_eq!(
        run(
            WritingMode::VerticalRl,
            Direction::Ltr,
            (px(0.0), AUTO, AUTO, anchor(None, AnchorSide::End))
        ),
        (160.0, 0.0)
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
        ten_px_anchor(|s| s.anchor_name = vec![Arc::from("--a")].into()),
    );
    d.el(
        body,
        "div",
        ten_px_anchor(|s| {
            s.anchor_name = vec![Arc::from("--a")].into();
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
        ten_px_anchor(|s| s.anchor_name = vec![Arc::from("--a")].into()),
    );
    let scope = d.el(
        body,
        "div",
        ten_px_anchor(|s| s.anchor_scope = AnchorScope::Names(vec![Arc::from("--a")])),
    );
    d.el(
        scope,
        "div",
        ten_px_anchor(|s| s.anchor_name = vec![Arc::from("--a")].into()),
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
        ten_px_anchor(|s| s.anchor_name = vec![Arc::from("--a")].into()),
    );
    d.el(
        body,
        "div",
        ten_px_anchor(|s| s.anchor_name = vec![Arc::from("--b")].into()),
    );
    let scope = d.el(
        body,
        "div",
        ten_px_anchor(|s| s.anchor_scope = AnchorScope::All),
    );
    d.el(
        scope,
        "div",
        ten_px_anchor(|s| s.anchor_name = vec![Arc::from("--a")].into()),
    );
    d.el(
        scope,
        "div",
        ten_px_anchor(|s| s.anchor_name = vec![Arc::from("--b")].into()),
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
        ten_px_anchor(|s| s.anchor_name = vec![Arc::from("--b")].into()),
    );
    d.el(
        body,
        "div",
        ten_px_anchor(|s| s.anchor_name = vec![Arc::from("--a")].into()),
    );
    let scope = d.el(
        body,
        "div",
        ten_px_anchor(|s| s.anchor_scope = AnchorScope::Names(vec![Arc::from("--a")])),
    );
    d.el(
        scope,
        "div",
        ten_px_anchor(|s| s.anchor_name = vec![Arc::from("--b")].into()),
    );
    d.el(
        scope,
        "div",
        ten_px_anchor(|s| s.anchor_name = vec![Arc::from("--a")].into()),
    );
    d.el(
        scope,
        "div",
        ten_px_anchor(|s| s.anchor_name = vec![Arc::from("--a")].into()),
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

// ---------- anchor-size() in the sizing and margin properties (CSS Anchor Positioning 1 §5.1) ----------

fn anchor_size(name: Option<&str>, size: Option<AnchorSize>, fallback: Option<LPA>) -> LPA {
    LPA::AnchorSize(Arc::new(AnchorSizeFunction {
        name: name.map(Arc::from),
        size,
        fallback,
    }))
}

/// The border box of an absolutely positioned box (left/top 0, the given size properties)
/// in the 200 x 100 containing block with the anchor `#a` (40 x 20 at (20, 30)).
fn sized_anchor_size(style: impl FnOnce(&mut ComputedStyle)) -> Rect {
    let mut s = ComputedStyle {
        position: Position::Absolute,
        inset: Edges {
            top: px(0.0),
            right: AUTO,
            bottom: AUTO,
            left: px(0.0),
        },
        width: px(10.0),
        height: px(10.0),
        ..block()
    };
    style(&mut s);
    let mut d = Doc::new();
    let (_, body) = d.html_body();
    let c = d.el(body, "div", relative_cb());
    d.el(c, "div", anchor_style());
    let t = d.el(c, "div", s);
    let tree = d.layout();
    rect(&tree, t)
}

#[test]
fn anchor_size_resolves_each_physical_axis() {
    // Explicit physical keywords, including the other axis than the property.
    let r =
        sized_anchor_size(|s| s.width = anchor_size(Some("--a"), Some(AnchorSize::Width), None));
    assert_eq!((r.width, r.height), (40.0, 10.0));
    let r =
        sized_anchor_size(|s| s.height = anchor_size(Some("--a"), Some(AnchorSize::Height), None));
    assert_eq!((r.width, r.height), (10.0, 20.0));
    let r =
        sized_anchor_size(|s| s.width = anchor_size(Some("--a"), Some(AnchorSize::Height), None));
    assert_eq!(r.width, 20.0);
    let r =
        sized_anchor_size(|s| s.height = anchor_size(Some("--a"), Some(AnchorSize::Width), None));
    assert_eq!(r.height, 40.0);
    // An omitted size keyword uses the axis of the property.
    let r = sized_anchor_size(|s| s.width = anchor_size(Some("--a"), None, None));
    assert_eq!(r.width, 40.0);
    let r = sized_anchor_size(|s| s.height = anchor_size(Some("--a"), None, None));
    assert_eq!(r.height, 20.0);
    // An omitted name uses the default anchor (`position-anchor`).
    let r = sized_anchor_size(|s| {
        s.position_anchor = Some(Arc::from("--a"));
        s.width = anchor_size(None, Some(AnchorSize::Width), None);
    });
    assert_eq!(r.width, 40.0);
    // `position-anchor: auto` has no default anchor: the fallback applies.
    let r = sized_anchor_size(|s| {
        s.width = anchor_size(None, Some(AnchorSize::Width), Some(px(12.0)));
    });
    assert_eq!(r.width, 12.0);
}

#[test]
fn anchor_size_logical_keywords_use_the_writing_modes() {
    let run = |cb_wm: WritingMode, own_wm: WritingMode, size: AnchorSize| -> Rect {
        let s = ComputedStyle {
            position: Position::Absolute,
            inset: Edges {
                top: px(0.0),
                right: AUTO,
                bottom: AUTO,
                left: px(0.0),
            },
            width: anchor_size(Some("--a"), Some(size), None),
            height: px(10.0),
            writing_mode: own_wm,
            ..block()
        };
        let mut cb = relative_cb();
        cb.writing_mode = cb_wm;
        let mut d = Doc::new();
        let (_, body) = d.html_body();
        let c = d.el(body, "div", cb);
        d.el(c, "div", anchor_style());
        let t = d.el(c, "div", s);
        let tree = d.layout();
        rect(&tree, t)
    };
    // `block` / `inline` use the containing block's writing mode.
    for (cb_wm, block_w, inline_w) in [
        (WritingMode::HorizontalTb, 20.0, 40.0),
        (WritingMode::VerticalRl, 40.0, 20.0),
        (WritingMode::VerticalLr, 40.0, 20.0),
    ] {
        // Width is 40 when the keyword maps to the anchor's width, else 20.
        let w = |size| run(cb_wm, WritingMode::HorizontalTb, size).width;
        assert_eq!(w(AnchorSize::Block), block_w, "{cb_wm:?} block");
        assert_eq!(w(AnchorSize::Inline), inline_w, "{cb_wm:?} inline");
    }
    // `self-block` / `self-inline` use the positioned box's own writing mode.
    for (cb_wm, own_wm, self_block_w, self_inline_w) in [
        (
            WritingMode::HorizontalTb,
            WritingMode::HorizontalTb,
            20.0,
            40.0,
        ),
        (
            WritingMode::HorizontalTb,
            WritingMode::VerticalRl,
            40.0,
            20.0,
        ),
        (
            WritingMode::VerticalRl,
            WritingMode::HorizontalTb,
            20.0,
            40.0,
        ),
        (WritingMode::VerticalRl, WritingMode::VerticalLr, 40.0, 20.0),
    ] {
        let w = |size| run(cb_wm, own_wm, size).width;
        assert_eq!(
            w(AnchorSize::SelfBlock),
            self_block_w,
            "{cb_wm:?} {own_wm:?} self-block"
        );
        assert_eq!(
            w(AnchorSize::SelfInline),
            self_inline_w,
            "{cb_wm:?} {own_wm:?} self-inline"
        );
    }
}

#[test]
fn anchor_size_works_in_margins() {
    let r = sized_anchor_size(|s| {
        s.margin.left = anchor_size(Some("--a"), Some(AnchorSize::Width), None);
        s.margin.top = anchor_size(Some("--a"), Some(AnchorSize::Height), None);
    });
    assert_eq!((r.x, r.y), (40.0, 20.0));
    let r = sized_anchor_size(|s| {
        s.margin.right = anchor_size(Some("--a"), Some(AnchorSize::Width), None);
        s.margin.bottom = anchor_size(Some("--a"), Some(AnchorSize::Height), None);
    });
    // With `left: 0` and an auto right margin, the box is at the left; the right margin
    // takes the free space. `bottom` with an auto height does not move it.
    assert_eq!((r.x, r.y), (0.0, 0.0));
    // The omitted size keyword is the margin's axis.
    let r = sized_anchor_size(|s| {
        s.margin.left = anchor_size(Some("--a"), None, None);
        s.margin.top = anchor_size(Some("--a"), None, None);
    });
    assert_eq!((r.x, r.y), (40.0, 20.0));
    // A negative fallback is allowed in a margin.
    let r = sized_anchor_size(|s| {
        s.margin.left = anchor_size(Some("--nope"), Some(AnchorSize::Width), Some(px(-10.0)));
    });
    assert_eq!(r.x, -10.0);
    // A percentage fallback is of the containing block width.
    let r = sized_anchor_size(|s| {
        s.margin.left = anchor_size(
            Some("--nope"),
            Some(AnchorSize::Width),
            Some(LPA::Percent(25.0)),
        );
    });
    assert_eq!(r.x, 50.0);
}

#[test]
fn anchor_size_unresolvable_uses_the_fallback_or_initial() {
    // A missing anchor: the fallback `<length-percentage>` is resolved against the
    // containing block (width for width, height for height and the width for margins).
    let r = sized_anchor_size(|s| {
        s.width = anchor_size(Some("--nope"), Some(AnchorSize::Width), Some(px(12.0)));
    });
    assert_eq!(r.width, 12.0);
    let r = sized_anchor_size(|s| {
        s.height = anchor_size(
            Some("--nope"),
            Some(AnchorSize::Height),
            Some(LPA::Percent(25.0)),
        );
    });
    assert_eq!(r.height, 25.0);
    // No fallback: the property's initial value (`auto` for sizes, `0` for margins).
    let r = sized_anchor_size(|s| {
        s.width = anchor_size(Some("--nope"), Some(AnchorSize::Width), None);
    });
    assert_eq!(r.width, 0.0);
    let r = sized_anchor_size(|s| {
        s.margin.left = anchor_size(Some("--nope"), Some(AnchorSize::Width), None);
    });
    assert_eq!(r.x, 0.0);
    // `min-width` / `max-width` take the anchor's size, and without an anchor and
    // without a fallback they are their initial `auto` (0 / none).
    let r = sized_anchor_size(|s| {
        s.width = px(10.0);
        s.min_width = anchor_size(Some("--a"), Some(AnchorSize::Width), None);
    });
    assert_eq!(r.width, 40.0);
    let r = sized_anchor_size(|s| {
        s.width = px(50.0);
        s.max_width = anchor_size(Some("--a"), Some(AnchorSize::Height), None);
    });
    assert_eq!(r.width, 20.0);
    let r = sized_anchor_size(|s| {
        s.width = px(50.0);
        s.min_width = anchor_size(Some("--nope"), Some(AnchorSize::Width), None);
        s.max_width = anchor_size(Some("--nope"), Some(AnchorSize::Height), None);
    });
    assert_eq!(r.width, 50.0);
    // `box-sizing: border-box` applies to the anchor size like any length.
    let r = sized_anchor_size(|s| {
        s.width = anchor_size(Some("--a"), Some(AnchorSize::Width), None);
        s.padding.left = lode_css::LengthPercentage::Px(5.0);
        s.padding.right = lode_css::LengthPercentage::Px(5.0);
        s.border_width.left = 2.0;
        s.border_width.right = 2.0;
        s.box_sizing = BoxSizing::BorderBox;
    });
    assert_eq!(r.width, 40.0);
}

#[test]
fn anchor_size_respects_anchor_scope() {
    let mut d = Doc::new();
    let (_, body) = d.html_body();
    d.el(body, "div", ten_px_anchor(|_| {}));
    let scope = d.el(
        body,
        "div",
        ten_px_anchor(|s| {
            s.anchor_name = vec![Arc::from("--a")].into();
            s.anchor_scope = AnchorScope::Names(vec![Arc::from("--a")]);
        }),
    );
    // The scoped anchor is a 10 px tall block at y = 10..20.
    let scoped = ComputedStyle {
        position: Position::Absolute,
        inset: Edges {
            top: px(0.0),
            right: AUTO,
            bottom: AUTO,
            left: px(0.0),
        },
        width: anchor_size(Some("--a"), Some(AnchorSize::Height), Some(px(7.0))),
        height: px(10.0),
        ..block()
    };
    let in_scope = d.el(scope, "div", scoped.clone());
    let outside = d.el(body, "div", scoped);
    let tree = d.layout();
    // Inside the scope the anchor is visible: width = anchor height = 10.
    assert_eq!(rect(&tree, in_scope).width, 10.0);
    // A sibling outside the scope cannot match it: the fallback 7 px applies.
    assert_eq!(rect(&tree, outside).width, 7.0);
}

// ---------- anchor-size() inside math functions (CSS Anchor Positioning 1 §5.1) ----------

fn anchor_size_fn(
    name: Option<&str>,
    size: Option<AnchorSize>,
    fallback: Option<LPA>,
) -> AnchorSizeFunction {
    AnchorSizeFunction {
        name: name.map(Arc::from),
        size,
        fallback,
    }
}

fn anchor_calc_with(
    terms: Vec<(AnchorSizeFunction, f32)>,
    px: f32,
    percent: f32,
    lo: Option<f32>,
    hi: Option<f32>,
) -> LPA {
    let mut anchor = [0.0; lode_css::MAX_CALC_ANCHORS];
    let mut funcs = Vec::new();
    for (i, (f, k)) in terms.into_iter().enumerate() {
        anchor[i] = k;
        funcs.push(lode_css::AnchorTerm::AnchorSize(f));
    }
    let bound = |px: f32| lode_css::Linear {
        px,
        ..Default::default()
    };
    LPA::calc(lode_css::Calc {
        value: lode_css::Linear {
            px,
            percent,
            anchor,
        },
        lo: [lo.map(bound), None],
        hi: [hi.map(bound), None],
        anchors: funcs,
        ..Default::default()
    })
}

fn anchor_calc(terms: Vec<(AnchorSizeFunction, f32)>, px: f32) -> LPA {
    anchor_calc_with(terms, px, 0.0, None, None)
}

#[test]
fn anchor_size_inside_calc_resolves_each_term() {
    let a_w = || anchor_size_fn(Some("--a"), Some(AnchorSize::Width), None);
    let a_h = || anchor_size_fn(Some("--a"), Some(AnchorSize::Height), None);
    // width: anchor-size(--a width) + 10px = 40 + 10.
    let r = sized_anchor_size(|s| s.width = anchor_calc(vec![(a_w(), 1.0)], 10.0));
    assert_eq!(r.width, 50.0);
    // height: 2 * anchor-size(--a height) + 5px = 2 * 20 + 5.
    let r = sized_anchor_size(|s| s.height = anchor_calc(vec![(a_h(), 2.0)], 5.0));
    assert_eq!(r.height, 45.0);
    // margin-left: 2 * anchor width + 5px; percentage terms keep the containing block.
    let r = sized_anchor_size(|s| s.margin.left = anchor_calc(vec![(a_w(), 2.0)], 5.0));
    assert_eq!(r.x, 85.0);
    // Inset: anchor height + 1px.
    let r = sized_anchor_size(|s| s.inset.left = anchor_calc(vec![(a_h(), 1.0)], 1.0));
    assert_eq!(r.x, 21.0);
    // An omitted size keyword uses the property's axis, and the default anchor works.
    let r = sized_anchor_size(|s| {
        s.position_anchor = Some(Arc::from("--a"));
        s.width = anchor_calc(vec![(anchor_size_fn(None, None, None), 1.0)], 4.0);
    });
    assert_eq!(r.width, 44.0);
    // Logical keywords use the containing block's writing mode.
    let r = sized_anchor_size(|s| {
        s.width = anchor_calc(
            vec![(
                anchor_size_fn(Some("--a"), Some(AnchorSize::Block), None),
                1.0,
            )],
            0.0,
        )
    });
    assert_eq!(r.width, 20.0);
}

#[test]
fn anchor_size_inside_calc_min_max_clamp_and_fallbacks() {
    let a_w = || anchor_size_fn(Some("--a"), Some(AnchorSize::Width), None);
    // min(anchor-size(--a width), 30px) = 30; max(50px, anchor) = 50; clamp(45, anchor, 60) = 45.
    let r = sized_anchor_size(|s| {
        s.width = anchor_calc_with(vec![(a_w(), 1.0)], 0.0, 0.0, None, Some(30.0))
    });
    assert_eq!(r.width, 30.0);
    let r = sized_anchor_size(|s| {
        s.width = anchor_calc_with(vec![(a_w(), 1.0)], 0.0, 0.0, Some(50.0), None)
    });
    assert_eq!(r.width, 50.0);
    let r = sized_anchor_size(|s| {
        s.width = anchor_calc_with(vec![(a_w(), 1.0)], 0.0, 0.0, Some(45.0), Some(60.0))
    });
    assert_eq!(r.width, 45.0);
    // A missing anchor uses its fallback inside the math function.
    let missing = |fallback| anchor_size_fn(Some("--nope"), Some(AnchorSize::Width), fallback);
    let r = sized_anchor_size(|s| s.width = anchor_calc(vec![(missing(Some(px(12.0))), 1.0)], 5.0));
    assert_eq!(r.width, 17.0);
    // Without a fallback the missing term is 0.
    let r = sized_anchor_size(|s| s.width = anchor_calc(vec![(missing(None), 1.0)], 10.0));
    assert_eq!(r.width, 10.0);
    // A percentage fallback resolves against the property's containing block basis.
    let r = sized_anchor_size(|s| {
        s.width = anchor_calc(vec![(missing(Some(LPA::Percent(25.0))), 1.0)], 5.0)
    });
    assert_eq!(r.width, 55.0);
    let r = sized_anchor_size(|s| {
        s.height = anchor_calc(vec![(missing(Some(LPA::Percent(25.0))), 1.0)], 5.0)
    });
    assert_eq!(r.height, 30.0);
    let r = sized_anchor_size(|s| {
        s.margin.left = anchor_calc(vec![(missing(Some(LPA::Percent(25.0))), 2.0)], 0.0)
    });
    assert_eq!(r.x, 100.0);
}

#[test]
fn anchor_size_inside_calc_breaks_cycles_and_respects_scope() {
    // A positioned box naming itself is not its own anchor: the fallback applies.
    let mut s = ComputedStyle {
        position: Position::Absolute,
        inset: Edges {
            top: px(0.0),
            right: AUTO,
            bottom: AUTO,
            left: px(0.0),
        },
        width: px(10.0),
        height: px(10.0),
        anchor_name: vec![Arc::from("--a")].into(),
        ..block()
    };
    s.width = anchor_calc(
        vec![(
            anchor_size_fn(Some("--a"), Some(AnchorSize::Width), Some(px(7.0))),
            1.0,
        )],
        2.0,
    );
    let mut d = Doc::new();
    let (_, body) = d.html_body();
    let c = d.el(body, "div", relative_cb());
    let t = d.el(c, "div", s);
    let tree = d.layout();
    assert_eq!(rect(&tree, t).width, 9.0);

    // Outside an anchor scope the anchor is not found; inside it is.
    let mut d = Doc::new();
    let (_, body) = d.html_body();
    d.el(body, "div", ten_px_anchor(|_| {}));
    let scope = d.el(
        body,
        "div",
        ten_px_anchor(|s| {
            s.anchor_name = vec![Arc::from("--b")].into();
            s.anchor_scope = AnchorScope::Names(vec![Arc::from("--b")]);
        }),
    );
    let box_style = |fallback: f32| ComputedStyle {
        position: Position::Absolute,
        inset: Edges {
            top: px(0.0),
            right: AUTO,
            bottom: AUTO,
            left: px(0.0),
        },
        width: anchor_calc(
            vec![(
                anchor_size_fn(Some("--b"), Some(AnchorSize::Height), Some(px(fallback))),
                1.0,
            )],
            0.0,
        ),
        height: px(10.0),
        ..block()
    };
    let inside = d.el(scope, "div", box_style(0.0));
    let outside = d.el(body, "div", box_style(3.0));
    let tree = d.layout();
    // The scoped anchor is 10 px tall; outside the scope the 3 px fallback applies.
    assert_eq!(rect(&tree, inside).width, 10.0);
    assert_eq!(rect(&tree, outside).width, 3.0);
}

#[test]
fn anchor_size_inside_calc_outside_positioned_boxes_uses_the_fallback() {
    let style = ComputedStyle {
        width: anchor_calc(
            vec![(
                anchor_size_fn(Some("--nope"), Some(AnchorSize::Width), Some(px(12.0))),
                2.0,
            )],
            5.0,
        ),
        height: px(10.0),
        ..block()
    };
    let mut d = Doc::new();
    let (_, body) = d.html_body();
    let e = d.el(body, "div", style);
    let tree = d.layout();
    // 2 * 12 + 5 = 29.
    assert_eq!(rect(&tree, e).width, 29.0);
}

#[test]
fn anchor_size_works_in_inset_properties() {
    // left: the anchor width 40; right: 40 from the right with a 10 px box -> x = 150.
    let r = sized_anchor_size(|s| {
        s.inset.left = anchor_size(Some("--a"), None, None);
    });
    assert_eq!((r.x, r.y), (40.0, 0.0));
    let r = sized_anchor_size(|s| {
        s.inset.left = AUTO;
        s.inset.right = anchor_size(Some("--a"), None, None);
    });
    assert_eq!((r.x, r.y), (150.0, 0.0));
    // top: the anchor height 20; bottom: 20 from the bottom with a 10 px box -> y = 70.
    let r = sized_anchor_size(|s| {
        s.inset.top = anchor_size(Some("--a"), None, None);
    });
    assert_eq!((r.x, r.y), (0.0, 20.0));
    let r = sized_anchor_size(|s| {
        s.inset.top = AUTO;
        s.inset.bottom = anchor_size(Some("--a"), None, None);
    });
    assert_eq!((r.x, r.y), (0.0, 70.0));
    // Explicit keywords work across axes: left: anchor height = 20; top: anchor width = 40.
    let r = sized_anchor_size(|s| {
        s.inset.left = anchor_size(Some("--a"), Some(AnchorSize::Height), None);
    });
    assert_eq!(r.x, 20.0);
    let r = sized_anchor_size(|s| {
        s.inset.top = anchor_size(Some("--a"), Some(AnchorSize::Width), None);
    });
    assert_eq!(r.y, 40.0);
    // An omitted name uses the default anchor (`position-anchor: --a`), and `auto` has none.
    let r = sized_anchor_size(|s| {
        s.position_anchor = Some(Arc::from("--a"));
        s.inset.left = anchor_size(None, Some(AnchorSize::Width), None);
    });
    assert_eq!(r.x, 40.0);
    let r = sized_anchor_size(|s| {
        s.inset.left = anchor_size(None, Some(AnchorSize::Width), Some(px(12.0)));
    });
    assert_eq!(r.x, 12.0);
}

#[test]
fn anchor_size_in_insets_logical_keywords_use_the_writing_modes() {
    let run = |cb_wm: WritingMode, own_wm: WritingMode, size: AnchorSize| -> Rect {
        let mut cb = relative_cb();
        cb.writing_mode = cb_wm;
        let mut s = ComputedStyle {
            position: Position::Absolute,
            inset: Edges {
                top: px(0.0),
                right: AUTO,
                bottom: AUTO,
                left: px(0.0),
            },
            width: px(10.0),
            height: px(10.0),
            writing_mode: own_wm,
            ..block()
        };
        s.inset.left = anchor_size(Some("--a"), Some(size), None);
        let mut d = Doc::new();
        let (_, body) = d.html_body();
        let c = d.el(body, "div", cb);
        d.el(c, "div", anchor_style());
        let t = d.el(c, "div", s);
        let tree = d.layout();
        rect(&tree, t)
    };
    // `block` / `inline` use the containing block's writing mode axis.
    for (cb_wm, block_x, inline_x) in [
        (WritingMode::HorizontalTb, 20.0, 40.0),
        (WritingMode::VerticalRl, 40.0, 20.0),
        (WritingMode::VerticalLr, 40.0, 20.0),
    ] {
        assert_eq!(
            run(cb_wm, WritingMode::HorizontalTb, AnchorSize::Block).x,
            block_x,
            "{cb_wm:?} block"
        );
        assert_eq!(
            run(cb_wm, WritingMode::HorizontalTb, AnchorSize::Inline).x,
            inline_x,
            "{cb_wm:?} inline"
        );
    }
    // `self-block` / `self-inline` use the positioned box's own writing mode.
    for (cb_wm, own_wm, self_block_x, self_inline_x) in [
        (
            WritingMode::HorizontalTb,
            WritingMode::HorizontalTb,
            20.0,
            40.0,
        ),
        (
            WritingMode::HorizontalTb,
            WritingMode::VerticalRl,
            40.0,
            20.0,
        ),
        (
            WritingMode::VerticalRl,
            WritingMode::HorizontalTb,
            20.0,
            40.0,
        ),
        (WritingMode::VerticalRl, WritingMode::VerticalLr, 40.0, 20.0),
    ] {
        assert_eq!(
            run(cb_wm, own_wm, AnchorSize::SelfBlock).x,
            self_block_x,
            "{cb_wm:?} {own_wm:?} self-block"
        );
        assert_eq!(
            run(cb_wm, own_wm, AnchorSize::SelfInline).x,
            self_inline_x,
            "{cb_wm:?} {own_wm:?} self-inline"
        );
    }
}

#[test]
fn anchor_size_in_insets_falls_back_when_unresolvable() {
    // A missing anchor uses the fallback: percentages resolve against the inset's own axis
    // of the containing block (width for left/right, height for top/bottom).
    let r = sized_anchor_size(|s| {
        s.inset.left = anchor_size(
            Some("--nope"),
            Some(AnchorSize::Width),
            Some(LPA::Percent(25.0)),
        );
    });
    assert_eq!(r.x, 50.0);
    let r = sized_anchor_size(|s| {
        s.inset.top = anchor_size(
            Some("--nope"),
            Some(AnchorSize::Height),
            Some(LPA::Percent(25.0)),
        );
    });
    assert_eq!(r.y, 25.0);
    // Negative fallbacks are allowed in insets.
    let r = sized_anchor_size(|s| {
        s.inset.left = anchor_size(Some("--nope"), Some(AnchorSize::Width), Some(px(-10.0)));
    });
    assert_eq!(r.x, -10.0);
    // With no fallback the initial `auto` applies: the layout matches explicit auto insets.
    let auto = sized_anchor_size(|s| {
        s.inset.left = AUTO;
        s.inset.top = AUTO;
    });
    let missing = sized_anchor_size(|s| {
        s.inset.left = anchor_size(Some("--nope"), Some(AnchorSize::Width), None);
        s.inset.top = anchor_size(Some("--nope"), Some(AnchorSize::Height), None);
    });
    assert_eq!((missing.x, missing.y), (auto.x, auto.y));
    // Outside an absolutely positioned box's layout `anchor-size()` is unresolvable and
    // uses its fallback, else `auto`.
    let with_fallback = anchor_size(Some("--a"), Some(AnchorSize::Width), Some(px(7.0)));
    assert_eq!(
        crate::block::resolve_inset(&with_fallback, Some(100.0)),
        Some(7.0)
    );
    let no_fallback = anchor_size(Some("--a"), Some(AnchorSize::Width), None);
    assert_eq!(crate::block::resolve_inset(&no_fallback, Some(100.0)), None);
}

// ---------- nested anchor functions as fallbacks (CSS Anchor Positioning 1 §3.1, §5.1) ----------

const NESTED_BASE: &str = "html, body { margin: 0; padding: 0; }
     #cb { display: flow-root; position: relative; width: 200px; height: 100px; }
     #a { display: block; width: 40px; height: 20px; margin: 30px 0 0 20px; anchor-name: --a; }
";

/// Border box of the absolutely positioned 10 x 10 `#t` with `style` appended, in the
/// 200 x 100 containing block whose `#a` anchor covers x 20..60, y 30..50.
fn nested_rect(style: &str) -> Rect {
    let css =
        format!("{NESTED_BASE} #t {{ position: absolute; width: 10px; height: 10px; {style} }}");
    styled_rect(&css, "t")
}

#[test]
fn nested_anchor_functions_resolve_in_each_inset_property() {
    // anchor() fallback containing anchor() in each side.
    assert_eq!(
        nested_rect("left: anchor(--m left, anchor(--a left)); top: 0").x,
        20.0
    );
    assert_eq!(
        nested_rect("top: anchor(--m top, anchor(--a top)); left: 0").y,
        30.0
    );
    // `right`: the nested anchor's left edge (20) is the box's right edge, so x = 10.
    let r = nested_rect("right: anchor(--m right, anchor(--a left)); top: 0");
    assert_eq!((r.x, r.y), (10.0, 0.0));
    // `bottom`: the nested anchor's top edge (30) is the box's bottom edge, so y = 20.
    let r = nested_rect("bottom: anchor(--m bottom, anchor(--a top)); left: 0");
    assert_eq!((r.x, r.y), (0.0, 20.0));
    // anchor-size() inside an anchor() fallback uses the enclosing property's axis.
    assert_eq!(
        nested_rect("left: anchor(--m left, anchor-size(--a width)); top: 0").x,
        40.0
    );
    assert_eq!(
        nested_rect("top: anchor(--m top, anchor-size(--a height)); left: 0").y,
        20.0
    );
    // anchor() inside an anchor-size() fallback is valid in an inset property.
    assert_eq!(
        nested_rect("left: anchor-size(--m width, anchor(--a left)); top: 0").x,
        20.0
    );
    assert_eq!(
        nested_rect("top: anchor-size(--m width, anchor(--a top)); left: 0").y,
        30.0
    );
    // Nested functions inside a calc() fallback.
    assert_eq!(
        nested_rect("left: anchor(--m left, calc(anchor-size(--a width) + 5px)); top: 0").x,
        45.0
    );
    assert_eq!(
        nested_rect("top: anchor(--m top, calc(anchor(--a top) + 7px)); left: 0").y,
        37.0
    );
    // `anchor()` as a top-level term of a math function in an inset property.
    assert_eq!(
        nested_rect("top: calc(anchor(--a top) + 7px); left: 0").y,
        37.0
    );
    // `inset` expands nested values to each side.
    let r = nested_rect(
        "inset: anchor(--m top, anchor(--a top)) 0 0 anchor(--m left, anchor(--a left))",
    );
    assert_eq!((r.x, r.y), (20.0, 30.0));
}

#[test]
fn nested_anchor_fallbacks_resolve_missing_anchors_and_percentages() {
    // Both anchors missing: the innermost fallback applies.
    assert_eq!(
        nested_rect("left: anchor(--x left, anchor(--y left, 12px)); top: 0").x,
        12.0
    );
    // A percentage fallback in a nested anchor resolves against the property's basis.
    assert_eq!(
        nested_rect("left: anchor(--x left, anchor(--y left, 10%)); top: 0").x,
        20.0
    );
    assert_eq!(
        nested_rect("top: anchor(--x top, anchor(--y top, 10%)); left: 0").y,
        10.0
    );
    // The outer anchor is missing and the nested one has no fallback: the property
    // is invalid at computed-value time, so the inset is `auto` and the opposite
    // inset places the box.
    let r = nested_rect("left: 0; top: anchor(--x top, anchor(--y top)); bottom: 0; height: 10px;");
    assert_eq!(r.y, 90.0);
}

#[test]
fn nested_anchor_size_fallbacks_resolve_in_sizing_and_margin_properties() {
    assert_eq!(
        nested_rect(
            "left: 0; top: 0; width: anchor-size(--m width, anchor-size(--a width)); \
             height: anchor-size(--m height, anchor-size(--a height));"
        )
        .width,
        40.0
    );
    let r = nested_rect(
        "left: 0; top: 0; width: anchor-size(--m width, anchor-size(--a width)); \
         height: anchor-size(--m height, anchor-size(--a height));",
    );
    assert_eq!((r.x, r.y, r.width, r.height), (0.0, 0.0, 40.0, 20.0));
    let r = nested_rect(
        "left: 0; top: 0; margin-left: anchor-size(--m width, anchor-size(--a width)); \
         margin-top: anchor-size(--m height, anchor-size(--a height));",
    );
    assert_eq!((r.x, r.y), (40.0, 20.0));
    // min/max-width take nested fallbacks; CSS clamps width to the min/max range.
    let r = nested_rect(
        "left: 0; top: 0; width: 10px; \
         min-width: anchor-size(--m width, anchor-size(--a height));",
    );
    assert_eq!(r.width, 20.0);
    let r = nested_rect(
        "left: 0; top: 0; width: 100px; \
         max-width: anchor-size(--m width, anchor-size(--a height));",
    );
    assert_eq!(r.width, 20.0);
    // Nested anchor-size() inside a calc() fallback.
    let r = nested_rect(
        "left: 0; top: 0; width: anchor-size(--m width, calc(2 * anchor-size(--a height)));",
    );
    assert_eq!(r.width, 40.0);
    // A trailing percentage fallback resolves against the sizing percentage basis.
    let r =
        nested_rect("left: 0; top: 0; width: anchor-size(--m width, anchor-size(--y width, 25%));");
    assert_eq!(r.width, 50.0);
}

#[test]
fn nested_anchor_cycles_and_depth_are_bounded() {
    // A positioned box naming itself is not an acceptable anchor: both nested self
    // lookups fail and the innermost fallback applies.
    let r =
        nested_rect("left: anchor(--t left, anchor(--t right, 13px)); top: 0; anchor-name: --t;");
    assert_eq!(r.x, 13.0);
    // A chain of eight parseable nested anchor-size() functions resolves to its
    // innermost fallback; a ninth is rejected at parse time, leaving the earlier value.
    let mut chain = String::from("9px");
    for _ in 0..8 {
        chain = format!("anchor-size(--m width, {chain})");
    }
    let r = nested_rect(&format!("left: 0; top: 0; width: {chain};"));
    assert_eq!(r.width, 9.0);
    let mut chain = String::from("9px");
    for _ in 0..9 {
        chain = format!("anchor-size(--m width, {chain})");
    }
    let css = format!(
        "{NESTED_BASE} #t {{ position: absolute; left: 0; top: 0; width: 3px; \
         height: 10px; width: {chain}; }}"
    );
    assert_eq!(styled_rect(&css, "t").width, 3.0);
    // Programmatically constructed nesting deeper than MAX_ANCHOR_DEPTH stays
    // bounded; within the budget the innermost fallback resolves.
    let deep = |depth: usize| {
        let mut v = px(17.0);
        for _ in 0..depth {
            v = LPA::Anchor(Arc::new(AnchorFunction {
                name: Some(Arc::from("--nope")),
                side: AnchorSide::Top,
                fallback: Some(v),
            }));
        }
        v
    };
    let r = sized_anchor_size(|s| s.width = deep(lode_css::MAX_ANCHOR_DEPTH + 5));
    assert!(r.width.is_finite() && r.width >= 0.0);
    let r = sized_anchor_size(|s| s.width = deep(7));
    assert_eq!(r.width, 17.0);
}

// ---------- position-area (CSS Anchor Positioning 1 §3.1) ----------

/// The border box of a 10 x 10 absolutely positioned box with `position-anchor: --a`
/// and `position_area`, in the 200 x 100 containing block whose anchor `#a` covers
/// x 20..60, y 30..50.
fn area_rect(cb: &ComputedStyle, style: impl FnOnce(&mut ComputedStyle)) -> Rect {
    let mut s = ComputedStyle {
        position: Position::Absolute,
        width: px(10.0),
        height: px(10.0),
        position_anchor: Some(Arc::from("--a")),
        ..block()
    };
    style(&mut s);
    let mut d = Doc::new();
    let (_, body) = d.html_body();
    let c = d.el(body, "div", cb.clone());
    d.el(c, "div", anchor_style());
    let t = d.el(c, "div", s);
    let tree = d.layout();
    rect(&tree, t)
}

fn area(a: PositionArea) -> Rect {
    area_rect(&relative_cb(), |s| s.position_area = a)
}

#[test]
fn position_area_physical_keywords_select_the_grid_tracks() {
    // Grid lines: x 0, 20, 60, 200 and y 0, 30, 50, 100.
    let physical = |h, v| PositionArea::Physical {
        horizontal: h,
        vertical: v,
    };
    // `top left`: area (0..20, 0..30); the default alignment is towards the anchor
    // (end of both tracks), so the 10 x 10 box sits at (10, 20).
    let r = area(physical(PA::Left, PA::Top));
    assert_eq!((r.x, r.y, r.width, r.height), (10.0, 20.0, 10.0, 10.0));
    // `bottom right`: area (60..200, 50..100), aligned to its start (60, 50).
    let r = area(physical(PA::Right, PA::Bottom));
    assert_eq!((r.x, r.y), (60.0, 50.0));
    // `center center`: the anchor box (20..60, 30..50), centred: (35, 35).
    let r = area(physical(PA::Center, PA::Center));
    assert_eq!((r.x, r.y), (35.0, 35.0));
    // `top` spans the horizontal axis (span-all) and centres over the anchor box
    // (anchor-center): x = 40 - 5.
    let r = area(physical(PA::SpanAll, PA::Top));
    assert_eq!((r.x, r.y), (35.0, 20.0));
    let r = area(physical(PA::Left, PA::SpanAll));
    assert_eq!((r.x, r.y), (10.0, 35.0));
    let r = area(physical(PA::Center, PA::SpanAll));
    assert_eq!((r.x, r.y), (35.0, 35.0));
    let r = area(physical(PA::SpanAll, PA::Center));
    assert_eq!((r.x, r.y), (35.0, 35.0));
}

#[test]
fn position_area_spans_include_the_center_track() {
    let physical = |h, v| PositionArea::Physical {
        horizontal: h,
        vertical: v,
    };
    // `span-left`: x 0..60, y centre 30..50; aligned to the end (50, 35).
    let r = area(physical(PA::SpanLeft, PA::Center));
    assert_eq!((r.x, r.y), (50.0, 35.0));
    // `span-right`: x 20..200, y centre; aligned to the start (20, 35).
    let r = area(physical(PA::SpanRight, PA::Center));
    assert_eq!((r.x, r.y), (20.0, 35.0));
    // `span-top`: y 0..50, x centre; aligned to the end (35, 40).
    let r = area(physical(PA::Center, PA::SpanTop));
    assert_eq!((r.x, r.y), (35.0, 40.0));
    // `span-bottom`: y 30..100, x centre; aligned to the start (35, 30).
    let r = area(physical(PA::Center, PA::SpanBottom));
    assert_eq!((r.x, r.y), (35.0, 30.0));
    // `span-all`: the whole grid (0..200, 0..100); `anchor-center` places the box
    // over the anchor box's centre (40, 40).
    let r = area(physical(PA::SpanAll, PA::SpanAll));
    assert_eq!((r.x, r.y), (35.0, 35.0));
}

#[test]
fn position_area_logical_keywords_use_the_containing_blocks_writing_mode() {
    // In horizontal-tb rtl the inline axis starts on the right: grid x tracks are
    // start 60..200, centre 20..60, end 0..20; the block axis starts at the top.
    let cb = ComputedStyle {
        writing_mode: WritingMode::HorizontalTb,
        direction: Direction::Rtl,
        ..relative_cb()
    };
    let logical = |b, i| PositionArea::Logical {
        block: b,
        inline: i,
    };
    // `start start`: block-start top (aligned end: y 20), inline-start right
    // (aligned end, which is the left edge of 60..200: x 60).
    let r = area_rect(&cb, |s| s.position_area = logical(PA::Start, PA::Start));
    assert_eq!((r.x, r.y), (60.0, 20.0));
    // `block-end inline-start`: bottom track (aligned start: y 50), right track
    // (x 60).
    let r = area_rect(&cb, |s| s.position_area = logical(PA::End, PA::Start));
    assert_eq!((r.x, r.y), (60.0, 50.0));
    // `inline-end` alone spans the block axis: the end track (0..20) is aligned
    // towards its start (rtl: the right edge, x 10), and spanning all three
    // block tracks centres over the anchor box (y 40 - 5).
    let r = area_rect(&cb, |s| {
        s.position_area = PositionArea::Logical {
            block: PA::SpanAll,
            inline: PA::End,
        }
    });
    assert_eq!((r.x, r.y), (10.0, 35.0));
}

#[test]
fn position_area_x_and_self_keywords_follow_their_writing_modes() {
    // Containing block vertical-lr/ltr: the block axis is left to right, the inline
    // axis top to bottom. x-start is block-start (left); y-start is inline-start (top).
    let cb = ComputedStyle {
        writing_mode: WritingMode::VerticalLr,
        direction: Direction::Ltr,
        ..relative_cb()
    };
    // `x-start y-start`: left track 0..20 (aligned end: x 10), top track 0..30
    // (aligned end: y 20).
    let r = area_rect(&cb, |s| {
        s.position_area = PositionArea::Physical {
            horizontal: PA::XStart,
            vertical: PA::YStart,
        }
    });
    assert_eq!((r.x, r.y), (10.0, 20.0));
    // The positioned box is horizontal-tb/ltr: its own block start is top, inline
    // start is left; `self start` (short self) selects top-left in its own axes,
    // mapped to the containing block's tracks: vertical top 0..30 -> y 20,
    // horizontal left 0..20 -> x 10.
    let own = |s: &mut ComputedStyle| {
        s.writing_mode = WritingMode::HorizontalTb;
        s.direction = Direction::Ltr;
        s.position_area = PositionArea::SelfLogical {
            block: PA::Start,
            inline: PA::Start,
        };
    };
    let r = area_rect(&cb, own);
    assert_eq!((r.x, r.y), (10.0, 20.0));
    // Own vertical-rl: inline-start is top, block-start is right. In the
    // containing block (vertical-lr/ltr), right is block-end (aligned start:
    // x 60), top is inline-start (aligned end: y 20).
    let r = area_rect(&cb, |s| {
        s.writing_mode = WritingMode::VerticalRl;
        s.direction = Direction::Ltr;
        s.position_area = PositionArea::SelfLogical {
            block: PA::Start,
            inline: PA::Start,
        };
    });
    assert_eq!((r.x, r.y), (60.0, 20.0));
}

#[test]
fn position_area_insets_shrink_the_alignment_area() {
    // `center center` area (20..60, 30..50); insets left 2, right 3, top 1, bottom 4
    // leave (22..57, 31..46); the 10 x 10 box is centred: x 22 + 12.5, y 31 + 2.5.
    let r = area_rect(&relative_cb(), |s| {
        s.position_area = PositionArea::Physical {
            horizontal: PA::Center,
            vertical: PA::Center,
        };
        s.inset = Edges {
            top: px(1.0),
            right: px(3.0),
            bottom: px(4.0),
            left: px(2.0),
        };
    });
    assert_eq!((r.x, r.y), (34.5, 33.5));
    // `top left` with `justify-self: start` and `align-self: start` in its area
    // (0..20, 0..30): (0, 0).
    let r = area_rect(&relative_cb(), |s| {
        s.position_area = PositionArea::Physical {
            horizontal: PA::Left,
            vertical: PA::Top,
        };
        s.justify_self = Some(AlignItems::Start);
        s.align_self = Some(AlignItems::Start);
    });
    assert_eq!((r.x, r.y), (0.0, 0.0));
    // With only `left: 3` (right auto), the box sits at the left inset; with only
    // `right: 3`, its right edge is 3 px from the area's right edge.
    let r = area_rect(&relative_cb(), |s| {
        s.position_area = PositionArea::Physical {
            horizontal: PA::Left,
            vertical: PA::Top,
        };
        s.inset.left = px(3.0);
    });
    assert_eq!(r.x, 3.0);
    let r = area_rect(&relative_cb(), |s| {
        s.position_area = PositionArea::Physical {
            horizontal: PA::Left,
            vertical: PA::Top,
        };
        s.inset.right = px(3.0);
    });
    assert_eq!(r.x, 7.0);
}

#[test]
fn position_area_stretch_fills_the_area() {
    // Auto width and height with `stretch` self-alignment fill the top-left area
    // (0..20, 0..30).
    let r = area_rect(&relative_cb(), |s| {
        s.position_area = PositionArea::Physical {
            horizontal: PA::Left,
            vertical: PA::Top,
        };
        s.width = AUTO;
        s.height = AUTO;
        s.justify_self = Some(AlignItems::Stretch);
        s.align_self = Some(AlignItems::Stretch);
    });
    assert_eq!((r.x, r.y, r.width, r.height), (0.0, 0.0, 20.0, 30.0));
}

#[test]
fn position_area_has_no_effect_without_a_default_anchor() {
    // `position-anchor: auto` has no default anchor: `position-area` has no effect
    // and the box uses its normal inset placement (left/top 0).
    let r = area_rect(&relative_cb(), |s| {
        s.position_area = PositionArea::Physical {
            horizontal: PA::Right,
            vertical: PA::Bottom,
        };
        s.position_anchor = None;
        s.inset = Edges {
            top: AUTO,
            right: AUTO,
            bottom: AUTO,
            left: AUTO,
        };
    });
    // Static position after the anchor (which is 40 x 20 at (20, 30), with 30 px
    // top and 20 px left margins): the box is at the flow position below it.
    assert_eq!((r.x, r.y), (0.0, 50.0));
}

/// Lays out a page with `css` (the test's author stylesheet) and returns the border box
/// of the element with id `id`.
fn styled_rect(css: &str, id: &str) -> Rect {
    let mut d = Document::new();
    let root = d.root();
    let html = d.create_element("html", vec![]);
    d.append_child(root, html).unwrap();
    let body = d.create_element("body", vec![]);
    d.append_child(html, body).unwrap();
    let names = ["cb", "a", "t"];
    let mut ids = Vec::new();
    let cb = d.create_element("div", vec![lode_dom::Attribute::new("id", "cb")]);
    d.append_child(body, cb).unwrap();
    ids.push(cb);
    for n in ["a", "t"] {
        let e = d.create_element("div", vec![lode_dom::Attribute::new("id", n)]);
        d.append_child(cb, e).unwrap();
        ids.push(e);
    }
    let sheet = parse_stylesheet(css, Origin::Author);
    let styles = compute_styles(&d, &[user_agent_stylesheet(), &sheet]);
    let tree = super::layout_with(&d, &styles, &FakeText, super::VIEWPORT, None);
    let mut found = None;
    tree.for_each_box(|b, _| {
        if let Some(n) = b.node
            && names.iter().zip(&ids).any(|(s, &e)| e == n && *s == id)
        {
            found = Some(b.dimensions.border_box());
        }
    });
    found.expect("laid out box")
}

const FLIP_PAGE: &str = "html, body { margin: 0; padding: 0; }
     #cb { display: flow-root; position: relative; width: 200px; height: 100px; }
     #a { display: block; width: 40px; height: 20px; margin: 80px 0 0 20px; anchor-name: --a; }
     #t { position: absolute; width: 10px; height: 10px; position-anchor: --a;
           top: anchor(bottom); left: anchor(left);
           position-try-fallbacks: flip-block; }";

#[test]
fn flip_block_moves_a_box_that_overflows_the_containing_block() {
    let r = styled_rect(FLIP_PAGE, "t");
    // `top: anchor(bottom)` = 100 overflows the 100 px containing block; `flip-block`
    // puts `bottom: anchor(top)` = 80, so the box is at y = 70. `left` stays at 20.
    assert_eq!((r.x, r.y, r.width, r.height), (20.0, 70.0, 10.0, 10.0));
}

#[test]
fn a_box_that_fits_keeps_the_base_position() {
    let css = "html, body { margin: 0; padding: 0; }
         #cb { display: flow-root; position: relative; width: 200px; height: 100px; }
         #a { display: block; width: 40px; height: 20px; margin: 30px 0 0 20px; anchor-name: --a; }
         #t { position: absolute; width: 10px; height: 10px; position-anchor: --a;
               top: anchor(bottom); left: anchor(left);
               position-try-fallbacks: flip-block; }";
    let r = styled_rect(css, "t");
    // Anchor bottom is 50: `top: anchor(bottom)` = 50 fits, so no flip.
    assert_eq!((r.x, r.y), (20.0, 50.0));
}

#[test]
fn flip_inline_moves_a_box_that_overflows_the_containing_block() {
    let css = "html, body { margin: 0; padding: 0; }
         #cb { display: flow-root; position: relative; width: 100px; height: 100px; }
         #a { display: block; width: 20px; height: 20px; margin: 10px 0 0 80px; anchor-name: --a; }
         #t { position: absolute; width: 10px; height: 10px; position-anchor: --a;
               top: anchor(top); left: anchor(right);
               position-try-fallbacks: flip-inline; }";
    let r = styled_rect(css, "t");
    // `left: anchor(right)` = 100 overflows the 100 px containing block; `flip-inline`
    // puts `right: anchor(left)` = 80, so the box is at x = 70.
    assert_eq!((r.x, r.y), (70.0, 10.0));
}

#[test]
fn flip_start_swaps_the_start_sides_diagonally() {
    let css = "html, body { margin: 0; padding: 0; }
         #cb { display: flow-root; position: relative; width: 200px; height: 100px; }
         #a { display: block; width: 40px; height: 20px; margin: 80px 0 0 20px; anchor-name: --a; }
         #t { position: absolute; width: 10px; height: 10px; position-anchor: --a;
               top: anchor(bottom); left: 5px;
               position-try-fallbacks: flip-start; }";
    let r = styled_rect(css, "t");
    // `top: anchor(bottom)` = 100 overflows. flip-start turns it into
    // `left: anchor(right)` = 60 and `left: 5px` into `top: 5px`: the box is at (60, 5).
    assert_eq!((r.x, r.y), (60.0, 5.0));
}

#[test]
fn position_try_rule_applies_declarations() {
    let css = "html, body { margin: 0; padding: 0; }
         #cb { display: flow-root; position: relative; width: 200px; height: 100px; }
         #a { display: block; width: 40px; height: 20px; margin: 80px 0 0 20px; anchor-name: --a; }
         #t { position: absolute; width: 10px; height: 10px; position-anchor: --a;
               top: anchor(bottom); left: anchor(left);
               position-try-fallbacks: --above; }
         @position-try --above { top: auto; bottom: anchor(top); width: 30px; }";
    let r = styled_rect(css, "t");
    // `--above` overrides `top`, sets `bottom: anchor(top)` = 80 and width 30.
    assert_eq!((r.x, r.y, r.width, r.height), (20.0, 70.0, 30.0, 10.0));
}

#[test]
fn position_try_order_picks_the_largest_available_option() {
    // Each rule gives a different inset-modified containing block; the box itself is
    // 10 px high, except `--tall`.
    let rules = "@position-try --narrow { top: 10px; bottom: 40px; left: 20px; right: 150px; width: 30px; height: 10px; }
         @position-try --wide { top: 10px; bottom: 40px; left: 20px; right: 80px; width: 80px; height: 10px; }
         @position-try --short { top: 10px; bottom: 40px; left: 20px; right: 120px; width: 10px; height: 10px; }
         @position-try --tall { top: 10px; bottom: 10px; left: 20px; right: 120px; width: 10px; height: 40px; }";
    let base = |order: &str| {
        format!(
            "html, body {{ margin: 0; padding: 0; }}
         #cb {{ display: flow-root; position: relative; width: 200px; height: 100px; }}
         #a {{ display: block; width: 40px; height: 20px; margin: 80px 0 0 20px; anchor-name: --a; }}
         #t {{ position: absolute; width: 10px; height: 10px; position-anchor: --a;
               top: anchor(bottom); left: anchor(left);
               position-try-fallbacks: --narrow, --wide, --short, --tall;
               position-try-order: {order}; }}"
        )
    };
    // `normal`: the first fitting option, `--narrow`.
    let r = styled_rect(&format!("{} {rules}", base("normal")), "t");
    assert_eq!((r.x, r.y, r.width, r.height), (20.0, 10.0, 30.0, 10.0));
    // `most-width`: `--wide` leaves 100 px wide and fits, more than the others.
    let r = styled_rect(&format!("{} {rules}", base("most-width")), "t");
    assert_eq!((r.x, r.y, r.width), (20.0, 10.0, 80.0));
    // `most-inline-size`: inline size is the width in horizontal-tb.
    let r = styled_rect(&format!("{} {rules}", base("most-inline-size")), "t");
    assert_eq!(r.width, 80.0);
    // `most-height`: `--tall` leaves 80 px high and fits, more than the others.
    let r = styled_rect(&format!("{} {rules}", base("most-height")), "t");
    assert_eq!((r.y, r.height), (10.0, 40.0));
    // `most-block-size` is the height in horizontal-tb.
    let r = styled_rect(&format!("{} {rules}", base("most-block-size")), "t");
    assert_eq!(r.height, 40.0);
}

#[test]
fn position_try_order_includes_the_base_style() {
    let css = |order: &str| {
        format!(
            "html, body {{ margin: 0; padding: 0; }}
         #cb {{ display: flow-root; position: relative; width: 200px; height: 100px; }}
         #t {{ position: absolute; top: 10px; left: 20px; width: 10px; height: 10px;
               position-try-fallbacks: --tall; position-try-order: {order}; }}
         @position-try --tall {{ top: 0; }}"
        )
    };
    // The base style fits; `normal` uses it.
    let r = styled_rect(&css("normal"), "t");
    assert_eq!(r.y, 10.0);
    // `most-height` sorts the base style (90 px available) with the fallback (100 px):
    // the fallback comes first and fits.
    let r = styled_rect(&css("most-height"), "t");
    assert_eq!(r.y, 0.0);
}

#[test]
fn position_try_falls_back_when_the_margin_box_overflows() {
    let css = "html, body { margin: 0; padding: 0; }
         #cb { display: flow-root; position: relative; width: 200px; height: 100px; }
         #a { display: block; width: 40px; height: 20px; margin: 70px 0 0 20px; anchor-name: --a; }
         #t { position: absolute; left: 20px; top: anchor(top); position-anchor: --a;
               width: 10px; height: 10px; margin-bottom: 25px;
               position-try-fallbacks: flip-block; }";
    let r = styled_rect(css, "t");
    // The border box (y 70..80) fits, but the margin box (y 70..105) does not;
    // `flip-block` swaps the margins (`margin-top: 25px`) and puts
    // `bottom: anchor(bottom)` 10 px above the bottom, so the margin box spans
    // y 55..90 and the border box starts at 55 + 25 = 80.
    assert_eq!((r.x, r.y), (20.0, 80.0));
}

#[test]
fn position_try_falls_back_when_the_inset_modified_containing_block_overflows() {
    let css = "html, body { margin: 0; padding: 0; }
         #cb { display: flow-root; position: relative; width: 200px; height: 100px; }
         #t { position: absolute; top: 0; left: 10px; right: 10px;
               width: 190px; height: 10px;
               position-try-fallbacks: --fit; }
         @position-try --fit { right: auto; width: 100px; }";
    let r = styled_rect(css, "t");
    // The border box fits the containing block, but 190 px is wider than the
    // inset-modified containing block (180 px).
    assert_eq!((r.x, r.y, r.width), (10.0, 0.0, 100.0));
}

#[test]
fn flip_inline_mirrors_anchor_start_and_end_sides() {
    let css = "html, body { margin: 0; padding: 0; }
         #cb { display: flow-root; position: relative; width: 100px; height: 100px; }
         #a { display: block; width: 20px; height: 20px; margin: 10px 0 0 80px; anchor-name: --a; }
         #t { position: absolute; top: 0; width: 30px; height: 10px; position-anchor: --a;
               left: anchor(start); position-try-fallbacks: flip-inline; }";
    let r = styled_rect(css, "t");
    // `left: anchor(start)` is 80 (overflowing); `flip-inline` mirrors it to
    // `right: anchor(end)` = 100, so the box spans x 70..100.
    assert_eq!((r.x, r.y, r.width), (70.0, 0.0, 30.0));
}

#[test]
fn fallback_styles_work_when_the_style_is_shared() {
    let css = "html, body { margin: 0; padding: 0; }
         #cb { display: flow-root; position: relative; width: 200px; height: 100px; }
         #a { display: block; width: 40px; height: 20px; margin: 80px 0 0 20px; anchor-name: --a; }
         .t { position: absolute; width: 10px; height: 10px; position-anchor: --a;
               top: anchor(bottom); left: anchor(left);
               position-try-fallbacks: flip-block; }";
    let mut d = Document::new();
    let root = d.root();
    let html = d.create_element("html", vec![]);
    d.append_child(root, html).unwrap();
    let body = d.create_element("body", vec![]);
    d.append_child(html, body).unwrap();
    let cb = d.create_element("div", vec![lode_dom::Attribute::new("id", "cb")]);
    d.append_child(body, cb).unwrap();
    let a = d.create_element("div", vec![lode_dom::Attribute::new("id", "a")]);
    d.append_child(cb, a).unwrap();
    let ids: Vec<_> = (0..2)
        .map(|_| {
            let e = d.create_element("div", vec![lode_dom::Attribute::new("class", "t")]);
            d.append_child(cb, e).unwrap();
            e
        })
        .collect();
    let sheet = parse_stylesheet(css, Origin::Author);
    let styles = compute_styles(&d, &[user_agent_stylesheet(), &sheet]);
    let tree = super::layout_with(&d, &styles, &FakeText, super::VIEWPORT, None);
    let mut ys = Vec::new();
    tree.for_each_box(|b, _| {
        if let Some(n) = b.node
            && ids.contains(&n)
        {
            ys.push(b.dimensions.border_box().y);
        }
    });
    // Both boxes use the fallback, even though they share a computed style.
    ys.sort_by(f32::total_cmp);
    assert_eq!(ys, [70.0, 70.0]);
}

#[test]
fn explicit_anchor_center_controls_independent_axes_without_an_area() {
    for (x, y) in [(true, false), (false, true), (true, true)] {
        let r = area_rect(&relative_cb(), |s| {
            s.justify_self = x.then_some(AlignItems::AnchorCenter);
            s.align_self = y.then_some(AlignItems::AnchorCenter);
            if !y {
                s.inset.top = px(7.);
            }
            if !x {
                s.inset.left = px(9.);
            }
        });
        assert_eq!(
            (r.x, r.y),
            (if x { 35. } else { 9. }, if y { 35. } else { 7. })
        );
    }
}
