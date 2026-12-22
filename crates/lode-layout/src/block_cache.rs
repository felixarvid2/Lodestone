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
    AtomicInline, BoxKind, LayoutBox, LineBox, Lines, Point,
    block::{Adjoin, BlockLayout, BlockResult, CollapsedMargin, ContainingBlock},
    box_gen::{AtomicItem, BoxContent, BoxExtra, BoxNode, InlineItem},
    list::MarkerSpec,
    replaced::ReplacedContent,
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
    last_baseline: Option<f32>,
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
            if entry.exact.as_ref().is_some_and(|s| s.changed(changed))
                || entry.items.iter().any(|k| match k {
                    ItemKey::Text(l) => changed.contains(&(l.text_id.index() as u32)),
                    _ => false,
                })
            {
                self.bytes -= entry.bytes;
                false
            } else {
                true
            }
        });
    }

    /// Keeps the entries of the blocks in `layout`, a kept subtree (see [`crate::subtree`]).
    pub(crate) fn keep_blocks_of(&mut self, layout: &LayoutBox) {
        let mut nested: Vec<NodeId> = layout.node.into_iter().collect();
        keep_below(&mut self.entries, layout, &mut nested);
        for n in nested {
            if let Some(c) = self.containers.get_mut(&n) {
                c.used = true;
            }
        }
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
    s.text_decorations.is_empty() && s.background_urls.is_empty() && other_lists_empty(s)
}

/// [`simple`] but for the text decorations, a list of at most [`lode_css::MAX_TEXT_DECORATIONS`]
/// (the underline of a link), and the one `none` image layer the `background` shorthand gives
/// (`background: #eee` on a `code`): the styles of the items of a text block laid out in place
/// may hold them, and the entry charges them at that length ([`INLINE_STYLE_BYTES`]).
#[inline]
fn bounded(s: &ComputedStyle) -> bool {
    s.text_decorations.len() <= lode_css::MAX_TEXT_DECORATIONS
        && matches!(*s.background_urls, [] | [None])
        && other_lists_empty(s)
}

/// Whether styles `a` and `b` (which differ in their background at most) are alike for
/// [`simple`] and [`bounded`], which choose whether a block, its text and its inline items are
/// laid out in place: a paint-only background update must not change that, or the kept layout
/// differs from a fresh one (`background: red` gives the one `none` image layer that makes a
/// style not [`simple`], where `background-color: red` does not).
pub(crate) fn same_in_place_lists(a: &ComputedStyle, b: &ComputedStyle) -> bool {
    simple(a) == simple(b) && bounded(a) == bounded(b)
}

/// The lists of [`simple`] and [`bounded`] other than the text decorations and the image URLs.
#[inline]
fn other_lists_empty(s: &ComputedStyle) -> bool {
    s.text_shadow.is_empty() && other_lists(s)
}

fn other_lists(s: &ComputedStyle) -> bool {
    s.font_feature_settings.is_empty()
        && s.background_image.is_empty()
        && !s.background_sets.iter().any(Option::is_some)
        && s.background_layers.len() <= 1
        && s.box_shadow.is_empty()
        && s.grid_template_columns.is_empty()
        && s.grid_template_rows.is_empty()
        && s.grid_auto_columns.is_empty()
        && s.grid_auto_rows.is_empty()
        && s.transform.is_empty()
        && s.filter.is_empty()
        && s.backdrop_filter.is_empty()
        && s.perspective.is_none()
        && s.will_change.is_empty()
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

/// [`bounded`] for a style and the style it was derived from when that is not `block`'s: the
/// styles of an item of a text block laid out in place, which a container entry holds.
fn bounded_item(s: &SharedStyle, block: &SharedStyle) -> bool {
    bounded(s)
        && match s.origin() {
            Some(o) if !SharedStyle::ptr_eq(o, block) => bounded(o),
            _ => true,
        }
}

/// The memory of one held style (see [`simple`]).
const STYLE_BYTES: usize = size_of::<ComputedStyle>() + size_of::<lode_css::BackgroundLayerStyle>();

/// The memory of one held style of an item of a text block laid out in place (see [`bounded`]).
const INLINE_STYLE_BYTES: usize = STYLE_BYTES
    + lode_css::MAX_TEXT_DECORATIONS * size_of::<lode_css::TextDecoration>()
    + size_of::<Option<Arc<str>>>();

fn cost(layout: &LayoutBox, text: &str, text_style: &SharedStyle) -> Option<usize> {
    let styles = if foreign_origin(text_style, &layout.style) {
        3
    } else {
        2
    };
    lines_cost(
        layout,
        size_of::<Entry>() + 2 * size_of::<Placed>() + styles * STYLE_BYTES + text.len() + 128,
        false,
    )
}

/// `bytes` plus the lines of `layout`, a block of text without children, marker or replaced
/// content, held up to five times (own frame, and placed and relative at two places; see
/// [`Placed`]), their text and glyphs once (shared). `None` for another box, or lines with
/// emphasis marks or shadows, and, unless `in_place` (a text block laid out in place, see
/// [`TextBlock`]), atomic inlines, inline boxes or decorations.
fn lines_cost(layout: &LayoutBox, bytes: usize, in_place: bool) -> Option<usize> {
    if !layout.children.is_empty() || layout.marker.is_some() || layout.replaced.is_some() {
        return None;
    }
    lines_bytes(&layout.lines, bytes, in_place.then_some(&mut Vec::new()))
}

/// [`lines_cost`] for the lines `lines`. With `images` (a text block laid out in place), the
/// atomic inlines on them are charged too, each with its box and lines, held as often as the
/// lines that hold them, and the pixels of each image not in `images` yet (then added to it):
/// the entry may be the last holder of an image the page has replaced. An atomic inline must
/// have no children, marker or atomic inlines of its own.
fn lines_bytes(
    lines: &[LineBox],
    mut bytes: usize,
    mut images: Option<&mut Vec<Arc<lode_image::DecodedImage>>>,
) -> Option<usize> {
    let in_place = images.is_some();
    for line in lines {
        if !in_place && (!line.atomics.is_empty() || !line.inline_boxes.is_empty()) {
            return None;
        }
        bytes += 5 * (size_of_val(line) + size_of_val(&*line.inline_boxes));
        for a in &line.atomics {
            let l = &a.layout;
            if !l.children.is_empty() || l.marker.is_some() {
                return None;
            }
            bytes += 5 * size_of::<AtomicInline>();
            if let (Some(held), Some(image)) = (
                images.as_deref_mut(),
                l.replaced.as_ref().and_then(|r| r.image.as_ref()),
            ) && !held.iter().any(|h| Arc::ptr_eq(h, image))
            {
                held.push(Arc::clone(image));
                bytes = bytes.checked_add(image_bytes(image))?;
            }
            if l.lines.iter().any(|line| !line.atomics.is_empty()) {
                return None;
            }
            bytes = lines_bytes(&l.lines, bytes, Some(&mut Vec::new()))?;
        }
        for f in &line.fragments {
            if f.emphasis.is_some()
                || !f.shadows.is_empty()
                || (!in_place && !f.decorations.is_empty())
            {
                return None;
            }
            bytes += 5 * (size_of_val(f) + size_of_val(&*f.decorations))
                + f.text.len()
                + size_of_val(&*f.glyphs);
        }
        if bytes > MAX_BYTES {
            return None;
        }
    }
    Some(bytes)
}

/// The memory of the decoded image `image`: its pixels, twice (the decoded image may also keep
/// the pixels as stored in the file, see `DecodedImage::stored`).
fn image_bytes(image: &lode_image::DecodedImage) -> usize {
    let pixels = u64::from(image.width()) * u64::from(image.height());
    usize::try_from(pixels.saturating_mul(8))
        .unwrap_or(usize::MAX)
        .saturating_add(2 * size_of::<lode_image::DecodedImage>())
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

/// [`text_block`] for a list item ([`list_item`]): the box conditions of [`text_block`] but for
/// the `display` and the marker. Its inline items are those of a text block laid out in place.
#[inline(never)]
fn list_text_block<'b, T: TextSystem>(
    engine: &BlockLayout<'_, T>,
    b: &'b BoxNode,
) -> Option<&'b [InlineItem]> {
    let (Some(_), BoxContent::Inline(items)) = (b.node, &b.content) else {
        return None;
    };
    (list_item(b).is_some()
        && !b.style.is_multicol()
        && !b.style.size_keywords.any()
        && b.first_line.is_none()
        && b.inline_relative.is_none()
        && b.abs.is_empty()
        && engine.floats.borrow().is_empty()
        && simple(&b.style))
    .then_some(items.as_slice())
}

