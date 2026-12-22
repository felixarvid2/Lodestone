//! Classic dedicated workers. Every bridge belongs to exactly one document
//! context and disappears with it. No page object is sent to another thread.
mod pipe;
mod runtime;
use super::{
    errors::exception, illegal, lazy, navigation::HistoryState, transferables::Transferables,
    trusted, web,
};
use boa_engine::{Context, JsObject, JsResult, JsValue, object::builtins::JsArray};
pub use pipe::Budget;
use pipe::{Packet, Pipe, Slot};
use std::{
    cell::{Cell, RefCell},
    collections::VecDeque,
    rc::Rc,
    sync::Arc,
    time::Duration,
};

const MAX_WORKERS: usize = 4;
pub(super) struct Messages(pub JsObject);

struct Route {
    id: u32,
    start: Option<(String, Slot)>,
    pipe: Arc<Pipe>,
}

impl Drop for Route {
    fn drop(&mut self) {
        self.pipe.stop(true);
    }
}

enum Delivery {
    Message(u32, Packet),
    End(u32, bool),
}

struct Owner {
    budget: Budget,
    wake: Arc<dyn Fn() + Send + Sync>,
    next: Cell<u32>,
    routes: RefCell<VecDeque<Route>>,
    delivery: RefCell<Option<Delivery>>,
}

fn quota(proto: &JsObject) -> boa_engine::JsError {
    exception(proto, "QuotaExceededError", "Worker capacity exceeded")
}

fn owner(ctx: &Context) -> JsResult<Rc<Owner>> {
    ctx.get_data::<Rc<Owner>>().cloned().ok_or_else(illegal)
}

fn start(_: &JsValue, args: &[JsValue], ctx: &mut Context) -> JsResult<JsValue> {
    let value = args.first().ok_or_else(illegal)?;
    let raw = match trusted::compliant(ctx, value, trusted::Kind::ScriptUrl, "Worker constructor")?
    {
        Some(s) => s,
        None => value.to_string(ctx)?,
    };
    let proto = web::exception_proto(ctx)?;
    let limit = super::navigation::MAX_URL_BYTES;
    if raw.len() > limit {
        return Err(quota(&proto));
    }
    let url = raw.to_std_string_lossy();
    if url.len() > limit {
        return Err(quota(&proto));
    }
    let blob = (url.get(..5)).is_some_and(|s| s.eq_ignore_ascii_case("blob:"));
    if !blob && super::navigation::request_url(&*super::events::shared_of(ctx)?, &url).is_err() {
        return Err(exception(&proto, "SyntaxError", "Invalid worker URL"));
    }
    let owner = owner(ctx)?;
    let id = owner
        .next
        .get()
        .checked_add(1)
        .ok_or_else(|| quota(&proto))?;
    if owner.routes.borrow().len() >= MAX_WORKERS {
        return Err(quota(&proto));
    }
    let slot = owner.budget.reserve().ok_or_else(|| quota(&proto))?;
    owner.routes.borrow_mut().push_back(Route {
        id,
        start: Some((url, slot)),
        pipe: Arc::new(Pipe::new(owner.budget.clone(), owner.wake.clone())),
    });
    owner.next.set(id);
    Ok(id.into())
}

fn post(_: &JsValue, args: &[JsValue], ctx: &mut Context) -> JsResult<JsValue> {
    let id = args
        .first()
        .and_then(JsValue::as_number)
        .ok_or_else(illegal)? as u32;
    // Cloning a message may run getters which terminate this very worker.
    let pipe = owner(ctx)?
        .routes
        .borrow()
        .iter()
        .find(|r| r.id == id)
        .map(|r| r.pipe.clone());
    if let Some(pipe) = pipe {
        let list = args.get(2).cloned().unwrap_or_default();
        pipe.post(false, args.get(1).ok_or_else(illegal)?, &list, ctx)?;
    }
    Ok(JsValue::undefined())
}

fn terminate(_: &JsValue, args: &[JsValue], ctx: &mut Context) -> JsResult<JsValue> {
    let id = args
        .first()
        .and_then(JsValue::as_number)
        .ok_or_else(illegal)? as u32;
    owner(ctx)?.routes.borrow_mut().retain(|r| r.id != id);
    Ok(JsValue::undefined())
}

fn take(_: &JsValue, _: &[JsValue], ctx: &mut Context) -> JsResult<JsValue> {
    let task = owner(ctx)?.delivery.borrow_mut().take();
    let fields = match task {
        None => return Ok(JsValue::undefined()),
        Some(Delivery::Message(id, p)) => [
            id.into(),
            false.into(),
            p.data.as_ref().ok_or_else(illegal)?.read(ctx)?,
        ],
        Some(Delivery::End(id, error)) => [id.into(), true.into(), error.into()],
    };
    Ok(JsArray::from_iter(fields, ctx).into())
}

