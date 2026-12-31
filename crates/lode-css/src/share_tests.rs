//! Style sharing (see `cascade::ShareEntry`): every computed style, pseudo-element style and
//! first-line, first-letter and selection style must be the same with sharing on and off. The
//! negative tests each give elements that would share but for one input, and check that the
//! input is honoured.

use lode_dom::{Attribute, Document, NodeId};

use crate::cascade::run_share_counts;
use crate::{
    Color, ContainerSizes, Direction, Origin, PseudoElement, StyledDocument, Viewport,
    parse_stylesheet,
};

fn el(doc: &mut Document, parent: NodeId, name: &str, attrs: &[(&str, &str)]) -> NodeId {
    let a = attrs.iter().map(|(k, v)| Attribute::new(*k, *v)).collect();
    let n = doc.create_element(name, a);
    doc.append_child(parent, n).unwrap();
    n
}

fn text(doc: &mut Document, parent: NodeId, t: &str) {
    let n = doc.create_text(t);
    doc.append_child(parent, n).unwrap();
}

fn skeleton() -> (Document, NodeId) {
    let mut d = Document::new();
    let root = d.root();
    let html = el(&mut d, root, "html", &[]);
    let body = el(&mut d, html, "body", &[]);
    (d, body)
}

/// Everything the cascade stores for `n`, formatted (`Debug` tells `-0.0` from `0.0`).
fn dump(st: &StyledDocument, n: NodeId) -> String {
    let mut s = format!("{:?}", st.get(n));
    for which in [
        PseudoElement::Before,
        PseudoElement::After,
        PseudoElement::Marker,
        PseudoElement::Placeholder,
    ] {
        s.push_str(&format!("|{which:?} {:?}", st.pseudo(n, which)));
        s.push_str(&format!("|fl {:?}", st.first_line_pseudo(n, which)));
    }
    if let Some(base) = st.get(n) {
        s.push_str(&format!("|letter {:?}", st.first_letter_style(n, base)));
    }
    s.push_str(&format!("|line {:?}", st.first_line(n)));
    s.push_str(&format!("|sel {:?}", st.selection_style(n)));
    s.push_str(&format!("|tt {:?}", st.target_text_style(n)));
    // The stored custom properties (`getComputedStyle(el).getPropertyValue('--x')`).
    for name in [
        "--c", "--d", "--gap", "--r0", "--r19", "--z", "--ni", "--size",
    ] {
        s.push_str(&format!("|{name} {:?}", st.custom_property(n, name)));
    }
    s
}

/// Styles `d` with and without sharing, checks that every node got the same result, and returns
/// the shared result and the number of elements that took a shared result.
fn check(d: &Document, css: &str) -> (StyledDocument, u64) {
    let sheet = parse_stylesheet(css, Origin::Author);
    let ua = crate::user_agent_stylesheet();
    let sheets = [ua, &sheet];
    let vp = Viewport::default();
    let (shared, tried, hits) = run_share_counts(d, &sheets, vp, true);
    let (plain, tried_off, hits_off) = run_share_counts(d, &sheets, vp, false);
    assert_eq!((tried_off, hits_off), (0, 0));
    assert!(hits <= tried);
    for n in d.descendants(d.root()) {
        assert_eq!(dump(&shared, n), dump(&plain, n), "{n:?}");
    }
    (shared, hits)
}

fn color(st: &StyledDocument, n: NodeId) -> Color {
    st.get(n).unwrap().color
}

const RED: Color = Color::rgb(255, 0, 0);
const GREEN: Color = Color::rgb(0, 128, 0);

#[test]
fn siblings_with_the_same_rules_share() {
    let (mut d, body) = skeleton();
    let mut ps = Vec::new();
    for _ in 0..50 {
        let p = el(&mut d, body, "p", &[("class", "a")]);
        text(&mut d, p, "text ");
        el(&mut d, p, "em", &[]);
        ps.push(p);
    }
    let (st, hits) = check(
        &d,
        ".a { color: red; margin: 1em } em { font-weight: bold } p::before { content: 'x' }",
    );
    // 49 paragraphs and 49 of the `em` (cousins: their parents are copies).
    assert!(hits >= 98, "{hits}");
    assert_eq!(color(&st, ps[49]), RED);
    assert!(st.pseudo(ps[49], PseudoElement::Before).is_some());
}

