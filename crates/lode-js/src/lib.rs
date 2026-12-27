//! A bounded JavaScript context on Lodestone's own engine (D21), reached through its copy of
//! Boa's API (`boa_engine`, in `third_party/javascript-lodestone/lodestone/boa`).
//!
//! This crate is the **evaluation gate plus groundwork** for script support. `lodestone` uses it
//! behind its opt-in `EngineConfig::scripting` flag (decision D16: inline classic scripts, a
//! leased document, `console`); `lode-shell` only through that flag. Measurements and the verdict
//! of the gate are in `docs/design/JS_GATE.md`. On top of the gate:
//!
//! - [`event_loop`]: an [`EventLoop`] with a task queue, a bounded microtask queue and timers on a
//!   caller-supplied clock;
//! - [`dom`]: wrappers over a `lode_dom::Document` (identity map, pins), attached with
//!   [`JsContext::attach_document`].
//!
//! # Runaway scripts
//!
//! [`JsContext::eval`] stops a script when any of these trips, and returns an error:
//!
//! | Limit | Stops | Does not stop |
//! |---|---|---|
//! | [`Limits::max_source_bytes`] | oversized source, before parsing | |
//! | [`Limits::max_nesting`], [`Limits::max_operator_run`] | source that nests brackets or prefix operators too deeply, checked lexically before parsing | other recursive constructs (`a?b:a?b:...`): the parser throws a `SyntaxError` for those |
//! | [`Limits::loop_iteration_limit`] | `while(true){}`, `for(;;){}` and every other bytecode loop, counted for all loops and calls together in steps of 1,000 | |
//! | [`Limits::recursion_limit`], [`Limits::native_recursion_limit`], [`Limits::stack_size_limit`] | nothing: the engine keeps them but has bounds of its own, and throws a `RangeError` that a page can catch | |
//! | [`Limits::deadline`] | any script, long native calls (`sort`, `fill`, regular expressions) included; no `catch` or `finally` sees it | |
//!
//! **Not stopped:** memory. A string stops at 2^29 - 1 units with a `RangeError`, but the engine's
//! heap cap is not set, so a script can take what it can allocate within its deadline. An
//! address-space limit or a sandboxed process is the only guard.
//!
//! After an [`JsError::DeadlineExceeded`] the context is **poisoned**: the script stopped anywhere,
//! so every later call returns [`JsError::Poisoned`] and the caller must drop the context. All
//! other errors leave the context usable.

mod agent;
pub mod console;
pub mod dom;
pub mod event_loop;
pub mod modules;
mod origin;
pub mod prepare;
#[cfg(feature = "test-panic")]
#[doc(hidden)]
pub mod test_panic;

/// The scripts in this crate as build.rs compiled them.
static IMAGES: &[boa_engine::images::Image] = include!(concat!(env!("OUT_DIR"), "/images.rs"));

pub use agent::{Agent, Awake, WeakAgent};
pub use console::ConsoleLevel;
pub use dom::cssom::{Geometry, LayoutError, LayoutHost, LayoutSlot, Pseudo, VisiblePart};
pub use event_loop::{EventLoop, Loop, LoopLimits, QueueError, TaskReport, TaskSource};

use std::path::PathBuf;
use std::rc::Rc;
use std::time::{Duration, Instant};

use boa_engine::builtins::promise::PromiseState;
use boa_engine::context::ContextBuilder;
use boa_engine::error::{EngineError, RuntimeLimitError};
use boa_engine::object::builtins::JsPromise;
use boa_engine::value::JsVariant;
use boa_engine::{Context, JsError as BoaError, JsValue, Script, Source};

/// Resource limits of one [`JsContext`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Limits {
    /// Largest accepted source, in bytes. Checked before parsing. Default 1 MiB.
    pub max_source_bytes: usize,
    /// Deepest bracket nesting accepted, counted lexically (see [`check_nesting`]). Default 1024:
    /// salesforce.com ships a script that nests 237 deep. The engine's parser has a stack guard of
    /// its own, which answers with a `SyntaxError` before the thread's stack ends, so this one only
    /// turns away what no parser would take.
    pub max_nesting: usize,
    /// Longest run of prefix-operator characters (`! ~ + -`, whitespace ignored) accepted.
    /// Default 128.
    pub max_operator_run: usize,
    /// Loop iterations and calls allowed per task, counted roughly. Default: any number, within
    /// the deadline.
    pub loop_iteration_limit: u64,
    /// Nested JS calls allowed. Kept for the API: the engine has a bound of its own.
    pub recursion_limit: usize,
    /// Nested calls from native code into JS. Kept for the API, like the one above.
    pub native_recursion_limit: usize,
    /// VM value-stack size, in values. Kept for the API, like the two above.
    pub stack_size_limit: usize,
    /// Wall-clock budget of one [`JsContext::eval`], or `None`. Default 1 s.
    pub deadline: Option<Duration>,
    /// Not used by the engine, which decides itself how often it checks the deadline.
    pub budget: u32,
}

impl Default for Limits {
    fn default() -> Self {
        Self {
            max_source_bytes: 1 << 20,
            max_nesting: 1024,
            max_operator_run: 128,
            loop_iteration_limit: u64::MAX,
            recursion_limit: 8192,
            native_recursion_limit: 256,
            stack_size_limit: 256 * 1024,
            deadline: Some(Duration::from_secs(1)),
            budget: 256,
        }
    }
}

/// Which runtime limit stopped a script.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum LimitKind {
    LoopIteration,
    Recursion,
    StackSize,
    /// More promise jobs were queued than [`LoopLimits::max_microtasks`] allows (event loop only).
    /// The overflowing job was dropped, so the context is poisoned.
    MicrotaskQueue,
    /// One microtask checkpoint ran more than [`LoopLimits::max_microtasks_per_checkpoint`] jobs
    /// (an endless promise chain; event loop only). The context is poisoned.
    MicrotaskCount,
}

/// Why an evaluation did not produce a value.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum JsError {
    /// The source is larger than [`Limits::max_source_bytes`].
    SourceTooLarge { len: usize, max: usize },
    /// The source nests brackets or prefix operators deeper than the limits allow. Boa's parser
    /// recurses on the native stack and aborts the process on overflow, so this is refused before
    /// parsing.
    TooDeeplyNested,
    /// The source does not parse.
    Syntax(String),
    /// The script threw (or a built-in threw, for example a `RangeError`).
    Thrown(String),
    /// A runtime limit stopped the script. Not catchable from script.
    LimitExceeded(LimitKind),
    /// The wall-clock deadline passed. The context is poisoned afterwards.
    DeadlineExceeded,
    /// An earlier evaluation hit the deadline; drop this context.
    Poisoned,
}

impl std::fmt::Display for JsError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::SourceTooLarge { len, max } => {
                write!(f, "script of {len} bytes exceeds the {max} byte limit")
            }
            Self::TooDeeplyNested => write!(f, "script nests too deeply"),
            Self::Syntax(m) => write!(f, "SyntaxError: {m}"),
            Self::Thrown(m) => write!(f, "{m}"),
            Self::LimitExceeded(k) => write!(f, "runtime limit exceeded: {k:?}"),
            Self::DeadlineExceeded => write!(f, "script deadline exceeded"),
            Self::Poisoned => write!(f, "context poisoned by an earlier deadline"),
        }
    }
}

impl std::error::Error for JsError {}

/// The result of a script, as plain Rust data (no engine handles escape this crate).
#[derive(Clone, Debug, PartialEq)]
#[non_exhaustive]
pub enum Value {
    Undefined,
    Null,
    Bool(bool),
    Number(f64),
    String(String),
    /// Any other value (objects, symbols, bigints), as its `String(value)` form.
    Other(String),
}

/// A Boa context with [`Limits`]. One realm; no host objects until [`JsContext::attach_document`]
/// or an [`EventLoop`] adds some; no I/O.
pub type JsContext = JsCtx<'static>;

/// A [`JsContext`], or one that is being set up while a script of another document of its agent
/// runs ([`EventLoop::new_within`]).
pub struct JsCtx<'c> {
    pub(crate) ctx: Context<'c>,
    limits: Limits,
    poisoned: bool,
    /// The original throw is retained for one evaluation so ErrorEvent.error
    /// preserves identity. It never crosses the realm or the worker boundary.
    last_throw: Option<JsValue>,
    /// The error of the last evaluation came out of the microtask checkpoint (a promise job or
    /// an observer callback), not from the script itself: it is reported under the location of
    /// its job ([`Self::checkpoint_job`]), else as unknown.
    checkpoint_error: bool,
    /// The job whose error [`Self::checkpoint_error`] is, when a promise job or observer callback
    /// threw: its location (that of the code it called) and the thrown value.
    checkpoint_job: Option<event_loop::JobError>,
    /// The bounded promise-job queue, when the context belongs to an [`EventLoop`].
    micro: Option<Rc<event_loop::Microtasks>>,
    /// Whose engine it runs on, when it shares one.
    agent: Option<Agent>,
    /// Promises rejected without a handler (only under an [`EventLoop`]).
    rejections: Option<Rc<event_loop::Rejections>>,
    pub(crate) dom: Option<Rc<dom::Shared>>,
    /// The module loader (see the `modules` module); shared with Boa.
    modules: Rc<modules::WebModuleLoader>,
    /// The calls the host makes over and over, such as the one that runs a due timer, by their
    /// text and path. The one made last is at the back.
    calls: Vec<HostCall>,
}

/// A script that only calls one of the bindings' own global functions, compiled once.
struct HostCall {
    source: Box<str>,
    path: Option<PathBuf>,
    script: Script,
}

impl HostCall {
    /// How many a context keeps.
    const KEPT: usize = 16;

