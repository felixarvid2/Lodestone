//! Registrations follow node identity. A subtree registration can also
//! temporarily cover detached roots in several different documents.
use super::{Active, MAX_RECORDS, Observation, Options, State};
use crate::dom::{Shared, this_wrapper};
use boa_engine::{Context, JsResult, JsValue};
use lode_dom::{Mutation, NodeId};
use std::collections::HashMap;
use std::rc::Rc;

struct Removed {
    doc: Rc<Shared>,
    roots: lode_dom::NodeSet,
}

pub(super) struct Registration {
    target: JsValue,
    node: NodeId,
    shared: Rc<Shared>,
    options: Options,
    removed: Vec<Removed>,
}

impl Registration {
    pub(super) fn new(target: &JsValue, options: Options) -> JsResult<Self> {
        // An exclusive host borrow must fail before we add a registration.
        let (node, shared) = this_wrapper(target)?;
        drop(shared.doc_mut()?);
        Ok(Self {
            target: target.clone(),
            node,
            shared,
            options,
            removed: Vec::new(),
        })
    }

    pub(super) fn matches(&self, other: &Self) -> bool {
        self.target == other.target
    }

    pub(super) fn quota_error(&self) -> boa_engine::JsError {
        self.shared
            .exc("QuotaExceededError", "Too many MutationObserver targets")
    }

    pub(super) fn clear_transients(&mut self) {
        self.removed.clear();
    }

    pub(super) fn has_transients(&self) -> bool {
        !self.removed.is_empty()
    }

    fn roots(&mut self, doc: &Rc<Shared>) -> &mut lode_dom::NodeSet {
        if let Some(i) = self.removed.iter().position(|g| Rc::ptr_eq(&g.doc, doc)) {
            return &mut self.removed[i].roots;
        }
        let next = self.removed.len();
        self.removed.push(Removed {
            doc: doc.clone(),
            roots: Default::default(),
        });
        &mut self.removed[next].roots
    }

    /// Return whether this registration asks for the old value, or None
    /// if it does not observe this change. IDs only identify nodes within
    /// their own document, even during the transient observation window.
    pub(super) fn interested(
        &mut self,
        doc: &Rc<Shared>,
        r: &Observation,
        pending: &mut bool,
    ) -> Option<bool> {
        let opt = &self.options;
        let direct = Rc::ptr_eq(&self.shared, doc)
            && (self.node == r.target() || (opt.subtree && r.ancestors.contains(&self.node)));
        if !direct
            && !self.removed.iter().any(|g| {
                Rc::ptr_eq(&g.doc, doc)
                    && (g.roots.contains(&r.target())
                        || r.ancestors.iter().any(|a| g.roots.contains(a)))
            })
        {
            return None;
        }
        match &r.mutation {
            Mutation::Attribute { name, .. }
                if opt.attributes
                    && opt
                        .filter
                        .as_ref()
                        .is_none_or(|f| r.attribute_namespace.is_none() && f.contains(name)) =>
            {
                Some(opt.old_attribute)
            }
            Mutation::Text { .. } if opt.character => Some(opt.old_character),
            Mutation::Children { removed, .. } => {
                let children = opt.children;
                if opt.subtree && !removed.is_empty() {
                    let count: usize = self.removed.iter().map(|g| g.roots.len()).sum();
                    if count < MAX_RECORDS {
                        // Even a registration without childList must be notified
                        // so its transient roots expire at its own turn.
                        *pending = true;
                        self.roots(doc)
                            .extend(removed.iter().take(MAX_RECORDS - count));
                    }
                }
                children.then_some(false)
            }
            _ => None,
        }
    }
}

impl State {
    /// Enable logging exactly where a permanent or transient target remains.
    /// Recompute only when registrations change, never for a normal read.
    pub(super) fn refresh(self: &Rc<Self>, active: &[Active]) -> JsResult<()> {
        let mut current = self.documents.borrow_mut();
        let mut next = Vec::new();
        for t in active.iter().flat_map(|a| &a.targets) {
            for doc in std::iter::once(&t.shared).chain(t.removed.iter().map(|g| &g.doc)) {
                if !next.iter().any(|d| Rc::ptr_eq(d, doc)) {
                    next.push(doc.clone());
                }
            }
        }
        for doc in &next {
            if !current.iter().any(|d| Rc::ptr_eq(d, doc)) {
                doc.doc_mut()?.set_observing(true);
                doc.observed.borrow_mut().push(Rc::downgrade(self));
            }
        }
        for doc in &*current {
            if !next.iter().any(|d| Rc::ptr_eq(d, doc)) {
                let mut watchers = doc.observed.borrow_mut();
                watchers.retain(|w| w.strong_count() > 0 && w.as_ptr() != Rc::as_ptr(self));
                doc.doc_mut()?.set_observing(!watchers.is_empty());
            }
        }
        *current = next;
        Ok(())
    }
}

/// Called after moving wrappers but before any callbacks run. Only index
/// transient roots, not every node in what can be a large transferred tree.
pub(in crate::dom) fn adopted(
    ctx: &Context,
    source: &Rc<Shared>,
    dest: &Rc<Shared>,
    moved: impl Iterator<Item = (NodeId, NodeId)>,
) -> JsResult<()> {
    let Some(state) = ctx.get_data::<Rc<State>>() else {
        return Ok(());
    };
    if !state
        .documents
        .borrow()
        .iter()
        .any(|d| Rc::ptr_eq(d, source))
    {
        return Ok(());
    }
    let mut active = state.active.borrow_mut();
    let mut roots = HashMap::new();
    for reg in active.iter_mut().flat_map(|a| &mut a.targets) {
        if Rc::ptr_eq(&reg.shared, source) {
            (reg.node, reg.shared) = this_wrapper(&reg.target)?;
        }
        if let Some(g) = reg.removed.iter().find(|g| Rc::ptr_eq(&g.doc, source)) {
            roots.extend(g.roots.iter().map(|&id| (id, None)));
        }
    }
    if !roots.is_empty() {
        for (old, new) in moved {
            if let Some(entry) = roots.get_mut(&old) {
                *entry = Some(new);
            }
        }
        for reg in active.iter_mut().flat_map(|a| &mut a.targets) {
            let Some(g) = reg.removed.iter_mut().find(|g| Rc::ptr_eq(&g.doc, source)) else {
                continue;
            };
            let mut ids = Vec::new();
            g.roots.retain(|id| {
                if let Some(new) = roots[id] {
                    ids.push(new);
                    return false;
                }
                true
            });
            if !ids.is_empty() {
                reg.removed.retain(|g| !g.roots.is_empty());
                reg.roots(dest).extend(ids);
            }
        }
    }
    state.refresh(&active)
}
