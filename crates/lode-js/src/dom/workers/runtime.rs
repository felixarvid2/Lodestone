//! One isolated executor for each admitted classic worker. Cancellation wakes the waiter
//! immediately. The owning thread drops the engine before returning its slot.
use super::{
    realm::{Host, Link},
    *,
};
use crate::{
    ConsoleLevel, EventLoop, JsError, LimitKind, Limits, LoopLimits, TaskReport,
    dom::{
        HostEvent, HostTarget,
        navigation::{Navigation, Position},
        windows::MessageEventInit,
    },
    event_loop::ScriptLocation,
};
use boa_engine::{Script as Code, Source as Text, js_string, property::Attribute};
use std::{
    panic::{AssertUnwindSafe, catch_unwind},
    time::{Instant, SystemTime},
};

/// Longest wait of `importScripts` for one script.
const IMPORT_WAIT: Duration = Duration::from_secs(60);

/// What a worker takes from its page besides its script.
pub(super) struct Setup {
    pub(super) name: String,
    pub(super) limits: Limits,
    pub(super) secure: bool,
    pub(super) online: bool,
    pub(super) agent: Option<&'static str>,
}

/// What `importScripts` needs to know.
struct Imports {
    limits: Limits,
    allowed: bool,
    origin: String,
    next: Cell<u64>,
}

fn link(ctx: &Context) -> JsResult<Rc<Link>> {
    Ok(ctx.get_data::<Realm>().ok_or_else(illegal)?.0.clone())
}

fn post(_: &JsValue, args: &[JsValue], ctx: &mut Context) -> JsResult<JsValue> {
    let link = link(ctx)?;
    let s = events::shared_of(ctx)?;
    let packet = Packet::reserve(&link.pipe.budget)
        .ok_or_else(|| s.exc("QuotaExceededError", "Too many messages wait"))?;
    let value = args.first().cloned().unwrap_or_default();
    let list = args.get(1).cloned().unwrap_or_default();
    let message = channels::copy(&s, &value, &list, None, packet.bytes, ctx)?;
    link.post(None, packet.fill(message));
    Ok(JsValue::undefined())
}

fn close(_: &JsValue, _: &[JsValue], ctx: &mut Context) -> JsResult<JsValue> {
    link(ctx)?.pipe.stop(false);
    Ok(JsValue::undefined())
}

/// `importScripts` with its URLs as strings: fetches every script, then runs them in order.
fn import(_: &JsValue, args: &[JsValue], ctx: &mut Context) -> JsResult<JsValue> {
    let link = link(ctx)?;
    let s = events::shared_of(ctx)?;
    let data = ctx.get_data::<Rc<Imports>>().ok_or_else(illegal)?.clone();
    if args.is_empty() {
        return Ok(JsValue::undefined());
    }
    if !data.allowed {
        let message = "This document requires 'TrustedScriptURL' assignment.";
        return Err(boa_engine::JsNativeError::typ()
            .with_message(message)
            .into());
    }
    let mut urls = vec![];
    for raw in args {
        let raw = raw.to_string(ctx)?.to_std_string_lossy();
        let url = navigation::request_url(&s, &raw);
        urls.push(url.map_err(|_| s.exc("SyntaxError", "Invalid script URL"))?);
    }
    let network = || s.exc("NetworkError", "The script could not be loaded");
    let mut scripts = vec![];
    for url in urls {
        let ticket = data.next.get();
        data.next.set(ticket + 1);
        // The wait is the network's, not the script's.
        let start = Instant::now();
        let answer = link.pipe.import(ticket, url, IMPORT_WAIT);
        crate::event_loop::extend_deadline(ctx, start.elapsed());
        scripts.push(answer.ok_or_else(network)?);
    }
    for script in scripts {
        let limits = &data.limits;
        if script.text.len() > limits.max_source_bytes
            || !crate::check_nesting(&script.text, limits.max_nesting, limits.max_operator_run)
        {
            return Err(network());
        }
        let muted = script.url.origin().ascii_serialization() != data.origin
            && script.url.scheme() != "data";
        let location = ScriptLocation {
            filename: Rc::from(script.url.as_str()),
            muted,
        };
        let old = crate::origin::set_current(ctx, Some(location));
        let text = Text::from_bytes(script.text.as_bytes());
        let path = crate::origin::script_path(ctx);
        let code = match &path {
            Some(path) => Code::parse(text.with_path(path), None, ctx),
            None => Code::parse(text, None, ctx),
        };
        let done = code.and_then(|code| code.evaluate(ctx));
        crate::origin::set_current(ctx, old);
        match done {
            // The error of another origin's script says nothing about it.
            Err(e) if muted && e.as_engine().is_none() => return Err(network()),
            done => done?,
        };
    }
    Ok(JsValue::undefined())
}