    /// Whether `source` is a call without arguments of a `__lode` function. Such a script
    /// declares nothing, so it can run any number of times (page script may be one, too).
    fn is(source: &str) -> bool {
        source.len() < 64
            && source
                .strip_prefix("__lode")
                .and_then(|rest| rest.strip_suffix("()"))
                .is_some_and(|name| name.bytes().all(|b| b.is_ascii_alphanumeric()))
    }
}

/// Characters of padding a context puts in front of all its scripts together to move them to
/// their place in the document ([`JsContext::eval_at`]). Boa keeps every script's text (as
/// UTF-16) while its functions live, so many scripts far down a long document would otherwise
/// cost scripts times lines.
/// Event handler content attributes the parser saw (positioned the same way, see
/// `dom::event_handlers`) draw on the same budget.
pub const MAX_START_PADDING: usize = 4 << 20;

/// Characters of padding a context may still put in front of scripts and event handlers (see
/// [`MAX_START_PADDING`]), kept in the context's host data so the event handler bindings reach it.
struct PaddingLeft(std::cell::Cell<usize>);

/// Whether `len` characters of the context's padding budget are left (nothing is taken).
pub(crate) fn padding_left(ctx: &Context, len: usize) -> bool {
    ctx.get_data::<PaddingLeft>()
        .is_some_and(|left| len <= left.0.get())
}

/// Takes `len` characters of the context's padding budget; false, taking nothing, when less is
/// left.
pub(crate) fn take_padding(ctx: &Context, len: usize) -> bool {
    ctx.get_data::<PaddingLeft>().is_some_and(|left| {
        let rest = left.0.get().checked_sub(len);
        if let Some(rest) = rest {
            left.0.set(rest);
        }
        rest.is_some()
    })
}

impl std::fmt::Debug for JsCtx<'_> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("JsContext")
            .field("limits", &self.limits)
            .field("poisoned", &self.poisoned)
            .finish_non_exhaustive()
    }
}

impl Drop for JsCtx<'_> {
    fn drop(&mut self) {
        match &self.agent {
            Some(agent) => {
                let engine = self.ctx.take_engine();
                if let Some(dom) = self.dom.take() {
                    self.ctx.insert_data(agent::Closing(dom));
                }
                agent.drop_context(self.ctx.realm_handle(), engine);
            }
            None => {
                if let Some(dom) = &self.dom {
                    dom.close();
                }
            }
        }
    }
}

impl JsContext {
    /// A fresh context with the given limits.
    pub fn new(limits: Limits) -> Self {
        let modules = Rc::new(modules::WebModuleLoader::new(limits));
        let ctx = Self::builder(&modules)
            .host_hooks(Rc::new(event_loop::Rejections::default()))
            .build()
            .expect("a default context builds");
        Self::with_context(ctx, limits, None, modules)
    }

    /// Boa's default can resolve imports against the embedder's working directory. A web module
    /// loader must instead go through the document URL, CSP and CORS checks, so both context
    /// kinds get [`modules::WebModuleLoader`], which only loads sources the host fetched and,
    /// without a resolver from the host, refuses every import.
    fn builder(modules: &Rc<modules::WebModuleLoader>) -> ContextBuilder {
        boa_engine::images::install(IMAGES);
        ContextBuilder::new().module_loader(modules.clone())
    }

    /// A context whose promise jobs go to `micro` (the event loop's bounded queue).
    pub(crate) fn with_microtasks(limits: Limits, micro: Rc<event_loop::Microtasks>) -> Self {
        let parts = Parts::new(limits, micro);
        let ctx = parts.builder().build().expect("a default context builds");
        Self::of_parts(ctx, parts, None)
    }

    /// A context of `agent`, which has the agent's engine until it rests. `None` while another
    /// one has it.
    pub(crate) fn of_agent(limits: Limits, agent: &Agent) -> Option<Self> {
        if !agent.at_rest() {
            return None;
        }
        let engine = agent.take();
        let parts = Parts::new(limits, agent.0.micro.clone());
        let builder = parts.builder();
        let ctx = match engine {
            None => builder.build().expect("a default context builds"),
            Some(mut engine) => {
                let made = engine.create_context(builder);
                let mut ctx = made.expect("a default context builds");
                ctx.set_engine(engine);
                ctx
            }
        };
        Some(JsCtx::of_parts(ctx, parts, Some(agent)))
    }

    /// Takes the engine of the context's agent; whether the context has one then.
    pub fn wake(&mut self) -> bool {
        if let Some(agent) = &self.agent
            && !self.ctx.has_engine()
            && let Some(engine) = agent.take()
        {
            self.ctx.set_engine(engine);
        }
        self.ctx.has_engine()
    }

    /// Gives the engine back to the context's agent, if it has one.
    pub fn rest(&mut self) {
        if let Some(agent) = &self.agent
            && let Some(engine) = self.ctx.take_engine()
        {
            agent.put(engine);
        }
    }
}

/// A script that runs, for a host that makes another document of its agent in the middle of it
/// (see [`EventLoop::new_within`]).
pub struct Entry<'a>(pub(crate) Context<'a>);

impl std::fmt::Debug for Entry<'_> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Entry")
    }
}

/// What a context whose promise jobs are bounded is made with.
struct Parts {
    limits: Limits,
    micro: Rc<event_loop::Microtasks>,
    rejections: Rc<event_loop::Rejections>,
    modules: Rc<modules::WebModuleLoader>,
}

impl Parts {
    fn new(limits: Limits, micro: Rc<event_loop::Microtasks>) -> Self {
        Self {
            limits,
            micro,
            rejections: Rc::new(event_loop::Rejections::tracking()),
            modules: Rc::new(modules::WebModuleLoader::new(limits)),
        }
    }

    fn builder(&self) -> ContextBuilder {
        JsContext::builder(&self.modules)
            .job_executor(self.micro.clone())
            .host_hooks(self.rejections.clone())
    }
}

impl<'c> JsCtx<'c> {
    /// `ctx` was built by the parts' builder.
    fn of_parts(ctx: Context<'c>, parts: Parts, agent: Option<&Agent>) -> Self {
        let mut js = Self::with_context(ctx, parts.limits, Some(parts.micro), parts.modules);
        js.rejections = Some(parts.rejections);
        if let Some(agent) = agent {
            js.ctx.insert_data(agent.0.origins.clone());
            agent.0.names.enter(&mut js.ctx);
            js.agent = Some(agent.clone());
        }
        js
    }

    /// This context as the host keeps it between runs: without the engine, which goes on running
    /// the script that it was made in.
    fn at_rest(mut self) -> Option<JsContext> {
        Some(JsCtx {
            ctx: Context::of_realm(&self.ctx.realm_handle())?,
            limits: self.limits,
            poisoned: self.poisoned,
            last_throw: self.last_throw.take(),
            checkpoint_error: self.checkpoint_error,
            checkpoint_job: self.checkpoint_job.take(),
            micro: self.micro.take(),
            agent: self.agent.take(),
            rejections: self.rejections.take(),
            dom: self.dom.take(),
            modules: self.modules.clone(),
            calls: std::mem::take(&mut self.calls),
        })
    }

    /// Ends the dispatches that a runaway left open, in the agent's other documents too.
    fn abort_dispatches(&mut self) {
        if let Some(d) = &self.dom {
            dom::host::abort(d);
        }
        let others = dom::windows::names::in_others(&mut self.ctx, |_, d| {
            dom::host::abort(d);
            Ok(())
        });
        debug_assert!(others.is_ok());
    }

    /// The agent the context is of.
    pub fn agent(&self) -> Option<&Agent> {
        self.agent.as_ref()
    }

    fn with_context(
        mut ctx: Context<'c>,
        limits: Limits,
        micro: Option<Rc<event_loop::Microtasks>>,
        modules: Rc<modules::WebModuleLoader>,
    ) -> Self {
        dom::web::install(&mut ctx).expect("installing the web globals on a fresh context");
        origin::install(&mut ctx);
        #[cfg(feature = "test-panic")]
        test_panic::install(&mut ctx).expect("the test global installs on a fresh context");
        ctx.insert_data(PaddingLeft(std::cell::Cell::new(MAX_START_PADDING)));
        let rt = ctx.runtime_limits_mut();
        rt.set_loop_iteration_limit(limits.loop_iteration_limit);
        rt.set_recursion_limit(limits.recursion_limit);
        rt.set_native_recursion_limit(limits.native_recursion_limit);
        rt.set_stack_size_limit(limits.stack_size_limit);
        Self {
            ctx,
            limits,
            poisoned: false,
            last_throw: None,
            checkpoint_error: false,
            checkpoint_job: None,
            calls: Vec::new(),
            micro,
            agent: None,
            rejections: None,
            dom: None,
            modules,
        }
    }

    /// Turns module loading on: `resolver` resolves a specifier against its referrer's URL (the
    /// page's import map and URL rules), `base` is the URL classic scripts and event handlers
    /// import from.
    pub fn set_module_resolver(&mut self, base: &str, resolver: modules::Resolver) {
        self.modules.set_resolver(base.to_owned(), resolver);
    }

    /// Keeps the compiled scripts of this context for others of the same `partition`. Without
    /// one, none are kept.
    pub fn set_code_partition(&mut self, partition: prepare::CodePartition) {
        self.modules.set_partition(partition);
    }

    /// Whether [`JsContext::set_module_resolver`] was called.
    pub fn has_module_resolver(&self) -> bool {
        self.modules.has_resolver()
    }

    /// Sets the URL classic scripts and event handlers import from (the document's base URL).
    pub fn set_module_base(&mut self, base: &str) {
        self.modules.set_base(base.to_owned());
    }

    /// Adds the fetched source of the module at `url` to the module map (the first source added
    /// for a URL stays). The host adds inline module scripts under keys of its own.
    pub fn add_module_source(&mut self, url: &str, source: &str) {
        self.modules.add_source(url, url, source);
    }

