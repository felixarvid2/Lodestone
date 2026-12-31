//! `@keyframes`, `animation-*`, `animation-timeline`, `scroll-timeline-*` and scroll-driven
//! animation progress.

use lode_css::*;
use lode_dom::{Attribute, Document, NodeId};

fn el(doc: &mut Document, parent: NodeId, name: &str, attrs: &[(&str, &str)]) -> NodeId {
    let a = attrs.iter().map(|(k, v)| Attribute::new(*k, *v)).collect();
    let n = doc.create_element(name, a);
    doc.append_child(parent, n).unwrap();
    n
}

fn one(decl: &str) -> ComputedStyle {
    let mut d = Document::new();
    let root = d.root();
    let html = el(&mut d, root, "html", &[]);
    let body = el(&mut d, html, "body", &[]);
    let n = el(&mut d, body, "div", &[("style", decl)]);
    compute_styles(&d, &[]).get(n).unwrap().clone()
}

#[test]
fn keyframes_rules_parse_and_are_kept() {
    let sheet = parse_stylesheet(
        "@keyframes fade { from { opacity: 0 } 50% { opacity: .5 } to { opacity: 1 } } \
         @keyframes slide, other { 0% { color: red } 100% { color: blue } }",
        Origin::Author,
    );
    assert!(sheet.diagnostics().is_empty(), "{:?}", sheet.diagnostics());
    assert_eq!(
        keyframe_selector("from, 50%, to").as_deref(),
        Some("0%, 50%, 100%")
    );
    assert_eq!(keyframes_name("fade").as_deref(), Some("fade"));
    assert_eq!(keyframe_selector("slide, other"), None);
}

#[test]
fn animation_longhands_and_shorthand_parse_compute_and_serialize() {
    let s = one("");
    for (name, want) in [
        ("animation-name", "none"),
        ("animation-duration", "0s"),
        ("animation-timing-function", "ease"),
        ("animation-delay", "0s"),
        ("animation-iteration-count", "1"),
        ("animation-direction", "normal"),
        ("animation-fill-mode", "none"),
        ("animation-play-state", "running"),
        ("animation-timeline", "auto"),
    ] {
        assert_eq!(
            computed_property_value(&s, name, None).as_deref(),
            Some(want),
            "{name}"
        );
    }
    let s = one(
        "animation-name: fade, slide; animation-duration: 1s, 200ms; \
         animation-timing-function: linear, ease-in; animation-delay: -100ms, 0s; \
         animation-iteration-count: 2, infinite; animation-direction: alternate, reverse; \
         animation-fill-mode: both, forwards; animation-play-state: paused, running; \
         animation-timeline: scroll(root y), none",
    );
    assert_eq!(
        s.animation.as_ref().expect("animation style").timeline,
        [
            AnimationTimeline::Scroll {
                scroller: ScrollScroller::Root,
                axis: Some(ScrollAxis::Y)
            },
            AnimationTimeline::None
        ]
    );
    for (name, want) in [
        ("animation-name", "fade, slide"),
        ("animation-duration", "1s, 0.2s"),
        ("animation-timing-function", "linear, ease-in"),
        ("animation-delay", "-0.1s, 0s"),
        ("animation-iteration-count", "2, infinite"),
        ("animation-direction", "alternate, reverse"),
        ("animation-fill-mode", "both, forwards"),
        ("animation-play-state", "paused, running"),
        ("animation-timeline", "scroll(root y), none"),
    ] {
        assert_eq!(
            computed_property_value(&s, name, None).as_deref(),
            Some(want),
            "{name}"
        );
    }
    let s = one("animation: fade 2s linear 100ms infinite alternate both paused");
    assert_eq!(
        computed_property_value(&s, "animation-name", None).as_deref(),
        Some("fade")
    );
    assert_eq!(
        computed_property_value(&s, "animation-duration", None).as_deref(),
        Some("2s")
    );
    assert_eq!(
        computed_property_value(&s, "animation-timing-function", None).as_deref(),
        Some("linear")
    );
    assert_eq!(
        computed_property_value(&s, "animation-delay", None).as_deref(),
        Some("0.1s")
    );
    // The shorthand resets timeline to auto.
    assert_eq!(
        s.animation.as_ref().unwrap().timeline,
        [AnimationTimeline::Auto]
    );
}

