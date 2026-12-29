//! Typed `attr()` outside `content`, through the public API: the attribute types, fallbacks,
//! substitution inside `calc()` and `var()`, invalid values, the URL-security taint, attribute
//! changes (incremental restyle included) and the caps.

use lode_css::*;
use lode_dom::{Attribute, Document, NodeId};

const RED: Color = Color {
    r: 255,
    g: 0,
    b: 0,
    a: 255,
};
const BLUE: Color = Color {
    r: 0,
    g: 0,
    b: 255,
    a: 255,
};

fn el(doc: &mut Document, parent: NodeId, name: &str, attrs: &[(&str, &str)]) -> NodeId {
    let a = attrs.iter().map(|(k, v)| Attribute::new(*k, *v)).collect();
    let n = doc.create_element(name, a);
    doc.append_child(parent, n).unwrap();
    n
}

/// `html > body > div` with `attrs`, the `div` carrying `style = decl`.
fn styled(attrs: &[(&str, &str)], decl: &str, css: &str) -> ComputedStyle {
    let mut d = Document::new();
    let root = d.root();
    let html = el(&mut d, root, "html", &[]);
    let body = el(&mut d, html, "body", &[]);
    let mut all: Vec<(&str, &str)> = attrs.to_vec();
    if !decl.is_empty() {
        all.push(("style", decl));
    }
    let div = el(&mut d, body, "div", &all);
    let sheet = parse_stylesheet(css, Origin::Author);
    let sheets: Vec<&Stylesheet> = vec![&sheet];
    let st = compute_styles_with_environment(
        &d,
        &sheets,
        Viewport::default(),
        &ContainerSizes::new(),
        &NoFontMetrics,
        &Overrides::default(),
        &Environment::default(),
    );
    st.get(div).unwrap().clone()
}

fn px(attrs: &[(&str, &str)], decl: &str) -> f32 {
    match styled(attrs, decl, "").width {
        LengthPercentageAuto::Px(v) => v,
        other => panic!("{decl}: expected px, got {other:?}"),
    }
}

fn bg_url(s: &ComputedStyle) -> Option<String> {
    s.background_urls
        .iter()
        .flatten()
        .next()
        .map(|u| u.to_string())
}

fn content_text(s: &ComputedStyle) -> Option<String> {
    match s.content.as_deref() {
        Some([ContentItem::Text(t)]) => Some(t.to_string()),
        _ => None,
    }
}

// ---------- types ----------

#[test]
fn dimension_units_and_numbers() {
    assert_eq!(px(&[("w", "40")], "width: attr(w px)"), 40.0);
    // The unit is kept as a token, so it resolves in the property's own context.
    assert_eq!(
        px(&[("w", "2")], "font-size: 20px; width: attr(w em)"),
        40.0
    );
    assert_eq!(
        styled(&[("w", "50")], "width: attr(w %)", "").width,
        LengthPercentageAuto::Percent(50.0)
    );
    assert_eq!(
        px(&[("w", " 12 ")], "width: attr(w PX)"),
        12.0,
        "unit and whitespace"
    );
    assert_eq!(
        px(&[("W", "13")], "width: attr(w px)"),
        13.0,
        "attribute names match ASCII case-insensitively"
    );
    assert_eq!(
        px(&[("w", "21")], "width: calc(attr(w px) * 2)"),
        42.0,
        "inside calc()"
    );
    // `number` and `type(<integer>)` / `type(<number>)`.
    assert_eq!(
        styled(&[("o", "0.5")], "opacity: attr(o number)", "").opacity,
        0.5
    );
    assert_eq!(
        styled(&[("o", " 0.25 ")], "opacity: attr(o type(<number>))", "").opacity,
        0.25
    );
    // A number with a unit fails `number`.
    assert_eq!(px(&[("w", "12px")], "width: attr(w px, 7px)"), 7.0);
    // An unknown unit fails: the fallback applies.
    assert_eq!(px(&[("w", "12")], "width: attr(w bogus, 5px)"), 5.0);
    // Without a fallback an invalid value is invalid at computed-value time (`unset`).
    assert_eq!(
        styled(&[("w", "12px")], "width: attr(w px)", "").width,
        LengthPercentageAuto::Auto
    );
}

