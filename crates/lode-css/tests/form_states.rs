//! Form control pseudo-classes (`:checked`, `:disabled`, ...) and the `size` / `cols` / `rows`
//! presentational hints and UA styles of form controls.

use lode_css::*;
use lode_dom::{Attribute, Document, NodeId};

fn el(doc: &mut Document, parent: NodeId, name: &str, attrs: &[(&str, &str)]) -> NodeId {
    let a = attrs.iter().map(|(k, v)| Attribute::new(*k, *v)).collect();
    let n = doc.create_element(name, a);
    doc.append_child(parent, n).unwrap();
    n
}

fn body() -> (Document, NodeId) {
    let mut d = Document::new();
    let root = d.root();
    let html = el(&mut d, root, "html", &[]);
    let body = el(&mut d, html, "body", &[]);
    (d, body)
}

/// Whether `selector` matches `n`: a rule that sets `z-index` to 7 applies exactly then.
fn matches(d: &Document, n: NodeId, selector: &str) -> bool {
    let sheet = parse_stylesheet(
        &format!("{selector} {{ z-index: 7; position: relative }}"),
        Origin::Author,
    );
    let st = compute_styles(d, &[user_agent_stylesheet(), &sheet]);
    format!("{:?}", st.get(n).unwrap().z_index).contains('7')
}

#[test]
fn checked_matches_checked_inputs_and_selected_options() {
    let (mut d, b) = body();
    let c = el(&mut d, b, "input", &[("type", "checkbox"), ("checked", "")]);
    let c2 = el(&mut d, b, "input", &[("type", "checkbox")]);
    let r = el(&mut d, b, "input", &[("type", "RADIO"), ("checked", "")]);
    let t = el(&mut d, b, "input", &[("type", "text"), ("checked", "")]);
    let s = el(&mut d, b, "select", &[]);
    let o1 = el(&mut d, s, "option", &[]);
    let o2 = el(&mut d, s, "option", &[("selected", "")]);
    assert!(matches(&d, c, ":checked"));
    assert!(!matches(&d, c2, ":checked"));
    assert!(matches(&d, r, "input:checked"));
    assert!(!matches(&d, t, ":checked"));
    assert!(!matches(&d, o1, "option:checked"));
    assert!(matches(&d, o2, "option:checked"));
    assert!(matches(&d, c2, ":not(:checked)"));
}

#[test]
fn disabled_and_enabled_follow_fieldsets() {
    let (mut d, b) = body();
    let on = el(&mut d, b, "input", &[("disabled", "")]);
    let off = el(&mut d, b, "input", &[]);
    let fs = el(&mut d, b, "fieldset", &[("disabled", "")]);
    let legend = el(&mut d, fs, "legend", &[]);
    let in_legend = el(&mut d, legend, "button", &[]);
    let in_fs = el(&mut d, fs, "select", &[]);
    let div = el(&mut d, b, "div", &[]);
    assert!(matches(&d, on, ":disabled") && !matches(&d, on, ":enabled"));
    assert!(matches(&d, off, ":enabled") && !matches(&d, off, ":disabled"));
    assert!(matches(&d, in_fs, ":disabled"));
    assert!(matches(&d, in_legend, ":enabled"));
    assert!(!matches(&d, div, ":enabled") && !matches(&d, div, ":disabled"));
}

#[test]
fn placeholder_default_indeterminate() {
    let (mut d, b) = body();
    let form = el(&mut d, b, "form", &[]);
    let ph = el(&mut d, form, "input", &[("placeholder", "x")]);
    let filled = el(
        &mut d,
        form,
        "input",
        &[("placeholder", "x"), ("value", "v")],
    );
    let ta = el(&mut d, form, "textarea", &[("placeholder", "x")]);
    let ra = el(&mut d, form, "input", &[("type", "radio"), ("name", "g")]);
    let rb = el(&mut d, form, "input", &[("type", "radio"), ("name", "g")]);
    let prog = el(&mut d, form, "progress", &[]);
    let submit1 = el(&mut d, form, "input", &[("type", "submit")]);
    let submit2 = el(&mut d, form, "button", &[]);
    let cb = el(
        &mut d,
        form,
        "input",
        &[("type", "checkbox"), ("checked", "")],
    );
    assert!(matches(&d, ph, ":placeholder-shown"));
    assert!(!matches(&d, filled, ":placeholder-shown"));
    assert!(matches(&d, ta, "textarea:placeholder-shown"));
    assert!(matches(&d, ra, ":indeterminate") && matches(&d, rb, ":indeterminate"));
    assert!(matches(&d, prog, ":indeterminate"));
    assert!(matches(&d, submit1, ":default") && !matches(&d, submit2, ":default"));
    assert!(matches(&d, cb, ":default"));
    d.set_attribute(rb, "checked", "");
    assert!(!matches(&d, ra, ":indeterminate") && !matches(&d, rb, ":indeterminate"));
}

