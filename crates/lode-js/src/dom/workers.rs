//! Dedicated workers, classic and module. Every bridge belongs to exactly one document
//! context and disappears with it. No page object is sent to another thread.
//!
//! A worker's context has the bindings of a page over an empty document, less what only windows
//! have (`workers/scope.js`). What it needs from outside its thread, its page does for it: see
//! `docs/design/DEDICATED_WORKERS.md`.
mod fonts;
mod graph;
mod pipe;
mod realm;
mod runtime;
use super::{
    Shared, channels,
    errors::exception,
    events, fetch, illegal, lazy, navigation, trusted, web,
    windows::{Message, host_of},
};
use boa_engine::{Context, JsObject, JsResult, JsString, JsValue, object::builtins::JsArray};
pub use pipe::Budget;
use pipe::{Item, Moved, Out, Packet, Pipe, Slot};
use realm::Use;
pub(super) use realm::{Realm, fetched, progress, socket_event, source_event};
use std::{
    cell::{Cell, RefCell},
    collections::{HashMap, VecDeque},
    rc::Rc,
    sync::Arc,
    time::Duration,
};
use url::Url;

const MAX_WORKERS: usize = 4;
/// UTF-16 units of a worker's name.
const MAX_NAME: usize = 1024;
pub(super) struct Messages(pub JsObject);

/// How far a worker is on its way to its script.
enum Start {
    /// A URL of the document's own store.
    Blob(String),
    /// To be fetched by the next task.
    Network(Url),
    Loading,
    /// The response, or nothing when it failed or may not run.
    Loaded(Option<fetch::Response>),
}

struct Route {
    id: u32,
    name: String,
    start: Option<(Start, Slot)>,
    /// The module map key of a module worker's script: its URL without the fragment.
    module: Option<String>,
    /// The credentials mode of its module requests.
    credentials: &'static str,
    pipe: Arc<Pipe>,
}

impl Drop for Route {
    fn drop(&mut self) {
        self.pipe.stop(true);
    }
}

enum Delivery {
    Out(u32, Out),
    End(u32, bool),
    Load(u32, Url),
}

struct Owner {
    budget: Budget,
    wake: Arc<dyn Fn() + Send + Sync>,
    next: Cell<u32>,
    routes: RefCell<VecDeque<Route>>,
    delivery: RefCell<Option<Delivery>>,
    /// The page's requests that are for a worker.
    requests: RefCell<HashMap<u64, (u32, Use)>>,
    /// The page's WebSockets that are for a worker, with the number of each there.
    sockets: RefCell<HashMap<u64, (u32, u64)>>,
    /// Their events, and those of EventSources, that a worker had no room for.
    waiting: RefCell<VecDeque<(u32, realm::Held, realm::Event)>>,
    /// The page's ports that a worker holds, with the key of each there.
    ports: RefCell<HashMap<u64, (u32, u64)>>,
}

impl Owner {
    fn credentials(&self, id: u32) -> String {
        let routes = self.routes.borrow();
        let found = routes.iter().find(|r| r.id == id);
        found.map_or("same-origin", |r| r.credentials).into()
    }

    fn pipe(&self, id: u32) -> Option<Arc<Pipe>> {
        let routes = self.routes.borrow();
        routes.iter().find(|r| r.id == id).map(|r| r.pipe.clone())
    }

    /// The worker `id` holds the port `port` of this window as `key`.
    fn lend(&self, s: &Shared, port: u64, id: u32, key: u64) {
        self.ports.borrow_mut().insert(port, (id, key));
        if let Some(h) = host_of(s) {
            h.start_port(port)
        }
    }

    /// Takes back the port that the worker `id` knows as `key`.
    fn port(&self, id: u32, key: u64) -> Option<u64> {
        let ports = self.ports.borrow();
        ports
            .iter()
            .find(|(_, v)| **v == (id, key))
            .map(|(&p, _)| p)
    }

