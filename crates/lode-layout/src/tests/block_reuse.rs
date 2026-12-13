use lode_css::{ComputedStyle, Display, SharedStyle};

use super::{Doc, FakeText, LPA, block, inline, layout_cached_at, uncached_at};
use crate::{
    LayoutCache,
    block_cache::{MAX_ENTRIES, MAX_TEXT},
};

fn compare(d: &Doc, cache: &LayoutCache, width: f32, hits: u64) {
    let before = cache.reused_blocks();
    let actual = layout_cached_at(d, width, cache);
    assert!(
        actual == uncached_at(d, width),
        "layout differs at {width}px"
    );
    assert_eq!(cache.reused_blocks() - before, hits);
}

#[test]
fn placement_and_text_style_must_still_match() {
    let mut d = Doc::new();
    let (_, body) = d.html_body();
    let first = d.el(body, "p", block());
    let text = d.text(first, "first");
    let last = d.el(body, "p", block());
    d.text(last, "last");
    let cache = LayoutCache::with_block_reuse();
    compare(&d, &cache, 200., 0);
    compare(&d, &cache, 200., 2);
    compare(&d, &cache, 201., 0);
    d.doc.set_text(text, "different");
    compare(&d, &cache, 201., 1);
    let mut large = block();
    large.font_size = 29.;
    d.styles.set(first, large);
    // The following block moved: it is laid out in its own frame, so it is reused at its new
    // position, bit for bit equal to a fresh layout there.
    compare(&d, &cache, 201., 1);
    compare(&d, &cache, 201., 2);
    let mut adjusted = block();
    adjusted.width = LPA::Px(123.);
    d.styles.set(last, adjusted);
    compare(&d, &cache, 201., 1);
}

#[test]
fn floats_mixed_inline_children_and_long_runs_use_full_layout() {
    let mut d = Doc::new();
    let (_, body) = d.html_body();
    let p = d.el(body, "p", block());
    d.text(p, "before ");
    let span = d.el(p, "span", inline());
    d.text(span, "inside");
    let p = d.el(body, "p", block());
    d.text(p, &"x".repeat(MAX_TEXT + 1));
    let mut floating = block();
    floating.float = lode_css::Float::Left;
    floating.width = LPA::Px(40.);
    floating.height = LPA::Px(80.);
    d.el(body, "div", floating);
    let p = d.el(body, "p", block());
    d.text(p, "next to a float");
    let cache = LayoutCache::with_block_reuse();
    compare(&d, &cache, 180., 0);
    compare(&d, &cache, 180., 0);
}

#[test]
fn bounded_entries_and_stale_blocks_leave_room_for_new_content() {
    let mut d = Doc::new();
    let (_, body) = d.html_body();
    let mut ids = Vec::new();
    for _ in 0..MAX_ENTRIES + 3 {
        let p = d.el(body, "p", block());
        d.text(p, "row");
        ids.push(p);
    }
    let cache = LayoutCache::with_block_reuse();
    compare(&d, &cache, 300., 0);
    let first = layout_cached_at(&d, 300., &cache);
    assert!(first == uncached_at(&d, 300.));
    assert!((1..=MAX_ENTRIES as u64).contains(&cache.reused_blocks()));
    for id in ids {
        d.doc.detach(id);
    }
    compare(&d, &cache, 300., 0);
    let p = d.el(body, "p", block());
    d.text(p, "new");
    compare(&d, &cache, 300., 0);
    compare(&d, &cache, 300., 1);
}

/// The block style and the text style the cache holds for block `id`, checked to be the current
/// allocations: the block's own style and a text style derived from `origin`'s.
fn holds_current(d: &Doc, cache: &LayoutCache, id: lode_dom::NodeId, origin: lode_dom::NodeId) {
    let blocks = cache.blocks.as_ref().unwrap().borrow();
    let (style, text_style) = blocks.styles(id).expect("an entry");
    assert!(SharedStyle::ptr_eq(style, d.styles.shared(id).unwrap()));
    let derived_from = text_style.origin().expect("a derived text style");
    assert!(SharedStyle::ptr_eq(
        derived_from,
        d.styles.shared(origin).unwrap()
    ));
}