#[test]
fn read_only_read_write_required_optional() {
    let (mut d, b) = body();
    let rw = el(&mut d, b, "input", &[]);
    let ro = el(&mut d, b, "input", &[("readonly", "")]);
    let p = el(&mut d, b, "p", &[]);
    let ce = el(&mut d, b, "div", &[("contenteditable", "")]);
    let req = el(&mut d, b, "textarea", &[("required", "")]);
    let sel = el(&mut d, b, "select", &[]);
    let hidden = el(&mut d, b, "input", &[("type", "hidden")]);
    assert!(matches(&d, rw, ":read-write") && !matches(&d, rw, ":read-only"));
    assert!(matches(&d, ro, ":read-only") && !matches(&d, ro, ":read-write"));
    assert!(matches(&d, p, ":read-only"));
    assert!(matches(&d, ce, ":read-write"));
    assert!(matches(&d, req, ":required") && !matches(&d, req, ":optional"));
    assert!(matches(&d, rw, ":optional") && matches(&d, sel, ":optional"));
    assert!(!matches(&d, hidden, ":optional") && !matches(&d, p, ":optional"));
}

#[test]
fn pseudo_classes_have_class_specificity() {
    let (mut d, b) = body();
    let i = el(&mut d, b, "input", &[("type", "checkbox"), ("checked", "")]);
    let sheet = parse_stylesheet(
        "input:checked { z-index: 3; position: relative } input { z-index: 9 }",
        Origin::Author,
    );
    let st = compute_styles(&d, &[user_agent_stylesheet(), &sheet]);
    assert!(format!("{:?}", st.get(i).unwrap().z_index).contains('3'));
}

fn style_of(tag: &str, attrs: &[(&str, &str)]) -> ComputedStyle {
    let (mut d, b) = body();
    let n = el(&mut d, b, tag, attrs);
    compute_styles(&d, &[user_agent_stylesheet()])
        .get(n)
        .unwrap()
        .clone()
}

/// The computed width in px (`ch` is resolved at computed-value time).
fn width_px(s: &ComputedStyle) -> f32 {
    match s.width.clone() {
        LengthPercentageAuto::Px(v) => v,
        other => panic!("width is {other:?}, not a length"),
    }
}

#[test]
fn text_field_size_sets_the_width_in_characters() {
    let w20 = width_px(&style_of("input", &[]));
    assert!(w20 > 20.0, "20 characters are wider than 20px: {w20}");
    let ch = w20 / 20.0;
    let w = |attrs: &[(&str, &str)]| width_px(&style_of("input", attrs));
    assert!((w(&[("size", "8")]) - 8.0 * ch).abs() < 0.01);
    // Zero and garbage fall back to 20; huge values are capped at 1000.
    for bad in ["0", "-3", "abc", ""] {
        assert!((w(&[("size", bad)]) - w20).abs() < 0.01, "{bad}");
    }
    assert!((w(&[("size", "99999999")]) - 1000.0 * ch).abs() < 0.5);
    // Other types: unknown types act as text; buttons and checkboxes have no `size` width.
    assert!((w(&[("type", "frobnicate"), ("size", "8")]) - 8.0 * ch).abs() < 0.01);
    assert_eq!(
        style_of("input", &[("type", "button"), ("size", "5")]).width,
        LengthPercentageAuto::Auto
    );
    assert_eq!(
        style_of("input", &[("type", "checkbox")]).width,
        LengthPercentageAuto::Px(13.0)
    );
}

