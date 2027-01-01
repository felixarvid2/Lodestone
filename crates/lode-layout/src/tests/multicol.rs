//! Multi-column layout: used column count and width (CSS Multicol 1 §3.4), balancing, break
//! opportunities, forced column breaks, sliced boxes, overflow columns, rules and hostile
//! input.

use lode_css::{
    BorderStyle, BreakBetween, BreakInside, Color, ColumnFill, ComputedStyle, Gap, GapList,
    Overflow,
};

use super::*;
use crate::multicol::{MAX_COLUMNS, resolve_columns};

fn cols(avail: f32, count: Option<u32>, width: Option<f32>, gap: f32) -> (usize, f32) {
    let c = resolve_columns(avail, count, width, gap);
    (c.count, c.width)
}

#[test]
fn used_count_and_width_follow_the_pseudo_algorithm() {
    // Only a count: (600 - 2 * 20) / 3.
    let (n, w) = cols(600.0, Some(3), None, 20.0);
    assert_eq!(n, 3);
    assert!(approx(w, 560.0 / 3.0));
    // Only a width: floor((600 + 20) / (100 + 20)) = 5 columns, stretched to fill: 104.
    assert_eq!(cols(600.0, None, Some(100.0), 20.0), (5, 104.0));
    // Both: the count is a maximum.
    assert_eq!(cols(600.0, Some(2), Some(100.0), 0.0), (2, 300.0));
    assert_eq!(cols(600.0, Some(9), Some(200.0), 0.0), (3, 200.0));
    // A width wider than the container: one column as wide as the container.
    assert_eq!(cols(600.0, None, Some(700.0), 10.0), (1, 600.0));
    assert_eq!(cols(600.0, Some(4), Some(700.0), 10.0), (1, 600.0));
    // Nothing set: a single column.
    assert_eq!(cols(600.0, None, None, 10.0), (1, 600.0));
    // Gaps wider than the container leave width 0, never negative.
    let (n, w) = cols(50.0, Some(4), None, 40.0);
    assert_eq!((n, w), (4, 0.0));
    assert_eq!(cols(0.0, Some(3), None, 10.0), (3, 0.0));
    // The count is capped, also from a tiny width.
    assert_eq!(cols(1e6, None, Some(1.0), 0.0).0, MAX_COLUMNS);
    assert_eq!(cols(1e6, Some(u32::MAX), None, 0.0).0, MAX_COLUMNS);
    // Non-finite input is harmless.
    let (n, w) = cols(f32::NAN, Some(2), None, f32::INFINITY);
    assert!(n >= 1 && w.is_finite());
}

/// A multicol container in a body without margins.
fn container(d: &mut Doc, body: NodeId, f: impl FnOnce(&mut ComputedStyle)) -> NodeId {
    let mut s = block();
    s.width = LPA::Px(420.0);
    s.column_gap = Gap::Size(LP::Px(20.0));
    f(&mut s);
    d.el(body, "div", s)
}

/// `n` blocks of height `h`.
fn blocks(d: &mut Doc, parent: NodeId, n: usize, h: f32) -> Vec<NodeId> {
    (0..n).map(|_| d.el(parent, "div", sized(h))).collect()
}

fn xy(t: &LayoutTree, n: NodeId) -> (f32, f32) {
    let b = get(t, n).dimensions.border_box();
    (b.x, b.y)
}

/// Every box of `node` (a box cut across columns has one per column), in tree order.
fn fragments(b: &LayoutBox, node: NodeId, out: &mut Vec<Rect>) {
    if b.node == Some(node) {
        out.push(b.dimensions.border_box());
    }
    for c in &b.children {
        fragments(c, node, out);
    }
}

use crate::Rect;

fn frags(t: &LayoutTree, node: NodeId) -> Vec<Rect> {
    let mut v = Vec::new();
    fragments(t.root.as_ref().unwrap(), node, &mut v);
    v
}

/// The anonymous column boxes of a container.
fn column_boxes(t: &LayoutTree, c: NodeId) -> Vec<&LayoutBox> {
    get(t, c)
        .children
        .iter()
        .filter(|b| b.node.is_none() && b.style.overflow_y == Overflow::Hidden)
        .collect()
}

fn count_boxes(b: &LayoutBox) -> usize {
    1 + b.children.iter().map(count_boxes).sum::<usize>()
}

#[test]
fn equal_blocks_balance_over_two_columns() {
    let mut d = Doc::new();
    let (_, body) = d.html_body();
    let c = container(&mut d, body, |s| s.column_count = Some(2));
    let kids = blocks(&mut d, c, 4, 100.0);
    let t = d.layout();
    // Column width (420 - 20) / 2 = 200, stride 220.
    for (i, k) in kids.iter().enumerate() {
        let (x, y) = xy(&t, *k);
        assert_eq!(
            (x, y),
            ((i / 2) as f32 * 220.0, (i % 2) as f32 * 100.0),
            "{i}"
        );
        assert_eq!(get(&t, *k).dimensions.content.width, 200.0);
    }
    assert_eq!(get(&t, c).dimensions.content.height, 200.0);
    assert_eq!(column_boxes(&t, c).len(), 2);
}

#[test]
fn six_blocks_balance_over_three_columns_and_five_over_two() {
    let mut d = Doc::new();
    let (_, body) = d.html_body();
    let c = container(&mut d, body, |s| s.column_count = Some(3));
    let kids = blocks(&mut d, c, 6, 40.0);
    let t = d.layout();
    // (420 - 40) / 3 wide.
    assert_eq!(get(&t, c).dimensions.content.height, 80.0);
    let stride = 380.0 / 3.0 + 20.0;
    for (i, k) in kids.iter().enumerate() {
        let (x, y) = xy(&t, *k);
        assert!(approx(x, (i / 2) as f32 * stride), "{i}: {x}");
        assert!(approx(y, (i % 2) as f32 * 40.0), "{i}: {y}");
    }

    let mut d = Doc::new();
    let (_, body) = d.html_body();
    let c = container(&mut d, body, |s| s.column_count = Some(2));
    let kids = blocks(&mut d, c, 5, 100.0);
    let t = d.layout();
    // 3 + 2: the first column is the tallest.
    assert_eq!(get(&t, c).dimensions.content.height, 300.0);
    assert_eq!(xy(&t, kids[2]), (0.0, 200.0));
    assert_eq!(xy(&t, kids[3]), (220.0, 0.0));
}

#[test]
fn fewer_blocks_than_columns_use_fewer_columns_and_no_rule_beyond() {
    let mut d = Doc::new();
    let (_, body) = d.html_body();
    let c = container(&mut d, body, |s| {
        s.column_count = Some(4);
        s.column_rule_style = GapList::single(BorderStyle::Solid);
        s.column_rule_width = GapList::single(2.0);
    });
    blocks(&mut d, c, 2, 60.0);
    let t = d.layout();
    assert_eq!(column_boxes(&t, c).len(), 2);
    let rules: Vec<_> = get(&t, c)
        .children
        .iter()
        .filter(|b| b.dimensions.border.left == 2.0)
        .collect();
    assert_eq!(rules.len(), 1, "one rule between the two filled columns");
    assert_eq!(get(&t, c).dimensions.content.height, 60.0);
}

#[test]
fn tall_monolithic_box_is_not_cut_and_sets_the_column_height() {
    let mut d = Doc::new();
    let (_, body) = d.html_body();
    let c = container(&mut d, body, |s| s.column_count = Some(2));
    let a = d.el(c, "div", sized(50.0));
    let mono = d.el(
        c,
        "div",
        ComputedStyle {
            overflow_x: Overflow::Hidden,
            overflow_y: Overflow::Hidden,
            ..sized(300.0)
        },
    );
    let z = d.el(c, "div", sized(50.0));
    let t = d.layout();
    assert_eq!(frags(&t, mono).len(), 1);
    assert_eq!(get(&t, mono).dimensions.border_box().height, 300.0);
    // 350 either way; the box and its predecessor share the first column.
    assert_eq!(get(&t, c).dimensions.content.height, 350.0);
    assert_eq!(xy(&t, a), (0.0, 0.0));
    assert_eq!(xy(&t, mono), (0.0, 50.0));
    assert_eq!(xy(&t, z), (220.0, 0.0));
}

