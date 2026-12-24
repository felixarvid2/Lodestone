//! `mask-border-*`, the `mask-border` shorthand and the `-webkit-mask-box-image` alias
//! (CSS Masking 1 §8): parsing, computed values, serialization, inheritance and reset rules.

use lode_css::BorderImageRepeat::{Repeat, Round, Space, Stretch};
use lode_css::BorderImageSlice::{Number, Percent};
use lode_css::*;
use lode_dom::{Attribute, Document, NodeId};

const G: &str = "linear-gradient(red, blue)";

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
    let div = el(&mut d, body, "div", &[("style", decl)]);
    compute_styles(&d, &[]).get(div).unwrap().clone()
}

fn mb(decl: &str) -> MaskBorder {
    (*one(decl).mask_border).clone()
}

#[test]
fn initial_values_and_computed_serialization() {
    let b = mb("color: red");
    assert_eq!(b, MaskBorder::default());
    assert!(b.source.is_none() && b.source_url.is_none());
    assert_eq!(b.slice, [Number(0.0); 4]);
    assert!(!b.fill);
    assert_eq!(b.width, [const { BorderImageWidth::Auto }; 4]);
    assert_eq!(b.outset, [BorderImageOutset::Number(0.0); 4]);
    assert_eq!(b.repeat, [Stretch, Stretch]);
    assert_eq!(b.mode, MaskBorderMode::Alpha);
    let s = one("");
    for (name, want) in [
        ("mask-border-source", "none"),
        ("mask-border-slice", "0"),
        ("mask-border-width", "auto"),
        ("mask-border-outset", "0"),
        ("mask-border-repeat", "stretch"),
        ("mask-border-mode", "alpha"),
    ] {
        assert_eq!(
            computed_property_value(&s, name, None).as_deref(),
            Some(want),
            "{name}"
        );
    }
    let all = computed_property_value(&s, "mask-border", None).unwrap();
    assert!(all.contains("none 0 / auto / 0 stretch alpha"), "{all}");
    assert!(all.contains("stretch") && all.ends_with("alpha"), "{all}");
}

#[test]
fn longhands_parse_compute_and_serialize() {
    let b = mb(
        "mask-border-source: linear-gradient(red, blue); mask-border-slice: 10 20 30% 40 fill; \
         mask-border-width: 1 2px auto 10%; mask-border-outset: 1 2px; \
         mask-border-repeat: round space; mask-border-mode: luminance",
    );
    assert!(b.source.is_some() && b.source_url.is_none());
    assert_eq!(
        b.slice,
        [Number(10.0), Number(20.0), Percent(30.0), Number(40.0)]
    );
    assert!(b.fill);
    assert_eq!(b.width[0], BorderImageWidth::Number(1.0));
    assert_eq!(
        b.width[1],
        BorderImageWidth::Length(LengthPercentage::Px(2.0))
    );
    assert_eq!(b.width[2], BorderImageWidth::Auto);
    assert_eq!(
        b.width[3],
        BorderImageWidth::Length(LengthPercentage::Percent(10.0))
    );
    assert_eq!(b.outset[0], BorderImageOutset::Number(1.0));
    assert_eq!(b.outset[1], BorderImageOutset::Px(2.0));
    assert_eq!(b.repeat, [Round, Space]);
    assert_eq!(b.mode, MaskBorderMode::Luminance);

    let s = one(
        "mask-border-source: linear-gradient(red, blue); mask-border-slice: 10 20 30% 40 fill; \
         mask-border-width: 1 2px auto 10%; mask-border-outset: 1 2px 1 2px; \
         mask-border-repeat: round space; mask-border-mode: luminance",
    );
    for (name, want) in [
        ("mask-border-slice", "10 20 30% 40 fill"),
        ("mask-border-width", "1 2px auto 10%"),
        ("mask-border-outset", "1 2px"),
        ("mask-border-repeat", "round space"),
        ("mask-border-mode", "luminance"),
    ] {
        assert_eq!(
            computed_property_value(&s, name, None).as_deref(),
            Some(want),
            "{name}"
        );
    }
    let src = computed_property_value(&s, "mask-border-source", None).unwrap();
    assert!(src.contains("linear-gradient"), "{src}");
    let all = computed_property_value(&s, "mask-border", None).unwrap();
    assert!(
        all.contains("10 20 30% 40 fill / 1 2px auto 10% / 1 2px round space luminance"),
        "{all}"
    );
}

