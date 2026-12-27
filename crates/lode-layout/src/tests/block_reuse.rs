use lode_css::{ComputedStyle, Display, SharedStyle};

use super::{Doc, FakeText, LP, LPA, block, inline, layout_cached_at, sized, uncached_at};
use crate::{
    LayoutCache,
    block_cache::{MAX_CONTAINER_TEXTS, MAX_ENTRIES, MAX_TEXT},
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
    let cache = LayoutCache::with_only_block_reuse();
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
    let cache = LayoutCache::with_only_block_reuse();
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
    let cache = LayoutCache::with_only_block_reuse();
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
    let cache = LayoutCache::with_only_block_reuse();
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
            container_name: vec!["big".into()].into(),
            ..contents()
        },
    );
    d.text(complex_span, "through a complex span");
    let cache = LayoutCache::with_only_block_reuse();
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
    let cache = LayoutCache::with_only_block_reuse();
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

// ---- Containers reused as a whole (see `block_cache::container`) ----

/// Lays `d` out with `cache` at `width`, checks it against an uncached layout and returns the
/// number of containers reused as a whole.
fn containers_reused(d: &Doc, cache: &LayoutCache, width: f32) -> u64 {
    let before = cache.reused_containers();
    let actual = layout_cached_at(d, width, cache);
    let expected = uncached_at(d, width);
    if actual != expected {
        panic!(
            "layout differs at {width}px:\n{:#?}\nexpected\n{:#?}",
            actual.root, expected.root
        );
    }
    cache.reused_containers() - before
}

fn with(f: impl FnOnce(&mut ComputedStyle)) -> ComputedStyle {
    let mut s = block();
    f(&mut s);
    s
}

/// `body > section > (div > p, p), section > p` with the given styles of the first section and
/// its div; returns (body, sections, the text nodes).
fn two_sections(
    d: &mut Doc,
    section: ComputedStyle,
    div: ComputedStyle,
) -> (
    lode_dom::NodeId,
    [lode_dom::NodeId; 2],
    Vec<lode_dom::NodeId>,
) {
    let (_, body) = d.html_body();
    let s1 = d.el(body, "section", section);
    let div = d.el(s1, "div", div);
    let p = d.el(div, "p", with(|s| s.margin = super::margins(7., 3.)));
    let t1 = d.text(p, "one two three four five six");
    let p = d.el(s1, "p", block());
    let t2 = d.text(p, "seven");
    let s2 = d.el(body, "section", block());
    let p = d.el(s2, "p", block());
    let t3 = d.text(p, "eight nine");
    (body, [s1, s2], vec![t1, t2, t3])
}

#[test]
fn unchanged_containers_are_reused_and_edited_ones_laid_out() {
    let mut d = Doc::new();
    let (_, [s1, _], texts) = two_sections(&mut d, block(), block());
    let cache = LayoutCache::with_only_block_reuse();
    assert_eq!(containers_reused(&d, &cache, 200.), 0);
    // The body, as a whole.
    assert_eq!(containers_reused(&d, &cache, 200.), 1);
    assert_eq!(cache.blocks.as_ref().unwrap().borrow().containers(), 4);
    // The second section changed: the first is reused, with its div.
    d.doc.set_text(texts[2], "ten");
    assert_eq!(containers_reused(&d, &cache, 200.), 1);
    // Same width and text, so the same geometry, but a new style deep inside the first section:
    // its div and the second section are reused.
    d.styles.set(
        d.doc.node(texts[1]).parent().unwrap(),
        with(|s| s.color = lode_css::Color::WHITE),
    );
    assert_eq!(containers_reused(&d, &cache, 200.), 2);
    // A text of the same length.
    d.doc.set_text(texts[0], "one two three four five sIx");
    assert_eq!(containers_reused(&d, &cache, 200.), 1);
    // Another width: nothing is where it was.
    assert_eq!(containers_reused(&d, &cache, 150.), 0);
    assert_eq!(containers_reused(&d, &cache, 150.), 1);
    // A restyle of the section itself.
    d.styles.set(s1, with(|s| s.padding.left = LP::Px(3.)));
    assert_eq!(containers_reused(&d, &cache, 150.), 1);
    // A block appended to the first section, after everything it held.
    let p = d.el(s1, "p", block());
    d.text(p, "appended");
    assert_eq!(containers_reused(&d, &cache, 150.), 2);
    assert_eq!(containers_reused(&d, &cache, 150.), 1);
}

#[test]
fn moved_containers_reuse_local_geometry_but_check_adjoining_margins() {
    let mut d = Doc::new();
    let (body, [s1, _], _) = two_sections(&mut d, block(), block());
    let cache = LayoutCache::with_only_block_reuse();
    containers_reused(&d, &cache, 200.);
    // An empty block before the sections: nothing moves, but every tree-order key does (copied
    // into the reused boxes). The body has another child now, so the sections are reused one by
    // one; then the body as a whole (an empty block is a text block laid out in place).
    let empty = d.doc.create_element("div", vec![]);
    d.doc.insert_before(body, empty, Some(s1)).unwrap();
    d.styles.set(empty, block());
    assert_eq!(containers_reused(&d, &cache, 200.), 2);
    assert_eq!(containers_reused(&d, &cache, 200.), 1);
    // Each new position reuses both sections, including positions never seen before.
    for height in [13., 0., 13., 14., 19.71, 23.125, 5801.17] {
        d.styles
            .set(empty, if height == 0. { block() } else { sized(height) });
        assert_eq!(containers_reused(&d, &cache, 200.), 2);
    }
    // A section moves to the end.
    d.doc.append_child(body, s1).unwrap();
    assert_eq!(containers_reused(&d, &cache, 200.), 1);
    assert_eq!(containers_reused(&d, &cache, 200.), 1);
}

#[test]
fn margins_collapsing_through_container_edges_are_inputs() {
    let mut d = Doc::new();
    let div = with(|s| s.margin = super::margins(5., 9.));
    let (body, [s1, s2], texts) = two_sections(&mut d, block(), div);
    // A block before the sections whose bottom margin collapses with the first section's top
    // margin, which collapses through the section and the div with the paragraph's.
    let before = d.doc.create_element("p", vec![]);
    d.doc.insert_before(body, before, Some(s1)).unwrap();
    d.styles
        .set(before, with(|s| s.margin = super::margins(0., 4.)));
    let cache = LayoutCache::with_only_block_reuse();
    containers_reused(&d, &cache, 200.);
    for bottom in [4., 6., 30., 6., -8., 0.] {
        // Same y for the first section, another incoming margin.
        d.styles
            .set(before, with(|s| s.margin = super::margins(0., bottom)));
        containers_reused(&d, &cache, 200.);
        d.doc
            .set_text(texts[2], if bottom > 5. { "x" } else { "y" });
        containers_reused(&d, &cache, 200.);
    }
    // The last margin of the first section collapses through its bottom with the second's top.
    d.styles
        .set(s2, with(|s| s.margin = super::margins(2., 0.)));
    containers_reused(&d, &cache, 200.);
    d.doc.set_text(texts[2], "z z z");
    assert_eq!(containers_reused(&d, &cache, 200.), 1);
    // Padding stops the collapse through the top of the first section.
    d.styles.set(s1, with(|s| s.padding.top = LP::Px(1.)));
    containers_reused(&d, &cache, 200.);
    // An empty container collapses through.
    d.styles.set(s1, block());
    d.styles
        .set(d.doc.node(texts[0]).parent().unwrap(), sized(0.));
    d.doc.set_text(texts[0], "");
    d.doc.set_text(texts[1], "");
    containers_reused(&d, &cache, 200.);
    d.doc.set_text(texts[2], "w");
    containers_reused(&d, &cache, 200.);
}

