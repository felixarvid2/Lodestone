//! The named properties object (HTML, "named access on the Window object"): `window.menu` is the
//! element with the id `menu`, unless something else has that name.
//!
//! It is a proxy between `Window.prototype` and `EventTarget.prototype`, so a property of the
//! global object, a variable of a script and an interface member all win, and a name only gets
//! here when nothing else has it. The names of the document are indexed once per tree revision:
//! a page that asks for a missing global in a loop does not walk the document each time.

use std::{
    cell::RefCell,
    collections::{HashMap, hash_map::Entry},
    rc::Rc,
};

use boa_engine::{
    Context, JsObject, JsResult, JsSymbol, JsValue, NativeFunction, js_string,
    object::FunctionObjectBuilder,
    property::{PropertyDescriptor, PropertyKey},
};
use lode_dom::{Document, Namespace, NodeId};

use super::{MAX_ID_SCAN, MAX_TEXT_BYTES, Native, Shared, collections, events, illegal, windows};

/// What a name stands for.
#[derive(Clone, Copy)]
struct Named {
    /// The first element with the name.
    first: Option<NodeId>,
    /// The first `iframe` with this `name`: its window wins over the elements.
    frame: Option<NodeId>,
    /// More than one element has the name.
    many: bool,
}

/// The names of a document and its iframes, in tree order.
#[derive(Default)]
struct Index {
    names: HashMap<String, Named>,
    frames: Vec<NodeId>,
}

/// The names of the document at one tree revision.
#[derive(Default)]
pub(super) struct Names(RefCell<Option<(u64, Index)>>);

impl Names {
    fn with<R>(&self, d: &Document, f: impl FnOnce(&Index) -> R) -> R {
        let mut slot = self.0.borrow_mut();
        let (revision, index) = slot.get_or_insert_with(|| (d.tree_revision(), Index::of(d)));
        if *revision != d.tree_revision() {
            (*revision, *index) = (d.tree_revision(), Index::of(d));
        }
        f(index)
    }

    fn get(&self, d: &Document, name: &str) -> Option<Named> {
        self.with(d, |i| i.names.get(name).copied())
    }

    /// How many frames the document has.
    pub(super) fn frames(&self, d: &Document) -> usize {
        self.with(d, |i| i.frames.len())
    }
}

/// The names `el` has here: its id, and the `name` of the elements that had one before ids.
pub(super) fn names_of(el: &lode_dom::ElementData) -> [Option<&str>; 2] {
    let named =
        el.namespace == Namespace::Html && matches!(&*el.name, "embed" | "form" | "img" | "object");
    let name = el.attr("name").filter(|_| named);
    [el.id(), name.filter(|n| el.id() != Some(n))]
}

impl Index {
    fn of(d: &Document) -> Index {
        let mut frames = Vec::new();
        let mut names: HashMap<String, Named> = HashMap::new();
        // Bounded like `getElementById`, and the copied text like any other text a script makes.
        let mut left = MAX_TEXT_BYTES;
        for n in collections::ElementsBelow::new(d, d.root()).take(MAX_ID_SCAN) {
            let Some(el) = d.element(n) else { continue };
            let is_frame = el.namespace == Namespace::Html && &*el.name == "iframe";
            if is_frame {
                frames.push(n);
            }
            let frame = is_frame.then(|| el.attr("name")).flatten();
            let mut add = |name: &str, first: Option<NodeId>, frame: Option<NodeId>| {
                if name.is_empty() || name.len() > left {
                    return;
                }
                match names.entry(name.to_owned()) {
                    Entry::Occupied(mut e) => {
                        let e = e.get_mut();
                        e.frame = e.frame.or(frame);
                        e.many |= e.first.is_some() && first.is_some();
                        e.first = e.first.or(first);
                    }
                    Entry::Vacant(e) => {
                        left -= name.len();
                        e.insert(Named {
                            first,
                            frame,
                            many: false,
                        });
                    }
                }
            };
            if let Some(name) = frame {
                add(name, None, Some(n));
            }
            for name in names_of(el).into_iter().flatten() {
                add(name, Some(n), None);
            }
        }
        Index { names, frames }
    }
}

/// What `key` names in the document of the global object, unless an object further up the
/// prototype chain has a property of that name. A number is that of a frame.
fn named(args: &[JsValue], ctx: &mut Context) -> JsResult<Option<(Rc<Shared>, String, Named)>> {
    let (target, key) = split(args, ctx)?;
    let mut number = None;
    let name = match &key {
        PropertyKey::String(name) => name.to_std_string_escaped(),
        PropertyKey::Index(i) => {
            number = Some(i.get() as usize);
            i.get().to_string()
        }
        PropertyKey::Symbol(_) => return Ok(None),
    };
    if target.has_property(key, ctx)? {
        return Ok(None);
    }
    let shared = events::shared_of(ctx)?;
    // The host holds the document: it runs no page script now, and a missing name is no error.
    let found = shared.doc.try_borrow().ok().and_then(|d| {
        let frame = number.and_then(|i| shared.names.with(&d, |x| x.frames.get(i).copied()));
        match frame {
            Some(frame) => Some(Named {
                first: None,
                frame: Some(frame),
                many: false,
            }),
            None => shared.names.get(&d, &name),
        }
    });
    Ok(found.map(|n| (shared, name, n)))
}

