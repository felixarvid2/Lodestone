//! Reuse of the boxes of unchanged elements across box generations.
//!
//! After a layout pass with block reuse ([`crate::LayoutCache::with_block_reuse`]), the box tree
//! is not dropped but kept ([`Store::keep`]). The next box generation takes the box of an element,
//! with everything in it, when generating it again would give the same (`Builder::reused` in
//! [`crate::box_gen`]). So a pass costs what changed, the boxes around it up to the root, and a
//! look at each of their children.
//!
//! What a box is made of is, first, the part of the document it is of: the element and what is
//! below it, with their styles. Whether anything of that changed is what the document tells
//! ([`Document::changed_since`]; [`StyledDocument::lineage`] for the styles). [`Store::begin`]
//! compares the images, which nobody tells of, and stamps the elements that have another one.
//!
//! What comes from elsewhere is looked at while the box is generated ([`Whole`]):
//!
//! - The nesting depth, as content that is too deep is cut off. A box is taken at the same depth
//!   only.
//! - Counters, quotes and the budget of generated text. The box has notes of what it found and what
//!   it left ([`Notes`]); it is taken where it finds the same, and then leaves the same. The
//!   counter properties of the element itself apply before its box is asked for, and so does the
//!   text of its marker.
//! - The elements that `<use>` in an SVG image names ([`Store::note_id`]). When one of the names is
//!   of another element, nothing is taken.
//! - Anything else, as the content that a `<use>` shows outside of an image, taints the box and
//!   those around it: they are always generated again, but what is in them can be taken.
//!
//! A box can also be written to by what is around it once it is generated. It is then in the tree
//! of the pass like that, and part of a box around it that is taken whole, but is not what
//! generating it alone gives. A write to a style makes a copy of it, so that such a box does not
//! have the style of its element any more. The marker of a list item and the offsets of the inline
//! elements around a block are taken off ([`Store::open`]). Whoever writes to anything else, as
//! `::first-letter` around it does, takes away its [`Whole`].
//!
//! A box that cannot be taken is opened: the boxes in it can be, each on its own.
//!
//! With debug assertions, every box that is taken is also generated again, and the two compared.

use std::collections::HashMap;
use std::sync::Arc;

use lode_css::StyledDocument;
use lode_dom::{Document, Epoch, NodeId, NodeMap};
use lode_image::DecodedImage;

use crate::box_gen::{BoxContent, BoxExtra, BoxNode, InlineItem};
use crate::counters::Notes;
use crate::replaced::ImageMap;

/// Most boxes of elements in a box tree that is kept.
pub(crate) const MAX_BOXES: usize = 1 << 17;
/// Most inline items of a block that the block cache looks at one by one.
pub(crate) const MAX_ITEMS: usize = 64;
/// Most names of elements that are looked up again to find out whether they still are of the same.
const MAX_IDS: usize = 1024;

type Urls = HashMap<Arc<str>, Arc<DecodedImage>>;

/// The box tree of the last pass.
#[derive(Default)]
pub(crate) struct Store {
    /// The boxes of the root element and the top layer, between two passes.
    trees: Vec<BoxNode>,
    /// The boxes that can be asked for, with their elements (`None` once taken).
    boxes: Vec<Option<(NodeId, BoxNode)>>,
    /// By node slot: 1 + the index in `boxes` of the box of the element there, 0 for none.
    at: Vec<u32>,
    /// What boxes used of the counters and quotes around them, for those that say so.
    notes: NodeMap<Notes>,
    /// When the box tree was made, and of which styles.
    since: Option<(Epoch, u64)>,
    /// The images it was made with.
    images: ImageMap,
    /// The elements that were asked for by name: the root of the tree they are in, and the name.
    ids: HashMap<(NodeId, Box<str>), Option<NodeId>>,
    /// Counts the box generations.
    pub(crate) pass: u32,
    /// The number of boxes of elements in the tree that is being generated.
    pub(crate) made: u32,
    /// Kept boxes used since creation, counting every box of an element in them.
    pub(crate) hits: u64,
}

impl Store {
    /// Begins a box generation: `doc`, `styles` and `images` are what it is made of.
    pub(crate) fn begin(&mut self, doc: &Document, styles: &StyledDocument, images: &ImageMap) {
        self.pass = self.pass.wrapping_add(1);
        self.boxes.clear();
        let trees = std::mem::take(&mut self.trees);
        let lineage = styles.lineage(doc);
        let usable = self
            .since
            .is_some_and(|(epoch, of)| doc.tells_changes(epoch) && lineage == Some(of))
            && same_urls(&self.images.urls, &images.urls)
            && same_urls(&self.images.shapes, &images.shapes)
            && self.ids.iter().all(|((root, id), found)| {
                doc.contains(*root) && doc.element_by_id(*root, id) == *found
            });
        if !usable {
            self.since = None;
            self.notes.clear();
            self.ids.clear();
            self.images = images.clone();
            return;
        }
        self.compare_images(doc, images);
        self.at.clear();
        self.at.resize(doc.len(), 0);
        for tree in trees {
            self.open(tree);
        }
    }

