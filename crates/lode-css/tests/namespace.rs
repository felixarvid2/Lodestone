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
    // Attribute namespace wildcards and the no-namespace form parse; a prefix without
    // declarations is an unknown prefix.
    assert!(SelectorList::parse("[*|a]").is_ok());
    assert!(SelectorList::parse("[|a]").is_ok());
    assert!(SelectorList::parse("[a]").is_ok());
    assert!(SelectorList::parse("[x|a]").is_err());
    assert!(SelectorList::parse("[x|a], p").is_err());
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

#[test]
fn attribute_namespace_forms_parse_and_need_declared_prefixes() {
    for css in [
        "@namespace x \"urn:x\"; [x|a] { width: 1px }",
        "@namespace x url(urn:x); [ x|a ] { width: 1px }",
        "@namespace x \"urn:x\"; [x|a=b i] { width: 1px }",
        "@namespace x \"urn:x\"; [x|a|=b] { width: 1px }",
        "@namespace x \"\"; [x|a] { width: 1px }",
        "[*|a] { width: 1px }",
        "[ *|a ] { width: 1px }",
        "[|a] { width: 1px }",
        "[ |a ] { width: 1px }",
        "[a] { width: 1px }",
        "@namespace url(urn:x); [a] { width: 1px }",
    ] {
        assert!(diags(css).is_empty(), "{css}: {:?}", diags(css));
        assert_eq!(rules(css), 1, "{css}");
    }
    // Unknown prefixes, including redeclarations that do not exist and wrong case, are errors.
    for css in [
        "[x|a] { width: 1px }",
        "@namespace y \"urn:y\"; [x|a] { width: 1px }",
        "@namespace x \"urn:x\"; [X|a] { width: 1px }",
        "@namespace x \"urn:x\"; [x|a=b] { width: 1px } @namespace y \"urn:y\"; [Y|c] { width: 2px }",
    ] {
        let d = diags(css);
        assert!(
            d.iter().any(|m| m.contains("unknown namespace prefix")),
            "{css}: {d:?}"
        );
    }
    // `@supports selector()` resolves attribute prefixes against the sheet's declarations.
    let css = "\
        @namespace x \"urn:x\"; \
        @supports selector([x|a]) { #a { width: 1px } } \
        @supports selector([*|a]) { #b { width: 2px } } \
        @supports selector([|a]) { #c { width: 3px } } \
        @supports selector([y|a]) { #d { width: 4px } } \
        @supports not selector([y|a]) { #e { width: 5px } }";
    let sheet = parse_stylesheet(css, Origin::Author);
    assert_eq!(sheet.rule_count(), 4, "{:?}", sheet.diagnostics());
    assert!(css_supports("selector([*|a])", None));
    assert!(css_supports("selector([|a])", None));
    assert!(!css_supports("selector([x|a])", None));
    // The rule text (CSSOM prelude serialization) keeps the attribute namespace name.
    let rules = split_rule_text("@namespace x \"urn:x\"; [x|a=b i] { width: 1px }");
    let (rules, _) = rules.expect("rules");
    assert_eq!(rules.len(), 2);
    assert_eq!(rules[1].prelude, "[x|a=b i]");
    assert_eq!(rules[1].body.as_deref(), Some("width: 1px"));
}

#[test]
fn default_namespace_never_applies_to_attributes() {
    let mut doc = Document::new();
    let root = doc.root();
    let html = el(&mut doc, root, "html", &[]);
    let body = el(&mut doc, html, "body", &[]);
    let title = el(&mut doc, body, "title", &[("title", "t"), ("data-x", "v")]);
    let css = "\
        @namespace \"urn:not-html\"; \
        title { margin-left: 4px } \
        *|*[title] { width: 1px } \
        *|*[|data-x] { height: 2px } \
        *|*[*|title] { margin-top: 3px }";
    assert!(diags(css).is_empty(), "{:?}", diags(css));
    let st = compute_styles(&doc, &[&parse_stylesheet(css, Origin::Author)]);
    let s = st.get(title).unwrap();
    // The type selector uses the default namespace and misses the HTML `title`.
    assert_eq!(s.margin.left, LengthPercentageAuto::Px(0.0));
    assert_eq!(s.width, LengthPercentageAuto::Px(1.0));
    assert_eq!(s.height, LengthPercentageAuto::Px(2.0));
    assert_eq!(s.margin.top, LengthPercentageAuto::Px(3.0));
    // An XHTML namespace prefix does not make attributes namespaced either.
    let css = "@namespace h \"http://www.w3.org/1999/xhtml\"; [h|title] { width: 5px } [title] { height: 6px }";
    let st = compute_styles(&doc, &[&parse_stylesheet(css, Origin::Author)]);
    assert_eq!(
        st.get(title).unwrap().width,
        LengthPercentageAuto::Auto,
        "HTML attributes are in no namespace"
    );
    assert_eq!(st.get(title).unwrap().height, LengthPercentageAuto::Px(6.0));
}