#[test]
fn animation_timeline_values_and_invalid_values() {
    for (css, want) in [
        ("auto", AnimationTimeline::Auto),
        ("none", AnimationTimeline::None),
        (
            "scroll()",
            AnimationTimeline::Scroll {
                scroller: ScrollScroller::Nearest,
                axis: None,
            },
        ),
        (
            "scroll(root)",
            AnimationTimeline::Scroll {
                scroller: ScrollScroller::Root,
                axis: None,
            },
        ),
        (
            "scroll(self x)",
            AnimationTimeline::Scroll {
                scroller: ScrollScroller::SelfScroller,
                axis: Some(ScrollAxis::X),
            },
        ),
        (
            "scroll(closest inline)",
            AnimationTimeline::Scroll {
                scroller: ScrollScroller::Closest,
                axis: Some(ScrollAxis::Inline),
            },
        ),
        (
            "--my-timeline",
            AnimationTimeline::Named(std::sync::Arc::from("--my-timeline")),
        ),
    ] {
        let s = one(&format!("animation-timeline: {css}"));
        let got = match &s.animation {
            Some(a) => a.timeline[0].clone(),
            None => AnimationTimeline::Auto,
        };
        assert_eq!(got, want, "{css}");
    }
    for bad in [
        "view(bogus)",
        "view(x y)",
        "view(10px 20px 30px)",
        "scroll(bogus)",
        "scroll(root root)",
        "scroll(x y)",
        "my-timeline",
        "auto none",
        "",
    ] {
        let s = one(&format!(
            "animation-timeline: none; animation-timeline: {bad}"
        ));
        assert_eq!(
            s.animation.as_ref().unwrap().timeline,
            [AnimationTimeline::None],
            "{bad}"
        );
    }
    for bad in [
        "animation-duration: -1s",
        "animation-delay: 1px",
        "animation-iteration-count: -1",
        "animation-direction: sideways",
        "animation-fill-mode: auto",
        "animation-play-state: stop",
        "animation: fade 1s 2s 3s",
    ] {
        let s = one(&format!(
            "animation-name: fade; animation-duration: 2s; {bad}"
        ));
        assert_eq!(
            computed_property_value(&s, "animation-name", None).as_deref(),
            Some("fade"),
            "{bad}"
        );
        assert_eq!(
            computed_property_value(&s, "animation-duration", None).as_deref(),
            Some("2s"),
            "{bad}"
        );
    }
}

#[test]
fn scroll_timeline_properties_parse_and_serialize() {
    let s = one("scroll-timeline-name: --one, --two; scroll-timeline-axis: y, inline");
    let t = s.scroll_timeline.as_ref().expect("scroll timeline style");
    assert_eq!(
        t.names,
        [
            std::sync::Arc::from("--one") as std::sync::Arc<str>,
            std::sync::Arc::from("--two")
        ]
    );
    assert_eq!(t.axes, [ScrollAxis::Y, ScrollAxis::Inline]);
    assert_eq!(
        computed_property_value(&s, "scroll-timeline-name", None).as_deref(),
        Some("--one, --two")
    );
    assert_eq!(
        computed_property_value(&s, "scroll-timeline-axis", None).as_deref(),
        Some("y, inline")
    );
    let s = one("scroll-timeline: --t x");
    assert_eq!(
        computed_property_value(&s, "scroll-timeline", None).as_deref(),
        Some("--t x")
    );
    let s = one("scroll-timeline-name: --t; scroll-timeline: none");
    assert!(
        !s.scroll_timeline
            .as_ref()
            .is_some_and(|t| !t.names.is_empty())
    );
    for bad in [
        "scroll-timeline-name: t",
        "scroll-timeline-axis: sideways",
        "scroll-timeline: --t sideways",
        "scroll-timeline-name: --a, none",
    ] {
        let s = one(&format!(
            "scroll-timeline-name: --keep; scroll-timeline-axis: x; {bad}"
        ));
        let t = s.scroll_timeline.as_ref().unwrap();
        assert_eq!(t.names, [std::sync::Arc::from("--keep")], "{bad}");
        assert_eq!(t.axes, [ScrollAxis::X], "{bad}");
    }
}

