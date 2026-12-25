//! Tests for the paint order of stacking contexts (CSS 2.1 Appendix E).

use super::*;
use lode_css::{ComputedStyle, Overflow, Position};
use lode_layout::{BoxKind, Dimensions, LayoutBox, LayoutTree, Size};

fn r(x: f32, y: f32, w: f32, h: f32) -> Rect {
    Rect {
        x,
        y,
        width: w,
        height: h,
    }
}

/// A box whose background is `Color::rgb(id, 0, 0)`, so display items can be told apart.
fn node(id: u8, rect: Rect) -> LayoutBox {
    LayoutBox {
        order: Default::default(),
        kind: BoxKind::Block,
        node: None,
        style: lode_css::SharedStyle::new(ComputedStyle {
            background_color: Color::rgb(id, 0, 0),
            ..Default::default()
        }),
        dimensions: Dimensions {
            content: rect,
            ..Default::default()
        },
        children: Default::default(),
        lines: Default::default(),
        marker: None,
        replaced: None,
        tracks: None,
    }
}

fn at(id: u8) -> LayoutBox {
    node(id, r(0.0, 0.0, 10.0, 10.0))
}

fn rel(mut b: LayoutBox, z: Option<i32>) -> LayoutBox {
    b.style.position = Position::Relative;
    b.style.z_index = z;
    b
}

fn with(mut b: LayoutBox, children: Vec<LayoutBox>) -> LayoutBox {
    b.children = children.into();
    b
}

fn list(root: LayoutBox) -> DisplayList {
    build_display_list(&LayoutTree {
        root: Some(root),
        viewport: Size {
            width: 100.0,
            height: 100.0,
        },
        document_height: 100.0,
        document_width: 100.0,
        canvas_background: Color::WHITE,
        scroll_offsets: Default::default(),
        tree_order: Default::default(),
    })
}

/// The painted boxes' ids in order, with `[` / `]` for opacity layers and `{` / `}` for clips.
fn order(list: &DisplayList) -> String {
    let mut s = String::new();
    for i in &list.items {
        match i {
            DisplayItem::SolidRect { color, .. } => s.push_str(&format!("{} ", color.r)),
            DisplayItem::PushLayer { .. } => s.push_str("[ "),
            DisplayItem::PopLayer => s.push_str("] "),
            DisplayItem::PushClip { .. } => s.push_str("{ "),
            DisplayItem::PopClip => s.push_str("} "),
            DisplayItem::PushFixed => s.push_str("( "),
            DisplayItem::PopFixed => s.push_str(") "),
            other => panic!("unexpected {other:?}"),
        }
    }
    s.trim_end().to_string()
}

#[test]
fn layers_paint_negative_flow_zero_then_positive() {
    let root = with(
        at(1),
        vec![
            rel(at(2), Some(2)),
            rel(at(3), Some(-1)),
            at(4),
            rel(at(5), Some(0)),
            rel(at(6), None),
            rel(at(7), Some(1)),
            rel(at(8), Some(-5)),
        ],
    );
    assert_eq!(order(&list(root)), "1 8 3 4 5 6 7 2");
}

#[test]
fn equal_layers_keep_tree_order() {
    let root = with(
        at(1),
        (2..8).map(|i| rel(at(i), Some(3))).collect::<Vec<_>>(),
    );
    assert_eq!(order(&list(root)), "1 2 3 4 5 6 7");
}

#[test]
fn z_index_extremes_sort_without_overflow() {
    let root = with(
        at(1),
        vec![
            rel(at(2), Some(i32::MAX)),
            rel(at(3), Some(i32::MIN)),
            rel(at(4), Some(i32::MAX - 1)),
        ],
    );
    assert_eq!(order(&list(root)), "1 3 4 2");
}

#[test]
fn z_index_has_no_effect_on_a_static_box() {
    let mut high = at(2);
    high.style.z_index = Some(5);
    let mut low = at(4);
    low.style.z_index = Some(-5);
    // Painted in tree order in the flow, with the positioned box after both.
    let root = with(at(1), vec![rel(at(3), None), high, low]);
    assert_eq!(order(&list(root)), "1 2 4 3");
}

