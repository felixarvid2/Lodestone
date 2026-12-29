//! CSS Logical Properties 1 (flow-relative names mapped through the cascade by `direction`) and
//! the `place-*` shorthands (CSS Box Alignment 3).

use lode_css::*;
use lode_dom::{Attribute, Document, NodeId};

fn el(doc: &mut Document, parent: NodeId, name: &str, attrs: &[(&str, &str)]) -> NodeId {
    let a = attrs.iter().map(|(k, v)| Attribute::new(*k, *v)).collect();
    let n = doc.create_element(name, a);
    doc.append_child(parent, n).unwrap();
    n
}

fn page() -> (Document, NodeId) {
    let mut d = Document::new();
    let root = d.root();
    let html = el(&mut d, root, "html", &[]);
    let body = el(&mut d, html, "body", &[]);
    (d, body)
}

fn styles(d: &Document, css: &str) -> StyledDocument {
    let s = parse_stylesheet(css, Origin::Author);
    compute_styles(d, &[user_agent_stylesheet(), &s])
}

/// Computed style of a `div` with the given `style` attribute.
fn one(css: &str) -> ComputedStyle {
    let (mut d, body) = page();
    let n = el(&mut d, body, "div", &[("style", css)]);
    styles(&d, "").get(n).unwrap().clone()
}

fn px(v: f32) -> LengthPercentageAuto {
    LengthPercentageAuto::Px(v)
}

fn lp(v: f32) -> LengthPercentage {
    LengthPercentage::Px(v)
}

const AUTO: LengthPercentageAuto = LengthPercentageAuto::Auto;

fn rgb(r: u8, g: u8, b: u8) -> Color {
    Color { r, g, b, a: 255 }
}

fn corner(h: f32, v: f32) -> CornerRadius {
    CornerRadius {
        horizontal: lp(h),
        vertical: lp(v),
    }
}

// ---- place-* ----

#[test]
fn place_items_one_and_two_values() {
    let s = one("place-items: center");
    assert_eq!(s.align_items, AlignItems::Center);
    assert_eq!(s.justify_items, AlignItems::Center);
    let s = one("place-items: start end");
    assert_eq!(s.align_items, AlignItems::Start);
    assert_eq!(s.justify_items, AlignItems::End);
    let s = one("place-items: flex-end center");
    assert_eq!(s.align_items, AlignItems::FlexEnd);
    assert_eq!(s.justify_items, AlignItems::Center);
    let s = one("place-items: baseline center");
    assert_eq!(s.align_items, AlignItems::Baseline);
    assert_eq!(s.justify_items, AlignItems::Center);
    let s = one("place-items: first baseline center");
    assert_eq!(s.align_items, AlignItems::Baseline);
    assert_eq!(s.justify_items, AlignItems::Center);
    let s = one("place-items: last baseline center");
    assert_eq!(s.align_items, AlignItems::LastBaseline);
    assert_eq!(s.justify_items, AlignItems::Center);
    let s = one("place-items: center last baseline");
    assert_eq!(s.align_items, AlignItems::Center);
    assert_eq!(s.justify_items, AlignItems::LastBaseline);
    let s = one("place-items: first baseline last baseline");
    assert_eq!(
        (s.align_items, s.justify_items),
        (AlignItems::Baseline, AlignItems::LastBaseline)
    );
    let s = one("place-items: last baseline");
    assert_eq!(
        (s.align_items, s.justify_items),
        (AlignItems::LastBaseline, AlignItems::LastBaseline)
    );
}

#[test]
fn place_items_invalid() {
    // `auto` is not an `align-items` value; an invalid declaration leaves the earlier one alone.
    for bad in [
        "place-items: auto",
        "place-items: center auto",
        "place-items: sideways",
        "place-items: center center center",
        "place-items: 10px",
        "place-items:",
        "place-items: baseline last",
        "place-items: center baseline baseline",
    ] {
        let s = one(&format!("place-items: end; {bad}"));
        assert_eq!(s.align_items, AlignItems::End, "{bad}");
        assert_eq!(s.justify_items, AlignItems::End, "{bad}");
    }
}

#[test]
fn place_content_forms() {
    let s = one("place-content: center");
    assert_eq!(s.align_content, AlignContent::Center);
    assert_eq!(s.justify_content, JustifyContent::Center);
    let s = one("place-content: space-between end");
    assert_eq!(s.align_content, AlignContent::SpaceBetween);
    assert_eq!(s.justify_content, JustifyContent::End);
    let s = one("place-content: end; place-content: auto");
    assert_eq!(s.align_content, AlignContent::End);
    assert_eq!(s.justify_content, JustifyContent::End);
    let s = one("place-content: start; place-content: start nope");
    assert_eq!(s.justify_content, JustifyContent::Start);
}

#[test]
fn place_self_accepts_auto() {
    let s = one("place-self: center");
    assert_eq!(s.align_self, Some(AlignItems::Center));
    assert_eq!(s.justify_self, Some(AlignItems::Center));
    let s = one("place-self: center; place-self: auto");
    assert_eq!(s.align_self, None);
    assert_eq!(s.justify_self, None);
    let s = one("place-self: auto end");
    assert_eq!(s.align_self, None);
    assert_eq!(s.justify_self, Some(AlignItems::End));
    let s = one("place-self: last baseline end");
    assert_eq!(s.align_self, Some(AlignItems::LastBaseline));
    assert_eq!(s.justify_self, Some(AlignItems::End));
}

#[test]
fn place_shorthand_css_wide_keywords_and_var() {
    let s = one("place-items: center; place-items: initial");
    assert_eq!(s.align_items, AlignItems::Stretch);
    let s = one("--a: end; --b: center; place-items: var(--a) var(--b)");
    assert_eq!(s.align_items, AlignItems::End);
    assert_eq!(s.justify_items, AlignItems::Center);
}