/// What a view does: start the animations of the styles, then place them on their timelines.
fn scroll_animation_overrides_with_views(
    d: &Document,
    _: &StyledDocument,
    sheets: &[&Stylesheet],
    timelines: &[ScrollTimelineState],
    views: &[ViewTimelineState],
) -> Overrides {
    let mut styles = compute_styles(d, sheets);
    let mut running = Transitions::new();
    running.after_style(d, &mut styles, None);
    running.set_timelines(d, &styles, timelines, views);
    running.overrides().clone()
}

fn scroll_animation_overrides(
    d: &Document,
    styles: &StyledDocument,
    sheets: &[&Stylesheet],
    timelines: &[ScrollTimelineState],
) -> Overrides {
    scroll_animation_overrides_with_views(d, styles, sheets, timelines, &[])
}

fn animation_doc() -> (Document, NodeId, NodeId, NodeId) {
    let mut d = Document::new();
    let root = d.root();
    let html = el(&mut d, root, "html", &[]);
    let body = el(&mut d, html, "body", &[]);
    let scroller = el(&mut d, body, "div", &[]);
    let target = el(&mut d, scroller, "div", &[("id", "t")]);
    (d, body, scroller, target)
}

#[test]
fn scroll_animation_progress_follows_the_scroll_offset() {
    let (d, _body, _scroller, target) = animation_doc();
    let sheet = parse_stylesheet(
        "@keyframes fade { from { opacity: 0 } to { opacity: 1 } } \
         #t { opacity: .25; animation: fade linear; animation-timeline: scroll(root); }",
        Origin::Author,
    );
    let styles = compute_styles(&d, &[&sheet]);
    let state = |offset_y: f32, range_y: f32| {
        vec![ScrollTimelineState {
            node: None,
            offset_x: 0.0,
            offset_y,
            range_x: 0.0,
            range_y,
        }]
    };
    for (offset, want) in [(0.0, 0.0), (50.0, 0.5), (100.0, 1.0)] {
        let ov = scroll_animation_overrides(&d, &styles, &[&sheet], &state(offset, 100.0));
        assert_eq!(
            ov.value(target, "opacity"),
            Some(&AnimValue::Number(want)),
            "offset {offset}"
        );
    }
    // Inactive timeline: no range, or an explicit `none`, leaves the base style.
    let ov = scroll_animation_overrides(&d, &styles, &[&sheet], &state(0.0, 0.0));
    assert!(ov.is_empty(), "zero range timeline must be inactive");
    let sheet = parse_stylesheet(
        "@keyframes fade { from { opacity: 0 } to { opacity: 1 } } \
         #t { opacity: .25; animation: fade linear; animation-timeline: none; }",
        Origin::Author,
    );
    let styles = compute_styles(&d, &[&sheet]);
    let ov = scroll_animation_overrides(&d, &styles, &[&sheet], &state(50.0, 100.0));
    assert!(ov.is_empty(), "none timeline must be inactive");
}

#[test]
fn named_scroll_timeline_resolves_on_the_scroller() {
    let mut d = Document::new();
    let root = d.root();
    let html = el(&mut d, root, "html", &[]);
    let body = el(&mut d, html, "body", &[]);
    let scroller = el(
        &mut d,
        body,
        "div",
        &[(
            "style",
            "overflow:auto; height:100px; scroll-timeline-name: --t; scroll-timeline-axis: y",
        )],
    );
    let target = el(
        &mut d,
        scroller,
        "div",
        &[(
            "style",
            "animation-name: fade; animation-timing-function: linear; animation-timeline: --t",
        )],
    );
    let sheet = parse_stylesheet(
        "@keyframes fade { from { opacity: 0 } to { opacity: 1 } }",
        Origin::Author,
    );
    let styles = compute_styles(&d, &[&sheet]);
    let timelines = [
        ScrollTimelineState {
            node: Some(scroller),
            offset_x: 0.0,
            offset_y: 25.0,
            range_x: 0.0,
            range_y: 100.0,
        },
        ScrollTimelineState {
            node: None,
            offset_x: 0.0,
            offset_y: 0.0,
            range_x: 0.0,
            range_y: 0.0,
        },
    ];
    let ov = scroll_animation_overrides(&d, &styles, &[&sheet], &timelines);
    assert_eq!(ov.value(target, "opacity"), Some(&AnimValue::Number(0.25)));
}

