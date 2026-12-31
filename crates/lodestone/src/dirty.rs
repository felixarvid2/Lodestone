//! Dirty bits for one page, filled from the document's mutation log and consumed by one
//! coalesced rendering update (`View::flush_rendering`). See
//! `docs/design/INVALIDATION_AND_NODE_IDS.md`, "Mutation API and invalidation" and "Coalescing".
//!
//! The bits tell what kind of work a flush needs (a text-only flush from a restyle, whether
//! layout must run). Which elements to restyle is described by the [`lode_css::DirtyRoot`]s kept
//! next to them: `lode_css::restyle` widens them by what the sheets can depend on, and a flush
//! that cannot restyle incrementally restyles the whole document.

use std::collections::HashSet;

use lode_dom::{Document, Mutation, MutationBatch, NodeData, NodeId, NodeMap, NodeSet, States};

/// This element's own style must be recomputed (its `style` attribute changed).
pub(crate) const STYLE_SELF: u8 = 1;
/// This element and everything below it must be restyled (a selector may depend on it).
pub(crate) const STYLE_SUBTREE: u8 = 2;
/// Some descendant has a style bit, so traversals cannot skip this subtree.
pub(crate) const STYLE_DESCENDANT: u8 = 4;
/// Box generation must run again for this subtree (children were inserted or removed).
pub(crate) const BOX_TREE: u8 = 8;
/// This box's layout must be redone (its text changed).
pub(crate) const LAYOUT_SELF: u8 = 16;
/// Some descendant has a layout bit.
pub(crate) const LAYOUT_DESCENDANT: u8 = 32;
/// Images arrived (only in [`DirtySet::seen`]).
const IMAGES: u8 = 64;
/// See [`DirtySet::redraw`] (only in [`DirtySet::seen`]).
const REDRAW: u8 = 128;

/// Bits that need the cascade to run again.
const STYLE_BITS: u8 = STYLE_SELF | STYLE_SUBTREE;
/// Bits that are caused by a mutation of the node itself (not "something below").
const OWN_BITS: u8 = STYLE_BITS | BOX_TREE | LAYOUT_SELF;

#[derive(Default)]
pub(crate) struct DirtySet {
    /// Per node (by arena index), grown on demand.
    bits: Vec<u8>,
    /// Union of the own bits set since the last clear: lets the common questions skip the table.
    seen: u8,
    /// Everything is dirty: the log overflowed or the sheets changed.
    everything: bool,
    /// A `<style>` or `<link>` element, its text, or its attributes changed: the author sheets
    /// must be collected again.
    sheets: bool,
    /// Arena indices of text nodes whose data changed, for the layout cache.
    text: HashSet<u32>,
    /// What changed at each element, for the incremental restyle.
    roots: NodeMap<lode_css::DirtyRoot>,
    /// The `<img>` elements whose image arrived or failed.
    images: Vec<NodeId>,
    /// The canvases that were drawn on.
    canvases: NodeSet,
    /// What the user edits changed, which shows in the paint alone.
    edited: bool,
}

impl DirtySet {
    pub(crate) fn is_clean(&self) -> bool {
        !self.everything && !self.sheets && self.seen == 0 && self.canvases.is_empty()
    }

    pub(crate) fn needs_restyle(&self) -> bool {
        self.everything || self.sheets || self.seen & (STYLE_BITS | BOX_TREE) != 0
    }

    /// Whether no style can have changed. A text that did asks for a layout alone, but has a root
    /// for what selectors and `dir=auto` see of it.
    pub(crate) fn styles_hold(&self) -> bool {
        !self.needs_restyle() && self.roots.is_empty()
    }

    pub(crate) fn sheets_dirty(&self) -> bool {
        self.sheets
    }

    /// Everything must be restyled: the log overflowed or the sheets changed.
    pub(crate) fn restyle_everything(&self) -> bool {
        self.everything || self.sheets
    }

    /// Boxes must be generated or laid out again whatever the restyle finds: children were
    /// inserted or removed, or text changed (or an image arrived).
    pub(crate) fn needs_layout(&self) -> bool {
        self.everything || self.sheets || self.seen & (BOX_TREE | LAYOUT_SELF) != 0
    }

    /// Takes the roots of the incremental restyle.
    pub(crate) fn take_roots(&mut self) -> Vec<lode_css::DirtyRoot> {
        self.roots.drain().map(|(_, r)| r).collect()
    }

    fn root(&mut self, node: NodeId) -> &mut lode_css::DirtyRoot {
        self.roots
            .entry(node)
            .or_insert_with(|| lode_css::DirtyRoot::new(node))
    }

