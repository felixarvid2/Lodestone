//! Reuse of the boxes of unchanged blocks across box generations.
//!
//! After a layout pass with block reuse ([`crate::LayoutCache::with_block_reuse`]), the box tree
//! is not dropped: its plain inline blocks (a block box whose content is only the inline items of
//! its element's text children and plain inline descendants: text, the inline boxes of elements
//! such as `<a>`, `<em>` or `<code>`, the line breaks of `<br>`, the text of `::before` and
//! `::after` whose `content` is strings, counters, quotes or attributes (its text computed
//! again), the atomic boxes of `inline-block` elements that
//! are plain blocks themselves, with their subtrees, and images) and its plain containers (a block box whose
//! content is only the boxes of plain blocks, one per element child, and the anonymous blocks
//! around the runs of inline content between them) are kept by element
//! ([`Store::keep`]), a container with its whole subtree, and the next box generation takes such
//! a box instead of generating it again ([`crate::box_gen`], `Builder::reused`).
//!
//! A kept box is used only where generating it again would give the same box, field for field
//! except the tree-order keys (which are set anew on every box of the subtree). For every element
//! of the subtree, box generation checks what generating it reads: the element has the same style
//! allocation; it has no `::first-letter` or `::first-line` style (its `::before` and `::after`
//! are checked below, a container's as part of its first and last runs) and is not a replaced
//! element, form control or closed `details` (the checks box generation itself
//! makes for these); a container's element children that generate boxes are the elements of its
//! child boxes in the same order, and its text children are all collapsible white space under a
//! style that collapses and wraps it (which is what makes such text generate nothing between
//! blocks; the text itself is checked, since it changes without a new node), except for the runs
//! of inline content between block children that have an anonymous block: such a run is walked
//! as an inline block's items are (below), up to the next child that is a block, its items must
//! still not be blank (a blank run gets no anonymous block; text changes without a new node), and
//! the anonymous block's style is compared by value with the one made from the container's
//! style (it has no provenance). A container's own `::before` is the start of its first run and
//! its `::after` the end of its last (the run that reaches the end of its children), checked as
//! an inline block's are (below); where that run has no anonymous block (it is blank), they must
//! generate nothing now (`Builder::generates_nothing`). Its `::after` is computed with its last
//! run, before its child blocks are checked: these change no counter and compute no quotes
//! (below), so the order changes no text. An inline
//! block's
//! items are walked against its DOM subtree as `collect` would push them (`Builder::
//! same_inline_content`): each text child (of the block or of an inline descendant) is the next
//! text item, whose style was derived from its parent's current style allocation with the
//! current opacity of the inline elements around it (the text itself is not part of the box);
//! each descendant element that generates boxes is either an HTML `<br>` with `display: inline`
//! and no counter properties, which is the next item, a line break (box generation gives it
//! nothing else: no generated content, none of its children and no style, so its other
//! properties, `clear` among them, are not part of the box; layout does not read a line break's
//! `clear`), or an HTML `inline` element that is not `<br>`, a replaced element, form control or
//! `details`, with no `::before` or `::after` style and in no first-line context, whose `Open`
//! and `Close` items are there exactly when it gets an inline box now (with its style allocation
//! and opacity), or an HTML `inline-block` element whose atomic item has the `wrap` of its
//! parent's style and a box whose style is the element's allocation (the opacity of the inline
//! elements around it is 1, so `atomic` writes none), the box then checked as a kept block of
//! its own (its intrinsic sizes, memoised by the last layout, are dropped), or an HTML `img`
//! with `display: inline` or `inline-block` and no counter properties, whose atomic item is
//! replaced by the one box generation makes for it now (its box reads the image map and `alt`;
//! an image has no children and no generated content). Before and after the
//! children of the block and of each inline element, the items of its `::before` and `::after`
//! are checked (`Builder::generated_text`, `same_generated_item`): none when it generates
//! nothing, else a `display: inline` pseudo-element without an inline box or first-line style
//! whose `content` is strings, `attr()`, `counter()` and `counters()`, and quotes and counter
//! properties of its own in the root's own inline content only (below), one text item with the style derived
//! from the pseudo-element's allocation. Its text is computed again now, as box generation
//! computes it at that point (from the counters, the quote depth and the element's attributes),
//! and written to the kept item: the kept text is never compared. Whether there is an item at
//! all follows the new text (empty text has none), so a kept item that is missing or left over
//! fails the check. A counter that `counter()` or `counters()` reads must be in scope: reading
//! one that is not instantiates it in the current counter frame, and the check enters no frames;
//! in scope, reading changes nothing, and the kept subtree changes no counter (below), so the
//! values are those at the subtree's place in whatever order the walk visits it. Quotes change
//! the quote depth for what follows, so they are computed only in the walk of the kept root's
//! own inline content, which is in tree order and comes first (inline-blocks are checked after
//! it, and a container's child blocks after its runs): a box holding generated text with quotes
//! is kept as a root only (`ROOT_ONLY`), never in a kept container or inline-block, as a list
//! item is (below). [`Store::keep`] looks for such text only after a box generation that
//! computed quotes ([`Store::quotes`]); the check refuses quotes outside the root's own content
//! (`Builder::in_root_content`) either way, so the flag only saves splitting a container on
//! every pass. (A pseudo-element whose quotes generated nothing has no item, so its block can be
//! kept in a container, which then fails its check at the block on the passes where the quotes
//! generate text: generated again, never wrong.) The counter properties of a pseudo-element
//! (`h2::before { counter-increment: h; content: counter(h) }`) change the counters for what
//! follows, so they are applied, as box generation applies them before computing its text, only
//! in that same walk, and such a box is kept as a root only too (`Builder::counter_ops`). A
//! `counter-increment` or `counter-set` must name counters in scope (after the pseudo-element's
//! own reset): else applying it instantiates one in the current frame. A `counter-reset` is
//! taken on the root's own `::before` and `::after` only: its counter lives in the frame of the
//! root's children, which the check enters once (nothing else in the walk creates a counter, so
//! entering it late gives the same frame) and leaves when the check succeeds, as box generation
//! leaves it after the root's `::after`; an inline element's frame is not entered. Once a
//! pseudo-element changed counters in a check, generated text outside the root's own content
//! (in inline-blocks and child blocks, checked after the walk) may no longer read counters. The
//! whole counter state before the first change is saved and put back if the check fails.
//! Computed text also counts against the document's budget of computed text
//! (`counters::MAX_DYNAMIC_BYTES`); it is computed only while there is room for a whole string,
//! so that what it takes does not depend on the order. A failed check puts the quote depth and
//! the budget back before the box is generated. A run between a container's blocks that would
//! be blank but for computed generated text is kept only when some of that text is not blank
//! with its new text (`group_from` makes no anonymous block of a blank run; the run's other
//! items are those box generation makes now, so their blankness is the same). No item is left
//! over.
//! Below the subtree's
//! root, the elements (inline ones included) also have no counter properties, are not `li`,
//! `ol`, `ul` or `menu` (which reset, set or increment `list-item` implicitly) and are not list
//! items (their style is `block`, `flow-root` or `inline`): skipping their generation skips no
//! counter change (the root's own counter properties are applied before it is taken, as for a
//! generated box). Such a subtree touches no quote state but through the root's own generated
//! text, computed in tree order (above), no
//! image it does not generate again, no `<use>` reference (HTML elements only), no table
//! fix-up, run-in, form control atomic inline or out-of-flow box (its boxes are all `block`, `flow-root` or
//! `inline-block`, in flow, and its inline elements `inline`), and
//! generating it again would apply no `::first-letter` or `::first-line` of its own; the nesting
//! depth is checked against [`crate::box_gen::MAX_DEPTH`] for every element. So skipping its
//! generation changes nothing else. Builds with debug assertions generate every reused box again
//! and compare the two (`same_box`).
//!
//! A list item (`display: list-item` or `flow-root list-item`) is kept as the root of a kept box
//! only, never below the root of a kept container: a container with a list item child is not
//! kept whole (so a `ul` or `ol` and its ancestors are generated again, and its items are taken
//! each on its own). It is kept without its marker, which [`Store::keep`] takes off
//! (`strip_marker`): an outside marker (the box's extra data, the only extra data a kept box may
//! have had) or an inside marker (the first item of the item's inline content: generated text of
//! the element whose style is not derived from a pseudo-element's, `is_marker_item`; the text of
//! `::before` and `::after` has such a style). An inside marker that box generation put into a
//! block below the item, or that was all its content, is not kept. What is left is the box
//! `Builder::block` generates for the item. Box generation computes the marker of a taken item
//! anew, from the counters at its place and the item's `list-style-type` and `::marker` style,
//! and attaches it as it does to a generated box (`Builder::push_block`), so a renumbered item
//! gets the marker a fresh layout gives it; the item's own counter properties (its implicit
//! `list-item` increment, its `value`) are applied before it is taken, as for any root. No marker
//! text is compared: it is not part of the kept box.
//!
//! A box is kept only when nothing wrote to it or to any box below it after it was generated (a
//! parent's `::first-letter` or `::first-line`, a run-in, a marker other than a list item's own,
//! which is taken off, inline effects, overflow propagation): its style is still the element's allocation (a write to a shared style copies it
//! first), its text item styles are still derived (a write clears the derivation), its inline
//! boxes are not markers and have no first-line style, it has no extra data, and a container's
//! child boxes are element boxes or anonymous blocks around inline content (box generation
//! accepts an anonymous block only where the walk matches it to a run of the DOM, which rejects
//! the one a run-in adds). The only memoised layout value of a kept box, an atomic inline's
//! intrinsic sizes, is dropped when the box is taken. An `inline-block`'s box is kept only with
//! its block, never as an entry of its own.
//!
//! A container whose check fails is not dropped: its child boxes that are not on the way to the
//! element that failed are put back in the store, each to be taken (and checked) on its own.