#[test]
fn attribute_prefixes_match_html_and_foreign_attributes() {
    let mut doc = Document::new();
    let root = doc.root();
    let html = el(&mut doc, root, "html", &[]);
    let body = el(&mut doc, html, "body", &[]);
    let div = el(&mut doc, body, "div", &[("title", "t"), ("href", "local")]);
    let svg_xlink = el_in(
        &mut doc,
        body,
        Namespace::Svg,
        "a",
        vec![
            Attribute::adjusted(Some("xlink"), "href", "x"),
            Attribute::adjusted(Some("xml"), "lang", "sv"),
        ],
    );
    let svg_xmlns = el_in(
        &mut doc,
        body,
        Namespace::Svg,
        "g",
        vec![Attribute::adjusted(
            None,
            "xmlns",
            "http://www.w3.org/2000/svg",
        )],
    );
    let math_xlink = el_in(
        &mut doc,
        body,
        Namespace::MathMl,
        "mi",
        vec![Attribute::adjusted(Some("xlink"), "href", "m")],
    );
    let html_xmlns = el(&mut doc, body, "div", &[("xmlns", "urn:local")]);
    // HTML attributes are in no namespace; `[href]`, `[|href]` and `[*|href]` match them.
    let css = "[href] { width: 1px } [|title] { height: 2px } [*|title] { margin-top: 3px }";
    assert_eq!(
        width(
            &doc,
            css,
            &[div, svg_xlink, math_xlink, svg_xmlns, html_xmlns]
        ),
        [PX(1.0), None, None, None, None]
    );
    let st = compute_styles(&doc, &[&parse_stylesheet(css, Origin::Author)]);
    assert_eq!(st.get(div).unwrap().height, LengthPercentageAuto::Px(2.0));
    assert_eq!(
        st.get(div).unwrap().margin.top,
        LengthPercentageAuto::Px(3.0)
    );
    // `xlink` on HTML, SVG and MathML elements is the XLink namespace.
    let css = "\
        @namespace xl \"http://www.w3.org/1999/xlink\"; \
        [xl|href] { width: 4px } \
        [xl|href=x] { height: 5px } \
        [|href] { margin-top: 6px } \
        [*|href] { margin-left: 7px }";
    assert!(diags(css).is_empty(), "{:?}", diags(css));
    let st = compute_styles(&doc, &[&parse_stylesheet(css, Origin::Author)]);
    assert_eq!(
        st.get(svg_xlink).unwrap().width,
        LengthPercentageAuto::Px(4.0)
    );
    assert_eq!(
        st.get(math_xlink).unwrap().width,
        LengthPercentageAuto::Px(4.0)
    );
    assert_eq!(st.get(div).unwrap().width, LengthPercentageAuto::Auto);
    assert_eq!(
        st.get(svg_xlink).unwrap().height,
        LengthPercentageAuto::Px(5.0)
    );
    assert_eq!(
        st.get(math_xlink).unwrap().height,
        LengthPercentageAuto::Auto
    );
    // `[|href]` matches the plain HTML `href` only.
    assert_eq!(
        st.get(div).unwrap().margin.top,
        LengthPercentageAuto::Px(6.0)
    );
    assert_eq!(
        st.get(svg_xlink).unwrap().margin.top,
        LengthPercentageAuto::Px(0.0)
    );
    assert_eq!(
        st.get(math_xlink).unwrap().margin.top,
        LengthPercentageAuto::Px(0.0)
    );
    // `[*|href]` matches both namespaced and plain attributes.
    assert_eq!(
        st.get(div).unwrap().margin.left,
        LengthPercentageAuto::Px(7.0)
    );
    assert_eq!(
        st.get(svg_xlink).unwrap().margin.left,
        LengthPercentageAuto::Px(7.0)
    );
    assert_eq!(
        st.get(math_xlink).unwrap().margin.left,
        LengthPercentageAuto::Px(7.0)
    );
    // The fixed `xml` prefix is the XML namespace.
    let css = "\
        @namespace xml \"http://www.w3.org/XML/1998/namespace\"; \
        [xml|lang] { width: 8px } \
        [|lang] { height: 9px }";
    let st = compute_styles(&doc, &[&parse_stylesheet(css, Origin::Author)]);
    assert_eq!(
        st.get(svg_xlink).unwrap().width,
        LengthPercentageAuto::Px(8.0)
    );
    assert_eq!(
        st.get(svg_xlink).unwrap().height,
        LengthPercentageAuto::Auto
    );
    // `xmlns` is in the XMLNS namespace on non-HTML elements, in none on HTML elements.
    let css = "\
        @namespace z \"http://www.w3.org/2000/xmlns/\"; \
        [z|xmlns] { width: 10px } \
        [|xmlns] { height: 11px } \
        [*|xmlns] { margin-top: 12px }";
    assert!(diags(css).is_empty(), "{:?}", diags(css));
    let st = compute_styles(&doc, &[&parse_stylesheet(css, Origin::Author)]);
    assert_eq!(
        st.get(svg_xmlns).unwrap().width,
        LengthPercentageAuto::Px(10.0)
    );
    assert_eq!(
        st.get(html_xmlns).unwrap().width,
        LengthPercentageAuto::Auto
    );
    assert_eq!(
        st.get(svg_xmlns).unwrap().height,
        LengthPercentageAuto::Auto
    );
    assert_eq!(
        st.get(html_xmlns).unwrap().height,
        LengthPercentageAuto::Px(11.0)
    );
    assert_eq!(
        st.get(svg_xmlns).unwrap().margin.top,
        LengthPercentageAuto::Px(12.0)
    );
    assert_eq!(
        st.get(html_xmlns).unwrap().margin.top,
        LengthPercentageAuto::Px(12.0)
    );
}

