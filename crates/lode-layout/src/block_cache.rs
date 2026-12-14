//! Exact reuse of a plain text block in normal flow. Box generation and
//! ancestor layout still run. At the point where a parent would lay out
//! the leaf, all its inputs are available, including collapsed margins.
//!
//! Such a block is laid out in its own frame, at y = 0, and then moved to
//! its place ([`own_frame`], [`place`]), with or without a cache. So its
//! layout does not depend on its position, bit for bit: an earlier sibling
//! that grew or was removed moves the block, and the stored layout is
//! reused at the new position with the same arithmetic a fresh layout uses.
//!
//! Entries hold the result in the block's own frame, before the parent
//! applies relative positioning and before conversion to parent-relative
//! coordinates. A hit shares the stored line boxes ([`crate::Lines`]): a write
//! to them (placing them, that conversion, selection, sticky offsets or
//! scrolling) copies them first, so it cannot modify the cached result. A block
//! that stays where it was on the last pass, or goes back to where it was on the
//! pass before (an edit above it toggling between two heights), shares its placed
//! and its parent-relative lines too ([`Placed`]), so it is not copied at all. No
//! cached references point into the DOM or the transient box tree.

use std::{
    cell::RefCell,
    collections::{HashMap, HashSet},
    sync::{Arc, Weak},
};

use lode_css::{ColumnSpan, ComputedStyle, Display, Float, Overflow, SharedStyle, TextTransform};
use lode_dom::{NodeData, NodeId};

use crate::{
    BoxKind, LayoutBox, LineBox, Lines, Point,
    block::{Adjoin, BlockLayout, BlockResult, CollapsedMargin, ContainingBlock},
    box_gen::{BoxContent, BoxNode, InlineItem},
    text_system::{TextSystem, finite},
};

// Separate from the viewport-independent glyph cache. Limit both retained
// elements and estimated owned bytes, checking before making any copies.
pub(crate) const MAX_ENTRIES: usize = 8192;
const MAX_BYTES: usize = 32 * 1024 * 1024;
pub(crate) const MAX_TEXT: usize = 16 * 1024;

#[derive(Clone, Copy, PartialEq)]
pub(crate) struct Placement {
    pub cb: ContainingBlock,
    pub incoming: CollapsedMargin,
    pub adjoin: Adjoin,
}

struct Entry {
    used: bool,
    placement: Placement,
    text_id: NodeId,
    text: String,
    text_style: SharedStyle,
    /// The text is upper-cased as Greek (see [`greek_uppercase`]).
    greek: bool,
    /// The layout in the block's own frame. Its lines are shared, so a hit copies them only when
    /// it moves them ([`place`]).
    layout: LayoutBox,
    /// The `y` (bits) of the last hit's [`place`], then of the latest one before it at another
    /// `y`.
    last_y: [Option<u32>; 2],
    /// The lines of hits placed where one of the two hits before them was too, the latest first:
    /// handed to every hit at their `y` unchanged (see [`Placed`]).
    placed: [Option<Box<Placed>>; 2],
    /// The lines of the latest hit or miss placed somewhere new, with that `y` (bits): a container
    /// entry that holds these very lines makes them the entry's placed lines there ([`adopt`]).
    fresh: Option<(u32, Weak<Vec<LineBox>>)>,
    baseline: Option<f32>,
    first_baseline: Option<f32>,
    margin_out: CollapsedMargin,
    collapsed_through: bool,
    work: usize,
    bytes: usize,
}

/// The lines of an entry placed at `y` (bits): what [`place`] makes of the stored lines there,
/// bit for bit, so a block that stays put (or moves back and forth between two places) shares
/// them with every pass instead of copying and moving its lines each time. `relative` is the same
/// for the conversion to parent-relative coordinates ([`crate::coords::make_relative`]), keyed by
/// the absolute content origin (bits) it subtracts. A shared list is never written to (a write
/// copies it first), so a tree's lines that are still this `Arc` hold exactly these values.
struct Placed {
    y: u32,
    lines: Arc<Vec<LineBox>>,
    relative: Option<(OriginBits, Arc<Vec<LineBox>>)>,
}

/// The bits of an absolute content origin (x, y).
type OriginBits = (u32, u32);

/// A multiplicative hash of the two words of a [`NodeId`] (the SipHash of `HashMap` costs more
/// than the lookups it serves here). The keys are arena slots the engine hands out, not chosen
/// by a page. The low bits of a product depend only on the low bits of its input, so `finish`
/// folds the high half in: slots a power of two apart, or a slot reused with a new generation,
/// still land in different buckets of the table.
#[derive(Default)]
struct NodeHasher(u64);

impl std::hash::Hasher for NodeHasher {
    fn write(&mut self, bytes: &[u8]) {
        for &b in bytes {
            self.write_u64(u64::from(b));
        }
    }
    fn write_u32(&mut self, n: u32) {
        self.write_u64(u64::from(n));
    }
    fn write_u64(&mut self, n: u64) {
        self.0 = (self.0.rotate_left(5) ^ n).wrapping_mul(0x51_7c_c1_b7_27_22_0a_95);
    }
    fn finish(&self) -> u64 {
        self.0 ^ (self.0 >> 32)
    }
}

type NodeMap<V> = HashMap<NodeId, V, std::hash::BuildHasherDefault<NodeHasher>>;

#[derive(Default)]
pub(crate) struct Store {
    entries: NodeMap<Box<Entry>>,
    containers: NodeMap<Box<Container>>,
    bytes: usize,
    pub(crate) hits: u64,
    pub(crate) container_hits: u64,
}

