//! `:heading` and `:heading()` (Selectors 5 §8) through the cascade and DOM queries: parsing,
//! HTML heading levels from `headingoffset` and `headingreset` (HTML §4.3.11.1), nesting,
//! clamping, shadow roots and slotted elements, namespaces, specificity, invalidation and
//! hostile input.

use lode_css::*;
use lode_dom::{Attribute, Document, Namespace, NodeId};

const XHTML: &str = "http://www.w3.org/1999/xhtml";
const SVG: &str = "http://www.w3.org/2000/svg";

fn el(doc: &mut Document, parent: NodeId, name: &str, attrs: &[(&str, &str)]) -> NodeId {
    let a = attrs.iter().map(|(k, v)| Attribute::new(*k, *v)).collect();
    let n = doc.create_element(name, a);
    doc.append_child(parent, n).unwrap();
    n
}

fn only(doc: &Document, css: &str) -> StyledDocument {
    let s = parse_stylesheet(css, Origin::Author);
    compute_styles(doc, &[&s])
}

fn width(st: &StyledDocument, n: NodeId) -> Option<f32> {
    match st.get(n).map(|s| s.width.clone()) {
        Some(LengthPercentageAuto::Px(v)) => Some(v),
        _ => None,
    }
}

fn diags(css: &str) -> Vec<String> {
    parse_stylesheet(css, Origin::Author).diagnostics().to_vec()
}

fn rules(css: &str) -> usize {
    parse_stylesheet(css, Origin::Author).rule_count()
}

/// The heading levels (`1` to `9`) that `node` matches through `:heading(n)` rules, or `None`
/// when it is not a heading at all.
fn heading_level(doc: &Document, node: NodeId) -> Option<u8> {
    let mut found = None;
    for level in 1..=9u8 {
        let css = format!(":heading({level}) {{ width: {}px }}", 10 + level);
        let st = only(doc, &css);
        if width(&st, node) == Some(f32::from(10 + level)) {
            assert_eq!(found, None, "matched more than one heading level");
            found = Some(level);
        }
    }
    let plain = only(doc, ":heading { height: 7px }");
    let is_heading = st_height(&plain, node) == Some(7.0);
    assert_eq!(
        is_heading,
        found.is_some(),
        "`:heading` disagrees with `:heading(n)`"
    );
    found
}

fn st_height(st: &StyledDocument, n: NodeId) -> Option<f32> {
    match st.get(n).map(|s| s.height.clone()) {
        Some(LengthPercentageAuto::Px(v)) => Some(v),
        _ => None,
    }
}

#[test]
fn heading_selector_forms_parse_and_invalid_ones_drop_the_rule() {
    for valid in [
        ":heading",
        ":heading(2)",
        ":heading(99999)",
        ":heading(0)",
        ":heading(0, 1, 2)",
        ":heading(0, 1, 2, 3, 4, 5, 6, 7, 8, 9)",
        ":heading(-1)",
        "h1:heading",
        "h1:heading(1)",
        "h1:heading(2)",
        ":heading( 1 , 2 )",
        ":heading(+1)",
    ] {
        assert!(SelectorList::parse(valid).is_ok(), "{valid}");
        let css = format!("{valid} {{ width: 1px }}");
        assert_eq!(rules(&css), 1, "{valid}: {:?}", diags(&css));
        assert!(diags(&css).is_empty(), "{valid}: {:?}", diags(&css));
    }
    for invalid in [
        ":heading()",
        ":heading(1.0)",
        ":heading(1.4)",
        ":heading(n)",
        ":heading(odd)",
        ":heading(even)",
        ":heading(2n)",
        ":heading(2n+1)",
        ":heading(2n+2)",
        ":heading(-n+3)",
        ":heading(2n, 3n)",
        ":heading(2, 3n)",
        ":heading(2 of .foo)",
        ":heading(2n of .foo)",
        ":heading(calc(1))",
        ":heading(max(1, 2))",
        ":heading(min(1, 2)",
        ":heading(var(--level))",
        ":heading(1,)",
        ":heading(,1)",
        ":heading(1 2)",
        ":heading()",
    ] {
        assert!(SelectorList::parse(invalid).is_err(), "{invalid}");
        let css = format!("{invalid} {{ width: 1px }}");
        assert_eq!(rules(&css), 0, "{invalid}");
        assert!(!diags(&css).is_empty(), "{invalid}");
    }
}

