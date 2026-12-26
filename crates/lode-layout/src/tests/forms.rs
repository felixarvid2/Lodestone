//! Form controls (HTML §15.5): the content a control paints comes from its attributes, a
//! checkbox or radio button is a box with a mark, a select is a box with its selected
//! option's label and an arrow.
//!
//! The fake text system makes every character 8px wide and every line 19.2px tall at 16px.

use lode_dom::Attribute;

use super::*;
use crate::ControlMark;

/// Appends an element with attributes to `parent`.
fn control(
    d: &mut Doc,
    parent: NodeId,
    name: &str,
    attrs: &[(&str, &str)],
    style: ComputedStyle,
) -> NodeId {
    let a = attrs.iter().map(|(k, v)| Attribute::new(*k, *v)).collect();
    let n = d.doc.create_element(name, a);
    d.doc.append_child(parent, n).unwrap();
    d.styles.set(n, style);
    n
}

fn layout_control(
    name: &str,
    attrs: &[(&str, &str)],
    style: impl FnOnce(&mut ComputedStyle),
    children: impl FnOnce(&mut Doc, NodeId),
) -> LayoutBox {
    let mut d = Doc::new();
    let (_, body) = d.html_body();
    let p = para(&mut d, body, Some(400.0));
    let mut s = ib();
    style(&mut s);
    let n = control(&mut d, p, name, attrs, s);
    children(&mut d, n);
    let t = d.layout();
    get_any(&t, n).clone()
}

/// The lines of `b` and of every box below it, in tree order (a list box holds one block box
/// per option row).
fn all_line_texts(b: &LayoutBox) -> Vec<String> {
    fn walk(b: &LayoutBox, out: &mut Vec<String>) {
        for l in &b.lines {
            out.push(l.fragments.iter().map(|f| f.text.as_ref()).collect());
        }
        for c in &b.children {
            walk(c, out);
        }
        for l in &b.lines {
            for a in &l.atomics {
                walk(&a.layout, out);
            }
        }
    }
    let mut out = Vec::new();
    walk(b, &mut out);
    out
}

/// Whether each text fragment of `b` and the boxes below it is a selected option row, in
/// tree order.
fn all_option_selected(b: &LayoutBox) -> Vec<bool> {
    fn walk(b: &LayoutBox, out: &mut Vec<bool>) {
        for l in &b.lines {
            out.extend(l.fragments.iter().map(|f| f.option_selected));
        }
        for c in &b.children {
            walk(c, out);
        }
        for l in &b.lines {
            for a in &l.atomics {
                walk(&a.layout, out);
            }
        }
    }
    let mut out = Vec::new();
    walk(b, &mut out);
    out
}

#[test]
fn text_input_paints_its_value_on_one_line() {
    let b = layout_control(
        "input",
        &[("value", "Hello\nworld")],
        |s| s.width = LPA::Px(200.0),
        |_, _| {},
    );
    assert_eq!(line_texts(&b), ["Helloworld"]);
    assert_eq!(b.dimensions.content.width, 200.0);
}

#[test]
fn placeholder_paints_grey_only_while_the_value_is_empty() {
    let b = layout_control(
        "input",
        &[("placeholder", "Name")],
        |s| s.width = LPA::Px(200.0),
        |_, _| {},
    );
    assert_eq!(line_texts(&b), ["Name"]);
    let c = b.lines[0].fragments[0].color;
    assert_eq!((c.r, c.g, c.b), (117, 117, 117));
    let b = layout_control(
        "input",
        &[("placeholder", "Name"), ("value", "Bob")],
        |s| s.width = LPA::Px(200.0),
        |_, _| {},
    );
    assert_eq!(line_texts(&b), ["Bob"]);
    assert_ne!(b.lines[0].fragments[0].color.r, 117);
}