#[test]
fn attribute_namespaces_on_inert_xml_elements() {
    let mut doc = Document::new();
    let root = doc.root();
    let body = el(&mut doc, root, "body", &[]);
    let xml_root = el_in(
        &mut doc,
        body,
        Namespace::Xml,
        "root",
        vec![
            Attribute::new("xmlns", "urn:default"),
            Attribute::adjusted(Some("xmlns"), "p", "urn:p"),
            Attribute::adjusted(Some("xmlns"), "q", "urn:q"),
            Attribute::new("bar", "plain"),
            Attribute::adjusted(Some("p"), "baz", "pval"),
            Attribute::adjusted(Some("q"), "baz", "qval"),
        ],
    );
    let xml_child = el_in(
        &mut doc,
        xml_root,
        Namespace::Xml,
        "child",
        vec![
            Attribute::adjusted(Some("p"), "baz", "inherited"),
            Attribute::adjusted(Some("q"), "baz", "inherited-q"),
        ],
    );
    let xml_override = el_in(
        &mut doc,
        xml_root,
        Namespace::Xml,
        "override",
        vec![
            Attribute::adjusted(Some("xmlns"), "p", "urn:p2"),
            Attribute::adjusted(Some("p"), "baz", "redeclared"),
            Attribute::adjusted(Some("xmlns"), "e", ""),
            Attribute::adjusted(Some("e"), "gone", "still-prefixed"),
        ],
    );
    let nodes = [xml_root, xml_child, xml_override];
    // Declared prefixes select by namespace URI, not by the prefix spelling.
    let css = "\
        @namespace p \"urn:p\"; \
        @namespace alt \"urn:p\"; \
        @namespace q \"urn:q\"; \
        [p|baz] { width: 1px } \
        [alt|baz] { height: 2px } \
        [q|baz] { margin-top: 3px }";
    assert!(diags(css).is_empty(), "{:?}", diags(css));
    let st = compute_styles(&doc, &[&parse_stylesheet(css, Origin::Author)]);
    assert_eq!(
        st.get(xml_root).unwrap().width,
        LengthPercentageAuto::Px(1.0)
    );
    assert_eq!(
        st.get(xml_child).unwrap().width,
        LengthPercentageAuto::Px(1.0)
    );
    assert_eq!(
        st.get(xml_override).unwrap().width,
        LengthPercentageAuto::Auto
    );
    assert_eq!(
        st.get(xml_root).unwrap().height,
        LengthPercentageAuto::Px(2.0)
    );
    assert_eq!(
        st.get(xml_child).unwrap().height,
        LengthPercentageAuto::Px(2.0)
    );
    assert_eq!(
        st.get(xml_override).unwrap().height,
        LengthPercentageAuto::Auto
    );
    assert_eq!(
        st.get(xml_root).unwrap().margin.top,
        LengthPercentageAuto::Px(3.0)
    );
    assert_eq!(
        st.get(xml_child).unwrap().margin.top,
        LengthPercentageAuto::Px(3.0)
    );
    assert_eq!(
        st.get(xml_override).unwrap().margin.top,
        LengthPercentageAuto::Px(0.0)
    );
    // A declaration on the element itself overrides an ancestor's.
    let css = "@namespace p2 \"urn:p2\"; [p2|baz] { width: 4px }";
    let st = compute_styles(&doc, &[&parse_stylesheet(css, Origin::Author)]);
    assert_eq!(
        st.get(xml_override).unwrap().width,
        LengthPercentageAuto::Px(4.0)
    );
    assert_eq!(st.get(xml_root).unwrap().width, LengthPercentageAuto::Auto);
    assert_eq!(st.get(xml_child).unwrap().width, LengthPercentageAuto::Auto);
    // The default namespace never applies to attributes: plain `bar` is in no namespace.
    let css = "@namespace d \"urn:default\"; [d|bar] { width: 5px } [|bar] { height: 6px } [*|bar] { margin-top: 7px }";
    let st = compute_styles(&doc, &[&parse_stylesheet(css, Origin::Author)]);
    assert_eq!(st.get(xml_root).unwrap().width, LengthPercentageAuto::Auto);
    assert_eq!(
        st.get(xml_root).unwrap().height,
        LengthPercentageAuto::Px(6.0)
    );
    assert_eq!(
        st.get(xml_root).unwrap().margin.top,
        LengthPercentageAuto::Px(7.0)
    );
    // `[|baz]` matches none of the prefixed attributes; `[*|baz]` matches all of them.
    let css = "[|baz] { width: 8px } [*|baz] { height: 9px }";
    let st = compute_styles(&doc, &[&parse_stylesheet(css, Origin::Author)]);
    assert_eq!(
        width(&doc, css, &nodes),
        [None, None, None],
        "prefixed attributes are not in no namespace"
    );
    assert_eq!(
        st.get(xml_root).unwrap().height,
        LengthPercentageAuto::Px(9.0)
    );
    assert_eq!(
        st.get(xml_child).unwrap().height,
        LengthPercentageAuto::Px(9.0)
    );
    assert_eq!(
        st.get(xml_override).unwrap().height,
        LengthPercentageAuto::Px(9.0)
    );
    // An empty `xmlns:p` declaration leaves the prefix unresolved; the attribute is not
    // treated as being in no namespace.
    let css = "@namespace e \"\"; [e|gone] { width: 10px } [|gone] { height: 11px } [*|gone] { margin-top: 12px }";
    let st = compute_styles(&doc, &[&parse_stylesheet(css, Origin::Author)]);
    assert_eq!(
        st.get(xml_override).unwrap().width,
        LengthPercentageAuto::Auto
    );
    assert_eq!(
        st.get(xml_override).unwrap().height,
        LengthPercentageAuto::Auto
    );
    assert_eq!(
        st.get(xml_override).unwrap().margin.top,
        LengthPercentageAuto::Px(12.0)
    );
    // `xmlns` declarations are attributes in the XMLNS namespace.
    let css = "\
        @namespace z \"http://www.w3.org/2000/xmlns/\"; \
        [z|p] { width: 13px } \
        [|xmlns] { height: 14px } \
        [z|xmlns] { margin-top: 15px }";
    let st = compute_styles(&doc, &[&parse_stylesheet(css, Origin::Author)]);
    assert_eq!(
        st.get(xml_root).unwrap().width,
        LengthPercentageAuto::Px(13.0)
    );
    assert_eq!(st.get(xml_root).unwrap().height, LengthPercentageAuto::Auto);
    assert_eq!(
        st.get(xml_root).unwrap().margin.top,
        LengthPercentageAuto::Px(15.0)
    );
}

