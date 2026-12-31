//! Live HTMLCollection views and live or static NodeList views.
//!
//! Each collection has one native target behind a Proxy. Its handler provides
//! indexed reads, membership and reflection for the current matches: the engine asks [`Fast`]
//! for a read or write on the list itself, and the trap functions of [`indexed`] for the rest.
//! Consequences: methods run with `this` set to the proxy, and [`this_collection`] asks the
//! engine for the target of a proxy with our handler (never by a property read, which a page
//! `Proxy` passed as `this` would see); a page accessor on the prototype gets the proxy as
//! receiver, as for a platform object; `Object.getPrototypeOf(list)` is the interface
//! prototype as usual. Both kinds of iterators read positions on demand.
//!
//! Live queries on tree structure and attributes can resume a forward index
//! walk in the same revision. Form control lists track association changes
//! separately. Other state-dependent lists recompute on demand.

mod all;
pub(super) mod controls;
mod cursor;
mod indexed;
pub(super) use indexed::reflect_describe;
pub(super) use indexed::{reflect_define, reflect_delete, reflect_set};
pub(super) mod members;
mod names;

pub(super) mod radio;
pub(super) mod snapshot;

use std::rc::Rc;

use boa_engine::object::FunctionObjectBuilder;
use boa_engine::object::builtins::JsWeakMap;
use boa_engine::property::PropertyKey;
use boa_engine::traps::{Answer, HostTraps, Target};
use boa_engine::{
    Context, JsData, JsObject, JsResult, JsSymbol, JsValue, NativeFunction, js_string,
};
use boa_gc::{Finalize, Trace};
use lode_dom::{Document, Namespace, NodeId};

use super::{Builder, Shared, getter, illegal, method, type_error, wrap};

/// Per context, made before any page script: the handler of the lists, the collection behind each
/// alias of one ([`alias`]), and the original `Reflect.get` (a page may replace the global one
/// later).
struct Unwrap {
    handler: std::cell::OnceCell<JsObject>,
    all_handler: std::cell::OnceCell<JsObject>,
    names: names::Last,
    targets: JsWeakMap,
    reflect_get: JsObject,
}

struct Iterators {
    keys: JsObject,
    entries: JsObject,
}

/// Captures what [`this_collection`] and the `get` trap need; call before any page script.
pub(super) fn install(ctx: &mut Context) -> JsResult<()> {
    if ctx.get_data::<Rc<Unwrap>>().is_some() {
        return Ok(());
    }
    let reflect_get = ctx
        .intrinsics()
        .objects()
        .reflect()
        .get(js_string!("get"), ctx)?
        .as_object()
        .ok_or_else(illegal)?
        .clone();
    // Capture before the page can replace the Array prototype methods.
    let array = ctx.intrinsics().constructors().array().prototype();
    let keys = array
        .get(js_string!("keys"), ctx)?
        .as_callable()
        .ok_or_else(illegal)?;
    let entries = array
        .get(js_string!("entries"), ctx)?
        .as_callable()
        .ok_or_else(illegal)?;
    ctx.insert_data(Iterators { keys, entries });
    let targets = JsWeakMap::new(ctx);
    indexed::install(ctx)?;
    ctx.insert_data(Rc::new(Unwrap {
        handler: std::cell::OnceCell::new(),
        all_handler: std::cell::OnceCell::new(),
        names: names::Last::default(),
        targets,
        reflect_get,
    }));
    Ok(())
}

fn unwrap_data(ctx: &Context) -> JsResult<Rc<Unwrap>> {
    ctx.get_data::<Rc<Unwrap>>().cloned().ok_or_else(illegal)
}

