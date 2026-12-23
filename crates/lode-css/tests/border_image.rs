//! `border-image-*` and the `border-image` shorthand (CSS Backgrounds 3 §6): parsing and computed
//! values.

use lode_css::BorderImageRepeat::{Repeat, Round, Space, Stretch};
use lode_css::BorderImageSlice::{Number, Percent};
use lode_css::*;
use lode_dom::{Attribute, Document};

const G: &str = "linear-gradient(red, blue)";

fn one(decl: &str) -> ComputedStyle {
    let mut d = Document::new();
    let root = d.root();
    let html = d.create_element("html", vec![]);
    d.append_child(root, html).unwrap();
    let body = d.create_element("body", vec![]);
    d.append_child(html, body).unwrap();
    let div = d.create_element("div", vec![Attribute::new("style", decl)]);
    d.append_child(body, div).unwrap();
    compute_styles(&d, &[]).get(div).unwrap().clone()
}

fn bi(decl: &str) -> BorderImage {
    BorderImage::clone(&one(decl).border_image)
}

#[test]
fn initial_values() {
    let b = bi("color: red");
    assert_eq!(b, BorderImage::default());
    assert!(b.source.is_none());
    assert_eq!(b.slice, [Percent(100.0); 4]);
    assert!(!b.fill);
    assert_eq!(b.width, [const { BorderImageWidth::Number(1.0) }; 4]);
    assert_eq!(b.outset, [BorderImageOutset::Number(0.0); 4]);
    assert_eq!(b.repeat, [Stretch, Stretch]);
}

#[test]
fn source_accepts_none_and_gradients() {
    assert!(bi("border-image-source: none").source.is_none());
    for g in [
        "linear-gradient(to right, red, blue)",
        "radial-gradient(circle, red, blue)",
        "conic-gradient(red, blue)",
        "repeating-linear-gradient(red, blue 10px)",
        "REPEATING-RADIAL-GRADIENT(red, blue 10px)",
    ] {
        assert!(
            bi(&format!("border-image-source: {g}")).source.is_some(),
            "{g}"
        );
    }
}

#[test]
fn source_accepts_urls_and_other_images_are_invalid() {
    // A `url()` source: the computed style keeps the URL and no gradient.
    for decl in ["url(a.png)", "url('a.png')", "URL( \"a.png\" )"] {
        let b = bi(&format!("border-image-source: {decl}"));
        assert_eq!(b.source_url.as_deref(), Some("a.png"), "{decl}");
        assert!(b.source.is_none(), "{decl}");
    }
    // The shorthand takes a `url()` too, and the other parts still apply.
    let b = bi("border-image: url(a.png) 5 fill / 2 / 1px space round");
    assert_eq!(b.source_url.as_deref(), Some("a.png"));
    assert!(b.source.is_none());
    assert_eq!(b.slice, [Number(5.0); 4]);
    assert!(b.fill);
    assert_eq!(b.repeat, [Space, Round]);
    // `none` and another source clear a URL.
    let b = bi("border-image-source: url(a.png); border-image-source: none");
    assert!(b.source_url.is_none());
    let b = bi(&format!(
        "border-image-source: url(a.png); border-image-source: {G}"
    ));
    assert!(b.source_url.is_none() && b.source.is_some());
    // Other image functions and malformed URLs are invalid: the earlier source stays.
    for bad in [
        "image-set('a.png' -1x)",
        "image('a.png')",
        "cross-fade(url(a.png), url(b.png))",
        "linear-gradient(red)",
        "red",
        "none none",
        "linear-gradient(red, blue) none",
        "url(a.png) none",
        "url()",
        "url('')",
        "url('a.png' x)",
        "url(a b.png)",
        "",
    ] {
        let b = bi(&format!(
            "border-image-source: {G}; border-image-source: {bad}"
        ));
        assert!(b.source.is_some() && b.source_url.is_none(), "{bad}");
        let b = bi(&format!("border-image-source: {bad}"));
        assert!(b.source.is_none() && b.source_url.is_none(), "{bad}");
    }
    // A URL over the length cap is invalid (bounded work).
    let long = format!("url({})", "a".repeat(9000));
    let b = bi(&format!(
        "border-image-source: {G}; border-image-source: {long}"
    ));
    assert!(b.source.is_some());
    assert!(
        bi(&format!("border-image-source: {long}"))
            .source_url
            .is_none()
    );
}

