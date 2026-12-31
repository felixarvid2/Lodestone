//! When something at a node or below it last changed: what a layout made of a part of the
//! document holds as long as that part is as it was, and whether it is takes one look here
//! instead of a walk.
//!
//! Time is counted in *epochs*. A change stamps the node and everything above it in the flat tree
//! with the running epoch; who keeps something made of the document starts a new one afterwards
//! ([`Document::start_epoch`]) and asks later what has a stamp since. A stamp that is of the
//! running epoch already is on everything above too, so that many changes in one place cost no
//! more than one.
//!
//! Changes of the document stamp by themselves. Who changes something else that is made of an
//! element, as its style, calls [`Document::touch`].

use std::sync::atomic::{AtomicU32, AtomicU64, Ordering::Relaxed};

use crate::{Document, Mutation, NodeData, NodeId, States};

/// How many nodes of a shadow tree are looked at for its slots when that was done in the same epoch
/// before.
const MAX_SLOT_WALK: usize = 256;

/// The stamps of a document. A copy of a document is another one: what is kept of one says
/// nothing about the other.
#[derive(Debug)]
pub(crate) struct Stamps {
    id: u64,
    now: AtomicU32,
    /// By node slot. That of a shadow root is of the last epoch in which all its slots were
    /// stamped.
    at: Vec<AtomicU32>,
    /// The last epoch in which something changed that is not told by node.
    all: AtomicU32,
}

fn fresh_id() -> u64 {
    static NEXT: AtomicU64 = AtomicU64::new(1);
    NEXT.fetch_add(1, Relaxed)
}

impl Default for Stamps {
    fn default() -> Self {
        Stamps {
            id: fresh_id(),
            now: AtomicU32::new(1),
            // The document.
            at: vec![AtomicU32::new(0)],
            all: AtomicU32::new(0),
        }
    }
}

impl Clone for Stamps {
    fn clone(&self) -> Self {
        Stamps {
            at: self.at.iter().map(|_| AtomicU32::new(0)).collect(),
            ..Self::default()
        }
    }
}

impl Stamps {
    /// Counts the slot of a new node.
    pub(crate) fn grow(&mut self) {
        self.at.push(AtomicU32::new(0));
    }

    /// Stamps the slot of `node`: whether it has that stamp already.
    fn stamp(&self, node: NodeId) -> bool {
        let now = self.now.load(Relaxed);
        let slot = self.at.get(node.index());
        slot.is_some_and(|t| t.swap(now, Relaxed) == now)
    }
}

/// The start of an epoch of one document.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Epoch {
    document: u64,
    at: u32,
}

impl Document {
    /// Starts a new epoch, for [`Document::changed_since`].
    pub fn start_epoch(&self) -> Epoch {
        let s = &self.stamps;
        // Past the last one everything counts as changed, for good.
        let next = s.now.load(Relaxed).saturating_add(1);
        s.now.store(next, Relaxed);
        Epoch {
            document: s.id,
            at: next,
        }
    }

    /// Whether `since` is of this document, and nothing changed since that is not told by node.
    pub fn tells_changes(&self, since: Epoch) -> bool {
        let s = &self.stamps;
        since.document == s.id && s.all.load(Relaxed) < since.at && since.at != u32::MAX
    }

    /// Whether `node` or something below it in the flat tree changed since `since`, or everything
    /// did.
    pub fn changed_since(&self, node: NodeId, since: Epoch) -> bool {
        !self.tells_changes(since)
            || self
                .stamps
                .at
                .get(node.index())
                .is_none_or(|t| t.load(Relaxed) >= since.at)
    }

    /// Stamps `node` and what is above it as changed.
    pub fn touch(&self, node: NodeId) {
        let mut cur = Some(node);
        while let Some(n) = cur {
            if matches!(self.get(n).map(|n| n.data()), Some(NodeData::ShadowRoot(_))) {
                cur = self.get(n).and_then(|n| n.parent());
                continue;
            }
            if self.stamps.stamp(n) {
                return;
            }
            // Finding the slot of a node can take a look at all its siblings: not again when it
            // has the stamp in any case.
            let parent = self.get(n).and_then(|n| n.parent());
            if let Some(root) = parent.and_then(|p| self.shadow_root(p))
                && self.slots_are_stamped(root)
            {
                return;
            }
            cur = self.flat_parent(n);
        }
    }

    fn slots_are_stamped(&self, root: NodeId) -> bool {
        let slot = self.stamps.at.get(root.index());
        slot.is_some_and(|t| t.load(Relaxed) == self.stamps.now.load(Relaxed))
    }

    /// Stamps every slot of the shadow tree `root`: each can have other nodes now. `same`: the
    /// slots are those of before.
    pub(crate) fn touch_slots(&self, root: NodeId, same: bool) {
        if same && self.slots_are_stamped(root) {
            return;
        }
        // A page that puts slots into a big tree one by one makes no walk of the tree for each.
        let mut nodes = self.tree_descendants(root);
        let some = match self.stamps.stamp(root) {
            true => MAX_SLOT_WALK,
            false => usize::MAX,
        };
        for slot in nodes.by_ref().take(some) {
            if self.is_element(slot, "slot") {
                self.touch(slot);
            }
        }
        if nodes.next().is_some() {
            self.touch_all();
        }
    }

    /// Stamps everything as changed.
    pub fn touch_all(&self) {
        let s = &self.stamps;
        s.all.store(s.now.load(Relaxed), Relaxed);
    }