/// What a collection contains.
pub(super) enum Source {
    Tag {
        lower: String,
        exact: String,
    },
    Namespace {
        uri: String,
        local: String,
    },
    Class {
        classes: Vec<String>,
    },
    Children {
        elements: bool,
    },
    Named {
        name: String,
    },
    /// The elements with this name on the global object (see `named_window`).
    Window {
        name: String,
    },
    /// Every element below the root (`document.all`).
    All,
    /// Elements that have this ID, or this name on an "all"-named element
    /// (the `HTMLCollection` that `HTMLAllCollection.namedItem` returns).
    NamedAll {
        name: String,
    },
    Links,
    Controls {
        group: Option<String>,
    },
    Html {
        kind: HtmlList,
    },
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum HtmlList {
    Options,
    Labels,
    Rows,
    Section,
    Bodies,
    Cells,
    Selected,
    DataList,
    Anchors,
    /// The listed elements of a `fieldset`.
    Fieldset,
    /// The `area` elements of a `map`.
    Areas,
}
impl HtmlList {
    pub(super) fn ids(&self, d: &Document, root: NodeId) -> Vec<NodeId> {
        let is = |n: NodeId, t: &str| d.is_html_element(n) && d.is_element(n, t);
        let children = |t: &str| d.children(root).filter(|&n| is(n, t)).collect::<Vec<_>>();
        match self {
            Self::Options => lode_dom::forms::options(d, root),
            Self::Labels => super::forms::labels(d, root),
            Self::Areas => d.descendants(root).filter(|&n| is(n, "area")).collect(),
            Self::Fieldset => d
                .descendants(root)
                .filter(|&n| {
                    n != root
                        && [
                            "button", "fieldset", "input", "object", "output", "select", "textarea",
                        ]
                        .iter()
                        .any(|t| is(n, t))
                })
                .collect(),
            Self::Section => children("tr"),
            Self::Bodies => children("tbody"),
            Self::Cells => d
                .children(root)
                .filter(|&n| is(n, "td") || is(n, "th"))
                .collect(),
            Self::Rows => {
                let mut rows = Vec::new();
                // Header rows precede the body, even for out-of-order sections.
                for part in ["thead", "tbody", "tfoot"] {
                    for n in d.children(root) {
                        if is(n, part) {
                            rows.extend(d.children(n).filter(|&r| is(r, "tr")))
                        } else if part == "tbody" && is(n, "tr") {
                            rows.push(n)
                        }
                    }
                }
                rows
            }
            Self::Selected => lode_dom::forms::selected_options(d, root),
            Self::DataList => ElementsBelow::new(d, root)
                .filter(|&n| is(n, "option"))
                .collect(),
            Self::Anchors => ElementsBelow::new(d, root)
                .filter(|&n| is(n, "a") && d.element(n).is_some_and(|e| e.attr("name").is_some()))
                .collect(),
        }
    }
}

impl Source {
    fn matches(&self, doc: &Document, el: NodeId) -> bool {
        let Some(e) = doc.element(el) else {
            return false;
        };
        match self {
            Source::Tag { lower, exact } => {
                lower == "*"
                    || if e.namespace == Namespace::Html {
                        e.name.eq_ignore_ascii_case(lower)
                    } else {
                        e.name == *exact
                    }
            }
            Source::Namespace { uri, local } => {
                let name = match e.namespace {
                    Namespace::Xml => e.name.split_once(':').map_or(e.name.as_str(), |(_, n)| n),
                    _ => &e.name,
                };
                // The namespace wildcard and a local-name miss need no
                // ancestor walk, even in a deeply nested XML document.
                (local == "*" || local == name)
                    && (uri == "*"
                        || super::markup::xml::element_namespace(doc, el, e).unwrap_or("") == uri)
            }
            Source::Class { classes } => classes.iter().all(|c| e.has_class(c)),
            Source::Named { name } => {
                e.namespace == Namespace::Html && e.attr("name") == Some(name.as_str())
            }
            Source::Window { name } => super::named_window::names_of(e)
                .into_iter()
                .any(|n| n == Some(name.as_str())),
            Source::Links => {
                e.namespace == Namespace::Html
                    && matches!(e.name.as_str(), "a" | "area")
                    && e.attr("href").is_some()
            }
            Source::All => true,
            Source::NamedAll { name } => matches_all_name(doc, el, name),
            Source::Children { .. } | Source::Html { .. } | Source::Controls { .. } => true,
        }
    }