/// The inline items of `b` when it is an anonymous block box holding inline content (text next to
/// block siblings, or the parts of an inline element around a block) with the box conditions of
/// [`text_block`] but for the element and the `display`: its style is inherited from its parent's
/// (a new allocation with every box tree, compared by value like any box style, see [`walk`]),
/// with that parent's `text-overflow` when the parent clips (a plain container does not) and
/// its bidi override. Its layout reads what a text block laid out in place reads.
#[inline]
fn anonymous_items<'b, T: TextSystem>(
    engine: &BlockLayout<'_, T>,
    b: &'b BoxNode,
) -> Option<&'b [InlineItem]> {
    let BoxContent::Inline(items) = &b.content else {
        return None;
    };
    (b.kind == BoxKind::AnonymousBlock
        && !b.style.display.is_table()
        && !b.style.is_multicol()
        && !b.style.size_keywords.any()
        && b.first_line.is_none()
        && b.extra.is_none()
        && b.inline_relative.is_none()
        && b.abs.is_empty()
        && engine.floats.borrow().is_empty()
        && simple(&b.style))
    .then_some(items.as_slice())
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
            ..
        } if simple(style) && simple_origin(style, block) => Some((*node, style)),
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
    result.last_baseline = result.last_baseline.map(|b| finite(b + y));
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
pub(crate) fn greek_uppercase(
    doc: &lode_dom::Document,
    text_id: NodeId,
    text_style: &ComputedStyle,
) -> bool {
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
                last_baseline: e.last_baseline,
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
            last_baseline: result.last_baseline,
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
// blocks with the same box conditions holding no inline item, or text items and inline boxes,
// laid out in place) is reused as a whole when it is laid out again at the same place with the
// same inputs: the containing block, the incoming collapsed margin, the adjoining edges and its
// vertical position (bits) equal the stored ones, no float is in the block formatting context
// when it starts, the pass has at least as many inline box fragments left as the stored layout
// created, and box for box its subtree has the same nodes, styles and kinds, its text blocks the
// same number of inline items, and item for item the same kinds (text, start or end of an inline
// box, line break, atomic inline), text items the same text nodes, texts, text styles and Greek
// upper-casing (generated text the same elements, texts by value, styles and Greek upper-casing,
// see `ItemKey::Generated`), inline boxes the same elements, styles and opacities, atomic
// inlines the same elements, box styles, wrapping, replaced content and items (see
// [`AtomicKey`]), and list items the same outside markers (see [`MarkerKey`]). Layout is
// a function of exactly these inputs for such a subtree, so the stored result is what a fresh
// layout gives, bit for bit (the tree-order keys, which layout only copies into the boxes, are
// copied from the boxes on a hit, also into the atomic inline boxes on the lines):
//
// - no box of the subtree is a float (but see below), a spanner, out of flow, a list item other
//   than those of [`list_item`], replaced, multicolumn, a scroll container (but see below;
//   `overflow: clip` makes none), clamped, sized by a keyword, or holds a first line, a marker
//   other than a list item's own or inline content other than text items (of text nodes, and
//   generated text: `::before`, `::after` and inside markers), inline boxes, line breaks and the
//   atomic inlines of [`plain_atomic`] (images, and `inline-block`s of such inline content
//   without atomic inlines of their own; no marker of an out-of-flow box; an anonymous block
//   holding such content is a text block laid out in place, see [`anonymous_items`]). Box
//   generation computed the text of generated content and of markers from the counters, quotes
//   and attributes at their place; layout reads only the result, which is in the key, so an
//   edit before the container that renumbers its list items or its counters fails the lookup. Then
//   nothing inside reads or writes the floats of the formatting context, the out-of-flow boxes,
//   the counters or the flex and grid budgets, and the result has no pending out-of-flow boxes
//   (an inline box's relative offset reads the containing block, which these inputs fix). The
//   shrink-to-fit width of an `inline-block` reads and fills the intrinsic size memo of the pass,
//   which only saves work: a hit that skips it leaves nothing that a later read would get
//   differently;
// - the one budget it does take from, the inline box fragments of the pass, is taken on a hit
//   too, by the number the stored layout took; that layout left some over, so no inline box of
//   it went without its fragments for want of budget, and a fresh layout with at least as many
//   left creates the same ones;
// - the margins that collapse through its top and bottom edges are inputs (`incoming`, `adjoin`)
//   and outputs (`margin_out`, `collapsed_through`) of the stored result;
// - its relative offset, sticky offsets, scrolling and the conversion to parent-relative
//   coordinates are applied to the copy that is handed out, after this point;
// - the position is part of the key, because the layout of a container computes in document
//   coordinates: moving a stored subtree by `translate` would round differently from laying it
//   out at the new place, and laying containers out in their own frame (as text blocks are)
//   would change the arithmetic of every full layout. A moved container is laid out again; its
//   text blocks are still reused.
//
// Floats: the root of an entry may also be a `display: flow-root` block, which establishes a
// block formatting context: its layout takes the floats around it (none, as for any entry) and
// gives them back after its content, so the floats of its subtree are its own and nothing after
// it sees them (its height contains them, and the stored result holds that height). In its
// subtree, the text blocks (not the containers) may then be floats, fewer than
// [`crate::block::MAX_FLOATS`] so that each is placed as a float. Their placement, and the lines
// of the text blocks beside and below them, are a function of the subtree and the entry's
// inputs, like the rest of its layout: the floats of the context start empty. Two things a text
// block's layout reads are not, and are excluded: whether a block is laid out in its own frame
// ([`own_frame`]) depends on the floats of the context when it is laid out, so [`walk`] goes
// through the subtree in tree order (the order of layout) and takes a text block after the
// first float, and the float itself, as laid out in place (`Floats`); and the pass's budget of
// float relayouts, which a float placed beside the last line of an anonymous block takes from
// and a block that avoids floats (one that establishes a formatting context of its own) can
// take from, so neither is in such an entry. `overflow` other than `visible` and `clip` also
// establishes a block formatting context: a root with `overflow: hidden`, `auto` or `scroll`
// ([`scroll_root`]) is taken as a `flow-root` root is. It is a scroll container, and layout
// does not read its scroll offset, whether script or the user set it: the box is laid out for
// offset zero, and its scrollport, scrollable overflow area, scrollbars and offset are computed
// from the laid-out tree after layout (`crate::scroll`), so a stored result gives them as a
// fresh layout does. A scroll container below an entry's root is refused.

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

/// What the layout of a text block in a container entry read of one of its inline items.
enum ItemKey {
    Text(LeafKey),
    /// The start of an inline box: the element, its style and the opacity of the inline elements
    /// around it (`OpenItem::alpha`, as bits). Its style is all the inline layout reads of it.
    Open {
        node: NodeId,
        style: SharedStyle,
        alpha: u32,
    },
    /// The end of the innermost inline box.
    Close,
    /// A forced line break (`<br>`): nothing of the element enters the layout.
    LineBreak,
    /// Generated text: the text of a `::before` or `::after`, or the inside marker of a list
    /// item. Box generation computes its text and makes its style anew on every pass (a new
    /// allocation for a marker), so both are compared by value; its node is the element, whose
    /// language decides Greek upper-casing as for a text node.
    Generated {
        node: NodeId,
        text: Arc<str>,
        style: SharedStyle,
        greek: bool,
    },
    /// An atomic inline; the keys of its inline items follow it (see [`AtomicKey`]).
    Atomic(Box<AtomicKey>),
}

/// What the layout of a text block in a container entry read of one of its atomic inlines (see
/// [`plain_atomic`]): the element, the box's style (the element's, with the opacity of the inline
/// elements around it), whether lines may wrap before and after it (the `white-space` of the
/// element around it, not its own), its replaced content (image identity, density) and its
/// number of inline items, whose keys follow this one in the entry's list. Its line width and
/// containing block are the text block's, which the container's key fixes. Its tree-order key is
/// not an input: a hit copies the box's into the stored layout (see [`patch_orders`]).
struct AtomicKey {
    node: NodeId,
    /// Held as the stored layout's box holds it (an equal style of a new allocation is not taken
    /// on a hit, so that the entry holds one allocation, not two).
    style: SharedStyle,
    wrap: bool,
    replaced: Option<ReplacedContent>,
    items: u32,
}

mod exact;

struct Container {
    exact: Option<Box<exact::Snapshot>>,
    used: bool,
    placement: Placement,
    /// The results at the latest position and at the one before it, the latest first (an edit
    /// above the container that toggles between two heights moves it back and forth).
    at: [Option<Box<AtY>>; 2],
    /// The inline items of the text blocks of the subtree in pre-order, each atomic inline
    /// followed by its own items.
    items: Vec<ItemKey>,
    /// The number of inline items of each text block of the subtree in pre-order (not counting
    /// the items inside its atomic inlines): one for a block laid out in its own frame, none or
    /// several for one laid out in place (see [`TextBlock`]).
    /// An item moved from one block to the next leaves `items` as it was.
    blocks: Vec<u32>,
    /// The outside marker of each list item of the subtree in pre-order (`None` for one without
    /// an outside marker): see [`list_item`].
    markers: Vec<Option<MarkerKey>>,
    /// The number of text blocks laid out in their own frame, which a hit counts as reused.
    own: u64,
    /// The inline box fragments the layout of the subtree created: a hit takes them from the
    /// pass's budget ([`BlockLayout::inline_box_budget`]), as a fresh layout does. An entry is
    /// only stored from a pass that left budget over, so that none of its inline boxes went
    /// without a fragment for want of it.
    inline_boxes: usize,
    margin_out: CollapsedMargin,
    collapsed_through: bool,
    work: usize,
    bytes: usize,
}

/// What the layout of a list item in a container entry read of its outside marker: the marker
/// box generation made for it (from the counters at its place, its `list-style-type` and its
/// `::marker` style, a new allocation on every pass, compared by value). `place_marker` reads
/// nothing else but the item's box and the position the key of the container fixes. A marker
/// whose text or style changed (a counter changed before the item) fails the lookup.
struct MarkerKey {
    spec: MarkerSpec,
    style: Option<SharedStyle>,
}

/// The result of a container entry laid out at `y` (bits).
struct AtY {
    y: u32,
    /// In document coordinates, before the parent applies relative positioning. Its text blocks
    /// share their lines.
    layout: LayoutBox,
    baseline: Option<f32>,
    first_baseline: Option<f32>,
    last_baseline: Option<f32>,
}

fn scrolls(o: Overflow) -> bool {
    !matches!(o, Overflow::Visible)
}

/// The outside marker of `b` when it is a list item a container entry may hold (`display:
/// list-item`, not `flow-root list-item`, which establishes a formatting context): `Some(None)`
/// for none (no marker, or an inside one, which is the first inline item, see
/// [`in_place_items`]), `Some(Some(..))` for its marker and the marker's style. No marker image
/// (it reads an image, and an inside one is an atomic inline of no element), and a [`simple`]
/// marker style with text no longer than [`MAX_TEXT`]. `None` for any other box.
#[allow(clippy::type_complexity)]
fn list_item(b: &BoxNode) -> Option<Option<(&MarkerSpec, &Option<SharedStyle>)>> {
    if b.kind != BoxKind::Block
        || b.style.display != Display::ListItem
        || b.style.list_style_image.is_some()
    {
        return None;
    }
    match b.extra.as_deref() {
        None => Some(None),
        Some(BoxExtra::Marker(spec, ms)) => {
            let text_ok = match spec {
                MarkerSpec::Text(t) => t.len() <= MAX_TEXT,
                MarkerSpec::Bullet(_) => true,
            };
            let style_ok = ms
                .as_ref()
                .is_none_or(|m| m.list_style_image.is_none() && simple(m));
            (text_ok && style_ok).then_some(Some((spec, ms)))
        }
        Some(_) => None,
    }
}

/// The memory of the outside marker `spec` of a list item in a container entry: its key (the
/// text and the style) and the laid-out marker at the entry's two positions, with its glyphs
/// (at most one per byte of text).
fn marker_cost(spec: &MarkerSpec, style: &Option<SharedStyle>) -> usize {
    let text = match spec {
        MarkerSpec::Text(t) => t.len(),
        MarkerSpec::Bullet(_) => 0,
    };
    size_of::<MarkerKey>()
        + text
        + if style.is_some() { STYLE_BYTES } else { 0 }
        + 2 * (size_of::<crate::ListMarker>() + text * (1 + size_of::<lode_text::ShapedGlyph>()))
}

/// Whether the `overflow` of `s` lays a block container out as `visible` does: `visible` or
/// `clip` on both axes (`clip` clips at paint time only, and establishes no formatting context
/// and no scroll container; the reads of `overflow` that layout makes besides, `text-overflow`
/// and the automatic height of `aspect-ratio`, read the box's own style, which is part of the
/// key).
fn lays_out_visible(s: &ComputedStyle) -> bool {
    matches!(s.overflow_x, Overflow::Visible | Overflow::Clip)
        && matches!(s.overflow_y, Overflow::Visible | Overflow::Clip)
}

/// Whether the `overflow` of the entry root `s` makes it a scroll container: `hidden`, `auto` or
/// `scroll` on an axis (`hidden` is scrolled by script only, `auto` and `scroll` by the user
/// too). Such a box establishes a block formatting context (see `establishes_bfc` in
/// `block.rs`), whose floats are its own as a `flow-root`'s are, and every layout read of
/// `overflow` treats the three alike: a formatting context, no ratio growth of an automatic
/// height, the baseline of an inline-block at its bottom margin edge, `text-overflow` (the
/// style is in the key either way). Layout is done for scroll offset zero: scrollbars are
/// overlays painted by the embedder; a `scrollbar-gutter: stable` gutter is in the box's style
/// and its layout (`scroll` and `auto` lay out like
/// `hidden`, see the crate docs), and the scrollport, the scrollable overflow area, whether a
/// scrollbar shows (`scroll`, or `auto` when the content overflows) and every scroll offset,
/// set by script or by the user and clamped to the area, are computed from the laid-out tree
/// after layout (`crate::scroll`, and the offsets the embedder keeps by element), so a stored
/// result gives them as a fresh layout does.
fn scroll_root(s: &ComputedStyle) -> bool {
    s.overflow_x.is_scrollable() || s.overflow_y.is_scrollable()
}

/// Whether the entry root `s` establishes a block formatting context, whose floats are its own:
/// `display: flow-root`, or [`scroll_root`] (see [`walk`]).
fn bfc_root(s: &ComputedStyle) -> bool {
    s.display == Display::FlowRoot || scroll_root(s)
}

/// The children of `b` when it is a plain block container: an element's block box in normal flow
/// holding block boxes, with none of the features that make its layout read or write state
/// outside its subtree and inputs (see the section comment above).
fn plain_container(b: &BoxNode, root: bool) -> Option<&[BoxNode]> {
    let BoxContent::Blocks(children) = &b.content else {
        return None;
    };
    let s = &b.style;
    (b.node.is_some()
        && b.kind == BoxKind::Block
        && match s.display {
            Display::Block => b.extra.is_none(),
            Display::FlowRoot => root && b.extra.is_none(),
            // Its outside marker is in the key (see `list_item`).
            Display::ListItem => list_item(b).is_some(),
            _ => false,
        }
        && s.float == Float::None
        && s.column_span == ColumnSpan::None
        && (lays_out_visible(s) || (root && scroll_root(s)))
        && !s.is_multicol()
        && !s.writing_mode.is_vertical()
        && !s.size_keywords.any()
        && s.effective_line_clamp().is_none()
        && !s.effective_line_clamp_auto()
        && b.first_line.is_none()
        && b.inline_relative.is_none()
        && b.abs.is_empty()
        && simple(s))
    .then_some(children.as_slice())
}

/// A text block in the subtree of a container entry: a block laid out in its own frame
/// ([`own_frame`], one text item), or one with the same box conditions (or an anonymous block,
/// see [`anonymous_items`]) laid out in place, whose
/// inline content is no item at all (an empty element) or [`in_place_items`]: text items (the
/// text of inline elements, such as `em`, `a` with its underline), the inline boxes of
/// elements (`Open` and `Close` items, such as a `code` with a background), line breaks and
/// atomic inlines (images and `inline-block`s, see [`plain_atomic`]). Such a block has no
/// entry of its own; its inline layout reads the inputs a block laid out in its own frame reads,
/// per item (the style of an inline box: font, padding, border, margin, background, outline,
/// `vertical-align`, direction; of an atomic inline: see [`AtomicKey`]), and one more: the budget
/// of inline box fragments of the pass, which the container entry takes on a hit (see
/// `Container::inline_boxes`). No out-of-flow box, and no float but in the subtree of a
/// `flow-root` root (see [`plain_leaf`]).
struct TextBlock<'b> {
    own: Option<Leaf<'b>>,
    /// One [`plain_text`] item (`own`), or [`in_place_items`].
    items: &'b [InlineItem],
}