#[test]
fn color_keyframes_and_reverse_direction() {
    let (d, _body, _scroller, target) = animation_doc();
    let sheet = parse_stylesheet(
        "@keyframes tint { from { background-color: rgb(0, 0, 0) } to { background-color: rgb(255, 0, 0) } } \
         #t { animation: tint linear reverse; animation-timeline: scroll(root); }",
        Origin::Author,
    );
    let styles = compute_styles(&d, &[&sheet]);
    let timelines = [ScrollTimelineState {
        node: None,
        offset_x: 0.0,
        offset_y: 25.0,
        range_x: 0.0,
        range_y: 100.0,
    }];
    let ov = scroll_animation_overrides(&d, &styles, &[&sheet], &timelines);
    match ov.value(target, "background-color") {
        Some(AnimValue::Color(c)) => {
            // Reverse: 0.25 of the timeline maps to 0.75 from black to red.
            assert!((170..=200).contains(&c.r), "{c:?}");
            assert_eq!((c.g, c.b), (0, 0));
        }
        other => panic!("expected colour, got {other:?}"),
    }
}

#[test]
fn view_timeline_and_range_parse_compute_and_serialize() {
    let s = one("");
    for (name, want) in [
        ("view-timeline-name", "none"),
        ("view-timeline-axis", "block"),
        ("view-timeline-inset", "auto"),
        ("animation-range-start", "normal"),
        ("animation-range-end", "normal"),
    ] {
        assert_eq!(
            computed_property_value(&s, name, None).as_deref(),
            Some(want),
            "{name}"
        );
    }
    let s = one(
        "animation-timeline: view(); animation-range-start: entry 10%; \
         animation-range-end: exit 90%",
    );
    let a = s.animation.as_ref().unwrap();
    assert_eq!(
        a.timeline,
        [AnimationTimeline::View {
            axis: None,
            inset: ViewTimelineInset::default()
        }]
    );
    assert_eq!(
        a.range_start,
        [AnimationRange::Named {
            name: AnimationRangeName::Entry,
            offset: Some(LengthPercentage::Percent(10.0))
        }]
    );
    assert_eq!(
        a.range_end,
        [AnimationRange::Named {
            name: AnimationRangeName::Exit,
            offset: Some(LengthPercentage::Percent(90.0))
        }]
    );
    assert_eq!(
        computed_property_value(&s, "animation-timeline", None).as_deref(),
        Some("view()")
    );
    assert_eq!(
        computed_property_value(&s, "animation-range", None).as_deref(),
        Some("entry 10% exit 90%")
    );
    let s = one("animation-timeline: view(y 10px 20%)");
    assert_eq!(
        s.animation.as_ref().unwrap().timeline,
        [AnimationTimeline::View {
            axis: Some(ScrollAxis::Y),
            inset: ViewTimelineInset {
                start: ViewTimelineInsetValue::Px(10.0),
                end: ViewTimelineInsetValue::Percent(20.0)
            }
        }]
    );
    assert_eq!(
        computed_property_value(&s, "animation-timeline", None).as_deref(),
        Some("view(y 10px 20%)")
    );
    let s = one(
        "view-timeline-name: --a, --b; view-timeline-axis: x, inline; \
         view-timeline-inset: 10px 20%, auto",
    );
    let t = s.view_timeline.as_ref().expect("view timeline");
    assert_eq!(t.names.len(), 2);
    assert_eq!(t.axes, [ScrollAxis::X, ScrollAxis::Inline]);
    assert_eq!(
        computed_property_value(&s, "view-timeline-name", None).as_deref(),
        Some("--a, --b")
    );
    assert_eq!(
        computed_property_value(&s, "view-timeline-axis", None).as_deref(),
        Some("x, inline")
    );
    assert_eq!(
        computed_property_value(&s, "view-timeline-inset", None).as_deref(),
        Some("10px 20%, auto")
    );
    assert_eq!(
        computed_property_value(&s, "view-timeline", None).as_deref(),
        Some("--a x 10px 20%, --b inline")
    );
    let s = one("view-timeline: --t y 5% auto");
    assert_eq!(
        computed_property_value(&s, "view-timeline", None).as_deref(),
        Some("--t y 5% auto")
    );
    for (css, want) in [
        ("cover", "cover"),
        ("contain 25%", "contain 25%"),
        ("entry", "entry"),
        ("exit 75%", "exit 75%"),
        ("40%", "40%"),
        ("cover 10%, contain 50%", "cover 10%, contain 50%"),
    ] {
        let s = one(&format!("animation-range-start: {css}"));
        assert_eq!(
            computed_property_value(&s, "animation-range-start", None).as_deref(),
            Some(want),
            "{css}"
        );
    }
    let s = one("animation-range: entry exit");
    assert_eq!(
        computed_property_value(&s, "animation-range", None).as_deref(),
        Some("entry exit")
    );
    for bad in [
        "animation-timeline: view(bogus)",
        "animation-timeline: view(x y)",
        "animation-timeline: view(10px 20px 30px)",
        "view-timeline-name: t",
        "view-timeline-axis: sideways",
        "view-timeline-inset: 10px 20px 30px",
        "view-timeline: block",
        "animation-range-start: bogus",
        "animation-range-end: cover 20% 30%",
        "animation-range: entry exit cover",
    ] {
        let s = one(&format!(
            "animation-timeline: none; view-timeline-name: --keep; view-timeline-axis: x; \
             view-timeline-inset: 5px; animation-range-start: entry; animation-range-end: exit; {bad}"
        ));
        let a = s.animation.as_ref().unwrap();
        assert_eq!(a.timeline, [AnimationTimeline::None], "{bad}");
        assert_eq!(
            a.range_start,
            [AnimationRange::Named {
                name: AnimationRangeName::Entry,
                offset: None
            }],
            "{bad}"
        );
        assert_eq!(
            a.range_end,
            [AnimationRange::Named {
                name: AnimationRangeName::Exit,
                offset: None
            }],
            "{bad}"
        );
        let t = s.view_timeline.as_ref().unwrap();
        assert_eq!(t.names, [std::sync::Arc::from("--keep")], "{bad}");
        assert_eq!(t.axes, [ScrollAxis::X], "{bad}");
    }
    assert!(css_supports("animation-timeline", Some("view()")));
    assert!(css_supports("animation-range", Some("entry 10% exit 90%")));
    assert!(css_supports("view-timeline", Some("--t y 10px")));
    assert!(!css_supports("animation-timeline", Some("view(bogus)")));
}

