//! `justify-items` and `justify-self` on block containers and their in-flow block children
//! (CSS Box Alignment 3 §6.1): direction-aware sides, shrink-to-fit widths, auto margins,
//! overflow and the initial value.
//!
//! The viewport is 800 px wide. The fake text system advances every character by 8 px at the
//! default 16 px font size.

use super::grid_tests::{grid_of, it};
use super::*;
use lode_css::{AlignItems, Direction, Float, LengthPercentageAuto as LPA};

const WIDTH: f32 = 300.0;

/// A block container `width` px wide with `justify-items` and `direction`.
fn container(direction: Direction, justify_items: AlignItems) -> ComputedStyle {
    ComputedStyle {
        display: Display::Block,
        direction,
        justify_items,
        width: LPA::Px(WIDTH),
        ..block()
    }
}

/// A 40 x 10 block child with the given `justify-self` and direction.
fn child(direction: Direction, justify: Option<AlignItems>) -> ComputedStyle {
    it(|s| {
        s.width = LPA::Px(40.0);
        s.height = LPA::Px(10.0);
        s.direction = direction;
        s.justify_self = justify;
    })
}

fn border_box(t: &LayoutTree, n: NodeId) -> (f32, f32) {
    let r = get_any(t, n).dimensions.border_box();
    (r.x, r.width)
}

fn near_pairs(got: (f32, f32), want: (f32, f32)) {
    assert!(
        approx(got.0, want.0) && approx(got.1, want.1),
        "{got:?} vs {want:?}"
    );
}

/// The border-box x and width of one block child.
fn place(container_style: ComputedStyle, child_style: ComputedStyle) -> (f32, f32) {
    let (d, _, n) = grid_of(container_style, vec![child_style]);
    let t = d.layout();
    border_box(&t, n[0])
}

#[test]
fn justify_items_aligns_block_children_whose_justify_self_is_auto() {
    for (align, x) in [
        (AlignItems::Start, 0.0),
        (AlignItems::Center, 130.0),
        (AlignItems::End, 260.0),
        (AlignItems::Left, 0.0),
        (AlignItems::Right, 260.0),
        (AlignItems::FlexStart, 0.0),
        (AlignItems::FlexEnd, 260.0),
    ] {
        let got = place(
            container(Direction::Ltr, align),
            child(Direction::Ltr, None),
        );
        near_pairs(got, (x, 40.0));
    }
}

#[test]
fn justify_self_overrides_the_containers_justify_items() {
    // The explicit `justify-self` wins over `justify-items`.
    near_pairs(
        place(
            container(Direction::Ltr, AlignItems::End),
            child(Direction::Ltr, Some(AlignItems::Start)),
        ),
        (0.0, 40.0),
    );
    near_pairs(
        place(
            container(Direction::Ltr, AlignItems::Start),
            child(Direction::Ltr, Some(AlignItems::Center)),
        ),
        (130.0, 40.0),
    );
    // `stretch` wins over a non-stretch `justify-items` and keeps an explicit width at the
    // inline start (the over-constrained end margin gives way).
    near_pairs(
        place(
            container(Direction::Ltr, AlignItems::Center),
            child(Direction::Ltr, Some(AlignItems::Stretch)),
        ),
        (0.0, 40.0),
    );
}

#[test]
fn the_initial_value_stretches_a_block_child() {
    // `justify-self: auto` and `justify-items: normal` (computed as `stretch`) fill the
    // containing block. An explicit `justify-self: stretch` does too.
    let auto_width = it(|s| {
        s.height = LPA::Px(10.0);
    });
    near_pairs(
        place(
            container(Direction::Ltr, AlignItems::Stretch),
            auto_width.clone(),
        ),
        (0.0, WIDTH),
    );
    near_pairs(
        place(
            ComputedStyle {
                justify_items: AlignItems::Stretch,
                ..block()
            },
            auto_width,
        ),
        (0.0, 800.0),
    );
}