/// Whether `items` may be the inline content of a text block laid out in place in a container
/// entry: text of DOM text nodes and generated text of at most [`MAX_TEXT`] bytes (not in a
/// first line; see `ItemKey::Generated`), the inline boxes of
/// elements (not in a first line, not the marker of an out-of-flow box), properly nested, with
/// [`bounded`] styles (and styles derived from [`bounded`] ones when not from `block`'s), line
/// breaks and, when `atomics`, the atomic inlines of [`plain_atomic`].
fn in_place_items(items: &[InlineItem], block: &SharedStyle, atomics: bool) -> bool {
    let mut depth = 0usize;
    for item in items {
        match item {
            // The text of a text node, or generated text (a `::before`, `::after` or inside
            // marker, keyed by its text, see `ItemKey::Generated`).
            InlineItem::Text {
                style,
                first_line: None,
                generated,
                option_selected: false,
                ..
            } if generated.as_ref().is_none_or(|g| g.len() <= MAX_TEXT)
                && bounded_item(style, block) => {}
            InlineItem::Open(o)
                if o.abs.is_none() && o.first_line.is_none() && bounded_item(&o.style, block) =>
            {
                depth += 1;
            }
            InlineItem::Close if depth > 0 => depth -= 1,
            InlineItem::LineBreak => {}
            InlineItem::Atomic(a) if atomics && plain_atomic(a, block) => {}
            _ => return false,
        }
    }
    depth == 0
}

