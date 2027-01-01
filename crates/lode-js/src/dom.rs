//! Script wrappers over a [`lode_dom::Document`] (the "JS wrappers" section of
//! `docs/design/INVALIDATION_AND_NODE_IDS.md`) and the core DOM interfaces built on them. Not
//! wired into `lodestone` by this module: `JsContext::attach_document` is the only entry.
//! How to add a binding: `docs/design/JS_BINDINGS.md`.
//!
//! # Shape
//!
//! The document sits behind `Rc<RefCell<Document>>`, shared between the host and the wrappers.
//! A wrapper is a native object holding the node's [`NodeId`] (index and generation) and a handle
//! to that document; it owns no tree data. Every access goes through [`Document::get`], so a
//! wrapper whose node was freed throws a `DOMException` (`InvalidStateError`) and never reads a
//! slot that was reused. The document is borrowed only inside native calls, never across a call
//! back into script, and a borrow that fails (the host holds the document) is an
//! `InvalidStateError` too.
//!
//! # Identity
//!
//! The same live node always yields the same JS object: [`Shared`] keeps a map from `NodeId` to a
//! *weak* pointer ([`WeakGc`]) of the wrapper, so the map does not keep wrappers alive. (Boa does
//! not let a crate that forbids `unsafe` weak-reference a `JsObject` directly, so the weak pointer
//! is to a small traced cell that the wrapper owns and that points back at the wrapper; the cycle
//! is collectable.)
//!
//! A wrapper that script has changed is kept with its node's tree: see [`changed`].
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
//! pinned exactly once. A collection object (`HTMLCollection`, `NodeList`) pins what it needs to
//! stay valid (the root of a live collection, every node of a static one) and releases those
//! pins through the same list.
//!
//! # Interfaces
//!
//! Prototype chains (constructors are global, calling one throws `TypeError: Illegal
//! constructor`):
//!
//! ```text
//! HTMLElement.prototype -> Element.prototype  -> Node.prototype -> Object.prototype
//! Text.prototype, Comment.prototype -> CharacterData.prototype  -> Node.prototype
//! Document.prototype, DocumentType.prototype                    -> Node.prototype
//! HTMLCollection.prototype, NodeList.prototype                  -> Object.prototype
//! DOMException.prototype                                        -> Error.prototype
//! ```
//!
//! | Where | Members |
//! |---|---|
//! | global | `window`, `self` (the global object, so `window === globalThis`), `document`; the interface objects above; `DOMException`; with a windows host, `parent`, `top`, `frames`, `length`, `postMessage` (see [`windows`]) |
//! | `Node` | constants `ELEMENT_NODE` ... `NOTATION_NODE`; `nodeType`, `nodeName`, `parentNode`, `firstChild`, `nextSibling`, `textContent` (get and set); `appendChild`, `insertBefore`, `removeChild`, `replaceChild` |
//! | `Element` | `getAttribute`, `setAttribute`, `removeAttribute`, `getElementsByTagName`, `getElementsByClassName`, `querySelector`, `querySelectorAll`, `remove` |
//! | `CharacterData`, `DocumentType` | `remove` |
//! | `Document` | `documentElement`, `getElementById`, `getElementsByTagName`, `getElementsByClassName`, `querySelector`, `querySelectorAll`, `createElement`, `createTextNode`, `createComment` |
//! | `HTMLCollection` | `length`, `item`, indexed access, iteration (a live view) |
//! | `NodeList` | `length`, `item`, indexed access, `forEach`, `values`, iteration (a static list) |
//!
//! `DocumentFragment` and `template.content` form separate lookup roots. Live `children`
//! and `childNodes` collections use the same pinned source as document collections.
//! Iteration walks a snapshot taken when the iterator is created. See `traversal`,
//! `tree` and `document` for the additional members and lifecycle events.
//!
//! # Caps
//!
//! [`MAX_ATTR_NAME_BYTES`], [`MAX_ATTR_VALUE_BYTES`], [`MAX_ATTRS_PER_ELEMENT`]
//! (attributes), [`MAX_DOC_NODES`] (live nodes a script can grow the document to),
//! [`MAX_TEXT_BYTES`] (one text or comment node), [`MAX_TREE_DEPTH`] (nesting a script can
//! build) and [`MAX_SELECTOR_BYTES`]. All mutations go through [`Document`]'s mutation API, so
//! the mutation log sees them.

