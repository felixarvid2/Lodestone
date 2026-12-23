//! CSS Namespaces 3 `@namespace` and namespace prefixes in type and universal selectors:
//! parsing, resolution against HTML, SVG, MathML and inert XML elements, the default namespace
//! (including the subject compound of `:not()`/`:is()`/`:where()`), `@supports selector()`,
//! queries, `@scope`, `:has()`, caps and robustness.

use lode_css::*;
use lode_dom::{Attribute, Document, Namespace, NodeId};

fn el(d: &mut Document, parent: NodeId, name: &str, attrs: &[(&str, &str)]) -> NodeId {
    let a = attrs.iter().map(|(k, v)| Attribute::new(*k, *v)).collect();
    let n = d.create_element(name, a);
    d.append_child(parent, n).unwrap();
    n
}

fn el_in(
    d: &mut Document,
    parent: NodeId,
    ns: Namespace,
    name: &str,
    attrs: Vec<Attribute>,
) -> NodeId {
    let n = d.create_element_in(name, ns, attrs);
    d.append_child(parent, n).unwrap();
    n
}

fn width(d: &Document, css: &str, nodes: &[NodeId]) -> Vec<Option<f32>> {
    let sheet = parse_stylesheet(css, Origin::Author);
    let st = compute_styles(d, &[&sheet]);
    nodes
        .iter()
        .map(|&n| match st.get(n).map(|s| s.width.clone()) {
            Some(LengthPercentageAuto::Px(v)) => Some(v),
            _ => None,
        })
        .collect()
}

fn diags(css: &str) -> Vec<String> {
    parse_stylesheet(css, Origin::Author).diagnostics().to_vec()
}

fn rules(css: &str) -> usize {
    parse_stylesheet(css, Origin::Author).rule_count()
}

fn one(d: &Document, css: &str, node: NodeId) -> Option<f32> {
    width(d, css, &[node])[0]
}

/// html > body, plus one HTML `div`, an SVG `rect`, a MathML `mi` and an inert XML tree.
struct Nodes {
    doc: Document,
    body: NodeId,
    html_div: NodeId,
    svg_rect: NodeId,
    math_mi: NodeId,
    xml_root: NodeId,
    xml_item: NodeId,
    xml_widget: NodeId,
    xml_plain: NodeId,
    xml_detached: NodeId,
}

fn nodes() -> Nodes {
    let mut doc = Document::new();
    let root = doc.root();
    let html = el(&mut doc, root, "html", &[]);
    let body = el(&mut doc, html, "body", &[]);
    let html_div = el(&mut doc, body, "div", &[]);
    let svg_rect = el_in(&mut doc, body, Namespace::Svg, "rect", vec![]);
    let math_mi = el_in(&mut doc, body, Namespace::MathMl, "mi", vec![]);
    let xml_root = el_in(
        &mut doc,
        body,
        Namespace::Xml,
        "root",
        vec![
            Attribute::adjusted(Some("xmlns"), "x", "urn:x"),
            Attribute::new("xmlns", "urn:default"),
        ],
    );
    let xml_item = el_in(&mut doc, xml_root, Namespace::Xml, "x:Item", vec![]);
    let xml_widget = el_in(&mut doc, xml_root, Namespace::Xml, "widget", vec![]);
    let xml_plain = el_in(
        &mut doc,
        xml_root,
        Namespace::Xml,
        "plain",
        vec![Attribute::new("xmlns", "")],
    );
    let xml_detached = doc.create_element_in(
        "detached",
        Namespace::Xml,
        vec![Attribute::new("class", "alone")],
    );
    Nodes {
        doc,
        body,
        html_div,
        svg_rect,
        math_mi,
        xml_root,
        xml_item,
        xml_widget,
        xml_plain,
        xml_detached,
    }
}

const PX: fn(f32) -> Option<f32> = Some;

