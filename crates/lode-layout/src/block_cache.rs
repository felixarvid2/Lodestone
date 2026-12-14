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
    sync::Arc,
};

use lode_css::{ComputedStyle, Display, SharedStyle, TextTransform};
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
    bytes: usize,
    pub(crate) hits: u64,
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

fn cost(layout: &LayoutBox, text: &str, text_style: &SharedStyle) -> Option<usize> {
    if !layout.children.is_empty() || layout.marker.is_some() || layout.replaced.is_some() {
        return None;
    }
    let styles = if foreign_origin(text_style, &layout.style) {
        3
    } else {
        2
    };
    // The lines are held up to five times (own frame, and placed and relative at two places;
    // see [`Placed`]), their text and glyphs once (shared).
    let mut bytes = size_of::<Entry>()
        + 2 * size_of::<Placed>()
        + styles * (size_of::<ComputedStyle>() + size_of::<lode_css::BackgroundLayerStyle>())
        + text.len()
        + 128;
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
    let (Some(id), BoxContent::Inline(items)) = (b.node, &b.content) else {
        return None;
    };
    let [
        InlineItem::Text {
            node,
            style,
            generated: None,
            first_line: None,
        },
    ] = items.as_slice()
    else {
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
        || !simple(style)
        || !simple_origin(style, &b.style)
    {
        return None;
    }
    match engine.doc.data(*node) {
        NodeData::Text(text) if text.len() <= MAX_TEXT => Some(Leaf {
            id,
            text_id: *node,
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