mod aria;
mod canvas;
mod capture;
mod changed;
mod collections;
pub mod cssom;
pub(crate) mod custom;
mod devices;
mod dialogs;
mod document;
mod elements;
mod errors;
pub mod fonts;
pub mod interaction;
pub mod permissions;
mod tables;
mod timeline;
mod transferables;
pub use document::ReadyState;
pub use scripts::{InlineGate, InlineScript};
pub(crate) use timeline::navigation_phase;
pub use timeline::{ResourcePhases, ResourceTiming};
mod channels;
mod event_handlers;
mod event_types;
mod events;
pub(crate) use events::performance_object;
mod extras;
pub mod fetch;
mod forms;
mod geometry;
mod idl;
mod idle;
mod image;
mod inline_style;
mod interfaces;
pub(crate) mod layers;
pub mod lazy;
mod legacy;
mod lookup;
mod markup;
mod matrix;
mod media;
mod mime;
mod named_window;
pub mod navigation;
mod node;
mod numeric;
pub(crate) mod observer;
mod peripherals;
mod platform;
mod touch;
mod xpath;
pub use touch::TouchPoint;
mod positions;
mod pseudo;
mod reflection;
pub(crate) mod reporting;
pub use reporting::PolicyViolation;
mod motion;
mod scripts;
mod shadow;
mod sheets;
mod string_list;
mod text_directive;
pub(crate) use sheets::module_sheet;
pub mod storage;
mod svg;
mod traversal;
mod tree;
pub(crate) mod trusted;
pub use trusted::{
    MAX_CREATED_POLICIES, MAX_TRUSTED_SCRIPT_BYTES, MAX_TRUSTED_SCRIPTS, TrustedTypesPolicy,
    TrustedTypesReport,
};
pub(crate) mod web;
pub use web::{encode_text, encodes};
pub mod windows;
pub mod workers;
mod written;

use std::cell::{Ref, RefCell, RefMut};
use std::collections::HashMap;
use std::rc::{Rc, Weak};

use boa_engine::native_function::{Replied, Reply};
use boa_engine::object::ConstructorBuilder;
use boa_engine::property::Attribute;
use boa_engine::{
    Context, JsData, JsError, JsNativeError, JsObject, JsResult, JsString, JsValue, NativeFunction,
    js_string,
};
use boa_gc::{Finalize, Gc, GcRefCell, Trace, Tracer, WeakGc};
use lode_dom::{Document, Namespace, NodeData, NodeId};

pub(crate) use errors::describe as describe_exception;
pub use event_handlers::{HANDLER_EVENTS, is_handler_attribute};
pub use event_types::{HostAnimation, HostEvent, HostEventKind};
pub use events::{
    EventReports, HostTarget, MAX_DISPATCH_DEPTH, MAX_EVENT_TYPE_BYTES, MAX_LISTENERS_PER_TARGET,
    MAX_LISTENERS_TOTAL, MAX_PENDING_REPORTS,
};

/// Longest attribute name `setAttribute` accepts, in bytes.
pub const MAX_ATTR_NAME_BYTES: usize = 1024;
/// Longest attribute value `setAttribute` accepts, in bytes.
pub const MAX_ATTR_VALUE_BYTES: usize = 1 << 20;
/// Most attributes `setAttribute` lets an element hold.
pub const MAX_ATTRS_PER_ELEMENT: usize = 1024;
/// Most live nodes (counting detached ones the host has not collected yet) the document may hold
/// when script creates another; `createElement` and friends then throw `QuotaExceededError`.
pub const MAX_DOC_NODES: usize = 1_000_000;
/// Longest text or comment data script can create or set, in bytes.
pub const MAX_TEXT_BYTES: usize = 1 << 24;
/// Deepest tree script can build, counted in nodes on the longest root-to-leaf path (the HTML
/// parser's open-element stack cap is 512, and layout is recursive); an insertion that would
/// exceed it throws `HierarchyRequestError`.
pub const MAX_TREE_DEPTH: usize = 512;
/// Longest selector text `querySelector` and `querySelectorAll` accept, in bytes.
pub const MAX_SELECTOR_BYTES: usize = 1 << 16;
/// Maximum UTF-8 input to one HTML fragment insertion or `DOMParser` call. Templating code on
/// real sites inserts well over 16 KiB at once; node, depth and expanded-data caps still apply.
pub const MAX_MARKUP_BYTES: usize = 4 << 20;
/// Maximum bytes in the expanded data of one fragment.
pub const MAX_FRAGMENT_BYTES: usize = 4 << 20;
/// Maximum bytes of namespace URIs on the names of one XML document.
pub const MAX_NAMESPACE_BYTES: usize = 1 << 20;
/// Maximum bytes in one serialized HTML string: scripts read the markup of a whole page, which
/// is several MiB on a news site's front page.
pub const MAX_SERIALIZED_BYTES: usize = MAX_TEXT_BYTES;
/// Maximum live documents created by DOMParser in one realm.
pub const MAX_PARSED_DOCUMENTS: usize = 256;
/// The live documents that DOMParser may have created in one realm whatever their size. With
/// more, all of them together hold at most [`MAX_DOC_NODES`] nodes.
pub const MAX_LARGE_PARSED_DOCUMENTS: usize = 16;

/// What the host needs from the event machinery (see `events.rs`), as plain functions so that
/// `JsContext` does not reach into [`Shared`].
pub(crate) mod host {
    use super::*;

    pub(crate) fn set_limits(shared: &Shared, limits: crate::Limits) {
        shared.events.set_limits(limits);
    }

    pub(crate) fn set_inline_allowed(shared: &Shared, allowed: bool) {
        shared.events.set_inline_allowed(allowed);
    }

    pub(crate) fn take_reports(shared: &Shared) -> EventReports {
        shared.events.take_reports()
    }

    /// Ends dispatches a runaway left open; see `EventsShared::abort`.
    pub(crate) fn abort(shared: &Shared) {
        shared.events.abort();
    }

