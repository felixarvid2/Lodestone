//! `HTMLAllCollection` (`document.all`): a live collection of every element
//! with named properties and the legacy call operation (HTML §2.6.4.1).
//!
//! The object is a callable proxy. Its target is a native function whose
//! `[[Call]]` implements the call algorithm and whose prototype is
//! `HTMLAllCollection.prototype`; the function's own `name` and `length` are
//! removed so they cannot shadow the collection's members or named
//! properties. The traps and the call read the `Collection` stored on a hidden
//! host object, found through the realm's private weak map (`Unwrap::targets`).
//!
//! The spec also gives every `HTMLAllCollection` an `[[IsHTMLDDA]]` slot: it
//! must be falsy, `typeof document.all` must be `"undefined"`, and `==` to
//! `null` and `undefined` must be true. The engine offers no embedding hook to
//! add that slot, so those behaviours are not implemented and `document.all`
//! stays a callable object for `typeof`, truthiness and loose equality.

use boa_engine::object::FunctionObjectBuilder;
use boa_engine::object::builtins::JsArray;
use boa_engine::property::PropertyKey;
use boa_engine::{Context, JsObject, JsResult, JsValue, NativeFunction, js_string};

use super::{
    Collection, Interface, NodeId, Rc, Shared, Source, backing_of, cursor, illegal,
    iterator_binding, live_list, names, reflect_define, reflect_delete, reflect_get, reflect_set,
    unwrap_data, values,
};
use crate::dom::{Builder, Native, arg_string_required, getter, method, read, this_wrapper, wrap};

/// The result of getting an "all"-named element or the sub-collection of all
/// matches (HTML §2.6.4.1).
enum Named {
    None,
    One(Rc<Shared>, NodeId),
    Many(Rc<Shared>, NodeId, String),
}

/// The result of getting an "all"-indexed or named element(s).
enum Resolved {
    Index(Option<(Rc<Shared>, NodeId)>),
    Named(Named),
}

/// Whether `text` is an array index property name (Web IDL §3.10.1): the
/// canonical decimal form of an integer in `0 .. 2^32 - 1`.
fn array_index(text: &str) -> Option<usize> {
    if text.is_empty() || text.len() > 10 || !text.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    if text.len() > 1 && text.starts_with('0') {
        return None;
    }
    let value: u64 = text.parse().ok()?;
    (value < u64::from(u32::MAX)).then_some(value as usize)
}

/// Getting the "all"-indexed element from `c` given `index`.
fn lookup_index(c: &Collection, index: usize) -> JsResult<Option<(Rc<Shared>, NodeId)>> {
    match c {
        Collection::Static(list, _) => {
            let Some(member) = list.members()?.get(index) else {
                return Ok(None);
            };
            Ok(Some(member.resolve()?))
        }
        Collection::Live {
            root, src, cursor, ..
        } => {
            let (id, shared) = this_wrapper(root)?;
            let node = read(&shared, id, |d| cursor.item(&shared, d, id, src, index))?;
            Ok(node.map(|node| (shared, node)))
        }
    }
}

/// Getting the "all"-named element(s) from `c` given `name`. Uses the
/// collection's first-match index when a recent enumeration built it, so a
/// loop over the keys does not rescan the document for each one.
fn lookup_name(c: &Collection, name: &str) -> JsResult<Named> {
    if name.is_empty() {
        return Ok(Named::None);
    }
    let Collection::Live {
        interface,
        root,
        src,
        names,
        ..
    } = c
    else {
        return Ok(Named::None);
    };
    let all = *interface == Interface::HtmlAllCollection;
    let (root, shared) = this_wrapper(root)?;
    let found = read(&shared, root, |doc| {
        if all && let Some(hit) = names.lookup(&shared, root, doc, name) {
            return hit;
        }
        let mut first = None;
        let mut many = false;
        for node in src.iter(&shared, doc, root, None) {
            if super::matches_all_name(doc, node, name) {
                if first.is_some() {
                    many = true;
                    break;
                }
                first = Some(node);
            }
        }
        first.map(|first| names::Hit { first, many })
    })?;
    Ok(match found {
        None => Named::None,
        Some(hit) if hit.many => Named::Many(shared, root, name.to_owned()),
        Some(hit) => Named::One(shared, hit.first),
    })
}

/// Whether `c` has at least one element matching `name`; stops at the first.
fn named_exists(c: &Collection, name: &str) -> JsResult<bool> {
    if name.is_empty() {
        return Ok(false);
    }
    let Collection::Live {
        interface,
        root,
        src,
        names,
        ..
    } = c
    else {
        return Ok(false);
    };
    let all = *interface == Interface::HtmlAllCollection;
    let (root, shared) = this_wrapper(root)?;
    read(&shared, root, |doc| {
        if all && let Some(hit) = names.lookup(&shared, root, doc, name) {
            return hit.is_some();
        }
        src.iter(&shared, doc, root, None)
            .any(|node| super::matches_all_name(doc, node, name))
    })
}