#[test]
fn a_box_taller_than_a_fixed_column_overflows_and_is_clipped() {
    let mut d = Doc::new();
    let (_, body) = d.html_body();
    let c = container(&mut d, body, |s| {
        s.column_count = Some(2);
        s.height = LPA::Px(100.0);
        s.column_fill = ColumnFill::Auto;
    });
    let big = d.el(c, "div", sized(250.0));
    let next = d.el(c, "div", sized(30.0));
    let t = d.layout();
    // The 250px block is a leaf: it stays whole in column 0 (its overflow is clipped there).
    assert_eq!(frags(&t, big).len(), 1);
    assert_eq!(xy(&t, next), (220.0, 0.0));
    let cols = column_boxes(&t, c);
    assert_eq!(cols[0].dimensions.content.height, 100.0);
    assert_eq!(cols[0].style.overflow_y, Overflow::Hidden);
}

#[test]
fn column_fill_auto_with_a_height_fills_sequentially_into_overflow_columns() {
    let mut d = Doc::new();
    let (_, body) = d.html_body();
    let c = container(&mut d, body, |s| {
        s.column_count = Some(2);
        s.height = LPA::Px(150.0);
        s.column_fill = ColumnFill::Auto;
    });
    let kids = blocks(&mut d, c, 5, 100.0);
    let t = d.layout();
    // Only one 100px block fits a 150px column: five columns, the last three beyond the
    // container (to the inline end).
    for (i, k) in kids.iter().enumerate() {
        assert_eq!(xy(&t, *k), (i as f32 * 220.0, 0.0), "{i}");
    }
    assert_eq!(get(&t, c).dimensions.content.height, 150.0);
    // Two columns fit: the content is not spread out.
    let mut d = Doc::new();
    let (_, body) = d.html_body();
    let c = container(&mut d, body, |s| {
        s.column_count = Some(2);
        s.height = LPA::Px(250.0);
        s.column_fill = ColumnFill::Auto;
    });
    let kids = blocks(&mut d, c, 3, 100.0);
    let t = d.layout();
    assert_eq!(xy(&t, kids[1]), (0.0, 100.0));
    assert_eq!(xy(&t, kids[2]), (220.0, 0.0));
}

#[test]
fn balance_inside_a_fixed_height_stays_within_it() {
    let mut d = Doc::new();
    let (_, body) = d.html_body();
    let c = container(&mut d, body, |s| {
        s.column_count = Some(2);
        s.height = LPA::Px(500.0);
    });
    let kids = blocks(&mut d, c, 4, 100.0);
    let t = d.layout();
    // Balanced (2 + 2) although 500px would hold all four in one column; height stays 500.
    assert_eq!(xy(&t, kids[2]), (220.0, 0.0));
    assert_eq!(get(&t, c).dimensions.content.height, 500.0);
    // Does not fit in 2 columns of 150: sequential, with overflow columns.
    let mut d = Doc::new();
    let (_, body) = d.html_body();
    let c = container(&mut d, body, |s| {
        s.column_count = Some(2);
        s.height = LPA::Px(150.0);
    });
    let kids = blocks(&mut d, c, 4, 100.0);
    let t = d.layout();
    assert_eq!(xy(&t, kids[3]), (660.0, 0.0));
}

#[test]
fn lines_are_whole_and_distributed() {
    let mut d = Doc::new();
    let (_, body) = d.html_body();
    let c = container(&mut d, body, |s| {
        s.column_count = Some(2);
        s.width = LPA::Px(200.0);
        s.column_gap = Gap::Size(LP::Px(0.0));
    });
    // Columns of 100px: "wwww wwww " (9 chars of 8px) per line, 3 lines of 19.2px each.
    let words = "wwww ".repeat(12);
    d.text(c, &words);
    let t = d.layout();
    let cols = column_boxes(&t, c);
    assert_eq!(cols.len(), 2);
    let counts: Vec<usize> = cols.iter().map(|b| b.lines.len()).collect();
    assert_eq!(counts, vec![3, 3]);
    assert!(approx(cols[1].lines[0].rect.y, cols[0].lines[0].rect.y));
    assert!(approx(cols[1].lines[0].rect.x, 100.0));
    assert!(approx(get(&t, c).dimensions.content.height, 3.0 * 19.2));
    // No line crosses its column.
    for b in &cols {
        for l in &b.lines {
            assert!(l.rect.y >= b.dimensions.content.y - 1e-3);
            assert!(
                l.rect.y + l.rect.height
                    <= b.dimensions.content.y + b.dimensions.content.height + 1e-3
            );
        }
    }
}

#[test]
fn margins_at_a_break_are_truncated() {
    let mut d = Doc::new();
    let (_, body) = d.html_body();
    let c = container(&mut d, body, |s| s.column_count = Some(2));
    let mk = |d: &mut Doc| {
        d.el(
            c,
            "div",
            ComputedStyle {
                margin: margins(10.0, 10.0),
                ..sized(50.0)
            },
        )
    };
    let a = mk(&mut d);
    let b = mk(&mut d);
    let t = d.layout();
    // The container is a BFC: the first margin stays inside; the second column starts at the
    // border edge of its first box.
    assert_eq!(xy(&t, a), (0.0, 10.0));
    assert_eq!(xy(&t, b), (220.0, 0.0));
}

#[test]
fn a_box_across_a_break_is_sliced() {
    let mut d = Doc::new();
    let (_, body) = d.html_body();
    let c = container(&mut d, body, |s| s.column_count = Some(2));
    let parent = d.el(
        c,
        "div",
        ComputedStyle {
            padding: Edges::all(LP::Px(5.0)),
            border_width: Edges::all(2.0),
            ..block()
        },
    );
    blocks(&mut d, parent, 4, 50.0);
    let t = d.layout();
    let f = frags(&t, parent);
    assert_eq!(f.len(), 2, "one fragment per column");
    assert_eq!((f[0].x, f[1].x), (0.0, 220.0));
    assert_eq!(f[1].y, 0.0, "the second fragment starts at the column top");
    // First: 2 + 5 + 100 content; the cut bottom has no border or padding.
    let boxes: Vec<&LayoutBox> = {
        fn all<'a>(b: &'a LayoutBox, n: NodeId, out: &mut Vec<&'a LayoutBox>) {
            if b.node == Some(n) {
                out.push(b);
            }
            for c in &b.children {
                all(c, n, out);
            }
        }
        let mut v = Vec::new();
        all(t.root.as_ref().unwrap(), parent, &mut v);
        v
    };
    let (a, b) = (boxes[0], boxes[1]);
    assert_eq!(
        (a.dimensions.border.top, a.dimensions.border.bottom),
        (2.0, 0.0)
    );
    assert_eq!(
        (b.dimensions.border.top, b.dimensions.border.bottom),
        (0.0, 2.0)
    );
    assert_eq!(
        (a.dimensions.padding.bottom, b.dimensions.padding.top),
        (0.0, 0.0)
    );
    assert_eq!(
        (a.style.border_width.bottom, b.style.border_width.top),
        (0.0, 0.0)
    );
    assert_eq!(a.dimensions.border_box().height, 2.0 + 5.0 + 100.0);
    assert_eq!(b.dimensions.border_box().height, 100.0 + 5.0 + 2.0);
}

#[test]
fn parallel_flex_and_inner_multicol_boxes_are_monolithic() {
    for kind in [0, 2] {
        let mut d = Doc::new();
        let (_, body) = d.html_body();
        let c = container(&mut d, body, |s| s.column_count = Some(2));
        let first = d.el(c, "div", sized(40.0));
        let mut s = block();
        match kind {
            0 => s.display = Display::Flex,
            _ => s.column_count = Some(2),
        }
        let inner = d.el(c, "div", s);
        blocks(&mut d, inner, 4, 50.0);
        let _ = first;
        let t = d.layout();
        assert_eq!(frags(&t, inner).len(), 1, "kind {kind}");
    }
}

#[test]
fn content_beyond_the_column_cap_stays_in_the_last_column() {
    let mut d = Doc::new();
    let (_, body) = d.html_body();
    let c = container(&mut d, body, |s| {
        s.column_count = Some(2);
        s.height = LPA::Px(10.0);
        s.column_fill = ColumnFill::Auto;
    });
    let kids = blocks(&mut d, c, MAX_COLUMNS + 50, 10.0);
    let t = d.layout();
    assert_eq!(column_boxes(&t, c).len(), MAX_COLUMNS);
    let last = xy(&t, kids[kids.len() - 1]).0;
    assert!(approx(last, (MAX_COLUMNS - 1) as f32 * 220.0), "{last}");
}

#[test]
fn hostile_huge_count_tiny_width_and_many_lines_stay_bounded() {
    let mut d = Doc::new();
    let (_, body) = d.html_body();
    let c = container(&mut d, body, |s| {
        s.width = LPA::Px(2000.0);
        s.column_count = Some(1_000_000);
        s.column_width = Some(0.5);
        s.column_gap = Gap::Size(LP::Px(0.0));
    });
    // Thousands of lines, and thousands of tiny blocks.
    d.text(c, &"ab ".repeat(6000));
    for _ in 0..3000 {
        let p = d.el(c, "div", sized(1.0));
        d.text(p, "x");
    }
    let t = d.layout();
    assert!(column_boxes(&t, c).len() <= MAX_COLUMNS);
    assert!(count_boxes(t.root.as_ref().unwrap()) < 20_000);
    assert!(t.document_height.is_finite());
}

