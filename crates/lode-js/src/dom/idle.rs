//! Idle work is serviced by the embedder only after the rendering update.
use super::{cssom::query, events::shared_of, illegal, lazy, wrap};
use boa_engine::{Context, JsObject, JsResult, JsValue, object::builtins::JsArray};
use std::{cell::Cell, time::Instant};

#[derive(Default)]
struct Idle {
    pending: Cell<bool>,
    ready: Cell<bool>,
    end: Cell<Option<Instant>>,
}

fn hits(_: &JsValue, args: &[JsValue], ctx: &mut Context) -> JsResult<JsValue> {
    let s = shared_of(ctx)?;
    let xy = |i: usize| args.get(i).and_then(JsValue::as_number).unwrap_or(f64::NAN) as f32;
    // The tree the caller asks about: it sees the hosts of the shadow trees inside it.
    let (scope, _) = super::this_wrapper(args.get(2).ok_or_else(illegal)?)?;
    let mut ids = query(&s, |host, doc| host.hits(doc, xy(0), xy(1)))?;
    {
        let doc = s.doc()?;
        if doc.has_shadow_roots() {
            for id in &mut ids {
                *id = doc.retarget(*id, Some(scope));
            }
            ids.dedup();
        }
    }
    let elements = ids
        .into_iter()
        .map(|id| wrap(&s, id))
        .collect::<JsResult<Vec<_>>>()?;
    Ok(JsArray::from_iter(elements, ctx).into())
}

fn gate(_: &JsValue, args: &[JsValue], ctx: &mut Context) -> JsResult<JsValue> {
    let idle = ctx.get_data::<Idle>().ok_or_else(illegal)?;
    if let Some(active) = args.first().and_then(JsValue::as_boolean) {
        idle.pending.set(active);
        return Ok(JsValue::undefined());
    }
    Ok(idle.ready.replace(false).into())
}

fn remaining(_: &JsValue, _: &[JsValue], ctx: &mut Context) -> JsResult<JsValue> {
    let idle = ctx.get_data::<Idle>().ok_or_else(illegal)?;
    let ms = idle.end.get().map_or(0, |t| {
        t.saturating_duration_since(Instant::now()).as_millis()
    });
    Ok((ms as f64).into())
}

impl crate::JsContext {
    /// Whether a callback is waiting for the end of a rendering update.
    pub fn pending_idle(&self) -> bool {
        self.ctx.get_data::<Idle>().is_some_and(|s| s.pending.get())
    }
    /// Run one bounded snapshot. Only expired callbacks run after the deadline.
    pub fn deliver_idle(&mut self, end: Instant) -> Result<bool, crate::JsError> {
        let Some(s) = self.ctx.get_data::<Idle>().filter(|s| s.pending.get()) else {
            return Ok(false);
        };
        s.ready.set(true);
        s.end.set(Some(end));
        let result = self.eval("__lodeIdle()");
        if let Some(s) = self.ctx.get_data::<Idle>() {
            s.ready.set(false);
            s.end.set(None);
        }
        result.map(|v| matches!(v, crate::Value::Bool(true)))
    }
}

pub(super) static BINDING: lazy::Binding = lazy::Binding {
    source: include_str!("idle.js"),
    hooks: &[gate, remaining, hits],
};

pub(super) fn install(
    ctx: &mut Context,
    lazy: &lazy::Lazy,
    document: &JsObject,
    shadow: &JsObject,
) -> JsResult<()> {
    ctx.insert_data(Idle::default());
    let global = ctx.global_object();
    let captured = lazy::capture(
        ctx,
        r#"Object.freeze({__proto__:null,
        now:globalThis.performance?.now??(()=>0), log:globalThis.console?.error,
        size:Function.call.bind(Object.getOwnPropertyDescriptor(Map.prototype,"size").get),
        each:Function.call.bind(Map.prototype.forEach)})"#,
    )?;
    let ensure = lazy.defer_with(
        ctx,
        &BINDING,
        &[
            (&global, "requestIdleCallback", lazy::HIDDEN),
            (&global, "cancelIdleCallback", lazy::HIDDEN),
            (&global, "IdleDeadline", lazy::HIDDEN),
            (document, "elementFromPoint", lazy::METHOD),
            (document, "elementsFromPoint", lazy::METHOD),
            (shadow, "elementFromPoint", lazy::METHOD),
            (shadow, "elementsFromPoint", lazy::METHOD),
        ],
        Some(captured),
    )?;
    lazy::delivery(ctx, "__lodeIdle", ensure)
}