#[test]
fn at_namespace_forms_parse() {
    for css in [
        "@namespace url(http://www.w3.org/2000/svg);",
        "@namespace svg url(http://www.w3.org/2000/svg);",
        "@namespace svg url(\"http://www.w3.org/2000/svg\");",
        "@namespace svg url( \"http://www.w3.org/2000/svg\" );",
        "@namespace svg \"http://www.w3.org/2000/svg\";",
        "@namespace svg 'urn:x';",
        "@namespace url();",
        "@namespace \"\";",
        "@namespace x \"\";",
        "@namespace SVG url(a);",
        "@charset \"utf-8\"; @import \"a.css\"; @namespace svg url(b);",
        "@namespace a url(b); @namespace a url(c);",
        "@namespace url(a); @namespace url(b);",
    ] {
        assert!(diags(css).is_empty(), "{css}: {:?}", diags(css));
        assert_eq!(rules(&format!("{css} p {{ width: 1px }}")), 1, "{css}");
    }
}

#[test]
fn invalid_at_namespace_is_dropped() {
    for css in [
        "@namespace;",
        "@namespace ;",
        "@namespace svg;",
        "@namespace svg extra;",
        "@namespace svg url(a) url(b);",
        "@namespace url(a) extra;",
        "@namespace \"a\" \"b\";",
        "@namespace svg url(a b);",
        "@namespace svg { }",
        "@namespace svg url(\"a\";",
        "@namespace",
        "@namespace svg url(",
    ] {
        let d = diags(css);
        assert!(!d.is_empty(), "{css}: expected a diagnostic");
        assert!(d.iter().any(|m| m.contains("@namespace")), "{css}: {d:?}");
        // A broken declaration does not drop the following rule.
        assert!(rules(&format!("{css} p {{ width: 1px }}")) <= 1, "{css}");
    }
}

#[test]
fn at_namespace_placement_is_enforced() {
    // After a style rule it is ignored, so the prefix stays unknown.
    let css = "p { width: 1px } @namespace svg url(urn:x); svg|p { width: 2px }";
    assert!(diags(css).iter().any(|d| d.contains("@namespace")));
    assert_eq!(rules(css), 1);
    let css = "@namespace svg url(urn:x); p { width: 1px } @namespace html url(urn:x); html|p { width: 2px }";
    assert!(diags(css).iter().any(|d| d.contains("@namespace")));
    assert_eq!(rules(css), 1);
    // Inside `@media` it is ignored, not a rule of the block.
    let css = "@media screen { @namespace svg url(urn:x); p { width: 1px } }";
    assert!(diags(css).iter().any(|d| d.contains("@namespace")));
    assert_eq!(rules(css), 1);
    // An `@import` after `@namespace` is ignored, while one before is kept.
    let s = parse_stylesheet(
        "@import 'a.css'; @namespace svg url(urn:x); @import 'b.css'; p { width: 1px }",
        Origin::Author,
    );
    let hrefs: Vec<&str> = s.imports().iter().map(|i| i.href.as_str()).collect();
    assert_eq!(hrefs, ["a.css"]);
    assert!(s.diagnostics().iter().any(|d| d.contains("@import")));
    // A redeclaration or a later `@namespace` before rules is allowed.
    let css = "@namespace a url(1); @namespace b url(2); @namespace a url(3); p { width: 1px }";
    assert!(diags(css).is_empty(), "{:?}", diags(css));
}