/// Whether the atomic inline `a` of a text block (styled `block`) may be part of a container
/// entry: an element's box (not generated content) with none of the features that make its layout
/// read or write state outside its box and inputs (no out-of-flow box, first line, relative
/// inline offset, size keyword, scrolling, columns or clamping), and either an image (replaced
/// content without a control mark and without children; `width` and `height` or the image's
/// natural size give its size) or an `inline-block` whose content is no item, or text, inline
/// boxes and line breaks ([`in_place_items`] without atomic inlines). Its layout is then a
/// function of the [`AtomicKey`] and its items' keys, with the line width and containing block
/// of the text block. A block inside it, and an atomic inline inside it, are refused.
fn plain_atomic(a: &AtomicItem, block: &SharedStyle) -> bool {
    let b = &a.node;
    let s = &b.style;
    if b.node.is_none()
        || b.kind != BoxKind::InlineBlock
        || !b.abs.is_empty()
        || b.first_line.is_some()
        || b.inline_relative.is_some()
        || s.size_keywords.any()
        || scrolls(s.overflow_x)
        || scrolls(s.overflow_y)
        || s.is_multicol()
        || s.effective_line_clamp().is_some()
        || s.effective_line_clamp_auto()
        || !bounded_item(s, block)
    {
        return false;
    }
    match (b.extra.as_deref(), &b.content) {
        (Some(BoxExtra::Replaced(r)), BoxContent::Blocks(children)) => {
            r.control.is_none() && children.is_empty()
        }
        (None, BoxContent::Blocks(children)) => {
            s.display == Display::InlineBlock && children.is_empty()
        }
        (None, BoxContent::Inline(items)) => {
            s.display == Display::InlineBlock
                && items.len() <= MAX_CONTAINER_TEXTS
                && in_place_items(items, s, false)
        }
        _ => false,
    }
}

