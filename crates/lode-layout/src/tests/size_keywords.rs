//! `min-content`, `max-content` and `fit-content` on `width`, `min-width` and `max-width`
//! (CSS Box Sizing 3 §2.1, Box Sizing 4 for `fit-content()`), and on the block axis
//! (`height`, `min-height`, `max-height`), where they take the content's block size, along
//! with `stretch` and `stretch()` on the block axis.
//!
//! The fake text system makes every character 8px wide and every line 19.2px tall at 16px.
//! `"aa bbbb c"` is 72px max-content and 32px min-content (`"bbbb"`).

use super::*;
use lode_css::SizeKeyword as K;

const SHORT: &str = "aa bbbb c";

/// A block of `text` with `f` applied, inside a wrapper of `outer` px; its content width.
fn width_in(outer: f32, text: &str, f: impl FnOnce(&mut ComputedStyle)) -> f32 {
    let mut d = Doc::new();
    let (_, body) = d.html_body();
    let wrap = d.el(
        body,
        "section",
        ComputedStyle {
            width: LPA::Px(outer),
            ..block()
        },
    );
    let mut s = block();
    f(&mut s);
    let div = d.el(wrap, "div", s);
    d.text(div, text);
    let t = d.layout();
    get(&t, div).dimensions.content.width
}

fn kw(k: K) -> impl FnOnce(&mut ComputedStyle) {
    move |s| s.size_keywords.width = k
}

#[test]
fn width_keywords_in_a_wide_container() {
    assert_eq!(width_in(200.0, SHORT, kw(K::MinContent)), 32.0);
    assert_eq!(width_in(200.0, SHORT, kw(K::MaxContent)), 72.0);
    assert_eq!(width_in(200.0, SHORT, kw(K::FitContent)), 72.0);
    // `auto` fills the container.
    assert_eq!(width_in(200.0, SHORT, |_| {}), 200.0);
}

#[test]
fn width_keywords_in_a_narrow_container() {
    assert_eq!(width_in(50.0, SHORT, kw(K::MinContent)), 32.0);
    // max-content may overflow the container.
    assert_eq!(width_in(50.0, SHORT, kw(K::MaxContent)), 72.0);
    // fit-content is clamped to the available space, but not below min-content.
    assert_eq!(width_in(50.0, SHORT, kw(K::FitContent)), 50.0);
    assert_eq!(width_in(20.0, SHORT, kw(K::FitContent)), 32.0);
}

#[test]
fn fit_content_function_clamps_between_min_and_max_content() {
    let long = "word ".repeat(40); // 200 chars: 1600px max-content, 32px min-content
    let fc = |l: f32| kw(K::FitContentLp(LP::Px(l)));
    assert_eq!(width_in(500.0, &long, fc(100.0)), 100.0);
    assert_eq!(
        width_in(500.0, SHORT, fc(100.0)),
        72.0,
        "short text: max-content"
    );
    assert_eq!(
        width_in(500.0, SHORT, fc(10.0)),
        32.0,
        "floored at min-content"
    );
    // A percentage is of the containing block.
    assert_eq!(
        width_in(400.0, &long, kw(K::FitContentLp(LP::Percent(25.0)))),
        100.0
    );
}

#[test]
fn min_width_min_content_stops_shrinking() {
    let f = |s: &mut ComputedStyle| {
        s.width = LPA::Px(10.0);
        s.size_keywords.min_width = K::MinContent;
    };
    assert_eq!(width_in(200.0, SHORT, f), 32.0);
    // Wider than min-content stays as specified.
    let g = |s: &mut ComputedStyle| {
        s.width = LPA::Px(50.0);
        s.size_keywords.min_width = K::MinContent;
    };
    assert_eq!(width_in(200.0, SHORT, g), 50.0);
    // `min-width: max-content` is a floor too.
    let h = |s: &mut ComputedStyle| {
        s.width = LPA::Px(10.0);
        s.size_keywords.min_width = K::MaxContent;
    };
    assert_eq!(width_in(200.0, SHORT, h), 72.0);
}

#[test]
fn max_width_max_content_caps() {
    let f = |s: &mut ComputedStyle| {
        s.width = LPA::Px(500.0);
        s.size_keywords.max_width = K::MaxContent;
    };
    assert_eq!(width_in(800.0, SHORT, f), 72.0);
    // An auto width fills the container, then the cap applies.
    let g = |s: &mut ComputedStyle| s.size_keywords.max_width = K::MaxContent;
    assert_eq!(width_in(800.0, SHORT, g), 72.0);
    assert_eq!(width_in(40.0, SHORT, g), 40.0);
    let h = |s: &mut ComputedStyle| {
        s.width = LPA::Px(500.0);
        s.size_keywords.max_width = K::MinContent;
    };
    assert_eq!(width_in(800.0, SHORT, h), 32.0);
    let i = |s: &mut ComputedStyle| s.size_keywords.max_width = K::FitContentLp(LP::Px(50.0));
    assert_eq!(width_in(800.0, SHORT, i), 50.0);
}

#[test]
fn min_wins_over_max() {
    let f = |s: &mut ComputedStyle| {
        s.size_keywords.min_width = K::MaxContent;
        s.size_keywords.max_width = K::MinContent;
    };
    assert_eq!(width_in(800.0, SHORT, f), 72.0);
}

#[test]
fn keywords_honour_box_sizing_padding_and_border() {
    let mut d = Doc::new();
    let (_, body) = d.html_body();
    for sizing in [BoxSizing::ContentBox, BoxSizing::BorderBox] {
        let div = d.el(
            body,
            "div",
            ComputedStyle {
                box_sizing: sizing,
                padding: Edges::all(LP::Px(10.0)),
                border_width: Edges::all(2.0),
                size_keywords: lode_css::SizeKeywords {
                    width: K::MaxContent,
                    ..Default::default()
                }
                .into(),
                ..block()
            },
        );
        d.text(div, SHORT);
    }
    let t = d.layout();
    let kids: Vec<_> = get(&t, body).children.iter().collect();
    for k in kids {
        // The keyword is the content size; padding and border come on top either way.
        assert_eq!(k.dimensions.content.width, 72.0);
        assert_eq!(k.dimensions.border_box().width, 72.0 + 24.0);
    }
}

#[test]
fn fit_content_function_uses_box_sizing_for_its_length() {
    let mut d = Doc::new();
    let (_, body) = d.html_body();
    let div = d.el(
        body,
        "div",
        ComputedStyle {
            box_sizing: BoxSizing::BorderBox,
            padding: Edges::all(LP::Px(10.0)),
            size_keywords: lode_css::SizeKeywords {
                width: K::FitContentLp(LP::Px(60.0)),
                ..Default::default()
            }
            .into(),
            ..block()
        },
    );
    d.text(div, &"word ".repeat(40));
    let t = d.layout();
    // 60px border box = 40px content.
    assert_eq!(get(&t, div).dimensions.content.width, 40.0);
    assert_eq!(get(&t, div).dimensions.border_box().width, 60.0);
}

#[test]
fn fit_content_leaves_room_for_margins_and_edges() {
    let m = |s: &mut ComputedStyle| {
        s.size_keywords.width = K::FitContent;
        s.margin = Edges::all(LPA::Px(10.0));
        s.padding = Edges::all(LP::Px(5.0));
    };
    // 60 - 20 margins - 10 padding = 30, but min-content is 32.
    assert_eq!(width_in(60.0, SHORT, m), 32.0);
    assert_eq!(width_in(80.0, SHORT, m), 50.0);
}

#[test]
fn inline_block_keywords_override_shrink_to_fit() {
    let ib_w = |container: Option<f32>, text: &str, f: fn(&mut ComputedStyle)| {
        let mut d = Doc::new();
        let (_, body) = d.html_body();
        let p = para(&mut d, body, container);
        let b = d.el(p, "span", ib_with(f));
        d.text(b, text);
        let t = d.layout();
        get_any(&t, b).dimensions.content.width
    };
    // Auto shrink-to-fit in a narrow container is the available width.
    assert_eq!(ib_w(Some(50.0), SHORT, |_| {}), 50.0);
    assert_eq!(
        ib_w(Some(50.0), SHORT, |s| s.size_keywords.width = K::MinContent),
        32.0
    );
    assert_eq!(
        ib_w(Some(50.0), SHORT, |s| s.size_keywords.width = K::MaxContent),
        72.0
    );
    assert_eq!(
        ib_w(Some(50.0), SHORT, |s| s.size_keywords.width = K::FitContent),
        50.0
    );
    assert_eq!(
        ib_w(Some(500.0), &"word ".repeat(40), |s| s
            .size_keywords
            .width =
            K::FitContentLp(LP::Px(100.0))),
        100.0
    );
    // min-width / max-width keywords bound a definite width.
    assert_eq!(
        ib_w(None, SHORT, |s| {
            s.width = LPA::Px(10.0);
            s.size_keywords.min_width = K::MinContent;
        }),
        32.0
    );
    assert_eq!(
        ib_w(None, SHORT, |s| {
            s.width = LPA::Px(300.0);
            s.size_keywords.max_width = K::MaxContent;
        }),
        72.0
    );
}

#[test]
fn keyword_widths_contribute_to_an_inline_blocks_shrink_to_fit() {
    // An inline-block holding a block with `width: min-content` is as wide as that block.
    let mut d = Doc::new();
    let (_, body) = d.html_body();
    let p = para(&mut d, body, None);
    let b = d.el(p, "span", ib());
    let inner = d.el(
        b,
        "div",
        ComputedStyle {
            size_keywords: lode_css::SizeKeywords {
                width: K::MinContent,
                ..Default::default()
            }
            .into(),
            ..block()
        },
    );
    d.text(inner, SHORT);
    let t = d.layout();
    assert_eq!(get_any(&t, b).dimensions.content.width, 32.0);
    assert_eq!(get_any(&t, inner).dimensions.content.width, 32.0);
}