use lode_css::{Display, ListStylePosition, SharedStyle, StyledDocument};
use lode_dom::{Document, NodeId};

use crate::BoxKind;
use crate::box_gen::{BoxContent, BoxExtra, BoxNode, InlineItem};

/// Most boxes kept between passes, counting every box of a kept subtree.
pub(crate) const MAX_BOXES: usize = 8192;
/// Most boxes box generation checks against the document in one pass. A kept subtree that fails
/// its check puts its other child boxes back, which are checked again when taken, so a box can be
/// checked more than once; past this many checks, kept boxes are not used (box generation is then
/// what it is without them).
pub(crate) const MAX_CHECKS: usize = 4 * MAX_BOXES;
/// Most inline items of a kept box (text items, and the `Open` and `Close` items of inline
/// boxes).
pub(crate) const MAX_ITEMS: usize = 64;
/// Set in a box count of [`Store::whole`] when the box holds generated text with quotes or
/// counter properties of its pseudo-element: it is
/// kept as the root of a kept box only (see the module docs).
const ROOT_ONLY: u32 = 1 << 31;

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
    /// Whether box generation computed generated text with quotes or counter properties of its
    /// pseudo-element (see `box_gen::order_dependent`) since the last
    /// [`Store::keep`] (set by `Builder::generated` and `Builder::generated_text`): only then
    /// does [`Store::keep`] look for such text in the kept boxes (`ROOT_ONLY`), which is not
    /// free.
    pub(crate) quotes: bool,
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
    fn put(&mut self, el: NodeId, mut b: BoxNode) {
        if b.style.display.is_list_item() {
            strip_marker(&mut b);
        }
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
        if std::mem::take(&mut self.quotes) {
            self.mark_whole::<true>(&root, styles);
        } else {
            self.mark_whole::<false>(&root, styles);
        }
        let mut kept = 0usize;
        // The root's box is always generated (box generation takes boxes below it).
        let root_el = root.node;
        let mut stack = vec![root];
        while let Some(mut b) = stack.pop() {
            if kept >= MAX_BOXES {
                break;
            }
            // An inline-block's box is kept with its block (box generation takes block boxes).
            if let Some(el) = b.node
                && b.kind == BoxKind::Block
                && b.node != root_el
                && let Some(n) = self
                    .whole
                    .get(el.index())
                    .and_then(|w| w.checked_sub(1))
                    .map(|n| n & !ROOT_ONLY)
                && n > 0
                && kept + n as usize <= MAX_BOXES
                && let Some(at) = self.at.get_mut(el.index())
                && *at == 0
            {
                // A list item is kept without its marker, which box generation gives it anew.
                if b.style.display.is_list_item() {
                    strip_marker(&mut b);
                }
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
    fn mark_whole<const Q: bool>(&mut self, root: &BoxNode, styles: &StyledDocument) {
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
            let n = self.whole_size::<Q>(b, styles).unwrap_or(0);
            if let Some(w) = self.whole.get_mut(el.index()) {
                // An element with two boxes (the content of an SVG `<use>`) is not kept whole.
                *w = if *w == 0 { n + 1 } else { 1 };
            }
        }
    }

    /// The number of boxes of `b`'s subtree when it is kept whole (its children are marked).
    /// `Q`: whether to look for generated text with quotes (see [`Store::quotes`]).
    fn whole_size<const Q: bool>(&self, b: &BoxNode, styles: &StyledDocument) -> Option<u32> {
        let el = unwritten(b, styles)?;
        // A list item's inside marker is the first item of its inline content (it is kept
        // without it); one put in a block below it, or one that was all the content, is not
        // kept.
        if b.style.display.is_list_item()
            && b.style.list_style_position == ListStylePosition::Inside
        {
            return match &b.content {
                BoxContent::Inline(items) => match items.split_first() {
                    Some((m, rest)) if is_marker_item(m, el) => {
                        if rest.is_empty() {
                            None
                        } else {
                            self.inline_size::<Q>(rest)
                        }
                    }
                    _ => self.inline_size::<Q>(items),
                },
                BoxContent::Blocks(_) => None,
            };
        }
        match &b.content {
            // Items nothing wrote to: text items with the style derived for them (a write clears
            // the derivation; the text of a node or generated text) and no first-line style,
            // inline boxes of elements that are not markers and have no first-line style, and
            // inline-blocks kept whole. Box generation checks every field of every item against
            // the document when it takes the box (generated text only where the pseudo-element's
            // content is strings).
            BoxContent::Inline(items) => self.inline_size::<Q>(items),
            BoxContent::Blocks(v) => {
                if v.is_empty() {
                    return None;
                }
                let mut n = 1u32;
                let ordered = v.iter().any(ordered_child);
                if ordered && v.iter().any(|c| c.kind != BoxKind::Block) {
                    return None;
                }
                for c in v {
                    let w = match c.node {
                        // The ordered check recomputes generated blocks and markers.
                        None if c.kind == BoxKind::Block => 1,
                        Some(ce) => self.whole.get(ce.index())?.checked_sub(1)?,
                        // A box with quotes is kept on its own (below, the flag fails `w`).
                        // An anonymous block around a run of inline content, which nothing
                        // wrote to (its style is checked by value when it is taken).
                        None if c.kind == BoxKind::AnonymousBlock
                            && c.extra.is_none()
                            && c.abs.is_empty()
                            && c.first_line.is_none()
                            && c.inline_relative.is_none() =>
                        {
                            match &c.content {
                                BoxContent::Inline(items) => self.inline_size::<Q>(items)?,
                                BoxContent::Blocks(_) => return None,
                            }
                        }
                        None => return None,
                    };
                    if w == 0 || w & ROOT_ONLY != 0 {
                        return None;
                    }
                    n = n.saturating_add(w);
                }
                (n as usize <= MAX_BOXES).then_some(if ordered { n | ROOT_ONLY } else { n })
            }
        }
    }

    /// The number of boxes of an inline content `items` kept whole (its box and the boxes of
    /// its atomic inlines with their subtrees): items nothing wrote to, see
    /// [`Store::whole_size`]. An atomic inline is the box of an `inline-block` kept whole.
    fn inline_size<const Q: bool>(&self, items: &[InlineItem]) -> Option<u32> {
        if items.len() > MAX_ITEMS {
            return None;
        }
        let mut n = 1u32;
        let mut flags = 0;
        for i in items {
            match i {
                // The text of a text node or of a `::before` / `::after` (whose text box
                // generation computes again; with quotes, only as a kept root's own content).
                InlineItem::Text {
                    style,
                    first_line: None,
                    generated,
                    ..
                } if style.origin().is_some() => {
                    if Q && generated.is_some()
                        && style
                            .origin()
                            .is_some_and(|o| crate::box_gen::order_dependent(o))
                    {
                        flags = ROOT_ONLY;
                    }
                }
                InlineItem::Open(o) if o.abs.is_none() && o.first_line.is_none() => {}
                InlineItem::Close | InlineItem::LineBreak(_) => {}
                // An image, which box generation generates again when it takes the box.
                InlineItem::Atomic(a) if matches!(a.node.extra.as_deref(), Some(BoxExtra::Replaced(r)) if r.control.is_none()) =>
                {
                    n = n.saturating_add(1);
                }
                InlineItem::Atomic(a) if a.node.kind == BoxKind::InlineBlock => {
                    let w = self.whole.get(a.node.node?.index())?.checked_sub(1)?;
                    if w == 0 || w & ROOT_ONLY != 0 {
                        return None;
                    }
                    n = n.saturating_add(w);
                }
                _ => return None,
            }
        }
        (n as usize <= MAX_BOXES).then_some(n | flags)
    }
}

/// The element of `b` when `b` is an element's block box (or the box of an `inline-block`)
/// that nothing wrote to after its generation (its content aside).
fn unwritten(b: &BoxNode, styles: &StyledDocument) -> Option<NodeId> {
    let el = b.node?;
    let list_item = b.kind == BoxKind::Block && b.style.display.is_list_item();
    (match b.kind {
        BoxKind::Block => {
            list_item || matches!(b.style.display, Display::Block | Display::FlowRoot)
        }
        BoxKind::InlineBlock => b.style.display == Display::InlineBlock,
        _ => false,
    } && match b.extra.as_deref() {
        None => true,
        // The outside marker of a list item (box generation gives it anew).
        Some(BoxExtra::Marker(..)) => {
            list_item && b.style.list_style_position == ListStylePosition::Outside
        }
        Some(_) => false,
    } && b.abs.is_empty()
        && b.first_line.is_none()
        && b.inline_relative.is_none()
        && styles
            .shared(el)
            .is_some_and(|s| SharedStyle::ptr_eq(s, &b.style)))
    .then_some(el)
}

/// Whether `item` is the inside marker of the list item `el`: generated text of the element whose
/// style was made for it ([`crate::box_gen`], `attach_marker`), where the text of its `::before`
/// and `::after` has a style derived from the pseudo-element's.
fn is_marker_item(item: &InlineItem, el: NodeId) -> bool {
    matches!(item, InlineItem::Text { node, style, generated: Some(_), .. }
        if *node == el && style.origin().is_none())
}

/// Takes the marker off the box `b` of a list item kept whole (see [`Store::whole_size`]): its
/// outside marker, or its inside marker at the start of its inline content. What is left is the
/// box `Builder::block` generates for it, before the marker is attached.
pub(crate) fn strip_marker(b: &mut BoxNode) {
    b.extra = None;
    if let Some(el) = b.node
        && let BoxContent::Inline(items) = &mut b.content
        && items.first().is_some_and(|m| is_marker_item(m, el))
    {
        items.remove(0);
    }
}

/// These children change counters in tree order. Check their parent as a root.
pub(crate) fn ordered_child(b: &BoxNode) -> bool {
    b.kind == BoxKind::Block && (b.node.is_none() || b.style.display.is_list_item())
}

/// Whether the boxes `a` and `b` (a reused box and the box generated again for it) are equal
/// field for field, styles by value, with no extra data, out-of-flow children, inline-relative
/// offsets or first-line data (none of which a kept box has), except an image's replaced
/// content (compared field for field, the image by allocation). Atomic inlines are compared
/// with their `wrap`, without memoised intrinsic sizes, and their boxes recursively. Iterative.
#[cfg(debug_assertions)]
pub(crate) fn same_box(a: &BoxNode, b: &BoxNode) -> bool {
    let mut stack = vec![(a, b)];
    while let Some((a, b)) = stack.pop() {
        let bare = |b: &BoxNode| {
            matches!(b.extra.as_deref(), None | Some(BoxExtra::Marker(..)))
                && b.abs.is_empty()
                && b.inline_relative.is_none()
                && b.first_line.is_none()
        };
        if a.kind != b.kind
            || a.node != b.node
            || a.order != b.order
            || a.style != b.style
            || !match (a.extra.as_deref(), b.extra.as_deref()) {
                (None, None) => true,
                (Some(BoxExtra::Marker(m, x)), Some(BoxExtra::Marker(n, y))) => m == n && x == y,
                _ => false,
            }
            || !bare(a)
            || !bare(b)
        {
            return false;
        }
        match (&a.content, &b.content) {
            (BoxContent::Blocks(x), BoxContent::Blocks(y)) if x.len() == y.len() => {
                stack.extend(x.iter().zip(y));
            }
            (BoxContent::Inline(x), BoxContent::Inline(y)) if x.len() == y.len() => {
                for (p, q) in x.iter().zip(y) {
                    match (p, q) {
                        // Both without memoised sizes (a reused one has them dropped).
                        (InlineItem::Atomic(p), InlineItem::Atomic(q))
                            if p.wrap == q.wrap
                                && p.intrinsic.get().is_none()
                                && q.intrinsic.get().is_none() =>
                        {
                            match (p.node.extra.as_deref(), q.node.extra.as_deref()) {
                                (None, None) => stack.push((&p.node, &q.node)),
                                // An image generated again in place of the kept one.
                                (Some(BoxExtra::Replaced(x)), Some(BoxExtra::Replaced(y))) => {
                                    let (a, b) = (&p.node, &q.node);
                                    if !(a.kind == b.kind
                                        && a.node == b.node
                                        && a.order == b.order
                                        && a.style == b.style
                                        && matches!((&a.content, &b.content), (BoxContent::Blocks(u), BoxContent::Blocks(v)) if u.is_empty() && v.is_empty())
                                        && a.abs.is_empty()
                                        && b.abs.is_empty()
                                        && a.first_line.is_none()
                                        && b.first_line.is_none()
                                        && a.inline_relative.is_none()
                                        && b.inline_relative.is_none()
                                        && match (&x.image, &y.image) {
                                            (Some(i), Some(j)) => std::sync::Arc::ptr_eq(i, j),
                                            (None, None) => true,
                                            _ => false,
                                        }
                                        && x.control == y.control
                                        && x.density.to_bits() == y.density.to_bits())
                                    {
                                        return false;
                                    }
                                }
                                _ => return false,
                            }
                        }
                        _ if same_item(p, q) => {}
                        _ => return false,
                    }
                }
            }
            _ => return false,
        }
    }
    true
}

/// [`same_box`] for two inline items.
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
            },
            InlineItem::Text {
                node: node2,
                style: style2,
                generated: generated2,
                first_line: first_line2,
                option_selected: selected2,
            },
        ) => {
            node == node2
                && style == style2
                && generated == generated2
                && first_line == first_line2
                && option_selected == selected2
        }
        (InlineItem::Open(x), InlineItem::Open(y)) => {
            x.node == y.node
                && x.style == y.style
                && x.alpha.to_bits() == y.alpha.to_bits()
                && x.first_line == y.first_line
                && x.abs == y.abs
        }
        (InlineItem::Close, InlineItem::Close) => true,
        (InlineItem::LineBreak(x), InlineItem::LineBreak(y)) => x == y,
        _ => false,
    }
}