#[test]
fn only_html_headings_match_and_aria_level_is_ignored() {
    let doc = lode_html::parse(
        "<!doctype html><body>
         <h1 id=h1></h1><h2 id=h2></h2><h3 id=h3></h3><h4 id=h4></h4>
         <h5 id=h5></h5><h6 id=h6></h6><h7 id=h7></h7><h8 id=h8></h8>
         <h9 id=h9></h9><h0 id=h0></h0>
         <h1 id=aria aria-level=2></h1>
         <section><h1 id=in-section></h1></section>
         <hgroup id=group></hgroup>
         <p id=role role=heading aria-level=1></p>",
    );
    let id = |name: &str| {
        doc.descendants(doc.root())
            .find(|&n| doc.element(n).and_then(|e| e.attr("id")) == Some(name))
            .unwrap_or_else(|| panic!("no #{name}"))
    };
    for (name, level) in [
        ("h1", Some(1)),
        ("h2", Some(2)),
        ("h3", Some(3)),
        ("h4", Some(4)),
        ("h5", Some(5)),
        ("h6", Some(6)),
        ("h7", None),
        ("h8", None),
        ("h9", None),
        ("h0", None),
        ("aria", Some(1)),
        ("in-section", Some(1)),
        ("group", None),
        ("role", None),
    ] {
        assert_eq!(heading_level(&doc, id(name)), level, "{name}");
    }
}

#[test]
fn offsets_and_resets_follow_the_computed_heading_level_algorithm() {
    let doc = lode_html::parse(
        "<!doctype html><body>
         <div headingoffset=1>
           <h1 id=a></h1><h2 id=b></h2><h3 id=c></h3>
           <div headingoffset=2>
             <h1 id=d></h1><h2 id=e></h2>
             <div headingreset><h1 id=f></h1></div>
             <dialog open><h1 id=g></h1><h1 id=h headingreset></h1></dialog>
           </div>
         </div>
         <div headingoffset=8>
           <h1 id=i></h1><h6 id=j></h6>
           <div headingreset><h1 id=k></h1></div>
           <dialog open><h1 id=l></h1></dialog>
         </div>
         <div headingoffset=-3>
           <h1 id=m></h1><h6 id=n></h6>
         </div>
         <div headingreset>
           <div headingoffset=2 headingreset>
             <div headingoffset=2>
               <h1 id=o></h1><h6 id=p></h6>
               <h1 id=q headingoffset=2 headingreset></h1>
             </div>
           </div>
         </div>
         <div headingoffset=20><h1 id=r></h1></div>
         <h1 id=s headingoffset=1></h1>
         <h1 id=t headingoffset=2 headingreset></h1>
         <h1 id=u headingoffset=0 headingreset></h1>
         <h1 id=v headingoffset='  +2junk'></h1>
         <h1 id=w headingoffset='+ 2'></h1>
         <h1 id=x headingoffset=abc></h1>
         <div headingreset><div headingoffset=-1><div headingoffset=3>
           <div headingoffset=-6><div headingoffset=1>
             <h1 id=y></h1>
           </div></div>
         </div></div></div>
         <h1 id=z headingoffset=9 aria-level=3></h1>",
    );
    let id = |name: &str| {
        doc.descendants(doc.root())
            .find(|&n| doc.element(n).and_then(|e| e.attr("id")) == Some(name))
            .unwrap_or_else(|| panic!("no #{name}"))
    };
    for (name, level) in [
        ("a", 2),
        ("b", 3),
        ("c", 4),
        ("d", 4),
        ("e", 5),
        ("f", 1),
        ("g", 4),
        ("h", 1),
        ("i", 9),
        ("j", 9),
        ("k", 1),
        ("l", 9),
        ("m", 1),
        ("n", 6),
        ("o", 5),
        ("p", 9),
        ("q", 3),
        ("r", 9),
        ("s", 2),
        ("t", 3),
        ("u", 1),
        ("v", 3),
        ("w", 1),
        ("x", 1),
        ("y", 5),
        ("z", 9),
    ] {
        assert_eq!(heading_level(&doc, id(name)), Some(level), "{name}");
    }
}