#[test]
fn flex_items_use_width_keywords_as_their_basis() {
    let mut d = Doc::new();
    let (_, body) = d.html_body();
    let flex = d.el(
        body,
        "div",
        ComputedStyle {
            display: Display::Flex,
            ..block()
        },
    );
    let a = d.el(
        flex,
        "div",
        ComputedStyle {
            flex_shrink: 0.0,
            size_keywords: lode_css::SizeKeywords {
                width: K::MinContent,
                ..Default::default()
            }
            .into(),
            ..block()
        },
    );
    d.text(a, SHORT);
    let b = d.el(
        flex,
        "div",
        ComputedStyle {
            flex_shrink: 0.0,
            size_keywords: lode_css::SizeKeywords {
                width: K::MaxContent,
                ..Default::default()
            }
            .into(),
            ..block()
        },
    );
    d.text(b, SHORT);
    let t = d.layout();
    assert_eq!(get(&t, a).dimensions.content.width, 32.0);
    assert_eq!(get(&t, b).dimensions.content.width, 72.0);
    assert_eq!(get(&t, b).dimensions.content.x, 32.0);
}

#[test]
fn block_axis_keywords_give_the_content_height_in_normal_flow() {
    // `height: max-content` is the content's block size, which is what `auto` gives a block
    // in normal flow; `max-height: min-content` caps a 100px `height` at the same size.
    let mut d = Doc::new();
    let (_, body) = d.html_body();
    let auto_kw = d.el(
        body,
        "div",
        ComputedStyle {
            size_keywords: lode_css::SizeKeywords {
                height: K::MaxContent,
                ..Default::default()
            }
            .into(),
            ..block()
        },
    );
    d.text(auto_kw, SHORT);
    let capped = d.el(
        body,
        "div",
        ComputedStyle {
            height: LPA::Px(100.0),
            size_keywords: lode_css::SizeKeywords {
                max_height: K::MinContent,
                ..Default::default()
            }
            .into(),
            ..block()
        },
    );
    d.text(capped, SHORT);
    let t = d.layout();
    assert!((get(&t, auto_kw).dimensions.content.height - 19.2).abs() < 0.01);
    assert!((get(&t, capped).dimensions.content.height - 19.2).abs() < 0.01);
}

#[test]
fn nested_keyword_boxes_are_measured_once_each() {
    // 200 nested `width: max-content` blocks around one line of text: each level asks for the
    // content measure of the one below, which is memoized, so this is linear.
    let mut d = Doc::new();
    let (_, body) = d.html_body();
    let mut parent = body;
    let mut ids = Vec::new();
    for _ in 0..200 {
        let kws = lode_css::SizeKeywords {
            width: K::MaxContent,
            min_width: K::MinContent,
            ..Default::default()
        };
        let id = d.el(
            parent,
            "div",
            ComputedStyle {
                size_keywords: kws.into(),
                padding: Edges::all(LP::Px(1.0)),
                ..block()
            },
        );
        ids.push(id);
        parent = id;
    }
    d.text(parent, SHORT);
    let start = std::time::Instant::now();
    let t = d.layout();
    assert!(
        start.elapsed().as_secs() < 5,
        "nested keyword boxes are linear"
    );
    // Each level adds its padding to the content of the one below.
    assert_eq!(get(&t, *ids.last().unwrap()).dimensions.content.width, 72.0);
    let first = get(&t, ids[0]).dimensions.content.width;
    assert_eq!(first, 72.0 + 2.0 * 199.0);
}

#[test]
fn maximum_nesting_of_keyword_boxes_fits_in_a_two_mib_stack() {
    for display in [
        Display::Block,
        Display::InlineBlock,
        Display::Flex,
        Display::InlineFlex,
    ] {
        std::thread::Builder::new()
            .stack_size(2 * 1024 * 1024)
            .spawn(move || {
                let mut d = Doc::new();
                let (_, body) = d.html_body();
                let mut parent = body;
                for i in 0..crate::MAX_DEPTH + 1 {
                    d.text(parent, "a b ");
                    let width = match i % 3 {
                        0 => K::MinContent,
                        1 => K::MaxContent,
                        _ => K::FitContentLp(LP::Px(50.0)),
                    };
                    parent = d.el(
                        parent,
                        "div",
                        ComputedStyle {
                            display,
                            padding: Edges::all(LP::Px(1.0)),
                            size_keywords: lode_css::SizeKeywords {
                                width,
                                min_width: K::MinContent,
                                max_width: K::MaxContent,
                                ..Default::default()
                            }
                            .into(),
                            ..ComputedStyle::default()
                        },
                    );
                }
                d.text(parent, "bottom");
                assert_finite_box(d.layout().root.as_ref().unwrap());
            })
            .expect("spawn")
            .join()
            .unwrap_or_else(|_| panic!("{display:?} keyword nesting overflowed 2 MiB"));
    }
}

// ---------- `stretch` and `stretch()` on the block axis ----------

/// A box of `text` with `f` applied, inside a wrapper of `outer` px height; its content and
/// border-box heights. The wrapper is a block formatting context (`flow-root`), so the box's
/// margins do not collapse with the wrapper's and are all off the stretch-fit size.
fn height_in(outer: f32, text: &str, f: impl FnOnce(&mut ComputedStyle)) -> (f32, f32) {
    let mut d = Doc::new();
    let (_, body) = d.html_body();
    let wrap = d.el(
        body,
        "section",
        ComputedStyle {
            height: LPA::Px(outer),
            display: Display::FlowRoot,
            ..block()
        },
    );
    let mut s = block();
    f(&mut s);
    let div = d.el(wrap, "div", s);
    d.text(div, text);
    let t = d.layout();
    let b = get(&t, div);
    (
        b.dimensions.content.height,
        b.dimensions.border_box().height,
    )
}

/// Like [`height_in`], with a plain block wrapper: the box is its first and last child, so
/// its start and end margins would collapse with the wrapper's (see [`crate::block::Adjoin`]).
fn plain_height_in(outer: f32, text: &str, f: impl FnOnce(&mut ComputedStyle)) -> (f32, f32) {
    let mut d = Doc::new();
    let (_, body) = d.html_body();
    let wrap = d.el(
        body,
        "section",
        ComputedStyle {
            height: LPA::Px(outer),
            ..block()
        },
    );
    let mut s = block();
    f(&mut s);
    let div = d.el(wrap, "div", s);
    d.text(div, text);
    let t = d.layout();
    let b = get(&t, div);
    (
        b.dimensions.content.height,
        b.dimensions.border_box().height,
    )
}

#[test]
fn stretch_fits_the_containing_block() {
    // `stretch` is the containing block's height, less the margins, border and padding.
    let f = |s: &mut ComputedStyle| {
        s.size_keywords.height = K::Stretch;
        s.margin = Edges::all(LPA::Px(5.0));
        s.padding = Edges::all(LP::Px(2.0));
        s.border_width = Edges::all(3.0);
    };
    // 200 - 10 margins - 4 padding - 6 border = 180.
    assert_eq!(height_in(200.0, SHORT, f), (180.0, 190.0));
    // A taller `height` is overridden by the keyword, not summed with it.
    let g = |s: &mut ComputedStyle| {
        s.size_keywords.height = K::Stretch;
        s.height = LPA::Px(500.0);
    };
    assert_eq!(height_in(200.0, SHORT, g), (200.0, 200.0));
}

#[test]
fn stretch_function_takes_its_argument_less_the_margins_and_edges() {
    // `height: stretch(140px); margin-bottom: 200%` (of a 20px wide containing block).
    let f = |s: &mut ComputedStyle| {
        s.size_keywords.height = K::StretchLp(LP::Px(140.0));
        s.margin.bottom = LPA::Px(40.0);
    };
    assert_eq!(height_in(200.0, SHORT, f), (100.0, 100.0));
    // A negative margin adds space; the box is not shrunk below its padding and border.
    let g = |s: &mut ComputedStyle| {
        s.size_keywords.height = K::StretchLp(LP::Px(50.0));
        s.margin.bottom = LPA::Px(-50.0);
        s.border_width.top = 100.0;
    };
    assert_eq!(height_in(200.0, SHORT, g), (0.0, 100.0));
    // `box-sizing: border-box` does not change the stretch-fit size: the argument is the
    // margin box (so the box grows by its padding and border either way).
    for sizing in [BoxSizing::ContentBox, BoxSizing::BorderBox] {
        let h = |s: &mut ComputedStyle| {
            s.size_keywords.height = K::StretchLp(LP::Px(100.0));
            s.padding.bottom = LP::Px(20.0);
            s.box_sizing = sizing;
        };
        assert_eq!(height_in(200.0, SHORT, h), (80.0, 100.0), "{sizing:?}");
    }
    // A percentage is of the containing block's height.
    let i = |s: &mut ComputedStyle| {
        s.size_keywords.height = K::StretchLp(LP::Percent(25.0));
    };
    assert_eq!(height_in(200.0, SHORT, i), (50.0, 50.0));
}

#[test]
fn stretch_is_auto_against_an_indefinite_containing_block() {
    // No definite containing block height: the property acts as `auto` (the content's height).
    let mut d = Doc::new();
    let (_, body) = d.html_body();
    let f = |s: &mut ComputedStyle| {
        s.size_keywords.height = K::Stretch;
    };
    let mut s = block();
    f(&mut s);
    let div = d.el(body, "div", s);
    d.text(div, SHORT);
    let t = d.layout();
    // One line of the fake text system.
    assert_eq!(get(&t, div).dimensions.content.height, 19.2);
}

#[test]
fn min_and_max_stretch_clamp_the_height() {
    // `max-height: stretch` caps a 500px height at the wrapper's height.
    let f = |s: &mut ComputedStyle| {
        s.height = LPA::Px(500.0);
        s.size_keywords.max_height = K::Stretch;
    };
    assert_eq!(height_in(100.0, SHORT, f), (100.0, 100.0));
    // `min-height: stretch` grows a short box to the wrapper's height.
    let g = |s: &mut ComputedStyle| {
        s.size_keywords.min_height = K::StretchLp(LP::Px(150.0));
    };
    assert_eq!(height_in(200.0, SHORT, g), (150.0, 150.0));
}

// ---------- `min-content`, `max-content` and `fit-content` on the block axis ----------

