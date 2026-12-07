//! Template contents and the elements after a `<template>`: template contents are styled as
//! separate roots, and walking them must not lose the ancestors of the elements that follow the
//! `<template>` (found by the `restyle` fuzz target: `ul > template + ul` lost `ul ul`).

use lode_css::*;
use lode_dom::{Document, NodeId};

const VP: Viewport = Viewport {
    width: 200.0,
    height: 100.0,
    device_pixel_ratio: 1.0,
};

/// `html > body > ul > (template?, ul > li)`; returns the document, the outer `ul` and the inner
/// `ul`.
fn page(with_template: bool) -> (Document, NodeId, NodeId) {
    let mut d = Document::new();
    let root = d.root();
    let html = d.create_element("html", Vec::new());
    d.append_child(root, html).unwrap();
    let body = d.create_element("body", Vec::new());
    d.append_child(html, body).unwrap();
    let outer = d.create_element("ul", Vec::new());
    d.append_child(body, outer).unwrap();
    if with_template {
        let template = d.create_element("template", Vec::new());
        d.append_child(outer, template).unwrap();
        let contents = d.create_template_contents();
        d.append_child(template, contents).unwrap();
        let e = d.create_element("ul", Vec::new());
        d.append_child(contents, e).unwrap();
        let t = d.create_text("h");
        d.append_child(e, t).unwrap();
    }
    let inner = d.create_element("ul", Vec::new());
    d.append_child(outer, inner).unwrap();
    let li = d.create_element("li", Vec::new());
    d.append_child(inner, li).unwrap();
    (d, outer, inner)
}

fn sheets() -> [&'static Stylesheet; 1] {
    [user_agent_stylesheet()]
}

#[test]
fn elements_after_a_template_keep_their_ancestors() {
    let (plain, _, plain_inner) = page(false);
    let (templ, _, templ_inner) = page(true);
    let a = compute_styles_with_containers(&plain, &sheets(), VP, &ContainerSizes::new());
    let b = compute_styles_with_containers(&templ, &sheets(), VP, &ContainerSizes::new());
    let (a, b) = (a.get(plain_inner).unwrap(), b.get(templ_inner).unwrap());
    // `ul ul { list-style-type: circle }` in the UA sheet.
    assert_eq!(a.list_style_type, b.list_style_type);
    assert_ne!(
        a.list_style_type,
        compute_styles_with_containers(&plain, &sheets(), VP, &ContainerSizes::new())
            .get(plain.node(plain_inner).parent().unwrap())
            .unwrap()
            .list_style_type,
        "the nested list has another marker than the outer one"
    );
}

#[test]
fn incremental_restyle_through_template_contents_equals_a_full_one() {
    let (mut d, outer, _) = page(true);
    d.enable_mutation_log();
    let s = sheets();
    let mut styled = compute_styles_with_containers(&d, &s, VP, &ContainerSizes::new());
    // A class change restyles the whole subtree of the outer list, template contents included.
    d.set_attribute(outer, "class", "x");
    let batch = d.take_mutations();
    let outcome =
        roots_from_mutations(&d, &batch).and_then(|roots| restyle(&d, &s, VP, &mut styled, &roots));
    assert!(
        outcome.is_some(),
        "an attribute change restyles incrementally"
    );
    let full = compute_styles_with_containers(&d, &s, VP, &ContainerSizes::new());
    assert_eq!(styled.first_difference(&full, &d), None);
}
