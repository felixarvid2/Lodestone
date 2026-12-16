//! Membership of the most recently read form in a single document.
//! The core decides which nodes belong, including external controls and
//! associated custom elements. Cache IDs only and read values from the DOM.
use super::{Document, NodeId, Rc};
use crate::dom::MAX_ATTR_VALUE_BYTES;
use std::cell::{OnceCell, RefCell};
use std::collections::HashMap;

#[derive(Default)]
pub(in crate::dom) struct Controls(RefCell<Option<Index>>);

struct Index {
    form: NodeId,
    tree: u64,
    associations: u64,
    all: Rc<[NodeId]>,
    groups: OnceCell<Option<HashMap<String, Rc<[NodeId]>>>>,
}

impl Controls {
    pub(super) fn members(&self, d: &Document, form: NodeId, name: Option<&str>) -> Rc<[NodeId]> {
        let mut slot = self.0.borrow_mut();
        let tree = d.tree_revision();
        let associations = d.form_association_revision();
        if let Some(index) = slot.as_ref()
            && index.form == form
            && index.tree == tree
            && index.associations == associations
        {
            return index.members(d, name);
        }
        let all = lode_dom::forms::form_controls(d, form).into();
        slot.insert(Index {
            form,
            tree,
            associations,
            all,
            groups: OnceCell::new(),
        })
        .members(d, name)
    }
}

impl Index {
    fn members(&self, d: &Document, name: Option<&str>) -> Rc<[NodeId]> {
        let Some(name) = name else {
            return self.all.clone();
        };
        if let Some(groups) = self.groups.get_or_init(|| self.groups(d)) {
            return groups.get(name).cloned().unwrap_or_default();
        }
        // Large names skip the optional index. They still participate in
        // every lookup under the original per-name and form scan limits.
        self.all
            .iter()
            .copied()
            .filter(|&node| {
                d.element(node)
                    .is_some_and(|e| e.id() == Some(name) || e.attr("name") == Some(name))
            })
            .collect()
    }

    fn groups(&self, d: &Document) -> Option<HashMap<String, Rc<[NodeId]>>> {
        let mut remaining = MAX_ATTR_VALUE_BYTES;
        let mut groups: HashMap<&str, Vec<NodeId>> = HashMap::new();
        for &node in self.all.iter() {
            let el = d.element(node)?;
            for key in [el.id(), el.attr("name")].into_iter().flatten() {
                let group = groups.entry(key).or_default();
                if group.is_empty() {
                    remaining = remaining.checked_sub(key.len())?;
                }
                // Matching both the ID and name counts just once.
                if group.last() != Some(&node) {
                    group.push(node);
                }
            }
        }
        Some(
            groups
                .into_iter()
                .map(|(name, ids)| (name.to_owned(), ids.into()))
                .collect(),
        )
    }
}