    /// `(targets with listeners in the store, listeners in the store)`.
    pub(crate) fn store_counts(shared: &Shared) -> (usize, usize) {
        events::store_counts(shared)
    }

    pub(crate) fn blocks(shared: &Shared, types: &[&str], passive_too: bool) -> bool {
        events::blocks(shared, types, passive_too)
    }

    pub(crate) fn blocking_nodes(shared: &Shared, types: &[&str]) -> Option<Vec<lode_dom::NodeId>> {
        events::blocking_nodes(shared, types)
    }

    pub(crate) fn listener_total(shared: &Shared) -> usize {
        shared.events.total()
    }

    pub(crate) fn purge(shared: &Shared) {
        events::purge_stale(shared, true);
    }

    /// Queues the trusted event for [`HOST_ENTRY`]; false when no listener is on its path.
    pub(crate) use events::Listened;

    pub(crate) fn prepare(
        shared: &Rc<Shared>,
        ctx: &mut Context,
        target: HostTarget,
        event: &HostEvent,
    ) -> JsResult<Option<Listened>> {
        events::listened_host(shared, ctx, target, event)
    }

    pub(crate) fn create(
        shared: &Rc<Shared>,
        ctx: &mut Context,
        listened: Listened,
        event: &HostEvent,
    ) -> JsResult<()> {
        events::create_host(shared, ctx, listened, event)
    }

    /// The global the host calls to run a prepared event.
    pub(crate) const HOST_ENTRY: &str = events::HOST_ENTRY;
}

/// The weakly referenced part of a wrapper: a cell that points back at the wrapper object.
#[derive(Trace, Finalize)]
pub(super) struct WrapCell {
    pub(super) obj: GcRefCell<Option<JsObject>>,
}

impl WrapCell {
    /// Lets go of the wrapper, when its context goes. The engine breaks the ring of a cell and
    /// its wrapper for the objects in its heap, but a wrapper that no script ever got is not
    /// there, and would keep its document for good.
    pub(super) fn close(weak: &WeakGc<Self>) {
        if let Some(cell) = weak.upgrade() {
            let obj = cell.obj.borrow_mut().take();
            drop(obj);
        }
    }
}

/// The prototype objects the wrappers and the host-created objects need.
struct Protos {
    attributes: traversal::Attributes,
    node: JsObject,
    element: JsObject,
    svg_element: JsObject,
    mathml_element: JsObject,
    html_element: JsObject,
    extra_html: HashMap<&'static str, JsObject>,
    /// The interfaces of the SVG elements that have one of their own.
    extra_svg: HashMap<&'static str, JsObject>,
    input: JsObject,
    textarea: JsObject,
    select: JsObject,
    option: JsObject,
    button: JsObject,
    fieldset: JsObject,
    output: JsObject,
    object: JsObject,
    form: JsObject,
    script: JsObject,
    link: JsObject,
    style_element: JsObject,
    details: JsObject,
    dialog: JsObject,
    canvas: JsObject,
    iframe: JsObject,
    text: JsObject,
    comment: JsObject,
    cdata_section: JsObject,
    processing_instruction: JsObject,
    document: JsObject,
    xml_document: JsObject,
    html_document: JsObject,
    /// `Window.prototype`, the prototype of the global object.
    window: JsObject,
    doctype: JsObject,
    fragment: JsObject,
    shadow_root: JsObject,
    template: JsObject,
    dom_exception: JsObject,
    html_collection: JsObject,
    html_all_collection: JsObject,
    node_list: JsObject,
    /// `DOMStringList.prototype`.
    dom_string_list: JsObject,
    dom_rect: JsObject,
    style_decl: JsObject,
    /// `CSSPseudoElement.prototype`.
    pseudo_element: JsObject,
    /// `EventTarget.prototype`.
    event_target: JsObject,
    events: event_types::EventProtos,
}

