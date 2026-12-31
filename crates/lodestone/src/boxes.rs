//! Where in the layout tree the boxes and the text of a node are.
//!
//! A script that measures elements asks for one node after another, and a search of the whole
//! layout tree for each makes that quadratic. [`Boxes`] is made at the first question after a
//! layout and answers the rest by following the path from the root to the box. It holds places in
//! the tree (which child of which box), not positions, so it is also right for the copies of the
//! tree with their containers scrolled and their sticky boxes placed.

use std::cell::{OnceCell, RefCell};
use std::rc::Rc;

use lode_dom::{NodeId, NodeMap};
use lode_layout::{LayoutBox, LayoutTree};

/// The index of one layout, empty until something is asked of it.
#[derive(Default)]
pub(crate) struct Boxes {
    boxes: OnceCell<Vec<Place>>,
    of_node: OnceCell<NodeMap<Span>>,
    lines: OnceCell<NodeMap<Vec<Line>>>,
    /// Where the elements in an inline `<svg>` are, by the outermost one.
    pub(crate) svgs: RefCell<NodeMap<Rc<Shapes>>>,
    /// As [`Self::svgs`], counting the strokes of shapes (for `IntersectionObserver`).
    pub(crate) svgs_stroked: RefCell<NodeMap<Rc<Shapes>>>,
}

/// Where the rendered elements in an inline `<svg>` are.
pub(crate) type Shapes = NodeMap<lode_svg::bounds::Place>;

/// Which box of its parent a box is.
#[derive(Clone, Copy)]
enum Slot {
    Root,
    Child(u32),
    /// An atomic inline box: the line, and which one of it.
    Atomic(u32, u32),
}

struct Place {
    parent: u32,
    slot: Slot,
    /// The first box after this one and those below it.
    end: u32,
    /// The next box of the same node, or 0 (the root is no box's next).
    next: u32,
}

/// The first and the last box of a node.
#[derive(Clone, Copy)]
struct Span {
    first: u32,
    last: u32,
}

/// A line box: the block that holds it, and which one of its lines it is. Blocks are numbered in
/// the order the tree is walked in: a box, its children, then the atomic boxes of its lines.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub(crate) struct Line {
    pub holder: u32,
    pub line: u32,
}

impl Boxes {
    /// The index of the same boxes with other styles.
    pub(crate) fn repainted(self) -> Boxes {
        Boxes {
            svgs: RefCell::default(),
            svgs_stroked: RefCell::default(),
            ..self
        }
    }

    fn places(&self, tree: &LayoutTree) -> &[Place] {
        self.boxes.get_or_init(|| {
            let mut places: Vec<Place> = Vec::new();
            let mut of_node: NodeMap<Span> = Default::default();
            let mut stack: Vec<(&LayoutBox, u32, Slot)> =
                tree.root.iter().map(|b| (b, 0, Slot::Root)).collect();
            while let Some((b, parent, slot)) = stack.pop() {
                let at = places.len() as u32;
                places.push(Place {
                    parent,
                    slot,
                    end: at + 1,
                    next: 0,
                });
                if let Some(node) = b.node {
                    of_node
                        .entry(node)
                        .and_modify(|span| {
                            places[span.last as usize].next = at;
                            span.last = at;
                        })
                        .or_insert(Span {
                            first: at,
                            last: at,
                        });
                }
                for (l, line) in b.lines.iter().enumerate().rev() {
                    for (i, a) in line.atomics.iter().enumerate().rev() {
                        stack.push((&a.layout, at, Slot::Atomic(l as u32, i as u32)));
                    }
                }
                for (i, c) in b.children.iter().enumerate().rev() {
                    stack.push((c, at, Slot::Child(i as u32)));
                }
            }
            // A box comes after its parent, so the ends are known from the last one up.
            for at in (1..places.len()).rev() {
                let (parent, end) = (places[at].parent as usize, places[at].end);
                places[parent].end = places[parent].end.max(end);
            }
            let _ = self.of_node.set(of_node);
            places
        })
    }

    /// The first box after box `at` and those below it.
    pub(crate) fn end(&self, tree: &LayoutTree, at: u32) -> u32 {
        self.places(tree)
            .get(at as usize)
            .map_or(at + 1, |p| p.end.max(at + 1))
    }

    /// The line that box `at` is an atomic inline of.
    pub(crate) fn atomic_line(&self, tree: &LayoutTree, at: u32) -> Option<Line> {
        let place = self.places(tree).get(at as usize)?;
        let Slot::Atomic(line, _) = place.slot else {
            return None;
        };
        let holder = place.parent;
        Some(Line { holder, line })
    }

    /// The first box of `node`, in the order of the walk.
    pub(crate) fn first(&self, tree: &LayoutTree, node: NodeId) -> Option<u32> {
        self.places(tree);
        self.of_node.get()?.get(&node).map(|span| span.first)
    }