/// A box of `inner` px content with `f` applied, absolutely positioned across a relative
/// wrapper of `outer` px height (its containing block), so that `top: 0; bottom: 0` would
/// stretch it; its content height.
fn abs_height_in(outer: f32, inner: f32, f: impl FnOnce(&mut ComputedStyle)) -> f32 {
    let mut d = Doc::new();
    let (_, body) = d.html_body();
    let wrap = d.el(
        body,
        "section",
        ComputedStyle {
            position: Position::Relative,
            width: LPA::Px(100.0),
            height: LPA::Px(outer),
            ..block()
        },
    );
    let mut s = block();
    s.position = Position::Absolute;
    s.inset = Edges {
        top: LPA::Px(0.0),
        right: LPA::Px(0.0),
        bottom: LPA::Px(0.0),
        left: LPA::Px(0.0),
    };
    f(&mut s);
    let div = d.el(wrap, "div", s);
    d.el(div, "div", sized(inner));
    let t = d.layout();
    let b = get(&t, div);
    assert!(b.dimensions.content.height.is_finite());
    b.dimensions.content.height
}

#[test]
fn block_axis_intrinsic_keywords_are_the_content_block_size() {
    // For a block container the min-content block size equals the max-content one, which is
    // the content's block size (CSS Box Sizing 3 §3.2): all four keywords give the same.
    let kws = [
        K::MinContent,
        K::MaxContent,
        K::FitContent,
        K::FitContentLp(LP::Px(10.0)),
    ];
    for kw in kws {
        // `max-height: <keyword>` caps the 200px stretch-fit size at the 100px content.
        let f = |s: &mut ComputedStyle| s.size_keywords.max_height = kw.clone();
        assert_eq!(abs_height_in(200.0, 100.0, f), 100.0, "{kw:?}");
        // A cap above the stretched size does not bite.
        let g = |s: &mut ComputedStyle| s.size_keywords.max_height = kw.clone();
        assert_eq!(abs_height_in(200.0, 300.0, g), 200.0, "{kw:?}");
        // `min-height: <keyword>` floors the preferred size.
        let h = |s: &mut ComputedStyle| {
            s.height = LPA::Px(20.0);
            s.size_keywords.min_height = kw.clone();
        };
        assert_eq!(abs_height_in(200.0, 100.0, h), 100.0, "{kw:?}");
        // `height: <keyword>` is a preferred size: the content's block size, not the
        // stretch-fit size between the two offsets.
        let i = |s: &mut ComputedStyle| s.size_keywords.height = kw.clone();
        assert_eq!(abs_height_in(200.0, 100.0, i), 100.0, "{kw:?}");
        assert_eq!(abs_height_in(200.0, 300.0, i), 300.0, "{kw:?}");
    }
}

#[test]
fn max_height_fit_content_caps_a_fixed_height_in_normal_flow() {
    // A block in normal flow: `max-height` caps a 100px `height` at the 40px content, and
    // `min-height` floors a 10px one, while a 20px content keeps both as they are.
    let f = |s: &mut ComputedStyle| {
        s.height = LPA::Px(100.0);
        s.size_keywords.max_height = K::FitContent;
    };
    assert_eq!(height_in(300.0, SHORT, f), (19.2, 19.2));
    let mut d = Doc::new();
    let (_, body) = d.html_body();
    let tall = d.el(
        body,
        "div",
        ComputedStyle {
            height: LPA::Px(100.0),
            size_keywords: lode_css::SizeKeywords {
                max_height: K::FitContent,
                ..Default::default()
            }
            .into(),
            ..block()
        },
    );
    d.el(tall, "div", sized(40.0));
    let short = d.el(
        body,
        "div",
        ComputedStyle {
            height: LPA::Px(10.0),
            size_keywords: lode_css::SizeKeywords {
                min_height: K::FitContent,
                ..Default::default()
            }
            .into(),
            ..block()
        },
    );
    d.el(short, "div", sized(40.0));
    // `min-height` wins over the `max-height` keyword (CSS 2.1 §10.7): 20px of content caps
    // a 200px `height` at 20, then the 100px floor raises it.
    let floored = d.el(
        body,
        "div",
        ComputedStyle {
            height: LPA::Px(200.0),
            min_height: LPA::Px(100.0),
            size_keywords: lode_css::SizeKeywords {
                max_height: K::FitContent,
                ..Default::default()
            }
            .into(),
            ..block()
        },
    );
    d.el(floored, "div", sized(20.0));
    let t = d.layout();
    assert_eq!(get(&t, tall).dimensions.content.height, 40.0);
    assert_eq!(get(&t, short).dimensions.content.height, 40.0);
    assert_eq!(get(&t, floored).dimensions.content.height, 100.0);
}

#[test]
fn block_axis_intrinsic_keywords_are_robust() {
    // Hostile content sizes and arguments stay finite.
    for kw in [
        K::MinContent,
        K::MaxContent,
        K::FitContent,
        K::FitContentLp(LP::Px(1e30)),
    ] {
        for inner in [0.0, 1e30] {
            let f = |s: &mut ComputedStyle| {
                s.size_keywords.height = kw.clone();
                s.size_keywords.min_height = kw.clone();
                s.size_keywords.max_height = kw.clone();
            };
            let h = abs_height_in(200.0, inner, f);
            assert!(h >= 0.0 && h.is_finite(), "{kw:?}, {inner}");
        }
    }
}

#[test]
fn flex_items_treat_block_axis_intrinsic_keywords_as_auto() {
    // A flex item's block size comes from the flex algorithm: `max-height: fit-content`
    // does not clamp it there (see `lode_layout::block`).
    let mut d = Doc::new();
    let (_, body) = d.html_body();
    let flex = d.el(
        body,
        "div",
        ComputedStyle {
            display: Display::Flex,
            flex_direction: lode_css::FlexDirection::Column,
            ..block()
        },
    );
    let item = d.el(
        flex,
        "div",
        ComputedStyle {
            size_keywords: lode_css::SizeKeywords {
                max_height: K::FitContent,
                ..Default::default()
            }
            .into(),
            ..block()
        },
    );
    d.el(item, "div", sized(100.0));
    let t = d.layout();
    assert_eq!(get(&t, item).dimensions.content.height, 100.0);
}

#[test]
fn a_margin_adjoining_the_parent_does_not_reduce_the_stretch_size() {
    // A margin that would collapse with the parent's (the parent's sizing properties being
    // initial) is treated as zero by the stretch-fit size (CSS Box Sizing 4 §4.2).
    let f = |s: &mut ComputedStyle| {
        s.size_keywords.max_height = K::Stretch;
        s.margin.bottom = LPA::Px(50.0);
    };
    assert_eq!(plain_height_in(100.0, SHORT, f), (19.2, 19.2));
    // The margin is only ignored for sizing: a box that fills the wrapper still has it.
    let g = |s: &mut ComputedStyle| {
        s.size_keywords.height = K::StretchLp(LP::Px(100.0));
        s.margin.top = LPA::Px(30.0);
        s.margin.bottom = LPA::Px(50.0);
    };
    assert_eq!(plain_height_in(200.0, SHORT, g), (100.0, 100.0));
    // In a block formatting context (a float) the margins are not adjoining: they are off the
    // argument.
    let mut d = Doc::new();
    let (_, body) = d.html_body();
    let wrap = d.el(
        body,
        "section",
        ComputedStyle {
            height: LPA::Px(200.0),
            float: lode_css::Float::Left,
            ..block()
        },
    );
    let div = d.el(
        wrap,
        "div",
        ComputedStyle {
            size_keywords: lode_css::SizeKeywords {
                height: K::StretchLp(LP::Px(140.0)),
                ..Default::default()
            }
            .into(),
            margin: Edges {
                bottom: LPA::Px(40.0),
                ..Edges::all(LPA::Px(0.0))
            },
            ..block()
        },
    );
    d.text(div, SHORT);
    let t = d.layout();
    assert_eq!(get(&t, div).dimensions.content.height, 100.0);
}

#[test]
fn stretch_robustness() {
    // Hostile values resolve without panicking and stay finite.
    for f in [
        K::Stretch,
        K::StretchLp(LP::Px(0.0)),
        K::StretchLp(LP::Px(1e30)),
        K::StretchLp(LP::Px(-1e30)),
        K::StretchLp(LP::Percent(1e30)),
    ] {
        let mut d = Doc::new();
        let (_, body) = d.html_body();
        let wrap = d.el(
            body,
            "section",
            ComputedStyle {
                height: LPA::Px(200.0),
                ..block()
            },
        );
        let div = d.el(
            wrap,
            "div",
            ComputedStyle {
                size_keywords: lode_css::SizeKeywords {
                    height: f.clone(),
                    min_height: f.clone(),
                    max_height: f,
                    ..Default::default()
                }
                .into(),
                margin: Edges::all(LPA::Px(1e30)),
                ..block()
            },
        );
        d.text(div, SHORT);
        let t = d.layout();
        let b = get(&t, div);
        assert!(b.dimensions.content.height.is_finite());
        assert!(b.dimensions.border_box().height.is_finite());
        assert_finite_box(t.root.as_ref().unwrap());
    }
}

// ---------- `stretch` and `stretch()` on the inline axis ----------

#[test]
fn stretch_fits_the_containing_block_width() {
    // `stretch` is the containing block's width, less the margins, border and padding.
    let f = |s: &mut ComputedStyle| {
        s.size_keywords.width = K::Stretch;
        s.margin = Edges::all(LPA::Px(5.0));
        s.padding = Edges::all(LP::Px(2.0));
        s.border_width = Edges::all(3.0);
    };
    // 200 - 10 margins - 4 padding - 6 border = 180.
    assert_eq!(width_in(200.0, SHORT, f), 180.0);
    // The keyword overrides a specified width rather than adding to it.
    let g = |s: &mut ComputedStyle| {
        s.size_keywords.width = K::Stretch;
        s.width = LPA::Px(500.0);
    };
    assert_eq!(width_in(200.0, SHORT, g), 200.0);
}