#[test]
fn rules_are_boxes_with_a_left_border_centred_in_the_gap() {
    let mut d = Doc::new();
    let (_, body) = d.html_body();
    let c = container(&mut d, body, |s| {
        s.column_count = Some(3);
        s.width = LPA::Px(320.0);
        s.column_gap = Gap::Size(LP::Px(20.0));
        s.column_rule_style = GapList::single(BorderStyle::Dashed);
        s.column_rule_width = GapList::single(4.0);
        s.column_rule_color = GapList::single(Color::rgb(255, 0, 0));
    });
    blocks(&mut d, c, 3, 40.0);
    let t = d.layout();
    // Columns of 93.33 + 20 gap; the rule is centred in the gap.
    let rules: Vec<&LayoutBox> = get(&t, c)
        .children
        .iter()
        .filter(|b| b.dimensions.border.left == 4.0)
        .collect();
    assert_eq!(rules.len(), 2);
    let w = 280.0 / 3.0;
    for (i, r) in rules.iter().enumerate() {
        let bb = r.dimensions.border_box();
        assert!(approx(bb.x, w + i as f32 * (w + 20.0) + 8.0), "{}", bb.x);
        assert_eq!((bb.y, bb.height), (0.0, 40.0));
        assert_eq!(r.style.border_style.left, BorderStyle::Dashed);
        assert_eq!(r.style.border_color.left, Color::rgb(255, 0, 0));
    }
    assert_eq!(rules[0].dimensions.border_box().width, 4.0);
}

#[test]
fn no_rule_without_a_style_or_width() {
    for (style, width) in [(BorderStyle::None, 3.0), (BorderStyle::Solid, 0.0)] {
        let mut d = Doc::new();
        let (_, body) = d.html_body();
        let c = container(&mut d, body, |s| {
            s.column_count = Some(2);
            s.column_rule_style = GapList::single(style);
            s.column_rule_width = GapList::single(width);
        });
        blocks(&mut d, c, 2, 40.0);
        let t = d.layout();
        assert_eq!(get(&t, c).children.len(), 2, "only the two columns");
    }
}

#[test]
fn normal_gap_is_one_em_and_the_container_establishes_a_bfc() {
    let mut d = Doc::new();
    let (_, body) = d.html_body();
    let c = container(&mut d, body, |s| {
        s.column_count = Some(2);
        s.column_gap = Gap::Normal;
        s.font_size = 10.0;
        s.width = LPA::Px(210.0);
    });
    let kid = d.el(
        c,
        "div",
        ComputedStyle {
            margin: margins(30.0, 0.0),
            ..sized(10.0)
        },
    );
    let t = d.layout();
    // 1em = 10px: columns of 100px; the child's 30px margin stays inside the container.
    assert_eq!(get(&t, kid).dimensions.content.width, 100.0);
    assert_eq!(get(&t, c).dimensions.border_box().y, 0.0);
    assert_eq!(xy(&t, kid).1, 30.0);
}

#[test]
fn an_empty_container_and_a_percentage_gap_do_not_panic() {
    let mut d = Doc::new();
    let (_, body) = d.html_body();
    let c = container(&mut d, body, |s| {
        s.column_count = Some(3);
        s.column_gap = Gap::Size(LP::Percent(50.0));
    });
    let t = d.layout();
    assert_eq!(get(&t, c).dimensions.content.height, 0.0);
    let mut d = Doc::new();
    let (_, body) = d.html_body();
    let c = container(&mut d, body, |s| {
        s.column_count = Some(3);
        s.column_gap = Gap::Size(LP::Percent(50.0));
    });
    blocks(&mut d, c, 3, 10.0);
    let t = d.layout();
    // 420 * 50% = 210 gaps: no room left for columns, they have width 0 but still lay out.
    assert!(get(&t, c).dimensions.content.height.is_finite());
}

/// A block of height `h` with `column-span: all`.
fn spanner(d: &mut Doc, parent: NodeId, h: f32) -> NodeId {
    let mut s = sized(h);
    s.column_span = lode_css::ColumnSpan::All;
    d.el(parent, "div", s)
}

#[test]
fn a_spanner_splits_the_columns_into_two_balanced_segments() {
    let mut d = Doc::new();
    let (_, body) = d.html_body();
    let c = container(&mut d, body, |s| s.column_count = Some(2));
    let before = blocks(&mut d, c, 4, 50.0);
    let sp = spanner(&mut d, c, 30.0);
    let after = blocks(&mut d, c, 2, 40.0);
    let t = d.layout();
    // Before: four 50px blocks balanced over two columns (100px tall), stride 220.
    for (i, k) in before.iter().enumerate() {
        assert_eq!(
            xy(&t, *k),
            ((i / 2) as f32 * 220.0, (i % 2) as f32 * 50.0),
            "{i}"
        );
    }
    // The spanner is as wide as the container, below the first segment.
    let s = get(&t, sp).dimensions.border_box();
    assert_eq!((s.x, s.y, s.width, s.height), (0.0, 100.0, 420.0, 30.0));
    // After: two 40px blocks balanced, one per column, below the spanner.
    assert_eq!(xy(&t, after[0]), (0.0, 130.0));
    assert_eq!(xy(&t, after[1]), (220.0, 130.0));
    assert_eq!(get(&t, after[0]).dimensions.content.width, 200.0);
    assert_eq!(get(&t, c).dimensions.content.height, 170.0);
    assert_eq!(column_boxes(&t, c).len(), 4);
}

#[test]
fn two_spanners_make_three_segments() {
    let mut d = Doc::new();
    let (_, body) = d.html_body();
    let c = container(&mut d, body, |s| s.column_count = Some(2));
    let a = blocks(&mut d, c, 2, 20.0);
    let s1 = spanner(&mut d, c, 10.0);
    let b = blocks(&mut d, c, 2, 30.0);
    let s2 = spanner(&mut d, c, 10.0);
    let e = blocks(&mut d, c, 2, 40.0);
    let t = d.layout();
    assert_eq!(xy(&t, a[1]), (220.0, 0.0));
    assert_eq!(get(&t, s1).dimensions.border_box().y, 20.0);
    assert_eq!(xy(&t, b[0]), (0.0, 30.0));
    assert_eq!(xy(&t, b[1]), (220.0, 30.0));
    assert_eq!(get(&t, s2).dimensions.border_box().y, 60.0);
    assert_eq!(get(&t, s2).dimensions.border_box().width, 420.0);
    assert_eq!(xy(&t, e[0]), (0.0, 70.0));
    assert_eq!(xy(&t, e[1]), (220.0, 70.0));
    assert_eq!(get(&t, c).dimensions.content.height, 110.0);
}

#[test]
fn a_spanner_as_first_or_last_child() {
    let mut d = Doc::new();
    let (_, body) = d.html_body();
    let c = container(&mut d, body, |s| s.column_count = Some(2));
    let first = spanner(&mut d, c, 25.0);
    let kids = blocks(&mut d, c, 2, 40.0);
    let last = spanner(&mut d, c, 15.0);
    let t = d.layout();
    assert_eq!(get(&t, first).dimensions.border_box().y, 0.0);
    assert_eq!(get(&t, first).dimensions.border_box().width, 420.0);
    assert_eq!(xy(&t, kids[0]), (0.0, 25.0));
    assert_eq!(xy(&t, kids[1]), (220.0, 25.0));
    assert_eq!(get(&t, last).dimensions.border_box().y, 65.0);
    assert_eq!(get(&t, c).dimensions.content.height, 80.0);
}

#[test]
fn columns_before_a_spanner_balance_even_with_auto_fill() {
    let mut d = Doc::new();
    let (_, body) = d.html_body();
    let c = container(&mut d, body, |s| {
        s.column_count = Some(2);
        s.column_fill = ColumnFill::Auto;
    });
    let before = blocks(&mut d, c, 4, 50.0);
    let sp = spanner(&mut d, c, 30.0);
    let after = d.el(c, "div", sized(20.0));
    let t = d.layout();
    // CSS Multicol 1 §7.1: content before a column-span: all box is always balanced, even
    // with column-fill: auto.
    for (i, k) in before.iter().enumerate() {
        assert_eq!(
            xy(&t, *k),
            ((i / 2) as f32 * 220.0, (i % 2) as f32 * 50.0),
            "{i}"
        );
    }
    assert_eq!(xy(&t, sp), (0.0, 100.0));
    assert_eq!(xy(&t, after), (0.0, 130.0));
    assert_eq!(get(&t, c).dimensions.content.height, 150.0);
}

