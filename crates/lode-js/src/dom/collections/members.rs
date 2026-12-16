//! Tables, anchors, options and labels compute their complete member list
//! in a single walk. Reuse at most one such list per document, without
//! pinning the members or retaining wrappers.
use super::{Document, HtmlList, NodeId, Rc};
use std::cell::RefCell;

#[derive(Default)]
pub(in crate::dom) struct Members(RefCell<Option<Entry>>);

#[derive(PartialEq, Eq)]
struct Query {
    kind: HtmlList,
    root: NodeId,
    tree: u64,
    associations: u64,
}

struct Entry {
    query: Query,
    ids: Rc<[NodeId]>,
}

impl Members {
    pub(super) fn ids(&self, kind: HtmlList, doc: &Document, root: NodeId) -> Rc<[NodeId]> {
        // Selectedness is state, subject to the option scan limit. The
        // tree can stay unchanged between two different selections.
        if kind == HtmlList::Selected {
            return kind.ids(doc, root).into();
        }
        let query = Query {
            kind,
            root,
            tree: doc.tree_revision(),
            associations: doc.form_association_revision(),
        };
        let mut slot = self.0.borrow_mut();
        if let Some(last) = slot.as_ref()
            && last.query == query
        {
            return last.ids.clone();
        }
        let ids = kind.ids(doc, root).into();
        slot.insert(Entry { query, ids }).ids.clone()
    }
}