/// What the wrappers of one document share. See the module documentation.
pub(crate) struct Shared {
    ready: std::cell::Cell<ReadyState>,
    opened: std::cell::Cell<bool>,
    xml: std::cell::Cell<Option<&'static str>>,
    charset: std::cell::Cell<&'static str>,
    referrer: RefCell<String>,
    doc: Rc<RefCell<Document>>,
    map: RefCell<lode_dom::NodeMap<WeakGc<WrapCell>>>,
    /// The `CSSPseudoElement` objects of the document, by originating element and pseudo type.
    pseudo_map: RefCell<HashMap<(NodeId, cssom::PseudoKind), WeakGc<WrapCell>>>,
    changed: changed::Changed,
    /// Static lists can follow an adopted node before its first wrapper exists.
    snapshots: collections::snapshot::Pins,
    /// The contexts whose mutation observers watch the document.
    observed: observer::Watchers,
    cursors: positions::Cursors,
    controls: collections::controls::Controls,
    members: collections::members::Members,
    tokens: reflection::TokenCache,
    selectors: lookup::Selectors,
    insertion: RefCell<written::InsertionPoint>,
    /// Nodes whose wrapper (or collection) was finalized and whose pin is still held.
    released: RefCell<Vec<NodeId>>,
    scripts: RefCell<scripts::Created>,
    protos: Rc<Protos>,
    /// Only the page has a registry. Inert documents share its prototypes,
    /// but have independent node ids, wrappers and pin release queues.
    /// The page's template fragments share one inert owner. It participates
    /// in the same live document quota as DOMParser documents.
    template_owner: std::cell::OnceCell<Rc<Shared>>,
    parsed: Option<RefCell<Vec<Weak<Shared>>>>,
    /// The page lease for geometry and computed style (see [`cssom`]); unset until the host
    /// attaches a slot.
    layout: RefCell<Option<cssom::LayoutSlot>>,
    /// Only browsing contexts have navigation. An inert document can retain
    /// display addresses without retaining its source or any host handles.
    navigation: RefCell<Option<Rc<RefCell<navigation::Navigation>>>>,
    address: std::cell::OnceCell<Box<markup::address::Address>>,
    storage: RefCell<Option<Rc<dyn storage::StorageHost>>>,
    /// The other windows (see [`windows`]); no host until one is attached.
    windows: RefCell<windows::Windows>,
    /// The `iframe` of the page whose blank document this is (see [`windows::blank`]).
    frame: std::cell::Cell<Option<NodeId>>,
    names: named_window::Names,
    texts: node::Texts,
    events: events::EventsShared,
}

impl Shared {
    fn new(
        ctx: &Context,
        doc: Rc<RefCell<Document>>,
        protos: Rc<Protos>,
        active: bool,
    ) -> Rc<Self> {
        let events = events::EventsShared::new(ctx);
        events.set_inline_allowed(active);
        Rc::new(Self {
            ready: std::cell::Cell::new(ReadyState::Complete),
            opened: std::cell::Cell::new(false),
            xml: Default::default(),
            charset: std::cell::Cell::new("UTF-8"),
            referrer: RefCell::default(),
            doc,
            map: RefCell::new(Default::default()),
            pseudo_map: RefCell::new(Default::default()),
            changed: Default::default(),
            snapshots: Default::default(),
            observed: Default::default(),
            cursors: Default::default(),
            controls: Default::default(),
            members: Default::default(),
            tokens: Default::default(),
            selectors: Default::default(),
            insertion: Default::default(),
            released: RefCell::new(Vec::new()),
            scripts: RefCell::default(),
            protos,
            template_owner: Default::default(),
            parsed: active.then(RefCell::default),
            layout: RefCell::new(None),
            navigation: RefCell::new(None),
            address: Default::default(),
            storage: RefCell::new(None),
            windows: RefCell::default(),
            frame: std::cell::Cell::new(None),
            names: Default::default(),
            texts: Default::default(),
            events,
        })
    }

    fn scripting(&self) -> bool {
        self.parsed.is_some()
    }

    /// Releases the pins of finalized wrappers and drops dead identity-map entries.
    pub(crate) fn sweep(&self) {
        if let Some(parsed) = &self.parsed {
            parsed.borrow_mut().retain(|weak| {
                let Some(child) = weak.upgrade() else {
                    return false;
                };
                child.sweep();
                if let Ok(mut doc) = child.doc.try_borrow_mut() {
                    doc.collect();
                }
                true
            });
        }
        windows::blank::sweep(self);
        events::purge_stale(self, false);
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
        self.pseudo_map
            .borrow_mut()
            .retain(|_, w| w.is_upgradable());
        self.snapshots.sweep();
    }

    /// Undoes what holds the document in a ring with its own wrappers and listeners, before the
    /// context is dropped: see [`WrapCell::close`].
    pub(crate) fn close(&self) {
        if let Some(parsed) = &self.parsed {
            let parsed = std::mem::take(&mut *parsed.borrow_mut());
            for child in parsed.iter().filter_map(Weak::upgrade) {
                child.close();
            }
            self.protos.attributes.close();
        }
        self.windows.borrow_mut().close();
        let map = std::mem::take(&mut *self.map.borrow_mut());
        map.values().for_each(WrapCell::close);
        let pseudo = std::mem::take(&mut *self.pseudo_map.borrow_mut());
        pseudo.values().for_each(WrapCell::close);
        self.events.close();
    }

    /// The cell with the document.
    #[cfg(test)]
    pub(crate) fn document(&self) -> Rc<RefCell<Document>> {
        self.doc.clone()
    }

    /// Attaches the page lease slot; false if one is attached already.
    pub(crate) fn attach_layout(&self, slot: cssom::LayoutSlot) -> bool {
        let mut s = self.layout.borrow_mut();
        if s.is_some() {
            return false;
        }
        *s = Some(slot);
        true
    }

    /// Entries of the identity map (live and dead-but-not-swept), for tests and diagnostics.
    pub(crate) fn map_len(&self) -> usize {
        self.map.borrow().len()
    }

    /// A `DOMException` named `name`, ready to throw.
    fn exc(&self, name: &str, message: impl Into<String>) -> JsError {
        errors::exception(&self.protos.dom_exception, name, message)
    }

    fn stale(&self) -> JsError {
        self.exc("InvalidStateError", "the node no longer exists")
    }

