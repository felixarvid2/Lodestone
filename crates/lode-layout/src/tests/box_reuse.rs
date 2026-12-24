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

/// A body of two paragraphs `a<br>b <em>c<br>d</em>` and `<br>` (a paragraph of a line break
/// alone): (body, the paragraphs, the first paragraph's `<br>`, `em` and the `em`'s `<br>`).
fn paragraphs_with_line_breaks(d: &mut Doc) -> (NodeId, [NodeId; 2], [NodeId; 3]) {
    let (_, body) = d.html_body();
    let p = d.el(body, "p", block());
    d.text(p, "a");
    let br = d.el(p, "br", inline());
    d.text(p, "b ");
    let em = d.el(p, "em", inline());
    d.text(em, "c");
    let inner = d.el(em, "br", inline());
    d.text(em, "d");
    let alone = d.el(body, "p", block());
    d.el(alone, "br", inline());
    (body, [p, alone], [br, em, inner])
}

#[test]
fn blocks_with_line_breaks_are_kept_whole() {
    let mut d = Doc::new();
    let (_, [p, _], [br, em, inner]) = paragraphs_with_line_breaks(&mut d);
    let cache = LayoutCache::with_block_reuse();
    assert_eq!(reused(&d, &cache), 0);
    // The body and both paragraphs.
    assert_eq!(reused(&d, &cache), 3);
    // A `<br>` inside an inline box.
    d.styles.set(em, background());
    assert_eq!(reused(&d, &cache), 1);
    assert_eq!(reused(&d, &cache), 3);
    // A `<br>` replaced by a new `<br>` node generates the same line break.
    let fresh = d.doc.create_element("br", vec![]);
    d.doc.insert_before(p, fresh, Some(br)).unwrap();
    d.styles.set(fresh, inline());
    d.doc.detach(br);
    assert_eq!(reused(&d, &cache), 3);
    // A `<br>`'s other properties are not part of its line break: its style is not read.
    d.styles
        .set(inner, with(|s| s.color = Color::rgb(200, 0, 0)));
    assert_eq!(reused(&d, &cache), 3);
    // Children of a `<br>` (possible through the DOM) generate nothing.
    d.text(inner, "never shown");
    assert_eq!(reused(&d, &cache), 3);
}

/// A `<br>` with `clear` next to a float: the line after it goes below the float, so a paragraph
/// whose line break gets another `clear` is generated again, and one that keeps it is reused.
#[test]
fn a_line_break_with_another_clear_is_generated_again() {
    let mut d = Doc::new();
    let (_, body) = d.html_body();
    d.el(
        body,
        "div",
        ComputedStyle {
            float: lode_css::Float::Left,
            width: lode_css::LengthPercentageAuto::Px(40.0),
            height: lode_css::LengthPercentageAuto::Px(60.0),
            ..block()
        },
    );
    let p = d.el(body, "p", block());
    d.text(p, "before");
    let br = d.el(p, "br", inline());
    d.text(p, "after");
    let cache = LayoutCache::with_block_reuse();
    reused(&d, &cache);
    // The body, the float and the paragraph.
    assert_eq!(reused(&d, &cache), 3);
    for clear in [
        lode_css::Clear::Both,
        lode_css::Clear::Left,
        lode_css::Clear::None,
    ] {
        d.styles.set(br, with(|s| s.clear = clear));
        assert!(reused(&d, &cache) < 3, "{clear:?}");
        assert_eq!(reused(&d, &cache), 3, "{clear:?}");
    }
}

/// A `<br>` is a line break whatever its `display`, `float` and `position`.
#[test]
fn a_line_break_with_another_kind_of_box_is_reused() {
    let mut d = Doc::new();
    let (_, _, [br, ..]) = paragraphs_with_line_breaks(&mut d);
    let cache = LayoutCache::with_block_reuse();
    reused(&d, &cache);
    let changes: [fn(&mut ComputedStyle); 4] = [
        |s| s.display = Display::Block,
        |s| s.display = Display::InlineBlock,
        |s| s.float = lode_css::Float::Left,
        |s| s.position = lode_css::Position::Absolute,
    ];
    for change in changes {
        d.styles.set(br, with(change));
        assert_eq!(reused(&d, &cache), 3);
    }
}

/// Edits of the line breaks of the first paragraph that change what it generates, each of which
/// must make box generation generate it again.
#[test]
fn a_line_break_that_generates_something_else_is_not_reused() {
    type Edit = fn(&mut Doc, NodeId, [NodeId; 3]);
    let edits: [(&str, Edit); 11] = [
        ("a <br> added", |d, p, _| {
            d.el(p, "br", inline());
        }),
        ("a <br> added inside the em", |d, _, [_, em, _]| {
            d.el(em, "br", inline());
        }),
        ("a <br> removed", |d, _, [br, ..]| d.doc.detach(br)),
        ("the em's <br> removed", |d, _, [.., inner]| {
            d.doc.detach(inner)
        }),
        ("a <br> moved after the next text", |d, p, [br, em, _]| {
            d.doc.detach(br);
            d.doc.insert_before(p, br, Some(em)).unwrap();
        }),
        ("a <br> moved into the em", |d, _, [br, em, inner]| {
            d.doc.detach(br);
            d.doc.insert_before(em, br, Some(inner)).unwrap();
        }),
        ("a <br> moved out of the em", |d, p, [br, em, inner]| {
            d.doc.detach(inner);
            d.doc.insert_before(p, inner, Some(em)).unwrap();
            let _ = br;
        }),
        ("clear: left", |d, _, [br, ..]| {
            d.styles.set(br, with(|s| s.clear = lode_css::Clear::Left));
        }),
        ("display: none", |d, _, [br, ..]| {
            d.styles.set(br, with(|s| s.display = Display::None));
        }),
        ("display: contents", |d, _, [br, ..]| {
            d.styles.set(br, with(|s| s.display = Display::Contents));
        }),
        ("an SVG br", |d, p, [br, ..]| {
            let svg = d
                .doc
                .create_element_in("br", lode_dom::Namespace::Svg, vec![]);
            d.doc.insert_before(p, svg, Some(br)).unwrap();
            d.styles.set(svg, inline());
            d.doc.detach(br);
        }),
    ];
    for (what, edit) in edits {
        let mut d = Doc::new();
        let (_, [p, _], brs) = paragraphs_with_line_breaks(&mut d);
        let cache = LayoutCache::with_block_reuse();
        reused(&d, &cache);
        assert_eq!(reused(&d, &cache), 3, "{what}");
        edit(&mut d, p, brs);
        // Only the second paragraph: the body fails on its way to the first one.
        assert_eq!(reused(&d, &cache), 1, "{what}");
    }
}

/// A `<br>` moved from one paragraph to the next keeps every item of both in order but one: both
/// paragraphs are generated again.
#[test]
fn a_line_break_moved_to_the_next_paragraph_is_not_reused_in_either() {
    let mut d = Doc::new();
    let (body, [_, alone], [br, ..]) = paragraphs_with_line_breaks(&mut d);
    let cache = LayoutCache::with_block_reuse();
    reused(&d, &cache);
    assert_eq!(reused(&d, &cache), 3);
    d.doc.detach(br);
    d.doc.append_child(alone, br).unwrap();
    assert_eq!(reused(&d, &cache), 0);
    assert_eq!(reused(&d, &cache), 3);
    let _ = body;
}