#[test]
fn place_later_longhand_wins() {
    let s = one("place-items: center; justify-items: end");
    assert_eq!(s.align_items, AlignItems::Center);
    assert_eq!(s.justify_items, AlignItems::End);
    let s = one("align-items: start; place-items: center");
    assert_eq!(s.align_items, AlignItems::Center);
}

// ---- logical properties ----

#[test]
fn inset_shorthand_and_logical_inset() {
    let s = one("inset: 1px 2px 3px 4px");
    assert_eq!(s.inset.top, px(1.0));
    assert_eq!(s.inset.right, px(2.0));
    assert_eq!(s.inset.bottom, px(3.0));
    assert_eq!(s.inset.left, px(4.0));
    let s = one("inset: 5px 6px");
    assert_eq!((s.inset.top, s.inset.right), (px(5.0), px(6.0)));
    let s = one("inset: auto");
    assert_eq!(s.inset.left, AUTO);
    let s = one("inset: 7px; inset: 1px 2px 3px 4px 5px");
    assert_eq!(s.inset.top, px(7.0));
    let s = one("inset-inline: 1px 2px; inset-block: 3px 4px");
    assert_eq!(s.inset.left, px(1.0));
    assert_eq!(s.inset.right, px(2.0));
    assert_eq!(s.inset.top, px(3.0));
    assert_eq!(s.inset.bottom, px(4.0));
    let s = one("direction: rtl; inset-inline-start: 9px; inset-block-end: 8px");
    assert_eq!(s.inset.right, px(9.0));
    assert_eq!(s.inset.left, AUTO);
    assert_eq!(s.inset.bottom, px(8.0));
}

#[test]
fn margin_and_padding_one_and_two_values() {
    let s = one("margin-inline: 3px; margin-block: 4px 5px");
    assert_eq!((s.margin.left, s.margin.right), (px(3.0), px(3.0)));
    assert_eq!((s.margin.top, s.margin.bottom), (px(4.0), px(5.0)));
    let s = one("margin-inline: 3px auto");
    assert_eq!((s.margin.left, s.margin.right), (px(3.0), AUTO));
    let s = one("padding-inline: 1px 2px; padding-block: 6px");
    assert_eq!((s.padding.left, s.padding.right), (lp(1.0), lp(2.0)));
    assert_eq!((s.padding.top, s.padding.bottom), (lp(6.0), lp(6.0)));
    let s = one("margin-inline-start: 1px; margin-inline-end: 2px; \
         margin-block-start: 3px; margin-block-end: 4px");
    assert_eq!(
        s.margin,
        Edges {
            top: px(3.0),
            right: px(2.0),
            bottom: px(4.0),
            left: px(1.0)
        }
    );
    let s = one("padding-inline-start: 1px; padding-inline-end: 2px; \
         padding-block-start: 3px; padding-block-end: 4px");
    assert_eq!(
        s.padding,
        Edges {
            top: lp(3.0),
            right: lp(2.0),
            bottom: lp(4.0),
            left: lp(1.0)
        }
    );
    // calc() is one component.
    let s = one("margin-inline: calc(1px + 2px) 5px");
    assert_eq!(s.margin.left, px(3.0));
    assert_eq!(s.margin.right, px(5.0));
}

#[test]
fn logical_inherit_keyword() {
    let (mut d, body) = page();
    let a = el(
        &mut d,
        body,
        "div",
        &[("style", "margin-left: 7px; margin-right: 9px")],
    );
    let b = el(&mut d, a, "div", &[("style", "margin-inline: inherit")]);
    let st = styles(&d, "");
    let s = st.get(b).unwrap();
    assert_eq!(
        (s.margin.left.clone(), s.margin.right.clone()),
        (px(7.0), px(9.0))
    );
}

#[test]
fn logical_sizes() {
    let s = one(
        "inline-size: 10px; block-size: 20px; min-inline-size: 1px; max-inline-size: 30px; \
         min-block-size: 2px; max-block-size: 40px",
    );
    assert_eq!(s.width, px(10.0));
    assert_eq!(s.height, px(20.0));
    assert_eq!(s.min_width, px(1.0));
    assert_eq!(s.min_height, px(2.0));
    assert_eq!(s.max_width, px(30.0));
    assert_eq!(s.max_height, px(40.0));
    // Sizes ignore direction.
    let s = one("direction: rtl; inline-size: 10px");
    assert_eq!(s.width, px(10.0));
    // Same value rules as the physical property.
    let s = one("width: 5px; inline-size: -3px");
    assert_eq!(s.width, px(5.0));
    let s = one("inline-size: 50%");
    assert_eq!(s.width, LengthPercentageAuto::Percent(50.0));
}

#[test]
fn logical_borders() {
    let s = one(
        "border-inline-start-width: 3px; border-inline-start-style: solid; \
         border-inline-end: 5px dashed #f00",
    );
    assert_eq!((s.border_width.left, s.border_width.right), (3.0, 5.0));
    assert_eq!(s.border_style.left, BorderStyle::Solid);
    assert_eq!(s.border_style.right, BorderStyle::Dashed);
    assert_eq!(s.border_color.right, rgb(255, 0, 0));
    let s = one("border-block: 2px solid; border-inline-width: 1px 4px; \
         border-inline-style: solid dotted");
    assert_eq!((s.border_width.top, s.border_width.bottom), (2.0, 2.0));
    assert_eq!((s.border_width.left, s.border_width.right), (1.0, 4.0));
    assert_eq!(s.border_style.left, BorderStyle::Solid);
    assert_eq!(s.border_style.right, BorderStyle::Dotted);
    let s = one(
        "direction: rtl; border-inline-start: 6px solid; border-inline-end-color: #0f0; \
         border-inline-end-style: solid; border-inline-end-width: 1px",
    );
    assert_eq!(s.border_width.right, 6.0);
    assert_eq!(s.border_width.left, 1.0);
    assert_eq!(s.border_color.left, rgb(0, 255, 0));
    let s = one(
        "border-block-start-color: #00f; border-block-end-width: 7px; \
         border-block-end-style: solid",
    );
    assert_eq!(s.border_color.top, rgb(0, 0, 255));
    assert_eq!(s.border_width.bottom, 7.0);
}

