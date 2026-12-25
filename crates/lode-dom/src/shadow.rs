//! Shadow trees and the flat tree (DOM §4.2.2 and §4.8, CSS Scoping 1).
//!
//! A shadow root is a node of its own, [`NodeData::ShadowRoot`], kept as the *first child* of its
//! host, the way template contents are kept in their `template` element. Walks over the whole
//! arena tree (collection, connectedness, image and frame discovery, `:hover` chains) therefore
//! reach shadow trees without knowing about them, and `ancestors` are the shadow-including
//! ancestors. Whatever shows the DOM to a page must hide the link: a shadow root is no child of
//! its host, and its parent is null ([`NodeData::is_tree_root`]).
//!
//! Style inheritance and layout read the *flat tree* instead: a host has the children of its
//! shadow root, a `slot` of a shadow tree has the nodes assigned to it (its own children when
//! there are none), and children of a host that no slot takes are not rendered at all. See
//! [`Document::flat_children`] and [`Document::flat_parent`]. In a document without shadow roots
//! both are the ordinary links and cost one test.
//!
//! Slot assignment is computed per shadow tree when somebody asks and forgotten when a mutation
//! can have changed it, so building a host child by child stays linear.

use std::collections::HashMap;
use std::sync::{Arc, OnceLock};

use super::{Children, Document, Mutation, NodeData, NodeId};

/// How a shadow root was attached (`ShadowRootInit`).
#[derive(Copy, Clone, Debug, Default, PartialEq, Eq)]
pub struct ShadowInit {
    /// `mode: "open"`: the host's `shadowRoot` returns it.
    pub open: bool,
    pub delegates_focus: bool,
    /// `slotAssignment: "manual"`: only `slot.assign()` fills slots.
    pub manual_slots: bool,
    pub clonable: bool,
    pub serializable: bool,
    /// The HTML parser made it from a `<template shadowrootmode>`: one `attachShadow` with the
    /// same mode may take it over.
    pub declarative: bool,
}

/// Which nodes fill which slots of one shadow tree.
#[derive(Clone, Debug, Default)]
struct Assignment {
    nodes: crate::NodeMap<Vec<NodeId>>,
    slot: crate::NodeMap<NodeId>,
}

#[derive(Clone, Debug, Default)]
struct Tree {
    assignment: OnceLock<Assignment>,
    /// What `slot.assign()` named, per slot (manual assignment only).
    manual: crate::NodeMap<Vec<NodeId>>,
    /// The non-empty assignments the last `slotchange` events told about.
    told: crate::NodeMap<Vec<NodeId>>,
    /// The assignment may differ from `told`.
    stale: bool,
    /// The constructed sheets of `adoptedStyleSheets`, by their number in [`Trees::sheets`].
    adopted: Vec<u32>,
}

/// The side data of every shadow root of a document, by root, and the text of the constructed
/// sheets they adopt. Components of one kind share a sheet: it is kept once.
#[derive(Clone, Debug, Default)]
pub(super) struct Trees(crate::NodeMap<Tree>, HashMap<u32, Arc<str>>);

/// Hosts in the shadow trees of hosts that delegated focus follows.
const MAX_DELEGATES: usize = 16;
/// Most constructed sheets that shadow roots of one document can adopt.
pub const MAX_SHADOW_SHEETS: usize = 4096;
/// Most bytes of text those sheets hold together.
pub const MAX_SHADOW_SHEET_BYTES: usize = 16 << 20;

/// Elements that can have a shadow root besides autonomous custom elements (DOM §4.9).
const HOSTS: [&str; 18] = [
    "article",
    "aside",
    "blockquote",
    "body",
    "div",
    "footer",
    "h1",
    "h2",
    "h3",
    "h4",
    "h5",
    "h6",
    "header",
    "main",
    "nav",
    "p",
    "section",
    "span",
];

impl NodeData {
    /// Whether the node starts a tree of its own: a shadow root or template contents. Its link
    /// to the node above is internal and must not be shown to a page.
    #[inline]
    pub fn is_tree_root(&self) -> bool {
        matches!(self, NodeData::TemplateContents | NodeData::ShadowRoot(_))
    }
}