    fn busy(&self) -> JsError {
        self.exc(
            "InvalidStateError",
            "the document is being modified by the host",
        )
    }

    /// The document, for reading.
    fn doc(&self) -> JsResult<Ref<'_, Document>> {
        self.doc.try_borrow().map_err(|_| self.busy())
    }

    /// The document, for writing.
    fn doc_mut(&self) -> JsResult<RefMut<'_, Document>> {
        self.doc.try_borrow_mut().map_err(|_| self.busy())
    }

    /// Queues `ids` for unpinning at the next sweep (from a finalizer: never touches the
    /// document).
    fn release_later(&self, ids: &[NodeId]) {
        if let Ok(mut r) = self.released.try_borrow_mut() {
            r.extend_from_slice(ids);
        }
    }
}

/// The native data of a node wrapper.
#[derive(JsData)]
struct NodeWrapper {
    id: NodeId,
    shared: Rc<Shared>,
    // Weak attribute wrappers, allocated on first use.
    attributes: Option<Box<traversal::Watched>>,
    // The objects that stand for parts of the element, made on first use.
    parts: Option<Box<Parts>>,
    /// Keeps the weak map's target alive exactly as long as the wrapper.
    #[allow(dead_code)]
    cell: Gc<WrapCell>,
}

/// What an element's wrapper hands out again and again. Each object holds the wrapper in turn; the
/// collector sees both ways.
#[derive(Default, Trace, Finalize)]
struct Parts {
    /// The event listeners of a node in a document without a window.
    listeners: Option<events::Held>,
    style: Option<JsObject>,
    /// By `reflection::ATTRIBUTES`.
    tokens: [Option<JsObject>; 7],
    dataset: Option<JsObject>,
    children: Option<JsObject>,
    child_nodes: Option<JsObject>,
    all: Option<JsObject>,
}

/// The part `which` of the element with the wrapper `this`, made by `make` the first time.
fn part(
    this: &JsValue,
    ctx: &mut Context,
    which: impl Fn(&mut Parts) -> &mut Option<JsObject>,
    make: impl FnOnce(&mut Context) -> JsResult<JsObject>,
) -> JsResult<JsValue> {
    let element = this.object().ok_or_else(illegal)?;
    let wrapper = || element.downcast_mut::<NodeWrapper>().ok_or_else(illegal);
    if let Some(parts) = &mut wrapper()?.parts
        && let Some(known) = which(parts)
    {
        return Ok(known.clone().into());
    }
    let made = make(ctx)?;
    *which(wrapper()?.parts.get_or_insert_default()) = Some(made.clone());
    Ok(made.into())
}

impl Trace for NodeWrapper {
    fn trace(&self, tracer: &mut Tracer<'_, '_>) {
        self.attributes.trace(tracer);
        self.parts.trace(tracer);
        self.cell.trace(tracer);
        self.shared.reach_changed(self.id, tracer);
    }

    fn run_finalizer(&self) {
        self.finalize();
        self.attributes.run_finalizer();
        self.parts.run_finalizer();
        self.cell.run_finalizer();
    }
}

impl Finalize for NodeWrapper {
    fn finalize(&self) {
        // Only record the id: see "Pins" in the module documentation.
        self.shared.release_later(&[self.id]);
    }
}

fn illegal() -> JsError {
    JsNativeError::typ()
        .with_message("Illegal invocation")
        .into()
}

fn type_error(message: impl Into<String>) -> JsError {
    JsNativeError::typ().with_message(message.into()).into()
}

fn invalid_character(shared: &Shared, what: &str) -> JsError {
    shared.exc("InvalidCharacterError", what)
}

/// The node and shared state of a wrapper `this`.
fn this_wrapper(this: &JsValue) -> JsResult<(NodeId, Rc<Shared>)> {
    let obj = this.object().ok_or_else(illegal)?;
    let w = obj.downcast_ref::<NodeWrapper>().ok_or_else(illegal)?;
    Ok((w.id, w.shared.clone()))
}

/// [`this_wrapper`] for a receiver that must be an element (`Illegal invocation` otherwise).
fn this_element(this: &JsValue) -> JsResult<(NodeId, Rc<Shared>)> {
    let (id, shared) = this_wrapper(this)?;
    if read(&shared, id, |d| d.element(id).is_some())? {
        Ok((id, shared))
    } else {
        Err(illegal())
    }
}

/// [`this_wrapper`] for a receiver that must be the document node.
fn this_document(this: &JsValue) -> JsResult<(NodeId, Rc<Shared>)> {
    let (id, shared) = this_wrapper(this)?;
    if read(&shared, id, |d| matches!(d.data(id), NodeData::Document))? {
        Ok((id, shared))
    } else {
        Err(illegal())
    }
}

/// [`this_wrapper`] for a receiver that must be an element or the document (the receivers of the
/// lookup methods).
fn this_parent_node(this: &JsValue) -> JsResult<(NodeId, Rc<Shared>)> {
    let (id, shared) = this_wrapper(this)?;
    if read(&shared, id, |d| {
        matches!(
            d.data(id),
            NodeData::Document
                | NodeData::Element(_)
                | NodeData::TemplateContents
                | NodeData::ShadowRoot(_)
        )
    })? {
        Ok((id, shared))
    } else {
        Err(illegal())
    }
}