    /// Like [`JsContext::add_module_source`] for a module whose fetch was redirected: imports of
    /// `key` load this source, and its `import.meta.url` (the base of its own imports) is
    /// `response_url`.
    pub fn add_module_source_at(&mut self, key: &str, response_url: &str, source: &str) {
        self.modules.add_source(key, response_url, source);
    }

    /// Whether the module map has a source for `url`.
    pub fn has_module_source(&self, url: &str) -> bool {
        self.modules.has_source(url)
    }

    /// Resolves `specifier` as imported by the module or document at `base` (the host's
    /// resolver), for the host's own graph fetching.
    pub fn resolve_module_specifier(&self, base: &str, specifier: &str) -> Result<String, String> {
        self.modules.resolve(base, specifier)
    }

    /// Loads, links and evaluates the module graph whose root is the source added under `key`,
    /// with `meta_url` as the root's `import.meta.url` and the base of its imports. Promise jobs
    /// are drained afterwards under the same limits as [`JsContext::eval`]. A module whose
    /// top-level `await` is still pending is not an error. A failed load, link or evaluation is
    /// returned (and its promise is marked handled, so it is not also an unhandled rejection).
    ///
    /// Module bodies run to completion in one call: the loop-iteration, recursion and stack
    /// limits apply, but the wall-clock deadline is only checked between promise jobs.
    pub fn eval_module(&mut self, key: &str, meta_url: &str) -> Result<(), JsError> {
        self.eval_module_at(key, meta_url, 1, 1)
    }

    /// [`JsContext::eval_module`] for an inline module script whose text starts at `line` and
    /// `column` of the document: positions in the root module's code count from there, padded
    /// as in [`JsContext::eval_at`] (with the same exceptions and the same budget). Modules it
    /// imports count from their own start, and so does the root if it was parsed before.
    pub fn eval_module_at(
        &mut self,
        key: &str,
        meta_url: &str,
        line: u32,
        column: u32,
    ) -> Result<(), JsError> {
        self.last_throw = None;
        self.checkpoint_error = false;
        self.checkpoint_job = None;
        let result = self.eval_module_inner(key, meta_url, line, column);
        self.set_current_script(None);
        self.abort_dispatches();
        result
    }

    fn eval_module_inner(
        &mut self,
        key: &str,
        meta_url: &str,
        line: u32,
        column: u32,
    ) -> Result<(), JsError> {
        let (promise, drained) = self.start_module(key, meta_url, line, column)?;
        let mut thrown = None;
        let result = match promise.state(&mut self.ctx) {
            PromiseState::Rejected(reason) => {
                thrown = Some(reason.clone());
                Err(self.module_failed(&promise, reason))
            }
            _ => Ok(()),
        };
        if result.is_ok() {
            self.mark_checkpoint_error(&drained);
        }
        drained?;
        if thrown.is_some() {
            self.last_throw = thrown;
        }
        result
    }

    /// Parses the root, starts the evaluation of its graph and drains the jobs. Returns the
    /// promise of the evaluation and what the checkpoint came to.
    fn start_module(
        &mut self,
        key: &str,
        meta_url: &str,
        line: u32,
        column: u32,
    ) -> Result<(JsPromise, Result<(), JsError>), JsError> {
        if self.poisoned {
            return Err(JsError::Poisoned);
        }
        self.set_current_script(None);
        // The loader checks the limits on the source itself; one too large to parse is not
        // padded (and spends none of the budget).
        let padded = self.modules.unparsed_source(key).and_then(|source| {
            (source.len() <= self.limits.max_source_bytes)
                .then(|| self.pad(&source, line, column))
                .flatten()
        });
        let module = match self
            .modules
            .module(key, meta_url, padded.as_deref(), &mut self.ctx)
        {
            Ok(module) => module,
            Err(e) => {
                self.last_throw = e.clone().into_opaque(&mut self.ctx).ok();
                return Err(convert_error(e));
            }
        };
        let deadline = self.limits.deadline.map(|d| Instant::now() + d);
        // The engine evaluates the graph in a job; it runs under this script's location, as
        // the module's own code (stacks, policy reports, what it registers).
        if let Some(micro) = &self.micro {
            micro.set_enqueue_location(origin::current(&self.ctx));
        }
        let promise = self.on_base(move |ctx| module.load_link_evaluate(ctx));
        if let Some(micro) = &self.micro {
            micro.set_enqueue_location(None);
        }
        let promise = promise.map_err(convert_error)?;
        let drained = self.drain_jobs(deadline);
        Ok((promise, drained))
    }

    /// The error of a rejected module promise. It is reported by the caller, so the promise is
    /// not also an unhandled rejection. It is taken off the tracker directly: adding a handler
    /// with `catch` would look up the promise's species, running a page getter (on
    /// `Promise.prototype.constructor`) without a deadline, even on a context the checkpoint
    /// just poisoned. Page script never sees this promise, so nothing can add a handler to it
    /// later.
    fn module_failed(&mut self, promise: &JsPromise, reason: JsValue) -> JsError {
        if let Some(tracker) = &self.rejections
            && let Ok(p) = boa_engine::JsObject::from(promise.clone())
                .downcast::<boa_engine::builtins::promise::Promise>()
        {
            tracker.handle(&p);
        }
        convert_error(self.ctx.error_of(reason))
    }

    /// Parses and links the graph under `key`, whose sources were all added, and runs none of
    /// it: a worker tells a module that cannot run apart from one that throws.
    pub(crate) fn link_module(&mut self, key: &str, meta_url: &str) -> Result<(), JsError> {
        let module = self
            .modules
            .module(key, meta_url, None, &mut self.ctx)
            .map_err(convert_error)?;
        let loading = module.load(&mut self.ctx);
        match loading.state(&mut self.ctx) {
            PromiseState::Fulfilled(_) => module.link(&mut self.ctx).map_err(convert_error),
            PromiseState::Rejected(reason) => Err(self.module_failed(&loading, reason)),
            PromiseState::Pending => Err(JsError::Thrown("TypeError: module not loaded".into())),
        }
    }

    /// What was thrown, as the error that [`Self::report_exception`] reports.
    pub(crate) fn thrown(&mut self, reason: JsValue) -> JsError {
        self.checkpoint_error = false;
        self.last_throw = Some(reason.clone());
        convert_error(self.ctx.error_of(reason))
    }

    /// [`Self::eval_module`] for a worker's script: `last_throw` is set, and `failed` is called
    /// if the evaluation rejects after this returns.
    pub(crate) fn evaluate_worker_module(
        &mut self,
        key: &str,
        meta_url: &str,
        failed: boa_engine::NativeFunction,
    ) -> Result<Value, JsError> {
        self.last_throw = None;
        self.checkpoint_error = false;
        self.checkpoint_job = None;
        let (promise, drained) = self.start_module(key, meta_url, 1, 1)?;
        match promise.state(&mut self.ctx) {
            PromiseState::Rejected(reason) => {
                drained?;
                self.module_failed(&promise, reason.clone());
                return Err(self.thrown(reason));
            }
            // `then` of the engine looks up no property, so no script of the worker runs here.
            PromiseState::Pending if drained.is_ok() => {
                let failed = failed.to_js_function(self.ctx.realm());
                promise
                    .then(None, Some(failed), &mut self.ctx)
                    .map_err(convert_error)?;
            }
            _ => {}
        }
        self.mark_checkpoint_error(&drained);
        drained?;
        Ok(Value::Undefined)
    }

    /// The messages of the promises that are rejected and still have no handler, oldest first,
    /// and forgets them. Call it at the end of a task, after the microtask checkpoint. Empty
    /// outside an [`EventLoop`].
    pub(crate) fn take_unhandled_rejections(&mut self) -> Vec<String> {
        let Some(tracker) = self.rejections.clone() else {
            return Vec::new();
        };
        let pending = tracker.take();
        let (new, handled) = tracker.notifications();
        let mut cancelled = Vec::new();
        if self.dom.is_some() && (!new.is_empty() || !handled.is_empty()) && !self.is_poisoned() {
            let mut rows = Vec::new();
            for (p, late) in new
                .into_iter()
                .map(|p| (p, false))
                .chain(handled.into_iter().map(|p| (p, true)))
            {
                let obj = p.clone().upcast();
                if let Ok(promise) = JsPromise::from_object(obj.clone())
                    && let PromiseState::Rejected(reason) = promise.state(&mut self.ctx)
                {
                    let index = pending
                        .iter()
                        .position(|q| q == &p)
                        .unwrap_or(pending.len());
                    rows.push((obj, reason, late, index));
                }
            }
            cancelled = self.notify_rejections(rows);
        }
        pending
            .into_iter()
            .enumerate()
            .filter(|(i, _)| !cancelled.contains(i))
            .filter_map(|(_, p)| {
                match JsPromise::from_object(p.upcast())
                    .ok()?
                    .state(&mut self.ctx)
                {
                    // A string reason is shown as it is (the error display would quote it).
                    PromiseState::Rejected(reason) => Some(match reason.as_string() {
                        Some(s) => s.to_std_string_escaped(),
                        None => convert_error(self.ctx.error_of(reason)).to_string(),
                    }),
                    _ => None,
                }
            })
            .collect()
    }

    /// Binds `doc` to this context: defines the global `document` and the node wrappers of
    /// [`dom`]. Errors if a document is attached already.
    pub fn attach_document(
        &mut self,
        doc: Rc<std::cell::RefCell<lode_dom::Document>>,
    ) -> Result<(), JsError> {
        if self.dom.is_some() {
            return Err(JsError::Thrown("a document is already attached".into()));
        }
        let shared = dom::install(&mut self.ctx, doc).map_err(convert_error)?;
        dom::host::set_limits(&shared, self.limits);
        self.dom = Some(shared);
        // A frame whose script does little is not worth a collection of all the interfaces.
        self.ctx.settle_heap();
        Ok(())
    }