    /// Ends the requests and closes the ports of a worker that is gone.
    fn retire(&self, id: u32, ctx: &Context) {
        self.waiting.borrow_mut().retain(|(worker, from, _)| {
            if *worker == id {
                realm::hold(ctx, *from, false)
            }
            *worker != id
        });
        let requests: Vec<_> = self
            .requests
            .borrow_mut()
            .extract_if(|_, (worker, _)| *worker == id)
            .collect();
        if let Some(host) = fetch::host_of(ctx) {
            for (request, _) in requests {
                host.abort(request)
            }
            let sockets: Vec<_> = self
                .sockets
                .borrow_mut()
                .extract_if(|_, (worker, _)| *worker == id)
                .collect();
            for (socket, _) in sockets {
                host.close_socket(socket, Some((1001, String::new())))
            }
        }
        let ports: Vec<_> = self
            .ports
            .borrow_mut()
            .extract_if(|_, (worker, _)| *worker == id)
            .collect();
        if let Some(host) = events::shared_of(ctx).ok().and_then(|s| host_of(&s)) {
            for (port, _) in ports {
                host.close_port(port)
            }
        }
    }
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
    let name = args.get(1).and_then(JsValue::as_string).unwrap_or_default();
    let module = args.get(2).is_some_and(JsValue::to_boolean);
    let credentials = args.get(3).and_then(JsValue::as_string);
    let credentials = match credentials.map(|s| s.to_std_string_lossy()).as_deref() {
        Some("include") => "include",
        Some("omit") => "omit",
        _ => "same-origin",
    };
    let proto = web::exception_proto(ctx)?;
    let limit = navigation::MAX_URL_BYTES;
    if raw.len() > limit || name.len() > MAX_NAME {
        return Err(quota(&proto));
    }
    let url = raw.to_std_string_lossy();
    if url.len() > limit {
        return Err(quota(&proto));
    }
    let blob = (url.get(..5)).is_some_and(|s| s.eq_ignore_ascii_case("blob:"));
    let first = if blob {
        Start::Blob(url)
    } else {
        Start::Network(
            navigation::request_url(&*events::shared_of(ctx)?, &url)
                .map_err(|_| exception(&proto, "SyntaxError", "Invalid worker URL"))?,
        )
    };
    let module = module.then(|| {
        let parsed = match &first {
            Start::Blob(url) => Url::parse(url).ok(),
            Start::Network(url) => Some(url.clone()),
            _ => None,
        };
        parsed.map_or_else(String::new, |mut url| {
            url.set_fragment(None);
            url.into()
        })
    });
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
        name: name.to_std_string_lossy(),
        start: Some((first, slot)),
        module,
        credentials,
        pipe: Arc::new(Pipe::new(owner.budget.clone(), owner.wake.clone())),
    });
    owner.next.set(id);
    Ok(id.into())
}

fn id_of(args: &[JsValue]) -> JsResult<u32> {
    Ok(args
        .first()
        .and_then(JsValue::as_number)
        .ok_or_else(illegal)? as u32)
}

fn post(_: &JsValue, args: &[JsValue], ctx: &mut Context) -> JsResult<JsValue> {
    let id = id_of(args)?;
    let owner = owner(ctx)?;
    // Cloning a message may run getters which terminate this very worker.
    if let Some(pipe) = owner.pipe(id) {
        let list = args.get(2).cloned().unwrap_or_default();
        let s = events::shared_of(ctx)?;
        let packet = Packet::reserve(&owner.budget)
            .ok_or_else(|| s.exc("QuotaExceededError", "Too many messages wait"))?;
        let value = args.get(1).ok_or_else(illegal)?;
        let message = channels::copy(&s, value, &list, None, packet.bytes, ctx)?;
        for &port in message.ports() {
            owner.lend(&s, port, id, port);
        }
        pipe.push(Item::Message(packet.fill(message)));
    }
    Ok(JsValue::undefined())
}

fn terminate(_: &JsValue, args: &[JsValue], ctx: &mut Context) -> JsResult<JsValue> {
    let id = id_of(args)?;
    let owner = owner(ctx)?;
    owner.routes.borrow_mut().retain(|r| r.id != id);
    owner.retire(id, ctx);
    Ok(JsValue::undefined())
}

/// A message for a port of this window that a worker holds.
pub(super) fn forward(s: &Shared, ctx: &Context, port: u64, message: &Message) {
    let Ok(owner) = owner(ctx) else { return };
    let Some((id, key)) = owner.ports.borrow().get(&port).copied() else {
        return;
    };
    let (Some(pipe), Some(host)) = (owner.pipe(id), host_of(s)) else {
        return;
    };
    let ports = message.ports();
    if !ports.is_empty() && !host.receive_ports(ports) {
        return;
    }
    for &port in ports {
        owner.lend(s, port, id, port);
    }
    if let Some(packet) = Packet::of(&owner.budget, message.clone()) {
        pipe.push(Item::Port(key, packet));
    }
}

