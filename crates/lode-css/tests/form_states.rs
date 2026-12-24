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

/// The width in px that the control's own size gives its content (`ch` is resolved at
/// computed-value time); its `width` stays `auto`.
fn width_px(s: &ComputedStyle) -> f32 {
    assert_eq!(s.width, LengthPercentageAuto::Auto);
    s.contain_intrinsic_width.length.expect("the size hint")
}

#[test]
fn text_field_size_sets_the_width_in_characters() {
    // Characters, which layout measures in the font.
    let w20 = width_px(&style_of("input", &[]));
    assert_eq!(w20, 20.0);
    let ch = 1.0;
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
    // Rows, of which layout makes lines.
    let h = |s: &ComputedStyle| s.contain_intrinsic_height.length.expect("the rows");
    assert!((h(&s) / 4.0 - h(&s2) / 2.0).abs() < 0.01);
}

#[test]
fn list_box_selects_get_row_height_padding_and_line_height() {
    let fs = 13.3333_f32;
    let height_of = |s: &ComputedStyle| match s.height {
        LengthPercentageAuto::Px(v) => v,
        ref other => panic!("{other:?}"),
    };
    let rows = |s: &ComputedStyle| match s.line_height {
        LineHeight::Px(v) => v,
        LineHeight::Normal => panic!("normal"),
    };
    // `size=3`: three rows of 1.2em and 1px, plus the 1px border on each side (border-box).
    let s = style_of("select", &[("size", "3")]);
    assert!((rows(&s) - 1.2 * fs - 1.0).abs() < 1e-3);
    assert!((height_of(&s) - (3.0 * (1.2 * fs + 1.0) + 2.0)).abs() < 1e-2);
    assert_eq!(s.padding.top, LengthPercentage::Px(0.0));
    assert_eq!(s.padding.bottom, LengthPercentage::Px(0.0));
    assert_eq!(s.padding.left, LengthPercentage::Px(2.0));
    assert_eq!(s.padding.right, LengthPercentage::Px(2.0));
    assert_eq!(s.width, LengthPercentageAuto::Auto);
    // `multiple` defaults to four rows; `size` overrides it (even with `multiple`).
    let s = style_of("select", &[("multiple", "")]);
    assert!((height_of(&s) - (4.0 * (1.2 * fs + 1.0) + 2.0)).abs() < 1e-2);
    let s = style_of("select", &[("multiple", ""), ("size", "2")]);
    assert!((height_of(&s) - (2.0 * (1.2 * fs + 1.0) + 2.0)).abs() < 1e-2);
    let s = style_of("select", &[("size", "99999999")]);
    assert!((height_of(&s) - (1000.0 * (1.2 * fs + 1.0) + 2.0)).abs() < 1e-1);
    // A drop-down (no `multiple`, `size` 0, 1 or invalid) has no padding (layout keeps
    // room for the arrow), no row height and a normal line height.
    for attrs in [
        &[][..],
        &[("size", "0")][..],
        &[("size", "1")][..],
        &[("size", "abc")][..],
    ] {
        let s = style_of("select", attrs);
        assert_eq!(s.line_height, LineHeight::Normal);
        assert_eq!(s.height, LengthPercentageAuto::Auto);
        assert_eq!(s.padding.right, LengthPercentage::Px(0.0));
        assert_eq!(s.padding.left, LengthPercentage::Px(0.0));
    }
    // Author rules win over the hints.
    let (mut d, b) = body();
    let n = el(&mut d, b, "select", &[("size", "3")]);
    let sheet = parse_stylesheet(
        "select { height: 40px; padding: 0; line-height: 20px }",
        Origin::Author,
    );
    let st = compute_styles(&d, &[user_agent_stylesheet(), &sheet]);
    let s = st.get(n).unwrap();
    assert_eq!(s.height, LengthPercentageAuto::Px(40.0));
    assert_eq!(s.padding.left, LengthPercentage::Px(0.0));
    assert_eq!(s.line_height, LineHeight::Px(20.0));
    // `field-sizing: content` drops the height hint (the box sizes to its rows).
    let (mut d, b) = body();
    let n = el(&mut d, b, "select", &[("size", "3")]);
    let sheet = parse_stylesheet("select { field-sizing: content }", Origin::Author);
    let st = compute_styles(&d, &[user_agent_stylesheet(), &sheet]);
    assert_eq!(st.get(n).unwrap().height, LengthPercentageAuto::Auto);
}