#[test]
fn shorthand_parses_and_resets_omitted_parts() {
    let b = mb(
        "mask-border-source: linear-gradient(red, blue); mask-border-slice: 8; \
         mask-border-width: 4; mask-border-outset: 3; mask-border-repeat: round; \
         mask-border-mode: luminance; mask-border: url(frame.png) 10 fill / 20px / 2 repeat alpha",
    );
    assert_eq!(b.source_url.as_deref(), Some("frame.png"));
    assert_eq!(b.slice, [Number(10.0); 4]);
    assert!(b.fill);
    assert_eq!(
        b.width,
        [const { BorderImageWidth::Length(LengthPercentage::Px(20.0)) }; 4]
    );
    assert_eq!(b.outset, [BorderImageOutset::Number(2.0); 4]);
    assert_eq!(b.repeat, [Repeat, Repeat]);
    assert_eq!(b.mode, MaskBorderMode::Alpha);

    // Omitted parts take the mask-border initial values, not the border-image ones.
    let b = mb(&format!("mask-border: {G}"));
    assert!(b.source.is_some());
    assert_eq!(b.slice, [Number(0.0); 4]);
    assert_eq!(b.width, [const { BorderImageWidth::Auto }; 4]);
    assert_eq!(b.outset, [BorderImageOutset::Number(0.0); 4]);
    assert_eq!(b.repeat, [Stretch, Stretch]);
    assert_eq!(b.mode, MaskBorderMode::Alpha);
}

#[test]
fn webkit_mask_box_image_alias_maps_to_mask_border() {
    let b = mb("-webkit-mask-box-image: url(a.png) 12 fill / 8px round");
    assert_eq!(b.source_url.as_deref(), Some("a.png"));
    assert_eq!(b.slice, [Number(12.0); 4]);
    assert!(b.fill);
    assert_eq!(
        b.width,
        [const { BorderImageWidth::Length(LengthPercentage::Px(8.0)) }; 4]
    );
    assert_eq!(b.repeat, [Round, Round]);
    // The longhand aliases map to the same properties too.
    let b = mb(
        "-webkit-mask-box-image-source: url(b.png); -webkit-mask-box-image-slice: 5; \
         -webkit-mask-box-image-width: 3px; -webkit-mask-box-image-outset: 1px; \
         -webkit-mask-box-image-repeat: space",
    );
    assert_eq!(b.source_url.as_deref(), Some("b.png"));
    assert_eq!(b.slice, [Number(5.0); 4]);
    assert_eq!(
        b.width,
        [const { BorderImageWidth::Length(LengthPercentage::Px(3.0)) }; 4]
    );
    assert_eq!(b.outset, [BorderImageOutset::Px(1.0); 4]);
    assert_eq!(b.repeat, [Space, Space]);
}

#[test]
fn mask_shorthand_resets_mask_border() {
    let s = one(&format!(
        "mask-border: {G} 10 fill / 20px / 2 round luminance; mask: none"
    ));
    let b = &s.mask_border;
    assert!(b.source.is_none() && b.source_url.is_none());
    assert_eq!(b.slice, [Number(0.0); 4]);
    assert!(!b.fill);
    assert_eq!(b.width, [const { BorderImageWidth::Auto }; 4]);
    assert_eq!(b.outset, [BorderImageOutset::Number(0.0); 4]);
    assert_eq!(b.repeat, [Stretch, Stretch]);
    assert_eq!(b.mode, MaskBorderMode::Alpha);
}