#[test]
fn type_and_universal_prefixes_match_each_namespace() {
    let n = nodes();
    let css = "\
        @namespace svg \"http://www.w3.org/2000/svg\"; \
        @namespace math \"http://www.w3.org/1998/Math/MathML\"; \
        @namespace html \"http://www.w3.org/1999/xhtml\"; \
        @namespace xml \"urn:x\"; \
        @namespace def \"urn:default\"; \
        svg|rect { width: 11px } \
        math|mi { width: 12px } \
        html|div { width: 13px } \
        xml|Item { width: 14px } \
        def|widget { width: 15px }";
    assert!(diags(css).is_empty(), "{:?}", diags(css));
    assert_eq!(
        width(
            &n.doc,
            css,
            &[
                n.html_div,
                n.svg_rect,
                n.math_mi,
                n.xml_item,
                n.xml_widget,
                n.xml_plain
            ]
        ),
        [PX(13.0), PX(11.0), PX(12.0), PX(14.0), PX(15.0), None]
    );
    assert_eq!(one(&n.doc, "*|rect { width: 1px }", n.svg_rect), PX(1.0));
    assert_eq!(
        one(
            &n.doc,
            "@namespace svg \"http://www.w3.org/2000/svg\"; svg|* { width: 1px }",
            n.svg_rect
        ),
        PX(1.0)
    );
    assert_eq!(
        one(
            &n.doc,
            "@namespace svg \"http://www.w3.org/2000/svg\"; svg|* { width: 1px }",
            n.html_div
        ),
        None
    );
    assert_eq!(
        one(
            &n.doc,
            "@namespace html \"http://www.w3.org/1999/xhtml\"; html|* { width: 1px }",
            n.html_div
        ),
        PX(1.0)
    );
    assert_eq!(
        one(
            &n.doc,
            "@namespace html \"http://www.w3.org/1999/xhtml\"; html|* { width: 1px }",
            n.svg_rect
        ),
        None
    );
    assert_eq!(one(&n.doc, "|plain { width: 1px }", n.xml_plain), PX(1.0));
    assert_eq!(one(&n.doc, "|plain { width: 1px }", n.html_div), None);
    assert_eq!(one(&n.doc, "|* { width: 1px }", n.xml_plain), PX(1.0));
    assert_eq!(one(&n.doc, "|* { width: 1px }", n.xml_item), None);
    assert_eq!(one(&n.doc, "|* { width: 1px }", n.html_div), None);
    assert_eq!(one(&n.doc, "*|* { width: 1px }", n.xml_plain), PX(1.0));
    assert_eq!(one(&n.doc, "*|* { width: 1px }", n.html_div), PX(1.0));
    assert_eq!(one(&n.doc, "*|* { width: 1px }", n.svg_rect), PX(1.0));
    assert_eq!(
        one(
            &n.doc,
            "@namespace xml \"urn:x\"; xml|* { width: 1px }",
            n.xml_item
        ),
        PX(1.0)
    );
    assert_eq!(
        one(
            &n.doc,
            "@namespace xml \"urn:x\"; xml|* { width: 1px }",
            n.xml_widget
        ),
        None
    );
    assert_eq!(
        one(
            &n.doc,
            "@namespace xml \"urn:x\"; xml|Item { width: 1px }",
            n.xml_item
        ),
        PX(1.0)
    );
    // Inert XML element names are case-sensitive; HTML, SVG and MathML names fold ASCII case.
    assert_eq!(
        one(
            &n.doc,
            "@namespace x \"urn:x\"; x|item { width: 1px }",
            n.xml_item
        ),
        None
    );
    assert_eq!(
        one(
            &n.doc,
            "@namespace x \"urn:x\"; x|ITEM { width: 1px }",
            n.xml_item
        ),
        None
    );
    assert_eq!(one(&n.doc, "DIV { width: 1px }", n.html_div), PX(1.0));
    assert_eq!(one(&n.doc, "RECT { width: 1px }", n.svg_rect), PX(1.0));
    assert_eq!(one(&n.doc, "MI { width: 1px }", n.math_mi), PX(1.0));
}