#[test]
fn an_integer_z_index_makes_an_atomic_context() {
    // A's child (z 100) stays inside A, below C (z 2).
    let a = with(rel(at(2), Some(1)), vec![rel(at(3), Some(100))]);
    let root = with(at(1), vec![a, rel(at(4), Some(2))]);
    assert_eq!(order(&list(root)), "1 2 3 4");
    // A negative child of a context is above the context's own background.
    let a = with(rel(at(2), Some(1)), vec![rel(at(3), Some(-1)), at(5)]);
    let root = with(at(1), vec![a, rel(at(4), Some(0))]);
    assert_eq!(order(&list(root)), "1 4 2 3 5");
}

#[test]
fn z_auto_positioned_descendants_belong_to_the_enclosing_context() {
    // B (z -1) is inside A (relative, z auto), so it is below the in-flow F.
    let a = with(rel(at(2), None), vec![rel(at(3), Some(-1))]);
    let root = with(at(1), vec![a, at(4)]);
    assert_eq!(order(&list(root)), "1 3 4 2");
    // B (z 1) and a later D (z 1) of the root context keep tree order, above C (z auto).
    let a = with(rel(at(2), None), vec![rel(at(3), Some(1))]);
    let root = with(at(1), vec![a, rel(at(4), Some(1)), rel(at(5), None)]);
    assert_eq!(order(&list(root)), "1 2 5 3 4");
}

#[test]
fn fixed_is_always_a_context_even_with_z_auto() {
    // CSS Positioned Layout 3 §4: `position: fixed` always creates a stacking context, so its
    // z -1 child (3) stays inside it, above its background, rather than below the in-flow 4
    // (compare the relative case in the test above).
    let mut a = rel(at(2), None);
    a.style.position = Position::Fixed;
    let a = with(a, vec![rel(at(3), Some(-1))]);
    let root = with(at(1), vec![a, at(4)]);
    assert_eq!(order(&list(root)), "1 4 ( 2 3 )");
}

#[test]
fn opacity_creates_a_context_at_layer_zero() {
    let mut o = at(2);
    o.style.opacity = 0.5;
    let root = with(
        at(1),
        vec![o, at(3), rel(at(4), Some(-1)), rel(at(5), Some(1))],
    );
    assert_eq!(order(&list(root)), "1 4 3 [ 2 ] 5");
}

#[test]
fn opacity_ignores_z_index_when_not_positioned_and_uses_it_when_positioned() {
    let mut o = at(2);
    o.style.opacity = 0.5;
    o.style.z_index = Some(9);
    let root = with(at(1), vec![o, rel(at(3), Some(1))]);
    assert_eq!(order(&list(root)), "1 [ 2 ] 3");
    let mut o = rel(at(2), Some(2));
    o.style.opacity = 0.5;
    let root = with(at(1), vec![o, rel(at(3), Some(1))]);
    assert_eq!(order(&list(root)), "1 3 [ 2 ]");
}

#[test]
fn an_opacity_group_holds_its_whole_context() {
    let mut o = at(2);
    o.style.opacity = 0.5;
    let o = with(o, vec![rel(at(3), Some(-1)), at(4), rel(at(5), Some(1))]);
    let root = with(at(1), vec![o, at(6)]);
    assert_eq!(order(&list(root)), "1 6 [ 2 3 4 5 ]");
}

#[test]
fn opacity_zero_context_paints_nothing_with_its_descendants() {
    let mut o = at(2);
    o.style.opacity = 0.0;
    let o = with(o, vec![rel(at(3), Some(1))]);
    assert_eq!(order(&list(with(at(1), vec![o]))), "1");
}