#[test]
fn shrink_to_fit_widths_follow_the_effective_alignment() {
    // A child with text content is 32 px wide at its max-content size (four characters at
    // 8 px each).
    let mut d = Doc::new();
    let (_, body) = d.html_body();
    let c = d.el(body, "div", container(Direction::Ltr, AlignItems::Center));
    let p = d.el(
        c,
        "div",
        it(|s| {
            s.height = LPA::Px(10.0);
        }),
    );
    d.text(p, "abcd");
    let t = d.layout();
    near_pairs(border_box(&t, p), (134.0, 32.0));

    // The same child against `justify-items: stretch` fills the container.
    d.styles
        .set(c, container(Direction::Ltr, AlignItems::Stretch));
    let t = d.layout();
    near_pairs(border_box(&t, p), (0.0, WIDTH));

    // A `justify-self` that does not stretch shrinks the width and aligns it.
    for (justify, x) in [
        (AlignItems::Start, 0.0),
        (AlignItems::End, 268.0),
        (AlignItems::Center, 134.0),
    ] {
        d.styles
            .set(c, container(Direction::Ltr, AlignItems::Stretch));
        d.styles.set(
            p,
            it(|s| {
                s.height = LPA::Px(10.0);
                s.justify_self = Some(justify);
            }),
        );
        let t = d.layout();
        near_pairs(border_box(&t, p), (x, 32.0));
    }
}

#[test]
fn sides_and_own_directions_resolve_against_both_directions() {
    // `justify-self` on the child: `left` and `right` are physical, `start` and `end` follow
    // the container, and `self-start` / `self-end` follow the child's own direction.
    for container_dir in [Direction::Ltr, Direction::Rtl] {
        let rtl = container_dir == Direction::Rtl;
        for (item_dir, item_rtl) in [(Direction::Ltr, false), (Direction::Rtl, true)] {
            let at = |align| {
                place(
                    container(container_dir, AlignItems::Stretch),
                    child(item_dir, Some(align)),
                )
            };
            let start = if rtl { 260.0 } else { 0.0 };
            let end = if rtl { 0.0 } else { 260.0 };
            near_pairs(at(AlignItems::Left), (0.0, 40.0));
            near_pairs(at(AlignItems::Right), (260.0, 40.0));
            near_pairs(at(AlignItems::Start), (start, 40.0));
            near_pairs(at(AlignItems::End), (end, 40.0));
            near_pairs(
                at(AlignItems::SelfStart),
                (if item_rtl { 260.0 } else { 0.0 }, 40.0),
            );
            near_pairs(
                at(AlignItems::SelfEnd),
                (if item_rtl { 0.0 } else { 260.0 }, 40.0),
            );
        }
    }
    // `justify-items` on the block container resolves the same way for an `auto`
    // `justify-self`, with `self-start` and `self-end` taken from the item's direction.
    for container_dir in [Direction::Ltr, Direction::Rtl] {
        let rtl = container_dir == Direction::Rtl;
        let start = if rtl { 260.0 } else { 0.0 };
        let end = if rtl { 0.0 } else { 260.0 };
        for (align, x) in [
            (AlignItems::Left, 0.0),
            (AlignItems::Right, 260.0),
            (AlignItems::Start, start),
            (AlignItems::End, end),
        ] {
            near_pairs(
                place(container(container_dir, align), child(Direction::Ltr, None)),
                (x, 40.0),
            );
        }
        // `self-start` / `self-end` on the container follow the child's direction.
        near_pairs(
            place(
                container(container_dir, AlignItems::SelfStart),
                child(Direction::Ltr, None),
            ),
            (0.0, 40.0),
        );
        near_pairs(
            place(
                container(container_dir, AlignItems::SelfStart),
                child(Direction::Rtl, None),
            ),
            (260.0, 40.0),
        );
        near_pairs(
            place(
                container(container_dir, AlignItems::SelfEnd),
                child(Direction::Ltr, None),
            ),
            (260.0, 40.0),
        );
        near_pairs(
            place(
                container(container_dir, AlignItems::SelfEnd),
                child(Direction::Rtl, None),
            ),
            (0.0, 40.0),
        );
    }
}