#[test]
fn stretch_function_width_takes_its_argument_less_margins_and_edges() {
    // A percentage margin resolves against the containing block width (10% of 200 = 20).
    let f = |s: &mut ComputedStyle| {
        s.size_keywords.width = K::StretchLp(LP::Px(140.0));
        s.margin.right = LPA::Percent(10.0);
    };
    assert_eq!(width_in(200.0, SHORT, f), 120.0);
    // A negative margin adds space; the content box is not shrunk below zero.
    let g = |s: &mut ComputedStyle| {
        s.size_keywords.width = K::StretchLp(LP::Px(50.0));
        s.margin.left = LPA::Px(-50.0);
        s.border_width.left = 100.0;
    };
    assert_eq!(width_in(200.0, SHORT, g), 0.0);
    // `box-sizing` does not change the stretch-fit size.
    for sizing in [BoxSizing::ContentBox, BoxSizing::BorderBox] {
        let h = |s: &mut ComputedStyle| {
            s.size_keywords.width = K::StretchLp(LP::Px(100.0));
            s.padding.right = LP::Px(20.0);
            s.box_sizing = sizing;
        };
        assert_eq!(width_in(200.0, SHORT, h), 80.0, "{sizing:?}");
    }
    // A percentage argument is of the containing block width.
    let i = |s: &mut ComputedStyle| {
        s.size_keywords.width = K::StretchLp(LP::Percent(25.0));
    };
    assert_eq!(width_in(200.0, SHORT, i), 50.0);
}

#[test]
fn min_and_max_stretch_width_clamp() {
    // `max-width: stretch` caps a 500px width at the wrapper width.
    let f = |s: &mut ComputedStyle| {
        s.width = LPA::Px(500.0);
        s.size_keywords.max_width = K::Stretch;
    };
    assert_eq!(width_in(100.0, SHORT, f), 100.0);
    // `min-width: stretch(150px)` floors a short box.
    let g = |s: &mut ComputedStyle| {
        s.width = LPA::Px(10.0);
        s.size_keywords.min_width = K::StretchLp(LP::Px(150.0));
    };
    assert_eq!(width_in(200.0, SHORT, g), 150.0);
    // A cap with percentage: 25% of the 200px containing block.
    let h = |s: &mut ComputedStyle| {
        s.width = LPA::Px(500.0);
        s.size_keywords.max_width = K::StretchLp(LP::Percent(25.0));
    };
    assert_eq!(width_in(200.0, SHORT, h), 50.0);
}

#[test]
fn stretch_width_is_auto_in_an_intrinsic_contribution() {
    // A shrink-to-fit inline-block has no definite containing block width for its child: the
    // child's `stretch` (and a percentage `stretch()`) acts as `auto`, so the inline-block is
    // as wide as the child's content.
    for (kw, want) in [
        (K::Stretch, 72.0),
        (K::StretchLp(LP::Percent(50.0)), 72.0),
        // A length argument needs no containing block width.
        (K::StretchLp(LP::Px(90.0)), 90.0),
    ] {
        let mut d = Doc::new();
        let (_, body) = d.html_body();
        let ib = d.el(
            body,
            "span",
            ComputedStyle {
                display: Display::InlineBlock,
                ..ComputedStyle::default()
            },
        );
        let child = d.el(
            ib,
            "div",
            ComputedStyle {
                size_keywords: lode_css::SizeKeywords {
                    width: kw.clone(),
                    ..Default::default()
                }
                .into(),
                ..block()
            },
        );
        d.text(child, SHORT);
        let t = d.layout();
        let w = get_any(&t, ib).dimensions.content.width;
        assert_eq!(w, want, "{kw:?}");
    }
}

#[test]
fn stretch_width_on_an_inline_block_and_a_table() {
    // An inline-block in a 200px line: `stretch(50%)` is 100px.
    let mut d = Doc::new();
    let (_, body) = d.html_body();
    let wrap = d.el(
        body,
        "section",
        ComputedStyle {
            width: LPA::Px(200.0),
            ..block()
        },
    );
    let ib = d.el(
        wrap,
        "span",
        ComputedStyle {
            display: Display::InlineBlock,
            size_keywords: lode_css::SizeKeywords {
                width: K::StretchLp(LP::Percent(50.0)),
                min_width: K::StretchLp(LP::Px(20.0)),
                ..Default::default()
            }
            .into(),
            ..ComputedStyle::default()
        },
    );
    d.text(ib, SHORT);
    let table = d.el(
        wrap,
        "table",
        ComputedStyle {
            display: Display::Table,
            size_keywords: lode_css::SizeKeywords {
                width: K::StretchLp(LP::Px(120.0)),
                ..Default::default()
            }
            .into(),
            ..block()
        },
    );
    let row = d.el(
        table,
        "tr",
        ComputedStyle {
            display: Display::TableRow,
            ..ComputedStyle::default()
        },
    );
    let cell = d.el(
        row,
        "td",
        ComputedStyle {
            display: Display::TableCell,
            ..ComputedStyle::default()
        },
    );
    d.text(cell, SHORT);
    let t = d.layout();
    assert_eq!(get_any(&t, ib).dimensions.content.width, 100.0);
    assert_eq!(get(&t, table).dimensions.content.width, 120.0);
}

#[test]
fn stretch_width_on_flex_and_grid_items_and_out_of_flow_boxes() {
    // A flex item and a grid item: `stretch` fills the 200px container less its margins.
    let mut d = Doc::new();
    let (_, body) = d.html_body();
    let flex = d.el(
        body,
        "div",
        ComputedStyle {
            display: Display::Flex,
            width: LPA::Px(200.0),
            ..block()
        },
    );
    let item = d.el(
        flex,
        "div",
        ComputedStyle {
            flex_shrink: 0.0,
            margin: Edges {
                left: LPA::Px(10.0),
                right: LPA::Px(10.0),
                ..Edges::all(LPA::Px(0.0))
            },
            size_keywords: lode_css::SizeKeywords {
                width: K::Stretch,
                ..Default::default()
            }
            .into(),
            ..block()
        },
    );
    d.text(item, SHORT);
    let grid = d.el(
        body,
        "div",
        ComputedStyle {
            display: Display::Grid,
            width: LPA::Px(200.0),
            ..block()
        },
    );
    let cell = d.el(
        grid,
        "div",
        ComputedStyle {
            justify_self: Some(lode_css::AlignItems::Stretch),
            margin: Edges {
                left: LPA::Px(10.0),
                right: LPA::Px(10.0),
                ..Edges::all(LPA::Px(0.0))
            },
            size_keywords: lode_css::SizeKeywords {
                width: K::StretchLp(LP::Percent(50.0)),
                ..Default::default()
            }
            .into(),
            ..block()
        },
    );
    d.text(cell, SHORT);
    let t = d.layout();
    assert_eq!(get(&t, item).dimensions.content.width, 180.0);
    assert_eq!(get(&t, cell).dimensions.content.width, 80.0);
    // Absolutely positioned in a 300px containing block: `stretch(50%)` is 150px.
    let f = |s: &mut ComputedStyle| s.size_keywords.width = K::StretchLp(LP::Percent(50.0));
    assert_eq!(abs_width_in(300.0, 80.0, f), 150.0);
}

#[test]
fn stretch_width_robustness() {
    // Hostile values resolve without panicking and stay finite.
    for f in [
        K::Stretch,
        K::StretchLp(LP::Px(0.0)),
        K::StretchLp(LP::Px(1e30)),
        K::StretchLp(LP::Px(-1e30)),
        K::StretchLp(LP::Percent(1e30)),
    ] {
        let h = |s: &mut ComputedStyle| {
            s.size_keywords.width = f.clone();
            s.size_keywords.min_width = f.clone();
            s.size_keywords.max_width = f.clone();
            s.margin.left = LPA::Px(1e30);
            s.margin.right = LPA::Px(1e30);
        };
        let w = width_in(200.0, SHORT, h);
        assert!(w.is_finite() && w >= 0.0);
    }
}

#[test]
fn grid_min_content_width_counts_a_definite_item_width() {
    // A grid item's content-based minimum size is its specified size suggestion when it has
    // one (Grid 1 §6.6), so the column keeps a 100px item's width even with no content.
    let mut d = Doc::new();
    let (_, body) = d.html_body();
    let mut s = ComputedStyle {
        display: Display::Grid,
        ..ComputedStyle::default()
    };
    s.size_keywords.width = K::MinContent;
    let grid = d.el(body, "div", s);
    let mut item = block();
    item.width = LPA::Px(100.0);
    d.el(grid, "div", item);
    let t = d.layout();
    assert_eq!(get(&t, grid).dimensions.content.width, 100.0);
}

// ---------- `min-content`, `max-content` and `fit-content` on absolute widths ----------

/// A box with `inner` px content width and `f` applied, absolutely positioned across a
/// relative wrapper of `outer` px width (its containing block), so that `left: 0; right: 0`
/// would stretch it; its content width.
fn abs_width_in(outer: f32, inner: f32, f: impl FnOnce(&mut ComputedStyle)) -> f32 {
    let mut d = Doc::new();
    let (_, body) = d.html_body();
    let wrap = d.el(
        body,
        "section",
        ComputedStyle {
            position: Position::Relative,
            width: LPA::Px(outer),
            height: LPA::Px(100.0),
            ..block()
        },
    );
    let mut s = block();
    s.position = Position::Absolute;
    s.inset = Edges {
        top: LPA::Px(0.0),
        right: LPA::Px(0.0),
        bottom: LPA::Px(0.0),
        left: LPA::Px(0.0),
    };
    f(&mut s);
    let div = d.el(wrap, "div", s);
    d.el(
        div,
        "div",
        ComputedStyle {
            width: LPA::Px(inner),
            height: LPA::Px(1.0),
            ..block()
        },
    );
    let t = d.layout();
    get(&t, div).dimensions.content.width
}

#[test]
fn absolute_width_keywords_are_the_content_inline_size() {
    // `width: <keyword>` is the content's inline size, not the stretch-fit size between
    // the two offsets.
    let kws = [
        K::MinContent,
        K::MaxContent,
        K::FitContent,
        K::FitContentLp(LP::Px(10.0)),
    ];
    for kw in kws {
        let f = |s: &mut ComputedStyle| s.size_keywords.width = kw.clone();
        assert_eq!(abs_width_in(300.0, 80.0, f), 80.0, "{kw:?}");
        // `max-width: <keyword>` caps a wider box at the content's inline size.
        let g = |s: &mut ComputedStyle| {
            s.width = LPA::Px(120.0);
            s.size_keywords.max_width = kw.clone();
        };
        assert_eq!(abs_width_in(300.0, 80.0, g), 80.0, "{kw:?}");
        // `min-width: <keyword>` floors a narrower one.
        let h = |s: &mut ComputedStyle| {
            s.width = LPA::Px(20.0);
            s.size_keywords.min_width = kw.clone();
        };
        assert_eq!(abs_width_in(300.0, 80.0, h), 80.0, "{kw:?}");
    }
    // `fit-content` is clamped to the room the offsets leave and `fit-content(L)` to `L`.
    let f = |s: &mut ComputedStyle| s.size_keywords.width = K::FitContent;
    assert_eq!(abs_text_width(50.0, SHORT, f), 50.0);
    assert_eq!(abs_text_width(20.0, SHORT, f), 32.0);
    assert_eq!(abs_text_width(200.0, SHORT, f), 72.0);
    let g = |s: &mut ComputedStyle| s.size_keywords.width = K::FitContentLp(LP::Px(40.0));
    assert_eq!(abs_text_width(200.0, SHORT, g), 40.0);
}