#[test]
fn hits_on_equal_restyled_styles_hold_the_new_allocations() {
    let mut d = Doc::new();
    let (_, body) = d.html_body();
    let p = d.el(body, "p", block());
    d.text(p, "restyled but equal");
    let cache = LayoutCache::with_block_reuse();
    compare(&d, &cache, 200., 0);
    compare(&d, &cache, 200., 1);
    holds_current(&d, &cache, p, p);
    // A new allocation with equal fields: still a hit, and the entry lets go of the old one.
    d.styles.set(p, block());
    compare(&d, &cache, 200., 1);
    holds_current(&d, &cache, p, p);
}

#[test]
fn text_styles_derived_from_display_contents_are_held_only_when_simple() {
    let contents = || ComputedStyle {
        display: Display::Contents,
        ..inline()
    };
    let mut d = Doc::new();
    let (_, body) = d.html_body();
    let plain = d.el(body, "p", block());
    let plain_span = d.el(plain, "span", contents());
    d.text(plain_span, "through a plain span");
    // Not inherited, so the text style itself is simple, but the entry would hold the span's.
    let complex = d.el(body, "p", block());
    let complex_span = d.el(
        complex,
        "span",
        ComputedStyle {
            container_name: vec!["big".into()],
            ..contents()
        },
    );
    d.text(complex_span, "through a complex span");
    let cache = LayoutCache::with_block_reuse();
    compare(&d, &cache, 200., 0);
    compare(&d, &cache, 200., 1);
    holds_current(&d, &cache, plain, plain_span);
    assert!(
        cache
            .blocks
            .as_ref()
            .unwrap()
            .borrow()
            .styles(complex)
            .is_none()
    );
    d.styles.set(plain_span, contents());
    compare(&d, &cache, 200., 1);
    holds_current(&d, &cache, plain, plain_span);
}

fn find_mut(b: &mut crate::LayoutBox, node: lode_dom::NodeId) -> Option<&mut crate::LayoutBox> {
    if b.node == Some(node) {
        return Some(b);
    }
    b.children.iter_mut().find_map(|c| find_mut(c, node))
}

fn shared_lines(
    t: &crate::LayoutTree,
    node: lode_dom::NodeId,
) -> Option<std::sync::Arc<Vec<crate::LineBox>>> {
    let mut out = None;
    t.for_each_box(|b, _| {
        if b.node == Some(node) {
            out = b.lines.as_shared().cloned();
        }
    });
    out
}

#[test]
fn a_block_that_stays_put_shares_its_lines_and_a_moved_one_is_copied() {
    let mut d = Doc::new();
    let (_, body) = d.html_body();
    let first = d.el(body, "p", block());
    d.text(first, "words that stay where they are");
    let edited = d.el(body, "p", block());
    let text = d.text(edited, "one");
    let last = d.el(body, "p", block());
    d.text(last, "words that move up and down");
    let cache = LayoutCache::with_block_reuse();
    let mut previous = None;
    for i in 0..6 {
        // The edited block alternates between one line and several, so the last one moves on
        // every pass while the first stays put.
        let s = if i % 2 == 0 {
            "one"
        } else {
            "a b c d e f g h i j k l m n o p q r s t"
        };
        d.doc.set_text(text, s);
        // The tree as layout returns it (the test helpers convert it to absolute coordinates).
        let size = crate::Size {
            width: 60.,
            height: 600.,
        };
        let mut tree = crate::layout_with(&d.doc, &d.styles, &FakeText, size, Some(&cache));
        assert!(
            tree.clone().into_absolute() == uncached_at(&d, 60.),
            "layout differs in pass {i}"
        );
        let now = shared_lines(&tree, first);
        if i >= 2 {
            let (Some(now), Some(before)) = (&now, &previous) else {
                panic!("pass {i}: the lines of the block that stays put are not shared");
            };
            assert!(std::sync::Arc::ptr_eq(before, now));
        }
        previous = now;
        // A write to a tree (a selection, say) copies the shared lines: the cache keeps its own.
        let root = tree.root.as_mut().unwrap();
        for n in [first, last] {
            let b = find_mut(root, n).unwrap();
            b.lines[0].fragments[0].origin.x += 1000.;
        }
    }
}
