//! The submit event runs in the caller's JavaScript frame. Only the
//! navigation is deferred. This keeps cancellation and listener edits synchronous.

use boa_engine::{
    Context, JsObject, JsResult, JsValue, NativeFunction, Script, Source, js_string,
    property::PropertyDescriptor,
};
use lode_dom::{NodeId, forms};
use std::rc::Rc;

use super::super::{HostEvent, HostTarget, arg_node_opt, fetch::form_files, this_element};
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

fn schedule(
    shared: &Rc<Shared>,
    ctx: &mut Context,
    id: NodeId,
    button: Option<NodeId>,
) -> JsResult<JsValue> {
    if !can_submit(shared, id)? {
        return Ok(JsValue::undefined());
    }
    // A page over its navigation quota reads no files.
    nav(shared)?.borrow().check_quota(shared)?;
    // Snapshot the selected files with the rest of the entry list, now.
    let files = form_files::for_submission(ctx, shared, id, button);
    schedule_entries(shared, id, button, None, files)
}

// Use the same queued navigation and security decisions after a formdata listener edits the list.
// `args[4]` holds the `File` of each edited entry whose value is one (else null), in the
// binding's private array; their bytes are read only for a `multipart/form-data` `POST`.
pub(in crate::dom) fn edited(args: &[JsValue], ctx: &mut Context) -> JsResult<JsValue> {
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
    if !can_submit(&s, id)? {
        return Ok(JsValue::undefined());
    }
    nav(&s)?.borrow().check_quota(&s)?;
    let multipart = forms::is_multipart_post(&*s.doc()?, id, button);
    let files = if multipart {
        edited_files(ctx, args.get(4), entries.len())
    } else {
        Ok(form_files::FormFiles::default())
    };
    schedule_entries(&s, id, button, Some(entries), files)
}

fn edited_files(
    ctx: &mut Context,
    files: Option<&JsValue>,
    len: usize,
) -> Result<form_files::FormFiles, form_files::FormFilesError> {
    let mut out = form_files::FormFiles::default();
    let Some(files) = files.and_then(JsValue::as_object) else {
        return Ok(out);
    };
    let mut budget = form_files::Budget::default();
    for i in 0..len {
        let Ok(value) = files.get(i as u32, ctx) else {
            continue;
        };
        if value.is_null_or_undefined() {
            continue;
        }
        if let Some(file) = form_files::read_file(ctx, &value, &mut budget)? {
            out.entries.push((i, file));
        }
    }
    Ok(out)
}

fn schedule_entries(
    shared: &Shared,
    id: NodeId,
    button: Option<NodeId>,
    entries: Option<Vec<(String, String)>>,
    files: Result<form_files::FormFiles, form_files::FormFilesError>,
) -> JsResult<JsValue> {
    if !can_submit(shared, id)? {
        return Ok(JsValue::undefined());
    }
    nav(shared)?.borrow_mut().request(
        shared,
        Request::Submit {
            form: id,
            submitter: button,
            entries,
            files,
        },
    )
}

pub(in crate::dom) fn form_members(b: &mut Builder<'_>) {
    method(b, "submit", 0, |this, _, ctx| {
        let (id, s) = form(this)?;
        schedule(&s, ctx, id, None)
    });
}

fn can_submit(shared: &Shared, id: NodeId) -> JsResult<bool> {
    if shared.navigation.borrow().is_none() {
        return Ok(false);
    }
    let doc = shared.doc()?;
    Ok(doc.ancestors(id).any(|a| a == doc.root()))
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
    Ok(can_submit(&s, id)?.into())
}

fn begin(_: &JsValue, args: &[JsValue], ctx: &mut Context) -> JsResult<JsValue> {
    let (id, s) = form(&args[0])?;
    let button = submitter(&s, id, args.get(1))?;
    if !can_submit(&s, id)? {
        return Ok(false.into());
    }
    let mut event = HostEvent::new("submit", true, true);
    event.submitter = button;
    if !events::prepare_host(&s, ctx, HostTarget::Node(id), &event)? {
        schedule(&s, ctx, id, button)?;
        return Ok(false.into());
    }
    Ok(true.into())
}

fn finish(_: &JsValue, args: &[JsValue], ctx: &mut Context) -> JsResult<JsValue> {
    let (id, s) = form(&args[0])?;
    if !can_submit(&s, id)? {
        return Ok(JsValue::undefined());
    }
    let button = arg_node_opt(&s, args.get(1), "submitter")?;
    schedule(&s, ctx, id, button)
}

pub(in crate::dom) fn install_request_submit(ctx: &mut Context, proto: &JsObject) -> JsResult<()> {
    let driver = r#"(function(begin, finish, dispatch) {
        "use strict";
        return function requestSubmit() {
            const button = arguments[0];
            if (begin(this, button) && dispatch()) finish(this, button);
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