/// An absolutely positioned box holding `text` across a wrapper of `outer` px width.
fn abs_text_width(outer: f32, text: &str, f: impl FnOnce(&mut ComputedStyle)) -> f32 {
    let mut d = Doc::new();
    let (_, body) = d.html_body();
    let wrap = d.el(
        body,
        "section",
        ComputedStyle {
            position: Position::Relative,
            width: LPA::Px(outer),
            height: LPA::Px(100.0),
            ..block()
        },
    );
    let mut s = block();
    s.position = Position::Absolute;
    s.inset = Edges {
        top: LPA::Px(0.0),
        right: LPA::Px(0.0),
        bottom: LPA::Px(0.0),
        left: LPA::Px(0.0),
    };
    f(&mut s);
    let div = d.el(wrap, "div", s);
    d.text(div, text);
    let t = d.layout();
    get(&t, div).dimensions.content.width
}

// ---------- `stretch` and `stretch()` on inline-blocks, replaced boxes and positioned boxes ----------

/// A wrapper of `outer` px content height (`flow-root`), holding an absolutely positioned
/// block `f` whose containing block is the wrapper's padding box (padding 5px block, 3px
/// inline, border 2px); returns the child's content and border-box heights.
fn placed_height_in(outer: f32, f: impl FnOnce(&mut ComputedStyle)) -> (f32, f32) {
    let mut d = Doc::new();
    let (_, body) = d.html_body();
    let wrap = d.el(
        body,
        "section",
        ComputedStyle {
            position: Position::Relative,
            width: LPA::Px(40.0),
            height: LPA::Px(outer),
            display: Display::FlowRoot,
            padding: Edges {
                top: LP::Px(5.0),
                right: LP::Px(3.0),
                bottom: LP::Px(5.0),
                left: LP::Px(3.0),
            },
            border_width: Edges::all(2.0),
            ..block()
        },
    );
    let mut s = block();
    s.position = Position::Absolute;
    s.margin = Edges {
        top: LPA::Px(2.0),
        right: LPA::Px(2.0),
        bottom: LPA::Px(3.0),
        left: LPA::Px(3.0),
    };
    s.padding = Edges::all(LP::Px(2.0));
    s.border_width = Edges::all(3.0);
    f(&mut s);
    let div = d.el(wrap, "div", s);
    d.el(div, "div", sized(10.0));
    let t = d.layout();
    let b = get(&t, div);
    (
        b.dimensions.content.height,
        b.dimensions.border_box().height,
    )
}

#[test]
fn stretch_block_axis_on_inline_blocks() {
    // An inline-block in a 100px high block: `height: stretch` fills the containing block's
    // content box less its margins, border and padding.
    let mut d = Doc::new();
    let (_, body) = d.html_body();
    let wrap = d.el(
        body,
        "section",
        ComputedStyle {
            height: LPA::Px(100.0),
            ..block()
        },
    );
    let ib = d.el(
        wrap,
        "span",
        ComputedStyle {
            display: Display::InlineBlock,
            margin: Edges::all(LPA::Px(2.5)),
            padding: Edges::all(LP::Px(2.0)),
            border_width: Edges::all(3.0),
            size_keywords: lode_css::SizeKeywords {
                height: K::Stretch,
                ..Default::default()
            }
            .into(),
            ..ComputedStyle::default()
        },
    );
    let t = d.layout();
    let b = get_any(&t, ib);
    // 100 - 5 margins - 4 padding - 6 border = 85 content, 95 border box.
    assert_eq!(b.dimensions.content.height, 85.0);
    assert_eq!(b.dimensions.border_box().height, 95.0);
}

#[test]
fn stretch_block_axis_on_positioned_boxes() {
    // Containing block padding box height: 50 + 2 * 5 = 60.
    // Both insets 0: margin box fills the padding box: 60 - 5 margins = 55 border box.
    let f = |s: &mut ComputedStyle| {
        s.size_keywords.height = K::Stretch;
        s.inset.top = LPA::Px(0.0);
        s.inset.bottom = LPA::Px(0.0);
    };
    assert_eq!(placed_height_in(50.0, f), (45.0, 55.0));
    // No insets: the static position is the containing block's content origin (5px down);
    // stretch reaches its padding-box end: 55 - 5 margins = 50 border box.
    let g = |s: &mut ComputedStyle| s.size_keywords.height = K::Stretch;
    assert_eq!(placed_height_in(50.0, g), (40.0, 50.0));
    // One inset: the stretch-fit area starts (or ends) at it.
    for side in [true, false] {
        let h = move |s: &mut ComputedStyle| {
            s.size_keywords.height = K::Stretch;
            if side {
                s.inset.top = LPA::Px(10.0);
            } else {
                s.inset.bottom = LPA::Px(10.0);
            }
        };
        assert_eq!(placed_height_in(50.0, h), (35.0, 45.0), "{side}");
    }
    // An inset past the far edge shrinks to the border and padding.
    let h = |s: &mut ComputedStyle| {
        s.size_keywords.height = K::Stretch;
        s.inset.bottom = LPA::Px(55.0);
    };
    assert_eq!(placed_height_in(50.0, h), (0.0, 10.0));
    // `stretch(L)` takes its argument (not the containing block) less margins and edges.
    let i = |s: &mut ComputedStyle| {
        s.size_keywords.height = K::StretchLp(LP::Px(150.0));
        s.margin.bottom = LPA::Px(45.0);
    };
    // 150 - 50 bottom and 2 top margins - 10 border and padding = 93 content.
    assert_eq!(placed_height_in(50.0, i), (93.0, 103.0));
    // min-height and max-height clamp the height.
    let j = |s: &mut ComputedStyle| {
        s.height = LPA::Px(0.0);
        s.inset.top = LPA::Px(0.0);
        s.inset.bottom = LPA::Px(0.0);
        s.size_keywords.min_height = K::Stretch;
    };
    assert_eq!(placed_height_in(50.0, j), (45.0, 55.0));
    let k = |s: &mut ComputedStyle| {
        s.height = LPA::Px(500.0);
        s.inset.top = LPA::Px(0.0);
        s.inset.bottom = LPA::Px(0.0);
        s.size_keywords.max_height = K::Stretch;
    };
    assert_eq!(placed_height_in(50.0, k), (45.0, 55.0));
    // A percentage child sees the stretched height as definite.
    let mut d = Doc::new();
    let (_, body) = d.html_body();
    let wrap = d.el(
        body,
        "section",
        ComputedStyle {
            position: Position::Relative,
            width: LPA::Px(40.0),
            height: LPA::Px(100.0),
            ..block()
        },
    );
    let mut s = block();
    s.position = Position::Absolute;
    s.inset.top = LPA::Px(0.0);
    s.inset.bottom = LPA::Px(0.0);
    s.size_keywords = lode_css::SizeKeywords {
        height: K::Stretch,
        ..Default::default()
    }
    .into();
    let abs = d.el(wrap, "div", s);
    let child = d.el(
        abs,
        "div",
        ComputedStyle {
            height: LPA::Percent(100.0),
            ..block()
        },
    );
    let t = d.layout();
    assert_eq!(get(&t, abs).dimensions.content.height, 100.0);
    assert_eq!(get(&t, child).dimensions.content.height, 100.0);
}

#[test]
fn stretch_block_axis_on_positioned_boxes_in_a_grid() {
    // A static position in a grid container starts at its padding-box origin (the WPT
    // `stretch*-size-001` expectation): 50 + 10 padding = 60 - 5 margins = 55 border box.
    let mut d = Doc::new();
    let (_, body) = d.html_body();
    let wrap = d.el(
        body,
        "section",
        ComputedStyle {
            position: Position::Relative,
            display: Display::Grid,
            width: LPA::Px(40.0),
            height: LPA::Px(50.0),
            padding: Edges {
                top: LP::Px(5.0),
                right: LP::Px(3.0),
                bottom: LP::Px(5.0),
                left: LP::Px(3.0),
            },
            ..block()
        },
    );
    let mut s = block();
    s.position = Position::Absolute;
    s.margin = Edges {
        top: LPA::Px(2.0),
        right: LPA::Px(2.0),
        bottom: LPA::Px(3.0),
        left: LPA::Px(3.0),
    };
    s.padding = Edges::all(LP::Px(2.0));
    s.border_width = Edges::all(3.0);
    s.size_keywords = lode_css::SizeKeywords {
        height: K::Stretch,
        width: K::Stretch,
        ..Default::default()
    }
    .into();
    let div = d.el(wrap, "div", s);
    let t = d.layout();
    let b = get(&t, div);
    assert_eq!(b.dimensions.border_box().height, 55.0);
    // 40 content + 6 inline padding - 5 margins = 41 border box.
    assert_eq!(b.dimensions.border_box().width, 41.0);
}

#[test]
fn stretch_block_axis_min_height_transfers_through_an_abs_aspect_ratio() {
    // `min-height: stretch(150px)` with a 50px bottom margin is 100px; aspect-ratio 1:1
    // transfers it to the width (CSS Box Sizing 4 §7.2).
    let mut d = Doc::new();
    let (_, body) = d.html_body();
    let wrap = d.el(
        body,
        "section",
        ComputedStyle {
            position: Position::Relative,
            width: LPA::Px(200.0),
            height: LPA::Px(400.0),
            ..block()
        },
    );
    let mut s = block();
    s.position = Position::Absolute;
    s.inset.top = LPA::Px(0.0);
    s.inset.left = LPA::Px(0.0);
    s.aspect_ratio = Some(1.0);
    s.margin.bottom = LPA::Px(50.0);
    s.size_keywords = lode_css::SizeKeywords {
        min_height: K::StretchLp(LP::Px(150.0)),
        ..Default::default()
    }
    .into();
    let div = d.el(wrap, "div", s);
    let t = d.layout();
    let b = get(&t, div);
    assert_eq!(b.dimensions.content.width, 100.0);
    assert_eq!(b.dimensions.content.height, 100.0);
}

