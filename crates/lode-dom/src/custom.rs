//! Synchronous custom-element reactions, independent of observer delivery.
//! A document pays for the side table only once a definition is registered.
use super::{Document, HashSet, Mutation, Namespace, NodeId};

const MAX_PENDING: usize = 65_536;
const MAX_BYTES: usize = 16 << 20;

#[derive(Clone, Debug)]
pub enum Reaction {
    Reset(NodeId),
    Connected(NodeId),
    Disconnected(NodeId),
    Attribute(NodeId, String, Option<String>, Option<String>),
}
#[derive(Clone, Debug, Default)]
pub(super) struct Registry {
    names: HashSet<String>,
    upgraded: crate::NodeSet,
    pending: Vec<Reaction>,
    forms_dirty: bool,
    bytes: usize,
}

impl Document {
    /// Enable connection reactions for a name registered by this document's realm.
    pub fn watch_custom_name(&mut self, name: String) {
        self.custom
            .get_or_insert_with(Default::default)
            .names
            .insert(name);
    }

    /// The CSS :defined state. Foreign elements and ordinary HTML elements
    /// start defined. Autonomous custom elements wait for construction.
    pub fn is_defined(&self, id: NodeId) -> bool {
        self.element(id).is_some_and(|e| {
            e.namespace != Namespace::Html
                || !e.name.contains('-')
                || self
                    .custom
                    .as_ref()
                    .is_some_and(|r| r.upgraded.contains(&id))
        })
    }

    pub fn mark_upgraded(&mut self, id: NodeId) {
        if self.is_html_element(id)
            && self
                .custom
                .get_or_insert_with(Default::default)
                .upgraded
                .insert(id)
        {
            self.record(Mutation::State {
                node: id,
                what: crate::States::OTHER,
            });
        }
    }

    pub(super) fn forget_upgrade(&mut self, id: NodeId) {
        if let Some(r) = &mut self.custom {
            r.upgraded.remove(&id);
        }
    }

    pub(super) fn reset_reaction(&mut self, id: NodeId) {
        if self.is_associated(id)
            && let Some(r) = &mut self.custom
            && r.pending.len() < MAX_PENDING
        {
            r.pending.push(Reaction::Reset(id))
        }
    }
    pub fn reactions_pending(&self) -> bool {
        self.custom
            .as_ref()
            .is_some_and(|r| r.forms_dirty || !r.pending.is_empty())
    }

    pub fn take_reactions(&mut self) -> Vec<Reaction> {
        let Some(r) = &mut self.custom else {
            return vec![];
        };
        r.bytes = 0;
        r.forms_dirty = false;
        std::mem::take(&mut r.pending)
    }

    pub(super) fn react(&mut self, m: &Mutation, old: Option<&str>) {
        let Some(mut r) = self.custom.take() else {
            return;
        };
        if !self.validation.associated.is_empty()
            && matches!(m, Mutation::Children { .. } | Mutation::Attribute { .. })
        {
            r.forms_dirty = true;
        }
        if r.pending.len() < MAX_PENDING {
            r.record(self, m, old)
        }
        self.custom = Some(r);
    }
}

impl Registry {
    fn record(&mut self, doc: &Document, m: &Mutation, old: Option<&str>) {
        match m {
            Mutation::Attribute { node, name } if self.upgraded.contains(node) => {
                let new = doc.element(*node).and_then(|e| e.attr(name));
                let cost = name.len() + old.map_or(0, str::len) + new.map_or(0, str::len);
                if self.bytes + cost <= MAX_BYTES {
                    self.bytes += cost;
                    self.pending.push(Reaction::Attribute(
                        *node,
                        name.clone(),
                        old.map(str::to_owned),
                        new.map(str::to_owned),
                    ));
                }
            }
            Mutation::Children {
                parent,
                added,
                removed,
                ..
            } if doc.in_chain_of(doc.root(), Some(*parent)) => {
                for (roots, connecting) in [(removed, false), (added, true)] {
                    for &root in roots {
                        for n in doc.descendants(root) {
                            if self.upgraded.contains(&n)
                                || (connecting
                                    && doc.element(n).is_some_and(|e| {
                                        e.namespace == Namespace::Html
                                            && self.names.contains(&e.name)
                                    }))
                            {
                                self.pending.push(if connecting {
                                    Reaction::Connected(n)
                                } else {
                                    Reaction::Disconnected(n)
                                });
                                if self.pending.len() >= MAX_PENDING {
                                    return;
                                }
                            }
                        }
                    }
                }
            }
            _ => {}
        }
    }
}