#[test]
fn placeholder_uses_its_pseudo_element_style() {
    let mut d = Doc::new();
    let (_, body) = d.html_body();
    let p = para(&mut d, body, Some(400.0));
    let mut s = ib();
    s.width = LPA::Px(200.0);
    let n = control(&mut d, p, "input", &[("placeholder", "Name")], s);
    let mut ph = ib();
    ph.color = Color {
        r: 255,
        g: 0,
        b: 0,
        a: 255,
    };
    ph.font_size = 32.0;
    ph.opacity = 0.5;
    d.styles
        .set_pseudo(n, lode_css::PseudoElement::Placeholder, ph);
    let t = d.layout();
    let b = get_any(&t, n);
    assert_eq!(line_texts(b), ["Name"]);
    let f = &b.lines[0].fragments[0];
    assert_eq!(
        f.color,
        Color {
            r: 255,
            g: 0,
            b: 0,
            a: 255
        }
    );
    assert_eq!(f.font_size, 32.0);
    assert_eq!(f.opacity, 0.5);
    // Four characters at half the 32px size each: 4 * 16px.
    assert_eq!(f.width, 64.0);
    // The same control with a value shows the value with the element's style, not the
    // placeholder's.
    let mut d2 = Doc::new();
    let (_, b2) = d2.html_body();
    let p2 = para(&mut d2, b2, Some(400.0));
    let n2 = control(
        &mut d2,
        p2,
        "input",
        &[("placeholder", "Name"), ("value", "Bob")],
        ib_with(|s| s.width = LPA::Px(200.0)),
    );
    let mut ph = ib();
    ph.color = Color {
        r: 255,
        g: 0,
        b: 0,
        a: 255,
    };
    d2.styles
        .set_pseudo(n2, lode_css::PseudoElement::Placeholder, ph);
    let t2 = d2.layout();
    let b2 = get_any(&t2, n2);
    assert_eq!(line_texts(b2), ["Bob"]);
    assert_ne!(b2.lines[0].fragments[0].color.r, 255);
}

#[test]
fn placeholder_style_does_not_change_an_empty_control_without_placeholder_text() {
    let mut d = Doc::new();
    let (_, body) = d.html_body();
    let p = para(&mut d, body, Some(400.0));
    let n = control(
        &mut d,
        p,
        "input",
        &[],
        ib_with(|s| s.width = LPA::Px(200.0)),
    );
    let mut ph = ib();
    ph.font_size = 32.0;
    d.styles
        .set_pseudo(n, lode_css::PseudoElement::Placeholder, ph);
    let t = d.layout();
    let b = get_any(&t, n);
    let f = &b.lines[0].fragments[0];
    // The no-break space that holds the line keeps the element's font, not the placeholder's.
    assert_eq!(f.font_size, 16.0);
}

#[test]
fn password_paints_bullets_and_buttons_their_label() {
    let b = layout_control(
        "input",
        &[("type", "password"), ("value", "abcd")],
        |_| {},
        |_, _| {},
    );
    assert_eq!(line_texts(&b), ["\u{2022}\u{2022}\u{2022}\u{2022}"]);
    // A button sizes to its label: 6 characters of 8px.
    let b = layout_control("input", &[("type", "submit")], |_| {}, |_, _| {});
    assert_eq!(line_texts(&b), ["Submit"]);
    assert_eq!(b.dimensions.content.width, 48.0);
    let b = layout_control(
        "input",
        &[("type", "reset"), ("value", "Go")],
        |_| {},
        |_, _| {},
    );
    assert_eq!(b.dimensions.content.width, 16.0);
}

#[test]
fn button_element_lays_out_its_children() {
    let b = layout_control(
        "button",
        &[],
        |_| {},
        |d, n| {
            d.text(n, "Click me");
        },
    );
    assert_eq!(line_texts(&b), ["Click me"]);
    assert_eq!(b.dimensions.content.width, 64.0);
}

#[test]
fn textarea_wraps_its_text() {
    let b = layout_control(
        "textarea",
        &[],
        |s| {
            s.width = LPA::Px(80.0);
            s.white_space_collapse = lode_css::WhiteSpaceCollapse::Preserve;
        },
        |d, n| {
            d.text(n, "aaaa bbbb cccc");
        },
    );
    // The control shows the text node's content through the control text (wrapped in 80px:
    // ten characters per line).
    assert_eq!(line_texts(&b), ["aaaa bbbb ", "cccc"]);
}

#[test]
fn checkbox_and_radio_have_a_mark() {
    for (ty, checked) in [("checkbox", true), ("checkbox", false), ("radio", true)] {
        let attrs: Vec<(&str, &str)> = if checked {
            vec![("type", ty), ("checked", "")]
        } else {
            vec![("type", ty)]
        };
        let b = layout_control(
            "input",
            &attrs,
            |s| s.appearance = lode_css::Appearance::Auto,
            |_, _| {},
        );
        assert_eq!(
            (b.dimensions.content.width, b.dimensions.content.height),
            (13.0, 13.0)
        );
        let mark = b.replaced.as_ref().and_then(|r| r.control);
        let want = if ty == "checkbox" {
            ControlMark::Checkbox {
                checked,
                disabled: false,
            }
        } else {
            ControlMark::Radio {
                checked,
                disabled: false,
            }
        };
        assert_eq!(mark, Some(want));
    }
    let b = layout_control(
        "input",
        &[("type", "checkbox"), ("disabled", "")],
        |s| {
            s.width = LPA::Px(13.0);
            s.height = LPA::Px(13.0);
        },
        |_, _| {},
    );
    assert_eq!(
        b.replaced.and_then(|r| r.control),
        Some(ControlMark::Checkbox {
            checked: false,
            disabled: true
        })
    );
}

