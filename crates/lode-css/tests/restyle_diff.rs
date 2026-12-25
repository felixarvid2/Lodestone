//! Differential test of the incremental restyle (design I6): after every batch of random
//! mutations, `restyle` must leave exactly the styles a full `compute_styles` computes. Seeded
//! and bounded, so a failure reproduces.

use lode_css::*;
use lode_dom::{Attribute, Document, Namespace, NodeId};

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
const LANGS: &[&str] = &["en", "fr", "fr-CH", "en-US", "de-DE", ""];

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
    :lang(fr) { width: 33px }
    :lang(en-US) > span { margin: 2px }
    div:lang(de, fr) { color: #246 }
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

/// Custom properties that are set, read, passed on, reset and registered at every depth, and
/// what is taken from a parent by `inherit` alone.
const VAR_SHEET: &str = "
    * { --all: 0 }
    .a { --k: 3px; --w: var(--k) }
    .b { width: var(--k) }
    .c { --k: calc(var(--m, 1px) + 1px); color: var(--c, blue) }
    .d > .b { height: var(--w) }
    #i1 { --m: 4px }
    [data-x=on] { margin: var(--m) var(--k) }
    ul:hover li { padding-left: var(--m) }
    .e::before { content: 'x'; width: var(--k); color: var(--c) }
    .b::after { content: 'y'; height: inherit; margin: inherit }
    li { display: list-item }
    li::marker { color: var(--c) }
    p { background-color: inherit; width: inherit }
    .d:not(.a) span { height: inherit; --c: green }
    section { border: var(--m) solid var(--c); padding: inherit }
    b { width: if(style(--c: red): 5px; else: 6px) }
    a { --k: inherit; --c: initial; top: inherit }
    @property --r { syntax: '<length>'; inherits: false; initial-value: 2px }
    span { outline: var(--r) solid red }
    .e .e { --r: inherit }
    .d::selection { color: var(--c) }
    ul { --all: var(--m); min-height: var(--all) }
    @media (min-width: 100px) { div:is(.a, .e) { max-width: var(--m) } }
    ";
const VAR_STYLES: &[&str] = &[
    "--k: 5px",
    "--k: 6px; --m: 2px",
    "--m: 3px; --c: red",
    "--c: green; color: var(--c)",
    "--c: initial; --unread: 1",
    "--unread: 2",
    "--unread: 3",
    "--r: 5px",
    "--all: 3px",
    "width: 5px; padding: 1px",
    "width: 6px; height: 2px; margin: 3px; top: 4px",
    "\\2d -k: 7px; width: v\\61r(\\2d-m)",
    "",
];

/// Generated boxes of every kind whose styles depend on the element, its ancestors, custom
/// properties and pointer state.
const PSEUDO_SHEET: &str = "
    .a { color: #f00; --k: 3px }
    .b { --k: 8px }
    li { display: list-item }
    .a::before { content: 'x'; background-color: inherit }
    .d::before { content: 'd'; width: var(--k) }
    .c::after { content: 'y'; color: inherit; width: var(--k) }
    .e .c::after { margin: 2px }
    .b:hover::after { content: 'h'; color: #f0f }
    [data-x=on]::after { content: attr(data-x) }
    li::marker { color: inherit }
    ul:hover li::marker { color: #00f }
    .b li::marker { font-size: 30px }
    div:hover { color: #00f }
    section { background-color: #ccc }
    ";

/// `:has()` that looks for names below its anchor, which elements that come or go decide.
const HAS_NAMES_SHEET: &str = "
    .a:has(.b) { margin: 3px }
    div:has(> .c) { padding: 2px }
    section:has(p, .d .e) li { color: #00f }
    ul:has(.a > .b:not(.c)) + * { width: 5px }
    .c:not(:has(#i1)) > * { height: 4px }
    :has(b.a) { top: 1px }
    .e:has([data-x=on].d) .b { left: 2px }
    #i2:has(SPAN) { clear: both }
    .d:has(+ .a) { left: 7px }
    p:has(~ .b [data-x]) { left: 8px }
    li:has(> .a + .b) * { left: 9px }
    :has(> :is(.c, #i2, [data-y=on])) { right: 1px }
";

/// `:has()` in every position of a selector, with every relation to what it looks for.
const HAS_SHEET: &str = "
    .a { color: #f00 }
    div:has(.b) { margin: 3px }
    :has(+ .c) { padding: 2px }
    body:has(.a > .b) li { color: #00f }
    .c:has(~ .a) span { height: 4px }
    .b:has(#i1) + * { width: 5px }
    p:not(:has(*)) ~ .d { float: left }
    .d:has(> [data-x=on]:first-child) > * { border-width: 3px; border-style: solid }
    :is(ul, .e):has(.a:hover) :last-child { opacity: 0.5 }
    :nth-child(2 of :has(.c)) { outline: 1px solid red }
    #i2:has(:is(.b .e)) { height: 9px }
    section:has(:empty) { clear: both }
    :has(> .c:lang(fr)) { text-indent: 3px }
    ";

/// Subjects without a name, near and far, and names that are only inside other selectors.
const REACH_SHEET: &str = "
    .a > * { color: #f00 }
    .b > .c > * { margin: 3px }
    .a ~ * > * { padding: 2px }
    .d * { text-indent: 1px }
    #i1 > * > * { width: 8px }
    :is(.a, #i2) > :not(.b) { height: 5px }
    :not(.a .b) > p { float: left }
    .c :is(.a > .b, .d + li) { opacity: 0.5 }
    :is(.e, [data-x] .a) :where(span, .b) { border-width: 1px; border-style: solid }
    [data-y=on] > * + * { outline: 1px solid red }
    div:hover > * { letter-spacing: 1px }
    ul:hover ~ * { word-spacing: 1px }
    div:focus-within span { outline-width: 3px }
    ul:active ~ .c, .a:focus-visible + * { text-indent: 2px }
    div:target li, :target-within > .d { text-indent: 4px }
    ul:has(:focus) .c, .e:has(+ :active) { order: 3 }
    section:has(.c) > * { clear: both }
    .e:has(+ .a) ~ * b { top: 1px }
    :lang(fr) > * { left: 2px }
    :nth-child(1 of .a .b) { right: 3px }
    :nth-child(2 of .c + .d) > * { bottom: 4px }
    ";

/// Subjects without a name that are a few levels below something with one.
const UNDER_SHEET: &str = "
    .d .a > * { color: #f00 }
    #i1 .b > .c > * { margin: 3px }
    .d .e > * > * { padding: 2px }
    .c + .d .a > * + * { width: 8px }
    .e:has(#i2) :is(.a, li) > :first-child { height: 5px }
    .c:is(.a > *, .b .d) .b > :not(:last-child) { float: left }
    [data-x] .c + * > * { opacity: 0.5 }
    .b ~ .c .e > :is(p, .d > *) > * { left: 2px }
    ul:hover [data-y] > * { letter-spacing: 1px }
    :first-child .b > * { top: 1px }
    :last-child > .c .d > * ~ * { bottom: 4px }
    .a .b .c > * { right: 3px }
    div:not(.e *) span > * { order: 3 }
    ";

/// Places among siblings, one kind at a time.
const PLACE_SHEETS: &[&str] = &[
    ":first-child { color: red } li:first-child > * { margin: 1px }",
    ":last-child { color: red } .a:last-child span { margin: 1px }",
    ":first-of-type { color: red } span:last-of-type { margin: 1px }",
    ":only-child { color: red } li:only-of-type { margin: 1px } .a:only-child * { top: 1px }",
    ":nth-child(3n+1) { color: red } .b:nth-child(-n+2) p { margin: 1px }",
    ":nth-last-child(2n) { color: red } li:nth-last-of-type(2) { margin: 1px }",
    "li + li { color: red } .a + * { margin: 1px } .b ~ .c span { padding: 1px }",
    ":nth-last-child(n+3) ~ li { color: red } :last-child ~ * { margin: 1px }",
    ":first-child + * { color: red } :nth-last-child(2) + * { margin: 1px }",
    ":nth-child(2 of .a:first-child, .b:last-child) { color: red }",
    ":nth-child(1 of li + li) ~ span { color: red } :not(:nth-child(2n of .c)) { margin: 1px }",
    ":is(li:first-child, .a > :last-child) b { color: red } :not(:first-child) { margin: 1px }",
    ":where(:not(:only-child)) > * { color: red } :empty + * { margin: 1px }",
    ":empty + * span { color: red } :not(:empty) ~ .b { margin: 1px } .a:empty ~ * { top: 1px }",
    ":nth-child(2 of :empty) { color: red } :nth-child(1 of :not(:empty)) ~ .c b { margin: 1px }",
    "* { width: calc(sibling-index() * 1px) }",
    ".a > :first-child b { color: red } .b > :last-child { top: 1px } li > * + * b { margin: 1px }",
    ".a :nth-child(2) b { color: red } .b .c > :nth-last-child(2) .a { margin: 1px }",
    ".a > .b + .c p { color: red } .a .b ~ :first-child, .c > :only-child span { margin: 1px }",
    ":is(.a, .b) > :first-child * { color: red } :is(ul, .c :last-child) :nth-child(2n) { top: 1px }",
    ".a > :not(:first-child) > b { color: red } :not(.b > :last-child) > .c { margin: 1px }",
];

/// `:dir()` in every position; only with this sheet `run` also changes `dir` attributes.
const DIR_SHEET: &str = "
    :dir(rtl) { color: #f00 }
    .a:dir(ltr) > .b { margin: 3px }
    :dir(rtl) + .c { padding: 2px }
    .d:dir(rtl) ~ * span { height: 4px }
    li:not(:dir(ltr)) li { width: 5px }
    ";

/// The direction of what an element has in it; `run` changes `dir` attributes with it too.
const HAS_DIR_SHEET: &str = "
    .a:has(.b:dir(ltr)) { margin: 3px }
    .a:has(.b:dir(rtl)) > * { color: #f00 }
    :has(+ :dir(rtl)) { padding: 2px }
    li:has(~ .c :not(:dir(ltr))) span { height: 4px }
    ";

/// Namespaces in every position; only with this sheet `run` also adds XML elements and changes
/// `xmlns` attributes.
const NAMESPACE_SHEET: &str = "
    @namespace x url(urn:x);
    @namespace h url(http://www.w3.org/1999/xhtml);
    x|* { color: #f00 }
    x|node > .b { margin: 3px }
    x|node + .c { padding: 2px }
    |node ~ * span { height: 4px }
    li:not(x|*) x|node { width: 5px }
    h|div:has(x|node) { top: 6px }
    .a:is(x|node, h|li) b { left: 7px }
    *|node:first-of-type { right: 8px }
    node.d { bottom: 9px }
    :nth-child(2 of x|*) { opacity: 0.5 }
    :lang(fr) { quotes: none }
    [x|data-y] { bottom: 1px }
    [x|data-y] > .b { top: 2px }
    [*|data-y=on] + .a { left: 3px }
    [data-y] ~ .c { right: 4px }
    .d:has([x|data-y=on]) { top: 5px }
    [*|x] span { opacity: 0.25 }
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
    if rng.below(5) == 0 {
        attrs.push(Attribute::new("lang", *rng.pick(LANGS)));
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
    match rng.below(12) {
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
        10 => {
            // `:lang()` reads the nearest `lang` attribute: change it at any depth.
            if rng.below(3) == 0 {
                doc.remove_attribute(n, "lang");
            } else {
                doc.set_attribute(n, "lang", *rng.pick(LANGS));
            }
        }
        _ => {
            let target = if rng.below(4) == 0 { None } else { Some(n) };
            match rng.below(8) {
                0 => doc.set_active(target),
                1 | 2 => doc.set_focus(target, rng.below(2) == 0),
                3 => doc.set_target(target),
                _ => doc.set_hover(target),
            };
        }
    }
}

const VP: Viewport = Viewport {
    width: 200.0,
    height: 100.0,
    device_pixel_ratio: 1.0,
};

/// How the allocations of the styles that an incremental restyle recomputed to an equal value
/// fared, summed over the steps of [`run`].
#[derive(Debug, Default)]
struct Stats {
    incremental: usize,
    fallback: usize,
    /// Elements recomputed by the incremental restyles (`RestyleOutcome::recomputed`).
    recomputed: usize,
    /// Elements whose style changed (`RestyleOutcome::changes`).
    changed: usize,
    /// Per element style, `::before`, `::after`, `::marker`: (kept, replaced) for unchanged
    /// values, and how many values changed.
    kept: [usize; 4],
    replaced: [usize; 4],
    new_value: [usize; 4],
}

impl Stats {
    fn add(&mut self, o: &Stats) {
        self.incremental += o.incremental;
        self.fallback += o.fallback;
        self.recomputed += o.recomputed;
        self.changed += o.changed;
        for i in 0..4 {
            self.kept[i] += o.kept[i];
            self.replaced[i] += o.replaced[i];
            self.new_value[i] += o.new_value[i];
        }
    }
}

const PSEUDOS: [PseudoElement; 3] = [
    PseudoElement::Before,
    PseudoElement::After,
    PseudoElement::Marker,
];

/// The shared styles of every element in the tree and of their generated boxes, by node. The
/// clones keep the allocations alive, so no new style can take their addresses.
type Snapshot = Vec<(NodeId, Option<SharedStyle>, [Option<SharedStyle>; 3])>;

fn snapshot(doc: &Document, styled: &StyledDocument) -> Snapshot {
    elements(doc)
        .into_iter()
        .map(|el| {
            (
                el,
                styled.shared(el).cloned(),
                PSEUDOS.map(|w| styled.pseudo_shared(el, w).cloned()),
            )
        })
        .collect()
}

/// The property layout relies on, for one style: after the restyle, a style in the same
/// allocation as before has the value a full restyle computes; and (what the design promises
/// on top) a style whose value is unchanged stays in its allocation.
fn check_allocation(
    what: &str,
    old: Option<&SharedStyle>,
    new: Option<&SharedStyle>,
    full: Option<&ComputedStyle>,
    slot: usize,
    stats: &mut Stats,
) {
    let (Some(old), Some(new)) = (old, new) else {
        return;
    };
    // Field comparisons (`SharedStyle ==` would short-circuit on the pointer).
    let unchanged = full.is_some_and(|f| **old == *f);
    if SharedStyle::ptr_eq(old, new) {
        assert!(
            unchanged,
            "{what}: the restyle kept the allocation of a style whose value changed"
        );
    }
    if unchanged {
        if SharedStyle::ptr_eq(old, new) {
            stats.kept[slot] += 1;
        } else {
            stats.replaced[slot] += 1;
        }
    } else {
        stats.new_value[slot] += 1;
    }
}

/// Runs `steps` batches of mutations and checks every one: the incremental restyle equals a full
/// one, and every style keeps its allocation exactly when its value is unchanged.
fn run(seed: u64, css: &str, size: usize, steps: usize) -> Stats {
    let mut rng = Rng(seed.wrapping_mul(0x9E37_79B9_7F4A_7C15) | 1);
    let mut doc = Document::new();
    build(&mut rng, &mut doc, size);
    doc.enable_mutation_log();
    let sheet = parse_stylesheet(css, Origin::Author);
    let sheets: Vec<&Stylesheet> = vec![user_agent_stylesheet(), &sheet];
    let mut styled = compute_styles_with_containers(&doc, &sheets, VP, &ContainerSizes::new());
    let mut stats = Stats::default();
    for step in 0..steps {
        let batch_len = 1 + rng.below(4);
        // The styles as layout holds them: taken before the mutations.
        let before = snapshot(&doc, &styled);
        for _ in 0..batch_len {
            mutate(&mut rng, &mut doc);
            if (css == DIR_SHEET || css == HAS_DIR_SHEET) && rng.below(3) == 0 {
                let n = *rng.pick(&elements(&doc));
                match rng.below(4) {
                    0 => _ = doc.remove_attribute(n, "dir"),
                    i => _ = doc.set_attribute(n, "dir", ["auto", "rtl", "ltr"][i - 1]),
                }
            }
            if css == VAR_SHEET {
                let els = elements(&doc);
                let n = match rng.below(3) {
                    0 => els[rng.below(2)],
                    _ => *rng.pick(&els),
                };
                doc.set_attribute(n, "style", *rng.pick(VAR_STYLES));
            }
            if css == NAMESPACE_SHEET {
                let n = *rng.pick(&elements(&doc)[1..]);
                let uri = *rng.pick(&["urn:x", "urn:y", ""]);
                match rng.below(12) {
                    0 | 1 => {
                        let name = *rng.pick(&["node", "x:node", "y:node", "x:li"]);
                        let class = Attribute::new("class", class_list(&mut rng));
                        let e = doc.create_element_in(name, Namespace::Xml, vec![class]);
                        let _ = doc.append_child(n, e);
                    }
                    2 => _ = doc.set_attribute(n, "xmlns", uri),
                    3 => {
                        let name = *rng.pick(&["x", "y"]);
                        let new = Attribute::adjusted(Some("xmlns"), name, uri);
                        doc.set_namespaced_attribute(n, new);
                    }
                    4 => {
                        let name = *rng.pick(&["xmlns", "xmlns:x", "xmlns:y"]);
                        doc.remove_qualified_attribute(n, name);
                    }
                    5 => {
                        let lang = Attribute::adjusted(Some("xml"), "lang", *rng.pick(LANGS));
                        doc.set_namespaced_attribute(n, lang);
                    }
                    6 => _ = doc.remove_qualified_attribute(n, "xml:lang"),
                    7 | 8 => {
                        let prefix = *rng.pick(&[Some("x"), Some("y"), None]);
                        let new = Attribute::adjusted(prefix, "data-y", *rng.pick(&["on", "off"]));
                        doc.set_namespaced_attribute(n, new);
                    }
                    9 => {
                        let name = *rng.pick(&["x:data-y", "y:data-y", "data-y"]);
                        doc.set_qualified_attribute(n, name, *rng.pick(&["on", "off"]));
                    }
                    10 => {
                        let name = *rng.pick(&["x:data-y", "y:data-y", "data-y"]);
                        doc.remove_qualified_attribute(n, name);
                    }
                    _ => {}
                }
            }
        }
        let batch = doc.take_mutations();
        let roots = roots_from_mutations(&doc, &batch);
        // Nodes the roots name can be gone when the restyle comes.
        if step % 3 == 1 && doc.collect() > 0 {
            styled.forget_dead(&doc);
        }
        let outcome = roots.and_then(|roots| restyle(&doc, &sheets, VP, &mut styled, &roots));
        let full = compute_styles_with_containers(&doc, &sheets, VP, &ContainerSizes::new());
        match outcome {
            Some(outcome) => {
                stats.incremental += 1;
                stats.recomputed += outcome.recomputed;
                stats.changed += outcome.changes.len();
                // Before the value comparison below: a kept allocation with a changed value
                // must be reported as such.
                for (el, old, old_pseudos) in &before {
                    if !connected(&doc, *el) {
                        continue;
                    }
                    let name = doc.element(*el).map(|e| e.name.as_str()).unwrap_or("?");
                    let what = format!("seed {seed} step {step}: {el:?} ({name})");
                    check_allocation(
                        &what,
                        old.as_ref(),
                        styled.shared(*el),
                        full.get(*el),
                        0,
                        &mut stats,
                    );
                    for (i, w) in PSEUDOS.into_iter().enumerate() {
                        check_allocation(
                            &format!("{what} ::{w:?}"),
                            old_pseudos[i].as_ref(),
                            styled.pseudo_shared(*el, w),
                            full.pseudo(*el, w),
                            i + 1,
                            &mut stats,
                        );
                    }
                }
                for el in elements(&doc) {
                    for name in ["--k", "--m", "--c", "--w", "--r", "--all", "--unread"] {
                        assert_eq!(
                            styled.custom_property(el, name),
                            full.custom_property(el, name),
                            "seed {seed} step {step}: {name} of {el:?}"
                        );
                    }
                }
                if let Some((n, what, _)) = styled.first_difference(&full, &doc) {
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
                stats.fallback += 1;
                styled = full;
            }
        }
        // Free the detached nodes every other step: the slots are reused by later insertions, and
        // the styles must stay equal to a full restyle (no style follows a slot to a new node).
        if step % 2 == 1 && doc.collect() > 0 {
            styled.forget_dead(&doc);
        }
    }
    stats
}

/// Whether `node` is in the document tree.
fn connected(doc: &Document, node: NodeId) -> bool {
    let mut cur = node;
    loop {
        if cur == doc.root() {
            return true;
        }
        match doc.get(cur).and_then(|n| n.parent()) {
            Some(p) => cur = p,
            None => return false,
        }
    }
}

/// The allocation counts must show that unchanged styles were revisited and kept: every
/// unchanged style keeps its allocation (the design keeps it both for elements the restyle does
/// not visit and for those it recomputes to an equal value).
fn assert_all_kept(stats: &Stats, pseudo_slots: &[usize]) {
    eprintln!("{stats:?}");
    assert_eq!(stats.replaced, [0; 4], "unchanged styles were reallocated");
    assert!(stats.kept[0] > 0 && stats.new_value[0] > 0, "{stats:?}");
    for &i in pseudo_slots {
        assert!(stats.kept[i] > 0, "no unchanged {:?} seen", PSEUDOS[i - 1]);
        assert!(
            stats.new_value[i] > 0,
            "no changed {:?} seen",
            PSEUDOS[i - 1]
        );
    }
    // More elements were recomputed than changed: some were recomputed to an equal value.
    assert!(stats.recomputed > stats.changed, "{stats:?}");
}

#[test]
fn incremental_equals_full_with_every_kind_of_selector() {
    let mut stats = Stats::default();
    for seed in 1..=40 {
        stats.add(&run(seed, FULL_SHEET, 24, 40));
    }
    // The sheet has an anchored `:has()`, `:hover` and sibling combinators, all supported.
    assert!(stats.incremental > stats.fallback, "{stats:?}");
    // The sheet has `::before` and `::marker` rules, no `::after`.
    assert_all_kept(&stats, &[1, 3]);
}

#[test]
fn scope_boundaries_match_full_styles_after_random_tree_edits() {
    for css in [
        "@scope (.a, .b) to (.c) { p, span { color: red } .a::before { content:'A' } @scope (.d) { * { width:20px } } }",
        // As design systems write them: `:where()`, `:not()` and `:scope` in the boundaries.
        "@scope (:where(.a, .b)) to (:where(.a, .c):not(:scope)) { .d { color: red } :scope { top: 1px } }
         @scope (:scope.a, [data-x]) to ([data-x], .b:not(.c, li)) { p { left: 2px } * { width: 3px }
           @scope (:is(.c, #i1:not(.d))) to (:scope > .e) { :scope * { height: 4px } } }",
        "@scope (.a:has(.b), .c:not(:has(> .d))) to (:has(+ .e)) { p { color: red } :scope { top: 1px } }
         @scope ([data-x]:has(#i1 .b)) { * { width: 3px } }",
        "@scope (.a:first-child, .c:nth-last-child(2n)) to (:only-of-type:not(:scope)) { * { width: 3px } }
         @scope (.b:empty, .d:last-of-type) to (li:nth-child(2)) { * { height: 3px } }",
        "@scope (.a:hover, .c:focus-within) to (:active, .e:not(:empty)) { * { width: 3px } }",
    ] {
        let mut stats = Stats::default();
        for seed in 0..10 {
            stats.add(&run(seed, css, 32, 36));
        }
        assert!(stats.incremental > stats.fallback, "{css} {stats:?}");
        assert!(stats.changed > 0);
    }
}

#[test]
fn incremental_equals_full_with_own_element_rules() {
    let mut stats = Stats::default();
    for seed in 100..=140 {
        stats.add(&run(seed, SIMPLE_SHEET, 30, 40));
    }
    assert!(stats.incremental > 0, "{stats:?}");
    assert_all_kept(&stats, &[]);
}

#[test]
fn incremental_equals_full_with_custom_properties_at_every_depth() {
    let mut stats = Stats::default();
    for seed in 1..=60 {
        stats.add(&run(seed, VAR_SHEET, 30, 40));
    }
    assert!(stats.incremental > 10 * stats.fallback, "{stats:?}");
    assert_all_kept(&stats, &[1, 2, 3]);
}

#[test]
fn incremental_equals_full_with_pointer_state_in_every_position() {
    let mut stats = Stats::default();
    for seed in 300..=330 {
        stats.add(&run(seed, HOVER_SHEET, 24, 40));
    }
    assert_all_kept(&stats, &[]);
}

#[test]
fn incremental_equals_full_with_has_in_every_position() {
    let mut stats = Stats::default();
    for seed in 500..=560 {
        stats.add(&run(seed, HAS_SHEET, 30, 40));
    }
    assert!(stats.incremental > stats.fallback, "{stats:?}");
    assert_all_kept(&stats, &[]);
}

/// What `:nth-child(.. of S)` counts in a `:has()` is next to what it looks for.
#[test]
fn incremental_equals_full_with_has_that_counts() {
    let mut stats = Stats::default();
    for seed in 600..=640 {
        let css = ".a:has(:nth-child(-n+2 of .b)) > * { margin: 3px } \
             :has(+ :nth-child(2 of .c)) { padding: 2px } \
             li:has(~ * > :nth-last-child(1 of :not(.d))) { height: 4px } \
             .c:has(:not(:nth-child(2n of :is(.a, [data-x])))) li { width: 5px } \
             :nth-child(1 of :has(> :nth-child(1 of .d:first-child))) { top: 1px } \
             div:has(:nth-child(2 of :nth-child(odd of .e, .a))) { left: 2px }";
        stats.add(&run(seed, css, 30, 40));
    }
    assert!(stats.incremental > 10 * stats.fallback, "{stats:?}");
    // What is counted can be named by what is around it too.
    for (i, css) in [
        ".a:has(:nth-child(1 of .b .c)) { color: red } div:has(:nth-child(2 of .d + li)) { top: 1px }",
        ".c:has(:nth-child(1 of :first-child > .a)) { color: red }",
        "ul:has(:nth-child(1 of :is(.b > .c, .e))) { color: red }",
    ]
    .iter()
    .enumerate()
    {
        for seed in 0..15 {
            run(650 + 100 * i as u64 + seed, css, 30, 40);
        }
    }
}

#[test]
fn incremental_equals_full_with_every_way_to_reach_an_element() {
    let mut stats = Stats::default();
    for seed in 700..=725 {
        stats.add(&run(seed, REACH_SHEET, 30, 40));
    }
    assert!(stats.incremental > stats.fallback, "{stats:?}");
    assert_all_kept(&stats, &[]);
}

/// The styles of a first line can only be kept while no element has one.
#[test]
fn incremental_equals_full_with_first_lines_that_come_and_go() {
    let mut stats = Stats::default();
    for seed in 780..=805 {
        stats.add(&run(
            seed,
            ".a.b::first-line { color: #f00 } span::first-line, [data-y=on] p:first-line { top: 1px } \
             .c > #i1::first-line { letter-spacing: 1px } .a { color: #00f } .b { margin: 3px } \
             .d span { font-size: 20px } .c::before { content: 'x' }",
            20,
            40,
        ));
    }
    assert!(stats.incremental > 300 && stats.fallback > 100, "{stats:?}");
}

#[test]
fn incremental_equals_full_with_subjects_a_few_levels_below_a_name() {
    let mut stats = Stats::default();
    for seed in 750..=775 {
        stats.add(&run(seed, UNDER_SHEET, 30, 40));
    }
    assert!(stats.incremental > stats.fallback, "{stats:?}");
    assert_all_kept(&stats, &[]);
}

/// What is right below something with a name is found by that name, however far down it is.
#[test]
fn a_change_far_above_an_unnamed_subject_restyles_only_that() {
    let rows = "<div><p><b></b></p></div>".repeat(40);
    let html = format!("<main>{rows}<ul class=items><li><i></i></li><li></li></ul></main>");
    let mut doc = lode_html::parse_document(&html).document;
    let sheet = parse_stylesheet(
        ".on .items > :first-child { z-index: 1 } .big .items > * > * { z-index: 2 }",
        Origin::Author,
    );
    let sheets: Vec<&Stylesheet> = vec![user_agent_stylesheet(), &sheet];
    let mut styled = compute_styles_with_containers(&doc, &sheets, VP, &ContainerSizes::new());
    doc.enable_mutation_log();
    let main = doc.elements_by_tag_name(doc.root(), "main").next().unwrap();
    for class in ["on", "on big", "big", ""] {
        doc.set_attribute(main, "class", class);
        let batch = doc.take_mutations();
        let roots = roots_from_mutations(&doc, &batch).unwrap();
        let done = restyle(&doc, &sheets, VP, &mut styled, &roots).unwrap();
        let full = compute_styles_with_containers(&doc, &sheets, VP, &ContainerSizes::new());
        assert_eq!(styled.first_difference(&full, &doc), None, "{class}");
        // `<main>` itself, the two items and the `<i>` in one of them.
        assert_eq!(done.recomputed, 4, "{class}");
    }
}

/// Anchors of `:has()` in each other: what they look for is the same at first, and then more
/// different things than are looked for at once.
#[test]
fn nested_has_anchors_look_for_their_subjects_together() {
    for same in [true, false] {
        let depth = 40;
        let name = |i: usize| if same { 0 } else { i };
        let open: String = (0..depth)
            .map(|i| format!("<div class=n{i}><b class=y{}></b><i><u></u></i>", name(i)))
            .collect();
        let html = format!("{open}<p></p>{}", "</div>".repeat(depth));
        let mut doc = lode_html::parse_document(&html).document;
        let css: String = (0..depth)
            .map(|i| format!(".n{i}:has(.x) .y{} {{ top: {i}px }}", name(i)))
            .collect();
        let sheet = parse_stylesheet(&css, Origin::Author);
        let sheets: Vec<&Stylesheet> = vec![user_agent_stylesheet(), &sheet];
        let mut styled = compute_styles_with_containers(&doc, &sheets, VP, &ContainerSizes::new());
        doc.enable_mutation_log();
        let p = doc.elements_by_tag_name(doc.root(), "p").next().unwrap();
        for class in ["x", ""] {
            doc.set_attribute(p, "class", class);
            let batch = doc.take_mutations();
            let roots = roots_from_mutations(&doc, &batch).unwrap();
            let done = restyle(&doc, &sheets, VP, &mut styled, &roots).unwrap();
            let full = compute_styles_with_containers(&doc, &sheets, VP, &ContainerSizes::new());
            assert_eq!(styled.first_difference(&full, &doc), None, "{same} {class}");
            if same {
                // The `<b>` in every anchor and the `<p>`.
                assert_eq!(done.recomputed, depth + 1);
            }
        }
    }
}

/// Places among siblings in every position, on their own so that few elements are recomputed
/// for another reason.
#[test]
fn incremental_equals_full_with_every_place_among_siblings() {
    for (i, css) in PLACE_SHEETS.iter().enumerate() {
        for seed in 0..6 {
            run(800 + 100 * i as u64 + seed, css, 20, 30);
        }
    }
}

/// Children that come and go recompute the others only if a selector asks for their place and
/// that can have changed.
#[test]
fn new_children_restyle_only_the_others_that_they_moved() {
    let mut doc = Document::new();
    let html = doc.create_element("html", vec![]);
    let body = doc.create_element("body", vec![]);
    let ul = doc.create_element("ul", vec![]);
    doc.append_child(doc.root(), html).unwrap();
    doc.append_child(html, body).unwrap();
    doc.append_child(body, ul).unwrap();
    let mut items = Vec::new();
    let mut item = |doc: &mut Document, before: Option<NodeId>| {
        let li = doc.create_element("li", vec![]);
        let b = doc.create_element("b", vec![]);
        doc.append_child(li, b).unwrap();
        doc.insert_before(ul, li, before).unwrap();
        items.push(li);
        items.clone()
    };
    for _ in 0..50 {
        item(&mut doc, None);
    }
    doc.enable_mutation_log();
    let recomputed = |doc: &mut Document, css: &str, change: &mut dyn FnMut(&mut Document)| {
        let sheet = parse_stylesheet(css, Origin::Author);
        let sheets: Vec<&Stylesheet> = vec![user_agent_stylesheet(), &sheet];
        let mut styled = compute_styles_with_containers(doc, &sheets, VP, &ContainerSizes::new());
        change(doc);
        let batch = doc.take_mutations();
        let roots = roots_from_mutations(doc, &batch).unwrap();
        let done = restyle(doc, &sheets, VP, &mut styled, &roots).unwrap();
        let full = compute_styles_with_containers(doc, &sheets, VP, &ContainerSizes::new());
        assert_eq!(styled.first_difference(&full, doc), None, "{css}");
        done.recomputed
    };
    let mut append = |doc: &mut Document, css| {
        recomputed(doc, css, &mut |doc| {
            item(doc, None);
        })
    };
    // The list, the new item and the `<b>` in it.
    assert_eq!(append(&mut doc, "b { color: red }"), 3);
    assert_eq!(append(&mut doc, "li:nth-child(2n) { color: red }"), 3);
    assert_eq!(append(&mut doc, "li + li { color: red }"), 3);
    assert_eq!(append(&mut doc, "li:first-child b { color: red }"), 3);
    assert_eq!(append(&mut doc, "p:last-child { color: red }"), 3);
    // The one that was last, with the `<b>` that could inherit from it.
    assert_eq!(append(&mut doc, "li:last-child { z-index: 1 }"), 5);
    assert_eq!(append(&mut doc, "li:last-child b { z-index: 1 }"), 4);
    assert!(append(&mut doc, "li:nth-last-child(2n) { z-index: 1 }") > 50);
    // Only where the selector says that they are.
    assert_eq!(append(&mut doc, "ol > :last-child b { z-index: 1 }"), 3);
    assert_eq!(append(&mut doc, "ol :nth-last-child(2n) { z-index: 1 }"), 3);
    assert_eq!(append(&mut doc, "ul > :last-child b { z-index: 1 }"), 4);
    assert_eq!(append(&mut doc, "body :last-child b { z-index: 1 }"), 4);
    assert_eq!(
        append(&mut doc, ":first-child span, :last-child i { z-index: 1 }"),
        3
    );
    let mut prepend = |doc: &mut Document, css| {
        recomputed(doc, css, &mut |doc| {
            let first = doc.children(ul).next();
            item(doc, first);
        })
    };
    // The one that was first: rules for MathML ask any element whether it is.
    assert_eq!(prepend(&mut doc, "li:last-child { z-index: 1 }"), 4);
    assert_eq!(prepend(&mut doc, "li:first-child { z-index: 1 }"), 5);
    assert!(prepend(&mut doc, "li:nth-child(2n) { z-index: 1 }") > 50);
    assert!(prepend(&mut doc, "li + li { z-index: 1 }") > 50);
    // What goes moves what is after it, or before it, with the list itself.
    let remove = |doc: &mut Document, at: usize, css| {
        recomputed(doc, css, &mut |doc| {
            let gone = doc.children(ul).nth(at).unwrap();
            doc.detach(gone);
        })
    };
    let last = |doc: &Document| doc.children(ul).count() - 1;
    let at = last(&doc);
    assert_eq!(remove(&mut doc, at, "li:nth-child(2n) { z-index: 1 }"), 1);
    assert_eq!(remove(&mut doc, at - 1, "li + li { z-index: 1 }"), 1);
    assert_eq!(remove(&mut doc, at - 2, "li:first-child { z-index: 1 }"), 1);
    assert_eq!(remove(&mut doc, at - 3, "li:last-child { z-index: 1 }"), 3);
    // (And who is first now is asked for MathML.)
    assert_eq!(
        remove(&mut doc, 0, "li:nth-last-child(2n) { z-index: 1 }"),
        2
    );
    assert_eq!(remove(&mut doc, 0, "li:last-child { z-index: 1 }"), 2);
    assert_eq!(remove(&mut doc, 0, "li:first-child b { z-index: 1 }"), 3);
    assert_eq!(remove(&mut doc, 9, "li:first-child b { z-index: 1 }"), 1);
    let after = last(&doc) - 9;
    assert_eq!(
        remove(&mut doc, 9, "li:nth-child(n) { z-index: 1 }"),
        after + 1
    );
    // A text between them moves nothing.
    let text = |doc: &mut Document, css| {
        let first = doc.children(ul).next();
        let t = doc.create_text(" ");
        doc.insert_before(ul, t, first).unwrap();
        doc.take_mutations();
        recomputed(doc, css, &mut |doc| doc.detach(t))
    };
    assert_eq!(text(&mut doc, "li:nth-child(n) { z-index: 1 }"), 1);
}

/// Children of one parent that come, go and move many times between two restyles.
#[test]
fn incremental_equals_full_when_many_children_move() {
    let sheets = [
        "i:first-child { top: 1px } i:last-child { left: 1px }",
        "i:nth-child(3n) { top: 1px } i:nth-last-child(4n + 1) { left: 1px }",
        "i:first-of-type { top: 1px } b:last-of-type { left: 1px } b:only-of-type { width: 1px }",
        "i + b { top: 1px } b ~ i { left: 1px } :only-child { width: 1px }",
        "i:nth-last-child(2) ~ b { top: 1px } b:nth-of-type(2n) i { left: 1px }",
    ];
    let mut random = 7u32;
    let mut next = |below: usize| {
        random = random.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
        (random >> 8) as usize % below
    };
    for css in sheets {
        let sheet = parse_stylesheet(css, Origin::Author);
        let sheets: Vec<&Stylesheet> = vec![user_agent_stylesheet(), &sheet];
        let mut doc = Document::new();
        let html = doc.create_element("html", vec![]);
        let list = doc.create_element("p", vec![]);
        doc.append_child(doc.root(), html).unwrap();
        doc.append_child(html, list).unwrap();
        doc.enable_mutation_log();
        let mut styled = compute_styles_with_containers(&doc, &sheets, VP, &ContainerSizes::new());
        for _ in 0..400 {
            for _ in 0..=next(5) {
                let kids: Vec<NodeId> = doc.children(list).collect();
                let before = kids.get(next(kids.len() + 1)).copied();
                match next(4) {
                    0 if kids.len() < 12 => {
                        let kind = ["i", "b", "s"][next(3)];
                        let new = doc.create_element(kind, vec![]);
                        let inside = doc.create_element("i", vec![]);
                        doc.append_child(new, inside).unwrap();
                        doc.insert_before(list, new, before).unwrap();
                    }
                    1 if kids.len() < 12 => {
                        let new = doc.create_text("x");
                        doc.insert_before(list, new, before).unwrap();
                    }
                    2 if !kids.is_empty() => {
                        let moved = kids[next(kids.len())];
                        if before != Some(moved) {
                            doc.insert_before(list, moved, before).unwrap();
                        }
                    }
                    _ if !kids.is_empty() => doc.detach(kids[next(kids.len())]),
                    _ => {}
                }
            }
            let mut batch = doc.take_mutations();
            if next(2) == 0 {
                doc.compact_mutations(&mut batch);
            }
            let roots = roots_from_mutations(&doc, &batch).unwrap();
            restyle(&doc, &sheets, VP, &mut styled, &roots).unwrap();
            let full = compute_styles_with_containers(&doc, &sheets, VP, &ContainerSizes::new());
            assert_eq!(styled.first_difference(&full, &doc), None, "{css}");
        }
    }
}

/// The direction of an element, which text far away can change.
#[test]
fn incremental_equals_full_with_directions() {
    let mut stats = Stats::default();
    for seed in 700..=760 {
        stats.add(&run(seed, DIR_SHEET, 30, 40));
    }
    assert!(stats.incremental > stats.fallback, "{stats:?}");
    let mut stats = Stats::default();
    for seed in 700..=760 {
        stats.add(&run(seed, HAS_DIR_SHEET, 30, 40));
    }
    assert!(stats.incremental > 200, "{stats:?}");
}

/// The namespace of an XML element, which its ancestors declare.
#[test]
fn incremental_equals_full_with_namespaces() {
    let mut stats = Stats::default();
    for seed in 800..=860 {
        stats.add(&run(seed, NAMESPACE_SHEET, 30, 40));
    }
    assert!(stats.incremental > stats.fallback, "{stats:?}");
}

/// Attributes that no selector names reach nothing, however many of them change at once.
#[test]
fn many_attributes_without_a_rule_recompute_only_their_element() {
    let mut doc = lode_html::parse_document("<main><p><b>1</b><b>2</b></p></main>").document;
    let sheet = parse_stylesheet("main[title] b { color: red }", Origin::Author);
    let sheets: Vec<&Stylesheet> = vec![user_agent_stylesheet(), &sheet];
    let mut styled = compute_styles_with_containers(&doc, &sheets, VP, &ContainerSizes::new());
    doc.enable_mutation_log();
    let main = doc.elements_by_tag_name(doc.root(), "main").next().unwrap();
    for i in 0..100 {
        doc.set_attribute(main, &format!("data-{i}"), "x");
    }
    let batch = doc.take_mutations();
    let roots = roots_from_mutations(&doc, &batch).unwrap();
    let done = restyle(&doc, &sheets, VP, &mut styled, &roots).unwrap();
    assert_eq!(done.recomputed, 1);
}

/// Custom properties that come out the same reach nothing below, and neither does an opacity
/// that nothing inherits.
#[test]
fn what_nothing_below_takes_recomputes_nothing_below() {
    let recomputed = |css: &str, style: &str| {
        let mut doc = Document::new();
        let mut rng = Rng(77);
        build(&mut rng, &mut doc, 60);
        doc.enable_mutation_log();
        let sheet = parse_stylesheet(css, Origin::Author);
        let sheets: Vec<&Stylesheet> = vec![user_agent_stylesheet(), &sheet];
        let mut styled = compute_styles_with_containers(&doc, &sheets, VP, &ContainerSizes::new());
        let body = elements(&doc)[1];
        doc.set_attribute(body, "style", style);
        let batch = doc.take_mutations();
        let roots = roots_from_mutations(&doc, &batch).unwrap();
        let done = restyle(&doc, &sheets, VP, &mut styled, &roots).unwrap();
        let full = compute_styles_with_containers(&doc, &sheets, VP, &ContainerSizes::new());
        assert_eq!(styled.first_difference(&full, &doc), None);
        done.recomputed
    };
    let vars = "body { --a: 1px; --b: red } * { width: var(--a) }";
    assert_eq!(recomputed(vars, "opacity:0.5;transform:scale(2)"), 1);
    assert_eq!(recomputed(vars, "background-color:red"), 1);
    assert_eq!(
        recomputed(vars, "width:9px;padding:1px;margin-top:2px;left:0"),
        1
    );
    assert!(recomputed("li { padding: inherit }", "padding-left:3px") > 1);
    assert!(recomputed(vars, "--a:2px") > 60);
    // Only what can read it is computed again.
    assert_eq!(recomputed(vars, "--c:2px"), 1);
    let some = recomputed("p { width: var(--c) } #none { --c: 1px }", "--c:2px");
    assert!((2..30).contains(&some), "{some}");
    assert!(recomputed(vars, "color:red") > 20);
    assert!(recomputed("li { opacity: inherit }", "opacity:0.5") > 1);
}

/// How many elements have this name.
fn named(doc: &Document, name: &str) -> usize {
    let els = elements(doc).into_iter();
    els.filter(|&n| doc.is_element(n, name)).count()
}

#[test]
fn incremental_equals_full_with_names_in_has() {
    let mut stats = Stats::default();
    for seed in 900..=1040 {
        stats.add(&run(seed, HAS_NAMES_SHEET, 30, 40));
    }
    assert!(stats.incremental > stats.fallback, "{stats:?}");
}

/// An element without any name the selector asks for still comes between two siblings, and
/// goes from there.
#[test]
fn an_element_between_siblings_changes_has() {
    let mut doc = lode_html::parse_document(
        "<main><p id=p></p><b class=b></b><p id=q></p><i><b class=b></b></i></main>",
    )
    .document;
    let sheet = parse_stylesheet(
        "p:has(+ .b) { left: 7px } body:has(p + .b) { top: 7px } body:has(#q + i) { right: 7px }",
        Origin::Author,
    );
    let sheets: Vec<&Stylesheet> = vec![user_agent_stylesheet(), &sheet];
    let mut styled = compute_styles_with_containers(&doc, &sheets, VP, &ContainerSizes::new());
    doc.enable_mutation_log();
    let main = doc.elements_by_tag_name(doc.root(), "main").next().unwrap();
    let mut check = |doc: &mut Document| {
        let batch = doc.take_mutations();
        let roots = roots_from_mutations(doc, &batch).unwrap();
        restyle(doc, &sheets, VP, &mut styled, &roots).unwrap();
        let full = compute_styles_with_containers(doc, &sheets, VP, &ContainerSizes::new());
        assert_eq!(styled.first_difference(&full, doc), None);
    };
    // The answers are known from here on.
    let last = doc.create_element("u", vec![]);
    doc.append_child(main, last).unwrap();
    check(&mut doc);
    let after: Vec<NodeId> = doc
        .children(main)
        .filter(|&n| doc.is_element(n, "p"))
        .map(|p| doc.node(p).next_sibling().unwrap())
        .collect();
    for next in after {
        let between = doc.create_element("u", vec![]);
        doc.insert_before(main, between, Some(next)).unwrap();
        check(&mut doc);
        doc.detach(between);
        check(&mut doc);
    }
}

/// The answer to a `:has()` far up is kept, so that a change that does not change it does not
/// restyle everything below.
/// A sheet with many `:has()` looks up the names of the document first: it finds the same.
#[test]
fn many_has_match_what_a_few_do() {
    let rules = [
        ".a:has(.b) { top: 1px }",
        "ul:has(> LI.c, b#i2) li { left: 1px }",
        ":has(+ .d) { right: 1px }",
        "div:not(:has([data-x=on] .e)) { bottom: 1px }",
        "p:has(~ :is(.a .b, section)) { margin: 1px }",
        ":is(.d, li):has(:not(.c):first-child) { padding: 1px }",
        "section:has(span):has(a) { width: 1px }",
        ":has(:is(#i1, .E)) > .a { height: 1px }",
    ];
    let more = "u:has(u, .none, [none]) { color: red }".to_string()
        + &(0..9)
            .map(|i| format!("i:has(.n{i}) {{ color: red }}"))
            .collect::<String>();
    let mut matched = 0;
    for seed in 1..=60 {
        let mut rng = Rng(seed * 15_485_863);
        let mut doc = Document::new();
        let size = 6 + rng.below(30);
        build(&mut rng, &mut doc, size);
        for rule in rules {
            let [few, many] = [rule.to_string(), format!("{rule} {more}")].map(|css| {
                let sheet = parse_stylesheet(&css, Origin::Author);
                let sheets = [user_agent_stylesheet(), &sheet];
                compute_styles_with_containers(&doc, &sheets, VP, &ContainerSizes::new())
            });
            assert_eq!(many.first_difference(&few, &doc), None, "{rule}");
            let ua = [user_agent_stylesheet()];
            let none = compute_styles_with_containers(&doc, &ua, VP, &ContainerSizes::new());
            matched += usize::from(!few.same_styles(&none, &doc));
        }
    }
    assert!(matched > 200, "{matched}");
}

/// What `:has()` answered for the elements that stay is known when others come and go beside them
/// or above them, and nothing is computed for those that it is the same for.
#[test]
fn what_a_has_answered_is_known_after_children_come_and_go() {
    let cards = "<section class=card><h2>a</h2><p><i>b</i></p></section>".repeat(30);
    let html = format!("<main id=m>{cards}<div id=x></div></main>");
    let mut doc = lode_html::parse_document(&html).document;
    let css = ".card:has(b) p { color: red } .card:has(img) { top: 1px } h2:has(+ b) { top: 2px }";
    let sheet = parse_stylesheet(css, Origin::Author);
    let sheets: Vec<&Stylesheet> = vec![user_agent_stylesheet(), &sheet];
    let mut styled = compute_styles_with_containers(&doc, &sheets, VP, &ContainerSizes::new());
    doc.enable_mutation_log();
    let [body, main, x] = ["body", "main", "div"]
        .map(|name| doc.elements_by_tag_name(doc.root(), name).next().unwrap());
    let card = |doc: &Document, at: usize| {
        let mut cards = doc.elements_by_tag_name(main, "section");
        cards.nth(at).unwrap()
    };
    let mut step = |doc: &mut Document| {
        let batch = doc.take_mutations();
        let roots = roots_from_mutations(doc, &batch).unwrap();
        let done = restyle(doc, &sheets, VP, &mut styled, &roots).unwrap();
        let full = compute_styles_with_containers(doc, &sheets, VP, &ContainerSizes::new());
        assert_eq!(styled.first_difference(&full, doc), None);
        done.recomputed
    };
    // Nothing is known yet, but only the card that it came to can have another answer.
    let b = doc.create_element("b", vec![]);
    doc.append_child(card(&doc, 3), b).unwrap();
    assert!(step(&mut doc) <= 6);
    for (parent, name) in [(body, "u"), (main, "u"), (main, "img"), (x, "b")] {
        let n = doc.create_element(name, vec![]);
        doc.append_child(parent, n).unwrap();
        assert!(step(&mut doc) <= 4, "{name}");
        doc.detach(n);
        assert!(step(&mut doc) <= 4, "{name}");
    }
    // The class that makes it an anchor stays.
    let first = card(&doc, 0);
    doc.set_attribute(first, "class", "card on");
    assert_eq!(step(&mut doc), 1);
    // One that came with something in it is not known.
    let moved = card(&doc, 3);
    doc.append_child(x, moved).unwrap();
    step(&mut doc);
    doc.detach(b);
    step(&mut doc);
}

#[test]
fn a_has_that_stays_true_restyles_nothing_else() {
    let mut doc = Document::new();
    let mut rng = Rng(77);
    build(&mut rng, &mut doc, 60);
    let els = elements(&doc);
    let (body, last) = (els[1], *els.last().unwrap());
    let marked = doc.create_element("p", vec![Attribute::new("class", "open")]);
    doc.append_child(body, marked).unwrap();
    doc.enable_mutation_log();
    let sheet = parse_stylesheet("body:has(.open) li { color: red }", Origin::Author);
    let sheets: Vec<&Stylesheet> = vec![user_agent_stylesheet(), &sheet];
    let mut styled = compute_styles_with_containers(&doc, &sheets, VP, &ContainerSizes::new());
    let mut recomputed = |doc: &mut Document, node: NodeId, class: &str| {
        doc.set_attribute(node, "class", class);
        let batch = doc.take_mutations();
        let roots = roots_from_mutations(doc, &batch).unwrap();
        let done = restyle(doc, &sheets, VP, &mut styled, &roots).unwrap();
        let full = compute_styles_with_containers(doc, &sheets, VP, &ContainerSizes::new());
        assert_eq!(styled.first_difference(&full, doc), None);
        done.recomputed
    };
    // Classes that `:has()` does not name do not even ask.
    assert!(recomputed(&mut doc, last, "x") < 30);
    assert!(recomputed(&mut doc, last, "y") < 30);
    // The first change that can matter asks; after that the answer is known. What it matters to
    // is the items, and what they hand down their colour to.
    let items = named(&doc, "li");
    let first = recomputed(&mut doc, last, "open");
    assert!((items..60).contains(&first), "{first} of {items}");
    assert!(recomputed(&mut doc, marked, "") < items);
    assert!(recomputed(&mut doc, last, "") > items);
}

#[test]
fn bigger_documents_and_longer_sequences() {
    let mut stats = Stats::default();
    for seed in 200..=203 {
        stats.add(&run(seed, FULL_SHEET, 120, 60));
    }
    assert_all_kept(&stats, &[1, 3]);
}

#[test]
fn generated_boxes_keep_their_allocation_exactly_when_unchanged() {
    let mut stats = Stats::default();
    for seed in 400..=440 {
        stats.add(&run(seed, PSEUDO_SHEET, 24, 40));
    }
    assert!(stats.incremental > stats.fallback, "{stats:?}");
    assert_all_kept(&stats, &[1, 2, 3]);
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

/// Styles derived with the same key from one allocation are one allocation while one of them
/// exists; any other pair is compared field by field, and a write forgets the derivation.
#[test]
fn derived_styles_compare_by_origin_and_key() {
    let parent = SharedStyle::new(ComputedStyle {
        color: Color::rgb(9, 8, 7),
        ..Default::default()
    });
    let inherit = |s: &ComputedStyle| ComputedStyle::inherit_from(s);
    let a = SharedStyle::derived(&parent, 1, inherit);
    let b = SharedStyle::derived(&parent, 1, inherit);
    assert!(SharedStyle::ptr_eq(&a, &b));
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

/// A small document for the targeted allocation tests: `html > body > div#p > (span#c1,
/// span#c2)`, with the mutation log on, styled by `css`.
struct Small {
    doc: Document,
    sheet: Stylesheet,
    styled: StyledDocument,
    p: NodeId,
    c1: NodeId,
    c2: NodeId,
}

impl Small {
    fn new(css: &str, p_attrs: Vec<Attribute>, c1_attrs: Vec<Attribute>) -> Small {
        let mut doc = Document::new();
        let html = doc.create_element("html", vec![]);
        let body = doc.create_element("body", vec![]);
        doc.append_child(doc.root(), html).unwrap();
        doc.append_child(html, body).unwrap();
        let p = doc.create_element("div", p_attrs);
        let c1 = doc.create_element("span", c1_attrs);
        let c2 = doc.create_element("span", vec![Attribute::new("class", "own")]);
        doc.append_child(body, p).unwrap();
        doc.append_child(p, c1).unwrap();
        doc.append_child(p, c2).unwrap();
        doc.enable_mutation_log();
        let sheet = parse_stylesheet(css, Origin::Author);
        let styled = compute_styles_with_containers(
            &doc,
            &[user_agent_stylesheet(), &sheet],
            VP,
            &ContainerSizes::new(),
        );
        Small {
            doc,
            sheet,
            styled,
            p,
            c1,
            c2,
        }
    }

    fn shared(&self, n: NodeId) -> SharedStyle {
        self.styled.shared(n).unwrap().clone()
    }

    /// Restyles incrementally from the mutation log (or from `roots` when given) and checks the
    /// result against a full restyle.
    fn restyle_with(&mut self, roots: Option<Vec<DirtyRoot>>) -> RestyleOutcome {
        let sheets: Vec<&Stylesheet> = vec![user_agent_stylesheet(), &self.sheet];
        let batch = self.doc.take_mutations();
        let roots = roots.unwrap_or_else(|| roots_from_mutations(&self.doc, &batch).unwrap());
        let outcome =
            restyle(&self.doc, &sheets, VP, &mut self.styled, &roots).expect("incremental");
        let full = compute_styles_with_containers(&self.doc, &sheets, VP, &ContainerSizes::new());
        assert_eq!(self.styled.first_difference(&full, &self.doc), None);
        outcome
    }

    fn restyle(&mut self) -> RestyleOutcome {
        self.restyle_with(None)
    }
}

fn changed(outcome: &RestyleOutcome, n: NodeId) -> bool {
    outcome.changes.iter().any(|(c, _)| *c == n)
}

/// Setting a `style` attribute to the value it has logs nothing, and a forced restyle of the
/// element (or a new text that parses to the same declarations) recomputes it to an equal
/// style in the same allocation.
#[test]
fn a_style_attribute_set_to_the_same_value_keeps_the_allocation() {
    let mut t = Small::new(
        "",
        vec![Attribute::new("style", "color: red; width: 5px")],
        vec![],
    );
    let (p, c1) = (t.shared(t.p), t.shared(t.c1));
    t.doc.set_attribute(t.p, "style", "color: red; width: 5px");
    let o = t.restyle();
    assert_eq!(o.recomputed, 0);
    assert!(SharedStyle::ptr_eq(&t.shared(t.p), &p));

    // Forced: the element is recomputed, its value is equal.
    let o = t.restyle_with(Some(vec![DirtyRoot::new(t.p).attr("style")]));
    assert!(o.recomputed >= 1 && o.changes.is_empty(), "{o:?}");
    assert!(SharedStyle::ptr_eq(&t.shared(t.p), &p));

    // Another text for the same declarations: logged, recomputed, equal.
    t.doc.set_attribute(t.p, "style", "width:5px;color:red");
    let o = t.restyle();
    assert!(o.recomputed >= 1 && o.changes.is_empty(), "{o:?}");
    assert!(SharedStyle::ptr_eq(&t.shared(t.p), &p));
    assert!(SharedStyle::ptr_eq(&t.shared(t.c1), &c1));
}

/// A class toggled off and back on in two restyles: the first gives a new allocation with the
/// new value, the second one more allocation (nothing interns styles) whose value equals the
/// first one. Off and on in one batch: the value is unchanged and the allocation kept.
#[test]
fn a_class_toggled_off_and_on_gets_the_original_value_in_a_new_allocation() {
    let css = ".x { color: red } span { background-color: #0f0 }";
    let mut t = Small::new(css, vec![Attribute::new("class", "x")], vec![]);
    let (orig, c1) = (t.shared(t.p), t.shared(t.c1));
    assert_eq!(orig.color, Color::rgb(255, 0, 0));

    t.doc.set_attribute(t.p, "class", "");
    let o = t.restyle();
    let off = t.shared(t.p);
    assert!(changed(&o, t.p));
    assert!(!SharedStyle::ptr_eq(&off, &orig));
    assert_ne!(off.color, orig.color);
    // The child inherits the colour: new allocation, new value.
    assert!(!SharedStyle::ptr_eq(&t.shared(t.c1), &c1));
    assert_eq!(t.shared(t.c1).color, off.color);

    t.doc.set_attribute(t.p, "class", "x");
    t.restyle();
    let on = t.shared(t.p);
    assert!(!SharedStyle::ptr_eq(&on, &off));
    assert!(!SharedStyle::ptr_eq(&on, &orig));
    assert_eq!(*on, *orig);
    assert_eq!(*t.shared(t.c1), *c1);

    // Off and on before one restyle: the element is recomputed to the value it had.
    t.doc.set_attribute(t.p, "class", "");
    t.doc.set_attribute(t.p, "class", "x");
    let o = t.restyle();
    assert!(o.recomputed >= 1 && o.changes.is_empty(), "{o:?}");
    assert!(SharedStyle::ptr_eq(&t.shared(t.p), &on));
}

/// `:hover` on and off: only the styles that a hover rule changes get new allocations; the
/// others, recomputed because their state changed, keep theirs.
#[test]
fn hover_toggles_replace_only_the_styles_that_change() {
    let css = "
        .h:hover { color: #00f }
        div:hover > .own { margin: 3px }
        li::marker { color: green }
    ";
    let mut t = Small::new(css, vec![], vec![Attribute::new("class", "h")]);
    let (p, c1, c2) = (t.shared(t.p), t.shared(t.c1), t.shared(t.c2));
    let body = t.doc.node(t.p).parent().unwrap();
    let body_style = t.shared(body);

    // Hovering `c1` hovers its ancestors too: they are recomputed, and keep their styles.
    t.doc.set_hover(Some(t.c1));
    let o = t.restyle();
    assert!(o.recomputed >= 3, "{o:?}");
    assert!(SharedStyle::ptr_eq(&t.shared(body), &body_style));
    // `div:hover` has no rule of its own: the div keeps its allocation.
    assert!(SharedStyle::ptr_eq(&t.shared(t.p), &p));
    let hovered = t.shared(t.c1);
    assert!(!SharedStyle::ptr_eq(&hovered, &c1));
    assert_eq!(hovered.color, Color::rgb(0, 0, 255));
    // `.own` is a child of the hovered div.
    let c2_hovered = t.shared(t.c2);
    assert!(!SharedStyle::ptr_eq(&c2_hovered, &c2));
    assert_eq!(c2_hovered.margin.top, LengthPercentageAuto::Px(3.0));

    // Moving the pointer from `c1` to its parent: `c1` changes back, `c2` stays hovered-styled.
    t.doc.set_hover(Some(t.p));
    t.restyle();
    assert_eq!(*t.shared(t.c1), *c1);
    assert!(!SharedStyle::ptr_eq(&t.shared(t.c1), &hovered));
    assert!(SharedStyle::ptr_eq(&t.shared(t.c2), &c2_hovered));
    assert!(SharedStyle::ptr_eq(&t.shared(t.p), &p));

    t.doc.set_hover(None);
    t.restyle();
    assert_eq!(*t.shared(t.c2), *c2);
    assert!(!SharedStyle::ptr_eq(&t.shared(t.c2), &c2_hovered));
    assert!(SharedStyle::ptr_eq(&t.shared(t.p), &p));
}

/// The document is above the pointer and the focus too, but has no style: the first element that
/// gets them, and the last that loses them, do not restyle the whole page.
#[test]
fn the_first_hover_and_focus_restyle_only_the_elements_above_them() {
    let mut doc = Document::new();
    let mut parent = doc.root();
    for name in ["html", "body", "ul"] {
        let n = doc.create_element(name, vec![]);
        doc.append_child(parent, n).unwrap();
        parent = n;
    }
    let mut last = parent;
    for _ in 0..50 {
        last = doc.create_element("li", vec![]);
        doc.append_child(parent, last).unwrap();
    }
    doc.enable_mutation_log();
    let css = "a:hover b { color: red } li:hover, li:focus { z-index: 1 }
         :focus-within i { color: red }";
    let sheet = parse_stylesheet(css, Origin::Author);
    let sheets: Vec<&Stylesheet> = vec![user_agent_stylesheet(), &sheet];
    let mut styled = compute_styles_with_containers(&doc, &sheets, VP, &ContainerSizes::new());
    let mut step = |doc: &mut Document| {
        let batch = doc.take_mutations();
        let roots = roots_from_mutations(doc, &batch).unwrap();
        let done = restyle(doc, &sheets, VP, &mut styled, &roots).unwrap();
        let full = compute_styles_with_containers(doc, &sheets, VP, &ContainerSizes::new());
        assert_eq!(styled.first_difference(&full, doc), None);
        done.recomputed
    };
    doc.set_hover(Some(last));
    assert_eq!(step(&mut doc), 4);
    doc.set_hover(None);
    assert_eq!(step(&mut doc), 4);
    doc.set_focus(Some(last), true);
    assert_eq!(step(&mut doc), 4);
    doc.set_focus(None, false);
    assert_eq!(step(&mut doc), 4);
    // What the sheet says of the pointer is no matter of the focus.
    let u = doc.create_element("u", vec![]);
    doc.append_child(last, u).unwrap();
    for _ in 0..20 {
        let i = doc.create_element("i", vec![]);
        doc.append_child(u, i).unwrap();
    }
    step(&mut doc);
    doc.set_hover(Some(last));
    assert_eq!(step(&mut doc), 5);
    doc.set_focus(Some(last), true);
    assert_eq!(step(&mut doc), 25);
    // Above and below stay `:focus-within`; the one it leaves is not `:focus` any more.
    for to in [parent, last] {
        doc.set_focus(Some(to), true);
        assert!(step(&mut doc) > 0);
    }
}

/// A custom property is not part of the computed style: the element that declares it keeps its
/// allocation when only the property changes; a child that reads it through `var()` gets a new
/// one, a child that does not keeps its own.
#[test]
fn custom_property_changes_replace_only_the_styles_that_use_them() {
    let css = "
        .v { width: var(--k) }
        .own { width: 7px }
    ";
    let mut t = Small::new(
        css,
        vec![Attribute::new("style", "--k: 3px; --unused: 1px")],
        vec![Attribute::new("class", "v")],
    );
    let (p, c1, c2) = (t.shared(t.p), t.shared(t.c1), t.shared(t.c2));
    assert_eq!(c1.width, LengthPercentageAuto::Px(3.0));

    // A property nobody reads: only the parent is recomputed, and every style stays where it was.
    t.doc.set_attribute(t.p, "style", "--k: 3px; --unused: 2px");
    let o = t.restyle();
    assert!(o.recomputed == 1 && o.changes.is_empty(), "{o:?}");
    for n in [t.p, t.c1, t.c2] {
        assert_eq!(
            t.styled.custom_property(n, "--unused").as_deref(),
            Some("2px")
        );
    }
    assert!(SharedStyle::ptr_eq(&t.shared(t.p), &p));
    assert!(SharedStyle::ptr_eq(&t.shared(t.c1), &c1));
    assert!(SharedStyle::ptr_eq(&t.shared(t.c2), &c2));

    // A property `c1` reads.
    t.doc.set_attribute(t.p, "style", "--k: 9px; --unused: 2px");
    let o = t.restyle();
    assert_eq!(o.recomputed, 2, "{o:?}");
    assert!(SharedStyle::ptr_eq(&t.shared(t.p), &p));
    assert!(!changed(&o, t.p));
    assert!(changed(&o, t.c1));
    assert!(!SharedStyle::ptr_eq(&t.shared(t.c1), &c1));
    assert_eq!(t.shared(t.c1).width, LengthPercentageAuto::Px(9.0));
    assert!(SharedStyle::ptr_eq(&t.shared(t.c2), &c2));

    // A different spelling of the same value: `c1` computes the same width again.
    let c1_9 = t.shared(t.c1);
    t.doc.set_attribute(t.p, "style", "--k:9px; --unused: 2px");
    t.restyle();
    assert_eq!(t.shared(t.c1).width, LengthPercentageAuto::Px(9.0));
    assert!(SharedStyle::ptr_eq(&t.shared(t.c1), &c1_9));
    assert!(SharedStyle::ptr_eq(&t.shared(t.p), &p));
}

/// A parent that changes an inherited property: a child that inherits it gets a new allocation
/// with the new value, a child that sets the property itself keeps its own, and a change of a
/// property that is not inherited leaves the children's allocations alone.
#[test]
fn an_inherited_change_gives_the_children_new_allocations() {
    let css = ".own { color: #0f0 } .bg { background-color: #00f } .x { color: #f00 }";
    let mut t = Small::new(css, vec![], vec![]);
    let gc = t.doc.create_element("b", vec![]);
    t.doc.append_child(t.c1, gc).unwrap();
    t.restyle();
    let (p, c1, c2, g) = (t.shared(t.p), t.shared(t.c1), t.shared(t.c2), t.shared(gc));

    t.doc.set_attribute(t.p, "class", "x");
    let o = t.restyle();
    assert!(changed(&o, t.p) && changed(&o, t.c1) && changed(&o, gc));
    assert!(!SharedStyle::ptr_eq(&t.shared(t.p), &p));
    assert!(!SharedStyle::ptr_eq(&t.shared(t.c1), &c1));
    assert!(!SharedStyle::ptr_eq(&t.shared(gc), &g));
    assert_eq!(t.shared(t.c1).color, Color::rgb(255, 0, 0));
    assert_eq!(t.shared(gc).color, Color::rgb(255, 0, 0));
    // `.own` sets its colour: recomputed, unchanged, kept.
    assert!(!changed(&o, t.c2));
    assert!(SharedStyle::ptr_eq(&t.shared(t.c2), &c2));
    assert_eq!(t.shared(t.c2).color, Color::rgb(0, 255, 0));

    // `background-color` is not inherited.
    let (c1, g) = (t.shared(t.c1), t.shared(gc));
    t.doc.set_attribute(t.p, "class", "x bg");
    let o = t.restyle();
    assert!(changed(&o, t.p) && !changed(&o, t.c1));
    assert!(SharedStyle::ptr_eq(&t.shared(t.c1), &c1));
    assert!(SharedStyle::ptr_eq(&t.shared(gc), &g));
}

/// `::before`, `::after` and `::marker` keep their allocations when the element is recomputed
/// to an equal style, and get new ones when what they inherit changes.
#[test]
fn generated_boxes_follow_their_element() {
    let css = "
        .p::before { content: 'b'; width: var(--k) }
        .p::after { content: 'a' }
        li { display: list-item }
        li::marker { color: inherit }
        .x { color: #f00 }
    ";
    let mut doc = Document::new();
    let html = doc.create_element("html", vec![]);
    let body = doc.create_element("body", vec![]);
    let li = doc.create_element(
        "li",
        vec![
            Attribute::new("class", "p"),
            Attribute::new("style", "--k: 1px"),
        ],
    );
    doc.append_child(doc.root(), html).unwrap();
    doc.append_child(html, body).unwrap();
    doc.append_child(body, li).unwrap();
    doc.enable_mutation_log();
    let sheet = parse_stylesheet(css, Origin::Author);
    let sheets: Vec<&Stylesheet> = vec![user_agent_stylesheet(), &sheet];
    let mut styled = compute_styles_with_containers(&doc, &sheets, VP, &ContainerSizes::new());
    let pseudo = |s: &StyledDocument, w| s.pseudo_shared(li, w).unwrap().clone();
    let step = |doc: &mut Document, styled: &mut StyledDocument| {
        let batch = doc.take_mutations();
        let roots = roots_from_mutations(doc, &batch).unwrap();
        let o = restyle(doc, &sheets, VP, styled, &roots).expect("incremental");
        let full = compute_styles_with_containers(doc, &sheets, VP, &ContainerSizes::new());
        assert_eq!(styled.first_difference(&full, doc), None);
        o
    };
    let (before, after, marker) = (
        pseudo(&styled, PseudoElement::Before),
        pseudo(&styled, PseudoElement::After),
        pseudo(&styled, PseudoElement::Marker),
    );

    // An attribute nobody reads: the element is recomputed, everything is kept.
    doc.set_attribute(li, "data-unused", "1");
    let o = step(&mut doc, &mut styled);
    assert!(o.recomputed >= 1 && o.changes.is_empty(), "{o:?}");
    assert!(SharedStyle::ptr_eq(
        &pseudo(&styled, PseudoElement::Before),
        &before
    ));
    assert!(SharedStyle::ptr_eq(
        &pseudo(&styled, PseudoElement::After),
        &after
    ));
    assert!(SharedStyle::ptr_eq(
        &pseudo(&styled, PseudoElement::Marker),
        &marker
    ));

    // The custom property only `::before` reads.
    doc.set_attribute(li, "style", "--k: 4px");
    step(&mut doc, &mut styled);
    let before4 = pseudo(&styled, PseudoElement::Before);
    assert!(!SharedStyle::ptr_eq(&before4, &before));
    assert_eq!(before4.width, LengthPercentageAuto::Px(4.0));
    assert!(SharedStyle::ptr_eq(
        &pseudo(&styled, PseudoElement::After),
        &after
    ));
    assert!(SharedStyle::ptr_eq(
        &pseudo(&styled, PseudoElement::Marker),
        &marker
    ));

    // An inherited colour: every generated box changes.
    doc.set_attribute(li, "class", "p x");
    step(&mut doc, &mut styled);
    for (w, old) in [
        (PseudoElement::Before, &before4),
        (PseudoElement::After, &after),
        (PseudoElement::Marker, &marker),
    ] {
        let new = pseudo(&styled, w);
        assert!(!SharedStyle::ptr_eq(&new, old), "{w:?}");
        assert_eq!(new.color, Color::rgb(255, 0, 0), "{w:?}");
    }
}

/// A write through `DerefMut` forgets the derivation whether the derived style is uniquely
/// owned or shared (copied first); a write through the parent copies it
/// (the derived styles hold it), so a later derivation from the written parent is not taken for
/// the old one. No case leaves two different styles equal by origin and key.
#[test]
fn writes_never_leave_a_stale_origin() {
    let parent = SharedStyle::new(ComputedStyle {
        color: Color::rgb(9, 8, 7),
        ..Default::default()
    });
    let inherit = |s: &ComputedStyle| ComputedStyle::inherit_from(s);

    // Uniquely owned: the next derivation from the same parent does not find it.
    let mut a = SharedStyle::derived(&parent, 1, inherit);
    a.color = Color::rgb(1, 1, 1);
    let reference = SharedStyle::derived(&parent, 1, inherit);
    assert!(a.origin().is_none());
    assert_ne!(a, reference);
    assert_ne!(reference, a);
    // A write back to the original value: equal by value again, still no origin.
    a.color = Color::rgb(9, 8, 7);
    assert!(a.origin().is_none());
    assert_eq!(a, reference);

    // Shared: the writer copies and forgets; the other holder keeps its origin.
    let b = SharedStyle::derived(&parent, 1, inherit);
    let mut b2 = b.clone();
    b2.opacity = 0.25;
    assert!(!SharedStyle::ptr_eq(&b, &b2));
    assert!(b2.origin().is_none());
    assert!(SharedStyle::ptr_eq(b.origin().unwrap(), &parent));
    assert_eq!(b, reference);
    assert_ne!(b2, reference);
    assert_ne!(b2, b);
    assert_eq!(b.opacity, reference.opacity);

    // A write through the parent: copied, since the derived styles hold it.
    let mut p2 = parent.clone();
    p2.color = Color::rgb(0, 0, 0);
    assert!(!SharedStyle::ptr_eq(&p2, &parent));
    assert_eq!(parent.color, Color::rgb(9, 8, 7));
    let from_p2 = SharedStyle::derived(&p2, 1, inherit);
    assert_ne!(from_p2, reference);
    assert_eq!(reference.color, Color::rgb(9, 8, 7));
    assert_eq!(from_p2.color, Color::rgb(0, 0, 0));
    // The parent handle written while it is the only handle outside the derived styles.
    let mut solo = SharedStyle::new(ComputedStyle::default());
    let from_solo = SharedStyle::derived(&solo, 1, inherit);
    solo.color = Color::rgb(5, 5, 5);
    let from_solo_after = SharedStyle::derived(&solo, 1, inherit);
    assert!(!SharedStyle::ptr_eq(from_solo.origin().unwrap(), &solo));
    assert_ne!(from_solo, from_solo_after);
    drop(from_solo);

    // One level down: a style derived from a derived one.
    let mid = SharedStyle::derived(&parent, 1, inherit);
    let mut leaf = SharedStyle::derived(&mid, 2, inherit);
    let leaf_ref = SharedStyle::derived(&mid, 2, inherit);
    assert_eq!(leaf, leaf_ref);
    leaf.color = Color::rgb(2, 2, 2);
    assert_ne!(leaf, leaf_ref);
    let mut mid2 = mid.clone();
    mid2.color = Color::rgb(3, 3, 3);
    assert!(mid2.origin().is_none());
    let leaf_from_mid2 = SharedStyle::derived(&mid2, 2, inherit);
    assert_ne!(leaf_from_mid2, leaf_ref);
    assert_eq!(leaf_ref.color, Color::rgb(9, 8, 7));

    // A clone of a derived style written in place after the other holder is dropped.
    let c = SharedStyle::derived(&parent, 1, inherit);
    let mut c2 = c.clone();
    drop(c);
    c2.font_size = 99.0;
    assert!(c2.origin().is_none());
    assert_ne!(c2, reference);
}

/// Seed 499, iteration 18602. A second visit used the previous computed root
/// size to resolve the root's own rem declarations.
#[test]
fn revisiting_the_root_keeps_rem_lengths_stable() {
    for size in ["2em", "2rem"] {
        let mut t = Small::new(
            &format!("html {{font-size:{size}; vertical-align:2.5rem}} div {{width:1rem}}"),
            vec![],
            vec![],
        );
        let root = t.doc.document_element().unwrap();
        let initial = t.shared(root);
        t.doc.set_attribute(root, "id", "unrelated");
        assert!(t.restyle().changes.is_empty());
        assert!(SharedStyle::ptr_eq(&initial, &t.shared(root)));

        // A genuine change to the root size must still invalidate all rem users.
        t.doc.set_attribute(root, "style", "font-size:16px");
        let batch = t.doc.take_mutations();
        let roots = roots_from_mutations(&t.doc, &batch).unwrap();
        let sheets = [user_agent_stylesheet(), &t.sheet];
        assert!(restyle(&t.doc, &sheets, VP, &mut t.styled, &roots).is_none());
    }
}

/// Runs `steps` one restyle at a time on the elements of `html` and compares each with a full
/// one.
fn stepwise(html: &str, css: &str, steps: &[(&str, &str, Option<&str>)]) {
    let mut doc = lode_html::parse_document(html).document;
    doc.enable_mutation_log();
    let sheet = parse_stylesheet(css, Origin::Author);
    let sheets: Vec<&Stylesheet> = vec![user_agent_stylesheet(), &sheet];
    let mut styled = compute_styles_with_containers(&doc, &sheets, VP, &ContainerSizes::new());
    // Taken now: a step can take an element out of the document.
    let ids: std::collections::HashMap<String, NodeId> = elements(&doc)
        .into_iter()
        .filter_map(|n| Some((doc.element(n)?.id()?.to_string(), n)))
        .collect();
    for (i, (id, name, value)) in steps.iter().enumerate() {
        let node = ids[*id];
        match (*name, value) {
            ("move to", Some(to)) => doc.append_child(ids[*to], node).unwrap(),
            ("move to", None) => doc.detach(node),
            (_, Some(v)) => drop(doc.set_attribute(node, name, *v)),
            (_, None) => drop(doc.remove_attribute(node, name)),
        }
        let batch = doc.take_mutations();
        let roots = roots_from_mutations(&doc, &batch).unwrap();
        let full = compute_styles_with_containers(&doc, &sheets, VP, &ContainerSizes::new());
        match restyle(&doc, &sheets, VP, &mut styled, &roots) {
            Some(_) => assert_eq!(styled.first_difference(&full, &doc), None, "step {i}"),
            None => styled = full,
        }
    }
}

#[test]
fn a_has_whose_arguments_look_above_the_anchor_follows_changes_there() {
    stepwise(
        "<div id=top><p id=a><b class=c></b></p></div>",
        "#a:has(:is(.b .c)) { color: red }",
        &[("top", "class", Some("b")), ("top", "class", None)],
    );
    stepwise(
        "<fieldset id=top><p id=a><input></p></fieldset>",
        "#a:has(:disabled) { color: red }",
        &[("top", "disabled", Some("")), ("top", "disabled", None)],
    );
}

/// Form controls that come and go, also with what they are in, and out of it when that is gone
/// already: which of the others are checked, valid or indeterminate follows.
#[test]
fn form_states_follow_controls_that_come_and_go() {
    let row = "<div><p><input type=radio name=g required><i></i></p>\
         <input required><b></b><select required><option value=''>a<option>b</select></div>";
    let html = format!("<form>{}</form><section></section>", row.repeat(4));
    let css = "input:indeterminate { top: 1px } :invalid + b { top: 2px } form:invalid { top: 3px }
         :checked { left: 1px } form:valid > div { left: 2px } :invalid i { left: 3px }";
    let sheet = parse_stylesheet(css, Origin::Author);
    let sheets: Vec<&Stylesheet> = vec![user_agent_stylesheet(), &sheet];
    let mut incremental = 0;
    for seed in 1..=60 {
        let mut rng = Rng(seed * 104_729);
        let mut doc = lode_html::parse_document(&html).document;
        doc.enable_mutation_log();
        let all: Vec<NodeId> = elements(&doc)
            .into_iter()
            .filter(|&n| {
                !["html", "head", "body"]
                    .iter()
                    .any(|t| doc.is_element(n, t))
            })
            .collect();
        let mut styled = compute_styles_with_containers(&doc, &sheets, VP, &ContainerSizes::new());
        for step in 0..12 {
            for _ in 0..1 + rng.below(4) {
                let n = *rng.pick(&all);
                match rng.below(8) {
                    0 | 1 => doc.detach(n),
                    2 => {
                        // The one that is checked goes with what it is in, and then out of that.
                        let is_checked = |n: &NodeId| {
                            let e = doc.element(*n);
                            e.is_some_and(|e| e.name == "input" && e.attr("checked").is_some())
                        };
                        let checked = all.iter().copied().find(is_checked);
                        if let Some(n) = checked
                            && let Some(p) = doc.get(n).and_then(|x| x.parent())
                            && doc.is_element(p, "p")
                        {
                            doc.detach(p);
                            doc.detach(n);
                        }
                    }
                    3..=5 => _ = doc.append_child(*rng.pick(&all), n),
                    6 => _ = doc.set_attribute(n, rng.pick(&["checked", "disabled"]), ""),
                    _ => _ = doc.set_attribute(n, "value", *rng.pick(&["", "x"])),
                }
            }
            let batch = doc.take_mutations();
            let roots = roots_from_mutations(&doc, &batch).unwrap();
            let full = compute_styles_with_containers(&doc, &sheets, VP, &ContainerSizes::new());
            match restyle(&doc, &sheets, VP, &mut styled, &roots) {
                Some(_) => incremental += 1,
                None => styled = full.clone(),
            }
            let differs = styled.first_difference(&full, &doc);
            assert_eq!(
                differs, None,
                "seed {seed} step {step}: {:?}",
                batch.records
            );
        }
    }
    assert!(incremental > 600, "{incremental}");
}

/// Once the states of the controls are known, only those that changed are restyled.
#[test]
fn form_controls_whose_state_stays_are_not_restyled() {
    let html = "<form>".to_string() + &"<p><input type=checkbox><b><i></i></b></p>".repeat(50);
    let css = "input:checked + b { left: 1px } :checked ~ .no { left: 2px }";
    let sheet = parse_stylesheet(css, Origin::Author);
    let sheets = [user_agent_stylesheet(), &sheet];
    let mut doc = lode_html::parse_document(&html).document;
    doc.enable_mutation_log();
    let inputs: Vec<NodeId> = elements(&doc)
        .into_iter()
        .filter(|&n| doc.is_element(n, "input"))
        .collect();
    let mut styled = compute_styles_with_containers(&doc, &sheets, VP, &ContainerSizes::new());
    for (i, &n) in inputs.iter().enumerate().take(5) {
        doc.set_attribute(n, "checked", "");
        let batch = doc.take_mutations();
        let roots = roots_from_mutations(&doc, &batch).unwrap();
        let done = restyle(&doc, &sheets, VP, &mut styled, &roots).unwrap();
        assert!(i == 0 || done.recomputed < 6, "{i}: {}", done.recomputed);
        let full = compute_styles_with_containers(&doc, &sheets, VP, &ContainerSizes::new());
        assert_eq!(styled.first_difference(&full, &doc), None);
    }
}

#[test]
fn the_answer_of_a_has_is_not_kept_while_nobody_asks() {
    // While `a` is no anchor, its answer changes unseen.
    stepwise(
        "<div id=a class=x><i id=q></i><p></p></div>",
        ".x:has([q]) p { color: red }",
        &[
            ("q", "q", Some("")),
            ("a", "class", None),
            ("q", "q", None),
            ("a", "class", Some("x")),
            ("q", "q", Some("")),
        ],
    );
    // And while it is not in the document.
    stepwise(
        "<div id=b><div id=a class=x><i id=q></i><p></p></div></div>",
        ".x:has([q]) p { color: red }",
        &[
            ("q", "q", Some("")),
            ("a", "move to", None),
            ("q", "q", None),
            ("a", "move to", Some("b")),
            ("q", "q", Some("")),
        ],
    );
}

/// Changes of one element recompute what a selector can reach from them, not all that is below.
#[test]
fn siblings_at_the_top_of_a_template_follow_each_other() {
    // Their parent is the contents of the template, which is no element.
    let html = "<template><p id=a></p><p id=b><i id=x></i></p><p id=c><i></i></p></template>";
    stepwise(
        html,
        ".on + p { color: red } :nth-child(odd of :has(i)) { top: 5px }",
        &[
            ("a", "class", Some("on")),
            ("a", "class", None),
            ("x", "move to", None),
            ("a", "move to", None),
        ],
    );
}

// Reduced from restyle seed 13497, iteration 19797. Inserting a descendant in
// the earlier sibling changes the rank of the later one in the template fragment.
#[test]
fn inserting_a_descendant_changes_filtered_indices_in_template_contents() {
    stepwise(
        "<template><section id=a></section><i><div></div></i><aside id=b><div id=x></div></aside></template>",
        ":nth-child(odd of :has(div)) { top: 5px }",
        &[("x", "move to", Some("a")), ("x", "move to", Some("b"))],
    );
}

#[test]
fn a_change_recomputes_only_what_selectors_can_reach_from_it() {
    let mut doc = Document::new();
    let mut rng = Rng(78);
    build(&mut rng, &mut doc, 60);
    let body = elements(&doc)[1];
    let input = doc.create_element("input", vec![Attribute::new("type", "checkbox")]);
    let label = doc.create_element("label", vec![Attribute::new("class", "near")]);
    let button = doc.create_element("button", vec![]);
    for n in [input, label, button] {
        doc.append_child(body, n).unwrap();
    }
    doc.enable_mutation_log();
    let sheet = parse_stylesheet(
        "a:hover span, .Open li, body[class^=big] p { color: red } :checked + label { color: blue }",
        Origin::Author,
    );
    let sheets: Vec<&Stylesheet> = vec![user_agent_stylesheet(), &sheet];
    let mut styled = compute_styles_with_containers(&doc, &sheets, VP, &ContainerSizes::new());
    let mut recomputed = |doc: &mut Document, node: NodeId, name: &str, value: &str| {
        doc.set_attribute(node, name, value);
        let batch = doc.take_mutations();
        let roots = roots_from_mutations(doc, &batch).unwrap();
        let done = restyle(doc, &sheets, VP, &mut styled, &roots).unwrap();
        let full = compute_styles_with_containers(doc, &sheets, VP, &ContainerSizes::new());
        assert_eq!(styled.first_difference(&full, doc), None, "{name}={value}");
        done.recomputed
    };
    // Its children too: they inherit from another style.
    assert!(recomputed(&mut doc, body, "style", "top: 1px") < 20);
    assert_eq!(recomputed(&mut doc, body, "data-x", "1"), 1);
    assert_eq!(recomputed(&mut doc, body, "aria-hidden", "true"), 1);
    // What a form control's state can reach: the other controls and the label.
    assert_eq!(recomputed(&mut doc, input, "checked", ""), 3);
    assert_eq!(recomputed(&mut doc, button, "aria-label", "x"), 1);
    // `[class^=big]` reads the whole attribute, and is about the paragraphs.
    let paragraphs = named(&doc, "p");
    assert_eq!(recomputed(&mut doc, body, "class", "small"), 1 + paragraphs);
}

/// The classes that changed decide, and in a quirks document their case does not.
#[test]
fn a_class_no_selector_names_restyles_nothing_below() {
    let mut doc = Document::new();
    let mut rng = Rng(79);
    build(&mut rng, &mut doc, 60);
    let body = elements(&doc)[1];
    doc.enable_mutation_log();
    let sheet = parse_stylesheet(".Open li { color: red } .b { color: blue }", Origin::Author);
    let sheets: Vec<&Stylesheet> = vec![user_agent_stylesheet(), &sheet];
    let mut styled = compute_styles_with_containers(&doc, &sheets, VP, &ContainerSizes::new());
    let mut recomputed = |doc: &mut Document, class: &str| {
        doc.set_attribute(body, "class", class);
        let batch = doc.take_mutations();
        let roots = roots_from_mutations(doc, &batch).unwrap();
        let done = restyle(doc, &sheets, VP, &mut styled, &roots).unwrap();
        let full = compute_styles_with_containers(doc, &sheets, VP, &ContainerSizes::new());
        assert_eq!(styled.first_difference(&full, doc), None, "{class}");
        done.recomputed
    };
    assert_eq!(recomputed(&mut doc, "a"), 1);
    let items = named(&doc, "li");
    let opened = recomputed(&mut doc, "a Open");
    assert!((items..60).contains(&opened), "{opened} of {items}");
    assert_eq!(recomputed(&mut doc, "Open x a"), 1);
    // `.b` names the element itself; what it inherits to its children changes.
    assert!(recomputed(&mut doc, "Open b") > 1);
    assert!(recomputed(&mut doc, "open b") > 1);
    assert_eq!(recomputed(&mut doc, "open c b"), 1);
}

/// Sheets come, go and change together with the document: what is recomputed for them leaves
/// the styles of a full computation, now and at the restyles after it.
#[test]
fn sheets_that_come_and_go_restyle_what_they_can_change() {
    // (source, whether a restyle must manage with it)
    const POOL: &[(&str, bool)] = &[
        (
            ".a { color: red } .b .c { margin: 1px } #i1 { width: 9px }",
            true,
        ),
        (
            "li:nth-child(2n) { color: lime } p > .a, .d + .e { padding: 3px }",
            true,
        ),
        (
            ":is(.a, .b) li { --x: 4px } .e { width: var(--x); color: teal }",
            true,
        ),
        (
            ".c::before { content: 'x' } .d::after { content: attr(class) }",
            true,
        ),
        (
            "@media (max-width: 1px) { .a { color: pink } } @media all { .e { top: 1px } }",
            true,
        ),
        (
            "section { font-size: 20px } [class~=b] { line-height: 2ex }",
            true,
        ),
        (
            ".a:hover b, .b:not(.c) { color: navy } a { color: inherit }",
            true,
        ),
        (
            "@keyframes k { to { left: 9px } } .d { animation: k 1s }",
            true,
        ),
        ("@keyframes k { to { left: 3px } }", true),
        (
            "body { direction: rtl } .c { margin-inline-start: 2px }",
            true,
        ),
        (":root { --x: 7px }", true),
        ("html { font-size: 11px } .a { width: 2rem }", false),
        ("@layer u { .a { color: tan } .b { margin: 7px } }", true),
        ("@layer v { .a { color: teal } }", true),
        ("@layer u.w { .a { color: tomato } .c { top: 3px } }", true),
        ("@layer v, u;", false),
        ("@container (min-width: 1px) { .a { color: plum } }", false),
        (".b { width: 10cqw } .c { height: 1cqh }", false),
        ("li:has(b) { color: gold }", true),
        (".a:has(.b) li, p:has(+ .c) ~ .d { left: 5px }", true),
        (
            ":has(> .e) .c { top: 6px } li:has(b) .a { color: olive }",
            true,
        ),
        ("#i1:has(.a) *, .a:has(.b) { bottom: 5px }", true),
        ("@counter-style z { system: cyclic; symbols: x }", false),
        (
            "@starting-style { .a { opacity: 0 } } .b, li { transition: opacity 1s }",
            true,
        ),
        (
            "@property --x { syntax: '<length>'; inherits: true; initial-value: 1px }",
            false,
        ),
        (
            "@property --y { syntax: '<length>'; inherits: false; initial-value: 2px }
             .a { --y: 5px } .b, .a li { right: var(--y) }",
            false,
        ),
        (
            "@property --y { syntax: '<length>'; inherits: true; initial-value: 3px }
             .c { height: var(--y, 4px); --y: 8q }",
            false,
        ),
        (".d { bottom: var(--y, 6px) }", true),
    ];
    let pool: Vec<Stylesheet> = POOL
        .iter()
        .map(|(css, _)| parse_stylesheet(css, Origin::Author))
        .collect();
    let (mut managed, mut recomputed, mut kept, mut all) = (0, 0, 0, 0);
    for seed in 1..=30 {
        let mut rng = Rng(seed * 7919);
        let mut doc = Document::new();
        build(&mut rng, &mut doc, 80);
        doc.enable_mutation_log();
        let mut used: Vec<usize> = Vec::new();
        let list = |used: &[usize]| -> Vec<&Stylesheet> {
            std::iter::once(user_agent_stylesheet())
                .chain(used.iter().map(|&i| &pool[i]))
                .collect()
        };
        let full = |doc: &Document, sheets: &[&Stylesheet]| {
            compute_styles_with_containers(doc, sheets, VP, &ContainerSizes::new())
        };
        let mut styled = full(&doc, &list(&used));
        for step in 0..40 {
            let mut must = used.iter().all(|&i| POOL[i].1);
            if rng.below(4) != 0 {
                let i = rng.below(pool.len());
                match used.iter().position(|&u| u == i) {
                    Some(at) => drop(used.remove(at)),
                    None => used.insert(rng.below(used.len() + 1), i),
                }
                must &= POOL[i].1;
            }
            let edits = rng.below(3);
            for _ in 0..edits {
                mutate(&mut rng, &mut doc);
            }
            if seed % 3 == 0 && edits > 0 && rng.below(4) == 0 {
                let n = *rng.pick(&elements(&doc));
                match rng.below(3) {
                    0 => _ = doc.remove_attribute(n, "style"),
                    1 => _ = doc.set_attribute(n, "style", "--y: 1in"),
                    _ => _ = doc.set_attribute(n, "style", "left: var(--y, 7px)"),
                }
            }
            let batch = doc.take_mutations();
            let sheets = list(&used);
            let reference = full(&doc, &sheets);
            let done = roots_from_mutations(&doc, &batch)
                .and_then(|roots| restyle(&doc, &sheets, VP, &mut styled, &roots));
            match done {
                Some(done) => {
                    managed += 1;
                    recomputed += done.recomputed;
                    kept += done.kept;
                    all += elements(&doc).len();
                }
                None => {
                    assert!(!must || edits > 0, "seed {seed} step {step}: {used:?}");
                    styled = full(&doc, &sheets);
                }
            }
            assert_eq!(
                styled.first_difference(&reference, &doc),
                None,
                "seed {seed} step {step}: {used:?}"
            );
            for n in elements(&doc) {
                for name in ["--x", "--y"] {
                    assert_eq!(
                        styled.custom_property(n, name),
                        reference.custom_property(n, name),
                        "seed {seed} step {step}: {used:?} {name}"
                    );
                }
            }
        }
    }
    assert!(managed > 300, "{managed}");
    assert!(recomputed * 2 < all, "{recomputed} of {all}");
    // Some of what a sheet or a change could reach is computed from what it was before.
    assert!(kept * 8 > recomputed, "{kept} of {recomputed}");
}

/// A custom property that a sheet registers is one for the elements that its rules can match,
/// when nothing that was there names it.
#[test]
fn a_registered_property_restyles_everything_only_when_it_is_known() {
    let html = format!("<p class=a><b></b></p>{}", "<p><i></i></p>".repeat(30));
    let css = "@property --p { syntax: '<length>'; inherits: true; initial-value: 1px }
        .a { --p: 2em } b { width: var(--p) }";
    let vp = VP;
    for (attr, before, managed) in [
        ("class=c", "p { top: 1px }", true),
        ("title='--pp'", "p { top: 1px }", false),
        ("style='left: var(--p)'", "", false),
        ("class=c", "i { --p: 2em }", false),
        ("class=c", "i { left: var(--q, var(--p)) }", false),
        ("class=c", "@keyframes k { to { --p: 2em } }", false),
        (
            "class=c",
            "@container style(--p: 1px) { i { top: 1px } }",
            false,
        ),
        // An element with a transition of it remembers its value.
        ("class=c", "div { transition: all 1s }", true),
        (
            "class=c",
            "div::before { content: ''; transition: --p 1s }",
            true,
        ),
        // The same registration again.
        (
            "class=c",
            "i { width: var(--p) }
             @property --p { inherits: true; initial-value: 1px; syntax: '<length>' }",
            true,
        ),
    ] {
        let mut doc = lode_html::parse_document(&format!("<div {attr}></div>{html}")).document;
        let before = parse_stylesheet(before, Origin::Author);
        let sheet = parse_stylesheet(css, Origin::Author);
        let with: Vec<&Stylesheet> = vec![user_agent_stylesheet(), &before, &sheet];
        let without = &with[..2];
        let mut styled = compute_styles_with_containers(&doc, without, vp, &ContainerSizes::new());
        doc.enable_mutation_log();
        for sheets in [&with[..], without] {
            let done = restyle(&doc, sheets, vp, &mut styled, &[]);
            assert_eq!(done.is_some(), managed, "{attr} {before:?}");
            let full = compute_styles_with_containers(&doc, sheets, vp, &ContainerSizes::new());
            match done {
                Some(done) => assert!(done.recomputed <= 3, "{}", done.recomputed),
                None => styled = full.clone(),
            }
            assert_eq!(styled.first_difference(&full, &doc), None);
            let body = doc.elements_by_tag_name(doc.root(), "body").next().unwrap();
            assert_eq!(
                styled.custom_property(body, "--p"),
                full.custom_property(body, "--p")
            );
        }
    }
}

/// An element that is asked for again is only computed again when something that its styles are
/// computed from is not what it was.
#[test]
fn an_element_is_computed_again_when_what_it_is_computed_from_changed() {
    // In a `<div id=p class=p><span id=c>`, below `div`: what is set on which, and how many of
    // the two keep their styles when all below `body` is asked for.
    for (css, attrs, id, name, value, kept) in [
        // Nothing that a rule reads.
        (".x { top: 1px }", "", "p", "data-y", "1", 2),
        // The parent looks different, and the child takes nothing of that.
        (".q { background-color: red }", "", "p", "class", "q", 1),
        (".q { rotate: 9deg }", "", "p", "class", "q", 1),
        // The child takes it: by inheritance, by `inherit`, and by a custom property.
        (".q { color: red }", "", "p", "class", "q", 0),
        (
            ".q { width: 9px } span { width: inherit }",
            "",
            "p",
            "class",
            "q",
            0,
        ),
        (
            ".q { --w: 9px } span { width: var(--w) }",
            "",
            "p",
            "class",
            "q",
            0,
        ),
        // Its own rules, attribute and hints.
        (".q { color: red }", "", "c", "class", "q", 1),
        (
            ".p .q { color: red } .q { color: red }",
            "",
            "c",
            "class",
            "q",
            1,
        ),
        ("", "", "c", "style", "color: red", 1),
        ("", "", "c", "hidden", "", 1),
        // Its generated boxes and its text.
        (".q::before { content: 'x' }", "", "c", "class", "q", 1),
        (".q::after { content: 'x' }", "", "c", "class", "q", 1),
        (".q::selection { color: red }", "", "c", "class", "q", 1),
        (".q::first-letter { color: red }", "", "p", "class", "q", 1),
        (
            "div { display: list-item } .q::marker { color: red }",
            "",
            "p",
            "class",
            "q",
            1,
        ),
        // The value of an attribute is read by the values of properties.
        (
            "span { width: attr(data-w px) }",
            "data-w=3",
            "c",
            "data-w",
            "7",
            1,
        ),
        (
            "span::before { content: 'x'; width: attr(data-w px) }",
            "data-w=3",
            "c",
            "data-w",
            "7",
            1,
        ),
    ] {
        let html = format!("<body><div id=p class=p><span id=c {attrs}>text</span></div>");
        let mut doc = lode_html::parse_document(&html).document;
        doc.enable_mutation_log();
        let sheet = parse_stylesheet(css, Origin::Author);
        let sheets: Vec<&Stylesheet> = vec![user_agent_stylesheet(), &sheet];
        let mut styled = compute_styles_with_containers(&doc, &sheets, VP, &ContainerSizes::new());
        let body = doc.body().unwrap();
        let node = elements(&doc)
            .into_iter()
            .find(|&n| doc.element(n).unwrap().id() == Some(id))
            .unwrap();
        let mut again = |doc: &Document| {
            let roots = [DirtyRoot::new(body).with(DirtyKind::Subtree)];
            let outcome = restyle(doc, &sheets, VP, &mut styled, &roots).unwrap();
            let full = compute_styles_with_containers(doc, &sheets, VP, &ContainerSizes::new());
            assert_eq!(styled.first_difference(&full, doc), None, "{css} {name}");
            // Without `body`.
            outcome.kept - 1
        };
        let reads_attr = usize::from(css.contains("attr("));
        assert_eq!(again(&doc), 2 - reads_attr, "{css} {name}: nothing changed");
        doc.set_attribute(node, name, value);
        assert_eq!(again(&doc), kept, "{css} {name}");
        assert_eq!(
            again(&doc),
            2 - reads_attr,
            "{css} {name}: nothing changed since"
        );
    }
}

/// A `style()` query asks an ancestor for its custom properties, also when what is between them
/// has the same styles as before.
#[test]
fn style_queries_see_a_changed_ancestor_past_what_is_between() {
    for (css, value) in [
        (
            "@property --t { syntax: '<number>'; inherits: false; initial-value: 0 }\
             #p { container-name: s } .q { --t: 1 }\
             @container s style(--t: 1) { i { color: red } }",
            "q",
        ),
        (
            "#p { container-name: s; --t: 0 } .q { --t: 1 !important } b { --t: 2 }\
             @container s style(--t: 1) { i { color: red } }",
            "q",
        ),
        (
            "#p { container-name: s } b { font-size: 10px; --t: 0 } .q { --t: 1 }\
             @container s style(--t: 1) and (width >= 0px) { i { color: red } }\
             #p { container-type: inline-size }",
            "q",
        ),
    ] {
        let mut doc =
            lode_html::parse_document("<body><div id=p><b><u><i>x</i></u></b></div>").document;
        doc.enable_mutation_log();
        let sheet = parse_stylesheet(css, Origin::Author);
        let sheets: Vec<&Stylesheet> = vec![user_agent_stylesheet(), &sheet];
        let find = |name: &str| {
            elements(&doc)
                .into_iter()
                .find(|&n| doc.element(n).unwrap().name == name)
                .unwrap()
        };
        let (container, i) = (find("div"), find("i"));
        let mut sizes = ContainerSizes::new();
        sizes.insert(container, 50.0, 50.0);
        let mut styled = compute_styles_with_containers(&doc, &sheets, VP, &sizes);
        for (class, red) in [(value, true), ("", false), (value, true)] {
            doc.set_attribute(container, "class", class);
            let roots = [DirtyRoot::new(container)];
            restyle(&doc, &sheets, VP, &mut styled, &roots).unwrap();
            let full = compute_styles_with_containers(&doc, &sheets, VP, &sizes);
            assert_eq!(styled.first_difference(&full, &doc), None, "{css}");
            let color = styled.get(i).unwrap().color;
            assert_eq!((color.r, color.g, color.b) == (255, 0, 0), red, "{css}");
        }
    }
}

/// `:empty` beside a sibling combinator: a child that comes to an element that has others, or
/// goes from it, changes nothing around that element.
#[test]
fn a_child_among_others_leaves_what_is_beside_its_parent() {
    let mut doc = Document::new();
    let mut rng = Rng(78);
    build(&mut rng, &mut doc, 60);
    let body = elements(&doc)[1];
    let list = doc.create_element("ul", vec![]);
    doc.append_child(body, list).unwrap();
    let after = doc.create_element("p", vec![]);
    doc.append_child(body, after).unwrap();
    doc.enable_mutation_log();
    let sheet = parse_stylesheet(":empty + * { margin: 1px }", Origin::Author);
    let sheets: Vec<&Stylesheet> = vec![user_agent_stylesheet(), &sheet];
    let mut styled = compute_styles_with_containers(&doc, &sheets, VP, &ContainerSizes::new());
    let mut recomputed = |doc: &mut Document| {
        let batch = doc.take_mutations();
        let roots = roots_from_mutations(doc, &batch).unwrap();
        let done = restyle(doc, &sheets, VP, &mut styled, &roots).unwrap();
        let full = compute_styles_with_containers(doc, &sheets, VP, &ContainerSizes::new());
        assert_eq!(styled.first_difference(&full, doc), None);
        done.recomputed
    };
    let mut items = Vec::new();
    for n in 0..3 {
        let item = doc.create_element("li", vec![]);
        doc.append_child(list, item).unwrap();
        items.push(item);
        let count = recomputed(&mut doc);
        // The first one ends the list's being empty.
        assert_eq!(count > 60, n == 0, "item {n}: {count}");
    }
    doc.append_text(list, "text");
    assert!(recomputed(&mut doc) < 10);
    for (n, item) in items.into_iter().enumerate() {
        doc.detach(item);
        let count = recomputed(&mut doc);
        // Without an element, only the text says whether the list is empty.
        assert_eq!(count > 60, n == 2, "item {n}: {count}");
    }
}

/// A `::first-line` rule needs full restyles only once it matches: from the change on that makes
/// an element match, also below an ancestor that changed.
#[test]
fn a_first_line_rule_that_matches_nothing_leaves_the_restyle_incremental() {
    let css = ".big ::first-line { color: red } .x { color: green } span { display: block }";
    let mut t = Small::new(css, vec![], vec![]);
    t.doc.set_attribute(t.p, "class", "x");
    let o = t.restyle();
    assert!(changed(&o, t.p) && changed(&o, t.c1));
    assert!(!t.styled.any_first_line());

    let body = t.doc.node(t.p).parent().unwrap();
    for (class, incremental) in [("big", false), ("", false), ("x", true)] {
        t.doc.set_attribute(body, "class", class);
        let sheets: Vec<&Stylesheet> = vec![user_agent_stylesheet(), &t.sheet];
        let batch = t.doc.take_mutations();
        let roots = roots_from_mutations(&t.doc, &batch).unwrap();
        let outcome = restyle(&t.doc, &sheets, VP, &mut t.styled, &roots);
        assert_eq!(outcome.is_some(), incremental, "{class}");
        if !incremental {
            t.styled = compute_styles_with_containers(&t.doc, &sheets, VP, &ContainerSizes::new());
        }
        assert_eq!(t.styled.has_first_line(t.c1), class == "big");
        assert_eq!(t.styled.has_first_line(t.c2), class == "big");
    }
}