#[test]
fn floats_outside_and_inside_containers_are_not_reused_stale() {
    let mut d = Doc::new();
    let (body, [s1, s2], texts) = two_sections(&mut d, block(), block());
    // A float before the sections, hidden at first: the first section starts at the same y with
    // and without it.
    let float = d.doc.create_element("div", vec![]);
    d.doc.insert_before(body, float, Some(s1)).unwrap();
    d.styles.set(float, with(|s| s.display = Display::None));
    let cache = LayoutCache::with_only_block_reuse();
    containers_reused(&d, &cache, 200.);
    containers_reused(&d, &cache, 200.);
    let floating = |h: f32| {
        with(|s| {
            s.float = lode_css::Float::Left;
            s.width = LPA::Px(60.);
            s.height = LPA::Px(h);
        })
    };
    d.styles.set(float, floating(30.));
    containers_reused(&d, &cache, 200.);
    containers_reused(&d, &cache, 200.);
    // Clearance moves the second section below the float.
    d.styles.set(float, floating(300.));
    d.styles.set(s2, with(|s| s.clear = lode_css::Clear::Both));
    containers_reused(&d, &cache, 200.);
    containers_reused(&d, &cache, 200.);
    d.styles.set(float, with(|s| s.display = Display::None));
    d.styles.set(s2, block());
    containers_reused(&d, &cache, 200.);
    assert_eq!(containers_reused(&d, &cache, 200.), 1);
    // A float inside the first section reaches the text of the second.
    let p = d.doc.node(texts[1]).parent().unwrap();
    d.styles.set(p, floating(200.));
    containers_reused(&d, &cache, 200.);
    containers_reused(&d, &cache, 200.);
    d.doc
        .set_text(texts[2], "eight nine ten eleven twelve thirteen");
    containers_reused(&d, &cache, 200.);
    // A block formatting context keeps it inside.
    d.styles.set(s1, with(|s| s.display = Display::FlowRoot));
    containers_reused(&d, &cache, 200.);
    containers_reused(&d, &cache, 200.);
}

#[test]
fn percentages_direction_and_positioned_descendants() {
    let mut d = Doc::new();
    let section = with(|s| {
        s.width = LPA::Percent(50.);
        s.padding.left = LP::Percent(10.);
        s.height = LPA::Px(120.);
    });
    let div = with(|s| {
        s.height = LPA::Percent(50.);
        s.margin.left = LPA::Auto;
        s.width = LPA::Px(30.);
    });
    let (body, [s1, _], texts) = two_sections(&mut d, section, div);
    let cache = LayoutCache::with_only_block_reuse();
    for w in [200., 200., 260., 260., 200.] {
        containers_reused(&d, &cache, w);
    }
    // The direction of the containing block decides an over-constrained width; the section's
    // own style does not change.
    d.styles
        .set(body, with(|s| s.direction = lode_css::Direction::Rtl));
    containers_reused(&d, &cache, 200.);
    containers_reused(&d, &cache, 200.);
    d.styles.set(body, block());
    containers_reused(&d, &cache, 200.);
    // An absolutely positioned paragraph inside, with its containing block outside the section.
    let p = d.doc.node(texts[1]).parent().unwrap();
    d.styles
        .set(body, with(|s| s.position = lode_css::Position::Relative));
    d.styles.set(
        p,
        with(|s| {
            s.position = lode_css::Position::Absolute;
            s.inset.top = LPA::Px(5.);
        }),
    );
    containers_reused(&d, &cache, 200.);
    containers_reused(&d, &cache, 200.);
    d.doc.set_text(texts[2], "nine");
    containers_reused(&d, &cache, 200.);
    // A relatively positioned section is moved after it is reused.
    d.styles.set(p, block());
    d.styles.set(
        s1,
        with(|s| {
            s.position = lode_css::Position::Relative;
            s.inset.top = LPA::Px(4.);
        }),
    );
    containers_reused(&d, &cache, 200.);
    d.doc.set_text(texts[2], "ten");
    assert_eq!(containers_reused(&d, &cache, 200.), 1);
}

#[test]
fn nested_containers_are_reused_below_an_edited_ancestor() {
    let mut d = Doc::new();
    let (_, body) = d.html_body();
    let article = d.el(body, "article", block());
    let mut texts = vec![];
    for _ in 0..3 {
        let s = d.el(
            article,
            "section",
            with(|s| s.margin = super::margins(4., 4.)),
        );
        let div = d.el(s, "div", block());
        let p = d.el(div, "p", block());
        texts.push(d.text(p, "some words in a paragraph"));
    }
    let cache = LayoutCache::with_only_block_reuse();
    containers_reused(&d, &cache, 120.);
    assert_eq!(containers_reused(&d, &cache, 120.), 1);
    // The last section changed: the first two are reused, inside the article laid out again.
    d.doc.set_text(texts[2], "other words");
    assert_eq!(containers_reused(&d, &cache, 120.), 2);
    assert_eq!(containers_reused(&d, &cache, 120.), 1);
    // The first one grows: the others move and are reused whole.
    let hits = cache.reused_blocks();
    d.doc.set_text(
        texts[0],
        "some more words in a longer paragraph than before",
    );
    assert_eq!(containers_reused(&d, &cache, 120.), 2);
    assert_eq!(cache.reused_blocks() - hits, 2);
    // Back to where they were before.
    d.doc.set_text(texts[0], "some words in a paragraph");
    assert_eq!(containers_reused(&d, &cache, 120.), 2);
}

#[test]
fn a_container_is_not_reused_with_another_element_text_style_or_language() {
    let contents = || ComputedStyle {
        display: Display::Contents,
        ..inline()
    };
    let upper = || ComputedStyle {
        text_transform: lode_css::TextTransform::Uppercase,
        ..block()
    };
    let mut d = Doc::new();
    let (_, body) = d.html_body();
    let section = d.el(body, "section", block());
    let div = d.el(section, "div", block());
    let p = d.el(div, "p", block());
    let text = d.text(p, "moved into another element");
    let q = d.el(div, "p", block());
    let span = d.el(q, "span", contents());
    d.text(span, "through a span");
    let lang = d.el(div, "div", block());
    d.doc.set_attribute(lang, "lang", "en");
    let g = d.el(lang, "p", upper());
    d.text(g, "άλφα");
    let other = d.el(body, "p", block());
    let other_text = d.text(other, "other");
    let cache = LayoutCache::with_only_block_reuse();
    let edit = |d: &mut Doc, i: usize| d.doc.set_text(other_text, ["other", "x"][i % 2]);
    containers_reused(&d, &cache, 200.);
    edit(&mut d, 1);
    assert_eq!(containers_reused(&d, &cache, 200.), 1);
    // The same text node, now in a new element with an equal style at the same place.
    let p2 = d.doc.create_element("p", vec![]);
    d.doc.insert_before(div, p2, Some(p)).unwrap();
    d.styles.set(p2, block());
    d.doc.append_child(p2, text).unwrap();
    d.doc.detach(p);
    edit(&mut d, 0);
    containers_reused(&d, &cache, 200.);
    edit(&mut d, 1);
    assert_eq!(containers_reused(&d, &cache, 200.), 1);
    // The span the text is styled through changes; the paragraph does not.
    d.styles.set(
        span,
        ComputedStyle {
            color: lode_css::Color::WHITE,
            ..contents()
        },
    );
    edit(&mut d, 0);
    containers_reused(&d, &cache, 200.);
    edit(&mut d, 1);
    assert_eq!(containers_reused(&d, &cache, 200.), 1);
    // The language around upper-cased Greek text changes; no style does.
    d.doc.set_attribute(lang, "lang", "el");
    edit(&mut d, 0);
    containers_reused(&d, &cache, 200.);
    edit(&mut d, 1);
    assert_eq!(containers_reused(&d, &cache, 200.), 1);
}

#[test]
fn unchanged_containers_are_kept_whole() {
    let mut d = Doc::new();
    let (_, body) = d.html_body();
    let mut paragraphs = Vec::new();
    for _ in 0..3 {
        let section = d.el(body, "section", block());
        for _ in 0..2 {
            let p = d.el(section, "p", block());
            d.text(p, "text");
            paragraphs.push(p);
        }
    }
    let cache = LayoutCache::with_only_block_reuse();
    let layout = |d: &Doc, cache: &LayoutCache| {
        let before = cache.reused_boxes();
        assert!(layout_cached_at(d, 200., cache) == uncached_at(d, 200.));
        cache.reused_boxes() - before
    };
    assert_eq!(layout(&d, &cache), 0);
    // The body with its 3 sections and 6 paragraphs.
    assert_eq!(layout(&d, &cache), 10);
    // A new style for the third paragraph: the body and the second section are generated again,
    // the other sections are reused whole and so is the fourth paragraph.
    d.styles.set(paragraphs[2], block());
    assert_eq!(layout(&d, &cache), 7);
    assert_eq!(layout(&d, &cache), 10);
}