#[test]
fn string_types_and_empty_attribute() {
    // Untyped `attr(name)` is a CSS string; missing attribute gives an empty string.
    let s = styled(&[("s", "hello")], "--s: attr(s); content: var(--s)", "");
    assert_eq!(content_text(&s).as_deref(), Some("hello"));
    let s = styled(&[], "--s: attr(missing); content: var(--s)", "");
    assert_eq!(content_text(&s).as_deref(), Some(""));
    // `raw-string` is the same literal string; missing attribute with no fallback is invalid.
    let s = styled(
        &[("s", "a b")],
        "--s: attr(s raw-string); content: var(--s)",
        "",
    );
    assert_eq!(content_text(&s).as_deref(), Some("a b"));
    let s = styled(
        &[],
        "--s: attr(missing raw-string); width: var(--s, 9px)",
        "",
    );
    assert_eq!(s.width, LengthPercentageAuto::Px(9.0));
    // A raw string is not a length.
    assert_eq!(
        styled(&[("w", "40")], "width: attr(w)", "").width,
        LengthPercentageAuto::Auto
    );
    // `type(<string>)` parses the attribute value as a CSS string (the text needs quotes).
    let s = styled(
        &[("s", "\"plain\"")],
        "--s: attr(s type(<string>), \"fallback\"); content: var(--s)",
        "",
    );
    assert_eq!(content_text(&s).as_deref(), Some("plain"));
    let s = styled(
        &[("s", "plain")],
        "--s: attr(s type(<string>), \"fallback\"); content: var(--s)",
        "",
    );
    assert_eq!(content_text(&s).as_deref(), Some("fallback"));
}

#[test]
fn typed_colors_lengths_and_fallbacks() {
    let c = |decl: &str, attrs: &[(&str, &str)]| styled(attrs, decl, "").color;
    assert_eq!(c("color: attr(c type(<color>))", &[("c", "red")]), RED);
    assert_eq!(
        c("color: attr(c type(<color>))", &[("c", "rgb(1, 2, 3)")]),
        Color {
            r: 1,
            g: 2,
            b: 3,
            a: 255
        }
    );
    assert_eq!(
        c("color: attr(c type(<color>), #0000ff)", &[("c", "nope")]),
        BLUE,
        "a value that fails the type uses the fallback"
    );
    assert!(c("color: attr(c type(<color>))", &[]).a == 255);
    // Fallbacks are declaration values: keywords, var(), env() and nested attr() work.
    assert_eq!(
        px(&[("b", "8")], "width: calc(attr(a px, attr(b px, 5px)))"),
        8.0
    );
    assert_eq!(px(&[], "width: attr(a px, attr(b px, 5px))"), 5.0);
    assert_eq!(px(&[], "--d: 15px; width: attr(a px, var(--d))"), 15.0);
    // attr() inside var() and var() inside attr()'s type(*) value.
    assert_eq!(px(&[("w", "9")], "--w: attr(w px); width: var(--w)"), 9.0);
    assert_eq!(
        px(
            &[("v", "10px")],
            "--v: attr(v type(*)); width: calc(var(--v) + 1px)"
        ),
        11.0
    );
    // `type(<length> | <percentage>)` takes the matching alternative.
    assert_eq!(
        styled(
            &[("w", "25%")],
            "width: attr(w type(<length> | <percentage>))",
            ""
        )
        .width,
        LengthPercentageAuto::Percent(25.0)
    );
    assert_eq!(
        px(
            &[("w", "10px")],
            "width: attr(w type(<length> | <percentage>))"
        ),
        10.0
    );
    assert_eq!(
        styled(
            &[("w", "auto")],
            "width: attr(w type(<length> | <percentage>))",
            ""
        )
        .width,
        LengthPercentageAuto::Auto
    );
}

#[test]
fn registered_properties_and_supports() {
    // A registered property whose declared value is an attr().
    let css = "@property --n { syntax: \"<number>\"; inherits: true; initial-value: 0 }\
               div { --n: attr(n type(<number>)); opacity: var(--n) }";
    assert_eq!(styled(&[("n", "0.5")], "", css).opacity, 0.5);
    assert_eq!(
        styled(&[("n", "bad")], "", css).opacity,
        0.0,
        "invalid value takes the initial value"
    );
    // `@supports` accepts a typed attr() on a known property and rejects malformed ones.
    let css = "@supports (width: attr(w px)) { div { width: 22px } }\
               @supports (width: attr(w px y)) { div { width: 33px } }";
    assert_eq!(styled(&[], "", css).width, LengthPercentageAuto::Px(22.0));
}