/// Getting the "all"-indexed or named element(s) from `c` given a string.
fn resolve_text(c: &Collection, text: &str) -> JsResult<Resolved> {
    Ok(match array_index(text) {
        Some(index) => Resolved::Index(lookup_index(c, index)?),
        None => Resolved::Named(lookup_name(c, text)?),
    })
}

fn materialize(resolved: Resolved, ctx: &mut Context) -> JsResult<JsValue> {
    match resolved {
        Resolved::Index(Some((shared, node))) | Resolved::Named(Named::One(shared, node)) => {
            wrap(&shared, node)
        }
        Resolved::Index(None) | Resolved::Named(Named::None) => Ok(JsValue::null()),
        Resolved::Named(Named::Many(shared, root, name)) => {
            live_list(ctx, &shared, root, Source::NamedAll { name }, true)
        }
    }
}

/// `[[Call]]` of an `HTMLAllCollection`: ignores `thisArgument`, returns null
/// without an argument or with `undefined`, and otherwise gets the element(s)
/// for the argument converted to a string.
fn call(_: &JsValue, args: &[JsValue], backing: &JsValue, ctx: &mut Context) -> JsResult<JsValue> {
    let Some(arg) = args.first() else {
        return Ok(JsValue::null());
    };
    if arg.is_undefined() {
        return Ok(JsValue::null());
    }
    let text = arg.to_string(ctx)?.to_std_string_escaped();
    let backing = backing.as_object().ok_or_else(illegal)?;
    let resolved = {
        let c = backing.downcast_ref::<Collection>().ok_or_else(illegal)?;
        resolve_text(&c, &text)?
    };
    materialize(resolved, ctx)
}

fn trap_get(_: &JsValue, args: &[JsValue], ctx: &mut Context) -> JsResult<JsValue> {
    let target = args
        .first()
        .and_then(JsValue::as_object)
        .ok_or_else(illegal)?
        .clone();
    let raw = args.get(1).cloned().unwrap_or_default();
    let key = raw.to_property_key(ctx)?;
    if let PropertyKey::Index(i) = &key {
        let backing = backing_of(&target, ctx)?;
        let node = {
            let c = backing.downcast_ref::<Collection>().ok_or_else(illegal)?;
            lookup_index(&c, i.get() as usize)?
        };
        return match node {
            Some((shared, id)) => wrap(&shared, id),
            None => Ok(JsValue::undefined()),
        };
    }
    if let PropertyKey::String(name) = &key
        && !target.has_property(key.clone(), ctx)?
    {
        let name = name.to_std_string_escaped();
        let backing = backing_of(&target, ctx)?;
        let found = {
            let c = backing.downcast_ref::<Collection>().ok_or_else(illegal)?;
            lookup_name(&c, &name)?
        };
        match found {
            Named::None => {}
            Named::One(shared, id) => return wrap(&shared, id),
            Named::Many(shared, root, name) => {
                return live_list(ctx, &shared, root, Source::NamedAll { name }, true);
            }
        }
    }
    let receiver = args.get(2).cloned().unwrap_or_default();
    reflect_get(&[target.into(), raw, receiver], ctx)
}

fn trap_has(_: &JsValue, args: &[JsValue], ctx: &mut Context) -> JsResult<JsValue> {
    let target = args
        .first()
        .and_then(JsValue::as_object)
        .ok_or_else(illegal)?
        .clone();
    let key = args
        .get(1)
        .cloned()
        .unwrap_or_default()
        .to_property_key(ctx)?;
    if let PropertyKey::Index(i) = &key {
        let backing = backing_of(&target, ctx)?;
        let c = backing.downcast_ref::<Collection>().ok_or_else(illegal)?;
        return Ok(JsValue::from((i.get() as usize) < c.len()?));
    }
    let has = target.has_property(key.clone(), ctx)?;
    if has {
        return Ok(JsValue::from(true));
    }
    if let PropertyKey::String(name) = &key {
        let backing = backing_of(&target, ctx)?;
        let c = backing.downcast_ref::<Collection>().ok_or_else(illegal)?;
        if named_exists(&c, &name.to_std_string_escaped())? {
            return Ok(JsValue::from(true));
        }
    }
    Ok(JsValue::from(false))
}