    /// Stamps what the change `m` is about.
    pub(crate) fn note_change(&self, m: &Mutation) {
        match m {
            // It decides how the text below is written in capitals.
            Mutation::Attribute { name, .. } if name == "lang" || name == "xml:lang" => {
                self.touch_all();
            }
            // The controls in it are disabled too.
            Mutation::Attribute { node, name }
                if name == "disabled" && self.is_element(*node, "fieldset") =>
            {
                self.touch_all();
            }
            // The others change styles only.
            Mutation::State { what, .. } if !what.contains(States::OTHER) => {}
            Mutation::Attribute { node, .. }
            | Mutation::Text { node }
            | Mutation::State { node, .. }
            | Mutation::Canvas { node } => self.touch(*node),
            Mutation::Children { parent, added, .. } => self.note_children(*parent, added),
            Mutation::TopLayer { .. } => self.touch_all(),
            // They change styles, or only what is painted over the boxes.
            Mutation::Editing { .. }
            | Mutation::DesignMode { .. }
            | Mutation::Fonts { .. }
            | Mutation::Sheets { .. }
            | Mutation::Motion { .. } => {}
            // An animated attribute can change any element's geometry or painting.
            Mutation::Smil { .. } => self.touch_all(),
        }
    }

    /// Stamps that `parent` has other children, of which `added` are new there: what is in them has
    /// other elements around it than before.
    pub(crate) fn note_children(&self, parent: NodeId, added: &[NodeId]) {
        self.touch(parent);
        // Which controls in it are disabled comes down to its first legend.
        let fieldset = self.is_element(parent, "fieldset");
        if fieldset && (self.element(parent)).is_some_and(|e| e.attr("disabled").is_some()) {
            self.touch_all();
        }
        // With the shadow trees: a node with a stamp must be below others that have it, also in a
        // slot.
        let mut trees = Vec::new();
        for &n in added.iter().filter(|&&n| self.get(n).is_some()) {
            self.stamps.stamp(n);
            if self.first_dom_child(n).is_some() || self.shadow_root(n).is_some() {
                trees.push(n);
            }
        }
        while let Some(top) = trees.pop() {
            for n in std::iter::once(top).chain(self.tree_descendants(top)) {
                self.stamps.stamp(n);
                trees.extend(self.shadow_root(n));
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_change_is_seen_at_the_node_and_above_it() {
        let mut doc = Document::new();
        let root = doc.root();
        let [a, b, c] = ["a", "b", "c"].map(|n| doc.create_element(n, vec![]));
        doc.append_child(root, a).unwrap();
        doc.append_child(a, b).unwrap();
        doc.append_child(a, c).unwrap();
        let text = doc.create_text("x");
        doc.append_child(b, text).unwrap();
        let since = doc.start_epoch();
        let changed =
            |doc: &Document, since| [root, a, b, c, text].map(|n| doc.changed_since(n, since));
        assert_eq!(changed(&doc, since), [false; 5]);
        assert!(doc.set_text(text, "y"));
        assert_eq!(changed(&doc, since), [true, true, true, false, true]);
        let later = doc.start_epoch();
        assert_eq!(changed(&doc, later), [false; 5]);
        assert_eq!(changed(&doc, since), [true, true, true, false, true]);
        doc.set_attribute(c, "class", "k");
        assert_eq!(changed(&doc, later), [true, true, false, true, false]);
        // The attribute reaches the text of everything below.
        let later = doc.start_epoch();
        doc.set_attribute(c, "lang", "el");
        assert_eq!(changed(&doc, later), [true; 5]);
        // A copy tells nothing of the changes of the other.
        let copy = doc.clone();
        assert_eq!(changed(&copy, doc.start_epoch()), [true; 5]);
        // What moves has others around it.
        let later = doc.start_epoch();
        doc.append_child(c, b).unwrap();
        assert_eq!(changed(&doc, later), [true; 5]);
    }

    #[test]
    fn what_moves_to_another_slot_is_seen_at_both() {
        let mut doc = Document::new();
        let root = doc.root();
        let host = doc.create_element("div", vec![]);
        doc.append_child(root, host).unwrap();
        let shadow = doc.attach_shadow(host, Default::default()).unwrap();
        let slots = ["one", "two"].map(|name| {
            let around = doc.create_element("p", vec![]);
            doc.append_child(shadow, around).unwrap();
            let slot = doc.create_element("slot", vec![]);
            doc.set_attribute(slot, "name", name);
            doc.append_child(around, slot).unwrap();
            slot
        });
        let light = doc.create_element("b", vec![]);
        doc.set_attribute(light, "slot", "one");
        doc.append_child(host, light).unwrap();
        assert_eq!(doc.flat_parent(light), Some(slots[0]));
        let since = doc.start_epoch();
        doc.set_attribute(light, "slot", "two");
        assert_eq!(doc.flat_parent(light), Some(slots[1]));
        assert!(slots.iter().all(|&s| doc.changed_since(s, since)));
        let since = doc.start_epoch();
        doc.detach(light);
        assert!(doc.changed_since(slots[1], since));
        // What is directly in the shadow tree is of the host.
        let plain = doc.create_element("i", vec![]);
        doc.append_child(shadow, plain).unwrap();
        let since = doc.start_epoch();
        doc.set_attribute(plain, "class", "k");
        assert!(doc.changed_since(host, since));
        assert!(!doc.changed_since(slots[1], since));
        // A move, and then a change of what is in a slot.
        doc.append_child(host, light).unwrap();
        let since = doc.start_epoch();
        let to = doc.create_element("div", vec![]);
        doc.append_child(root, to).unwrap();
        doc.append_child(to, host).unwrap();
        doc.touch(light);
        assert!(doc.changed_since(slots[1], since));
    }
}
