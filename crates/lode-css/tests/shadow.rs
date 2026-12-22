//! Style sheets of shadow trees (CSS Scoping 1, CSS Shadow Parts 1): which tree a rule applies
//! in, `:host`, `::slotted()`, `::part()`, the order of the trees in the cascade and inheritance
//! through the flat tree.

use lode_css::*;
use lode_dom::{Document, NodeId};

/// Styles `html` with its own `<style>` elements; a shadow root is `<template shadowrootmode>`.
fn styled(html: &str) -> (Document, StyledDocument) {
    let doc = lode_html::parse(html);
    let own = author_stylesheets(&doc);
    let mut sheets = vec![user_agent_stylesheet()];
    sheets.extend(&own);
    let styles = compute_styles(&doc, &sheets);
    (doc, styles)
}

fn by_id(doc: &Document, id: &str) -> NodeId {
    doc.descendants(doc.root())
        .find(|&n| doc.element(n).and_then(|e| e.attr("id")) == Some(id))
        .unwrap_or_else(|| panic!("no #{id}"))
}

/// The `z-index` of each element: which rule won.
fn wins(html: &str, ids: &[&str]) -> Vec<Option<i32>> {
    let (doc, styles) = styled(html);
    ids.iter()
        .map(|id| styles.get(by_id(&doc, id)).and_then(|s| s.z_index))
        .collect()
}

#[test]
fn rules_apply_in_the_tree_of_their_sheet_only() {
    let html = "<style>p{z-index:1} .in{z-index:9} div p{z-index:2}</style>
        <p id=a class=in></p>
        <div><section id=h><template shadowrootmode=open>
            <style>p{z-index:3} .out p, div p, section p{z-index:8} #deep{z-index:4}</style>
            <p id=b class=in></p><i><p id=deep></p></i></template>
          <p id=light></p></section></div>
        <p id=c></p>";
    // `light` is in no slot: it is not rendered and has no style.
    assert_eq!(
        wins(html, &["a", "b", "deep", "light", "c"]),
        [Some(9), Some(3), Some(4), None, Some(1)]
    );
}

#[test]
fn the_user_agent_sheet_applies_everywhere_and_slots_have_no_box() {
    let (doc, styles) = styled(
        "<div id=h><template shadowrootmode=open><h1 id=t></h1><slot id=s></slot></template></div>",
    );
    let get = |id| styles.get(by_id(&doc, id)).unwrap();
    assert_eq!(get("t").display, Display::Block);
    assert_eq!(get("t").font_size, 32.);
    assert_eq!(get("s").display, Display::Contents);
}

#[test]
fn host_selectors_match_the_host_of_their_own_tree() {
    let host = |css: &str, page: &str| {
        let html = format!(
            "<style>{page}</style><main class=dark><div id=h class=x title=t>
             <template shadowrootmode=open><style>{css}</style><p id=p><b id=q></b></p></template>
             </div></main>"
        );
        wins(&html, &["h", "p", "q"])
    };
    let own = |css: &str| host(css, "")[0];
    assert_eq!(own(":host{z-index:1}"), Some(1));
    assert_eq!(own(":host(.x){z-index:1}"), Some(1));
    assert_eq!(own(":host(div.x[title]:not(.y)){z-index:1}"), Some(1));
    assert_eq!(own(":host(.y){z-index:1}"), None);
    assert_eq!(own(":host-context(.dark){z-index:1}"), Some(1));
    assert_eq!(own(":host-context(.light){z-index:1}"), None);
    assert_eq!(own(":is(:host, p){z-index:1}"), Some(1));
    assert_eq!(own(":host:not(:host(.y)){z-index:1}"), Some(1));
    assert_eq!(own(":host:has(b){z-index:1}"), Some(1));
    assert_eq!(own(":host:has(i){z-index:1}"), None);
    // The host has no other features from inside, and `:host` means nothing outside.
    for css in [
        "div",
        "*",
        ".x",
        "#h",
        ":host.x",
        ":root",
        ":not(.y)",
        "main :host",
    ] {
        assert_eq!(own(&format!("{css}{{z-index:1}}")), None, "{css}");
    }
    assert_eq!(host("", ":host, main :host{z-index:1}"), [None; 3]);
    // As an ancestor.
    assert_eq!(
        host(":host > p{z-index:1} :host b{z-index:2}", ""),
        [None, Some(1), Some(2)]
    );
    assert_eq!(
        host(
            ":host(.x) > p{z-index:1} :host > b{z-index:2} .x p{z-index:3}",
            ""
        ),
        [None, Some(1), None]
    );
    assert_eq!(
        host(":is(:host(.x) b){z-index:4}", ""),
        [None, None, Some(4)]
    );
}

