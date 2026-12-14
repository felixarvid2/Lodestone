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
    let cache = LayoutCache::with_block_reuse();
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
    assert_eq!(containers_reused(&d, &cache, 150.), 1);
    assert_eq!(containers_reused(&d, &cache, 150.), 1);
}

#[test]
fn moved_and_reordered_containers_are_laid_out_again() {
    let mut d = Doc::new();
    let (body, [s1, _], _) = two_sections(&mut d, block(), block());
    let cache = LayoutCache::with_block_reuse();
    containers_reused(&d, &cache, 200.);
    // An empty block before the sections: nothing moves, but every tree-order key does (copied
    // into the reused boxes). The body has another child now, so the sections are reused one by
    // one; then the body as a whole (an empty block is a text block laid out in place).
    let empty = d.doc.create_element("div", vec![]);
    d.doc.insert_before(body, empty, Some(s1)).unwrap();
    d.styles.set(empty, block());
    assert_eq!(containers_reused(&d, &cache, 200.), 2);
    assert_eq!(containers_reused(&d, &cache, 200.), 1);
    // It grows: both sections move down, and back up, and down again: the entries hold the
    // results at the last two positions.
    d.styles.set(empty, sized(13.));
    assert_eq!(containers_reused(&d, &cache, 200.), 0);
    d.styles.set(empty, block());
    assert_eq!(containers_reused(&d, &cache, 200.), 2);
    d.styles.set(empty, sized(13.));
    assert_eq!(containers_reused(&d, &cache, 200.), 2);
    d.styles.set(empty, sized(14.));
    assert_eq!(containers_reused(&d, &cache, 200.), 0);
    // A section moves to the end.
    d.doc.append_child(body, s1).unwrap();
    assert_eq!(containers_reused(&d, &cache, 200.), 0);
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
    let cache = LayoutCache::with_block_reuse();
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
    let cache = LayoutCache::with_block_reuse();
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
    let cache = LayoutCache::with_block_reuse();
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
    let cache = LayoutCache::with_block_reuse();
    containers_reused(&d, &cache, 120.);
    assert_eq!(containers_reused(&d, &cache, 120.), 1);
    // The last section changed: the first two are reused, inside the article laid out again.
    d.doc.set_text(texts[2], "other words");
    assert_eq!(containers_reused(&d, &cache, 120.), 2);
    assert_eq!(containers_reused(&d, &cache, 120.), 1);
    // The first one grows: the others move and are laid out again, their text blocks reused.
    let hits = cache.reused_blocks();
    d.doc.set_text(
        texts[0],
        "some more words in a longer paragraph than before",
    );
    assert_eq!(containers_reused(&d, &cache, 120.), 0);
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
    let cache = LayoutCache::with_block_reuse();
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
    let cache = LayoutCache::with_block_reuse();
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
fn the_text_blocks_of_a_flex_item_are_still_reused() {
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
    let cache = LayoutCache::with_block_reuse();
    for reused in [0, 2] {
        let before = cache.reused_boxes();
        assert!(layout_cached_at(&d, 200., &cache) == uncached_at(&d, 200.));
        // The item's box is generated by the flex container, which takes no kept box: its
        // paragraphs are kept on their own.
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
    let cache = LayoutCache::with_block_reuse();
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
    // An `em` with a box of its own (an `Open` item): the paragraph holding it is not a text
    // block, so the section is laid out on every pass.
    d.styles.set(
        em,
        ComputedStyle {
            background_color: lode_css::Color::rgb(1, 2, 3),
            ..inline()
        },
    );
    assert_eq!(twice(&mut d, &cache, other), [0, 0]);
    // An `em` whose style (and so its text item's) holds a list an entry does not keep.
    d.styles.set(
        em,
        ComputedStyle {
            font_feature_settings: vec![lode_css::FontFeatureSetting {
                tag: *b"kern",
                value: 0,
            }],
            ..inline()
        },
    );
    assert_eq!(twice(&mut d, &cache, other), [0, 0]);
    d.styles.set(em, inline());
    assert_eq!(twice(&mut d, &cache, other), [0, 1]);
    // A text directly in the section, next to its blocks (an anonymous block): not reused.
    let loose = d.text(section, "loose text");
    assert_eq!(twice(&mut d, &cache, other), [0, 0]);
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
    let cache = LayoutCache::with_block_reuse();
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
    let cache = LayoutCache::with_block_reuse();
    containers_reused(&d, &cache, 300.);
    assert_eq!(twice(&mut d, &cache, other_text), [0, 0]);
    d.doc.set_text(long, "x".repeat(MAX_TEXT));
    assert_eq!(twice(&mut d, &cache, other_text), [0, 1]);
}