/// A `<br>` with a counter property changes the counters that content after the block reads: the
/// block is generated again (and the counter applied), here with `counter-increment`, read by a
/// `::before` after the block.
#[test]
fn a_line_break_with_a_counter_is_not_reused() {
    let mut d = Doc::new();
    let (body, _, [br, ..]) = paragraphs_with_line_breaks(&mut d);
    let after = d.el(body, "p", block());
    d.text(after, "after");
    let mut s = inline();
    s.content = Some(std::sync::Arc::from([lode_css::ContentItem::Counter {
        name: "n".into(),
        style: lode_css::ListStyleType::Decimal,
    }]));
    d.styles.set_pseudo(after, PseudoElement::Before, s);
    let cache = LayoutCache::with_block_reuse();
    reused(&d, &cache);
    // The two paragraphs with line breaks (the third has a `::before`).
    assert_eq!(reused(&d, &cache), 2);
    d.styles.set(
        br,
        with(|s| {
            s.counter_increment = vec![lode_css::CounterOp {
                name: "n".into(),
                value: 3,
            }]
            .into();
        }),
    );
    assert_eq!(reused(&d, &cache), 1);
    assert_eq!(reused(&d, &cache), 1);
}

/// Line breaks cost checks: blocks of more of them than one box generation may check are
/// generated again (and still laid out right). A block holds at most
/// [`crate::box_reuse::MAX_ITEMS`] items, so the line breaks are spread over many blocks.
#[test]
fn the_line_breaks_of_blocks_count_against_the_check_budget() {
    let mut d = Doc::new();
    let (_, body) = d.html_body();
    let per_block = crate::box_reuse::MAX_ITEMS - 1;
    let blocks = crate::box_reuse::MAX_CHECKS / per_block + 8;
    for _ in 0..blocks {
        let p = d.el(body, "p", block());
        d.text(p, "x");
        for _ in 0..per_block - 1 {
            d.el(p, "br", inline());
        }
    }
    let cache = LayoutCache::with_block_reuse();
    reused(&d, &cache);
    let r = reused(&d, &cache);
    assert!(r < 1 + blocks as u64, "{r} of {} boxes reused", 1 + blocks);
}

/// An empty inline element with an inline box (an `Open` and a `Close` item) replaced by two
/// `<br>`: as many items as before, the same text around them, but line breaks in their place.
#[test]
fn line_breaks_in_place_of_other_items_are_not_reused() {
    let mut d = Doc::new();
    let (_, body) = d.html_body();
    let p = d.el(body, "p", block());
    d.text(p, "a");
    let code = d.el(p, "code", background());
    d.text(p, "b");
    let cache = LayoutCache::with_block_reuse();
    reused(&d, &cache);
    assert_eq!(reused(&d, &cache), 2);
    let first = d.doc.create_element("br", vec![]);
    d.doc.insert_before(p, first, Some(code)).unwrap();
    d.styles.set(first, inline());
    let second = d.doc.create_element("br", vec![]);
    d.doc.insert_before(p, second, Some(code)).unwrap();
    d.styles.set(second, inline());
    d.doc.detach(code);
    assert_eq!(reused(&d, &cache), 0);
    assert_eq!(reused(&d, &cache), 2);
}

/// A body of a paragraph `a <span>b <i>c</i><div>d</div></span> e` where the `span` is an
/// `inline-block` holding text, an inline element and a block, and a second paragraph: (the
/// paragraph, the `span`, the `i` and the `div`).
fn a_paragraph_with_an_inline_block(d: &mut Doc) -> [NodeId; 4] {
    let (_, body) = d.html_body();
    let p = d.el(body, "p", block());
    d.text(p, "a ");
    let ib = d.el(p, "span", with(|s| s.display = Display::InlineBlock));
    d.text(ib, "b ");
    let i = d.el(ib, "i", inline());
    d.text(i, "c");
    let div = d.el(ib, "div", block());
    d.text(div, "d");
    d.text(p, " e");
    let other = d.el(body, "p", block());
    d.text(other, "other");
    [p, ib, i, div]
}

#[test]
fn inline_blocks_are_kept_with_their_block() {
    let mut d = Doc::new();
    let [p, ib, i, div] = a_paragraph_with_an_inline_block(&mut d);
    let cache = LayoutCache::with_block_reuse();
    assert_eq!(reused(&d, &cache), 0);
    // The body, both paragraphs, the inline-block, its anonymous block and its `div`.
    assert_eq!(reused(&d, &cache), 6);
    // Text edits keep the nodes; the inline-block's sizes are measured again.
    let t = d.doc.children(div).next().unwrap();
    assert!(d.doc.set_text(t, "a longer text in the inline-block"));
    assert_eq!(reused(&d, &cache), 6);
    let t = d.doc.children(i).next().unwrap();
    assert!(d.doc.set_text(t, "x"));
    assert_eq!(reused(&d, &cache), 6);
    // A new style for the inline-block itself.
    d.styles.set(ib, with(|s| s.display = Display::InlineBlock));
    assert_eq!(reused(&d, &cache), 1);
    assert_eq!(reused(&d, &cache), 6);
    let _ = p;
}

/// Edits of the inline-block's subtree, or of what is around it, that change what the first
/// paragraph generates: it is generated again.
#[test]
fn an_inline_block_with_a_changed_descendant_is_not_reused() {
    type Edit = fn(&mut Doc, [NodeId; 4]);
    let edits: [(&str, Edit); 7] = [
        ("a new style for a descendant block", |d, [.., div]| {
            d.styles.set(div, block());
        }),
        ("a new style for a descendant inline", |d, [_, _, i, _]| {
            d.styles.set(i, inline());
        }),
        ("an element added to a descendant", |d, [.., div]| {
            let b = d.el(div, "b", inline());
            d.text(b, "f");
        }),
        ("a descendant moved out", |d, [p, _, i, _]| {
            d.doc.detach(i);
            d.doc.append_child(p, i).unwrap();
        }),
        ("a descendant removed", |d, [.., div]| d.doc.detach(div)),
        ("display: inline", |d, [_, ib, ..]| {
            d.styles.set(ib, inline());
        }),
        ("opacity around the inline-block", |d, [p, ib, ..]| {
            let em = d.doc.create_element("em", vec![]);
            d.doc.insert_before(p, em, Some(ib)).unwrap();
            d.styles.set(em, with(|s| s.opacity = 0.5));
            d.doc.detach(ib);
            d.doc.append_child(em, ib).unwrap();
        }),
    ];
    for (what, edit) in edits {
        let mut d = Doc::new();
        let nodes = a_paragraph_with_an_inline_block(&mut d);
        let cache = LayoutCache::with_block_reuse();
        reused(&d, &cache);
        assert_eq!(reused(&d, &cache), 6, "{what}");
        edit(&mut d, nodes);
        // Only the second paragraph: the body fails on its way to the first one.
        assert_eq!(reused(&d, &cache), 1, "{what}");
    }
}