impl Document {
    /// Whether any node of the document is (or was) in a shadow tree. False makes the flat tree
    /// the ordinary tree.
    #[inline]
    pub fn has_shadow_roots(&self) -> bool {
        !self.shadows.0.is_empty()
    }

    /// Whether `attachShadow` accepts the element `id`.
    pub fn can_host_shadow(&self, id: NodeId) -> bool {
        self.is_html_element(id)
            && self
                .element(id)
                .is_some_and(|e| e.name.contains('-') || HOSTS.contains(&e.name.as_str()))
    }

    /// Gives `host` a shadow root and returns it. `None` when the element cannot have one or has
    /// one already.
    pub fn attach_shadow(&mut self, host: NodeId, init: ShadowInit) -> Option<NodeId> {
        if !self.can_host_shadow(host) || self.shadow_root(host).is_some() {
            return None;
        }
        let root = self.create_shadow_root(init);
        let first = self.node(host).first_child();
        self.insert_before(host, root, first).ok()?;
        Some(root)
    }

    /// A shadow root without a host, for copying a subtree: the caller makes it the first child
    /// of its host.
    pub fn create_shadow_root(&mut self, init: ShadowInit) -> NodeId {
        let root = self.push(NodeData::ShadowRoot(init));
        self.shadows.0.insert(root, Tree::default());
        root
    }

    /// DOM "retarget": `a`, or the host of the outermost shadow tree around it that does not
    /// hold `against` too. What a listener on `against` sees of an event at `a`.
    pub fn retarget(&self, a: NodeId, against: Option<NodeId>) -> NodeId {
        let mut a = a;
        while let Some(root) = self.containing_shadow_root(a) {
            if against.is_some_and(|b| self.is_inclusive_ancestor(root, b)) {
                break;
            }
            match self.node(root).parent() {
                Some(host) => a = host,
                None => break,
            }
        }
        a
    }

    /// Changes how the shadow root `root` counts as attached.
    pub fn set_shadow_init(&mut self, root: NodeId, init: ShadowInit) {
        if let Some(NodeData::ShadowRoot(old)) = self.get_mut(root).map(|n| &mut n.data) {
            *old = init;
        }
    }

    /// The shadow root of the element `host`.
    #[inline]
    pub fn shadow_root(&self, host: NodeId) -> Option<NodeId> {
        if !self.has_shadow_roots() {
            return None;
        }
        let first = self.get(host)?.first_child()?;
        matches!(self.data(first), NodeData::ShadowRoot(_)).then_some(first)
    }

    pub fn shadow_init(&self, root: NodeId) -> Option<ShadowInit> {
        match &self.get(root)?.data {
            NodeData::ShadowRoot(init) => Some(*init),
            _ => None,
        }
    }

    /// The shadow root whose tree holds `id` (`id` itself when it is one).
    pub fn containing_shadow_root(&self, id: NodeId) -> Option<NodeId> {
        if !self.has_shadow_roots() {
            return None;
        }
        let mut cur = Some(id);
        while let Some(n) = cur {
            match &self.get(n)?.data {
                NodeData::ShadowRoot(_) => return Some(n),
                NodeData::TemplateContents => return None,
                _ => cur = self.node(n).parent(),
            }
        }
        None
    }

    /// The root of the tree that holds `id`: a shadow root, template contents, the document, or
    /// the top of a detached subtree.
    pub fn tree_root(&self, id: NodeId) -> NodeId {
        let mut cur = id;
        while !self.data(cur).is_tree_root() {
            match self.node(cur).parent() {
                Some(p) => cur = p,
                None => break,
            }
        }
        cur
    }

    /// The parent a page sees: `None` for a shadow root and template contents.
    pub fn dom_parent(&self, id: NodeId) -> Option<NodeId> {
        let n = self.get(id)?;
        if n.data.is_tree_root() {
            return None;
        }
        n.parent()
    }