#[test]
fn different_rules_are_not_shared() {
    // Classes, attribute selectors and structural pseudo-classes all change the matched rules.
    let (mut d, body) = skeleton();
    let a = el(&mut d, body, "p", &[("class", "a")]);
    let b = el(&mut d, body, "p", &[("class", "b")]);
    let c = el(&mut d, body, "p", &[("data-x", "1")]);
    let e = el(&mut d, body, "p", &[]);
    let (st, _) = check(
        &d,
        "p { color: green } .b { color: red } [data-x] { color: blue } p:last-child { color: red }",
    );
    assert_eq!(color(&st, a), GREEN);
    assert_eq!(color(&st, b), RED);
    assert_eq!(color(&st, c), Color::rgb(0, 0, 255));
    assert_eq!(color(&st, e), RED);
}

#[test]
fn structural_and_state_pseudo_classes_are_honoured() {
    let (mut d, body) = skeleton();
    let mut items = Vec::new();
    for i in 0..6 {
        let p = el(&mut d, body, "p", &[]);
        if i == 3 {
            el(&mut d, p, "b", &[]);
        } else if i != 4 {
            text(&mut d, p, "t");
        }
        items.push(p);
    }
    let lang = el(&mut d, body, "p", &[("lang", "fr")]);
    let _rtl = el(&mut d, body, "p", &[("dir", "rtl")]);
    let checked = el(
        &mut d,
        body,
        "input",
        &[("type", "checkbox"), ("checked", "")],
    );
    let unchecked = el(&mut d, body, "input", &[("type", "checkbox")]);
    let hovered = el(&mut d, body, "p", &[]);
    let plain = el(&mut d, body, "p", &[]);
    d.set_hover(Some(hovered));
    let (st, hits) = check(
        &d,
        "p { color: green } p:nth-child(2n) { color: red } p:has(> b) { color: blue } \
         p:lang(fr) { color: purple } p:dir(rtl) { color: navy } \
         input:checked { width: 50px } p:hover { color: maroon }",
    );
    assert!(hits > 0);
    assert_eq!(color(&st, items[0]), GREEN);
    assert_eq!(color(&st, items[1]), RED);
    assert_eq!(color(&st, items[2]), GREEN);
    assert_eq!(color(&st, items[3]), RED);
    assert_eq!(color(&st, lang), Color::rgb(128, 0, 128));
    assert_ne!(
        st.get(checked).unwrap().width,
        st.get(unchecked).unwrap().width
    );
    assert_ne!(color(&st, hovered), color(&st, plain));
}

#[test]
fn the_style_attribute_is_honoured() {
    let (mut d, body) = skeleton();
    let a = el(&mut d, body, "p", &[("style", "color: red")]);
    let b = el(&mut d, body, "p", &[("style", "color: blue")]);
    let c = el(&mut d, body, "p", &[("style", "color: blue")]);
    let e = el(&mut d, body, "p", &[]);
    let (st, hits) = check(&d, "p { color: green }");
    assert_eq!(color(&st, a), RED);
    assert_eq!(color(&st, b), Color::rgb(0, 0, 255));
    assert_eq!(color(&st, c), Color::rgb(0, 0, 255));
    assert_eq!(color(&st, e), GREEN);
    // `c` takes `b`'s result: the same attribute text.
    assert_eq!(hits, 1);
}

