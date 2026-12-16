//! The submit event runs in the caller's JavaScript frame. Only the
//! navigation is deferred. This keeps cancellation and listener edits synchronous.

use boa_engine::{
    Context, JsObject, JsResult, JsValue, NativeFunction, Script, Source, js_string,
    property::PropertyDescriptor,
};
use lode_dom::{NodeId, forms};
use std::rc::Rc;

use super::super::{HostEvent, HostTarget, arg_node_opt, this_element};
use super::{Builder, Request, Shared, events, illegal, method, nav, type_error};

fn form(this: &JsValue) -> JsResult<(NodeId, Rc<Shared>)> {
    let (id, shared) = this_element(this)?;
    {
        let doc = shared.doc()?;
        if !doc.is_html_element(id) || !doc.is_element(id, "form") {
            return Err(illegal());
        }
    }
    Ok((id, shared))
}

fn submitter(s: &Rc<Shared>, id: NodeId, v: Option<&JsValue>) -> JsResult<Option<NodeId>> {
    let Some(node) = arg_node_opt(s, v, "submitter")? else {
        return Ok(None);
    };
    let doc = s.doc()?;
    if !doc.is_html_element(node) || !doc.element(node).is_some_and(forms::is_submit_button) {
        return Err(type_error("submitter must be a submit button"));
    }
    if forms::form_owner(&doc, node) != Some(id) {
        return Err(s.exc("NotFoundError", "the button does not belong to this form"));
    }
    Ok(Some(node))
}

fn schedule(shared: &Shared, id: NodeId, button: Option<NodeId>) -> JsResult<JsValue> {
    schedule_entries(shared, id, button, None)
}

// Use the same queued navigation and security decisions after a formdata listener edits the list.
pub(in crate::dom) fn edited(args: &[JsValue]) -> JsResult<JsValue> {
    let (id, s) = form(&args[0])?;
    let button = submitter(&s, id, args.get(2))?;
    let data = args
        .get(3)
        .and_then(JsValue::as_string)
        .ok_or_else(illegal)?;
    if data.len() > 8 << 20 {
        return Err(s.exc("QuotaExceededError", "Form data limit"));
    }
    let entries: Vec<(String, String)> =
        serde_json::from_str(&data.to_std_string_lossy()).map_err(|_| illegal())?;
    if entries.len() > 1024 {
        return Err(s.exc("QuotaExceededError", "Form data limit"));
    }
    schedule_entries(&s, id, button, Some(entries))
}
fn schedule_entries(
    shared: &Shared,
    id: NodeId,
    button: Option<NodeId>,
    entries: Option<Vec<(String, String)>>,
) -> JsResult<JsValue> {
    if shared.navigation.borrow().is_none() {
        return Ok(JsValue::undefined());
    }
    {
        let doc = shared.doc()?;
        if !doc.ancestors(id).any(|a| a == doc.root()) {
            return Ok(JsValue::undefined());
        }
    }
    nav(shared)?.borrow_mut().request(
        shared,
        Request::Submit {
            form: id,
            submitter: button,
            entries,
        },
    )
}

pub(in crate::dom) fn form_members(b: &mut Builder<'_>) {
    method(b, "submit", 0, |this, _, _| {
        let (id, s) = form(this)?;
        schedule(&s, id, None)
    });
}

// Check the submitter before exposing invalid events. The native submission
// path repeats the same check after listeners have had a chance to edit it.
pub(in crate::dom) fn check_submitter(
    _: &JsValue,
    args: &[JsValue],
    _: &mut Context,
) -> JsResult<JsValue> {
    let (id, s) = form(&args[0])?;
    submitter(&s, id, args.get(1))?;
    Ok(JsValue::undefined())
}

fn begin(_: &JsValue, args: &[JsValue], ctx: &mut Context) -> JsResult<JsValue> {
    let (id, s) = form(&args[0])?;
    let button = submitter(&s, id, args.get(1))?;
    if s.navigation.borrow().is_none() {
        return Ok(false.into());
    }
    let n = nav(&s)?;
    let connected = {
        let doc = s.doc()?;
        doc.ancestors(id).any(|a| a == doc.root())
    };
    if n.borrow().submitting || !connected {
        return Ok(false.into());
    }
    let mut event = HostEvent::new("submit", true, true);
    event.submitter = button;
    if !events::prepare_host(&s, ctx, HostTarget::Node(id), &event)? {
        schedule(&s, id, button)?;
        return Ok(false.into());
    }
    n.borrow_mut().submitting = true;
    Ok(true.into())
}

fn finish(_: &JsValue, args: &[JsValue], _: &mut Context) -> JsResult<JsValue> {
    let (id, s) = form(&args[0])?;
    nav(&s)?.borrow_mut().submitting = false;
    if args[2].to_boolean() {
        let button = arg_node_opt(&s, args.get(1), "submitter")?;
        return schedule(&s, id, button);
    }
    Ok(JsValue::undefined())
}

pub(in crate::dom) fn install_request_submit(ctx: &mut Context, proto: &JsObject) -> JsResult<()> {
    let driver = r#"(function(begin, finish, dispatch) {
        "use strict";
        return function requestSubmit() {
            const button = arguments[0];
            if (!begin(this, button)) return;
            let allowed = false;
            try { allowed = dispatch(); }
            finally { finish(this, button, allowed); }
        };
    })"#;
    let maker = Script::parse(Source::from_bytes(driver), None, ctx)?.evaluate(ctx)?;
    let args = [
        NativeFunction::from_fn_ptr(begin)
            .to_js_function(ctx.realm())
            .into(),
        NativeFunction::from_fn_ptr(finish)
            .to_js_function(ctx.realm())
            .into(),
        ctx.global_object()
            .get(js_string!(events::HOST_ENTRY), ctx)?,
    ];
    let method =
        maker
            .as_callable()
            .ok_or_else(illegal)?
            .call(&JsValue::undefined(), &args, ctx)?;
    proto.define_property_or_throw(
        js_string!("requestSubmit"),
        PropertyDescriptor::builder()
            .value(method)
            .writable(true)
            .enumerable(true)
            .configurable(true),
        ctx,
    )?;
    Ok(())
}