fn view_doc(style: &str) -> (Document, NodeId) {
    let mut d = Document::new();
    let root = d.root();
    let html = el(&mut d, root, "html", &[]);
    let body = el(&mut d, html, "body", &[]);
    let scroller = el(
        &mut d,
        body,
        "div",
        &[("style", "overflow:auto; height:100px")],
    );
    let target = el(&mut d, scroller, "div", &[("style", style)]);
    (d, target)
}

fn view_state(target: NodeId, offset_y: f32, range_y: f32) -> ViewTimelineState {
    ViewTimelineState {
        subject: target,
        scroller: None,
        offset_x: 0.0,
        offset_y,
        range_x: 0.0,
        range_y,
        port_x: 0.0,
        port_y: 0.0,
        port_width: 100.0,
        port_height: 100.0,
        subject_x: 0.0,
        subject_y: 200.0,
        subject_width: 50.0,
        subject_height: 50.0,
    }
}

#[test]
fn view_animation_progress_follows_subject_position_for_each_range() {
    for (range, points) in [
        ("cover", [(100.0, 0.0), (175.0, 0.5), (250.0, 1.0)]),
        ("entry", [(100.0, 0.0), (125.0, 0.5), (150.0, 1.0)]),
        ("contain", [(150.0, 0.0), (175.0, 0.5), (200.0, 1.0)]),
        ("exit", [(200.0, 0.0), (225.0, 0.5), (250.0, 1.0)]),
    ] {
        let (d, target) = view_doc("");
        let sheet = parse_stylesheet(
            &format!(
                "@keyframes fade {{ from {{ opacity: 0 }} to {{ opacity: 1 }} }} \
                 #t {{ animation: fade linear; animation-timeline: view(y); \
                 animation-range: {range}; }}"
            ),
            Origin::Author,
        );
        // Give the target the id used by the rule.
        let mut d = d;
        d.set_attribute(target, "id", "t");
        let styles = compute_styles(&d, &[&sheet]);
        for (offset, want) in points {
            let vs = [view_state(target, offset, 300.0)];
            let ov = scroll_animation_overrides_with_views(&d, &styles, &[&sheet], &[], &vs);
            assert_eq!(
                ov.value(target, "opacity"),
                Some(&AnimValue::Number(want)),
                "range {range} offset {offset}"
            );
        }
    }
}