    /// The bits of `node` (0 for a node never marked).
    #[cfg(test)]
    pub(crate) fn bits(&self, node: NodeId) -> u8 {
        self.bits.get(node.index()).copied().unwrap_or(0)
    }

    /// Takes the indices of the nodes whose text changed.
    pub(crate) fn take_text(&mut self) -> HashSet<u32> {
        std::mem::take(&mut self.text)
    }

    pub(crate) fn clear(&mut self) {
        self.bits.fill(0);
        self.seen = 0;
        self.everything = false;
        self.sheets = false;
        self.text.clear();
        self.roots.clear();
        self.images.clear();
        self.canvases.clear();
        self.edited = false;
    }

    /// Takes the canvases whose pixels changed.
    pub(crate) fn take_canvases(&mut self) -> NodeSet {
        std::mem::take(&mut self.canvases)
    }

    /// Marks `node` with `bits` and sets the matching `*_DESCENDANT` bit on its ancestors, stopping
    /// at the first ancestor that already has it.
    fn mark(&mut self, doc: &Document, node: NodeId, bits: u8) {
        if self.bits.len() < doc.len() {
            self.bits.resize(doc.len(), 0);
        }
        self.bits[node.index()] |= bits;
        self.seen |= bits & OWN_BITS;
        let mut up = 0;
        if bits & (STYLE_BITS | BOX_TREE) != 0 {
            up |= STYLE_DESCENDANT;
        }
        if bits & (BOX_TREE | LAYOUT_SELF) != 0 {
            up |= LAYOUT_DESCENDANT;
        }
        let mut cur = doc.get(node).and_then(|n| n.parent());
        while let Some(a) = cur {
            let b = &mut self.bits[a.index()];
            if *b & up == up {
                break;
            }
            *b |= up;
            cur = doc.get(a).and_then(|n| n.parent());
        }
    }

    /// Requests showing the images that arrived: those of the elements `nodes`, and those that
    /// the styles name. Whether that takes a layout depends on their boxes.
    pub(crate) fn images_arrived(&mut self, nodes: Vec<NodeId>) {
        self.seen |= IMAGES;
        self.images.extend(nodes);
    }

    /// Requests painting again although no style changed, for what is in an inline `<svg>`.
    pub(crate) fn redraw(&mut self) {
        self.seen |= REDRAW;
    }

    pub(crate) fn needs_redraw(&self) -> bool {
        self.seen & REDRAW != 0
    }

    /// Whether more than an inline `<svg>` is to be painted again although no style changed.
    pub(crate) fn needs_new_paint(&self) -> bool {
        self.edited
    }

    /// Takes the elements of [`DirtySet::images_arrived`]; `None` when it was not called.
    pub(crate) fn take_images(&mut self) -> Option<Vec<NodeId>> {
        (self.seen & IMAGES != 0).then(|| std::mem::take(&mut self.images))
    }

    /// Requests a layout pass (no restyle) although no mutation happened: the page's
    /// [`crate::images`] map changed under the existing styles.
    pub(crate) fn relayout(&mut self, doc: &Document) {
        self.mark(doc, doc.root(), LAYOUT_SELF);
    }

    /// Notes that the animated values of `node` changed (see the `transitions` module). Its
    /// children follow when what they inherit changed.
    pub(crate) fn animate_element(&mut self, doc: &Document, node: NodeId) {
        if doc.contains(node) {
            self.mark(doc, node, STYLE_SELF);
            self.root(node).animated = true;
        }
    }

    /// Requests recomputing the style of `node` alone. Its children follow when what they
    /// inherit changed.
    pub(crate) fn restyle_element(&mut self, doc: &Document, node: NodeId) {
        if !doc.contains(node) {
            return;
        }
        self.mark(doc, node, STYLE_SELF);
        // Recomputed even when a text edit below it is all the mutation log records for it.
        self.root(node).own = true;
    }

    /// Requests what a web font that arrived can change: the layout, and the styles that come
    /// from a `ch` or `ex`, which resolve against the font.
    pub(crate) fn font_arrived(&mut self, doc: &Document, styles: &lode_css::StyledDocument) {
        for node in styles.font_unit_elements() {
            self.restyle_element(doc, node);
        }
        self.relayout(doc);
    }

    /// Requests collecting the author sheets again (and the restyle that follows) although no
    /// mutation happened, for an external stylesheet that arrived or was given up.
    pub(crate) fn sheets_changed(&mut self) {
        self.sheets = true;
    }

    /// Requests restyling the whole document although no node mutated, for a snapshotted
    /// scroll-state change that scroll-state container queries can see.
    pub(crate) fn restyle_all(&mut self) {
        self.everything = true;
    }