    /// The names that an element must have for [`Source::matches`].
    fn asked_names(&self) -> lode_dom::NameFilter {
        let mut asked = lode_dom::NameFilter::default();
        match self {
            Source::Tag { exact, .. } if exact != "*" => asked.add_type(exact),
            Source::Class { classes } => classes.iter().for_each(|c| asked.add_class(c)),
            Source::Named { .. } => asked.add_attribute("name"),
            _ => {}
        }
        asked
    }

    // Form state, internals and option selectedness can change without
    // advancing the tree revision. Opt in only the simple tree walks.
    fn tree_only(&self) -> bool {
        matches!(
            self,
            Source::Tag { .. }
                | Source::Namespace { .. }
                | Source::Class { .. }
                | Source::Named { .. }
                | Source::Window { .. }
                | Source::All
                | Source::NamedAll { .. }
                | Source::Links
                | Source::Children { .. }
        )
    }

    // Queries backed by a complete ID list can share it between the
    // length read and the item read performed by an Array iterator.
    fn indexed_ids(&self, shared: &Shared, d: &Document, root: NodeId) -> Option<Rc<[NodeId]>> {
        match self {
            Source::Controls { group } => Some(shared.controls.members(d, root, group.as_deref())),
            Source::Html { kind } => Some(shared.members.ids(*kind, d, root)),
            _ => None,
        }
    }

    /// The matching nodes in document order, optionally resuming after
    /// a match from this same tree walk.
    fn iter<'a>(
        &'a self,
        shared: &Shared,
        doc: &'a Document,
        root: NodeId,
        after: Option<NodeId>,
    ) -> Box<dyn Iterator<Item = NodeId> + 'a> {
        debug_assert!(after.is_none() || self.tree_only());
        match self {
            Source::Html { kind } => Box::new(kind.ids(doc, root).into_iter()),
            Source::Controls { group } => {
                let ids = shared.controls.members(doc, root, group.as_deref());
                Box::new((0..ids.len()).map(move |i| ids[i]))
            }
            Source::Children { elements } => {
                let first = match after {
                    None => doc.node(root).first_child(),
                    Some(n) => doc.node(n).next_sibling(),
                };
                Box::new(
                    std::iter::successors(first, move |&n| doc.node(n).next_sibling()).filter(
                        move |&n| {
                            !doc.data(n).is_tree_root() && (!elements || doc.element(n).is_some())
                        },
                    ),
                )
            }
            Source::Tag { .. }
            | Source::Namespace { .. }
            | Source::Class { .. }
            | Source::Named { .. }
            | Source::Window { .. }
            | Source::All
            | Source::NamedAll { .. }
            | Source::Links => {
                let mut walk = ElementsBelow::new(doc, root);
                if let Some(prev) = after {
                    walk.next = walk.after(prev);
                }
                let asked = self.asked_names();
                Box::new(
                    walk.filter(move |&n| doc.names_of(n).may_have(asked) && self.matches(doc, n)),
                )
            }
        }
    }
}

/// The HTML elements whose `name` attribute gives an element an "all" name
/// (HTML §2.6.4.1).
pub(super) const ALL_NAMED: &[&str] = &[
    "a", "button", "embed", "form", "frame", "frameset", "iframe", "img", "input", "map", "meta",
    "object", "select", "textarea",
];

/// Whether `el` matches `name` in an `HTMLAllCollection`: it has that ID, or it
/// is an "all"-named element with that name.
fn matches_all_name(doc: &Document, el: NodeId, name: &str) -> bool {
    let Some(e) = doc.element(el) else {
        return false;
    };
    e.id() == Some(name)
        || e.namespace == Namespace::Html
            && ALL_NAMED.contains(&e.name.as_str())
            && e.attr("name") == Some(name)
}