/// A body of a `div` `a <em>b</em> <p>c</p> d <p>e</p>` (blocks between runs of inline content,
/// which get anonymous blocks) and a paragraph: (the `div`, the `em`, the `div`'s paragraphs).
fn a_container_with_anonymous_blocks(d: &mut Doc) -> [NodeId; 4] {
    let (_, body) = d.html_body();
    let div = d.el(body, "div", block());
    d.text(div, "a ");
    let em = d.el(div, "em", inline());
    d.text(em, "b");
    d.text(div, " ");
    let p = d.el(div, "p", block());
    d.text(p, "c");
    d.text(div, " d ");
    let q = d.el(div, "p", block());
    d.text(q, "e");
    let other = d.el(body, "p", block());
    d.text(other, "other");
    [div, em, p, q]
}

#[test]
fn containers_with_anonymous_blocks_are_kept_whole() {
    let mut d = Doc::new();
    let [div, em, ..] = a_container_with_anonymous_blocks(&mut d);
    let cache = LayoutCache::with_block_reuse();
    assert_eq!(reused(&d, &cache), 0);
    // The body, the `div`, its two anonymous blocks and two paragraphs, and the last paragraph.
    assert_eq!(reused(&d, &cache), 7);
    // Text edits keep the nodes.
    let t = d.doc.children(em).next().unwrap();
    assert!(d.doc.set_text(t, "more words"));
    assert_eq!(reused(&d, &cache), 7);
    // A new style for the `div`: its paragraphs and the last one are reused on their own.
    d.styles.set(div, block());
    assert_eq!(reused(&d, &cache), 3);
    assert_eq!(reused(&d, &cache), 7);
}

/// Edits that change the anonymous blocks of the `div` (or whether it has any): the `div` is
/// generated again, its paragraphs are taken on their own when they did not change.
#[test]
fn changed_anonymous_blocks_are_not_reused() {
    type Edit = fn(&mut Doc, [NodeId; 4]);
    let edits: [(&str, Edit, u64); 9] = [
        // The paragraph is now inside a run; the `em` is a child of the paragraph.
        (
            "an inline moved into a block",
            |d, [_, em, p, _]| {
                d.doc.detach(em);
                d.doc.append_child(p, em).unwrap();
            },
            2,
        ),
        // The paragraph's own box is still taken (block-in-inline).
        (
            "a block moved into an inline",
            |d, [_, em, p, _]| {
                d.doc.detach(p);
                d.doc.append_child(em, p).unwrap();
            },
            3,
        ),
        (
            "an inline moved from one run to the other",
            |d, [div, em, _, q]| {
                d.doc.detach(em);
                d.doc.insert_before(div, em, Some(q)).unwrap();
            },
            3,
        ),
        (
            "a block moved to the end",
            |d, [div, _, p, _]| {
                d.doc.detach(p);
                d.doc.append_child(div, p).unwrap();
            },
            3,
        ),
        (
            "a run made blank",
            |d, [div, em, ..]| {
                d.doc.detach(em);
                let t = d.doc.children(div).next().unwrap();
                assert!(d.doc.set_text(t, " "));
            },
            3,
        ),
        (
            "a blank run made non-blank",
            |d, [div, ..]| {
                d.text(div, "f");
            },
            3,
        ),
        (
            "the last block removed",
            |d, [_, _, _, q]| d.doc.detach(q),
            2,
        ),
        (
            "every block removed",
            |d, [_, _, p, q]| {
                d.doc.detach(p);
                d.doc.detach(q);
            },
            1,
        ),
        (
            "an inline made a block",
            |d, [_, em, ..]| d.styles.set(em, block()),
            3,
        ),
    ];
    for (what, edit, after) in edits {
        let mut d = Doc::new();
        let nodes = a_container_with_anonymous_blocks(&mut d);
        let cache = LayoutCache::with_block_reuse();
        reused(&d, &cache);
        assert_eq!(reused(&d, &cache), 7, "{what}");
        edit(&mut d, nodes);
        assert_eq!(reused(&d, &cache), after, "{what}");
    }
}

/// A `::before` or `::after` style with `content: <items>`.
fn generated(items: Vec<lode_css::ContentItem>) -> ComputedStyle {
    let mut s = inline();
    s.content = Some(std::sync::Arc::from(items));
    s
}

fn string(t: &str) -> lode_css::ContentItem {
    lode_css::ContentItem::Text(t.into())
}

/// A body of a paragraph `a <em>b</em> c` with a `::before` of strings and an `em` with an
/// `::after` of a string, and a second paragraph: (the paragraph, the `em`).
fn a_paragraph_with_generated_text(d: &mut Doc) -> [NodeId; 2] {
    let (_, body) = d.html_body();
    let p = d.el(body, "p", block());
    d.text(p, "a ");
    let em = d.el(p, "em", inline());
    d.text(em, "b");
    d.text(p, " c");
    d.styles.set_pseudo(
        p,
        PseudoElement::Before,
        generated(vec![string("Note"), string(": ")]),
    );
    d.styles
        .set_pseudo(em, PseudoElement::After, generated(vec![string(" (e)")]));
    let other = d.el(body, "p", block());
    d.text(other, "other");
    [p, em]
}

#[test]
fn blocks_with_generated_strings_are_kept_whole() {
    let mut d = Doc::new();
    let [_, em] = a_paragraph_with_generated_text(&mut d);
    let cache = LayoutCache::with_block_reuse();
    assert_eq!(reused(&d, &cache), 0);
    // The body and both paragraphs.
    assert_eq!(reused(&d, &cache), 3);
    let t = d.doc.children(em).next().unwrap();
    assert!(d.doc.set_text(t, "more words"));
    assert_eq!(reused(&d, &cache), 3);
    // An empty string generates nothing.
    d.styles
        .set_pseudo(em, PseudoElement::After, generated(vec![string("")]));
    assert_eq!(reused(&d, &cache), 1);
    assert_eq!(reused(&d, &cache), 3);
}

/// Edits of the generated content of the first paragraph, or of what it reads: it is generated
/// again.
#[test]
fn changed_generated_content_is_not_reused() {
    type Edit = fn(&mut Doc, [NodeId; 2]);
    let edits: [(&str, Edit); 6] = [
        ("a changed content string", |d, [p, _]| {
            d.styles.set_pseudo(
                p,
                PseudoElement::Before,
                generated(vec![string("Note"), string("! ")]),
            );
        }),
        ("a changed string on an inline element", |d, [_, em]| {
            d.styles
                .set_pseudo(em, PseudoElement::After, generated(vec![string(" (f)")]));
        }),
        ("a new ::after", |d, [p, _]| {
            d.styles
                .set_pseudo(p, PseudoElement::After, generated(vec![string(" end")]));
        }),
        ("a counter property on the pseudo-element", |d, [p, _]| {
            let mut s = generated(vec![string("Note: ")]);
            s.counter_increment = vec![lode_css::CounterOp {
                name: "n".into(),
                value: 1,
            }]
            .into();
            d.styles.set_pseudo(p, PseudoElement::Before, s);
        }),
        ("display: block", |d, [_, em]| {
            let mut s = generated(vec![string(" (e)")]);
            s.display = Display::Block;
            d.styles.set_pseudo(em, PseudoElement::After, s);
        }),
        ("an inline box", |d, [p, _]| {
            let mut s = generated(vec![string("Note: ")]);
            s.background_color = Color::rgb(200, 200, 200);
            d.styles.set_pseudo(p, PseudoElement::Before, s);
        }),
    ];
    for (what, edit) in edits {
        let mut d = Doc::new();
        let nodes = a_paragraph_with_generated_text(&mut d);
        let cache = LayoutCache::with_block_reuse();
        reused(&d, &cache);
        assert_eq!(reused(&d, &cache), 3, "{what}");
        edit(&mut d, nodes);
        // Only the second paragraph: the body fails on its way to the first one.
        assert_eq!(reused(&d, &cache), 1, "{what}");
    }
}