    /// The author sheets were collected again.
    pub(crate) fn sheets_collected(&mut self) {
        self.sheets = false;
    }

    fn everything(&mut self) {
        self.everything = true;
        self.sheets = true;
    }

    /// Looks for a `<style>`, `<link>` or `<base>` in the subtree of `node`, without the parts of
    /// it that are in `seen`.
    fn note_sources(&mut self, doc: &Document, node: NodeId, seen: &mut NodeSet) {
        let mut stack = vec![node];
        while let Some(n) = stack.pop() {
            let Some(node) = doc.get(n).filter(|_| seen.insert(n)) else {
                continue;
            };
            if let NodeData::Element(e) = node.data()
                && matches!(e.name.as_str(), "base" | "style" | "link" | "meta")
            {
                if doc.is_element(n, "base") || lode_css::color_scheme_meta(doc, n).is_some() {
                    // Every URL can depend on it, and every colour.
                    self.everything();
                }
                self.sheets |= is_sheet_source(doc, n);
            }
            if node.first_child().is_some() {
                stack.extend(doc.children(n));
            }
        }
    }

    /// Turns the records of `batch` into dirty bits. Mutations of nodes that are not in the
    /// document tree any more (a detached subtree being edited) are ignored: nothing renders them.
    /// `styles` are the styles of the last rendering update, from before these mutations.
    pub(crate) fn absorb(
        &mut self,
        doc: &Document,
        styles: &lode_css::StyledDocument,
        batch: &MutationBatch,
    ) {
        if batch.overflowed {
            self.everything();
            return;
        }
        // The subtrees that were looked through: those of a loop that moves one are the same.
        let mut seen = NodeSet::default();
        let torn = lode_css::form_controls_torn_out(doc, &batch.records);
        for m in &batch.records {
            let form = || lode_css::changes_form_state(doc, m, torn);
            match m {
                Mutation::Attribute { node, name } => {
                    if !connected(doc, *node) {
                        continue;
                    }
                    self.sheets |= is_sheet_source(doc, *node);
                    let scheme = || {
                        lode_css::color_scheme_meta(doc, *node).is_some()
                            || name == "name" && doc.is_element(*node, "meta")
                    };
                    if doc.is_element(*node, "base") || scheme() {
                        self.everything();
                    } else {
                        let mut bits = if name == "style" {
                            STYLE_SELF
                        } else if style_only_attribute(name) {
                            // `class`, `id` and the rest: a descendant combinator may depend on
                            // them.
                            STYLE_SUBTREE
                        } else {
                            // Layout and painting read other attributes directly (a form
                            // control's value, an image's size, a table's spans), so the
                            // restyle finding no style difference proves nothing for them.
                            STYLE_SUBTREE | LAYOUT_SELF
                        };
                        // Generated content that reads the attribute with `attr()` changes
                        // although the styles stay the same. The styles are those before the
                        // mutation: a restyle that starts or stops reading it changes `content`,
                        // which the restyle reports as a layout change itself.
                        if styles.generated_content_reads_attr(*node, name) {
                            bits |= LAYOUT_SELF;
                        }
                        if draws_nothing(doc, styles, *node)
                            || crate::images::only_drawn(doc, *node, name)
                        {
                            bits &= !LAYOUT_SELF;
                        }
                        self.mark(doc, *node, bits);
                        let root = self.root(*node);
                        root.add_attr(name);
                        root.form |= form();
                    }
                }
                Mutation::State { node, what } => {
                    // `:hover` / `:active` rules can restyle the element and anything a
                    // combinator reaches from it.
                    if connected(doc, *node) {
                        // The mark, the text and the caret of a control are drawn from its state.
                        let own = match doc.is_associated(*node)
                            || doc.element(*node).is_some_and(|e| {
                                matches!(e.name.as_str(), "input" | "select" | "textarea")
                            }) {
                            true => LAYOUT_SELF,
                            false => 0,
                        };
                        if *what == States::CARET {
                            self.mark(doc, *node, own);
                            continue;
                        }
                        self.mark(doc, *node, STYLE_SUBTREE | own);
                        let root = self.root(*node);
                        root.state |= *what;
                        root.form |= form();
                    }
                }
                Mutation::Text { node } => {
                    if !connected(doc, *node) {
                        continue;
                    }
                    // A comment renders nothing; text under `<style>` is a sheet.
                    let Some(n) = doc.get(*node) else { continue };
                    if !matches!(n.data(), NodeData::Text(_)) {
                        continue;
                    }
                    let Some(parent) = n.parent() else { continue };
                    self.sheets |= doc.is_element(parent, "style");
                    {
                        // The design says "the containing block"; layout reruns for the whole
                        // document anyway, so the parent element is as good a mark.
                        let hidden = draws_nothing(doc, styles, parent);
                        self.mark(doc, parent, if hidden { STYLE_SELF } else { LAYOUT_SELF });
                        let root = self.root(parent);
                        root.text = true;
                        root.form |= form();
                        self.text
                            .insert(u32::try_from(node.index()).unwrap_or(u32::MAX));
                    }
                }
                Mutation::Children {
                    parent,
                    added,
                    removed,
                    gaps,
                } => {
                    if !connected(doc, *parent) {
                        continue;
                    }
                    // `:first-child` and friends depend on the siblings, so the parent's whole
                    // subtree is restyled (design table: "STYLE_SUBTREE + BOX_TREE").
                    // A new one that does display is found by the restyle.
                    let hidden = |n: NodeId| draws_nothing(doc, styles, n);
                    let mut moved = added.iter().chain(removed);
                    let boxes = match hidden(*parent) || moved.all(|&n| hidden(n)) {
                        true => 0,
                        false => BOX_TREE,
                    };
                    self.mark(doc, *parent, STYLE_SUBTREE | boxes);
                    let root = self.root(*parent);
                    root.add_children(added, removed, gaps);
                    root.form |= form();
                    self.sheets |= is_sheet_source(doc, *parent);
                    for &n in added.iter().chain(removed) {
                        self.note_sources(doc, n, &mut seen);
                    }
                }
                // Only what is painted over the boxes: the caret, the selection, the highlights.
                Mutation::Editing { .. } => {
                    self.edited = true;
                    self.redraw();
                }
                Mutation::Canvas { node } => {
                    self.canvases.insert(*node);
                }
                // An element outside the tree gets its style when it is inserted.
                Mutation::Motion { node } => {
                    if connected(doc, *node) {
                        self.restyle_element(doc, *node);
                    }
                }
                // The sheets are collected again and compared with those from before.
                Mutation::Sheets { .. } => self.sheets = true,
                // The SMIL clock moved: animated attributes can change the style of every SVG
                // element (and what inherits from it), and the drawings of inline `<svg>`.
                Mutation::Smil { .. } => self.restyle_all(),
                // `Mutation` is non_exhaustive: an unknown kind is treated as "anything changed".
                _ => self.everything(),
            }
        }
    }
}