#[test]
fn urls_resolve_against_the_sheet_base() {
    let mut d = Document::new();
    let root = d.root();
    let html = d.create_element("html", vec![]);
    d.append_child(root, html).unwrap();
    let body = d.create_element("body", vec![]);
    d.append_child(html, body).unwrap();
    let div = d.create_element("div", vec![Attribute::new("class", "a")]);
    d.append_child(body, div).unwrap();
    let sheet = parse_stylesheet_with_base(
        ".a{border-image: url(img/b.png) 10; mask-image: url(img/m.png)}",
        Origin::Author,
        &[],
        Some(&url::Url::parse("http://x.test/css/s.css").unwrap()),
    );
    let s = compute_styles(&d, &[&sheet]).get(div).unwrap().clone();
    assert_eq!(
        s.border_image.source_url.as_deref(),
        Some("http://x.test/css/img/b.png")
    );
    assert!(s.border_image.source.is_none());
    assert_eq!(s.mask.len(), 1);
    assert_eq!(
        s.mask[0].url.as_deref(),
        Some("http://x.test/css/img/m.png")
    );
    assert!(s.mask[0].image.is_none());
    // Without a base the URL stays as written.
    let sheet = parse_stylesheet(".a{border-image-source: url(img/b.png)}", Origin::Author);
    let s = compute_styles(&d, &[&sheet]).get(div).unwrap().clone();
    assert_eq!(s.border_image.source_url.as_deref(), Some("img/b.png"));
}

#[test]
fn slice_values() {
    assert_eq!(bi("border-image-slice: 30").slice, [Number(30.0); 4]);
    assert_eq!(bi("border-image-slice: 30%").slice, [Percent(30.0); 4]);
    assert_eq!(
        bi("border-image-slice: 1 2").slice,
        [Number(1.0), Number(2.0), Number(1.0), Number(2.0)]
    );
    assert_eq!(
        bi("border-image-slice: 1 2% 3").slice,
        [Number(1.0), Percent(2.0), Number(3.0), Percent(2.0)]
    );
    assert_eq!(
        bi("border-image-slice: 1 2 3 4").slice,
        [Number(1.0), Number(2.0), Number(3.0), Number(4.0)]
    );
    assert_eq!(bi("border-image-slice: 0").slice, [Number(0.0); 4]);
    let b = bi("border-image-slice: 10 fill");
    assert!(b.fill);
    assert_eq!(b.slice, [Number(10.0); 4]);
    let b = bi("border-image-slice: fill 10 20");
    assert!(b.fill);
    assert_eq!(b.slice[1], Number(20.0));
}

#[test]
fn slice_invalid() {
    for bad in [
        "-1",
        "-5%",
        "1 2 3 4 5",
        "fill",
        "10 fill 20",
        "fill 10 fill",
        "10px",
        "auto",
        "",
        "1 / 2",
    ] {
        let b = bi(&format!("border-image-slice: 7; border-image-slice: {bad}"));
        assert_eq!(b.slice, [Number(7.0); 4], "{bad}");
    }
}

#[test]
fn width_values() {
    use BorderImageWidth::{Auto, Length, Number};
    assert_eq!(
        bi("border-image-width: 2").width,
        [const { Number(2.0) }; 4]
    );
    assert_eq!(bi("border-image-width: auto").width, [const { Auto }; 4]);
    assert_eq!(
        bi("border-image-width: 10px").width,
        [const { Length(LengthPercentage::Px(10.0)) }; 4]
    );
    assert_eq!(
        bi("border-image-width: 10% 2em auto 3").width,
        [
            Length(LengthPercentage::Percent(10.0)),
            Length(LengthPercentage::Px(32.0)),
            Auto,
            Number(3.0)
        ]
    );
    assert_eq!(
        bi("border-image-width: 0").width,
        [const { Number(0.0) }; 4]
    );
    for bad in ["-1", "-1px", "1 2 3 4 5", "none", ""] {
        let b = bi(&format!("border-image-width: 3; border-image-width: {bad}"));
        assert_eq!(b.width, [const { Number(3.0) }; 4], "{bad}");
    }
}

#[test]
fn outset_values() {
    use BorderImageOutset::{Number, Px};
    assert_eq!(
        bi("border-image-outset: 2").outset,
        [const { Number(2.0) }; 4]
    );
    assert_eq!(bi("border-image-outset: 5px").outset, [Px(5.0); 4]);
    assert_eq!(
        bi("border-image-outset: 1 5px 2 1em").outset,
        [Number(1.0), Px(5.0), Number(2.0), Px(16.0)]
    );
    assert_eq!(
        bi("border-image-outset: calc(2px + 3px)").outset,
        [Px(5.0); 4]
    );
    for bad in [
        "-1",
        "-1px",
        "10%",
        "auto",
        "1 2 3 4 5",
        "calc(10% + 1px)",
        "",
    ] {
        let b = bi(&format!(
            "border-image-outset: 4; border-image-outset: {bad}"
        ));
        assert_eq!(b.outset, [Number(4.0); 4], "{bad}");
    }
}