#[test]
fn explicit_attribute_namespaces_override_prefixes() {
    let mut doc = Document::new();
    let root = doc.root();
    let body = el(&mut doc, root, "body", &[]);
    let mut plain_ns = Attribute::new("data", "v");
    plain_ns.namespace = Some("urn:x".into());
    let mut prefixed_ns = Attribute::adjusted(Some("p"), "data", "w");
    prefixed_ns.namespace = Some("urn:y".into());
    let div = el_in(
        &mut doc,
        body,
        Namespace::Html,
        "div",
        vec![
            plain_ns,
            prefixed_ns,
            Attribute::adjusted(Some("xmlns"), "p", "urn:x"),
        ],
    );
    let css = "\
        @namespace x \"urn:x\"; \
        @namespace y \"urn:y\"; \
        [x|data] { width: 1px } \
        [y|data] { height: 2px } \
        [|data] { margin-top: 3px } \
        [data] { margin-left: 4px } \
        [*|data] { margin-bottom: 5px }";
    assert!(diags(css).is_empty(), "{:?}", diags(css));
    let st = compute_styles(&doc, &[&parse_stylesheet(css, Origin::Author)]);
    let s = st.get(div).unwrap();
    // Both attributes are matched by a local name and namespace: the explicit namespace wins
    // over the prefix's `xmlns:p` declaration.
    assert_eq!(s.width, LengthPercentageAuto::Px(1.0));
    assert_eq!(s.height, LengthPercentageAuto::Px(2.0));
    assert_eq!(s.margin.top, LengthPercentageAuto::Px(0.0));
    assert_eq!(s.margin.left, LengthPercentageAuto::Px(0.0));
    assert_eq!(s.margin.bottom, LengthPercentageAuto::Px(5.0));
}

