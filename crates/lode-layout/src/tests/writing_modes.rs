//! Vertical writing modes: block boxes stack along the horizontal axis, line boxes are
//! vertical columns, text advances down (rotated sideways or upright per character) and an
//! orthogonal box uses the parent's block size (or the fallback available size) for its
//! inline size.

use crate::TextRunOrientation;
use lode_css::{LengthPercentageAuto as LPA, LineHeight, TextOrientation, WritingMode};

use super::*;

fn vertical(mode: WritingMode) -> ComputedStyle {
    ComputedStyle {
        writing_mode: mode,
        ..block()
    }
}

fn with_text(mut s: ComputedStyle) -> ComputedStyle {
    s.font_size = 10.0;
    s.line_height = LineHeight::Px(20.0);
    s
}

fn vertical_text(mode: WritingMode, height: f32) -> ComputedStyle {
    ComputedStyle {
        width: LPA::Px(40.0),
        height: LPA::Px(height),
        ..vertical(mode)
    }
}

#[test]
fn vertical_root_paragraph_has_a_vertical_column() {
    for (mode, x) in [
        (WritingMode::VerticalRl, 20.0),
        (WritingMode::VerticalLr, 0.0),
    ] {
        let mut d = Doc::new();
        let root = d.doc.root();
        let html = d.el(root, "html", vertical_text(mode, 100.0));
        let body = d.el(
            html,
            "body",
            ComputedStyle {
                margin: Edges::all(LPA::Px(0.0)),
                ..vertical(mode)
            },
        );
        let p = d.el(body, "p", with_text(vertical(mode)));
        d.text(p, "abc");
        let t = d.layout();
        let pb = get(&t, p);
        assert_eq!(line_texts(pb), vec!["abc"]);
        let line = &pb.lines[0];
        // Fake text at 10 px advances 5 px per character: 15 px down; line height 20 px
        // across. The vertical line box fills the available inline size (100 px).
        assert!(approx(line.rect.x, x), "{:?}", line.rect);
        assert!(approx(line.rect.width, 20.0), "{:?}", line.rect);
        assert!(approx(line.rect.height, 100.0), "{:?}", line.rect);
        let f = &line.fragments[0];
        assert_eq!(f.orientation, TextRunOrientation::Mixed);
        assert!(approx(f.width, 15.0), "{}", f.width);
    }
}

#[test]
fn vertical_blocks_stack_along_the_horizontal_axis() {
    for (mode, xs) in [
        (WritingMode::VerticalRl, [20.0, 0.0]),
        (WritingMode::VerticalLr, [0.0, 20.0]),
    ] {
        let mut d = Doc::new();
        let root = d.doc.root();
        let html = d.el(root, "html", vertical_text(mode, 50.0));
        let body = d.el(
            html,
            "body",
            ComputedStyle {
                margin: Edges::all(LPA::Px(0.0)),
                ..vertical(mode)
            },
        );
        let a = d.el(
            body,
            "div",
            ComputedStyle {
                width: LPA::Px(20.0),
                ..vertical(mode)
            },
        );
        let b = d.el(
            body,
            "div",
            ComputedStyle {
                width: LPA::Px(20.0),
                ..vertical(mode)
            },
        );
        let t = d.layout();
        let ba = get(&t, a).dimensions.border_box();
        let bb = get(&t, b).dimensions.border_box();
        assert!(approx(ba.x, xs[0]), "{mode:?}: {ba:?}");
        assert!(approx(bb.x, xs[1]), "{mode:?}: {bb:?}");
        assert!(approx(ba.width, 20.0) && approx(ba.height, 50.0), "{ba:?}");
        assert!(approx(bb.width, 20.0) && approx(bb.height, 50.0), "{bb:?}");
    }
}

