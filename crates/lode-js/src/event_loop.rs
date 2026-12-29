//! The script event loop (I9 of `docs/design/INVALIDATION_AND_NODE_IDS.md`): a task queue, a
//! bounded microtask queue and timers around one [`JsContext`]. `lodestone` hosts one per scripted
//! page and runs parser-inserted scripts with [`EventLoop::run_script_now`]; `lodestone` runs its
//! tasks, timers and animation frames from `View::pump` (`lodestone/src/script_loop.rs`).
//!
//! # Model
//!
//! - A **task** is one script ([`EventLoop::queue_script`]) or one timer callback. Tasks run one at
//!   a time, in the order they were queued; due timers are appended to the queue when the loop is
//!   asked for the next task ([`EventLoop::run_next_task`]).
//! - After every task (and, inside [`JsContext::eval`], after every script) the **microtask
//!   checkpoint** drains the promise-job queue completely, so promise reactions run before the next
//!   task. Boa's own FIFO executor is replaced by [`Microtasks`], which bounds the queue and the
//!   work of one checkpoint and checks the task's wall-clock deadline between jobs.
//! - **Timers** (`setTimeout`, `setInterval`, `clearTimeout`, `clearInterval`) follow HTML's
//!   "timer initialization steps" for what is implemented: ids are positive integers that are
//!   never reused, a timer created at nesting level above 5 waits at least 4 ms, `setInterval`
//!   re-arms itself after its callback (and raises the nesting level each time), and both clear
//!   functions clear either kind. Not implemented: string handlers (`setTimeout("code")` throws a
//!   `TypeError`), throttling of background pages.
//! - **`queueMicrotask(f)`** puts `f` in the promise-job queue (`TypeError` unless callable). It
//!   runs as a promise job, so under the job rules below: no loop-iteration counting inside the
//!   callback beyond what Boa applies on its synchronous path, deadline checked between jobs. A
//!   throw is the error of the checkpoint (reported like a script error, under the origin of
//!   the callback's code), not a rejection.
//! - **`requestAnimationFrame(f)` / `cancelAnimationFrame(id)`**: callbacks wait until the host
//!   calls [`EventLoop::run_animation_frame`] (one "frame"); ids are positive integers, never
//!   reused, separate from timer ids. A frame runs the callbacks queued before it started, in
//!   order, each as its own task (own microtask checkpoint, own limits) with one
//!   `DOMHighResTimeStamp` argument; a callback queued during the frame waits for the next one
//!   and a callback cancelled during the frame does not run. Pacing is the host's.
//! - **`performance.now()`**, `Event.timeStamp` and **`performance.timeOrigin`**: the clock of
//!   [`EventLoop::set_time_micros`] coarsened down to 100 microseconds (a defence against timing
//!   side channels; `now()` is a multiple of 0.1 ms) and the host's time origin
//!   ([`EventLoop::set_time_origin`], also coarsened; 0 until set). Where the host's clock is the
//!   real one ([`EventLoop::follow_time`]) it also moves during a task, in whole milliseconds, as
//!   `Date.now()` does: a script that divides its work by the clock depends on that. `window.setTimeout === setTimeout` and so on: the timer functions
//!   are properties of the global object, which is `window` once a document is attached.
//! - **Unhandled rejections**: Boa's `HostPromiseRejectionTracker` hook records promises that are
//!   rejected without a handler and drops them when a handler is added. At the end of every task
//!   (after its microtask checkpoint) the ones still unhandled are turned into messages for
//!   [`EventLoop::take_unhandled_rejections`]. Page events retain a bounded set for late handlers.
//! - The **clock is the caller's**: [`EventLoop::set_time`] moves it (never backwards); timers are
//!   due when their time is `<=` the clock. Nothing here sleeps, so tests run instantly and a host
//!   decides how to map real time onto it. The task *deadline* ([`Limits::deadline`]) is wall-clock
//!   time and independent of that clock.
//!
//! # Budgets
//!
//! Each task runs through [`JsContext::eval`], so it is under [`Limits`] (loop, recursion, stack,
//! deadline checked every `budget` cycles). A timer callback is entered from a small JS trampoline
//! so that the call is a bytecode-to-bytecode call inside the budgeted evaluation (a native
//! `Function.prototype.call` would run the callback on Boa's unbudgeted synchronous path). A task
//! that trips the deadline, or whose microtasks overflow a cap, **poisons** the context: the
//! loop then refuses new tasks and returns nothing more. Other errors (a throw, a loop-limit
//! error) are reported in the [`TaskReport`] and the loop continues.
//!
//! # Caps ([`LoopLimits`])
//!
//! | Cap | Default |
//! |---|---|
//! | queued tasks | 1024 |
//! | live timers | 4096 |
//! | extra arguments of one `setTimeout` | 64 |
//! | queued promise jobs | 524 288 |
//! | promise jobs per checkpoint | 2 000 000 |
//! | tasks run by one `run_until_idle` / `run_until` call | 10 000 |
//! | queued `requestAnimationFrame` callbacks | 512 |
//! | tracked unhandled rejections (and messages waiting for the host) | 128 each; more are dropped |
//! | timer delay | clamped to `i32::MAX` ms |

use std::cell::{Cell, RefCell};
use std::collections::{BTreeSet, HashMap, VecDeque};
use std::rc::Rc;
use std::time::Instant;

use boa_engine::builtins::promise::{OperationType, Promise};
use boa_engine::context::{HostHooks, RealmHandle};
use boa_engine::job::{Job, JobExecutor, PromiseJob};
use boa_engine::object::builtins::JsArray;
use boa_engine::object::{ConstructorBuilder, ObjectInitializer};
use boa_engine::property::Attribute;
use boa_engine::{
    Context, JsData, JsNativeError, JsObject, JsResult, JsValue, NativeFunction, Script, Source,
    js_string,
};
use boa_gc::{Finalize, Trace};

use crate::{Entry, JsContext, JsCtx, JsError, Limits, Parts, Value};

/// Caps of an [`EventLoop`]; see the module documentation for the defaults.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct LoopLimits {
    /// Tasks waiting in the queue (scripts and timers that became due).
    pub max_tasks: usize,
    /// Live timers (`setTimeout` and `setInterval` that were not cleared or fired).
    pub max_timers: usize,
    /// Extra arguments a timer passes to its callback.
    pub max_timer_args: usize,
    /// Promise jobs waiting in the microtask queue. One more poisons the context.
    pub max_microtasks: usize,
    /// Promise jobs one microtask checkpoint may run (stops endless promise chains). One more
    /// poisons the context.
    pub max_microtasks_per_checkpoint: usize,
    /// Tasks one call of [`EventLoop::run_until_idle`] or [`EventLoop::run_until`] runs; the rest
    /// stay queued for the next call.
    pub max_tasks_per_run: usize,
    /// `requestAnimationFrame` callbacks waiting for a frame.
    pub max_animation_callbacks: usize,
}

impl Default for LoopLimits {
    fn default() -> Self {
        Self {
            max_tasks: 1024,
            max_timers: 4096,
            max_timer_args: 64,
            max_microtasks: 1 << 19,
            max_microtasks_per_checkpoint: 2_000_000,
            max_tasks_per_run: 10_000,
            max_animation_callbacks: 512,
        }
    }
}

/// Why a task could not be queued.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum QueueError {
    /// [`LoopLimits::max_tasks`] tasks are waiting.
    Full,
    /// A deadline or microtask cap poisoned the context; the loop is finished.
    Poisoned,
}

impl std::fmt::Display for QueueError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Self::Full => "task queue is full",
            Self::Poisoned => "the script context is poisoned",
        })
    }
}

impl std::error::Error for QueueError {}

/// What a finished task was.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum TaskSource {
    /// A script queued with [`EventLoop::queue_script`].
    Script,
    /// The callback of the timer with this id.
    Timer { id: u32 },
    /// The `requestAnimationFrame` callback with this id.
    AnimationFrame { id: u32 },
}

/// The outcome of one task.
#[derive(Clone, Debug, PartialEq)]
pub struct TaskReport {
    pub source: TaskSource,
    /// The completion value of a script (always `Undefined` for a timer) or why it failed.
    pub result: Result<Value, JsError>,
}

impl TaskReport {
    /// Of a task that ran no script here.
    pub(crate) fn idle() -> Self {
        Self {
            source: TaskSource::Script,
            result: Ok(Value::Undefined),
        }
    }
}

// ---- microtasks ----

/// Why a checkpoint stopped early.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Stop {
    Deadline,
    QueueFull,
    TooManyJobs,
}