    /// The boxes of `node` that are in no other box of it.
    pub(crate) fn outermost(&self, tree: &LayoutTree, node: NodeId) -> Vec<u32> {
        let mut found = Vec::new();
        let mut next = self.first(tree, node);
        let mut past = 0;
        while let Some(at) = next {
            let place = &self.places(tree)[at as usize];
            if at >= past {
                found.push(at);
                past = place.end;
            }
            next = (place.next != 0).then_some(place.next);
        }
        found
    }

    /// Every box of `node`.
    pub(crate) fn all(&self, tree: &LayoutTree, node: NodeId) -> impl Iterator<Item = u32> {
        let places = self.places(tree);
        std::iter::successors(self.first(tree, node), |&at| {
            let next = places[at as usize].next;
            (next != 0).then_some(next)
        })
    }

    /// The lines with text or an inline box of `node` in them.
    pub(crate) fn lines(&self, tree: &LayoutTree, node: NodeId) -> &[Line] {
        let lines = self.lines.get_or_init(|| {
            let mut lines: NodeMap<Vec<Line>> = Default::default();
            for holder in 0..self.places(tree).len() as u32 {
                let Some(b) = self.path(tree, holder).last() else {
                    continue;
                };
                for (l, line) in b.lines.iter().enumerate() {
                    let at = Line {
                        holder,
                        line: l as u32,
                    };
                    let fragments = line.fragments.iter().map(|f| f.node);
                    for node in fragments.chain(line.inline_boxes.iter().map(|ib| ib.node)) {
                        let list = lines.entry(node).or_default();
                        if list.last() != Some(&at) {
                            list.push(at);
                        }
                    }
                }
            }
            lines
        });
        lines.get(&node).map_or(&[], Vec::as_slice)
    }

    /// The boxes from the root to box `at`, in `tree`: the one the index was made from or a copy
    /// with its boxes moved.
    pub(crate) fn path<'t>(
        &self,
        tree: &'t LayoutTree,
        at: u32,
    ) -> impl Iterator<Item = &'t LayoutBox> {
        let places = self.places(tree);
        let mut slots = Vec::with_capacity(32);
        let mut at = at as usize;
        while let Some(place) = places.get(at) {
            slots.push(place.slot);
            if matches!(place.slot, Slot::Root) {
                break;
            }
            at = place.parent as usize;
        }
        let mut b: Option<&'t LayoutBox> = None;
        slots.into_iter().rev().map_while(move |slot| {
            b = match slot {
                Slot::Root => tree.root.as_ref(),
                Slot::Child(i) => b?.children.get(i as usize),
                Slot::Atomic(l, i) => b?
                    .lines
                    .get(l as usize)?
                    .atomics
                    .get(i as usize)
                    .map(|a| &a.layout),
            };
            b
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Every kind of place: tables (two boxes of one element), inline blocks, columns, boxes out
    /// of flow and text in nested inlines.
    const PAGE: &str = "<style>.i{display:inline-block}.a{position:absolute}.f{position:fixed}\
         .c{columns:2}.x{display:flex}</style>\
         <div class=c><p>one <b>two <i>three</i></b></p><p class=a>four</p></div>\
         <table><caption>five</caption><tr><td>six<td><span class=i>seven <u>eight</u></span></table>\
         <div class=x><span>nine</span><span class=f>ten</span></div>";

    #[test]
    fn the_index_finds_what_a_walk_of_the_tree_finds() {
        let doc = lode_html::parse_document(PAGE).document;
        let sheets = lode_css::author_stylesheets(&doc);
        let mut all = vec![lode_css::user_agent_stylesheet()];
        all.extend(sheets.iter());
        let styles = lode_css::compute_styles(&doc, &all);
        let tree = lode_layout::layout(
            &doc,
            &styles,
            &lode_text::FontContext::with_bundled_fonts(),
            lode_layout::Size {
                width: 300.0,
                height: 200.0,
            },
        );
        let index = Boxes::default();
        let mut walk: Vec<&LayoutBox> = Vec::new();
        tree.for_each_box(|b, _| walk.push(b));
        assert!(walk.len() > 12);
        for (at, &b) in walk.iter().enumerate() {
            let found = index.path(&tree, at as u32).last();
            assert!(found.is_some_and(|f| std::ptr::eq(f, b)));
        }
        for n in doc.descendants(doc.root()) {
            let boxes: Vec<u32> = (0..walk.len() as u32)
                .filter(|&at| walk[at as usize].node == Some(n))
                .collect();
            assert!(index.all(&tree, n).eq(boxes.iter().copied()));
            assert_eq!(index.first(&tree, n), boxes.first().copied());
            let mut lines = Vec::new();
            for (holder, b) in walk.iter().enumerate() {
                for (line, l) in b.lines.iter().enumerate() {
                    if l.fragments.iter().any(|f| f.node == n)
                        || l.inline_boxes.iter().any(|ib| ib.node == n)
                    {
                        let (holder, line) = (holder as u32, line as u32);
                        lines.push(Line { holder, line });
                    }
                }
            }
            assert!(index.lines(&tree, n) == lines);
        }
    }
}