fn trap_describe(_: &JsValue, args: &[JsValue], ctx: &mut Context) -> JsResult<JsValue> {
    let target = args
        .first()
        .and_then(JsValue::as_object)
        .ok_or_else(illegal)?
        .clone();
    let key = args
        .get(1)
        .cloned()
        .unwrap_or_default()
        .to_property_key(ctx)?;
    let entry = if let PropertyKey::Index(i) = &key {
        let backing = backing_of(&target, ctx)?;
        let node = {
            let c = backing.downcast_ref::<Collection>().ok_or_else(illegal)?;
            lookup_index(&c, i.get() as usize)?
        };
        match node {
            Some((shared, id)) => Some((wrap(&shared, id)?, true)),
            None => return Ok(JsValue::undefined()),
        }
    } else if let PropertyKey::String(name) = &key
        && !target.has_property(key.clone(), ctx)?
    {
        let name = name.to_std_string_escaped();
        let backing = backing_of(&target, ctx)?;
        let named = {
            let c = backing.downcast_ref::<Collection>().ok_or_else(illegal)?;
            lookup_name(&c, &name)?
        };
        match named {
            Named::None => None,
            Named::One(shared, id) => Some((wrap(&shared, id)?, false)),
            Named::Many(shared, root, name) => Some((
                live_list(ctx, &shared, root, Source::NamedAll { name }, true)?,
                false,
            )),
        }
    } else {
        None
    };
    if let Some((value, enumerable)) = entry {
        let desc = JsObject::with_null_proto();
        desc.create_data_property_or_throw(js_string!("value"), value, ctx)?;
        desc.create_data_property_or_throw(js_string!("writable"), false, ctx)?;
        desc.create_data_property_or_throw(js_string!("enumerable"), enumerable, ctx)?;
        desc.create_data_property_or_throw(js_string!("configurable"), true, ctx)?;
        return Ok(desc.into());
    }
    super::reflect_describe(args, ctx)
}

fn trap_keys(_: &JsValue, args: &[JsValue], ctx: &mut Context) -> JsResult<JsValue> {
    let target = args
        .first()
        .and_then(JsValue::as_object)
        .ok_or_else(illegal)?
        .clone();
    let backing = backing_of(&target, ctx)?;
    let (len, candidates) = {
        let c = backing.downcast_ref::<Collection>().ok_or_else(illegal)?;
        (c.len()?, names::candidates_of(&c, ctx)?)
    };
    let mut visible = Vec::new();
    for key in candidates {
        if !target.has_property(key.clone(), ctx)? {
            visible.push(key);
        }
    }
    let ordinary = target.own_property_keys(ctx)?;
    if !ordinary.is_empty() && !visible.is_empty() {
        #[expect(clippy::mutable_key_type)]
        let own: std::collections::HashSet<_> = ordinary.iter().collect();
        visible.retain(|k| !own.contains(k));
    }
    let keys = (0..len)
        .map(PropertyKey::from)
        .chain(visible)
        .chain(ordinary)
        .map(JsValue::from);
    let result = JsArray::from_iter(keys, ctx);
    result.set_prototype_of(None, ctx)?;
    Ok(result.into())
}

/// Whether `key` is an indexed or visible named property of the collection,
/// which no define, delete or set trap may add, replace or remove.
fn reserved(args: &[JsValue], ctx: &mut Context) -> JsResult<bool> {
    let target = args
        .first()
        .and_then(JsValue::as_object)
        .ok_or_else(illegal)?
        .clone();
    let key = args
        .get(1)
        .cloned()
        .unwrap_or_default()
        .to_property_key(ctx)?;
    match &key {
        PropertyKey::Index(_) => Ok(true),
        PropertyKey::String(name) => {
            if target.has_property(key.clone(), ctx)? {
                return Ok(false);
            }
            let backing = backing_of(&target, ctx)?;
            let c = backing.downcast_ref::<Collection>().ok_or_else(illegal)?;
            named_exists(&c, &name.to_std_string_escaped())
        }
        _ => Ok(false),
    }
}

fn trap_define(_: &JsValue, args: &[JsValue], ctx: &mut Context) -> JsResult<JsValue> {
    if reserved(args, ctx)? {
        return Ok(false.into());
    }
    reflect_define(args, ctx)
}

fn trap_delete(_: &JsValue, args: &[JsValue], ctx: &mut Context) -> JsResult<JsValue> {
    let target = args
        .first()
        .and_then(JsValue::as_object)
        .ok_or_else(illegal)?
        .clone();
    let key = args
        .get(1)
        .cloned()
        .unwrap_or_default()
        .to_property_key(ctx)?;
    if let PropertyKey::Index(i) = &key {
        let backing = backing_of(&target, ctx)?;
        let c = backing.downcast_ref::<Collection>().ok_or_else(illegal)?;
        return Ok(((i.get() as usize) >= c.len()?).into());
    }
    if let PropertyKey::String(name) = &key
        && !target.has_property(key.clone(), ctx)?
    {
        let backing = backing_of(&target, ctx)?;
        let c = backing.downcast_ref::<Collection>().ok_or_else(illegal)?;
        if named_exists(&c, &name.to_std_string_escaped())? {
            return Ok(false.into());
        }
    }
    reflect_delete(args, ctx)
}