/// Makes a request of this document for the worker `id`.
fn request(s: &Shared, ctx: &Context, id: u32, mut request: fetch::Request, purpose: Use) {
    let Ok(owner) = owner(ctx) else { return };
    let started = (|| {
        let host = fetch::host_of(ctx)?;
        // Only a font of ours can be at a `data:` URL, and there is nothing to normalize in one.
        let font = request.script == Some(fetch::WorkerScript::Font);
        if !(font && request.url.scheme() == "data") {
            host.normalize(&mut request).ok()?;
        }
        let source = navigation::document_url(s)?;
        host.start(&*s.doc().ok()?, &source, request).ok()
    })();
    if let Some(started) = started {
        owner.requests.borrow_mut().insert(started, (id, purpose));
        return;
    }
    let routes = &mut owner.routes.borrow_mut();
    let Some(route) = routes.iter_mut().find(|r| r.id == id) else {
        return;
    };
    match purpose {
        Use::Source(_) => {}
        Use::Fetch(id) => route.pipe.push(Item::Fetched(fetch::Completion {
            id,
            result: Err(fetch::Failure::Network),
            timing: None,
        })),
        Use::Import(ticket) => route.pipe.imported(ticket, None),
        Use::Module(ticket) => route.pipe.push(Item::Module(ticket, None)),
        Use::Main => {
            if let Some((start, _)) = &mut route.start {
                *start = Start::Loaded(None)
            }
        }
    }
}

fn script(url: Url, script: fetch::WorkerScript) -> fetch::Request {
    fetch::Request {
        url,
        method: "GET".into(),
        headers: vec![],
        body: None,
        mode: match script {
            fetch::WorkerScript::Main => "same-origin",
            fetch::WorkerScript::Import => "no-cors",
            fetch::WorkerScript::Font => "cors",
        }
        .into(),
        credentials: "same-origin".into(),
        referrer_policy: String::new(),
        use_cors_preflight: false,
        redirect: fetch::RedirectMode::Follow,
        progress: false,
        script: Some(script),
    }
}