#[test]
fn plain_flex_items_are_reused_whole() {
    let mut d = Doc::new();
    let (_, body) = d.html_body();
    let mut flex = block();
    flex.display = Display::Flex;
    let container = d.el(body, "div", flex);
    let item = d.el(container, "div", block());
    for _ in 0..2 {
        let p = d.el(item, "p", block());
        d.text(p, "text");
    }
    let cache = LayoutCache::with_only_block_reuse();
    for reused in [0, 5] {
        let before = cache.reused_boxes();
        assert!(layout_cached_at(&d, 200., &cache) == uncached_at(&d, 200.));
        // The body, the container and the item with its paragraphs.
        assert_eq!(cache.reused_boxes() - before, reused);
    }
}

// ---- Text blocks laid out in place inside reused containers ----

/// `body > (section > (p > (text, em > text), div, p > text), p > text)`: the first paragraph
/// holds two text items, the div none. Returns the section, the paragraphs, the `em`, the div,
/// the texts of the section and the text of the last paragraph.
#[allow(clippy::type_complexity)]
fn mixed_section(
    d: &mut Doc,
) -> (
    lode_dom::NodeId,
    [lode_dom::NodeId; 2],
    lode_dom::NodeId,
    lode_dom::NodeId,
    [lode_dom::NodeId; 3],
    lode_dom::NodeId,
) {
    let (_, body) = d.html_body();
    let section = d.el(body, "section", block());
    let p1 = d.el(section, "p", block());
    let t1 = d.text(p1, "words before ");
    let em = d.el(p1, "em", inline());
    let t2 = d.text(em, "and emphasised words");
    let empty = d.el(section, "div", block());
    let p2 = d.el(section, "p", block());
    let t3 = d.text(p2, " after them");
    let other = d.el(body, "p", block());
    let other_text = d.text(other, "other");
    (section, [p1, p2], em, empty, [t1, t2, t3], other_text)
}

/// Lays out `d` twice, each time after an edit of the text `other` outside the section, and
/// returns the containers reused by each pass.
fn twice(d: &mut Doc, cache: &LayoutCache, other: lode_dom::NodeId) -> [u64; 2] {
    [0, 1].map(|i| {
        d.doc.set_text(other, ["other", "x"][i]);
        containers_reused(d, cache, 200.)
    })
}

#[test]
fn text_blocks_with_inline_elements_and_empty_blocks_are_reused_in_place() {
    let mut d = Doc::new();
    let (section, [p1, p2], em, empty, texts, other) = mixed_section(&mut d);
    let cache = LayoutCache::with_only_block_reuse();
    containers_reused(&d, &cache, 200.);
    // The body is laid out again, the section reused with its three blocks, of which one (the
    // second paragraph) counts as a reused text block: the others are laid out in place. The
    // other paragraph is reused on the first pass (its text is the one of the first layout).
    let hits = cache.reused_blocks();
    assert_eq!(twice(&mut d, &cache, other), [1, 1]);
    assert_eq!(cache.reused_blocks() - hits, 3);
    // The text of the `em` changes: the section is laid out again, then reused.
    d.doc.set_text(texts[1], "and other emphasised words");
    assert_eq!(twice(&mut d, &cache, other), [0, 1]);
    // The style of the `em` (and so of its text item) changes.
    d.styles.set(
        em,
        ComputedStyle {
            font_size: 23.,
            ..inline()
        },
    );
    assert_eq!(twice(&mut d, &cache, other), [0, 1]);
    // The `em` moves to the start of the second paragraph: the texts are the same, in the same
    // order, with the same styles (the paragraphs' are equal), but a block holds another number.
    d.doc.insert_before(p2, em, Some(texts[2])).unwrap();
    assert_eq!(twice(&mut d, &cache, other), [0, 1]);
    // The empty block gets a text, and loses it again.
    let filled = d.text(empty, "not empty");
    assert_eq!(twice(&mut d, &cache, other), [0, 1]);
    d.doc.detach(filled);
    assert_eq!(twice(&mut d, &cache, other), [0, 1]);
    // A text node of the second paragraph moves into the empty block.
    d.doc.append_child(empty, texts[2]).unwrap();
    assert_eq!(twice(&mut d, &cache, other), [0, 1]);
    // The first paragraph's text moves into the `em`: one item less, the same texts.
    d.doc
        .insert_before(em, texts[0], d.doc.node(em).first_child())
        .unwrap();
    assert_eq!(twice(&mut d, &cache, other), [0, 1]);
    // An `em` with a box of its own (an `Open` item): the paragraph holding it is laid out in
    // place too, keyed with the box (see `text_blocks_with_inline_boxes_are_reused_in_place`).
    d.styles.set(
        em,
        ComputedStyle {
            background_color: lode_css::Color::rgb(1, 2, 3),
            ..inline()
        },
    );
    assert_eq!(twice(&mut d, &cache, other), [0, 1]);
    // An `em` whose style (and so its text item's) holds a list an entry does not keep.
    d.styles.set(
        em,
        ComputedStyle {
            font_feature_settings: vec![lode_css::FontFeatureSetting {
                tag: *b"kern",
                value: 0,
                range: None,
            }],
            ..inline()
        },
    );
    assert_eq!(twice(&mut d, &cache, other), [0, 0]);
    d.styles.set(em, inline());
    assert_eq!(twice(&mut d, &cache, other), [0, 1]);
    // A text directly in the section, next to its blocks: an anonymous block, laid out in place
    // (see `anonymous_blocks_are_reused_in_place`).
    let loose = d.text(section, "loose text");
    assert_eq!(twice(&mut d, &cache, other), [0, 1]);
    d.doc.detach(loose);
    assert_eq!(twice(&mut d, &cache, other), [0, 1]);
    let _ = p1;
}

#[test]
fn in_place_text_blocks_count_their_items_against_the_cap() {
    // Two paragraphs of more than half the cap of text items each: neither holds too many, the
    // section does.
    let mut d = Doc::new();
    let (_, body) = d.html_body();
    let section = d.el(body, "section", block());
    let half = MAX_CONTAINER_TEXTS / 2 + 1;
    let mut spans = Vec::new();
    for _ in 0..2 {
        let p = d.el(section, "p", block());
        for _ in 0..half {
            let span = d.el(p, "span", inline());
            d.text(span, "x ");
            spans.push(span);
        }
    }
    let other = d.el(body, "p", block());
    let other_text = d.text(other, "other");
    let cache = LayoutCache::with_only_block_reuse();
    containers_reused(&d, &cache, 300.);
    assert_eq!(twice(&mut d, &cache, other_text), [0, 0]);
    // Within the cap.
    for &span in &spans[..4] {
        d.doc.detach(span);
    }
    assert_eq!(twice(&mut d, &cache, other_text), [0, 1]);
}

#[test]
fn in_place_text_blocks_hold_texts_up_to_the_text_cap() {
    let mut d = Doc::new();
    let (_, body) = d.html_body();
    let section = d.el(body, "section", block());
    let p = d.el(section, "p", block());
    d.text(p, "before ");
    let em = d.el(p, "em", inline());
    let long = d.text(em, &"x".repeat(MAX_TEXT + 1));
    let other = d.el(body, "p", block());
    let other_text = d.text(other, "other");
    let cache = LayoutCache::with_only_block_reuse();
    containers_reused(&d, &cache, 300.);
    assert_eq!(twice(&mut d, &cache, other_text), [0, 0]);
    d.doc.set_text(long, "x".repeat(MAX_TEXT));
    assert_eq!(twice(&mut d, &cache, other_text), [0, 1]);
}

// ---- Text blocks with inline boxes ----

fn boxed() -> ComputedStyle {
    ComputedStyle {
        background_color: lode_css::Color::rgb(9, 9, 9),
        ..inline()
    }
}

fn underlined() -> ComputedStyle {
    ComputedStyle {
        text_decorations: vec![super::deco(true, false, false, lode_css::Color::BLACK)],
        ..inline()
    }
}

/// The inline boxes and decorated fragments on the lines of `node` in `t`.
fn boxes_and_decorations(t: &crate::LayoutTree, node: lode_dom::NodeId) -> (usize, usize) {
    let b = super::get(t, node);
    let boxes = b.lines.iter().map(|l| l.inline_boxes.len()).sum();
    let decorated = b
        .lines
        .iter()
        .flat_map(|l| &l.fragments)
        .filter(|f| !f.decorations.is_empty())
        .count();
    (boxes, decorated)
}

