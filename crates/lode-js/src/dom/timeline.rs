//! Timings cross the VM boundary as filtered records, never response objects.
use boa_engine::{Context, JsResult, JsString, JsValue, object::builtins::JsArray};
use std::{
    cell::{Cell, OnceCell, RefCell},
    collections::HashMap,
    time::Instant,
};

/// One resource fetch for the Performance Timeline, already filtered by the host's timing allow
/// check over every redirect hop. Times are real [`Instant`]s, placed on the page clock through
/// its origin (see [`crate::JsContext::set_timeline_origin`]).
#[derive(Clone, Debug)]
pub struct ResourceTiming {
    /// The request URL (`name`).
    pub name: String,
    /// `initiatorType`: `img`, `link`, `css` or `script`. Script Fetch sets its own
    /// (`fetch`, `xmlhttprequest` or `beacon`).
    pub initiator: &'static str,
    /// `startTime`: the fetch started.
    pub start: Instant,
    /// `responseEnd`.
    pub end: Instant,
    /// The detailed phases; `None` after a failed timing allow check.
    pub phases: Option<ResourcePhases>,
    /// `responseStatus` (0 for an opaque response).
    pub status: u16,
    pub transfer_size: u64,
    pub encoded_body_size: u64,
    pub decoded_body_size: u64,
}

/// The phase times of a [`ResourceTiming`] that passed the timing allow check.
#[derive(Clone, Copy, Debug)]
pub struct ResourcePhases {
    /// `redirectStart` and `redirectEnd` when a redirect was followed.
    pub redirect: Option<(Instant, Instant)>,
    /// `fetchStart`, also the value of the connection phases the host cannot measure.
    pub fetch_start: Instant,
    pub request_start: Instant,
    pub response_start: Instant,
    /// `secureConnectionStart` is set (to the connect start) for an `https` response.
    pub secure: bool,
}

/// Detailed fields in row order: redirectStart, redirectEnd, fetchStart, domainLookupStart,
/// domainLookupEnd, connectStart, connectEnd, secureConnectionStart, requestStart,
/// responseStart.
type Detail = [f64; 10];

struct Entry {
    name: String,
    kind: &'static str,
    status: u16,
    start: f64,
    end: f64,
    /// transferSize, encodedBodySize, decodedBodySize.
    sizes: [f64; 3],
    detail: Option<Detail>,
}

impl Entry {
    fn plain(name: String, kind: &'static str, end: f64) -> Entry {
        Entry {
            name,
            kind,
            status: 0,
            start: 0.,
            end,
            sizes: [0.; 3],
            detail: None,
        }
    }
}

/// Places `r` on the page clock through `anchor`, a clock value and the instant it stands for
/// (never before `floor` or 0). Phases are kept in order and within `[startTime, responseEnd]`.
fn entry_of(r: ResourceTiming, anchor: (f64, Instant), floor: Option<f64>) -> Entry {
    let at = |t: Instant| {
        let ms = |d: std::time::Duration| d.as_micros() as f64 / 1000.;
        let v = if t >= anchor.1 {
            anchor.0 + ms(t - anchor.1)
        } else {
            anchor.0 - ms(anchor.1 - t)
        };
        coarse(v.max(0.))
    };
    let start = floor.unwrap_or_else(|| at(r.start));
    let end = at(r.end).max(start);
    let mut last = start;
    let mut step = |t: Instant| {
        last = at(t).clamp(last, end);
        last
    };
    let detail = r.phases.map(|p| {
        let (redirect_start, redirect_end) = match p.redirect {
            Some((_, b)) => (start, step(b)),
            None => (0., 0.),
        };
        let fetch = step(p.fetch_start);
        let request = step(p.request_start);
        let response = step(p.response_start);
        [
            redirect_start,
            redirect_end,
            fetch,
            fetch,
            fetch,
            fetch,
            fetch,
            if p.secure { fetch } else { 0. },
            request,
            response,
        ]
    });
    Entry {
        name: r.name,
        kind: r.initiator,
        status: r.status,
        start,
        end,
        sizes: [
            r.transfer_size as f64,
            r.encoded_body_size as f64,
            r.decoded_body_size as f64,
        ],
        detail,
    }
}

