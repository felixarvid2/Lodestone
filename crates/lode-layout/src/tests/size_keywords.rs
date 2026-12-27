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

// ---------- calc-size() in flex layout ----------

use lode_css::{compute_styles, user_agent_stylesheet};
use lode_dom::Attribute;

fn flex_page(
    container_style: &str,
    item_style: &str,
    text: Option<&str>,
    child_style: &str,
    viewport: Size,
) -> (LayoutTree, NodeId) {
    let mut d = Document::new();
    let root = d.root();
    let html = d.create_element("html", vec![Attribute::new("style", "margin:0;padding:0")]);
    d.append_child(root, html).unwrap();
    let body = d.create_element("body", vec![Attribute::new("style", "margin:0;padding:0")]);
    d.append_child(html, body).unwrap();
    let container = d.create_element("div", vec![Attribute::new("style", container_style)]);
    d.append_child(body, container).unwrap();
    let item = d.create_element("div", vec![Attribute::new("style", item_style)]);
    d.append_child(container, item).unwrap();
    if let Some(text) = text {
        let t = d.create_text(text);
        d.append_child(item, t).unwrap();
    } else if !child_style.is_empty() {
        let child = d.create_element("div", vec![Attribute::new("style", child_style)]);
        d.append_child(item, child).unwrap();
    }
    let styles = compute_styles(&d, &[user_agent_stylesheet()]);
    let tree = layout_with(&d, &styles, &FakeText, viewport, None);
    (tree, item)
}

const FLEX_VIEW: Size = Size {
    width: 500.0,
    height: 300.0,
};

#[test]
fn flex_basis_calc_size_resolves_each_row_basis() {
    let container = "display:flex;width:500px;height:100px;font-size:16px;line-height:1";
    // The fake text gives "aa bbbb c" a 72px max-content and 32px min-content width.
    let cases: &[(&str, f32)] = &[
        ("calc-size(content, size)", 72.0),
        ("calc-size(content, size * 2)", 144.0),
        ("calc-size(auto, size)", 125.0),
        ("calc-size(min-content, size / 2)", 16.0),
        ("calc-size(max-content, size * 2)", 144.0),
        ("calc-size(fit-content, size / 2)", 36.0),
        ("calc-size(stretch, size / 2 - 10%)", 200.0),
        ("calc-size(any, 100px + 10%)", 150.0),
        ("calc-size(83px, size * 3)", 249.0),
        (
            "calc-size(calc-size(min-content, size * 2), size + 10px)",
            74.0,
        ),
    ];
    for (decl, want) in cases {
        let item_style = format!("flex:0 0 {decl};width:125px;height:10px;min-width:0");
        let (t, item) = flex_page(container, &item_style, Some("aa bbbb c"), "", FLEX_VIEW);
        let got = get(&t, item).dimensions.content.width;
        assert!(approx(got, *want), "{decl}: got {got}, want {want}");
    }
}

#[test]
fn flex_item_width_calc_size_uses_the_flex_basis() {
    let container = "display:flex;width:500px;height:100px;font-size:16px;line-height:1";
    let cases: &[(&str, f32)] = &[
        ("width:calc-size(auto, size * 1.5)", 108.0),
        ("width:calc-size(fit-content, size + 12px)", 84.0),
        ("width:calc-size(max-content, size + 12px)", 84.0),
    ];
    for (width_decl, want) in cases {
        let item_style = format!("flex:0 0 auto;height:10px;{width_decl}");
        let (t, item) = flex_page(container, &item_style, Some("aa bbbb c"), "", FLEX_VIEW);
        let got = get(&t, item).dimensions.content.width;
        assert!(approx(got, *want), "{width_decl}: got {got}, want {want}");
    }
}