impl Store {
    pub(crate) fn forget(&mut self, changed: &HashSet<u32>) {
        self.entries.retain(|_, entry| {
            if changed.contains(&(entry.text_id.index() as u32)) {
                self.bytes -= entry.bytes;
                false
            } else {
                true
            }
        });
        self.containers.retain(|_, entry| {
            if entry
                .leaves
                .iter()
                .any(|l| changed.contains(&(l.text_id.index() as u32)))
            {
                self.bytes -= entry.bytes;
                false
            } else {
                true
            }
        });
    }

    // Stale generations, removed blocks and blocks that changed to a more
    // complex formatting context shouldn't permanently occupy the cache.
    pub(crate) fn finish_pass(&mut self) {
        self.entries.retain(|_, entry| {
            if std::mem::take(&mut entry.used) {
                true
            } else {
                self.bytes -= entry.bytes;
                false
            }
        });
        self.containers.retain(|_, entry| {
            if std::mem::take(&mut entry.used) {
                true
            } else {
                self.bytes -= entry.bytes;
                false
            }
        });
    }

    /// The number of container entries.
    #[cfg(test)]
    pub(crate) fn containers(&self) -> usize {
        self.containers.len()
    }

    /// The block style and the text style the entry of block `id` holds.
    #[cfg(test)]
    pub(crate) fn styles(&self, id: NodeId) -> Option<(&SharedStyle, &SharedStyle)> {
        self.entries
            .get(&id)
            .map(|e| (&e.layout.style, &e.text_style))
    }

    /// The style of the text item of the stored block of element `block` when that item is the
    /// text node `text` styled from `parent` with the accumulated inline opacity `alpha`: box
    /// generation reuses it instead of deriving an equal one (see `box_gen::shared_text_style`,
    /// the only derivation of a layout style). Costs no memory: the entry holds the style anyway.
    pub(crate) fn text_style(
        &self,
        block: NodeId,
        text: NodeId,
        parent: &SharedStyle,
        alpha: f32,
    ) -> Option<SharedStyle> {
        let e = self.entries.get(&block)?;
        (e.text_id == text
            && e.text_style
                .origin()
                .is_some_and(|o| SharedStyle::ptr_eq(o, parent))
            && e.text_style.opacity.to_bits() == alpha.to_bits())
        .then(|| e.text_style.clone())
    }

    fn remove(&mut self, id: NodeId) {
        if let Some(old) = self.entries.remove(&id) {
            self.bytes -= old.bytes;
        }
    }

    /// The parent-relative lines of `b`, whose absolute content origin is `origin`, when its lines
    /// are still the placed lines of its entry: the stored conversion when it subtracted the same
    /// origin, else the conversion made now (and stored). `None` for any other box.
    pub(crate) fn relative_lines(&mut self, b: &LayoutBox, origin: Point) -> Option<Lines> {
        let shared = b.lines.as_shared()?;
        let placed = self
            .entries
            .get_mut(&b.node?)?
            .placed
            .iter_mut()
            .flatten()
            .find(|p| Arc::ptr_eq(shared, &p.lines))?;
        let key = (origin.x.to_bits(), origin.y.to_bits());
        if let Some((k, lines)) = &placed.relative
            && *k == key
        {
            return Some(Lines::shared(Arc::clone(lines)));
        }
        // The arithmetic of `coords::shift_own_content` on a copy.
        let mut lines = Vec::clone(&placed.lines);
        crate::coords::shift_lines(&mut lines, -origin.x, -origin.y);
        let lines = Arc::new(lines);
        placed.relative = Some((key, Arc::clone(&lines)));
        Some(Lines::shared(lines))
    }
}

// Don't retain arbitrarily large lists from author styles. The styles of the layout and of the
// text item are shared with the page, but an entry can be the last holder of both, and of the
// style the text style was derived from when that is another one, so `cost` charges each at
// full size.
fn simple(s: &ComputedStyle) -> bool {
    s.font_feature_settings.is_empty()
        && s.background_image.is_empty()
        && s.background_urls.is_empty()
        && s.background_layers.len() <= 1
        && s.box_shadow.is_empty()
        && s.text_shadow.is_empty()
        && s.text_decorations.is_empty()
        && s.grid_template_columns.is_empty()
        && s.grid_template_rows.is_empty()
        && s.grid_auto_columns.is_empty()
        && s.grid_auto_rows.is_empty()
        && s.transform.is_empty()
        && s.filter.is_empty()
        && s.mask.is_empty()
        && s.container_name.is_empty()
        && s.counter_reset.is_empty()
        && s.counter_increment.is_empty()
        && s.counter_set.is_empty()
}

/// Whether the text style is derived from a style other than the block's, such as that of a
/// `display: contents` element: an entry then also holds that style.
fn foreign_origin(text_style: &SharedStyle, style: &SharedStyle) -> bool {
    text_style
        .origin()
        .is_some_and(|o| !SharedStyle::ptr_eq(o, style))
}

/// Whether `a` and `b` were derived from one allocation.
fn same_origin(a: &SharedStyle, b: &SharedStyle) -> bool {
    matches!((a.origin(), b.origin()), (Some(x), Some(y)) if SharedStyle::ptr_eq(x, y))
}

