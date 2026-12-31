//! Supported property names for HTMLCollection and HTMLAllCollection. Object.keys asks for
//! a descriptor for every name returned by ownKeys, even non-enumerable
//! ones. Keep first matches for one enumeration to avoid rescanning the
//! entire subtree for every descriptor.
use super::{Collection, HtmlList, Interface, NodeId, Rc, Shared, Source, illegal, named_element};
use crate::dom::{MAX_TEXT_BYTES, read, this_wrapper};
use boa_engine::{Context, JsObject, JsResult, JsString, property::PropertyKey};
use lode_dom::{Document, Namespace};
use std::cell::{OnceCell, RefCell};
use std::collections::HashMap;
use std::rc::Weak;

/// The first element with a supported name and whether a second element
/// has the same name.
#[derive(Clone, Copy)]
pub(super) struct Hit {
    pub(super) first: NodeId,
    pub(super) many: bool,
}

struct Index {
    doc: Weak<Shared>,
    root: NodeId,
    revision: u64,
    first: HashMap<String, Hit>,
}

type Entry = RefCell<Option<Index>>;

// One slot per enumerated list, at most one populated slot per realm.
// Neither a dropped list nor an adopted root keeps the old document alive.
#[derive(Default)]
pub(super) struct Slot(OnceCell<Rc<Entry>>);

#[derive(Default)]
pub(super) struct Last(RefCell<Weak<Entry>>);

impl Slot {
    fn save(&self, last: &Last, index: Index) {
        let slot = self.0.get_or_init(Rc::default);
        if let Some(old) = last.0.replace(Rc::downgrade(slot)).upgrade() {
            old.take();
        }
        slot.replace(Some(index));
    }

    pub(super) fn lookup(
        &self,
        shared: &Rc<Shared>,
        root: NodeId,
        d: &Document,
        name: &str,
    ) -> Option<Option<Hit>> {
        let slot = self.0.get()?;
        let cache = slot.borrow();
        let index = cache.as_ref()?;
        if index.doc.as_ptr() != Rc::as_ptr(shared)
            || index.root != root
            || index.revision != d.tree_revision()
        {
            return None;
        }
        Some(index.first.get(name).copied())
    }
}

pub(super) fn candidates(obj: &JsObject, ctx: &Context) -> JsResult<Vec<PropertyKey>> {
    let c = obj.downcast_ref::<Collection>().ok_or_else(illegal)?;
    candidates_of(&c, ctx)
}

/// The supported property names of a live collection and the first element
/// each names.
pub(super) fn candidates_of(c: &Collection, ctx: &Context) -> JsResult<Vec<PropertyKey>> {
    let Collection::Live {
        interface,
        root,
        src,
        names,
        ..
    } = c
    else {
        return Ok(Vec::new());
    };
    if !matches!(
        interface,
        Interface::HtmlCollection | Interface::HtmlAllCollection
    ) {
        return Ok(Vec::new());
    }
    let all_named_only = *interface == Interface::HtmlAllCollection;
    let (root, shared) = this_wrapper(root)?;
    read(&shared, root, |doc| {
        let mut keys = Vec::new();
        let mut first: HashMap<String, Hit> = HashMap::new();
        let mut remaining = MAX_TEXT_BYTES;
        for node in src.iter(&shared, doc, root, None) {
            let Some(el) = doc.element(node) else {
                continue;
            };
            let name = if el.namespace == Namespace::Html
                && (!all_named_only || super::ALL_NAMED.contains(&el.name.as_str()))
            {
                el.attr("name")
            } else {
                None
            };
            for key in [el.id(), name].into_iter().flatten() {
                if key.is_empty() {
                    continue;
                }
                if let Some(hit) = first.get_mut(key) {
                    if hit.first != node {
                        hit.many = true;
                    }
                    continue;
                }
                remaining = remaining.checked_sub(key.len()).ok_or_else(|| {
                    shared.exc(
                        "QuotaExceededError",
                        "Collection names exceed the text limit",
                    )
                })?;
                first.insert(
                    key.to_owned(),
                    Hit {
                        first: node,
                        many: false,
                    },
                );
                // Numeric names remain available to namedItem, while the
                // corresponding property is exclusively an index.
                if let k @ PropertyKey::String(_) = PropertyKey::from(JsString::from(key)) {
                    keys.push(k);
                }
            }
        }
        // Form association and selectedness can change without a tree edit.
        // The index is per collection and only used by the predicate that
        // built it: HTMLCollection's generic name or HTMLAllCollection's
        // all-name lookup.
        if !matches!(
            src,
            Source::Controls { .. }
                | Source::Html {
                    kind: HtmlList::Selected
                }
        ) {
            let registry = super::unwrap_data(ctx)?;
            names.save(
                &registry.names,
                Index {
                    doc: Rc::downgrade(&shared),
                    root,
                    revision: doc.tree_revision(),
                    first,
                },
            );
        }
        Ok(keys)
    })?
}

/// Check visibility before borrowing the document. The prototype can be
/// a page proxy whose has trap runs arbitrary script.
pub(super) fn visible(
    obj: &JsObject,
    key: &PropertyKey,
    ctx: &mut Context,
) -> JsResult<Option<(Rc<Shared>, NodeId)>> {
    if !matches!(key, PropertyKey::String(_)) || obj.has_property(key.clone(), ctx)? {
        return Ok(None);
    }
    named_element(obj, key)
}