// The interface is independent of the public prototype (which can change)
// and of how membership is computed. In particular an empty class query
// is an HTMLCollection even though it uses the static representation.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Interface {
    HtmlCollection,
    HtmlAllCollection,
    NodeList,
}

/// A live list keeps its root wrapper, which already owns a document pin.
/// Adoption updates this exact wrapper, including for a nested root. A
/// snapshot pins just its matches without creating all of their wrappers.
#[derive(Trace, Finalize, JsData)]
enum Collection {
    Live {
        #[unsafe_ignore_trace]
        interface: Interface,
        root: JsValue,
        #[unsafe_ignore_trace]
        src: Source,
        #[unsafe_ignore_trace]
        cursor: cursor::Cursor,
        #[unsafe_ignore_trace]
        names: names::Slot,
    },
    Static(snapshot::Snapshot, #[unsafe_ignore_trace] Interface),
}

impl Collection {
    fn interface(&self) -> Interface {
        match self {
            Self::Static(_, kind)
            | Self::Live {
                interface: kind, ..
            } => *kind,
        }
    }

    // Resolve the root after any argument conversions. Return the document
    // with the result so wrapping a node always uses the same arena.
    fn read<R>(
        &self,
        f: impl FnOnce(&Document, Box<dyn Iterator<Item = NodeId> + '_>) -> R,
    ) -> JsResult<(Rc<Shared>, R)> {
        match self {
            Self::Live { root, src, .. } => {
                let (id, shared) = super::this_wrapper(root)?;
                let result = super::read(&shared, id, |d| f(d, src.iter(&shared, d, id, None)))?;
                Ok((shared, result))
            }
            Self::Static(..) => Err(illegal()),
        }
    }

    fn named(&self, name: &str) -> JsResult<Option<(Rc<Shared>, NodeId)>> {
        let Self::Live {
            root, src, names, ..
        } = self
        else {
            return Ok(None);
        };
        if name.is_empty() {
            return Ok(None);
        }
        let (id, shared) = super::this_wrapper(root)?;
        let found = super::read(&shared, id, |doc| {
            if let Some(hit) = names.lookup(&shared, id, doc, name) {
                return hit.map(|hit| hit.first);
            }
            if matches!(src, Source::Controls { group: None }) {
                return shared
                    .controls
                    .members(doc, id, Some(name))
                    .first()
                    .copied();
            }
            src.iter(&shared, doc, id, None).find(|&id| {
                doc.element(id).is_some_and(|e| {
                    e.id() == Some(name)
                        || e.namespace == Namespace::Html && e.attr("name") == Some(name)
                })
            })
        })?;
        Ok(found.map(|n| (shared, n)))
    }

    fn len(&self) -> JsResult<usize> {
        match self {
            Self::Static(list, _) => Ok(list.members()?.len()),
            Self::Live {
                root, src, cursor, ..
            } => {
                let (id, shared) = super::this_wrapper(root)?;
                super::read(&shared, id, |d| cursor.len(&shared, d, id, src))
            }
        }
    }
}

/// Elements below a root (root excluded) in document order, not entering template contents.
pub(super) struct ElementsBelow<'a> {
    doc: &'a Document,
    root: NodeId,
    next: Option<NodeId>,
}

impl<'a> ElementsBelow<'a> {
    pub(super) fn new(doc: &'a Document, root: NodeId) -> Self {
        let mut it = ElementsBelow {
            doc,
            root,
            next: None,
        };
        it.next = it.after(root);
        it
    }

    fn after(&self, cur: NodeId) -> Option<NodeId> {
        let n = self.doc.node(cur);
        if (cur == self.root || !n.data().is_tree_root())
            && let Some(c) = n.first_child()
        {
            return Some(c);
        }
        let mut at = cur;
        loop {
            if at == self.root {
                return None;
            }
            let a = self.doc.node(at);
            if let Some(s) = a.next_sibling() {
                return Some(s);
            }
            at = a.parent()?;
        }
    }
}

impl Iterator for ElementsBelow<'_> {
    type Item = NodeId;