#[test]
fn mask_border_is_not_inherited_but_inherit_works() {
    let mut d = Document::new();
    let root = d.root();
    let html = el(&mut d, root, "html", &[]);
    let body = el(&mut d, html, "body", &[]);
    let outer = el(
        &mut d,
        body,
        "div",
        &[(
            "style",
            "mask-border: linear-gradient(red, blue) 10 fill / 20px / 2 round luminance",
        )],
    );
    let plain = el(&mut d, outer, "div", &[]);
    let inh = el(&mut d, outer, "div", &[("style", "mask-border: inherit")]);
    let st = compute_styles(&d, &[]);
    assert!(st.get(plain).unwrap().mask_border.source.is_none());
    let b = &st.get(inh).unwrap().mask_border;
    assert!(b.source.is_some());
    assert_eq!(b.slice, [Number(10.0); 4]);
    assert_eq!(b.mode, MaskBorderMode::Luminance);
}

#[test]
fn invalid_values_are_rejected_and_keep_the_previous_value() {
    let good = format!("mask-border: {G} 10 fill / 20px / 2 round luminance");
    for bad in [
        "mask-border-source: image-set('a.png' -1x)",
        "mask-border-source: none none",
        "mask-border-slice: -1",
        "mask-border-slice: fill fill",
        "mask-border-width: -2px",
        "mask-border-width: auto auto auto auto auto",
        "mask-border-outset: -1px",
        "mask-border-repeat: sideways",
        "mask-border-repeat: round space repeat",
        "mask-border-mode: match-source",
        "mask-border-mode: alpha luminance",
        "mask-border: bogus",
        "mask-border: url(a.png) 10 / /",
    ] {
        let b = mb(&format!("{good}; {bad}"));
        assert!(b.source.is_some(), "{bad}");
        assert_eq!(b.slice, [Number(10.0); 4], "{bad}");
        assert_eq!(b.repeat, [Round, Round], "{bad}");
        assert_eq!(b.mode, MaskBorderMode::Luminance, "{bad}");
    }
    // Long and malformed values stay bounded.
    let long = "a".repeat(100_000);
    let b = mb(&format!("{good}; mask-border-mode: {long}"));
    assert_eq!(b.mode, MaskBorderMode::Luminance);
    let b = mb(&format!("mask-border-source: url({long})"));
    assert!(b.source_url.is_none());
}

#[test]
fn mask_border_properties_are_supported() {
    let mut d = Document::new();
    let root = d.root();
    let html = el(&mut d, root, "html", &[]);
    let body = el(&mut d, html, "body", &[]);
    let p = el(&mut d, body, "p", &[]);
    let width = |q: &str| {
        let sheet = parse_stylesheet(
            &format!("p {{ width: 1px }} @supports {q} {{ p {{ width: 2px }} }}"),
            Origin::Author,
        );
        compute_styles(&d, &[&sheet]).get(p).unwrap().width.clone()
    };
    for q in [
        "(mask-border-source: linear-gradient(red, blue))",
        "(mask-border-source: url(a.png))",
        "(mask-border-slice: 10 fill)",
        "(mask-border-width: 2px)",
        "(mask-border-outset: 1)",
        "(mask-border-repeat: round)",
        "(mask-border-mode: luminance)",
        "(-webkit-mask-box-image: url(a.png) 10 fill)",
    ] {
        assert_eq!(width(q), LengthPercentageAuto::Px(2.0), "{q}");
    }
    for q in [
        "(mask-border-mode: match-source)",
        "(mask-border-repeat: sideways)",
        "(mask-border-source: image-set('a.png' -1x))",
    ] {
        assert_eq!(width(q), LengthPercentageAuto::Px(1.0), "{q}");
    }
}