    /// Gives the context the page lease for geometry and computed style (`getBoundingClientRect`,
    /// `getComputedStyle`): `slot` holds the host while a script runs and `None` otherwise, and
    /// a query outside a run throws `InvalidStateError`. Needs an attached document; errors if a
    /// slot is attached already.
    pub fn attach_layout_slot(&mut self, slot: LayoutSlot) -> Result<(), JsError> {
        let Some(dom) = &self.dom else {
            return Err(JsError::Thrown("no document is attached".into()));
        };
        if dom.attach_layout(slot) {
            Ok(())
        } else {
            Err(JsError::Thrown("a layout slot is already attached".into()))
        }
    }

    /// The selected files of the file controls of `form` for a submission started by
    /// `submitter`, read for the host's native `multipart/form-data` navigation (see
    /// [`dom::fetch::FormFiles`]). Nothing is read, and the answer is empty, when the submission is
    /// not a multipart `POST`, without a document or once the context is poisoned (the
    /// selections are then out of reach; the host refuses a submission whose controls still
    /// have one). Runs no page code.
    pub fn form_files(
        &mut self,
        form: lode_dom::NodeId,
        submitter: Option<lode_dom::NodeId>,
    ) -> Result<dom::fetch::FormFiles, dom::fetch::FormFilesError> {
        let Some(shared) = self.dom.clone().filter(|_| !self.poisoned) else {
            return Ok(dom::fetch::FormFiles::default());
        };
        // The Blob reader is a JS function, so the files are read on the base frame. A limit that
        // stops the base frame before the reader counts as the reader refusing a file.
        self.on_base(move |ctx| {
            dom::fetch::form_files::for_submission(ctx, &shared, form, submitter)
        })
        .unwrap_or(Err(dom::fetch::FormFilesError::TooLarge))
    }

    /// Dispatches a trusted event at `target` (the host's input: `click`, `keydown`, `load`, ...)
    /// and returns whether it was **not** canceled (`false` means a listener called
    /// `preventDefault`, so the host skips the default action). Without a document, or when no
    /// listener (and no `on*` handler attribute) is on the event's path, nothing runs and the
    /// answer is `true`. Listeners run in bytecode under the context's limits and deadline, like
    /// any script; an error that stops the context (deadline, microtask caps) is returned.
    /// Exceptions that listeners throw are not errors: they are queued for
    /// [`JsContext::take_event_reports`] and dispatch goes on. A target that is a freed node is an
    /// error.
    pub fn dispatch_event(
        &mut self,
        target: dom::HostTarget,
        event: &dom::HostEvent,
    ) -> Result<bool, JsError> {
        self.deliver_input(target, event)
    }
    fn dispatch_single(
        &mut self,
        target: dom::HostTarget,
        event: &dom::HostEvent,
    ) -> Result<bool, JsError> {
        let Some(shared) = self.dom.clone() else {
            return Ok(true);
        };
        if self.poisoned {
            return Err(JsError::Poisoned);
        }
        // Making the event object can call into script, so it runs on the base frame.
        let listen = match dom::host::prepare(&shared, &mut self.ctx, target, event)
            .map_err(convert_error)?
        {
            Some(listened) => {
                let event = event.clone();
                self.on_base(move |ctx| dom::host::create(&shared, ctx, listened, &event))
                    .and_then(|r| r)
                    .map_err(convert_error)?;
                true
            }
            None => false,
        };
        let picker = if let dom::HostTarget::Node(n) = target
            && event.type_ == "click"
            && event.kind == dom::HostEventKind::Mouse
            && event.button == 0
            && self.picker_target(n)
        {
            Some(n)
        } else {
            None
        };
        dom::permissions::trusted_dispatch(&self.ctx, event);
        if !listen && picker.is_none() {
            return Ok(true);
        }
        let mut result = if listen {
            self.eval(&format!("{}()", dom::host::HOST_ENTRY))
        } else {
            Ok(Value::Bool(true))
        };
        if let Some(n) = picker
            && matches!(result, Ok(Value::Bool(true)))
            && self.picker_target(n)
            && let Err(e) = self.input_action(dom::interaction::Action {
                kind: "picker",
                target: Some(n),
                ..Default::default()
            })
        {
            result = Err(e)
        }
        self.sweep_wrappers();
        match result? {
            Value::Bool(b) => Ok(b),
            _ => Ok(true),
        }
    }

    /// Tells the context whether event handler content attributes (`onclick="..."`) may be
    /// compiled: the page's policy for inline script. A blocked handler stays `null` and is
    /// counted in [`EventReports::handler_blocked`]. Default: allowed.
    pub fn set_inline_handlers_allowed(&mut self, allowed: bool) {
        if let Some(d) = &self.dom {
            dom::host::set_inline_allowed(d, allowed);
        }
    }

    /// What listeners did since the last call: exceptions they threw, a blocked handler.
    pub fn take_event_reports(&mut self) -> dom::EventReports {
        self.dom
            .as_ref()
            .map(|d| dom::host::take_reports(d))
            .unwrap_or_default()
    }

    /// Listeners registered in the whole context (nodes, `window` and standalone `EventTarget`s).
    /// For tests and diagnostics.
    pub fn tracked_listeners(&self) -> usize {
        self.dom
            .as_ref()
            .map_or(0, |d| dom::host::listener_total(d))
    }

    /// Whether a listener may cancel a `wheel` event: a `wheel` or `mousewheel` listener of a node
    /// or `window` that is not passive, or such an event handler. Without one, the host may
    /// scroll before the page sees the event (a compositor thread does). The handler of an
    /// `onwheel` content attribute is only known once created (when its element is first
    /// dispatched to or reached by script): the host checks the attributes as well.
    pub fn has_blocking_wheel_listener(&self) -> bool {
        self.has_blocking_listener(&["wheel", "mousewheel"])
    }

    /// Whether a listener may cancel an event of one of `types`: a listener of that type on a
    /// node or `window` that is not passive, or such an event handler (see
    /// [`has_blocking_wheel_listener`](Self::has_blocking_wheel_listener) for content
    /// attributes).
    pub fn has_blocking_listener(&self, types: &[&str]) -> bool {
        self.dom
            .as_ref()
            .is_some_and(|d| dom::host::blocks(d, types, false))
    }

    /// The nodes whose listeners make
    /// [`has_blocking_wheel_listener`](Self::has_blocking_wheel_listener) true, in no order;
    /// `None` when `window` has one.
    pub fn blocking_wheel_nodes(&self) -> Option<Vec<lode_dom::NodeId>> {
        self.dom.as_ref().map_or(Some(Vec::new()), |d| {
            dom::host::blocking_nodes(d, &["wheel", "mousewheel"])
        })
    }

    /// Whether a node or `window` has a listener or an event handler for an event of one of
    /// `types` (without the content attributes, as for
    /// [`has_blocking_listener`](Self::has_blocking_listener)).
    pub fn has_listener(&self, types: &[&str]) -> bool {
        self.dom
            .as_ref()
            .is_some_and(|d| dom::host::blocks(d, types, true))
    }

    /// Targets and listeners in the listener store of nodes and `window`. For tests.
    pub fn listener_store_counts(&self) -> (usize, usize) {
        self.dom
            .as_ref()
            .map_or((0, 0), |d| dom::host::store_counts(d))
    }

    /// Runs Boa's garbage collector and releases the pins of wrappers it freed. The host calls
    /// this between tasks when it wants `Document::collect` to see the release (see
    /// [`dom`]); wrappers that die in a collection Boa started by itself are released at the next
    /// call of this method or at the end of the next event-loop task.
    pub fn collect_garbage(&mut self) {
        self.ctx.clear_kept_objects();
        self.ctx.collect_garbage();
        self.release_dead();
    }

    /// Releases what the wrappers and nodes that are gone held.
    fn release_dead(&mut self) {
        self.sweep_wrappers();
        // The listeners of nodes the host freed since the last sweep go too.
        if let Some(d) = &self.dom {
            dom::host::purge(d);
        }
    }

    /// [`collect_garbage`](Self::collect_garbage) for a host that only tidies up: a large heap
    /// that has hardly grown since its last collection is not collected again.
    pub fn collect_garbage_if_worthwhile(&mut self) {
        self.ctx.clear_kept_objects();
        self.ctx.collect_garbage_if_worthwhile();
        self.release_dead();
    }

    /// Entries in the wrapper identity map, live or dead and not yet swept (0 without a
    /// document). For tests and diagnostics.
    pub fn tracked_wrappers(&self) -> usize {
        self.dom.as_ref().map_or(0, |d| d.map_len())
    }

    /// Releases the pins of wrappers that were finalized since the last sweep and forgets their
    /// identity-map entries. Cheap when nothing died. No-op without an attached document.
    pub fn sweep_wrappers(&mut self) {
        if let Some(d) = &self.dom {
            d.sweep();
            self.sweep_selections();
        }
    }

    /// The limits this context was created with.
    pub fn limits(&self) -> &Limits {
        &self.limits
    }

    /// Whether a deadline abandoned an evaluation (the context is then unusable).
    pub fn is_poisoned(&self) -> bool {
        self.poisoned
    }

    /// Evaluates `source` as a classic script and returns its completion value. Pending promise
    /// jobs are drained afterwards under the same limits.
    pub fn eval(&mut self, source: &str) -> Result<Value, JsError> {
        self.eval_at(source, 1, 1)
    }