#[test]
fn repeat_values() {
    assert_eq!(bi("border-image-repeat: repeat").repeat, [Repeat, Repeat]);
    assert_eq!(bi("border-image-repeat: round").repeat, [Round, Round]);
    assert_eq!(bi("border-image-repeat: space").repeat, [Space, Space]);
    assert_eq!(
        bi("border-image-repeat: stretch").repeat,
        [Stretch, Stretch]
    );
    assert_eq!(
        bi("border-image-repeat: round space").repeat,
        [Round, Space]
    );
    assert_eq!(
        bi("BORDER-IMAGE-REPEAT: Repeat STRETCH").repeat,
        [Repeat, Stretch]
    );
    for bad in ["repeat-x", "no-repeat", "round round round", "10px", ""] {
        let b = bi(&format!(
            "border-image-repeat: space; border-image-repeat: {bad}"
        ));
        assert_eq!(b.repeat, [Space, Space], "{bad}");
    }
}

#[test]
fn shorthand_full_form() {
    let b = bi(&format!("border-image: {G} 30 / 10px / 5px round stretch"));
    assert!(b.source.is_some());
    assert_eq!(b.slice, [Number(30.0); 4]);
    assert_eq!(
        b.width,
        [const { BorderImageWidth::Length(LengthPercentage::Px(10.0)) }; 4]
    );
    assert_eq!(b.outset, [BorderImageOutset::Px(5.0); 4]);
    assert_eq!(b.repeat, [Round, Stretch]);
}

#[test]
fn shorthand_forms_and_order() {
    // Only the source: everything else initial.
    let b = bi(&format!("border-image: {G}"));
    assert!(b.source.is_some());
    assert_eq!(b.slice, [Percent(100.0); 4]);
    assert_eq!(b.width, [const { BorderImageWidth::Number(1.0) }; 4]);
    // `none` resets the source.
    assert!(
        bi(&format!("border-image-source: {G}; border-image: none"))
            .source
            .is_none()
    );
    // Any order of the three components.
    let b = bi(&format!("border-image: round 12 {G}"));
    assert!(b.source.is_some());
    assert_eq!(b.slice, [Number(12.0); 4]);
    assert_eq!(b.repeat, [Round, Round]);
    let b = bi(&format!("border-image: 5% fill space repeat {G}"));
    assert!(b.fill);
    assert_eq!(b.slice, [Percent(5.0); 4]);
    assert_eq!(b.repeat, [Space, Repeat]);
    // Width only, outset only (`//`), width and outset.
    let b = bi("border-image: 10 / 3");
    assert_eq!(b.width, [const { BorderImageWidth::Number(3.0) }; 4]);
    assert_eq!(b.outset, [BorderImageOutset::Number(0.0); 4]);
    let b = bi("border-image: 10 // 4px");
    assert_eq!(b.width, [const { BorderImageWidth::Number(1.0) }; 4]);
    assert_eq!(b.outset, [BorderImageOutset::Px(4.0); 4]);
    let b = bi("border-image: 10 1 2 3 / 4 1 2 / 3 4 5 6px");
    assert_eq!(
        b.slice,
        [Number(10.0), Number(1.0), Number(2.0), Number(3.0)]
    );
    assert_eq!(
        b.width,
        [
            BorderImageWidth::Number(4.0),
            BorderImageWidth::Number(1.0),
            BorderImageWidth::Number(2.0),
            BorderImageWidth::Number(1.0)
        ]
    );
    let b = bi("border-image: 10 / auto");
    assert_eq!(b.width, [const { BorderImageWidth::Auto }; 4]);
}

#[test]
fn shorthand_resets_omitted_longhands() {
    let b = bi(&format!(
        "border-image-slice: 9 fill; border-image-width: 4; border-image-outset: 3; \
         border-image-repeat: space; border-image: {G}"
    ));
    assert!(!b.fill);
    assert_eq!(b.slice, [Percent(100.0); 4]);
    assert_eq!(b.width, [const { BorderImageWidth::Number(1.0) }; 4]);
    assert_eq!(b.outset, [BorderImageOutset::Number(0.0); 4]);
    assert_eq!(b.repeat, [Stretch, Stretch]);
}

#[test]
fn shorthand_invalid() {
    for bad in [
        "url() 10",
        "url('a.png' x) 10",
        "image-set('a.png' -1x) 10",
        "url(a.png) 10 url(a.png)",
        "10 20 30 40 50",
        "10 / -1",
        "10 / 5px / 5%",
        "10 / / ",
        "10 /",
        "/ 10",
        "10 / 5px / 5px / 5px",
        "round round round",
        "round 10 repeat",
        "10 fill fill",
        "fill",
        "stretch stretch 10 stretch",
        "bogus",
        "red",
        "",
        "10 / auto / auto",
    ] {
        let b = bi(&format!("border-image: {G} 7 round; border-image: {bad}"));
        assert_eq!(b.slice, [Number(7.0); 4], "{bad}");
        assert_eq!(b.repeat, [Round, Round], "{bad}");
    }
    // Two sources.
    let b = bi(&format!("border-image: {G} 7; border-image: {G} {G}"));
    assert_eq!(b.slice, [Number(7.0); 4]);
}

