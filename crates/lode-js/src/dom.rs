//! Script wrappers over a [`lode_dom::Document`] (the "JS wrappers" section of
//! `docs/design/INVALIDATION_AND_NODE_IDS.md`). Not wired into `lodestone`: nothing but this
//! crate's tests creates a wrapper, and pages do not run scripts.
//!
//! # Shape
//!
//! The document sits behind `Rc<RefCell<Document>>`, shared between the host and the wrappers.
//! A wrapper is a native object holding the node's [`NodeId`] (index and generation) and a handle
//! to that document; it owns no tree data. Every access goes through [`Document::get`], so a
//! wrapper whose node was freed throws a JS `Error` ("InvalidStateError: ...") and never reads a
//! slot that was reused. The document is borrowed only inside native calls, never across a call
//! back into script, and a borrow that fails (the host holds the document) is a JS error too.
//!
//! # Identity
//!
//! The same live node always yields the same JS object: [`Shared`] keeps a map from `NodeId` to a
//! *weak* pointer ([`WeakGc`]) of the wrapper, so the map does not keep wrappers alive. (Boa does
//! not let a crate that forbids `unsafe` weak-reference a `JsObject` directly, so the weak pointer
//! is to a small traced cell that the wrapper owns and that points back at the wrapper; the cycle
//! is collectable.)
//!
//! # Pins
//!
//! Creating a wrapper takes one [`Document::pin`] on its node, so [`Document::collect`] keeps the
//! node (and its detached component) while script can still reach it. The pin is released after
//! the wrapper died, in two steps:
//!
//! 1. Boa calls the wrapper's `Finalize::finalize` when the collector finds it unreachable. The
//!    finalizer must not touch the document (a collection can start while a native method holds a
//!    document borrow, and finalizers must not allocate through the GC), so it only pushes the
//!    node id on a *release list*.
//! 2. **An explicit sweep** takes the list and calls [`Document::unpin`] for each id and drops the
//!    dead map entries: [`JsContext::sweep_wrappers`], run by the [`EventLoop`](crate::EventLoop)
//!    after every task and by [`JsContext::collect_garbage`] (which also forces a collection).
//!    Boa's collector starts on its own allocation threshold, so between a wrapper's death and the
//!    next sweep the pin is still held: the node is kept a little longer, never freed too early.
//!
//! Pins are counted, so a wrapper that is finalized and re-created before a sweep leaves the node
//! pinned exactly once.
//!
//! # Bindings
//!
//! Only these exist; everything else is `undefined`:
//!
//! | Where | Members |
//! |---|---|
//! | global | `document` (the wrapper of the document node; read-only, not enumerable) |
//! | every node | `nodeType`, `nodeName`, `parentNode`, `firstChild`, `nextSibling`, `textContent` (getter only) |
//! | `document` | `documentElement`, `getElementById(id)` |
//! | elements | `getAttribute(name)`, `setAttribute(name, value)`, `removeAttribute(name)` |
//!
//! Deliberate deviations: there are no constructors or prototype globals (`Node`, `Element`), no
//! `instanceof`, no events, no collections or `NodeList`s, and `textContent` cannot be assigned.
//! `firstChild` of a `template` is `null` (the template contents fragment is not exposed as a
//! child). `getElementById` does not search template contents and scans at most
//! [`MAX_ID_SCAN`] nodes. Attribute mutations are capped ([`MAX_ATTR_NAME_BYTES`],
//! [`MAX_ATTR_VALUE_BYTES`], [`MAX_ATTRS_PER_ELEMENT`]) and go through
//! [`Document::set_attribute`] / [`Document::remove_attribute`], so the mutation log sees them.

use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;

use boa_engine::object::ObjectInitializer;
use boa_engine::property::Attribute;
use boa_engine::{
    Context, JsData, JsNativeError, JsObject, JsResult, JsString, JsValue, NativeFunction,
    js_string,
};
use boa_gc::{Finalize, Gc, GcRefCell, Trace, WeakGc};
use lode_dom::{Document, Namespace, NodeData, NodeId};

/// Most nodes `getElementById` looks at.
pub const MAX_ID_SCAN: usize = 1_000_000;
/// Longest attribute name `setAttribute` accepts, in bytes.
pub const MAX_ATTR_NAME_BYTES: usize = 1024;
/// Longest attribute value `setAttribute` accepts, in bytes.
pub const MAX_ATTR_VALUE_BYTES: usize = 1 << 20;
/// Most attributes `setAttribute` lets an element hold.
pub const MAX_ATTRS_PER_ELEMENT: usize = 1024;

/// The weakly referenced part of a wrapper: a cell that points back at the wrapper object.
#[derive(Trace, Finalize)]
struct WrapCell {
    obj: GcRefCell<Option<JsObject>>,
}

