//! `HTMLCollection` (live) and `NodeList` (static).
//!
//! Both are the same native object, [`Collection`], behind a `Proxy` whose `get` and `has` traps
//! give it indexed access (`list[0]`, `2 in list`); everything else is the interface prototype.
//! Boa has no exotic-object hook a crate that forbids `unsafe` can use, so the proxy is the
//! mechanism. Consequences: methods run with `this` set to the proxy, and [`this_collection`]
//! finds the real object in a per-context weak map from proxy to target (never by a property
//! read, which a page `Proxy` passed as `this` would see); a page accessor on the prototype gets
//! the proxy as receiver, as for a platform object; `Object.getPrototypeOf(list)` is the interface
//! prototype as usual; `Object.keys`,
//! `Object.getOwnPropertyDescriptor(list, 0)` and `for ... in` do not see the indices (no
//! `ownKeys` trap). Iteration (`values`, `Symbol.iterator`) walks a snapshot of the nodes taken
//! when the iterator is created.
//!
//! A live collection recomputes its result on every access (there is no change counter to cache
//! against, since the host also mutates the document), so `length` costs a walk of the subtree and
//! `item(i)` a walk to the i-th match. A loop over a large live collection is therefore
//! quadratic; copy it into an array first. Both kinds pin what they need (the root of a live one,
//! every node of a static one), see the module documentation of [`crate::dom`].

pub(super) mod radio;

use std::rc::Rc;

use boa_engine::object::FunctionObjectBuilder;
use boa_engine::object::builtins::{JsArray, JsWeakMap};
use boa_engine::property::PropertyKey;
use boa_engine::{
    Context, JsData, JsObject, JsResult, JsSymbol, JsValue, NativeFunction, js_string,
};
use boa_gc::{Finalize, Trace};
use lode_dom::{Document, Namespace, NodeData, NodeId};

use super::{Builder, Shared, getter, illegal, method, type_error, wrap};

/// Per context, made before any page script: the collection behind each proxy, and the original
/// `Reflect.get` (a page may replace the global one later).
#[derive(Clone)]
struct Unwrap {
    targets: JsWeakMap,
    reflect_get: JsObject,
}