/// Boa's job executor with bounds: a capped FIFO of promise jobs, a per-checkpoint job count, and
/// a wall-clock deadline checked between jobs. Imports can suspend only
/// with a document host. Resumptions share the same FIFO and limits.
/// Boa timers and cleanup jobs stay disabled.
#[derive(Debug)]
pub(crate) struct Microtasks {
    /// Each job with the location it starts under, when it has one of its own (see
    /// [`Microtasks::set_enqueue_location`]).
    /// ... and the context it was made in.
    queue: RefCell<VecDeque<(PromiseJob, Option<ScriptLocation>, RealmHandle)>>,
    enqueue_location: RefCell<Option<ScriptLocation>>,
    max_queued: usize,
    max_per_checkpoint: usize,
    deadline: Cell<Option<Instant>>,
    stop: Cell<Option<Stop>>,
    dropped_other: Cell<usize>,
    /// How many checkpoints have ended.
    ended: Cell<u64>,
    /// The location of the job whose error is the checkpoint's (see [`Self::take_error`]).
    error: RefCell<Option<JobError>>,
}

/// The first error of a checkpoint: the location in effect when its job ended (each job runs
/// under the location of the code it calls, see [`crate::origin`]) and the thrown value.
#[derive(Debug)]
pub(crate) struct JobError {
    pub(crate) location: Option<ScriptLocation>,
    pub(crate) value: Option<JsValue>,
}

impl Microtasks {
    pub(crate) fn new(limits: &LoopLimits) -> Self {
        Self {
            queue: RefCell::new(VecDeque::new()),
            enqueue_location: RefCell::new(None),
            max_queued: limits.max_microtasks,
            max_per_checkpoint: limits.max_microtasks_per_checkpoint,
            deadline: Cell::new(None),
            stop: Cell::new(None),
            dropped_other: Cell::new(0),
            ended: Cell::new(0),
            error: RefCell::new(None),
        }
    }

    /// The origin of the error the last checkpoint returned, if it returned one; clears it.
    pub(crate) fn take_error(&self) -> Option<JobError> {
        self.error.take()
    }

    /// Jobs enqueued from now on start under `location` instead of the checkpoint's, until
    /// this is called with `None`. For the evaluation of a module graph, which the engine
    /// makes a job: it is the script element's own run, not a reaction.
    pub(crate) fn set_enqueue_location(&self, location: Option<ScriptLocation>) {
        *self.enqueue_location.borrow_mut() = location;
    }

    /// Starts a checkpoint under the task's `deadline`.
    pub(crate) fn begin(&self, deadline: Option<Instant>) {
        self.deadline.set(deadline);
    }

    /// Ends a checkpoint.
    pub(crate) fn end(&self) {
        self.ended.set(self.ended.get() + 1);
    }

    pub(crate) fn deadline(&self) -> Option<Instant> {
        self.deadline.get()
    }

    /// The reason the last checkpoint (or an enqueue since) gave up, if any; clears it.
    pub(crate) fn take_stop(&self) -> Option<Stop> {
        self.stop.take()
    }

    fn len(&self) -> usize {
        self.queue.borrow().len()
    }
}

/// The deadline of the running task, for a binding that waits.
struct Clock(Rc<Microtasks>);

/// A number that changes at the end of each microtask checkpoint, for what lasts until then.
pub(crate) fn turn(ctx: &Context) -> u64 {
    ctx.get_data::<Clock>().map_or(0, |c| c.0.ended.get())
}

/// Moves the deadline of the running task, after `ctx` waited `time` for the host.
pub(crate) fn extend_deadline(ctx: &mut Context, time: std::time::Duration) {
    let Some(micro) = ctx.get_data::<Clock>().map(|c| c.0.clone()) else {
        return;
    };
    let deadline = micro.deadline().map(|d| d + time);
    micro.begin(deadline);
    ctx.set_deadline(deadline);
}

impl JobExecutor for Microtasks {
    fn enqueue_job(self: Rc<Self>, job: Job, ctx: &mut Context) {
        let job = match job {
            Job::PromiseJob(p) => p,
            _ => {
                self.dropped_other.set(self.dropped_other.get() + 1);
                return;
            }
        };
        let mut q = self.queue.borrow_mut();
        if q.len() >= self.max_queued {
            self.stop.set(Some(Stop::QueueFull));
        } else {
            let location = self.enqueue_location.borrow().clone();
            q.push_back((job, location, ctx.realm_handle()));
        }
    }

    fn run_jobs(self: Rc<Self>, context: &mut Context) -> JsResult<()> {
        let mut ran = 0usize;
        let mut first_error = None;
        self.error.replace(None);
        // Each job starts under the checkpoint's location (unknown, or muted in a muted task)
        // and may set the location of the code it calls (`call_job_callback`, `queueMicrotask`,
        // observer callbacks); the next job starts afresh.
        let base = crate::origin::current(context);
        loop {
            // The borrow ends here: a job may enqueue more jobs.
            let Some((job, own_location, realm)) = self.queue.borrow_mut().pop_front() else {
                break;
            };
            ran += 1;
            if ran > self.max_per_checkpoint {
                self.stop.set(Some(Stop::TooManyJobs));
                self.queue.borrow_mut().clear();
                break;
            }
            if self.deadline.get().is_some_and(|d| Instant::now() >= d) {
                self.stop.set(Some(Stop::Deadline));
                self.queue.borrow_mut().clear();
                break;
            }
            crate::origin::set_current(context, own_location.or_else(|| base.clone()));
            context.set_deadline(self.deadline.get());
            let result = if context.is_realm(&realm) {
                job.call(context)
            } else {
                let run = context.in_realm(&realm, |context| job.call(context));
                // The context of a removed document can be gone by now.
                run.unwrap_or_else(|| Ok(JsValue::undefined()))
            };
            context.set_deadline(None);
            if let Err(e) = &result
                && matches!(
                    e.as_engine(),
                    Some(boa_engine::error::EngineError::Interrupted)
                )
            {
                self.stop.set(Some(Stop::Deadline));
                self.queue.borrow_mut().clear();
                break;
            }
            if let Err(e) = result
                && first_error.is_none()
            {
                let location = crate::origin::current(context);
                let value = e.clone().into_opaque(context).ok();
                self.error.replace(Some(JobError { location, value }));
                first_error = Some(e);
            }
        }
        crate::origin::set_current(context, base);
        if self.stop.get() == Some(Stop::QueueFull) {
            // Something was dropped while enqueueing: the rest of the queue is not trustworthy.
            self.queue.borrow_mut().clear();
        }
        context.clear_kept_objects();
        first_error.map_or(Ok(()), Err)
    }
}

// ---- unhandled rejections ----

/// Most rejected-without-handler promises tracked between two task ends, and most messages
/// waiting for the host; more are dropped (a script can reject without bound).
const MAX_TRACKED_REJECTIONS: usize = 128;

/// Boa's `HostPromiseRejectionTracker`: remembers promises rejected without a handler until a
/// handler is added or the task ends.
#[derive(Default)]
pub(crate) struct Rejections {
    tracked: Option<RefCell<Vec<JsObject<Promise>>>>,
    reported: RefCell<Vec<JsObject<Promise>>>,
    handled: RefCell<Vec<JsObject<Promise>>>,
    visible: RefCell<Vec<JsObject<Promise>>>,
}

/// Script compilation policy of a page. An already authorized event
/// handler gets a single use of the intrinsic Function constructor.
pub(crate) struct Compilation {
    enabled: bool,
    handler: Cell<bool>,
    limits: Limits,
}

impl JsCtx<'_> {
    /// Set the page's eval and Function policy, enforced by Boa's host hook.
    pub fn set_eval_allowed(&mut self, enabled: bool) {
        self.ctx.insert_data(Compilation {
            enabled,
            handler: Cell::new(false),
            limits: self.limits,
        });
    }
}

pub(crate) fn compiling_handler(ctx: &Context, value: bool) {
    if let Some(policy) = ctx.get_data::<Compilation>() {
        policy.handler.set(value)
    }
}

/// The registration location of a promise reaction (HTML's incumbent settings, as far as errors
/// go): see [`crate::origin::registration`].
#[derive(Trace, Finalize, JsData)]
#[boa_gc(unsafe_empty_trace)]
struct Registered(Option<ScriptLocation>);

impl HostHooks for Rejections {
    fn shown_path(&self, path: &str) -> Option<(String, bool)> {
        crate::origin::shown_path(path)
    }

    fn make_job_callback(
        &self,
        callback: boa_engine::object::builtins::JsFunction,
        ctx: &mut Context,
    ) -> boa_engine::job::JobCallback {
        boa_engine::job::JobCallback::new(callback, Registered(crate::origin::registration(ctx)))
    }

    /// A promise reaction runs under the origin of its handler's code, and the rest of its job
    /// (the rejection of the derived promise when the handler throws) too: the job loop resets
    /// the location before the next job.
    fn call_job_callback(
        &self,
        job: &boa_engine::job::JobCallback,
        this: &JsValue,
        args: &[JsValue],
        ctx: &mut Context,
    ) -> JsResult<JsValue> {
        let registered = job
            .host_defined()
            .downcast_ref::<Registered>()
            .and_then(|r| r.0.clone());
        let callback: JsObject = job.callback().clone().into();
        let location = crate::origin::resolve(ctx, &callback, registered);
        crate::origin::set_current(ctx, location);
        job.callback().call(this, args, ctx)
    }