    fn next(&mut self) -> Option<NodeId> {
        loop {
            let cur = self.next?;
            self.next = self.after(cur);
            if self.doc.element(cur).is_some() {
                return Some(cur);
            }
        }
    }
}

/// `alias(wrapper, list)`, for shims only: `wrapper` (a shim's own proxy over the collection
/// proxy `list`, such as `select.options`) is unwrapped to the same collection, so the
/// `HTMLCollection` members work with it as `this`. A wrapper is registered once and never
/// re-pointed.
pub(super) fn alias(_: &JsValue, args: &[JsValue], ctx: &mut Context) -> JsResult<JsValue> {
    let wrapper = args
        .first()
        .and_then(JsValue::as_object)
        .ok_or_else(illegal)?
        .clone();
    let target = this_collection(&args.get(1).cloned().unwrap_or_default(), ctx)?;
    let data = unwrap_data(ctx)?;
    if wrapper.is::<Collection>()
        || ctx.host_target(&wrapper).is_some()
        || data.targets.has(&wrapper, ctx)?
    {
        return Err(illegal());
    }
    let target = target.object(ctx);
    data.targets.set(&wrapper, target.into(), ctx)?;
    Ok(JsValue::undefined())
}

/// The real collection object behind `this` (the object itself, or the target of its proxy).
fn this_collection(this: &JsValue, ctx: &mut Context) -> JsResult<Target> {
    let obj = this.as_object().ok_or_else(illegal)?;
    if let Some(target) = ctx.host_target(&obj)
        && target.downcast_ref::<Collection>().is_some()
    {
        return Ok(target);
    }
    let t = unwrap_data(ctx)?.targets.get(&obj, ctx)?;
    let target = ctx.host_object(t.as_object().as_ref().unwrap_or(&obj))?;
    if target.downcast_ref::<Collection>().is_none() {
        return Err(illegal());
    }
    Ok(target)
}

/// The wrapper of the `i`-th node, or `None` when there is none.
fn item_value(c: Option<std::cell::Ref<'_, Collection>>, i: usize) -> JsResult<Option<JsValue>> {
    let found = {
        let c = c.ok_or_else(illegal)?;
        match &*c {
            Collection::Static(list, _) => {
                list.members()?.get(i).map(|p| p.resolve()).transpose()?
            }
            Collection::Live {
                root, src, cursor, ..
            } => {
                let (id, shared) = super::this_wrapper(root)?;
                let node = super::read(&shared, id, |d| cursor.item(&shared, d, id, src, i))?;
                node.map(|id| (shared, id))
            }
        }
    };
    found.map(|(shared, id)| wrap(&shared, id)).transpose()
}

// HTMLCollection exposes the first match in tree order. Never infer
// named access from the query alone: a RadioNodeList also has named nodes.
fn named_element(target: &JsObject, key: &PropertyKey) -> JsResult<Option<(Rc<Shared>, NodeId)>> {
    let PropertyKey::String(name) = key else {
        return Ok(None);
    };
    let c = target.downcast_ref::<Collection>().ok_or_else(illegal)?;
    if c.interface() != Interface::HtmlCollection {
        return Ok(None);
    }
    c.named(&name.to_std_string_escaped())
}

/// What the engine asks for a read or a write on a list itself.
struct Fast;

impl HostTraps for Fast {
    fn get(&self, target: &Target, key: &PropertyKey, ctx: &mut Context) -> JsResult<Answer> {
        let c = target.downcast_ref::<Collection>();
        match key {
            PropertyKey::Index(i) => Ok(Answer::Value(
                item_value(c, i.get() as usize)?.unwrap_or_default(),
            )),
            PropertyKey::String(_)
                if c.as_ref()
                    .is_some_and(|c| c.interface() == Interface::HtmlCollection) =>
            {
                Ok(match names::visible(&target.object(ctx), key, ctx)? {
                    Some((shared, node)) => Answer::Value(wrap(&shared, node)?),
                    None => Answer::Target,
                })
            }
            _ => Ok(Answer::Target),
        }
    }

