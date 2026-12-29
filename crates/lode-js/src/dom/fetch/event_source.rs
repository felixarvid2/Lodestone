//! EventSource receives one owned notification per host task. Only the
//! original lazy binding can start or close a source or consume a notification.

use boa_engine::{Context, JsResult, JsString, JsValue, object::builtins::JsArray};

use super::{SourceError, SourceEvent, SourceTask, bridge, events, illegal, navigation, text};
use crate::dom::lazy;

const DELIVER: &str = "__lodeDeliverEventSource";

fn string(value: &str) -> JsValue {
    JsString::from(value).into()
}

fn open(_: &JsValue, args: &[JsValue], ctx: &mut Context) -> JsResult<JsValue> {
    let raw = text(
        args.first().ok_or_else(illegal)?,
        navigation::MAX_URL_BYTES,
        ctx,
    )?;
    let credentials = args.get(1).is_some_and(JsValue::to_boolean);
    let s = events::shared_of(ctx)?;
    let invalid = || s.exc("SyntaxError", "Invalid EventSource URL");
    let url = navigation::request_url(&s, &raw).map_err(|_| invalid())?;
    if !matches!(url.scheme(), "http" | "https")
        || !url.username().is_empty()
        || url.password().is_some()
    {
        return Err(invalid());
    }
    let source = navigation::document_url(&s).ok_or_else(illegal)?;
    let href = string(url.as_str());
    let id = bridge(ctx)?
        .host
        .event_source(&*s.doc()?, &source, url, credentials)
        .map_err(|why| match why {
            SourceError::Quota => s.exc("QuotaExceededError", "EventSource limit"),
            SourceError::Unavailable => s.exc("NotSupportedError", "Streaming unavailable"),
        })?;
    Ok(JsArray::from_iter([string(&id.to_string()), href], ctx).into())
}

fn close(_: &JsValue, args: &[JsValue], ctx: &mut Context) -> JsResult<JsValue> {
    let id = args
        .first()
        .and_then(JsValue::as_string)
        .and_then(|s| s.to_std_string_lossy().parse::<u64>().ok())
        .ok_or_else(illegal)?;
    bridge(ctx)?.host.abort(id);
    Ok(JsValue::undefined())
}

fn take(_: &JsValue, _: &[JsValue], ctx: &mut Context) -> JsResult<JsValue> {
    let Some(task) = bridge(ctx)?.source_task.borrow_mut().take() else {
        return Ok(JsValue::undefined());
    };
    let id = string(&task.id.to_string());
    let args = match task.event {
        SourceEvent::Open { origin } => vec![id, string("open"), string(&origin)],
        SourceEvent::Message {
            kind,
            data,
            last_event_id,
        } => vec![
            id,
            string("message"),
            string(&kind),
            string(&data),
            string(&last_event_id),
        ],
        SourceEvent::Reconnecting => vec![id, string("retry")],
        SourceEvent::Closed => vec![id, string("closed")],
    };
    Ok(JsArray::from_iter(args, ctx).into())
}

fn is_port(_: &JsValue, args: &[JsValue], ctx: &mut Context) -> JsResult<JsValue> {
    let value = args.first().cloned().unwrap_or_default();
    Ok(crate::dom::channels::is_port_value(ctx, &value)?.into())
}

fn is_window(_: &JsValue, args: &[JsValue], ctx: &mut Context) -> JsResult<JsValue> {
    let s = events::shared_of(ctx)?;
    let ok = match args.first().and_then(JsValue::as_object) {
        Some(o) => {
            s.events.is_window(&o)
                || crate::dom::windows::other_window(&o, ctx)
                || crate::dom::windows::is_window_stub(&o, ctx)
        }
        None => false,
    };
    Ok(ok.into())
}

pub(in crate::dom) static BINDING: lazy::Binding = lazy::Binding {
    source: include_str!("event_source.js"),
    hooks: &[
        open,
        close,
        take,
        crate::dom::event_handlers::target_handler,
        is_port,
        is_window,
    ],
};

pub(super) fn install(ctx: &mut Context) -> JsResult<()> {
    let global = ctx.global_object();
    let ensure = lazy::Lazy::of(ctx)?.defer(
        ctx,
        &BINDING,
        &[
            (&global, "EventSource", lazy::HIDDEN),
            (&global, "MessageEvent", lazy::HIDDEN),
        ],
    )?;
    ctx.insert_data(crate::dom::workers::Messages(ensure.clone()));
    lazy::delivery(ctx, DELIVER, ensure)
}

impl crate::Loop<'_> {
    /// Deliver one EventSource event under a normal task's time and job limits.
    pub fn deliver_event_source(
        &mut self,
        task: SourceTask,
    ) -> Result<crate::TaskReport, crate::QueueError> {
        let Some(task) = crate::dom::workers::source_event(&self.js_mut().ctx, task) else {
            return Ok(crate::TaskReport::idle());
        };
        if let Some(b) = self.js_mut().ctx.get_data::<super::Bridge>() {
            *b.source_task.borrow_mut() = Some(task);
        }
        let report = self.run_script_now("__lodeDeliverEventSource()");
        if let Some(b) = self.js_mut().ctx.get_data::<super::Bridge>() {
            b.source_task.borrow_mut().take();
        }
        report
    }
}