#[test]
fn text_blocks_with_inline_boxes_are_reused_in_place() {
    // `body > (section > (h2 > a > text, p > (text, code > text, text, a > text, text)), p)`: the
    // heading's one text item is underlined, so it is laid out in place, not in its own frame.
    let mut d = Doc::new();
    let (_, body) = d.html_body();
    let section = d.el(body, "section", block());
    let h2 = d.el(section, "h2", block());
    let heading_link = d.el(h2, "a", underlined());
    d.text(heading_link, "A linked heading");
    let p = d.el(section, "p", block());
    d.text(p, "Words with ");
    let code = d.el(p, "code", boxed());
    let code_text = d.text(code, "code()");
    d.text(p, " and ");
    let link = d.el(p, "a", underlined());
    d.text(link, "a link");
    d.text(p, " to wrap a couple of lines at this width.");
    let other = d.el(body, "p", block());
    let other_text = d.text(other, "other");
    let cache = LayoutCache::with_only_block_reuse();
    containers_reused(&d, &cache, 200.);
    let t = uncached_at(&d, 200.);
    let (boxes, decorated) = boxes_and_decorations(&t, p);
    assert!(boxes == 1 && decorated > 0, "{boxes} {decorated}");
    assert!(boxes_and_decorations(&t, h2).1 > 0);
    assert_eq!(twice(&mut d, &cache, other_text), [1, 1]);
    // The text in the inline box.
    d.doc.set_text(code_text, "a_longer_call()");
    assert_eq!(twice(&mut d, &cache, other_text), [0, 1]);
    // Each property of the inline box that its layout reads: the text items inside keep their
    // styles (none of these is inherited), so only the key of the box sees the change.
    let lp = |v| LP::Px(v);
    type Edit = Box<dyn Fn(&mut ComputedStyle)>;
    let edits: Vec<Edit> = vec![
        Box::new(move |s| s.padding.left = lp(6.)),
        Box::new(move |s| s.padding.top = lp(4.)),
        Box::new(|s| {
            s.border_width = lode_css::Edges::all(2.);
            s.border_style = lode_css::Edges::all(lode_css::BorderStyle::Solid);
        }),
        Box::new(|s| s.margin.left = LPA::Px(9.)),
        Box::new(|s| s.background_color = lode_css::Color::rgb(200, 9, 9)),
        Box::new(|s| s.vertical_align = lode_css::VerticalAlign::Super),
        Box::new(|s| {
            s.position = lode_css::Position::Relative;
            s.inset.top = LPA::Px(3.);
        }),
        Box::new(|s| {
            s.outline_style = lode_css::BorderStyle::Solid;
            s.outline_width = 2.;
        }),
    ];
    for edit in edits {
        let mut s = boxed();
        edit(&mut s);
        d.styles.set(code, s);
        assert_eq!(twice(&mut d, &cache, other_text), [0, 1]);
        let t = uncached_at(&d, 200.);
        assert_eq!(boxes_and_decorations(&t, p).0, 1);
    }
    // The box nests another one.
    let inner = d.el(code, "span", boxed());
    d.text(inner, "inner");
    assert_eq!(twice(&mut d, &cache, other_text), [0, 1]);
    // The link of the paragraph loses its underline, the heading's gets another colour.
    d.styles.set(link, inline());
    assert_eq!(twice(&mut d, &cache, other_text), [0, 1]);
    d.styles.set(
        heading_link,
        ComputedStyle {
            text_decorations: vec![super::deco(true, false, false, lode_css::Color::WHITE)],
            ..inline()
        },
    );
    assert_eq!(twice(&mut d, &cache, other_text), [0, 1]);
    // A box whose style holds a list an entry does not keep (the text item inside is refused
    // for the style it is derived from; see the next test for an empty box): the section is laid
    // out on every pass. Then an empty `inline-block` and a line break, which are reused (see
    // `text_blocks_with_atomic_inlines_are_reused_in_place`).
    d.styles.set(
        code,
        ComputedStyle {
            counter_reset: vec![lode_css::CounterOp {
                name: "n".into(),
                value: Some(0),
                reversed: false,
            }]
            .into(),
            ..boxed()
        },
    );
    assert_eq!(twice(&mut d, &cache, other_text), [0, 0]);
    d.styles.set(code, boxed());
    assert_eq!(twice(&mut d, &cache, other_text), [0, 1]);
    let atomic = d.el(
        p,
        "span",
        ComputedStyle {
            display: Display::InlineBlock,
            ..inline()
        },
    );
    assert_eq!(twice(&mut d, &cache, other_text), [0, 1]);
    d.doc.detach(atomic);
    assert_eq!(twice(&mut d, &cache, other_text), [0, 1]);
    let br = d.el(p, "br", inline());
    assert_eq!(twice(&mut d, &cache, other_text), [0, 1]);
    d.doc.detach(br);
    assert_eq!(twice(&mut d, &cache, other_text), [0, 1]);
    let _ = section;
}

#[test]
fn inline_box_keys_hold_the_element_its_opacity_and_its_end() {
    // `p > (text, span > code (empty, boxed), text, code > text, text)`.
    let mut d = Doc::new();
    let (_, body) = d.html_body();
    let section = d.el(body, "section", block());
    let p = d.el(section, "p", block());
    d.text(p, "before ");
    let span = d.el(p, "span", inline());
    let empty = d.el(span, "code", boxed());
    d.text(p, " middle ");
    let code = d.el(p, "code", boxed());
    let inside = d.text(code, "inside");
    let after = d.text(p, " after");
    let other = d.el(body, "p", block());
    let other_text = d.text(other, "other");
    let cache = LayoutCache::with_only_block_reuse();
    containers_reused(&d, &cache, 200.);
    assert_eq!(twice(&mut d, &cache, other_text), [1, 1]);
    // The opacity of the span (no box of its own) around the empty box: no text style changes,
    // only the box's opacity.
    d.styles.set(
        span,
        ComputedStyle {
            opacity: 0.5,
            ..inline()
        },
    );
    assert_eq!(twice(&mut d, &cache, other_text), [0, 1]);
    // Another element of an equal style in place of the second box, holding the same text node.
    let code2 = d.el(p, "code", boxed());
    d.doc.append_child(code2, inside).unwrap();
    d.doc.insert_before(p, code2, Some(after)).unwrap();
    d.doc.detach(code);
    assert_eq!(twice(&mut d, &cache, other_text), [0, 1]);
    // The text after the box moves into it: the same texts with equal styles in the same order
    // and as many items, but the end of the box comes after it.
    d.doc.append_child(code2, after).unwrap();
    assert_eq!(twice(&mut d, &cache, other_text), [0, 1]);
    // The empty box's style holds a list an entry does not keep (no text item is derived from
    // it): the section is laid out on every pass.
    d.styles.set(
        empty,
        ComputedStyle {
            counter_reset: vec![lode_css::CounterOp {
                name: "n".into(),
                value: Some(0),
                reversed: false,
            }]
            .into(),
            ..boxed()
        },
    );
    assert_eq!(twice(&mut d, &cache, other_text), [0, 0]);
    d.styles.set(empty, boxed());
    assert_eq!(twice(&mut d, &cache, other_text), [0, 1]);
}

#[test]
fn reused_inline_boxes_take_the_fragment_budget_of_a_fresh_layout() {
    // A paragraph of nested boxes over many lines takes most of the inline box fragments of a
    // pass, and one of single boxes (of a fixed height, so nothing after it moves) takes some
    // more: the section's paragraph, with two boxes, and the paragraph after it, with two more,
    // share what is left.
    let mut d = Doc::new();
    let (_, body) = d.html_body();
    let nested = d.el(body, "p", with(|s| s.width = LPA::Px(40.)));
    let mut parent = nested;
    for _ in 0..100 {
        parent = d.el(parent, "span", boxed());
    }
    d.text(parent, &"ab ".repeat(1990));
    let t = uncached_at(&d, 200.);
    let taken = boxes_and_decorations(&t, nested).0;
    let spare = crate::inline::MAX_INLINE_BOX_FRAGMENTS - taken;
    assert!((20..1000).contains(&spare), "{taken} fragments");
    let singles = d.el(body, "p", super::sized(30.));
    // Three fragments left for the section.
    let mut spans = Vec::new();
    for _ in 0..spare - 3 {
        let s = d.el(singles, "span", boxed());
        d.text(s, "x ");
        spans.push(s);
    }
    let section = d.el(body, "section", block());
    let p = d.el(section, "p", block());
    let after = d.el(body, "p", block());
    for parent in [p, after] {
        for text in ["one", "two"] {
            let code = d.el(parent, "code", boxed());
            d.text(code, text);
        }
    }
    let other = d.el(body, "p", block());
    let other_text = d.text(other, "other");
    let fragments = |d: &Doc| {
        let t = uncached_at(d, 200.);
        [p, after].map(|n| boxes_and_decorations(&t, n).0)
    };
    let cache = LayoutCache::with_only_block_reuse();
    containers_reused(&d, &cache, 200.);
    // The section takes two, and a hit takes them too: the paragraph after it paints one box.
    assert_eq!(fragments(&d), [2, 1]);
    assert_eq!(twice(&mut d, &cache, other_text), [1, 1]);
    // One left: the stored layout's two are too many, and a layout that ran out of budget is
    // not stored.
    for _ in 0..2 {
        let s = d.el(singles, "span", boxed());
        d.text(s, "x ");
        spans.push(s);
    }
    assert_eq!(fragments(&d), [1, 0]);
    assert_eq!(twice(&mut d, &cache, other_text), [0, 0]);
    // Ten left: the section is stored again, with both boxes.
    for &s in &spans[..9] {
        d.doc.detach(s);
    }
    assert_eq!(fragments(&d), [2, 2]);
    // Both the section and the following mixed paragraph now hit.
    assert_eq!(twice(&mut d, &cache, other_text), [0, 2]);
}