#[test]
fn list_box_options_show_unless_an_author_display_none_hides_them() {
    let (mut d, b) = body();
    let list = el(&mut d, b, "select", &[("size", "3")]);
    let option = el(&mut d, list, "option", &[]);
    let group = el(&mut d, list, "optgroup", &[]);
    let in_group = el(&mut d, group, "option", &[]);
    let hidden = el(&mut d, list, "option", &[("class", "none")]);
    let hidden_group = el(&mut d, list, "optgroup", &[("class", "none")]);
    let drop = el(&mut d, b, "select", &[]);
    let drop_option = el(&mut d, drop, "option", &[]);
    let outside = el(&mut d, b, "option", &[]);
    let sheet = parse_stylesheet(".none { display: none }", Origin::Author);
    let st = compute_styles(&d, &[user_agent_stylesheet(), &sheet]);
    assert_eq!(st.get(option).unwrap().display, Display::Block);
    assert_eq!(st.get(group).unwrap().display, Display::Block);
    assert_eq!(st.get(in_group).unwrap().display, Display::Block);
    assert_eq!(st.get(hidden).unwrap().display, Display::None);
    assert_eq!(st.get(hidden_group).unwrap().display, Display::None);
    // Outside a list box options stay hidden (the UA sheet).
    assert_eq!(st.get(drop_option).unwrap().display, Display::None);
    assert_eq!(st.get(outside).unwrap().display, Display::None);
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
    assert_eq!(s.contain_intrinsic_width.length, None);
    let s = st.get(ta).unwrap();
    assert_eq!(s.contain_intrinsic_width.length, None);
    assert_eq!(s.contain_intrinsic_height.length, None);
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
    assert!(width_px(st.get(fixed).unwrap()) > 0.0);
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
    // A file input has no box of its own to see; its button is made by layout.
    let file = style_of("input", &[("type", "file")]);
    assert_eq!(file.display, Display::InlineBlock);
    assert_eq!(file.background_color.a, 0);
    assert_eq!(file.border_width.top, 0.0);
    // 10em and 5em by 1em at the default 16px.
    for (name, width) in [("progress", 160.0), ("meter", 80.0)] {
        let s = style_of(name, &[]);
        assert_eq!(s.display, Display::InlineBlock, "{name}");
        assert_eq!((px(s.width), px(s.height)), (width, 16.0), "{name}");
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
fn author_rules_style_list_box_options_and_groups() {
    let (mut d, b) = body();
    let list = el(&mut d, b, "select", &[("size", "4")]);
    let option = el(&mut d, list, "option", &[("class", "row")]);
    let group = el(&mut d, list, "optgroup", &[("class", "group")]);
    let in_group = el(&mut d, group, "option", &[("class", "row")]);
    let sheet = parse_stylesheet(
        ".row { background-color: rgb(255, 0, 0); color: rgb(0, 0, 255); \
                font-size: 20px; padding: 2px 4px } \
         .group { background-color: rgb(0, 255, 0); padding: 1px 3px }",
        Origin::Author,
    );
    let st = compute_styles(&d, &[user_agent_stylesheet(), &sheet]);
    let s = st.get(option).unwrap();
    assert_eq!(s.display, Display::Block);
    assert_eq!(s.background_color, Color::rgb(255, 0, 0));
    assert_eq!(s.color, Color::rgb(0, 0, 255));
    assert_eq!(s.font_size, 20.0);
    assert_eq!(s.padding.top, LengthPercentage::Px(2.0));
    assert_eq!(s.padding.left, LengthPercentage::Px(4.0));
    let g = st.get(group).unwrap();
    assert_eq!(g.display, Display::Block);
    assert_eq!(g.background_color, Color::rgb(0, 255, 0));
    assert_eq!(g.padding.left, LengthPercentage::Px(3.0));
    // The option inherits the group's font unless it sets its own (the class sets one here).
    assert_eq!(st.get(in_group).unwrap().font_size, 20.0);
}

#[test]
fn disabled_options_are_greyed_and_can_be_styled() {
    let (mut d, b) = body();
    let list = el(&mut d, b, "select", &[("size", "4")]);
    let normal = el(&mut d, list, "option", &[]);
    let disabled = el(&mut d, list, "option", &[("disabled", "")]);
    let group = el(&mut d, list, "optgroup", &[("disabled", "")]);
    let in_group = el(&mut d, group, "option", &[]);
    let sheet = parse_stylesheet("option:disabled { color: rgb(1, 2, 3) }", Origin::Author);
    let st = compute_styles(&d, &[user_agent_stylesheet(), &sheet]);
    // An author rule wins over the UA disabled colour.
    assert_eq!(st.get(disabled).unwrap().color, Color::rgb(1, 2, 3));
    assert_eq!(st.get(in_group).unwrap().color, Color::rgb(1, 2, 3));
    assert_ne!(st.get(normal).unwrap().color, Color::rgb(1, 2, 3));
    // Without an author rule the UA colours a disabled option (and one in a disabled group)
    // grey.
    let ua = compute_styles(&d, &[user_agent_stylesheet()]);
    let grey = ua.get(disabled).unwrap().color;
    assert!(grey.r == grey.g && grey.g == grey.b);
    assert!((0x50..=0x90).contains(&grey.r), "{}", grey.r);
    assert_eq!(ua.get(in_group).unwrap().color, grey);
    assert_ne!(ua.get(normal).unwrap().color, grey);
}