    /// The first child a page sees, past a shadow root or template contents.
    pub fn first_dom_child(&self, id: NodeId) -> Option<NodeId> {
        let first = self.get(id)?.first_child()?;
        if self.data(first).is_tree_root() {
            self.node(first).next_sibling()
        } else {
            Some(first)
        }
    }

    /// `id` and its descendants in the same tree: shadow trees and template contents below it
    /// are left out.
    pub fn tree_descendants(&self, id: NodeId) -> impl Iterator<Item = NodeId> + '_ {
        let mut next = Some(id);
        std::iter::from_fn(move || {
            let cur = next?;
            next = self.first_dom_child(cur).or_else(|| {
                let mut at = cur;
                while at != id {
                    let n = self.node(at);
                    if let Some(s) = n.next_sibling() {
                        return Some(s);
                    }
                    at = n.parent()?;
                }
                None
            });
            Some(cur)
        })
    }

    // ---- slots ----

    fn is_shadow_slot(&self, id: NodeId) -> Option<NodeId> {
        if self.is_html_element(id) && self.is_element(id, "slot") {
            self.containing_shadow_root(id)
        } else {
            None
        }
    }

    fn is_slottable(&self, id: NodeId) -> bool {
        matches!(
            self.get(id).map(|n| &n.data),
            Some(NodeData::Element(_) | NodeData::Text(_))
        )
    }

    fn assignment(&self, root: NodeId) -> Option<&Assignment> {
        let tree = self.shadows.0.get(&root)?;
        let host = self.get(root)?.parent()?;
        Some(tree.assignment.get_or_init(|| {
            let mut out = Assignment::default();
            let slots = self
                .tree_descendants(root)
                .filter(|&n| self.is_html_element(n) && self.is_element(n, "slot"));
            if self.shadow_init(root).is_some_and(|i| i.manual_slots) {
                for slot in slots {
                    let list: Vec<_> = tree
                        .manual
                        .get(&slot)
                        .into_iter()
                        .flatten()
                        .copied()
                        .filter(|&n| {
                            self.is_slottable(n)
                                && self.node(n).parent() == Some(host)
                                && !out.slot.contains_key(&n)
                        })
                        .collect();
                    for &n in &list {
                        out.slot.insert(n, slot);
                    }
                    if !list.is_empty() {
                        out.nodes.insert(slot, list);
                    }
                }
                return out;
            }
            // The first slot of a name in tree order takes it.
            let mut named: HashMap<&str, NodeId> = HashMap::new();
            for slot in slots {
                let name = self
                    .element(slot)
                    .and_then(|e| e.attr("name"))
                    .unwrap_or("");
                named.entry(name).or_insert(slot);
            }
            for n in self.children(host) {
                let name = match self.data(n) {
                    NodeData::Element(e) => e.attr("slot").unwrap_or(""),
                    NodeData::Text(_) => "",
                    _ => continue,
                };
                if let Some(&slot) = named.get(name) {
                    out.slot.insert(n, slot);
                    out.nodes.entry(slot).or_default().push(n);
                }
            }
            out
        }))
    }

    /// The slot that `id`, a child of a shadow host, is assigned to.
    pub fn assigned_slot(&self, id: NodeId) -> Option<NodeId> {
        let root = self.shadow_root(self.get(id)?.parent()?)?;
        self.assignment(root)?.slot.get(&id).copied()
    }

    /// The nodes assigned to `slot`, in tree order. Empty for one that shows its own children.
    pub fn assigned_nodes(&self, slot: NodeId) -> &[NodeId] {
        if !self.has_shadow_roots() {
            return &[];
        }
        self.is_shadow_slot(slot)
            .and_then(|root| self.assignment(root)?.nodes.get(&slot))
            .map_or(&[], Vec::as_slice)
    }

    /// `slot.assign(nodes)`: only used by a shadow root with manual slot assignment.
    pub fn assign_slot(&mut self, slot: NodeId, nodes: Vec<NodeId>) {
        let Some(root) = self.is_shadow_slot(slot) else {
            return;
        };
        let manual = self.shadow_init(root).is_some_and(|i| i.manual_slots);
        if let Some(tree) = self.shadows.0.get_mut(&root) {
            // A node is in one slot: the last call wins.
            for list in tree.manual.values_mut() {
                list.retain(|n| !nodes.contains(n));
            }
            tree.manual.insert(slot, nodes);
            if manual {
                self.slots_changed(root, true);
            }
        }
    }

    /// Forgets the assignment of the tree `root`. `redraw` logs a change of the whole host, for
    /// a change that is not itself a change of the host's or the tree's children.
    fn slots_changed(&mut self, root: NodeId, redraw: bool) {
        let Some(tree) = self.shadows.0.get_mut(&root) else {
            return;
        };
        tree.assignment = OnceLock::new();
        tree.stale = true;
        self.touch_slots(root, !redraw);
        if redraw && let Some(host) = self.get(root).and_then(|n| n.parent()) {
            self.log_only(Mutation::Children {
                parent: host,
                added: vec![],
                removed: vec![],
                gaps: vec![],
            });
        }
    }

    /// Called for every recorded mutation.
    pub(super) fn shadow_change(&mut self, m: &Mutation) {
        if !self.has_shadow_roots() {
            return;
        }
        match m {
            Mutation::Children {
                parent,
                added,
                removed,
                ..
            } => {
                if let Some(root) = self.shadow_root(*parent) {
                    self.slots_changed(root, false);
                }
                if let Some(root) = self.containing_shadow_root(*parent) {
                    let slots = added.iter().chain(removed).any(|&n| {
                        self.get(n).is_some()
                            && self.tree_descendants(n).any(|d| self.is_element(d, "slot"))
                    });
                    if slots {
                        self.slots_changed(root, true);
                    }
                }
            }
            Mutation::Attribute { node, name } if name == "slot" => {
                if let Some(root) = self
                    .get(*node)
                    .and_then(|n| n.parent())
                    .and_then(|p| self.shadow_root(p))
                {
                    self.slots_changed(root, true);
                }
            }
            Mutation::Attribute { node, name } if name == "name" => {
                if let Some(root) = self.is_shadow_slot(*node) {
                    self.slots_changed(root, true);
                }
            }
            _ => {}
        }
    }

    /// Whether [`Document::take_slot_changes`] can have something to return.
    pub fn slot_changes_pending(&self) -> bool {
        self.shadows.0.values().any(|t| t.stale)
    }

    /// The slots whose assigned nodes changed since the last call: each gets a `slotchange`
    /// event. In the order of their trees' roots, then in tree order.
    pub fn take_slot_changes(&mut self) -> Vec<NodeId> {
        let mut stale: Vec<NodeId> = self
            .shadows
            .0
            .iter()
            .filter(|(_, t)| t.stale)
            .map(|(r, _)| *r)
            .collect();
        stale.sort_unstable();
        let mut out = Vec::new();
        for root in stale {
            let now = self
                .assignment(root)
                .map(|a| a.nodes.clone())
                .unwrap_or_default();
            let slots: Vec<NodeId> = self
                .tree_descendants(root)
                .filter(|&n| self.is_element(n, "slot"))
                .collect();
            let Some(tree) = self.shadows.0.get_mut(&root) else {
                continue;
            };
            tree.stale = false;
            let told = std::mem::replace(&mut tree.told, now);
            // Slots that left the tree come last.
            let mut gone: Vec<NodeId> = told
                .keys()
                .filter(|s| !slots.contains(s))
                .copied()
                .collect();
            gone.sort_unstable();
            out.extend(
                slots
                    .into_iter()
                    .chain(gone)
                    .filter(|s| told.get(s) != tree.told.get(s)),
            );
        }
        out.retain(|&s| self.get(s).is_some());
        out
    }

    // ---- the flat tree ----

    /// The children of `id` in the flat tree.
    #[inline]
    pub fn flat_children(&self, id: NodeId) -> FlatChildren<'_> {
        if self.has_shadow_roots() {
            if let Some(root) = self.shadow_root(id) {
                return FlatChildren::Tree(self.children(root));
            }
            let assigned = self.assigned_nodes(id);
            if !assigned.is_empty() {
                return FlatChildren::Assigned(assigned.iter());
            }
        }
        FlatChildren::Tree(self.children(id))
    }

    /// The parent of `id` in the flat tree. `None` for a node that is not rendered: a child of a
    /// host that no slot takes, or the fallback of a slot that has assigned nodes.
    #[inline]
    pub fn flat_parent(&self, id: NodeId) -> Option<NodeId> {
        let parent = self.get(id)?.parent()?;
        if !self.has_shadow_roots() {
            return Some(parent);
        }
        if matches!(self.data(parent), NodeData::ShadowRoot(_)) {
            return self.node(parent).parent();
        }
        if self.shadow_root(parent).is_some() {
            return self.assigned_slot(id);
        }
        if !self.assigned_nodes(parent).is_empty() {
            return None;
        }
        Some(parent)
    }

    /// The ancestors of `id` in the flat tree, nearest first.
    pub fn flat_ancestors(&self, id: NodeId) -> impl Iterator<Item = NodeId> + '_ {
        std::iter::successors(self.flat_parent(id), |&n| self.flat_parent(n))
    }

    /// Whether `ancestor` is `node` or above it in the flat tree.
    pub fn is_flat_inclusive_ancestor(&self, ancestor: NodeId, node: NodeId) -> bool {
        if !self.has_shadow_roots() {
            return self.is_inclusive_ancestor(ancestor, node);
        }
        ancestor == node || self.flat_ancestors(node).any(|n| n == ancestor)
    }

    /// The node after `id` among its parent's children in the flat tree.
    pub fn flat_next_sibling(&self, id: NodeId) -> Option<NodeId> {
        self.flat_neighbour(id, true)
    }

    /// The node before `id` among its parent's children in the flat tree.
    pub fn flat_prev_sibling(&self, id: NodeId) -> Option<NodeId> {
        self.flat_neighbour(id, false)
    }

    fn flat_neighbour(&self, id: NodeId, after: bool) -> Option<NodeId> {
        let n = self.get(id)?;
        if self.has_shadow_roots()
            && let Some(slot) = self.assigned_slot(id)
        {
            let list = self.assigned_nodes(slot);
            let i = list.iter().position(|&x| x == id)?;
            return if after {
                list.get(i + 1).copied()
            } else {
                i.checked_sub(1).map(|i| list[i])
            };
        }
        if after {
            n.next_sibling()
        } else {
            n.prev_sibling()
        }
    }

    /// `id` and everything below it in the flat tree, in order.
    pub fn flat_descendants(&self, id: NodeId) -> FlatDescendants<'_> {
        FlatDescendants {
            doc: self,
            stack: vec![id],
        }
    }

    // ---- focus ----

    /// Whether `id` hands the focus on into its shadow tree instead of taking it.
    pub fn delegates_focus(&self, id: NodeId) -> bool {
        self.has_shadow_roots()
            && self
                .shadow_root(id)
                .and_then(|r| self.shadow_init(r))
                .is_some_and(|i| i.delegates_focus)
    }

    /// The element in the shadow tree of the host `id` that takes the focus for it: the one that
    /// has it, else the first one with `autofocus` that can, else the first one that can (HTML
    /// §6.6.4, "get the focus delegate"). `focusable` does not hold for hosts like `id`.
    pub fn focus_delegate(&self, id: NodeId, focusable: &dyn Fn(NodeId) -> bool) -> Option<NodeId> {
        self.focus_delegate_at(id, focusable, 0)
    }

    fn focus_delegate_at(
        &self,
        id: NodeId,
        focusable: &dyn Fn(NodeId) -> bool,
        depth: usize,
    ) -> Option<NodeId> {
        let root = self.shadow_root(id)?;
        if let Some(focus) = self.focus()
            && self.is_inclusive_ancestor(root, focus)
        {
            return Some(focus);
        }
        let area = |n: NodeId| {
            if !self.delegates_focus(n) {
                focusable(n).then_some(n)
            } else if depth < MAX_DELEGATES {
                self.focus_delegate_at(n, focusable, depth + 1)
            } else {
                None
            }
        };
        let auto = |n: &NodeId| {
            self.element(*n)
                .is_some_and(|e| e.attr("autofocus").is_some())
        };
        self.tree_descendants(root)
            .filter(auto)
            .find_map(area)
            .or_else(|| self.tree_descendants(root).find_map(area))
    }

    // ---- sheets ----

    /// The sources of the constructed sheets that the shadow root `root` adopted, in order.
    pub fn shadow_adopted_styles(&self, root: NodeId) -> impl Iterator<Item = &Arc<str>> {
        self.shadow_adopted_sheets(root)
            .iter()
            .filter_map(|n| self.shadows.1.get(n))
    }

    /// The numbers of those sheets.
    pub fn shadow_adopted_sheets(&self, root: NodeId) -> &[u32] {
        self.shadows
            .0
            .get(&root)
            .map_or(&[], |t| t.adopted.as_slice())
    }

    /// The constructed sheets that shadow roots in the document adopted, by number: the text and
    /// each root with the place in its list (the last one, when it has the sheet twice).
    #[allow(clippy::type_complexity)]
    pub fn shadow_sheets_in_use(&self) -> Vec<(&Arc<str>, Vec<(NodeId, usize)>)> {
        let mut uses: std::collections::BTreeMap<u32, Vec<(NodeId, usize)>> = Default::default();
        let mut roots: Vec<NodeId> = self
            .shadows
            .0
            .iter()
            .filter(|(root, t)| {
                !t.adopted.is_empty() && self.is_inclusive_ancestor(self.root(), **root)
            })
            .map(|(&root, _)| root)
            .collect();
        roots.sort_by_key(|r| r.index());
        for root in roots {
            for (i, n) in self.shadow_adopted_sheets(root).iter().enumerate() {
                let uses = uses.entry(*n).or_default();
                match uses.last_mut() {
                    Some(last) if last.0 == root => last.1 = i,
                    _ => uses.push((root, i)),
                }
            }
        }
        uses.into_iter()
            .filter_map(|(n, uses)| Some((self.shadows.1.get(&n)?, uses)))
            .collect()
    }

    pub fn set_shadow_adopted_sheets(&mut self, root: NodeId, sheets: Vec<u32>) {
        if let Some(t) = self.shadows.0.get_mut(&root)
            && t.adopted != sheets
        {
            t.adopted = sheets;
            self.record(Mutation::Sheets { node: root });
        }
    }

    /// Sets the text of the constructed sheet `number`, for every shadow root that adopts it.
    /// False, changing nothing, past the limits.
    pub fn set_shadow_sheet(&mut self, number: u32, text: &str) -> bool {
        let sheets = &mut self.shadows.1;
        let old = sheets.get(&number);
        if old.is_some_and(|t| **t == *text) {
            return true;
        }
        let kept: usize = sheets.values().map(|t| t.len()).sum();
        if (old.is_none() && sheets.len() >= MAX_SHADOW_SHEETS)
            || kept - old.map_or(0, |t| t.len()) + text.len() > MAX_SHADOW_SHEET_BYTES
        {
            return false;
        }
        sheets.insert(number, text.into());
        if self.shadows.0.values().any(|t| t.adopted.contains(&number)) {
            self.record(Mutation::Sheets { node: self.root() });
        }
        true
    }

    pub(super) fn forget_shadow(&mut self, id: NodeId) {
        if self.has_shadow_roots() {
            self.shadows.0.remove(&id);
        }
    }
}

