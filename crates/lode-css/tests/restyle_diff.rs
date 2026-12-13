//! Differential test of the incremental restyle (design I6): after every batch of random
//! mutations, `restyle` must leave exactly the styles a full `compute_styles` computes. Seeded
//! and bounded, so a failure reproduces.

use lode_css::*;
use lode_dom::{Attribute, Document, NodeId};

struct Rng(u64);

impl Rng {
    fn next(&mut self) -> u64 {
        // xorshift64*
        self.0 ^= self.0 >> 12;
        self.0 ^= self.0 << 25;
        self.0 ^= self.0 >> 27;
        self.0.wrapping_mul(0x2545_F491_4F6C_DD1D)
    }
    fn below(&mut self, n: usize) -> usize {
        (self.next() % n as u64) as usize
    }
    fn pick<'a, T>(&mut self, v: &'a [T]) -> &'a T {
        &v[self.below(v.len())]
    }
}

const TAGS: &[&str] = &["div", "span", "p", "ul", "li", "li", "section", "a", "b"];
const CLASSES: &[&str] = &["a", "b", "c", "d", "e"];
const STYLES: &[&str] = &[
    "color: red",
    "background-color: #123456",
    "width: 40px",
    "font-size: 22px",
    "margin: 4px",
    "color: inherit; background-color: inherit",
    "--k: 9px; width: var(--k)",
    "display: none",
    "display: block; float: left",
    "padding: 1em",
    "border-color: blue; border-style: solid; border-width: 2px",
    "font-size: 2rem",
    "",
];
const TEXTS: &[&str] = &["x", "hello world", "", "שלום", "abc def"];

