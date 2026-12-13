//! Exact reuse of a plain text block in normal flow. Box generation and
//! ancestor layout still run. At the point where a parent would lay out
//! the leaf, all its inputs are available, including collapsed margins
//! and the position in document coordinates. An earlier sibling growing
//! moves the leaf and therefore misses, avoiding a rounding difference.
//!
//! Entries hold the result before the parent applies relative positioning
//! and before conversion to parent-relative coordinates. A hit makes a
//! private copy, so neither that conversion nor selection, sticky offsets
//! or scrolling can modify the cached result. No cached references point
//! into the DOM or the transient box tree.

use std::{
    cell::RefCell,
    collections::{HashMap, HashSet},
};

use lode_css::{ComputedStyle, Display};
use lode_dom::{NodeData, NodeId};

use crate::{
    BoxKind, LayoutBox,
    block::{Adjoin, BlockLayout, BlockResult, CollapsedMargin, ContainingBlock},
    box_gen::{BoxContent, BoxNode, InlineItem},
    text_system::TextSystem,
};

// Separate from the viewport-independent glyph cache. Limit both retained
// elements and estimated owned bytes, checking before making any copies.
pub(crate) const MAX_ENTRIES: usize = 8192;
const MAX_BYTES: usize = 32 * 1024 * 1024;
pub(crate) const MAX_TEXT: usize = 16 * 1024;

#[derive(Clone, Copy, PartialEq)]
pub(crate) struct Placement {
    pub cb: ContainingBlock,
    pub y: f32,
    pub incoming: CollapsedMargin,
    pub adjoin: Adjoin,
}

struct Entry {
    used: bool,
    placement: Placement,
    text_id: NodeId,
    text: String,
    text_style: Box<ComputedStyle>,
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

    fn remove(&mut self, id: NodeId) {
        if let Some(old) = self.entries.remove(&id) {
            self.bytes -= old.bytes;
        }
    }
}

// Don't retain arbitrarily large lists from author styles. ComputedStyle
// itself is boxed both in a layout and on the text item.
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

fn cost(layout: &LayoutBox, text: &str) -> Option<usize> {
    if !layout.children.is_empty() || layout.marker.is_some() || layout.replaced.is_some() {
        return None;
    }
    let mut bytes = size_of::<Entry>()
        + 2 * (size_of::<ComputedStyle>() + size_of::<lode_css::BackgroundLayerStyle>())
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
            bytes += size_of_val(f) + f.text.len() + size_of_val(f.glyphs.as_slice());
        }
        if bytes > MAX_BYTES {
            return None;
        }
    }
    Some(bytes)
}

#[inline(never)]
pub(crate) fn layout<'b, T: TextSystem>(
    engine: &BlockLayout<'_, T>,
    blocks: &RefCell<Store>,
    b: &'b BoxNode,
    placement: Placement,
    pass: impl FnOnce() -> Box<BlockResult<'b>>,
) -> Box<BlockResult<'b>> {
    let (Some(id), BoxContent::Inline(items)) = (b.node, &b.content) else {
        return pass();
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
        return pass();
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
    {
        return pass();
    }
    let NodeData::Text(text) = engine.doc.data(*node) else {
        return pass();
    };
    if text.len() > MAX_TEXT {
        return pass();
    }
    {
        let mut store = blocks.borrow_mut();
        if let Some(e) = store.entries.get_mut(&id)
            && e.placement == placement
            && e.layout.order == b.order
            && e.text_id == *node
            && e.text == *text
            && e.layout.style == b.style
            && e.text_style == *style
        {
            // Flex and grid bound the work of repeated layouts. A hit
            // must charge the same amount as an uncached pass.
            engine
                .block_layouts
                .set(engine.block_layouts.get().saturating_add(e.work));
            e.used = true;
            let hit = Box::new(BlockResult {
                layout: e.layout.clone(),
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
        && let Some(bytes) = cost(&result.layout, text)
        && bytes <= MAX_BYTES - store.bytes
    {
        let entry = Box::new(Entry {
            used: true,
            placement,
            text_id: *node,
            text: text.clone(),
            text_style: style.clone(),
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