#[test]
fn select_shows_the_selected_option_or_the_first() {
    let opts = |sel: Option<usize>| {
        move |d: &mut Doc, n: NodeId| {
            for (i, label) in ["One", "Two", "Three"].into_iter().enumerate() {
                let attrs: Vec<(&str, &str)> = if sel == Some(i) {
                    vec![("selected", "")]
                } else {
                    vec![]
                };
                let o = control(d, n, "option", &attrs, ComputedStyle::default());
                d.text(o, label);
            }
        }
    };
    let b = layout_control("select", &[], |_| {}, opts(None));
    assert_eq!(all_line_texts(&b), ["One"]);
    let b = layout_control("select", &[], |_| {}, opts(Some(2)));
    assert_eq!(all_line_texts(&b), ["Three"]);
    assert_eq!(b.dimensions.content.width, 40.0);
    assert!(matches!(
        b.replaced.and_then(|r| r.control),
        Some(ControlMark::SelectArrow {
            disabled: false,
            ..
        })
    ));
    // A list box has no implicit selection and no arrow: every option is a line of its own
    // (white space preserved, as the UA sheet sets `white-space: pre`).
    let list_style = |s: &mut ComputedStyle| {
        s.white_space_collapse = lode_css::WhiteSpaceCollapse::Preserve;
    };
    let b = layout_control("select", &[("multiple", "")], list_style, opts(None));
    assert_eq!(all_line_texts(&b), ["One", "Two", "Three"]);
    assert!(b.replaced.is_none());
    // With no options a list box is still one line high (a no-break space).
    let b = layout_control("select", &[("multiple", "")], list_style, |_, _| {});
    assert_eq!(line_texts(&b), ["\u{a0}"]);
}

#[test]
fn list_box_highlights_selected_option_rows() {
    let list_style = |s: &mut ComputedStyle| {
        s.white_space_collapse = lode_css::WhiteSpaceCollapse::Preserve;
    };
    let opts = |sel: Option<usize>| {
        move |d: &mut Doc, n: NodeId| {
            for (i, label) in ["One", "Two", "Three"].into_iter().enumerate() {
                let attrs: Vec<(&str, &str)> = if sel == Some(i) {
                    vec![("selected", "")]
                } else {
                    vec![]
                };
                let o = control(d, n, "option", &attrs, ComputedStyle::default());
                d.text(o, label);
            }
        }
    };
    let b = layout_control("select", &[("size", "3")], list_style, opts(Some(1)));
    assert_eq!(all_line_texts(&b), ["One", "Two", "Three"]);
    assert_eq!(all_option_selected(&b), [false, true, false]);
    // A list box without `multiple` highlights at most one option (the last selected).
    let two = |d: &mut Doc, n: NodeId| {
        for label in ["One", "Two"] {
            let o = control(
                d,
                n,
                "option",
                &[("selected", "")],
                ComputedStyle::default(),
            );
            d.text(o, label);
        }
    };
    let b = layout_control("select", &[("size", "3")], list_style, two);
    assert_eq!(all_option_selected(&b), [false, true]);
    // With `multiple` every selected option is highlighted.
    let b = layout_control("select", &[("multiple", "")], list_style, two);
    assert_eq!(all_option_selected(&b), [true, true]);
    // A drop-down still shows only the last selected option's label, not a row.
    let b = layout_control("select", &[], |_| {}, two);
    assert_eq!(all_line_texts(&b), ["Two"]);
    assert_eq!(all_option_selected(&b), [false]);
    // `display: none` on an option or its optgroup hides its row.
    let b = layout_control("select", &[("size", "3")], list_style, |d, n| {
        for (label, hidden) in [("One", false), ("Two", true), ("Three", false)] {
            let mut s = ComputedStyle::default();
            if hidden {
                s.display = Display::None;
            }
            let o = control(d, n, "option", &[], s);
            d.text(o, label);
        }
    });
    assert_eq!(all_line_texts(&b), ["One", "Three"]);
    let b = layout_control("select", &[("size", "3")], list_style, |d, n| {
        let hidden_group = ComputedStyle {
            display: Display::None,
            ..ComputedStyle::default()
        };
        let g = control(d, n, "optgroup", &[], hidden_group);
        let o = control(d, g, "option", &[], ComputedStyle::default());
        d.text(o, "One");
    });
    assert_eq!(all_line_texts(&b), ["\u{a0}"]);
}

