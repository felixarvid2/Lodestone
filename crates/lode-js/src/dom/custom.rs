//! Bridge the document's ordered reaction records to the realm's registry.
//! Drop every document borrow before entering a user constructor or callback.
use super::{Shared, illegal, platform::factory, string_or_null, this_element, this_wrapper, wrap};
use boa_engine::{Context, JsResult, JsString, JsValue, js_string, object::builtins::JsArray};
use lode_dom::{Namespace, custom::Reaction};
use std::{
    cell::RefCell,
    rc::{Rc, Weak},
};

#[derive(Default)]
struct Documents(RefCell<Vec<Weak<Shared>>>);

fn watch(_: &JsValue, args: &[JsValue], ctx: &mut Context) -> JsResult<JsValue> {
    let (id, shared) = this_wrapper(args.first().ok_or_else(illegal)?)?;
    let docs = ctx.get_data::<Documents>().ok_or_else(illegal)?;
    let mut list = docs.0.borrow_mut();
    list.retain(|d| d.strong_count() > 0);
    if !list.iter().any(|d| d.as_ptr() == Rc::as_ptr(&shared)) {
        list.push(Rc::downgrade(&shared));
    }
    let mut doc = shared.doc_mut()?;
    if let Some(name) = args.get(1).and_then(JsValue::as_string) {
        doc.watch_custom_name(name.to_std_string_lossy());
    } else {
        doc.mark_upgraded(id);
    }
    Ok(JsValue::undefined())
}

fn name(_: &JsValue, args: &[JsValue], _: &mut Context) -> JsResult<JsValue> {
    let (id, s) = this_element(args.first().ok_or_else(illegal)?)?;
    let doc = s.doc()?;
    let e = doc.element(id).ok_or_else(illegal)?;
    Ok(
        if e.namespace == Namespace::Html || args.get(1).is_some_and(JsValue::to_boolean) {
            JsString::from(e.name.as_str()).into()
        } else {
            JsValue::null()
        },
    )
}

fn targets(ctx: &Context) -> Vec<Rc<Shared>> {
    let Some(docs) = ctx.get_data::<Documents>() else {
        return vec![];
    };
    docs.0
        .borrow()
        .iter()
        .filter_map(Weak::upgrade)
        .filter(|s| s.doc().is_ok_and(|d| d.reactions_pending()))
        .collect()
}

pub(crate) fn pending(ctx: &Context) -> bool {
    !targets(ctx).is_empty()
}

fn take(_: &JsValue, _: &[JsValue], ctx: &mut Context) -> JsResult<JsValue> {
    let mut records = vec![];
    for s in targets(ctx) {
        let batch = s.doc_mut()?.take_reactions();
        for r in batch {
            let (id, kind, args) = match r {
                Reaction::Connected(id) => (id, "connectedCallback", vec![]),
                Reaction::Disconnected(id) => (id, "disconnectedCallback", vec![]),
                Reaction::Attribute(id, key, old, new) => (
                    id,
                    "attributeChangedCallback",
                    vec![
                        JsString::from(key).into(),
                        string_or_null(old),
                        string_or_null(new),
                        JsValue::null(),
                    ],
                ),
            };
            if s.doc()?.get(id).is_none() {
                continue;
            }
            let values = [
                wrap(&s, id)?,
                JsString::from(kind).into(),
                JsArray::from_iter(args, ctx).into(),
            ];
            records.push(JsArray::from_iter(values, ctx).into());
        }
    }
    Ok(JsArray::from_iter(records, ctx).into())
}

pub(super) fn flush(ctx: &mut Context) -> JsResult<()> {
    if pending(ctx) {
        let driver = ctx.global_object().get(js_string!("__lodeCustom"), ctx)?;
        driver
            .as_callable()
            .ok_or_else(illegal)?
            .call(&JsValue::undefined(), &[], ctx)?;
    }
    Ok(())
}

pub(super) fn install(ctx: &mut Context) -> JsResult<()> {
    ctx.insert_data(Documents::default());
    factory(ctx, include_str!("custom.js"), &[watch, name, take])?;
    Ok(())
}