#[test]
fn logical_corners_follow_direction() {
    // The first keyword is the block side and the second the inline side, so the four corners
    // in `ltr` order are top-left, top-right, bottom-left, bottom-right.
    let s = one(
        "border-start-start-radius: 1px; border-start-end-radius: 2px; \
         border-end-start-radius: 3px; border-end-end-radius: 4px",
    );
    assert_eq!(s.border_radius.top_left, corner(1.0, 1.0));
    assert_eq!(s.border_radius.top_right, corner(2.0, 2.0));
    assert_eq!(s.border_radius.bottom_left, corner(3.0, 3.0));
    assert_eq!(s.border_radius.bottom_right, corner(4.0, 4.0));
    // `rtl` mirrors the inline side and keeps the block side.
    let s = one(
        "direction: rtl; border-start-start-radius: 1px; border-start-end-radius: 2px; \
         border-end-start-radius: 3px; border-end-end-radius: 4px",
    );
    assert_eq!(s.border_radius.top_right, corner(1.0, 1.0));
    assert_eq!(s.border_radius.top_left, corner(2.0, 2.0));
    assert_eq!(s.border_radius.bottom_right, corner(3.0, 3.0));
    assert_eq!(s.border_radius.bottom_left, corner(4.0, 4.0));
    // A corner takes the physical longhand's one or two values; they are the horizontal and
    // the vertical radius of the corner, so they do not depend on the direction.
    let s = one("border-start-end-radius: 1px 2px");
    assert_eq!(s.border_radius.top_right, corner(1.0, 2.0));
    let s = one("direction: rtl; border-start-end-radius: 1px 2px");
    assert_eq!(s.border_radius.top_left, corner(1.0, 2.0));
    let s = one("border-end-end-radius: 10% 20%");
    assert_eq!(
        s.border_radius.bottom_right,
        CornerRadius {
            horizontal: LengthPercentage::Percent(10.0),
            vertical: LengthPercentage::Percent(20.0),
        }
    );
    // `direction` from another rule selects the reading.
    let (mut d, body) = page();
    let n = el(&mut d, body, "p", &[("class", "x")]);
    let st = styles(
        &d,
        "p { border-start-start-radius: 8px } .x { direction: rtl }",
    );
    let s = st.get(n).unwrap();
    assert_eq!(s.border_radius.top_right, corner(8.0, 8.0));
    assert_eq!(s.border_radius.top_left, CornerRadius::ZERO);
    // The block side is top to bottom: `border-end-*` is never the top corner.
    let s = one("direction: rtl; border-end-start-radius: 6px");
    assert_eq!(s.border_radius.bottom_right, corner(6.0, 6.0));
    assert_eq!(s.border_radius.top_right, CornerRadius::ZERO);
}

#[test]
fn logical_corners_cascade_against_physical() {
    let s = one("border-radius: 1px; border-start-start-radius: 6px");
    assert_eq!(s.border_radius.top_left, corner(6.0, 6.0));
    assert_eq!(s.border_radius.top_right, corner(1.0, 1.0));
    let s = one("border-start-start-radius: 6px; border-top-left-radius: 1px");
    assert_eq!(s.border_radius.top_left, corner(1.0, 1.0));
    let s = one("border-start-start-radius: 6px; border-radius: 7px");
    assert_eq!(s.border_radius.top_left, corner(7.0, 7.0));
    // In `rtl` the logical corner lands on the top-right corner.
    let s = one("direction: rtl; border-top-right-radius: 1px; border-start-start-radius: 6px");
    assert_eq!(s.border_radius.top_right, corner(6.0, 6.0));
    assert_eq!(s.border_radius.top_left, CornerRadius::ZERO);
}

#[test]
fn logical_corners_css_wide_keywords_and_var() {
    let (mut d, body) = page();
    let a = el(
        &mut d,
        body,
        "div",
        &[("style", "border-start-start-radius: 5px 7px")],
    );
    let b = el(
        &mut d,
        a,
        "div",
        &[("style", "border-start-start-radius: inherit")],
    );
    let c = el(
        &mut d,
        a,
        "div",
        &[("style", "border-start-start-radius: initial")],
    );
    // `inherit` copies the parent's whole `border-radius`, so the other corner stays zero.
    let e = el(
        &mut d,
        a,
        "div",
        &[("style", "border-start-end-radius: inherit")],
    );
    let st = styles(&d, "");
    assert_eq!(st.get(b).unwrap().border_radius.top_left, corner(5.0, 7.0));
    assert_eq!(st.get(c).unwrap().border_radius, BorderRadius::ZERO);
    assert_eq!(st.get(e).unwrap().border_radius, BorderRadius::ZERO);
    let s = one("--r: 2px 3px; direction: rtl; border-start-start-radius: var(--r)");
    assert_eq!(s.border_radius.top_right, corner(2.0, 3.0));
    // Invalid at computed-value time.
    let s = one("--r: red; border-start-start-radius: var(--r)");
    assert_eq!(s.border_radius.top_left, CornerRadius::ZERO);
}