    fn set(
        &self,
        _: &Target,
        key: &PropertyKey,
        _: &JsValue,
        _: &mut Context,
    ) -> JsResult<Option<bool>> {
        Ok(matches!(key, PropertyKey::Index(_)).then_some(false))
    }
}

fn trap_get(_: &JsValue, args: &[JsValue], ctx: &mut Context) -> JsResult<JsValue> {
    let target = args
        .first()
        .and_then(JsValue::as_object)
        .ok_or_else(illegal)?;
    let raw = args.get(1).cloned().unwrap_or_default();
    let key = raw.to_property_key(ctx)?;
    if let PropertyKey::Index(i) = &key {
        return Ok(item_value(target.downcast_ref(), i.get() as usize)?.unwrap_or_default());
    }
    if let Some((s, node)) = names::visible(&target, &key, ctx)? {
        return wrap(&s, node);
    }
    // The receiver is the proxy, the platform object, not the target: a page accessor on the
    // prototype chain must not get the collection behind it.
    let receiver = args.get(2).cloned().unwrap_or_default();
    reflect_get(&[target.clone().into(), raw, receiver], ctx)
}

/// `Reflect.get(...args)` as it was before any page script.
pub(super) fn reflect_get(args: &[JsValue], ctx: &mut Context) -> JsResult<JsValue> {
    let data = unwrap_data(ctx)?;
    data.reflect_get.call(&JsValue::undefined(), args, ctx)
}

fn trap_has(_: &JsValue, args: &[JsValue], ctx: &mut Context) -> JsResult<JsValue> {
    let target = args
        .first()
        .and_then(JsValue::as_object)
        .ok_or_else(illegal)?;
    let key = args
        .get(1)
        .cloned()
        .unwrap_or_default()
        .to_property_key(ctx)?;
    if let PropertyKey::Index(i) = &key {
        let c = target.downcast_ref::<Collection>().ok_or_else(illegal)?;
        return Ok(JsValue::from((i.get() as usize) < c.len()?));
    }
    Ok(JsValue::from(
        target.has_property(key.clone(), ctx)? || named_element(&target, &key)?.is_some(),
    ))
}

/// Create a root-bound collection with the right public prototype.
pub(super) fn live_list(
    ctx: &mut Context,
    shared: &Rc<Shared>,
    root: NodeId,
    src: Source,
    html: bool,
) -> JsResult<JsValue> {
    let (proto, interface) = if html {
        (&shared.protos.html_collection, Interface::HtmlCollection)
    } else {
        (&shared.protos.node_list, Interface::NodeList)
    };
    make(
        ctx,
        proto,
        Collection::Live {
            interface,
            root: wrap(shared, root)?,
            src,
            cursor: cursor::Cursor::default(),
            names: names::Slot::default(),
        },
    )
}

fn make(ctx: &mut Context, proto: &JsObject, data: Collection) -> JsResult<JsValue> {
    let target = JsObject::from_proto_and_data(proto.clone(), data);
    // A single private handler per realm. No trap function uses its receiver.
    // Build it on demand, with no inherited properties.
    let registry = unwrap_data(ctx)?;
    let handler = if let Some(handler) = registry.handler.get() {
        handler.clone()
    } else {
        let handler = indexed::handler(ctx)?;
        registry
            .handler
            .set(handler.clone())
            .map_err(|_| illegal())?;
        handler
    };
    Ok(ctx.host_proxy(&target, &handler)?.into())
}