fn trap_set(_: &JsValue, args: &[JsValue], ctx: &mut Context) -> JsResult<JsValue> {
    if reserved(args, ctx)? {
        return Ok(false.into());
    }
    reflect_set(args, ctx)
}

fn trap_refuse(_: &JsValue, _: &[JsValue], _: &mut Context) -> JsResult<JsValue> {
    Ok(false.into())
}

/// The handler of every `HTMLAllCollection` proxy: its traps find the
/// collection through the proxy's target in `Unwrap::targets`.
pub(super) fn handler(ctx: &mut Context) -> JsResult<JsObject> {
    let handler = JsObject::with_null_proto();
    for (name, f, arity) in [
        ("get", trap_get as Native, 3),
        ("has", trap_has, 2),
        ("getOwnPropertyDescriptor", trap_describe, 2),
        ("ownKeys", trap_keys, 1),
        ("defineProperty", trap_define, 3),
        ("deleteProperty", trap_delete, 2),
        ("set", trap_set, 4),
        ("preventExtensions", trap_refuse, 1),
    ] {
        let fun = FunctionObjectBuilder::new(ctx.realm(), NativeFunction::from_fn_ptr(f))
            .length(arity)
            .build();
        handler.create_data_property_or_throw(js_string!(name), fun, ctx)?;
    }
    Ok(handler)
}

/// A new `HTMLAllCollection` rooted at the document `root`.
pub(super) fn new_all(ctx: &mut Context, shared: &Rc<Shared>, root: NodeId) -> JsResult<JsObject> {
    let collection = Collection::Live {
        interface: Interface::HtmlAllCollection,
        root: wrap(shared, root)?,
        src: Source::All,
        cursor: cursor::Cursor::default(),
        names: names::Slot::default(),
    };
    let backing = JsObject::from_proto_and_data(None::<JsObject>, collection);
    let handler = {
        let registry = unwrap_data(ctx)?;
        if let Some(handler) = registry.all_handler.get() {
            handler.clone()
        } else {
            let made = handler(ctx)?;
            registry
                .all_handler
                .set(made.clone())
                .map_err(|_| illegal())?;
            made
        }
    };
    let function = FunctionObjectBuilder::new(
        ctx.realm(),
        NativeFunction::from_copy_closure_with_captures(call, JsValue::from(backing.clone())),
    )
    .name(js_string!(""))
    .length(0)
    .build();
    let target: JsObject = function.into();
    target.set_prototype_of(Some(shared.protos.html_all_collection.clone()), ctx)?;
    // The target is a function only so the proxy has [[Call]].
    for key in ["name", "length"] {
        target.delete_property_or_throw(js_string!(key), ctx)?;
    }
    let proxy = ctx.host_proxy(&target, &handler)?;
    let registry = unwrap_data(ctx)?;
    let value: JsValue = backing.into();
    registry.targets.set(&proxy, value.clone(), ctx)?;
    registry.targets.set(&target, value, ctx)?;
    Ok(proxy)
}

fn item(this: &JsValue, args: &[JsValue], ctx: &mut Context) -> JsResult<JsValue> {
    let target = Interface::HtmlAllCollection.receiver(this, ctx)?;
    let Some(arg) = args.first() else {
        return Ok(JsValue::null());
    };
    if arg.is_undefined() {
        return Ok(JsValue::null());
    }
    let text = arg.to_string(ctx)?.to_std_string_escaped();
    let resolved = {
        let c = target.downcast_ref::<Collection>().ok_or_else(illegal)?;
        resolve_text(&c, &text)?
    };
    materialize(resolved, ctx)
}

fn named_item(this: &JsValue, args: &[JsValue], ctx: &mut Context) -> JsResult<JsValue> {
    let target = Interface::HtmlAllCollection.receiver(this, ctx)?;
    let name = arg_string_required(args, 0, ctx, "namedItem")?;
    let found = {
        let c = target.downcast_ref::<Collection>().ok_or_else(illegal)?;
        lookup_name(&c, &name)?
    };
    match found {
        Named::None => Ok(JsValue::null()),
        Named::One(shared, node) => wrap(&shared, node),
        Named::Many(shared, root, name) => {
            live_list(ctx, &shared, root, Source::NamedAll { name }, true)
        }
    }
}

/// `HTMLAllCollection.prototype`: `length`, `item`, `namedItem` and iteration.
pub(super) fn members(b: &mut Builder<'_>) {
    getter(b, "length", |t, _, ctx| {
        Interface::HtmlAllCollection.length(t, ctx)
    });
    method(b, "item", 0, item);
    method(b, "namedItem", 1, named_item);
    b.method(NativeFunction::from_fn_ptr(values), iterator_binding(), 0);
}