/// [`simple`] for the style the text style was derived from, when an entry would hold it too.
fn simple_origin(text_style: &SharedStyle, style: &SharedStyle) -> bool {
    match text_style.origin() {
        Some(o) if !SharedStyle::ptr_eq(o, style) => simple(o),
        _ => true,
    }
}

/// The memory of one held style (see [`simple`]).
const STYLE_BYTES: usize = size_of::<ComputedStyle>() + size_of::<lode_css::BackgroundLayerStyle>();

fn cost(layout: &LayoutBox, text: &str, text_style: &SharedStyle) -> Option<usize> {
    let styles = if foreign_origin(text_style, &layout.style) {
        3
    } else {
        2
    };
    lines_cost(
        layout,
        size_of::<Entry>() + 2 * size_of::<Placed>() + styles * STYLE_BYTES + text.len() + 128,
    )
}

/// `bytes` plus the lines of `layout`, a block of text without children, marker or replaced
/// content, held up to five times (own frame, and placed and relative at two places; see
/// [`Placed`]), their text and glyphs once (shared). `None` for another box, or lines with
/// atomic inlines, inline boxes, emphasis marks, shadows or decorations.
fn lines_cost(layout: &LayoutBox, mut bytes: usize) -> Option<usize> {
    if !layout.children.is_empty() || layout.marker.is_some() || layout.replaced.is_some() {
        return None;
    }
    for line in &layout.lines {
        if !line.atomics.is_empty() || !line.inline_boxes.is_empty() {
            return None;
        }
        bytes += 5 * size_of_val(line);
        for f in &line.fragments {
            if f.emphasis.is_some() || !f.shadows.is_empty() || !f.decorations.is_empty() {
                return None;
            }
            bytes += 5 * size_of_val(f) + f.text.len() + size_of_val(&*f.glyphs);
        }
        if bytes > MAX_BYTES {
            return None;
        }
    }
    Some(bytes)
}

/// A text block laid out in its own frame (see [`own_frame`]).
pub(crate) struct Leaf<'b> {
    id: NodeId,
    text_id: NodeId,
    text_style: &'b SharedStyle,
}

/// Whether `b` is a plain text block that is laid out in its own frame: at y = 0, then moved to
/// its place with [`place`]. The choice depends on the box and the float state only, never on the
/// cache, so a cached and an uncached layout take the same arithmetic path and a block reused at
/// a new position is bit for bit what a fresh layout there gives.
pub(crate) fn own_frame<'b, T: TextSystem>(
    engine: &BlockLayout<'_, T>,
    b: &'b BoxNode,
) -> Option<Leaf<'b>> {
    let (id, items) = text_block(engine, b)?;
    let [item] = items else {
        return None;
    };
    single_text(engine, b, id, item)
}

/// The element and the inline items of `b` when it is an element's block box in normal flow
/// holding inline content, with none of the features that make its layout read or write state
/// outside its box and inputs, and no float in its formatting context: the box conditions of
/// [`own_frame`].
#[inline]
fn text_block<'b, T: TextSystem>(
    engine: &BlockLayout<'_, T>,
    b: &'b BoxNode,
) -> Option<(NodeId, &'b [InlineItem])> {
    let (Some(id), BoxContent::Inline(items)) = (b.node, &b.content) else {
        return None;
    };
    if b.kind != BoxKind::Block
        || b.style.display != Display::Block
        || b.style.is_multicol()
        || b.style.size_keywords.any()
        || b.first_line.is_some()
        || b.extra.is_some()
        || b.inline_relative.is_some()
        || !b.abs.is_empty()
        || !engine.floats.borrow().is_empty()
        || !simple(&b.style)
    {
        return None;
    }
    Some((id, items))
}

/// The style of `item` when it is the text of a DOM text node (not generated, not in a first
/// line) with a [`simple`] style derived from `block` or another [`simple`] one.
#[inline]
fn plain_text<'a>(item: &'a InlineItem, block: &SharedStyle) -> Option<(NodeId, &'a SharedStyle)> {
    match item {
        InlineItem::Text {
            node,
            style,
            generated: None,
            first_line: None,
        } if simple(style) && simple_origin(style, block) => Some((*node, style)),
        _ => None,
    }
}

/// The text node and style of an item of a [`TextBlock`] (checked by [`plain_text`]).
fn text_item(item: &InlineItem) -> Option<(NodeId, &SharedStyle)> {
    match item {
        InlineItem::Text { node, style, .. } => Some((*node, style)),
        _ => None,
    }
}

/// [`own_frame`] for the box `b` of element `id` whose one inline item is `item`.
#[inline]
fn single_text<'b, T: TextSystem>(
    engine: &BlockLayout<'_, T>,
    b: &BoxNode,
    id: NodeId,
    item: &'b InlineItem,
) -> Option<Leaf<'b>> {
    let (node, style) = plain_text(item, &b.style)?;
    match engine.doc.data(node) {
        NodeData::Text(text) if text.len() <= MAX_TEXT => Some(Leaf {
            id,
            text_id: node,
            text_style: style,
        }),
        _ => None,
    }
}

/// Moves a block laid out in its own frame down to `y`. Its baselines are document positions.
pub(crate) fn place(result: &mut BlockResult<'_>, y: f32) {
    crate::translate(&mut result.layout, 0.0, y);
    place_baselines(result, y);
}

fn place_baselines(result: &mut BlockResult<'_>, y: f32) {
    result.baseline = result.baseline.map(|b| finite(b + y));
    result.first_baseline = result.first_baseline.map(|b| finite(b + y));
}