#[test]
fn presentational_hints_are_honoured() {
    let (mut d, body) = skeleton();
    let a = el(&mut d, body, "img", &[("width", "10")]);
    let b = el(&mut d, body, "img", &[("width", "20")]);
    let table = el(&mut d, body, "table", &[("cellpadding", "3")]);
    let tr = el(&mut d, table, "tr", &[]);
    let c1 = el(&mut d, tr, "td", &[]);
    let table2 = el(&mut d, body, "table", &[("cellpadding", "7")]);
    let tr2 = el(&mut d, table2, "tr", &[]);
    let c2 = el(&mut d, tr2, "td", &[]);
    let (st, _) = check(&d, "");
    assert_ne!(st.get(a).unwrap().width, st.get(b).unwrap().width);
    assert_ne!(
        st.get(c1).unwrap().padding.top,
        st.get(c2).unwrap().padding.top
    );
}

#[test]
fn block_alignment_hints_are_shared_only_when_equivalent() {
    use crate::TextAlign;

    let (mut d, body) = skeleton();
    let center = el(&mut d, body, "h2", &[("align", "CenTer")]);
    let right = el(&mut d, body, "h2", &[("align", "right")]);
    let invalid = el(&mut d, body, "h2", &[("align", "left;color:red")]);
    let plain = el(&mut d, body, "h2", &[]);
    let parent = el(&mut d, body, "div", &[("align", "justify")]);
    let child = el(&mut d, parent, "span", &[]);
    let overridden = el(&mut d, parent, "p", &[("align", "center")]);
    let (st, _) = check(&d, "p { text-align: left }");
    let align = |n| st.get(n).unwrap().text_align;
    assert_eq!(align(center), TextAlign::Center);
    assert_eq!(align(right), TextAlign::Right);
    assert_eq!(align(child), TextAlign::Justify);
    assert_eq!(align(overridden), TextAlign::Left);
    assert_eq!(align(invalid), align(plain));
    assert_eq!(color(&st, invalid), color(&st, plain));
}

#[test]
fn nested_lists_drop_only_the_default_vertical_margins() {
    let (mut d, body) = skeleton();
    let outer = el(&mut d, body, "ul", &[]);
    let li = el(&mut d, outer, "li", &[]);
    let inner = el(&mut d, li, "ol", &[]);
    let item = el(&mut d, inner, "li", &[]);
    let deep = el(&mut d, item, "ul", &[]);
    let (st, _) = check(&d, "ol { margin-bottom: 1em }");
    let get = |n| st.get(n).unwrap();
    assert_ne!(get(outer).margin.top, get(inner).margin.top);
    assert_eq!(get(outer).margin.bottom, get(inner).margin.bottom);
    assert_eq!(get(deep).margin.bottom, get(inner).margin.top);
    assert_eq!(get(deep).padding.left, get(outer).padding.left);
}

#[test]
fn cousins_need_the_same_parent_result() {
    let (mut d, body) = skeleton();
    let a = el(&mut d, body, "div", &[("class", "a")]);
    let sa = el(&mut d, a, "span", &[]);
    let b = el(&mut d, body, "div", &[("class", "b")]);
    let sb = el(&mut d, b, "span", &[]);
    let c = el(&mut d, body, "div", &[("class", "a")]);
    let sc = el(&mut d, c, "span", &[]);
    let (st, hits) = check(&d, ".a { color: red } .b { color: green }");
    assert_eq!(color(&st, sa), RED);
    assert_eq!(color(&st, sb), GREEN);
    assert_eq!(color(&st, sc), RED);
    // `c` takes `a`'s result, and then `sc` takes `sa`'s.
    assert_eq!(hits, 2);
}

#[test]
fn custom_properties_are_honoured() {
    let (mut d, body) = skeleton();
    let a = el(&mut d, body, "div", &[("style", "--c: red")]);
    let sa = el(&mut d, a, "span", &[]);
    let b = el(&mut d, body, "div", &[("style", "--c: green")]);
    let sb = el(&mut d, b, "span", &[]);
    let x = el(&mut d, body, "div", &[("class", "x")]);
    let sx = el(&mut d, x, "span", &[]);
    let y = el(&mut d, body, "div", &[("class", "x")]);
    let sy = el(&mut d, y, "span", &[]);
    let (st, hits) = check(
        &d,
        "span { color: var(--c, blue) } .x { --c: red; --d: var(--c) }",
    );
    assert_eq!(color(&st, sa), RED);
    assert_eq!(color(&st, sb), GREEN);
    assert_eq!(color(&st, sx), RED);
    assert_eq!(color(&st, sy), RED);
    assert!(hits >= 2, "{hits}");
}