// ---------- the URL-security rule ----------

#[test]
fn attr_never_becomes_a_url() {
    // `url(attr(x))` is a bad URL token: the declaration is invalid.
    assert_eq!(
        bg_url(&styled(
            &[("u", "secret.png")],
            "background-image: url(attr(u))",
            ""
        )),
        None
    );
    // `image(attr(x))` is invalid at computed-value time (image() is not supported, and a
    // string is not an image).
    assert_eq!(
        bg_url(&styled(
            &[("u", "secret.png")],
            "background-image: image(attr(u))",
            ""
        )),
        None
    );
    // Tainted strings inside URL-taking functions are invalid at computed-value time.
    assert_eq!(
        bg_url(&styled(
            &[("u", "secret.png")],
            "background-image: image-set(attr(u) 1x)",
            ""
        )),
        None
    );
    assert_eq!(
        bg_url(&styled(
            &[("s", "secret.png")],
            "--s: attr(s); background-image: image-set(var(--s) 1x)",
            ""
        )),
        None
    );
    // A URL produced directly by `type(*)` (a URL token or a URL-taking function) is invalid.
    assert_eq!(
        bg_url(&styled(
            &[("u", "url(secret.png)")],
            "background-image: attr(u type(*))",
            ""
        )),
        None
    );
    assert_eq!(
        bg_url(&styled(
            &[("u", "image-set(\"secret.png\" 1x)")],
            "--u: attr(u type(*)); background-image: var(--u)",
            ""
        )),
        None
    );
    // Taint follows inherited custom properties.
    let mut d = Document::new();
    let root = d.root();
    let html = el(&mut d, root, "html", &[]);
    let body = el(
        &mut d,
        html,
        "body",
        &[("style", "--s: attr(s)"), ("s", "secret.png")],
    );
    let child = el(
        &mut d,
        body,
        "div",
        &[("style", "background-image: image-set(var(--s) 1x)")],
    );
    let sheet = parse_stylesheet("", Origin::Author);
    let sheets: Vec<&Stylesheet> = vec![&sheet];
    let st = compute_styles(&d, &sheets);
    assert_eq!(bg_url(st.get(child).unwrap()), None);

    // The same constructs with a literal URL are fine, even beside an attr() colour: the taint
    // is positional, not per declaration.
    assert_eq!(
        bg_url(&styled(
            &[("c", "red")],
            "background: url(\"ok.png\") attr(c type(<color>))",
            ""
        )),
        Some("ok.png".to_string())
    );
    assert_eq!(
        styled(
            &[("c", "red")],
            "background-color: attr(c type(<color>))",
            ""
        )
        .background_color,
        RED
    );
    // A tainted non-URL value stays usable where no URL is involved.
    assert_eq!(px(&[("w", "31")], "width: attr(w px)"), 31.0);
}

// ---------- `content` keeps its own handling ----------

#[test]
fn content_keeps_untyped_attr() {
    let mut d = Document::new();
    let root = d.root();
    let html = el(&mut d, root, "html", &[]);
    let body = el(&mut d, html, "body", &[]);
    let div = el(&mut d, body, "div", &[("data-x", "'hi'")]);
    let sheet = parse_stylesheet(
        "div::before { content: attr(data-x) } div::after { content: attr(data-x type(<string>)) }",
        Origin::Author,
    );
    let sheets: Vec<&Stylesheet> = vec![&sheet];
    let st = compute_styles(&d, &sheets);
    let before = st.pseudo(div, PseudoElement::Before).unwrap();
    assert!(matches!(
        before.content.as_deref(),
        Some([ContentItem::Attr(n)]) if &**n == "data-x"
    ));
    let after = st.pseudo(div, PseudoElement::After).unwrap();
    assert_eq!(content_text(after).as_deref(), Some("hi"));
}

// ---------- attribute changes ----------