#[test]
fn auto_fill_without_a_height_fills_sequentially() {
    let mut d = Doc::new();
    let (_, body) = d.html_body();
    let c = container(&mut d, body, |s| {
        s.column_count = Some(2);
        s.column_fill = ColumnFill::Auto;
    });
    let kids = blocks(&mut d, c, 3, 100.0);
    let t = d.layout();
    // With no definite height, column-fill: auto does not balance: content stays in one
    // column and sets the container height.
    for (i, k) in kids.iter().enumerate() {
        assert_eq!(xy(&t, *k), (0.0, i as f32 * 100.0), "{i}");
    }
    assert_eq!(get(&t, c).dimensions.content.height, 300.0);
}

#[test]
fn absolutely_positioned_boxes_do_not_lengthen_columns() {
    let mut d = Doc::new();
    let (_, body) = d.html_body();
    let c = container(&mut d, body, |s| {
        s.column_count = Some(2);
        s.position = lode_css::Position::Relative;
    });
    let a = d.el(c, "div", sized(50.0));
    let abs = d.el(
        c,
        "div",
        ComputedStyle {
            position: lode_css::Position::Absolute,
            width: LPA::Px(40.0),
            height: LPA::Px(300.0),
            inset: Edges {
                top: LPA::Px(0.0),
                ..Edges::all(LPA::Auto)
            },
            ..block()
        },
    );
    let b = d.el(c, "div", sized(50.0));
    let t = d.layout();
    // The out-of-flow box is not part of the column content, so it does not lengthen the
    // columns or the container (CSS Multicol 1 §3.4).
    assert_eq!(xy(&t, a), (0.0, 0.0));
    assert_eq!(xy(&t, b), (220.0, 0.0));
    assert_eq!(get(&t, c).dimensions.content.height, 50.0);
    assert_eq!(get(&t, abs).dimensions.content.height, 300.0);
}

#[test]
fn a_spanner_in_a_nested_block_is_promoted() {
    let mut d = Doc::new();
    let (_, body) = d.html_body();
    let c = container(&mut d, body, |s| s.column_count = Some(2));
    let wrap = d.el(c, "div", block());
    let a = d.el(wrap, "div", sized(50.0));
    let sp = spanner(&mut d, wrap, 30.0);
    let b = d.el(wrap, "div", sized(50.0));
    let t = d.layout();
    // The wrapper is split around the spanner: its first fragment is a column above the
    // spanner, its second fragment a column below it, and the spanner spans the container.
    assert_eq!(xy(&t, a), (0.0, 0.0));
    assert_eq!(get(&t, a).dimensions.content.width, 200.0);
    let s = get(&t, sp).dimensions.border_box();
    assert_eq!((s.x, s.y, s.width, s.height), (0.0, 50.0, 420.0, 30.0));
    assert_eq!(xy(&t, b), (0.0, 80.0));
    assert_eq!(get(&t, b).dimensions.content.width, 200.0);
    assert_eq!(get(&t, c).dimensions.content.height, 130.0);
    // Both wrapper fragments keep the element and its width.
    let wf = frags(&t, wrap);
    assert_eq!(wf.len(), 2);
    assert_eq!(
        wf.iter().map(|r| (r.y, r.width)).collect::<Vec<_>>(),
        vec![(0.0, 200.0), (80.0, 200.0)]
    );
}

#[test]
fn a_spanner_promoted_through_deep_nesting_splits_every_ancestor() {
    let mut d = Doc::new();
    let (_, body) = d.html_body();
    let c = container(&mut d, body, |s| s.column_count = Some(2));
    let outer = d.el(c, "div", block());
    let inner = d.el(outer, "div", block());
    let a = d.el(inner, "div", sized(40.0));
    let sp = spanner(&mut d, inner, 20.0);
    let b = d.el(inner, "div", sized(60.0));
    let t = d.layout();
    assert_eq!(xy(&t, a), (0.0, 0.0));
    assert_eq!(get(&t, a).dimensions.content.width, 200.0);
    let s = get(&t, sp).dimensions.border_box();
    assert_eq!((s.x, s.y, s.width, s.height), (0.0, 40.0, 420.0, 20.0));
    assert_eq!(xy(&t, b), (0.0, 60.0));
    assert_eq!(get(&t, b).dimensions.content.width, 200.0);
    assert_eq!(get(&t, c).dimensions.content.height, 120.0);
    // Each ancestor is split into two fragments around the spanner.
    for node in [outer, inner] {
        let f = frags(&t, node);
        assert_eq!(f.len(), 2, "{node:?}");
        assert_eq!(
            f.iter().map(|r| r.y).collect::<Vec<_>>(),
            vec![0.0, 60.0],
            "{node:?}"
        );
    }
}

#[test]
fn nested_spanners_split_each_segment_and_balance_them() {
    let mut d = Doc::new();
    let (_, body) = d.html_body();
    let c = container(&mut d, body, |s| s.column_count = Some(2));
    let wrap = d.el(c, "div", block());
    let mut before = Vec::new();
    for _ in 0..4 {
        before.push(d.el(wrap, "div", sized(50.0)));
    }
    let sp = spanner(&mut d, wrap, 10.0);
    let after = d.el(wrap, "div", sized(40.0));
    let t = d.layout();
    // Four 50px blocks balance over the two columns of the first segment (100px tall).
    for (i, k) in before.iter().enumerate() {
        assert_eq!(xy(&t, *k), ((i / 2) as f32 * 220.0, (i % 2) as f32 * 50.0));
    }
    let s = get(&t, sp).dimensions.border_box();
    assert_eq!((s.x, s.y, s.width), (0.0, 100.0, 420.0));
    assert_eq!(xy(&t, after), (0.0, 110.0));
    assert_eq!(get(&t, c).dimensions.content.height, 150.0);
}

#[test]
fn a_spanner_inside_a_float_is_promoted() {
    let mut d = Doc::new();
    let (_, body) = d.html_body();
    let c = container(&mut d, body, |s| s.column_count = Some(2));
    let fl = d.el(
        c,
        "div",
        ComputedStyle {
            float: lode_css::Float::Left,
            width: LPA::Px(100.0),
            ..block()
        },
    );
    let a = d.el(fl, "div", sized(50.0));
    let sp = spanner(&mut d, fl, 30.0);
    let b = d.el(fl, "div", sized(50.0));
    let tail = d.el(c, "div", sized(20.0));
    let t = d.layout();
    let s = get(&t, sp).dimensions.border_box();
    assert_eq!((s.x, s.y, s.width, s.height), (0.0, 50.0, 420.0, 30.0));
    // The float is split around the spanner: its fragment with `a` is in the first segment
    // and its fragment with `b` starts below the spanner.
    let f = frags(&t, fl);
    assert_eq!(
        f.iter()
            .map(|r| (r.y, r.width, r.height))
            .collect::<Vec<_>>(),
        vec![(0.0, 100.0, 50.0), (80.0, 100.0, 50.0)]
    );
    assert_eq!(xy(&t, a), (0.0, 0.0));
    assert_eq!(xy(&t, b), (0.0, 80.0));
    // The block after the float is after the spanner too, in the second segment.
    assert_eq!(xy(&t, tail), (0.0, 80.0));
    assert_eq!(get(&t, c).dimensions.content.height, 130.0);
}

#[test]
fn nested_spanners_share_the_container_cap() {
    let mut d = Doc::new();
    let (_, body) = d.html_body();
    let c = container(&mut d, body, |s| s.column_count = Some(2));
    let wrap = d.el(c, "div", block());
    let first = spanner(&mut d, wrap, 1.0);
    for _ in 1..crate::multicol::MAX_SPANNERS {
        spanner(&mut d, wrap, 1.0);
    }
    let beyond = spanner(&mut d, wrap, 1.0);
    let t = d.layout();
    assert_eq!(get(&t, first).dimensions.border_box().width, 420.0);
    assert_eq!(
        xy(&t, beyond).1,
        crate::multicol::MAX_SPANNERS as f32,
        "the 65th spanner comes after the 64 promoted ones"
    );
    assert_eq!(
        get(&t, beyond).dimensions.border_box().width,
        200.0,
        "the spanner past the cap stays in a column"
    );
}

