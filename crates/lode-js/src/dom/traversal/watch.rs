//! A map must not keep old attribute values alive. Cache weak wrappers
//! exactly as for arena nodes. Only a live Attr owns its removal handle.
use crate::dom::{
    MAX_ATTRS_PER_ELEMENT, NodeWrapper, Shared, WrapCell, illegal, string_or_null, this_element,
    wrap,
};
use boa_engine::{Context, JsData, JsObject, JsResult, JsValue};
use boa_gc::{Finalize, Gc, GcRefCell, Trace, WeakGc};
use lode_dom::{AttributeHandle, Document, NodeId};
use std::cell::RefCell;
use std::collections::HashMap;
use std::hash::BuildHasher;
use std::rc::{Rc, Weak};

// Keep the original namespace after removal. A declaration can be large
// and apply to thousands of descendants. Share the string between live
// wrappers without retaining it after the last wrapper dies.
#[derive(Default)]
pub(super) struct Namespaces(RefCell<HashMap<u64, Weak<str>>>);

impl Namespaces {
    fn intern(&self, uri: &str) -> Rc<str> {
        let mut table = self.0.borrow_mut();
        let key = table.hasher().hash_one(uri);
        if let Some(known) = table.get(&key).and_then(Weak::upgrade)
            && &*known == uri
        {
            return known;
        }
        if table.len() == table.capacity() {
            table.retain(|_, entry| entry.strong_count() > 0);
        }
        let value = Rc::from(uri);
        table.insert(key, Rc::downgrade(&value));
        value
    }
}

#[derive(Trace, Finalize, JsData)]
struct Attr {
    #[unsafe_ignore_trace]
    owner: Rc<Shared>,
    #[unsafe_ignore_trace]
    handle: AttributeHandle,
    #[unsafe_ignore_trace]
    namespace: Option<Rc<str>>,
    #[allow(dead_code)]
    cell: Gc<WrapCell>,
}

#[derive(Default, Trace, Finalize)]
pub(in crate::dom) struct Watched(HashMap<String, WeakGc<WrapCell>>);

fn attached(weak: &WeakGc<WrapCell>) -> Option<JsObject> {
    let obj = weak.upgrade()?.obj.borrow().clone()?;
    let attached = obj.downcast_ref::<Attr>()?.handle.removed_value().is_none();
    attached.then_some(obj)
}

impl Watched {
    pub(in crate::dom) fn adopt(&mut self, dest: &Rc<Shared>, doc: &mut Document, id: NodeId) {
        self.0.retain(|name, weak| {
            // A detached Attr keeps the document it belonged to at removal.
            let Some(obj) = attached(weak) else {
                return false;
            };
            let Some(mut attr) = obj.downcast_mut::<Attr>() else {
                return false;
            };
            let Some(handle) = doc.watch_attribute(id, name) else {
                return false;
            };
            attr.handle = handle;
            attr.owner = dest.clone();
            true
        });
    }
}

pub(super) fn watch(_: &JsValue, args: &[JsValue], _: &mut Context) -> JsResult<JsValue> {
    let element = args.first().ok_or_else(illegal)?;
    let (id, owner) = this_element(element)?;
    let name = args
        .get(1)
        .and_then(JsValue::as_string)
        .ok_or_else(illegal)?
        .to_std_string_escaped();
    let proto = args
        .get(2)
        .and_then(JsValue::as_object)
        .ok_or_else(illegal)?;
    let obj = element.as_object().ok_or_else(illegal)?;
    {
        let mut node = obj.downcast_mut::<NodeWrapper>().ok_or_else(illegal)?;
        if let Some(watched) = &mut node.attributes {
            if let Some(attr) = watched.0.get(&name).and_then(attached) {
                return Ok(attr.into());
            }
            if watched.0.len() >= MAX_ATTRS_PER_ELEMENT {
                watched.0.retain(|_, entry| attached(entry).is_some());
                if watched.0.len() >= MAX_ATTRS_PER_ELEMENT {
                    // A host can supply more attributes than script or the
                    // parser can create. Never hand out an untracked Attr.
                    drop(node);
                    return Err(owner.exc("QuotaExceededError", "Too many live attribute wrappers"));
                }
            }
        }
    }

    let mut doc = owner.doc_mut()?;
    let handle = doc.watch_attribute(id, &name).ok_or_else(illegal)?;
    let namespace = if name.contains(':') || name == "xmlns" {
        let el = doc.element(id).ok_or_else(illegal)?;
        let attr = el
            .attrs
            .iter()
            .find(|a| a.matches(&name))
            .ok_or_else(illegal)?;
        crate::dom::markup::xml::attribute_namespace(&doc, id, el, attr)
            .map(|uri| owner.protos.attributes.namespaces.intern(uri))
    } else {
        None
    };
    drop(doc);
    let cell = Gc::new(WrapCell {
        obj: GcRefCell::new(None),
    });
    let attr = JsObject::from_proto_and_data(
        proto,
        Attr {
            owner,
            handle,
            namespace,
            cell: cell.clone(),
        },
    );
    *cell.obj.borrow_mut() = Some(attr.clone());
    let weak = WeakGc::new(&cell);
    let mut node = obj.downcast_mut::<NodeWrapper>().ok_or_else(illegal)?;
    let watched = &mut node.attributes.get_or_insert_with(Default::default).0;
    watched.insert(name, weak);
    Ok(attr.into())
}

pub(super) fn status(_: &JsValue, args: &[JsValue], _: &mut Context) -> JsResult<JsValue> {
    let obj = args
        .first()
        .and_then(JsValue::as_object)
        .ok_or_else(illegal)?;
    let attr = obj.downcast_ref::<Attr>().ok_or_else(illegal)?;
    match args.get(1).and_then(JsValue::as_number) {
        Some(1.) => Ok(string_or_null(
            attr.handle.removed_value().map(str::to_owned),
        )),
        Some(3.) => Ok(string_or_null(attr.namespace.as_deref().map(str::to_owned))),
        Some(2.) => {
            let root = attr.owner.doc()?.root();
            wrap(&attr.owner, root)
        }
        _ => Ok(attr.handle.removed_value().is_some().into()),
    }
}