/// [`place`] for a box whose lines are already placed there: what `translate` does to the box
/// itself (a cacheable box has no children and no marker).
fn place_box_only(result: &mut BlockResult<'_>, y: f32) {
    let c = &mut result.layout.dimensions.content;
    c.x = finite(c.x + 0.0);
    c.y = finite(c.y + finite(y));
    place_baselines(result, y);
}

/// Whether the text of `leaf` is upper-cased as Greek: the one input of the layout that comes from
/// an ancestor's `lang` attribute rather than from the styles, so a `lang` change or a move to
/// another language does not show in the other keys.
fn greek_uppercase(doc: &lode_dom::Document, text_id: NodeId, text_style: &ComputedStyle) -> bool {
    text_style.text_transform == TextTransform::Uppercase
        && crate::whitespace::lang_is_greek(doc, text_id)
}

/// The layout of `leaf` in its own frame, placed at `y` ([`place`]): a copy of the stored one when
/// every input is equal, else `pass()`, stored when it fits the caps.
#[inline(never)]
pub(crate) fn layout<'b, T: TextSystem>(
    engine: &BlockLayout<'_, T>,
    blocks: &RefCell<Store>,
    b: &'b BoxNode,
    leaf: Leaf<'_>,
    placement: Placement,
    y: f32,
    pass: impl FnOnce() -> Box<BlockResult<'b>>,
) -> Box<BlockResult<'b>> {
    let Leaf {
        id,
        text_id,
        text_style,
    } = leaf;
    let NodeData::Text(text) = engine.doc.data(text_id) else {
        let mut result = pass();
        place(&mut result, y);
        return result;
    };
    let greek = greek_uppercase(engine.doc, text_id, text_style);
    {
        let mut store = blocks.borrow_mut();
        if let Some(e) = store.entries.get_mut(&id)
            && e.placement == placement
            && e.text_id == text_id
            && e.text == *text
            && e.layout.style == b.style
            && e.text_style == *text_style
            && e.greek == greek
            // The number of styles `cost` charged for.
            && foreign_origin(&e.text_style, &e.layout.style) == foreign_origin(text_style, &b.style)
        {
            // Flex and grid bound the work of repeated layouts. A hit
            // must charge the same amount as an uncached pass.
            engine
                .block_layouts
                .set(engine.block_layouts.get().saturating_add(e.work));
            e.used = true;
            // Equal styles from a restyle: hold the current ones, so the entry does not keep the
            // replaced allocations (and what they were derived from) alive. A text style derived
            // from the same allocation is rebuilt with every box tree and only the entry keeps
            // either, so the held one stays.
            if !SharedStyle::ptr_eq(&e.text_style, text_style)
                && !same_origin(&e.text_style, text_style)
            {
                e.text_style = text_style.clone();
            }
            if !SharedStyle::ptr_eq(&e.layout.style, &b.style) {
                e.layout.style = b.style.clone();
            }
            // Shares the stored lines (see `Entry::layout`).
            let mut layout = e.layout.clone();
            // The tree-order key moves when an earlier node is inserted or removed; nothing else
            // in a text block's layout depends on it.
            layout.order = b.order;
            let mut hit = Box::new(BlockResult {
                layout,
                baseline: e.baseline,
                first_baseline: e.first_baseline,
                margin_out: e.margin_out,
                collapsed_through: e.collapsed_through,
                abs: vec![],
            });
            let at = y.to_bits();
            if let Some(p) = e.placed.iter().flatten().find(|p| p.y == at) {
                hit.layout.lines = Lines::shared(Arc::clone(&p.lines));
                place_box_only(&mut hit, y);
            } else {
                // Copies the lines and moves them.
                place(&mut hit, y);
                // A block back where one of the last two hits put it (it stayed, or an edit above
                // it toggles) keeps these lines for the next hits there; one that moves somewhere
                // new on every pass does not pay for a second copy (the parent-relative one).
                if e.last_y.contains(&Some(at)) {
                    let lines = Arc::new(std::mem::take(&mut hit.layout.lines).into_vec());
                    hit.layout.lines = Lines::shared(Arc::clone(&lines));
                    let latest = e.placed[0].take();
                    e.placed = [
                        Some(Box::new(Placed {
                            y: at,
                            lines,
                            relative: None,
                        })),
                        latest,
                    ];
                } else {
                    e.placed = [None, None];
                    e.fresh = Some((at, share(&mut hit.layout.lines)));
                }
            }
            if e.last_y[0] != Some(at) {
                e.last_y = [Some(at), e.last_y[0]];
            }
            store.hits = store.hits.saturating_add(1);
            return hit;
        }
        store.remove(id);
    }
    // Never hold the cache borrow across a call back into layout.
    let before = engine.block_layouts.get();
    let mut result = pass();
    let mut store = blocks.borrow_mut();
    if store.entries.len() < MAX_ENTRIES
        && result.abs.is_empty()
        && let Some(bytes) = cost(&result.layout, text, text_style)
        && bytes <= MAX_BYTES - store.bytes
    {
        // The entry and the result share the lines until `place` copies the result's.
        let lines = std::mem::take(&mut result.layout.lines).into_vec();
        result.layout.lines = Lines::shared(Arc::new(lines));
        let entry = Box::new(Entry {
            used: true,
            placement,
            text_id,
            text: text.clone(),
            text_style: text_style.clone(),
            greek,
            layout: result.layout.clone(),
            last_y: [Some(y.to_bits()), None],
            placed: [None, None],
            fresh: None,
            baseline: result.baseline,
            first_baseline: result.first_baseline,
            margin_out: result.margin_out,
            collapsed_through: result.collapsed_through,
            work: engine.block_layouts.get() - before,
            bytes,
        });
        store.bytes += bytes;
        store.entries.insert(id, entry);
    }
    place(&mut result, y);
    if let Some(e) = store.entries.get_mut(&id) {
        e.fresh = Some((y.to_bits(), share(&mut result.layout.lines)));
    }
    result
}