#[test]
fn empty_namespace_and_namespace_redeclarations() {
    let n = nodes();
    let css = "@namespace \"\"; plain { width: 7px } * { height: 8px } .alone { margin-top: 9px }";
    assert_eq!(
        width(&n.doc, css, &[n.xml_plain, n.html_div, n.xml_detached]),
        [PX(7.0), None, None]
    );
    let css = "@namespace x \"\"; x|plain { width: 7px } x|* { height: 8px }";
    assert_eq!(
        width(&n.doc, css, &[n.xml_plain, n.html_div]),
        [PX(7.0), None]
    );
    // The later declaration of a prefix (or the default namespace) wins.
    let css = "@namespace x \"urn:default\"; @namespace x \"urn:x\"; x|Item { width: 9px }";
    assert_eq!(
        width(&n.doc, css, &[n.xml_item, n.xml_widget]),
        [PX(9.0), None]
    );
    let css = "@namespace x \"urn:x\"; @namespace x \"urn:default\"; x|widget { width: 9px }";
    assert_eq!(
        width(&n.doc, css, &[n.xml_item, n.xml_widget]),
        [None, PX(9.0)]
    );
    let css = "@namespace \"urn:x\"; @namespace \"urn:default\"; widget { width: 9px }";
    assert_eq!(
        width(&n.doc, css, &[n.xml_item, n.xml_widget]),
        [None, PX(9.0)]
    );
    // Prefixes are case-sensitive.
    let css = "@namespace X \"urn:x\"; x|Item { width: 9px }";
    assert!(
        diags(css)
            .iter()
            .any(|d| d.contains("unknown namespace prefix"))
    );
    assert_eq!(width(&n.doc, css, &[n.xml_item]), [None]);
}

#[test]
fn default_namespace_applies_to_all_compounds_except_logical_subjects() {
    let mut doc = Document::new();
    let root = doc.root();
    let html = el(&mut doc, root, "html", &[]);
    let body = el(&mut doc, html, "body", &[]);
    let svg_g = el_in(
        &mut doc,
        body,
        Namespace::Svg,
        "g",
        vec![Attribute::new("class", "container")],
    );
    let svg_text = el_in(
        &mut doc,
        svg_g,
        Namespace::Svg,
        "text",
        vec![Attribute::new("class", "a")],
    );
    let html_div = el(&mut doc, body, "div", &[("class", "a")]);
    let style = |css: &str| {
        let sheet = parse_stylesheet(css, Origin::Author);
        compute_styles(&doc, &[&sheet])
    };
    let css = "\
        @namespace url(http://www.w3.org/1999/xhtml); \
        *|*.a { width: 10px } \
        *|*:is(.container .a) { height: 20px } \
        *|*:not(.b) { margin-top: 40px } \
        *|*:where(.a) { margin-left: 50px }";
    assert!(diags(css).is_empty(), "{:?}", diags(css));
    let st = style(css);
    let s = |i: NodeId| st.get(i).unwrap();
    // The `.a` subject compound inside `:is()` is not constrained by the default namespace,
    // so `:is(.container .a)` could match; the non-subject `.container` is constrained to HTML,
    // so it cannot match the SVG `<g>` and the rule does not apply.
    assert_eq!(s(svg_text).width, LengthPercentageAuto::Px(10.0));
    assert_eq!(s(svg_text).height, LengthPercentageAuto::Auto);
    assert_eq!(s(html_div).width, LengthPercentageAuto::Px(10.0));
    // With an explicit universal selector on `.container`, the argument matches.
    let css2 =
        "@namespace url(http://www.w3.org/1999/xhtml); *|*:is(*|*.container .a) { height: 30px }";
    let st2 = style(css2);
    assert_eq!(
        st2.get(svg_text).unwrap().height,
        LengthPercentageAuto::Px(30.0)
    );
    // `:where(.a)` and `:not(.b)` argument subjects are exempt too.
    assert_eq!(s(svg_text).margin.top, LengthPercentageAuto::Px(40.0));
    assert_eq!(s(svg_text).margin.left, LengthPercentageAuto::Px(50.0));
    // A top-level `.a` (outside logical pseudo-classes) gets the default namespace, so it
    // matches the HTML `.a` element only.
    let css3 = "@namespace url(http://www.w3.org/1999/xhtml); .a { width: 60px }";
    let st3 = style(css3);
    assert_eq!(
        st3.get(html_div).unwrap().width,
        LengthPercentageAuto::Px(60.0)
    );
    assert_eq!(st3.get(svg_text).unwrap().width, LengthPercentageAuto::Auto);
}

