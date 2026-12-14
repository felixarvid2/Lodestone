//! `:lang()` through the cascade: the content language of an element, RFC 4647 extended
//! filtering, specificity, invalid forms and hostile input.

use lode_css::*;
use lode_dom::{Attribute, Document, NodeId};

fn el(doc: &mut Document, parent: NodeId, name: &str, attrs: &[(&str, &str)]) -> NodeId {
    let a = attrs.iter().map(|(k, v)| Attribute::new(*k, *v)).collect();
    let n = doc.create_element(name, a);
    doc.append_child(parent, n).unwrap();
    n
}

fn only(d: &Document, css: &str) -> StyledDocument {
    let s = parse_stylesheet(css, Origin::Author);
    compute_styles(d, &[&s])
}

fn width(st: &StyledDocument, n: NodeId) -> LengthPercentageAuto {
    st.get(n).unwrap().width.clone()
}

fn autow(st: &StyledDocument, n: NodeId) -> bool {
    width(st, n) == LengthPercentageAuto::Auto
}

/// html[lang=en-US] > body > (div > span[lang=fr-CH] > em, i[xml:lang=de-DE]).
struct Page {
    doc: Document,
    body: NodeId,
    div: NodeId,
    span: NodeId,
    em: NodeId,
    i: NodeId,
}

fn page() -> Page {
    let mut doc = Document::new();
    let root = doc.root();
    let html = el(&mut doc, root, "html", &[("lang", "en-US")]);
    let body = el(&mut doc, html, "body", &[]);
    let div = el(&mut doc, body, "div", &[]);
    let span = el(&mut doc, div, "span", &[("lang", "fr-CH")]);
    let em = el(&mut doc, span, "em", &[]);
    let i = el(&mut doc, div, "i", &[("xml:lang", "de-DE")]);
    Page {
        doc,
        body,
        div,
        span,
        em,
        i,
    }
}

#[test]
fn the_content_language_is_inherited_and_overridden() {
    let pg = page();
    let st = only(
        &pg.doc,
        "body:lang(en){width:1px} body:lang(en-US){height:2px} div:lang(en-US){height:3px}\
         span:lang(fr){width:4px} em:lang(fr-CH){width:5px} em:lang(en){width:6px}\
         i:lang(de-DE){width:7px} span:lang(\"*-CH\"){height:8px}",
    );
    // `body` inherits `en-US` from `html`; `div` does too.
    assert_eq!(width(&st, pg.body), LengthPercentageAuto::Px(1.0));
    assert_eq!(
        st.get(pg.body).unwrap().height,
        LengthPercentageAuto::Px(2.0)
    );
    assert_eq!(
        st.get(pg.div).unwrap().height,
        LengthPercentageAuto::Px(3.0)
    );
    // The nearest `lang` attribute wins for `span` and its subtree.
    assert_eq!(width(&st, pg.span), LengthPercentageAuto::Px(4.0));
    assert_eq!(width(&st, pg.em), LengthPercentageAuto::Px(5.0));
    assert_eq!(
        st.get(pg.span).unwrap().height,
        LengthPercentageAuto::Px(8.0),
        "`*-CH` matches `fr-CH`"
    );
    // `xml:lang` is read too.
    assert_eq!(width(&st, pg.i), LengthPercentageAuto::Px(7.0));
}

#[test]
fn a_later_lang_rule_wins_by_cascade_order() {
    let pg = page();
    let st = only(&pg.doc, ":lang(fr){width:1px} span:lang(fr-CH){width:2px}");
    assert_eq!(width(&st, pg.span), LengthPercentageAuto::Px(2.0));
    let st = only(&pg.doc, "span:lang(fr-CH){width:2px} :lang(fr){width:1px}");
    assert_eq!(
        width(&st, pg.span),
        LengthPercentageAuto::Px(2.0),
        "the type selector gives `span:lang(fr-CH)` higher specificity"
    );
}

#[test]
fn an_empty_lang_is_an_unknown_language() {
    let mut doc = Document::new();
    let root = doc.root();
    let html = el(&mut doc, root, "html", &[("lang", "en")]);
    let p = el(&mut doc, html, "p", &[("lang", "")]);
    let span = el(&mut doc, p, "span", &[]);
    let st = only(&doc, "p:lang(en){width:1px} span:lang(en){height:1px}");
    // `p` does not take the `html` language, and `span` does not inherit one.
    assert!(autow(&st, p));
    assert_eq!(st.get(span).unwrap().height, LengthPercentageAuto::Auto);
}