/// Captures what [`this_collection`] and the `get` trap need; call before any page script.
pub(super) fn install(ctx: &mut Context) -> JsResult<()> {
    if ctx.get_data::<Unwrap>().is_some() {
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
    let targets = JsWeakMap::new(ctx);
    ctx.insert_data(Unwrap {
        targets,
        reflect_get,
    });
    Ok(())
}

fn unwrap_data(ctx: &Context) -> JsResult<Unwrap> {
    ctx.get_data::<Unwrap>().cloned().ok_or_else(illegal)
}

/// What a collection contains.
pub(super) enum Source {
    /// Elements below `root` named `name` (`getElementsByTagName`): HTML elements compare with
    /// `lower`, others with `exact`; `*` matches all.
    Tag {
        root: NodeId,
        lower: String,
        exact: String,
    },
    /// Elements below `root` that have every class of `classes` (`getElementsByClassName`).
    Class {
        root: NodeId,
        classes: Vec<String>,
    },
    Children {
        root: NodeId,
        elements: bool,
    },
    Named {
        root: NodeId,
        name: String,
    },
    Links {
        root: NodeId,
    },
    Controls {
        root: NodeId,
    },
    Options {
        root: NodeId,
    },
    Labels {
        root: NodeId,
    },
    Html {
        root: NodeId,
        kind: HtmlList,
    },
    /// A fixed list (`querySelectorAll`).
    Static {
        ids: Vec<NodeId>,
    },
}

pub(super) enum HtmlList {
    Rows,
    Section,
    Bodies,
    Cells,
    Selected,
    DataList,
    Radios(String),
    Anchors,
}
impl HtmlList {
    pub(super) fn ids(&self, d: &Document, root: NodeId) -> Vec<NodeId> {
        let is = |n: NodeId, t: &str| d.is_html_element(n) && d.is_element(n, t);
        let children = |t: &str| d.children(root).filter(|&n| is(n, t)).collect::<Vec<_>>();
        match self {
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
            Self::Radios(name) => lode_dom::forms::form_controls(d, root)
                .into_iter()
                .filter(|&n| {
                    d.element(n)
                        .is_some_and(|e| e.id() == Some(name) || e.attr("name") == Some(name))
                })
                .collect(),
        }
    }
}

impl Source {
    fn root(&self) -> Option<NodeId> {
        match self {
            Source::Tag { root, .. }
            | Source::Class { root, .. }
            | Source::Children { root, .. }
            | Source::Named { root, .. }
            | Source::Html { root, .. }
            | Source::Controls { root }
            | Source::Options { root }
            | Source::Labels { root }
            | Source::Links { root } => Some(*root),
            Source::Static { .. } => None,
        }
    }

    fn matches(&self, doc: &Document, el: NodeId) -> bool {
        let Some(e) = doc.element(el) else {
            return false;
        };
        match self {
            Source::Tag { lower, exact, .. } => {
                lower == "*"
                    || if e.namespace == Namespace::Html {
                        e.name.eq_ignore_ascii_case(lower)
                    } else {
                        e.name == *exact
                    }
            }
            Source::Class { classes, .. } => classes.iter().all(|c| e.has_class(c)),
            Source::Named { name, .. } => {
                e.namespace == Namespace::Html && e.attr("name") == Some(name.as_str())
            }
            Source::Links { .. } => {
                e.namespace == Namespace::Html
                    && matches!(e.name.as_str(), "a" | "area")
                    && e.attr("href").is_some()
            }
            Source::Children { .. }
            | Source::Html { .. }
            | Source::Controls { .. }
            | Source::Options { .. }
            | Source::Labels { .. }
            | Source::Static { .. } => true,
        }
    }

    /// The matching nodes in document order.
    fn iter<'a>(&'a self, doc: &'a Document) -> Box<dyn Iterator<Item = NodeId> + 'a> {
        match self {
            Source::Html { root, kind } => Box::new(kind.ids(doc, *root).into_iter()),
            Source::Static { ids } => Box::new(ids.iter().copied()),
            Source::Controls { root } => {
                Box::new(lode_dom::forms::form_controls(doc, *root).into_iter())
            }
            Source::Options { root } => Box::new(lode_dom::forms::options(doc, *root).into_iter()),
            Source::Labels { root } => Box::new(super::forms::labels(doc, *root).into_iter()),
            Source::Children { root, elements } => {
                Box::new(doc.children(*root).filter(move |&n| {
                    !matches!(doc.data(n), NodeData::TemplateContents)
                        && (!elements || doc.element(n).is_some())
                }))
            }
            Source::Tag { root, .. }
            | Source::Class { root, .. }
            | Source::Named { root, .. }
            | Source::Links { root } => {
                Box::new(ElementsBelow::new(doc, *root).filter(move |&n| self.matches(doc, n)))
            }
        }
    }
}

/// The native data of a collection object.
#[derive(Trace, JsData)]
pub(super) struct Collection {
    #[unsafe_ignore_trace]
    shared: Rc<Shared>,
    #[unsafe_ignore_trace]
    src: Source,
}

impl Finalize for Collection {
    fn finalize(&self) {
        match &self.src {
            Source::Static { ids } => self.shared.release_later(ids),
            s => {
                if let Some(r) = s.root() {
                    self.shared.release_later(&[r]);
                }
            }
        }
    }
}

impl Collection {
    fn named(&self, name: &str) -> JsResult<Option<NodeId>> {
        if name.is_empty() {
            return Ok(None);
        }
        self.read(|doc| {
            self.src.iter(doc).find(|&id| {
                doc.element(id).is_some_and(|e| {
                    e.id() == Some(name)
                        || e.namespace == Namespace::Html && e.attr("name") == Some(name)
                })
            })
        })
    }
    /// Runs `f` on the document; a freed root is a stale error.
    fn read<R>(&self, f: impl FnOnce(&Document) -> R) -> JsResult<R> {
        let doc = self.shared.doc()?;
        if self.src.root().is_some_and(|r| doc.get(r).is_none()) {
            return Err(self.shared.stale());
        }
        Ok(f(&doc))
    }

    fn len(&self) -> JsResult<usize> {
        self.read(|d| self.src.iter(d).count())
    }

    fn item(&self, i: usize) -> JsResult<Option<NodeId>> {
        self.read(|d| self.src.iter(d).nth(i))
    }

    fn ids(&self) -> JsResult<Vec<NodeId>> {
        self.read(|d| self.src.iter(d).collect())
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
        if (cur == self.root || !matches!(n.data(), NodeData::TemplateContents))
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
    if wrapper.is::<Collection>() || data.targets.has(&wrapper, ctx)? {
        return Err(illegal());
    }
    data.targets.set(&wrapper, target.into(), ctx)?;
    Ok(JsValue::undefined())
}

/// The real collection object behind `this` (the object itself, or the target of its proxy).
fn this_collection(this: &JsValue, ctx: &mut Context) -> JsResult<JsObject> {
    let obj = this.as_object().ok_or_else(illegal)?;
    if obj.is::<Collection>() {
        return Ok(obj.clone());
    }
    let t = unwrap_data(ctx)?.targets.get(&obj, ctx)?;
    match t.as_object() {
        Some(o) if o.is::<Collection>() => Ok(o.clone()),
        _ => Err(illegal()),
    }
}

fn with_collection<R>(
    this: &JsValue,
    ctx: &mut Context,
    f: impl FnOnce(&Collection) -> JsResult<R>,
) -> JsResult<R> {
    let t = this_collection(this, ctx)?;
    let c = t.downcast_ref::<Collection>().ok_or_else(illegal)?;
    f(&c)
}

/// The wrapper of the `i`-th node, or `None` when there is none.
fn item_value(target: &JsObject, i: usize) -> JsResult<Option<JsValue>> {
    let (shared, id) = {
        let c = target.downcast_ref::<Collection>().ok_or_else(illegal)?;
        (c.shared.clone(), c.item(i)?)
    };
    id.map(|id| wrap(&shared, id)).transpose()
}

// Form and options collections expose non-shadowing ID/name properties.
fn named_control(target: &JsObject, key: &PropertyKey) -> JsResult<Option<(Rc<Shared>, NodeId)>> {
    let PropertyKey::String(name) = key else {
        return Ok(None);
    };
    let c = target.downcast_ref::<Collection>().ok_or_else(illegal)?;
    if !matches!(
        c.src,
        Source::Controls { .. }
            | Source::Options { .. }
            | Source::Tag { .. }
            | Source::Links { .. }
            | Source::Html { .. }
    ) {
        return Ok(None);
    }
    Ok(c.named(&name.to_std_string_escaped())?
        .map(|node| (c.shared.clone(), node)))
}

fn trap_get(_: &JsValue, args: &[JsValue], ctx: &mut Context) -> JsResult<JsValue> {
    let target = args
        .first()
        .and_then(JsValue::as_object)
        .ok_or_else(illegal)?;
    let raw = args.get(1).cloned().unwrap_or_default();
    let key = raw.to_property_key(ctx)?;
    if let PropertyKey::Index(i) = &key {
        return Ok(item_value(&target, i.get() as usize)?.unwrap_or_default());
    }
    if matches!(key, PropertyKey::String(_))
        && !target.has_property(key.clone(), ctx)?
        && let Some((s, node)) = named_control(&target, &key)?
    {
        return wrap(&s, node);
    }
    // The receiver is the proxy, the platform object, not the target: a page accessor on the
    // prototype chain must not get the collection behind it.
    let receiver = args.get(2).cloned().unwrap_or_default();
    let reflect_get = unwrap_data(ctx)?.reflect_get;
    reflect_get.call(
        &JsValue::undefined(),
        &[target.clone().into(), raw, receiver],
        ctx,
    )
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
        target.has_property(key.clone(), ctx)? || named_control(&target, &key)?.is_some(),
    ))
}