pub(super) fn launch(pipe: Arc<Pipe>, slot: Slot, source: Source, setup: Setup) {
    let owner = pipe.clone();
    let spawned = std::thread::Builder::new()
        .name("lode-dedicated".into())
        .stack_size(64 << 20)
        .spawn(move || guarded(&pipe, slot, || run(&pipe, source, setup)));
    if spawned.is_err() {
        owner.finish(true)
    }
}

fn guarded(pipe: &Pipe, slot: Slot, task: impl FnOnce() -> bool) {
    let ok = catch_unwind(AssertUnwindSafe(task)).unwrap_or(false);
    drop(slot);
    pipe.finish(!ok);
}

/// The context of a worker: a page's over an empty document, less what only windows have.
fn realm(link: &Rc<Link>, source: &Source, setup: &Setup) -> Result<EventLoop, JsError> {
    let mut el = EventLoop::new(setup.limits, LoopLimits::default());
    if let Ok(now) = SystemTime::now().duration_since(SystemTime::UNIX_EPOCH) {
        el.set_time_origin(now.as_secs_f64() * 1000.0);
    }
    let js = el.js_mut();
    js.ctx.insert_data(Realm(link.clone()));
    js.ctx.insert_data(Rc::new(Imports {
        limits: setup.limits,
        allowed: source.imports,
        origin: source.origin.clone(),
        next: Cell::new(0),
    }));
    if let Some(agent) = setup.agent {
        js.set_user_agent(agent);
    }
    js.set_secure_context(setup.secure);
    js.set_online(setup.online);
    let pipe = link.pipe.clone();
    js.install_console(Rc::new(move |level, text| {
        pipe.send(Out::Log(level, text));
    }))?;
    let names = lazy::capture(&mut js.ctx, "Object.getOwnPropertyNames(globalThis)")
        .map_err(crate::convert_error)?;
    js.attach_document(Rc::default())?;
    let host = Rc::new(Host(link.clone()));
    js.attach_fetch(host.clone())?;
    let position = Position {
        index: 0,
        length: 1,
        state: None,
        manual: false,
    };
    js.attach_navigation(Rc::new(RefCell::new(Navigation::new(
        source.url.clone(),
        position,
        |_, url| url.clone(),
        |_, _| false,
        |_, _, _| {},
    ))))?;
    js.attach_windows(host)?;
    let ctx = &mut js.ctx;
    (|| {
        for (name, value) in [
            (js_string!("__lodeKeep"), names),
            (
                js_string!("__lodeName"),
                JsString::from(setup.name.as_str()).into(),
            ),
            (
                js_string!("__lodeOrigin"),
                JsString::from(source.origin.as_str()).into(),
            ),
        ] {
            ctx.register_global_property(name, value, Attribute::CONFIGURABLE)?;
        }
        super::super::platform::factory(ctx, include_str!("scope.js"), &[post, close, import])
    })()
    .map_err(crate::convert_error)?;
    el.js_mut().set_eval_allowed(source.eval);
    Ok(el)
}

/// Runs a worker to its end. `false` when it could not start; what ends a running worker is
/// reported to its page like its other errors.
fn run(pipe: &Arc<Pipe>, source: Source, setup: Setup) -> bool {
    let link = Rc::new(Link::new(pipe.clone(), source.guards));
    if pipe.cancelled() {
        return true;
    }
    let Ok(mut el) = realm(&link, &source, &setup) else {
        return false;
    };
    let start = Instant::now();
    el.follow_time(start);
    let mut worker = Worker {
        el,
        link,
        url: source.url.as_str().into(),
        start,
    };
    if pipe.cancelled() {
        return true;
    }
    if !worker.turn(|el| el.run_script_now(&source.text).ok()) {
        return true;
    }
    drop(source);
    loop {
        if pipe.closing() {
            return true;
        }
        // One of each kind in turn, so that none of them starves another.
        let mut ran = false;
        if let Some(item) = pipe.poll() {
            ran = true;
            if !worker.item(item) {
                return true;
            }
        }
        if !pipe.closing()
            && let Some(message) = worker.link.next_message()
        {
            ran = true;
            if !worker.message(message) {
                return true;
            }
        }
        let mut task = false;
        if !pipe.closing()
            && !worker.turn(|el| {
                let report = el.run_next_task();
                task = report.is_some();
                report
            })
        {
            return true;
        }
        if ran || task || worker.link.has_message() {
            continue;
        }
        let now = Duration::from_millis(worker.el.now());
        let due = worker.el.next_timer_due().map(Duration::from_millis);
        if let Some(item) = pipe.wait(due.map(|due| due.saturating_sub(now)))
            && !worker.item(item)
        {
            return true;
        }
    }
}