/// The node a method argument must be: a wrapper of the same document, else a `TypeError` (not a
/// node) or `WrongDocumentError` (a node of another document).
fn arg_node(shared: &Rc<Shared>, v: &JsValue, what: &str) -> JsResult<NodeId> {
    let obj = v
        .object()
        .ok_or_else(|| type_error(format!("{what} is not of type 'Node'")))?;
    let w = obj
        .downcast_ref::<NodeWrapper>()
        .ok_or_else(|| type_error(format!("{what} is not of type 'Node'")))?;
    if !Rc::ptr_eq(&w.shared, shared) {
        return Err(shared.exc("WrongDocumentError", "the node belongs to another document"));
    }
    Ok(w.id)
}

/// [`arg_node`] for a nullable parameter: `null` and `undefined` are `None`.
fn arg_node_opt(shared: &Rc<Shared>, v: Option<&JsValue>, what: &str) -> JsResult<Option<NodeId>> {
    match v {
        None => Ok(None),
        Some(v) if v.is_null_or_undefined() => Ok(None),
        Some(v) => arg_node(shared, v, what).map(Some),
    }
}

/// Reads the document for the node `id`; a freed node is a JS error.
fn read<R>(shared: &Shared, id: NodeId, f: impl FnOnce(&Document) -> R) -> JsResult<R> {
    let doc = shared.doc()?;
    if doc.get(id).is_none() {
        return Err(shared.stale());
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
        let mut doc = shared.doc_mut()?;
        let p = &shared.protos;
        let proto = match doc.get(id).map(|n| n.data()) {
            None => return Err(shared.stale()),
            // Prefixed XHTML elements retain their qualified name in the XML
            // arena. Interface selection uses the namespace and local name.
            Some(NodeData::Element(e))
                if e.namespace == Namespace::Html
                    || (e.namespace == Namespace::Xml
                        && doc.xml_namespace(id) == Some(markup::xml::XHTML)) =>
            {
                match node::local_name(e) {
                    "input" => &p.input,
                    "textarea" => &p.textarea,
                    "select" => &p.select,
                    "option" => &p.option,
                    "button" => &p.button,
                    "fieldset" => &p.fieldset,
                    "output" => &p.output,
                    "object" => &p.object,
                    "form" => &p.form,
                    "script" => &p.script,
                    "link" => &p.link,
                    "style" => &p.style_element,
                    "details" => &p.details,
                    "dialog" => &p.dialog,
                    "canvas" => &p.canvas,
                    "iframe" => &p.iframe,
                    "template" => &p.template,
                    tag => p.extra_html.get(tag).unwrap_or_else(|| {
                        if idl::is_plain(tag) {
                            &p.html_element
                        } else {
                            &p.extra_html["?"]
                        }
                    }),
                }
            }
            Some(NodeData::Element(e)) if e.namespace == Namespace::Svg => {
                p.extra_svg.get(e.name.as_str()).unwrap_or(&p.svg_element)
            }
            Some(NodeData::Element(e)) if e.namespace == Namespace::MathMl => &p.mathml_element,
            Some(NodeData::Element(_)) => &p.element,
            Some(NodeData::Text(_)) if doc.is_cdata_section(id) => &p.cdata_section,
            Some(NodeData::Text(_)) => &p.text,
            Some(NodeData::Comment(_)) => &p.comment,
            Some(NodeData::Document) if shared.xml.get().is_some() => &p.xml_document,
            Some(NodeData::Document) => &p.html_document,
            Some(NodeData::Doctype { .. }) => &p.doctype,
            Some(NodeData::ProcessingInstruction { .. }) => &p.processing_instruction,
            Some(NodeData::TemplateContents) => &p.fragment,
            Some(NodeData::ShadowRoot(_)) => &p.shadow_root,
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
            attributes: None,
            parts: None,
            cell: cell.clone(),
        },
    );
    *cell.obj.borrow_mut() = Some(obj.clone());
    shared.map.borrow_mut().insert(id, WeakGc::new(&cell));
    Ok(obj.into())
}

/// [`wrap`] for native code that keeps the wrapper to itself. A wrapper gets its place in the heap
/// when script gets it, and before that the collector cannot see that it and its [`WrapCell`]
/// refer to nothing but each other: they would keep their document for good.
fn wrap_inside(shared: &Rc<Shared>, id: NodeId, ctx: &mut Context) -> JsResult<JsValue> {
    let wrapper = wrap(shared, id)?;
    if let Some(object) = wrapper.object() {
        object.is_extensible(ctx)?;
    }
    Ok(wrapper)
}

/// The prototype of the interface `name`. For the installation, before any page script.
fn prototype(ctx: &mut Context, name: &'static str) -> JsResult<JsObject> {
    let class = ctx.global_object().get(JsString::from(name), ctx)?;
    let class = class.as_object().ok_or_else(illegal)?;
    let proto = class.get(js_string!("prototype"), ctx)?;
    proto.as_object().ok_or_else(illegal)
}