/// Makes `lines` a shared list (moving, not copying, a list of their own) and returns a weak
/// handle to it. A later write by the only holder takes the list back without a copy.
fn share(lines: &mut Lines) -> Weak<Vec<LineBox>> {
    let arc = match lines.as_shared() {
        Some(a) => Arc::clone(a),
        None => {
            let a = Arc::new(std::mem::take(lines).into_vec());
            *lines = Lines::shared(Arc::clone(&a));
            a
        }
    };
    Arc::downgrade(&arc)
}

// ---- Containers ----
//
// A block container whose whole subtree is plain containers and text blocks (see
// [`plain_container`] and [`TextBlock`]: plain text blocks laid out in their own frame, and
// blocks with the same box conditions holding no inline item or several plain text items, laid
// out in place) is reused as a whole when it is laid out again at the same place with the same
// inputs: the containing block, the incoming collapsed margin, the adjoining edges and its
// vertical position (bits) equal the stored ones, no float is in the block formatting context
// when it starts, and box for box its subtree has the same nodes, styles and kinds, its text
// blocks the same number of text items, and those the same text nodes, texts, text styles and
// Greek upper-casing. Layout is a function of exactly these inputs for such a subtree, so the stored
// result is what a fresh layout gives, bit for bit (the tree-order keys, which layout only
// copies into the boxes, are copied from the boxes on a hit):
//
// - no box of the subtree is a float, a spanner, out of flow, a list item, replaced, multicolumn,
//   a scroll container, clamped, sized by a keyword, or holds a first line, a marker or inline
//   content other than plain text items (no inline box, atomic inline, line break or generated
//   text, and no anonymous block): nothing inside reads or writes the floats of the
//   formatting context, the out-of-flow boxes, the intrinsic size memo, the counters or the flex,
//   grid and inline budgets, and the result has no pending out-of-flow boxes;
// - the margins that collapse through its top and bottom edges are inputs (`incoming`, `adjoin`)
//   and outputs (`margin_out`, `collapsed_through`) of the stored result;
// - its relative offset, sticky offsets, scrolling and the conversion to parent-relative
//   coordinates are applied to the copy that is handed out, after this point;
// - the position is part of the key, because the layout of a container computes in document
//   coordinates: moving a stored subtree by `translate` would round differently from laying it
//   out at the new place, and laying containers out in their own frame (as text blocks are)
//   would change the arithmetic of every full layout. A moved container is laid out again; its
//   text blocks are still reused.

/// Most container entries.
pub(crate) const MAX_CONTAINERS: usize = 2048;
/// Most boxes in the subtree of one container entry (itself included).
pub(crate) const MAX_CONTAINER_BOXES: usize = 256;
/// Most text items in the text blocks of one container entry.
pub(crate) const MAX_CONTAINER_TEXTS: usize = 1024;

/// What the layout of a text block in a container entry read of one of its text items besides its
/// node and style, which the stored layout box holds.
struct LeafKey {
    text_id: NodeId,
    text: String,
    text_style: SharedStyle,
    greek: bool,
}

struct Container {
    used: bool,
    placement: Placement,
    /// The results at the latest position and at the one before it, the latest first (an edit
    /// above the container that toggles between two heights moves it back and forth).
    at: [Option<Box<AtY>>; 2],
    /// The text items of the text blocks of the subtree in pre-order.
    leaves: Vec<LeafKey>,
    /// The number of text items of each text block of the subtree in pre-order: one for a block
    /// laid out in its own frame, none or several for one laid out in place (see [`TextBlock`]).
    /// A text item moved from one block to the next leaves `leaves` as it was.
    blocks: Vec<u32>,
    /// The number of text blocks laid out in their own frame, which a hit counts as reused.
    own: u64,
    margin_out: CollapsedMargin,
    collapsed_through: bool,
    work: usize,
    bytes: usize,
}

/// The result of a container entry laid out at `y` (bits).
struct AtY {
    y: u32,
    /// In document coordinates, before the parent applies relative positioning. Its text blocks
    /// share their lines.
    layout: LayoutBox,
    baseline: Option<f32>,
    first_baseline: Option<f32>,
}

fn scrolls(o: Overflow) -> bool {
    !matches!(o, Overflow::Visible)
}

/// The children of `b` when it is a plain block container: an element's block box in normal flow
/// holding block boxes, with none of the features that make its layout read or write state
/// outside its subtree and inputs (see the section comment above).
fn plain_container(b: &BoxNode) -> Option<&[BoxNode]> {
    let BoxContent::Blocks(children) = &b.content else {
        return None;
    };
    let s = &b.style;
    (b.node.is_some()
        && b.kind == BoxKind::Block
        && s.display == Display::Block
        && s.float == Float::None
        && s.column_span == ColumnSpan::None
        && !scrolls(s.overflow_x)
        && !scrolls(s.overflow_y)
        && !s.is_multicol()
        && !s.size_keywords.any()
        && s.effective_line_clamp().is_none()
        && b.first_line.is_none()
        && b.extra.is_none()
        && b.inline_relative.is_none()
        && b.abs.is_empty()
        && simple(s))
    .then_some(children.as_slice())
}