#[test]
fn not_inherited_but_inherit_keyword_works() {
    let mut d = Document::new();
    let root = d.root();
    let html = d.create_element("html", vec![]);
    d.append_child(root, html).unwrap();
    let body = d.create_element("body", vec![]);
    d.append_child(html, body).unwrap();
    let outer = d.create_element(
        "div",
        vec![Attribute::new(
            "style",
            "border-image: linear-gradient(red, blue) 5 / 2 / 1px space",
        )],
    );
    d.append_child(body, outer).unwrap();
    let plain = d.create_element("p", vec![]);
    d.append_child(outer, plain).unwrap();
    let inh = d.create_element("p", vec![Attribute::new("style", "border-image: inherit")]);
    d.append_child(outer, inh).unwrap();
    let styles = compute_styles(&d, &[]);
    assert_eq!(
        *styles.get(plain).unwrap().border_image,
        BorderImage::default()
    );
    assert_eq!(
        styles.get(inh).unwrap().border_image,
        styles.get(outer).unwrap().border_image
    );
    assert!(styles.get(inh).unwrap().border_image.source.is_some());
}

#[test]
fn border_shorthand_resets_border_image() {
    let b = bi(&format!("border-image: {G} 5; border: 1px solid red"));
    assert!(b.source.is_none());
    assert_eq!(b.slice, [Percent(100.0); 4]);
    // A side shorthand does not.
    let b = bi(&format!("border-image: {G} 5; border-top: 1px solid red"));
    assert!(b.source.is_some());
    // Later border-image wins.
    let b = bi(&format!("border: 1px solid red; border-image: {G} 5"));
    assert!(b.source.is_some());
}

#[test]
fn currentcolor_in_the_gradient_resolves() {
    let b = bi("color: lime; border-image-source: linear-gradient(currentcolor, blue)");
    assert!(b.source.is_some());
}

#[test]
fn huge_values_are_finite() {
    let b = bi("border-image-width: 1e38px; border-image-outset: 1e38px; border-image-slice: 1e38");
    match b.outset[0] {
        BorderImageOutset::Px(v) => assert!(v.is_finite() && v <= 1e7),
        o => panic!("{o:?}"),
    }
    match &b.width[0] {
        BorderImageWidth::Length(LengthPercentage::Px(v)) => assert!(v.is_finite() && *v <= 1e7),
        o => panic!("{o:?}"),
    }
}

#[test]
fn supports_border_image_source() {
    // A gradient and a `url()` pass the feature test; other image functions do not.
    let sheet =
        |v: &str| format!("@supports (border-image-source: {v}) {{ div {{ color: red }} }}");
    let mut d = Document::new();
    let root = d.root();
    let div = d.create_element("div", vec![]);
    d.append_child(root, div).unwrap();
    let red = Color {
        r: 255,
        g: 0,
        b: 0,
        a: 255,
    };
    let color = |v: &str| {
        let s = parse_stylesheet(&sheet(v), Origin::Author);
        compute_styles(&d, &[&s]).get(div).unwrap().color
    };
    assert_eq!(color(G), red);
    assert_eq!(color("url(a.png)"), red);
    assert_eq!(color("image-set('a.png' 1x)"), red);
}

#[test]
fn border_image_is_stored_out_of_line() {
    let initial = StyleGroup::<BorderImage>::default();
    assert_eq!(
        std::mem::size_of_val(&ComputedStyle::default().border_image),
        std::mem::size_of::<usize>()
    );
    // A style without `border-image` holds no allocation for it.
    assert!(StyleGroup::ptr_eq(
        &one("color: red").border_image,
        &initial
    ));
    assert!(StyleGroup::ptr_eq(&BorderImage::default().into(), &initial));
    // A set value is shared by clones and copied on write.
    let a = one("border-image: linear-gradient(red, blue) 10");
    assert!(!StyleGroup::ptr_eq(&a.border_image, &initial));
    let mut b = a.border_image.clone();
    assert!(StyleGroup::ptr_eq(&a.border_image, &b));
    b.fill = true;
    assert!(!a.border_image.fill);
    assert_ne!(a.border_image, b);
    // Writing to the initial value allocates a copy and leaves the initial value alone.
    let mut c = initial.clone();
    c.fill = true;
    assert!(c.fill && !initial.fill);
    assert_eq!(*initial, BorderImage::default());
}