fn counter(name: &str) -> lode_css::ContentItem {
    lode_css::ContentItem::Counter {
        name: name.into(),
        style: lode_css::ListStyleType::Decimal,
    }
}

fn op(name: &str, value: i32) -> Vec<lode_css::CounterOp> {
    vec![lode_css::CounterOp {
        name: name.into(),
        value,
    }]
}

/// The text of `el`'s block, laid out from scratch: its fragments' texts, line after line.
fn block_text(d: &Doc, el: NodeId) -> String {
    let tree = uncached_at(d, 200.);
    let b = super::get(&tree, el);
    b.lines
        .iter()
        .flat_map(|l| l.fragments.iter().map(|f| f.text.to_string()))
        .collect()
}

/// A body that resets `n`, a paragraph that increments it, a paragraph with an `em` whose
/// `::before` shows `counter(n)` and a paragraph with an `::after` of `attr(title)`: (the body,
/// the paragraphs). A kept body fails its check at the first paragraph (counter properties below
/// the root of a kept box) unless it fails before (its children are checked last to first),
/// and the paragraphs not on the way are taken on their own.
fn paragraphs_with_counters_and_attributes(d: &mut Doc) -> (NodeId, [NodeId; 3]) {
    let (_, body) = d.html_body();
    d.styles.set(
        body,
        ComputedStyle {
            counter_reset: op("n", 0).into(),
            ..block()
        },
    );
    let first = d.el(
        body,
        "p",
        ComputedStyle {
            counter_increment: op("n", 1).into(),
            ..block()
        },
    );
    d.text(first, "first");
    let p = d.el(body, "p", block());
    let em = d.el(p, "em", inline());
    d.text(em, "a");
    d.styles.set_pseudo(
        em,
        PseudoElement::Before,
        generated(vec![string("("), counter("n"), string(") ")]),
    );
    let q = d.el(body, "p", block());
    d.text(q, "b");
    d.doc.set_attribute(q, "title", "one");
    d.styles.set_pseudo(
        q,
        PseudoElement::After,
        generated(vec![lode_css::ContentItem::Attr("title".into())]),
    );
    (body, [first, p, q])
}

/// Generated content that reads counters or attributes is kept, and its text is computed again
/// when its box is taken: a counter that changes before the block, or an attribute of the
/// element, changes the text of the reused box as it changes a fresh one.
#[test]
fn generated_counters_and_attributes_are_kept_and_computed_anew() {
    let mut d = Doc::new();
    let (_, [first, p, q]) = paragraphs_with_counters_and_attributes(&mut d);
    let cache = LayoutCache::with_block_reuse();
    assert_eq!(reused(&d, &cache), 0);
    // The second and third paragraphs.
    assert_eq!(reused(&d, &cache), 2);
    assert_eq!(block_text(&d, p), "(1) a");
    // The counter changes before the paragraph that shows it: the paragraph is reused with its
    // new number.
    d.styles.set(
        first,
        ComputedStyle {
            counter_increment: op("n", 3).into(),
            ..block()
        },
    );
    assert_eq!(reused(&d, &cache), 2);
    assert_eq!(block_text(&d, p), "(3) a");
    // The first paragraph removed: the paragraphs are reused on their own (the body's children
    // changed), then the body whole, the counter text computed in its walk.
    d.doc.detach(first);
    assert_eq!(reused(&d, &cache), 2);
    assert_eq!(block_text(&d, p), "(0) a");
    assert_eq!(reused(&d, &cache), 3);
    // A new attribute value: the paragraph is reused with the new text.
    assert!(d.doc.set_attribute(q, "title", "two"));
    assert_eq!(reused(&d, &cache), 3);
    assert_eq!(block_text(&d, q), "btwo");
    // No attribute: the `::after` generates nothing, and the kept item is not used (the
    // body fails on its way to the paragraph).
    assert!(d.doc.remove_attribute(q, "title"));
    assert_eq!(reused(&d, &cache), 1);
    assert_eq!(reused(&d, &cache), 3);
    assert!(d.doc.set_attribute(q, "title", "three"));
    assert_eq!(reused(&d, &cache), 1);
    assert_eq!(reused(&d, &cache), 3);
    assert_eq!(block_text(&d, q), "bthree");
}

/// Generated content that would instantiate a counter (none of its name is in scope) or reads an
/// image is generated again: instantiating depends on the counter frames, which the check does
/// not enter.
#[test]
fn generated_counters_out_of_scope_are_not_reused() {
    let mut d = Doc::new();
    let (body, [_, p, _]) = paragraphs_with_counters_and_attributes(&mut d);
    let cache = LayoutCache::with_block_reuse();
    reused(&d, &cache);
    assert_eq!(reused(&d, &cache), 2);
    // `m` is in scope nowhere: the body fails at the second paragraph, the first and third are
    // taken on their own.
    let em = d.doc.children(p).next().unwrap();
    d.styles
        .set_pseudo(em, PseudoElement::Before, generated(vec![counter("m")]));
    assert_eq!(reused(&d, &cache), 2);
    assert_eq!(reused(&d, &cache), 2);
    // Now it is: reset by the body (whose new style has it generated again; the paragraphs are
    // taken on their own).
    d.styles.set(
        body,
        ComputedStyle {
            counter_reset: vec![
                lode_css::CounterOp {
                    name: "n".into(),
                    value: 0,
                },
                lode_css::CounterOp {
                    name: "m".into(),
                    value: 7,
                },
            ]
            .into(),
            ..block()
        },
    );
    assert_eq!(reused(&d, &cache), 3);
    assert_eq!(block_text(&d, p), "7a");
}

/// A body of paragraphs with quotes: `"a"` (`::before` an open quote, `::after` a close quote),
/// a paragraph `b <q>c</q>` whose `q` quotes and a paragraph that opens a quote it does not
/// close, inside a section: (the body, the section, the paragraphs, the `q`).
fn paragraphs_with_quotes(d: &mut Doc) -> (NodeId, NodeId, [NodeId; 3], NodeId) {
    let (_, body) = d.html_body();
    let section = d.el(body, "section", block());
    let open = || generated(vec![lode_css::ContentItem::OpenQuote]);
    let close = || generated(vec![lode_css::ContentItem::CloseQuote]);
    let a = d.el(section, "p", block());
    d.text(a, "a");
    d.styles.set_pseudo(a, PseudoElement::Before, open());
    d.styles.set_pseudo(a, PseudoElement::After, close());
    let b = d.el(section, "p", block());
    d.text(b, "b ");
    let q = d.el(b, "q", inline());
    d.text(q, "c");
    d.styles.set_pseudo(q, PseudoElement::Before, open());
    d.styles.set_pseudo(q, PseudoElement::After, close());
    let c = d.el(section, "p", block());
    d.text(c, "d");
    d.styles.set_pseudo(c, PseudoElement::Before, open());
    (body, section, [a, b, c], q)
}

