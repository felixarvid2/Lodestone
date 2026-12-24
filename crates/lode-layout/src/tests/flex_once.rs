//! Items whose content height decides nothing are laid out once, at their used size, and a height
//! that nothing in an item reads is only written down. Both must give the layout that measuring
//! every item and laying it out again gives.

use lode_css::{Origin, compute_styles, parse_stylesheet, user_agent_stylesheet};
use lode_dom::{Attribute, Document, NodeId};

use super::FakeText;
use crate::flex::THOROUGH;
use crate::{LayoutBox, LayoutCache, Size};

/// A small generator (xorshift): the pages are the same in every run.
struct Random(u64);

impl Random {
    fn next(&mut self, n: usize) -> usize {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        (self.0 >> 20) as usize % n
    }

    fn pick<'a>(&mut self, from: &[&'a str]) -> &'a str {
        from[self.next(from.len())]
    }
}

const CONTAINERS: &[&str] = &[
    "display:flex",
    "display:flex;flex-direction:column",
    "display:flex;flex-direction:column-reverse",
    "display:flex;flex-wrap:wrap",
    "display:inline-flex",
    "display:grid",
    "display:grid;grid-template-columns:1fr 2fr;grid-template-rows:40px 1fr",
];
const HEIGHTS: &[&str] = &[
    "",
    "height:100%",
    "height:120px",
    "min-height:90px",
    "max-height:50px",
    "height:50%;min-height:30px",
    "height:calc(100% - 20px)",
    "height:80px;box-sizing:border-box",
];
const FLEXES: &[&str] = &[
    "",
    "flex:1",
    "flex:1;min-height:0",
    "flex:1;overflow:auto",
    "flex:1 1 auto;overflow:hidden",
    "flex:none",
    "flex:0 1 70px;min-height:10px",
    "flex:1;min-width:0;min-height:0;display:flex;flex-direction:column",
];
const SELVES: &[&str] = &[
    "",
    "",
    "",
    "align-self:center",
    "align-self:flex-end",
    "align-self:baseline",
    "align-self:last baseline",
    "margin:auto",
    "margin:4px 0 6px",
];
const LOOKS: &[&str] = &[
    "",
    "",
    "",
    "padding:5px",
    "border:2px solid",
    "position:relative",
    "position:relative;top:10%",
    "align-content:center",
    "transform:translate(1px)",
    "columns:2",
    "aspect-ratio:2",
    "aspect-ratio:1;width:30px",
    "writing-mode:vertical-rl",
    "display:inline-block",
    "display:table",
    "display:table-cell",
    "float:left;width:40%",
    "position:absolute;bottom:0;height:50%",
    "position:absolute;inset:3px",
    "display:inline",
    "display:inline;position:relative;top:50%",
    "display:flow-root;margin:9px",
    "contain:size",
    "contain:layout",
    "line-clamp:2",
    "text-box-trim:trim-both",
    "width:min-content",
    "min-height:min-content",
];

struct Page {
    doc: Document,
    css: String,
    count: usize,
}

impl Page {
    fn element(&mut self, parent: NodeId, style: &[&str]) -> NodeId {
        let id = format!("e{}", self.count);
        self.count += 1;
        self.css += &format!("#{id} {{ {} }}\n", style.join(";"));
        let e = self
            .doc
            .create_element("div", vec![Attribute::new("id", &id)]);
        self.doc.append_child(parent, e).unwrap();
        e
    }

    fn fill(&mut self, r: &mut Random, parent: NodeId, depth: usize) {
        for _ in 0..1 + r.next(3) {
            if r.next(3) == 0 {
                let t = self.doc.create_text("some words of text to wrap");
                self.doc.append_child(parent, t).unwrap();
                continue;
            }
            let container = if r.next(2) == 0 {
                r.pick(CONTAINERS)
            } else {
                "display:block"
            };
            let style = [
                container,
                r.pick(HEIGHTS),
                r.pick(FLEXES),
                r.pick(SELVES),
                r.pick(LOOKS),
            ];
            let e = self.element(parent, &style);
            if depth > 0 {
                self.fill(r, e, depth - 1);
            }
        }
    }
}

fn page(seed: u64) -> Page {
    let mut r = Random(seed.wrapping_mul(0x9E37_79B9_7F4A_7C15) | 1);
    let mut p = Page {
        doc: Document::new(),
        css: "html, body, div { display: block; margin: 0 } html, body { height: 100% }\n".into(),
        count: 0,
    };
    let root = p.doc.root();
    let html = p.doc.create_element("html", vec![]);
    p.doc.append_child(root, html).unwrap();
    let body = p.doc.create_element("body", vec![]);
    p.doc.append_child(html, body).unwrap();
    let style = [r.pick(CONTAINERS), r.pick(HEIGHTS)];
    let top = p.element(body, &style);
    p.fill(&mut r, top, 3);
    p
}

/// One line of text per box, line and text fragment. The two ways to a height may round
/// differently, so only two decimals count.
fn describe(b: &LayoutBox, depth: usize, out: &mut String) {
    let d = &b.dimensions;
    *out += &format!("{:depth$}{:?} {:.2?}", "", b.node, d.content);
    *out += &format!(" {:.2?}\n", (d.padding, d.border, d.margin));
    for line in b.lines.iter() {
        *out += &format!("{:depth$}| {:.2?} {:.2}\n", "", line.rect, line.baseline);
        for f in line.fragments.iter() {
            *out += &format!(
                "{:depth$}| {} {:.2?} {:.2}\n",
                "", f.text, f.origin, f.width
            );
        }
        for a in line.atomics.iter() {
            describe(&a.layout, depth + 1, out);
        }
    }
    for c in b.children.iter() {
        describe(c, depth + 1, out);
    }
}

/// The boxes of `p`, and how many blocks were laid out for them.
fn boxes(p: &Page, thorough: bool) -> (String, usize) {
    let sheet = parse_stylesheet(&p.css, Origin::Author);
    let styles = compute_styles(&p.doc, &[user_agent_stylesheet(), &sheet]);
    let cache = LayoutCache::new();
    let viewport = Size {
        width: 300.0,
        height: 200.0,
    };
    THOROUGH.with(|t| t.set(thorough));
    let tree = super::layout_with(&p.doc, &styles, &FakeText, viewport, Some(&cache));
    THOROUGH.with(|t| t.set(false));
    let mut out = String::new();
    describe(tree.root.as_ref().unwrap(), 0, &mut out);
    (out, cache.laid_out_blocks())
}

#[test]
fn saved_layouts_change_nothing() {
    let (mut saved, mut all) = (0, 0);
    let mut wrong = Vec::new();
    for seed in 1..=1500 {
        let p = page(seed);
        let (once, n) = boxes(&p, false);
        let (twice, m) = boxes(&p, true);
        saved += m.saturating_sub(n);
        all += m;
        if once != twice {
            wrong.push((p.count, seed));
        }
    }
    wrong.sort_unstable();
    if let Some(&(_, seed)) = wrong.first() {
        let p = page(seed);
        let (once, twice) = (boxes(&p, false).0, boxes(&p, true).0);
        let at = once.lines().zip(twice.lines()).find(|(a, b)| a != b);
        panic!(
            "{} pages differ, the smallest is {seed}:\n{}\n{at:#?}",
            wrong.len(),
            p.css
        );
    }
    assert!(saved * 10 > all, "saved {saved} of {all}");
}