#[test]
fn textarea_cols_and_rows() {
    let s = style_of("textarea", &[("cols", "30"), ("rows", "4")]);
    let s2 = style_of("textarea", &[]);
    assert!((width_px(&s) / 30.0 - width_px(&s2) / 20.0).abs() < 0.01);
    let h = |s: &ComputedStyle| match s.height.clone() {
        LengthPercentageAuto::Px(v) => v,
        other => panic!("{other:?}"),
    };
    assert!((h(&s) / 4.0 - h(&s2) / 2.0).abs() < 0.01);
}

#[test]
fn field_sizing_content_drops_the_size_hints_but_not_author_width() {
    let (mut d, b) = body();
    let i = el(&mut d, b, "input", &[("size", "10")]);
    let ta = el(&mut d, b, "textarea", &[("cols", "10"), ("rows", "4")]);
    let author = el(&mut d, b, "input", &[("size", "10")]);
    let sel = el(&mut d, b, "select", &[]);
    let sheet = parse_stylesheet(
        "input, textarea, select { field-sizing: content } \
         .keep { width: 50px }",
        Origin::Author,
    );
    d.set_attribute(author, "class", "keep");
    let st = compute_styles(&d, &[user_agent_stylesheet(), &sheet]);
    let s = st.get(i).unwrap();
    assert_eq!(s.field_sizing, FieldSizing::Content);
    assert_eq!(s.width, LengthPercentageAuto::Auto);
    let s = st.get(ta).unwrap();
    assert_eq!(s.width, LengthPercentageAuto::Auto);
    assert_eq!(s.height, LengthPercentageAuto::Auto);
    // An author `width` still sets the size; only the `size` hint gives way.
    assert_eq!(
        st.get(author).unwrap().width,
        LengthPercentageAuto::Px(50.0)
    );
    assert_eq!(st.get(sel).unwrap().field_sizing, FieldSizing::Content);
    // `fixed` (the initial value) keeps the hints; without the rule the width is 10ch.
    let fixed = el(&mut d, b, "input", &[("size", "10")]);
    let default = parse_stylesheet("input { field-sizing: fixed }", Origin::Author);
    let st = compute_styles(&d, &[user_agent_stylesheet(), &default]);
    assert_eq!(st.get(fixed).unwrap().field_sizing, FieldSizing::Fixed);
    assert!(matches!(
        st.get(fixed).unwrap().width,
        LengthPercentageAuto::Px(_)
    ));
    // Invalid values are dropped, leaving the initial `fixed`; an image keeps its hint.
    let img = el(&mut d, b, "img", &[("width", "10")]);
    let bad = parse_stylesheet(
        "input, img { field-sizing: auto } img { field-sizing: content fixed }",
        Origin::Author,
    );
    let st = compute_styles(&d, &[user_agent_stylesheet(), &bad]);
    let s = st.get(fixed).unwrap();
    assert_eq!(s.field_sizing, FieldSizing::Fixed);
    let s = st.get(img).unwrap();
    assert_eq!(s.width, LengthPercentageAuto::Px(10.0));
}

#[test]
fn ua_styles_of_controls() {
    assert_eq!(style_of("input", &[]).display, Display::InlineBlock);
    assert_eq!(style_of("select", &[]).display, Display::InlineBlock);
    assert_eq!(
        style_of("input", &[("type", "hidden")]).display,
        Display::None
    );
    assert_eq!(
        style_of("input", &[("type", "HIDDEN")]).display,
        Display::None
    );
    assert_eq!(style_of("option", &[]).display, Display::None);
    // An author width wins over the `size` hint.
    let (mut d, b) = body();
    let n = el(&mut d, b, "input", &[("size", "5")]);
    let sheet = parse_stylesheet("input { width: 50px }", Origin::Author);
    let st = compute_styles(&d, &[user_agent_stylesheet(), &sheet]);
    assert_eq!(st.get(n).unwrap().width, LengthPercentageAuto::Px(50.0));
}

fn px(v: LengthPercentageAuto) -> f32 {
    match v {
        LengthPercentageAuto::Px(v) => v,
        other => panic!("{other:?}"),
    }
}