#[test]
fn supports_selector_uses_the_sheet_namespaces() {
    let css = "\
        @namespace x \"urn:x\"; \
        @supports selector(x|Item) { #a { width: 1px } } \
        @supports selector(*|Item) { #b { width: 2px } } \
        @supports selector(|plain) { #c { width: 3px } } \
        @supports selector(x|) { #d { width: 4px } } \
        @supports not selector(unknown|Item) { #e { width: 5px } }";
    let sheet = parse_stylesheet(css, Origin::Author);
    assert_eq!(sheet.rule_count(), 4, "{:?}", sheet.diagnostics());
    // An unknown prefix is false, and `|E` is valid without any declaration.
    assert!(css_supports("selector(*|div)", None));
    assert!(css_supports("selector(|div)", None));
    assert!(!css_supports("selector(ns|div)", None));
    // A `@namespace` after `@supports` is ignored, so the prefix is still unknown.
    let s = parse_stylesheet(
        "@supports selector(x|Item) { p { color: red } } @namespace x \"urn:x\"; p { width: 1px }",
        Origin::Author,
    );
    assert_eq!(s.rule_count(), 1);
    // `@import ... supports(selector(...))` has no namespace declarations before it.
    let s = parse_stylesheet(
        "@import 'a.css' supports(selector(x|Item)); @namespace x \"urn:x\"; p { width: 1px }",
        Origin::Author,
    );
    assert!(s.imports().is_empty());
}

#[test]
fn selectors_query_understands_wildcards_and_rejects_unknown_prefixes() {
    let n = nodes();
    let q = |s: &str, scope: NodeId| -> Vec<NodeId> {
        match SelectorList::parse(s) {
            Ok(list) => list.select(&n.doc, scope, false).unwrap(),
            Err(_) => Vec::new(),
        }
    };
    let all = q("*|*", n.body);
    assert!(all.contains(&n.html_div));
    assert!(all.contains(&n.svg_rect));
    assert!(all.contains(&n.math_mi));
    assert!(all.contains(&n.xml_item));
    assert!(all.contains(&n.xml_plain));
    assert_eq!(q("*|rect", n.body), [n.svg_rect]);
    assert_eq!(q("|plain", n.body), [n.xml_plain]);
    assert!(q("|*", n.body).contains(&n.xml_plain));
    assert!(!q("|*", n.body).contains(&n.xml_item));
    assert!(!all.contains(&n.xml_detached));
    assert!(SelectorList::parse("x|Item").is_err());
    assert!(SelectorList::parse("x|*").is_err());
    assert!(SelectorList::parse("x|").is_err());
    assert!(SelectorList::parse("x|Item, p").is_err());
    assert!(SelectorList::parse("").is_err());
    // Queries without namespace declarations: unprefixed names match any namespace.
    assert_eq!(q("rect", n.body), [n.svg_rect]);
    assert_eq!(q("mi", n.body), [n.math_mi]);
    // Inert XML elements match by local name and case-sensitively.
    assert_eq!(q("Item", n.body), [n.xml_item]);
    assert!(q("item", n.body).is_empty());
    // Attribute namespace prefixes stay unsupported.
    assert!(SelectorList::parse("[x|a]").is_err());
}

