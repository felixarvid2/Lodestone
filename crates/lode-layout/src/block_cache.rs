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
//! coordinates. A hit makes a
//! private copy, so neither that conversion nor selection, sticky offsets
//! or scrolling can modify the cached result. No cached references point
//! into the DOM or the transient box tree.

use std::{
    cell::RefCell,
    collections::{HashMap, HashSet},
};

use lode_css::{ComputedStyle, Display, SharedStyle, TextTransform};
use lode_dom::{NodeData, NodeId};

use crate::{
    BoxKind, LayoutBox,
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
    layout: LayoutBox,
    baseline: Option<f32>,
    first_baseline: Option<f32>,
    margin_out: CollapsedMargin,
    collapsed_through: bool,
    work: usize,
    bytes: usize,
}

#[derive(Default)]
pub(crate) struct Store {
    entries: HashMap<NodeId, Box<Entry>>,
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

    fn remove(&mut self, id: NodeId) {
        if let Some(old) = self.entries.remove(&id) {
            self.bytes -= old.bytes;
        }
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
    let mut bytes = size_of::<Entry>()
        + styles * (size_of::<ComputedStyle>() + size_of::<lode_css::BackgroundLayerStyle>())
        + text.len()
        + 128;
    for line in &layout.lines {
        if !line.atomics.is_empty() || !line.inline_boxes.is_empty() {
            return None;
        }
        bytes += size_of_val(line);
        for f in &line.fragments {
            if f.emphasis.is_some() || !f.shadows.is_empty() || !f.decorations.is_empty() {
                return None;
            }
            bytes += size_of_val(f) + f.text.len() + size_of_val(&*f.glyphs);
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
    result.baseline = result.baseline.map(|b| finite(b + y));
    result.first_baseline = result.first_baseline.map(|b| finite(b + y));
}

/// Whether the text of `leaf` is upper-cased as Greek: the one input of the layout that comes from
/// an ancestor's `lang` attribute rather than from the styles, so a `lang` change or a move to
/// another language does not show in the other keys.
fn greek_uppercase(doc: &lode_dom::Document, text_id: NodeId, text_style: &ComputedStyle) -> bool {
    text_style.text_transform == TextTransform::Uppercase
        && crate::whitespace::lang_is_greek(doc, text_id)
}

/// The layout of `leaf` in its own frame: a copy of the stored one when every input is equal, else
/// `pass()`, stored when it fits the caps.
#[inline(never)]
pub(crate) fn layout<'b, T: TextSystem>(
    engine: &BlockLayout<'_, T>,
    blocks: &RefCell<Store>,
    b: &'b BoxNode,
    leaf: Leaf<'_>,
    placement: Placement,
    pass: impl FnOnce() -> Box<BlockResult<'b>>,
) -> Box<BlockResult<'b>> {
    let Leaf {
        id,
        text_id,
        text_style,
    } = leaf;
    let NodeData::Text(text) = engine.doc.data(text_id) else {
        return pass();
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
            let mut layout = e.layout.clone();
            // The tree-order key moves when an earlier node is inserted or removed; nothing else
            // in a text block's layout depends on it.
            layout.order = b.order;
            let hit = Box::new(BlockResult {
                layout,
                baseline: e.baseline,
                first_baseline: e.first_baseline,
                margin_out: e.margin_out,
                collapsed_through: e.collapsed_through,
                abs: vec![],
            });
            store.hits = store.hits.saturating_add(1);
            return hit;
        }
        store.remove(id);
    }
    // Never hold the cache borrow across a call back into layout.
    let before = engine.block_layouts.get();
    let result = pass();
    let mut store = blocks.borrow_mut();
    if store.entries.len() < MAX_ENTRIES
        && result.abs.is_empty()
        && let Some(bytes) = cost(&result.layout, text, text_style)
        && bytes <= MAX_BYTES - store.bytes
    {
        let entry = Box::new(Entry {
            used: true,
            placement,
            text_id,
            text: text.clone(),
            text_style: text_style.clone(),
            greek,
            layout: result.layout.clone(),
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
    result
}