#[test]
fn upright_text_advances_by_its_font_size() {
    let mut d = Doc::new();
    let root = d.doc.root();
    let html = d.el(root, "html", vertical_text(WritingMode::VerticalRl, 100.0));
    let body = d.el(
        html,
        "body",
        ComputedStyle {
            margin: Edges::all(LPA::Px(0.0)),
            ..vertical(WritingMode::VerticalRl)
        },
    );
    let p = d.el(
        body,
        "p",
        ComputedStyle {
            text_orientation: TextOrientation::Upright,
            ..with_text(vertical(WritingMode::VerticalRl))
        },
    );
    d.text(p, "abc");
    let t = d.layout();
    let f = &get(&t, p).lines[0].fragments[0];
    assert_eq!(f.orientation, TextRunOrientation::Upright);
    // Three 10 px cells instead of three 5 px sideways advances.
    assert!(approx(f.width, 30.0), "{}", f.width);
}

#[test]
fn mixed_keeps_vertical_scripts_upright() {
    let mut d = Doc::new();
    let root = d.doc.root();
    let html = d.el(root, "html", vertical_text(WritingMode::VerticalRl, 100.0));
    let body = d.el(
        html,
        "body",
        ComputedStyle {
            margin: Edges::all(LPA::Px(0.0)),
            ..vertical(WritingMode::VerticalRl)
        },
    );
    let p = d.el(
        body,
        "p",
        ComputedStyle {
            text_orientation: TextOrientation::Mixed,
            ..with_text(vertical(WritingMode::VerticalRl))
        },
    );
    // `a` is sideways (5 px), the ideograph is upright (10 px).
    d.text(p, "a\u{4E00}");
    let t = d.layout();
    let f = &get(&t, p).lines[0].fragments[0];
    assert_eq!(f.orientation, TextRunOrientation::Mixed);
    assert!(approx(f.width, 15.0), "{}", f.width);
}

#[test]
fn orthogonal_box_uses_parent_block_size_for_auto_inline_size() {
    let mut d = Doc::new();
    let (html, body) = d.html_body();
    // Body height is definite: the vertical child's auto height (its inline size) is the
    // parent's block size (100 px).
    d.styles.set(
        body,
        ComputedStyle {
            height: LPA::Px(100.0),
            ..block()
        },
    );
    let child = d.el(
        body,
        "div",
        ComputedStyle {
            width: LPA::Px(30.0),
            ..vertical(WritingMode::VerticalRl)
        },
    );
    let t = d.layout();
    let b = get(&t, child).dimensions.border_box();
    assert!(approx(b.width, 30.0), "{b:?}");
    assert!(approx(b.height, 100.0), "{b:?}");
    assert!(approx(b.x, 0.0), "{b:?}");
    assert!(approx(b.y, 0.0), "{b:?}");
    let _ = html;
}

#[test]
fn orthogonal_box_falls_back_to_the_viewport_for_auto_inline_size() {
    let mut d = Doc::new();
    let (_html, body) = d.html_body();
    // Body height is auto (indefinite): the vertical child's auto inline size is the
    // fallback available size, the viewport height (600 px).
    let child = d.el(
        body,
        "div",
        ComputedStyle {
            width: LPA::Px(30.0),
            ..vertical(WritingMode::VerticalRl)
        },
    );
    let t = d.layout();
    let b = get(&t, child).dimensions.border_box();
    assert!(approx(b.width, 30.0), "{b:?}");
    assert!(approx(b.height, 600.0), "{b:?}");
}

#[test]
fn orthogonal_box_auto_width_fits_its_content() {
    let mut d = Doc::new();
    let (html, body) = d.html_body();
    d.styles.set(
        body,
        ComputedStyle {
            height: LPA::Px(100.0),
            ..block()
        },
    );
    let child = d.el(body, "div", vertical(WritingMode::VerticalRl));
    let p = d.el(
        child,
        "p",
        ComputedStyle {
            margin: Edges::all(LPA::Px(0.0)),
            ..with_text(vertical(WritingMode::VerticalRl))
        },
    );
    d.text(p, "abc");
    let t = d.layout();
    // One 20 px line box wide and the parent's 100 px block size tall.
    let b = get(&t, child).dimensions.border_box();
    assert!(approx(b.width, 20.0), "{b:?}");
    assert!(approx(b.height, 100.0), "{b:?}");
    let line = &get(&t, p).lines[0];
    assert!(approx(line.rect.width, 20.0), "{:?}", line.rect);
    assert!(approx(line.rect.height, 100.0), "{:?}", line.rect);
    let _ = html;
}