#[test]
fn slotted_selectors_match_what_is_assigned() {
    let slotted = |css: &str| {
        wins(
            &format!(
                "<div id=h><template shadowrootmode=open><style>{css}</style>
                 <p class=w><slot name=n></slot></p><slot id=d></slot></template>
                 <b id=a slot=n class=k><i id=i></i></b><b id=b></b></div>"
            ),
            &["a", "b", "i"],
        )
    };
    assert_eq!(slotted("::slotted(b){z-index:1}"), [Some(1), Some(1), None]);
    assert_eq!(slotted("::slotted(*){z-index:1}"), [Some(1), Some(1), None]);
    assert_eq!(slotted("::slotted(.k){z-index:1}"), [Some(1), None, None]);
    assert_eq!(
        slotted(".w ::slotted(b){z-index:1} .w > slot[name=n]::slotted(b){z-index:2}"),
        [Some(2), None, None]
    );
    assert_eq!(slotted("#d::slotted(b){z-index:1}"), [None, Some(1), None]);
    assert_eq!(
        slotted(":host ::slotted(b){z-index:1}"),
        [Some(1), Some(1), None]
    );
    assert_eq!(slotted("b{z-index:1} ::slotted(i){z-index:2}"), [None; 3]);
    // One compound selector only.
    assert_eq!(slotted("::slotted(b i){z-index:1}"), [None; 3]);
    let (doc, styles) = styled(
        "<div><template shadowrootmode=open><style>::slotted(b)::before{content:'x'}</style>
         <slot></slot></template><b id=a></b></div>",
    );
    assert!(
        styles
            .pseudo(by_id(&doc, "a"), PseudoElement::Before)
            .is_some()
    );
}

#[test]
fn parts_are_styled_from_the_tree_of_the_host() {
    let html = |css: &str| {
        format!(
            "<style>{css}</style>
             <div id=o class=c exportparts='x'><template shadowrootmode=open>
               <style>section::part(label){{z-index:7}}</style>
               <section exportparts='label: title, big'><template shadowrootmode=open>
                 <p id=p part='label big' style='z-index:5'></p><p id=q part=x></p></template></section>
               <p id=r part='x y'></p></template></div>"
        )
    };
    let parts = |css: &str| wins(&html(css), &["p", "q", "r"]);
    // The outer tree wins over the `style` attribute, and the outermost over all.
    assert_eq!(parts(""), [Some(7), None, None]);
    assert_eq!(parts("div::part(title){z-index:1}"), [Some(1), None, None]);
    assert_eq!(parts("div::part(big){z-index:1}"), [Some(1), None, None]);
    assert_eq!(parts("div::part(label){z-index:1}"), [Some(7), None, None]);
    assert_eq!(parts(".c::part(x){z-index:1}"), [Some(7), None, Some(1)]);
    assert_eq!(parts("::part(y x){z-index:1}"), [Some(7), None, Some(1)]);
    assert_eq!(parts("::part(y z){z-index:1}"), [Some(7), None, None]);
    assert_eq!(parts("i::part(x){z-index:1}"), [Some(7), None, None]);
}

