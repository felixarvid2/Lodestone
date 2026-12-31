//! HTML, the legacy `DOMStringList` interface: an immutable, bounded list of strings with
//! indexed access, `item()`, `contains()` and iteration. The engine exposes it through
//! `location.ancestorOrigins`; a page cannot construct one.
//!
//! The list is copied into own indexed properties when the object is made, so the values are
//! fixed for its lifetime (the spec's associated list is not live). At most [`MAX_ITEMS`] items
//! are kept; callers supply at most that many.

use std::rc::Rc;

use boa_engine::object::FunctionObjectBuilder;
use boa_engine::object::builtins::JsArray;
use boa_engine::property::{Attribute, PropertyDescriptor};
use boa_engine::{
    Context, JsData, JsObject, JsResult, JsString, JsSymbol, JsValue, NativeFunction, js_string,
};
use boa_gc::{Finalize, Trace};

use super::{Builder, getter, illegal, method, type_error};

/// The most strings one `DOMStringList` holds. Further items are dropped when it is made.
pub(super) const MAX_ITEMS: usize = 65_536;

/// The list behind a `DOMStringList` object.
#[derive(JsData, Trace, Finalize)]
struct StringList {
    #[unsafe_ignore_trace]
    items: Rc<Vec<String>>,
}

fn this_items(this: &JsValue) -> JsResult<Rc<Vec<String>>> {
    let Some(object) = this.as_object() else {
        return Err(illegal());
    };
    let list = object.downcast_ref::<StringList>().ok_or_else(illegal)?;
    Ok(Rc::clone(&list.items))
}

/// `length` (HTML, DOMStringList).
fn length(this: &JsValue, _: &[JsValue], _: &mut Context) -> JsResult<JsValue> {
    Ok((this_items(this)?.len() as f64).into())
}

/// `item(index)`: the string at `index` converted to an `unsigned long`, or null.
fn item(this: &JsValue, args: &[JsValue], ctx: &mut Context) -> JsResult<JsValue> {
    let items = this_items(this)?;
    let arg = args.first().ok_or_else(|| {
        type_error(
            "Failed to execute 'item' on 'DOMStringList': 1 argument required, but only 0 present.",
        )
    })?;
    let index = arg.to_u32(ctx)? as usize;
    Ok(match items.get(index) {
        Some(s) => JsString::from(s.as_str()).into(),
        None => JsValue::null(),
    })
}

/// `contains(string)`: whether the list has exactly this string (a `DOMString`).
fn contains(this: &JsValue, args: &[JsValue], ctx: &mut Context) -> JsResult<JsValue> {
    let items = this_items(this)?;
    let arg = args.first().ok_or_else(|| {
        type_error(
            "Failed to execute 'contains' on 'DOMStringList': 1 argument required, but only 0 present.",
        )
    })?;
    let needle = arg.to_string(ctx)?.to_std_string_escaped();
    Ok(items.contains(&needle).into())
}

/// `[Symbol.iterator]()`: the values, in order.
fn values(this: &JsValue, _: &[JsValue], ctx: &mut Context) -> JsResult<JsValue> {
    let items = this_items(this)?;
    let array = JsArray::from_iter(items.iter().map(|s| JsString::from(s.as_str()).into()), ctx);
    let values = ctx.intrinsics().objects().array_prototype_values();
    values.call(&array.into(), &[], ctx)
}

/// The members of `DOMStringList.prototype`.
pub(super) fn members(b: &mut Builder<'_>) {
    getter(b, "length", length);
    method(b, "item", 1, item);
    method(b, "contains", 1, contains);
    let values =
        FunctionObjectBuilder::new(b.context().realm(), NativeFunction::from_fn_ptr(values))
            .name(js_string!("[Symbol.iterator]"))
            .length(0)
            .build();
    b.property(
        JsSymbol::iterator(),
        values,
        Attribute::WRITABLE | Attribute::CONFIGURABLE,
    );
}

/// A new `DOMStringList` with `proto` as its prototype, holding at most [`MAX_ITEMS`] of `items`.
pub(super) fn new(
    proto: &JsObject,
    mut items: Vec<String>,
    ctx: &mut Context,
) -> JsResult<JsObject> {
    items.truncate(MAX_ITEMS);
    let items = Rc::new(items);
    let object = JsObject::from_proto_and_data(
        proto.clone(),
        StringList {
            items: Rc::clone(&items),
        },
    );
    for (i, s) in items.iter().enumerate() {
        let descriptor = PropertyDescriptor::builder()
            .value(JsString::from(s.as_str()))
            .writable(true)
            .enumerable(true)
            .configurable(true);
        object.define_property_or_throw(i as u32, descriptor, ctx)?;
    }
    Ok(object)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{JsContext, Limits};

    #[test]
    fn a_list_keeps_at_most_the_item_cap() {
        let mut c = JsContext::new(Limits::default());
        let proto = c.ctx.global_object();
        let items: Vec<String> = (0..MAX_ITEMS + 10).map(|i| i.to_string()).collect();
        let list = new(&proto, items, &mut c.ctx).unwrap();
        let value: JsValue = list.into();
        assert_eq!(
            length(&value, &[], &mut c.ctx).unwrap(),
            JsValue::from(MAX_ITEMS as f64)
        );
        assert_eq!(
            item(&value, &[(MAX_ITEMS - 1).into()], &mut c.ctx).unwrap(),
            JsString::from((MAX_ITEMS - 1).to_string()).into()
        );
        assert_eq!(
            item(&value, &[MAX_ITEMS.into()], &mut c.ctx).unwrap(),
            JsValue::null()
        );
    }
}