#[test]
fn overflow_clips_still_apply_to_layered_descendants() {
    let mut clip = node(2, r(0.0, 0.0, 50.0, 50.0));
    clip.style.overflow_x = Overflow::Hidden;
    clip.style.overflow_y = Overflow::Hidden;
    let mut inner = node(4, r(0.0, 0.0, 40.0, 40.0));
    inner.style.overflow_x = Overflow::Clip;
    inner.style.overflow_y = Overflow::Clip;
    let inner = with(inner, vec![rel(node(5, r(5.0, 5.0, 10.0, 10.0)), Some(1))]);
    let clip = with(
        clip,
        vec![inner, rel(node(3, r(1.0, 1.0, 10.0, 10.0)), Some(-1))],
    );
    let l = list(with(at(1), vec![clip]));
    // 3 (z -1) is under one clip; 5 under both, the outer clip first.
    assert_eq!(order(&l), "1 { 3 } 2 { 4 } { { 5 } }");
    assert_eq!(
        l.items[1],
        DisplayItem::PushClip {
            rect: r(0.0, 0.0, 50.0, 50.0)
        }
    );
}

#[test]
fn layered_inline_blocks_leave_the_line() {
    let mut root = at(1);
    let mut ib = rel(at(2), Some(-1));
    ib.kind = BoxKind::InlineBlock;
    let mut plain = at(3);
    plain.kind = BoxKind::InlineBlock;
    *root.lines = vec![lode_layout::LineBox {
        rect: r(0.0, 0.0, 100.0, 20.0),
        baseline: 15.0,
        fragments: vec![],
        atomics: vec![
            lode_layout::AtomicInline {
                before_fragment: 0,
                layout: plain,
            },
            lode_layout::AtomicInline {
                before_fragment: 0,
                layout: ib,
            },
        ],
        inline_boxes: vec![],
        vertical: false,
    }];
    assert_eq!(order(&list(root)), "1 2 3");
}

#[test]
fn deeply_nested_contexts_do_not_overflow_the_stack() {
    let mut b = at(2);
    b.style.overflow_x = Overflow::Hidden;
    b.style.overflow_y = Overflow::Hidden;
    let mut b = rel(b, Some(1));
    for _ in 0..50_000 {
        let mut o = rel(at(2), Some(1));
        o.children = vec![b].into();
        b = o;
    }
    let t = LayoutTree {
        root: Some(with(at(1), vec![b])),
        viewport: Size {
            width: 100.0,
            height: 100.0,
        },
        document_height: 100.0,
        document_width: 100.0,
        canvas_background: Color::WHITE,
        scroll_offsets: Default::default(),
        tree_order: Default::default(),
    };
    assert_eq!(build_display_list(&t).items.len(), 50_002);
    std::mem::forget(t); // avoid recursive drop overflow
}

fn pixel(img: &Image, x: u32, y: u32) -> [u8; 4] {
    img.pixel(x, y)
}

#[test]
fn rasterised_order_follows_z_index() {
    let a = rel(
        {
            let mut b = node(0, r(0.0, 0.0, 20.0, 20.0));
            b.style.background_color = Color::rgb(255, 0, 0);
            b
        },
        Some(2),
    );
    let b = rel(
        {
            let mut b = node(0, r(10.0, 10.0, 20.0, 20.0));
            b.style.background_color = Color::rgb(0, 0, 255);
            b
        },
        Some(1),
    );
    let l = list(with(
        {
            let mut b = at(0);
            b.style.background_color = Color::TRANSPARENT;
            b
        },
        vec![a, b],
    ));
    let img = rasterize(
        &l,
        &lode_text::FontContext::with_bundled_fonts(),
        40,
        40,
        1.0,
    );
    assert_eq!(pixel(&img, 15, 15), [255, 0, 0, 255]);
    assert_eq!(pixel(&img, 25, 25), [0, 0, 255, 255]);
}

/// `b` with the tree-order key `key`.
fn keyed(mut b: LayoutBox, key: u32) -> LayoutBox {
    b.order = key.into();
    b
}

fn abs(mut b: LayoutBox) -> LayoutBox {
    b.style.position = Position::Absolute;
    b
}