    /// [`JsContext::eval`] for a script whose text starts at `line` and `column` (1-based, in
    /// characters) of the document it is inline in: positions in its code (`stack`, error text,
    /// `ErrorEvent.lineno` and `colno`, policy reports) count from there, as in browsers. Boa
    /// has no start position for a source, so the text is parsed behind `line - 1` line feeds
    /// and `column - 1` spaces, which nothing else can see (`Function.prototype.toString` shows
    /// a function's own text). Not done, so positions count from the script's start, while a
    /// muted location is in effect (a muted script shows no positions anyway), for a source that
    /// starts with a hashbang comment (it must stay first), or once the padding would exceed what
    /// is left of [`MAX_START_PADDING`].
    /// The size and nesting limits apply to `source` alone.
    pub fn eval_at(&mut self, source: &str, line: u32, column: u32) -> Result<Value, JsError> {
        self.last_throw = None;
        self.checkpoint_error = false;
        self.checkpoint_job = None;
        let result = self.eval_inner(source, line, column);
        // Also clear it on syntax errors and early limits.
        self.set_current_script(None);
        // A runaway unwinds past the event driver without closing its dispatches.
        self.abort_dispatches();
        result
    }

    fn eval_inner(&mut self, source: &str, line: u32, column: u32) -> Result<Value, JsError> {
        if self.poisoned {
            return Err(JsError::Poisoned);
        }
        if source.len() > self.limits.max_source_bytes {
            return Err(JsError::SourceTooLarge {
                len: source.len(),
                max: self.limits.max_source_bytes,
            });
        }
        self.modules.partition().enter();
        if !nests_within(source, &self.limits, false) {
            return Err(JsError::TooDeeplyNested);
        }
        // The script's code is attributed to the location in effect (see the `origin` module).
        let path = origin::script_path(&self.ctx);
        let padded = self.pad(source, line, column);
        let parsed = self.parse(padded.as_deref().unwrap_or(source), path);
        let script = parsed.map_err(|e| {
            let message = e.to_string();
            self.last_throw = e.into_opaque(&mut self.ctx).ok();
            JsError::Syntax(message)
        })?;
        let start = Instant::now();
        let deadline = self.limits.deadline.map(|d| start + d);
        let value = {
            let harvested = self
                .on_base(dom::observer::harvest)
                .and_then(|r| r)
                .map_err(convert_error);
            self.mark_checkpoint_error(&harvested);
            harvested?;
            // The parser can have inserted already-registered custom elements since the
            // preceding script. Use the same execution budget. Their reactions belong to the
            // script that defined the element, not to this one, so they run like the checkpoint:
            // with an unknown location, and an error they throw is muted for the page.
            if dom::custom::pending(&self.ctx) {
                let delivered = self.deliver_reactions("__lodeCustom()", deadline);
                self.mark_checkpoint_error(&delivered);
                delivered?;
            }
            if let Some(micro) = &self.micro {
                micro.begin(deadline)
            }
            let run = self.on_base(move |ctx| run_script(&script, ctx, deadline));
            match run {
                Ok(Some(r)) => r,
                Ok(None) => {
                    self.poisoned = true;
                    return Err(JsError::DeadlineExceeded);
                }
                Err(e) => Err(e),
            }
        };
        // `document.currentScript` is the script in the checkpoint that ends it, as well.
        // Promise reactions are script too, and the microtask checkpoint runs even when the
        // script threw. Under an event loop they are bounded in number and checked against the
        // deadline between jobs; otherwise only the loop and recursion limits apply (see the
        // crate docs).
        // A binding that waited for the host moved the deadline.
        let deadline = self.micro.as_ref().map_or(deadline, |m| m.deadline());
        let drained = self.drain_jobs(deadline);
        let value = value.map_err(|e| {
            if e.as_engine().is_none() {
                self.last_throw = e.clone().into_opaque(&mut self.ctx).ok();
            }
            convert_error(e)
        })?;
        self.mark_checkpoint_error(&drained);
        drained?;
        self.summarize(&value)
    }

    /// Parses `source`, or finds it if it is a [`HostCall`] that was made before.
    fn parse(&mut self, source: &str, path: Option<PathBuf>) -> Result<Script, BoaError> {
        let call = HostCall::is(source);
        if call
            && let Some(index) = self
                .calls
                .iter()
                .rposition(|c| *c.source == *source && c.path == path)
        {
            let made = self.calls.remove(index);
            let script = made.script.clone();
            self.calls.push(made);
            return Ok(script);
        }
        let src = Source::from_bytes(source.as_bytes());
        let script = match &path {
            Some(p) => Script::parse(src.with_path(p), None, &mut self.ctx)?,
            None => Script::parse(src, None, &mut self.ctx)?,
        };
        if call {
            if self.calls.len() == HostCall::KEPT {
                self.calls.remove(0);
            }
            self.calls.push(HostCall {
                source: source.into(),
                path,
                script: script.clone(),
            });
        }
        Ok(script)
    }

    /// `source` behind the padding that starts it at `line` and `column`, when it gets one (see
    /// [`JsContext::eval_at`]).
    fn pad(&mut self, source: &str, line: u32, column: u32) -> Option<String> {
        let lines = usize::try_from(line.saturating_sub(1)).ok()?;
        let columns = usize::try_from(column.saturating_sub(1)).ok()?;
        let len = lines.checked_add(columns)?;
        if len == 0
            || source.starts_with("#!")
            || origin::current(&self.ctx).is_some_and(|l| l.muted)
            || !take_padding(&self.ctx, len)
        {
            return None;
        }
        let mut padded = String::with_capacity(len + source.len());
        padded.extend(std::iter::repeat_n('\n', lines));
        padded.extend(std::iter::repeat_n(' ', columns));
        padded.push_str(source);
        Some(padded)
    }

    /// Perform a microtask checkpoint after host edits to the attached document.
    pub fn flush_observers(&mut self) -> Result<Value, JsError> {
        if self.poisoned {
            return Err(JsError::Poisoned);
        }
        let deadline = self.limits.deadline.map(|d| Instant::now() + d);
        self.drain_jobs(deadline)?;
        Ok(Value::Undefined)
    }

    /// Runs `job`: every host entry into the engine goes through here.
    pub(crate) fn on_base<R>(
        &mut self,
        job: impl FnOnce(&mut Context) -> R,
    ) -> boa_engine::JsResult<R> {
        Ok(job(&mut self.ctx))
    }

    fn mark_checkpoint_error(&mut self, r: &Result<(), JsError>) {
        if matches!(r, Err(JsError::Thrown(_) | JsError::Syntax(_))) {
            self.checkpoint_error = true;
        }
    }

    /// Whether the error of the last evaluation came out of the microtask checkpoint (promise
    /// jobs, observer callbacks, custom element reactions). Cleared by the next evaluation.
    pub(crate) fn checkpoint_error(&self) -> bool {
        self.checkpoint_error
    }

    /// The job a checkpoint error came from, when it was a promise job or an observer callback
    /// (see [`event_loop::JobError`]); `None` for other checkpoint errors, whose origin is
    /// unknown. Taken once.
    pub(crate) fn take_checkpoint_job(&mut self) -> Option<event_loop::JobError> {
        self.checkpoint_job.take()
    }

    /// The microtask checkpoint. Every job starts under an **unknown** script location (a muted
    /// task keeps its muted one): a job can belong to any script. A promise reaction,
    /// `queueMicrotask` or `MutationObserver` callback then sets the location of its code (see
    /// the `origin` module), which what it registers inherits and its error is reported with.
    /// The task's own location is restored afterwards for its error report.
    fn drain_jobs(&mut self, deadline: Option<Instant>) -> Result<(), JsError> {
        let cell = self
            .ctx
            .get_data::<event_loop::CurrentLocation>()
            .map(|c| c.0.clone());
        let saved = cell.as_ref().map(|c| {
            let muted = c.borrow().clone().filter(|l| l.muted);
            c.replace(muted)
        });
        let r = self
            .drain_jobs_inner(deadline)
            .and_then(|_| self.flush_capture());
        if let (Some(c), Some(saved)) = (cell, saved) {
            c.replace(saved);
        }
        r
    }

    /// Runs the pending custom element reactions before a script, with the checkpoint's
    /// location rule (see [`Self::drain_jobs`]).
    fn deliver_reactions(
        &mut self,
        source: &'static str,
        deadline: Option<Instant>,
    ) -> Result<(), JsError> {
        let cell = self
            .ctx
            .get_data::<event_loop::CurrentLocation>()
            .map(|c| c.0.clone());
        let saved = cell.as_ref().map(|c| {
            let muted = c.borrow().clone().filter(|l| l.muted);
            c.replace(muted)
        });
        let r = (|| {
            let delivery = self.parse(source, None).map_err(convert_error)?;
            let run = self.on_base(move |ctx| run_script(&delivery, ctx, deadline));
            match run {
                Ok(Some(result)) => result.map(|_| ()).map_err(convert_error),
                Ok(None) => {
                    self.poisoned = true;
                    Err(JsError::DeadlineExceeded)
                }
                Err(e) => Err(convert_error(e)),
            }
        })();
        if let (Some(c), Some(saved)) = (cell, saved) {
            c.replace(saved);
        }
        r
    }

    fn drain_jobs_inner(&mut self, deadline: Option<Instant>) -> Result<(), JsError> {
        if dom::layers::pending(&self.ctx) {
            self.deliver_reactions("__lodeDetails()", deadline)?;
        }
        self.on_base(dom::observer::checkpoint)
            .and_then(|r| r)
            .map_err(convert_error)?;
        let run_jobs = |ctx: &mut Context| ctx.run_jobs();
        let Some(micro) = self.micro.clone() else {
            return self
                .on_base(run_jobs)
                .and_then(|r| r)
                .map_err(convert_error);
        };
        micro.begin(deadline);
        let r = self.on_base(run_jobs).and_then(|r| r);
        micro.end();
        let job = micro.take_error();
        if r.is_err() && self.checkpoint_job.is_none() {
            self.checkpoint_job = job;
        }
        if let Some(stop) = micro.take_stop() {
            // Jobs were dropped or abandoned: promise state is no longer consistent.
            self.poisoned = true;
            return Err(match stop {
                event_loop::Stop::Deadline => JsError::DeadlineExceeded,
                event_loop::Stop::QueueFull => JsError::LimitExceeded(LimitKind::MicrotaskQueue),
                event_loop::Stop::TooManyJobs => JsError::LimitExceeded(LimitKind::MicrotaskCount),
            });
        }
        r.map_err(convert_error)
    }

