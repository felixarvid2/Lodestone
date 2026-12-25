//! Ruby layout: generated anonymous ruby segments, annotation placement (`ruby-position`,
//! `ruby-align`, `over`/`under`/`alternate`/`vertical-rl`) and line-box height growth. FakeText:
//! a character is 0.5em wide; at 16px a line is 19.2px high, at 10px an annotation line 12px.

use lode_css::{Display, LengthPercentageAuto as LPA, RubyAlign, RubyPosition, WritingMode};

use super::*;

fn ruby_p(width: f32, f: impl FnOnce(&mut ComputedStyle)) -> ComputedStyle {
    text_block(width, |s| {
        s.font_size = 16.0;
        f(s);
    })
}

fn ruby_style(display: Display) -> ComputedStyle {
    ComputedStyle {
        display,
        ..inline()
    }
}

fn rt_style(display: Display) -> ComputedStyle {
    ComputedStyle {
        display,
        font_size: 10.0,
        line_height: LineHeight::Normal,
        ..ComputedStyle::default()
    }
}

/// `<p><ruby>base<rt>ann</rt></ruby></p>` with the standard hand-set styles.
fn simple_ruby(position: RubyPosition, align: RubyAlign) -> (LayoutTree, NodeId) {
    let mut d = Doc::new();
    let (_, body) = d.html_body();
    let p = d.el(
        body,
        "p",
        ruby_p(400.0, |s| {
            s.ruby_position = position;
            s.ruby_align = align;
        }),
    );
    let ruby = d.el(
        p,
        "ruby",
        ComputedStyle {
            ruby_position: position,
            ruby_align: align,
            ..ruby_style(Display::Ruby)
        },
    );
    d.text(ruby, "base");
    let rt = d.el(ruby, "rt", rt_style(Display::RubyText));
    d.text(rt, "ann");
    (d.layout(), p)
}

#[test]
fn one_base_and_annotation_make_one_segment_with_annotation_above() {
    let (t, p) = simple_ruby(RubyPosition::Over, RubyAlign::SpaceAround);
    let pb = get(&t, p);
    assert_eq!(pb.lines.len(), 1);
    assert_eq!(pb.lines[0].atomics.len(), 1);
    let seg = &pb.lines[0].atomics[0].layout;
    assert_eq!(seg.kind, BoxKind::InlineBlock);
    // Anonymous ruby boxes: two block children, the annotation then the base.
    assert_eq!(seg.children.len(), 2);
    let ann = &seg.children[0];
    let base = &seg.children[1];
    assert_eq!(line_texts(ann), ["ann"]);
    assert_eq!(line_texts(base), ["base"]);
    assert!(ann.dimensions.content.y < base.dimensions.content.y);
    // The annotation is half the font size (10px here) and the segment is as wide as the base.
    assert_eq!(ann.lines[0].fragments[0].font_size, 10.0);
    assert!(approx(seg.dimensions.content.width, 32.0));
    assert!(approx(seg.dimensions.content.height, 12.0 + 19.2));
    // The line box grows to fit both.
    assert!(pb.lines[0].rect.height >= 31.2 - 1e-3);
}

#[test]
fn several_bases_make_separate_segments() {
    let mut d = Doc::new();
    let (_, body) = d.html_body();
    let p = d.el(body, "p", ruby_p(400.0, |_| {}));
    let ruby = d.el(p, "ruby", ruby_style(Display::Ruby));
    d.text(ruby, "a");
    let rt1 = d.el(ruby, "rt", rt_style(Display::RubyText));
    d.text(rt1, "x");
    d.text(ruby, "b");
    let rt2 = d.el(ruby, "rt", rt_style(Display::RubyText));
    d.text(rt2, "y");
    let t = d.layout();
    let pb = get(&t, p);
    assert_eq!(pb.lines.len(), 1);
    assert_eq!(pb.lines[0].atomics.len(), 2);
    for (i, (text, ann)) in [("a", "x"), ("b", "y")].iter().enumerate() {
        let seg = &pb.lines[0].atomics[i].layout;
        assert_eq!(seg.children.len(), 2);
        assert_eq!(line_texts(&seg.children[0]), [*ann]);
        assert_eq!(line_texts(&seg.children[1]), [*text]);
    }
    assert!(
        pb.lines[0].atomics[0].layout.dimensions.margin_box().x
            < pb.lines[0].atomics[1].layout.dimensions.margin_box().x
    );
}