#[test]
fn attributes_on_non_html_elements_are_ignored() {
    let mut doc = Document::new();
    let root = doc.root();
    let html = el(&mut doc, root, "html", &[]);
    let body = el(&mut doc, html, "body", &[]);
    let svg = doc.create_element_in(
        "g",
        Namespace::Svg,
        vec![Attribute::new("headingoffset", "1")],
    );
    doc.append_child(body, svg).unwrap();
    let h1 = el(&mut doc, svg, "h1", &[("headingreset", "")]);
    // The SVG ancestor's offset is ignored; `h1`'s own reset has nothing to reset anyway.
    assert_eq!(heading_level(&doc, h1), Some(1));
    // An HTML element with `headingoffset` inside the SVG group still offsets its subtree.
    let inner = el(&mut doc, svg, "div", &[("headingoffset", "2")]);
    let h2 = el(&mut doc, inner, "h1", &[]);
    assert_eq!(heading_level(&doc, h2), Some(3));
}

#[test]
fn shadow_roots_and_slots_use_the_dom_parent_chain_and_the_host() {
    const RULES: &str = ":heading(1){width:11px} :heading(2){width:12px} :heading(3){width:13px} \
        :heading(4){width:14px} :heading(5){width:15px} :heading(6){width:16px} \
        :heading(7){width:17px} :heading(8){width:18px} :heading(9){width:19px} \
        :heading{height:7px}";
    let shadow = format!("<style>{RULES}</style>");
    let doc = lode_html::parse(&format!(
        "<!doctype html><body><style>{RULES}</style>
         <div headingoffset=1 id=host1><template shadowrootmode=open>{shadow}
           <h1 id=a></h1>
           <h2 id=b headingreset></h2>
         </template></div>
         <div headingoffset=1 id=host2><template shadowrootmode=open>{shadow}
           <h1 id=c></h1>
           <div headingoffset=1><slot id=slot></slot></div>
         </template>
           <h2 id=d></h2>
           <h4 id=e headingreset></h4>
         </div>
         <div headingoffset=1 id=host3><template shadowrootmode=open>{shadow}
           <h1 id=f></h1>
           <slot id=slot3 headingoffset=1></slot>
         </template>
           <h2 id=g></h2>
         </div>"
    ));
    let sheets = author_stylesheets(&doc);
    let refs: Vec<&Stylesheet> = sheets.iter().collect();
    let st = compute_styles(&doc, &refs);
    let id = |name: &str| {
        doc.descendants(doc.root())
            .find(|&n| doc.element(n).and_then(|e| e.attr("id")) == Some(name))
            .unwrap_or_else(|| panic!("no #{name}"))
    };
    let level = |name: &str| {
        let n = id(name);
        assert_eq!(st_height(&st, n), Some(7.0), "{name} is a heading");
        width(&st, n).map(|w| (w - 10.0) as u8)
    };
    assert_eq!(level("a"), Some(2), "shadow tree crosses to host");
    assert_eq!(level("b"), Some(2), "headingreset on the heading itself");
    // The slotted element's DOM parent is the host, so the slot's ancestors in the shadow
    // tree (including its headingoffset=1 and the slot attribute) do not apply to it.
    assert_eq!(level("d"), Some(3), "slotted inherits the host's offset");
    assert_eq!(level("e"), Some(4), "slotted headingreset");
    assert_eq!(level("g"), Some(3), "slot attribute ignored for slotted");
    assert_eq!(level("f"), Some(2), "shadow h1 inherits the host offset");
}

#[test]
fn heading_levels_work_in_the_html_namespace_for_inert_xml_elements() {
    let mut doc = Document::new();
    let root = doc.root();
    let html = el(&mut doc, root, "html", &[]);
    let body = el(&mut doc, html, "body", &[]);
    // A prefixed element created in the XHTML namespace (`createElementNS`).
    let prefixed = doc.create_xml_element("h:h1", XHTML, vec![]);
    doc.append_child(body, prefixed).unwrap();
    assert_eq!(heading_level(&doc, prefixed), Some(1));
    // The same in the SVG namespace is not an HTML heading.
    let svg_h1 = doc.create_xml_element("h1", SVG, vec![]);
    doc.append_child(body, svg_h1).unwrap();
    assert_eq!(heading_level(&doc, svg_h1), None);
    // A low-level inert XML element with lexical `xmlns` declarations resolves its namespace
    // the way namespace selectors do.
    let lex_h1 = doc.create_element_in("h1", Namespace::Xml, vec![]);
    doc.append_child(body, lex_h1).unwrap();
    let wrapper = doc.create_element_in(
        "wrapper",
        Namespace::Xml,
        vec![
            Attribute::new("xmlns", XHTML),
            Attribute::new("headingoffset", "1"),
        ],
    );
    let xh = doc.create_element_in("xh1", Namespace::Xml, vec![Attribute::new("xmlns", XHTML)]);
    // `wrapper` is XHTML-namespaced through its default namespace, so its headingoffset applies;
    // keep the heading itself unprefixed in the XHTML namespace.
    let inner = doc.create_element_in("h2", Namespace::Xml, vec![]);
    doc.append_child(wrapper, inner).unwrap();
    doc.append_child(body, wrapper).unwrap();
    let _ = (&lex_h1, &xh);
    assert_eq!(heading_level(&doc, wrapper), None);
    assert_eq!(heading_level(&doc, inner), Some(3));
    let _ = xh;
}

