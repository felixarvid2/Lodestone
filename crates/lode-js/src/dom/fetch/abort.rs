//! The signal state lives in a realm-private weak map. A pending fetch
//! retains its signal until completion, independently of event listeners.

use boa_engine::{
    Context, JsObject, JsResult, JsString, JsValue, NativeFunction, Script, Source,
    property::Attribute,
};

use super::{bridge, illegal};

#[derive(Clone)]
pub(super) struct Signals {
    reason: JsObject,
    create: JsObject,
    watch_signal: JsObject,
}

impl Signals {
    pub(super) fn install(ctx: &mut Context) -> JsResult<Self> {
        let factory = Script::parse(Source::from_bytes(include_str!("abort.js")), None, ctx)?
            .evaluate(ctx)?;
        let cancel = NativeFunction::from_fn_ptr(cancel).to_js_function(ctx.realm());
        let handler = NativeFunction::from_fn_ptr(crate::dom::event_handlers::target_handler)
            .to_js_function(ctx.realm());
        let remove = NativeFunction::from_fn_ptr(crate::dom::events::abort_listeners)
            .to_js_function(ctx.realm());
        let parts = factory
            .as_callable()
            .ok_or_else(illegal)?
            .call(
                &JsValue::undefined(),
                &[cancel.into(), handler.into(), remove.into()],
                ctx,
            )?
            .as_object()
            .ok_or_else(illegal)?;
        for (i, name) in ["AbortController", "AbortSignal"].into_iter().enumerate() {
            let value = parts.get(i as u32, ctx)?;
            ctx.register_global_property(
                JsString::from(name),
                value,
                Attribute::WRITABLE | Attribute::CONFIGURABLE,
            )?;
        }
        Ok(Self {
            reason: parts.get(2, ctx)?.as_callable().ok_or_else(illegal)?,
            create: parts.get(3, ctx)?.as_callable().ok_or_else(illegal)?,
            watch_signal: parts.get(4, ctx)?.as_callable().ok_or_else(illegal)?,
        })
    }

    pub(super) fn reason(signal: &JsObject, ctx: &mut Context) -> JsResult<JsValue> {
        let get = bridge(ctx)?.signals.reason.clone();
        get.call(&JsValue::undefined(), &[signal.clone().into()], ctx)
    }

    pub(super) fn create(ctx: &mut Context, source: Option<JsObject>) -> JsResult<JsObject> {
        let create = bridge(ctx)?.signals.create.clone();
        create
            .call(
                &JsValue::undefined(),
                &[source.map_or_else(JsValue::undefined, JsValue::from)],
                ctx,
            )?
            .as_object()
            .ok_or_else(illegal)
    }
}

/// Brand check against the private signal map, even without a fetch host.
/// A signal can be reparented or have its public properties shadowed.
pub(in crate::dom) fn listener_signal(value: &JsValue, ctx: &mut Context) -> JsResult<bool> {
    let get = ctx
        .get_data::<Signals>()
        .ok_or_else(illegal)?
        .reason
        .clone();
    Ok(get
        .call(&JsValue::undefined(), std::slice::from_ref(value), ctx)?
        .is_undefined())
}

/// Shared by stream pipes, uploads, scheduled jobs and queued locks. Resolve
/// the private signal operation at call time, even without a network bridge.
pub(in crate::dom) fn watch_signal(
    _: &JsValue,
    args: &[JsValue],
    ctx: &mut Context,
) -> JsResult<JsValue> {
    let watch = ctx
        .get_data::<Signals>()
        .ok_or_else(illegal)?
        .watch_signal
        .clone();
    watch.call(&JsValue::undefined(), args, ctx)
}

fn cancel(_: &JsValue, args: &[JsValue], ctx: &mut Context) -> JsResult<JsValue> {
    let [signal, reason, ..] = args else {
        return Err(illegal());
    };
    let signal = signal.as_object().ok_or_else(illegal)?;
    if ctx.get_data::<super::Bridge>().is_none() {
        return Ok(JsValue::undefined());
    }
    let cancelled: Vec<_> = bridge(ctx)?
        .pending
        .borrow_mut()
        .extract_if(|_, (s, _)| s.as_ref() == Some(&signal))
        .collect();
    for (id, (_, functions)) in cancelled {
        bridge(ctx)?.host.abort(id);
        bridge(ctx)?.keepalive.borrow_mut().remove(&id);
        bridge(ctx)?.progress.borrow_mut().remove(&id);
        functions
            .reject
            .call(&JsValue::undefined(), std::slice::from_ref(reason), ctx)?;
    }
    Ok(JsValue::undefined())
}