#[test]
fn invalid_logical_corners_are_dropped() {
    for bad in [
        "border-start-start-radius: -1px",
        "border-start-start-radius: 1px 2px 3px",
        "border-start-start-radius: auto",
        "border-start-end-radius: red",
        "border-start-start-radius:",
        "border-end-end-radius: 1px /",
    ] {
        let s = one(&format!("border-start-start-radius: 5px; {bad}"));
        assert_eq!(s.border_radius.top_left, corner(5.0, 5.0), "{bad}");
        assert_eq!(s.border_radius.top_right, CornerRadius::ZERO, "{bad}");
    }
    // A valid declaration after an invalid one still applies.
    let s = one("border-start-start-radius: -1px; border-start-start-radius: 4px");
    assert_eq!(s.border_radius.top_left, corner(4.0, 4.0));
    // Only the four corners have a logical name; these are unknown properties.
    for bad in [
        "border-inline-start-radius: 4px",
        "border-block-end-radius: 4px",
        "border-start-radius: 4px",
    ] {
        let s = one(bad);
        assert_eq!(s.border_radius, BorderRadius::ZERO, "{bad}");
    }
}

#[test]
fn logical_overflow_maps_to_the_physical_axes() {
    // The axes are the inline (horizontal) and block (vertical) ones whatever the direction.
    let s = one("overflow-inline: hidden");
    assert_eq!(s.overflow_x, Overflow::Hidden);
    assert_eq!(s.overflow_y, Overflow::Auto);
    let s = one("overflow-block: scroll");
    assert_eq!(s.overflow_x, Overflow::Auto);
    assert_eq!(s.overflow_y, Overflow::Scroll);
    let s = one("direction: rtl; overflow-inline: clip");
    assert_eq!(s.overflow_x, Overflow::Clip);
    assert_eq!(s.overflow_y, Overflow::Visible);
    // Cascade order with the physical longhands and the shorthand.
    let s = one("overflow: hidden; overflow-inline: visible");
    assert_eq!(s.overflow_x, Overflow::Auto);
    assert_eq!(s.overflow_y, Overflow::Hidden);
    let s = one("overflow-inline: hidden; overflow: visible");
    assert_eq!(
        (s.overflow_x, s.overflow_y),
        (Overflow::Visible, Overflow::Visible)
    );
    let s = one("overflow-inline: hidden; overflow-x: scroll");
    assert_eq!(s.overflow_x, Overflow::Scroll);
    let s = one("overflow-block: hidden; overflow-y: clip");
    assert_eq!(s.overflow_y, Overflow::Clip);
    // Invalid and unsupported values leave the earlier declaration alone.
    for bad in [
        "overflow-inline: sideways",
        "overflow-inline: hidden hidden",
        "overflow-block:",
        "overflow-inline: auto auto",
    ] {
        let s = one(&format!("overflow-inline: hidden; {bad}"));
        assert_eq!(s.overflow_x, Overflow::Hidden, "{bad}");
        assert_eq!(s.overflow_y, Overflow::Auto, "{bad}");
    }
}

#[test]
fn supports_reports_logical_corners_and_overflow() {
    let (mut d, body) = page();
    let n = el(&mut d, body, "p", &[]);
    let css = |q: &str| {
        format!(
            "p {{ border-top-left-radius: 1px }} @supports {q} \
         {{ p {{ border-top-left-radius: 2px }} }}"
        )
    };
    let lt = styles(&d, &css("(border-start-start-radius: 3px)"));
    assert_eq!(lt.get(n).unwrap().border_radius.top_left, corner(2.0, 2.0));
    let lt = styles(&d, &css("(overflow-inline: hidden)"));
    assert_eq!(lt.get(n).unwrap().border_radius.top_left, corner(2.0, 2.0));
    let lt = styles(&d, &css("(border-start-start-radius: -1px)"));
    assert_eq!(lt.get(n).unwrap().border_radius.top_left, corner(1.0, 1.0));
    let lt = styles(&d, &css("(overflow-inline: sideways)"));
    assert_eq!(lt.get(n).unwrap().border_radius.top_left, corner(1.0, 1.0));
}

#[test]
fn rtl_maps_inline_start_to_right() {
    let s = one("margin-inline-start: 10px");
    assert_eq!((s.margin.left, s.margin.right), (px(10.0), px(0.0)));
    let s = one("direction: rtl; margin-inline-start: 10px");
    assert_eq!((s.margin.left, s.margin.right), (px(0.0), px(10.0)));
    let s = one("direction: rtl; margin-inline: 1px 2px");
    assert_eq!((s.margin.left, s.margin.right), (px(2.0), px(1.0)));
    // Declaration order inside the block does not matter for `direction`.
    let s = one("margin-inline-end: 4px; direction: rtl");
    assert_eq!((s.margin.left, s.margin.right), (px(4.0), px(0.0)));
    // The block axis is not affected.
    let s = one("direction: rtl; padding-block-start: 5px");
    assert_eq!(s.padding.top, lp(5.0));
}

#[test]
fn rtl_through_dir_attribute_and_inheritance() {
    let (mut d, body) = page();
    let a = el(&mut d, body, "div", &[("dir", "rtl")]);
    let b = el(&mut d, a, "div", &[]);
    let c = el(&mut d, b, "div", &[("dir", "ltr")]);
    let css = "div { padding-inline-start: 10px; margin-inline-end: 3px }";
    let st = styles(&d, css);
    // `b` inherits `rtl` from `a`; `c` is `ltr` again.
    for n in [a, b] {
        let s = st.get(n).unwrap();
        assert_eq!(
            (s.padding.left.clone(), s.padding.right.clone()),
            (lp(0.0), lp(10.0))
        );
        assert_eq!(
            (s.margin.left.clone(), s.margin.right.clone()),
            (px(3.0), px(0.0))
        );
    }
    let s = st.get(c).unwrap();
    assert_eq!(
        (s.padding.left.clone(), s.padding.right.clone()),
        (lp(10.0), lp(0.0))
    );
    assert_eq!(
        (s.margin.left.clone(), s.margin.right.clone()),
        (px(0.0), px(3.0))
    );
}