/// Does what a worker asked for. Script has a part in messages, errors and ends only.
fn take(_: &JsValue, _: &[JsValue], ctx: &mut Context) -> JsResult<JsValue> {
    let owner = owner(ctx)?;
    let Some(task) = owner.delivery.borrow_mut().take() else {
        return Ok(JsValue::undefined());
    };
    let s = events::shared_of(ctx)?;
    let text = |s: String| JsValue::from(JsString::from(s));
    let fields = match task {
        Delivery::Out(id, Out::Post(key, packet, moved)) => {
            let ports: Vec<u64> = moved
                .into_iter()
                .filter_map(|port| match port {
                    Moved::Held(key) => {
                        let port = owner.port(id, key)?;
                        owner.ports.borrow_mut().remove(&port);
                        Some(port)
                    }
                    Moved::New(key) => {
                        let (here, there) = host_of(&s)?.open_ports(None)?;
                        owner.lend(&s, there, id, key);
                        Some(here)
                    }
                })
                .collect();
            let graph = packet.data.as_ref().ok_or_else(illegal)?;
            let wanted = graph.ports().len();
            let message = graph.clone().with(ports);
            if message.ports().len() != wanted {
                return Ok(JsValue::undefined());
            }
            if let Some(key) = key {
                if let (Some(port), Some(host)) = (owner.port(id, key), host_of(&s)) {
                    host.send_port(port, message)
                }
                return Ok(JsValue::undefined());
            }
            let ports = channels::adopt(&s, message.ports(), ctx)?;
            let data = message.read(&ports, ctx)?;
            let ports = JsArray::from_iter(ports.into_iter().map(JsValue::from), ctx);
            [id.into(), 0.into(), data, ports.into()]
        }
        Delivery::Out(_, Out::ClosePort(_)) | Delivery::Out(_, Out::Abort(_)) => {
            unreachable!("handled in `poll_workers`")
        }
        Delivery::Out(id, Out::Source(number, url, with_credentials)) => {
            realm::source(&s, ctx, id, number, url, with_credentials);
            return Ok(JsValue::undefined());
        }
        Delivery::Out(id, Out::Socket(number, op, _charge)) => {
            realm::socket(&s, ctx, id, number, op);
            return Ok(JsValue::undefined());
        }
        Delivery::Out(id, Out::Fetch(number, wanted)) => {
            request(&s, ctx, id, wanted, Use::Fetch(number));
            return Ok(JsValue::undefined());
        }
        Delivery::Out(id, Out::Import(ticket, url)) => {
            let wanted = script(url, fetch::WorkerScript::Import);
            request(&s, ctx, id, wanted, Use::Import(ticket));
            return Ok(JsValue::undefined());
        }
        Delivery::Out(id, Out::Module(ticket, url)) => {
            // A module is read by the worker's script, so another origin has to allow it.
            let mut wanted = script(url, fetch::WorkerScript::Import);
            wanted.mode = "cors".into();
            wanted.credentials = owner.credentials(id);
            request(&s, ctx, id, wanted, Use::Module(ticket));
            return Ok(JsValue::undefined());
        }
        Delivery::Load(id, url) => {
            let mut wanted = script(url, fetch::WorkerScript::Main);
            wanted.credentials = owner.credentials(id);
            request(&s, ctx, id, wanted, Use::Main);
            return Ok(JsValue::undefined());
        }
        Delivery::Out(_, Out::Log(level, line)) => {
            crate::console::relay(ctx, level, line);
            return Ok(JsValue::undefined());
        }
        Delivery::Out(id, Out::Error(message, file)) => {
            // The event says what was thrown, the console also where.
            let short = message.split("\n    at ").next().unwrap_or_default();
            let fields = [id.into(), 1.into(), text(short.into()), text(file)];
            let fields = fields.into_iter().chain([text(message)]);
            return Ok(JsArray::from_iter(fields, ctx).into());
        }
        Delivery::End(id, error) => {
            owner.retire(id, ctx);
            [id.into(), 2.into(), error.into(), JsValue::undefined()]
        }
    };
    Ok(JsArray::from_iter(fields, ctx).into())
}

/// An error that no listener in the page took care of.
fn uncaught(_: &JsValue, args: &[JsValue], ctx: &mut Context) -> JsResult<JsValue> {
    if let Some(line) = args.first().and_then(JsValue::as_string) {
        crate::console::relay(ctx, crate::ConsoleLevel::Error, line.to_std_string_lossy());
    }
    Ok(JsValue::undefined())
}

pub(super) static BINDING: lazy::Binding = lazy::Binding {
    source: include_str!("workers/page.js"),
    hooks: &[
        start,
        post,
        terminate,
        take,
        uncaught,
        super::event_handlers::target_handler,
    ],
};

/// The script of a worker, for the host to admit.
#[derive(Debug)]
pub enum Script {
    /// The `blob:` URL that the page gave, and whether it is run as a module, which has to say that
    /// it is JavaScript.
    Blob(String, bool),
    /// The response to a request with [`fetch::Request::script`].
    Fetched(fetch::Response),
}

/// A script admitted by the host: from the creator's document-local store, or fetched under the
/// creator's policy.
#[derive(Debug)]
pub struct Source {
    /// The decoded script.
    pub text: String,
    /// The script's URL, after redirects.
    pub url: Url,
    /// Serialized creator origin, never inferred from the blob URL.
    pub origin: String,
    /// Whether the creator's CSP permits dynamic compilation.
    pub eval: bool,
    /// Whether it permits compiling WebAssembly.
    pub wasm: bool,
    /// Whether `importScripts` takes strings: not under a policy that requires Trusted Types.
    pub imports: bool,
    /// Bytes of module source the worker may load (`import` and a module worker's script).
    pub module_bytes: usize,
    /// The host's checks of a request.
    pub guards: fetch::Guards,
}