/// The text block of a box inside a plain container (not a spanner, and not a float unless
/// `floats` says the entry's root establishes a block formatting context; there, not a block
/// with `overflow` other than `visible` either, and laid out in place after the first float): see
/// [`TextBlock`]. A block of one text item that is not laid out in its own frame (a link's text,
/// with its underline) is laid out in place, and so is an anonymous block ([`anonymous_items`]).
fn plain_leaf<'b, T: TextSystem>(
    engine: &BlockLayout<'_, T>,
    b: &'b BoxNode,
    floats: Floats,
) -> Option<TextBlock<'b>> {
    let float = b.style.float != Float::None;
    if (float && floats == Floats::None)
        || b.style.column_span != ColumnSpan::None
        // In a block formatting context with floats: a block beside them that establishes a
        // formatting context of its own would avoid them (and could be laid out again for it).
        || (floats != Floats::None
            && !float
            && (scrolls(b.style.overflow_x) || scrolls(b.style.overflow_y)))
    {
        return None;
    }
    if b.node.is_none() {
        let items = anonymous_items(engine, b)?;
        return (items.len() <= MAX_CONTAINER_TEXTS && in_place_items(items, &b.style, true))
            .then_some(TextBlock { own: None, items });
    }
    let Some((id, items)) = text_block(engine, b) else {
        // A list item is laid out in place (`own_frame` refuses it); its outside marker is a key
        // of its own (see `list_item`).
        let items = list_text_block(engine, b)?;
        return (items.len() <= MAX_CONTAINER_TEXTS && in_place_items(items, &b.style, true))
            .then_some(TextBlock { own: None, items });
    };
    // A float, and a block after one (with the float beside it or above it), is laid out in
    // place: `own_frame` reads the floats when the block is laid out.
    if let [item] = items
        && floats != Floats::After
        && let Some(leaf) = single_text(engine, b, id, item)
    {
        return Some(TextBlock {
            own: Some(leaf),
            items,
        });
    }
    (items.len() <= MAX_CONTAINER_TEXTS && in_place_items(items, &b.style, true))
        .then_some(TextBlock { own: None, items })
}

/// Whether `b` may be looked up or stored as a container entry: a plain container (or a
/// `flow-root` or scroll container one, which may hold floats, see the section comment) laid
/// out where no float of the formatting context can reach it.
pub(crate) fn container_root<T: TextSystem>(engine: &BlockLayout<'_, T>, b: &BoxNode) -> bool {
    plain_container(b, true).is_some() && engine.floats.borrow().is_empty()
}

