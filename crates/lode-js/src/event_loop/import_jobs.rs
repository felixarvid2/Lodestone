//! Boa's native jobs borrow a RefCell<&mut Context> for their entire lifetime.
//! Keep that cell pinned inside one async driver. Swap the page context into
//! it only during a poll. Between polls the driver holds two inert contexts,
//! never a reference into the event loop or a lease on the document.
//! No executor thread, blocking I/O, unsafe lifetime extension or busy polling.
use super::{Context, JsResult, JsValue, Rc, RefCell};
use boa_engine::{job::NativeAsyncJob, module::IdleModuleLoader};
use std::{
    collections::HashMap,
    future::poll_fn,
    pin::Pin,
    sync::{Arc, Mutex},
    task::{Context as TaskContext, Poll, Wake, Waker},
};

type Ready = Arc<Mutex<Vec<usize>>>;
struct Signal(usize, Ready);
impl Wake for Signal {
    fn wake(self: Arc<Self>) {
        self.1.lock().expect("import job queue").push(self.0);
    }
}

pub(super) enum Step {
    Start(NativeAsyncJob),
    Resume(usize),
}
struct Slot {
    context: Context,
    step: Option<Step>,
    result: JsResult<JsValue>,
}
pub(super) struct Driver {
    ready: Ready,
    slot: Rc<RefCell<Slot>>,
    pump: Pin<Box<dyn Future<Output = ()>>>,
}

fn idle() -> Context {
    Context::builder()
        .module_loader(Rc::new(IdleModuleLoader))
        .build()
        .expect("idle context")
}

impl Driver {
    pub(super) fn new() -> Self {
        let slot = Rc::new(RefCell::new(Slot {
            context: idle(),
            step: None,
            result: Ok(JsValue::undefined()),
        }));
        let ready = Ready::default();
        Self {
            pump: Box::pin(drive(slot.clone(), ready.clone())),
            slot,
            ready,
        }
    }

    pub(super) fn ready(&self) -> Vec<usize> {
        std::mem::take(&mut *self.ready.lock().expect("import job queue"))
    }

    pub(super) fn run(&mut self, step: Step, ctx: &mut Context) -> JsResult<JsValue> {
        self.slot.borrow_mut().step = Some(step);
        std::mem::swap(&mut self.slot.borrow_mut().context, ctx);
        let _ = self
            .pump
            .as_mut()
            .poll(&mut TaskContext::from_waker(Waker::noop()));
        let mut slot = self.slot.borrow_mut();
        std::mem::swap(&mut slot.context, ctx);
        std::mem::replace(&mut slot.result, Ok(JsValue::undefined()))
    }
}

async fn drive(slot: Rc<RefCell<Slot>>, ready: Ready) {
    let mut parked = idle();
    let cell = RefCell::new(&mut parked);
    let mut next = 0;
    let mut waiting = HashMap::new();
    poll_fn(|_| {
        let mut slot = slot.borrow_mut();
        std::mem::swap(*cell.borrow_mut(), &mut slot.context);
        let (id, mut future) = match slot.step.take().expect("one step per poll") {
            Step::Start(job) => {
                next += 1;
                (next, job.call(&cell))
            }
            Step::Resume(id) => (id, waiting.remove(&id).expect("one wake per import")),
        };
        let waker = Waker::from(Arc::new(Signal(id, ready.clone())));
        match Pin::new(&mut future).poll(&mut TaskContext::from_waker(&waker)) {
            Poll::Ready(result) => slot.result = result,
            Poll::Pending => {
                waiting.insert(id, future);
            }
        }
        std::mem::swap(*cell.borrow_mut(), &mut slot.context);
        Poll::Pending::<()>
    })
    .await;
}

impl std::fmt::Debug for Driver {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("ImportDriver")
    }
}