#[test]
fn stretch_block_axis_positioned_robustness() {
    for f in [
        K::Stretch,
        K::StretchLp(LP::Px(1e30)),
        K::StretchLp(LP::Px(-1e30)),
        K::StretchLp(LP::Percent(1e30)),
    ] {
        let h = |s: &mut ComputedStyle| {
            s.size_keywords.height = f.clone();
            s.size_keywords.min_height = f.clone();
            s.size_keywords.max_height = f.clone();
            s.inset.top = LPA::Px(1e30);
            s.inset.bottom = LPA::Px(-1e30);
            s.margin.top = LPA::Px(1e30);
            s.margin.bottom = LPA::Px(1e30);
        };
        let mut d = Doc::new();
        let (_, body) = d.html_body();
        let wrap = d.el(
            body,
            "section",
            ComputedStyle {
                position: Position::Relative,
                width: LPA::Px(100.0),
                height: LPA::Px(200.0),
                ..block()
            },
        );
        let mut s = block();
        s.position = Position::Absolute;
        h(&mut s);
        let div = d.el(wrap, "div", s);
        d.text(div, SHORT);
        let t = d.layout();
        let b = get(&t, div);
        assert!(b.dimensions.content.height.is_finite());
        assert!(b.dimensions.content.height >= 0.0);
        assert_finite_box(t.root.as_ref().unwrap());
    }
}

// ---------- `stretch` and `stretch()` on flex and grid items ----------

fn grid_px(v: f32) -> lode_css::TrackSize {
    let b = lode_css::TrackBreadth::Length(LP::Px(v));
    lode_css::TrackSize {
        min: b.clone(),
        max: b,
    }
}

fn flex_style(direction: lode_css::FlexDirection) -> ComputedStyle {
    ComputedStyle {
        display: Display::Flex,
        flex_direction: direction,
        ..block()
    }
}

fn stretch_height_style(f: impl FnOnce(&mut ComputedStyle)) -> ComputedStyle {
    let mut s = block();
    f(&mut s);
    s.size_keywords = lode_css::SizeKeywords {
        height: K::Stretch,
        ..Default::default()
    }
    .into();
    s
}

#[test]
fn flex_row_stretch_height_fills_the_line() {
    let mut d = Doc::new();
    let (_, body) = d.html_body();
    let flex = d.el(
        body,
        "div",
        ComputedStyle {
            height: LPA::Px(100.0),
            ..flex_style(lode_css::FlexDirection::Row)
        },
    );
    let item = d.el(
        flex,
        "div",
        stretch_height_style(|s| {
            s.margin = Edges::all(LPA::Px(5.0));
            s.padding = Edges::all(LP::Px(2.0));
            s.border_width = Edges::all(3.0);
        }),
    );
    let t = d.layout();
    let b = get(&t, item);
    // 100 - 10 margins - 4 padding - 6 border = 80 content, 90 border box.
    assert_eq!(b.dimensions.content.height, 80.0);
    assert_eq!(b.dimensions.border_box().height, 90.0);
}

#[test]
fn flex_row_wrap_stretch_height_uses_the_line_cross_size() {
    let mut d = Doc::new();
    let (_, body) = d.html_body();
    let flex = d.el(
        body,
        "div",
        ComputedStyle {
            width: LPA::Px(200.0),
            height: LPA::Px(50.0),
            flex_wrap: lode_css::FlexWrap::Wrap,
            align_content: lode_css::AlignContent::Start,
            ..flex_style(lode_css::FlexDirection::Row)
        },
    );
    let item = d.el(
        flex,
        "div",
        stretch_height_style(|s| {
            s.width = LPA::Px(20.0);
            s.margin.top = LPA::Px(2.0);
            s.margin.bottom = LPA::Px(3.0);
        }),
    );
    d.el(
        flex,
        "div",
        ComputedStyle {
            width: LPA::Px(20.0),
            height: LPA::Px(60.0),
            ..block()
        },
    );
    let t = d.layout();
    // The line is 60px tall (its tallest item), taller than the 50px container.
    assert_eq!(get(&t, item).dimensions.border_box().height, 55.0);

    // An indefinite container height: the line is as tall as its content.
    let mut d = Doc::new();
    let (_, body) = d.html_body();
    let flex = d.el(
        body,
        "div",
        ComputedStyle {
            width: LPA::Px(200.0),
            flex_wrap: lode_css::FlexWrap::Wrap,
            align_content: lode_css::AlignContent::Start,
            ..flex_style(lode_css::FlexDirection::Row)
        },
    );
    let item = d.el(
        flex,
        "div",
        stretch_height_style(|s| s.width = LPA::Px(20.0)),
    );
    d.el(
        flex,
        "div",
        ComputedStyle {
            width: LPA::Px(20.0),
            height: LPA::Px(100.0),
            ..block()
        },
    );
    let t = d.layout();
    assert_eq!(get(&t, item).dimensions.content.height, 100.0);
}

#[test]
fn flex_column_stretch_height_fills_the_main_axis() {
    let mut d = Doc::new();
    let (_, body) = d.html_body();
    let flex = d.el(
        body,
        "div",
        ComputedStyle {
            height: LPA::Px(100.0),
            ..flex_style(lode_css::FlexDirection::Column)
        },
    );
    let item = d.el(
        flex,
        "div",
        stretch_height_style(|s| s.margin = Edges::all(LPA::Px(5.0))),
    );
    let t = d.layout();
    assert_eq!(get(&t, item).dimensions.border_box().height, 90.0);

    // `min-height: stretch` floors and `max-height: stretch` caps; the minimum wins.
    let mut d = Doc::new();
    let (_, body) = d.html_body();
    let flex = d.el(
        body,
        "div",
        ComputedStyle {
            height: LPA::Px(200.0),
            ..flex_style(lode_css::FlexDirection::Column)
        },
    );
    let capped = d.el(
        flex,
        "div",
        ComputedStyle {
            height: LPA::Px(300.0),
            min_height: LPA::Px(250.0),
            size_keywords: lode_css::SizeKeywords {
                max_height: K::Stretch,
                ..Default::default()
            }
            .into(),
            ..block()
        },
    );
    let floored = d.el(
        flex,
        "div",
        ComputedStyle {
            height: LPA::Px(10.0),
            size_keywords: lode_css::SizeKeywords {
                min_height: K::Stretch,
                ..Default::default()
            }
            .into(),
            ..block()
        },
    );
    let t = d.layout();
    // 300 clamped to 200, then floored at 250; min wins over max.
    assert_eq!(get(&t, capped).dimensions.content.height, 250.0);
    assert_eq!(get(&t, floored).dimensions.content.height, 200.0);
}

#[test]
fn flex_stretch_minimum_never_gives_a_negative_content_size() {
    let mut d = Doc::new();
    let (_, body) = d.html_body();
    let flex = d.el(
        body,
        "div",
        ComputedStyle {
            height: LPA::Px(0.0),
            ..flex_style(lode_css::FlexDirection::Row)
        },
    );
    let item = d.el(
        flex,
        "div",
        ComputedStyle {
            border_width: Edges::all(100.0),
            size_keywords: lode_css::SizeKeywords {
                min_height: K::Stretch,
                ..Default::default()
            }
            .into(),
            ..block()
        },
    );
    let t = d.layout();
    let b = get(&t, item);
    assert_eq!(b.dimensions.content.height, 0.0);
    assert_eq!(b.dimensions.border_box().height, 200.0);
}

#[test]
fn flex_wrap_column_width_stretch_uses_the_line_cross_size() {
    let mut d = Doc::new();
    let (_, body) = d.html_body();
    let flex = d.el(
        body,
        "div",
        ComputedStyle {
            width: LPA::Px(100.0),
            height: LPA::Px(100.0),
            flex_wrap: lode_css::FlexWrap::Wrap,
            align_content: lode_css::AlignContent::Start,
            ..flex_style(lode_css::FlexDirection::Column)
        },
    );
    let width_stretch = |h: f32| ComputedStyle {
        height: LPA::Px(h),
        size_keywords: lode_css::SizeKeywords {
            width: K::Stretch,
            ..Default::default()
        }
        .into(),
        ..block()
    };
    let a = d.el(flex, "div", width_stretch(75.0));
    d.el(
        flex,
        "div",
        ComputedStyle {
            width: LPA::Px(150.0),
            height: LPA::Px(20.0),
            ..block()
        },
    );
    let b = d.el(flex, "div", width_stretch(75.0));
    let t = d.layout();
    assert_eq!(get(&t, a).dimensions.content.width, 150.0);
    assert_eq!(get(&t, b).dimensions.content.width, 100.0);
}

#[test]
fn flex_aspect_ratio_height_stretch_transfers_to_width() {
    let mut d = Doc::new();
    let (_, body) = d.html_body();
    let flex = d.el(
        body,
        "div",
        ComputedStyle {
            width: LPA::Px(50.0),
            height: LPA::Px(100.0),
            align_items: lode_css::AlignItems::FlexStart,
            ..flex_style(lode_css::FlexDirection::Row)
        },
    );
    let item = d.el(
        flex,
        "div",
        ComputedStyle {
            flex_grow: 0.0,
            flex_shrink: 0.0,
            aspect_ratio: Some(0.5),
            margin: Edges {
                bottom: LPA::Px(50.0),
                ..Edges::all(LPA::Px(0.0))
            },
            size_keywords: lode_css::SizeKeywords {
                height: K::StretchLp(LP::Px(150.0)),
                ..Default::default()
            }
            .into(),
            ..block()
        },
    );
    let t = d.layout();
    let b = get(&t, item);
    // The 150px margin box less its 50px margin is 100px tall; ratio 1/2 gives 50px wide.
    assert_eq!(b.dimensions.content.height, 100.0);
    assert_eq!(b.dimensions.content.width, 50.0);
}