    /// Stamps the elements in `doc` that have another image in `images`.
    fn compare_images(&mut self, doc: &Document, images: &ImageMap) {
        let same = |a: &crate::ImageEntry, b: &crate::ImageEntry| {
            a.density.to_bits() == b.density.to_bits() && same_image(&a.image, &b.image)
        };
        let mut other = false;
        for (&el, entry) in images.iter() {
            if !self.images.get(&el).is_some_and(|e| same(e, entry)) {
                doc.touch(el);
                other = true;
            }
        }
        for &el in self.images.keys().filter(|el| !images.contains_key(el)) {
            if doc.contains(el) {
                doc.touch(el);
            }
            other = true;
        }
        if other {
            self.images = images.clone();
        }
    }

    /// Whether the part of `doc` at `el` is another than the one its kept box was made of.
    pub(crate) fn changed(&self, doc: &Document, el: NodeId) -> bool {
        self.since
            .is_none_or(|(epoch, _)| doc.changed_since(el, epoch))
    }

    /// Takes the kept box of the element `el`, if there is one.
    pub(crate) fn take(&mut self, el: NodeId) -> Option<BoxNode> {
        self.since?;
        let i = (*self.at.get(el.index())? as usize).checked_sub(1)?;
        let slot = self.boxes.get_mut(i)?;
        match slot {
            Some((n, _)) if *n == el => slot.take().map(|(_, b)| b),
            _ => None,
        }
    }

    /// Makes the boxes in `b` ones that can be taken on their own.
    pub(crate) fn open(&mut self, b: BoxNode) {
        let mut stack = vec![b];
        while let Some(b) = stack.pop() {
            let mut each = |c: BoxNode| match c.node {
                Some(el) if c.whole.depth != 0 => self.put(el, c),
                _ => stack.push(c),
            };
            match b.content {
                BoxContent::Blocks(blocks) => blocks.into_iter().for_each(&mut each),
                BoxContent::Inline(items) => {
                    for item in items {
                        if let InlineItem::Atomic(a) = item {
                            each(a.node);
                        }
                    }
                }
            }
            b.abs.into_iter().for_each(|a| each(a.node));
        }
    }

    fn put(&mut self, el: NodeId, mut b: BoxNode) {
        // Both are given to it by what is around it.
        b.inline_relative = None;
        if matches!(b.extra.as_deref(), Some(BoxExtra::Marker(..))) {
            b.extra = None;
        }
        if let Some(at) = self.at.get_mut(el.index()) {
            self.boxes.push(Some((el, b)));
            *at = self.boxes.len() as u32;
        }
    }

    /// What the kept box of `el` found around it.
    pub(crate) fn notes(&self, el: NodeId) -> Option<&Notes> {
        self.notes.get(&el)
    }

    pub(crate) fn note(&mut self, el: NodeId, notes: Notes) {
        self.notes.insert(el, notes);
    }

    /// Notes that a box was made of what the element is that has the name `id` in the tree of
    /// `root`.
    pub(crate) fn note_id(&mut self, root: NodeId, id: &str, found: Option<NodeId>) {
        self.ids.insert((root, id.into()), found);
    }

    /// Keeps the box trees `trees` for the next pass. They were made of `doc` and `styles`.
    pub(crate) fn keep(&mut self, trees: Vec<BoxNode>, doc: &Document, styles: &StyledDocument) {
        self.boxes.clear();
        self.since = None;
        if self.made as usize > MAX_BOXES || self.ids.len() > MAX_IDS {
            return;
        }
        if self.notes.len() > self.made as usize {
            self.notes.retain(|&el, _| doc.contains(el));
        }
        if let Some(lineage) = styles.lineage(doc) {
            self.since = Some((doc.start_epoch(), lineage));
            self.trees = trees;
        }
    }
}

fn same_image(a: &Option<Arc<DecodedImage>>, b: &Option<Arc<DecodedImage>>) -> bool {
    match (a, b) {
        (Some(a), Some(b)) => Arc::ptr_eq(a, b),
        (None, None) => true,
        _ => false,
    }
}