    fn summarize(&mut self, v: &JsValue) -> Result<Value, JsError> {
        Ok(match v.variant() {
            JsVariant::Undefined => Value::Undefined,
            JsVariant::Null => Value::Null,
            JsVariant::Boolean(b) => Value::Bool(b),
            JsVariant::Integer32(i) => Value::Number(f64::from(i)),
            JsVariant::Float64(r) => Value::Number(r),
            JsVariant::String(s) => Value::String(s.to_std_string_escaped()),
            // `display` renders without running script (no getters, no `toString` overrides).
            _ => Value::Other(origin::clean(self.ctx.text_of(v).to_string())),
        })
    }
}

/// Cheap lexical guard against parser stack overflow: `false` when `source` may nest deeper than
/// `max_nesting` brackets (`(`, `[`, `{` and a template's `${` count, their closers pop, never
/// below zero) or has a run of more than `max_operator_run` prefix-operator characters.
///
/// Brackets and operators inside string literals, template text, comments and regular
/// expression literals do not count: minified bundles carry parser tables and similar data in
/// strings with hundreds of unmatched brackets (CodeMirror's grammars count to about 950).
/// Whether a `/` starts a regular expression or divides is decided from the token before it,
/// the usual approximation of the lexer's goal symbol (after `)`, `]`, a name or a number it
/// divides, otherwise, and after keywords such as `return`, it starts a regular expression).
/// Source that defeats that approximation can hide brackets from the guard. So could closers in
/// strings before (`((")))"((`), and the guard is a stack-safety mitigation for honest code,
/// not a boundary: hostile script can abort an in-process engine anyway (see
/// `docs/design/JS_GATE.md`). It does **not** bound every recursive construct of the parser
/// (`a?b:a?b:...`, `a=a=a=...`, `new new ...`, `**` chains): the parser's own stack guard does.
pub fn check_nesting(source: &str, max_nesting: usize, max_operator_run: usize) -> bool {
    scan(source, max_nesting, max_operator_run, |_, _| {})
}

/// [`check_nesting`] for a script (or `module`) that this thread is about to compile in the
/// partition it is in. One that is parsed already went through it before that.
pub(crate) fn nests_within(source: &str, limits: &Limits, module: bool) -> bool {
    boa_engine::script::is_parsed(source.as_bytes(), module)
        || check_nesting(source, limits.max_nesting, limits.max_operator_run)
}