#[test]
fn nested_spanners_beyond_the_cap_with_direct_spanners_stay_in_place() {
    let mut d = Doc::new();
    let (_, body) = d.html_body();
    let c = container(&mut d, body, |s| s.column_count = Some(2));
    let direct = spanner(&mut d, c, 5.0);
    let wrap = d.el(c, "div", block());
    let mut nested = Vec::new();
    for _ in 0..crate::multicol::MAX_SPANNERS {
        nested.push(spanner(&mut d, wrap, 1.0));
    }
    let t = d.layout();
    assert_eq!(get(&t, direct).dimensions.border_box().width, 420.0);
    // The first 63 nested spanners are promoted; the last stays in its wrapper in a column.
    assert_eq!(get(&t, nested[62]).dimensions.border_box().width, 420.0);
    assert_eq!(get(&t, nested[63]).dimensions.border_box().width, 200.0);
}

#[test]
fn a_split_nested_wrapper_slices_its_edges() {
    let mut d = Doc::new();
    let (_, body) = d.html_body();
    let c = container(&mut d, body, |s| s.column_count = Some(2));
    let wrap = d.el(
        c,
        "div",
        ComputedStyle {
            padding: Edges {
                top: LP::Px(10.0),
                right: LP::Px(0.0),
                bottom: LP::Px(20.0),
                left: LP::Px(0.0),
            },
            ..block()
        },
    );
    let a = d.el(wrap, "div", sized(50.0));
    let sp = spanner(&mut d, wrap, 30.0);
    let b = d.el(wrap, "div", sized(50.0));
    let t = d.layout();
    // The wrapper keeps its top padding above `a` and its bottom padding below `b`; the cut
    // sides next to the spanner lose their padding.
    assert_eq!(xy(&t, a), (0.0, 10.0));
    assert_eq!(xy(&t, sp), (0.0, 60.0));
    assert_eq!(xy(&t, b), (0.0, 90.0));
    assert_eq!(
        frags(&t, wrap)
            .iter()
            .map(|r| (r.y, r.height))
            .collect::<Vec<_>>(),
        vec![(0.0, 60.0), (90.0, 70.0)]
    );
    assert_eq!(get(&t, c).dimensions.content.height, 160.0);

    // Content only after the spanner: the top padding stays above the spanner in an empty
    // first fragment, and the content fragment below loses its cut top padding.
    let mut d = Doc::new();
    let (_, body) = d.html_body();
    let c = container(&mut d, body, |s| s.column_count = Some(2));
    let wrap = d.el(
        c,
        "div",
        ComputedStyle {
            padding: Edges {
                top: LP::Px(10.0),
                right: LP::Px(0.0),
                bottom: LP::Px(20.0),
                left: LP::Px(0.0),
            },
            ..block()
        },
    );
    let sp = spanner(&mut d, wrap, 30.0);
    let b = d.el(wrap, "div", sized(50.0));
    let t = d.layout();
    assert_eq!(xy(&t, sp), (0.0, 10.0));
    assert_eq!(xy(&t, b), (0.0, 40.0));
    assert_eq!(
        frags(&t, wrap)
            .iter()
            .map(|r| (r.y, r.height))
            .collect::<Vec<_>>(),
        vec![(0.0, 10.0), (40.0, 70.0)]
    );
    assert_eq!(get(&t, c).dimensions.content.height, 110.0);
}

#[test]
fn deeply_nested_spanners_promote_without_panicking() {
    let mut d = Doc::new();
    let (_, body) = d.html_body();
    let c = container(&mut d, body, |s| s.column_count = Some(2));
    let mut parent = c;
    for _ in 0..crate::multicol::MAX_FRAG_DEPTH {
        parent = d.el(parent, "div", block());
    }
    let a = d.el(parent, "div", sized(50.0));
    let sp = spanner(&mut d, parent, 20.0);
    let b = d.el(parent, "div", sized(50.0));
    let t = d.layout();
    assert_eq!(xy(&t, a), (0.0, 0.0));
    assert_eq!(xy(&t, sp), (0.0, 50.0));
    assert_eq!(get(&t, sp).dimensions.border_box().width, 420.0);
    assert_eq!(xy(&t, b), (0.0, 70.0));
    assert_eq!(get(&t, c).dimensions.content.height, 120.0);
}

#[test]
fn spanners_beyond_the_cap_act_as_none() {
    let mut d = Doc::new();
    let (_, body) = d.html_body();
    let c = container(&mut d, body, |s| s.column_count = Some(2));
    let mut all = Vec::new();
    for _ in 0..crate::multicol::MAX_SPANNERS + 1 {
        all.push(spanner(&mut d, c, 1.0));
    }
    let t = d.layout();
    let w = |i: usize| get(&t, all[i]).dimensions.border_box().width;
    assert_eq!(w(crate::multicol::MAX_SPANNERS - 1), 420.0);
    assert_eq!(
        w(crate::multicol::MAX_SPANNERS),
        200.0,
        "the 65th is a normal box"
    );
}

/// A block of height `h` with the given `break-before` and `break-after`.
fn broken(
    d: &mut Doc,
    parent: NodeId,
    h: f32,
    before: BreakBetween,
    after: BreakBetween,
) -> NodeId {
    d.el(
        parent,
        "div",
        ComputedStyle {
            break_before: before,
            break_after: after,
            ..sized(h)
        },
    )
}

#[test]
fn break_before_column_starts_the_box_in_the_next_column() {
    let mut d = Doc::new();
    let (_, body) = d.html_body();
    let c = container(&mut d, body, |s| s.column_count = Some(2));
    let mut kids = Vec::new();
    for i in 0..6 {
        let before = if i == 2 {
            BreakBetween::Column
        } else {
            BreakBetween::Auto
        };
        kids.push(broken(&mut d, c, 50.0, before, BreakBetween::Auto));
    }
    let t = d.layout();
    // Without the break the six blocks would balance 3 + 3 at 150px; the forced break before
    // the third puts two blocks in column 0 and four in column 1 (200px tall).
    for (i, k) in kids.iter().enumerate().take(2) {
        assert_eq!(xy(&t, *k), (0.0, i as f32 * 50.0), "{i}");
    }
    for (i, k) in kids.iter().enumerate().skip(2) {
        assert_eq!(xy(&t, *k), (220.0, (i - 2) as f32 * 50.0), "{i}");
    }
    assert_eq!(get(&t, c).dimensions.content.height, 200.0);
    assert_eq!(column_boxes(&t, c).len(), 2);
}

#[test]
fn break_after_column_starts_the_next_box_in_the_next_column() {
    let mut d = Doc::new();
    let (_, body) = d.html_body();
    let c = container(&mut d, body, |s| s.column_count = Some(2));
    let a = broken(&mut d, c, 50.0, BreakBetween::Auto, BreakBetween::Column);
    let b = broken(&mut d, c, 50.0, BreakBetween::Auto, BreakBetween::Auto);
    let c2 = broken(&mut d, c, 50.0, BreakBetween::Auto, BreakBetween::Auto);
    let e = broken(&mut d, c, 50.0, BreakBetween::Auto, BreakBetween::Auto);
    let t = d.layout();
    // Break after the first block: one before in column 0, three after in column 1 (150px).
    assert_eq!(xy(&t, a), (0.0, 0.0));
    assert_eq!(xy(&t, b), (220.0, 0.0));
    assert_eq!(xy(&t, c2), (220.0, 50.0));
    assert_eq!(xy(&t, e), (220.0, 100.0));
    assert_eq!(get(&t, c).dimensions.content.height, 150.0);
}

#[test]
fn break_before_column_balances_the_remaining_columns() {
    let mut d = Doc::new();
    let (_, body) = d.html_body();
    let c = container(&mut d, body, |s| s.column_count = Some(3));
    let first = blocks(&mut d, c, 1, 40.0);
    let b = broken(&mut d, c, 40.0, BreakBetween::Column, BreakBetween::Auto);
    let more = blocks(&mut d, c, 3, 40.0);
    let t = d.layout();
    // A 40px block alone in column 0; the four 40px blocks after the break balance over
    // columns 1 and 2 at 80px.
    let stride = 380.0 / 3.0 + 20.0;
    assert!(approx(xy(&t, first[0]).0, 0.0));
    assert!(approx(xy(&t, first[0]).1, 0.0));
    assert!(approx(xy(&t, b).0, stride));
    assert!(approx(xy(&t, b).1, 0.0));
    assert!(approx(xy(&t, more[0]).0, stride));
    assert!(approx(xy(&t, more[0]).1, 40.0));
    assert!(approx(xy(&t, more[1]).0, 2.0 * stride));
    assert!(approx(xy(&t, more[1]).1, 0.0));
    assert!(approx(xy(&t, more[2]).0, 2.0 * stride));
    assert!(approx(xy(&t, more[2]).1, 40.0));
    assert_eq!(get(&t, c).dimensions.content.height, 80.0);
}

