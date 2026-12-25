//! The wrappers script has changed live as long as their node's tree.
//!
//! A wrapper that nothing refers to dies, and the next access makes a new one: script cannot tell
//! them apart. It can when it left something on the wrapper: a property (`element.data = ...`,
//! what jQuery's `data()` and most frameworks do), a private field, another prototype, or an entry
//! of a `WeakMap` with the element as its key. In a document without a window, so do its event
//! listeners. Such a wrapper must stay for as long as script can
//! get to the node again, which is as long as it can get to anything in the same tree.
//!
//! So each wrapper that a collection marks leads to the changed ones of its own tree, and a tree
//! is followed once per collection. The document's tree always has a marked wrapper, `document`.
//! A detached tree goes with the last reference into it, changed wrappers or not: they own
//! nothing in a way that keeps themselves.
use super::{Document, NodeId, Shared, WrapCell};
use boa_engine::JsObject;
use boa_gc::{Tracer, WeakGc};
use std::cell::{Cell, RefCell};

/// The changed wrappers that the running collection has yet to follow.
#[derive(Default)]
pub(super) struct Changed {
    /// The marking `trees` is of.
    marking: Cell<u64>,
    /// By the topmost node of the tree.
    trees: RefCell<lode_dom::NodeMap<Vec<NodeId>>>,
}

fn object(weak: &WeakGc<WrapCell>) -> Option<JsObject> {
    let cell = weak.upgrade()?;
    let object = cell.obj.try_borrow().ok()?;
    object.clone()
}

/// The topmost node of the tree with `node`. A shadow tree and the contents of a template belong
/// to the tree of their element.
fn top(doc: &Document, node: NodeId) -> NodeId {
    let mut top = node;
    while let Some(parent) = doc.get(top).and_then(|n| n.parent()) {
        top = parent;
    }
    top
}

impl Shared {
    /// Names the changed wrappers in the tree of `node` to a collection.
    ///
    /// A collection can run while a native call edits the document. No tree can be read then, and
    /// every changed wrapper stays until the next one.
    pub(super) fn reach_changed(&self, node: NodeId, tracer: &mut Tracer<'_, '_>) {
        let Some(marking) = tracer.marking() else {
            return;
        };
        let (Ok(mut trees), Ok(map)) = (self.changed.trees.try_borrow_mut(), self.map.try_borrow())
        else {
            return;
        };
        let doc = self.doc.try_borrow().ok();
        if self.changed.marking.replace(marking) != marking {
            trees.clear();
            for (&id, weak) in &*map {
                let Some(object) = object(weak) else { continue };
                let listens = !self.scripting() && super::events::holds_listeners(&object);
                if !listens && !object.is_changed(tracer) {
                    continue;
                }
                match &doc {
                    Some(doc) => trees.entry(top(doc, id)).or_default().push(id),
                    None => object.reach(tracer),
                }
            }
        }
        let Some(doc) = doc else { return };
        if trees.is_empty() {
            return;
        }
        for id in trees.remove(&top(&doc, node)).unwrap_or_default() {
            if let Some(object) = map.get(&id).and_then(object) {
                object.reach(tracer);
            }
        }
    }
}