/// Quotes change the quote depth for what follows, so their text is computed only in the walk of
/// a kept root's own inline content (in tree order): a block with quotes is kept on its own, and
/// its container is generated again. Its quotes are those of its place now.
#[test]
fn generated_quotes_are_kept_on_their_own_and_computed_anew() {
    let mut d = Doc::new();
    let (_, section, [a, b, c], _) = paragraphs_with_quotes(&mut d);
    let cache = LayoutCache::with_block_reuse();
    assert_eq!(reused(&d, &cache), 0);
    // The three paragraphs, not the section.
    assert_eq!(reused(&d, &cache), 3);
    assert_eq!(block_text(&d, a), "\u{201c}a\u{201d}");
    // A paragraph moved after the one that leaves a quote open: its quotes are nested now.
    d.doc.detach(a);
    d.doc.append_child(section, a).unwrap();
    assert_eq!(reused(&d, &cache), 3);
    assert_eq!(block_text(&d, a), "\u{2018}a\u{2019}");
    // An open quote inserted in front: every paragraph after it is reused with deeper quotes.
    let first = d.doc.create_element("p", vec![]);
    d.doc.insert_before(section, first, Some(b)).unwrap();
    d.styles.set(first, block());
    d.text(first, "x");
    d.styles.set_pseudo(
        first,
        PseudoElement::Before,
        generated(vec![lode_css::ContentItem::OpenQuote]),
    );
    assert_eq!(reused(&d, &cache), 3);
    assert_eq!(block_text(&d, c), "\u{2018}d");
    assert_eq!(reused(&d, &cache), 4);
}

/// A `::before` with `counter-increment: <name>` and `content: counter(<name>) ". "`, the usual
/// way to number headings.
fn numbered(name: &str) -> ComputedStyle {
    ComputedStyle {
        counter_increment: op(name, 1).into(),
        ..generated(vec![counter(name), string(". ")])
    }
}

/// A body that resets `h`, of three headings numbered by their `::before` (see [`numbered`])
/// with a paragraph after each: (the body, the headings, the paragraphs).
fn numbered_headings(d: &mut Doc) -> (NodeId, Vec<NodeId>, Vec<NodeId>) {
    let (_, body) = d.html_body();
    d.styles.set(
        body,
        ComputedStyle {
            counter_reset: op("h", 0).into(),
            ..block()
        },
    );
    let (mut hs, mut ps) = (Vec::new(), Vec::new());
    for (i, t) in ["a", "b", "c"].into_iter().enumerate() {
        let h = d.el(body, "h2", block());
        d.text(h, t);
        if i == 1 {
            let em = d.el(h, "em", inline());
            d.text(em, "!");
        }
        d.styles.set_pseudo(h, PseudoElement::Before, numbered("h"));
        hs.push(h);
        let p = d.el(body, "p", block());
        d.text(p, "text");
        ps.push(p);
    }
    (body, hs, ps)
}

/// Counter properties of a `::before` or `::after` are applied again when its box is taken, at
/// its place: headings numbered by their `::before` are reused and renumbered. A box with such a
/// pseudo-element is kept as a root only.
#[test]
fn pseudo_element_counter_properties_are_applied_anew() {
    let mut d = Doc::new();
    let (body, hs, _) = numbered_headings(&mut d);
    let cache = LayoutCache::with_block_reuse();
    assert_eq!(reused(&d, &cache), 0);
    // The headings and paragraphs, each on its own (the body is not kept whole).
    assert_eq!(reused(&d, &cache), 6);
    assert_eq!(block_text(&d, hs[2]), "3. c");
    // The first heading removed: the others are reused and renumbered.
    d.doc.detach(hs[0]);
    assert_eq!(reused(&d, &cache), 5);
    assert_eq!(block_text(&d, hs[1]), "1. b!");
    assert_eq!(block_text(&d, hs[2]), "2. c");
    // A heading inserted in front.
    let h = d.doc.create_element("h2", vec![]);
    d.doc.insert_before(body, h, Some(hs[1])).unwrap();
    d.styles.set(h, block());
    d.text(h, "new");
    d.styles.set_pseudo(h, PseudoElement::Before, numbered("h"));
    assert_eq!(reused(&d, &cache), 5);
    assert_eq!(block_text(&d, hs[2]), "3. c");
    assert_eq!(reused(&d, &cache), 6);
    // `counter-set` and a larger step on the new heading: the later ones follow it.
    d.styles.set_pseudo(
        h,
        PseudoElement::Before,
        ComputedStyle {
            counter_set: op("h", 10).into(),
            ..numbered("h")
        },
    );
    assert_eq!(reused(&d, &cache), 5);
    assert_eq!(block_text(&d, h), "10. new");
    assert_eq!(block_text(&d, hs[2]), "12. c");
    assert_eq!(reused(&d, &cache), 6);
}

/// A check that applied a pseudo-element's counter properties and then fails puts the counters
/// back: the heading is generated again, which applies them again, and the next heading keeps
/// its number. Removing the restore makes this fail.
#[test]
fn a_failed_check_puts_the_counters_back() {
    let mut d = Doc::new();
    let (_, hs, _) = numbered_headings(&mut d);
    let cache = LayoutCache::with_block_reuse();
    reused(&d, &cache);
    assert_eq!(reused(&d, &cache), 6);
    // The `em` of the second heading gets a new style allocation: its check fails after its
    // `::before` incremented `h`.
    let em = d.doc.children(hs[1]).nth(1).unwrap();
    d.styles.set(em, inline());
    assert_eq!(reused(&d, &cache), 5);
    assert_eq!(block_text(&d, hs[2]), "3. c");
    assert_eq!(reused(&d, &cache), 6);
}

