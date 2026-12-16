//! Timings cross the VM boundary as filtered records, never response objects.
use boa_engine::{Context, JsResult, JsString, JsValue, object::builtins::JsArray};
use std::{
    cell::{Cell, OnceCell, RefCell},
    collections::HashMap,
};

struct Entry {
    name: String,
    kind: &'static str,
    size: usize,
    status: u16,
    start: f64,
    end: f64,
}
#[derive(Default)]
struct Timeline {
    // A same-document change before first use must not rename the navigation.
    url: OnceCell<String>,
    active: Cell<bool>,
    entries: RefCell<Vec<Entry>>,
    fetches: RefCell<HashMap<u64, (String, f64)>>,
}
impl Timeline {
    fn push(&self, e: Entry) {
        let mut a = self.entries.borrow_mut();
        // Reserve six navigation milestones and the two paint events when
        // many subresources finish during the same pump.
        let limit = if matches!(e.kind, "milestone" | "paint") {
            512
        } else {
            504
        };
        if e.name.len() <= 4096 && a.len() < limit {
            a.push(e)
        }
    }
}
pub(super) fn start(ctx: &Context, id: u64, url: &url::Url) {
    if let Some(t) = ctx.get_data::<Timeline>()
        && url.as_str().len() <= 4096
        && t.fetches.borrow().len() < 256
    {
        t.fetches
            .borrow_mut()
            .insert(id, (url.as_str().into(), crate::event_loop::clock_ms(ctx)));
    }
}
pub(super) fn fetched(ctx: &Context, c: &super::fetch::Completion) {
    let Some(t) = ctx.get_data::<Timeline>() else {
        return;
    };
    let Some((name, start)) = t.fetches.borrow_mut().remove(&c.id) else {
        return;
    };
    let Ok(r) = &c.result else { return };
    // The core returns basic only when every hop is same-origin.
    let (size, status) = if r.kind == "basic" {
        (r.body.len(), r.status)
    } else {
        (0, 0)
    };
    t.push(Entry {
        name,
        kind: "fetch",
        size,
        status,
        start,
        end: crate::event_loop::clock_ms(ctx),
    });
}
impl crate::JsContext {
    pub fn record_timing(&mut self, name: &str, kind: &'static str) {
        if let Some(t) = self.ctx.get_data::<Timeline>()
            && name.len() <= 4096
        {
            t.push(Entry {
                name: name.into(),
                kind,
                size: 0,
                status: 0,
                start: 0.,
                end: crate::event_loop::clock_ms(&self.ctx),
            });
        }
    }
    pub fn flush_timeline(&mut self) -> Option<Result<crate::Value, crate::JsError>> {
        let t = self.ctx.get_data::<Timeline>()?;
        // Until a consumer asks for timings, leave filtered records in the
        // bounded native buffer. Rendering alone must not install a JS API.
        if !t.active.get() || t.entries.borrow().is_empty() {
            return None;
        }
        Some(self.eval("__lodeTiming()"))
    }
}
fn take(_: &JsValue, _: &[JsValue], ctx: &mut Context) -> JsResult<JsValue> {
    let entries = ctx
        .get_data::<Timeline>()
        .map(|t| {
            t.active.set(true);
            t.entries.take()
        })
        .unwrap_or_default();
    let mut list = Vec::new();
    for e in entries {
        let row = JsArray::from_iter(
            [
                JsString::from(e.name).into(),
                JsString::from(e.kind).into(),
                (e.size as f64).into(),
                e.status.into(),
                e.start.into(),
                e.end.into(),
            ],
            ctx,
        );
        list.push(JsValue::from(row))
    }
    Ok(JsArray::from_iter(list, ctx).into())
}
pub(super) fn set_url(ctx: &Context, url: &url::Url) {
    if let Some(t) = ctx.get_data::<Timeline>() {
        t.url.get_or_init(|| url.as_str().to_owned());
    }
}

fn initial_url(_: &JsValue, _: &[JsValue], ctx: &mut Context) -> JsResult<JsValue> {
    let name = ctx
        .get_data::<Timeline>()
        .and_then(|t| t.url.get())
        .map_or("about:blank", String::as_str);
    Ok(JsString::from(name).into())
}

pub(super) static BINDING: super::lazy::Binding = super::lazy::Binding {
    source: include_str!("timeline.js"),
    hooks: &[take, initial_url, super::event_handlers::buffer_handler],
};

pub(super) fn install(
    ctx: &mut Context,
    lazy: &super::lazy::Lazy,
    event_target: &boa_engine::JsObject,
) -> JsResult<()> {
    use super::lazy::{self, HIDDEN, METHOD, READ_ONLY};
    let g = ctx.global_object();
    let Some(p) = g
        .get(boa_engine::js_string!("performance"), ctx)?
        .as_object()
    else {
        return Ok(());
    };
    let Some(mark) = ctx.get_data::<crate::event_loop::DetachedMark>() else {
        return Ok(());
    };
    let detached = mark.0.clone();
    p.set_prototype(Some(event_target.clone()));
    ctx.insert_data(Timeline::default());
    let original = lazy::capture(
        ctx,
        r#"detached=>Object.freeze({__proto__:null,detached,tag:Symbol.toStringTag,
        p:performance,mark:performance.mark,measure:performance.measure,user:performance.getEntries,
        min:Math.min,max:Math.max,
        each:Function.call.bind(Map.prototype.forEach),
        size:Function.call.bind(Object.getOwnPropertyDescriptor(Map.prototype,"size").get)
    })"#,
    )?;
    let original = original.as_callable().ok_or_else(super::illegal)?.call(
        &JsValue::undefined(),
        &[detached],
        ctx,
    )?;
    let ensure = lazy.defer_with(
        ctx,
        &BINDING,
        &[
            (&g, "PerformanceObserver", HIDDEN),
            (&g, "PerformanceObserverEntryList", HIDDEN),
            (&g, "PerformanceEntry", HIDDEN),
            (&g, "PerformanceMark", HIDDEN),
            (&g, "PerformanceMeasure", HIDDEN),
            (&g, "PerformanceResourceTiming", HIDDEN),
            (&g, "PerformanceNavigationTiming", HIDDEN),
            (&g, "PerformancePaintTiming", HIDDEN),
            (&p, "addEventListener", READ_ONLY),
            (&p, "removeEventListener", READ_ONLY),
            (&p, "dispatchEvent", READ_ONLY),
            (&p, "onresourcetimingbufferfull", HIDDEN),
            (&p, "mark", METHOD),
            (&p, "measure", METHOD),
            (&p, "getEntries", METHOD),
            (&p, "getEntriesByType", METHOD),
            (&p, "getEntriesByName", METHOD),
            (&p, "setResourceTimingBufferSize", METHOD),
            (&p, "clearResourceTimings", METHOD),
        ],
        Some(original),
    )?;
    lazy::delivery(ctx, "__lodeTiming", ensure)
}