#[test]
fn a_forced_break_grows_the_other_column_and_overflows_beyond_column_count() {
    let mut d = Doc::new();
    let (_, body) = d.html_body();
    let c = container(&mut d, body, |s| s.column_count = Some(2));
    let a = broken(&mut d, c, 50.0, BreakBetween::Auto, BreakBetween::Auto);
    let b = broken(&mut d, c, 50.0, BreakBetween::Column, BreakBetween::Auto);
    let more = blocks(&mut d, c, 3, 50.0);
    let t = d.layout();
    // One block before the break in column 0; the four blocks after need a 200px column 1.
    assert_eq!(xy(&t, a), (0.0, 0.0));
    assert_eq!(xy(&t, b), (220.0, 0.0));
    for (i, k) in more.iter().enumerate() {
        assert_eq!(xy(&t, *k), (220.0, 50.0 + i as f32 * 50.0), "{i}");
    }
    assert_eq!(get(&t, c).dimensions.content.height, 200.0);

    // A forced break before each of the second and third blocks creates a third (overflow)
    // column past the two columns of `column-count`.
    let mut d = Doc::new();
    let (_, body) = d.html_body();
    let c = container(&mut d, body, |s| s.column_count = Some(2));
    let a = blocks(&mut d, c, 1, 50.0);
    let b = broken(&mut d, c, 50.0, BreakBetween::Column, BreakBetween::Auto);
    let e = broken(&mut d, c, 50.0, BreakBetween::Column, BreakBetween::Auto);
    let t = d.layout();
    assert_eq!(xy(&t, a[0]), (0.0, 0.0));
    assert_eq!(xy(&t, b), (220.0, 0.0));
    assert_eq!(xy(&t, e), (440.0, 0.0));
    assert_eq!(get(&t, c).dimensions.content.height, 50.0);
    assert_eq!(column_boxes(&t, c).len(), 3);
}

#[test]
fn a_forced_break_at_the_start_or_end_is_ignored() {
    let mut d = Doc::new();
    let (_, body) = d.html_body();
    let c = container(&mut d, body, |s| s.column_count = Some(2));
    let first = broken(&mut d, c, 50.0, BreakBetween::Column, BreakBetween::Auto);
    let last = broken(&mut d, c, 50.0, BreakBetween::Auto, BreakBetween::Column);
    let t = d.layout();
    // No empty first or last column: the two blocks balance one per column as usual.
    assert_eq!(xy(&t, first), (0.0, 0.0));
    assert_eq!(xy(&t, last), (220.0, 0.0));
    assert_eq!(get(&t, c).dimensions.content.height, 50.0);
    assert_eq!(column_boxes(&t, c).len(), 2);
}

#[test]
fn forced_break_with_auto_fill_and_a_fixed_height() {
    let mut d = Doc::new();
    let (_, body) = d.html_body();
    let c = container(&mut d, body, |s| {
        s.column_count = Some(2);
        s.height = LPA::Px(100.0);
        s.column_fill = ColumnFill::Auto;
    });
    let a = broken(&mut d, c, 40.0, BreakBetween::Auto, BreakBetween::Auto);
    let b = broken(&mut d, c, 40.0, BreakBetween::Column, BreakBetween::Auto);
    let e = broken(&mut d, c, 40.0, BreakBetween::Auto, BreakBetween::Auto);
    let t = d.layout();
    // Column 0 would hold two 40px blocks, but the forced break moves the second to column 1.
    assert_eq!(xy(&t, a), (0.0, 0.0));
    assert_eq!(xy(&t, b), (220.0, 0.0));
    assert_eq!(xy(&t, e), (220.0, 40.0));
    assert_eq!(get(&t, c).dimensions.content.height, 100.0);

    // The forced break is honoured even when the content before it overflows the height.
    let mut d = Doc::new();
    let (_, body) = d.html_body();
    let c = container(&mut d, body, |s| {
        s.column_count = Some(2);
        s.height = LPA::Px(100.0);
        s.column_fill = ColumnFill::Auto;
    });
    let tall = d.el(c, "div", sized(120.0));
    let b = broken(&mut d, c, 30.0, BreakBetween::Column, BreakBetween::Auto);
    let t = d.layout();
    assert_eq!(xy(&t, tall), (0.0, 0.0));
    assert_eq!(xy(&t, b), (220.0, 0.0));
    assert_eq!(get(&t, c).dimensions.content.height, 100.0);
}

#[test]
fn a_forced_break_splits_a_nested_block() {
    let mut d = Doc::new();
    let (_, body) = d.html_body();
    let c = container(&mut d, body, |s| s.column_count = Some(2));
    let wrap = d.el(c, "div", block());
    let a = d.el(wrap, "div", sized(50.0));
    let b = broken(&mut d, wrap, 50.0, BreakBetween::Column, BreakBetween::Auto);
    let e = d.el(wrap, "div", sized(50.0));
    let t = d.layout();
    // The wrapper continues in column 1: the block before the break in column 0, the two
    // after it in column 1.
    assert_eq!(xy(&t, a), (0.0, 0.0));
    assert_eq!(xy(&t, b), (220.0, 0.0));
    assert_eq!(xy(&t, e), (220.0, 50.0));
    assert_eq!(frags(&t, wrap).len(), 2);
    assert_eq!(get(&t, c).dimensions.content.height, 100.0);
}

#[test]
fn break_before_always_forces_a_column_and_page_breaks_have_no_effect() {
    let mut d = Doc::new();
    let (_, body) = d.html_body();
    let c = container(&mut d, body, |s| s.column_count = Some(2));
    let a = blocks(&mut d, c, 2, 50.0);
    let b = broken(&mut d, c, 50.0, BreakBetween::Always, BreakBetween::Auto);
    let e = broken(&mut d, c, 50.0, BreakBetween::Always, BreakBetween::Auto);
    let t = d.layout();
    // `always` forces a column break before each: blocks 0 and 1 share column 0, then one per
    // column (four columns, two of them overflow columns).
    assert_eq!(xy(&t, a[0]), (0.0, 0.0));
    assert_eq!(xy(&t, a[1]), (0.0, 50.0));
    assert_eq!(xy(&t, b), (220.0, 0.0));
    assert_eq!(xy(&t, e), (440.0, 0.0));
    assert_eq!(get(&t, c).dimensions.content.height, 100.0);

    // A page break has no effect on screen: the four blocks balance two per column.
    let mut d = Doc::new();
    let (_, body) = d.html_body();
    let c = container(&mut d, body, |s| s.column_count = Some(2));
    let a = broken(&mut d, c, 50.0, BreakBetween::Auto, BreakBetween::Auto);
    let b = broken(&mut d, c, 50.0, BreakBetween::Page, BreakBetween::Auto);
    let c2 = blocks(&mut d, c, 2, 50.0);
    let t = d.layout();
    assert_eq!(xy(&t, a), (0.0, 0.0));
    assert_eq!(xy(&t, b), (0.0, 50.0));
    assert_eq!(xy(&t, c2[0]), (220.0, 0.0));
    assert_eq!(xy(&t, c2[1]), (220.0, 50.0));
    assert_eq!(get(&t, c).dimensions.content.height, 100.0);
}

#[test]
fn a_zero_height_trailing_forced_break_is_ignored() {
    let mut d = Doc::new();
    let (_, body) = d.html_body();
    let c = container(&mut d, body, |s| {
        s.column_count = Some(2);
        s.height = LPA::Px(100.0);
        s.column_fill = ColumnFill::Auto;
    });
    let a = blocks(&mut d, c, 2, 50.0);
    let z = broken(&mut d, c, 0.0, BreakBetween::Column, BreakBetween::Auto);
    let t = d.layout();
    // The zero-height last box is at the end of the content, so its forced break is ignored:
    // the two 50px blocks sit in one column and no empty trailing column is made.
    assert_eq!(xy(&t, a[0]), (0.0, 0.0));
    assert_eq!(xy(&t, a[1]), (0.0, 50.0));
    assert_eq!(xy(&t, z), (0.0, 100.0));
    assert_eq!(get(&t, c).dimensions.content.height, 100.0);
    assert_eq!(column_boxes(&t, c).len(), 1);
}

#[test]
fn forced_breaks_beyond_the_column_cap_stay_bounded() {
    let mut d = Doc::new();
    let (_, body) = d.html_body();
    let c = container(&mut d, body, |s| {
        s.column_count = Some(2);
        s.column_gap = Gap::Size(LP::Px(0.0));
    });
    let n = crate::multicol::MAX_COLUMNS + 200;
    for _ in 0..n {
        broken(&mut d, c, 1.0, BreakBetween::Column, BreakBetween::Auto);
    }
    let t = d.layout();
    let h = get(&t, c).dimensions.content.height;
    assert!(h.is_finite());
    let cols = column_boxes(&t, c).len();
    assert!((1..=crate::multicol::MAX_COLUMNS).contains(&cols), "{cols}");
}