#[test]
fn layers_with_equal_z_paint_by_tree_order_key_not_by_child_position() {
    // Layout puts the out-of-flow box (key 2, first in the tree) after the relative one (key 3).
    let root = with(
        at(1),
        vec![keyed(rel(at(4), None), 3), keyed(abs(at(5)), 2)],
    );
    assert_eq!(order(&list(root)), "1 5 4");
}

#[test]
fn the_key_orders_within_a_layer_only() {
    let root = with(
        at(1),
        vec![
            keyed(rel(at(2), Some(1)), 1),
            keyed(abs(at(3)), 9),
            keyed(rel(at(4), Some(-1)), 8),
            keyed(rel(at(5), Some(1)), 0),
        ],
    );
    // -1 first, then the layer 0, then layer 1 by key (5 has key 0, 2 has key 1).
    assert_eq!(order(&list(root)), "1 4 3 5 2");
}

#[test]
fn nested_positioned_descendants_sort_with_their_context() {
    // `mid` (key 2) holds `inner` (key 3); `late` (key 4) comes after both in the tree but is
    // listed first in the children.
    let mid = keyed(rel(with(at(2), vec![keyed(abs(at(3)), 3)]), None), 2);
    let root = with(at(1), vec![keyed(rel(at(4), None), 4), mid]);
    assert_eq!(order(&list(root)), "1 2 3 4");
}

#[test]
fn keys_of_zero_keep_the_child_order() {
    let root = with(at(1), vec![abs(at(2)), rel(at(3), None), abs(at(4))]);
    assert_eq!(order(&list(root)), "1 2 3 4");
}

fn float(mut b: LayoutBox) -> LayoutBox {
    b.style.float = lode_css::Float::Left;
    b
}

#[test]
fn floats_paint_after_the_in_flow_blocks_of_their_context() {
    // Appendix E: block backgrounds (4), then floats (5): the float comes first in the tree but
    // paints above the later blocks 3 and 4.
    let root = with(at(1), vec![float(at(2)), at(3), at(4)]);
    assert_eq!(order(&list(root)), "1 3 4 2");
}

#[test]
fn floats_paint_in_tree_order_and_nested_floats_inside_their_float() {
    // 3 sits inside the float 2: it is painted by 2 (after 2's own background and block 4), not
    // by the root.
    let outer = float(with(at(2), vec![float(at(3)), at(4)]));
    let root = with(at(1), vec![outer, float(at(5)), at(6)]);
    assert_eq!(order(&list(root)), "1 6 2 4 3 5");
}

#[test]
fn a_float_in_a_nested_block_still_paints_above_later_blocks() {
    let root = with(
        at(1),
        vec![with(at(2), vec![float(at(3))]), with(at(4), vec![at(5)])],
    );
    assert_eq!(order(&list(root)), "1 2 4 5 3");
}

#[test]
fn positioned_boxes_inside_a_float_paint_in_the_parent_context() {
    // The positioned 3 inside the float 2 paints in the layer 0 step of the root, after the
    // float and after the blocks.
    let f = float(with(at(2), vec![rel(at(3), None), at(4)]));
    let root = with(at(1), vec![f, at(5)]);
    assert_eq!(order(&list(root)), "1 5 2 4 3");
}

#[test]
fn a_float_inside_an_overflow_clip_stays_clipped_and_above_later_blocks() {
    let mut clip = at(2);
    clip.style.overflow_x = Overflow::Hidden;
    clip.style.overflow_y = Overflow::Hidden;
    let root = with(at(1), vec![with(clip, vec![float(at(3))]), at(4)]);
    assert_eq!(order(&list(root)), "1 2 4 { 3 }");
}

#[test]
fn a_positioned_box_with_a_float_paints_the_float_inside_itself() {
    // The relative box 2 paints atomically in layer 0: its float 3 is above its own block 4 but
    // the root's later layer-0 box 5 stays above all of them.
    let p = rel(with(at(2), vec![float(at(3)), at(4)]), None);
    let root = with(at(1), vec![p, rel(at(5), None)]);
    assert_eq!(order(&list(root)), "1 2 4 3 5");
}