/// Pins `pins`, creates the collection object `src` with prototype `proto` and wraps it in the
/// indexing proxy.
pub(super) fn live_list(
    ctx: &mut Context,
    shared: &Rc<Shared>,
    src: Source,
    html: bool,
) -> JsResult<JsValue> {
    let root = src.root().ok_or_else(illegal)?;
    let proto = if html {
        &shared.protos.html_collection
    } else {
        &shared.protos.node_list
    };
    make(ctx, shared, proto, &[root], src)
}

fn make(
    ctx: &mut Context,
    shared: &Rc<Shared>,
    proto: &JsObject,
    pins: &[NodeId],
    src: Source,
) -> JsResult<JsValue> {
    {
        let mut doc = shared.doc_mut()?;
        for &id in pins {
            if doc.get(id).is_none() {
                return Err(shared.stale());
            }
        }
        for &id in pins {
            doc.pin(id);
        }
    }
    // From here the target's finalizer owns the pins.
    let target = JsObject::from_proto_and_data(
        proto.clone(),
        Collection {
            shared: shared.clone(),
            src,
        },
    );
    // Not `JsProxy::builder`: its handler inherits from `Object.prototype`, where page code could
    // put the traps left out here (`ownKeys`, `getOwnPropertyDescriptor`, ...) and get the target.
    let handler = JsObject::with_null_proto();
    let get = FunctionObjectBuilder::new(ctx.realm(), NativeFunction::from_fn_ptr(trap_get))
        .length(3)
        .build();
    handler.create_data_property_or_throw(js_string!("get"), get, ctx)?;
    let has = FunctionObjectBuilder::new(ctx.realm(), NativeFunction::from_fn_ptr(trap_has))
        .length(2)
        .build();
    handler.create_data_property_or_throw(js_string!("has"), has, ctx)?;
    let proxy = ctx
        .intrinsics()
        .constructors()
        .proxy()
        .constructor()
        .construct(&[target.clone().into(), handler.into()], None, ctx)?;
    unwrap_data(ctx)?.targets.set(&proxy, target.into(), ctx)?;
    Ok(proxy.into())
}

