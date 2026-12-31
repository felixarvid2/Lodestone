//! `image-set()` and `-webkit-image-set()` in `background-image`, `content` and
//! `list-style-image` (CSS Images 4 §3.3).

use lode_css::*;
use lode_dom::{Attribute, Document, NodeId};

fn el(doc: &mut Document, parent: NodeId, name: &str, attrs: &[(&str, &str)]) -> NodeId {
    let a = attrs.iter().map(|(k, v)| Attribute::new(*k, *v)).collect();
    let n = doc.create_element(name, a);
    doc.append_child(parent, n).unwrap();
    n
}

fn viewport(dpr: f32) -> Viewport {
    Viewport {
        device_pixel_ratio: dpr,
        ..Viewport::default()
    }
}

fn style_with(css: &str, dpr: f32) -> (Document, NodeId, ComputedStyle) {
    let mut d = Document::new();
    let root = d.root();
    let html = el(&mut d, root, "html", &[]);
    let body = el(&mut d, html, "body", &[]);
    let div = el(&mut d, body, "div", &[("class", "a")]);
    let sheet = parse_stylesheet(css, Origin::Author);
    let styles = compute_styles_with_viewport(&d, &[&sheet], viewport(dpr));
    let s = styles.get(div).unwrap().clone();
    (d, div, s)
}

fn style(decl: &str, dpr: f32) -> ComputedStyle {
    style_with(&format!(".a{{{decl}}}"), dpr).2
}

fn value(s: &ComputedStyle, name: &str) -> String {
    computed_property_value(s, name, None).unwrap()
}

#[test]
fn background_picks_the_candidate_for_the_device_pixel_ratio() {
    let decl = "background-image: image-set(url(a.png) 1x, url(b.png) 2x)";
    let s = style(decl, 1.0);
    assert_eq!(s.background_urls, vec![Some("a.png".into())]);
    assert_eq!(s.background_layers[0].image_density, 1.0);
    assert_eq!(
        value(&s, "background-image"),
        "image-set(url(\"a.png\") 1x, url(\"b.png\") 2x)"
    );
    let s = style(decl, 2.0);
    assert_eq!(s.background_urls, vec![Some("b.png".into())]);
    assert_eq!(s.background_layers[0].image_density, 2.0);
    // A ratio between candidates picks the smallest at least the ratio.
    assert_eq!(style(decl, 1.5).background_urls, vec![Some("b.png".into())]);
    // Above every candidate the largest is used.
    assert_eq!(style(decl, 3.0).background_urls, vec![Some("b.png".into())]);
}

#[test]
fn defaults_units_types_and_webkit_prefix() {
    // A missing resolution is 1x; bare strings are URLs; 192dpi is 2x.
    let s = style(
        "background-image: image-set(\"a.png\", url(b.png) 192dpi)",
        2.0,
    );
    assert_eq!(s.background_urls, vec![Some("b.png".into())]);
    assert_eq!(s.background_layers[0].image_density, 2.0);
    // Units are serialized in dppx (`x`).
    assert_eq!(
        value(&s, "background-image"),
        "image-set(url(\"a.png\") 1x, url(\"b.png\") 2x)"
    );
    // Unsupported types are skipped; supported ones (with parameters) are kept.
    let s = style(
        "background-image: image-set(url(a.png) 1x type(\"image/avif\"), \
         url(b.png) 2x type(\"IMAGE/PNG; charset=x\"))",
        1.0,
    );
    assert_eq!(s.background_urls, vec![Some("b.png".into())]);
    assert_eq!(
        value(&s, "background-image"),
        "image-set(url(\"a.png\") 1x type(\"image/avif\"), \
         url(\"b.png\") 2x type(\"IMAGE/PNG; charset=x\"))"
    );
    // All candidates with unsupported types: nothing is chosen, but the value is kept.
    let s = style(
        "background-image: image-set(url(a.png) 1x type(\"image/avif\"))",
        1.0,
    );
    assert_eq!(s.background_urls, vec![None]);
    assert_eq!(
        value(&s, "background-image"),
        "image-set(url(\"a.png\") 1x type(\"image/avif\"))"
    );
    // The prefixed function is the same value.
    for name in ["image-set", "-webkit-image-set"] {
        let s = style(
            &format!("background-image: {name}(url(a.png) 1x, url(b.png) 2x)"),
            2.0,
        );
        assert_eq!(s.background_urls, vec![Some("b.png".into())], "{name}");
        assert_eq!(
            value(&s, "background-image"),
            "image-set(url(\"a.png\") 1x, url(\"b.png\") 2x)",
            "{name}"
        );
    }
}