#[test]
fn the_outer_tree_wins_and_important_turns_the_order() {
    let html = |own: &str, inner: &str, attr: &str| {
        wins(
            &format!(
                "<style>{own}</style><section><template shadowrootmode=open>
                 <style>{inner}</style><slot></slot></template>
                 <div id=h style='{attr}'><template shadowrootmode=open>
                 <style>:host{{z-index:1}} .i:host{{}} :host(#h){{z-index:2}}
                   :host(#h[style]){{z-index:3 !important}}</style></template></div></section>"
            ),
            &["h"],
        )[0]
    };
    let important = Some(3);
    assert_eq!(html("", "", ""), important);
    assert_eq!(
        html("div{z-index:4 !important}", "", "z-index:5 !important"),
        important
    );
    let html = |own: &str, inner: &str, host: &str| {
        wins(
            &format!(
                "<style>{own}</style><section><template shadowrootmode=open>
                 <style>{inner}</style><slot></slot></template>
                 <div id=h><template shadowrootmode=open><style>{host}</style></template></div>
                 </section>"
            ),
            &["h"],
        )[0]
    };
    let host = ":host(#h){z-index:1}";
    let slotted = "::slotted(#h){z-index:2}";
    assert_eq!(html("", "", host), Some(1));
    assert_eq!(html("", slotted, host), Some(2));
    assert_eq!(html("div{z-index:3}", slotted, host), Some(3));
    let slotted = "::slotted(#h){z-index:2 !important}";
    assert_eq!(html("#h{z-index:3 !important}", slotted, host), Some(2));
    assert_eq!(
        html(
            "#h{z-index:3 !important}",
            slotted,
            ":host{z-index:1 !important}"
        ),
        Some(1)
    );
    // `revert-layer` goes back to the tree inside, `revert` to the user agent.
    assert_eq!(html("div{z-index:revert-layer}", slotted, host), Some(2));
    assert_eq!(html("div{z-index:revert-layer}", "", host), Some(1));
    assert_eq!(html("div{z-index:revert}", "", host), None);
}

#[test]
fn elements_inherit_through_the_flat_tree() {
    let (doc, styles) = styled(
        "<style>#h{color:rgb(1,0,0);--a:1} main{color:rgb(9,9,9)}</style>
         <main><div id=h><template shadowrootmode=open>
           <style>p{color:rgb(2,0,0);--a:2} u{color:rgb(3,0,0)} :host{font-size:20px}
             span{z-index:var(--a)} ::slotted(b){z-index:var(--a)}</style>
           <span id=s></span><p><slot id=slot></slot></p><u><slot name=x><i id=f></i></slot></u>
           </template><b id=l><i id=k></i></b></div></main>",
    );
    let get = |id| styles.get(by_id(&doc, id)).unwrap();
    let red = |id| get(id).color.r;
    assert_eq!(["s", "slot", "l", "k", "f"].map(red), [1, 2, 2, 2, 3]);
    assert_eq!(get("k").font_size, 20.);
    assert_eq!([get("s").z_index, get("l").z_index], [Some(1), Some(2)]);
}

#[test]
fn components_share_their_rules_and_keep_layers_and_names_apart() {
    let one = |n: u32| {
        format!(
            "<div id=h{n}><template shadowrootmode=open><style>
             @layer a, b; @layer b{{p{{z-index:2}}}} @layer a{{p{{z-index:1}}}}
             @keyframes k{{from{{opacity:0}}}} p{{animation:k 1s}}
             @scope (p) {{ :scope > b {{ z-index: 5 }} }} @scope {{ i {{ z-index: 6 }} }}
             </style><p id=p{n}><b id=b{n}></b></p><i id=i{n}></i></template></div>"
        )
    };
    let page = format!(
        "<style>@layer b, a; @layer a{{p{{z-index:3}}}} @layer b{{p{{z-index:4}}}}</style>
         <p id=p></p>{}{}",
        one(1),
        one(2)
    );
    assert_eq!(
        wins(&page, &["p", "p1", "p2", "b1", "b2", "i1", "i2"]),
        [3, 2, 2, 5, 5, 6, 6].map(Some)
    );
    let (doc, styles) = styled(&page);
    let animated = |id| {
        let style = styles.get(by_id(&doc, id)).unwrap();
        style.animation.is_some()
    };
    assert!(animated("p1") && animated("p2") && !animated("p"));
}

#[test]
fn a_sheet_can_be_added_to_several_trees_in_another_order() {
    let doc = lode_html::parse(
        "<div id=a><template shadowrootmode=open><p id=p></p></template></div>
         <div id=b><template shadowrootmode=open><p id=q></p></template></div><p id=r></p>",
    );
    let [a, b] = ["a", "b"].map(|id| doc.shadow_root(by_id(&doc, id)).unwrap());
    let sheet = |css, places: [u32; 2]| {
        let mut s = parse_stylesheet(css, Origin::Author);
        s.add_to_tree(a, places[0]);
        s.add_to_tree(b, places[1]);
        assert!(!s.is_of_document());
        s
    };
    let (one, two) = (sheet("p{z-index:1}", [0, 1]), sheet("p{z-index:2}", [1, 0]));
    let styles = compute_styles(&doc, &[user_agent_stylesheet(), &one, &two]);
    let z = |id| styles.get(by_id(&doc, id)).unwrap().z_index;
    assert_eq!([z("p"), z("q"), z("r")], [Some(2), Some(1), None]);
}

#[test]
fn deep_and_repeated_trees_stay_cheap() {
    // Hosts in hosts, each slotted into the one around it, and many hosts side by side.
    let one = "<div><template shadowrootmode=open><style>:host{z-index:1}::slotted(div){z-index:2}
        p{z-index:3}</style><p part=x></p><slot></slot></template>";
    let deep = one.repeat(120);
    let wide = format!("{one}</div>").repeat(3000);
    let start = std::time::Instant::now();
    let (doc, styles) = styled(&format!("{deep}{}{wide}", "</div>".repeat(120)));
    let count = |z| {
        doc.descendants(doc.root())
            .filter(|&n| styles.get(n).is_some_and(|s| s.z_index == Some(z)))
            .count()
    };
    assert_eq!([count(1), count(2), count(3)], [3001, 119, 3120]);
    assert!(start.elapsed().as_secs() < 20, "{:?}", start.elapsed());
}

/// Restyles after `change` and compares with a full cascade. Returns how many elements were
/// recomputed.
fn restyled(html: &str, change: impl FnOnce(&mut Document)) -> (Document, StyledDocument, usize) {
    let mut doc = lode_html::parse(html);
    let own = author_stylesheets(&doc);
    let mut sheets = vec![user_agent_stylesheet()];
    sheets.extend(&own);
    let mut styles = compute_styles(&doc, &sheets);
    doc.enable_mutation_log();
    change(&mut doc);
    let batch = doc.take_mutations();
    let roots = roots_from_mutations(&doc, &batch).unwrap();
    let viewport = Viewport::default();
    let outcome = restyle(&doc, &sheets, viewport, &mut styles, &roots).expect("incremental");
    let full = compute_styles(&doc, &sheets);
    assert_eq!(styles.first_difference(&full, &doc), None);
    (doc, styles, outcome.recomputed)
}

#[test]
fn a_change_restyles_across_the_trees_it_reaches_only() {
    let html =
        "<style>.on{color:red} #h::part(q){z-index:7}</style><div id=other><p></p><p></p></div>
        <div id=h><template shadowrootmode=open><style>
          :host(.on) #in{z-index:1} ::slotted(.s){z-index:2}</style>
          <p id=in></p><slot id=s></slot><slot id=named name=n></slot></template>
        <b id=a></b><b id=c slot=n></b></div>";
    let z = |(doc, styles, n): (Document, StyledDocument, usize), id: &str| {
        assert!(n < 14, "{n} elements recomputed");
        styles.get(by_id(&doc, id)).map(|s| s.z_index)
    };
    let set = |id: &'static str, name: &'static str, value: &'static str| {
        move |d: &mut Document| {
            d.set_attribute(by_id(d, id), name, value);
        }
    };
    // The host's class, in its own tree and through inheritance in what the slots show.
    let host = restyled(html, set("h", "class", "on"));
    assert_eq!(host.1.get(by_id(&host.0, "a")).unwrap().color.r, 255);
    assert_eq!(z(host, "in"), Some(Some(1)));
    assert_eq!(
        z(restyled(html, set("a", "class", "s")), "a"),
        Some(Some(2))
    );
    assert_eq!(
        z(restyled(html, set("in", "part", "q")), "in"),
        Some(Some(7))
    );
    // A child that loses its slot loses its style, with what it holds; and the other way round.
    assert_eq!(z(restyled(html, set("c", "slot", "none")), "c"), None);
    let html = &html.replace("slot=n", "slot=none");
    assert_eq!(z(restyled(html, set("c", "slot", "n")), "c"), Some(None));
    // The first slot moves to where it is not rendered. The slot after it, which is not
    // rendered either, takes over what the first one showed.
    let html = "<div id=h><template shadowrootmode=open><p id=p><slot></slot></p>
        <div id=in><template shadowrootmode=open></template><slot></slot></div></template>
        <b id=a><i id=i></i></b></div>";
    let moved = restyled(html, |d| {
        let (p, inner) = (by_id(d, "p"), by_id(d, "in"));
        d.insert_before(inner, p, None).unwrap();
    });
    for id in ["p", "a", "i"] {
        assert!(moved.1.get(by_id(&moved.0, id)).is_none(), "{id}");
    }
}