/// A token [`scan`] reports: a name, keyword or number, or a punctuator byte (one byte of a
/// longer punctuator). Strings, templates, comments and regular expressions are skipped.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Token<'a> {
    /// A string literal's text between its quotes, escapes and all.
    Text(&'a [u8]),
    Word(&'a [u8]),
    Punct(u8),
}

/// The lexical pass behind [`check_nesting`]: `visit` sees each token with the bracket depth
/// before it. Returns `false` as soon as a limit is crossed.
pub(crate) fn scan<'a>(
    source: &'a str,
    max_nesting: usize,
    max_operator_run: usize,
    mut visit: impl FnMut(Token<'a>, usize),
) -> bool {
    /// Keywords after which a `/` starts a regular expression.
    const BEFORE_REGEX: [&[u8]; 15] = [
        b"return",
        b"typeof",
        b"case",
        b"do",
        b"else",
        b"in",
        b"instanceof",
        b"new",
        b"delete",
        b"void",
        b"throw",
        b"yield",
        b"await",
        b"of",
        b"extends",
    ];
    let b = source.as_bytes();
    // Open brackets; `true` marks a template substitution, whose `}` resumes the template text.
    let mut open: Vec<bool> = Vec::new();
    let mut run = 0usize;
    // Whether a `/` here would start a regular expression.
    let mut regex_ok = true;
    let mut i = 0;
    // Skips template text from `i` (just after a backtick or a substitution's `}`); returns
    // `true` when it stopped at a `${`.
    let template = |i: &mut usize| -> bool {
        while *i < b.len() {
            match b[*i] {
                b'\\' => *i += 2,
                b'`' => {
                    *i += 1;
                    return false;
                }
                b'$' if b.get(*i + 1) == Some(&b'{') => {
                    *i += 2;
                    return true;
                }
                _ => *i += 1,
            }
        }
        false
    };
    while i < b.len() {
        let c = b[i];
        match c {
            b' ' | b'\t' | b'\n' | b'\r' => {
                i += 1;
                continue;
            }
            b'\'' | b'"' => {
                // A string ends at its quote or, malformed, at a line break.
                i += 1;
                let text = i;
                while i < b.len() && b[i] != c && b[i] != b'\n' {
                    i += if b[i] == b'\\' { 2 } else { 1 };
                }
                visit(Token::Text(&b[text..i.min(b.len())]), open.len());
                i += 1;
                run = 0;
                regex_ok = false;
                continue;
            }
            b'`' => {
                i += 1;
                if template(&mut i) {
                    open.push(true);
                    if open.len() > max_nesting {
                        return false;
                    }
                    regex_ok = true;
                } else {
                    regex_ok = false;
                }
                run = 0;
                continue;
            }
            b'/' if b.get(i + 1) == Some(&b'/') => {
                while i < b.len() && b[i] != b'\n' {
                    i += 1;
                }
                continue;
            }
            b'/' if b.get(i + 1) == Some(&b'*') => {
                i += 2;
                while i < b.len() && !(b[i] == b'*' && b.get(i + 1) == Some(&b'/')) {
                    i += 1;
                }
                i += 2;
                continue;
            }
            b'/' if regex_ok => {
                // A regular expression ends at its unescaped `/` outside a class, or,
                // malformed, at a line break.
                i += 1;
                let mut class = false;
                while i < b.len() && b[i] != b'\n' {
                    match b[i] {
                        b'\\' => i += 1,
                        b'[' => class = true,
                        b']' => class = false,
                        b'/' if !class => break,
                        _ => {}
                    }
                    i += 1;
                }
                i += 1;
                run = 0;
                regex_ok = false;
                continue;
            }
            b'(' | b'[' | b'{' => {
                visit(Token::Punct(c), open.len());
                open.push(false);
                if open.len() > max_nesting {
                    return false;
                }
                run = 0;
                regex_ok = true;
            }
            b')' | b']' | b'}' => {
                run = 0;
                regex_ok = c == b'}';
                visit(Token::Punct(c), open.len().saturating_sub(1));
                if open.pop() == Some(true) && c == b'}' {
                    i += 1;
                    if template(&mut i) {
                        open.push(true);
                        regex_ok = true;
                    } else {
                        regex_ok = false;
                    }
                    continue;
                }
            }
            b'!' | b'~' | b'+' | b'-' => {
                visit(Token::Punct(c), open.len());
                run += 1;
                if run > max_operator_run {
                    return false;
                }
                regex_ok = true;
            }
            c if c.is_ascii_alphanumeric() || c == b'_' || c == b'$' || c >= 0x80 => {
                let word = i;
                while i < b.len()
                    && (b[i].is_ascii_alphanumeric() || matches!(b[i], b'_' | b'$') || b[i] >= 0x80)
                {
                    i += 1;
                }
                run = 0;
                regex_ok = BEFORE_REGEX.contains(&&b[word..i]);
                visit(Token::Word(&b[word..i]), open.len());
                continue;
            }
            _ => {
                visit(Token::Punct(c), open.len());
                run = 0;
                regex_ok = true;
            }
        }
        i += 1;
    }
    true
}

/// Runs `script`; `None` when `deadline` stopped it.
fn run_script(
    script: &Script,
    ctx: &mut Context,
    deadline: Option<Instant>,
) -> Option<Result<JsValue, BoaError>> {
    ctx.set_deadline(deadline);
    let result = script.evaluate(ctx);
    ctx.set_deadline(None);
    match &result {
        Err(e) if matches!(e.as_engine(), Some(EngineError::Interrupted)) => None,
        _ => Some(result),
    }
}

pub(crate) fn convert_error(e: BoaError) -> JsError {
    if let Some(EngineError::RuntimeLimit(l)) = e.as_engine() {
        return JsError::LimitExceeded(match l {
            RuntimeLimitError::LoopIteration => LimitKind::LoopIteration,
            RuntimeLimitError::Recursion => LimitKind::Recursion,
            RuntimeLimitError::StackSize => LimitKind::StackSize,
        });
    }
    if let Some(m) = dom::describe_exception(&e) {
        return JsError::Thrown(origin::clean(m));
    }
    JsError::Thrown(origin::clean(e.to_string()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::thread;

    /// Runs `f` on a thread with an explicit stack so a Rust-stack overflow in the engine would
    /// show up as a test failure of this thread only if it is the engine's fault, not the
    /// harness's (the default test thread has 2 MiB, the main thread 8 MiB).
    fn on_big_stack<R: Send + 'static>(f: impl FnOnce() -> R + Send + 'static) -> R {
        thread::Builder::new()
            .stack_size(8 << 20)
            .spawn(f)
            .unwrap()
            .join()
            .unwrap()
    }

    fn quick() -> JsContext {
        JsContext::new(Limits::default())
    }

    #[test]
    fn both_context_kinds_install_the_web_module_loader() {
        let c = quick();
        let event_loop = EventLoop::new(Limits::default(), LoopLimits::default());
        for context in [&c, event_loop.js()] {
            assert!(
                context
                    .ctx
                    .downcast_module_loader::<modules::WebModuleLoader>()
                    .is_some()
            );
            assert!(!context.has_module_resolver());
        }
    }

    #[test]
    fn standalone_string_compilation_obeys_host_policy() {
        let mut c = quick();
        c.set_eval_allowed(false);
        for src in ["eval('1')", "Function('return 2')()"] {
            assert!(matches!(c.eval(src),Err(JsError::Thrown(m)) if m.contains("EvalError")));
        }
        c.set_eval_allowed(true);
        assert_eq!(c.eval("eval('3')"), Ok(Value::Number(3.0)));
    }

    #[test]
    fn function_constructors_require_the_whole_input() {
        let mut c = quick();
        let cases = r#"
          const constructors = [Function, (async()=>{}).constructor,
            (function*(){}).constructor, (async function*(){}).constructor];
          const syntax = f => {try { f(); return false } catch(e) { return e instanceof SyntaxError }};
          constructors.every(F => syntax(()=>F('return 1 }')) &&
             syntax(()=>new F('x', 'return x } ignored(); {')) &&
             syntax(()=>F('x) trailing', 'return x')) &&
             syntax(()=>F(')', '')) &&
             typeof F('x = () => ({})', 'return x() // }') === 'function')
        "#;
        assert_eq!(c.eval(cases), Ok(Value::Bool(true)));
        c.set_eval_allowed(true);
        assert_eq!(
            c.eval(
                r#"
          syntax(()=>Function('return 1 }')) &&
          syntax(()=>constructors[1]('await 1; }')) &&
          syntax(()=>constructors[2]('yield 1; }')) &&
          syntax(()=>constructors[3]('yield await 1; }')) &&
          Function('return /}/.test("}") && `📐${1}` === "📐1" /* } */')() &&
          (0,eval)('({x: "}"})').x === "}" && eval('if (true) { 1 }') === 1
        "#
            ),
            Ok(Value::Bool(true))
        );
        c.set_eval_allowed(false);
        assert!(
            matches!(c.eval("Function('}')"),Err(JsError::Thrown(m)) if m.contains("EvalError"))
        );
    }

    #[test]
    fn evaluates_values() {
        let mut c = quick();
        assert_eq!(c.eval("1 + 2"), Ok(Value::Number(3.0)));
        assert_eq!(c.eval("'a' + 'b'"), Ok(Value::String("ab".into())));
        assert_eq!(c.eval("1 < 2"), Ok(Value::Bool(true)));
        assert_eq!(c.eval("null"), Ok(Value::Null));
        assert_eq!(c.eval("var x = 1"), Ok(Value::Undefined));
        assert_eq!(c.eval("1.5 * 2"), Ok(Value::Number(3.0)));
        assert_eq!(
            c.eval("[1,2,3].map(x => x * 2).join()"),
            Ok(Value::String("2,4,6".into()))
        );
        assert!(matches!(c.eval("({a: 1})"), Ok(Value::Other(_))));
        assert!(matches!(c.eval("Symbol('s')"), Ok(Value::Other(_))));
    }

    #[test]
    fn state_persists_in_a_context() {
        let mut c = quick();
        c.eval("var n = 40").unwrap();
        assert_eq!(c.eval("n + 2"), Ok(Value::Number(42.0)));
    }

    #[test]
    fn promise_jobs_run() {
        let mut c = quick();
        c.eval("var r = 0; Promise.resolve(5).then(v => { r = v; })")
            .unwrap();
        assert_eq!(c.eval("r"), Ok(Value::Number(5.0)));
    }

    #[test]
    fn no_host_objects() {
        let mut c = quick();
        assert_eq!(
            c.eval("typeof window + typeof document + typeof setTimeout + typeof fetch"),
            Ok(Value::String("undefinedundefinedundefinedundefined".into()))
        );
    }

    #[test]
    fn syntax_errors_are_errors() {
        let mut c = quick();
        assert!(matches!(c.eval("var = ;"), Err(JsError::Syntax(_))));
        assert!(matches!(c.eval("function ("), Err(JsError::Syntax(_))));
        assert_eq!(
            c.eval("1"),
            Ok(Value::Number(1.0)),
            "context usable after a syntax error"
        );
    }

    #[test]
    fn thrown_errors_are_errors() {
        let mut c = quick();
        assert!(
            matches!(c.eval("throw new Error('boom')"), Err(JsError::Thrown(m)) if m.contains("boom"))
        );
        assert!(matches!(
            c.eval("undefinedVariable"),
            Err(JsError::Thrown(_))
        ));
        assert!(matches!(c.eval("null.x"), Err(JsError::Thrown(_))));
        assert!(matches!(c.eval("throw 7"), Err(JsError::Thrown(_))));
    }

    #[test]
    fn source_size_is_capped() {
        let mut c = JsContext::new(Limits {
            max_source_bytes: 16,
            ..Limits::default()
        });
        assert_eq!(c.eval("1+1"), Ok(Value::Number(2.0)));
        assert_eq!(
            c.eval("1+1+1+1+1+1+1+1+1+1"),
            Err(JsError::SourceTooLarge { len: 19, max: 16 })
        );
        // The cap counts bytes, not chars: 6 chars of 3 bytes each.
        assert!(matches!(
            c.eval("'\u{20ac}\u{20ac}\u{20ac}\u{20ac}\u{20ac}\u{20ac}'"),
            Err(JsError::SourceTooLarge { .. })
        ));
        let big = " ".repeat(Limits::default().max_source_bytes + 1);
        assert!(matches!(
            quick().eval(&big),
            Err(JsError::SourceTooLarge { .. })
        ));
    }

    #[test]
    fn infinite_loops_hit_the_loop_limit() {
        for src in [
            "while (true) {}",
            "for (;;) {}",
            "do {} while (true)",
            "for (var i = 0; ; i++) {}",
        ] {
            let mut c = JsContext::new(Limits {
                loop_iteration_limit: 10_000,
                deadline: None,
                ..Limits::default()
            });
            assert_eq!(
                c.eval(src),
                Err(JsError::LimitExceeded(LimitKind::LoopIteration)),
                "{src}"
            );
            assert!(!c.is_poisoned());
            assert_eq!(
                c.eval("1"),
                Ok(Value::Number(1.0)),
                "usable after a limit error: {src}"
            );
        }
    }

    #[test]
    fn loop_limit_cannot_be_caught_by_script() {
        let mut c = JsContext::new(Limits {
            loop_iteration_limit: 1000,
            deadline: None,
            ..Limits::default()
        });
        let r = c.eval(
            "var caught = 0; while (true) { try { while (true) {} } catch (e) { caught++; } }",
        );
        assert_eq!(r, Err(JsError::LimitExceeded(LimitKind::LoopIteration)));
    }

    #[test]
    fn deep_recursion_hits_the_recursion_limit() {
        on_big_stack(|| {
            let mut c = quick();
            for source in [
                "function f(n) { return f(n + 1) + 1; } f(0)",
                "var g = () => g(); g()",
            ] {
                let r = c.eval(source);
                assert!(
                    matches!(&r, Err(JsError::Thrown(m)) if m.starts_with("RangeError")),
                    "{r:?}"
                );
            }
            // As in browsers, script can catch it.
            assert_eq!(
                c.eval("try { f(0) } catch (e) { e instanceof RangeError }"),
                Ok(Value::Bool(true))
            );
            assert_eq!(c.eval("1"), Ok(Value::Number(1.0)));
        });
    }

    #[test]
    fn uncaught_throws_across_a_frame_do_not_exhaust_the_stack() {
        let mut c = JsContext::new(Limits {
            stack_size_limit: 2000,
            ..Limits::default()
        });
        // Each throw left the callee's frame on Boa's stack: about 120 of them exhausted it.
        for _ in 0..2000 {
            assert!(matches!(
                c.eval("(function (a, b, c, d) { throw 1; })(1, 2, 3, 4)"),
                Err(JsError::Thrown(_))
            ));
        }
        assert_eq!(
            c.eval("(function () { return 7; })()"),
            Ok(Value::Number(7.0))
        );
    }

    #[test]
    fn error_stacks_name_their_functions() {
        let mut c = quick();
        let stack = c.eval(
            "function f() { return new Error('x').stack; }\n\
             var caught; try { null.x; } catch (e) { caught = e.stack; }\n\
             f()",
        );
        let Ok(Value::String(stack)) = stack else {
            panic!("{stack:?}")
        };
        assert!(stack.starts_with("Error: x\n    at f ("), "{stack}");
        assert!(stack.contains("    at <eval> ("), "{stack}");
        let Ok(Value::String(caught)) = c.eval("caught") else {
            panic!()
        };
        assert!(caught.contains("    at <eval> ("), "{caught}");
        c.eval("Promise.resolve().then(function g() { caught = new TypeError('t').stack; })")
            .unwrap();
        let Ok(Value::String(reaction)) = c.eval("caught") else {
            panic!()
        };
        assert!(
            reaction.starts_with("TypeError: t\n    at g ("),
            "{reaction}"
        );
        // The accessor looks as before: same name, length, attributes and setter behaviour.
        assert_eq!(
            c.eval(
                "var d = Object.getOwnPropertyDescriptor(Error.prototype, 'stack');\
                 [d.get.name, d.get.length, d.set.name, d.enumerable, d.configurable,\
                  typeof d.get.prototype, d.get.call({})].join()"
            ),
            Ok(Value::String(
                "get stack,0,set stack,false,true,undefined,".into()
            ))
        );
        assert_eq!(
            c.eval("var e = new Error('s'); e.stack = 'mine'; e.stack"),
            Ok(Value::String("mine".into()))
        );
        assert!(matches!(
            c.eval("new d.get()"),
            Err(JsError::Thrown(m)) if m.starts_with("TypeError")
        ));
    }

    #[test]
    fn declarations_before_an_uncaught_throw_stay_global() {
        let mut c = quick();
        let r = c.eval(
            "var a = 1; let b = 2; const k = 3; function f() { return 4; } class C {}\
             (function () { throw new Error('t'); })(); var late = 5;",
        );
        assert!(
            matches!(&r, Err(JsError::Thrown(m)) if m.starts_with("Error: t")),
            "{r:?}"
        );
        assert_eq!(
            c.eval("[a, b, k, f(), typeof C, typeof late, late].join()"),
            Ok(Value::String("1,2,3,4,function,undefined,".into()))
        );
        // Lexical declarations of the failed script are still global, and still not redeclarable.
        assert!(matches!(
            c.eval("let b = 9;"),
            Err(JsError::Syntax(_) | JsError::Thrown(_))
        ));
        assert_eq!(
            c.eval("Object.getOwnPropertyDescriptor(globalThis, 'a').configurable"),
            Ok(Value::Bool(false))
        );
    }

    #[test]
    fn caught_exceptions_keep_their_value_and_position() {
        let mut c = quick();
        assert_eq!(
            c.eval(
                "var e0 = new TypeError('q'); var got;\
                 try { (function () { throw e0; })(); } catch (e) { got = e; }\
                 got === e0 && got.message"
            ),
            Ok(Value::String("q".into()))
        );
        // Uncaught: the description has the script's position, the backtrace its function.
        let r = c.eval("\n  (function f() { throw new Error('y'); })()");
        let Err(JsError::Thrown(m)) = r else {
            panic!("{r:?}")
        };
        assert!(m.starts_with("Error: y\n    at f (unknown at :2:"), "{m}");
        assert!(m.contains("at f ("), "{m}");
    }

    #[test]
    fn recursion_through_native_callbacks_is_limited() {
        on_big_stack(|| {
            let mut c = quick();
            let r = c.eval("function f() { return [1].map(f); } f()");
            assert!(
                matches!(
                    r,
                    Err(JsError::LimitExceeded(LimitKind::Recursion)) | Err(JsError::Thrown(_))
                ),
                "{r:?}"
            );
        });
    }

    #[test]
    fn stack_size_limit_stops_value_stack_growth() {
        on_big_stack(|| {
            // Recursion allowed far past the stack limit, so the value stack trips first.
            let mut c = JsContext::new(Limits {
                stack_size_limit: 1024,
                recursion_limit: 100_000,
                ..Limits::default()
            });
            let r = c.eval("function f(a, b, c, d) { return f(a, b, c, d) + 1; } f(1, 2, 3, 4)");
            assert!(matches!(r, Err(JsError::Thrown(_))), "{r:?}");
            assert_eq!(c.eval("2"), Ok(Value::Number(2.0)));
        });
    }

    #[test]
    fn string_growth_is_bounded() {
        on_big_stack(|| {
            let mut c = quick();
            let r = c.eval("var s = 'abcdefgh'; while (true) { s += s; }");
            assert!(
                matches!(&r, Err(JsError::Thrown(m)) if m.starts_with("RangeError")),
                "{r:?}"
            );
            assert_eq!(c.eval("1"), Ok(Value::Number(1.0)));
        });
    }

    #[test]
    fn array_growth_is_bounded_by_the_loop_limit() {
        on_big_stack(|| {
            let mut c = JsContext::new(Limits {
                loop_iteration_limit: 20_000,
                ..Limits::default()
            });
            let r = c.eval("var a = []; while (true) { a.push(a.length); }");
            assert_eq!(r, Err(JsError::LimitExceeded(LimitKind::LoopIteration)));
            let Ok(Value::Number(length)) = c.eval("a.length") else {
                panic!()
            };
            assert!((10_000.0..40_000.0).contains(&length), "{length}");
        });
    }

    #[test]
    fn deadline_stops_a_loop_without_a_loop_limit() {
        let mut c = JsContext::new(Limits {
            loop_iteration_limit: u64::MAX,
            deadline: Some(Duration::from_millis(100)),
            ..Limits::default()
        });
        let t = Instant::now();
        assert_eq!(c.eval("while (true) {}"), Err(JsError::DeadlineExceeded));
        assert!(
            t.elapsed() < Duration::from_secs(5),
            "took {:?}",
            t.elapsed()
        );
        assert!(c.is_poisoned());
        assert_eq!(c.eval("1"), Err(JsError::Poisoned));
    }

    #[test]
    fn deadline_stops_an_expensive_loop_that_is_not_infinite() {
        let mut c = JsContext::new(Limits {
            loop_iteration_limit: u64::MAX,
            deadline: Some(Duration::from_millis(50)),
            ..Limits::default()
        });
        assert_eq!(
            c.eval("var x = 0; for (var i = 0; i < 4e9; i++) { x += i; }"),
            Err(JsError::DeadlineExceeded)
        );
    }

    #[test]
    fn deadline_none_with_loop_limit_still_stops() {
        let mut c = JsContext::new(Limits {
            loop_iteration_limit: 100,
            deadline: None,
            ..Limits::default()
        });
        assert!(matches!(
            c.eval("while(1){}"),
            Err(JsError::LimitExceeded(LimitKind::LoopIteration))
        ));
    }

    #[test]
    fn a_fast_script_is_not_cut_by_the_deadline() {
        let mut c = quick();
        assert_eq!(
            c.eval("var t = 0; for (var i = 0; i < 1000; i++) t += i; t"),
            Ok(Value::Number(499_500.0))
        );
    }

    #[test]
    fn deeply_nested_source_is_refused_before_parsing() {
        // Without the guard Boa's parser overflows the native stack (an abort, not a panic) at a
        // few dozen levels on a 2 MiB thread, so this is checked on the default test thread.
        let depth = 20_000;
        for (open, close) in [
            ("(", ")"),
            ("[", "]"),
            ("({a:", "})"),
            ("(function(){return ", "})()"),
        ] {
            let src = format!("{}1{}", open.repeat(depth), close.repeat(depth));
            assert_eq!(quick().eval(&src), Err(JsError::TooDeeplyNested), "{open}");
        }
        let unary = format!("{}1", "!".repeat(100_000));
        assert_eq!(quick().eval(&unary), Err(JsError::TooDeeplyNested));
        let spaced = format!("{}1", "- ".repeat(100_000));
        assert_eq!(quick().eval(&spaced), Err(JsError::TooDeeplyNested));
    }

    #[test]
    fn deep_nesting_runs_or_is_a_syntax_error_on_a_worker_stack() {
        // Workers run on 64 MiB threads, the smallest that script runs on. A stack overflow would
        // abort the test process.
        thread::Builder::new()
            .stack_size(64 << 20)
            .spawn(|| {
                let limits = Limits::default();
                // The parser uses 1 MiB of a stack whose size it was not told. That is enough
                // for 600 brackets of every construct in an optimised build; the frames of an
                // unoptimised one on Windows are so large that it ends short of 256.
                let runs = if cfg!(all(windows, debug_assertions)) {
                    128
                } else {
                    256
                };
                // The brackets each construct opens per level.
                for (open, close, per_level) in [
                    ("({a:", "})", 2),
                    ("(function(){return ", "})()", 2),
                    ("(", ")", 1),
                    ("[", "]", 1),
                    ("f(", ")", 1),
                    ("{a:", "}", 1),
                    ("`${", "}`", 1),
                ] {
                    for brackets in [128, 256, 512, limits.max_nesting] {
                        let depth = brackets / per_level;
                        let src = format!(
                            "function f(x) {{ return x }} var x = {}1{}",
                            open.repeat(depth),
                            close.repeat(depth)
                        );
                        assert!(check_nesting(&src, limits.max_nesting, 8), "{open}");
                        let result = JsContext::new(limits).eval(&src);
                        assert!(
                            result.is_ok()
                                || brackets > runs
                                    && result
                                        .as_ref()
                                        .is_err_and(|e| e.to_string().contains("stack overflow")),
                            "{open} {brackets}: {result:?}"
                        );
                    }
                }
            })
            .unwrap()
            .join()
            .unwrap();
    }

    #[test]
    fn nesting_guard_allows_ordinary_code() {
        assert!(check_nesting("f(g(h([1, {a: (2)}])))", 8, 8));
        assert!(check_nesting("a = -b + -c; x = !!y; i++; j--", 8, 8));
        assert!(!check_nesting("((((((((((", 8, 8));
        assert!(!check_nesting("!!!!!!!!!!", 8, 8));
        // Closers pop, so long sequences of balanced groups are fine.
        assert!(check_nesting(&"(a)".repeat(10_000), 2, 8));
    }

    #[test]
    fn nesting_guard_skips_strings_templates_comments_and_regexps() {
        let deep = "((((((((((";
        for quiet in [
            format!("x = '{deep}' + \"{deep}\""),
            format!("x = `{deep}`"),
            format!("// {deep}\nx = 1"),
            format!("/* {deep} */ x = 1"),
            format!("x = /{deep}/.test(y)"),
            format!("x = /[/]{deep}/g"),
            format!("return /\\/{deep}/"),
            format!("x = '\\'{deep}'"),
            "// ------------------------------\nx = 1".into(),
        ] {
            assert!(check_nesting(&quiet, 8, 8), "{quiet}");
        }
        for loud in [
            // Division, not a regular expression: what follows is code.
            format!("x = a / 2 + {deep} / 3"),
            format!("x = (a) / 2 {deep}"),
            // A template substitution is code and nests.
            "x = `${(((`${((((((`}`}`".into(),
            // A string ends at a line break, so a stray quote hides at most its line.
            format!("x = '\n{deep}"),
        ] {
            assert!(!check_nesting(&loud, 8, 8), "{loud}");
        }
        // Template text after a substitution is skipped again.
        assert!(check_nesting(&format!("x = `${{a}}{deep}`"), 8, 8));
    }
}