#[test]
fn list_box_option_and_group_styles_shape_the_rows() {
    let mut d = Doc::new();
    let (_, body) = d.html_body();
    let p = para(&mut d, body, Some(400.0));
    let mut select_style = ib();
    select_style.white_space_collapse = lode_css::WhiteSpaceCollapse::Preserve;
    let select = control(&mut d, p, "select", &[("size", "3")], select_style);
    let mut row_style = ComputedStyle {
        display: Display::Block,
        ..ComputedStyle::default()
    };
    row_style.background_color = Color::rgb(255, 0, 0);
    row_style.color = Color::rgb(0, 0, 255);
    row_style.font_size = 20.0;
    row_style.line_height = LineHeight::Px(10.0);
    row_style.padding = Edges {
        top: LP::Px(3.0),
        right: LP::Px(5.0),
        bottom: LP::Px(3.0),
        left: LP::Px(7.0),
    };
    let option = control(&mut d, select, "option", &[], row_style);
    d.text(option, "One");
    let mut group_style = ComputedStyle {
        display: Display::Block,
        ..ComputedStyle::default()
    };
    group_style.background_color = Color::rgb(0, 255, 0);
    group_style.padding = Edges {
        top: LP::Px(1.0),
        right: LP::Px(2.0),
        bottom: LP::Px(1.0),
        left: LP::Px(2.0),
    };
    let group = control(&mut d, select, "optgroup", &[], group_style);
    let mut inner_style = ComputedStyle {
        display: Display::Block,
        ..ComputedStyle::default()
    };
    inner_style.color = Color::rgb(0, 255, 0);
    inner_style.line_height = LineHeight::Px(10.0);
    let inner = control(&mut d, group, "option", &[], inner_style);
    d.text(inner, "Two");
    let t = d.layout();
    let sb = get_any(&t, select);
    let ob = get_any(&t, option);
    assert_eq!(ob.style.background_color, Color::rgb(255, 0, 0));
    // The option's padding moves its text and makes the row 10 + 3 + 3 = 16 px high.
    let s_origin = crate::content_origin(sb, crate::Point::default());
    let o_origin = crate::content_origin(ob, crate::Point::default());
    assert_eq!(o_origin.x - s_origin.x, 7.0);
    assert_eq!(o_origin.y - s_origin.y, 3.0);
    assert_eq!(ob.dimensions.border_box().height, 16.0);
    let f = &ob.lines[0].fragments[0];
    assert_eq!(f.color, Color::rgb(0, 0, 255));
    assert_eq!(f.font_size, 20.0);
    // The group's own background and padding hold its options.
    let gb = get_any(&t, group);
    assert_eq!(gb.style.background_color, Color::rgb(0, 255, 0));
    let g_origin = crate::content_origin(gb, crate::Point::default());
    assert_eq!(g_origin.x - s_origin.x, 2.0);
    assert_eq!(g_origin.y - s_origin.y, 16.0 + 1.0);
    let ib = get_any(&t, inner);
    let i_origin = crate::content_origin(ib, crate::Point::default());
    assert_eq!(i_origin.x - g_origin.x, 0.0);
    assert_eq!(i_origin.y - g_origin.y, 0.0);
    let f = &ib.lines[0].fragments[0];
    assert_eq!(f.color, Color::rgb(0, 255, 0));
}