/// The collection stored on the hidden host object behind an `HTMLAllCollection`
/// proxy's target.
fn backing_of(target: &JsObject, ctx: &mut Context) -> JsResult<Target> {
    let value = unwrap_data(ctx)?.targets.get(target, ctx)?;
    let object = value.as_object().ok_or_else(illegal)?;
    let backing = ctx.host_object(&object)?;
    if backing.downcast_ref::<Collection>().is_none() {
        return Err(illegal());
    }
    Ok(backing)
}

/// The `HTMLAllCollection` of every element below `root` (`document.all`).
pub(super) fn new_all_collection(
    ctx: &mut Context,
    shared: &Rc<Shared>,
    root: NodeId,
) -> JsResult<JsObject> {
    all::new_all(ctx, shared, root)
}

/// `HTMLAllCollection.prototype`: `length`, `item`, `namedItem` and iteration.
pub(super) fn html_all_collection_members(b: &mut Builder<'_>) {
    all::members(b);
}

/// A live `HTMLCollection` of the elements named `name` below `root`.
pub(super) fn new_by_tag_name(
    ctx: &mut Context,
    shared: &Rc<Shared>,
    root: NodeId,
    name: &str,
) -> JsResult<JsValue> {
    let src = Source::Tag {
        lower: name.to_ascii_lowercase(),
        exact: name.to_owned(),
    };
    live_list(ctx, shared, root, src, true)
}

/// A live `HTMLCollection` of the elements below `root` that have all the classes in `names`
/// (ASCII whitespace separated); empty when `names` has no class.
pub(super) fn new_by_class_name(
    ctx: &mut Context,
    shared: &Rc<Shared>,
    root: NodeId,
    names: &str,
) -> JsResult<JsValue> {
    let mut classes: Vec<String> = names
        .split([' ', '\t', '\n', '\r', '\u{C}'])
        .filter(|c| !c.is_empty())
        .map(str::to_owned)
        .collect();
    classes.sort_unstable();
    classes.dedup();
    if classes.is_empty() {
        return make(
            ctx,
            &shared.protos.html_collection,
            Collection::Static(
                snapshot::Snapshot::new(shared, Vec::new())?,
                Interface::HtmlCollection,
            ),
        );
    }
    live_list(ctx, shared, root, Source::Class { classes }, true)
}

/// A static `NodeList` of `ids`, which it pins.
pub(super) fn new_static_list(
    ctx: &mut Context,
    shared: &Rc<Shared>,
    ids: Vec<NodeId>,
) -> JsResult<JsValue> {
    let snapshot = snapshot::Snapshot::new(shared, ids)?;
    make(
        ctx,
        &shared.protos.node_list,
        Collection::Static(snapshot, Interface::NodeList),
    )
}

impl Interface {
    // Check the receiver before running a user-defined conversion.
    fn receiver(self, this: &JsValue, ctx: &mut Context) -> JsResult<Target> {
        let target = this_collection(this, ctx)?;
        if target
            .downcast_ref::<Collection>()
            .ok_or_else(illegal)?
            .interface()
            != self
        {
            return Err(illegal());
        }
        Ok(target)
    }

    fn length(self, this: &JsValue, ctx: &mut Context) -> JsResult<JsValue> {
        let target = self.receiver(this, ctx)?;
        let len = target
            .downcast_ref::<Collection>()
            .ok_or_else(illegal)?
            .len()?;
        Ok(JsValue::from(len as f64))
    }

    fn item(self, this: &JsValue, args: &[JsValue], ctx: &mut Context) -> JsResult<JsValue> {
        let t = self.receiver(this, ctx)?;
        let Some(arg) = args.first() else {
            return Err(type_error(
                "Failed to execute 'item': 1 argument required, but only 0 present.",
            ));
        };
        let index = arg.to_u32(ctx)?;
        Ok(item_value(t.downcast_ref(), index as usize)?.unwrap_or_else(JsValue::null))
    }
}