/// A `counter-reset` of the root's own pseudo-element is applied in the frame of the root's
/// children. A nested inline reset ends with its own element. Counters
/// read after a change outside the root's own content (an `inline-block`), are refused.
#[test]
fn pseudo_element_counter_resets_end_with_their_element() {
    let mut d = Doc::new();
    let (_, hs, ps) = numbered_headings(&mut d);
    // `m` reset and incremented by the second paragraph's `::before`, shown by its `::after`.
    d.styles.set_pseudo(
        ps[1],
        PseudoElement::Before,
        ComputedStyle {
            counter_reset: op("m", 5).into(),
            ..numbered("m")
        },
    );
    d.styles.set_pseudo(
        ps[1],
        PseudoElement::After,
        generated(vec![string(" "), counter("m")]),
    );
    let cache = LayoutCache::with_block_reuse();
    reused(&d, &cache);
    assert_eq!(reused(&d, &cache), 6);
    assert_eq!(block_text(&d, ps[1]), "6. text 6");
    // `m` is out of scope after the paragraph: a later read instantiates it anew (refused, the
    // last paragraph is generated again on every pass).
    d.styles.set_pseudo(
        ps[2],
        PseudoElement::After,
        generated(vec![string(" "), counter("m")]),
    );
    assert_eq!(reused(&d, &cache), 5);
    assert_eq!(reused(&d, &cache), 5);
    assert_eq!(block_text(&d, ps[2]), "text 0");
    // A reset on an inline element's `::before` ends at the inline element.
    let em = d.doc.children(hs[1]).nth(1).unwrap();
    d.styles.set_pseudo(
        em,
        PseudoElement::Before,
        ComputedStyle {
            counter_reset: op("k", 1).into(),
            ..generated(vec![counter("k")])
        },
    );
    assert_eq!(reused(&d, &cache), 4); // New text item.
    assert_eq!(block_text(&d, hs[1]), "2. b1!");
    assert_eq!(reused(&d, &cache), 5);
    // An `inline-block` in the first heading reads `h` after the heading's `::before` changed
    // it: refused (inline-blocks are checked after the walk of the heading's content).
    let ib = d.el(hs[0], "span", with(|s| s.display = Display::InlineBlock));
    d.text(ib, "x");
    d.styles
        .set_pseudo(ib, PseudoElement::Before, generated(vec![counter("h")]));
    assert_eq!(reused(&d, &cache), 4);
    assert_eq!(reused(&d, &cache), 4);
}

/// A check that computes quotes and then fails puts the quote depth back: the block is generated
/// again, which computes them again, and the blocks after it get the quotes of their place.
#[test]
fn a_failed_check_puts_the_quote_depth_back() {
    let mut d = Doc::new();
    let (_, body) = d.html_body();
    let open = || generated(vec![lode_css::ContentItem::OpenQuote]);
    let close = || generated(vec![lode_css::ContentItem::CloseQuote]);
    let p1 = d.el(body, "p", block());
    d.text(p1, "a ");
    let em = d.el(p1, "em", inline());
    d.text(em, "b");
    d.styles.set_pseudo(p1, PseudoElement::Before, open());
    d.styles.set_pseudo(p1, PseudoElement::After, close());
    let p2 = d.el(body, "p", block());
    d.text(p2, "d");
    d.styles.set_pseudo(p2, PseudoElement::Before, open());
    d.styles.set_pseudo(p2, PseudoElement::After, close());
    let cache = LayoutCache::with_block_reuse();
    reused(&d, &cache);
    assert_eq!(reused(&d, &cache), 2);
    // The `em`'s new style allocation fails the first paragraph's check after its open quote
    // was computed.
    d.styles.set(em, inline());
    assert_eq!(reused(&d, &cache), 1);
    assert_eq!(block_text(&d, p2), "\u{201c}d\u{201d}");
    assert_eq!(reused(&d, &cache), 2);
}

/// A run of inline content between a container's blocks that is only generated text computed
/// again is kept when its new text is not blank; with blank text (a blank run gets no anonymous
/// block), or text where the kept box has no anonymous block, the container is generated again.
#[test]
fn a_run_of_computed_generated_text_alone_is_kept_unless_blank() {
    let mut d = Doc::new();
    let (_, body) = d.html_body();
    let section = d.el(body, "section", block());
    let p = d.el(section, "p", block());
    d.text(p, "a");
    let span = d.el(section, "span", inline());
    d.doc.set_attribute(span, "title", "x");
    d.styles.set_pseudo(
        span,
        PseudoElement::Before,
        generated(vec![lode_css::ContentItem::Attr("title".into())]),
    );
    let q = d.el(section, "p", block());
    d.text(q, "b");
    let cache = LayoutCache::with_block_reuse();
    reused(&d, &cache);
    // The body whole: itself, the section, the paragraphs and the anonymous block of the run.
    let all = reused(&d, &cache);
    assert_eq!(all, 5);
    assert!(d.doc.set_attribute(span, "title", "z"));
    assert_eq!(reused(&d, &cache), all);
    // White space only: no anonymous block now. The paragraphs are taken on their own.
    assert!(d.doc.set_attribute(span, "title", " "));
    assert_eq!(reused(&d, &cache), 2);
    // A blank run between blocks that holds an inline element is generated again.
    assert_eq!(reused(&d, &cache), 2);
    assert!(d.doc.set_attribute(span, "title", "y"));
    assert_eq!(reused(&d, &cache), 2);
    assert_eq!(reused(&d, &cache), all);
}

/// A kept container whose blocks read counters or attributes is kept whole; one whose block
/// shows quotes is not, and the block is taken on its own.
#[test]
fn containers_with_generated_counters_are_kept_whole_and_with_quotes_are_not() {
    let mut d = Doc::new();
    let (_, body) = d.html_body();
    d.styles.set(
        body,
        ComputedStyle {
            counter_reset: op("n", 4).into(),
            ..block()
        },
    );
    let section = d.el(body, "section", block());
    let p = d.el(section, "p", block());
    d.text(p, "a");
    d.doc.set_attribute(p, "title", "t");
    d.styles.set_pseudo(
        p,
        PseudoElement::Before,
        generated(vec![counter("n"), string(" ")]),
    );
    d.styles.set_pseudo(
        p,
        PseudoElement::After,
        generated(vec![lode_css::ContentItem::Attr("title".into())]),
    );
    let other = d.el(section, "p", block());
    d.text(other, "b");
    let cache = LayoutCache::with_block_reuse();
    assert_eq!(reused(&d, &cache), 0);
    // The body and the section with its two paragraphs.
    assert_eq!(reused(&d, &cache), 4);
    assert!(d.doc.set_attribute(p, "title", "changed"));
    assert_eq!(reused(&d, &cache), 4);
    assert_eq!(block_text(&d, p), "4 achanged");
    // A quote in the second paragraph: the section is generated again and both paragraphs are
    // taken on their own once the second is kept with its quote.
    d.styles.set_pseudo(
        other,
        PseudoElement::Before,
        generated(vec![lode_css::ContentItem::OpenQuote]),
    );
    assert_eq!(reused(&d, &cache), 1);
    assert_eq!(reused(&d, &cache), 2);
    assert_eq!(reused(&d, &cache), 2);
}

/// A body of a paragraph `a <img> b <em><img></em>` and a second paragraph: (the paragraph, the
/// images).
fn a_paragraph_with_images(d: &mut Doc) -> [NodeId; 3] {
    let (_, body) = d.html_body();
    let p = d.el(body, "p", block());
    d.text(p, "a ");
    let img = d.el(p, "img", inline());
    d.text(p, " b ");
    let em = d.el(p, "em", inline());
    let inner = d.el(em, "img", with(|s| s.display = Display::InlineBlock));
    let other = d.el(body, "p", block());
    d.text(other, "other");
    [p, img, inner]
}

/// Images are generated again in place of the kept ones (their boxes read the image map and
/// `alt`), and the block around them is reused.
#[test]
fn blocks_with_images_are_kept_whole() {
    let mut d = Doc::new();
    let [_, img, inner] = a_paragraph_with_images(&mut d);
    let cache = LayoutCache::with_block_reuse();
    assert_eq!(reused(&d, &cache), 0);
    // The body and both paragraphs (the images are generated again).
    assert_eq!(reused(&d, &cache), 3);
    // A new style for an image: generated again anyway.
    d.styles.set(img, with(|s| s.opacity = 0.5));
    assert_eq!(reused(&d, &cache), 3);
    d.styles.set(inner, inline());
    assert_eq!(reused(&d, &cache), 3);
}