#[test]
fn list_box_optgroup_labels_are_rows_above_their_options() {
    let mut d = Doc::new();
    let (_, body) = d.html_body();
    let p = para(&mut d, body, Some(400.0));
    let mut select_style = ib();
    select_style.white_space_collapse = lode_css::WhiteSpaceCollapse::Preserve;
    select_style.overflow_y = Overflow::Auto;
    select_style.height = LPA::Px(20.0);
    let select = control(&mut d, p, "select", &[("size", "3")], select_style);
    let mut group_style = ComputedStyle {
        display: Display::Block,
        ..ComputedStyle::default()
    };
    group_style.color = Color::rgb(200, 0, 0);
    group_style.font_size = 14.0;
    group_style.line_height = LineHeight::Px(10.0);
    group_style.padding = Edges {
        top: LP::Px(1.0),
        right: LP::Px(2.0),
        bottom: LP::Px(1.0),
        left: LP::Px(2.0),
    };
    let group = control(
        &mut d,
        select,
        "optgroup",
        &[("label", "Group  label")],
        group_style,
    );
    let mut option_style = ComputedStyle {
        display: Display::Block,
        ..ComputedStyle::default()
    };
    option_style.line_height = LineHeight::Px(10.0);
    let o1 = control(&mut d, group, "option", &[], option_style.clone());
    d.text(o1, "One");
    let o2 = control(&mut d, group, "option", &[], option_style);
    d.text(o2, "Two");
    let t = d.layout();
    let sb = get_any(&t, select);
    // The group's label is a row of its own, above the group's options.
    assert_eq!(all_line_texts(sb), ["Group label", "One", "Two"]);
    let gb = get_any(&t, group);
    assert_eq!(gb.children.len(), 3);
    let label = &gb.children[0];
    assert_eq!(label.node, None);
    let f = &label.lines[0].fragments[0];
    assert_eq!(f.text.as_ref(), "Group label");
    assert!(!f.option_selected);
    // The label row inherits the optgroup's computed text properties.
    assert_eq!(f.color, Color::rgb(200, 0, 0));
    assert_eq!(f.font_size, 14.0);
    // The group's padding wraps both its label and its options once (not once per row).
    let g_origin = crate::content_origin(gb, crate::Point::default());
    let l_origin = crate::content_origin(label, crate::Point::default());
    assert_eq!(l_origin.x - g_origin.x, 0.0);
    assert_eq!(l_origin.y - g_origin.y, 0.0);
    let ob = get_any(&t, o1);
    let o_origin = crate::content_origin(ob, crate::Point::default());
    assert_eq!(o_origin.y - l_origin.y, 10.0);
    // The label and its rows are in the select's scroll extent past its 20px height.
    let containers = crate::scroll_containers(&t);
    let c = containers
        .iter()
        .find(|c| c.node == select)
        .expect("the list box is a scroll container");
    assert_eq!(c.port.height, 20.0);
    assert!(c.area.height >= 32.0, "scroll extent {}", c.area.height);
    // A hidden group shows neither its label nor its options.
    let hidden = ComputedStyle {
        display: Display::None,
        ..ComputedStyle::default()
    };
    let g2 = control(&mut d, select, "optgroup", &[("label", "Hidden")], hidden);
    let o3 = control(
        &mut d,
        g2,
        "option",
        &[],
        ComputedStyle {
            display: Display::Block,
            ..ComputedStyle::default()
        },
    );
    d.text(o3, "Three");
    let t = d.layout();
    assert_eq!(
        all_line_texts(get_any(&t, select)),
        ["Group label", "One", "Two"]
    );
}

#[test]
fn control_text_is_capped() {
    let long = "x".repeat(600_000);
    let b = layout_control(
        "input",
        &[("value", long.as_str())],
        |s| s.width = LPA::Px(100.0),
        |_, _| {},
    );
    let n: usize = line_texts(&b).iter().map(|t| t.chars().count()).sum();
    assert_eq!(n, lode_dom::forms::MAX_CONTROL_CHARS);
}

fn control_mark_of(name: &str, attrs: &[(&str, &str)]) -> Option<ControlMark> {
    let b = layout_control(
        name,
        attrs,
        |s| {
            s.width = LPA::Px(160.0);
            s.height = LPA::Px(16.0);
        },
        |_, _| {},
    );
    // A replaced box: no children, no text, the size of the style.
    assert!(b.lines.is_empty() && b.children.is_empty());
    assert_eq!(
        (b.dimensions.content.width, b.dimensions.content.height),
        (160.0, 16.0)
    );
    b.replaced.and_then(|r| r.control)
}