#[test]
fn background_layers_and_shorthand_take_image_set() {
    let s = style(
        "background: image-set(url(a.png) 1x, url(b.png) 2x) no-repeat 10px 20px / 30px 40px, red",
        2.0,
    );
    assert_eq!(s.background_urls, vec![Some("b.png".into()), None]);
    assert_eq!(s.background_layers.len(), 2);
    assert_eq!(s.background_layers[0].image_density, 2.0);
    assert_eq!(
        s.background_layers[0].repeat.x,
        BackgroundRepeatStyle::NoRepeat
    );
    assert_eq!(
        value(&s, "background-image"),
        "image-set(url(\"a.png\") 1x, url(\"b.png\") 2x), none"
    );
    // Same resolution: the first wins; later duplicates are ignored.
    let s = style(
        "background-image: image-set(url(a.png) 1x, url(b.png) 1x, url(c.png) 2x)",
        1.0,
    );
    assert_eq!(s.background_urls, vec![Some("a.png".into())]);
    // Inherited through `inherit`.
    let mut d = Document::new();
    let root = d.root();
    let html = el(&mut d, root, "html", &[]);
    let body = el(&mut d, html, "body", &[]);
    let a = el(&mut d, body, "div", &[("id", "a")]);
    let b = el(&mut d, a, "div", &[("id", "b")]);
    let sheet = parse_stylesheet(
        "#a{background:image-set(url(a.png) 1x,url(b.png) 2x) no-repeat}\
         #b{background-image:inherit}",
        Origin::Author,
    );
    let styles = compute_styles_with_viewport(&d, &[&sheet], viewport(2.0));
    assert_eq!(
        styles.get(a).unwrap().background_urls,
        vec![Some("b.png".into())]
    );
    assert_eq!(
        styles.get(b).unwrap().background_urls,
        vec![Some("b.png".into())]
    );
    assert_eq!(
        styles.get(b).unwrap().background_layers[0].image_density,
        2.0
    );
}

#[test]
fn content_and_list_style_image_take_image_set() {
    let css = "p::before{content:image-set(url(a.png) 1x, url(b.png) 2x)}";
    let mut d = Document::new();
    let root = d.root();
    let html = el(&mut d, root, "html", &[]);
    let body = el(&mut d, html, "body", &[]);
    let p = el(&mut d, body, "p", &[]);
    let sheet = parse_stylesheet(css, Origin::Author);
    for (dpr, url, density) in [(1.0, "a.png", 1.0), (2.0, "b.png", 2.0)] {
        let styles = compute_styles_with_viewport(&d, &[&sheet], viewport(dpr));
        let s = styles.pseudo(p, PseudoElement::Before).unwrap();
        assert_eq!(s.content_image().map(AsRef::as_ref), Some(url));
        assert_eq!(s.content_image_density(), density);
        assert_eq!(
            computed_property_value(s, "content", None).unwrap(),
            "image-set(url(\"a.png\") 1x, url(\"b.png\") 2x)"
        );
    }
    // `list-style-image` and the `list-style` shorthand.
    for decl in [
        "list-style-image: image-set(url(a.png) 1x, url(b.png) 2x)",
        "list-style: inside image-set(url(a.png) 1x, url(b.png) 2x)",
        "list-style-image: -webkit-image-set(url(a.png) 1x, url(b.png) 2x)",
    ] {
        let s = style(decl, 2.0);
        assert_eq!(s.list_style_image.as_deref(), Some("b.png"), "{decl}");
        assert_eq!(
            value(&s, "list-style-image"),
            "image-set(url(\"a.png\") 1x, url(\"b.png\") 2x)",
            "{decl}"
        );
    }
    // `list-style-image` is inherited with its serialization.
    let mut d = Document::new();
    let root = d.root();
    let html = el(&mut d, root, "html", &[]);
    let body = el(&mut d, html, "body", &[]);
    let a = el(&mut d, body, "ul", &[("id", "a")]);
    let b = el(&mut d, a, "li", &[("id", "b")]);
    let sheet = parse_stylesheet(
        "#a{list-style-image:image-set(url(a.png) 1x,url(b.png) 2x)}\
         #b{list-style-image:inherit}",
        Origin::Author,
    );
    let styles = compute_styles_with_viewport(&d, &[&sheet], viewport(2.0));
    assert_eq!(
        styles.get(b).unwrap().list_style_image.as_deref(),
        Some("b.png")
    );
    assert_eq!(
        computed_property_value(styles.get(b).unwrap(), "list-style-image", None).unwrap(),
        "image-set(url(\"a.png\") 1x, url(\"b.png\") 2x)"
    );
}