/// Edits around the images that change what the first paragraph generates.
#[test]
fn changed_images_are_not_reused() {
    type Edit = fn(&mut Doc, [NodeId; 3]);
    let edits: [(&str, Edit); 5] = [
        ("an image removed", |d, [_, img, _]| d.doc.detach(img)),
        ("an image added", |d, [p, ..]| {
            d.el(p, "img", inline());
        }),
        ("an image moved", |d, [p, img, inner]| {
            d.doc.detach(inner);
            d.doc.insert_before(p, inner, Some(img)).unwrap();
        }),
        ("display: block", |d, [_, img, _]| {
            d.styles.set(img, with(|s| s.display = Display::Block));
        }),
        ("a counter property", |d, [_, img, _]| {
            d.styles.set(
                img,
                with(|s| {
                    s.counter_increment = vec![lode_css::CounterOp {
                        name: "n".into(),
                        value: 1,
                    }]
                    .into();
                }),
            );
        }),
    ];
    for (what, edit) in edits {
        let mut d = Doc::new();
        let nodes = a_paragraph_with_images(&mut d);
        let cache = LayoutCache::with_block_reuse();
        reused(&d, &cache);
        assert_eq!(reused(&d, &cache), 3, "{what}");
        edit(&mut d, nodes);
        // Only the second paragraph: the body fails on its way to the first one.
        assert_eq!(reused(&d, &cache), 1, "{what}");
    }
}

fn list_item(f: impl FnOnce(&mut ComputedStyle)) -> ComputedStyle {
    let mut s = block();
    s.display = Display::ListItem;
    f(&mut s);
    s
}

/// A body with an `ol` of three decimal items with outside markers and a `ul` of two disc items
/// with inside markers, each item holding a line of text with an `em`: (the `ol`, its items, the
/// `ul`, its items).
fn two_lists(d: &mut Doc) -> (NodeId, Vec<NodeId>, NodeId, Vec<NodeId>) {
    let (_, body) = d.html_body();
    let ol = d.el(body, "ol", block());
    let ul = d.el(body, "ul", block());
    let mut items = [Vec::new(), Vec::new()];
    for (i, (list, inside)) in [(ol, false), (ul, true)].into_iter().enumerate() {
        for k in 0..3 - i {
            let li = d.el(
                list,
                "li",
                list_item(|s| {
                    if inside {
                        s.list_style_position = lode_css::ListStylePosition::Inside;
                        s.list_style_type = lode_css::ListStyleType::Disc;
                    } else {
                        s.list_style_type = lode_css::ListStyleType::Decimal;
                    }
                }),
            );
            d.text(li, &format!("item {k} "));
            let em = d.el(li, "em", inline());
            d.text(em, "words");
            items[i].push(li);
        }
    }
    let [a, b] = items;
    (ol, a, ul, b)
}

/// The text of the marker of the list item `li`: its outside marker, or the first fragment of
/// its first line.
fn marker_text(d: &Doc, li: NodeId) -> String {
    let tree = uncached_at(d, 200.);
    let b = super::get(&tree, li);
    match &b.marker {
        Some(crate::list::ListMarker::Text(t)) => t.text.to_string(),
        Some(crate::list::ListMarker::Bullet { .. }) => "bullet".into(),
        None => b.lines[0].fragments[0].text.to_string(),
    }
}

#[test]
fn list_items_are_kept_and_get_their_markers_anew() {
    let mut d = Doc::new();
    let (ol, items, ul, inside) = two_lists(&mut d);
    let cache = LayoutCache::with_block_reuse();
    assert_eq!(reused(&d, &cache), 0);
    // Both lists, including every item.
    assert_eq!(reused(&d, &cache), 7);
    // An item removed: the others are reused and renumbered.
    d.doc.detach(items[0]);
    assert_eq!(reused(&d, &cache), 5);
    assert_eq!(marker_text(&d, items[1]), "1. ");
    assert_eq!(marker_text(&d, items[2]), "2. ");
    // An item inserted in front: the others are reused and numbered after it.
    let li = d.doc.create_element("li", vec![]);
    d.doc.insert_before(ol, li, Some(items[1])).unwrap();
    d.styles.set(
        li,
        list_item(|s| s.list_style_type = lode_css::ListStyleType::Decimal),
    );
    d.text(li, "new");
    assert_eq!(reused(&d, &cache), 5);
    assert_eq!(marker_text(&d, items[2]), "3. ");
    assert_eq!(reused(&d, &cache), 7);
    // An inside marker is the start of the item's first line, put back on the reused box.
    assert!(marker_text(&d, inside[0]).starts_with('\u{2022}'));
    let li = d.doc.create_element("li", vec![]);
    d.doc.append_child(ul, li).unwrap();
    d.styles.set(
        li,
        list_item(|s| {
            s.list_style_position = lode_css::ListStylePosition::Inside;
            s.list_style_type = lode_css::ListStyleType::Disc;
        }),
    );
    d.text(li, "last");
    assert_eq!(reused(&d, &cache), 6);
    assert_eq!(reused(&d, &cache), 8);
}

/// Edits that change a list item's marker or box: the item is generated again, or reused with
/// the marker of its new place; every layout equals one from scratch.
#[test]
fn changed_list_items_are_not_reused() {
    type Edit = fn(&mut Doc, &[NodeId], &[NodeId]);
    let edits: [(&str, Edit, u64); 6] = [
        (
            "list-style-type",
            |d, items, _| {
                d.styles.set(
                    items[1],
                    list_item(|s| s.list_style_type = lode_css::ListStyleType::UpperRoman),
                );
            },
            5,
        ),
        (
            "list-style-position",
            |d, items, _| {
                d.styles.set(
                    items[1],
                    list_item(|s| {
                        s.list_style_type = lode_css::ListStyleType::Decimal;
                        s.list_style_position = lode_css::ListStylePosition::Inside;
                    }),
                );
            },
            5,
        ),
        (
            "a counter-reset on the list",
            |d, items, _| {
                let ol = d.doc.node(items[0]).parent().unwrap();
                d.styles.set(
                    ol,
                    with(|s| {
                        s.display = Display::Block;
                        s.counter_reset = vec![lode_css::CounterOp {
                            name: "list-item".into(),
                            value: 6,
                        }]
                        .into();
                    }),
                );
            },
            6,
        ),
        (
            "a ::marker style",
            |d, _, inside| {
                let mut s = inline();
                s.color = Color::rgb(200, 0, 0);
                d.styles.set_pseudo(inside[0], PseudoElement::Marker, s);
            },
            7,
        ),
        (
            "an item that is no longer a list item",
            |d, items, _| d.styles.set(items[0], block()),
            5,
        ),
        (
            "a block in an item with an inside marker",
            |d, _, inside| {
                d.el(inside[0], "div", block());
            },
            5,
        ),
    ];
    for (what, edit, after) in edits {
        let mut d = Doc::new();
        let (_, items, _, inside) = two_lists(&mut d);
        let cache = LayoutCache::with_block_reuse();
        reused(&d, &cache);
        assert_eq!(reused(&d, &cache), 7, "{what}");
        edit(&mut d, &items, &inside);
        assert_eq!(reused(&d, &cache), after, "{what}");
    }
}