#[test]
fn progress_and_meter_are_replaced_boxes_with_their_fill() {
    use lode_dom::forms::MeterRegion;
    assert_eq!(
        control_mark_of("progress", &[("value", "0.25")]),
        Some(ControlMark::Progress {
            permille: Some(250)
        })
    );
    assert_eq!(
        control_mark_of("progress", &[("value", "3"), ("max", "2")]),
        Some(ControlMark::Progress {
            permille: Some(1000)
        })
    );
    assert_eq!(
        control_mark_of("progress", &[]),
        Some(ControlMark::Progress { permille: None })
    );
    assert_eq!(
        control_mark_of(
            "meter",
            &[
                ("value", "5"),
                ("max", "10"),
                ("low", "3"),
                ("high", "7"),
                ("optimum", "10")
            ]
        ),
        Some(ControlMark::Meter {
            permille: 500,
            region: MeterRegion::Suboptimal
        })
    );
}

#[test]
fn range_and_color_are_replaced_boxes_with_their_state() {
    assert_eq!(
        control_mark_of("input", &[("type", "range"), ("value", "25")]),
        Some(ControlMark::Range {
            permille: 250,
            disabled: false
        })
    );
    assert_eq!(
        control_mark_of(
            "input",
            &[
                ("type", "range"),
                ("min", "10"),
                ("max", "20"),
                ("disabled", "")
            ]
        ),
        Some(ControlMark::Range {
            permille: 500,
            disabled: true
        })
    );
    assert_eq!(
        control_mark_of("input", &[("type", "color"), ("value", "#FF8000")]),
        Some(ControlMark::Color {
            rgb: [255, 128, 0],
            disabled: false
        })
    );
    assert_eq!(
        control_mark_of("input", &[("type", "color"), ("value", "nope")]),
        Some(ControlMark::Color {
            rgb: [0, 0, 0],
            disabled: false
        })
    );
}

#[test]
fn file_input_shows_its_label_and_no_file_chosen() {
    let b = layout_control("input", &[("type", "file")], |_| {}, |_, _| {});
    // (The fake text system keeps white space as the style says; the UA sheet makes it `pre`.)
    assert_eq!(line_texts(&b), ["No file chosen"]);
    let button = &b.lines[0].atomics[0];
    assert_eq!(line_texts(&button.layout), ["Choose File"]);
    assert!(b.replaced.is_none());
}

#[test]
fn file_input_button_uses_its_pseudo_element_style() {
    let mut d = Doc::new();
    let (_, body) = d.html_body();
    let p = para(&mut d, body, Some(400.0));
    let n = control(
        &mut d,
        p,
        "input",
        &[("type", "file")],
        ib_with(|s| s.width = LPA::Px(300.0)),
    );
    let mut b = ib();
    b.background_color = Color::rgb(0, 0, 255);
    b.border_width = Edges::all(3.0);
    b.border_style = Edges::all(lode_css::BorderStyle::Solid);
    b.border_color = Edges::all(Color::rgb(255, 0, 0));
    b.padding = Edges::all(LP::Px(4.0));
    b.color = Color::rgb(0, 255, 0);
    b.font_size = 20.0;
    d.styles
        .set_pseudo(n, lode_css::PseudoElement::FileSelectorButton, b);
    let t = d.layout();
    let b = get_any(&t, n);
    assert_eq!(line_texts(b), ["No file chosen"]);
    let button = &b.lines[0].atomics[0].layout;
    assert_eq!(button.style.background_color, Color::rgb(0, 0, 255));
    assert_eq!(button.style.border_width.top, 3.0);
    assert_eq!(button.style.border_color.top, Color::rgb(255, 0, 0));
    assert_eq!(button.dimensions.padding.top, 4.0);
    assert_eq!(button.dimensions.border.top, 3.0);
    let f = &button.lines[0].fragments[0];
    assert_eq!(line_texts(button), ["Choose File"]);
    assert_eq!(f.color, Color::rgb(0, 255, 0));
    assert_eq!(f.font_size, 20.0);
    // 11 characters at half the 20px size, inside the 4px padding and 3px border.
    assert_eq!(button.dimensions.content.width, 110.0);
}

#[test]
fn file_input_button_display_none_hides_the_button() {
    let mut d = Doc::new();
    let (_, body) = d.html_body();
    let p = para(&mut d, body, Some(400.0));
    let n = control(
        &mut d,
        p,
        "input",
        &[("type", "file")],
        ib_with(|s| s.width = LPA::Px(300.0)),
    );
    let mut b = ib();
    b.display = Display::None;
    d.styles
        .set_pseudo(n, lode_css::PseudoElement::FileSelectorButton, b);
    let t = d.layout();
    let b = get_any(&t, n);
    assert_eq!(line_texts(b), ["No file chosen"]);
    assert!(b.lines[0].atomics.is_empty());
}
