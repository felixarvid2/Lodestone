//! Reuse of the boxes of unchanged blocks across box generations.
//!
//! After a layout pass with block reuse ([`crate::LayoutCache::with_block_reuse`]), the box tree
//! is not dropped: its plain text blocks (a block box whose content is only the text items of its
//! element's own text children) and its plain containers (a block box whose content is only the
//! boxes of plain blocks, one per element child) are kept by element ([`Store::keep`]), a
//! container with its whole subtree, and the next box generation takes such a box instead of
//! generating it again ([`crate::box_gen`], `Builder::reused`).
//!
//! A kept box is used only where generating it again would give the same box, field for field
//! except the tree-order keys (which are set anew on every box of the subtree). For every element
//! of the subtree, box generation checks what generating it reads: the element has the same style
//! allocation; it has no `::before`, `::after`, `::first-letter` or `::first-line` style and is
//! not a replaced element, form control or closed `details` (the checks box generation itself
//! makes for these); a text block's text children are the same nodes in the same order (their
//! text is not part of the box) and it has no element children; a container's element children
//! that generate boxes are the elements of its child boxes in the same order, and its text
//! children are all collapsible white space under a style that collapses and wraps it (which is
//! what makes such text generate nothing between blocks; the text itself is checked, since it
//! changes without a new node). Below the subtree's root, the elements also have no counter
//! properties, are not `li`, `ol`, `ul` or `menu` (which reset, set or increment `list-item`
//! implicitly) and are not list items (their style is `block` or `flow-root`): skipping their
//! generation skips no counter change (the root's own counter properties are applied before it
//! is taken, as for a generated box). Such a subtree touches no quote state (no generated
//! content), no image, no `<use>` reference (HTML elements only), no table fix-up, run-in or
//! out-of-flow box (its boxes are all `block` or `flow-root`, in flow), and generating it again
//! would apply no `::first-letter` or `::first-line` of its own; the nesting depth is checked
//! against [`crate::box_gen::MAX_DEPTH`] for every element. So skipping its generation changes
//! nothing else.
//!
//! A box is kept only when nothing wrote to it or to any box below it after it was generated (a
//! parent's `::first-letter` or `::first-line`, a run-in, a marker, inline effects, overflow
//! propagation): its style is still the element's allocation (a write to a shared style copies it
//! first), its text item styles are still derived from it with opacity 1 (a write clears the
//! derivation), it has no extra data, and a container's child boxes are all element boxes (a
//! run-in adds an anonymous one). No kept box holds a memoised layout value.
//!
//! A container whose check fails is not dropped: its child boxes that are not on the way to the
//! element that failed are put back in the store, each to be taken (and checked) on its own.

use lode_css::{Display, SharedStyle, StyledDocument};
use lode_dom::{Document, NodeData, NodeId};

use crate::BoxKind;
use crate::box_gen::{BoxContent, BoxNode, InlineItem};

/// Most boxes kept between passes, counting every box of a kept subtree.
pub(crate) const MAX_BOXES: usize = 8192;
/// Most boxes box generation checks against the document in one pass. A kept subtree that fails
/// its check puts its other child boxes back, which are checked again when taken, so a box can be
/// checked more than once; past this many checks, kept boxes are not used (box generation is then
/// what it is without them).
pub(crate) const MAX_CHECKS: usize = 4 * MAX_BOXES;
/// Most text items of a kept box (one per text child of its element).
pub(crate) const MAX_ITEMS: usize = 16;

/// The plain blocks of the last box tree, by element.
#[derive(Default)]
pub(crate) struct Store {
    /// The kept boxes with their elements (`None` once taken).
    boxes: Vec<Option<(NodeId, BoxNode)>>,
    /// By node slot of the document the boxes were kept from: 1 + the index in `boxes` of the
    /// slot's box, 0 for none. A slot reused by another node finds a box of another id.
    at: Vec<u32>,
    /// By node slot, while [`Store::keep`] runs: 0 for no box seen, 1 for a box that is not kept
    /// whole (or an element with two boxes), `n + 1` for a box kept whole with its `n` boxes.
    whole: Vec<u32>,
    /// Kept boxes used since creation, counting every box of a reused subtree.
    pub(crate) hits: u64,
}

impl Store {
    /// Takes the kept box of element `el`, if any (to be checked by the caller).
    pub(crate) fn take(&mut self, el: NodeId) -> Option<BoxNode> {
        let i = (*self.at.get(el.index())? as usize).checked_sub(1)?;
        let slot = self.boxes.get_mut(i)?;
        if slot.as_ref().is_some_and(|(n, _)| *n == el) {
            slot.take().map(|(_, b)| b)
        } else {
            None
        }
    }

    /// Puts the kept box `b` of element `el` (taken before) back, to be taken on its own.
    fn put(&mut self, el: NodeId, b: BoxNode) {
        let Some(at) = self.at.get_mut(el.index()) else {
            return;
        };
        self.boxes.push(Some((el, b)));
        *at = self.boxes.len() as u32;
    }

    /// Puts back the child boxes of the taken container `root` that are not on `path`, the
    /// elements from a child of `root` down to the element whose check failed (empty when the
    /// root's own check failed), and the child boxes of that element. The boxes on the path are
    /// dropped: they are generated again. Iterative.
    pub(crate) fn split(&mut self, root: BoxNode, path: &[NodeId]) {
        let mut cur = root;
        for &next in path {
            let BoxContent::Blocks(children) = cur.content else {
                return;
            };
            let mut found = None;
            for child in children {
                match child.node {
                    Some(el) if el == next && found.is_none() => found = Some(child),
                    Some(el) => self.put(el, child),
                    None => {}
                }
            }
            match found {
                Some(b) => cur = b,
                None => return,
            }
        }
        if let BoxContent::Blocks(children) = cur.content {
            for child in children {
                if let Some(el) = child.node {
                    self.put(el, child);
                }
            }
        }
    }