/// Attributes that only reach rendering through selectors and the `style` attribute: a change
/// that restyles to the same styles needs no layout, unless generated content reads the
/// attribute through `attr()` (see [`DirtySet::absorb`]). Not `lang`: layout reads it directly
/// (`text-transform: uppercase` drops the Greek tonos).
fn style_only_attribute(name: &str) -> bool {
    matches!(name, "class" | "id" | "style" | "title") || name.starts_with("data-")
}

/// Whether `node` is a comment, or an element that the layout does not read (as it does the options
/// of a `<select>`) and that had no box in the last rendering update.
fn draws_nothing(doc: &Document, styles: &lode_css::StyledDocument, node: NodeId) -> bool {
    match doc.get(node).map(|n| n.data()) {
        Some(NodeData::Comment(_)) => true,
        Some(NodeData::Element(e)) => {
            e.namespace == lode_dom::Namespace::Html
                && matches!(
                    &*e.name,
                    "script" | "style" | "link" | "meta" | "title" | "base" | "template"
                )
                && (styles.get(node)).is_none_or(|s| s.display == lode_css::Display::None)
        }
        _ => false,
    }
}

/// Whether `node` is in the document tree (its ancestors reach the document node).
fn connected(doc: &Document, node: NodeId) -> bool {
    let mut cur = node;
    loop {
        match doc.get(cur) {
            None => return false,
            Some(n) => match n.parent() {
                Some(p) => cur = p,
                None => return cur == doc.root(),
            },
        }
    }
}