struct Protos {
    node: JsObject,
    element: JsObject,
    document: JsObject,
}

/// What the wrappers of one document share. See the module documentation.
pub(crate) struct Shared {
    doc: Rc<RefCell<Document>>,
    map: RefCell<HashMap<NodeId, WeakGc<WrapCell>>>,
    /// Nodes whose wrapper was finalized and whose pin is still held.
    released: RefCell<Vec<NodeId>>,
    protos: Protos,
}

impl Shared {
    /// Releases the pins of finalized wrappers and drops dead identity-map entries.
    pub(crate) fn sweep(&self) {
        let ids = std::mem::take(&mut *self.released.borrow_mut());
        if ids.is_empty() {
            return;
        }
        match self.doc.try_borrow_mut() {
            Ok(mut d) => {
                for id in ids {
                    d.unpin(id);
                }
            }
            // The host holds the document: keep the list for the next sweep.
            Err(_) => {
                self.released.borrow_mut().extend(ids);
                return;
            }
        }
        self.map.borrow_mut().retain(|_, w| w.is_upgradable());
    }

    /// Entries of the identity map (live and dead-but-not-swept), for tests and diagnostics.
    pub(crate) fn map_len(&self) -> usize {
        self.map.borrow().len()
    }
}

/// The native data of a node wrapper.
#[derive(Trace, JsData)]
struct NodeWrapper {
    #[unsafe_ignore_trace]
    id: NodeId,
    #[unsafe_ignore_trace]
    shared: Rc<Shared>,
    /// Keeps the weak map's target alive exactly as long as the wrapper.
    #[allow(dead_code)]
    cell: Gc<WrapCell>,
}

impl Finalize for NodeWrapper {
    fn finalize(&self) {
        // Only record the id: see "Pins" in the module documentation.
        if let Ok(mut r) = self.shared.released.try_borrow_mut() {
            r.push(self.id);
        }
    }
}

fn illegal() -> boa_engine::JsError {
    JsNativeError::typ()
        .with_message("Illegal invocation")
        .into()
}

fn stale() -> boa_engine::JsError {
    JsNativeError::error()
        .with_message("InvalidStateError: the node no longer exists")
        .into()
}

fn busy() -> boa_engine::JsError {
    JsNativeError::error()
        .with_message("InvalidStateError: the document is being modified by the host")
        .into()
}

fn invalid_character(what: &str) -> boa_engine::JsError {
    JsNativeError::error()
        .with_message(format!("InvalidCharacterError: {what}"))
        .into()
}

/// The node and shared state of a wrapper `this`.
fn this_wrapper(this: &JsValue) -> JsResult<(NodeId, Rc<Shared>)> {
    let obj = this.as_object().ok_or_else(illegal)?;
    let w = obj.downcast_ref::<NodeWrapper>().ok_or_else(illegal)?;
    Ok((w.id, w.shared.clone()))
}

/// Reads the document for the node `id`; a freed node is a JS error.
fn read<R>(shared: &Shared, id: NodeId, f: impl FnOnce(&Document) -> R) -> JsResult<R> {
    let doc = shared.doc.try_borrow().map_err(|_| busy())?;
    if doc.get(id).is_none() {
        return Err(stale());
    }
    Ok(f(&doc))
}

/// The JS object of `id`: the existing wrapper, or a new one that pins the node.
fn wrap(shared: &Rc<Shared>, id: NodeId) -> JsResult<JsValue> {
    let existing = shared.map.borrow().get(&id).and_then(WeakGc::upgrade);
    if let Some(cell) = existing
        && let Some(obj) = cell.obj.borrow().clone()
    {
        return Ok(obj.into());
    }
    let proto = {
        let mut doc = shared.doc.try_borrow_mut().map_err(|_| busy())?;
        let proto = match doc.get(id).map(|n| n.data()) {
            None => return Err(stale()),
            Some(NodeData::Element(_)) => &shared.protos.element,
            Some(NodeData::Document) => &shared.protos.document,
            Some(_) => &shared.protos.node,
        }
        .clone();
        doc.pin(id);
        proto
    };
    let cell = Gc::new(WrapCell {
        obj: GcRefCell::new(None),
    });
    let obj = JsObject::from_proto_and_data(
        proto,
        NodeWrapper {
            id,
            shared: shared.clone(),
            cell: cell.clone(),
        },
    );
    *cell.obj.borrow_mut() = Some(obj.clone());
    shared.map.borrow_mut().insert(id, WeakGc::new(&cell));
    Ok(obj.into())
}

fn wrap_opt(shared: &Rc<Shared>, id: Option<NodeId>) -> JsResult<JsValue> {
    match id {
        Some(id) => wrap(shared, id),
        None => Ok(JsValue::null()),
    }
}

