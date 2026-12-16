//! A forward index loop over a live list should walk each edge at most
//! twice: once for length, once for the items. Keep one position and a
//! count, never an array of matches or an extra pin.
use super::{Document, NodeId, Rc, Shared, Source};
use std::cell::RefCell;
use std::rc::Weak;

#[derive(Default)]
pub(super) struct Cursor(RefCell<Option<Position>>);

struct Position {
    doc: Weak<Shared>,
    root: NodeId,
    revision: u64,
    length: Option<usize>,
    last: Option<(usize, NodeId)>,
}

impl Cursor {
    fn with<T>(
        &self,
        shared: &Rc<Shared>,
        d: &Document,
        root: NodeId,
        f: impl FnOnce(&mut Position) -> T,
    ) -> T {
        let mut slot = self.0.borrow_mut();
        let revision = d.tree_revision();
        if let Some(p) = slot.as_mut()
            && p.revision == revision
            && p.root == root
            && p.doc.as_ptr() == Rc::as_ptr(shared)
        {
            return f(p);
        }
        f(slot.insert(Position {
            doc: Rc::downgrade(shared),
            root,
            revision,
            length: None,
            last: None,
        }))
    }

    pub(super) fn len(
        &self,
        shared: &Rc<Shared>,
        d: &Document,
        root: NodeId,
        src: &Source,
    ) -> usize {
        if !src.tree_only() {
            if let Some(ids) = src.control_ids(shared, d, root) {
                return ids.len();
            }
            return src.iter(shared, d, root, None).count();
        }
        self.with(shared, d, root, |p| {
            *p.length
                .get_or_insert_with(|| src.iter(shared, d, root, None).count())
        })
    }

    pub(super) fn item(
        &self,
        shared: &Rc<Shared>,
        d: &Document,
        root: NodeId,
        src: &Source,
        i: usize,
    ) -> Option<NodeId> {
        if !src.tree_only() {
            if let Some(ids) = src.control_ids(shared, d, root) {
                return ids.get(i).copied();
            }
            return src.iter(shared, d, root, None).nth(i);
        }
        self.with(shared, d, root, |p| {
            if p.length.is_some_and(|len| i >= len) {
                return None;
            }
            // The root wrapper pins its component. Removing a member or
            // changing a filter attribute advances the document revision,
            // even if the host never enabled mutation logging.
            let (start, after) = match p.last {
                Some((j, id)) if j == i => return Some(id),
                Some((j, id)) if j < i => (j + 1, Some(id)),
                _ => (0, None),
            };
            let id = src.iter(shared, d, root, after).nth(i - start)?;
            p.last = Some((i, id));
            Some(id)
        })
    }
}