// ---- Text blocks with line breaks and atomic inlines ----

#[test]
fn text_blocks_with_line_breaks_are_reused_in_place() {
    // `body > (section > p > (text, br, text, em > text), p)`.
    let mut d = Doc::new();
    let (_, body) = d.html_body();
    let section = d.el(body, "section", block());
    let p = d.el(section, "p", block());
    let first = d.text(p, "first line");
    let br = d.el(p, "br", inline());
    let second = d.text(p, "second line ");
    let em = d.el(p, "em", inline());
    let third = d.text(em, "and more");
    let other = d.el(body, "p", block());
    let other_text = d.text(other, "other");
    let cache = LayoutCache::with_only_block_reuse();
    containers_reused(&d, &cache, 200.);
    assert_eq!(super::get(&uncached_at(&d, 200.), p).lines.len(), 2);
    assert_eq!(twice(&mut d, &cache, other_text), [1, 1]);
    // The break moves to after the second text: the same texts in the same order.
    d.doc.insert_before(p, br, Some(em)).unwrap();
    assert_eq!(twice(&mut d, &cache, other_text), [0, 1]);
    // Into the `em`, after its text: the same items in the same order but for the break.
    d.doc.append_child(em, br).unwrap();
    assert_eq!(twice(&mut d, &cache, other_text), [0, 1]);
    // Two breaks in a row, then none.
    let br2 = d.el(p, "br", inline());
    d.doc.insert_before(p, br2, Some(second)).unwrap();
    d.doc.insert_before(p, br, Some(second)).unwrap();
    assert_eq!(twice(&mut d, &cache, other_text), [0, 1]);
    d.doc.detach(br);
    d.doc.detach(br2);
    assert_eq!(twice(&mut d, &cache, other_text), [0, 1]);
    // A break between texts that were one item apart: the item count of the block changes.
    d.doc.insert_before(p, br, Some(second)).unwrap();
    assert_eq!(twice(&mut d, &cache, other_text), [0, 1]);
    // The texts around it change.
    d.doc.set_text(first, "first");
    assert_eq!(twice(&mut d, &cache, other_text), [0, 1]);
    d.doc
        .set_text(third, "and much more text to wrap onto another line");
    assert_eq!(twice(&mut d, &cache, other_text), [0, 1]);
    // A break is one whatever its `display`; another `clear` is another break.
    d.styles.set(br, block());
    assert_eq!(twice(&mut d, &cache, other_text), [1, 1]);
    let clear = lode_css::Clear::Both;
    d.styles.set(br, ComputedStyle { clear, ..inline() });
    assert_eq!(twice(&mut d, &cache, other_text), [0, 1]);
    let _ = section;
}

fn image(width: f32, height: f32) -> ComputedStyle {
    ComputedStyle {
        width: LPA::Px(width),
        height: LPA::Px(height),
        ..inline()
    }
}

fn inline_block(padding: f32) -> ComputedStyle {
    ComputedStyle {
        display: Display::InlineBlock,
        padding: lode_css::Edges::all(LP::Px(padding)),
        border_width: lode_css::Edges::all(1.),
        border_style: lode_css::Edges::all(lode_css::BorderStyle::Solid),
        ..inline()
    }
}

/// The atomic inlines on the lines of `node` in `t`.
fn atomics(t: &crate::LayoutTree, node: lode_dom::NodeId) -> usize {
    super::get(t, node)
        .lines
        .iter()
        .map(|l| l.atomics.len())
        .sum()
}

#[test]
fn text_blocks_with_atomic_inlines_are_reused_in_place() {
    // `body > (section > p > (text, span > img, text, b(inline-block) > (text, br, text), text),
    // p)`: an image of a known size (never loaded) and an `inline-block` holding a break.
    let mut d = Doc::new();
    let (_, body) = d.html_body();
    let section = d.el(body, "section", block());
    let p = d.el(section, "p", block());
    d.text(p, "an icon ");
    let around = d.el(p, "span", inline());
    let img = d.el(around, "img", image(12., 9.));
    d.text(p, " and a tag ");
    let tag = d.el(p, "b", inline_block(2.));
    let tag_text = d.text(tag, "tag");
    d.el(tag, "br", inline());
    d.text(tag, "text");
    d.text(p, " to wrap a couple of lines at this width.");
    let other = d.el(body, "p", block());
    let other_text = d.text(other, "other");
    let cache = LayoutCache::with_only_block_reuse();
    containers_reused(&d, &cache, 200.);
    assert_eq!(atomics(&uncached_at(&d, 200.), p), 2);
    assert_eq!(twice(&mut d, &cache, other_text), [1, 1]);
    // The size of the image.
    d.styles.set(img, image(30., 9.));
    assert_eq!(twice(&mut d, &cache, other_text), [0, 1]);
    d.styles.set(img, image(30., 25.));
    assert_eq!(twice(&mut d, &cache, other_text), [0, 1]);
    // Its opacity, which a box takes from the inline elements around it.
    d.styles.set(
        around,
        ComputedStyle {
            opacity: 0.5,
            ..inline()
        },
    );
    assert_eq!(twice(&mut d, &cache, other_text), [0, 1]);
    // Whether a line may wrap around it, which the element around it decides (see also
    // `atomic_inline_keys_hold_whether_lines_wrap_around_them`).
    d.styles.set(
        around,
        ComputedStyle {
            text_wrap_mode: lode_css::TextWrapMode::Nowrap,
            ..inline()
        },
    );
    assert_eq!(twice(&mut d, &cache, other_text), [0, 1]);
    // The style of the `inline-block`, and the text inside it.
    d.styles.set(tag, inline_block(4.));
    assert_eq!(twice(&mut d, &cache, other_text), [0, 1]);
    d.styles.set(
        tag,
        ComputedStyle {
            vertical_align: lode_css::VerticalAlign::Middle,
            ..inline_block(4.)
        },
    );
    assert_eq!(twice(&mut d, &cache, other_text), [0, 1]);
    d.doc.set_text(tag_text, "a longer tag");
    assert_eq!(twice(&mut d, &cache, other_text), [0, 1]);
    // The image moves into the `inline-block`: an atomic inline inside an atomic inline is keyed too.
    d.doc.insert_before(tag, img, Some(tag_text)).unwrap();
    assert_eq!(twice(&mut d, &cache, other_text), [0, 1]);
    d.doc.append_child(around, img).unwrap();
    assert_eq!(twice(&mut d, &cache, other_text), [0, 1]);
    // A block inside the `inline-block`.
    let inner = d.el(tag, "div", block());
    d.text(inner, "inner block");
    assert_eq!(twice(&mut d, &cache, other_text), [0, 1]);
    d.doc.detach(inner);
    assert_eq!(twice(&mut d, &cache, other_text), [0, 1]);
    // A scrolling `inline-block`.
    d.styles.set(
        tag,
        ComputedStyle {
            overflow_x: lode_css::Overflow::Hidden,
            overflow_y: lode_css::Overflow::Hidden,
            ..inline_block(4.)
        },
    );
    assert_eq!(twice(&mut d, &cache, other_text), [0, 1]);
    d.styles.set(tag, inline_block(4.));
    assert_eq!(twice(&mut d, &cache, other_text), [0, 1]);
    // The image becomes a block: the paragraph is split into anonymous blocks.
    d.styles.set(
        img,
        ComputedStyle {
            display: Display::Block,
            ..image(30., 25.)
        },
    );
    assert_eq!(twice(&mut d, &cache, other_text), [0, 1]);
    d.styles.set(img, image(30., 25.));
    assert_eq!(twice(&mut d, &cache, other_text), [0, 1]);
}

