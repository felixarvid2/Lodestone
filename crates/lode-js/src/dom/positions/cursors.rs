//! A NodeIterator follows its root through adoption. Only the script cursor
//! owns its position token. The document index must not keep either alive.
use super::{Handle, Shared, illegal};
use boa_engine::{JsData, JsResult};
use boa_gc::{Finalize, Trace};
use lode_dom::{
    Document, NodeId,
    positions::{Position, PositionHandle},
};
use std::{
    cell::RefCell,
    collections::HashMap,
    rc::{Rc, Weak},
};

type Live = Rc<RefCell<Handle>>;

#[derive(Trace, Finalize, JsData)]
pub(super) struct Cursor(#[unsafe_ignore_trace] pub(super) Live);

#[derive(Default)]
pub(in crate::dom) struct Cursors(RefCell<Vec<Weak<RefCell<Handle>>>>);

struct Reservation {
    cursor: Live,
    token: PositionHandle,
    root: NodeId,
    reference: NodeId,
    before: bool,
}

#[derive(Default)]
pub(in crate::dom) struct Transfer {
    pending: Vec<Reservation>,
    // At most two IDs per live iterator, regardless of subtree size.
    indices: HashMap<NodeId, usize>,
}

impl Cursors {
    pub(super) fn register(&self, handle: Handle) -> Cursor {
        let cursor = Rc::new(RefCell::new(handle));
        let mut entries = self.0.borrow_mut();
        entries.retain(|w| w.strong_count() != 0);
        entries.push(Rc::downgrade(&cursor));
        Cursor(cursor)
    }

    /// Use the normal position allocator before the first copy or detach.
    /// Dropping an incomplete reservation releases all its weak slots.
    pub(in crate::dom) fn reserve(
        &self,
        from: &mut Document,
        node: NodeId,
        dest: &Shared,
        to: &mut Document,
        nodes: impl Iterator<Item = NodeId>,
    ) -> JsResult<Transfer> {
        let mut plan = Transfer::default();
        for cursor in self.0.borrow().iter().filter_map(Weak::upgrade) {
            let Position::Iterator {
                root,
                reference,
                before,
            } = *from
                .live_position(&cursor.borrow().handle)
                .ok_or_else(illegal)?
            else {
                return Err(illegal());
            };
            from.get(root).ok_or_else(illegal)?;
            if !from.is_inclusive_ancestor(node, root) {
                continue;
            }
            let placeholder = to.root();
            let token = to
                .track_position(Position::Iterator {
                    root: placeholder,
                    reference: placeholder,
                    before,
                })
                .ok_or_else(|| dest.exc("QuotaExceededError", "Too many live positions"))?;
            plan.indices.insert(root, usize::MAX);
            plan.indices.insert(reference, usize::MAX);
            plan.pending.push(Reservation {
                cursor,
                token,
                root,
                reference,
                before,
            });
        }
        if !plan.pending.is_empty() {
            for (i, id) in nodes.enumerate() {
                if let Some(slot) = plan.indices.get_mut(&id) {
                    *slot = i;
                }
            }
            if plan.indices.values().any(|&i| i == usize::MAX) {
                return Err(dest.exc(
                    "InvalidStateError",
                    "Iterator outside the transferred subtree",
                ));
            }
        }
        Ok(plan)
    }
}

impl Transfer {
    pub(in crate::dom) fn finish(
        self,
        source: &Shared,
        dest: &Rc<Shared>,
        to: &mut Document,
        ids: &[NodeId],
    ) -> JsResult<()> {
        if self.pending.is_empty() {
            return Ok(());
        }
        let mut entries = dest.cursors.0.borrow_mut();
        entries.retain(|w| w.strong_count() != 0);
        for Reservation {
            cursor,
            token,
            root,
            reference,
            before,
        } in self.pending
        {
            *to.live_position(&token).ok_or_else(illegal)? = Position::Iterator {
                root: ids[self.indices[&root]],
                reference: ids[self.indices[&reference]],
                before,
            };
            *cursor.borrow_mut() = Handle {
                shared: dest.clone(),
                handle: token,
            };
            entries.push(Rc::downgrade(&cursor));
        }
        source.cursors.0.borrow_mut().retain(|w| {
            w.upgrade()
                .is_some_and(|c| !Rc::ptr_eq(&c.borrow().shared, dest))
        });
        Ok(())
    }
}