#[test]
fn direction_from_another_rule_applies_to_logical() {
    let (mut d, body) = page();
    let n = el(&mut d, body, "p", &[("class", "x")]);
    let st = styles(&d, "p { margin-inline-start: 8px } .x { direction: rtl }");
    let s = st.get(n).unwrap();
    assert_eq!(
        (s.margin.left.clone(), s.margin.right.clone()),
        (px(0.0), px(8.0))
    );
    // `direction: initial` is ltr even inside an rtl parent; `inherit` keeps rtl.
    let (mut d, body) = page();
    let a = el(&mut d, body, "div", &[("dir", "rtl")]);
    let init = el(
        &mut d,
        a,
        "div",
        &[("style", "direction: initial; margin-inline-start: 1px")],
    );
    let inh = el(
        &mut d,
        a,
        "div",
        &[("style", "direction: inherit; margin-inline-start: 1px")],
    );
    let st = styles(&d, "");
    assert_eq!(st.get(init).unwrap().margin.left, px(1.0));
    assert_eq!(st.get(inh).unwrap().margin.right, px(1.0));
}

#[test]
fn later_physical_beats_earlier_logical_and_vice_versa() {
    let s = one("margin-inline-start: 5px; margin-left: 9px");
    assert_eq!(s.margin.left, px(9.0));
    let s = one("margin-left: 9px; margin-inline-start: 5px");
    assert_eq!(s.margin.left, px(5.0));
    // In rtl the logical declaration lands on the right side, so it competes with
    // `margin-right` and leaves `margin-left` alone.
    let s = one("direction: rtl; margin-right: 9px; margin-left: 2px; margin-inline-start: 5px");
    assert_eq!((s.margin.left, s.margin.right), (px(2.0), px(5.0)));
    let s = one("direction: rtl; margin-inline-start: 5px; margin-right: 9px");
    assert_eq!(s.margin.right, px(9.0));
    // A physical shorthand overrides an earlier logical longhand and vice versa.
    let s = one("padding-inline-end: 4px; padding: 1px");
    assert_eq!((s.padding.left, s.padding.right), (lp(1.0), lp(1.0)));
    let s = one("padding: 1px; padding-inline-end: 4px");
    assert_eq!((s.padding.left, s.padding.right), (lp(1.0), lp(4.0)));
    // Across rules: source order, then specificity.
    let (mut d, body) = page();
    let n = el(&mut d, body, "p", &[]);
    let st = styles(&d, "p { margin-left: 1px } p { margin-inline-start: 2px }");
    assert_eq!(st.get(n).unwrap().margin.left, px(2.0));
    let st = styles(&d, "p { margin-inline-start: 2px } p { margin-left: 1px }");
    assert_eq!(st.get(n).unwrap().margin.left, px(1.0));
    let st = styles(
        &d,
        "body p { margin-inline-start: 3px } p { margin-left: 1px }",
    );
    assert_eq!(st.get(n).unwrap().margin.left, px(3.0));
}

#[test]
fn important_interplay() {
    let s = one("margin-inline-start: 5px !important; margin-left: 9px");
    assert_eq!(s.margin.left, px(5.0));
    let s = one("margin-left: 9px !important; margin-inline-start: 5px");
    assert_eq!(s.margin.left, px(9.0));
    let s = one("margin-inline: 1px 2px !important; margin: 7px");
    assert_eq!((s.margin.left, s.margin.right), (px(1.0), px(2.0)));
    assert_eq!(s.margin.top, px(7.0));
    // An author `!important` rule beats a normal inline logical declaration.
    let (mut d, body) = page();
    let n = el(&mut d, body, "p", &[("style", "padding-inline-start: 1px")]);
    let st = styles(&d, "p { padding-left: 20px !important }");
    assert_eq!(st.get(n).unwrap().padding.left, lp(20.0));
    // An `!important` direction applies to normal logical declarations.
    let s = one("direction: rtl !important; direction: ltr; margin-inline-start: 6px");
    assert_eq!(s.margin.right, px(6.0));
}

#[test]
fn logical_and_physical_follow_layer_order() {
    let (mut d, body) = page();
    let n = el(&mut d, body, "p", &[]);
    let css = "@layer a, b; @layer b { p { margin-left: 1px } } \
               @layer a { p { margin-inline-start: 2px } }";
    assert_eq!(styles(&d, css).get(n).unwrap().margin.left, px(1.0));
    let css = "@layer a, b; @layer b { p { margin-inline-start: 1px } } \
               @layer a { p { margin-left: 2px } }";
    assert_eq!(styles(&d, css).get(n).unwrap().margin.left, px(1.0));
    // Unlayered beats layered.
    let css = "@layer b { p { margin-inline-start: 1px } } p { margin-left: 3px }";
    assert_eq!(styles(&d, css).get(n).unwrap().margin.left, px(3.0));
}

#[test]
fn invalid_logical_values_are_dropped() {
    for bad in [
        "margin-inline: 1px 2px 3px",
        "margin-inline: foo",
        "margin-inline-start: red",
        "margin-block:",
        "padding-inline: -1px",
        "padding-inline-start: auto",
        "inline-size: sideways",
        "min-inline-size: -1px",
        "border-inline-start-width: -1px",
        "border-inline-start-style: 3px",
        "border-inline-color: 1px",
        "border-inline-width: 1px 2px 3px",
        "inset-inline: 1px 2px 3px",
    ] {
        let s = one(&format!("margin: 1px; padding: 2px; {bad}"));
        assert_eq!(s.margin, Edges::all(px(1.0)), "{bad}");
        assert_eq!(s.padding, Edges::all(lp(2.0)), "{bad}");
        assert_eq!(s.width, AUTO, "{bad}");
        assert_eq!(s.border_width, Edges::all(0.0), "{bad}");
        assert_eq!(s.inset, Edges::all(AUTO), "{bad}");
    }
    // A valid declaration after an invalid one still applies.
    let s = one("margin-inline: 1px 2px 3px; margin-inline: 4px");
    assert_eq!((s.margin.left, s.margin.right), (px(4.0), px(4.0)));
    // Unknown logical-looking names are unsupported.
    let s = one("margin-inline-middle: 4px; margin-trim: block");
    assert_eq!(s.margin, Edges::all(px(0.0)));
}