#[test]
fn invalid_lang_selectors_drop_the_rule() {
    let pg = page();
    for css in [
        ":lang(){width:1px}",
        ":lang(fr,){width:2px}",
        ":lang(2){width:3px}",
        ":lang(.x){width:4px}",
        ":lang(fr{width:5px}",
    ] {
        let st = only(&pg.doc, css);
        assert!(autow(&st, pg.span), "{css}");
    }
    // A list of many ranges is unforgiving and works after the cap is respected.
    let st = only(&pg.doc, ":is(:lang(), span){width:9px}");
    assert_eq!(width(&st, pg.span), LengthPercentageAuto::Px(9.0));
}

#[test]
fn hostile_lang_input_stays_bounded() {
    // A huge single range and a huge range list, on a deep tree, must not panic and must
    // terminate. The range list is capped (each range is a selector node).
    let mut doc = Document::new();
    let root = doc.root();
    let html = el(&mut doc, root, "html", &[("lang", "en-US")]);
    let mut parent = html;
    for _ in 0..3_000 {
        parent = el(&mut doc, parent, "div", &[]);
    }
    let huge = "a".repeat(50_000);
    let mut list = String::from("fr");
    for i in 0..300 {
        list.push_str(&format!(", r{i}"));
    }
    let css = format!(
        "div:lang({huge}){{width:1px}} div:lang({list}){{height:1px}} \
         div:lang(en) > div:lang(\"{huge}-US\"){{max-width:1px}}"
    );
    let st = only(&doc, &css);
    // The ranges all fail; the walk completes and nothing is styled.
    assert!(autow(&st, parent));
}

#[test]
fn lang_in_a_light_sibling_lookup_is_budgeted() {
    // Each level has a `p` followed by a `div`; `p:lang(fr) + div` matches `p` through a
    // light element, whose language lookup walks up the tree. A deeper tree is cut off by the
    // shared match budget instead of going quadratic, and the walk always terminates.
    let mut doc = Document::new();
    let root = doc.root();
    let mut parent = el(&mut doc, root, "html", &[("lang", "fr")]);
    let mut divs = Vec::with_capacity(4_000);
    for _ in 0..4_000 {
        el(&mut doc, parent, "p", &[]);
        let div = el(&mut doc, parent, "div", &[]);
        divs.push(div);
        parent = div;
    }
    let st = only(&doc, "p:lang(fr) + div{width:1px}");
    assert_eq!(width(&st, divs[0]), LengthPercentageAuto::Px(1.0));
    // It terminates; the innermost divs may or may not match once the budget is spent.
    let _ = width(&st, divs[3_999]);
}

#[test]
fn an_overlong_inherited_lang_is_not_rescanned_per_range() {
    // A 60 KB `lang` on the root, inherited by 1 000 elements, each tested against 300
    // ranges: the tag used to be rescanned for every element and range (hours of work). It is
    // now truncated to 256 bytes and 32 subtags (RFC 5646 §4.4.2) and split once per test.
    let start = std::time::Instant::now();
    let mut doc = Document::new();
    let root = doc.root();
    let tag = format!("a-xx{}", "-bb".repeat(20_000));
    let html = el(&mut doc, root, "html", &[("lang", &tag)]);
    let body = el(&mut doc, html, "body", &[]);
    let ps: Vec<NodeId> = (0..1_000).map(|_| el(&mut doc, body, "p", &[])).collect();
    let ranges: Vec<String> = (0..300).map(|i| format!("a-zz{i}")).collect();
    let css = format!(
        "p:lang({}){{width:1px}} p:lang(a-bb){{height:2px}} p:lang(\"*-xx\"){{color:blue}}",
        ranges.join(", ")
    );
    let st = only(&doc, &css);
    let e = start.elapsed();
    assert!(e < std::time::Duration::from_secs(10), "took {e:?}");
    for p in [ps[0], ps[999]] {
        assert!(autow(&st, p));
        let s = st.get(p).unwrap();
        // The kept prefix still matches.
        assert_eq!(s.height, LengthPercentageAuto::Px(2.0));
        assert_eq!(s.color, Color::rgb(0, 0, 255));
    }
}