#[test]
fn attribute_change_restyles_the_element() {
    let mut d = Document::new();
    let root = d.root();
    let html = el(&mut d, root, "html", &[]);
    let body = el(&mut d, html, "body", &[]);
    let a = el(&mut d, body, "div", &[("data-w", "10")]);
    // Two siblings under the same rule must not share a style: the attributes differ.
    let b = el(&mut d, body, "div", &[("data-w", "20")]);
    let sheet = parse_stylesheet("div { width: attr(data-w px) }", Origin::Author);
    let sheets: Vec<&Stylesheet> = vec![&sheet];
    let vp = Viewport::default();
    let mut styled = compute_styles_with_environment(
        &d,
        &sheets,
        vp,
        &ContainerSizes::new(),
        &NoFontMetrics,
        &Overrides::default(),
        &Environment::default(),
    );
    assert_eq!(styled.get(a).unwrap().width, LengthPercentageAuto::Px(10.0));
    assert_eq!(styled.get(b).unwrap().width, LengthPercentageAuto::Px(20.0));

    // An attribute change restyles the element incrementally (no `[data-w]` selector).
    assert!(d.set_attribute(a, "data-w", "60"));
    let roots = [DirtyRoot::new(a).attr("data-w")];
    let out = restyle_animated_with_environment(
        &d,
        &sheets,
        vp,
        &mut styled,
        &roots,
        &NoFontMetrics,
        &Overrides::default(),
        &Environment::default(),
    )
    .unwrap();
    assert!(out.changes.iter().any(|(n, _)| *n == a), "{out:?}");
    assert_eq!(styled.get(a).unwrap().width, LengthPercentageAuto::Px(60.0));
    assert_eq!(styled.get(b).unwrap().width, LengthPercentageAuto::Px(20.0));

    // Removing the attribute takes the `unset` value.
    assert!(d.remove_attribute(a, "data-w"));
    let roots = [DirtyRoot::new(a).attr("data-w")];
    restyle_animated_with_environment(
        &d,
        &sheets,
        vp,
        &mut styled,
        &roots,
        &NoFontMetrics,
        &Overrides::default(),
        &Environment::default(),
    )
    .unwrap();
    assert_eq!(styled.get(a).unwrap().width, LengthPercentageAuto::Auto);
    assert!(styled.same_styles(&compute_styles(&d, &sheets), &d));
}

// ---------- caps and adversarial input ----------

#[test]
fn nesting_depth_cap() {
    let ok = "width: ".to_string() + &"attr(a px, ".repeat(32) + "5px" + &")".repeat(32);
    assert_eq!(px(&[], &ok), 5.0);
    let deep = "width: ".to_string() + &"attr(a px, ".repeat(33) + "5px" + &")".repeat(33);
    assert_eq!(styled(&[], &deep, "").width, LengthPercentageAuto::Auto);
    // The cap is shared with `var()` and `env()`.
    let mixed =
        "width: ".to_string() + &"attr(a px, var(--x, ".repeat(17) + "5px" + &"))".repeat(17);
    assert_eq!(styled(&[], &mixed, "").width, LengthPercentageAuto::Auto);
}

#[test]
fn adversarial_input_is_bounded() {
    // A very long attribute value fails the type parse: the fallback applies.
    let long = "1".repeat(100_000);
    assert_eq!(px(&[("w", &long)], "width: attr(w px, 4px)"), 4.0);
    assert_eq!(
        styled(&[("w", &long)], "width: attr(w px)", "").width,
        LengthPercentageAuto::Auto
    );
    let s = styled(&[("s", &long)], "--s: attr(s); width: var(--s, 3px)", "");
    assert_eq!(s.width, LengthPercentageAuto::Px(3.0));
    // Deeply nested `type(*)` text does not overflow or hang the validation; the value is
    // substituted as tokens and then fails the property grammar (`unset`, not the var()
    // fallback: the custom property itself is valid).
    let deep = "(".repeat(3000) + &")".repeat(3000);
    assert_eq!(
        styled(
            &[("v", &deep)],
            "--v: attr(v type(*)); width: var(--v, 6px)",
            ""
        )
        .width,
        LengthPercentageAuto::Auto
    );
    // Many attr() calls in one value are capped by the substitution token cap or budget.
    let many = "width: calc(".to_string() + &"attr(w px) + ".repeat(2000) + "1px)";
    match styled(&[("w", "1")], &many, "").width {
        LengthPercentageAuto::Px(v) => assert!(v.is_finite()),
        LengthPercentageAuto::Auto => {}
        other => panic!("{other:?}"),
    }
}