/// A text block in the subtree of a container entry: a block laid out in its own frame
/// ([`own_frame`], one text item), or one with the same box conditions laid out in place, whose
/// inline content is no item at all (an empty element) or several plain text items (the text of
/// inline elements without a box of their own, such as `em`). Such a block has no entry of its
/// own; its inline layout reads exactly the inputs a block laid out in its own frame reads, per
/// item: no inline box budget (no `Open` item), no float and no out-of-flow box.
struct TextBlock<'b> {
    own: Option<Leaf<'b>>,
    /// Every item is a [`plain_text`] item.
    items: &'b [InlineItem],
}

/// The text block of a box inside a plain container (also not a float or a spanner): see
/// [`TextBlock`].
fn plain_leaf<'b, T: TextSystem>(
    engine: &BlockLayout<'_, T>,
    b: &'b BoxNode,
) -> Option<TextBlock<'b>> {
    if b.style.float != Float::None || b.style.column_span != ColumnSpan::None {
        return None;
    }
    let (id, items) = text_block(engine, b)?;
    match items {
        [item] => single_text(engine, b, id, item).map(|leaf| TextBlock {
            own: Some(leaf),
            items,
        }),
        _ if items.len() <= MAX_CONTAINER_TEXTS
            && items.iter().all(|i| plain_text(i, &b.style).is_some()) =>
        {
            Some(TextBlock { own: None, items })
        }
        _ => None,
    }
}

/// Whether `b` may be looked up or stored as a container entry: a plain container laid out where
/// no float of the formatting context can reach it.
pub(crate) fn container_root<T: TextSystem>(engine: &BlockLayout<'_, T>, b: &BoxNode) -> bool {
    plain_container(b).is_some() && engine.floats.borrow().is_empty()
}

/// Walks the subtree of `b` and its layout `l` in pre-order, box by box: each pair must have the
/// same node and style (a stored style equal to the box's is replaced by the box's allocation, and
/// the box's tree-order key is copied), each box must be a plain container with as many laid-out
/// children, or a text block (see [`TextBlock`]; passed to `leaf` with its layout box), and there
/// are at most [`MAX_CONTAINER_BOXES`]. The number of boxes, or `None` when one of these fails or
/// `leaf` returns false. Iterative.
fn walk<'b, T: TextSystem>(
    engine: &BlockLayout<'_, T>,
    b: &'b BoxNode,
    l: &mut LayoutBox,
    mut leaf: impl FnMut(TextBlock<'b>, &LayoutBox) -> bool,
) -> Option<usize> {
    let mut stack = vec![(b, l)];
    let mut boxes = 0;
    while let Some((b, l)) = stack.pop() {
        boxes += 1;
        if boxes > MAX_CONTAINER_BOXES || b.node != l.node || b.style != l.style {
            return None;
        }
        // The tree-order key moves when an earlier node is inserted or removed; nothing in the
        // layout of these boxes reads it (see `layout`).
        l.order = b.order;
        // Equal styles from a restyle: hold the current ones (see `layout`).
        if !SharedStyle::ptr_eq(&l.style, &b.style) {
            l.style = b.style.clone();
        }
        if let Some(children) = plain_container(b) {
            if children.len() != l.children.len() || !l.lines.is_empty() {
                return None;
            }
            stack.extend(children.iter().zip(l.children.iter_mut()).rev());
        } else {
            let found = plain_leaf(engine, b)?;
            if !l.children.is_empty() || !leaf(found, l) {
                return None;
            }
        }
    }
    Some(boxes)
}

/// Whether the subtree of `b` holds more than [`MAX_CONTAINER_BOXES`] block boxes, so that
/// [`walk`] would fail: a cheap count, stopped there, before the walk checks each box (an
/// ancestor of many containers is laid out on every pass).
fn too_many_boxes(b: &BoxNode) -> bool {
    let mut stack = vec![b];
    let mut boxes = 0;
    while let Some(b) = stack.pop() {
        boxes += 1;
        if boxes > MAX_CONTAINER_BOXES {
            return true;
        }
        if let BoxContent::Blocks(children) = &b.content {
            stack.extend(children);
        }
    }
    false
}

/// Marks the entries of the boxes below the root of `layout` used, so they stay for a later pass
/// that lays this container out again: the text blocks' entries hold the parent-relative lines of
/// the stored lines (see [`Store::relative_lines`]).
fn keep_below(entries: &mut NodeMap<Box<Entry>>, layout: &LayoutBox, nested: &mut Vec<NodeId>) {
    let mut stack: Vec<&LayoutBox> = layout.children.iter().collect();
    while let Some(l) = stack.pop() {
        let Some(id) = l.node else { continue };
        if l.children.is_empty() {
            if let Some(e) = entries.get_mut(&id) {
                e.used = true;
            }
        } else {
            nested.push(id);
            stack.extend(&l.children);
        }
    }
}

/// On a hit of a container: the key `k` of a text item now styled `style` holds the current style
/// allocation when it holds an equal one (as a hit of a text block entry does, see [`layout`]).
fn hold_key(k: &mut LeafKey, style: &SharedStyle) {
    if !SharedStyle::ptr_eq(&k.text_style, style) && !same_origin(&k.text_style, style) {
        k.text_style = style.clone();
    }
}