#[test]
fn flex_item_min_width_calc_size_auto_uses_the_automatic_minimum() {
    let container = "display:flex;width:0;height:100px;font-size:16px;line-height:1";
    // One 10-character word: 80px min-content and max-content width.
    let cases: &[(&str, f32)] = &[
        ("flex:0 0 0;min-width:calc-size(auto, size + 20px)", 100.0),
        (
            "flex:0 0 0;width:60px;min-width:calc-size(auto, size + 40px)",
            100.0,
        ),
        (
            "flex:0 0 0;width:90px;min-width:calc-size(auto, size * 2)",
            160.0,
        ),
        (
            "flex:0 0 0;overflow:hidden;min-width:calc-size(auto, size + 20px)",
            20.0,
        ),
    ];
    for (style, want) in cases {
        let (t, item) = flex_page(container, style, Some("abcdefghij"), "", FLEX_VIEW);
        let got = get(&t, item).dimensions.content.width;
        assert!(approx(got, *want), "{style}: got {got}, want {want}");
    }
}

#[test]
fn flex_basis_calc_size_resolves_each_column_basis() {
    let container =
        "display:flex;flex-direction:column;width:100px;height:200px;font-size:16px;line-height:1";
    // A 20px tall child gives the item a 20px content height.
    let cases: &[(&str, &str, f32)] = &[
        (
            "flex:0 0 calc-size(content, size * 2 + 4px);height:50px",
            "",
            44.0,
        ),
        ("flex:0 0 calc-size(auto, size);height:50px", "", 50.0),
        (
            "flex:0 0 calc-size(auto, size * 1.6 + 23px);height:50px",
            "",
            103.0,
        ),
        (
            "flex:0 0 calc-size(min-content, size * 3);height:50px",
            "",
            60.0,
        ),
        (
            "flex:0 0 calc-size(stretch, size * 2 - 10%);height:50px",
            "",
            380.0,
        ),
        (
            "flex:0 0 calc-size(max-content, 350%);height:50px",
            "",
            700.0,
        ),
        (
            "flex:0 0 calc-size(calc-size(stretch, size / 2), size + 10px);height:50px",
            "",
            110.0,
        ),
        ("flex:0 0 auto;height:calc-size(auto, size * 3)", "", 60.0),
        (
            "flex:0 0 calc-size(auto, size * 7);height:calc-size(auto, size * 3)",
            "",
            420.0,
        ),
        (
            "flex:0 0 calc-size(content, size * 7);height:321px",
            "",
            140.0,
        ),
        (
            "flex:0 0 calc-size(content, size * 7);height:321px",
            "height:20px",
            140.0,
        ),
    ];
    for (item_style, child_style, want) in cases {
        let (t, item) = flex_page(
            container,
            item_style,
            None,
            if child_style.is_empty() {
                "display:block;height:20px"
            } else {
                child_style
            },
            FLEX_VIEW,
        );
        let got = get(&t, item).dimensions.content.height;
        assert!(approx(got, *want), "{item_style}: got {got}, want {want}");
    }
}

#[test]
fn flex_item_min_height_calc_size_auto_uses_the_automatic_minimum() {
    let container =
        "display:flex;flex-direction:column;width:100px;height:0;font-size:16px;line-height:1";
    let cases: &[(&str, &str, f32)] = &[
        (
            "flex:0 0 0;min-height:calc-size(auto, size + 20px);width:20px",
            "display:block;height:80px",
            100.0,
        ),
        (
            "flex:0 0 0;height:60px;min-height:calc-size(auto, size + 40px);width:20px",
            "display:block;height:80px",
            100.0,
        ),
        (
            "flex:0 0 0;overflow:hidden;min-height:calc-size(auto, size + 20px);width:20px",
            "display:block;height:80px",
            20.0,
        ),
    ];
    for (item_style, child_style, want) in cases {
        let (t, item) = flex_page(container, item_style, None, child_style, FLEX_VIEW);
        let got = get(&t, item).dimensions.content.height;
        assert!(approx(got, *want), "{item_style}: got {got}, want {want}");
    }
}
