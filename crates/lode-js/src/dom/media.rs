//! CSSOM View. Queries use the same parsed conditions and CSS viewport as
//! stylesheets. Only lists with change listeners need a host reference.
use super::{
    HostEvent, HostTarget, event_types,
    events::{self, EventTargetData, Recv},
    illegal, lazy, type_error,
};
use crate::{JsContext, JsError, Value};
use boa_engine::{Context, JsObject, JsResult, JsString, JsValue, object::builtins::JsArray};
use lode_css::{MediaCondition, Viewport};
use std::cell::{Cell, RefCell};

const MAX_QUERY: usize = 4096;
/// Lists with change listeners at once. An application may have one for every component.
const MAX_LISTS: usize = 16_384;

pub(super) struct Query {
    condition: MediaCondition,
    print: MediaCondition,
    order: u64,
    last: Cell<bool>,
}

struct State {
    current: Cell<Viewport>,
    reported: Cell<Viewport>,
    /// In the order of creation.
    active: RefCell<Vec<JsObject>>,
    /// The length of `active` at which those without listeners are looked for.
    sweep: Cell<usize>,
    order: Cell<u64>,
    dispatching: Cell<bool>,
    watching_orientation: Cell<bool>,
}

impl State {
    fn matches(&self, condition: &MediaCondition) -> bool {
        // This API is installed only in a live script context. Evaluate the getter
        // and the change listener's before/after snapshots with the same flag.
        condition.matches_with_environment(
            self.current.get(),
            &lode_css::Environment {
                scripting: true,
                ..Default::default()
            },
        )
    }
}

fn state<'c>(ctx: &'c Context<'_>) -> JsResult<&'c State> {
    ctx.get_data::<State>().ok_or_else(illegal)
}

fn init(_: &JsValue, args: &[JsValue], ctx: &mut Context) -> JsResult<JsValue> {
    let target = args
        .first()
        .and_then(JsValue::as_object)
        .ok_or_else(illegal)?;
    let raw = args.get(1).ok_or_else(illegal)?.to_string(ctx)?;
    let too_large = || type_error("Media query is too long");
    if raw.len() > MAX_QUERY {
        return Err(too_large());
    }
    let text = raw.to_std_string_lossy();
    if text.len() > MAX_QUERY {
        return Err(too_large());
    }
    let data = target
        .downcast_ref::<EventTargetData>()
        .ok_or_else(illegal)?;
    let state = state(ctx)?;
    let condition = MediaCondition::parse(&text);
    let last = Cell::new(state.matches(&condition));
    let order = state.order.get();
    state.order.set(order.saturating_add(1));
    data.media
        .set(Query {
            condition,
            print: MediaCondition::parse_print(&text),
            order,
            last,
        })
        .map_err(|_| illegal())?;
    // Serialized as a list of queries, with `not all` for a malformed one.
    let shown = MediaCondition::cssom_queries(&text).map(|q| q.join(", "));
    Ok(JsString::from(shown.as_deref().unwrap_or(text.trim())).into())
}

fn matches(_: &JsValue, args: &[JsValue], ctx: &mut Context) -> JsResult<JsValue> {
    let target = args
        .first()
        .and_then(JsValue::as_object)
        .ok_or_else(illegal)?;
    let data = target
        .downcast_ref::<EventTargetData>()
        .ok_or_else(illegal)?;
    let query = data.media.get().ok_or_else(illegal)?;
    let q = if super::dialogs::printing(ctx) {
        &query.print
    } else {
        &query.condition
    };
    Ok(state(ctx)?.matches(q).into())
}

fn listening(shared: &super::Shared, object: &JsObject) -> bool {
    events::read_list(shared, &Recv::Obj(object.clone()), |list| {
        list.iter().any(|l| &*l.ty == "change")
    })
}

/// Called before adding a change listener, including through the borrowed
/// EventTarget method. No JS runs while the registry is borrowed.
pub(super) fn listen(ctx: &Context, shared: &super::Shared, recv: &Recv) -> JsResult<()> {
    let Recv::Obj(object) = recv else {
        return Ok(());
    };
    let Some(data) = object.downcast_ref::<EventTargetData>() else {
        return Ok(());
    };
    let Some(query) = data.media.get() else {
        return Ok(());
    };
    let state = state(ctx)?;
    let mut active = state.active.borrow_mut();
    if active.len() >= state.sweep.get() {
        active.retain(|o| listening(shared, o));
        state.sweep.set((active.len() * 2).clamp(64, MAX_LISTS));
    }
    // CSSOM reports changes in creation order, even if listeners were added later.
    let index = active.partition_point(|o| {
        o.downcast_ref::<EventTargetData>()
            .and_then(|d| d.media.get().map(|q| q.order < query.order))
            .unwrap_or(false)
    });
    let known = active.get(index) == Some(object);
    if known && listening(shared, object) {
        return Ok(());
    }
    query.last.set(state.matches(&query.condition));
    if known {
        return Ok(());
    }
    if active.len() >= MAX_LISTS {
        return Err(shared.exc("QuotaExceededError", "Too many active media queries"));
    }
    active.insert(index, object.clone());
    Ok(())
}