#[test]
fn under_places_the_annotation_below_the_base() {
    let (t, p) = simple_ruby(RubyPosition::Under, RubyAlign::Center);
    let pb = get(&t, p);
    let seg = &pb.lines[0].atomics[0].layout;
    let base = &seg.children[0];
    let ann = &seg.children[1];
    assert_eq!(line_texts(base), ["base"]);
    assert_eq!(line_texts(ann), ["ann"]);
    assert!(ann.dimensions.content.y > base.dimensions.content.y);
    assert!(pb.lines[0].rect.height >= 31.2 - 1e-3);
}

#[test]
fn ruby_align_controls_the_annotation_x() {
    let annotation_x = |text: &str, align: RubyAlign| -> (f32, f32) {
        let mut d = Doc::new();
        let (_, body) = d.html_body();
        let p = d.el(body, "p", ruby_p(400., |s| s.ruby_align = align));
        let style = ComputedStyle {
            ruby_align: align,
            ..ruby_style(Display::Ruby)
        };
        let ruby = d.el(p, "ruby", style);
        d.text(ruby, "base");
        let rt = d.el(ruby, "rt", rt_style(Display::RubyText));
        d.text(rt, text);
        let t = d.layout();
        let seg = &get(&t, p).lines[0].atomics[0].layout;
        let f = &seg.children[0].lines[0].fragments[0];
        (f.origin.x, f.width)
    };
    // The base is 32px wide and the first annotations 15px: 17px of free space.
    use RubyAlign::*;
    for (text, align, x, width) in [
        // A word has no place to widen: it is centred.
        ("ann", Start, 0.0, 15.0),
        ("ann", Center, 8.5, 15.0),
        ("ann", SpaceBetween, 8.5, 15.0),
        ("ann", SpaceAround, 8.5, 15.0),
        // One after the space.
        ("a b", SpaceBetween, 0.0, 32.0),
        ("a b", SpaceAround, 4.25, 23.5),
        // One on each side of an ideograph.
        ("a\u{304b}b", SpaceBetween, 0.0, 32.0),
        ("a\u{304b}b", SpaceAround, 17.0 / 6.0, 15.0 + 34.0 / 3.0),
    ] {
        let got = annotation_x(text, align);
        assert!(
            approx(got.0, x) && approx(got.1, width),
            "{text} {align:?} {got:?}"
        );
    }
}

/// A base under a wider annotation is aligned as an annotation is.
#[test]
fn ruby_align_places_a_narrow_base_too() {
    let mut d = Doc::new();
    let (_, body) = d.html_body();
    let p = d.el(body, "p", ruby_p(400., |_| {}));
    let ruby = d.el(p, "ruby", ruby_style(Display::Ruby));
    d.text(ruby, "b");
    let rt = d.el(ruby, "rt", rt_style(Display::RubyText));
    d.text(rt, "annotation");
    let t = d.layout();
    let seg = &get(&t, p).lines[0].atomics[0].layout;
    let f = &seg.children[1].lines[0].fragments[0];
    assert_eq!(&*f.text, "b");
    let free = seg.dimensions.content.width - f.width;
    assert!(free > 1.0 && approx(f.origin.x, free / 2.0));
}