pub(super) static BINDING: lazy::Binding = lazy::Binding {
    source: include_str!("workers/page.js"),
    hooks: &[
        start,
        post,
        terminate,
        take,
        super::event_handlers::target_handler,
    ],
};

/// A script admitted by the host from the creator's document-local store.
#[derive(Debug)]
pub struct Source {
    /// UTF-8 classic script, checked before decoding.
    pub text: String,
    /// Serialized creator origin, never inferred from the blob URL.
    pub origin: String,
    /// Whether the creator's CSP permits dynamic compilation.
    pub eval: bool,
}

/// Result of polling a document's worker routes once.
#[derive(Debug)]
pub enum Step {
    /// Nothing ready.
    Idle,
    /// Started a worker, or queued its asynchronous load error.
    Started,
    /// One owner task must run before polling again.
    Deliver,
}

impl crate::JsContext {
    /// Attach after the page event and fetch bindings. The wake callback
    /// must not hold any page or context alive.
    pub fn attach_workers(
        &mut self,
        budget: Budget,
        wake: Arc<dyn Fn() + Send + Sync>,
    ) -> Result<(), crate::JsError> {
        fn install(
            ctx: &mut Context,
            budget: Budget,
            wake: Arc<dyn Fn() + Send + Sync>,
        ) -> JsResult<()> {
            let messages = ctx.get_data::<Messages>().ok_or_else(illegal)?.0.clone();
            if owner(ctx).is_ok() {
                return Err(illegal());
            }
            ctx.insert_data(Rc::new(Owner {
                budget,
                wake,
                next: Cell::default(),
                routes: RefCell::default(),
                delivery: RefCell::default(),
            }));
            let global = ctx.global_object();
            let errors = global.get(boa_engine::js_string!("ErrorEvent"), ctx)?;
            let extra = JsArray::from_iter([messages.into(), errors], ctx);
            let ensure = lazy::Lazy::of(ctx)?.defer_with(
                ctx,
                &BINDING,
                &[(&global, "Worker", lazy::HIDDEN)],
                Some(extra.into()),
            )?;
            lazy::delivery(ctx, "__lodeWorker", ensure)
        }
        install(&mut self.ctx, budget, wake).map_err(crate::convert_error)
    }

    /// Discard startup reservations, queued messages and routes synchronously.
    pub fn cancel_workers(&self) {
        if let Ok(o) = owner(&self.ctx) {
            o.routes.borrow_mut().clear();
            o.delivery.borrow_mut().take();
        }
    }

    /// Sleeping workers do not hold the event loop open. A busy worker also
    /// wakes the embedder directly when its next reply becomes available.
    pub fn worker_delay(&self) -> Option<Duration> {
        let o = owner(&self.ctx).ok()?;
        let routes = o.routes.borrow();
        if routes.iter().any(|r| r.start.is_some()) {
            return Some(Duration::ZERO);
        }
        routes
            .iter()
            .any(|r| r.pipe.pending())
            .then_some(Duration::from_millis(5))
    }

    /// Rotate after one ready task. Resolve the URL with the active owner's
    /// policy and blob store here, after the creating turn and its microtasks.
    pub fn poll_workers(&self, load: impl FnOnce(&str) -> Option<Source>) -> Step {
        let Ok(o) = owner(&self.ctx) else {
            return Step::Idle;
        };
        let count = o.routes.borrow().len();
        for _ in 0..count {
            let Some(mut r) = o.routes.borrow_mut().pop_front() else {
                break;
            };
            if let Some((url, slot)) = r.start.take() {
                let pipe = r.pipe.clone();
                o.routes.borrow_mut().push_back(r);
                if let Some(source) = load(&url) {
                    runtime::launch(pipe, slot, source, self.limits);
                } else {
                    drop(slot);
                    pipe.finish(true);
                }
                return Step::Started;
            }
            let delivery = r.pipe.take(r.id);
            if !matches!(delivery, Some(Delivery::End(..))) {
                o.routes.borrow_mut().push_back(r);
            }
            if delivery.is_some() {
                *o.delivery.borrow_mut() = delivery;
                return Step::Deliver;
            }
        }
        Step::Idle
    }
}

impl crate::EventLoop {
    /// Consume exactly the task selected by the host, under ordinary limits.
    pub fn deliver_worker(&mut self) -> Result<crate::TaskReport, crate::QueueError> {
        let result = self.run_script_now("__lodeWorker()");
        if let Ok(o) = owner(&self.js().ctx) {
            o.delivery.borrow_mut().take();
        }
        result
    }
}