fn changes(_: &JsValue, _: &[JsValue], ctx: &mut Context) -> JsResult<JsValue> {
    let state = state(ctx)?;
    if !state.dispatching.replace(false) {
        return Ok(JsValue::undefined());
    }
    let shared = events::shared_of(ctx)?;
    let changed = {
        let mut active = state.active.borrow_mut();
        active.retain(|o| listening(&shared, o));
        active
            .iter()
            .filter_map(|obj| {
                let data = obj.downcast_ref::<EventTargetData>()?;
                let query = data.media.get()?;
                let current = state.matches(&query.condition);
                (query.last.replace(current) != current).then(|| (obj.clone(), current))
            })
            .collect::<Vec<_>>()
    };
    let mut batch = Vec::<JsValue>::new();
    for (target, current) in changed {
        let event =
            event_types::create_host_event(&shared, ctx, &HostEvent::new("change", false, false))?;
        batch.extend([JsValue::from(target), current.into(), event.into()]);
    }
    Ok(JsArray::from_iter(batch, ctx).into())
}

pub(super) fn size(_: &JsValue, args: &[JsValue], ctx: &mut Context) -> JsResult<JsValue> {
    let viewport = state(ctx)?.current.get();
    let value = match args.first().and_then(JsValue::as_number) {
        Some(0.0) => viewport.width.round(),
        Some(1.0) => viewport.height.round(),
        _ => viewport.device_pixel_ratio,
    };
    Ok(JsValue::from(f64::from(value)))
}

fn watch_orientation(_: &JsValue, _: &[JsValue], ctx: &mut Context) -> JsResult<JsValue> {
    state(ctx)?.watching_orientation.set(true);
    Ok(JsValue::undefined())
}

pub(super) static MEDIA: lazy::Binding = lazy::Binding {
    source: include_str!("media.js"),
    hooks: &[init, matches, changes, size, watch_orientation],
};

pub(super) fn install(ctx: &mut Context, lazy: &lazy::Lazy) -> JsResult<()> {
    ctx.insert_data(State {
        current: Cell::default(),
        reported: Cell::default(),
        active: RefCell::default(),
        sweep: Cell::new(64),
        order: Cell::new(0),
        dispatching: Cell::new(false),
        watching_orientation: Cell::new(false),
    });
    // Layout observers capture the original pixel ratio getter at startup.
    // A script that only reads the viewport need not install the media API.
    super::platform::factory(ctx, include_str!("media_window.js"), &[size])?;
    let g = ctx.global_object();
    let ensure = lazy.defer(
        ctx,
        &MEDIA,
        &[
            (&g, "matchMedia", lazy::HIDDEN),
            (&g, "MediaQueryList", lazy::HIDDEN),
            (&g, "MediaQueryListEvent", lazy::HIDDEN),
            (&g, "screen", lazy::REPLACEABLE),
            (&g, "Screen", lazy::HIDDEN),
            (&g, "ScreenOrientation", lazy::HIDDEN),
        ],
    )?;
    lazy::delivery(ctx, "__lodeMediaChange", ensure)
}

impl JsContext {
    /// Set the initial CSS viewport before the page's first script.
    pub fn init_viewport(&mut self, viewport: Viewport) {
        if let Some(state) = self.ctx.get_data::<State>() {
            state.reported.set(viewport);
            state.current.set(viewport);
        }
    }

    /// Update live getters immediately. Dispatch is deferred to the next pump.
    pub fn set_viewport(&mut self, viewport: Viewport) {
        if let Some(state) = self.ctx.get_data::<State>() {
            state.current.set(viewport);
        }
    }

    /// Coalesce intermediate resizes. Run listeners under the same deadline,
    /// event reporting and microtask limits as other trusted host events.
    pub fn dispatch_viewport_changes(&mut self) -> Option<Result<Value, JsError>> {
        let state = self.ctx.get_data::<State>()?;
        let current = state.current.get();
        let old = state.reported.replace(current);
        if current == old {
            return None;
        }
        if (old.width != current.width || old.height != current.height)
            && let Err(error) =
                self.dispatch_event(HostTarget::Window, &HostEvent::new("resize", false, false))
        {
            return Some(Err(error));
        }
        if (old.width != current.width || old.height != current.height)
            && let Err(error) = self.dispatch_event(
                HostTarget::VisualViewport,
                &HostEvent::new("resize", false, false),
            )
        {
            return Some(Err(error));
        }
        let state = self.ctx.get_data::<State>()?;
        if state.active.borrow().is_empty()
            && (!state.watching_orientation.get()
                || (old.width == current.width && old.height == current.height))
        {
            return Some(Ok(Value::Undefined));
        }
        state.dispatching.set(true);
        let result = self.eval("__lodeMediaChange()");
        if let Some(state) = self.ctx.get_data::<State>() {
            state.dispatching.set(false);
        }
        Some(result)
    }
}