/// On a hit of a container: the entry of its text block `leaf` (laid out in its own frame as `l`,
/// whose style is already the box's) holds the current style allocations when it holds equal
/// ones.
fn hold_current(entries: &mut NodeMap<Box<Entry>>, leaf: Leaf<'_>, l: &LayoutBox) {
    if let Some(e) = entries.get_mut(&leaf.id)
        && e.text_id == leaf.text_id
    {
        if !SharedStyle::ptr_eq(&e.layout.style, &l.style) && e.layout.style == l.style {
            e.layout.style = l.style.clone();
        }
        if !SharedStyle::ptr_eq(&e.text_style, leaf.text_style)
            && !same_origin(&e.text_style, leaf.text_style)
            && e.text_style == *leaf.text_style
        {
            e.text_style = leaf.text_style.clone();
        }
    }
}

/// Makes the lines of the text blocks of `layout` shared, and those that are the fresh lines of
/// their block's entry the entry's placed lines there (so the conversion to parent-relative
/// coordinates is stored once for every later hit of the container).
fn adopt(entries: &mut NodeMap<Box<Entry>>, layout: &mut LayoutBox) {
    let mut stack: Vec<&mut LayoutBox> = layout.children.iter_mut().collect();
    while let Some(l) = stack.pop() {
        if !l.children.is_empty() {
            stack.extend(l.children.iter_mut());
            continue;
        }
        let weak = share(&mut l.lines);
        let (Some(id), Some(lines)) = (l.node, l.lines.as_shared()) else {
            continue;
        };
        let Some(e) = entries.get_mut(&id) else {
            continue;
        };
        if e.placed
            .iter()
            .flatten()
            .any(|p| Arc::ptr_eq(&p.lines, lines))
        {
            continue;
        }
        if let Some((at, fresh)) = &e.fresh
            && Weak::ptr_eq(fresh, &weak)
        {
            let at = *at;
            let latest = e.placed[0].take();
            e.placed = [
                Some(Box::new(Placed {
                    y: at,
                    lines: Arc::clone(lines),
                    relative: None,
                })),
                latest,
            ];
            if e.last_y[0] != Some(at) {
                e.last_y = [Some(at), e.last_y[0]];
            }
            e.fresh = None;
        }
    }
}

/// The memory of the text block `l` of a container entry whose text items have the keys `keys`:
/// that of a text block entry ([`cost`]) for one laid out in its own frame, else its style, and
/// each item's text and style (and the style it was derived from when that is not the block's),
/// and its lines ([`lines_cost`]). `None` when its lines could not be held.
fn text_block_cost(l: &LayoutBox, own: bool, keys: &[LeafKey]) -> Option<usize> {
    let bytes = size_of::<u32>() + size_of_val(keys);
    if own {
        let [k] = keys else { return None };
        return bytes.checked_add(cost(l, &k.text, &k.text_style)?);
    }
    let mut bytes = bytes + 128 + STYLE_BYTES;
    for k in keys {
        let styles = if foreign_origin(&k.text_style, &l.style) {
            2
        } else {
            1
        };
        bytes = bytes.checked_add(styles * STYLE_BYTES + k.text.len())?;
    }
    lines_cost(l, bytes)
}

/// The memory a container entry of `boxes` boxes whose text blocks are charged `text_blocks` is
/// charged: every box and its style at full size, twice (see `Container::at`; the lines of the
/// text blocks are charged five times by [`lines_cost`]).
fn container_cost(boxes: usize, text_blocks: usize) -> Option<usize> {
    let bytes = (size_of::<Container>() + 2 * size_of::<AtY>())
        .checked_add(2 * boxes * (size_of::<LayoutBox>() + STYLE_BYTES))?
        .checked_add(text_blocks)?;
    (bytes <= MAX_BYTES).then_some(bytes)
}