fn split(args: &[JsValue], ctx: &mut Context) -> JsResult<(JsObject, PropertyKey)> {
    let target = args
        .first()
        .and_then(JsValue::as_object)
        .ok_or_else(illegal)?;
    let key = args.get(1).ok_or_else(illegal)?.to_property_key(ctx)?;
    Ok((target.clone(), key))
}

/// The value of a name: the window of a frame, the element, or a live collection of several.
/// `None` for a frame that has no window and no element of that name.
fn value(
    shared: &Rc<Shared>,
    name: String,
    n: Named,
    ctx: &mut Context,
) -> JsResult<Option<JsValue>> {
    if let Some(frame) = n.frame {
        let window = windows::content_window(shared, frame, ctx)?;
        if window.is_object() {
            return Ok(Some(window));
        }
    }
    if !n.many {
        return n.first.map(|id| super::wrap(shared, id)).transpose();
    }
    let root = shared.doc()?.root();
    let source = collections::Source::Window { name };
    collections::live_list(ctx, shared, root, source, true).map(Some)
}

fn get(_: &JsValue, args: &[JsValue], ctx: &mut Context) -> JsResult<JsValue> {
    match named(args, ctx)? {
        Some((shared, name, n)) => Ok(value(&shared, name, n, ctx)?.unwrap_or_default()),
        None => collections::reflect_get(args, ctx),
    }
}

fn has(_: &JsValue, args: &[JsValue], ctx: &mut Context) -> JsResult<JsValue> {
    let (target, key) = split(args, ctx)?;
    Ok((target.has_property(key, ctx)? || named(args, ctx)?.is_some()).into())
}

fn describe(_: &JsValue, args: &[JsValue], ctx: &mut Context) -> JsResult<JsValue> {
    if let Some((shared, name, n)) = named(args, ctx)?
        && let Some(value) = value(&shared, name, n, ctx)?
    {
        let o = JsObject::with_null_proto();
        o.create_data_property_or_throw(js_string!("value"), value, ctx)?;
        for (key, on) in [
            (js_string!("writable"), true),
            (js_string!("enumerable"), false),
            (js_string!("configurable"), true),
        ] {
            o.create_data_property_or_throw(key, on, ctx)?;
        }
        return Ok(o.into());
    }
    collections::reflect_describe(args, ctx)
}

fn refuse(_: &JsValue, _: &[JsValue], _: &mut Context) -> JsResult<JsValue> {
    Ok(false.into())
}

/// An immutable prototype: setting the one it has succeeds and changes nothing.
fn same_prototype(_: &JsValue, args: &[JsValue], ctx: &mut Context) -> JsResult<JsValue> {
    let target = args
        .first()
        .and_then(JsValue::as_object)
        .ok_or_else(illegal)?;
    let wanted = args.get(1).and_then(JsValue::as_object);
    Ok((target.get_prototype_of(ctx)? == wanted).into())
}

/// Puts the named properties object behind `window`, the `Window.prototype`, whose prototype
/// so far is `parent`.
pub(super) fn install(ctx: &mut Context, window: &JsObject, parent: &JsObject) -> JsResult<()> {
    let handler = JsObject::with_null_proto();
    for (name, f, arity) in [
        (js_string!("get"), get as Native, 3),
        (js_string!("has"), has, 2),
        (js_string!("getOwnPropertyDescriptor"), describe, 2),
        (js_string!("defineProperty"), refuse, 3),
        (js_string!("deleteProperty"), refuse, 2),
        (js_string!("setPrototypeOf"), same_prototype, 2),
        (js_string!("preventExtensions"), refuse, 1),
    ] {
        let f = FunctionObjectBuilder::new(ctx.realm(), NativeFunction::from_fn_ptr(f))
            .length(arity)
            .build();
        handler.create_data_property_or_throw(name, f, ctx)?;
    }
    let target = JsObject::with_object_proto(ctx.intrinsics());
    target.set_prototype_of(Some(parent.clone()), ctx)?;
    target.define_property_or_throw(
        JsSymbol::to_string_tag(),
        PropertyDescriptor::builder()
            .value(js_string!("WindowProperties"))
            .configurable(true),
        ctx,
    )?;
    let proxy = ctx.intrinsics().objects().proxy().construct(
        &[target.into(), handler.into()],
        None,
        ctx,
    )?;
    window.set_prototype_of(Some(proxy), ctx)?;
    Ok(())
}