/// A block with the given `break-inside`.
fn unbreakable(d: &mut Doc, parent: NodeId, inside: BreakInside) -> NodeId {
    d.el(
        parent,
        "div",
        ComputedStyle {
            break_inside: inside,
            ..block()
        },
    )
}

#[test]
fn avoid_before_and_after_move_the_box_to_the_next_column() {
    for v in [BreakBetween::Avoid, BreakBetween::AvoidColumn] {
        // Fixed height 55, `column-fill: auto`: all three blocks fit in one column, but the
        // avoided opportunity before the third is skipped: the second and third move together
        // to column 1 instead of breaking before the third.
        let mut d = Doc::new();
        let (_, body) = d.html_body();
        let c = container(&mut d, body, |s| {
            s.column_count = Some(2);
            s.height = LPA::Px(55.0);
            s.column_fill = ColumnFill::Auto;
        });
        let a = broken(&mut d, c, 30.0, BreakBetween::Auto, BreakBetween::Auto);
        let x = broken(&mut d, c, 20.0, BreakBetween::Auto, BreakBetween::Auto);
        let b = broken(&mut d, c, 20.0, v, BreakBetween::Auto);
        let t = d.layout();
        assert_eq!(xy(&t, a), (0.0, 0.0), "{v:?}");
        assert_eq!(xy(&t, x), (220.0, 0.0), "{v:?}");
        assert_eq!(xy(&t, b), (220.0, 20.0), "{v:?}");
        assert_eq!(get(&t, c).dimensions.content.height, 55.0);
        assert_eq!(column_boxes(&t, c).len(), 2);

        // `break-after` avoid on the second block has the same effect.
        let mut d = Doc::new();
        let (_, body) = d.html_body();
        let c = container(&mut d, body, |s| {
            s.column_count = Some(2);
            s.height = LPA::Px(55.0);
            s.column_fill = ColumnFill::Auto;
        });
        let a = broken(&mut d, c, 30.0, BreakBetween::Auto, BreakBetween::Auto);
        let x = broken(&mut d, c, 20.0, BreakBetween::Auto, v);
        let b = broken(&mut d, c, 20.0, BreakBetween::Auto, BreakBetween::Auto);
        let t = d.layout();
        assert_eq!(xy(&t, a), (0.0, 0.0), "{v:?}");
        assert_eq!(xy(&t, x), (220.0, 0.0), "{v:?}");
        assert_eq!(xy(&t, b), (220.0, 20.0), "{v:?}");
        assert_eq!(get(&t, c).dimensions.content.height, 55.0);
        assert_eq!(column_boxes(&t, c).len(), 2);
    }
}

#[test]
fn avoid_before_in_balanced_columns_keeps_the_box_with_its_predecessor() {
    for v in [BreakBetween::Avoid, BreakBetween::AvoidColumn] {
        let mut d = Doc::new();
        let (_, body) = d.html_body();
        let c = container(&mut d, body, |s| s.column_count = Some(2));
        let a = broken(&mut d, c, 20.0, BreakBetween::Auto, BreakBetween::Auto);
        let x = broken(&mut d, c, 20.0, BreakBetween::Auto, BreakBetween::Auto);
        let b = broken(&mut d, c, 20.0, v, BreakBetween::Auto);
        let t = d.layout();
        // Three 20px blocks balanced over two columns: without avoid the break would be
        // before the third (two in column 0); avoiding it breaks before the second instead.
        assert_eq!(xy(&t, a), (0.0, 0.0), "{v:?}");
        assert_eq!(xy(&t, x), (220.0, 0.0), "{v:?}");
        assert_eq!(xy(&t, b), (220.0, 20.0), "{v:?}");
        assert_eq!(get(&t, c).dimensions.content.height, 40.0);
        assert_eq!(column_boxes(&t, c).len(), 2);
    }
}

#[test]
fn break_inside_avoid_moves_the_box_to_the_next_column() {
    for v in [BreakInside::Avoid, BreakInside::AvoidColumn] {
        let mut d = Doc::new();
        let (_, body) = d.html_body();
        let c = container(&mut d, body, |s| s.column_count = Some(2));
        let a = blocks(&mut d, c, 1, 20.0);
        let wrap = unbreakable(&mut d, c, v);
        let inner = blocks(&mut d, wrap, 2, 20.0);
        let z = blocks(&mut d, c, 1, 20.0);
        let t = d.layout();
        // The wrapper fits whole in a column, so the 60px balance moves it (with its
        // predecessor) to column 0 and the last block to column 1 rather than cutting it.
        assert_eq!(xy(&t, a[0]), (0.0, 0.0), "{v:?}");
        assert_eq!(xy(&t, inner[0]), (0.0, 20.0), "{v:?}");
        assert_eq!(xy(&t, inner[1]), (0.0, 40.0), "{v:?}");
        assert_eq!(xy(&t, z[0]), (220.0, 0.0), "{v:?}");
        assert_eq!(frags(&t, wrap).len(), 1, "{v:?}");
        assert_eq!(get(&t, c).dimensions.content.height, 60.0);
        assert_eq!(column_boxes(&t, c).len(), 2);
    }
}

#[test]
fn a_taller_avoided_break_inside_box_is_still_cut() {
    for v in [BreakInside::Avoid, BreakInside::AvoidColumn] {
        let mut d = Doc::new();
        let (_, body) = d.html_body();
        let c = container(&mut d, body, |s| {
            s.column_count = Some(2);
            s.height = LPA::Px(100.0);
            s.column_fill = ColumnFill::Auto;
        });
        let wrap = unbreakable(&mut d, c, v);
        let inner = blocks(&mut d, wrap, 2, 60.0);
        let t = d.layout();
        // The box is taller than a column, so avoid cannot be honoured: it is cut at 60px.
        assert_eq!(frags(&t, wrap).len(), 2, "{v:?}");
        assert_eq!(xy(&t, inner[0]), (0.0, 0.0), "{v:?}");
        assert_eq!(xy(&t, inner[1]), (220.0, 0.0), "{v:?}");
        assert_eq!(get(&t, c).dimensions.content.height, 100.0);
        assert_eq!(column_boxes(&t, c).len(), 2);
    }
}

#[test]
fn a_forced_break_wins_over_avoid() {
    let mut d = Doc::new();
    let (_, body) = d.html_body();
    let c = container(&mut d, body, |s| {
        s.column_count = Some(2);
        s.height = LPA::Px(55.0);
        s.column_fill = ColumnFill::Auto;
    });
    let a = broken(&mut d, c, 30.0, BreakBetween::Auto, BreakBetween::Auto);
    let x = broken(&mut d, c, 20.0, BreakBetween::Auto, BreakBetween::Avoid);
    let b = broken(&mut d, c, 20.0, BreakBetween::Column, BreakBetween::Auto);
    let t = d.layout();
    // `break-after: avoid` on the second block conflicts with `break-before: column` on the
    // third: the forced break is taken.
    assert_eq!(xy(&t, a), (0.0, 0.0));
    assert_eq!(xy(&t, x), (0.0, 30.0));
    assert_eq!(xy(&t, b), (220.0, 0.0));
    assert_eq!(get(&t, c).dimensions.content.height, 55.0);
}

#[test]
fn avoid_after_in_a_nested_subtree_applies_to_the_next_sibling() {
    let mut d = Doc::new();
    let (_, body) = d.html_body();
    let c = container(&mut d, body, |s| {
        s.column_count = Some(2);
        s.height = LPA::Px(55.0);
        s.column_fill = ColumnFill::Auto;
    });
    let wrap = d.el(c, "div", block());
    let a = d.el(wrap, "div", sized(30.0));
    let x = broken(&mut d, wrap, 20.0, BreakBetween::Auto, BreakBetween::Avoid);
    let b = broken(&mut d, c, 20.0, BreakBetween::Auto, BreakBetween::Auto);
    let t = d.layout();
    // The wrapper's last child has `break-after: avoid`, so the break before the next
    // sibling outside the wrapper is avoided too.
    assert_eq!(xy(&t, a), (0.0, 0.0));
    assert_eq!(xy(&t, x), (220.0, 0.0));
    assert_eq!(xy(&t, b), (220.0, 20.0));
    assert_eq!(frags(&t, wrap).len(), 2);
    assert_eq!(get(&t, c).dimensions.content.height, 55.0);
}