#[test]
fn scope_and_has_use_the_sheet_namespaces() {
    let n = nodes();
    let css = "\
        @namespace x \"urn:default\"; \
        @namespace y \"urn:x\"; \
        @scope (x|root) { :scope > x|widget { width: 71px } } \
        *|root:has(> y|Item) { height: 72px }";
    let sheet = parse_stylesheet(css, Origin::Author);
    assert_eq!(sheet.rule_count(), 2, "{:?}", sheet.diagnostics());
    let st = compute_styles(&n.doc, &[&sheet]);
    assert_eq!(
        st.get(n.xml_widget).unwrap().width,
        LengthPercentageAuto::Px(71.0)
    );
    assert_eq!(
        st.get(n.xml_root).unwrap().height,
        LengthPercentageAuto::Px(72.0)
    );
    // Relational pseudo-classes match the prefix on each compound.
    let css = "@namespace y \"urn:x\"; *|*:is(y|Item) { margin-top: 73px } :nth-child(1 of y|Item) { margin-left: 74px }";
    let sheet = parse_stylesheet(css, Origin::Author);
    let st = compute_styles(&n.doc, &[&sheet]);
    assert_eq!(
        st.get(n.xml_item).unwrap().margin.top,
        LengthPercentageAuto::Px(73.0)
    );
    assert_eq!(
        st.get(n.xml_item).unwrap().margin.left,
        LengthPercentageAuto::Px(74.0)
    );
}

#[test]
fn caps_and_hostile_namespace_input() {
    // Namespace declarations are capped; redeclaring an existing prefix still works.
    let mut css = String::new();
    for i in 0..300 {
        css.push_str(&format!("@namespace n{i} url(urn:{i}); "));
    }
    css.push_str("p { width: 1px }");
    let s = parse_stylesheet(&css, Origin::Author);
    assert_eq!(s.rule_count(), 1);
    assert!(
        s.diagnostics().iter().any(|d| d.contains("@namespace")),
        "{:?}",
        s.diagnostics()
    );
    let mut css = String::new();
    for i in 0..256 {
        css.push_str(&format!("@namespace n{i} url(urn:{i}); "));
    }
    css.push_str("@namespace n0 url(urn:last); p { width: 1px }");
    let s = parse_stylesheet(&css, Origin::Author);
    assert!(s.diagnostics().is_empty(), "{:?}", s.diagnostics());
    // Long prefixes and URIs are dropped.
    let long_prefix = "a".repeat(300);
    let s = parse_stylesheet(
        &format!("@namespace {long_prefix} url(urn:x); p {{ width: 1px }}"),
        Origin::Author,
    );
    assert!(s.diagnostics().iter().any(|d| d.contains("@namespace")));
    let long_uri = "u".repeat(5000);
    let s = parse_stylesheet(
        &format!("@namespace x \"{long_uri}\"; p {{ width: 1px }}"),
        Origin::Author,
    );
    assert!(s.diagnostics().iter().any(|d| d.contains("@namespace")));
    // Hostile selector fragments do not panic and are rejected or bounded.
    for bad in [
        "x|",
        "|",
        "*|",
        "x||p",
        "x|p|q",
        "|*|p",
        "a||*",
        "*|*|*",
        "x|:hover",
        "x|.a",
        "x|#a",
        "x|[*]",
        "x|:not(|)",
        "x|:is()",
        "|:",
        "|::before",
    ] {
        let _ = rules(&format!("@namespace x url(urn:x); {bad} {{ width: 1px }}"));
        let _ = SelectorList::parse(bad);
    }
    // A very long selector with many prefixes stays bounded.
    let many = "x|p, ".repeat(600);
    let s = parse_stylesheet(
        &format!("@namespace x url(urn:x); {many} p {{ width: 1px }}"),
        Origin::Author,
    );
    assert!(s.rule_count() <= 65_536);
    // An XML namespace lookup walks a deep tree within the matcher budget and finishes.
    let mut doc = Document::new();
    let mut parent = doc.root();
    for i in 0..400 {
        let attrs = if i == 0 {
            vec![Attribute::adjusted(Some("xmlns"), "x", "urn:x")]
        } else {
            vec![]
        };
        let n = doc.create_element_in("x:node", Namespace::Xml, attrs);
        let target = if i == 0 { doc.root() } else { parent };
        doc.append_child(target, n).unwrap();
        parent = n;
    }
    let sheet = parse_stylesheet(
        "@namespace x url(urn:x); x|node { width: 1px }",
        Origin::Author,
    );
    let st = compute_styles(&doc, &[&sheet]);
    assert!(st.get(parent).is_some());
}