#[test]
fn alternate_nests_under_inside_an_over_ruby() {
    // Outer ruby is over; the nested ruby inside its base is under because alternate flips with
    // the ruby nesting level.
    let mut d = Doc::new();
    let (_, body) = d.html_body();
    let p = d.el(
        body,
        "p",
        ruby_p(400.0, |s| s.ruby_position = RubyPosition::Alternate),
    );
    let outer = d.el(
        p,
        "ruby",
        ComputedStyle {
            ruby_position: RubyPosition::Alternate,
            ..ruby_style(Display::Ruby)
        },
    );
    d.text(outer, "o");
    let ort = d.el(outer, "rt", rt_style(Display::RubyText));
    d.text(ort, "O");
    let inner = d.el(
        outer,
        "ruby",
        ComputedStyle {
            ruby_position: RubyPosition::Alternate,
            ..ruby_style(Display::Ruby)
        },
    );
    d.text(inner, "i");
    let irt = d.el(inner, "rt", rt_style(Display::RubyText));
    d.text(irt, "I");
    let t = d.layout();
    let pb = get(&t, p);
    // The nested ruby is a second base segment of the outer ruby; its own annotation is laid
    // out under its base because alternate flips with the ruby nesting level.
    let mut found = false;
    for outer_atomic in &pb.lines[0].atomics {
        for child in &outer_atomic.layout.children {
            for line in &child.lines {
                for inner_atomic in &line.atomics {
                    let iseg = &inner_atomic.layout;
                    if iseg.children.len() == 2 && line_texts(&iseg.children[0]) == ["i"] {
                        found = true;
                        // Under: base first, annotation second.
                        assert_eq!(line_texts(&iseg.children[1]), ["I"]);
                        assert!(
                            iseg.children[1].dimensions.content.y
                                > iseg.children[0].dimensions.content.y
                        );
                    }
                }
            }
        }
    }
    assert!(found, "nested ruby segment");
}

#[test]
fn vertical_rl_puts_the_annotation_to_the_right_of_the_base() {
    let mut d = Doc::new();
    let (_, body) = d.html_body();
    let p = d.el(
        body,
        "p",
        ComputedStyle {
            writing_mode: WritingMode::VerticalRl,
            width: LPA::Px(200.0),
            height: LPA::Px(120.0),
            font_size: 16.0,
            ..block()
        },
    );
    let ruby = d.el(
        p,
        "ruby",
        ComputedStyle {
            writing_mode: WritingMode::VerticalRl,
            ..ruby_style(Display::Ruby)
        },
    );
    d.text(ruby, "ab");
    let rt = d.el(
        ruby,
        "rt",
        ComputedStyle {
            writing_mode: WritingMode::VerticalRl,
            ..rt_style(Display::RubyText)
        },
    );
    d.text(rt, "XY");
    let t = d.layout();
    let pb = get(&t, p);
    assert!(pb.lines[0].vertical, "vertical column expected");
    assert_eq!(pb.lines[0].atomics.len(), 1);
    let seg = &pb.lines[0].atomics[0].layout;
    let ann = &seg.children[0];
    let base = &seg.children[1];
    assert_eq!(line_texts(ann), ["XY"]);
    assert_eq!(line_texts(base), ["ab"]);
    assert!(
        ann.dimensions.content.x > base.dimensions.content.x,
        "annotation {:?} not right of base {:?}",
        ann.dimensions.content,
        base.dimensions.content
    );
}

#[test]
fn ruby_alignment_distributes_over_nested_annotation_fragments() {
    let mut d = Doc::new();
    let (_, body) = d.html_body();
    let p = d.el(
        body,
        "p",
        ruby_p(400., |s| s.ruby_align = RubyAlign::SpaceBetween),
    );
    let ruby = d.el(
        p,
        "ruby",
        ComputedStyle {
            ruby_align: RubyAlign::SpaceBetween,
            ..ruby_style(Display::Ruby)
        },
    );
    d.text(ruby, "base");
    let rt = d.el(ruby, "rt", rt_style(Display::RubyText));
    d.text(rt, "a ");
    let span = d.el(rt, "span", rt_style(Display::Inline));
    d.text(span, "b");
    let t = d.layout();
    let seg = &get(&t, p).lines[0].atomics[0].layout;
    let fs = &seg.children[0].lines[0].fragments;
    assert!(fs.len() >= 2);
    let last = fs.last().unwrap();
    assert!(approx(fs[0].origin.x, 0.));
    assert!(approx(
        last.origin.x + last.width,
        seg.dimensions.content.width
    ));
}