/// Rules of every flavour the matcher supports that depends on other nodes.
const FULL_SHEET: &str = "
    div { margin: 2px }
    .a { color: #f00; --k: 3px }
    .b { background-color: #00f; width: var(--k) }
    .c { width: 50px; border-color: inherit }
    .e { background-color: inherit }
    .a .b { color: #0a0 }
    .a > .c { padding: 3px }
    .a + .b { margin-left: 5px }
    .b ~ .c { border-width: 2px; border-style: solid }
    li:nth-child(2) { color: #00f }
    li:first-child { font-size: 20px }
    p:last-child { background-color: #ff0 }
    li:nth-last-child(odd) { margin: 1px }
    :nth-child(2n+1 of .a) { outline: 1px solid red }
    [data-x=on] { color: #123456 }
    [data-x] span { background-color: #abc }
    [data-y=on] span { margin-top: 6px }
    [data-y] > p { float: right }
    #i1 { height: 10px }
    #i1 + p { color: red }
    #i2 span { font-size: 30px }
    section:has(> .a) { margin: 9px }
    .d:not(.a) span { color: #090 }
    .a::before { content: 'x'; color: red }
    li::marker { color: green }
    li { display: list-item }
    @media (min-width: 100px) { .c { height: 7px } }
    @layer base { .e { color: #333 } }
    ";

/// Pointer state in every position.
const HOVER_SHEET: &str = "
    .b:hover { background-color: #f0f }
    .a:hover + .b { width: 5px }
    ul:hover li { color: #00f }
    div:hover > span { margin: 3px }
    .c { font-size: 18px }
    ";

/// Only own-element rules and inheritance: exercises the early stop of the walk.
const SIMPLE_SHEET: &str = "
    .a { color: #f00; --k: 3px }
    .b { background-color: #00f; width: var(--k) }
    .c { font-size: 30px }
    #i1 { height: 10px }
    [data-x=on] { color: #123456 }
    ";

/// `:has()` that cannot be bounded, `:checked`: always a full restyle.
const GLOBAL_SHEET: &str = "
    .a { color: #f00 }
    div:has(.b) { margin: 3px }
    :has(+ .c) { padding: 2px }
    ";

fn build(rng: &mut Rng, doc: &mut Document, size: usize) {
    let html = doc.create_element("html", vec![]);
    let body = doc.create_element("body", vec![]);
    doc.append_child(doc.root(), html).unwrap();
    doc.append_child(html, body).unwrap();
    let mut els = vec![body];
    for _ in 0..size {
        let parent = *rng.pick(&els);
        let n = new_element(rng, doc);
        doc.append_child(parent, n).unwrap();
        els.push(n);
        if rng.below(4) == 0 {
            let t = doc.create_text(*rng.pick(TEXTS));
            doc.append_child(n, t).unwrap();
        }
    }
}

fn new_element(rng: &mut Rng, doc: &mut Document) -> NodeId {
    let mut attrs = Vec::new();
    if rng.below(2) == 0 {
        attrs.push(Attribute::new("class", class_list(rng)));
    }
    if rng.below(6) == 0 {
        attrs.push(Attribute::new("id", *rng.pick(&["i1", "i2", "i3"])));
    }
    if rng.below(5) == 0 {
        attrs.push(Attribute::new("data-x", *rng.pick(&["on", "off"])));
    }
    if rng.below(5) == 0 {
        attrs.push(Attribute::new("style", *rng.pick(STYLES)));
    }
    doc.create_element(rng.pick(TAGS), attrs)
}

fn class_list(rng: &mut Rng) -> String {
    let mut v = Vec::new();
    for c in CLASSES {
        if rng.below(3) == 0 {
            v.push(*c);
        }
    }
    v.join(" ")
}

fn elements(doc: &Document) -> Vec<NodeId> {
    doc.descendants(doc.root())
        .filter(|&n| doc.element(n).is_some())
        .collect()
}

/// One random mutation.
fn mutate(rng: &mut Rng, doc: &mut Document) {
    let els = elements(doc);
    // Never touch html and body themselves.
    let inner: Vec<NodeId> = els.iter().copied().skip(2).collect();
    if inner.is_empty() {
        return;
    }
    let n = *rng.pick(&inner);
    match rng.below(11) {
        0 | 1 => {
            let v = class_list(rng);
            doc.set_attribute(n, "class", v);
        }
        2 => {
            doc.set_attribute(n, "id", *rng.pick(&["i1", "i2", "i3", ""]));
        }
        3 => {
            let name = *rng.pick(&["data-x", "data-y"]);
            if rng.below(3) == 0 {
                doc.remove_attribute(n, name);
            } else {
                doc.set_attribute(n, name, *rng.pick(&["on", "off"]));
            }
        }
        4 | 5 => {
            if rng.below(4) == 0 {
                doc.remove_attribute(n, "style");
            } else {
                doc.set_attribute(n, "style", *rng.pick(STYLES));
            }
        }
        6 => {
            // Edit or add a text child.
            let texts: Vec<NodeId> = doc
                .children(n)
                .filter(|&c| doc.element(c).is_none())
                .collect();
            if let Some(&t) = texts.first() {
                doc.set_text(t, *rng.pick(TEXTS));
            } else {
                let t = doc.create_text(*rng.pick(TEXTS));
                let _ = doc.append_child(n, t);
            }
        }
        7 => {
            // Insert a new element (maybe with a child) as the first or last child, or before a
            // sibling.
            let e = new_element(rng, doc);
            if rng.below(3) == 0 {
                let c = new_element(rng, doc);
                let _ = doc.append_child(e, c);
            }
            let kids: Vec<NodeId> = doc.children(n).collect();
            let before = if kids.is_empty() || rng.below(3) == 0 {
                None
            } else {
                Some(*rng.pick(&kids))
            };
            let _ = doc.insert_before(n, e, before);
        }
        8 => doc.detach(n),
        9 => {
            // Move a node under another (cycles are refused by the DOM).
            let target = *rng.pick(&els);
            let _ = doc.append_child(target, n);
        }
        _ => {
            let target = if rng.below(4) == 0 { None } else { Some(n) };
            doc.set_hover(target);
        }
    }
}

const VP: Viewport = Viewport {
    width: 200.0,
    height: 100.0,
    device_pixel_ratio: 1.0,
};

/// Runs `steps` batches of mutations and checks every one. Returns how many restyles were
/// incremental.
fn run(seed: u64, css: &str, size: usize, steps: usize) -> (usize, usize) {
    let mut rng = Rng(seed.wrapping_mul(0x9E37_79B9_7F4A_7C15) | 1);
    let mut doc = Document::new();
    build(&mut rng, &mut doc, size);
    doc.enable_mutation_log();
    let sheet = parse_stylesheet(css, Origin::Author);
    let sheets: Vec<&Stylesheet> = vec![user_agent_stylesheet(), &sheet];
    let mut styled = compute_styles_with_containers(&doc, &sheets, VP, &ContainerSizes::new());
    let (mut incremental, mut fallback) = (0, 0);
    for step in 0..steps {
        let batch_len = 1 + rng.below(4);
        for _ in 0..batch_len {
            mutate(&mut rng, &mut doc);
        }
        let batch = doc.take_mutations();
        let outcome = roots_from_mutations(&doc, &batch)
            .and_then(|roots| restyle(&doc, &sheets, VP, &mut styled, &roots));
        let full = compute_styles_with_containers(&doc, &sheets, VP, &ContainerSizes::new());
        match outcome {
            Some(_) => {
                incremental += 1;
                if let Some((n, what)) = styled.first_difference(&full, &doc) {
                    let (a, b) = (
                        format!("{:#?}", styled.get(n)),
                        format!("{:#?}", full.get(n)),
                    );
                    let diff: Vec<String> = a
                        .lines()
                        .zip(b.lines())
                        .filter(|(x, y)| x != y)
                        .map(|(x, y)| format!("{x} => {y}"))
                        .take(6)
                        .collect();
                    eprintln!("{diff:#?}");
                    panic!(
                        "seed {seed} step {step}: incremental restyle differs from a full one at \
                         {n:?} ({}): {what}\nbatch: {:?}",
                        doc.element(n).map(|e| e.name.as_str()).unwrap_or("?"),
                        batch.records,
                    );
                }
            }
            None => {
                fallback += 1;
                styled = full;
            }
        }
        // Free the detached nodes every other step: the slots are reused by later insertions, and
        // the styles must stay equal to a full restyle (no style follows a slot to a new node).
        if step % 2 == 1 && doc.collect() > 0 {
            styled.forget_dead(&doc);
        }
    }
    (incremental, fallback)
}

#[test]
fn incremental_equals_full_with_every_kind_of_selector() {
    let (mut inc, mut fb) = (0, 0);
    for seed in 1..=40 {
        let (i, f) = run(seed, FULL_SHEET, 24, 40);
        inc += i;
        fb += f;
    }
    // The sheet has an anchored `:has()`, `:hover` and sibling combinators, all supported.
    assert!(inc > fb, "incremental {inc}, fallback {fb}");
}

#[test]
fn incremental_equals_full_with_own_element_rules() {
    let (mut inc, mut fb) = (0, 0);
    for seed in 100..=140 {
        let (i, f) = run(seed, SIMPLE_SHEET, 30, 40);
        inc += i;
        fb += f;
    }
    assert!(inc > 0, "incremental {inc}, fallback {fb}");
}

#[test]
fn incremental_equals_full_with_pointer_state_in_every_position() {
    for seed in 300..=330 {
        run(seed, HOVER_SHEET, 24, 40);
    }
}

#[test]
fn global_selectors_fall_back_to_a_full_restyle() {
    let (inc, fb) = run(7, GLOBAL_SHEET, 20, 10);
    assert_eq!(inc, 0);
    assert_eq!(fb, 10);
}

#[test]
fn bigger_documents_and_longer_sequences() {
    for seed in 200..=203 {
        run(seed, FULL_SHEET, 120, 60);
    }
}

/// A restyle keeps the stored allocation of a style it recomputes to an equal value, so layout
/// finds the style by pointer; a style that changes gets a new one. A write through a shared
/// style copies it and leaves the other holders alone.
#[test]
fn equal_styles_keep_their_allocation_across_a_restyle() {
    let mut doc = Document::new();
    let html = doc.create_element("html", vec![]);
    let body = doc.create_element("body", vec![]);
    doc.append_child(doc.root(), html).unwrap();
    doc.append_child(html, body).unwrap();
    let a = doc.create_element("p", vec![Attribute::new("class", "a")]);
    let b = doc.create_element("p", vec![]);
    doc.append_child(body, a).unwrap();
    doc.append_child(body, b).unwrap();
    doc.enable_mutation_log();
    let sheet = parse_stylesheet(
        ".a { color: red } .b { color: blue } li::marker { color: green }",
        Origin::Author,
    );
    let sheets: Vec<&Stylesheet> = vec![user_agent_stylesheet(), &sheet];
    let mut styled = compute_styles_with_containers(&doc, &sheets, VP, &ContainerSizes::new());
    let (before_a, before_b, before_body) = (
        styled.shared(a).unwrap().clone(),
        styled.shared(b).unwrap().clone(),
        styled.shared(body).unwrap().clone(),
    );

    // `b` gets a class that changes its colour; `a` and `body` are visited but unchanged.
    doc.set_attribute(b, "class", "b");
    doc.set_attribute(a, "data-unused", "1");
    let batch = doc.take_mutations();
    let roots = roots_from_mutations(&doc, &batch).unwrap();
    restyle(&doc, &sheets, VP, &mut styled, &roots).expect("incremental");
    assert!(SharedStyle::ptr_eq(styled.shared(a).unwrap(), &before_a));
    assert!(SharedStyle::ptr_eq(
        styled.shared(body).unwrap(),
        &before_body
    ));
    assert!(!SharedStyle::ptr_eq(styled.shared(b).unwrap(), &before_b));
    assert_ne!(styled.get(b).unwrap().color, before_b.color);

    // Copy on write: the document's style is untouched by a write through a clone.
    let mut copy = before_a.clone();
    copy.color = Color::rgb(1, 2, 3);
    assert!(!SharedStyle::ptr_eq(&copy, &before_a));
    assert_eq!(styled.get(a).unwrap().color, before_a.color);
    assert_ne!(copy.color, before_a.color);
    // Equal values compare equal without sharing an allocation.
    assert_eq!(SharedStyle::new((*before_a).clone()), before_a);
}

/// Styles derived with the same key from one allocation are equal without a field comparison;
/// any other pair is compared field by field, and a write forgets the derivation.
#[test]
fn derived_styles_compare_by_origin_and_key() {
    let parent = SharedStyle::new(ComputedStyle {
        color: Color::rgb(9, 8, 7),
        ..Default::default()
    });
    let inherit = |s: &ComputedStyle| ComputedStyle::inherit_from(s);
    let a = SharedStyle::derived(&parent, 1, inherit);
    let b = SharedStyle::derived(&parent, 1, inherit);
    assert!(!SharedStyle::ptr_eq(&a, &b));
    assert!(SharedStyle::ptr_eq(a.origin().unwrap(), &parent));
    assert_eq!(a, b);
    assert_eq!(a.color, Color::rgb(9, 8, 7));
    // Another key, or an equal parent in another allocation: equal by value only.
    let other_parent = SharedStyle::new((*parent).clone());
    let c = SharedStyle::derived(&other_parent, 1, inherit);
    assert_eq!(a, c);
    let d = SharedStyle::derived(&parent, 2, |s| {
        let mut t = ComputedStyle::inherit_from(s);
        t.opacity = 0.5;
        t
    });
    assert_ne!(a, d);
    // A write forgets the origin, so the key no longer vouches for the value.
    let mut e = b.clone();
    e.color = Color::rgb(1, 1, 1);
    assert!(e.origin().is_none());
    assert_ne!(a, e);
    assert_eq!(b.color, Color::rgb(9, 8, 7));
}