#[test]
fn specificity_is_a_class_and_heading_wins_over_a_type_selector() {
    let mut doc = Document::new();
    let root = doc.root();
    let html = el(&mut doc, root, "html", &[]);
    let body = el(&mut doc, html, "body", &[]);
    let h1 = el(&mut doc, body, "h1", &[("id", "x")]);
    let st = only(&doc, "h1{width:2px} :heading{width:1px}");
    assert_eq!(width(&st, h1), Some(1.0));
    let st = only(&doc, "h1{width:2px} :heading(1){width:1px}");
    assert_eq!(width(&st, h1), Some(1.0));
    let st = only(&doc, "h1:heading{width:1px} h1#x{width:2px}");
    assert_eq!(width(&st, h1), Some(2.0));
}

#[test]
fn queries_match_heading_levels() {
    let doc = lode_html::parse(
        "<!doctype html><body><div headingoffset=2><h1 id=a></h1><h2 id=b></h2></div>
         <h1 id=c></h1><h3 id=d></h3>",
    );
    let ids = |css: &str| -> Vec<String> {
        let list = SelectorList::parse(css).unwrap();
        list.select(&doc, doc.root(), false)
            .unwrap()
            .into_iter()
            .map(|n| doc.element(n).unwrap().attr("id").unwrap().to_string())
            .collect()
    };
    assert_eq!(ids(":heading"), ["a", "b", "c", "d"]);
    assert_eq!(ids(":heading(3)"), ["a", "d"]);
    assert_eq!(ids(":heading(4)"), ["b"]);
    assert_eq!(ids(":heading(1)"), ["c"]);
    assert_eq!(ids(":heading(1, 3)"), ["a", "c", "d"]);
    assert_eq!(ids(":heading(7)"), Vec::<String>::new());
    assert_eq!(ids("div > :heading(4)"), ["b"]);
}

#[test]
fn live_attribute_changes_restyle_descendants_incrementally() {
    let mut doc = lode_html::parse(
        "<!doctype html><body><div id=wrap headingoffset=1><h1 id=a></h1>
         <section><h2 id=b></h2></section></div><h1 id=c></h1>",
    );
    let sheet = parse_stylesheet(
        ":heading(1){width:11px} :heading(2){width:12px} :heading(3){width:13px} \
         :heading(4){width:14px} :heading(9){width:19px}",
        Origin::Author,
    );
    let vp = Viewport {
        width: 200.0,
        height: 100.0,
        device_pixel_ratio: 1.0,
    };
    let sheets: Vec<&Stylesheet> = vec![user_agent_stylesheet(), &sheet];
    let mut styled = compute_styles_with_containers(&doc, &sheets, vp, &ContainerSizes::new());
    let id = |doc: &Document, name: &str| {
        doc.descendants(doc.root())
            .find(|&n| doc.element(n).and_then(|e| e.attr("id")) == Some(name))
            .unwrap_or_else(|| panic!("no #{name}"))
    };
    let wrap = id(&doc, "wrap");
    let a = id(&doc, "a");
    let b = id(&doc, "b");
    let c = id(&doc, "c");
    assert_eq!(width(&styled, a), Some(12.0));
    assert_eq!(width(&styled, b), Some(13.0));
    doc.enable_mutation_log();
    doc.take_mutations();
    for (attrs, expected_a, expected_b) in [
        (vec![("headingoffset", "2")], 13.0, 14.0),
        (
            vec![("headingoffset", "1"), ("headingreset", "")],
            12.0,
            13.0,
        ),
        (vec![], 11.0, 12.0),
        (vec![("headingoffset", "8")], 19.0, 19.0),
    ] {
        for name in ["headingoffset", "headingreset"] {
            doc.remove_attribute(wrap, name);
        }
        for &(name, value) in &attrs {
            doc.set_attribute(wrap, name, value);
        }
        let batch = doc.take_mutations();
        let roots = roots_from_mutations(&doc, &batch).expect("roots");
        restyle(&doc, &sheets, vp, &mut styled, &roots).expect("incremental restyle");
        let full = compute_styles_with_containers(&doc, &sheets, vp, &ContainerSizes::new());
        assert_eq!(
            styled.first_difference(&full, &doc),
            None,
            "incremental lost up with the full restyle"
        );
        assert_eq!(width(&styled, a), Some(expected_a), "h1 under {attrs:?}");
        assert_eq!(width(&styled, b), Some(expected_b), "h2 under {attrs:?}");
        assert_eq!(width(&styled, c), Some(11.0));
    }
}