#[test]
fn auto_margins_take_the_room_before_justify_items() {
    let with_margins = |direction: Direction, ml: LPA, mr: LPA| {
        let mut s = child(direction, None);
        s.margin.left = ml;
        s.margin.right = mr;
        s
    };
    // One auto margin takes all the room; both auto margins centre the box.
    near_pairs(
        place(
            container(Direction::Ltr, AlignItems::Center),
            with_margins(Direction::Ltr, LPA::Auto, LPA::Px(0.0)),
        ),
        (260.0, 40.0),
    );
    near_pairs(
        place(
            container(Direction::Ltr, AlignItems::Center),
            with_margins(Direction::Ltr, LPA::Px(0.0), LPA::Auto),
        ),
        (0.0, 40.0),
    );
    near_pairs(
        place(
            container(Direction::Ltr, AlignItems::Center),
            with_margins(Direction::Ltr, LPA::Auto, LPA::Auto),
        ),
        (130.0, 40.0),
    );
    near_pairs(
        place(
            container(Direction::Rtl, AlignItems::End),
            with_margins(Direction::Rtl, LPA::Auto, LPA::Px(0.0)),
        ),
        (260.0, 40.0),
    );
}

#[test]
fn overflow_is_unsafe_unless_the_alignment_is_safe() {
    // A box wider than the container keeps the alignment, overflowing on the other side.
    let wide = |justify: Option<AlignItems>| {
        it(|s| {
            s.width = LPA::Px(400.0);
            s.height = LPA::Px(10.0);
            s.justify_self = justify;
        })
    };
    for (align, x) in [
        (AlignItems::Center, -50.0),
        (AlignItems::End, -100.0),
        (AlignItems::Start, 0.0),
        (AlignItems::SafeCenter, 0.0),
        (AlignItems::SafeEnd, 0.0),
    ] {
        near_pairs(
            place(container(Direction::Ltr, align), wide(None)),
            (x, 400.0),
        );
    }
    // In `rtl` `start` is the right edge, so the overflow goes left; `safe` falls back to
    // that start edge as well.
    for (align, x) in [
        (AlignItems::Center, -50.0),
        (AlignItems::End, 0.0),
        (AlignItems::Start, -100.0),
        (AlignItems::SafeCenter, -100.0),
        (AlignItems::SafeEnd, -100.0),
        (AlignItems::SafeFlexEnd, -100.0),
    ] {
        near_pairs(
            place(container(Direction::Rtl, align), wide(None)),
            (x, 400.0),
        );
    }
    // The same through an explicit `justify-self`.
    for (align, x) in [(AlignItems::Center, -50.0), (AlignItems::SafeCenter, 0.0)] {
        near_pairs(
            place(container(Direction::Ltr, AlignItems::Stretch), {
                let mut s = wide(Some(align));
                s.width = LPA::Px(400.0);
                s
            }),
            (x, 400.0),
        );
    }
}

#[test]
fn floats_stay_unaligned_by_justify_items() {
    let float = |left: bool| {
        it(|s| {
            s.float = if left { Float::Left } else { Float::Right };
            s.width = LPA::Px(40.0);
            s.height = LPA::Px(10.0);
        })
    };
    near_pairs(
        place(container(Direction::Ltr, AlignItems::Center), float(true)),
        (0.0, 40.0),
    );
    near_pairs(
        place(container(Direction::Ltr, AlignItems::Center), float(false)),
        (260.0, 40.0),
    );
    // An explicit `justify-self` does not move a float either.
    near_pairs(
        place(container(Direction::Ltr, AlignItems::Stretch), {
            let mut s = float(true);
            s.justify_self = Some(AlignItems::Center);
            s
        }),
        (0.0, 40.0),
    );
}
