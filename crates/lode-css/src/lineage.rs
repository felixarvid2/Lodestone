//! Which styles come from which, so that a layout can tell what changed since the styles it was
//! made of (see [`lode_dom::Document::changed_since`]).
//!
//! The styles of a document go through a chain of states: a restyle changes some of them in
//! place, a full restyle makes new ones that mostly equal the old ones. Every step stamps the
//! elements that have another style after it. Who knows the chain and has seen its end once can
//! rely on the stamps; styles that are not at the end of a chain say nothing.

use std::sync::atomic::{AtomicU64, Ordering::Relaxed};
use std::sync::{Arc, Mutex, PoisonError};

use lode_dom::{Document, NodeId};

fn fresh() -> u64 {
    static NEXT: AtomicU64 = AtomicU64::new(1);
    NEXT.fetch_add(1, Relaxed)
}

#[derive(Debug)]
pub(crate) struct Lineage {
    /// The version at the end of the chain.
    last: Arc<AtomicU64>,
    chain: u64,
    version: u64,
    /// The elements with another style that are not stamped yet.
    untold: Mutex<Vec<NodeId>>,
}

impl Default for Lineage {
    fn default() -> Self {
        let id = fresh();
        Lineage {
            last: Arc::new(AtomicU64::new(id)),
            chain: id,
            version: id,
            untold: Mutex::default(),
        }
    }
}

/// A copy starts a chain of its own.
impl Clone for Lineage {
    fn clone(&self) -> Self {
        Self::default()
    }
}

impl Lineage {
    /// Notes that `el` has another style, or generates other boxes.
    pub(crate) fn note(&mut self, el: NodeId) {
        let untold = self.untold.get_mut();
        let untold = untold.unwrap_or_else(PoisonError::into_inner);
        if untold.last() != Some(&el) {
            untold.push(el);
        }
    }

    /// Stamps in `doc` what was noted.
    pub(crate) fn tell(&self, doc: &Document) {
        let mut untold = self.untold.lock().unwrap_or_else(PoisonError::into_inner);
        for el in std::mem::take(&mut *untold) {
            doc.touch(el);
        }
    }

    /// Starts a chain: what was noted is of nobody's interest.
    pub(crate) fn restart(&mut self) {
        *self = Self::default();
    }

    /// The chain these styles are the end of.
    pub(crate) fn chain(&self) -> Option<u64> {
        (self.last.load(Relaxed) == self.version).then_some(self.chain)
    }

    /// Makes these styles the next of the chain that `old` ends; `false` when it does not end one.
    /// The caller notes what differs.
    pub(crate) fn follow(&mut self, old: &Lineage, doc: &Document) -> bool {
        if old.chain().is_none() {
            return false;
        }
        old.tell(doc);
        let version = fresh();
        old.last.store(version, Relaxed);
        *self = Lineage {
            last: old.last.clone(),
            chain: old.chain,
            version,
            untold: Mutex::default(),
        };
        true
    }

    pub(crate) fn same_chain(&self, other: &Lineage) -> bool {
        self.chain == other.chain
    }
}
