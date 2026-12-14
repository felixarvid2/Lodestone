//! Kept boxes of blocks with inline elements (`crate::box_reuse`): reused when nothing they
//! were generated from changed, generated again when something did. Builds with debug
//! assertions also compare every reused box with the box generated again.

use lode_css::{Color, ComputedStyle, Display, PseudoElement};
use lode_dom::NodeId;

use super::{Doc, block, inline, layout_cached_at, uncached_at};
use crate::LayoutCache;

/// The boxes reused by a layout of `d` with `cache`, which must equal a layout from scratch.
fn reused(d: &Doc, cache: &LayoutCache) -> u64 {
    let before = cache.reused_boxes();
    assert!(layout_cached_at(d, 200., cache) == uncached_at(d, 200.));
    cache.reused_boxes() - before
}

fn with(f: impl FnOnce(&mut ComputedStyle)) -> ComputedStyle {
    let mut s = inline();
    f(&mut s);
    s
}

fn background() -> ComputedStyle {
    with(|s| s.background_color = Color::rgb(200, 200, 200))
}

/// A body of two paragraphs `text <em><b>b</b></em> <code><i>code</i></code> text <u><span>
/// </span></u>`, where `code` and the empty `span` have a background (an inline box of their own)
/// and `em`, `b`, `i` and `u` have none: (body, the paragraphs, the `em`, `b`, `code` and `u` of
/// the first). `em`, `code` and `u` have no text children, so what they generate is checked
/// through their own styles only.
fn two_paragraphs(d: &mut Doc) -> (NodeId, [NodeId; 2], [NodeId; 4]) {
    let (_, body) = d.html_body();
    let mut ps = [body; 2];
    let mut first = [body; 4];
    for (i, p) in ps.iter_mut().enumerate() {
        *p = d.el(body, "p", block());
        d.text(*p, "text ");
        let em = d.el(*p, "em", inline());
        let b = d.el(em, "b", inline());
        d.text(b, "b");
        d.text(*p, " ");
        let code = d.el(*p, "code", background());
        let i_ = d.el(code, "i", inline());
        d.text(i_, "code");
        d.text(*p, " text ");
        let u = d.el(*p, "u", inline());
        d.el(u, "span", background());
        if i == 0 {
            first = [em, b, code, u];
        }
    }
    (body, ps, first)
}

#[test]
fn blocks_with_inline_elements_are_kept_whole() {
    let mut d = Doc::new();
    let (_, [p, _], [_, b, ..]) = two_paragraphs(&mut d);
    let cache = LayoutCache::with_block_reuse();
    assert_eq!(reused(&d, &cache), 0);
    // The body and both paragraphs.
    assert_eq!(reused(&d, &cache), 3);
    // Text edits inside the inline elements keep the nodes: the boxes do not hold text.
    let t = d.doc.children(b).next().unwrap();
    assert!(d.doc.set_text(t, "bold words that wrap at this width"));
    assert_eq!(reused(&d, &cache), 3);
    // A new style for the `b` that changes nothing it generates: its text item is derived
    // from the old allocation, so the first paragraph is generated again.
    d.styles.set(b, inline());
    assert_eq!(reused(&d, &cache), 1);
    assert_eq!(reused(&d, &cache), 3);
    // A new style for the paragraph itself.
    d.styles.set(p, block());
    assert_eq!(reused(&d, &cache), 1);
    assert_eq!(reused(&d, &cache), 3);
}