    fn code_for_eval(
        &self,
        argument: &JsValue,
        ctx: &mut Context,
    ) -> JsResult<Option<boa_engine::JsString>> {
        crate::dom::trusted::code_for_eval(ctx, argument)
    }

    fn ensure_can_compile_strings(
        &self,
        _: boa_engine::realm::Realm,
        parameters: &[boa_engine::JsString],
        body: &boa_engine::JsString,
        _: bool,
        ctx: &mut Context,
    ) -> JsResult<()> {
        // Content attribute handlers are compiled by the host and keep their own origin.
        if !ctx
            .get_data::<Compilation>()
            .is_some_and(|p| p.handler.get())
        {
            crate::origin::note_compile(ctx);
        }
        let Some(policy) = ctx.get_data::<Compilation>() else {
            crate::dom::trusted::compilation(ctx, parameters, body)?;

            return Ok(());
        };
        if policy.handler.replace(false) {
            return Ok(());
        }
        if !policy.enabled {
            crate::dom::reporting::eval_denied(ctx, body);
            return Err(JsNativeError::eval()
                .with_message("CSP blocks dynamic code compilation")
                .into());
        }
        let policy = policy.limits;
        let mut left = policy.max_source_bytes;
        for text in parameters.iter().chain(std::iter::once(body)) {
            if text.len() > left {
                return Err(JsNativeError::eval()
                    .with_message("dynamic source too large")
                    .into());
            }
            let source = text.to_std_string_lossy();
            if source.len() > left
                || !crate::check_nesting(&source, policy.max_nesting, policy.max_operator_run)
            {
                return Err(JsNativeError::eval()
                    .with_message("dynamic source exceeds limits")
                    .into());
            }
            left -= source.len();
        }
        // Trusted Types only after 'unsafe-eval' and the size limits: a TrustedScript never
        // lifts those refusals, and the default policy never sees an oversized source.
        crate::dom::trusted::compilation(ctx, parameters, body)?;

        Ok(())
    }

    fn promise_rejection_tracker(
        &self,
        promise: &JsObject<Promise>,
        operation: OperationType,
        ctx: &mut Context,
    ) {
        let Some(tracked) = &self.tracked else { return };
        let mut tracked = tracked.borrow_mut();
        match operation {
            OperationType::Reject => {
                if tracked.len() < MAX_TRACKED_REJECTIONS {
                    tracked.push(promise.clone());
                    // Unknown and muted origins never expose the promise or its reason, nor
                    // does a rejection while code that may be a muted script's is on the stack.
                    if crate::origin::stack_is_page(ctx)
                        && ctx
                            .get_data::<CurrentLocation>()
                            .is_some_and(|l| l.0.borrow().as_ref().is_some_and(|s| !s.muted))
                    {
                        self.visible.borrow_mut().push(promise.clone());
                    }
                }
            }
            OperationType::Handle => {
                drop(tracked);
                self.handle(promise);
            }
        }
    }
}

impl Rejections {
    pub(crate) fn tracking() -> Self {
        Self {
            tracked: Some(RefCell::default()),
            ..Default::default()
        }
    }

    pub(crate) fn notifications(&self) -> (Vec<JsObject<Promise>>, Vec<JsObject<Promise>>) {
        let new = self.visible.take();
        let mut reported = self.reported.borrow_mut();
        let drop_count = (reported.len() + new.len()).saturating_sub(MAX_TRACKED_REJECTIONS);
        reported.drain(..drop_count);
        reported.extend(new.iter().cloned());
        (new, self.handled.take())
    }

    /// A handler was added to `promise`: it is no longer an unhandled rejection (and one that
    /// was reported becomes a `rejectionhandled`). The host calls this itself for a promise it
    /// handles, which runs no script, unlike adding a handler with `then`.
    pub(crate) fn handle(&self, promise: &JsObject<Promise>) {
        if let Some(tracked) = &self.tracked {
            tracked.borrow_mut().retain(|p| p != promise);
        }
        self.visible.borrow_mut().retain(|p| p != promise);
        let mut reported = self.reported.borrow_mut();
        if let Some(i) = reported.iter().position(|p| p == promise) {
            let p = reported.remove(i);
            let mut handled = self.handled.borrow_mut();
            if handled.len() < MAX_TRACKED_REJECTIONS {
                handled.push(p)
            }
        }
    }

    /// The promises still unhandled, taken (the list is empty afterwards).
    pub(crate) fn take(&self) -> Vec<JsObject<Promise>> {
        self.tracked.as_ref().map(RefCell::take).unwrap_or_default()
    }
}

// ---- timers ----

/// A nested timer (level above 5) waits at least this long (HTML, timer initialization steps).
const NESTING_CLAMP_MS: u64 = 4;
/// Nesting level above which the clamp applies.
const NESTING_CLAMP_LEVEL: u32 = 5;

/// The source of the script that is running: its URL and the loader's muted-errors flag. Timers,
/// animation callbacks and DOM listeners record the location in effect when they are registered;
/// their errors are reported under the location of their code (`crate::origin`), with this one
/// standing in when the code's cannot be told.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub(crate) struct ScriptLocation {
    pub(crate) filename: Rc<str>,
    pub(crate) muted: bool,
}

/// The location cell of an [`EventLoop`], kept in the context's host data so that the DOM
/// bindings (attached later) share it with the timers.
pub(crate) struct CurrentLocation(pub(crate) Rc<RefCell<Option<ScriptLocation>>>);
type FrameCallback = (u32, JsObject, Option<ScriptLocation>);

struct Timer {
    priority: Option<u8>,
    location: Option<ScriptLocation>,
    callback: JsObject,
    args: Vec<JsValue>,
    /// Time of the next firing, on the caller's clock.
    due: u64,
    /// `Some(interval)` for `setInterval`.
    interval: Option<u64>,
    /// HTML's timer nesting level of the next firing.
    nesting: u32,
    /// Whether the timer waits in the schedule (false while its task is queued or running).
    scheduled: bool,
    seq: u64,
}

struct Pending {
    callback: JsObject,
    this: JsValue,
    args: Vec<JsValue>,
}

/// State shared between the loop and the native timer functions (kept in the context's host data).
struct LoopState {
    location: Rc<RefCell<Option<ScriptLocation>>>,
    limits: LoopLimits,
    /// The clock in milliseconds; timers are due against this.
    now: Cell<u64>,
    /// The same clock as scripts read it.
    clock: Rc<PageClock>,
    /// Whether the host's clock runs (see [`EventLoop::follow_time`]).
    started: Cell<bool>,
    /// `performance.timeOrigin`, in milliseconds since the Unix epoch, already coarsened.
    time_origin: Cell<f64>,
    /// `requestAnimationFrame` callbacks waiting for the next frame, oldest first.
    raf: RefCell<Vec<FrameCallback>>,
    /// The callbacks of the frame that is running and have not run yet.
    raf_running: RefCell<VecDeque<FrameCallback>>,
    next_raf_id: Cell<u32>,
    /// Nesting level of the task that is running (0 for scripts).
    hidden: Cell<bool>,
    nesting: Cell<u32>,
    timers: RefCell<HashMap<u32, Timer>>,
    /// `(due, seq, id)` of the scheduled timers, earliest first.
    schedule: RefCell<BTreeSet<(u64, u64, u32)>>,
    next_id: Cell<u32>,
    next_seq: Cell<u64>,
    /// The callback the next trampoline call runs; taken once.
    pending: RefCell<Option<Pending>>,
}

/// Host-data wrapper (the context stores `Any`).
struct LoopHandle(Rc<LoopState>);

impl LoopState {
    /// Moves the scheduled timers.
    fn reschedule(&self, to: impl Fn(u64) -> u64) {
        let mut queue = self.schedule.borrow_mut();
        queue.clear();
        for (&id, t) in self.timers.borrow_mut().iter_mut() {
            if t.scheduled {
                t.due = to(t.due);
                queue.insert((t.due, t.seq, id));
            }
        }
    }
}

fn state(ctx: &Context) -> JsResult<Rc<LoopState>> {
    ctx.get_data::<LoopHandle>()
        .map(|h| h.0.clone())
        .ok_or_else(|| JsNativeError::typ().with_message("no event loop").into())
}

fn range_error(msg: &str) -> boa_engine::JsError {
    JsNativeError::range().with_message(msg.to_string()).into()
}

impl LoopState {
    fn schedule_timer(&self, id: u32, t: &mut Timer) {
        t.scheduled = true;
        self.schedule.borrow_mut().insert((t.due, t.seq, id));
    }