#[test]
fn ua_styles_of_range_color_file_progress_and_meter() {
    let range = style_of("input", &[("type", "range")]);
    assert_eq!(range.display, Display::InlineBlock);
    assert_eq!((px(range.width), px(range.height)), (129.0, 16.0));
    // `size` does not widen a slider: it is not a text field.
    assert_eq!(
        px(style_of("input", &[("type", "RANGE"), ("size", "5")]).width),
        129.0
    );
    let color = style_of("input", &[("type", "color")]);
    assert_eq!((px(color.width), px(color.height)), (50.0, 27.0));
    // A file input is a button-like box that looks disabled, not a white text field.
    let file = style_of("input", &[("type", "file")]);
    assert_eq!(file.display, Display::InlineBlock);
    assert_eq!(
        file.background_color,
        Color {
            r: 239,
            g: 239,
            b: 239,
            a: 255
        }
    );
    assert_eq!(
        file.color,
        Color {
            r: 84,
            g: 84,
            b: 84,
            a: 255
        }
    );
    for name in ["progress", "meter"] {
        let s = style_of(name, &[]);
        assert_eq!(s.display, Display::InlineBlock, "{name}");
        // 10em by 1em at the default 16px.
        assert_eq!((px(s.width), px(s.height)), (160.0, 16.0), "{name}");
    }
}

#[test]
fn ua_dialog_is_hidden_unless_open_and_centred_when_open() {
    assert_eq!(style_of("dialog", &[]).display, Display::None);
    let open = style_of("dialog", &[("open", "")]);
    assert_eq!(open.display, Display::Block);
    assert_eq!(open.position, Position::Absolute);
    assert_eq!(
        open.background_color,
        Color {
            r: 255,
            g: 255,
            b: 255,
            a: 255
        }
    );
    assert_eq!(
        open.color,
        Color {
            r: 0,
            g: 0,
            b: 0,
            a: 255
        }
    );
    // An author rule can still show it.
    let (mut d, b) = body();
    let n = el(&mut d, b, "dialog", &[]);
    let sheet = parse_stylesheet("dialog { display: block }", Origin::Author);
    let st = compute_styles(&d, &[user_agent_stylesheet(), &sheet]);
    assert_eq!(st.get(n).unwrap().display, Display::Block);
}

#[test]
fn indeterminate_matches_a_progress_without_a_usable_value() {
    let (mut d, b) = body();
    let none = el(&mut d, b, "progress", &[]);
    let junk = el(&mut d, b, "progress", &[("value", "x")]);
    let some = el(&mut d, b, "progress", &[("value", "0.3")]);
    assert!(matches(&d, none, ":indeterminate"));
    assert!(matches(&d, junk, ":indeterminate"));
    assert!(!matches(&d, some, ":indeterminate"));
}