#[test]
fn reused_atomic_inlines_take_their_new_tree_order() {
    // An element inserted before the section moves the tree-order key of every box after it,
    // the atomic inlines on the reused lines too (`containers_reused` compares them).
    let mut d = Doc::new();
    let (_, body) = d.html_body();
    let first = d.el(body, "p", block());
    d.text(first, "first");
    let section = d.el(body, "section", block());
    let p = d.el(section, "p", block());
    d.text(p, "an icon ");
    d.el(p, "img", image(12., 9.));
    let tag = d.el(p, "span", inline_block(1.));
    d.text(tag, "tag");
    let cache = LayoutCache::with_only_block_reuse();
    assert_eq!(containers_reused(&d, &cache, 200.), 0);
    assert_eq!(containers_reused(&d, &cache, 200.), 1);
    let empty = d.doc.create_element("div", vec![]);
    d.doc.insert_before(body, empty, Some(section)).unwrap();
    d.styles.set(empty, block());
    assert_eq!(containers_reused(&d, &cache, 200.), 1);
    assert_eq!(containers_reused(&d, &cache, 200.), 1);
    d.doc.detach(empty);
    assert_eq!(containers_reused(&d, &cache, 200.), 1);
}

#[test]
fn atomic_inline_keys_hold_whether_lines_wrap_around_them() {
    // `p(nowrap) > (text, span > img, text)`: the text around the image does not wrap, so the
    // line may break before the wide image only when the span around it lets it.
    let nowrap = |s: ComputedStyle| ComputedStyle {
        text_wrap_mode: lode_css::TextWrapMode::Nowrap,
        ..s
    };
    let mut d = Doc::new();
    let (_, body) = d.html_body();
    let section = d.el(body, "section", block());
    let p = d.el(section, "p", nowrap(block()));
    d.text(p, "words");
    let around = d.el(p, "span", inline());
    d.el(around, "img", image(195., 9.));
    d.text(p, "after");
    let other = d.el(body, "p", block());
    let other_text = d.text(other, "other");
    let first_line = |d: &Doc| super::get(&uncached_at(d, 200.), p).lines[0].atomics.len();
    let cache = LayoutCache::with_only_block_reuse();
    containers_reused(&d, &cache, 200.);
    assert_eq!(twice(&mut d, &cache, other_text), [1, 1]);
    assert_eq!(first_line(&d), 0);
    d.styles.set(around, nowrap(inline()));
    assert_eq!(twice(&mut d, &cache, other_text), [0, 1]);
    assert_eq!(first_line(&d), 1);
    d.styles.set(around, inline());
    assert_eq!(twice(&mut d, &cache, other_text), [0, 1]);
    assert_eq!(first_line(&d), 0);
    let _ = section;
}

#[test]
fn atomic_inline_keys_hold_the_image_and_entries_charge_its_pixels() {
    use std::sync::Arc;
    let image = |w: u32, h: u32| {
        Arc::new(
            lode_image::DecodedImage::from_premultiplied(w, h, vec![255; (w * h * 4) as usize])
                .expect("image"),
        )
    };
    // `body > (section > p > (text, img), p)`: the image has no size of its own, so its natural
    // size sizes it.
    let mut d = Doc::new();
    let (_, body) = d.html_body();
    let section = d.el(body, "section", block());
    let p = d.el(section, "p", block());
    d.text(p, "a picture ");
    let img = d.el(p, "img", inline());
    let other = d.el(body, "p", block());
    let other_text = d.text(other, "other");
    let cache = LayoutCache::with_only_block_reuse();
    let mut images = crate::ImageMap::new();
    let pass = |d: &mut Doc, images: &crate::ImageMap, i: usize| {
        d.doc.set_text(other_text, ["other", "x"][i % 2]);
        let before = cache.reused_containers();
        let size = crate::Size {
            width: 200.,
            height: 600.,
        };
        let actual = crate::layout_images(&d.doc, &d.styles, &FakeText, size, Some(&cache), images);
        let expected = crate::layout_images(&d.doc, &d.styles, &FakeText, size, None, images);
        assert!(actual == expected, "layout differs after pass {i}");
        cache.reused_containers() - before
    };
    let twice = |d: &mut Doc, images: &crate::ImageMap| [pass(d, images, 0), pass(d, images, 1)];
    twice(&mut d, &images);
    assert_eq!(twice(&mut d, &images), [1, 1]);
    // The image loads, then another one of another size takes its place, then one of the same
    // size, then the same one at another density.
    for (w, h, density) in [(10, 10, 1.), (24, 6, 1.), (24, 6, 1.), (24, 6, 2.)] {
        let shown = match images.get(&img).and_then(|e| e.image.clone()) {
            Some(i) if (i.width(), i.height()) == (w, h) && density != 1. => i,
            _ => image(w, h),
        };
        images.insert(img, crate::ImageEntry::loaded(shown, density));
        assert_eq!(twice(&mut d, &images), [0, 1], "{w}x{h} at {density}");
    }
    // An image whose pixels alone take more than the cache may hold: the section is laid out on
    // every pass.
    images.insert(img, crate::ImageEntry::loaded(image(2100, 2100), 1.));
    assert_eq!(twice(&mut d, &images), [0, 0]);
    images.insert(img, crate::ImageEntry::loaded(image(20, 20), 1.));
    assert_eq!(twice(&mut d, &images), [0, 1]);
    let _ = section;
}

#[test]
fn atomic_inline_keys_hold_the_element() {
    // Two images of equal styles (and so equal keys but for the element) trade places.
    let mut d = Doc::new();
    let (_, body) = d.html_body();
    let section = d.el(body, "section", block());
    let p = d.el(section, "p", block());
    d.text(p, "first ");
    let a = d.el(p, "img", image(12., 9.));
    let middle = d.text(p, " second ");
    let b = d.el(p, "img", image(12., 9.));
    let other = d.el(body, "p", block());
    let other_text = d.text(other, "other");
    let cache = LayoutCache::with_only_block_reuse();
    containers_reused(&d, &cache, 200.);
    assert_eq!(twice(&mut d, &cache, other_text), [1, 1]);
    d.doc.insert_before(p, b, Some(middle)).unwrap();
    d.doc.append_child(p, a).unwrap();
    assert_eq!(twice(&mut d, &cache, other_text), [0, 1]);
    let _ = section;
}

#[test]
fn anonymous_blocks_are_reused_in_place() {
    // `body > (section > (text, p > text, text, div > (text, span > (text, p > text, text))), p)`:
    // loose text next to blocks, and an inline element split around a block.
    let mut d = Doc::new();
    let (_, body) = d.html_body();
    let section = d.el(body, "section", block());
    let loose = d.text(section, "loose text before");
    let p = d.el(section, "p", block());
    d.text(p, "a paragraph");
    d.text(section, "loose text after");
    let div = d.el(section, "div", block());
    d.text(div, "before the span ");
    let span = d.el(div, "span", inline());
    d.text(span, "inside ");
    let inner = d.el(span, "p", block());
    let inner_text = d.text(inner, "a block in an inline");
    d.text(span, " after the block");
    let other = d.el(body, "p", block());
    let other_text = d.text(other, "other");
    let cache = LayoutCache::with_only_block_reuse();
    containers_reused(&d, &cache, 200.);
    assert_eq!(twice(&mut d, &cache, other_text), [1, 1]);
    // The loose text, the block inside the span and the span's style change. The div, a container
    // of its own, is reused when only the loose text changes and it stays where it was.
    d.doc.set_text(loose, "other loose text before");
    assert_eq!(twice(&mut d, &cache, other_text), [1, 1]);
    d.doc.set_text(inner_text, "another block in an inline");
    assert_eq!(twice(&mut d, &cache, other_text), [0, 1]);
    d.styles.set(
        span,
        ComputedStyle {
            font_size: 21.,
            ..inline()
        },
    );
    assert_eq!(twice(&mut d, &cache, other_text), [0, 1]);
    // The span gets a box of its own, split around the block.
    d.styles.set(span, boxed());
    assert_eq!(twice(&mut d, &cache, other_text), [0, 1]);
    d.styles.set(span, inline());
    assert_eq!(twice(&mut d, &cache, other_text), [0, 1]);
    // The loose text goes, and the section holds blocks only.
    d.doc.detach(loose);
    assert_eq!(twice(&mut d, &cache, other_text), [1, 1]);
    // A float at the start of the section, next to the text after it.
    let mut floating = block();
    floating.float = lode_css::Float::Left;
    floating.width = LPA::Px(30.);
    let f = d.el(section, "div", floating);
    d.text(f, "float");
    d.doc
        .insert_before(section, f, d.doc.node(section).first_child())
        .unwrap();
    assert_eq!(twice(&mut d, &cache, other_text), [0, 1]);
    d.doc.detach(f);
    assert_eq!(twice(&mut d, &cache, other_text), [0, 1]);
    let _ = p;
}