struct Worker {
    el: EventLoop,
    link: Rc<Link>,
    url: Rc<str>,
    start: Instant,
}

impl Worker {
    /// Runs one task and reports what came of it. `false` when the worker cannot go on.
    fn turn(&mut self, task: impl FnOnce(&mut EventLoop) -> Option<TaskReport>) -> bool {
        self.el
            .set_time_micros(self.start.elapsed().as_micros() as u64);
        let url = self.url.clone();
        let report = self.el.with_script_location(&url, false, task);
        let shown = report.is_none_or(|report| self.outcome(report.result.map(|_| ())));
        let observed = self.el.js_mut().flush_timeline();
        shown && observed.is_none_or(|result| self.outcome(result.map(|_| ())))
    }

    fn outcome(&mut self, result: Result<(), JsError>) -> bool {
        let reports = self.el.js_mut().take_event_reports();
        for message in reports.errors {
            self.error(message);
        }
        for message in self.el.take_unhandled_rejections() {
            let message = format!("Uncaught (in promise) {message}");
            self.link.pipe.send(Out::Log(ConsoleLevel::Error, message));
        }
        let Err(e) = result else {
            return !self.el.is_poisoned();
        };
        self.error(e.to_string());
        let ends = matches!(
            e,
            JsError::DeadlineExceeded
                | JsError::Poisoned
                | JsError::LimitExceeded(
                    LimitKind::LoopIteration
                        | LimitKind::MicrotaskQueue
                        | LimitKind::MicrotaskCount
                )
        );
        !ends && !self.el.is_poisoned()
    }

    fn error(&self, message: String) {
        self.link
            .pipe
            .send(Out::Error(message, self.url.to_string()));
    }

    fn message(&mut self, data: Message) -> bool {
        let mut event = HostEvent::new("message", false, false);
        event.message = Some(MessageEventInit {
            data,
            origin: String::new(),
            source: None,
        });
        let result = self.el.js_mut().dispatch_event(HostTarget::Window, &event);
        self.outcome(result.map(|_| ()))
    }

    fn item(&mut self, item: Item) -> bool {
        self.el
            .set_time_micros(self.start.elapsed().as_micros() as u64);
        match item {
            Item::Message(mut packet) => packet.data.take().is_none_or(|message| {
                self.link.arrive(message.ports());
                self.message(message)
            }),
            Item::Port(key, mut packet) => {
                if let Some(message) = packet.data.take() {
                    self.link.receive(key, message);
                }
                true
            }
            Item::Fetched(done) => {
                !self.link.settle(done.id) || self.turn(|el| el.deliver_fetch(done).ok())
            }
            Item::Progress(progress) => self.turn(|el| el.deliver_fetch_progress(progress).ok()),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn executor_panic_is_terminal_and_releases_capacity() {
        let budget = Budget::default();
        let pipe = Pipe::new(budget.clone(), Arc::new(|| {}));
        let _other: Vec<_> = (1..MAX_WORKERS)
            .map(|_| budget.reserve().unwrap())
            .collect();
        guarded(&pipe, budget.reserve().unwrap(), || panic!("worker fault"));
        assert!(matches!(pipe.take(1), Some(Delivery::End(1, true))));
        assert!(budget.reserve().is_some());
    }

    #[test]
    fn a_tighter_creator_deadline_ends_the_turn() {
        let setup = Setup {
            name: String::new(),
            limits: Limits {
                deadline: Some(Duration::ZERO),
                budget: 1,
                ..Default::default()
            },
            secure: true,
            online: true,
            agent: None,
        };
        let program = Source {
            text: "for(let i=0;i<10000;i++); close()".into(),
            url: Url::parse("https://a.test/worker.js").unwrap(),
            origin: "https://a.test".into(),
            eval: false,
            imports: true,
            guards: fetch::Guards {
                normalize: |_| Ok(()),
                safelisted: |_| true,
            },
        };
        let pipe = Arc::new(Pipe::new(Budget::default(), Arc::new(|| {})));
        std::thread::Builder::new()
            .stack_size(64 << 20)
            .spawn(move || {
                assert!(run(&pipe, program, setup));
                pipe.finish(false);
                let stopped = JsError::DeadlineExceeded.to_string();
                assert!(matches!(
                    pipe.take(1),
                    Some(Delivery::Out(1, Out::Error(message, _))) if message == stopped
                ));
                assert!(matches!(pipe.take(1), Some(Delivery::End(1, false))));
            })
            .unwrap()
            .join()
            .unwrap();
    }
}
