//! Form controls (HTML §15.5): the content a control paints comes from its attributes, a
//! checkbox or radio button is a replaced box with a mark, a select is a box with its selected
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
fn checkbox_and_radio_are_replaced_boxes_with_a_mark() {
    for (ty, checked) in [("checkbox", true), ("checkbox", false), ("radio", true)] {
        let attrs: Vec<(&str, &str)> = if checked {
            vec![("type", ty), ("checked", "")]
        } else {
            vec![("type", ty)]
        };
        let b = layout_control(
            "input",
            &attrs,
            |s| {
                s.width = LPA::Px(13.0);
                s.height = LPA::Px(13.0);
            },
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
    assert_eq!(line_texts(&b), ["One"]);
    let b = layout_control("select", &[], |_| {}, opts(Some(2)));
    assert_eq!(line_texts(&b), ["Three"]);
    assert_eq!(b.dimensions.content.width, 40.0);
    assert_eq!(
        b.replaced.and_then(|r| r.control),
        Some(ControlMark::SelectArrow { disabled: false })
    );
    // A `multiple` list box has no implicit selection and no arrow: its options are one
    // per line and it paints the selected row highlight mark instead.
    let b = layout_control("select", &[("multiple", "")], |_| {}, opts(None));
    assert_eq!(line_texts(&b), ["One", "Two", "Three"]);
    assert_eq!(
        b.replaced.and_then(|r| r.control),
        Some(ControlMark::ListBox {
            rows: 4,
            selected: [0; 8],
            row_height_milli: 19200,
        })
    );
}

#[test]
fn list_box_shows_each_option_on_its_own_line_and_marks_the_selected_rows() {
    let b = layout_control(
        "select",
        &[("multiple", ""), ("size", "3")],
        |s| {
            s.width = LPA::Px(200.0);
            s.height = LPA::Px(3.0 * 19.2);
        },
        |d, n| {
            for (i, label) in ["One", "", "Three", "Four"].into_iter().enumerate() {
                let selected = matches!(i, 0 | 3);
                let attrs: &[(&str, &str)] = if selected { &[("selected", "")] } else { &[] };
                let o = control(d, n, "option", attrs, ComputedStyle::default());
                if !label.is_empty() {
                    d.text(o, label);
                }
            }
            let g = control(
                d,
                n,
                "optgroup",
                &[("label", "g")],
                ComputedStyle::default(),
            );
            let o = control(
                d,
                g,
                "option",
                &[("selected", "")],
                ComputedStyle::default(),
            );
            d.text(o, "Five");
        },
    );
    assert_eq!(line_texts(&b), ["One", "\u{a0}", "Three", "Four", "Five"]);
    assert_eq!(b.dimensions.content.height, 3.0 * 19.2);
    let mut selected = [0u64; 8];
    selected[0] = (1 << 0) | (1 << 3) | (1 << 4);
    assert_eq!(
        b.replaced.and_then(|r| r.control),
        Some(ControlMark::ListBox {
            rows: 3,
            selected,
            row_height_milli: 19200,
        })
    );
}

#[test]
fn control_text_is_capped() {
    let long = "x".repeat(100_000);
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
    assert_eq!(line_texts(&b), ["Choose file No file chosen"]);
    assert!(b.replaced.is_none());
}