#[test]
fn malformed_attribute_namespace_names_are_rejected() {
    for bad in [
        "[|]",
        "[|*]",
        "[*|]",
        "[*|*]",
        "[x|]",
        "[x|*]",
        "[x||a]",
        "[x|a|b]",
        "[x|a|]",
        "[x| a]",
        "[x |a]",
        "[* |a]",
        "[*| a]",
        "[| a]",
        "[x|.a]",
        "[x|#a]",
        "[x|:hover]",
        "[x|a=]",
        "[x|a=1]",
        "[x|a=b x]",
        "[x|a=b i s]",
        "[x|a i]",
        "[x|a",
        "[x|a=",
        "[x|a=b",
        "[|a",
        "[*|a",
        "[x|@a]",
        "[x|a b]",
        "[x|a~]",
    ] {
        let css = format!("@namespace x \"urn:x\"; {bad} {{ width: 1px }}");
        let s = parse_stylesheet(&css, Origin::Author);
        assert_eq!(s.rule_count(), 0, "{bad}");
        assert!(!s.diagnostics().is_empty(), "{bad}");
    }
    // `[x|a]` with a prefix that is not declared is an error too.
    let s = parse_stylesheet(
        "@namespace y \"urn:y\"; [x|a] { width: 1px }",
        Origin::Author,
    );
    assert_eq!(s.rule_count(), 0);
    assert!(
        s.diagnostics()
            .iter()
            .any(|d| d.contains("unknown namespace prefix"))
    );
}