#[test]
fn resolution_math_functions_are_range_checked() {
    let s = style("background-image: image-set(url(a.png) calc(1x * 2))", 2.0);
    assert_eq!(s.background_urls, vec![Some("a.png".into())]);
    assert_eq!(s.background_layers[0].image_density, 2.0);
    assert_eq!(
        value(&s, "background-image"),
        "image-set(url(\"a.png\") 2x)"
    );
    let s = style(
        "background-image: image-set(url(a.png) calc(192dpi / 2))",
        1.0,
    );
    assert_eq!(s.background_layers[0].image_density, 1.0);
    let s = style("background-image: image-set(url(a.png) min(2x, 3x))", 1.0);
    assert_eq!(s.background_layers[0].image_density, 2.0);
    // A non-positive, non-finite or ill-typed resolution makes the declaration invalid, never
    // a made-up 1x.
    for bad in [
        "calc(1x - 1x)",
        "calc(1x / 0)",
        "calc(0x / 0)",
        "calc(-1x * 2)",
        "calc(1x + 1deg)",
        "calc(1x + 1px)",
        "calc(1x * 1x)",
        "calc(1x",
        "calc(1x +)",
        "calc(1x) calc(2x)",
    ] {
        let decl = format!(
            "background-image: image-set(url(prev.png) 1x); background-image: image-set(url(a.png) {bad})"
        );
        let s = style(&decl, 1.0);
        assert_eq!(s.background_urls, vec![Some("prev.png".into())], "{bad}");
    }
    // Deeply nested math in a resolution is bounded and rejected.
    let deep = format!(
        "image-set(url(prev.png) 1x); background-image: image-set(url(a.png) {}1x{})",
        "calc(".repeat(5_000),
        ")".repeat(5_000)
    );
    let s = style(&format!("background-image: {deep}"), 1.0);
    assert_eq!(s.background_urls, vec![Some("prev.png".into())]);
}

#[test]
fn invalid_image_sets_are_dropped() {
    let many: String = (0..65)
        .map(|i| format!("url(u{i}.png) {}x", i + 1))
        .collect::<Vec<_>>()
        .join(", ");
    let bad = [
        "image-set()".to_owned(),
        "image-set(none 1x)".to_owned(),
        "image-set(1x)".to_owned(),
        "image-set(url(a.png) 0x)".to_owned(),
        "image-set(url(a.png) -1x)".to_owned(),
        "image-set(url(a.png) 2)".to_owned(),
        "image-set(url(a.png) 2foo)".to_owned(),
        "image-set(url(a.png) 1x 2x)".to_owned(),
        "image-set(url(a.png) 1x,)".to_owned(),
        "image-set(url(a.png) type())".to_owned(),
        "image-set(url(a.png) type(image/png))".to_owned(),
        "image-set(url(a.png) type(\"image/png\" \"x\"))".to_owned(),
        "image-set(url(a.png) type(\"image/avif\") type(\"image/png\"))".to_owned(),
        "image-set(linear-gradient(red, blue) 1x)".to_owned(),
        "image-set(url(a.png) 1x, url(b.png) 2x) url(c.png)".to_owned(),
        "image-set(url(a.png) 1x unclosed".to_owned(),
        format!("image-set({many})"),
    ];
    for decl in bad {
        let s = style(
            &format!("background-image: image-set(url(prev.png) 1x); background-image: {decl}"),
            1.0,
        );
        assert_eq!(s.background_urls, vec![Some("prev.png".into())], "{decl}");
        let s = style(
            &format!("list-style-image: image-set(url(prev.png) 1x); list-style-image: {decl}"),
            1.0,
        );
        assert_eq!(s.list_style_image.as_deref(), Some("prev.png"), "{decl}");
        let s = style(&format!("color: red; {decl}"), 1.0);
        assert_eq!(s.color, Color::rgb(255, 0, 0), "{decl}");
    }
    // Content: an invalid image-set is dropped.
    let mut d = Document::new();
    let root = d.root();
    let html = el(&mut d, root, "html", &[]);
    let body = el(&mut d, html, "body", &[]);
    let p = el(&mut d, body, "p", &[]);
    let sheet = parse_stylesheet(
        "p::before{content:image-set(url(prev.png) 1x);content:image-set(none 1x)}",
        Origin::Author,
    );
    let styles = compute_styles(&d, &[&sheet]);
    let s = styles.pseudo(p, PseudoElement::Before).unwrap();
    assert_eq!(s.content_image().map(AsRef::as_ref), Some("prev.png"));
    // Exactly 64 candidates are accepted.
    let sixty_four: String = (0..64)
        .map(|i| format!("url(u{i}.png) {}x", i + 1))
        .collect::<Vec<_>>()
        .join(", ");
    let s = style(&format!("background-image: image-set({sixty_four})"), 1.0);
    assert_eq!(s.background_urls, vec![Some("u0.png".into())]);
}