    fn new_seq(&self) -> u64 {
        let s = self.next_seq.get();
        self.next_seq.set(s + 1);
        s
    }
}

/// Converts the `delay` argument as `setTimeout` does (a `long`, negative and NaN become 0).
fn delay_ms(v: &JsValue, ctx: &mut Context) -> JsResult<u64> {
    let n = if v.is_undefined() {
        0.0
    } else {
        v.to_number(ctx)?
    };
    Ok(if n.is_nan() || n <= 0.0 {
        0
    } else {
        n.min(f64::from(i32::MAX)) as u64
    })
}

/// HTML: "if nesting level is greater than 5, and timeout is less than 4, set timeout to 4".
fn clamp_delay(delay: u64, level: u32) -> u64 {
    if level > NESTING_CLAMP_LEVEL {
        delay.max(NESTING_CLAMP_MS)
    } else {
        delay
    }
}

fn set_timer(args: &[JsValue], ctx: &mut Context, repeat: bool) -> JsResult<JsValue> {
    let st = state(ctx)?;
    if let Some(handler) = args.first().filter(|h| !h.is_callable())
        && !handler.is_undefined()
    {
        // A string handler is a Trusted Types script sink (checked and reported as one); it is
        // then refused anyway, since string handlers are not compiled at all.
        let sink = if repeat {
            "Window setInterval"
        } else {
            "Window setTimeout"
        };
        crate::dom::trusted::compliant(ctx, handler, crate::dom::trusted::Kind::Script, sink)?;
    }
    let callback = args.first().and_then(JsValue::as_callable).ok_or_else(|| {
        JsNativeError::typ()
            .with_message("timer handler must be a function (string handlers are not supported)")
    })?;
    let delay = delay_ms(args.get(1).unwrap_or(&JsValue::undefined()), ctx)?;
    let extra: Vec<JsValue> = args.iter().skip(2).cloned().collect();
    if extra.len() > st.limits.max_timer_args {
        return Err(range_error("too many timer arguments"));
    }
    if st.timers.borrow().len() >= st.limits.max_timers {
        return Err(range_error("too many timers"));
    }
    let id = st.next_id.get();
    let Some(next) = id.checked_add(1).filter(|n| *n <= i32::MAX as u32) else {
        return Err(range_error("timer ids exhausted"));
    };
    st.next_id.set(next);
    let level = st.nesting.get() + 1;
    let mut timer = Timer {
        priority: None,
        // The calling frame's code, not just the task's location (see `crate::origin`).
        location: crate::origin::registration(ctx),
        callback,
        args: extra,
        due: st
            .now
            .get()
            .saturating_add(clamp_delay(delay, level).max(if st.hidden.get() { 1000 } else { 0 })),
        interval: repeat.then_some(delay),
        nesting: level,
        scheduled: false,
        seq: st.new_seq(),
    };
    st.schedule_timer(id, &mut timer);
    st.timers.borrow_mut().insert(id, timer);
    Ok(JsValue::from(id))
}

/// Private scheduler hook. Use one timer for each callback to retain its script
/// location, clock, deadline and microtask checkpoint. Timer IDs are not exported.
pub(crate) fn scheduled(_: &JsValue, args: &[JsValue], ctx: &mut Context) -> JsResult<JsValue> {
    let st = state(ctx)?;
    let value = args.first().cloned().unwrap_or_default();
    let priority = args.get(1).and_then(JsValue::as_number).unwrap_or(-1.) as i32;
    if value.is_callable() {
        if st
            .timers
            .borrow()
            .values()
            .filter(|t| t.priority.is_some())
            .count()
            >= 256
        {
            return Err(range_error("too many scheduled tasks"));
        }
        let id = set_timer(
            &[value, args.get(2).cloned().unwrap_or_default()],
            ctx,
            false,
        )?;
        if let Some(t) = st
            .timers
            .borrow_mut()
            .get_mut(&(id.as_number().unwrap() as u32))
        {
            t.priority = Some(priority as u8);
            // The host's own scheduler keeps the location of the task that scheduled it, but
            // only when every frame that led here is the page's: a muted library calling
            // `scheduler.postTask` during a page task gets a muted callback.
            t.location = crate::origin::stack_location(ctx);
        }
        return Ok(id);
    }
    let id = value.to_u32(ctx)?;
    if let Some(t) = st
        .timers
        .borrow_mut()
        .get_mut(&id)
        .filter(|t| t.priority.is_some())
    {
        if priority >= 0 {
            t.priority = Some(priority as u8);
            return Ok(JsValue::undefined());
        }
        t.priority = None;
    } else {
        return Ok(JsValue::undefined());
    }
    clear_timer(args, ctx)
}

/// Runs a function of a binding as a task of its own, after so many milliseconds. False in a
/// context without an event loop. No clamp for nested timers or hidden pages, and no cap: a
/// binding queues one at a time.
pub(crate) fn later(_: &JsValue, args: &[JsValue], ctx: &mut Context) -> JsResult<JsValue> {
    let Ok(st) = state(ctx) else {
        return Ok(false.into());
    };
    let callback = args.first().and_then(JsValue::as_callable);
    let callback = callback.ok_or_else(|| range_error("no task"))?;
    let delay = args.get(1).and_then(JsValue::as_number).unwrap_or(0.) as u64;
    let id = st.next_id.get();
    let next = id.checked_add(1).filter(|n| *n <= i32::MAX as u32);
    st.next_id
        .set(next.ok_or_else(|| range_error("timer ids exhausted"))?);
    let mut timer = Timer {
        priority: Some(1),
        location: crate::origin::stack_location(ctx),
        callback,
        args: Vec::new(),
        due: st.now.get().saturating_add(delay),
        interval: None,
        nesting: st.nesting.get(),
        scheduled: false,
        seq: st.new_seq(),
    };
    st.schedule_timer(id, &mut timer);
    st.timers.borrow_mut().insert(id, timer);
    Ok(true.into())
}

fn clear_timer(args: &[JsValue], ctx: &mut Context) -> JsResult<JsValue> {
    let st = state(ctx)?;
    let Some(v) = args.first() else {
        return Ok(JsValue::undefined());
    };
    let id = v.to_i32(ctx)?;
    if let Ok(id) = u32::try_from(id)
        && !st
            .timers
            .borrow()
            .get(&id)
            .is_some_and(|t| t.priority.is_some())
        && let Some(t) = st.timers.borrow_mut().remove(&id)
        && t.scheduled
    {
        st.schedule.borrow_mut().remove(&(t.due, t.seq, id));
    }
    Ok(JsValue::undefined())
}

/// Resolution of `performance.now()` and `performance.timeOrigin`, in microseconds. Coarse
/// timers are a defence against cross-site timing attacks (see `docs/SECURITY_MODEL.md`).
pub const PERFORMANCE_RESOLUTION_US: u64 = 100;

/// Rounds a time in microseconds down to [`PERFORMANCE_RESOLUTION_US`] and returns milliseconds.
fn coarse_ms(us: u64) -> f64 {
    (us / PERFORMANCE_RESOLUTION_US) as f64 * (PERFORMANCE_RESOLUTION_US as f64 / 1000.0)
}

/// The clock that scripts read: the host's, and between two times the host sets, the real one in
/// whole milliseconds. `Date.now()` tells a script as much.
#[derive(Debug, Default)]
pub(crate) struct PageClock {
    /// What the host set last, in microseconds.
    set: Cell<u64>,
    /// The real time of the clock's zero, if it follows the real time.
    zero: Cell<Option<Instant>>,
    /// The latest time a script was told; it is told no earlier one.
    told: Cell<u64>,
    /// Whether the time before the host's clock started has been told, which fixes its zero.
    read: Cell<bool>,
}

impl PageClock {
    /// The clock of this context, or one that stands still without an event loop.
    pub(crate) fn of(ctx: &Context) -> Rc<Self> {
        ctx.get_data::<LoopHandle>()
            .map(|h| h.0.clock.clone())
            .unwrap_or_default()
    }

    /// The time in milliseconds, for something that a script may be told of later.
    pub(crate) fn stamp(&self) -> f64 {
        coarse_ms(self.now())
    }

    fn now(&self) -> u64 {
        let real = self.zero.get().map_or(0, |zero| {
            u64::try_from(zero.elapsed().as_millis()).unwrap_or(u64::MAX / 1000) * 1000
        });
        real.max(self.set.get()).max(self.told.get())
    }

    /// The time in milliseconds, for a script.
    fn tell(&self) -> f64 {
        self.note_read();
        let now = self.now();
        self.told.set(now);
        coarse_ms(now)
    }

    /// A script is told a time of this clock that was taken before.
    pub(crate) fn note_read(&self) {
        self.read.set(true);
    }
}

/// The time for a record the host makes. Before the host's clock starts it is 0, unless a script
/// has seen another time already.
pub(crate) fn clock_ms(ctx: &Context) -> f64 {
    state(ctx).map_or(0., |s| match s.clock.read.get() || s.started.get() {
        true => s.clock.stamp(),
        false => 0.,
    })
}

