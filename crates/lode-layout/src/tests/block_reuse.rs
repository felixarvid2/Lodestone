use super::{Doc, LPA, block, inline, layout_cached_at, uncached_at};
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