/// Containers that establish a block formatting context (`flow-root`, `overflow: hidden`) with a
/// float inside. Both are reused whole (their floats are their own, and none is around them);
/// a container that stops being a block formatting context is not (its float then reaches the
/// paragraph after it, and the container after it). Every layout equals
/// one from scratch, also when the float grows or moves. The paragraph after a container, with
/// no float left in the formatting context, is reused.
#[test]
fn floats_in_flow_root_containers_are_reused_whole() {
    let floating = |w: f32| {
        let mut s = block();
        s.float = lode_css::Float::Left;
        s.width = LPA::Px(w);
        s.height = LPA::Px(30.);
        s
    };
    let bfc = |overflow: bool| {
        let mut s = block();
        if overflow {
            s.overflow_x = lode_css::Overflow::Hidden;
            s.overflow_y = lode_css::Overflow::Hidden;
        } else {
            s.display = Display::FlowRoot;
        }
        s
    };
    let mut d = Doc::new();
    let (_, body) = d.html_body();
    let mut containers = Vec::new();
    let mut floats = Vec::new();
    for overflow in [false, true] {
        let c = d.el(body, "div", bfc(overflow));
        let p = d.el(c, "p", block());
        d.text(p, "first paragraph");
        floats.push(d.el(c, "div", floating(40.)));
        let p = d.el(c, "p", block());
        d.text(p, "beside the float with enough words to wrap");
        let p = d.el(body, "p", block());
        d.text(p, "after the container");
        containers.push(c);
    }
    let cache = LayoutCache::with_only_block_reuse();
    let layout = |d: &Doc, cache: &LayoutCache| {
        let (blocks, containers) = (cache.reused_blocks(), cache.reused_containers());
        assert!(layout_cached_at(d, 200., cache) == uncached_at(d, 200.));
        (
            cache.reused_blocks() - blocks,
            cache.reused_containers() - containers,
        )
    };
    layout(&d, &cache);
    // A single hit now covers both formatting contexts and their floats.
    assert_eq!(layout(&d, &cache), (0, 1));
    type Edit = fn(&mut Doc, &[lode_dom::NodeId], &[lode_dom::NodeId]);
    // Each edit, and the containers reused whole by the layout after it and the one after that.
    let edits: [(&str, Edit, [u64; 2]); 5] = [
        (
            "the float grows",
            |d, _, f| {
                d.styles.set(f[0], {
                    let mut s = block();
                    s.float = lode_css::Float::Left;
                    s.width = LPA::Px(90.);
                    s.height = LPA::Px(30.);
                    s
                });
            },
            [1, 1],
        ),
        (
            "the float moves before the first paragraph",
            |d, c, f| {
                let first = d.doc.children(c[1]).next();
                d.doc.detach(f[1]);
                d.doc.insert_before(c[1], f[1], first).unwrap();
            },
            [1, 1],
        ),
        (
            "the float of the flow-root container moves first",
            |d, c, f| {
                let first = d.doc.children(c[0]).next();
                d.doc.detach(f[0]);
                d.doc.insert_before(c[0], f[0], first).unwrap();
            },
            [1, 1],
        ),
        (
            "the flow-root container stops being one",
            |d, c, _| {
                d.styles.set(c[0], block());
            },
            // The second container isolates its floats and still fits.
            [1, 1],
        ),
        (
            "the clipping container stops clipping",
            |d, c, _| {
                d.styles.set(c[1], block());
            },
            [1, 1],
        ),
    ];
    for (what, edit, whole) in edits {
        edit(&mut d, &containers, &floats);
        assert_eq!(layout(&d, &cache).1, whole[0], "{what}");
        assert_eq!(layout(&d, &cache).1, whole[1], "{what}");
    }
}

/// Containers with `overflow: hidden`, `auto` or `scroll` (scroll containers, which script or
/// the user scrolls, and block formatting contexts) and `overflow: clip` (neither) are reused
/// whole: a scroll container as an entry's root with its floats, a `clip` one at any level.
/// Their clipped text (`text-overflow: ellipsis`, read from the clipping container by the
/// anonymous block of its loose text, and by a clipping paragraph from its own style), their
/// scroll containers (scrollport, area, which axes the user scrolls, always shown scrollbars),
/// their trees scrolled by an offset and their scroll frames equal those of a fresh layout. A
/// `clip` root with a float also records the outgoing float state (`clip` makes no formatting context, so the float reaches
/// the content after it).
#[test]
fn clipping_containers_are_reused_whole() {
    use lode_css::Overflow;
    let overflow = |o: Overflow| {
        let mut s = block();
        s.overflow_x = o;
        s.overflow_y = o;
        s.height = LPA::Px(40.);
        s.text_overflow = lode_css::TextOverflow::Ellipsis.into();
        s.text_wrap_mode = lode_css::TextWrapMode::Nowrap;
        s
    };
    let floating = || {
        let mut s = block();
        s.float = lode_css::Float::Left;
        s.width = LPA::Px(30.);
        s.height = LPA::Px(30.);
        s
    };
    let mut d = Doc::new();
    let (_, body) = d.html_body();
    let mut roots = Vec::new();
    for o in [Overflow::Hidden, Overflow::Auto, Overflow::Scroll] {
        let c = d.el(body, "div", overflow(o));
        d.text(
            c,
            "loose text long enough to be cut off at the edge of the box",
        );
        let p = d.el(c, "p", block());
        d.text(p, "a paragraph");
        d.el(c, "div", floating());
        let p = d.el(c, "p", block());
        d.text(p, "beside the float");
        roots.push(c);
    }
    // A `clip` container below a plain one, with loose text and a clipping paragraph.
    let section = d.el(body, "section", block());
    let clip = d.el(section, "div", overflow(Overflow::Clip));
    d.text(
        clip,
        "loose text long enough to be cut off at the edge of the box",
    );
    let p = d.el(clip, "p", overflow(Overflow::Hidden));
    d.text(
        p,
        "a clipping paragraph long enough to be cut off too, with words",
    );
    // A `clip` root with a float, last.
    let c = d.el(body, "div", overflow(Overflow::Clip));
    let p = d.el(c, "p", block());
    d.text(p, "a paragraph");
    d.el(c, "div", floating());
    let last = d.el(body, "p", block());
    let t = d.text(last, "last");
    let cache = LayoutCache::with_only_block_reuse();
    let root = roots[0];
    let layout = |d: &Doc, cache: &LayoutCache| {
        let containers = cache.reused_containers();
        let (cached, fresh) = (layout_cached_at(d, 200., cache), uncached_at(d, 200.));
        assert!(cached == fresh);
        let scrolled = crate::scroll_containers(&cached);
        assert_eq!(scrolled, crate::scroll_containers(&fresh));
        // A script scroll offset of the `hidden` root and user scroll offsets of the `auto` and
        // `scroll` ones (their content overflows them below, until they stop clipping), clamped
        // to the scrollable area as the embedder clamps them, are applied to the laid-out tree:
        // the scrolled trees and their scroll frames are equal too.
        let offsets: lode_dom::NodeMap<_> = scrolled
            .iter()
            .filter(|c| roots.contains(&c.node))
            .map(|c| {
                assert!(c.max_y() > 0.);
                assert_eq!(c.user_y, c.node != root);
                (c.node, c.clamp((3., 9.)))
            })
            .collect();
        if !offsets.is_empty() {
            let (cached, fresh) = (
                crate::apply_scroll(&cached, &offsets),
                crate::apply_scroll(&fresh, &offsets),
            );
            assert!(cached == fresh);
            assert_eq!(crate::scroll_frames(&cached), crate::scroll_frames(&fresh));
        }
        cache.reused_containers() - containers
    };
    layout(&d, &cache);
    // The three scroll container roots (their floats are their own) and the section with its
    // `clip` container.
    assert_eq!(layout(&d, &cache), 1);
    assert!(d.doc.set_text(t, "last again"));
    assert_eq!(layout(&d, &cache), 5);
    // A text edit in the `hidden` container: laid out again, then reused.
    let loose = d.doc.children(roots[0]).next().unwrap();
    assert!(
        d.doc
            .set_text(loose, "other loose text, also long enough to be cut off")
    );
    assert_eq!(layout(&d, &cache), 4);
    assert_eq!(layout(&d, &cache), 1);
    // A text edit in the `scroll` container.
    let beside = d.doc.children(p_of(&d, roots[2])).next().unwrap();
    assert!(d.doc.set_text(beside, "beside"));
    assert_eq!(layout(&d, &cache), 4);
    assert_eq!(layout(&d, &cache), 1);
    // A text edit in the clipping paragraph.
    let t = d.doc.children(p_of(&d, clip)).next().unwrap();
    assert!(d.doc.set_text(
        t,
        "a new clipping paragraph, still long enough to be cut off"
    ));
    assert_eq!(layout(&d, &cache), 4);
    assert_eq!(layout(&d, &cache), 1);
    // The `auto` container scrolls always.
    d.styles.set(roots[1], overflow(Overflow::Scroll));
    assert_eq!(layout(&d, &cache), 4);
    assert_eq!(layout(&d, &cache), 1);
    // The `hidden` container stops clipping: its float reaches the content after it.
    d.styles.set(roots[0], block());
    // The next scroll root is narrowed. The last still fits at full width.
    assert_eq!(layout(&d, &cache), 1);
    assert_eq!(layout(&d, &cache), 1);
}