/// The texts of the anonymous blocks of the container `el`, laid out from scratch.
fn anonymous_texts(d: &Doc, el: NodeId) -> Vec<String> {
    let tree = uncached_at(d, 200.);
    super::get(&tree, el)
        .children
        .iter()
        .filter(|c| c.node.is_none())
        .map(|c| {
            c.lines
                .iter()
                .flat_map(|l| l.fragments.iter().map(|f| f.text.to_string()))
                .collect()
        })
        .collect()
}

/// A container's own `::before` and `::after` (the start of its first run of inline content and
/// the end of its last, each an anonymous block here) are kept with the container: their text is
/// computed again when it is taken (a counter changed before it, an attribute), and a
/// pseudo-element that generates text where the kept box has no anonymous block for it, or none
/// where it has one, fails the check.
#[test]
fn containers_with_their_own_generated_content_are_kept_whole() {
    let mut d = Doc::new();
    let (_, body) = d.html_body();
    d.styles.set(
        body,
        ComputedStyle {
            counter_reset: op("n", 0).into(),
            ..block()
        },
    );
    let first = d.el(
        body,
        "p",
        ComputedStyle {
            counter_increment: op("n", 1).into(),
            ..block()
        },
    );
    d.text(first, "first");
    let section = d.el(body, "section", block());
    for t in ["one", "two"] {
        let p = d.el(section, "p", block());
        d.text(p, t);
    }
    d.doc.set_attribute(section, "title", "end");
    d.styles.set_pseudo(
        section,
        PseudoElement::Before,
        generated(vec![string("Part "), counter("n")]),
    );
    d.styles.set_pseudo(
        section,
        PseudoElement::After,
        generated(vec![lode_css::ContentItem::Attr("title".into())]),
    );
    let last = d.el(body, "p", block());
    let t = d.text(last, "last");
    let cache = LayoutCache::with_block_reuse();
    assert_eq!(reused(&d, &cache), 0);
    // The body fails at the first paragraph (counter properties below its root), which is
    // generated again; the section whole (itself, two anonymous blocks and two paragraphs) and
    // the last paragraph are taken on their own.
    let all = reused(&d, &cache);
    assert_eq!(all, 6);
    assert_eq!(anonymous_texts(&d, section), ["Part 1", "end"]);
    // The counter changes before the section: its `::before` is computed again.
    d.styles.set(
        first,
        ComputedStyle {
            counter_increment: op("n", 4).into(),
            ..block()
        },
    );
    assert_eq!(reused(&d, &cache), all);
    assert_eq!(anonymous_texts(&d, section), ["Part 4", "end"]);
    assert!(d.doc.set_text(t, "last again"));
    assert_eq!(reused(&d, &cache), all);
    // A new attribute value for its `::after`.
    assert!(d.doc.set_attribute(section, "title", "fin"));
    assert_eq!(reused(&d, &cache), all);
    assert_eq!(anonymous_texts(&d, section), ["Part 4", "fin"]);
    // No attribute: the `::after` generates nothing, so the kept box has an anonymous block too
    // many. The section is generated again, and the body fails there, before it reaches the
    // first paragraph: the section's paragraphs and the body's are taken on their own. Then the
    // section is kept without it.
    assert!(d.doc.remove_attribute(section, "title"));
    assert_eq!(reused(&d, &cache), all - 2);
    assert_eq!(anonymous_texts(&d, section), ["Part 4"]);
    assert_eq!(reused(&d, &cache), all - 1);
    // The attribute again: the kept box has no anonymous block for it.
    assert!(d.doc.set_attribute(section, "title", "back"));
    assert_eq!(reused(&d, &cache), all - 2);
    assert_eq!(anonymous_texts(&d, section), ["Part 4", "back"]);
    assert_eq!(reused(&d, &cache), all);
    // The same for the `::before`, which a counter style makes empty.
    d.styles.set_pseudo(
        section,
        PseudoElement::Before,
        generated(vec![lode_css::ContentItem::Attr("lang".into())]),
    );
    reused(&d, &cache);
    assert_eq!(anonymous_texts(&d, section), ["back"]);
    assert_eq!(reused(&d, &cache), all - 1);
    assert!(d.doc.set_attribute(section, "lang", "Intro"));
    assert_eq!(reused(&d, &cache), all - 2);
    assert_eq!(anonymous_texts(&d, section), ["Intro", "back"]);
    assert_eq!(reused(&d, &cache), all);
    // Blank text: the run of the `::before` is blank now, which gets no anonymous block.
    assert!(d.doc.set_attribute(section, "lang", " "));
    assert_eq!(reused(&d, &cache), all - 2);
    assert_eq!(anonymous_texts(&d, section), ["back"]);
    assert_eq!(reused(&d, &cache), all - 1);
}

#[test]
fn boxed_generated_content_and_nested_counter_scopes_survive_reuse() {
    let mut d = Doc::new();
    let (_, body) = d.html_body();
    let p = d.el(body, "p", block());
    let a = d.el(p, "em", inline());
    let b = d.el(a, "b", inline());
    d.text(b, "X");
    for (el, value) in [(p, 1), (a, 2), (b, 3)] {
        d.styles.set_pseudo(
            el,
            PseudoElement::Before,
            ComputedStyle {
                counter_reset: op("i", value).into(),
                background_color: Color::rgb(10, 20, 30),
                ..generated(vec![counter("i")])
            },
        );
        d.styles
            .set_pseudo(el, PseudoElement::After, generated(vec![counter("i")]));
    }
    let cache = LayoutCache::with_block_reuse();
    reused(&d, &cache);
    assert_eq!(block_text(&d, p), "123X321");
    assert_eq!(reused(&d, &cache), 1);
    // Failing after a nested reset must restore every frame before regeneration.
    d.text(b, "Y");
    assert_eq!(reused(&d, &cache), 0);
    assert_eq!(block_text(&d, p), "123XY321");
    assert_eq!(reused(&d, &cache), 1);
}

#[test]
fn generated_block_edges_keep_the_container_and_recompute_content() {
    let mut d = Doc::new();
    let (_, body) = d.html_body();
    let section = d.el(body, "section", block());
    let p = d.el(section, "p", block());
    d.text(p, "middle");
    for which in [PseudoElement::Before, PseudoElement::After] {
        let mut s = generated(vec![lode_css::ContentItem::Attr("title".into())]);
        s.display = Display::Block;
        d.styles.set_pseudo(section, which, s);
    }
    let cache = LayoutCache::with_block_reuse();
    d.doc.set_attribute(section, "title", "old");
    assert_eq!(reused(&d, &cache), 0);
    d.doc.set_attribute(section, "title", "new");
    assert_eq!(reused(&d, &cache), 4);
    d.doc.set_attribute(section, "title", "");
    assert_eq!(reused(&d, &cache), 4);
    let b = d.el(section, "p", block());
    d.text(b, "late");
    assert_eq!(reused(&d, &cache), 1);
}