fn same_urls(a: &Urls, b: &Urls) -> bool {
    a.len() == b.len()
        && a.iter()
            .all(|(url, image)| b.get(url).is_some_and(|i| Arc::ptr_eq(i, image)))
}

/// What is different between the boxes `a` and `b` or in them, styles by value and without what
/// layout keeps in them.
#[cfg(debug_assertions)]
pub(crate) fn difference(a: &BoxNode, b: &BoxNode) -> Option<String> {
    let mut stack = vec![(a, b)];
    while let Some((a, b)) = stack.pop() {
        let differs = |what: &str| Some(format!("{what} of {:?} {:?}", a.kind, a.node));
        if a.kind != b.kind || a.node != b.node {
            return Some(format!("{:?} {:?} for {:?}", a.kind, a.node, b.node));
        }
        if a.order != b.order {
            return differs("the tree-order key");
        }
        if !same_style(&a.style, &b.style) {
            return differs("the style");
        }
        let extra = match (a.extra.as_deref(), b.extra.as_deref()) {
            (Some(BoxExtra::Replaced(x)), Some(BoxExtra::Replaced(y))) => {
                // The picture of a canvas is made anew for every pass.
                (x.canvas_size.is_some() || same_image(&x.image, &y.image))
                    && match (&x.gradient, &y.gradient) {
                        (Some(a), Some(b)) => Arc::ptr_eq(a, b) || a == b,
                        (None, None) => true,
                        _ => false,
                    }
                    && x.canvas_size == y.canvas_size
                    && x.control == y.control
                    && x.density.to_bits() == y.density.to_bits()
                    && x.svg == y.svg
            }
            (Some(BoxExtra::Marker(m, x)), Some(BoxExtra::Marker(n, y))) => m == n && x == y,
            (None, None) => true,
            (Some(x), Some(y)) => format!("{x:?}") == format!("{y:?}"),
            _ => false,
        };
        if !extra {
            return differs("the extra data");
        }
        if format!("{:?}", a.inline_relative) != format!("{:?}", b.inline_relative) {
            return differs("the offsets of inline elements");
        }
        match (&a.first_line, &b.first_line) {
            (None, None) => {}
            (Some(x), Some(y)) if x.node == y.node && x.style == y.style => {}
            _ => return differs("the first line"),
        }
        if a.abs.len() != b.abs.len() || a.abs.iter().zip(&b.abs).any(|(x, y)| x.anchor != y.anchor)
        {
            return differs("the out-of-flow boxes");
        }
        stack.extend(a.abs.iter().zip(&b.abs).map(|(x, y)| (&x.node, &y.node)));
        match (&a.content, &b.content) {
            (BoxContent::Blocks(x), BoxContent::Blocks(y)) if x.len() == y.len() => {
                stack.extend(x.iter().zip(y));
            }
            (BoxContent::Inline(x), BoxContent::Inline(y)) if x.len() == y.len() => {
                for (i, (p, q)) in x.iter().zip(y).enumerate() {
                    match (p, q) {
                        (InlineItem::Atomic(p), InlineItem::Atomic(q)) if p.wrap == q.wrap => {
                            stack.push((&p.node, &q.node));
                        }
                        _ if same_item(p, q) => {}
                        _ => return differs(&format!("item {i}")),
                    }
                }
            }
            _ => return differs("the content"),
        }
    }
    None
}

/// Whether the styles are equal, or one that holds a NaN.
#[cfg(debug_assertions)]
#[allow(clippy::eq_op)]
fn same_style(a: &lode_css::SharedStyle, b: &lode_css::SharedStyle) -> bool {
    a == b || **b != **b
}

/// [`difference`] for two inline items.
#[cfg(debug_assertions)]
fn same_item(a: &InlineItem, b: &InlineItem) -> bool {
    match (a, b) {
        (
            InlineItem::Text {
                node,
                style,
                generated,
                first_line,
                option_selected,
                marker: _,
            },
            InlineItem::Text {
                node: node2,
                style: style2,
                generated: generated2,
                first_line: first_line2,
                option_selected: selected2,
                marker: _,
            },
        ) => {
            node == node2
                && same_style(style, style2)
                && generated == generated2
                && first_line == first_line2
                && option_selected == selected2
        }
        (InlineItem::Open(x), InlineItem::Open(y)) => {
            x.node == y.node
                && same_style(&x.style, &y.style)
                && x.alpha.to_bits() == y.alpha.to_bits()
                && x.first_line == y.first_line
                && x.abs == y.abs
        }
        (InlineItem::Close, InlineItem::Close) => true,
        (InlineItem::LineBreak(x), InlineItem::LineBreak(y)) => x == y,
        _ => false,
    }
}