    /// Replaces the kept boxes by the plain blocks of the box tree `root`, which was generated
    /// from `doc` and `styles`: the largest subtrees that are kept whole, at most [`MAX_BOXES`]
    /// boxes in all. Iterative: one pass up the tree finds the subtrees, one down takes them.
    pub(crate) fn keep(&mut self, root: BoxNode, doc: &Document, styles: &StyledDocument) {
        self.boxes.clear();
        self.at.clear();
        self.at.resize(doc.len(), 0);
        self.whole.clear();
        self.whole.resize(doc.len(), 0);
        self.mark_whole(&root, styles);
        let mut kept = 0usize;
        // The root's box is always generated (box generation takes boxes below it).
        let root_el = root.node;
        let mut stack = vec![root];
        while let Some(mut b) = stack.pop() {
            if kept >= MAX_BOXES {
                break;
            }
            if let Some(el) = b.node
                && b.node != root_el
                && let Some(n) = self.whole.get(el.index()).and_then(|w| w.checked_sub(1))
                && n > 0
                && kept + n as usize <= MAX_BOXES
                && let Some(at) = self.at.get_mut(el.index())
                && *at == 0
            {
                self.boxes.push(Some((el, b)));
                *at = self.boxes.len() as u32;
                kept += n as usize;
                continue;
            }
            match &mut b.content {
                BoxContent::Blocks(v) => stack.append(v),
                BoxContent::Inline(items) => {
                    stack.extend(items.drain(..).filter_map(|i| match i {
                        InlineItem::Atomic(a) => Some(a.node),
                        _ => None,
                    }));
                }
            }
            stack.extend(b.abs.drain(..).map(|a| a.node));
        }
    }

    /// Fills [`Store::whole`] for the boxes of the tree `root`, children before their parent.
    fn mark_whole(&mut self, root: &BoxNode, styles: &StyledDocument) {
        // (box, whether its children are done)
        let mut stack = vec![(root, false)];
        while let Some((b, done)) = stack.pop() {
            if !done {
                stack.push((b, true));
                match &b.content {
                    BoxContent::Blocks(v) => stack.extend(v.iter().map(|c| (c, false))),
                    BoxContent::Inline(items) => {
                        stack.extend(items.iter().filter_map(|i| match i {
                            InlineItem::Atomic(a) => Some((&a.node, false)),
                            _ => None,
                        }));
                    }
                }
                stack.extend(b.abs.iter().map(|a| (&a.node, false)));
                continue;
            }
            let Some(el) = b.node else { continue };
            let n = self.whole_size(b, styles).unwrap_or(0);
            if let Some(w) = self.whole.get_mut(el.index()) {
                // An element with two boxes (the content of an SVG `<use>`) is not kept whole.
                *w = if *w == 0 { n + 1 } else { 1 };
            }
        }
    }

    /// The number of boxes of `b`'s subtree when it is kept whole (its children are marked).
    fn whole_size(&self, b: &BoxNode, styles: &StyledDocument) -> Option<u32> {
        unwritten(b, styles)?;
        match &b.content {
            BoxContent::Inline(items) => (items.len() <= MAX_ITEMS
                && items.iter().all(|i| {
                    matches!(i, InlineItem::Text {
                        style,
                        generated: None,
                        first_line: None,
                        ..
                    } if style.opacity.to_bits() == 1f32.to_bits()
                        && style.origin().is_some_and(|o| SharedStyle::ptr_eq(o, &b.style)))
                }))
            .then_some(1),
            BoxContent::Blocks(v) => {
                if v.is_empty() {
                    return None;
                }
                let mut n = 1u32;
                for c in v {
                    let ce = c.node?;
                    let w = self.whole.get(ce.index())?.checked_sub(1)?;
                    if w == 0 {
                        return None;
                    }
                    n = n.saturating_add(w);
                }
                (n as usize <= MAX_BOXES).then_some(n)
            }
        }
    }
}

/// The element of `b` when `b` is an element's block box that nothing wrote to after its
/// generation (its content aside).
fn unwritten(b: &BoxNode, styles: &StyledDocument) -> Option<NodeId> {
    let el = b.node?;
    (b.kind == BoxKind::Block
        && b.extra.is_none()
        && b.abs.is_empty()
        && b.first_line.is_none()
        && b.inline_relative.is_none()
        && matches!(b.style.display, Display::Block | Display::FlowRoot)
        && styles
            .shared(el)
            .is_some_and(|s| SharedStyle::ptr_eq(s, &b.style)))
    .then_some(el)
}

/// Whether the text item nodes of the kept box `b` are exactly the text children of `el`, and
/// `el` has no element children.
pub(crate) fn same_text_children(doc: &Document, el: NodeId, b: &BoxNode) -> bool {
    let BoxContent::Inline(items) = &b.content else {
        return false;
    };
    let mut items = items.iter();
    for c in doc.children(el) {
        match doc.data(c) {
            NodeData::Text(_) => match items.next() {
                Some(InlineItem::Text { node, .. }) if *node == c => {}
                _ => return false,
            },
            NodeData::Element(_) => return false,
            _ => {}
        }
    }
    items.next().is_none()
}