#[test]
fn dir_auto_is_never_shared() {
    // The direction of `dir=auto` comes from the text after the cascade, and children inherit
    // it: the second paragraph and its child must not take the first ones' results.
    let (mut d, body) = skeleton();
    let a = el(&mut d, body, "p", &[("dir", "auto")]);
    text(&mut d, a, "abc");
    let sa = el(&mut d, a, "span", &[]);
    let b = el(&mut d, body, "p", &[("dir", "auto")]);
    text(&mut d, b, "\u{05d0}\u{05d1}");
    let sb = el(&mut d, b, "span", &[]);
    let (st, _) = check(&d, "");
    assert_eq!(st.get(sa).unwrap().direction, Direction::Ltr);
    assert_eq!(st.get(sb).unwrap().direction, Direction::Rtl);
}

#[test]
fn first_line_rules_turn_sharing_off() {
    let (mut d, body) = skeleton();
    let mut spans = Vec::new();
    for _ in 0..3 {
        let p = el(&mut d, body, "p", &[]);
        let s = el(&mut d, p, "span", &[]);
        text(&mut d, s, "word");
        spans.push(s);
    }
    let (st, hits) = check(
        &d,
        "p::first-line { color: red } span { font-weight: bold }",
    );
    assert_eq!(hits, 0);
    assert!(st.first_line(spans[2]).is_some());
}

#[test]
fn pseudo_elements_are_computed_per_element() {
    let (mut d, body) = skeleton();
    let a = el(&mut d, body, "li", &[("data-x", "one")]);
    let b = el(&mut d, body, "li", &[("data-x", "two")]);
    let (st, hits) = check(
        &d,
        "li::before { content: attr(data-x) } li::marker { color: red } \
         li::first-letter { color: blue } li::selection { color: green }",
    );
    assert_eq!(hits, 1);
    assert!(st.pseudo(a, PseudoElement::Before).is_some());
    assert!(st.pseudo(b, PseudoElement::Before).is_some());
    assert!(st.pseudo(b, PseudoElement::Marker).is_some());
    assert!(st.selection_style(b).is_some());
}