#[test]
fn logical_with_var() {
    let s = one("--a: 5px; --b: 7px; margin-inline-start: var(--a); margin-inline-end: var(--b)");
    assert_eq!((s.margin.left, s.margin.right), (px(5.0), px(7.0)));
    let s = one("direction: rtl; --a: 5px; margin-inline: var(--a) 1px");
    assert_eq!((s.margin.left, s.margin.right), (px(1.0), px(5.0)));
    let s = one("--bw: 3px solid; direction: rtl; border-inline-start: var(--bw)");
    assert_eq!(s.border_width.right, 3.0);
    assert_eq!(s.border_style.right, BorderStyle::Solid);
    // Invalid at computed-value time: the initial value.
    let s = one("--a: red; margin-inline-start: var(--a)");
    assert_eq!(s.margin.left, px(0.0));
}

#[test]
fn ua_lists_pad_the_inline_start_in_rtl() {
    let (mut d, body) = page();
    let ul = el(&mut d, body, "ul", &[]);
    let rtl_ul = el(&mut d, body, "ul", &[("dir", "rtl")]);
    let nested = el(&mut d, rtl_ul, "ol", &[]);
    let styled_rtl = el(&mut d, body, "ol", &[("style", "direction: rtl")]);
    let st = styles(&d, "");
    let p = |n| st.get(n).unwrap().padding.clone();
    assert_eq!((p(ul).left, p(ul).right), (lp(40.0), lp(0.0)));
    assert_eq!((p(rtl_ul).left, p(rtl_ul).right), (lp(0.0), lp(40.0)));
    assert_eq!((p(nested).left, p(nested).right), (lp(0.0), lp(40.0)));
    assert_eq!(
        (p(styled_rtl).left, p(styled_rtl).right),
        (lp(0.0), lp(40.0))
    );
}

// ---- logical properties in vertical writing modes ----

#[test]
fn block_and_inline_sides_in_every_writing_mode_and_direction() {
    // (prefix, top, right, bottom, left) for
    // `margin-block-start: 1px; margin-block-end: 2px; margin-inline-start: 3px;
    //  margin-inline-end: 4px`.
    let cases = [
        ("", px(1.0), px(4.0), px(2.0), px(3.0)),
        ("direction: rtl; ", px(1.0), px(3.0), px(2.0), px(4.0)),
        (
            "writing-mode: vertical-rl; ",
            px(3.0),
            px(1.0),
            px(4.0),
            px(2.0),
        ),
        (
            "writing-mode: vertical-rl; direction: rtl; ",
            px(4.0),
            px(1.0),
            px(3.0),
            px(2.0),
        ),
        (
            "writing-mode: vertical-lr; ",
            px(3.0),
            px(2.0),
            px(4.0),
            px(1.0),
        ),
        (
            "writing-mode: vertical-lr; direction: rtl; ",
            px(4.0),
            px(2.0),
            px(3.0),
            px(1.0),
        ),
    ];
    for (prefix, top, right, bottom, left) in cases {
        let s = one(&format!(
            "{prefix}margin-block-start: 1px; margin-block-end: 2px; \
             margin-inline-start: 3px; margin-inline-end: 4px"
        ));
        assert_eq!(
            s.margin,
            Edges {
                top: top.clone(),
                right: right.clone(),
                bottom: bottom.clone(),
                left: left.clone()
            },
            "{prefix}"
        );
        // The two-value shorthands take (start, end).
        let s = one(&format!(
            "{prefix}margin-block: 1px 2px; margin-inline: 3px 4px"
        ));
        assert_eq!(
            s.margin,
            Edges {
                top,
                right,
                bottom,
                left
            },
            "{prefix}"
        );
    }
}

#[test]
fn inset_and_padding_follow_the_writing_mode() {
    let s = one(
        "writing-mode: vertical-rl; inset-block-start: 1px; inset-block-end: 2px; \
         inset-inline-start: 3px; inset-inline-end: 4px",
    );
    assert_eq!(
        s.inset,
        Edges {
            top: px(3.0),
            right: px(1.0),
            bottom: px(4.0),
            left: px(2.0)
        }
    );
    let s = one(
        "writing-mode: vertical-lr; direction: rtl; padding-block: 1px 2px; \
         padding-inline: 3px 4px",
    );
    assert_eq!(
        s.padding,
        Edges {
            top: lp(4.0),
            right: lp(2.0),
            bottom: lp(3.0),
            left: lp(1.0)
        }
    );
}

#[test]
fn sizes_follow_the_writing_mode() {
    let s = one("inline-size: 10px; block-size: 20px");
    assert_eq!((s.width, s.height), (px(10.0), px(20.0)));
    for (prefix, w, h) in [
        ("writing-mode: vertical-rl; ", 20.0, 10.0),
        ("writing-mode: vertical-lr; ", 20.0, 10.0),
        ("writing-mode: vertical-rl; direction: rtl; ", 20.0, 10.0),
    ] {
        let s = one(&format!(
            "{prefix}inline-size: 10px; block-size: 20px; min-inline-size: 3px; \
             min-block-size: 4px; max-inline-size: 5px; max-block-size: 6px"
        ));
        assert_eq!(
            (s.width.clone(), s.height.clone()),
            (px(w), px(h)),
            "{prefix}"
        );
        assert_eq!(
            (s.min_width.clone(), s.min_height.clone()),
            (px(4.0), px(3.0))
        );
        assert_eq!(
            (s.max_width.clone(), s.max_height.clone()),
            (px(6.0), px(5.0))
        );
        let s = one(&format!(
            "{prefix}contain-intrinsic-inline-size: 8px; contain-intrinsic-block-size: 9px"
        ));
        let len = |v: f32| ContainIntrinsic {
            auto: false,
            length: Some(v),
        };
        assert_eq!(s.contain_intrinsic_width, len(9.0), "{prefix}");
        assert_eq!(s.contain_intrinsic_height, len(8.0), "{prefix}");
    }
}

