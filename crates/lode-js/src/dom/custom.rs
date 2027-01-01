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

pub(super) fn name(_: &JsValue, args: &[JsValue], _: &mut Context) -> JsResult<JsValue> {
    let (id, s) = this_element(args.first().ok_or_else(illegal)?)?;
    let doc = s.doc()?;
    let e = doc.element(id).ok_or_else(illegal)?;
    let html =
        e.namespace == Namespace::Html || doc.xml_namespace(id) == Some(super::markup::xml::XHTML);
    Ok(if html || args.get(1).is_some_and(JsValue::to_boolean) {
        JsString::from(super::node::local_name(e)).into()
    } else {
        JsValue::null()
    })
}

/// The is value of an element (`null` when it has none).
fn is_value(_: &JsValue, args: &[JsValue], _: &mut Context) -> JsResult<JsValue> {
    let (id, s) = this_element(args.first().ok_or_else(illegal)?)?;
    let doc = s.doc()?;
    let e = doc.element(id).ok_or_else(illegal)?;
    Ok(string_or_null(e.is.clone()))
}

/// Whether a local name has a real HTML interface (not `HTMLUnknownElement`).
fn known(_: &JsValue, args: &[JsValue], _: &mut Context) -> JsResult<JsValue> {
    let name = args
        .first()
        .and_then(JsValue::as_string)
        .ok_or_else(illegal)?
        .to_std_string_lossy();
    Ok(super::interfaces::known_html_element(&name).into())
}

/// Whether an HTML element interface owns a local name.
fn interface_has(_: &JsValue, args: &[JsValue], _: &mut Context) -> JsResult<JsValue> {
    let interface = args
        .first()
        .and_then(JsValue::as_string)
        .ok_or_else(illegal)?
        .to_std_string_lossy();
    let local = args
        .get(1)
        .and_then(JsValue::as_string)
        .ok_or_else(illegal)?
        .to_std_string_lossy();
    Ok(super::interfaces::interface_has(&interface, &local).into())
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

/// Whether the form owners and disabled states of form-associated elements have to be compared.
fn stale_owners(_: &JsValue, _: &[JsValue], ctx: &mut Context) -> JsResult<JsValue> {
    let mut stale = false;
    for s in targets(ctx) {
        stale |= s.doc_mut()?.take_stale_owners();
    }
    Ok(stale.into())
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
    hooks: &[
        watch,
        name,
        take,
        super::shadow::inside,
        stale_owners,
        is_value,
        known,
        interface_has,
    ],
};

pub(super) static VALIDATION: super::lazy::Binding = super::lazy::Binding {
    source: include_str!("constraints.js"),
    hooks: &[
        validity,
        super::forms::owner,
        super::forms::control_snapshot,
        super::navigation::form::check_submitter,
    ],
};

// Match a borrowed Web IDL member against the actual HTML element, independently
// of the wrapper's prototype. The order is the one passed to constraints.js.
const CONTROL_TAGS: [&str; 8] = [
    "input", "textarea", "select", "button", "fieldset", "output", "object", "form",
];

fn constraints(
    ctx: &mut Context,
    lazy: &super::lazy::Lazy,
    p: &super::Protos,
    controls: &JsObject,
) -> JsResult<()> {
    use super::lazy::{self, ENUMERABLE, HIDDEN, METHOD, READ_ONLY};
    let targets = [
        &p.input,
        &p.textarea,
        &p.select,
        &p.button,
        &p.fieldset,
        &p.output,
        &p.object,
        &p.form,
    ];
    let prototypes = JsArray::from_iter(targets.iter().map(|t| (*t).clone().into()), ctx);
    let global = ctx.global_object();
    let mut surface = vec![
        (&p.form, "requestSubmit", METHOD),
        (&p.form, "noValidate", ENUMERABLE),
    ];
    for key in ["min", "max", "step", "pattern"] {
        surface.push((&p.input, key, ENUMERABLE));
    }
    for target in [&p.input, &p.textarea] {
        surface.push((target, "maxLength", ENUMERABLE));
        surface.push((target, "minLength", ENUMERABLE));
    }
    for target in [&p.input, &p.button] {
        surface.push((target, "formNoValidate", ENUMERABLE));
    }
    for target in [&p.fieldset, &p.output, &p.object] {
        surface.push((target, "form", ENUMERABLE | READ_ONLY));
        surface.push((target, "name", ENUMERABLE));
    }
    surface.push((&p.fieldset, "disabled", ENUMERABLE));
    for target in targets {
        for key in ["validity", "willValidate", "validationMessage"] {
            surface.push((target, key, ENUMERABLE | READ_ONLY));
        }
        for key in ["setCustomValidity", "checkValidity", "reportValidity"] {
            surface.push((target, key, METHOD));
        }
    }
    surface.push((&global, "ValidityState", HIDDEN));
    let capture = lazy::capture(ctx, include_str!("custom_capture.js"))?;
    let args = [prototypes.into(), controls.get(js_string!("flags"), ctx)?];
    let ops = capture
        .as_callable()
        .ok_or_else(illegal)?
        .call(&JsValue::undefined(), &args, ctx)?;
    let ensure = lazy.defer_with(ctx, &VALIDATION, &surface, Some(ops))?;
    controls
        .get(js_string!("connectValidation"), ctx)?
        .as_callable()
        .ok_or_else(illegal)?
        .call(&JsValue::undefined(), &[ensure.into()], ctx)?;
    Ok(())
}

pub(super) fn install(
    ctx: &mut Context,
    lazy: &super::lazy::Lazy,
    p: &super::Protos,
) -> JsResult<()> {
    use super::lazy::{HIDDEN, READ_ONLY};
    ctx.insert_data(Documents::default());
    let core = factory(
        ctx,
        // validation.js and custom_core.js as one script (build.rs).
        include_str!(concat!(env!("OUT_DIR"), "/custom.js")),
        &[validity, super::forms::owner, super::forms::collection],
    )?;
    let controls = core
        .as_object()
        .ok_or_else(illegal)?
        .get(js_string!("controls"), ctx)?
        .as_object()
        .ok_or_else(illegal)?;
    constraints(ctx, lazy, p, &controls)?;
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
    if op == 10 {
        let index = args
            .get(2)
            .and_then(JsValue::as_number)
            .ok_or_else(illegal)? as usize;
        let name = CONTROL_TAGS.get(index).ok_or_else(illegal)?;
        let doc = s.doc()?;
        if !doc.is_html_element(id) || !doc.is_element(id, name) {
            return Err(illegal());
        }
        return Ok(args[0].clone());
    }
    let text = || {
        let text = args
            .get(2)
            .and_then(JsValue::as_string)
            .ok_or_else(illegal)?;
        if text.len() > 16 << 20 {
            return Err(s.exc("QuotaExceededError", "Control data limit"));
        }
        Ok(text.to_std_string_lossy())
    };
    if op == 11 {
        // Match the decimal attributes used by Document::validity_flags.
        let key = text()?;
        let doc = s.doc()?;
        let value = doc
            .element(id)
            .and_then(|el| el.attr(&key))
            .and_then(|s| s.parse::<u32>().ok())
            .and_then(|n| i32::try_from(n).ok())
            .unwrap_or(-1);
        return Ok(value.into());
    }
    if op == 12 {
        let root = s.doc()?.shadow_root(id);
        return super::wrap_opt(&s, root);
    }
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
