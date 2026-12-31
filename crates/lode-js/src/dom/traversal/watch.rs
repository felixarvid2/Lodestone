//! A map must not keep old attribute values alive. Cache weak wrappers
//! exactly as for arena nodes. Only a live Attr owns its removal handle.
use crate::dom::{
    MAX_ATTRS_PER_ELEMENT, NodeWrapper, Shared, WrapCell, illegal, string_or_null, this_element,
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

/// An attribute participates in Node comparisons but has no node ID
/// of its own. Its saved element ID is meaningful only while attached.
#[derive(Clone)]
pub(in crate::dom) struct AttrNode {
    pub owner: Rc<Shared>,
    pub namespace: Option<Rc<str>>,
    pub serial: u64,
    pub name: Rc<str>,
    element: NodeId,
    pub start: usize,
    handle: Value,
}

#[derive(Clone)]
enum Value {
    Watched(AttributeHandle),
    Detached(Rc<str>),
}

impl Value {
    fn removed_value(&self) -> Option<&str> {
        match self {
            Self::Watched(h) => h.removed_value(),
            Self::Detached(text) => Some(text),
        }
    }
}

impl AttrNode {
    pub fn from_value(value: &JsValue) -> Option<Self> {
        Some(value.object()?.downcast_ref::<Attr>()?.node.clone())
    }

    pub fn element(&self) -> Option<NodeId> {
        self.handle
            .removed_value()
            .is_none()
            .then_some(self.element)
    }

    /// Script can detach or adopt the attribute during conversion. Its
    /// identity, rather than a (possibly reused) name, decides where to write.
    pub fn set_value(
        &self,
        this: &JsValue,
        value: &JsValue,
        ctx: &mut Context,
    ) -> JsResult<JsValue> {
        use crate::dom::node;
        let text = if let Some(id) = self.element() {
            node::attribute_value(&self.owner, id, &self.name, value, ctx)?
        } else {
            value.to_string(ctx)?.to_std_string_escaped()
        };
        let current = Self::from_value(this).ok_or_else(illegal)?;
        if let Some(id) = current.element() {
            node::set_qualified_attribute(&current.owner, id, &current.name, &text)?;
        } else {
            node::check_attribute_size(&text)?;
            let obj = this.as_object().ok_or_else(illegal)?;
            let mut attr = obj.downcast_mut::<Attr>().ok_or_else(illegal)?;
            attr.node.handle = Value::Detached(text.into());
        }
        Ok(JsValue::undefined())
    }

    pub fn set_nullable(
        &self,
        this: &JsValue,
        args: &[JsValue],
        ctx: &mut Context,
    ) -> JsResult<JsValue> {
        let v = args.first().filter(|v| !v.is_null_or_undefined());
        match v {
            Some(value) => self.set_value(this, value, ctx),
            None => self.set_value(this, &boa_engine::JsString::default().into(), ctx),
        }
    }

    pub fn local(&self) -> &str {
        &self.name[self.start..]
    }

    pub fn matches(&self, attr: &lode_dom::Attribute) -> bool {
        let prefix = (self.start > 0).then(|| &self.name[..self.start - 1]);
        attr.name == self.local() && attr.prefix.as_deref() == prefix
    }

    pub fn value(&self) -> JsResult<String> {
        if let Some(value) = self.handle.removed_value() {
            return Ok(value.to_owned());
        }
        let doc = self.owner.doc()?;
        doc.element(self.element)
            .and_then(|el| el.qualified_attribute(&self.name))
            .map(|a| a.value.clone())
            .ok_or_else(|| self.owner.stale())
    }
}

#[derive(Trace, Finalize, JsData)]
struct Attr {
    #[unsafe_ignore_trace]
    node: AttrNode,
    #[allow(dead_code)]
    cell: Gc<WrapCell>,
}

/// The cells of every `Attr` of the context, for [`Cells::close`].
#[derive(Default)]
pub(super) struct Cells(std::cell::RefCell<Vec<WeakGc<WrapCell>>>);

impl Cells {
    fn add(&self, cell: &Gc<WrapCell>) {
        let mut cells = self.0.borrow_mut();
        // Dead ones go whenever the list would grow.
        if cells.len() == cells.capacity() {
            cells.retain(WeakGc::is_upgradable);
            let live = cells.len();
            cells.reserve(live.max(16));
        }
        cells.push(WeakGc::new(cell));
    }

    pub fn close(&self) {
        let cells = std::mem::take(&mut *self.0.borrow_mut());
        cells.iter().for_each(WrapCell::close);
    }
}

#[derive(Default, Trace, Finalize)]
pub(in crate::dom) struct Watched(HashMap<String, WeakGc<WrapCell>>);

fn attached(weak: &WeakGc<WrapCell>) -> Option<JsObject> {
    let obj = weak.upgrade()?.obj.borrow().clone()?;
    let attached = obj.downcast_ref::<Attr>()?.node.element().is_some();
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
            attr.node.handle = Value::Watched(handle);
            attr.node.element = id;
            attr.node.owner = dest.clone();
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
    let mut start = 0;
    let el = doc.element(id).ok_or_else(illegal)?;
    let attr = el.qualified_attribute(&name).ok_or_else(illegal)?;
    let namespace = if name.contains(':') || name == "xmlns" || attr.namespace.is_some() {
        start = attr.prefix.as_ref().map_or(0, |p| p.len() + 1);
        crate::dom::markup::xml::attribute_namespace(&doc, id, el, attr)
            .map(|uri| owner.protos.attributes.namespaces.intern(uri))
    } else {
        None
    };
    drop(doc);
    let next = &owner.protos.attributes.next_serial;
    let serial = next.get();
    next.set(serial.wrapping_add(1));
    let cell = Gc::new(WrapCell {
        obj: GcRefCell::new(None),
    });
    owner.protos.attributes.cells.add(&cell);
    let attr = JsObject::from_proto_and_data(
        proto,
        Attr {
            node: AttrNode {
                owner,
                handle: Value::Watched(handle),
                namespace,
                serial,
                element: id,
                start,
                name: Rc::from(name.as_str()),
            },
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

pub(super) enum Initial<'a> {
    Copy(&'a AttrNode),
    Named(&'a str, Option<&'a str>),
}

/// A new detached Attr of `owner` (see `traversal::detached`). `root` only fills the saved
/// element ID, which means nothing while detached.
pub(super) fn detached(
    owner: Rc<Shared>,
    root: NodeId,
    name: &str,
    proto: &JsObject,
    source: Initial<'_>,
) -> JsResult<JsValue> {
    let (value, namespace, start) = match source {
        Initial::Copy(attr) => {
            if name.len() > crate::dom::MAX_ATTR_NAME_BYTES {
                return Err(owner.exc("QuotaExceededError", "Attribute name too long"));
            }
            let value = attr.value()?;
            crate::dom::node::check_attribute_size(&value)?;
            (value, attr.namespace.clone(), attr.start)
        }
        Initial::Named(ns, prefix) => (
            String::new(),
            (!ns.is_empty()).then(|| owner.protos.attributes.namespaces.intern(ns)),
            prefix.map_or(0, |p| p.len() + 1),
        ),
    };
    let next = &owner.protos.attributes.next_serial;
    let serial = next.get();
    next.set(serial.wrapping_add(1));
    let cell = Gc::new(WrapCell {
        obj: GcRefCell::new(None),
    });
    owner.protos.attributes.cells.add(&cell);
    let attr = JsObject::from_proto_and_data(
        proto.clone(),
        Attr {
            node: AttrNode {
                owner,
                handle: Value::Detached(value.into()),
                namespace,
                serial,
                element: root,
                start,
                name: Rc::from(name),
            },
            cell: cell.clone(),
        },
    );
    *cell.obj.borrow_mut() = Some(attr.clone());
    Ok(attr.into())
}

/// Makes the detached `attr` the wrapper of the attribute `name` of `element` (whose value the
/// caller has just set), and detaches `old`, the wrapper it replaces, with `old_value`.
pub(super) fn attach(
    shared: &Rc<Shared>,
    element: &JsValue,
    id: NodeId,
    attr: &JsValue,
    old: &JsValue,
    old_value: Option<String>,
) -> JsResult<()> {
    if let (Some(obj), Some(value)) = (old.as_object(), old_value)
        && let Some(mut old) = obj.downcast_mut::<Attr>()
        && old.node.element() == Some(id)
    {
        old.node.handle = Value::Detached(value.into());
    }
    let obj = attr.as_object().ok_or_else(illegal)?;
    let (name, weak) = {
        let mut a = obj.downcast_mut::<Attr>().ok_or_else(illegal)?;
        let handle = shared
            .doc_mut()?
            .watch_attribute(id, &a.node.name)
            .ok_or_else(illegal)?;
        a.node.handle = Value::Watched(handle);
        a.node.element = id;
        a.node.owner = shared.clone();
        (a.node.name.to_string(), WeakGc::new(&a.cell))
    };
    let el = element.as_object().ok_or_else(illegal)?;
    let mut node = el.downcast_mut::<NodeWrapper>().ok_or_else(illegal)?;
    let watched = &mut node.attributes.get_or_insert_with(Default::default).0;
    if watched.len() >= MAX_ATTRS_PER_ELEMENT && !watched.contains_key(&name) {
        watched.retain(|_, entry| attached(entry).is_some());
    }
    watched.insert(name, weak);
    Ok(())
}

pub(super) fn status(_: &JsValue, args: &[JsValue], ctx: &mut Context) -> JsResult<JsValue> {
    let obj = args
        .first()
        .and_then(JsValue::as_object)
        .ok_or_else(illegal)?;
    let attr = obj.downcast_ref::<Attr>().ok_or_else(illegal)?;
    let attr = &attr.node;
    match args.get(1).and_then(JsValue::as_number) {
        Some(1.) => Ok(string_or_null(
            attr.handle.removed_value().map(str::to_owned),
        )),
        Some(3.) => Ok(string_or_null(attr.namespace.as_deref().map(str::to_owned))),
        Some(5.) => Ok(boa_engine::JsString::from(&*attr.name).into()),
        Some(4.) => Ok(string_or_null(
            (attr.start > 0).then(|| attr.name[..attr.start - 1].to_owned()),
        )),
        Some(2.) => crate::dom::node::owner_document(&attr.owner, attr.element(), ctx),
        _ => Ok(attr.handle.removed_value().is_some().into()),
    }
}

pub(super) fn write(_: &JsValue, args: &[JsValue], ctx: &mut Context) -> JsResult<JsValue> {
    let [this, value, ..] = args else {
        return Err(illegal());
    };
    let attr = AttrNode::from_value(this).ok_or_else(illegal)?;
    attr.set_value(this, value, ctx)
}