#[test]
fn grid_item_height_stretch_uses_the_grid_area() {
    let mut d = Doc::new();
    let (_, body) = d.html_body();
    let grid = d.el(
        body,
        "div",
        ComputedStyle {
            display: Display::Grid,
            grid_template_rows: vec![grid_px(35.0)],
            ..block()
        },
    );
    let item = d.el(
        grid,
        "div",
        stretch_height_style(|s| {
            s.margin.top = LPA::Px(2.0);
            s.margin.bottom = LPA::Px(3.0);
            s.padding = Edges::all(LP::Px(2.0));
            s.border_width = Edges::all(3.0);
        }),
    );
    let t = d.layout();
    let b = get(&t, item);
    assert_eq!(b.dimensions.border_box().height, 30.0);
    assert_eq!(b.dimensions.content.height, 20.0);

    // An auto row track stretched to the container's definite height.
    let mut d = Doc::new();
    let (_, body) = d.html_body();
    let grid = d.el(
        body,
        "div",
        ComputedStyle {
            display: Display::Grid,
            height: LPA::Px(50.0),
            ..block()
        },
    );
    let item = d.el(
        grid,
        "div",
        stretch_height_style(|s| {
            s.margin.top = LPA::Px(2.0);
            s.margin.bottom = LPA::Px(3.0);
        }),
    );
    let t = d.layout();
    assert_eq!(get(&t, item).dimensions.border_box().height, 45.0);
}

#[test]
fn grid_item_min_and_max_stretch_clamp_the_height() {
    let mut d = Doc::new();
    let (_, body) = d.html_body();
    let grid = d.el(
        body,
        "div",
        ComputedStyle {
            display: Display::Grid,
            grid_template_rows: vec![grid_px(35.0)],
            ..block()
        },
    );
    let capped = d.el(
        grid,
        "div",
        ComputedStyle {
            height: LPA::Px(55.0),
            margin: Edges {
                top: LPA::Px(2.0),
                bottom: LPA::Px(3.0),
                ..Edges::all(LPA::Px(0.0))
            },
            size_keywords: lode_css::SizeKeywords {
                max_height: K::Stretch,
                ..Default::default()
            }
            .into(),
            ..block()
        },
    );
    let t = d.layout();
    // 35px area less the 5px margins: a 30px border box.
    assert_eq!(get(&t, capped).dimensions.border_box().height, 30.0);

    let mut d = Doc::new();
    let (_, body) = d.html_body();
    let grid = d.el(
        body,
        "div",
        ComputedStyle {
            display: Display::Grid,
            grid_template_rows: vec![grid_px(35.0)],
            ..block()
        },
    );
    let floored = d.el(
        grid,
        "div",
        ComputedStyle {
            height: LPA::Px(0.0),
            margin: Edges {
                top: LPA::Px(2.0),
                bottom: LPA::Px(3.0),
                ..Edges::all(LPA::Px(0.0))
            },
            size_keywords: lode_css::SizeKeywords {
                min_height: K::StretchLp(LP::Px(50.0)),
                ..Default::default()
            }
            .into(),
            ..block()
        },
    );
    let t = d.layout();
    // stretch(50px) less the 5px margins: a 45px box.
    assert_eq!(get(&t, floored).dimensions.border_box().height, 45.0);
}

#[test]
fn grid_item_height_stretch_respects_auto_track_contribution() {
    // An indefinite-height auto track falls back to the content size for `stretch`
    // (WPT grid-item-height-001), and `max-height: stretch` resolves against the track.
    let mut d = Doc::new();
    let (_, body) = d.html_body();
    let grid = d.el(
        body,
        "div",
        ComputedStyle {
            display: Display::Grid,
            ..block()
        },
    );
    let item = d.el(
        grid,
        "div",
        stretch_height_style(|s| {
            s.height = LPA::Auto;
        }),
    );
    d.el(item, "div", sized(20.0));
    let t = d.layout();
    assert_eq!(get(&t, item).dimensions.content.height, 20.0);
}

// ---------- `stretch` and `stretch()` on tables ----------

/// A table `t` inside a `section` with `f` applied, with one row and one cell with `cf`
/// applied. Returns (tree, table, row, cell).
fn table_in(
    outer: Option<f32>,
    f: impl FnOnce(&mut ComputedStyle),
    cf: impl FnOnce(&mut ComputedStyle),
) -> (LayoutTree, NodeId, NodeId, NodeId) {
    let mut d = Doc::new();
    let (_, body) = d.html_body();
    let wrap = d.el(
        body,
        "section",
        ComputedStyle {
            width: LPA::Px(200.0),
            height: outer.map_or(LPA::Auto, LPA::Px),
            display: Display::Block,
            ..block()
        },
    );
    let mut ts = block();
    ts.display = Display::Table;
    f(&mut ts);
    let table = d.el(wrap, "table", ts);
    let row = d.el(
        table,
        "tr",
        ComputedStyle {
            display: Display::TableRow,
            ..ComputedStyle::default()
        },
    );
    let mut cs = ComputedStyle {
        display: Display::TableCell,
        ..ComputedStyle::default()
    };
    cf(&mut cs);
    let cell = d.el(row, "td", cs);
    (d.layout(), table, row, cell)
}

#[test]
fn table_block_axis_stretch() {
    let kw = |s: &mut ComputedStyle| s.size_keywords.height = K::Stretch;
    // Indefinite containing block height: acts as `auto` (no content, height 0).
    let (t, table, _, cell) = table_in(None, kw, |_| {});
    assert_eq!(get(&t, table).dimensions.content.height, 0.0);
    assert_eq!(get(&t, cell).dimensions.content.height, 0.0);
    // Definite containing block height: the table fills it.
    let (t, table, _, cell) = table_in(Some(200.0), kw, |_| {});
    assert_eq!(get(&t, table).dimensions.content.height, 200.0);
    assert_eq!(get(&t, cell).dimensions.content.height, 200.0);
    // `stretch(140px)` with a 40px bottom margin: 100px margin box.
    let (t, table, _, _) = table_in(
        Some(300.0),
        |s| {
            s.size_keywords.height = K::StretchLp(LP::Px(140.0));
            s.margin.bottom = LPA::Px(40.0);
        },
        |_| {},
    );
    assert_eq!(get(&t, table).dimensions.content.height, 100.0);
    // A percentage argument resolves against the definite containing block; min wins.
    let (t, table, _, _) = table_in(
        Some(400.0),
        |s| {
            s.size_keywords.height = K::StretchLp(LP::Percent(25.0));
            s.size_keywords.min_height = K::StretchLp(LP::Px(150.0));
            s.size_keywords.max_height = K::StretchLp(LP::Px(50.0));
        },
        |_| {},
    );
    assert_eq!(get(&t, table).dimensions.content.height, 150.0);
}

#[test]
fn row_row_group_and_cell_block_axis_stretch() {
    // In a table without a definite height `stretch` acts as `auto`.
    let (t, _, row, cell) = table_in(None, |_| {}, |s| s.size_keywords.height = K::Stretch);
    assert_eq!(get(&t, row).dimensions.content.height, 0.0);
    assert_eq!(get(&t, cell).dimensions.content.height, 0.0);
    // In a table with a definite height the cell fills the table's content height.
    let (t, table, row, cell) = table_in(
        Some(200.0),
        |s| s.size_keywords.height = K::StretchLp(LP::Px(80.0)),
        |s| s.size_keywords.height = K::Stretch,
    );
    assert_eq!(get(&t, table).dimensions.content.height, 80.0);
    assert_eq!(get(&t, row).dimensions.content.height, 80.0);
    assert_eq!(get(&t, cell).dimensions.content.height, 80.0);
    // A `stretch()` length on the cell is definite even in an indefinite table.
    let (t, _, row, cell) = table_in(
        None,
        |_| {},
        |s| {
            s.size_keywords.height = K::StretchLp(LP::Px(45.0));
        },
    );
    assert_eq!(get(&t, row).dimensions.content.height, 45.0);
    assert_eq!(get(&t, cell).dimensions.content.height, 45.0);
}

#[test]
fn row_group_stretch_is_a_minimum_on_its_rows() {
    let mut d = Doc::new();
    let (_, body) = d.html_body();
    let table = d.el(
        body,
        "table",
        ComputedStyle {
            display: Display::Table,
            height: LPA::Px(100.0),
            ..block()
        },
    );
    let group = d.el(
        table,
        "tbody",
        ComputedStyle {
            display: Display::TableRowGroup,
            size_keywords: lode_css::SizeKeywords {
                height: K::Stretch,
                ..Default::default()
            }
            .into(),
            ..ComputedStyle::default()
        },
    );
    let mut rows = Vec::new();
    for _ in 0..2 {
        let row = d.el(
            group,
            "tr",
            ComputedStyle {
                display: Display::TableRow,
                ..ComputedStyle::default()
            },
        );
        let cell = d.el(
            row,
            "td",
            ComputedStyle {
                display: Display::TableCell,
                ..ComputedStyle::default()
            },
        );
        d.el(cell, "div", sized(10.0));
        rows.push((row, cell));
    }
    let t = d.layout();
    assert_eq!(get(&t, table).dimensions.content.height, 100.0);
    for (row, cell) in rows {
        assert_eq!(get(&t, row).dimensions.content.height, 50.0);
        assert_eq!(get(&t, cell).dimensions.content.height, 50.0);
    }
}

#[test]
fn stretch_cell_height_gives_percentage_children_a_definite_base() {
    let mut d = Doc::new();
    let (_, body) = d.html_body();
    let table = d.el(
        body,
        "table",
        ComputedStyle {
            display: Display::Table,
            height: LPA::Px(100.0),
            ..block()
        },
    );
    let row = d.el(
        table,
        "tr",
        ComputedStyle {
            display: Display::TableRow,
            ..ComputedStyle::default()
        },
    );
    let cell = d.el(
        row,
        "td",
        ComputedStyle {
            display: Display::TableCell,
            size_keywords: lode_css::SizeKeywords {
                height: K::Stretch,
                ..Default::default()
            }
            .into(),
            ..ComputedStyle::default()
        },
    );
    let child = d.el(
        cell,
        "div",
        ComputedStyle {
            height: LPA::Percent(50.0),
            ..block()
        },
    );
    let t = d.layout();
    assert_eq!(get(&t, cell).dimensions.content.height, 100.0);
    assert_eq!(get(&t, child).dimensions.content.height, 50.0);
}

