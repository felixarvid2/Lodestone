//! Indexed own properties on the native DOM collection proxy. Real own
//! properties are ordinary expandos. Index slots are always virtual, even
//! when the underlying list grows. The target must stay extensible.
use super::{Collection, illegal, item_value, names, trap_get, trap_has};
use crate::dom::Native;
use boa_engine::{
    Context, JsObject, JsResult, JsValue, NativeFunction, js_string,
    object::{FunctionObjectBuilder, builtins::JsArray},
    property::PropertyKey,
};

struct Reflect {
    describe: JsObject,
    define: JsObject,
    delete: JsObject,
    set: JsObject,
}

pub(super) fn install(ctx: &mut Context) -> JsResult<()> {
    let reflect = ctx.intrinsics().objects().reflect();
    let mut method = |name| reflect.get(name, ctx)?.as_callable().ok_or_else(illegal);
    let functions = Reflect {
        describe: method(js_string!("getOwnPropertyDescriptor"))?,
        define: method(js_string!("defineProperty"))?,
        delete: method(js_string!("deleteProperty"))?,
        set: method(js_string!("set"))?,
    };
    ctx.insert_data(functions);
    Ok(())
}

pub(super) fn handler(ctx: &mut Context) -> JsResult<JsObject> {
    let handler = ctx.host_handler(std::rc::Rc::new(super::Fast))?;
    for (name, f, arity) in [
        ("get", trap_get as Native, 3),
        ("has", trap_has, 2),
        ("getOwnPropertyDescriptor", describe, 2),
        ("ownKeys", keys, 1),
        ("defineProperty", define, 3),
        ("deleteProperty", delete, 2),
        ("set", set, 4),
        ("preventExtensions", refuse, 1),
    ] {
        let fun = FunctionObjectBuilder::new(ctx.realm(), NativeFunction::from_fn_ptr(f))
            .length(arity)
            .build();
        handler.create_data_property_or_throw(js_string!(name), fun, ctx)?;
    }
    Ok(handler)
}

fn target(args: &[JsValue]) -> JsResult<JsObject> {
    args.first()
        .and_then(JsValue::as_object)
        .ok_or_else(illegal)
}

fn property(args: &[JsValue], ctx: &mut Context) -> JsResult<PropertyKey> {
    args.get(1).ok_or_else(illegal)?.to_property_key(ctx)
}

fn reserved(args: &[JsValue], ctx: &mut Context) -> JsResult<bool> {
    let key = property(args, ctx)?;
    Ok(
        matches!(key, PropertyKey::Index(_))
            || names::visible(&target(args)?, &key, ctx)?.is_some(),
    )
}

