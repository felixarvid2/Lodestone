//! Reuse of the boxes of plain text blocks across box generations.
//!
//! After a layout pass with block reuse ([`crate::LayoutCache::with_block_reuse`]), the box tree
//! is not dropped: its plain text blocks (a block box whose content is only the text items of its
//! element's own text children) are kept by element ([`Store::keep`]) and the next box generation
//! takes such a box instead of generating it again ([`crate::box_gen`], `Builder::reused`).
//!
//! A kept box is used only where generating it again would give the same box, field for field
//! except its tree-order key (which is set anew): the element has the same style allocation, its
//! text children are the same nodes in the same order (their text is not part of the box), it has
//! no element children, no `::before`, `::after`, `::first-letter` or `::first-line` style and is
//! not a replaced element or form control (the checks box generation itself makes for these).
//! Such a box touches no counter or quote state, no image and no `<use>` reference, so skipping
//! its generation changes nothing else. A box is kept only when nothing wrote to it after it was
//! generated (a parent's `::first-letter` or `::first-line`, a run-in, a marker, inline effects,
//! overflow propagation): its style is still the element's allocation (a write to a shared style
//! copies it first), its text item styles are still derived from it with opacity 1 (a write
//! clears the derivation), and it has no extra data. No kept box holds a memoised layout value.

use lode_css::{Display, SharedStyle, StyledDocument};
use lode_dom::{Document, NodeData, NodeId};

use crate::BoxKind;
use crate::box_gen::{BoxContent, BoxNode, InlineItem};

/// Most boxes kept between passes.
pub(crate) const MAX_BOXES: usize = 8192;
/// Most text items of a kept box (one per text child of its element).
pub(crate) const MAX_ITEMS: usize = 16;

/// The plain text blocks of the last box tree, by element.
#[derive(Default)]
pub(crate) struct Store {
    /// The kept boxes with their elements (`None` once taken).
    boxes: Vec<Option<(NodeId, BoxNode)>>,
    /// By node slot of the document the boxes were kept from: 1 + the index in `boxes` of the
    /// slot's box, 0 for none. A slot reused by another node finds a box of another id.
    at: Vec<u32>,
    /// Kept boxes used since creation.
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

    /// Replaces the kept boxes by the plain text blocks of the box tree `root`, which was
    /// generated from `doc` and `styles`, at most [`MAX_BOXES`] of them. Iterative.
    pub(crate) fn keep(&mut self, root: BoxNode, doc: &Document, styles: &StyledDocument) {
        self.boxes.clear();
        self.at.clear();
        self.at.resize(doc.len(), 0);
        let mut stack = vec![root];
        while let Some(mut b) = stack.pop() {
            if self.boxes.len() >= MAX_BOXES {
                break;
            }
            if let Some(el) = keepable(&b, styles) {
                // A box generated twice (the content of an SVG `<use>`) is kept once.
                if let Some(at) = self.at.get_mut(el.index())
                    && *at == 0
                {
                    self.boxes.push(Some((el, b)));
                    *at = self.boxes.len() as u32;
                }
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
}

/// The element of `b` when `b` is a plain text block nothing wrote to after its generation.
fn keepable(b: &BoxNode, styles: &StyledDocument) -> Option<NodeId> {
    let el = b.node?;
    if b.kind != BoxKind::Block
        || b.extra.is_some()
        || !b.abs.is_empty()
        || b.first_line.is_some()
        || b.inline_relative.is_some()
        || !matches!(b.style.display, Display::Block | Display::FlowRoot)
    {
        return None;
    }
    let BoxContent::Inline(items) = &b.content else {
        return None;
    };
    if items.len() > MAX_ITEMS
        || !styles
            .shared(el)
            .is_some_and(|s| SharedStyle::ptr_eq(s, &b.style))
    {
        return None;
    }
    items
        .iter()
        .all(|i| {
            matches!(i, InlineItem::Text {
                style,
                generated: None,
                first_line: None,
                ..
            } if style.opacity.to_bits() == 1f32.to_bits()
                && style.origin().is_some_and(|o| SharedStyle::ptr_eq(o, &b.style)))
        })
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
