//! `<img width height>` presentational hints: author level with specificity 0, so they beat the
//! user agent sheet and lose to every author rule.

use lode_css::*;
use lode_dom::{Attribute, Document, NodeId};

fn img_style(attrs: &[(&str, &str)], css: &str, tag: &str) -> ComputedStyle {
    let mut d = Document::new();
    let root = d.root();
    let html = d.create_element("html", vec![]);
    d.append_child(root, html).unwrap();
    let body = d.create_element("body", vec![]);
    d.append_child(html, body).unwrap();
    let a = attrs.iter().map(|(k, v)| Attribute::new(*k, *v)).collect();
    let img: NodeId = d.create_element(tag, a);
    d.append_child(body, img).unwrap();
    let s = parse_stylesheet(css, Origin::Author);
    compute_styles(&d, &[user_agent_stylesheet(), &s])
        .get(img)
        .unwrap()
        .clone()
}

#[test]
fn width_and_height_attributes_set_the_size() {
    let s = img_style(&[("width", "40"), ("height", "30.5")], "", "img");
    assert_eq!(s.width, LengthPercentageAuto::Px(40.0));
    assert_eq!(s.height, LengthPercentageAuto::Px(30.5));
    let s = img_style(&[("width", " 50% "), ("height", "12px")], "", "img");
    assert_eq!(s.width, LengthPercentageAuto::Percent(50.0));
    assert_eq!(s.height, LengthPercentageAuto::Px(12.0));
}

#[test]
fn video_width_and_height_attributes_set_the_size() {
    let s = img_style(&[("width", "40"), ("height", "30.5")], "", "video");
    assert_eq!(s.width, LengthPercentageAuto::Px(40.0));
    assert_eq!(s.height, LengthPercentageAuto::Px(30.5));
    let s = img_style(&[("width", " 50% "), ("height", "12px")], "", "video");
    assert_eq!(s.width, LengthPercentageAuto::Percent(50.0));
    assert_eq!(s.height, LengthPercentageAuto::Px(12.0));
    let s = img_style(&[("width", "40")], "video { width: 10px }", "video");
    assert_eq!(s.width, LengthPercentageAuto::Px(10.0));
    for bad in ["", "abc", "0", "-5", "px", "99999999999"] {
        let s = img_style(&[("width", bad)], "", "video");
        assert_eq!(s.width, LengthPercentageAuto::Auto, "{bad:?}");
    }
}

#[test]
fn author_rules_beat_the_hints_even_with_low_specificity() {
    let s = img_style(&[("width", "40")], "img { width: 10px }", "img");
    assert_eq!(s.width, LengthPercentageAuto::Px(10.0));
    let s = img_style(&[("width", "40")], "* { width: 7px }", "img");
    assert_eq!(s.width, LengthPercentageAuto::Px(7.0));
}

#[test]
fn invalid_values_and_other_elements_are_ignored() {
    for bad in ["", "abc", "0", "-5", "px", ".", "99999999999"] {
        let s = img_style(&[("width", bad)], "", "img");
        assert_eq!(s.width, LengthPercentageAuto::Auto, "{bad:?}");
    }
    let s = img_style(&[("width", "40")], "", "div");
    assert_eq!(s.width, LengthPercentageAuto::Auto);
}

/// As in Chromium.
#[test]
fn both_attributes_give_an_aspect_ratio() {
    let ratio = |attrs: &[(&str, &str)], css: &str, tag: &str| {
        let s = img_style(attrs, css, tag);
        (s.aspect_ratio, s.aspect_ratio_auto)
    };
    let both = [("width", "500"), ("height", "250px")];
    for tag in ["img", "canvas", "video"] {
        assert_eq!(ratio(&both, "", tag), (Some(2.0), true), "{tag}");
    }
    let input = [("type", "image"), ("width", "30"), ("height", "20")];
    assert_eq!(ratio(&input, "", "input"), (Some(1.5), true));
    assert_eq!(ratio(&both, "", "iframe"), (None, false));
    assert_eq!(
        ratio(&both, "* { aspect-ratio: 3 }", "img"),
        (Some(3.0), false)
    );
    let percent = [("width", "50%"), ("height", "300")];
    assert_eq!(ratio(&percent, "", "img"), (None, false));
    assert_eq!(ratio(&[("width", "500")], "", "img"), (None, false));
}