/// Iterator over a node's children in the flat tree.
#[derive(Debug)]
pub enum FlatChildren<'a> {
    Tree(Children<'a>),
    Assigned(std::slice::Iter<'a, NodeId>),
}

impl Iterator for FlatChildren<'_> {
    type Item = NodeId;
    #[inline]
    fn next(&mut self) -> Option<NodeId> {
        match self {
            FlatChildren::Tree(c) => c.next(),
            FlatChildren::Assigned(c) => c.next().copied(),
        }
    }
}

/// Pre-order iterator over a subtree of the flat tree.
#[derive(Debug)]
pub struct FlatDescendants<'a> {
    doc: &'a Document,
    stack: Vec<NodeId>,
}

impl Iterator for FlatDescendants<'_> {
    type Item = NodeId;
    fn next(&mut self) -> Option<NodeId> {
        let cur = self.stack.pop()?;
        let first = self.stack.len();
        self.stack.extend(self.doc.flat_children(cur));
        self.stack[first..].reverse();
        Some(cur)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Attribute;

    fn el(d: &mut Document, parent: NodeId, name: &str, attrs: &[(&str, &str)]) -> NodeId {
        let attrs = attrs.iter().map(|(k, v)| Attribute::new(*k, *v)).collect();
        let n = d.create_element(name, attrs);
        d.append_child(parent, n).unwrap();
        n
    }

    fn open() -> ShadowInit {
        ShadowInit {
            open: true,
            ..Default::default()
        }
    }

    #[test]
    fn slots_make_the_flat_tree() {
        let mut d = Document::new();
        let top = d.root();
        let host = el(&mut d, top, "x-card", &[]);
        let title = el(&mut d, host, "h2", &[("slot", "title")]);
        let body = el(&mut d, host, "p", &[]);
        let lost = el(&mut d, host, "p", &[("slot", "nowhere")]);
        assert!(!d.has_shadow_roots());
        let root = d.attach_shadow(host, open()).unwrap();
        assert_eq!(d.attach_shadow(host, open()), None);
        let head = el(&mut d, root, "header", &[]);
        let named = el(&mut d, head, "slot", &[("name", "title")]);
        let rest = el(&mut d, root, "slot", &[]);
        let fallback = el(&mut d, rest, "i", &[]);

        assert_eq!(d.shadow_root(host), Some(root));
        assert_eq!(d.dom_parent(root), None);
        assert_eq!(d.first_dom_child(host), Some(title));
        assert_eq!(d.flat_children(host).collect::<Vec<_>>(), [head, rest]);
        assert_eq!(d.flat_children(named).collect::<Vec<_>>(), [title]);
        assert_eq!(d.flat_children(rest).collect::<Vec<_>>(), [body]);
        assert_eq!(d.flat_parent(title), Some(named));
        assert_eq!(d.flat_parent(head), Some(host));
        assert_eq!(d.flat_parent(lost), None);
        assert_eq!(d.flat_parent(fallback), None);
        assert_eq!(
            d.flat_descendants(host).collect::<Vec<_>>(),
            [host, head, named, title, rest, body]
        );
        assert_eq!(
            d.tree_descendants(host).collect::<Vec<_>>(),
            [host, title, body, lost]
        );
        // The shadow tree is part of the arena tree: connected, and collected with its host.
        assert!(d.in_chain_of(d.root(), Some(fallback)));
        d.detach(host);
        assert_eq!(d.collect(), 9);
        assert!(!d.has_shadow_roots());
    }

    #[test]
    fn slot_changes_are_told_once() {
        let mut d = Document::new();
        let top = d.root();
        let host = el(&mut d, top, "div", &[]);
        let root = d.attach_shadow(host, open()).unwrap();
        let a = el(&mut d, root, "slot", &[("name", "a")]);
        let b = el(&mut d, root, "slot", &[]);
        assert_eq!(d.take_slot_changes(), []);
        let child = el(&mut d, host, "b", &[]);
        assert_eq!(d.take_slot_changes(), [b]);
        assert_eq!(d.take_slot_changes(), []);
        d.enable_mutation_log();
        d.set_attribute(child, "slot", "a");
        assert_eq!(d.assigned_slot(child), Some(a));
        assert_eq!(d.take_slot_changes(), [a, b]);
        // The host is laid out again although only an attribute changed.
        assert!(d.take_mutations().records.iter().any(|m| {
            matches!(m, Mutation::Children { parent, added, .. } if *parent == host && added.is_empty())
        }));
        // A slot of the same name before the first one takes over.
        let first = d.create_element("slot", vec![Attribute::new("name", "a")]);
        d.insert_before(root, first, Some(a)).unwrap();
        assert_eq!(d.assigned_nodes(first), [child]);
        assert_eq!(d.assigned_nodes(a), []);
        assert_eq!(d.take_slot_changes(), [first, a]);
        d.detach(child);
        assert_eq!(d.take_slot_changes(), [first]);
    }

    #[test]
    fn manual_assignment() {
        let mut d = Document::new();
        let top = d.root();
        let host = el(&mut d, top, "div", &[]);
        let init = ShadowInit {
            manual_slots: true,
            ..open()
        };
        let root = d.attach_shadow(host, init).unwrap();
        let slot = el(&mut d, root, "slot", &[]);
        let other = el(&mut d, root, "slot", &[]);
        let child = el(&mut d, host, "b", &[]);
        assert_eq!(d.flat_parent(child), None);
        d.assign_slot(slot, vec![child]);
        assert_eq!(d.flat_parent(child), Some(slot));
        d.assign_slot(other, vec![child]);
        assert_eq!(d.assigned_nodes(slot), []);
        assert_eq!(d.assigned_slot(child), Some(other));
    }

    #[test]
    fn a_target_is_seen_from_its_own_tree_only() {
        let mut d = Document::new();
        let top = d.root();
        let outer = el(&mut d, top, "x-a", &[]);
        let r1 = d.attach_shadow(outer, open()).unwrap();
        let inner = el(&mut d, r1, "x-b", &[]);
        let r2 = d.attach_shadow(inner, open()).unwrap();
        let leaf = el(&mut d, r2, "i", &[]);
        assert_eq!(d.retarget(leaf, Some(leaf)), leaf);
        assert_eq!(d.retarget(leaf, Some(r2)), leaf);
        assert_eq!(d.retarget(leaf, Some(inner)), inner);
        assert_eq!(d.retarget(leaf, Some(outer)), outer);
        assert_eq!(d.retarget(leaf, None), outer);
        assert_eq!(d.retarget(outer, Some(leaf)), outer);
    }

    #[test]
    fn an_adopted_sheet_is_shared_and_bounded() {
        let mut d = Document::new();
        let top = d.root();
        let a = el(&mut d, top, "x-a", &[]);
        let b = el(&mut d, top, "x-a", &[]);
        let ra = d.attach_shadow(a, open()).unwrap();
        let rb = d.attach_shadow(b, open()).unwrap();
        assert!(d.set_shadow_sheet(1, "b{}"));
        d.set_shadow_adopted_sheets(ra, vec![1]);
        d.set_shadow_adopted_sheets(rb, vec![1]);
        assert!(d.set_shadow_sheet(1, "i{}"));
        for r in [ra, rb] {
            let texts: Vec<_> = d.shadow_adopted_styles(r).map(|t| t.to_string()).collect();
            assert_eq!(texts, ["i{}"]);
        }
        assert!(!d.set_shadow_sheet(2, &" ".repeat(MAX_SHADOW_SHEET_BYTES)));
    }

    #[test]
    fn nothing_goes_before_the_shadow_root() {
        let mut d = Document::new();
        let top = d.root();
        let host = el(&mut d, top, "x-a", &[]);
        let root = d.attach_shadow(host, open()).unwrap();
        let old = el(&mut d, host, "b", &[]);
        let new = d.create_element("i", vec![]);
        d.insert_before(host, new, d.node(host).first_child())
            .unwrap();
        assert_eq!(d.shadow_root(host), Some(root));
        assert_eq!(d.children(host).collect::<Vec<_>>(), [root, new, old]);
        assert!(d.insert_before(top, new, Some(root)).is_err());
    }

    #[test]
    fn only_some_elements_can_host() {
        let mut d = Document::new();
        let top = d.root();
        for (name, ok) in [
            ("span", true),
            ("x-a", true),
            ("input", false),
            ("a", false),
        ] {
            let n = el(&mut d, top, name, &[]);
            assert_eq!(d.attach_shadow(n, open()).is_some(), ok, "{name}");
        }
    }
}