#[test]
fn urls_resolve_against_the_sheet_base() {
    let mut d = Document::new();
    let root = d.root();
    let html = el(&mut d, root, "html", &[]);
    let body = el(&mut d, html, "body", &[]);
    let div = el(&mut d, body, "div", &[("class", "a")]);
    let p = el(&mut d, body, "p", &[]);
    let css = ".a{background-image:image-set(\"img/a.png\" 1x, url(img/b.png) 2x);\
               list-style-image:image-set(\"img/l.png\" 1x);}\
               p::before{content:image-set(\"img/c.png\" 1x, \"img/d.png\" 2x)}";
    let base = url::Url::parse("http://x.test/css/s.css").unwrap();
    let sheet = parse_stylesheet_with_base(css, Origin::Author, &[], Some(&base));
    let styles = compute_styles_with_viewport(&d, &[&sheet], viewport(2.0));
    let s = styles.get(div).unwrap();
    assert_eq!(
        s.background_urls,
        vec![Some("http://x.test/css/img/b.png".into())]
    );
    assert_eq!(
        s.list_style_image.as_deref(),
        Some("http://x.test/css/img/l.png")
    );
    let ps = styles.pseudo(p, PseudoElement::Before).unwrap();
    assert_eq!(
        ps.content_image().map(AsRef::as_ref),
        Some("http://x.test/css/img/d.png")
    );
    // `type()` strings are not URLs and stay as written.
    let sheet = parse_stylesheet_with_base(
        ".a{background-image:image-set(\"img/a.png\" 1x type(\"image/png\"))}",
        Origin::Author,
        &[],
        Some(&base),
    );
    let styles = compute_styles(&d, &[&sheet]);
    assert_eq!(
        computed_property_value(styles.get(div).unwrap(), "background-image", None).unwrap(),
        "image-set(url(\"http://x.test/css/img/a.png\") 1x type(\"image/png\"))"
    );
}

#[test]
fn mask_and_border_layers_select_the_same_density_as_backgrounds() {
    let set = "image-set('skip' 2x type('image/unknown'),url(low) 1x,'high' 2x)";
    for (dpr, want) in [(1., "low"), (1.5, "high"), (3., "high")] {
        let s = style(
            &format!("mask:{set} no-repeat;mask-border:{set} 12 fill;border-image:{set} 5 round"),
            dpr,
        );
        assert_eq!(s.mask[0].url.as_deref(), Some(want));
        assert_eq!(s.mask_border.source_url.as_deref(), Some(want));
        assert_eq!(s.border_image.source_url.as_deref(), Some(want));
        for property in ["mask-image", "mask-border-source", "border-image-source"] {
            let css = value(&s, property);
            assert!(
                css.contains("image-set(") && css.contains("low") && css.contains("high"),
                "{css}"
            );
        }
    }
    let s = style(
        "mask-image:image-set('skip' type('image/unknown'));border-image-source:-webkit-image-set('one' 1x)",
        2.,
    );
    assert_eq!(s.mask.len(), 1);
    assert!(s.mask[0].url.is_none());
    assert_eq!(s.border_image.source_url.as_deref(), Some("one"));
}