/// The time that the host set last, which is that of the frame.
pub(crate) fn frame_ms(ctx: &Context) -> f64 {
    state(ctx).map_or(0., |s| coarse_ms(s.clock.set.get()))
}

fn performance_now(_: &JsValue, _: &[JsValue], ctx: &mut Context) -> JsResult<JsValue> {
    Ok(state(ctx)?.clock.tell().into())
}

fn performance_time_origin(_: &JsValue, _: &[JsValue], ctx: &mut Context) -> JsResult<JsValue> {
    let state = state(ctx)?;
    state.clock.note_read();
    Ok(JsValue::from(state.time_origin.get()))
}

fn queue_microtask(args: &[JsValue], ctx: &mut Context) -> JsResult<JsValue> {
    let callback = args.first().and_then(JsValue::as_callable).ok_or_else(|| {
        JsNativeError::typ().with_message("queueMicrotask: the callback is not a function")
    })?;
    // The job runs under the origin of the callback's code (its error is reported with it).
    let registered = crate::origin::registration(ctx);
    ctx.enqueue_job(Job::PromiseJob(PromiseJob::new(move |ctx| {
        let location = crate::origin::resolve(ctx, &callback, registered);
        crate::origin::set_current(ctx, location);
        callback.call(&JsValue::undefined(), &[], ctx)
    })));
    Ok(JsValue::undefined())
}

fn request_animation_frame(args: &[JsValue], ctx: &mut Context) -> JsResult<JsValue> {
    let st = state(ctx)?;
    let callback = args.first().and_then(JsValue::as_callable).ok_or_else(|| {
        JsNativeError::typ().with_message("requestAnimationFrame: the callback is not a function")
    })?;
    if st.raf.borrow().len() + st.raf_running.borrow().len() >= st.limits.max_animation_callbacks {
        return Err(range_error("too many animation frame callbacks"));
    }
    let id = st.next_raf_id.get();
    let Some(next) = id.checked_add(1).filter(|n| *n <= i32::MAX as u32) else {
        return Err(range_error("animation frame ids exhausted"));
    };
    st.next_raf_id.set(next);
    st.raf
        .borrow_mut()
        .push((id, callback, crate::origin::registration(ctx)));
    Ok(JsValue::from(id))
}

fn cancel_animation_frame(args: &[JsValue], ctx: &mut Context) -> JsResult<JsValue> {
    let st = state(ctx)?;
    let Some(v) = args.first() else {
        return Ok(JsValue::undefined());
    };
    let id = v.to_i32(ctx)?;
    if let Ok(id) = u32::try_from(id) {
        st.raf.borrow_mut().retain(|(i, ..)| *i != id);
        st.raf_running.borrow_mut().retain(|(i, ..)| *i != id);
    }
    Ok(JsValue::undefined())
}

/// `take` of the trampoline: hands the pending callback to script, once.
fn take_pending(_: &JsValue, _: &[JsValue], ctx: &mut Context) -> JsResult<JsValue> {
    let st = state(ctx)?;
    let Some(p) = st.pending.borrow_mut().take() else {
        return Ok(JsValue::undefined());
    };
    let args = JsArray::from_iter(p.args, ctx);
    Ok(ObjectInitializer::new(ctx)
        .property(js_string!("f"), p.callback, Attribute::all())
        .property(js_string!("a"), args, Attribute::all())
        .property(js_string!("t"), p.this, Attribute::all())
        .build()
        .into())
}

/// Private User Timing entry point for a detached PerformanceMark.
/// Never publish it as a property of performance.
pub(crate) struct DetachedMark(pub(crate) JsValue);

/// Defines the timer globals and the trampoline global on `ctx`.
fn install(ctx: &mut Context, state: Rc<LoopState>) -> JsResult<()> {
    ctx.insert_data(LoopHandle(state));
    type Native = fn(&JsValue, &[JsValue], &mut Context) -> JsResult<JsValue>;
    let fns: [(_, usize, Native); 7] = [
        (js_string!("setTimeout"), 2, |_, a, c| {
            set_timer(a, c, false)
        }),
        (js_string!("setInterval"), 2, |_, a, c| {
            set_timer(a, c, true)
        }),
        (js_string!("clearTimeout"), 1, |_, a, c| clear_timer(a, c)),
        (js_string!("clearInterval"), 1, |_, a, c| clear_timer(a, c)),
        (js_string!("queueMicrotask"), 1, |_, a, c| {
            queue_microtask(a, c)
        }),
        (js_string!("requestAnimationFrame"), 1, |_, a, c| {
            request_animation_frame(a, c)
        }),
        (js_string!("cancelAnimationFrame"), 1, |_, a, c| {
            cancel_animation_frame(a, c)
        }),
    ];
    for (name, len, f) in fns {
        ctx.register_global_builtin_callable(name, len, NativeFunction::from_fn_ptr(f))?;
    }
    let origin = NativeFunction::from_fn_ptr(performance_time_origin).to_js_function(ctx.realm());
    // The interface; the chain to `EventTarget` is made when a document is attached.
    let mut interface = ConstructorBuilder::new(
        ctx,
        NativeFunction::from_fn_ptr(|_, _, _| {
            Err(JsNativeError::typ()
                .with_message("Illegal constructor")
                .into())
        }),
    );
    interface.name("Performance").length(0);
    let now =
        NativeFunction::from_fn_ptr(performance_now).to_js_function(interface.context().realm());
    interface
        .property(js_string!("now"), now, Attribute::all())
        .accessor(
            js_string!("timeOrigin"),
            Some(origin),
            None,
            Attribute::CONFIGURABLE | Attribute::ENUMERABLE,
        );
    let interface = interface.build();
    ctx.register_global_property(
        js_string!("Performance"),
        interface.constructor(),
        Attribute::WRITABLE | Attribute::NON_ENUMERABLE | Attribute::CONFIGURABLE,
    )?;
    let performance = crate::dom::performance_object(ctx, interface.prototype());
    ctx.register_global_property(
        js_string!("performance"),
        performance,
        Attribute::WRITABLE | Attribute::NON_ENUMERABLE | Attribute::CONFIGURABLE,
    )?;
    let detached_mark = Script::parse(
        Source::from_bytes(include_str!("user_timing.js")),
        None,
        ctx,
    )?
    .evaluate(ctx)?;
    let phase =
        NativeFunction::from_fn_ptr(crate::dom::navigation_phase).to_js_function(ctx.realm());
    let performance = ctx.global_object().get(js_string!("performance"), ctx)?;
    let detached_mark = detached_mark
        .as_callable()
        .ok_or_else(|| JsNativeError::typ().with_message("user timing"))?
        .call(&JsValue::undefined(), &[performance, phase.into()], ctx)?;
    ctx.insert_data(DetachedMark(detached_mark));
    // `f()` is a bytecode call: the callback runs inside the budgeted evaluation of the
    // script that calls the trampoline, not on Boa's synchronous native path.
    let maker = Script::parse(
        Source::from_bytes(include_str!("trampoline.js").as_bytes()),
        None,
        ctx,
    )?
    .evaluate(ctx)?;
    let take = NativeFunction::from_fn_ptr(take_pending).to_js_function(ctx.realm());
    let maker = maker
        .as_callable()
        .ok_or_else(|| JsNativeError::typ().with_message("trampoline maker"))?;
    let reflect = ctx.global_object().get(js_string!("Reflect"), ctx)?;
    let reflect = reflect.as_object();
    let apply = reflect.ok_or_else(|| JsNativeError::typ().with_message("Reflect"))?;
    let apply = apply.get(js_string!("apply"), ctx)?;
    let trampoline = maker.call(&JsValue::undefined(), &[take.into(), apply], ctx)?;
    ctx.register_global_property(
        js_string!(TRAMPOLINE),
        trampoline,
        Attribute::NON_ENUMERABLE,
    )?;
    Ok(())
}

/// Global name of the trampoline. Page script can call it, but it does nothing unless the loop
/// has just armed it.
const TRAMPOLINE: &str = "__lodeRunTimer";

// ---- the loop ----

enum Task {
    Script(String),
    Timer(u32),
}

/// A [`JsContext`] with a task queue, a bounded microtask queue and timers. See the module
/// documentation.
pub type EventLoop = Loop<'static>;

/// An [`EventLoop`], or one that is being set up (see [`EventLoop::new_within`]).
pub struct Loop<'c> {
    js: JsCtx<'c>,
    state: Rc<LoopState>,
    micro: Rc<Microtasks>,
    tasks: VecDeque<Task>,
    /// Messages of unhandled rejections the host has not taken yet.
    unhandled: Vec<String>,
    alive: std::sync::Arc<()>,
}

/// Whether a loop is still there. Its realm can stay for as long as something of the agent has
/// an object of it.
#[derive(Clone, Debug)]
pub(crate) struct Alive(std::sync::Weak<()>);