#[test]
fn container_query_units_are_honoured() {
    // Two equal grid items that are containers of different sizes: their children would share
    // (the parents' results are copies) but for the container query units.
    let (mut d, body) = skeleton();
    let g = el(&mut d, body, "div", &[("class", "g")]);
    let c1 = el(&mut d, g, "div", &[("class", "c")]);
    let k1 = el(&mut d, c1, "p", &[]);
    let c2 = el(&mut d, g, "div", &[("class", "c")]);
    let k2 = el(&mut d, c2, "p", &[]);
    let mut sizes = ContainerSizes::new();
    sizes.insert(c1, 100.0, 50.0);
    sizes.insert(c2, 200.0, 50.0);
    let sheet = parse_stylesheet(
        ".g { display: grid } .c { container-type: inline-size } p { width: 50cqw } \
         @container (min-width: 150px) { p { color: red } }",
        Origin::Author,
    );
    let ua = crate::user_agent_stylesheet();
    let sheets = [ua, &sheet];
    let vp = Viewport::default();
    let shared = crate::cascade::run(
        &d,
        &sheets,
        vp,
        &sizes,
        &crate::NoFontMetrics,
        crate::Environment::default(),
    );
    let plain = crate::cascade::run_unshared(
        &d,
        &sheets,
        vp,
        &sizes,
        &crate::NoFontMetrics,
        crate::Environment::default(),
    );
    for n in d.descendants(d.root()) {
        assert_eq!(dump(&shared, n), dump(&plain, n), "{n:?}");
    }
    assert_ne!(shared.get(k1).unwrap().width, shared.get(k2).unwrap().width);
    assert_ne!(color(&shared, k1), color(&shared, k2));
    // Sizes on the same side of the query: only `cqw` tells the children apart.
    let mut near = ContainerSizes::new();
    near.insert(c1, 100.0, 50.0);
    near.insert(c2, 120.0, 50.0);
    let shared = crate::cascade::run(
        &d,
        &sheets,
        vp,
        &near,
        &crate::NoFontMetrics,
        crate::Environment::default(),
    );
    let plain = crate::cascade::run_unshared(
        &d,
        &sheets,
        vp,
        &near,
        &crate::NoFontMetrics,
        crate::Environment::default(),
    );
    for n in d.descendants(d.root()) {
        assert_eq!(dump(&shared, n), dump(&plain, n), "{n:?}");
    }
    assert_ne!(shared.get(k1).unwrap().width, shared.get(k2).unwrap().width);
    // Same sizes: the second child takes the first one's result.
    let mut same = ContainerSizes::new();
    same.insert(c1, 100.0, 50.0);
    same.insert(c2, 100.0, 50.0);
    let st = crate::cascade::run(
        &d,
        &sheets,
        vp,
        &same,
        &crate::NoFontMetrics,
        crate::Environment::default(),
    );
    assert_eq!(st.get(k1).unwrap().width, st.get(k2).unwrap().width);
}

#[test]
fn custom_property_budget_runs_out_at_the_same_element() {
    // Each element copies 20 x 48 000 tokens (under the element allowance); the document
    // allowance (4M plus 64 per node) pays for 4 of the 100 siblings, whose `--r19` is valid
    // (so `width` is invalid: `auto`); the others fall back to `4px`. Sharing must charge the
    // same, so the same elements fall back.
    let (mut d, body) = skeleton();
    let mut divs = Vec::new();
    for _ in 0..100 {
        divs.push(el(&mut d, body, "div", &[]));
    }
    let mut css = String::from(":root { --x: ");
    css.push_str(&"a ".repeat(12_000));
    css.push_str("} div {");
    for i in 0..20 {
        css.push_str(&format!("--r{i}: var(--x) var(--x);"));
    }
    css.push_str("width: var(--r19, 4px) }");
    let (st, hits) = check(&d, &css);
    let first = &st.get(divs[0]).unwrap().width;
    let last = &st.get(divs[99]).unwrap().width;
    assert_eq!(*first, crate::LengthPercentageAuto::Auto);
    assert_ne!(first, last, "the budget must run out within the test");
    assert!(hits > 0);
}

/// `div.b > (p.a[data-k=1] > em + "text", span, a, ul > li + li)`, with one change for
/// `variant` 1 to 7 (the others are unchanged copies).
fn stamp(d: &mut Document, parent: NodeId, variant: u64) -> NodeId {
    let outer_class = if variant == 1 { "x" } else { "b" };
    let outer: &[(&str, &str)] = match variant {
        2 => &[("class", "b"), ("dir", "rtl")],
        3 => &[("class", "b"), ("lang", "de")],
        4 => &[("class", "b"), ("style", "--size: 5px")],
        _ => &[("class", outer_class)],
    };
    let top = el(d, parent, "div", outer);
    let p_attrs: &[(&str, &str)] = match variant {
        5 => &[("class", "a"), ("data-k", "2")],
        6 => &[("class", "a"), ("data-k", "1"), ("style", "color: blue")],
        _ => &[("class", "a"), ("data-k", "1")],
    };
    let p = el(d, top, "p", p_attrs);
    el(d, p, "em", &[]);
    if variant != 7 {
        text(d, p, "text");
    }
    el(d, top, "span", &[]);
    el(d, top, "a", &[]);
    let ul = el(d, top, "ul", &[]);
    el(d, ul, "li", &[]);
    el(d, ul, "li", &[("class", "x")]);
    top
}