/// The databases of the page `page`, for a worker of its origin.
fn databases(source: &Source, page: Option<&Shared>) -> Option<Arc<super::storage::DatabaseArea>> {
    // The script of a `data:` URL has an origin of its own.
    if source.url.scheme() == "data" {
        return None;
    }
    let storage = page?.storage.borrow();
    storage.as_ref()?.databases().ok()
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

impl crate::JsCtx<'_> {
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
                requests: RefCell::default(),
                sockets: RefCell::default(),
                waiting: RefCell::default(),
                ports: RefCell::default(),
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
            let ended: Vec<u32> = o.routes.borrow_mut().drain(..).map(|r| r.id).collect();
            o.delivery.borrow_mut().take();
            for id in ended {
                o.retire(id, &self.ctx)
            }
        }
    }

    /// Sleeping workers do not hold the event loop open. A busy worker also
    /// wakes the embedder directly when its next reply becomes available.
    pub fn worker_delay(&self) -> Option<Duration> {
        let o = owner(&self.ctx).ok()?;
        let routes = o.routes.borrow();
        let due = |r: &Route| {
            let start = r.start.as_ref();
            start.is_some_and(|(start, _)| !matches!(start, Start::Loading))
        };
        if routes.iter().any(due) {
            return Some(Duration::ZERO);
        }
        routes
            .iter()
            .any(|r| r.start.is_none() && r.pipe.pending() || !o.waiting.borrow().is_empty())
            .then_some(Duration::from_millis(5))
    }

    /// Rotate after one ready task. Resolve the URL with the active owner's
    /// policy and blob store here, after the creating turn and its microtasks.
    pub fn poll_workers(&self, load: impl FnOnce(Script) -> Option<Source>) -> Step {
        let Ok(o) = owner(&self.ctx) else {
            return Step::Idle;
        };
        o.pass_waiting(&self.ctx);
        let count = o.routes.borrow().len();
        for _ in 0..count {
            let Some(mut r) = o.routes.borrow_mut().pop_front() else {
                break;
            };
            if let Some((start, slot)) = r.start.take() {
                let script = match start {
                    Start::Blob(url) => Some(Script::Blob(url, r.module.is_some())),
                    Start::Loaded(response) => response.map(Script::Fetched),
                    Start::Loading => {
                        r.start = Some((Start::Loading, slot));
                        o.routes.borrow_mut().push_back(r);
                        continue;
                    }
                    Start::Network(url) => {
                        r.start = Some((Start::Loading, slot));
                        *o.delivery.borrow_mut() = Some(Delivery::Load(r.id, url));
                        o.routes.borrow_mut().push_back(r);
                        return Step::Deliver;
                    }
                };
                let (pipe, name) = (r.pipe.clone(), r.name.clone());
                let module = r.module.clone();
                o.routes.borrow_mut().push_back(r);
                pipe.start();
                if let Some(source) = script.and_then(load) {
                    let setup = runtime::Setup {
                        name,
                        module,
                        limits: self.limits,
                        secure: web::secure(&self.ctx),
                        agent: super::platform::user_agent(&self.ctx),
                        online: super::platform::online(&self.ctx),
                        databases: databases(&source, self.dom.as_deref()),
                        fonts: super::fonts::context(&self.ctx),
                    };
                    runtime::launch(pipe, slot, source, setup);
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
            match delivery {
                None => {}
                // These run no script.
                Some(Delivery::Out(id, Out::ClosePort(key))) => {
                    if let Some(port) = o.port(id, key) {
                        o.ports.borrow_mut().remove(&port);
                        if let Some(host) = self.dom.as_ref().and_then(|s| host_of(s)) {
                            host.close_port(port)
                        }
                    }
                    return Step::Started;
                }
                Some(Delivery::Out(id, Out::Abort(number))) => {
                    let mut requests = o.requests.borrow_mut();
                    let found = requests
                        .iter()
                        .find(|(_, (w, u))| {
                            *w == id && matches!(u, Use::Fetch(n) | Use::Source(n) if *n == number)
                        })
                        .map(|(&request, _)| request);
                    if let Some(request) = found {
                        requests.remove(&request);
                        if let Some(host) = fetch::host_of(&self.ctx) {
                            host.abort(request)
                        }
                    }
                    return Step::Started;
                }
                delivery => {
                    *o.delivery.borrow_mut() = delivery;
                    return Step::Deliver;
                }
            }
        }
        Step::Idle
    }
}

impl crate::Loop<'_> {
    /// Consume exactly the task selected by the host, under ordinary limits.
    pub fn deliver_worker(&mut self) -> Result<crate::TaskReport, crate::QueueError> {
        let result = self.run_script_now("__lodeWorker()");
        if let Ok(o) = owner(&self.js().ctx) {
            o.delivery.borrow_mut().take();
        }
        result
    }
}