#[test]
fn avoid_page_and_region_do_not_avoid_column_breaks() {
    for v in [
        BreakBetween::AvoidPage,
        BreakBetween::AvoidRegion,
        BreakBetween::Page,
        BreakBetween::Region,
    ] {
        let mut d = Doc::new();
        let (_, body) = d.html_body();
        let c = container(&mut d, body, |s| {
            s.column_count = Some(2);
            s.height = LPA::Px(55.0);
            s.column_fill = ColumnFill::Auto;
        });
        let a = broken(&mut d, c, 30.0, BreakBetween::Auto, BreakBetween::Auto);
        let x = broken(&mut d, c, 20.0, BreakBetween::Auto, BreakBetween::Auto);
        let b = broken(&mut d, c, 20.0, v, BreakBetween::Auto);
        let t = d.layout();
        assert_eq!(xy(&t, a), (0.0, 0.0), "{v:?}");
        assert_eq!(xy(&t, x), (0.0, 30.0), "{v:?}");
        assert_eq!(xy(&t, b), (220.0, 0.0), "{v:?}");
    }
    for v in [
        BreakInside::AvoidPage,
        BreakInside::AvoidRegion,
        BreakInside::Auto,
    ] {
        let mut d = Doc::new();
        let (_, body) = d.html_body();
        let c = container(&mut d, body, |s| s.column_count = Some(2));
        let a = blocks(&mut d, c, 1, 20.0);
        let wrap = unbreakable(&mut d, c, v);
        let inner = blocks(&mut d, wrap, 2, 20.0);
        let z = blocks(&mut d, c, 1, 20.0);
        let t = d.layout();
        // Not a column avoidance: the box is cut inside at the 40px balance.
        assert_eq!(frags(&t, wrap).len(), 2, "{v:?}");
        assert_eq!(xy(&t, a[0]), (0.0, 0.0), "{v:?}");
        assert_eq!(xy(&t, inner[0]), (0.0, 20.0), "{v:?}");
        assert_eq!(xy(&t, inner[1]), (220.0, 0.0), "{v:?}");
        assert_eq!(xy(&t, z[0]), (220.0, 20.0), "{v:?}");
        assert_eq!(get(&t, c).dimensions.content.height, 40.0);
    }
}

#[test]
fn break_inside_avoid_keeps_a_text_block_whole_in_balanced_columns() {
    for v in [BreakInside::Avoid, BreakInside::AvoidColumn] {
        let mut d = Doc::new();
        let (_, body) = d.html_body();
        let c = container(&mut d, body, |s| {
            s.column_count = Some(2);
            s.width = LPA::Px(200.0);
            s.column_gap = Gap::Size(LP::Px(0.0));
        });
        let p = unbreakable(&mut d, c, v);
        let words = "wwww ".repeat(12);
        d.text(p, &words);
        let t = d.layout();
        // The block is six 19.2px lines tall (115.2px). Avoid keeps it in one column;
        // without avoid the balance would cut it between lines into two 57.6px columns.
        assert_eq!(frags(&t, p).len(), 1, "{v:?}");
        let cols = column_boxes(&t, c);
        assert_eq!(cols.len(), 1, "{v:?}");
        assert_eq!(get(&t, p).lines.len(), 6, "{v:?}");
        assert!(approx(get(&t, c).dimensions.content.height, 6.0 * 19.2));
        assert!(approx(cols[0].dimensions.content.x, 0.0));
    }
}

/// The line counts of the fragments of `node`, in tree order.
fn line_counts(b: &LayoutBox, node: NodeId, out: &mut Vec<usize>) {
    if b.node == Some(node) {
        out.push(b.lines.len());
    }
    for c in &b.children {
        line_counts(c, node, out);
    }
}

/// A 60px-wide column filled sequentially to `height` with one paragraph of `words` words.
/// FakeText: a word is 40px wide, so each word is one line of 19.2px.
fn split_paragraph(
    height: f32,
    words: usize,
    f: impl FnOnce(&mut ComputedStyle),
) -> (LayoutTree, NodeId, NodeId) {
    let mut d = Doc::new();
    let (_, body) = d.html_body();
    let c = container(&mut d, body, |s| {
        s.width = LPA::Px(120.0);
        s.column_gap = Gap::Size(LP::Px(0.0));
        s.column_count = Some(2);
        s.height = LPA::Px(height);
        s.column_fill = ColumnFill::Auto;
    });
    let mut ps = block();
    f(&mut ps);
    let p = d.el(c, "p", ps);
    d.text(p, &"wwww ".repeat(words));
    (d.layout(), c, p)
}

#[test]
fn widows_keeps_enough_lines_at_the_top_of_the_next_column() {
    // Five lines, a column holds four: widows 2 breaks 3 + 2, widows 3 moves the break to 2 + 3.
    for (widows, want) in [(2u32, [3usize, 2]), (3, [2, 3])] {
        let (t, c, p) = split_paragraph(4.0 * 19.2, 5, |s| s.widows = widows);
        let mut counts = Vec::new();
        line_counts(t.root.as_ref().unwrap(), p, &mut counts);
        assert_eq!(counts, want, "widows {widows}");
        let fr = frags(&t, p);
        assert_eq!(fr.len(), 2, "widows {widows}");
        assert!(approx(fr[0].x, 0.0), "widows {widows}");
        assert!(approx(fr[1].x, 60.0), "widows {widows}");
        assert_eq!(get(&t, c).dimensions.content.height, 4.0 * 19.2);
        assert_eq!(column_boxes(&t, c).len(), 2);
    }
}

#[test]
fn orphans_moves_a_paragraph_whose_lines_do_not_fit_at_the_bottom() {
    // A 30px block leaves room for one 19.2px line in a 57.6px column; the paragraph has three
    // lines. orphans 1 cuts after the first line; orphans 3 moves the whole block.
    for (orphans, want) in [(1u32, vec![1usize, 2]), (3, vec![3])] {
        let mut d = Doc::new();
        let (_, body) = d.html_body();
        let c = container(&mut d, body, |s| {
            s.width = LPA::Px(120.0);
            s.column_gap = Gap::Size(LP::Px(0.0));
            s.column_count = Some(2);
            s.height = LPA::Px(3.0 * 19.2);
            s.column_fill = ColumnFill::Auto;
        });
        let lead = d.el(c, "div", sized(30.0));
        let p = d.el(c, "p", ComputedStyle { orphans, ..block() });
        d.text(p, &"wwww ".repeat(3));
        let t = d.layout();
        let mut counts = Vec::new();
        line_counts(t.root.as_ref().unwrap(), p, &mut counts);
        assert_eq!(counts, want, "orphans {orphans}");
        assert_eq!(xy(&t, lead), (0.0, 0.0), "orphans {orphans}");
        let fr = frags(&t, p);
        if orphans == 1 {
            assert!(approx(fr[0].x, 0.0));
            assert!(approx(fr[1].x, 60.0));
        } else {
            assert_eq!(fr.len(), 1);
            assert!(approx(fr[0].x, 60.0), "whole paragraph in the next column");
            assert!(approx(fr[0].y, 0.0), "whole paragraph at the top");
        }
    }
}

#[test]
fn orphans_and_widows_are_given_up_when_the_column_is_too_short() {
    // Two lines per column and a four-line paragraph with orphans 3 and widows 3: no break can
    // keep three lines on either side, so the paragraph is cut 2 + 2 anyway.
    let (t, c, p) = split_paragraph(2.0 * 19.2, 4, |s| {
        s.orphans = 3;
        s.widows = 3;
    });
    let mut counts = Vec::new();
    line_counts(t.root.as_ref().unwrap(), p, &mut counts);
    assert_eq!(counts, [2, 2]);
    let fr = frags(&t, p);
    assert_eq!(fr.len(), 2);
    assert!(approx(fr[0].x, 0.0));
    assert!(approx(fr[1].x, 60.0));
    assert_eq!(get(&t, c).dimensions.content.height, 2.0 * 19.2);
}

#[test]
fn columns_fragment_between_stacked_grid_and_flex_items() {
    for display in [Display::Grid, Display::Flex] {
        let mut d = Doc::new();
        let (_, body) = d.html_body();
        let c = container(&mut d, body, |s| s.column_count = Some(2));
        let mut s = block();
        s.display = display;
        s.flex_direction = lode_css::FlexDirection::Column;
        let inner = d.el(c, "div", s);
        let ids = blocks(&mut d, inner, 4, 50.);
        let t = d.layout();
        assert_eq!(frags(&t, inner).len(), 2, "{display:?}");
        assert_eq!(xy(&t, ids[0]).1, xy(&t, ids[2]).1);
        assert!(xy(&t, ids[2]).0 > xy(&t, ids[1]).0);
    }
}