/// The 100 microsecond resolution of `performance.now()`.
fn coarse(ms: f64) -> f64 {
    (ms * 10.).floor() / 10.
}
#[derive(Default)]
struct Timeline {
    // A same-document change before first use must not rename the navigation.
    url: OnceCell<String>,
    active: Cell<bool>,
    entries: RefCell<Vec<Entry>>,
    fetches: RefCell<HashMap<u64, (String, f64, &'static str)>>,
    /// The document's own fetch, and what of its load has happened (Navigation Timing).
    navigation: RefCell<Option<(f64, Option<Detail>)>>,
    milestones: RefCell<Vec<(String, f64)>>,
    /// The instant of clock zero, once the host started the clock.
    origin: Cell<Option<Instant>>,
}

impl Timeline {
    /// The clock origin, or else the current clock value at the current instant.
    fn anchor(&self, ctx: &Context) -> (f64, Instant) {
        match self.origin.get() {
            Some(origin) => (0., origin),
            None => (crate::event_loop::clock_ms(ctx), Instant::now()),
        }
    }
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
pub(super) fn start(ctx: &Context, id: u64, url: &url::Url, initiator: &'static str) {
    if let Some(t) = ctx.get_data::<Timeline>()
        && url.as_str().len() <= 4096
        && t.fetches.borrow().len() < 256
    {
        t.fetches.borrow_mut().insert(
            id,
            (
                url.as_str().into(),
                crate::event_loop::clock_ms(ctx),
                initiator,
            ),
        );
    }
}
pub(super) fn fetched(ctx: &Context, c: &mut super::fetch::Completion) {
    let Some(t) = ctx.get_data::<Timeline>() else {
        return;
    };
    let Some((name, start, initiator)) = t.fetches.borrow_mut().remove(&c.id) else {
        return;
    };
    // The host's record carries the verified timing allow result. Without one (a `blob:`
    // response, a failure) only the start and end are known.
    let now = crate::event_loop::clock_ms(ctx);
    let anchor = t.anchor(ctx);
    let entry = match (c.timing.take(), &c.result) {
        (Some(r), Ok(_)) => entry_of(
            ResourceTiming {
                name,
                initiator,
                ..r
            },
            anchor,
            Some(start),
        ),
        (_, Ok(_)) => Entry {
            start,
            ..Entry::plain(name, initiator, now)
        },
        (_, Err(_)) => return,
    };
    t.push(entry);
}
impl crate::JsCtx<'_> {
    pub fn record_timing(&mut self, name: &str, kind: &'static str) {
        if let Some(t) = self.ctx.get_data::<Timeline>()
            && name.len() <= 4096
        {
            let mut now = crate::event_loop::clock_ms(&self.ctx);
            if kind == "milestone" {
                // 0 says that it has not happened. The clock can start later.
                now = now.max(0.1);
                let mut seen = t.milestones.borrow_mut();
                if !seen.iter().any(|(n, _)| n == name) {
                    seen.push((name.into(), now));
                }
            }
            t.push(Entry::plain(name.into(), kind, now));
        }
    }

    /// The fetch of the document itself, before any script runs. The page's clock counts from
    /// its start.
    pub fn record_navigation(&mut self, timing: ResourceTiming) {
        if let Some(t) = self.ctx.get_data::<Timeline>() {
            t.origin.set(Some(timing.start));
            let anchor = (0., timing.start);
            let entry = entry_of(timing, anchor, None);
            *t.navigation.borrow_mut() = Some((entry.end, entry.detail));
            t.push(entry);
        }
    }

    /// Adds a resource fetch to the timeline (see [`ResourceTiming`]).
    pub fn record_resource(&mut self, timing: ResourceTiming) {
        if let Some(t) = self.ctx.get_data::<Timeline>()
            && timing.name.len() <= 4096
        {
            let anchor = t.anchor(&self.ctx);
            t.push(entry_of(timing, anchor, None));
        }
    }