/// Where a text block of a container entry is with respect to floats (see [`walk`]).
#[derive(Clone, Copy, PartialEq)]
enum Floats {
    /// The entry's root does not establish a block formatting context: no float may be in its
    /// subtree (one would reach the content after it).
    None,
    /// In the block formatting context of a `flow-root` or scroll container root, before its
    /// first float in tree order: the floats of the context are empty when the block is laid out.
    Before,
    /// After a float of that context (or the float itself): laid out in place.
    After,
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
    mut leaf: impl FnMut(TextBlock<'b>, &mut LayoutBox) -> bool,
    mut marker: impl FnMut(Option<(&'b MarkerSpec, &'b Option<SharedStyle>)>) -> bool,
) -> Option<usize> {
    // A `flow-root` or scroll container root establishes a block formatting context: the
    // floats of its subtree are its own (it takes the floats around it, which are none at a
    // container entry's root, see [`container_root`], and gives them back after its content), so
    // they may be in an entry. Its subtree is walked in tree order, the order of its layout, so
    // that a text block laid out with a float of the context before it is known to be one.
    let mut floats = if bfc_root(&b.style) {
        Floats::Before
    } else {
        Floats::None
    };
    let mut count = 0usize;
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
        // A list item's outside marker, in pre-order (a list item that may not be in an entry
        // fails below).
        if b.style.display == Display::ListItem
            && let Some(m) = list_item(b)
            && !marker(m)
        {
            return None;
        }
        if let Some(children) = plain_container(b, boxes == 1) {
            if children.len() != l.children.len()
                || !l.lines.is_empty()
                // A float after an anonymous block may be placed beside its last line and the
                // text laid out again, which takes from a budget of the pass.
                || (floats != Floats::None
                    && children.windows(2).any(|w| {
                        w[0].kind == BoxKind::AnonymousBlock && w[1].style.float != Float::None
                    }))
            {
                return None;
            }
            stack.extend(children.iter().zip(l.children.iter_mut()).rev());
        } else {
            let float = b.style.float != Float::None;
            if float {
                // Every float of the context is placed as one (past the cap, one stays in flow).
                count += 1;
                if count >= crate::block::MAX_FLOATS {
                    return None;
                }
                floats = Floats::After;
            }
            let found = plain_leaf(engine, b, floats)?;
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
fn hold_key(held: &mut SharedStyle, style: &SharedStyle) {
    if !SharedStyle::ptr_eq(held, style) && !same_origin(held, style) {
        *held = style.clone();
    }
}

/// On a lookup of a container: whether the inline item `item` of a text block of the subtree
/// (checked by [`plain_leaf`]) has the key `k`; then `k` holds the current style allocations.
#[inline]
fn item_matches(doc: &lode_dom::Document, item: &InlineItem, k: &mut ItemKey) -> bool {
    match (item, k) {
        (
            InlineItem::Text {
                node,
                style,
                generated: None,
                ..
            },
            ItemKey::Text(k),
        ) => {
            let NodeData::Text(text) = doc.data(*node) else {
                return false;
            };
            if k.text_id != *node
                || k.text != *text
                || k.text_style != *style
                || k.greek != greek_uppercase(doc, *node, style)
            {
                return false;
            }
            hold_key(&mut k.text_style, style);
            true
        }
        (InlineItem::Open(o), ItemKey::Open { node, style, alpha }) => {
            if *node != o.node || *alpha != o.alpha.to_bits() || *style != o.style {
                return false;
            }
            hold_key(style, &o.style);
            true
        }
        (
            InlineItem::Text {
                node,
                style,
                generated: Some(g),
                ..
            },
            ItemKey::Generated {
                node: n,
                text,
                style: held,
                greek,
            },
        ) => {
            if *n != *node
                || (!Arc::ptr_eq(text, g) && **text != **g)
                || *held != *style
                || *greek != greek_uppercase(doc, *node, style)
            {
                return false;
            }
            hold_key(held, style);
            true
        }
        (InlineItem::Close, ItemKey::Close) | (InlineItem::LineBreak, ItemKey::LineBreak) => true,
        _ => false,
    }
}

/// On a lookup of a container: whether the inline items `items` of a text block of the subtree
/// (checked by [`plain_leaf`]) have the next keys of `keys`, the items of an atomic inline
/// included ([`item_matches`]). `atomics` is set when one of them is an atomic inline.
fn items_match<'k>(
    doc: &lode_dom::Document,
    items: &[InlineItem],
    keys: &mut impl Iterator<Item = &'k mut ItemKey>,
    atomics: &mut bool,
) -> bool {
    for item in items {
        let Some(k) = keys.next() else {
            return false;
        };
        if let (InlineItem::Atomic(a), ItemKey::Atomic(k)) = (item, &mut *k) {
            let b = &a.node;
            let inner: &[InlineItem] = match &b.content {
                BoxContent::Inline(items) => items,
                BoxContent::Blocks(_) => &[],
            };
            if Some(k.node) != b.node
                || k.wrap != a.wrap
                || u32::try_from(inner.len()).ok() != Some(k.items)
                || k.style != b.style
                || k.replaced.as_ref() != b.replaced()
            {
                return false;
            }
            *atomics = true;
            if !items_match(doc, inner, keys, atomics) {
                return false;
            }
        } else if !item_matches(doc, item, k) {
            return false;
        }
    }
    true
}

/// On a lookup of a container: gives the atomic inline boxes on the lines of the text block `l`,
/// whose items are `items`, the tree-order keys of their boxes (the boxes are those of the atomic
/// items, one for one and in order, as checked when the entry was stored, see [`atomics_pair`]).
/// Layout only copies the key into the box, as for block boxes (see [`walk`]). The lines are
/// copied only when a key moved, and stay shared.
fn patch_orders(l: &mut LayoutBox, items: &[InlineItem]) {
    let orders = || {
        items.iter().filter_map(|i| match i {
            InlineItem::Atomic(a) => Some(a.node.order),
            _ => None,
        })
    };
    let boxes = l.lines.iter().flat_map(|line| &line.atomics);
    if boxes.map(|a| a.layout.order).eq(orders()) {
        return;
    }
    for (a, order) in l.lines.atomics_mut().zip(orders()) {
        a.layout.order = order;
    }
    share(&mut l.lines);
}

/// Whether the atomic inline boxes on the lines of `l` are those of the atomic inlines among
/// `items`, one for one and in order: a hit relies on it to give them their tree-order keys.
fn atomics_pair(l: &LayoutBox, items: &[InlineItem]) -> bool {
    let mut boxes = l.lines.iter().flat_map(|line| &line.atomics);
    items
        .iter()
        .filter_map(|i| match i {
            InlineItem::Atomic(a) => Some(a.node.node),
            _ => None,
        })
        .all(|node| boxes.next().is_some_and(|b| b.layout.node == node))
        && boxes.next().is_none()
}

/// Appends the keys of the inline items `items` of a text block being stored in a container
/// entry to `keys`, those of the items of an atomic inline after its own; false when a text is
/// longer than [`MAX_TEXT`] or is not a text node's, or the keys would be more than
/// [`MAX_CONTAINER_TEXTS`].
fn push_keys(doc: &lode_dom::Document, items: &[InlineItem], keys: &mut Vec<ItemKey>) -> bool {
    for item in items {
        if keys.len() >= MAX_CONTAINER_TEXTS {
            return false;
        }
        if let InlineItem::Atomic(a) = item {
            let b = &a.node;
            let inner: &[InlineItem] = match &b.content {
                BoxContent::Inline(items) => items,
                BoxContent::Blocks(_) => &[],
            };
            let (Some(node), Ok(count)) = (b.node, u32::try_from(inner.len())) else {
                return false;
            };
            keys.push(ItemKey::Atomic(Box::new(AtomicKey {
                node,
                style: b.style.clone(),
                wrap: a.wrap,
                replaced: b.replaced().cloned(),
                items: count,
            })));
            if !push_keys(doc, inner, keys) {
                return false;
            }
            continue;
        }
        let Some(k) = item_key(doc, item) else {
            return false;
        };
        keys.push(k);
    }
    true
}

/// The key of the inline item `item` (not an atomic inline) of a text block being stored in a
/// container entry, `None` when its text is longer than [`MAX_TEXT`] or it is not a text node's.
fn item_key(doc: &lode_dom::Document, item: &InlineItem) -> Option<ItemKey> {
    Some(match item {
        InlineItem::Text {
            node,
            style,
            generated: Some(g),
            ..
        } => {
            if g.len() > MAX_TEXT {
                return None;
            }
            ItemKey::Generated {
                node: *node,
                text: Arc::clone(g),
                style: style.clone(),
                greek: greek_uppercase(doc, *node, style),
            }
        }
        InlineItem::Text { node, style, .. } => {
            let NodeData::Text(text) = doc.data(*node) else {
                return None;
            };
            if text.len() > MAX_TEXT {
                return None;
            }
            ItemKey::Text(LeafKey {
                text_id: *node,
                text: text.clone(),
                text_style: style.clone(),
                greek: greek_uppercase(doc, *node, style),
            })
        }
        InlineItem::Open(o) => ItemKey::Open {
            node: o.node,
            style: o.style.clone(),
            alpha: o.alpha.to_bits(),
        },
        InlineItem::Close => ItemKey::Close,
        InlineItem::LineBreak => ItemKey::LineBreak,
        InlineItem::Atomic(_) => return None,
    })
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

/// The memory of the text block `l` of a container entry whose inline items have the keys `keys`:
/// that of a text block entry ([`cost`]) for one laid out in its own frame, else its style, and
/// each item's text and the styles it holds (its own, and the one it was derived from when that
/// is not the block's), each allocation once per entry (`held`: those already charged; equal
/// inline elements and the text items of one element share their styles; an atomic inline's key
/// is charged with its style), and its lines with their atomic inlines and the images they show,
/// each image once per entry ([`lines_bytes`]). `None` when its lines could not be held.
fn text_block_cost(l: &LayoutBox, own: bool, keys: &[ItemKey], held: &mut Held) -> Option<usize> {
    let bytes = size_of::<u32>() + size_of_val(keys);
    if own {
        let [ItemKey::Text(k)] = keys else {
            return None;
        };
        return bytes.checked_add(cost(l, &k.text, &k.text_style)?);
    }
    let mut bytes = bytes + 128 + STYLE_BYTES;
    let styles = &mut held.styles;
    let mut hold = |s: &SharedStyle| {
        if styles.iter().any(|h| SharedStyle::ptr_eq(h, s)) {
            0
        } else {
            styles.push(s.clone());
            INLINE_STYLE_BYTES
        }
    };
    for k in keys {
        let (style, text) = match k {
            ItemKey::Text(k) => (&k.text_style, k.text.len()),
            ItemKey::Generated { style, text, .. } => (style, text.len()),
            ItemKey::Open { style, .. } => (style, 0),
            ItemKey::Atomic(k) => (&k.style, size_of::<AtomicKey>()),
            ItemKey::Close | ItemKey::LineBreak => continue,
        };
        let mut styles = hold(style);
        if let Some(o) = style.origin()
            && !SharedStyle::ptr_eq(o, &l.style)
        {
            styles += hold(o);
        }
        bytes = bytes.checked_add(styles + text)?;
    }
    // A list item's marker is charged with its key (see `marker_cost`).
    if !l.children.is_empty() || l.replaced.is_some() {
        return None;
    }
    lines_bytes(&l.lines, bytes, Some(&mut held.images))
}

/// What a container entry being stored holds already (see [`text_block_cost`]): styles, and the
/// images of its atomic inlines (see [`lines_bytes`]).
#[derive(Default)]
struct Held {
    styles: Vec<SharedStyle>,
    images: Vec<Arc<lode_image::DecodedImage>>,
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
    let request = Lookup {
        id,
        placement,
        at: y.to_bits(),
        plain: container_root(engine, b),
    };
    let elsewhere = match request.find(engine, blocks, b) {
        Ok(hit) => return hit,
        Err(elsewhere) => elsewhere,
    };
    // Only the small request and input state stay on the recursive stack.
    let before = Before::capture(engine);
    let result = pass();
    request.store(engine, blocks, b, before, elsewhere, result)
}

struct Before {
    before: usize,
    budget: usize,
    incoming: crate::block::Floats,
    retries: usize,
}

impl Before {
    #[inline(never)]
    fn capture<T: TextSystem>(engine: &BlockLayout<'_, T>) -> Self {
        Self {
            before: engine.block_layouts.get(),
            budget: engine.inline_box_budget.get(),
            incoming: engine.floats.borrow().clone(),
            retries: engine.float_relayouts.get(),
        }
    }
}

struct Lookup {
    id: NodeId,
    placement: Placement,
    at: u32,
    plain: bool,
}

impl Lookup {
    /// A miss records whether only the vertical position changed.
    #[inline(never)]
    fn find<'b, T: TextSystem>(
        &self,
        engine: &BlockLayout<'_, T>,
        blocks: &RefCell<Store>,
        b: &'b BoxNode,
    ) -> Result<Box<BlockResult<'b>>, bool> {
        let Self {
            id,
            placement,
            at,
            plain,
        } = *self;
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
            // A fresh layout would create every fragment it did (see `Container::inline_boxes`).
            && engine.inline_box_budget.get() >= e.inline_boxes
            && if let Some(key) = &e.exact {
                e.at[0].as_ref().is_some_and(|r| r.y == at) && key.matches(engine, b)
            } else if !plain {
                false
            } else {
                if e.at[1].as_ref().is_some_and(|r| r.y == at) {
                    e.at.swap(0, 1);
                }
                let Container {
                    at: results,
                    items,
                    blocks,
                    markers,
                    ..
                } = &mut **e;
                let mut keys = items.iter_mut();
                let mut counts = blocks.iter();
                let mut marks = markers.iter();
                results[0].as_mut().is_some_and(|r| {
                    walk(
                        engine,
                        b,
                        &mut r.layout,
                        |block, l| {
                        if counts.next().copied() != u32::try_from(block.items.len()).ok() {
                            return false;
                        }
                        let mut atomics = false;
                        if !items_match(engine.doc, block.items, &mut keys, &mut atomics) {
                            return false;
                        }
                        if atomics {
                            patch_orders(l, block.items);
                        }
                        if let Some(leaf) = block.own {
                            hold_current(entries, leaf, l);
                        }
                        true
                    },
                        |m| match (marks.next(), m) {
                            (Some(None), None) => true,
                            (Some(Some(k)), Some((spec, style))) => {
                                k.spec == *spec && k.style == *style
                            }
                            _ => false,
                        },
                    )
                    .is_some()
                }) && keys.next().is_none()
                    && counts.next().is_none()
                    && marks.next().is_none()
            } {
                e.used = true;
                if let Some(r) = e.at[0].as_ref().filter(|r| r.y == at) {
                    if let Some(key) = &e.exact {
                        key.replay(engine);
                    }
                    engine
                        .block_layouts
                        .set(engine.block_layouts.get().saturating_add(e.work));
                    engine
                        .inline_box_budget
                        .set(engine.inline_box_budget.get() - e.inline_boxes);
                    let hit = Box::new(BlockResult {
                        layout: r.layout.clone(),
                        baseline: r.baseline,
                        first_baseline: r.first_baseline,
                        last_baseline: r.last_baseline,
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
                    return Ok(hit);
                }
                elsewhere = true;
            } else if let Some(old) = store.containers.remove(&id) {
                store.bytes -= old.bytes;
            }
        }

        Err(elsewhere)
    }

    #[inline(never)]
    fn store<'b, T: TextSystem>(
        &self,
        engine: &BlockLayout<'_, T>,
        blocks: &RefCell<Store>,
        b: &'b BoxNode,
        input: Before,
        elsewhere: bool,
        mut result: Box<BlockResult<'b>>,
    ) -> Box<BlockResult<'b>> {
        let Self {
            id,
            placement,
            at,
            plain,
        } = *self;
        let Before {
            before,
            budget,
            incoming,
            retries,
        } = input;
        let mut guard = blocks.borrow_mut();
        let store = &mut *guard;
        let work = engine.block_layouts.get() - before;
        let left = engine.inline_box_budget.get();
        // Every inline box of the subtree got the fragments it paints (see `Container::inline_boxes`).
        let unbounded = left > 0;
        let inline_boxes = budget - left;
        if elsewhere
            && result.abs.is_empty()
            && unbounded
            && let Some(e) = store.containers.get_mut(&id)
            && e.work == work
            && e.inline_boxes == inline_boxes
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
                    last_baseline: result.last_baseline,
                })),
                latest,
            ];
            return result;
        }
        if let Some(old) = store.containers.remove(&id) {
            store.bytes -= old.bytes;
        }
        if store.containers.len() < MAX_CONTAINERS
            && result.abs.is_empty()
            && unbounded
            && !too_many_boxes(b)
        {
            let mut items = Vec::new();
            let mut blocks = Vec::new();
            let mut own = 0;
            let mut text_blocks = 0usize;
            // The styles and images charged so far (see `text_block_cost`).
            let mut held = Held::default();
            let mut markers = Vec::new();
            let mut marker_bytes = 0usize;
            let boxes = if plain {
                walk(
                    engine,
                    b,
                    &mut result.layout,
                    |block, l| {
                        let start = items.len();
                        if !push_keys(engine.doc, block.items, &mut items)
                            || !atomics_pair(l, block.items)
                        {
                            return false;
                        }
                        let (Ok(count), Some(bytes)) = (
                            u32::try_from(block.items.len()),
                            text_block_cost(l, block.own.is_some(), &items[start..], &mut held),
                        ) else {
                            return false;
                        };
                        blocks.push(count);
                        own += u64::from(block.own.is_some());
                        text_blocks = text_blocks.saturating_add(bytes);
                        true
                    },
                    |m| {
                        markers.push(m.map(|(spec, style)| {
                            marker_bytes = marker_bytes.saturating_add(marker_cost(spec, style));
                            MarkerKey {
                                spec: spec.clone(),
                                style: style.clone(),
                            }
                        }));
                        true
                    },
                )
            } else {
                None
            };
            let (exact, bytes) = if let Some(boxes) = boxes {
                (
                    None,
                    container_cost(boxes, text_blocks.saturating_add(marker_bytes)),
                )
            } else if let Some((snapshot, bytes)) =
                exact::Snapshot::capture(engine, b, &result.layout, incoming, retries)
            {
                items = Vec::new();
                blocks = Vec::new();
                markers = Vec::new();
                own = 0;
                (Some(Box::new(snapshot)), Some(bytes))
            } else {
                return result;
            };
            if let Some(bytes) = bytes
                && bytes <= MAX_BYTES - store.bytes
            {
                adopt(&mut store.entries, &mut result.layout);
                store.bytes += bytes;
                store.containers.insert(
                    id,
                    Box::new(Container {
                        exact,
                        used: true,
                        placement,
                        at: [
                            Some(Box::new(AtY {
                                y: at,
                                layout: result.layout.clone(),
                                baseline: result.baseline,
                                first_baseline: result.first_baseline,
                                last_baseline: result.last_baseline,
                            })),
                            None,
                        ],
                        items,
                        blocks,
                        markers,
                        own,
                        inline_boxes,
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