// Pass the public list to the original Array iterators. They read length
// and the next index on each step. No private target escapes, even if a
// page changes the list prototype after creating the iterator.
fn keys(this: &JsValue, _: &[JsValue], ctx: &mut Context) -> JsResult<JsValue> {
    this_collection(this, ctx)?;
    let f = ctx
        .get_data::<Iterators>()
        .ok_or_else(illegal)?
        .keys
        .clone();
    f.call(this, &[], ctx)
}

fn entries(this: &JsValue, _: &[JsValue], ctx: &mut Context) -> JsResult<JsValue> {
    this_collection(this, ctx)?;
    let f = ctx
        .get_data::<Iterators>()
        .ok_or_else(illegal)?
        .entries
        .clone();
    f.call(this, &[], ctx)
}

fn values(this: &JsValue, _: &[JsValue], ctx: &mut Context) -> JsResult<JsValue> {
    this_collection(this, ctx)?;
    let f = ctx.intrinsics().objects().array_prototype_values();
    f.call(this, &[], ctx)
}

fn for_each(this: &JsValue, args: &[JsValue], ctx: &mut Context) -> JsResult<JsValue> {
    let target = this_collection(this, ctx)?;
    let Some(callback) = args.first().and_then(JsValue::as_callable) else {
        return Err(type_error(
            "Failed to execute 'forEach' on 'NodeList': parameter 1 is not of type 'Function'.",
        ));
    };
    let this_arg = args.get(1).cloned().unwrap_or_default();
    // Fix the initial length, but resolve each surviving position after
    // earlier callbacks. Never borrow the list or document across script.
    let len = target
        .downcast_ref::<Collection>()
        .ok_or_else(illegal)?
        .len()?;
    for i in 0..len {
        let Some(node) = item_value(target.downcast_ref(), i)? else {
            break;
        };
        callback.call(
            &this_arg,
            &[node, JsValue::from(i as f64), this.clone()],
            ctx,
        )?;
    }
    Ok(JsValue::undefined())
}

fn iterator_binding() -> boa_engine::object::FunctionBinding {
    (JsSymbol::iterator(), js_string!("[Symbol.iterator]")).into()
}

/// `HTMLCollection.prototype`: `length`, `item` and iteration.
pub(super) fn html_collection_members(b: &mut Builder<'_>) {
    getter(b, "length", |t, _, ctx| {
        Interface::HtmlCollection.length(t, ctx)
    });
    method(b, "item", 1, |t, a, ctx| {
        Interface::HtmlCollection.item(t, a, ctx)
    });
    method(b, "namedItem", 1, |this, args, ctx| {
        let t = Interface::HtmlCollection.receiver(this, ctx)?;
        let name = super::arg_string_required(args, 0, ctx, "namedItem")?;
        let found = t
            .downcast_ref::<Collection>()
            .ok_or_else(illegal)?
            .named(&name)?;
        match found {
            Some((s, n)) => wrap(&s, n),
            None => Ok(JsValue::null()),
        }
    });
    b.method(NativeFunction::from_fn_ptr(values), iterator_binding(), 0);
}

/// `NodeList.prototype`: indexed access, `forEach` and value iterators.
pub(super) fn node_list_members(b: &mut Builder<'_>) {
    getter(b, "length", |t, _, ctx| Interface::NodeList.length(t, ctx));
    method(b, "item", 1, |t, a, ctx| {
        Interface::NodeList.item(t, a, ctx)
    });
    method(b, "forEach", 1, for_each);
    method(b, "keys", 0, keys);
    method(b, "entries", 0, entries);
    let values =
        FunctionObjectBuilder::new(b.context().realm(), NativeFunction::from_fn_ptr(values))
            .name(js_string!("values"))
            .length(0)
            .build();
    let attr =
        boa_engine::property::Attribute::WRITABLE | boa_engine::property::Attribute::CONFIGURABLE;
    b.property(
        js_string!("values"),
        values.clone(),
        boa_engine::property::Attribute::all(),
    );
    b.property(JsSymbol::iterator(), values, attr);
}