    /// The instant the page clock (`performance.now()`) counts from, so that resource times
    /// measured by the network layer land on that clock.
    pub fn set_timeline_origin(&mut self, origin: Instant) {
        if let Some(t) = self.ctx.get_data::<Timeline>() {
            t.origin.set(Some(origin));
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
/// The time of a phase of the document's load, by the name of its attribute in
/// `PerformanceTiming`: nothing when it has not happened, 0 when it is only known that it has.
pub(crate) fn navigation_phase(
    _: &JsValue,
    args: &[JsValue],
    ctx: &mut Context,
) -> JsResult<JsValue> {
    let name = super::arg_string(args, 0, ctx)?;
    let Some(t) = ctx.get_data::<Timeline>() else {
        return Ok(JsValue::undefined());
    };
    let (end, detail) = t.navigation.borrow().unwrap_or_default();
    let phase = |i: usize| Some(detail.map_or(0., |d| d[i]));
    let optional = |i: usize| {
        detail
            .map(|d| d[i])
            .filter(|_| detail.is_some_and(|d| d[i] > 0.))
    };
    let at = match name.as_str() {
        "navigationStart" => Some(0.),
        // From the start of the navigation, which can be 0.
        "redirectStart" => detail.filter(|d| d[1] > 0.).map(|d| d[0]),
        "redirectEnd" => optional(1),
        "fetchStart" => phase(2),
        "domainLookupStart" => phase(3),
        "domainLookupEnd" => phase(4),
        "connectStart" => phase(5),
        "connectEnd" => phase(6),
        "secureConnectionStart" => optional(7),
        "requestStart" => phase(8),
        "responseStart" | "domLoading" => phase(9),
        "responseEnd" => Some(end),
        _ => (t.milestones.borrow().iter())
            .find(|(n, _)| *n == name)
            .map(|m| m.1),
    };
    Ok(at.map_or_else(JsValue::undefined, JsValue::from))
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
        let detail = match e.detail {
            Some(d) => JsArray::from_iter(d.map(JsValue::from), ctx).into(),
            None => JsValue::null(),
        };
        let row = JsArray::from_iter(
            [
                JsString::from(e.name).into(),
                JsString::from(e.kind).into(),
                e.sizes[0].into(),
                e.status.into(),
                e.start.into(),
                e.end.into(),
                e.sizes[1].into(),
                e.sizes[2].into(),
                detail,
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
    hooks: &[take, initial_url, super::event_handlers::target_handler],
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
    // The members are on `Performance.prototype`, which extends `EventTarget`.
    let proto = p.get_prototype_of(ctx)?.ok_or_else(super::illegal)?;
    proto.set_prototype_of(Some(event_target.clone()), ctx)?;
    let constructor = |ctx: &mut Context, o: &boa_engine::JsObject| {
        o.get(boa_engine::js_string!("constructor"), ctx)?
            .as_object()
            .ok_or_else(super::illegal)
    };
    let parent = constructor(ctx, event_target)?;
    constructor(ctx, &proto)?.set_prototype_of(Some(parent), ctx)?;
    ctx.insert_data(Timeline::default());
    let original = lazy::capture(ctx, include_str!("timeline_capture.js"))?;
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
            (&proto, "addEventListener", READ_ONLY),
            (&proto, "removeEventListener", READ_ONLY),
            (&proto, "dispatchEvent", READ_ONLY),
            (&proto, "onresourcetimingbufferfull", HIDDEN),
            (&proto, "mark", METHOD),
            (&proto, "measure", METHOD),
            (&proto, "getEntries", METHOD),
            (&proto, "getEntriesByType", METHOD),
            (&proto, "getEntriesByName", METHOD),
            (&proto, "setResourceTimingBufferSize", METHOD),
            (&proto, "clearResourceTimings", METHOD),
        ],
        Some(original),
    )?;
    lazy::delivery(ctx, "__lodeTiming", ensure)
}