impl Alive {
    pub(crate) fn of(ctx: &Context) -> Option<Self> {
        ctx.get_data::<Self>().map(|a| (*a).clone())
    }

    pub(crate) fn get(&self) -> bool {
        self.0.strong_count() > 0
    }
}

impl std::fmt::Debug for Loop<'_> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("EventLoop")
            .field("now", &self.state.now.get())
            .field("tasks", &self.tasks.len())
            .field("timers", &self.state.timers.borrow().len())
            .field("poisoned", &self.js.is_poisoned())
            .finish_non_exhaustive()
    }
}

impl EventLoop {
    /// A loop with a fresh context. The clock starts at 0.
    pub fn new(limits: Limits, loop_limits: LoopLimits) -> Self {
        let micro = Rc::new(Microtasks::new(&loop_limits));
        let js = JsContext::with_microtasks(limits, micro.clone());
        Self::over(js, micro, Rc::default(), loop_limits)
    }

    /// A loop for another document of `agent`. It has the agent's engine, so that it can be set
    /// up, until [`JsContext::rest`]. `None` while another context has it.
    pub fn new_in(agent: &crate::Agent, limits: Limits, loop_limits: LoopLimits) -> Option<Self> {
        let js = JsContext::of_agent(limits, agent)?;
        let shared = &agent.0;
        Some(Self::over(
            js,
            shared.micro.clone(),
            shared.location.clone(),
            loop_limits,
        ))
    }

    /// A loop for another document of `agent` while a script of one runs, whose entry is
    /// `entry`. `set_up` gives it what it needs and says whether that worked. The loop is at
    /// rest then, like the others of the agent.
    pub fn new_within(
        entry: &mut Entry<'_>,
        agent: &crate::Agent,
        limits: Limits,
        loop_limits: LoopLimits,
        set_up: impl FnOnce(&mut Loop<'_>) -> bool,
    ) -> Option<Self> {
        let shared = &agent.0;
        let parts = Parts::new(limits, shared.micro.clone());
        let realm = entry.0.create_realm(parts.builder()).ok()?;
        entry.0.in_realm(&realm, |ctx| {
            let js = JsCtx::of_parts(ctx.reborrow(), parts, Some(agent));
            let (micro, location) = (shared.micro.clone(), shared.location.clone());
            let mut el = Loop::over(js, micro, location, loop_limits);
            if !set_up(&mut el) {
                return None;
            }
            Some(Loop {
                js: el.js.at_rest()?,
                state: el.state,
                micro: el.micro,
                tasks: el.tasks,
                unhandled: el.unhandled,
                alive: el.alive,
            })
        })?
    }
}

impl<'c> Loop<'c> {
    fn over(
        mut js: JsCtx<'c>,
        micro: Rc<Microtasks>,
        location: Rc<RefCell<Option<ScriptLocation>>>,
        loop_limits: LoopLimits,
    ) -> Self {
        let state = Rc::new(LoopState {
            limits: loop_limits,
            now: Cell::new(0),
            clock: Rc::default(),
            started: Cell::new(true),
            time_origin: Cell::new(0.0),
            location,
            raf: RefCell::new(Vec::new()),
            raf_running: RefCell::new(VecDeque::new()),
            next_raf_id: Cell::new(1),
            hidden: Cell::new(false),
            nesting: Cell::new(0),
            timers: RefCell::new(HashMap::new()),
            schedule: RefCell::new(BTreeSet::new()),
            next_id: Cell::new(1),
            next_seq: Cell::new(0),
            pending: RefCell::new(None),
        });
        install(&mut js.ctx, state.clone()).expect("defining the timer globals on a fresh realm");
        js.ctx.insert_data(CurrentLocation(state.location.clone()));
        js.ctx.insert_data(Clock(micro.clone()));
        let alive = std::sync::Arc::new(());
        js.ctx.insert_data(Alive(std::sync::Arc::downgrade(&alive)));
        Self {
            js,
            state,
            micro,
            tasks: VecDeque::new(),
            unhandled: Vec::new(),
            alive,
        }
    }

    /// The context, for `eval` of trusted setup code, `attach_document` and `collect_garbage`.
    /// Anything evaluated here runs outside the task queue (its microtasks drain at its end).
    pub fn js_mut(&mut self) -> &mut JsCtx<'c> {
        &mut self.js
    }