fn wrap_opt(shared: &Rc<Shared>, id: Option<NodeId>) -> JsResult<JsValue> {
    match id {
        Some(id) => wrap(shared, id),
        None => Ok(JsValue::null()),
    }
}

/// Argument `i` converted to a string (`undefined` becomes `"undefined"`, like WebIDL).
fn arg_string(args: &[JsValue], i: usize, ctx: &mut Context) -> JsResult<String> {
    Ok(args
        .get(i)
        .cloned()
        .unwrap_or_default()
        .to_string(ctx)?
        .to_std_string_escaped())
}

/// Argument `i` as a string, with the WebIDL `TypeError` when the call has fewer arguments.
fn arg_string_required(
    args: &[JsValue],
    i: usize,
    ctx: &mut Context,
    method: &str,
) -> JsResult<String> {
    if args.len() <= i {
        return Err(type_error(format!(
            "Failed to execute '{method}': {} argument{} required, but only {} present.",
            i + 1,
            if i == 0 { "" } else { "s" },
            args.len()
        )));
    }
    arg_string(args, i, ctx)
}

fn string_or_null(s: Option<String>) -> JsValue {
    s.map_or(JsValue::null(), |s| JsString::from(s.as_str()).into())
}

/// The signature of a native method or accessor.
type Native = fn(&JsValue, &[JsValue], &mut Context) -> JsResult<JsValue>;

/// An interface being defined: the helpers below add members to it.
type Builder<'a> = ConstructorBuilder<'a>;

/// Adds the method `name` (`length` declared parameters) to the interface's prototype.
fn method(b: &mut Builder<'_>, name: &'static str, length: usize, f: Native) {
    shown_method(b, observer::native(f), name, length);
}

/// A method of an interface is enumerable (Web IDL §3.7.7), which `ConstructorBuilder::method`
/// does not make it.
fn shown_method(b: &mut Builder<'_>, f: NativeFunction, name: &'static str, length: usize) {
    let function = function(b, f, name, length);
    b.property(JsString::from(name), function, Attribute::all());
}

/// [`shown_method`] on the constructor.
fn shown_static(b: &mut Builder<'_>, f: NativeFunction, name: &'static str, length: usize) {
    let function = function(b, f, name, length);
    b.static_property(JsString::from(name), function, Attribute::all());
}

fn function(
    b: &mut Builder<'_>,
    f: NativeFunction,
    name: &'static str,
    length: usize,
) -> boa_engine::object::builtins::JsFunction {
    boa_engine::object::FunctionObjectBuilder::new(b.context().realm(), f)
        .name(JsString::from(name))
        .length(length)
        .build()
}

/// The `get` or `set` function of the attribute `name`, with the name and the length it has by
/// Web IDL (§3.7.6).
fn half(
    ctx: &Context,
    f: NativeFunction,
    part: &str,
    name: &str,
) -> boa_engine::object::builtins::JsFunction {
    boa_engine::object::FunctionObjectBuilder::new(ctx.realm(), f)
        .name(JsString::from([part, " ", name].concat()))
        .length(usize::from(part == "set"))
        .build()
}

/// Adds a read-only accessor to the interface's prototype.
fn getter(b: &mut Builder<'_>, name: &'static str, get: Native) {
    let g = half(b.context(), NativeFunction::from_fn_ptr(get), "get", name);
    b.accessor(
        JsString::from(name),
        Some(g),
        None,
        Attribute::CONFIGURABLE | Attribute::ENUMERABLE,
    );
}

/// [`getter`] with an answer for a node that needs no script context: `None` leaves it to `get`,
/// which must answer the same.
fn quick_getter(
    b: &mut Builder<'_>,
    name: &'static str,
    get: NativeFunction,
    quick: impl Fn(&NodeWrapper, &Document, Reply<'_, '_>) -> Option<Replied> + Copy + 'static,
) {
    let get = half(b.context(), quick_function(get, quick), "get", name);
    let flags = Attribute::CONFIGURABLE | Attribute::ENUMERABLE;
    b.accessor(JsString::from(name), Some(get), None, flags);
}

/// `get` asking `quick` first, as [`quick_getter`] says.
fn quick_function(
    get: NativeFunction,
    quick: impl Fn(&NodeWrapper, &Document, Reply<'_, '_>) -> Option<Replied> + Copy + 'static,
) -> NativeFunction {
    get.with_quick(move |this, reply| {
        let wrapper = this.downcast_ref::<NodeWrapper>()?;
        let doc = wrapper.shared.doc.try_borrow().ok()?;
        doc.get(wrapper.id)?;
        quick(&wrapper, &doc, reply)
    })
}

/// Answers with the wrapper of a node, or null: only a node that has one already.
fn quick_wrap(shared: &Shared, id: Option<NodeId>, reply: Reply<'_, '_>) -> Option<Replied> {
    let Some(id) = id else {
        return Some(reply.null());
    };
    let cell = shared.map.borrow().get(&id)?.upgrade()?;
    let wrapper = cell.obj.borrow();
    reply.object(wrapper.as_ref()?)
}

/// Finds a node from another.
type Pick = dyn Fn(&Document, NodeId) -> Option<NodeId>;