/// A small deterministic generator (xorshift).
struct Rng(u64);

impl Rng {
    fn next(&mut self) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0
    }
    fn pick<'a>(&mut self, xs: &[&'a str]) -> &'a str {
        xs[(self.next() % xs.len() as u64) as usize]
    }
}

#[test]
fn generated_documents_style_the_same_with_and_without_sharing() {
    const CSS: &str = "
        :root { --gap: 4px; --c: teal }
        p { margin: var(--gap) 0; color: var(--c) }
        .a { color: red } .b { font-size: 1.5em } .a.b { padding: 1em }
        [data-k] { border: 1px solid } [data-k=\"2\"] { border-color: blue }
        li:nth-child(odd) { background: #eee } li:first-child { font-weight: bold }
        li:last-child::after { content: '.' } p::before { content: attr(data-k) }
        div:has(> .a) { outline: 1px solid } span:empty { display: inline-block; width: 3px }
        :lang(de) { quotes: '<' '>' } em { font-style: normal; --c: navy }
        .x { --gap: 1rem } .x p { letter-spacing: -0px } td { padding: 2px }
        @media (min-width: 100px) { .b em { color: green } }
        @layer base { span { color: gray } } span.a { color: black }
        input:checked + span { color: orange } a:hover { color: purple }
        ul > li::marker { color: maroon } .c::first-letter { font-size: 2em }
        @property --ni { syntax: '<length>'; inherits: false; initial-value: 3px }
        @property --size { syntax: '<length>'; inherits: true; initial-value: 1em }
        div { --ni: 2em; --size: 2rem } span { width: var(--ni); height: var(--size) }
        @scope (.x) to (.c) { em { color: lime } p { border-width: 3px } }
        .b span { color: red !important } td.a { color: revert } li.x { margin: revert-layer }
        [dir=rtl] em, [dir=rtl] span { margin-inline-start: 1em; padding-inline-end: 2rem }
        div.b > p { font-size: 0.8em; line-height: 1.2em } a { text-indent: -0em }
    ";
    let tags = [
        "p", "div", "span", "em", "ul", "li", "a", "table", "td", "img", "input",
    ];
    let classes = ["", "", "a", "b", "a b", "x", "c"];
    let attrs = [
        "", "", "", "data-k=1", "data-k=2", "lang=de", "style", "dir=auto", "dir=rtl", "width",
    ];
    let mut total_hits = 0;
    for seed in 1..=12u64 {
        let mut rng = Rng(seed.wrapping_mul(0x9E37_79B9_7F4A_7C15));
        let (mut d, body) = skeleton();
        let mut open = vec![body];
        let mut all = Vec::new();
        for _ in 0..400 {
            let parent = open[(rng.next() % open.len() as u64) as usize];
            let tag = rng.pick(&tags);
            let mut a: Vec<(String, String)> = Vec::new();
            let class = rng.pick(&classes);
            if !class.is_empty() {
                a.push(("class".into(), class.into()));
            }
            match rng.pick(&attrs) {
                "" => {}
                "style" => a.push(("style".into(), "color: blue".into())),
                "width" => a.push(("width".into(), format!("{}", rng.next() % 3 + 1))),
                kv => {
                    let (k, v) = kv.split_once('=').unwrap();
                    a.push((k.into(), v.into()));
                }
            }
            if tag == "input" && rng.next().is_multiple_of(2) {
                a.push(("type".into(), "checkbox".into()));
                a.push(("checked".into(), String::new()));
            }
            let refs: Vec<(&str, &str)> = a.iter().map(|(k, v)| (&**k, &**v)).collect();
            let n = el(&mut d, parent, tag, &refs);
            if rng.next().is_multiple_of(3) {
                text(
                    &mut d,
                    n,
                    if rng.next().is_multiple_of(2) {
                        "abc"
                    } else {
                        "\u{05d0}"
                    },
                );
            }
            all.push(n);
            if open.len() < 30 && !matches!(tag, "img" | "input") {
                open.push(n);
            }
        }
        // Repeated subtrees, a few with one input changed: near-duplicates are what sharing
        // must tell apart.
        for _ in 0..40 {
            let parent = open[(rng.next() % open.len() as u64) as usize];
            let variant = rng.next() % 12;
            let n = stamp(&mut d, parent, variant);
            all.push(n);
        }
        d.set_hover(Some(all[(rng.next() % all.len() as u64) as usize]));
        let (_, hits) = check(&d, CSS);
        total_hits += hits;
    }
    assert!(total_hits > 800, "{total_hits}");
}

#[test]
fn rows_that_repeat_with_a_period_share() {
    let (mut d, body) = skeleton();
    for _ in 0..100 {
        let row = el(&mut d, body, "div", &[]);
        for class in ["a", "b", "c", "d", "e"] {
            el(&mut d, row, "span", &[("class", class)]);
        }
    }
    let (_, hits) = check(
        &d,
        "div:nth-child(5n) { color: red } div:nth-child(5n + 1) { color: green }
         div:nth-child(5n + 2) { color: blue } div:nth-child(5n + 3) { color: teal }
         .a { margin: 1px } .b { margin: 2px } .c { margin: 3px } .d { margin: 4px }",
    );
    assert_eq!(hits, 95 * 6);
}

#[test]
fn more_styles_than_the_cache_holds_share_what_is_used() {
    let (mut d, body) = skeleton();
    let most = crate::cascade::SHARE_CACHE_SIZE * 2;
    for i in 0..most {
        el(&mut d, body, "p", &[("style", &format!("width: {i}px"))]);
        el(&mut d, body, "i", &[]);
    }
    let (_, hits) = check(&d, "i { color: red }");
    assert_eq!(hits as usize, most - 1);
}

/// A SMIL animation gives the element other attribute values; those are sharing inputs, so the
/// animated element gets its own style while identical siblings still share.
#[test]
fn smil_animated_attributes_are_sharing_inputs() {
    let mut d = Document::new();
    let root = d.root();
    let html = el(&mut d, root, "html", &[]);
    let body = el(&mut d, html, "body", &[]);
    let svg = d.create_element_in("svg", lode_dom::Namespace::Svg, vec![]);
    d.append_child(body, svg).unwrap();
    let rects: Vec<NodeId> = (0..3)
        .map(|_| {
            let a = vec![
                Attribute::new("x", "1"),
                Attribute::new("width", "10"),
                Attribute::new("height", "10"),
                Attribute::new("fill", "red"),
            ];
            let n = d.create_element_in("rect", lode_dom::Namespace::Svg, a);
            d.append_child(svg, n).unwrap();
            n
        })
        .collect();
    let anim = d.create_element_in(
        "animate",
        lode_dom::Namespace::Svg,
        vec![
            Attribute::new("attributeName", "width"),
            Attribute::new("dur", "2s"),
            Attribute::new("values", "10;20"),
            Attribute::new("fill", "freeze"),
        ],
    );
    d.append_child(rects[2], anim).unwrap();
    d.set_smil_time(0.5);
    let (styles, hits) = check(&d, "");
    // The two plain rectangles share; the animated one is computed on its own.
    assert!(hits > 0, "plain siblings still share: {hits}");
    assert_eq!(
        styles.get(rects[0]).unwrap().width,
        crate::LengthPercentageAuto::Px(10.0)
    );
    assert_eq!(
        styles.get(rects[2]).unwrap().width,
        crate::LengthPercentageAuto::Px(12.5)
    );
    // At the next clock time the animated rectangle changes again, and matches plain sharing.
    d.set_smil_time(2.0);
    let (styles, _) = check(&d, "");
    assert_eq!(
        styles.get(rects[2]).unwrap().width,
        crate::LengthPercentageAuto::Px(20.0)
    );
    assert_eq!(
        styles.get(rects[0]).unwrap().width,
        crate::LengthPercentageAuto::Px(10.0)
    );
}
