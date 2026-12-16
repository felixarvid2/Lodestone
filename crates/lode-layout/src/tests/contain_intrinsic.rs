//! `contain-intrinsic-width` / `-height` (CSS Sizing 4 §5.1): the size of a box with size
//! containment (`content-visibility: hidden`, `container-type: size | inline-size`) in place of
//! its contents'. Lodestone keeps no remembered size, so `auto <length>` uses the length.

use super::*;
use lode_css::{ContainIntrinsic, ContainerType, ContentVisibility, Float};

fn ci(len: f32) -> ContainIntrinsic {
    ContainIntrinsic {
        auto: false,
        length: Some(len),
    }
}

fn hidden(w: Option<f32>, h: Option<f32>) -> ComputedStyle {
    ComputedStyle {
        content_visibility: ContentVisibility::Hidden,
        contain_intrinsic_width: w.map(ci).unwrap_or_default(),
        contain_intrinsic_height: h.map(ci).unwrap_or_default(),
        ..block()
    }
}

fn content(t: &LayoutTree, n: NodeId) -> (f32, f32) {
    let c = get(t, n).dimensions.content;
    (c.width, c.height)
}

/// The content size of the only inline-block on the first line of `p`.
fn atomic(t: &LayoutTree, p: NodeId) -> (f32, f32) {
    let c = get(t, p).lines[0].atomics[0].layout.dimensions.content;
    (c.width, c.height)
}

#[test]
fn a_hidden_block_is_as_tall_as_contain_intrinsic_height() {
    let mut d = Doc::new();
    let (_, body) = d.html_body();
    let a = d.el(body, "div", hidden(None, Some(120.0)));
    let b = d.el(body, "div", hidden(None, None));
    let c = d.el(body, "div", hidden(None, Some(0.0)));
    let t = d.layout();
    assert_eq!(content(&t, a), (800.0, 120.0));
    assert_eq!(content(&t, b).1, 0.0, "none is a size of 0");
    assert_eq!(content(&t, c).1, 0.0);
    // The next sibling starts below the first box.
    assert_eq!(get(&t, b).dimensions.content.y, 120.0);
}

#[test]
fn a_definite_height_and_min_max_win_over_the_intrinsic_height() {
    let mut d = Doc::new();
    let (_, body) = d.html_body();
    let mut s = hidden(None, Some(120.0));
    s.height = LPA::Px(30.0);
    let fixed = d.el(body, "div", s);
    let mut s = hidden(None, Some(120.0));
    s.max_height = LPA::Px(50.0);
    let capped = d.el(body, "div", s);
    let mut s = hidden(None, Some(10.0));
    s.min_height = LPA::Px(40.0);
    let floored = d.el(body, "div", s);
    let t = d.layout();
    assert_eq!(content(&t, fixed).1, 30.0);
    assert_eq!(content(&t, capped).1, 50.0);
    assert_eq!(content(&t, floored).1, 40.0);
}

#[test]
fn a_hidden_box_ignores_its_children_for_the_height() {
    let mut d = Doc::new();
    let (_, body) = d.html_body();
    let a = d.el(body, "div", hidden(None, Some(25.0)));
    d.el(a, "div", sized(300.0));
    let t = d.layout();
    assert_eq!(content(&t, a).1, 25.0);
}

#[test]
fn a_visible_box_ignores_contain_intrinsic_height() {
    let mut d = Doc::new();
    let (_, body) = d.html_body();
    let mut s = hidden(None, Some(120.0));
    s.content_visibility = ContentVisibility::Visible;
    let a = d.el(body, "div", s);
    d.el(a, "div", sized(7.0));
    let t = d.layout();
    assert_eq!(content(&t, a).1, 7.0);
}

#[test]
fn a_size_container_uses_the_intrinsic_height_and_an_inline_size_container_does_not() {
    let mut d = Doc::new();
    let (_, body) = d.html_body();
    let mut s = hidden(None, Some(60.0));
    s.content_visibility = ContentVisibility::Visible;
    s.container_type = ContainerType::Size;
    let size = d.el(body, "div", s.clone());
    d.el(size, "div", sized(300.0));
    s.container_type = ContainerType::InlineSize;
    let inline = d.el(body, "div", s);
    d.el(inline, "div", sized(300.0));
    let t = d.layout();
    assert_eq!(content(&t, size).1, 60.0);
    assert_eq!(content(&t, inline).1, 300.0);
}

#[test]
fn a_floated_hidden_box_is_as_wide_as_contain_intrinsic_width() {
    let mut d = Doc::new();
    let (_, body) = d.html_body();
    let mut s = hidden(Some(90.0), Some(20.0));
    s.float = Float::Left;
    let f = d.el(body, "div", s);
    d.el(f, "div", sized(300.0));
    let mut s = hidden(None, None);
    s.float = Float::Left;
    let none = d.el(body, "div", s);
    let t = d.layout();
    assert_eq!(content(&t, f), (90.0, 20.0));
    assert_eq!(content(&t, none), (0.0, 0.0));
}

#[test]
fn an_inline_block_takes_both_intrinsic_sizes() {
    let mut d = Doc::new();
    let (_, body) = d.html_body();
    let mut s = hidden(Some(70.0), Some(33.0));
    s.display = Display::InlineBlock;
    let p = d.el(body, "p", block());
    let ib = d.el(p, "span", s);
    d.text(ib, "some text that would be wider");
    let t = d.layout();
    assert_eq!(atomic(&t, p), (70.0, 33.0));
}

#[test]
fn an_inline_size_container_is_as_wide_as_contain_intrinsic_width() {
    let mut d = Doc::new();
    let (_, body) = d.html_body();
    let s = ComputedStyle {
        display: Display::InlineBlock,
        container_type: ContainerType::InlineSize,
        contain_intrinsic_width: ci(45.0),
        ..ComputedStyle::default()
    };
    let p = d.el(body, "p", block());
    let ib = d.el(p, "span", s);
    d.text(ib, "some text that would be wider");
    let t = d.layout();
    assert_eq!(atomic(&t, p).0, 45.0);
}

#[test]
fn a_huge_length_stays_finite() {
    let mut d = Doc::new();
    let (_, body) = d.html_body();
    let a = d.el(body, "div", hidden(None, Some(f32::MAX)));
    let t = d.layout();
    assert!(content(&t, a).1.is_finite());
}