// ---------- namespace prefixes ----------

#[test]
fn namespaced_attribute_names() {
    let mut d = Document::new();
    let root = d.root();
    let html = el(&mut d, root, "html", &[]);
    let body = el(&mut d, html, "body", &[]);
    let attrs = vec![
        Attribute::new("data-w", "11"),
        Attribute::adjusted(Some("xmlns"), "p", "urn:p"),
        Attribute::adjusted(Some("xmlns"), "q", "urn:q"),
        Attribute::adjusted(Some("p"), "data-w", "22"),
        Attribute::adjusted(Some("q"), "data-w", "33"),
        Attribute::adjusted(Some("xlink"), "data-w", "44"),
        {
            let mut a = Attribute::adjusted(Some("z"), "data-w", "55");
            a.namespace = Some("urn:z".into());
            a
        },
    ];
    let div = d.create_element("div", attrs);
    d.append_child(body, div).unwrap();
    let only_ns = d.create_element(
        "div",
        vec![
            Attribute::adjusted(Some("xmlns"), "p", "urn:p"),
            Attribute::adjusted(Some("p"), "data-w", "66"),
        ],
    );
    d.append_child(body, only_ns).unwrap();
    // An XML element inherits its prefix declarations from ancestors.
    let xml_root = d.create_element_in(
        "div",
        lode_dom::Namespace::Xml,
        vec![Attribute::adjusted(Some("xmlns"), "p", "urn:p")],
    );
    d.append_child(body, xml_root).unwrap();
    let xml_child = d.create_element_in(
        "div",
        lode_dom::Namespace::Xml,
        vec![Attribute::adjusted(Some("p"), "data-w", "77")],
    );
    d.append_child(xml_root, xml_child).unwrap();

    let width = |node: NodeId, css: &str| {
        let sheet = parse_stylesheet(css, Origin::Author);
        let sheets: Vec<&Stylesheet> = vec![&sheet];
        match compute_styles(&d, &sheets).get(node).unwrap().width {
            LengthPercentageAuto::Px(v) => Some(v),
            _ => None,
        }
    };
    let ns = |decl: &str, decl2: &str, value: &str| {
        format!("@namespace {decl}; {decl2} div {{ width: {value} }}")
    };
    // Prefixes resolve to the URI of the stylesheet's `@namespace`, not to the spelling of the
    // attribute's prefix, and attribute names match ASCII case-insensitively.
    assert_eq!(
        width(div, &ns("p \"urn:p\"", "", "attr(p|data-w px)")),
        Some(22.0)
    );
    assert_eq!(
        width(div, &ns("a \"urn:p\"", "", "attr(a|data-w px)")),
        Some(22.0)
    );
    assert_eq!(
        width(div, &ns("p \"urn:p\"", "", "attr(p|DATA-W px)")),
        Some(22.0)
    );
    assert_eq!(
        width(div, &ns("q \"urn:q\"", "", "attr(q|data-w px)")),
        Some(33.0)
    );
    assert_eq!(
        width(div, &ns("z \"urn:z\"", "", "attr(z|data-w px)")),
        Some(55.0)
    );
    assert_eq!(
        width(
            div,
            &ns(
                "xl \"http://www.w3.org/1999/xlink\"",
                "",
                "attr(xl|data-w px)"
            )
        ),
        Some(44.0)
    );
    assert_eq!(
        width(xml_child, &ns("p \"urn:p\"", "", "attr(p|data-w px)")),
        Some(77.0)
    );
    // The null namespace: bare and `|` forms ignore namespaced attributes; the default
    // namespace never applies to attributes.
    assert_eq!(
        width(div, &ns("d \"urn:d\"", "", "attr(|data-w px)")),
        Some(11.0)
    );
    assert_eq!(
        width(div, &ns("d \"urn:d\"", "", "attr(data-w px)")),
        Some(11.0)
    );
    assert_eq!(
        width(div, &ns("d \"urn:d\"", "", "attr(d|data-w px)")),
        None
    );
    // The wildcard matches any namespaced attribute, in attribute order; attributes in no
    // namespace are left to the bare and `|` forms.
    assert_eq!(
        width(div, &ns("p \"urn:p\"", "", "attr(*|data-w px)")),
        Some(22.0)
    );
    assert_eq!(
        width(only_ns, &ns("p \"urn:p\"", "", "attr(*|data-w px)")),
        Some(66.0)
    );
    assert_eq!(
        width(div, &ns("p \"urn:p\"", "", "attr(*|data-w px, 7px)")),
        Some(22.0)
    );
    // An undeclared prefix makes the attribute missing: the fallback applies, and without a
    // fallback the declaration is invalid at computed-value time.
    assert_eq!(
        width(div, &ns("p \"urn:p\"", "", "attr(nope|data-w px, 9px)")),
        Some(9.0)
    );
    assert_eq!(
        width(div, &ns("p \"urn:p\"", "", "attr(nope|data-w px)")),
        None
    );
    // Prefixes are case-sensitive.
    assert_eq!(
        width(div, &ns("P \"urn:p\"", "", "attr(p|data-w px, 8px)")),
        Some(8.0)
    );
    assert_eq!(
        width(div, &ns("P \"urn:p\"", "", "attr(P|data-w px)")),
        Some(22.0)
    );
    // `@supports` sees the same namespace map.
    let supported = parse_stylesheet(
        "@namespace p \"urn:p\"; @supports (width: attr(p|data-w px)) { div { width: 3px } }",
        Origin::Author,
    );
    let sheets: Vec<&Stylesheet> = vec![&supported];
    assert_eq!(
        compute_styles(&d, &sheets).get(div).unwrap().width,
        LengthPercentageAuto::Px(3.0)
    );
}