/// A live `HTMLCollection` of the elements named `name` below `root`.
pub(super) fn new_by_tag_name(
    ctx: &mut Context,
    shared: &Rc<Shared>,
    root: NodeId,
    name: &str,
) -> JsResult<JsValue> {
    let src = Source::Tag {
        root,
        lower: name.to_ascii_lowercase(),
        exact: name.to_owned(),
    };
    let proto = shared.protos.html_collection.clone();
    make(ctx, shared, &proto, &[root], src)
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
    let proto = shared.protos.html_collection.clone();
    if classes.is_empty() {
        // Nothing can match: an empty static source needs no pin.
        return make(ctx, shared, &proto, &[], Source::Static { ids: Vec::new() });
    }
    make(
        ctx,
        shared,
        &proto,
        &[root],
        Source::Class { root, classes },
    )
}

/// A static `NodeList` of `ids`, which it pins.
pub(super) fn new_static_list(
    ctx: &mut Context,
    shared: &Rc<Shared>,
    ids: Vec<NodeId>,
) -> JsResult<JsValue> {
    let proto = shared.protos.node_list.clone();
    let pins = ids.clone();
    make(ctx, shared, &proto, &pins, Source::Static { ids })
}

fn length(this: &JsValue, _: &[JsValue], ctx: &mut Context) -> JsResult<JsValue> {
    with_collection(this, ctx, |c| Ok(JsValue::from(c.len()? as f64)))
}

fn item(this: &JsValue, args: &[JsValue], ctx: &mut Context) -> JsResult<JsValue> {
    let Some(arg) = args.first() else {
        return Err(type_error(
            "Failed to execute 'item': 1 argument required, but only 0 present.",
        ));
    };
    let index = arg.to_u32(ctx)?;
    let t = this_collection(this, ctx)?;
    Ok(item_value(&t, index as usize)?.unwrap_or_else(JsValue::null))
}

/// The nodes as an array of wrappers (the snapshot iterators and `forEach` walk).
fn snapshot(this: &JsValue, ctx: &mut Context) -> JsResult<(Rc<Shared>, Vec<NodeId>)> {
    with_collection(this, ctx, |c| Ok((c.shared.clone(), c.ids()?)))
}

fn values(this: &JsValue, _: &[JsValue], ctx: &mut Context) -> JsResult<JsValue> {
    let (shared, ids) = snapshot(this, ctx)?;
    let items = ids
        .into_iter()
        .map(|id| wrap(&shared, id))
        .collect::<JsResult<Vec<_>>>()?;
    let array = JsArray::from_iter(items, ctx);
    let values = ctx.intrinsics().objects().array_prototype_values();
    values.call(&array.into(), &[], ctx)
}

fn for_each(this: &JsValue, args: &[JsValue], ctx: &mut Context) -> JsResult<JsValue> {
    let Some(callback) = args.first().and_then(JsValue::as_callable) else {
        return Err(type_error(
            "Failed to execute 'forEach' on 'NodeList': parameter 1 is not of type 'Function'.",
        ));
    };
    let this_arg = args.get(1).cloned().unwrap_or_default();
    let (shared, ids) = snapshot(this, ctx)?;
    for (i, id) in ids.into_iter().enumerate() {
        let node = wrap(&shared, id)?;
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
    getter(b, "length", length);
    method(b, "item", 1, item);
    method(b, "namedItem", 1, |this, args, ctx| {
        let name = super::arg_string_required(args, 0, ctx, "namedItem")?;
        if name.is_empty() {
            return Ok(JsValue::null());
        }
        with_collection(this, ctx, |c| {
            let found = c.named(&name)?;
            super::wrap_opt(&c.shared, found)
        })
    });
    b.method(
        boa_engine::NativeFunction::from_fn_ptr(values),
        iterator_binding(),
        0,
    );
}

/// `NodeList.prototype`: `length`, `item`, `forEach`, `values` and iteration.
pub(super) fn node_list_members(b: &mut Builder<'_>) {
    getter(b, "length", length);
    method(b, "item", 1, item);
    method(b, "forEach", 1, for_each);
    method(b, "values", 0, values);
    b.method(
        boa_engine::NativeFunction::from_fn_ptr(values),
        iterator_binding(),
        0,
    );
}