#[test]
fn stretch_cell_inline_axis() {
    // A `stretch()` length on a cell is its border box, whatever its padding or box-sizing.
    for sizing in [BoxSizing::ContentBox, BoxSizing::BorderBox] {
        let (t, table, _, cell) = table_in(
            None,
            |_| {},
            |s| {
                s.size_keywords.width = K::StretchLp(LP::Px(100.0));
                s.padding.right = LP::Px(20.0);
                s.box_sizing = sizing;
            },
        );
        assert_eq!(get(&t, table).dimensions.content.width, 100.0, "{sizing:?}");
        assert_eq!(
            get(&t, cell).dimensions.border_box().width,
            100.0,
            "{sizing:?}"
        );
        assert_eq!(get(&t, cell).dimensions.content.width, 80.0, "{sizing:?}");
    }
    // `max-width: stretch()` caps a wider cell.
    let (t, _, _, cell) = table_in(
        None,
        |_| {},
        |s| {
            s.size_keywords.width = K::StretchLp(LP::Px(200.0));
            s.size_keywords.max_width = K::StretchLp(LP::Px(100.0));
        },
    );
    assert_eq!(get(&t, cell).dimensions.border_box().width, 100.0);
    // Fixed table layout takes the first-row cell's `stretch()` width as the column width.
    let mut d = Doc::new();
    let (_, body) = d.html_body();
    let table = d.el(
        body,
        "table",
        ComputedStyle {
            display: Display::Table,
            width: LPA::Px(10.0),
            table_layout: lode_css::TableLayout::Fixed,
            ..block()
        },
    );
    let row = d.el(
        table,
        "tr",
        ComputedStyle {
            display: Display::TableRow,
            ..ComputedStyle::default()
        },
    );
    let cell = d.el(
        row,
        "td",
        ComputedStyle {
            display: Display::TableCell,
            size_keywords: lode_css::SizeKeywords {
                width: K::StretchLp(LP::Px(100.0)),
                ..Default::default()
            }
            .into(),
            ..ComputedStyle::default()
        },
    );
    let t = d.layout();
    assert_eq!(get(&t, table).dimensions.content.width, 100.0);
    assert_eq!(get(&t, cell).dimensions.border_box().width, 100.0);
}

#[test]
fn stretch_table_robustness() {
    for kw in [
        K::Stretch,
        K::StretchLp(LP::Px(0.0)),
        K::StretchLp(LP::Px(1e30)),
        K::StretchLp(LP::Percent(1e30)),
    ] {
        let k = kw.clone();
        let (t, table, row, cell) = table_in(
            Some(100.0),
            |s| {
                s.size_keywords.height = k.clone();
                s.size_keywords.width = k.clone();
                s.size_keywords.min_height = k.clone();
                s.size_keywords.max_height = k.clone();
                s.size_keywords.min_width = k.clone();
                s.size_keywords.max_width = k;
            },
            |s| {
                s.size_keywords.height = kw.clone();
                s.size_keywords.width = kw.clone();
                s.size_keywords.max_height = kw.clone();
                s.size_keywords.max_width = kw;
            },
        );
        for n in [table, row, cell] {
            let b = get(&t, n);
            assert!(b.dimensions.content.width.is_finite());
            assert!(b.dimensions.content.height.is_finite());
        }
    }
}

// ---------- `stretch` and `stretch()` in vertical writing modes ----------

fn vertical_box(mode: lode_css::WritingMode, f: impl FnOnce(&mut ComputedStyle)) -> ComputedStyle {
    let mut s = block();
    s.writing_mode = mode;
    f(&mut s);
    s
}

#[test]
fn vertical_writing_mode_inline_axis_stretch() {
    for mode in [
        lode_css::WritingMode::VerticalLr,
        lode_css::WritingMode::VerticalRl,
    ] {
        let mut d = Doc::new();
        let (_, body) = d.html_body();
        let c = d.el(
            body,
            "div",
            vertical_box(mode, |s| {
                s.width = LPA::Px(200.0);
                s.height = LPA::Px(200.0);
            }),
        );
        // In a vertical writing mode `height` is the inline axis: `stretch(150px)` with a 50px
        // bottom margin gives a 100px physical height.
        let a = d.el(
            c,
            "div",
            vertical_box(mode, |s| {
                s.width = LPA::Px(20.0);
                s.size_keywords.height = K::StretchLp(LP::Px(150.0));
                s.margin.bottom = LPA::Px(50.0);
            }),
        );
        // A percentage argument and a percentage margin both use the containing block's inline
        // size (its physical height, 200px): 75% - 50% = 50px.
        let b = d.el(
            c,
            "div",
            vertical_box(mode, |s| {
                s.width = LPA::Px(20.0);
                s.size_keywords.height = K::StretchLp(LP::Percent(75.0));
                s.margin.bottom = LPA::Percent(50.0);
            }),
        );
        // Bare `stretch` fills the available inline size less the margin.
        let e = d.el(
            c,
            "div",
            vertical_box(mode, |s| {
                s.width = LPA::Px(20.0);
                s.size_keywords.height = K::Stretch;
                s.margin.bottom = LPA::Px(20.0);
            }),
        );
        let t = d.layout();
        assert_eq!(get(&t, a).dimensions.border_box().height, 100.0, "{mode:?}");
        assert_eq!(get(&t, b).dimensions.border_box().height, 50.0, "{mode:?}");
        assert_eq!(get(&t, e).dimensions.border_box().height, 180.0, "{mode:?}");
        assert_eq!(get(&t, a).dimensions.border_box().width, 20.0, "{mode:?}");
    }
}

#[test]
fn vertical_writing_mode_block_axis_stretch() {
    for mode in [
        lode_css::WritingMode::VerticalLr,
        lode_css::WritingMode::VerticalRl,
    ] {
        let mut d = Doc::new();
        let (_, body) = d.html_body();
        let c = d.el(
            body,
            "div",
            vertical_box(mode, |s| {
                s.width = LPA::Px(200.0);
                s.height = LPA::Px(100.0);
            }),
        );
        // In a vertical writing mode `width` is the block axis: 75% of 200px less a 50% margin
        // of the containing block's inline size (100px) is 100px.
        let a = d.el(
            c,
            "div",
            vertical_box(mode, |s| {
                s.size_keywords.width = K::StretchLp(LP::Percent(75.0));
                s.margin.right = LPA::Percent(50.0);
            }),
        );
        let t = d.layout();
        assert_eq!(get(&t, a).dimensions.border_box().width, 100.0, "{mode:?}");
        // The auto height fills the container's inline size.
        assert_eq!(get(&t, a).dimensions.border_box().height, 100.0, "{mode:?}");
    }
}

#[test]
fn vertical_root_stretch_sizes() {
    let mut d = Doc::new();
    let (_, body) = d.html_body();
    let wrap = d.el(
        body,
        "section",
        ComputedStyle {
            width: LPA::Px(200.0),
            height: LPA::Px(200.0),
            ..block()
        },
    );
    // A vertical root with `width: stretch(150px)` and a 50px right margin: 100px wide; its
    // `height: stretch(50%)` resolves against the wrapper's 200px height.
    let v = d.el(
        wrap,
        "div",
        vertical_box(lode_css::WritingMode::VerticalLr, |s| {
            s.size_keywords.width = K::StretchLp(LP::Px(150.0));
            s.margin.right = LPA::Px(50.0);
            s.size_keywords.height = K::StretchLp(LP::Percent(50.0));
        }),
    );
    let t = d.layout();
    let r = get(&t, v).dimensions.border_box();
    assert_eq!(r.width, 100.0);
    assert_eq!(r.height, 100.0);
}

#[test]
fn vertical_stretch_percentage_child() {
    let mut d = Doc::new();
    let (_, body) = d.html_body();
    let c = d.el(
        body,
        "div",
        vertical_box(lode_css::WritingMode::VerticalLr, |s| {
            s.width = LPA::Px(100.0);
            s.height = LPA::Px(200.0);
        }),
    );
    let a = d.el(
        c,
        "div",
        vertical_box(lode_css::WritingMode::VerticalLr, |s| {
            s.width = LPA::Px(20.0);
            s.size_keywords.height = K::StretchLp(LP::Percent(50.0));
        }),
    );
    let child = d.el(
        a,
        "div",
        vertical_box(lode_css::WritingMode::VerticalLr, |s| {
            s.width = LPA::Px(10.0);
            s.height = LPA::Percent(50.0);
        }),
    );
    let t = d.layout();
    assert_eq!(get(&t, a).dimensions.border_box().height, 100.0);
    assert_eq!(get(&t, child).dimensions.border_box().height, 50.0);
}

#[test]
fn vertical_stretch_robustness() {
    for kw in [
        K::Stretch,
        K::StretchLp(LP::Px(0.0)),
        K::StretchLp(LP::Px(1e30)),
        K::StretchLp(LP::Percent(1e30)),
    ] {
        let mut d = Doc::new();
        let (_, body) = d.html_body();
        let c = d.el(
            body,
            "div",
            vertical_box(lode_css::WritingMode::VerticalLr, |s| {
                s.size_keywords.width = kw.clone();
                s.size_keywords.height = kw.clone();
                s.size_keywords.min_width = kw.clone();
                s.size_keywords.max_width = kw.clone();
                s.size_keywords.min_height = kw.clone();
                s.size_keywords.max_height = kw.clone();
                s.margin.right = LPA::Px(1e30);
            }),
        );
        let a = d.el(
            c,
            "div",
            vertical_box(lode_css::WritingMode::VerticalLr, |s| {
                s.size_keywords.width = kw.clone();
                s.size_keywords.height = kw.clone();
                s.margin.bottom = LPA::Px(1e30);
            }),
        );
        let t = d.layout();
        for n in [c, a] {
            let b = get(&t, n);
            assert!(b.dimensions.content.width.is_finite());
            assert!(b.dimensions.content.height.is_finite());
            assert!(b.dimensions.content.width >= 0.0);
            assert!(b.dimensions.content.height >= 0.0);
        }
    }
}