    /// The context, read-only.
    pub fn js(&self) -> &JsCtx<'c> {
        &self.js
    }

    /// Whether a deadline or a microtask cap poisoned the context. The loop is finished then.
    pub fn is_poisoned(&self) -> bool {
        self.js.is_poisoned()
    }

    /// The loop's clock, in milliseconds.
    pub fn now(&self) -> u64 {
        self.state.now.get()
    }

    /// Moves the clock to `ms`. A value in the past is ignored (the clock is monotonic).
    pub fn set_time(&mut self, ms: u64) {
        self.set_time_micros(ms.saturating_mul(1000));
    }

    /// Moves the clock to `us` microseconds (never backwards). Timers see it in whole
    /// milliseconds; `performance.now()` sees it rounded down to
    /// [`PERFORMANCE_RESOLUTION_US`].
    pub fn set_time_micros(&mut self, us: u64) {
        if us > self.state.clock.set.get() {
            self.state.clock.set.set(us);
            self.state.now.set(us / 1000);
        }
    }

    /// Lets scripts see the real time since `zero` where it is ahead of the time that the host
    /// set. Timers are due against the time that the host set all the same.
    pub fn follow_time(&mut self, zero: Instant) {
        self.state.clock.zero.set(Some(zero));
    }

    /// [`Self::follow_time`] from now on, before the host's own clock starts.
    pub fn follow_time_early(&mut self) {
        self.follow_time(Instant::now());
        self.state.started.set(false);
    }

    /// [`Self::follow_time_early`] from `zero`, an earlier instant that stays the zero of the
    /// clock: that at which a navigation started.
    pub fn follow_time_from(&mut self, zero: Instant) {
        self.follow_time(zero);
        self.state.started.set(false);
        self.state.clock.note_read();
    }

    /// Starts the clock of a host whose first time is `now`, and returns its zero: `now`, or an
    /// earlier instant if a script has read the time since [`Self::follow_time_early`]. The
    /// timers that were set before it wait from `now`.
    pub fn start_clock(&mut self, now: Instant) -> Instant {
        let early = self.state.clock.zero.get().filter(|zero| {
            self.state.clock.read.get() && !self.state.started.get() && *zero <= now
        });
        let zero = early.unwrap_or(now);
        self.state.started.set(true);
        self.follow_time(zero);
        let before = now.saturating_duration_since(zero).as_millis();
        let before = u64::try_from(before).unwrap_or(u64::MAX);
        if before > 0 {
            self.state.reschedule(|due| due.saturating_add(before));
        }
        zero
    }

    /// Sets `performance.timeOrigin`: the wall-clock time of the clock's zero, in milliseconds
    /// since the Unix epoch. It is rounded down to [`PERFORMANCE_RESOLUTION_US`]; a value that
    /// is not finite is ignored. The loop never reads the wall clock itself.
    pub fn set_time_origin(&mut self, unix_ms: f64) {
        if unix_ms.is_finite() {
            let step = PERFORMANCE_RESOLUTION_US as f64 / 1000.0;
            self.state.time_origin.set((unix_ms / step).floor() * step);
        }
    }

    /// Takes the messages of the promises that were rejected without a handler by the tasks run
    /// since the last call (a handler added in the same task, microtasks included, suppresses
    /// the report). Each message is the rejection reason as an error message, without a prefix.
    /// At most 128 are kept; more are dropped.
    pub fn take_unhandled_rejections(&mut self) -> Vec<String> {
        std::mem::take(&mut self.unhandled)
    }

    /// Called at the end of every task, after its microtask checkpoint.
    fn end_of_task(&mut self) {
        self.state.nesting.set(0);
        self.js.sweep_wrappers();
        for m in self.js.take_unhandled_rejections() {
            if self.unhandled.len() < MAX_TRACKED_REJECTIONS {
                self.unhandled.push(m);
            }
        }
    }

    /// Queues a script as a task.
    pub fn queue_script(&mut self, source: impl Into<String>) -> Result<(), QueueError> {
        if self.js.is_poisoned() {
            return Err(QueueError::Poisoned);
        }
        if self.tasks.len() >= self.state.limits.max_tasks {
            return Err(QueueError::Full);
        }
        self.tasks.push_back(Task::Script(source.into()));
        Ok(())
    }

    /// Runs `source` as a script **now**, outside the task queue, and returns its report. For a
    /// host that runs a script at a moment the HTML Standard fixes (a parser-inserted script runs
    /// when the parser reaches its end tag): no queued task and no due timer runs first or after
    /// it (timers stay where they are until [`EventLoop::run_next_task`] promotes them), and the
    /// microtask checkpoint, the wrapper sweep and the limits are those of a task. The clock does
    /// not move: a timer set with a delay of 0 is due at the current time and runs at the next
    /// `run_next_task`. Errors with [`QueueError::Poisoned`] if the context is poisoned.
    pub fn run_script_now(&mut self, source: &str) -> Result<TaskReport, QueueError> {
        self.run_script_at(source, 1, 1)
    }

    fn run_script_at(
        &mut self,
        source: &str,
        line: u32,
        column: u32,
    ) -> Result<TaskReport, QueueError> {
        if self.js.is_poisoned() {
            return Err(QueueError::Poisoned);
        }
        self.state.nesting.set(0);
        let result = self.js.eval_at(source, line, column);
        let result = self.handle_exception(result);
        self.end_of_task();
        Ok(TaskReport {
            source: TaskSource::Script,
            result,
        })
    }

    /// Set the source of error reports for a host task and the timers and
    /// animation callbacks it registers, including the loader's muted flag.
    pub fn with_script_location<T>(
        &mut self,
        filename: &str,
        muted: bool,
        task: impl FnOnce(&mut Self) -> T,
    ) -> T {
        let old = self.state.location.replace(Some(ScriptLocation {
            filename: Rc::from(filename),
            muted,
        }));
        let result = task(self);
        self.state.location.replace(old);
        result
    }

    fn handle_exception(&mut self, result: Result<Value, JsError>) -> Result<Value, JsError> {
        let Err(ref error) = result else {
            return result;
        };
        if !matches!(error, JsError::Syntax(_) | JsError::Thrown(_)) {
            return result;
        }
        let Some(location) = self.state.location.borrow().clone() else {
            return result;
        };
        // An error from the microtask checkpoint is reported under the location of the job
        // that threw: a `queueMicrotask` or observer callback runs under the origin of its code
        // (see `crate::origin`). Other checkpoint errors (custom element reactions) may belong
        // to any script, not the task's: muted for the page, the full message for the host
        // unless the task itself is muted.
        let location = if self.js.checkpoint_error() {
            let job = self.js.take_checkpoint_job();
            let job_location = job.as_ref().and_then(|j| j.location.clone());
            self.js.last_throw = match &job_location {
                Some(l) if !l.muted => job.and_then(|j| j.value),
                _ => None,
            };
            match job_location {
                Some(l) => Some(l),
                None if location.muted => Some(location),
                None => None,
            }
        } else {
            Some(location)
        };
        let page_muted = location.as_ref().is_none_or(|l| l.muted);
        let filename = location
            .as_ref()
            .map(|l| l.filename.clone())
            .unwrap_or_default();
        if !self.js.report_exception(error, &filename, page_muted)? {
            return Ok(Value::Undefined);
        }
        if location.as_ref().is_some_and(|l| l.muted) {
            return Err(JsError::Thrown("Script error.".into()));
        }
        result
    }

    /// Evaluate a classic element with document.currentScript set until
    /// the script returns or throws, before the microtask checkpoint.
    pub fn run_script_element_now(
        &mut self,
        source: &str,
        id: lode_dom::NodeId,
    ) -> Result<TaskReport, QueueError> {
        if self.js.is_poisoned() {
            return Err(QueueError::Poisoned);
        }
        self.run_script_element_at(source, id, 1, 1)
    }

    /// [`EventLoop::run_script_element_now`] for a script whose text starts at `line` and
    /// `column` of the document (see [`JsContext::eval_at`](crate::JsContext::eval_at)): the
    /// parser's inline scripts.
    pub fn run_script_element_at(
        &mut self,
        source: &str,
        id: lode_dom::NodeId,
        line: u32,
        column: u32,
    ) -> Result<TaskReport, QueueError> {
        if self.js.is_poisoned() {
            return Err(QueueError::Poisoned);
        }
        self.js.set_current_script(Some(id));
        self.run_script_at(source, line, column)
    }

    /// Run pending microtasks at the parser's script end tag, before the
    /// script is prepared. No timer, import or other queued task runs here.
    pub fn parser_checkpoint(&mut self) -> Result<TaskReport, QueueError> {
        if self.js.is_poisoned() {
            return Err(QueueError::Poisoned);
        }
        self.state.nesting.set(0);
        self.js.last_throw = None;
        self.js.checkpoint_error = false;
        self.js.checkpoint_job = None;
        self.js.set_current_script(None);
        let deadline = self.js.limits.deadline.map(|d| Instant::now() + d);
        let drained = self.js.drain_jobs(deadline);
        self.js.mark_checkpoint_error(&drained);
        self.js.abort_dispatches();
        let result = self.handle_exception(drained.map(|()| Value::Undefined));
        self.end_of_task();
        Ok(TaskReport {
            source: TaskSource::Script,
            result,
        })
    }

    /// Enable on-demand module imports without allowing I/O in the engine.
    pub fn enable_imports(&mut self, host: crate::modules::ImportHost) {
        self.js.modules.set_host(host);
    }

    /// Deliver only the native jobs whose module fetch has settled.
    pub fn resume_imports(&mut self) -> Result<TaskReport, QueueError> {
        if self.js.is_poisoned() {
            return Err(QueueError::Poisoned);
        }
        let modules = self.js.modules.clone();
        modules.resume(&mut self.js.ctx);
        self.state.nesting.set(0);
        let deadline = self.js.limits.deadline.map(|d| Instant::now() + d);
        let result = self.js.drain_jobs(deadline).map(|()| Value::Undefined);
        let result = self.handle_exception(result);
        self.end_of_task();
        Ok(TaskReport {
            source: TaskSource::Script,
            result,
        })
    }

    /// Evaluates the module graph whose root source was added under `key` **now**, like
    /// [`EventLoop::run_script_now`] (`document.currentScript` is null for a module). See
    /// [`JsContext::eval_module`](crate::JsContext::eval_module).
    pub fn run_module_now(&mut self, key: &str, meta_url: &str) -> Result<TaskReport, QueueError> {
        self.run_module_at(key, meta_url, 1, 1)
    }

    /// [`EventLoop::run_module_now`] for an inline module script whose text starts at `line`
    /// and `column` of the document (see
    /// [`JsContext::eval_module_at`](crate::JsContext::eval_module_at)): the parser's inline
    /// modules.
    pub fn run_module_at(
        &mut self,
        key: &str,
        meta_url: &str,
        line: u32,
        column: u32,
    ) -> Result<TaskReport, QueueError> {
        if self.js.is_poisoned() {
            return Err(QueueError::Poisoned);
        }
        self.state.nesting.set(0);
        let result = self
            .js
            .eval_module_at(key, meta_url, line, column)
            .map(|()| Value::Undefined);
        let result = self.handle_exception(result);
        self.end_of_task();
        Ok(TaskReport {
            source: TaskSource::Script,
            result,
        })
    }

    /// [`Self::run_module_now`] for a worker's script: its `error` event carries what was
    /// thrown, and `failed` hears of a top-level `await` that rejects later.
    pub(crate) fn run_worker_module(
        &mut self,
        key: &str,
        meta_url: &str,
        failed: boa_engine::NativeFunction,
    ) -> Result<TaskReport, QueueError> {
        if self.js.is_poisoned() {
            return Err(QueueError::Poisoned);
        }
        self.state.nesting.set(0);
        let result = self.js.evaluate_worker_module(key, meta_url, failed);
        let result = self.handle_exception(result);
        self.end_of_task();
        Ok(TaskReport {
            source: TaskSource::Script,
            result,
        })
    }

    /// Reports `reason` as an exception that nothing caught.
    pub(crate) fn report_rejection(&mut self, reason: JsValue) -> TaskReport {
        self.state.nesting.set(0);
        let result = Err(self.js.thrown(reason));
        let result = self.handle_exception(result);
        self.end_of_task();
        TaskReport {
            source: TaskSource::Script,
            result,
        }
    }

    /// Tasks waiting (due timers are counted once they were moved into the queue).
    pub fn queued_tasks(&self) -> usize {
        self.tasks.len()
    }

    /// Promise jobs waiting. Zero between tasks.
    pub fn queued_microtasks(&self) -> usize {
        self.micro.len()
    }

    /// Timers that were set and neither fired (timeouts) nor cleared.
    pub fn timer_count(&self) -> usize {
        self.state.timers.borrow().len()
    }

    /// Throttle future and already scheduled timers while the view is hidden.
    pub fn configure_view(&mut self, hidden: bool, touches: u8) {
        self.js.configure_view(hidden, touches);
        if !self.state.hidden.replace(hidden) && hidden {
            let floor = self.state.now.get().saturating_add(1000);
            self.state.reschedule(|due| due.max(floor));
        }
    }

    /// The earliest time a scheduled timer is due.
    pub fn next_timer_due(&self) -> Option<u64> {
        self.state.schedule.borrow().first().map(|&(due, _, _)| due)
    }

    /// Appends the timers that are due at the current time to the task queue, earliest first.
    fn promote_due_timers(&mut self) {
        let now = self.state.now.get();
        loop {
            let first = self.state.schedule.borrow().first().copied();
            let Some((due, seq, id)) = first else { break };
            if due > now {
                break;
            }
            self.state.schedule.borrow_mut().remove(&(due, seq, id));
            if let Some(t) = self.state.timers.borrow_mut().get_mut(&id) {
                t.scheduled = false;
            }
            // Bounded: at most `max_timers` timers exist, so the queue holds at most
            // `max_tasks + max_timers` entries.
            self.tasks.push_back(Task::Timer(id));
        }
    }

    /// A busy task queue must still leave a turn for a due rendering update.
    pub fn has_scheduler_work(&self) -> bool {
        self.state
            .timers
            .borrow()
            .values()
            .any(|t| t.priority.is_some())
    }
    fn pop_next(&mut self) -> Option<Task> {
        // Keep script and ordinary timer slots in place. Among runnable
        // scheduler jobs choose the first task of the highest priority.
        let timers = self.state.timers.borrow();
        let rank = |task: &Task| match task {
            Task::Timer(id) => timers.get(id).and_then(|t| t.priority),
            _ => None,
        };
        let first = self.tasks.front()?;
        if rank(first).is_none() {
            return self.tasks.pop_front();
        }
        let i = self
            .tasks
            .iter()
            .enumerate()
            .filter_map(|(i, t)| rank(t).map(|p| (i, p)))
            .min_by_key(|&(_, p)| p)?
            .0;
        self.tasks.remove(i)
    }

    /// Runs the next task, if any, and returns its report. Due timers are queued behind the tasks
    /// that are already waiting. `None` when nothing is due (or the context is poisoned). The
    /// microtask checkpoint has run when this returns.
    pub fn run_next_task(&mut self) -> Option<TaskReport> {
        if self.js.is_poisoned() {
            return None;
        }
        self.promote_due_timers();
        let report = loop {
            let task = self.pop_next()?;
            match task {
                Task::Script(src) => {
                    self.state.nesting.set(0);
                    break TaskReport {
                        source: TaskSource::Script,
                        result: self.js.eval(&src),
                    };
                }
                Task::Timer(id) => {
                    if let Some(r) = self.run_timer(id) {
                        break r;
                    }
                }
            }
        };
        self.end_of_task();
        Some(report)
    }

    /// Whether `requestAnimationFrame` callbacks wait for a frame (or for the rest of one that a
    /// budget cut short).
    pub fn has_animation_callbacks(&self) -> bool {
        !self.state.raf.borrow().is_empty() || !self.state.raf_running.borrow().is_empty()
    }

    /// Runs one animation frame: every `requestAnimationFrame` callback queued before the call,
    /// in order, each as a task (own checkpoint, own limits) with `timestamp`
    /// (`performance.now()` at the start of the frame) as its argument. Callbacks queued by
    /// these callbacks wait for the next frame; one cancelled before its turn does not run.
    /// Stops early when the context is poisoned. The host decides when a frame happens (see
    /// `lodestone`'s `View::pump`): there is no pacing here.
    pub fn run_animation_frame(&mut self) -> Vec<TaskReport> {
        self.run_animation_frame_within(None)
    }

    /// [`EventLoop::run_animation_frame`] with a time budget: once `budget` of wall-clock time has
    /// passed (checked before every callback but the first), the callbacks that have not run stay
    /// queued, ahead of the ones queued later, and the next frame runs them first (they get that
    /// frame's timestamp). A cut-short frame is the host's way to bound a page that queues many
    /// slow callbacks.
    pub fn run_animation_frame_within(
        &mut self,
        budget: Option<std::time::Duration>,
    ) -> Vec<TaskReport> {
        let mut out = Vec::new();
        if self.js.is_poisoned() {
            return out;
        }
        let start = Instant::now();
        let timestamp = coarse_ms(self.state.clock.set.get());
        {
            // Callbacks left over from a cut-short frame run first.
            let batch = std::mem::take(&mut *self.state.raf.borrow_mut());
            self.state.raf_running.borrow_mut().extend(batch);
        }
        loop {
            if self.js.is_poisoned() {
                self.state.raf_running.borrow_mut().clear();
                break;
            }
            if !out.is_empty() && budget.is_some_and(|b| start.elapsed() >= b) {
                break;
            }
            let next = self.state.raf_running.borrow_mut().pop_front();
            let Some((id, callback, location)) = next else {
                break;
            };
            self.state.nesting.set(0);
            let location = crate::origin::resolve(&mut self.js.ctx, &callback, location);
            let result = self.call_via_trampoline(
                callback,
                JsValue::undefined(),
                vec![JsValue::from(timestamp)],
                location,
            );
            self.end_of_task();
            out.push(TaskReport {
                source: TaskSource::AnimationFrame { id },
                result,
            });
        }
        out
    }

    /// Calls `callback` with `this` and `args` through the trampoline, inside a budgeted evaluation.
    fn call_via_trampoline(
        &mut self,
        callback: JsObject,
        this: JsValue,
        args: Vec<JsValue>,
        location: Option<ScriptLocation>,
    ) -> Result<Value, JsError> {
        let old = self.state.location.replace(location);
        *self.state.pending.borrow_mut() = Some(Pending {
            callback,
            this,
            args,
        });
        let result = self
            .js
            .eval(&format!("{TRAMPOLINE}()"))
            .map(|_| Value::Undefined);
        *self.state.pending.borrow_mut() = None;
        let result = self.handle_exception(result);
        self.state.location.replace(old);
        result
    }

    /// Runs the callback of timer `id`; `None` if it was cleared after it became due.
    fn run_timer(&mut self, id: u32) -> Option<TaskReport> {
        let st = self.state.clone();
        let (callback, args, nesting, repeating, location, internal) = {
            let mut timers = st.timers.borrow_mut();
            let t = timers.get_mut(&id)?;
            let pending = (
                t.callback.clone(),
                t.args.clone(),
                t.nesting,
                t.interval,
                t.location.clone(),
                t.priority.is_some(),
            );
            if t.interval.is_none() {
                timers.remove(&id);
            }
            pending
        };
        let fired_at = st.now.get();
        st.nesting.set(nesting);
        // A page timer runs under the origin of its callback's code; the host's private
        // scheduler keeps the location it was given.
        let location = if internal {
            location
        } else {
            crate::origin::resolve(&mut self.js.ctx, &callback, location)
        };
        // HTML, "timer initialization steps": the callback's `this` is the global's proxy.
        let this = if internal {
            JsValue::undefined()
        } else {
            crate::dom::windows::names::window(&self.js.ctx).into()
        };
        let result = self.call_via_trampoline(callback, this, args, location);
        if let Some(interval) = repeating {
            // Re-arm unless the callback cleared the timer (or the context is finished).
            let mut timers = st.timers.borrow_mut();
            if let Some(t) = timers.get_mut(&id) {
                t.nesting = nesting + 1;
                let delay = clamp_delay(interval, t.nesting);
                t.due = fired_at.saturating_add(delay.max(if self.state.hidden.get() {
                    1000
                } else {
                    0
                }));
                t.seq = st.new_seq();
                st.schedule_timer(id, t);
            }
        }
        Some(TaskReport {
            source: TaskSource::Timer { id },
            result,
        })
    }

    /// Runs the tasks that are due now into `out`, until `out` holds `max_tasks_per_run` reports.
    fn drain_due(&mut self, out: &mut Vec<TaskReport>) {
        while out.len() < self.state.limits.max_tasks_per_run {
            match self.run_next_task() {
                Some(r) => out.push(r),
                None => break,
            }
        }
    }

    /// Runs tasks until none is due at the current time, at most [`LoopLimits::max_tasks_per_run`]
    /// of them. Returns their reports.
    pub fn run_until_idle(&mut self) -> Vec<TaskReport> {
        let mut out = Vec::new();
        self.drain_due(&mut out);
        out
    }

    /// Advances the clock to `ms` timer by timer, running every task that becomes due on the way
    /// (so a timer set by a callback fires in the same call if it is due by `ms`), and leaves the
    /// clock at `ms`. Stops early, with the clock where it is, after
    /// [`LoopLimits::max_tasks_per_run`] tasks or when the context is poisoned.
    pub fn run_until(&mut self, ms: u64) -> Vec<TaskReport> {
        let mut out = Vec::new();
        self.drain_due(&mut out);
        while out.len() < self.state.limits.max_tasks_per_run && !self.js.is_poisoned() {
            match self.next_timer_due() {
                Some(due) if due <= ms => {
                    self.set_time(due);
                    self.drain_due(&mut out);
                }
                _ => {
                    self.set_time(ms);
                    break;
                }
            }
        }
        out
    }
}