#[test]
fn overflow_axes_follow_the_writing_mode() {
    for prefix in ["", "direction: rtl; "] {
        let s = one(&format!(
            "{prefix}overflow-inline: hidden; overflow-block: scroll"
        ));
        assert_eq!(
            (s.overflow_x, s.overflow_y),
            (Overflow::Hidden, Overflow::Scroll)
        );
    }
    for prefix in [
        "writing-mode: vertical-rl; ",
        "writing-mode: vertical-lr; ",
        "writing-mode: vertical-rl; direction: rtl; ",
    ] {
        let s = one(&format!(
            "{prefix}overflow-inline: hidden; overflow-block: scroll"
        ));
        assert_eq!(
            (s.overflow_x, s.overflow_y),
            (Overflow::Scroll, Overflow::Hidden),
            "{prefix}"
        );
    }
}

#[test]
fn corners_follow_the_writing_mode() {
    // (prefix, top-left, top-right, bottom-left, bottom-right) for
    // `border-start-start-radius: 1px; border-start-end-radius: 2px;
    //  border-end-start-radius: 3px; border-end-end-radius: 4px`.
    let c = |v: f32| corner(v, v);
    let cases = [
        ("", c(1.0), c(2.0), c(3.0), c(4.0)),
        ("direction: rtl; ", c(2.0), c(1.0), c(4.0), c(3.0)),
        (
            "writing-mode: vertical-rl; ",
            c(3.0),
            c(1.0),
            c(4.0),
            c(2.0),
        ),
        (
            "writing-mode: vertical-rl; direction: rtl; ",
            c(4.0),
            c(2.0),
            c(3.0),
            c(1.0),
        ),
        (
            "writing-mode: vertical-lr; ",
            c(1.0),
            c(3.0),
            c(2.0),
            c(4.0),
        ),
        (
            "writing-mode: vertical-lr; direction: rtl; ",
            c(2.0),
            c(4.0),
            c(1.0),
            c(3.0),
        ),
    ];
    for (prefix, tl, tr, bl, br) in cases {
        let s = one(&format!(
            "{prefix}border-start-start-radius: 1px; border-start-end-radius: 2px; \
             border-end-start-radius: 3px; border-end-end-radius: 4px"
        ));
        assert_eq!(
            s.border_radius,
            BorderRadius {
                top_left: tl,
                top_right: tr,
                bottom_left: bl,
                bottom_right: br
            },
            "{prefix}"
        );
    }
}

#[test]
fn stretch_is_an_inline_and_block_axis_value_in_vertical_modes() {
    let s = one("writing-mode: vertical-rl; block-size: stretch(50px)");
    assert_eq!(
        s.size_keywords.width,
        SizeKeyword::StretchLp(LengthPercentage::Px(50.0))
    );
    let s = one("writing-mode: vertical-lr; min-block-size: stretch");
    assert_eq!(s.size_keywords.min_width, SizeKeyword::Stretch);
    let s = one("writing-mode: vertical-rl; max-block-size: stretch(10%)");
    assert_eq!(
        s.size_keywords.max_width,
        SizeKeyword::StretchLp(LengthPercentage::Percent(10.0))
    );
    // `stretch()` is accepted on the inline axis too, where the vertical modes map it to
    // `height`.
    for prefix in [
        "writing-mode: vertical-rl; ",
        "writing-mode: vertical-lr; ",
        "writing-mode: vertical-rl; direction: rtl; ",
    ] {
        let s = one(&format!(
            "{prefix}height: 7px; inline-size: stretch(3px); min-inline-size: stretch(2px)"
        ));
        assert_eq!(
            s.size_keywords.height,
            SizeKeyword::StretchLp(LengthPercentage::Px(3.0)),
            "{prefix}"
        );
        assert_eq!(
            s.size_keywords.min_height,
            SizeKeyword::StretchLp(LengthPercentage::Px(2.0)),
            "{prefix}"
        );
        assert_eq!(s.height, AUTO, "{prefix}");
        assert_eq!(s.min_height, AUTO, "{prefix}");
        assert_eq!(s.size_keywords.width, SizeKeyword::None, "{prefix}");
    }
    // In a horizontal writing mode it maps to `width`.
    let s = one("inline-size: stretch(3px); max-inline-size: stretch(10%)");
    assert_eq!(
        s.size_keywords.width,
        SizeKeyword::StretchLp(LengthPercentage::Px(3.0))
    );
    assert_eq!(
        s.size_keywords.max_width,
        SizeKeyword::StretchLp(LengthPercentage::Percent(10.0))
    );
}

#[test]
fn writing_mode_through_another_rule_and_inheritance() {
    let (mut d, body) = page();
    let a = el(
        &mut d,
        body,
        "div",
        &[("style", "writing-mode: vertical-rl")],
    );
    let b = el(&mut d, a, "div", &[]);
    let c = el(&mut d, a, "div", &[("style", "writing-mode: initial")]);
    let e = el(&mut d, a, "div", &[("style", "writing-mode: inherit")]);
    let st = styles(
        &d,
        "div { margin-block-start: 5px; margin-inline-start: 6px }",
    );
    let g = |n| st.get(n).unwrap().margin.clone();
    assert_eq!(
        g(b),
        Edges {
            top: px(6.0),
            right: px(5.0),
            bottom: px(0.0),
            left: px(0.0)
        }
    );
    assert_eq!(
        g(c),
        Edges {
            top: px(5.0),
            right: px(0.0),
            bottom: px(0.0),
            left: px(6.0)
        }
    );
    assert_eq!(g(e), g(b));
    // A writing mode set by another rule applies to logical declarations.
    let (mut d, body) = page();
    let n = el(&mut d, body, "div", &[("class", "x")]);
    let st = styles(
        &d,
        "div { margin-inline-start: 8px } .x { writing-mode: vertical-lr }",
    );
    let s = st.get(n).unwrap();
    assert_eq!(
        s.margin,
        Edges {
            top: px(8.0),
            right: px(0.0),
            bottom: px(0.0),
            left: px(0.0)
        }
    );
}