#[test]
fn view_animation_range_percentages_and_named_view_timeline() {
    // cover is offsets 100..250; 25%..75% is 137.5..212.5, whose midpoint is 175.
    let (mut d, target) = view_doc("");
    d.set_attribute(target, "id", "t");
    let sheet = parse_stylesheet(
        "@keyframes fade { from { opacity: 0 } to { opacity: 1 } } \
         #t { animation: fade linear; animation-timeline: view(y); \
         animation-range: cover 25% cover 75%; }",
        Origin::Author,
    );
    let styles = compute_styles(&d, &[&sheet]);
    let vs = [view_state(target, 175.0, 300.0)];
    let ov = scroll_animation_overrides_with_views(&d, &styles, &[&sheet], &[], &vs);
    assert_eq!(ov.value(target, "opacity"), Some(&AnimValue::Number(0.5)));

    // A named view timeline on the subject itself.
    let (mut d, subject) = view_doc("");
    d.set_attribute(subject, "id", "s");
    let sheet = parse_stylesheet(
        "@keyframes fade { from { opacity: 0 } to { opacity: 1 } } \
         #s { view-timeline-name: --v; view-timeline-axis: y; \
         animation: fade linear; animation-timeline: --v; animation-range: entry; }",
        Origin::Author,
    );
    let styles = compute_styles(&d, &[&sheet]);
    let vs = [view_state(subject, 125.0, 300.0)];
    let ov = scroll_animation_overrides_with_views(&d, &styles, &[&sheet], &[], &vs);
    assert_eq!(ov.value(subject, "opacity"), Some(&AnimValue::Number(0.5)));
}

#[test]
fn inactive_view_timeline_adds_no_overrides() {
    let (mut d, target) = view_doc("");
    d.set_attribute(target, "id", "t");
    let sheet = parse_stylesheet(
        "@keyframes fade { from { opacity: 0 } to { opacity: 1 } } \
         #t { animation: fade linear; animation-timeline: view(); }",
        Origin::Author,
    );
    let styles = compute_styles(&d, &[&sheet]);
    let ov = scroll_animation_overrides_with_views(&d, &styles, &[&sheet], &[], &[]);
    assert!(ov.is_empty(), "no view geometry");
    let vs = [view_state(target, 150.0, 0.0)];
    let ov = scroll_animation_overrides_with_views(&d, &styles, &[&sheet], &[], &vs);
    assert!(ov.is_empty(), "zero scroll range is inactive");
}

#[test]
fn animation_range_takes_lengths_and_calc() {
    for (css, want) in [
        ("0 64px", "0px 64px"),
        ("2em 10rem", "32px 160px"),
        ("cover 20px", "cover 20px"),
        ("entry calc(10% + 5px)", "entry calc(10% + 5px)"),
        (
            "entry calc(10% + 5px) exit -20px",
            "entry calc(10% + 5px) exit -20px",
        ),
        ("contain 0 contain", "contain 0px"),
        ("10px, entry exit 1em", "10px, entry exit 16px"),
        ("normal 64px", "normal 64px"),
    ] {
        let s = one(&format!("animation-range: {css}"));
        assert_eq!(
            computed_property_value(&s, "animation-range", None).as_deref(),
            Some(want),
            "{css}"
        );
    }
    let s = one("--h: 64px; animation-range: 0 var(--h)");
    assert_eq!(
        computed_property_value(&s, "animation-range", None).as_deref(),
        Some("0px 64px")
    );
    let s = one("--r: cover calc(2 * 4px); animation-range-start: var(--r)");
    assert_eq!(
        computed_property_value(&s, "animation-range-start", None).as_deref(),
        Some("cover 8px")
    );
    for bad in ["1px 2px 3px", "20s", "entry exit 1px 2px", "calc(1s) 2px"] {
        assert!(!css_supports("animation-range", Some(bad)), "{bad}");
    }
}