/// The layout of the plain container `b` (see [`container_root`]) at `y`: a copy of the stored one
/// when every input is equal, else `pass()`, stored when it fits the caps.
#[inline(never)]
pub(crate) fn container<'b, T: TextSystem>(
    engine: &BlockLayout<'_, T>,
    blocks: &RefCell<Store>,
    b: &'b BoxNode,
    placement: Placement,
    y: f32,
    pass: impl FnOnce() -> Box<BlockResult<'b>>,
) -> Box<BlockResult<'b>> {
    let Some(id) = b.node else {
        return pass();
    };
    let at = y.to_bits();
    // The entry matches but for the position: the result there is added to it.
    let mut elsewhere = false;
    {
        let mut guard = blocks.borrow_mut();
        let store = &mut *guard;
        let Store {
            entries,
            containers,
            ..
        } = &mut *store;
        if let Some(e) = containers.get_mut(&id)
            && e.placement == placement
            && {
                if e.at[1].as_ref().is_some_and(|r| r.y == at) {
                    e.at.swap(0, 1);
                }
                let Container {
                    at: results,
                    leaves,
                    blocks,
                    ..
                } = &mut **e;
                let mut keys = leaves.iter_mut();
                let mut counts = blocks.iter();
                results[0].as_mut().is_some_and(|r| {
                    walk(engine, b, &mut r.layout, |block, l| {
                        if counts.next().copied() != u32::try_from(block.items.len()).ok() {
                            return false;
                        }
                        for item in block.items {
                            let (Some((node, style)), Some(k)) = (text_item(item), keys.next())
                            else {
                                return false;
                            };
                            let NodeData::Text(text) = engine.doc.data(node) else {
                                return false;
                            };
                            if k.text_id != node
                                || k.text != *text
                                || k.text_style != *style
                                || k.greek != greek_uppercase(engine.doc, node, style)
                            {
                                return false;
                            }
                            hold_key(k, style);
                        }
                        if let Some(leaf) = block.own {
                            hold_current(entries, leaf, l);
                        }
                        true
                    })
                    .is_some()
                }) && keys.next().is_none()
                    && counts.next().is_none()
            }
        {
            e.used = true;
            if let Some(r) = e.at[0].as_ref().filter(|r| r.y == at) {
                engine
                    .block_layouts
                    .set(engine.block_layouts.get().saturating_add(e.work));
                let hit = Box::new(BlockResult {
                    layout: r.layout.clone(),
                    baseline: r.baseline,
                    first_baseline: r.first_baseline,
                    margin_out: e.margin_out,
                    collapsed_through: e.collapsed_through,
                    abs: vec![],
                });
                let leaves = e.own;
                let mut nested = Vec::new();
                keep_below(entries, &hit.layout, &mut nested);
                for n in nested {
                    if let Some(c) = containers.get_mut(&n) {
                        c.used = true;
                    }
                }
                store.hits = store.hits.saturating_add(leaves);
                store.container_hits = store.container_hits.saturating_add(1);
                return hit;
            }
            elsewhere = true;
        } else if let Some(old) = store.containers.remove(&id) {
            store.bytes -= old.bytes;
        }
    }
    // Never hold the cache borrow across a call back into layout.
    let before = engine.block_layouts.get();
    let mut result = pass();
    let mut guard = blocks.borrow_mut();
    let store = &mut *guard;
    let work = engine.block_layouts.get() - before;
    if elsewhere
        && result.abs.is_empty()
        && let Some(e) = store.containers.get_mut(&id)
        && e.work == work
        && e.margin_out == result.margin_out
        && e.collapsed_through == result.collapsed_through
    {
        // The same subtree with the same inputs (checked above) at another `y`: the structure of
        // the result is the stored one's, so it is kept next to the latest one (already charged
        // for, see `container_cost`).
        adopt(&mut store.entries, &mut result.layout);
        let latest = e.at[0].take();
        e.at = [
            Some(Box::new(AtY {
                y: at,
                layout: result.layout.clone(),
                baseline: result.baseline,
                first_baseline: result.first_baseline,
            })),
            latest,
        ];
        return result;
    }
    if let Some(old) = store.containers.remove(&id) {
        store.bytes -= old.bytes;
    }
    if store.containers.len() < MAX_CONTAINERS && result.abs.is_empty() && !too_many_boxes(b) {
        let mut leaves = Vec::new();
        let mut blocks = Vec::new();
        let mut own = 0;
        let mut text_blocks = 0usize;
        let boxes = walk(engine, b, &mut result.layout, |block, l| {
            let start = leaves.len();
            for item in block.items {
                let Some((node, style)) = text_item(item) else {
                    return false;
                };
                let NodeData::Text(text) = engine.doc.data(node) else {
                    return false;
                };
                if text.len() > MAX_TEXT || leaves.len() >= MAX_CONTAINER_TEXTS {
                    return false;
                }
                leaves.push(LeafKey {
                    text_id: node,
                    text: text.clone(),
                    text_style: style.clone(),
                    greek: greek_uppercase(engine.doc, node, style),
                });
            }
            let (Ok(count), Some(bytes)) = (
                u32::try_from(block.items.len()),
                text_block_cost(l, block.own.is_some(), &leaves[start..]),
            ) else {
                return false;
            };
            blocks.push(count);
            own += u64::from(block.own.is_some());
            text_blocks = text_blocks.saturating_add(bytes);
            true
        });
        if let Some(boxes) = boxes
            && let Some(bytes) = container_cost(boxes, text_blocks)
            && bytes <= MAX_BYTES - store.bytes
        {
            adopt(&mut store.entries, &mut result.layout);
            store.bytes += bytes;
            store.containers.insert(
                id,
                Box::new(Container {
                    used: true,
                    placement,
                    at: [
                        Some(Box::new(AtY {
                            y: at,
                            layout: result.layout.clone(),
                            baseline: result.baseline,
                            first_baseline: result.first_baseline,
                        })),
                        None,
                    ],
                    leaves,
                    blocks,
                    own,
                    margin_out: result.margin_out,
                    collapsed_through: result.collapsed_through,
                    work,
                    bytes,
                }),
            );
        }
    }
    result
}

#[cfg(test)]
mod tests {
    use super::NodeHasher;
    use std::collections::HashSet;
    use std::hash::Hasher;

    fn bucket(index: u32, generation: u32) -> u64 {
        let mut h = NodeHasher::default();
        h.write_u32(index);
        h.write_u32(generation);
        // The low bits a table of 16384 buckets uses.
        h.finish() & 0x3fff
    }

    #[test]
    fn strided_slots_spread_over_the_buckets() {
        for stride in [1u32, 512, 4096, 1 << 14] {
            let buckets: HashSet<u64> = (0..8192u32)
                .map(|i| bucket(i.wrapping_mul(stride), 0))
                .collect();
            assert!(
                buckets.len() > 4000,
                "stride {stride}: {} buckets",
                buckets.len()
            );
        }
        let generations: HashSet<u64> = (0..8192u32).map(|g| bucket(7, g << 9)).collect();
        assert!(generations.len() > 4000, "{} buckets", generations.len());
    }
}