fn arg_string(args: &[JsValue], i: usize, ctx: &mut Context) -> JsResult<String> {
    Ok(args
        .get(i)
        .cloned()
        .unwrap_or_default()
        .to_string(ctx)?
        .to_std_string_escaped())
}

fn node_type(data: &NodeData) -> u8 {
    match data {
        NodeData::Element(_) => 1,
        NodeData::Text(_) => 3,
        NodeData::ProcessingInstruction { .. } => 7,
        NodeData::Comment(_) => 8,
        NodeData::Document => 9,
        NodeData::Doctype { .. } => 10,
        NodeData::TemplateContents => 11,
    }
}

fn node_name(data: &NodeData) -> String {
    match data {
        // HTML elements report their upper-case tag name, others keep their case.
        NodeData::Element(e) if e.namespace == Namespace::Html => e.name.to_ascii_uppercase(),
        NodeData::Element(e) => e.name.clone(),
        NodeData::Text(_) => "#text".into(),
        NodeData::ProcessingInstruction { target, .. } => target.clone(),
        NodeData::Comment(_) => "#comment".into(),
        NodeData::Document => "#document".into(),
        NodeData::Doctype { name, .. } => name.clone(),
        NodeData::TemplateContents => "#document-fragment".into(),
    }
}

fn text_content(doc: &Document, id: NodeId) -> Option<String> {
    match doc.data(id) {
        NodeData::Document | NodeData::Doctype { .. } => None,
        NodeData::Element(_) | NodeData::TemplateContents => Some(doc.text_content(id)),
        NodeData::Text(t) | NodeData::Comment(t) => Some(t.clone()),
        NodeData::ProcessingInstruction { data, .. } => Some(data.clone()),
    }
}

fn string_or_null(s: Option<String>) -> JsValue {
    s.map_or(JsValue::null(), |s| JsString::from(s.as_str()).into())
}

/// `link` getters: the node `pick` selects from the node's links, wrapped, or `null`.
fn link(
    this: &JsValue,
    pick: impl FnOnce(&Document, NodeId) -> Option<NodeId>,
) -> JsResult<JsValue> {
    let (id, shared) = this_wrapper(this)?;
    let target = read(&shared, id, |d| pick(d, id))?;
    wrap_opt(&shared, target)
}

fn require_element(shared: &Shared, id: NodeId) -> JsResult<()> {
    if read(shared, id, |d| d.element(id).is_some())? {
        Ok(())
    } else {
        Err(illegal())
    }
}

/// A name that cannot start an attribute in markup: empty, too long, or with a character that
/// ends or splits names (a deliberate subset of the DOM "valid name" check).
fn valid_attr_name(name: &str) -> Result<(), &'static str> {
    if name.is_empty() {
        return Err("the attribute name is empty");
    }
    if name.len() > MAX_ATTR_NAME_BYTES {
        return Err("the attribute name is too long");
    }
    let bad = |c: char| {
        c.is_ascii_whitespace() || c.is_control() || matches!(c, '/' | '>' | '<' | '=' | '"' | '\'')
    };
    if name.chars().any(bad) {
        return Err("the attribute name contains a forbidden character");
    }
    if name.starts_with(|c: char| c.is_ascii_digit() || matches!(c, '-' | '.')) {
        return Err("the attribute name starts with a forbidden character");
    }
    Ok(())
}

fn get_attribute(this: &JsValue, args: &[JsValue], ctx: &mut Context) -> JsResult<JsValue> {
    let (id, shared) = this_wrapper(this)?;
    require_element(&shared, id)?;
    let name = arg_string(args, 0, ctx)?;
    let v = read(&shared, id, |d| {
        d.element(id).and_then(|e| e.attr(&name)).map(str::to_owned)
    })?;
    Ok(string_or_null(v))
}

fn set_attribute(this: &JsValue, args: &[JsValue], ctx: &mut Context) -> JsResult<JsValue> {
    let (id, shared) = this_wrapper(this)?;
    require_element(&shared, id)?;
    let name = arg_string(args, 0, ctx)?;
    let value = arg_string(args, 1, ctx)?;
    valid_attr_name(&name).map_err(invalid_character)?;
    if value.len() > MAX_ATTR_VALUE_BYTES {
        return Err(JsNativeError::range()
            .with_message("the attribute value is too long")
            .into());
    }
    let mut doc = shared.doc.try_borrow_mut().map_err(|_| busy())?;
    let Some(e) = doc.element(id) else {
        return Err(stale());
    };
    if e.attrs.len() >= MAX_ATTRS_PER_ELEMENT && e.attr(&name).is_none() {
        return Err(JsNativeError::range()
            .with_message("the element has too many attributes")
            .into());
    }
    doc.set_attribute(id, &name, value);
    Ok(JsValue::undefined())
}