/// The first `p` child of `el`.
fn p_of(d: &Doc, el: lode_dom::NodeId) -> lode_dom::NodeId {
    d.doc
        .children(el)
        .find(|&c| d.doc.is_element(c, "p"))
        .unwrap()
}

/// The marker of the list item `li` in `tree`: the text of its outside marker, else the first
/// fragment of its first line (an inside marker).
fn marker_of(tree: &crate::LayoutTree, li: lode_dom::NodeId) -> String {
    let b = super::get(tree, li);
    match &b.marker {
        Some(crate::ListMarker::Text(t)) => t.text.to_string(),
        Some(crate::ListMarker::Bullet { .. }) => "bullet".into(),
        None => b.lines[0].fragments[0].text.to_string(),
    }
}

/// List items in container entries, with outside markers (the box's marker, a key of the entry)
/// and inside ones (generated text at the start of the first line, an item key): a counter
/// change before a container renumbers its items without changing its boxes, styles or text,
/// and the container is laid out again with the new markers.
#[test]
fn containers_with_list_items_are_reused_with_their_markers() {
    let item = |inside: bool| {
        let mut s = block();
        s.display = Display::ListItem;
        s.list_style_type = lode_css::ListStyleType::Decimal;
        if inside {
            s.list_style_position = lode_css::ListStylePosition::Inside;
        }
        s
    };
    let reset = |value: i32| ComputedStyle {
        counter_reset: vec![lode_css::CounterOp {
            name: "list-item".into(),
            value: Some(value),
            reversed: false,
        }]
        .into(),
        ..block()
    };
    let mut d = Doc::new();
    let (_, body) = d.html_body();
    // One `list-item` counter for every item: no `ol` or `ul` resets it.
    d.styles.set(body, reset(0));
    let mut sections = Vec::new();
    let mut items = Vec::new();
    for inside in [false, false, true] {
        let s = d.el(body, "section", block());
        for k in 0..2 {
            let li = d.el(s, "li", item(inside));
            d.text(li, &format!("item {k} "));
            let em = d.el(li, "em", inline());
            d.text(em, "words");
            items.push(li);
        }
        sections.push(s);
    }
    let p = d.el(body, "p", block());
    let last = d.text(p, "last");
    let cache = LayoutCache::with_only_block_reuse();
    containers_reused(&d, &cache, 200.);
    assert!(d.doc.set_text(last, "last again"));
    assert_eq!(containers_reused(&d, &cache, 200.), 3);
    // An item inserted in front: every later marker is one more, the other sections' boxes are
    // unchanged, and both are laid out again (the outside markers fail the marker keys, the
    // inside ones the item keys).
    let li = d.doc.create_element("li", vec![]);
    d.doc
        .insert_before(sections[0], li, Some(items[0]))
        .unwrap();
    d.styles.set(li, item(false));
    d.text(li, "new");
    assert_eq!(containers_reused(&d, &cache, 200.), 0);
    let tree = uncached_at(&d, 200.);
    assert_eq!(marker_of(&tree, items[2]), "4. ");
    assert!(marker_of(&tree, items[4]).starts_with("6. "));
    assert_eq!(containers_reused(&d, &cache, 200.), 3);
    // A counter reset before every list: all are laid out again with the new numbers.
    d.styles.set(body, reset(10));
    assert_eq!(containers_reused(&d, &cache, 200.), 0);
    let tree = uncached_at(&d, 200.);
    assert_eq!(marker_of(&tree, items[2]), "14. ");
    assert_eq!(containers_reused(&d, &cache, 200.), 3);
    // A text edit in an item.
    let t = d.doc.children(items[3]).next().unwrap();
    assert!(d.doc.set_text(t, "an edited item "));
    assert_eq!(containers_reused(&d, &cache, 200.), 2);
    assert_eq!(containers_reused(&d, &cache, 200.), 3);
}

#[test]
fn a_scroll_root_beside_a_float_checks_the_narrowed_width_and_restores_the_float() {
    let mut d = Doc::new();
    let (_, body) = d.html_body();
    let f = d.el(body, "div", block());
    let root = d.el(
        body,
        "section",
        with(|s| {
            s.overflow_x = lode_css::Overflow::Auto;
            s.overflow_y = lode_css::Overflow::Auto;
        }),
    );
    for parent in [root, body] {
        let p = d.el(parent, "p", block());
        d.text(p, "text that wraps at a different width beside each float");
    }
    let cache = LayoutCache::with_only_block_reuse();
    for width in [30., 80., 17.5] {
        d.styles.set(
            f,
            with(|s| {
                s.float = lode_css::Float::Left;
                s.width = LPA::Px(width);
                s.height = LPA::Px(500.);
            }),
        );
        assert_eq!(containers_reused(&d, &cache, 200.), 0);
        assert_eq!(containers_reused(&d, &cache, 200.), 1);
    }
}

#[test]
fn exact_entries_check_control_state_marker_urls_and_text_effects() {
    let mut d = Doc::new();
    let (section, [p, _], _, _, _, other) = mixed_section(&mut d);
    let check = d.el(p, "input", inline_block(0.));
    d.doc.set_attribute(check, "type", "checkbox");
    let li = d.el(section, "li", block());
    d.text(li, "marked");
    let cache = LayoutCache::with_only_block_reuse();
    let styled = |url: &str, x: f32| {
        with(|s| {
            s.display = Display::FlowRootListItem;
            s.list_style_image = Some(url.into());
            s.text_emphasis_style = lode_css::TextEmphasisStyle::Text("*".into());
            s.text_shadow = vec![lode_css::TextShadow {
                offset_x: x,
                offset_y: 2.,
                blur: 0.,
                color: None,
            }];
        })
    };
    for (url, x) in [("a.png", 1.), ("b.png", 1.), ("b.png", 3.)] {
        d.styles.set(li, styled(url, x));
        assert_eq!(twice(&mut d, &cache, other), [0, 1]);
    }
    d.doc.set_attribute(check, "checked", "");
    assert_eq!(twice(&mut d, &cache, other), [0, 1]);
}

#[test]
fn float_after_loose_text_and_incoming_float_replay_the_same_state() {
    let mut d = Doc::new();
    let (_, body) = d.html_body();
    let float = |w| {
        with(|s| {
            s.float = lode_css::Float::Left;
            s.width = LPA::Px(w);
            s.height = LPA::Px(90.);
        })
    };
    let before = d.el(body, "div", float(15.));
    let section = d.el(body, "section", block());
    d.text(section, "one two three four five six");
    d.el(section, "aside", float(28.));
    let p = d.el(section, "p", block());
    d.text(p, "beside both");
    let next = d.el(body, "p", block());
    let t = d.text(next, "after");
    let cache = LayoutCache::with_only_block_reuse();
    assert_eq!(twice(&mut d, &cache, t), [0, 1]);
    d.styles.set(before, float(58.));
    assert_eq!(twice(&mut d, &cache, t), [0, 1]);
}
