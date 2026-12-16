//! Bridge the document's ordered reaction records to the realm's registry.
//! Drop every document borrow before entering a user constructor or callback.
use super::{Shared, illegal, platform::factory, string_or_null, this_element, this_wrapper, wrap};
use boa_engine::{
    Context, JsObject, JsResult, JsString, JsValue, js_string, object::builtins::JsArray,
};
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
            JsString::from(if e.namespace == Namespace::Xml {
                e.name.rsplit(':').next().unwrap_or_default()
            } else {
                e.name.as_str()
            })
            .into()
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
                Reaction::Reset(id) => (id, "formResetCallback", vec![]),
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

/// The document can exist without Fetch. When a host does attach, give
/// FormData and ElementInternals private operations in this realm only.
struct Controls(JsObject);

pub(super) fn form_controls(ctx: &Context) -> JsResult<JsObject> {
    ctx.get_data::<Controls>()
        .map(|c| c.0.clone())
        .ok_or_else(illegal)
}

pub(super) static BINDING: super::lazy::Binding = super::lazy::Binding {
    source: include_str!("custom.js"),
    hooks: &[watch, name, take],
};

pub(super) fn install(ctx: &mut Context, lazy: &super::lazy::Lazy) -> JsResult<()> {
    use super::lazy::{HIDDEN, READ_ONLY};
    ctx.insert_data(Documents::default());
    let source = format!(
        "(function(n,...hooks){{const validation=({})(...hooks);({})(validation.host);return ({})(n,validation)}})",
        include_str!("validation.js"),
        include_str!("aria.js"),
        include_str!("custom_core.js")
    );
    let core = factory(
        ctx,
        &source,
        &[
            name,
            validity,
            super::forms::owner,
            super::forms::collection,
            super::navigation::form::check_submitter,
        ],
    )?;
    let controls = core
        .as_object()
        .ok_or_else(illegal)?
        .get(js_string!("controls"), ctx)?
        .as_object()
        .ok_or_else(illegal)?;
    ctx.insert_data(Controls(controls));
    let global = ctx.global_object();
    lazy.defer_with(
        ctx,
        &BINDING,
        &[
            (&global, "CustomElementRegistry", HIDDEN),
            (&global, "customElements", READ_ONLY),
        ],
        Some(core),
    )?;
    Ok(())
}

fn validity(_: &JsValue, args: &[JsValue], _: &mut Context) -> JsResult<JsValue> {
    let (id, s) = this_element(args.first().ok_or_else(illegal)?)?;
    let op = args.get(1).and_then(JsValue::as_number).unwrap_or_default() as u32;
    let text = || {
        let text = args
            .get(2)
            .and_then(JsValue::as_string)
            .ok_or_else(illegal)?;
        if text.len() > 1 << 20 {
            return Err(s.exc("QuotaExceededError", "Control data limit"));
        }
        Ok(text.to_std_string_lossy())
    };
    let mut doc = s.doc_mut()?;
    let ok = match op {
        0 => return Ok(doc.validity_flags(id).into()),
        1 => return Ok(doc.will_validate(id).into()),
        2 => return Ok(JsString::from(doc.validation_message(id)).into()),
        3 => doc.set_validity(
            id,
            args.get(3).and_then(JsValue::as_number).unwrap_or_default() as u16,
            text()?,
        ),
        4 => {
            doc.report_invalid(id);
            true
        }
        5 => doc.associate_control(id),
        6 => doc.set_custom_entries(id, serde_json::from_str(&text()?).map_err(|_| illegal())?),
        7 => doc.change_custom_state(id, text()?, args.get(3).is_some_and(JsValue::to_boolean)),
        8 => return Ok(lode_dom::forms::is_disabled(&doc, id).into()),
        9 => {
            doc.mark_interaction(id, true);
            true
        }
        _ => return Err(illegal()),
    };
    if !ok {
        return Err(s.exc("QuotaExceededError", "Form control limit"));
    }
    Ok(JsValue::undefined())
}