/// Edits that change what the first paragraph generates, mostly without changing the style
/// allocation of its `b` (whose text item's style would still match), each of which must make
/// box generation generate the paragraph again.
#[test]
fn an_inline_element_that_generates_something_else_is_not_reused() {
    type Edit = fn(&mut Doc, [NodeId; 4]);
    let edits: [(&str, Edit); 11] = [
        (
            "a new text node in place of the old one",
            |d, [_, b, ..]| {
                let t = d.doc.children(b).next().unwrap();
                d.doc.detach(t);
                let t = d.doc.create_text("b");
                d.doc.append_child(b, t).unwrap();
            },
        ),
        ("opacity around the text", |d, [em, ..]| {
            d.styles.set(em, with(|s| s.opacity = 0.5));
        }),
        ("opacity around an empty inline box", |d, [.., u]| {
            d.styles.set(u, with(|s| s.opacity = 0.5));
        }),
        ("an inline box around the text", |d, [em, ..]| {
            d.styles.set(em, background());
        }),
        ("an inline box that goes away", |d, [_, _, code, _]| {
            d.styles.set(code, inline());
        }),
        ("::before", |d, [em, ..]| {
            let mut s = inline();
            s.content = Some(std::sync::Arc::from([lode_css::ContentItem::Text(
                "B".into(),
            )]));
            d.styles.set_pseudo(em, PseudoElement::Before, s);
        }),
        ("::after", |d, [em, ..]| {
            let mut s = inline();
            s.content = Some(std::sync::Arc::from([lode_css::ContentItem::Text(
                "A".into(),
            )]));
            d.styles.set_pseudo(em, PseudoElement::After, s);
        }),
        ("display: inline-block", |d, [em, ..]| {
            d.styles.set(em, with(|s| s.display = Display::InlineBlock));
        }),
        ("display: contents", |d, [em, ..]| {
            d.styles.set(em, with(|s| s.display = Display::Contents));
        }),
        ("a <br>", |d, [em, ..]| {
            let br = d.el(em, "br", inline());
            let _ = br;
        }),
        ("an <img>", |d, [em, ..]| {
            let img = d.el(em, "img", inline());
            let _ = img;
        }),
    ];
    for (what, edit) in edits {
        let mut d = Doc::new();
        let (_, _, first) = two_paragraphs(&mut d);
        let cache = LayoutCache::with_block_reuse();
        reused(&d, &cache);
        assert_eq!(reused(&d, &cache), 3, "{what}");
        edit(&mut d, first);
        // Only the second paragraph: the body fails on its way to the first one.
        assert_eq!(reused(&d, &cache), 1, "{what}");
    }
}

/// An empty inline element with its own font size gets an inline box (it still sets up a strut);
/// with a child it has none. The child is new, so the check of the element's children already
/// fails; an empty element whose font size changes without a new allocation cannot happen.
/// Moving the child out again brings the inline box back, with the same styles throughout.
#[test]
fn an_empty_inline_element_with_its_own_font_size_keeps_its_box_only_while_empty() {
    let mut d = Doc::new();
    let (_, body) = d.html_body();
    let p = d.el(body, "p", block());
    d.text(p, "a ");
    let span = d.el(p, "span", with(|s| s.font_size = 30.0));
    d.text(p, " b");
    let other = d.el(body, "p", block());
    let t = d.text(other, "other");
    let cache = LayoutCache::with_block_reuse();
    reused(&d, &cache);
    assert_eq!(reused(&d, &cache), 3);
    d.doc.detach(t);
    d.doc.append_child(span, t).unwrap();
    assert_eq!(reused(&d, &cache), 0);
    assert_eq!(reused(&d, &cache), 3);
    d.doc.detach(t);
    d.doc.append_child(other, t).unwrap();
    assert_eq!(reused(&d, &cache), 0);
    assert_eq!(reused(&d, &cache), 3);
}

/// A kept block whose inline elements are nested deeper than box generation goes once the
/// block is moved down is not reused: the walk stops at [`crate::box_gen::MAX_DEPTH`] as box
/// generation does.
#[test]
fn inline_elements_moved_too_deep_are_cut_off_as_box_generation_cuts_them() {
    std::thread::Builder::new()
        .stack_size(256 << 20)
        .spawn(|| {
            let mut d = Doc::new();
            let (_, body) = d.html_body();
            let p = d.el(body, "p", block());
            let mut at = p;
            for _ in 0..crate::box_gen::MAX_DEPTH - 8 {
                at = d.el(at, "span", inline());
            }
            d.text(at, "x");
            let cache = LayoutCache::with_block_reuse();
            reused(&d, &cache);
            assert_eq!(reused(&d, &cache), 2);
            let mut at = body;
            for _ in 0..8 {
                at = d.el(at, "div", block());
            }
            d.doc.detach(p);
            d.doc.append_child(at, p).unwrap();
            assert_eq!(reused(&d, &cache), 0);
        })
        .unwrap()
        .join()
        .unwrap();
}

/// Many empty inline elements cost checks: a block of more of them than one box generation may
/// check is generated again (and still laid out right).
#[test]
fn the_inline_elements_of_a_block_count_against_the_check_budget() {
    let mut d = Doc::new();
    let (_, body) = d.html_body();
    let p = d.el(body, "p", block());
    for _ in 0..crate::box_reuse::MAX_CHECKS {
        d.el(p, "span", inline());
    }
    d.text(p, "x");
    let cache = LayoutCache::with_block_reuse();
    reused(&d, &cache);
    assert_eq!(reused(&d, &cache), 0);
}