fn keys(_: &JsValue, args: &[JsValue], ctx: &mut Context) -> JsResult<JsValue> {
    let obj = target(args)?;
    let len = obj
        .downcast_ref::<Collection>()
        .ok_or_else(illegal)?
        .len()?;
    let mut visible = Vec::new();
    for key in names::candidates(&obj, ctx)? {
        if !obj.has_property(key.clone(), ctx)? {
            visible.push(key);
        }
    }
    // A prototype trap can have installed a new expando since that name
    // was examined. Include real properties exactly once in their own order.
    let ordinary = obj.own_property_keys(ctx)?;
    if !ordinary.is_empty() && !visible.is_empty() {
        // The cells in a key hold its heap handle; it hashes and compares by its text or symbol.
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

fn describe(_: &JsValue, args: &[JsValue], ctx: &mut Context) -> JsResult<JsValue> {
    let obj = target(args)?;
    let key = property(args, ctx)?;
    let entry = if let PropertyKey::Index(i) = key {
        let Some(node) = item_value(obj.downcast_ref(), i.get() as usize)? else {
            return Ok(JsValue::undefined());
        };
        Some((node, true))
    } else if let Some((shared, id)) = names::visible(&obj, &key, ctx)? {
        Some((crate::dom::wrap(&shared, id)?, false))
    } else {
        None
    };
    if let Some((node, enumerable)) = entry {
        let desc = JsObject::with_null_proto();
        desc.create_data_property_or_throw(js_string!("value"), node, ctx)?;
        desc.create_data_property_or_throw(js_string!("writable"), false, ctx)?;
        desc.create_data_property_or_throw(js_string!("enumerable"), enumerable, ctx)?;
        desc.create_data_property_or_throw(js_string!("configurable"), true, ctx)?;
        return Ok(desc.into());
    }
    reflect_describe(args, ctx)
}

/// `Reflect.getOwnPropertyDescriptor(...args)` as it was before any page script, for a trap.
pub(in crate::dom) fn reflect_describe(args: &[JsValue], ctx: &mut Context) -> JsResult<JsValue> {
    let f = ctx
        .get_data::<Reflect>()
        .ok_or_else(illegal)?
        .describe
        .clone();
    let result = f.call(&JsValue::undefined(), args, ctx)?;
    // Reflect returns a fresh descriptor. The proxy machinery will read
    // even missing fields on it, so remove the page-controlled prototype.
    if let Some(descriptor) = result.as_object() {
        descriptor.set_prototype_of(None, ctx)?;
    }
    Ok(result)
}

fn call_reflect(
    which: fn(&Reflect) -> &JsObject,
    args: &[JsValue],
    ctx: &mut Context,
) -> JsResult<JsValue> {
    let f = (which)(ctx.get_data::<Reflect>().ok_or_else(illegal)?).clone();
    f.call(&JsValue::undefined(), args, ctx)
}

/// `Reflect.defineProperty(...args)` for a trap of a list that handles its own
/// reserved names. Boa created this descriptor specifically for the trap, so
/// remove its page-controlled prototype before Reflect interprets absent fields.
pub(in crate::dom) fn reflect_define(args: &[JsValue], ctx: &mut Context) -> JsResult<JsValue> {
    let descriptor = args
        .get(2)
        .and_then(JsValue::as_object)
        .ok_or_else(illegal)?;
    descriptor.set_prototype_of(None, ctx)?;
    call_reflect(|r| &r.define, args, ctx)
}

/// `Reflect.deleteProperty(...args)` for a trap of a list that handled its own
/// reserved names.
pub(in crate::dom) fn reflect_delete(args: &[JsValue], ctx: &mut Context) -> JsResult<JsValue> {
    call_reflect(|r| &r.delete, args, ctx)
}

/// `Reflect.set(...args)` for a trap of a list that handled its own reserved
/// names.
pub(in crate::dom) fn reflect_set(args: &[JsValue], ctx: &mut Context) -> JsResult<JsValue> {
    call_reflect(|r| &r.set, args, ctx)
}

fn define(_: &JsValue, args: &[JsValue], ctx: &mut Context) -> JsResult<JsValue> {
    if reserved(args, ctx)? {
        return Ok(false.into());
    }
    reflect_define(args, ctx)
}

fn delete(_: &JsValue, args: &[JsValue], ctx: &mut Context) -> JsResult<JsValue> {
    let obj = target(args)?;
    let key = property(args, ctx)?;
    if let PropertyKey::Index(i) = key {
        let len = obj
            .downcast_ref::<Collection>()
            .ok_or_else(illegal)?
            .len()?;
        return Ok(((i.get() as usize) >= len).into());
    }
    if names::visible(&obj, &key, ctx)?.is_some() {
        return Ok(false.into());
    }
    reflect_delete(args, ctx)
}

fn set(_: &JsValue, args: &[JsValue], ctx: &mut Context) -> JsResult<JsValue> {
    if reserved(args, ctx)? {
        return Ok(false.into());
    }
    reflect_set(args, ctx)
}

fn refuse(_: &JsValue, _: &[JsValue], _: &mut Context) -> JsResult<JsValue> {
    Ok(false.into())
}