/// The values of `#t` under `rules` and a root scroller that can scroll 100px, at `offset`.
fn at_offset(rules: &str, offset: f32) -> (Overrides, NodeId) {
    let (d, _, _, target) = animation_doc();
    let sheet = parse_stylesheet(rules, Origin::Author);
    let styles = compute_styles(&d, &[&sheet]);
    let timelines = [ScrollTimelineState {
        node: None,
        offset_x: 0.0,
        offset_y: offset,
        range_x: 0.0,
        range_y: 100.0,
    }];
    let ov = scroll_animation_overrides(&d, &styles, &[&sheet], &timelines);
    (ov, target)
}

fn opacity_at(animation: &str, range: &str, offset: f32) -> Option<f32> {
    let rules = format!(
        "@keyframes fade {{ from {{ opacity: 0 }} to {{ opacity: 1 }} }} \
         #t {{ animation: fade linear {animation}; animation-timeline: scroll(root); \
         animation-range: {range}; }}"
    );
    let (ov, target) = at_offset(&rules, offset);
    match ov.value(target, "opacity") {
        Some(AnimValue::Number(v)) => Some((v * 1000.0).round() / 1000.0),
        _ => None,
    }
}

#[test]
fn outside_the_range_only_the_fill_mode_holds() {
    for (fill, before, after) in [
        ("none", None, None),
        ("backwards", Some(0.0), None),
        ("forwards", None, Some(1.0)),
        ("both", Some(0.0), Some(1.0)),
    ] {
        assert_eq!(opacity_at(fill, "20px 60px", 0.0), before, "{fill}");
        assert_eq!(opacity_at(fill, "20px 60px", 40.0), Some(0.5), "{fill}");
        assert_eq!(opacity_at(fill, "20px 60px", 80.0), after, "{fill}");
    }
    // Both ends belong to the range, with or without a fill.
    assert_eq!(opacity_at("", "20px 60px", 20.0), Some(0.0));
    assert_eq!(opacity_at("", "20px 60px", 60.0), Some(1.0));
}

#[test]
fn iterations_direction_and_times_divide_the_range() {
    assert_eq!(opacity_at("2", "normal", 25.0), Some(0.5));
    assert_eq!(opacity_at("2", "normal", 75.0), Some(0.5));
    assert_eq!(opacity_at("2", "normal", 100.0), Some(1.0));
    assert_eq!(opacity_at("2 alternate", "normal", 75.0), Some(0.5));
    assert_eq!(opacity_at("2 alternate", "normal", 100.0), Some(0.0));
    assert_eq!(opacity_at("3 reverse", "normal", 0.0), Some(1.0));
    // Times are shares of the range: one second of delay, three of duration.
    assert_eq!(opacity_at("3s 1s", "normal", 20.0), None);
    assert_eq!(opacity_at("3s 1s", "normal", 62.5), Some(0.5));
    // A delay means nothing without a duration.
    assert_eq!(opacity_at("", "normal", 50.0), Some(0.5));
}

#[test]
fn keyframes_with_var_easing_and_custom_properties() {
    let (ov, target) = at_offset(
        "@property --n { syntax: '<number>'; inherits: false; initial-value: 0 } \
         @keyframes k { from { margin-left: var(--from); --n: 0; animation-timing-function: steps(2) } \
         to { margin-left: var(--to); --n: 10 } } \
         #t { --from: 10px; --to: 30px; animation: k linear; animation-timeline: scroll(root) }",
        60.0,
    );
    assert_eq!(
        ov.value(target, "margin-left"),
        Some(&AnimValue::Lpa(LengthPercentageAuto::Px(20.0)))
    );
}

#[test]
fn a_paused_or_inactive_animation() {
    assert_eq!(opacity_at("paused", "normal", 30.0), Some(0.3));
    // An empty or inverted range has no progress.
    assert_eq!(opacity_at("both", "60px 20px", 40.0), None);
}