fn is_sheet_source(doc: &Document, node: NodeId) -> bool {
    doc.get(node).is_some()
        && (doc.is_element(node, "style")
            || doc.is_element(node, "link")
            || doc.is_element(node, "base"))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn page() -> (Document, NodeId, NodeId, NodeId, NodeId) {
        let mut d = Document::new();
        let html = d.create_element("html", vec![]);
        let body = d.create_element("body", vec![]);
        let div = d.create_element("div", vec![]);
        let p = d.create_element("p", vec![]);
        d.append_child(d.root(), html).unwrap();
        d.append_child(html, body).unwrap();
        d.append_child(body, div).unwrap();
        d.append_child(div, p).unwrap();
        d.enable_mutation_log();
        (d, html, body, div, p)
    }

    fn dirty(d: &mut Document) -> DirtySet {
        let mut s = DirtySet::default();
        let batch = d.take_mutations();
        s.absorb(d, &lode_css::StyledDocument::default(), &batch);
        s
    }

    #[test]
    fn style_attribute_is_self_other_attributes_are_subtree() {
        let (mut d, html, body, div, p) = page();
        d.set_attribute(div, "style", "color: red");
        let s = dirty(&mut d);
        assert_eq!(s.bits(div), STYLE_SELF);
        assert_eq!(s.bits(p), 0);
        for a in [html, body] {
            assert_eq!(s.bits(a), STYLE_DESCENDANT, "ancestors know");
        }
        assert!(s.needs_restyle() && !s.is_clean());

        d.set_attribute(p, "class", "x");
        let s = dirty(&mut d);
        assert_eq!(s.bits(p), STYLE_SUBTREE);
        assert_eq!(s.bits(div), STYLE_DESCENDANT);
    }

    #[test]
    fn text_marks_layout_only_and_remembers_the_node() {
        let (mut d, _, body, div, _) = page();
        let t = d.create_text("a");
        d.append_child(div, t).unwrap();
        d.take_mutations();
        d.set_text(t, "b");
        let mut s = dirty(&mut d);
        assert_eq!(s.bits(div), LAYOUT_SELF);
        assert_eq!(s.bits(body), LAYOUT_DESCENDANT);
        assert!(
            !s.needs_restyle(),
            "text alone needs layout, not the cascade"
        );
        assert!(!s.is_clean());
        assert_eq!(s.take_text(), HashSet::from([t.index() as u32]));
        s.clear();
        assert!(s.is_clean());
        assert_eq!(s.bits(div), 0);
    }

    #[test]
    fn children_mark_the_parent_subtree_and_box_tree() {
        let (mut d, _, _, div, p) = page();
        let n = d.create_element("span", vec![]);
        d.append_child(div, n).unwrap();
        d.detach(p);
        let s = dirty(&mut d);
        assert_eq!(
            s.bits(div) & (STYLE_SUBTREE | BOX_TREE),
            STYLE_SUBTREE | BOX_TREE
        );
        assert!(s.needs_restyle());
    }

    #[test]
    fn style_and_link_changes_dirty_everything() {
        let (mut d, _, body, ..) = page();
        let style = d.create_element("style", vec![]);
        d.append_child(body, style).unwrap();
        assert!(dirty(&mut d).sheets_dirty(), "inserting a <style>");
        let t = d.create_text("p{}");
        d.append_child(style, t).unwrap();
        assert!(dirty(&mut d).sheets_dirty(), "children of <style>");
        d.set_text(t, "div{}");
        assert!(dirty(&mut d).sheets_dirty(), "text of <style>");
        let wrap = d.create_element("div", vec![]);
        d.append_child(wrap, style).unwrap();
        d.append_child(body, wrap).unwrap();
        d.take_mutations();
        d.detach(wrap);
        assert!(
            dirty(&mut d).sheets_dirty(),
            "removing a subtree with a <style>"
        );
        let link = d.create_element("link", vec![]);
        d.append_child(body, link).unwrap();
        d.take_mutations();
        d.set_attribute(link, "href", "a.css");
        assert!(dirty(&mut d).sheets_dirty(), "<link> attribute");
    }

    #[test]
    fn overflow_is_everything() {
        let (mut d, _, _, _, p) = page();
        for i in 0..=d.mutation_log_cap() {
            d.set_attribute(p, "data-i", i.to_string());
        }
        let s = dirty(&mut d);
        assert!(!s.sheets_dirty(), "one attribute, however often");
        let nodes: Vec<_> = (0..400).map(|_| d.create_element("i", vec![])).collect();
        for i in 0..=2 * lode_dom::MAX_LOG_CAPS * d.mutation_log_cap() {
            d.set_attribute(nodes[i % 400], &format!("data-{}", i / 400), "");
        }
        let s = dirty(&mut d);
        assert!(s.needs_restyle() && s.sheets_dirty());
    }

    #[test]
    fn detached_and_comment_mutations_are_ignored() {
        let (mut d, _, _, div, p) = page();
        let c = d.create_comment("x");
        d.append_child(div, c).unwrap();
        d.detach(p);
        d.take_mutations();
        d.set_attribute(p, "class", "x"); // detached
        let t = d.create_text("a");
        d.append_child(p, t).unwrap(); // detached parent
        d.set_text(t, "b");
        d.set_text(c, "y"); // comment
        let s = dirty(&mut d);
        assert!(s.is_clean());
    }
}
