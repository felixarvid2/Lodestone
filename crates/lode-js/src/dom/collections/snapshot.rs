//! A static NodeList owns one reference per match. A match can move to an
//! inert document and back without ever having a wrapper of its own. Share
//! a pin between lists of the same node so adoption only moves it once.
use super::{Document, NodeId, Rc, Shared};
use boa_engine::JsResult;
use boa_gc::{Finalize, Trace, Tracer};
use std::cell::RefCell;
use std::rc::Weak;

#[derive(Default)]
pub(in crate::dom) struct Pins(RefCell<lode_dom::NodeMap<Weak<Member>>>);

pub(super) struct Snapshot {
    // Metadata reads, including length on an empty list, still honor
    // an exclusive borrow of the document that produced the result.
    home: Weak<Shared>,
    members: Vec<Rc<Member>>,
}

impl Finalize for Snapshot {}

/// The list leads to its nodes, and so to what script left on their wrappers.
impl Trace for Snapshot {
    fn trace(&self, tracer: &mut Tracer<'_, '_>) {
        for member in &self.members {
            if let Ok(current) = member.current.try_borrow() {
                current.0.reach_changed(current.1, tracer);
            }
        }
    }

    fn run_finalizer(&self) {}
}

impl Snapshot {
    pub(super) fn new(shared: &Rc<Shared>, ids: Vec<NodeId>) -> JsResult<Self> {
        Ok(Self {
            home: Rc::downgrade(shared),
            members: shared.snapshots.pin(shared, ids)?,
        })
    }

    pub(super) fn members(&self) -> JsResult<&[Rc<Member>]> {
        if let Some(home) = self.home.upgrade() {
            drop(home.doc()?);
        }
        Ok(&self.members)
    }
}

pub(super) struct Member {
    current: RefCell<(Rc<Shared>, NodeId)>,
}

impl Member {
    pub(super) fn resolve(&self) -> JsResult<(Rc<Shared>, NodeId)> {
        let (shared, id) = self.current.borrow().clone();
        super::super::read(&shared, id, |_| ())?;
        Ok((shared, id))
    }
}

// Members contain no JS values. The last reference disappears when all
// snapshots have been collected. Never borrow the arena during finalization.
impl Drop for Member {
    fn drop(&mut self) {
        let (shared, id) = self.current.get_mut();
        shared.release_later(&[*id]);
    }
}

impl Pins {
    fn pin(&self, shared: &Rc<Shared>, ids: Vec<NodeId>) -> JsResult<Vec<Rc<Member>>> {
        let mut doc = shared.doc_mut()?;
        if ids.iter().any(|&id| doc.get(id).is_none()) {
            return Err(shared.stale());
        }
        let mut index = self.0.borrow_mut();
        Ok(ids
            .into_iter()
            .map(|id| {
                let entry = index.entry(id).or_default();
                if let Some(member) = entry.upgrade() {
                    return member;
                }
                doc.pin(id);
                let member = Rc::new(Member {
                    current: RefCell::new((shared.clone(), id)),
                });
                *entry = Rc::downgrade(&member);
                member
            })
            .collect())
    }

    /// Called only for a successful adoption into a different document,
    /// after the destination subtree exists and before returning to script.
    pub(in crate::dom) fn transfer(
        &self,
        old: NodeId,
        dest: &Rc<Shared>,
        to: &mut Document,
        new: NodeId,
    ) {
        let Some(weak) = self.0.borrow_mut().remove(&old) else {
            return;
        };
        let Some(member) = weak.upgrade() else { return };
        to.pin(new);
        let (source, previous) = member.current.replace((dest.clone(), new));
        source.release_later(&[previous]);
        dest.snapshots.0.borrow_mut().insert(new, weak);
    }

    pub(in crate::dom) fn sweep(&self) {
        self.0
            .borrow_mut()
            .retain(|_, entry| entry.strong_count() != 0);
    }
}