#[test]
fn crossing_the_range_fires_the_animation_events() {
    let (d, _, _, _) = animation_doc();
    let sheet = parse_stylesheet(
        "@keyframes fade { from { opacity: 0 } to { opacity: 1 } } \
         #t { animation: fade linear; animation-timeline: scroll(root); \
         animation-range: 20px 60px }",
        Origin::Author,
    );
    let mut styles = compute_styles(&d, &[&sheet]);
    let mut running = Transitions::new();
    running.after_style(&d, &mut styles, None);
    assert!(running.has_scroll_timelines() && running.scroll_timelines_stale());
    let mut events = |offset_y| {
        let root = ScrollTimelineState {
            node: None,
            offset_x: 0.0,
            offset_y,
            range_x: 0.0,
            range_y: 100.0,
        };
        running.set_timelines(&d, &styles, &[root], &[]);
        assert_eq!(running.running(), 0, "a scroll asks for no frames");
        running
            .take_events()
            .into_iter()
            .map(|e| e.kind.event_type())
            .collect::<Vec<_>>()
    };
    assert!(events(0.0).is_empty());
    assert_eq!(events(40.0), ["animationstart"]);
    assert_eq!(events(80.0), ["animationend"]);
}

/// The styles are looked through again whenever something else in the document is restyled: an
/// animation that rests has the values of its last tick then, too, and others start.
#[test]
fn a_resting_animation_keeps_its_values_when_others_are_restyled() {
    use std::time::{Duration, Instant};
    let (d, _, scroller, target) = animation_doc();
    let sheet = |css: &str| {
        let fade = "@keyframes fade { from { opacity: 0 } to { opacity: 1 } }";
        parse_stylesheet(&format!("{fade} {css}"), Origin::Author)
    };
    let resting = sheet("#t { animation: fade 10s linear }");
    let mut running = Transitions::new();
    let t0 = Instant::now();
    running.after_style(&d, &mut compute_styles(&d, &[&resting]), Some(t0));
    let at = |ms| t0 + Duration::from_millis(ms);
    let tick = |running: &mut Transitions, ms| {
        let unseen = &mut |n, _| n == target;
        let heard = &mut || false;
        running.tick_seen(at(ms), Unseen { unseen, heard })
    };
    let opacity = |running: &Transitions| match running.overrides().value(target, "opacity") {
        Some(&AnimValue::Number(n)) => (n * 100.0).round(),
        other => panic!("{other:?}"),
    };
    assert_eq!(tick(&mut running, 100), [target]);
    assert!(tick(&mut running, 500).is_empty());
    let changed = running.after_style(&d, &mut compute_styles(&d, &[&resting]), Some(at(500)));
    assert!(changed.is_empty());
    assert_eq!(opacity(&running), 1.0);

    // Another starts, and its own rules change.
    let more = sheet("#t { animation: fade 10s linear } div { animation: fade 1s }");
    let changed = running.after_style(&d, &mut compute_styles(&d, &[&more]), Some(at(600)));
    assert_eq!(changed, [scroller]);
    let faster = sheet("#t { animation: fade 5s linear }");
    let changed = running.after_style(&d, &mut compute_styles(&d, &[&faster]), Some(at(800)));
    assert!(changed.contains(&target), "{changed:?}");
    assert_eq!(opacity(&running), 16.0);
}

#[test]
fn scroll_snap_align_animates_discretely() {
    let (d, _body, _scroller, target) = animation_doc();
    let sheet = parse_stylesheet(
        "@keyframes snapmoves { from { scroll-snap-align: start } to { scroll-snap-align: end } } \
         #t { animation: snapmoves linear; animation-timeline: scroll(root); }",
        Origin::Author,
    );
    let styles = compute_styles(&d, &[&sheet]);
    let state = |offset_y: f32| {
        vec![ScrollTimelineState {
            node: None,
            offset_x: 0.0,
            offset_y,
            range_x: 0.0,
            range_y: 100.0,
        }]
    };
    let start = ScrollSnapAlign {
        block: SnapAlign::Start,
        inline: SnapAlign::Start,
    };
    let end = ScrollSnapAlign {
        block: SnapAlign::End,
        inline: SnapAlign::End,
    };
    for (offset, want) in [(25.0, start), (49.0, start), (50.0, end), (75.0, end)] {
        let ov = scroll_animation_overrides(&d, &styles, &[&sheet], &state(offset));
        assert_eq!(
            ov.value(target, "scroll-snap-align"),
            Some(&AnimValue::ScrollSnapAlign(want)),
            "offset {offset}"
        );
    }
}