#[test]
fn attribute_namespace_lookups_stay_within_the_matcher_budget() {
    // A deep inert XML tree with a prefix declaration at the root: the lookup walks the
    // ancestors within the budget and matches (or stops after the budget) without hanging.
    let mut doc = Document::new();
    let root = doc.root();
    let mut parent = root;
    let mut leaf = root;
    for i in 0..400 {
        let attrs = if i == 0 {
            vec![Attribute::adjusted(Some("xmlns"), "p", "urn:x")]
        } else if i == 399 {
            vec![Attribute::adjusted(Some("p"), "a", "1")]
        } else {
            vec![]
        };
        let n = doc.create_element_in("p:node", Namespace::Xml, attrs);
        doc.append_child(parent, n).unwrap();
        parent = n;
        leaf = n;
    }
    let sheet = parse_stylesheet(
        "@namespace p url(urn:x); [p|a] { width: 1px }",
        Origin::Author,
    );
    assert!(sheet.diagnostics().is_empty(), "{:?}", sheet.diagnostics());
    let st = compute_styles(&doc, &[&sheet]);
    assert_eq!(st.get(leaf).unwrap().width, LengthPercentageAuto::Px(1.0));
    // Many failing prefixed attribute selectors on a deep tree stay bounded.
    let many = "[p|missing], ".repeat(600);
    let sheet = parse_stylesheet(
        &format!("@namespace p url(urn:x); {many} p|node {{ width: 2px }}"),
        Origin::Author,
    );
    assert!(sheet.rule_count() <= 65_536);
    let st = compute_styles(&doc, &[&sheet]);
    assert!(st.get(leaf).is_some());
}

#[test]
fn adding_an_xmlns_declaration_restyles_attribute_selectors() {
    let mut doc = Document::new();
    let root = doc.root();
    let body = el(&mut doc, root, "body", &[]);
    let xml_root = el_in(&mut doc, body, Namespace::Xml, "root", vec![]);
    let item = el_in(
        &mut doc,
        xml_root,
        Namespace::Xml,
        "item",
        vec![Attribute::adjusted(Some("p"), "a", "1")],
    );
    let sheet = parse_stylesheet(
        "@namespace p \"urn:x\"; [p|a] { width: 1px }",
        Origin::Author,
    );
    assert!(sheet.diagnostics().is_empty(), "{:?}", sheet.diagnostics());
    let vp = Viewport {
        width: 200.0,
        height: 100.0,
        device_pixel_ratio: 1.0,
    };
    let sheets: Vec<&Stylesheet> = vec![user_agent_stylesheet(), &sheet];
    let mut styled = compute_styles_with_containers(&doc, &sheets, vp, &ContainerSizes::new());
    assert_eq!(
        styled.get(item).unwrap().width,
        LengthPercentageAuto::Auto,
        "the prefix is unresolved before the declaration"
    );
    doc.enable_mutation_log();
    doc.take_mutations();
    assert!(
        doc.set_namespaced_attribute(xml_root, Attribute::adjusted(Some("xmlns"), "p", "urn:x"))
    );
    let batch = doc.take_mutations();
    let roots = roots_from_mutations(&doc, &batch).expect("roots");
    restyle(&doc, &sheets, vp, &mut styled, &roots).expect("incremental restyle");
    let full = compute_styles_with_containers(&doc, &sheets, vp, &ContainerSizes::new());
    assert_eq!(
        styled.get(item).unwrap().width,
        LengthPercentageAuto::Px(1.0)
    );
    assert_eq!(
        styled.get(item).unwrap().width,
        full.get(item).unwrap().width
    );
}

#[test]
fn explicit_xml_namespaces_survive_reparenting_and_an_explicit_null_stays_null() {
    let mut doc = Document::new();
    let root = doc.root();
    let host = el_in(
        &mut doc,
        root,
        Namespace::Xml,
        "host",
        vec![
            Attribute::new("xmlns", "urn:parent"),
            Attribute::adjusted(Some("xmlns"), "p", "urn:parent"),
        ],
    );
    let item = doc.create_xml_element("p:Item", "urn:original", vec![]);
    let plain = doc.create_xml_element("Plain", "", vec![]);
    let lexical = doc.create_element_in("p:Item", Namespace::Xml, vec![]);
    for n in [item, plain, lexical] {
        doc.append_child(host, n).unwrap();
    }
    let rules = r#"@namespace x "urn:original"; @namespace y "urn:parent";
        x|Item { width: 10px } y|Item { width: 20px } |Plain { width: 30px }"#;
    assert_eq!(
        width(&doc, rules, &[item, plain, lexical]),
        [Some(10.), Some(30.), Some(20.)]
    );
    doc.detach(item);
    doc.append_child(plain, item).unwrap();
    assert_eq!(width(&doc, rules, &[item]), [Some(10.)]);
    doc.detach(item);
    doc.collect();
    assert!(doc.xml_namespace(item).is_none());
}