#[test]
fn physical_and_logical_cascade_in_vertical_modes() {
    // `margin-inline-start` is `top` in vertical-rl ltr, so it competes with `margin-top`.
    let s = one("writing-mode: vertical-rl; margin-inline-start: 5px; margin-top: 9px");
    assert_eq!((s.margin.top, s.margin.right), (px(9.0), px(0.0)));
    let s = one("writing-mode: vertical-rl; margin-top: 9px; margin-inline-start: 5px");
    assert_eq!((s.margin.top, s.margin.right), (px(5.0), px(0.0)));
    // In vertical-lr rtl, inline-start is `bottom`.
    let s = one(
        "writing-mode: vertical-lr; direction: rtl; margin-bottom: 2px; margin-inline-start: 5px",
    );
    assert_eq!(s.margin.bottom, px(5.0));
    // A physical shorthand overrides an earlier logical side and vice versa.
    let s = one("writing-mode: vertical-rl; margin: 1px; margin-block-start: 4px");
    assert_eq!(
        s.margin,
        Edges {
            top: px(1.0),
            right: px(4.0),
            bottom: px(1.0),
            left: px(1.0)
        }
    );
}

#[test]
fn logical_css_wide_keywords_in_vertical_modes() {
    let (mut d, body) = page();
    let a = el(
        &mut d,
        body,
        "div",
        &[(
            "style",
            "writing-mode: vertical-rl; margin-top: 9px; margin-right: 7px",
        )],
    );
    // In vertical-rl, `margin-block-start` is `margin-right` and `margin-inline-start` is
    // `margin-top`, so each inherits that physical side of the parent.
    let b = el(
        &mut d,
        a,
        "div",
        &[(
            "style",
            "margin-block-start: inherit; margin-inline-start: inherit",
        )],
    );
    let c = el(
        &mut d,
        a,
        "div",
        &[(
            "style",
            "margin-block-start: initial; margin-inline-start: initial",
        )],
    );
    let st = styles(&d, "");
    assert_eq!(
        st.get(b).unwrap().margin,
        Edges {
            top: px(9.0),
            right: px(7.0),
            bottom: px(0.0),
            left: px(0.0)
        }
    );
    assert_eq!(st.get(c).unwrap().margin, Edges::all(px(0.0)));
}

#[test]
fn logical_with_var_in_vertical_modes() {
    let s = one(
        "writing-mode: vertical-rl; --m: 5px; margin-block-start: var(--m); \
         margin-inline-end: calc(1px + var(--m))",
    );
    assert_eq!((s.margin.right, s.margin.bottom), (px(5.0), px(6.0)));
    let s = one("writing-mode: vertical-rl; --s: stretch(50px); block-size: var(--s)");
    assert_eq!(
        s.size_keywords.width,
        SizeKeyword::StretchLp(LengthPercentage::Px(50.0))
    );
    let s = one("writing-mode: vertical-rl; --s: stretch; inline-size: var(--s)");
    assert_eq!(s.height, AUTO);
    assert_eq!(s.size_keywords.height, SizeKeyword::Stretch);
    let s = one("writing-mode: vertical-rl; --s: stretch(12px); inline-size: var(--s)");
    assert_eq!(s.height, AUTO);
    assert_eq!(
        s.size_keywords.height,
        SizeKeyword::StretchLp(LengthPercentage::Px(12.0))
    );
    let s = one("--wm: vertical-rl; writing-mode: var(--wm); margin-block-start: 5px");
    assert_eq!(s.margin.top, px(0.0));
    assert_eq!(s.margin.right, px(5.0));
    let s = one("--d: rtl; direction:var(--d); margin-right:1px; margin-inline-start:5px");
    assert_eq!(s.margin.left, px(0.0));
    assert_eq!(s.margin.right, px(5.0));
    let s = one("direction: var(--missing, rtl); margin-inline-start:5px; margin-right:1px");
    assert_eq!(s.margin.left, px(0.0));
    assert_eq!(s.margin.right, px(1.0));
}

#[test]
fn logical_shorthands_split_after_substitution_and_validate_both_sides() {
    use LengthPercentageAuto::Px;
    let s = one("--gap:3px calc(5px + 2px);direction:rtl;margin-inline:var(--gap)");
    assert_eq!((s.margin.left, s.margin.right), (Px(7.), Px(3.)));
    let s = one(
        "--wm:vertical-rl;writing-mode:var(--wm);margin-block:var(--missing, 4px 12px);margin-left:8px",
    );
    assert_eq!((s.margin.left, s.margin.right), (Px(8.), Px(4.)));
    let s = one("--colors:red blue;border-inline:solid;border-inline-color:var(--colors)");
    assert_eq!(
        (s.border_color.left, s.border_color.right),
        (Color::rgb(255, 0, 0), Color::rgb(0, 0, 255))
    );
    for bad in ["2px bad", "auto 2px 3px", "initial 3px", "1px inherit"] {
        let s = one(&format!(
            "margin:9px;--pair:{bad};margin-inline:var(--pair)"
        ));
        assert_eq!((s.margin.left, s.margin.right), (Px(0.), Px(0.)), "{bad}");
    }
}