#[test]
fn list_box_selects_size_rows_and_show_their_options() {
    let (mut d, b) = body();
    let lb = el(&mut d, b, "select", &[("size", "3")]);
    let o1 = el(&mut d, lb, "option", &[]);
    let o2 = el(&mut d, lb, "option", &[("selected", "")]);
    let o3 = el(&mut d, lb, "option", &[]);
    let _ = o1;
    let mb = el(&mut d, b, "select", &[("multiple", "")]);
    let m1 = el(&mut d, mb, "option", &[]);
    let m2 = el(&mut d, mb, "option", &[("selected", "")]);
    let og = el(&mut d, mb, "optgroup", &[("label", "G")]);
    let ogopt = el(&mut d, og, "option", &[]);
    let dd = el(&mut d, b, "select", &[]);
    let dopt = el(&mut d, dd, "option", &[("selected", "")]);
    let big = el(&mut d, b, "select", &[("multiple", ""), ("size", "99999")]);
    let _ = el(&mut d, big, "option", &[]);
    let st = compute_styles(&d, &[user_agent_stylesheet()]);
    let s = st.get(lb).unwrap();
    let expected = 3.0 * 1.2 * s.font_size + 2.0;
    match s.height {
        LengthPercentageAuto::Px(h) => assert!((h - expected).abs() < 0.1, "{h} vs {expected}"),
        ref other => panic!("height is {other:?}"),
    }
    assert_eq!(s.line_height, LineHeight::Px(1.2 * s.font_size));
    assert_eq!(s.padding.top, LengthPercentage::Px(0.0));
    assert_eq!(s.padding.bottom, LengthPercentage::Px(0.0));
    assert_eq!(s.padding.left, LengthPercentage::Px(4.0));
    assert_eq!(s.padding.right, LengthPercentage::Px(4.0));
    assert_eq!(s.white_space_collapse, WhiteSpace::Normal.collapse());
    assert_eq!(s.text_wrap_mode, TextWrapMode::Wrap);
    // Options of a list box are blocks with preserved white space; selected ones are blue
    // with white text.
    for o in [o1, o2, o3, m1, m2, ogopt] {
        let o = st.get(o).unwrap();
        assert_eq!(o.display, Display::Block);
        assert_eq!(o.white_space_collapse, WhiteSpace::Pre.collapse());
        assert_eq!(o.text_wrap_mode, TextWrapMode::Nowrap);
    }
    assert_eq!(st.get(og).unwrap().display, Display::Block);
    let sel = st.get(o2).unwrap();
    assert_eq!(
        sel.background_color,
        Color {
            r: 51,
            g: 144,
            b: 255,
            a: 255
        }
    );
    assert_eq!(sel.color, Color::WHITE);
    assert!(st.get(o1).unwrap().background_color.is_transparent());
    assert_eq!(st.get(o1).unwrap().color, Color::BLACK);
    // A `multiple` list box is 4 rows high without `size`, and 2 with `size=2`.
    let four = st.get(mb).unwrap();
    match four.height {
        LengthPercentageAuto::Px(h) => {
            assert!((h - (4.0 * 1.2 * four.font_size + 2.0)).abs() < 0.1)
        }
        ref other => panic!("height is {other:?}"),
    }
    // `size` is capped at 1000 rows.
    let big = st.get(big).unwrap();
    match big.height {
        LengthPercentageAuto::Px(h) => {
            assert!(
                (h - (1000.0 * 1.2 * big.font_size + 2.0)).abs() < 5.0,
                "{h}"
            )
        }
        ref other => panic!("height is {other:?}"),
    }
    // A `size` of 1 without `multiple` is a drop-down: one line, no hint, option hidden.
    let ddrop = el(&mut d, b, "select", &[("size", "1")]);
    let dopt1 = el(&mut d, ddrop, "option", &[("selected", "")]);
    let s1 = compute_styles(&d, &[user_agent_stylesheet()]);
    assert_eq!(s1.get(ddrop).unwrap().height, LengthPercentageAuto::Auto);
    assert_eq!(
        s1.get(ddrop).unwrap().padding.right,
        LengthPercentage::Px(22.0)
    );
    assert_eq!(s1.get(dopt1).unwrap().display, Display::None);
    assert!(s1.get(dopt1).unwrap().background_color.is_transparent());
    // A selected option of a drop-down gets no highlight either.
    assert_eq!(st.get(dopt).unwrap().display, Display::None);
    assert!(st.get(dopt).unwrap().background_color.is_transparent());
    // Selecting another option (form state) moves the highlight.
    assert!(d.set_control_selected(lb, o3));
    let st2 = compute_styles(&d, &[user_agent_stylesheet()]);
    assert!(st2.get(o2).unwrap().background_color.is_transparent());
    assert_eq!(st2.get(o3).unwrap().color, Color::WHITE);
    // Author rules beat the hints: `display: none` hides an option, `height` and `padding`
    // win on the select, and `background-color` replaces the highlight.
    let author = parse_stylesheet(
        "select { height: 20px; padding: 0 } option.hide { display: none } \
         option { background-color: yellow }",
        Origin::Author,
    );
    d.set_attribute(o1, "class", "hide");
    let st3 = compute_styles(&d, &[user_agent_stylesheet(), &author]);
    assert_eq!(st3.get(o1).unwrap().display, Display::None);
    assert_eq!(st3.get(lb).unwrap().height, LengthPercentageAuto::Px(20.0));
    assert_eq!(st3.get(lb).unwrap().padding.left, LengthPercentage::Px(0.0));
    assert_eq!(
        st3.get(o3).unwrap().background_color,
        Color {
            r: 255,
            g: 255,
            b: 0,
            a: 255
        }
    );
}