#[test]
fn xmlns_changes_on_xml_headings_restyle_incrementally() {
    let mut doc = Document::new();
    let root = doc.root();
    let html = el(&mut doc, root, "html", &[]);
    let body = el(&mut doc, html, "body", &[]);
    let item = doc.create_element_in("h1", Namespace::Xml, vec![Attribute::new("xmlns", "urn:x")]);
    doc.append_child(body, item).unwrap();
    let sheet = parse_stylesheet(":heading(1){width:1px}", Origin::Author);
    let vp = Viewport {
        width: 200.0,
        height: 100.0,
        device_pixel_ratio: 1.0,
    };
    let sheets: Vec<&Stylesheet> = vec![user_agent_stylesheet(), &sheet];
    let mut styled = compute_styles_with_containers(&doc, &sheets, vp, &ContainerSizes::new());
    assert_eq!(width(&styled, item), None);
    doc.enable_mutation_log();
    doc.take_mutations();
    assert!(doc.set_attribute(item, "xmlns", XHTML));
    let batch = doc.take_mutations();
    let roots = roots_from_mutations(&doc, &batch).expect("roots");
    restyle(&doc, &sheets, vp, &mut styled, &roots).expect("incremental restyle");
    let full = compute_styles_with_containers(&doc, &sheets, vp, &ContainerSizes::new());
    assert_eq!(styled.first_difference(&full, &doc), None);
    assert_eq!(width(&styled, item), Some(1.0));
}

#[test]
fn deep_and_hostile_input_is_bounded() {
    // A deep chain of offsets: the first heading level walk caches every ancestor, and the
    // parser bounds the offset list.
    let mut doc = Document::new();
    let root = doc.root();
    let mut parent = el(&mut doc, root, "html", &[]);
    for i in 0..5_000 {
        let value = if i % 3 == 0 { "1" } else { "0" };
        parent = el(&mut doc, parent, "div", &[("headingoffset", value)]);
    }
    let h1 = el(&mut doc, parent, "h1", &[]);
    assert_eq!(heading_level(&doc, h1), Some(9));
    // A huge headingoffset value and a long list of levels.
    let huge = format!("{}9", "0".repeat(20_000));
    let mut attrs = vec![("headingoffset", huge.as_str())];
    let mut doc2 = Document::new();
    let r2 = doc2.root();
    let html2 = el(&mut doc2, r2, "html", &[]);
    let body2 = el(&mut doc2, html2, "body", &[]);
    let d = el(&mut doc2, body2, "div", attrs.split_off(0).as_slice());
    let h = el(&mut doc2, d, "h1", &[]);
    assert_eq!(heading_level(&doc2, h), Some(9));
    let mut list = String::new();
    for i in 0..600 {
        if i > 0 {
            list.push(',');
        }
        list.push_str(&format!("{}", i));
    }
    let css = format!(":heading({list}) {{ width: 1px }}");
    // More than 512 selector nodes: the selector is dropped, without panicking.
    assert!(SelectorList::parse(&format!(":heading({list})")).is_err());
    let _ = only(&doc2, &css);
    // A list within the cap still parses.
    let ok: String = (1..=100)
        .map(|i| i.to_string())
        .collect::<Vec<_>>()
        .join(",");
    assert!(SelectorList::parse(&format!(":heading({ok})")).is_ok());
}
