//! CSSOM View. Queries use the same parsed conditions and CSS viewport as
//! stylesheets. Only lists with change listeners need a host reference.
use super::{
    HostEvent, HostTarget, Native, event_types,
    events::{self, EventTargetData, Recv},
    illegal, type_error,
};
use crate::{JsContext, JsError, Value};
use boa_engine::{
    Context, JsObject, JsResult, JsString, JsValue, NativeFunction, Script, Source, js_string,
    object::builtins::JsArray, property::Attribute,
};
use lode_css::{MediaCondition, Viewport};
use std::cell::{Cell, RefCell};

const MAX_QUERY: usize = 4096;
const MAX_LISTS: usize = 256;

pub(super) struct Query {
    condition: MediaCondition,
    print: MediaCondition,
    order: u64,
    last: Cell<bool>,
}

struct State {
    current: Cell<Viewport>,
    reported: Cell<Viewport>,
    active: RefCell<Vec<JsObject>>,
    order: Cell<u64>,
    dispatching: Cell<bool>,
}

fn state(ctx: &Context) -> JsResult<&State> {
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
    let last = Cell::new(condition.matches(state.current.get()));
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
    Ok(JsString::from(text.trim()).into())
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
    Ok(q.matches(state(ctx)?.current.get()).into())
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
    if active.contains(object) && listening(shared, object) {
        return Ok(());
    }
    active.retain(|o| listening(shared, o));
    if active.len() >= MAX_LISTS {
        return Err(shared.exc("QuotaExceededError", "Too many active media queries"));
    }
    query.last.set(query.condition.matches(state.current.get()));
    // CSSOM reports changes in creation order, even if listeners were added later.
    let index = active.partition_point(|o| {
        o.downcast_ref::<EventTargetData>()
            .and_then(|d| d.media.get().map(|q| q.order < query.order))
            .unwrap_or(false)
    });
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
                let current = query.condition.matches(state.current.get());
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

fn size(_: &JsValue, args: &[JsValue], ctx: &mut Context) -> JsResult<JsValue> {
    let viewport = state(ctx)?.current.get();
    let value = match args.first().and_then(JsValue::as_number) {
        Some(0.0) => viewport.width.round(),
        Some(1.0) => viewport.height.round(),
        _ => viewport.device_pixel_ratio,
    };
    Ok(JsValue::from(f64::from(value)))
}

pub(super) fn install(ctx: &mut Context) -> JsResult<()> {
    ctx.insert_data(State {
        current: Cell::default(),
        reported: Cell::default(),
        active: RefCell::default(),
        order: Cell::new(0),
        dispatching: Cell::new(false),
    });
    let factory =
        Script::parse(Source::from_bytes(include_str!("media.js")), None, ctx)?.evaluate(ctx)?;
    let hooks = [init as Native, matches, changes, size].map(|f| {
        NativeFunction::from_fn_ptr(f)
            .to_js_function(ctx.realm())
            .into()
    });
    let run =
        factory
            .as_callable()
            .ok_or_else(illegal)?
            .call(&JsValue::undefined(), &hooks, ctx)?;
    ctx.register_global_property(js_string!("__lodeMediaChange"), run, Attribute::empty())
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
            && old.width == current.width
            && old.height == current.height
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