// ---------- `<url>` type ----------

#[test]
fn url_type_matches_and_keeps_the_taint_rule() {
    // A matching URL is accepted by the type but is tainted, so using it as a URL makes the
    // declaration invalid at computed-value time (`width: auto`), not the fallback.
    assert_eq!(
        styled(
            &[("u", "url(a.png)")],
            "width: attr(u type(<url>), 5px)",
            ""
        )
        .width,
        LengthPercentageAuto::Auto
    );
    assert_eq!(
        styled(
            &[("u", "url(\"a.png\")")],
            "width: attr(u type(<url>), 5px)",
            ""
        )
        .width,
        LengthPercentageAuto::Auto
    );
    // Values that do not parse as `<url>` take the fallback.
    assert_eq!(px(&[("u", "nope")], "width: attr(u type(<url>), 5px)"), 5.0);
    assert_eq!(
        px(
            &[("u", "url(a.png cross-origin)")],
            "width: attr(u type(<url>), 5px)"
        ),
        5.0
    );
    // Alternatives dispatch on the type: lengths are not tainted.
    assert_eq!(
        px(&[("u", "9px")], "width: attr(u type(<url> | <length>))"),
        9.0
    );
    assert_eq!(
        styled(
            &[("u", "url(a.png)")],
            "width: attr(u type(<url> | <length>))",
            ""
        )
        .width,
        LengthPercentageAuto::Auto
    );
    // A URL in the fallback comes from the stylesheet, so it is not tainted and stays as
    // written (the loader resolves it against the document base).
    assert_eq!(
        bg_url(&styled(
            &[],
            "background-image: attr(u type(<url>), url(\"ok.png\"))",
            ""
        )),
        Some("ok.png".to_string())
    );
    assert_eq!(
        bg_url(&styled(
            &[("u", "url(\"secret.png\")")],
            "background-image: attr(u type(<url>), url(\"ok.png\"))",
            ""
        )),
        None
    );
    // Taint also follows a custom property.
    assert_eq!(
        px(
            &[("u", "url(a.png)")],
            "--u: attr(u type(<url>)); width: var(--u, 7px)"
        ),
        7.0
    );
    // `<url>` list components use the same element parsing.
    assert_eq!(
        styled(
            &[("u", "url(a.png)")],
            "width: attr(u type(<url>+), 4px)",
            ""
        )
        .width,
        LengthPercentageAuto::Auto
    );
    assert_eq!(px(&[("u", "red")], "width: attr(u type(<url>+), 4px)"), 4.0);
    assert_eq!(
        styled(
            &[("u", "url(a.png)")],
            "width: attr(u type(<url>#), 4px)",
            ""
        )
        .width,
        LengthPercentageAuto::Auto
    );
    assert_eq!(px(&[("u", "red")], "width: attr(u type(<url>#), 4px)"), 4.0);
}