fn remove_attribute(this: &JsValue, args: &[JsValue], ctx: &mut Context) -> JsResult<JsValue> {
    let (id, shared) = this_wrapper(this)?;
    require_element(&shared, id)?;
    let name = arg_string(args, 0, ctx)?;
    let mut doc = shared.doc.try_borrow_mut().map_err(|_| busy())?;
    if doc.get(id).is_none() {
        return Err(stale());
    }
    doc.remove_attribute(id, &name);
    Ok(JsValue::undefined())
}

fn get_element_by_id(this: &JsValue, args: &[JsValue], ctx: &mut Context) -> JsResult<JsValue> {
    let (id, shared) = this_wrapper(this)?;
    let wanted = arg_string(args, 0, ctx)?;
    if wanted.is_empty() {
        return Ok(JsValue::null());
    }
    let found = read(&shared, id, |d| {
        d.descendants(id).take(MAX_ID_SCAN).find(|&n| {
            d.element(n)
                .is_some_and(|e| e.id() == Some(wanted.as_str()))
                && !d.in_template_contents(n)
        })
    })?;
    wrap_opt(&shared, found)
}

type Native = fn(&JsValue, &[JsValue], &mut Context) -> JsResult<JsValue>;

fn getter(ctx: &Context, f: Native) -> boa_engine::object::builtins::JsFunction {
    NativeFunction::from_fn_ptr(f).to_js_function(ctx.realm())
}

/// Builds the prototypes, wraps the document node and defines the global `document`.
pub(crate) fn install(ctx: &mut Context, doc: Rc<RefCell<Document>>) -> JsResult<Rc<Shared>> {
    let root = doc.try_borrow().map_err(|_| busy())?.root();

    let mut node_accessors: Vec<(JsString, Native)> = Vec::new();
    node_accessors.push((js_string!("nodeType"), |this, _, _| {
        let (id, shared) = this_wrapper(this)?;
        read(&shared, id, |d| JsValue::from(node_type(d.data(id))))
    }));
    node_accessors.push((js_string!("nodeName"), |this, _, _| {
        let (id, shared) = this_wrapper(this)?;
        read(&shared, id, |d| {
            JsValue::from(JsString::from(node_name(d.data(id)).as_str()))
        })
    }));
    node_accessors.push((js_string!("parentNode"), |this, _, _| {
        link(this, |d, id| d.node(id).parent())
    }));
    node_accessors.push((js_string!("firstChild"), |this, _, _| {
        link(this, |d, id| {
            d.node(id)
                .first_child()
                .filter(|&c| !matches!(d.data(c), NodeData::TemplateContents))
        })
    }));
    node_accessors.push((js_string!("nextSibling"), |this, _, _| {
        link(this, |d, id| d.node(id).next_sibling())
    }));
    node_accessors.push((js_string!("textContent"), |this, _, _| {
        let (id, shared) = this_wrapper(this)?;
        read(&shared, id, |d| string_or_null(text_content(d, id)))
    }));
    let mut b = ObjectInitializer::new(ctx);
    for (name, f) in node_accessors {
        let g = getter(b.context(), f);
        b.accessor(name, Some(g), None, Attribute::CONFIGURABLE);
    }
    let node = b.build();

    let mut b = ObjectInitializer::new(ctx);
    b.function(
        NativeFunction::from_fn_ptr(get_attribute),
        js_string!("getAttribute"),
        1,
    )
    .function(
        NativeFunction::from_fn_ptr(set_attribute),
        js_string!("setAttribute"),
        2,
    )
    .function(
        NativeFunction::from_fn_ptr(remove_attribute),
        js_string!("removeAttribute"),
        1,
    );
    let element = b.build();
    element.set_prototype(Some(node.clone()));

    let mut b = ObjectInitializer::new(ctx);
    let g = getter(b.context(), |this, _, _| {
        let (id, shared) = this_wrapper(this)?;
        let el = read(&shared, id, Document::document_element)?;
        wrap_opt(&shared, el)
    });
    b.accessor(
        js_string!("documentElement"),
        Some(g),
        None,
        Attribute::CONFIGURABLE,
    )
    .function(
        NativeFunction::from_fn_ptr(get_element_by_id),
        js_string!("getElementById"),
        1,
    );
    let document = b.build();
    document.set_prototype(Some(node.clone()));

    let shared = Rc::new(Shared {
        doc,
        map: RefCell::new(HashMap::new()),
        released: RefCell::new(Vec::new()),
        protos: Protos {
            node,
            element,
            document,
        },
    });
    let doc_obj = wrap(&shared, root)?;
    ctx.register_global_property(
        js_string!("document"),
        doc_obj,
        Attribute::READONLY | Attribute::NON_ENUMERABLE | Attribute::PERMANENT,
    )?;
    Ok(shared)
}