/// A getter of the node that `pick` finds, or null. `get` is the one for what is no node, or has
/// no wrapper yet.
fn link_getter(
    b: &mut Builder<'_>,
    name: &'static str,
    get: fn(&JsValue, &Pick) -> JsResult<JsValue>,
    pick: impl Fn(&Document, NodeId) -> Option<NodeId> + Copy + 'static,
) {
    let slow = NativeFunction::from_copy_closure(move |this, _, _| get(this, &pick));
    quick_getter(b, name, slow, move |node, doc, reply| {
        quick_wrap(&node.shared, pick(doc, node.id), reply)
    });
}

/// Adds a read-write accessor to the interface's prototype.
fn accessor(b: &mut Builder<'_>, name: &'static str, get: Native, set: Native) {
    accessor_with(b, name, NativeFunction::from_fn_ptr(get), set);
}

fn accessor_with(b: &mut Builder<'_>, name: &'static str, get: NativeFunction, set: Native) {
    let g = half(b.context(), get, "get", name);
    let s = half(b.context(), observer::native(set), "set", name);
    b.accessor(
        JsString::from(name),
        Some(g),
        Some(s),
        Attribute::CONFIGURABLE | Attribute::ENUMERABLE,
    );
}

/// Builds the interface objects, wraps the document node and defines the globals `document`,
/// `window` and `self`.
/// Whether a member that no script can delete from a window stays: a worker, which has the same
/// bindings over an empty document, deletes what only windows have (see `workers`).
fn fixed(ctx: &Context) -> Attribute {
    if ctx.get_data::<workers::Realm>().is_some() {
        Attribute::CONFIGURABLE
    } else {
        Attribute::PERMANENT
    }
}

pub(crate) fn install(ctx: &mut Context, doc: Rc<RefCell<Document>>) -> JsResult<Rc<Shared>> {
    let root = doc
        .try_borrow()
        .map_err(|_| {
            JsError::from(
                JsNativeError::error()
                    .with_message("InvalidStateError: the document is being modified by the host"),
            )
        })?
        .root();
    let protos = Rc::new(interfaces::install(ctx)?);
    let rule_style = inline_style::install(ctx)?;
    collections::install(ctx)?;
    let shared = Shared::new(ctx, doc, protos.clone(), true);
    windows::names::attached(ctx, &shared);
    events::finish_install(ctx, &shared)?;
    let doc_obj = wrap(&shared, root)?;
    let fixed = fixed(ctx);
    ctx.register_global_property(
        js_string!("document"),
        doc_obj,
        Attribute::READONLY | Attribute::NON_ENUMERABLE | fixed,
    )?;
    let window = windows::names::window(ctx);
    ctx.register_global_property(
        js_string!("window"),
        window.clone(),
        Attribute::READONLY | Attribute::NON_ENUMERABLE | fixed,
    )?;
    ctx.register_global_property(
        js_string!("self"),
        window,
        Attribute::WRITABLE | Attribute::NON_ENUMERABLE | Attribute::CONFIGURABLE,
    )?;
    platform::lifecycle(ctx)?;
    named_window::install(ctx, &protos.window, &protos.event_target)?;
    platform::navigator(ctx)?;
    let matrix = matrix::install(ctx)?;
    // Before any page script: the DOM's primordials for the lazy bindings are captured here.
    let lazy = lazy::Lazy::extend_with_dom(ctx, matrix, rule_style)?;
    reflection::install(ctx, &lazy, &protos)?;
    media::install(ctx, &lazy)?;
    let view = geometry::install(ctx, &lazy, &protos.element, &protos.pseudo_element)?;
    forms::install(ctx, &lazy, &protos)?;
    tables::install(ctx, &lazy, &protos)?;
    let (nodes, ranges) = platform::install(ctx, &lazy, &protos, view)?;
    reporting::install(ctx, &lazy)?;
    touch::install(ctx, &lazy)?;
    web::install_context(ctx)?;
    fetch::install_signals(ctx)?;
    sheets::install(ctx, &lazy, &protos)?;
    motion::install(ctx, &lazy, &protos)?;
    text_directive::install(ctx, &lazy, &protos)?;
    custom::install(ctx, &lazy, &protos)?;
    aria::install(ctx, &lazy, &protos.element, &custom::form_controls(ctx)?)?;
    markup::xml::install(ctx, &lazy, &protos)?;
    dialogs::install(ctx)?;
    canvas::install(ctx, &lazy, &protos.canvas)?;
    fonts::install(ctx, &lazy)?;
    let editing = interaction::install(ctx, &lazy, &ranges)?;
    permissions::install(ctx, &lazy, &protos.element, editing.clone(), ranges)?;
    layers::install(ctx, &lazy, &protos)?;
    legacy::install(ctx, &lazy)?;
    capture::install(ctx, &lazy, &protos.element)?;
    timeline::install(ctx, &lazy, &protos.event_target)?;
    xpath::install(ctx, &lazy, &protos, nodes)?;
    channels::install(ctx)?;
    storage::install_indexed(ctx, &lazy)?;
    extras::install(ctx, &lazy, &protos)?;
    legacy::name_prototypes(ctx)?;
    Ok(shared)
}
