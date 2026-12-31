//! Page Fetch requests. One bridge per document, no worker owns the page or
//! the JS context. All network decisions are made here and in the redirect
//! driver. Callbacks return to the view through the script task queue.

mod headers;
mod network;
mod sockets;
mod sources;
mod sse;
pub(crate) use network::valid_url;

use std::{
    cell::{Cell, RefCell},
    collections::{HashMap, VecDeque},
    panic::{AssertUnwindSafe, catch_unwind},
    sync::{
        Arc,
        atomic::{AtomicUsize, Ordering},
        mpsc::{self, Receiver, Sender},
    },
    time::Instant,
};

use lode_dom::Document;
use lode_js::dom::fetch::{
    Completion, Failure, FetchHost, FetchProgress, MAX_REQUEST_BODY_BYTES, ObjectUrlError,
    RedirectMode, Request, Response, WorkerScript,
};
use lode_net::blob::{BlobError, BlobStore, SharedBlobStore};
use lode_net::limits::MAX_PENDING_BODY_BYTES;
use lode_net::{CancelToken, Csp, Destination, Method, Origin, ReferrerPolicy, RequestMode, Url};

use crate::{
    ResourceDecision, ResourcePolicy, ResourceRequest,
    net::{POOL_RETRY_DELAY, Place, ScriptNet, SubmitError, WakeHub, WorkerPool},
    referrer,
    script_loader::{has_network, speaks_at},
};

/// Requests of one document that run at a time. More wait their turn, as in other browsers.
const MAX_IN_FLIGHT: usize = 8;
/// Requests of one document that wait. Over it, or with more than [`MAX_PENDING_BODY_BYTES`] of
/// bodies not yet sent (waiting and running requests together), a request is a network error.
const MAX_WAITING: usize = 4096;
/// Requests of one document in its whole life: an application that stays open asks again and
/// again.
const MAX_REQUESTS: u64 = 65_536;
const MAX_RESPONSE_BYTES: u64 = 16 * 1024 * 1024;

/// One item for the script task queue: a request's completion, or one of its progress
/// notifications (XHR only; bounded per request, see `network::Notifier`). Both travel through
/// one channel, so a notification never follows its completion.
#[derive(Debug)]
pub(crate) enum Task {
    Done(Completion),
    Progress(FetchProgress),
}

/// An accepted request, with the policy it was made under.
struct Waiting {
    id: u64,
    client: network::Client,
    req: lode_net::FetchRequest,
    source: Url,
    csp: Arc<Csp>,
    token: CancelToken,
    preflight: bool,
    progress: bool,
    /// The body's part of the document's budget.
    held: Arc<Held>,
}

/// Bytes of a request body, counted in the document's budget until it is dropped: with the
/// waiting request, or with the job that sends it, also when the page has aborted it.
struct Held(Arc<AtomicUsize>, usize);

impl Drop for Held {
    fn drop(&mut self) {
        self.0.fetch_sub(self.1, Ordering::AcqRel);
    }
}

pub(crate) struct ScriptFetch {
    pool: Arc<WorkerPool>,
    hub: Arc<WakeHub>,
    client: Option<network::Client>,
    header_policy: ReferrerPolicy,
    /// Bytes of module source a worker of the document may load: the page's script budget.
    module_bytes: usize,
    policy: RefCell<(Arc<Csp>, Option<ReferrerPolicy>)>,
    tx: Sender<Task>,
    rx: Receiver<Task>,
    next_id: Cell<u64>,
    /// Accepted network requests without a completion, the waiting ones included.
    /// With whether stopping one changes nothing on the server (GET and HEAD).
    pending: RefCell<HashMap<u64, (CancelToken, bool)>>,
    /// Bytes of the request bodies held now (see [`Held`]).
    body_bytes: Arc<AtomicUsize>,
    /// Those not yet on the worker pool, in order.
    waiting: RefCell<VecDeque<Waiting>>,
    /// When to submit `waiting` again after the pool was busy.
    retry_at: Cell<Option<Instant>>,
    ready: RefCell<VecDeque<Task>>,
    sources: RefCell<sources::Sources>,
    sockets: RefCell<sockets::Sockets>,
    /// The document's origin, its `blob:` URL store (see `lode_net::blob`) and the embedder
    /// policy asked for `blob:` fetches.
    origin: Origin,
    blobs: SharedBlobStore,
    resource_policy: Option<Arc<dyn ResourcePolicy>>,
    /// Accepted `blob:` fetches, resolved against the store only at delivery, so a URL revoked
    /// before then fails. The last field: whether a worker runs it (see [`Request::script`]).
    blob_queue: RefCell<VecDeque<(u64, Url, bool)>>,
}

impl ScriptFetch {
    pub(crate) fn new(net: &ScriptNet, origin: Origin, header_policy: ReferrerPolicy) -> Self {
        let (tx, rx) = mpsc::channel();
        Self {
            blobs: BlobStore::shared(origin.clone()),
            origin: origin.clone(),
            resource_policy: net.policy.clone(),
            blob_queue: RefCell::default(),
            pool: net.pool.clone(),
            hub: net.hub.clone(),
            client: net
                .fetcher
                .as_ref()
                .filter(|_| has_network(net, &origin))
                .map(|fetcher| network::Client {
                    reports: net.reports.clone(),
                    origin,
                    fetcher: fetcher.clone(),
                    policy: net.policy.clone(),
                    top_level: net.top_level.clone(),
                    redirect: RedirectMode::Follow,
                    script: None,
                }),
            header_policy,
            module_bytes: net.limits.script_bytes,
            policy: RefCell::new((Arc::new(Csp::default()), None)),
            tx,
            rx,
            next_id: Cell::new(0),
            pending: RefCell::default(),
            body_bytes: Arc::default(),
            waiting: RefCell::default(),
            retry_at: Cell::new(None),
            ready: RefCell::default(),
            sources: RefCell::default(),
            sockets: RefCell::default(),
        }
    }

    /// Take a policy snapshot before the script runs, including the first
    /// parser-blocking script and the end-of-parse DOMContentLoaded event.
    pub(crate) fn set_policy(&self, csp: Csp, finished: Option<&Document>) {
        *self.policy.borrow_mut() = (
            Arc::new(csp),
            finished.map(|doc| referrer::document_policy(doc, self.header_policy)),
        );
    }

    /// The document's `blob:` URL store, for the other loaders of the document.
    pub(crate) fn blob_store(&self) -> SharedBlobStore {
        self.blobs.clone()
    }

    pub(crate) fn attach_workers(
        &self,
        js: &mut lode_js::JsCtx<'_>,
    ) -> Result<(), lode_js::JsError> {
        let hub = Arc::downgrade(&self.hub);
        js.attach_workers(
            self.hub.workers.clone(),
            Arc::new(move || {
                if let Some(hub) = hub.upgrade() {
                    hub.wake();
                }
            }),
        )
    }

    /// What a worker runs. A `blob:` URL is resolved only in this generation's store: the URL's
    /// embedded origin gives no authority. A network script came from [`FetchHost::start`] with
    /// [`Request::script`], which checked it.
    pub(crate) fn worker_source(
        &self,
        document: &Url,
        script: lode_js::dom::workers::Script,
        policy: &Csp,
    ) -> Option<lode_js::dom::workers::Source> {
        use lode_js::dom::workers::Script;
        let source = |url: Url, bytes: &[u8]| lode_js::dom::workers::Source {
            text: String::from_utf8_lossy(bytes.strip_prefix(b"\xef\xbb\xbf").unwrap_or(bytes))
                .into_owned(),
            url,
            origin: self.origin.ascii_serialization(),
            eval: policy.allows_eval() && !policy.requires_trusted_types(),
            wasm: policy.allows_wasm(),
            imports: !policy.requires_trusted_types(),
            module_bytes: self.module_bytes,
            guards: lode_js::dom::fetch::Guards {
                normalize_local,
                normalize,
                safelisted,
            },
        };
        let (raw, module) = match script {
            Script::Blob(raw, module) => (raw, module),
            Script::Fetched(response) => {
                return Some(source(Url::parse(&response.url).ok()?, &response.body));
            }
        };
        if self.origin.is_opaque() || !policy.allows_blob_worker() {
            return None;
        }
        let mut url = Url::parse(&raw).ok()?;
        if url.scheme() != "blob" {
            return None;
        }
        url.set_fragment(None);
        if self.resource_policy.as_ref().is_some_and(|p| {
            p.resource_request(&ResourceRequest {
                destination: Destination::Script,
                url: url.clone(),
                document_url: document.clone(),
                initiator: self.origin.clone(),
                redirected: false,
                mode: RequestMode::SameOrigin,
            }) != ResourceDecision::Allow
        }) {
            return None;
        }
        let entry = self.blobs.lock().ok()?.resolve(&url, &self.origin)?;
        // A classic script must say that it is JavaScript only when it comes over HTTP ("fetch a
        // classic worker script"), a module always.
        ((!module || network::javascript(&entry.content_type))
            && entry.bytes.len() as u64 <= MAX_RESPONSE_BYTES)
            .then(|| source(url, &entry.bytes))
    }

    /// The `blob:` fetch `id` of `url`, resolved now: the store's entry for this document's
    /// origin, or a network error (revoked, unknown, foreign, over the response cap).
    fn deliver_blob(&self, id: u64, url: &Url, script: bool) -> Completion {
        if url.scheme() == "data" {
            let font = lode_net::data_url::decode_data_url(url, MAX_RESPONSE_BYTES);
            return Completion {
                id,
                result: font.map_err(|_| Failure::Network).map(|font| Response {
                    url: String::new(),
                    status: 200,
                    kind: "basic",
                    redirected: false,
                    headers: vec![],
                    body: font.body,
                }),
                timing: None,
            };
        }
        let entry = self
            .blobs
            .lock()
            .ok()
            .and_then(|store| store.resolve(url, &self.origin))
            .filter(|e| e.bytes.len() as u64 <= MAX_RESPONSE_BYTES)
            .filter(|e| !script || network::javascript(&e.content_type));
        let result = entry.map(|e| {
            let mut headers = vec![("content-length".to_owned(), e.bytes.len().to_string())];
            if !e.content_type.is_empty() {
                headers.push(("content-type".to_owned(), e.content_type.clone()));
            }
            let mut url = url.clone();
            url.set_fragment(None);
            Response {
                url: url.into(),
                status: 200,
                kind: "basic",
                redirected: false,
                headers,
                body: e.bytes.to_vec(),
            }
        });
        Completion {
            id,
            result: result.ok_or(Failure::Network),
            timing: None,
        }
    }

    /// Accepts a `blob:` fetch, or a worker's font at a `data:` URL: GET only (checked in `normalize`), this document's own
    /// non-opaque origin, the request caps, the CSP directive and the embedder's policy. The
    /// store is consulted at delivery.
    fn start_blob(&self, source: &Url, request: &Request) -> Result<u64, Failure> {
        let id = self.next_id.get();
        if id >= MAX_REQUESTS
            || self.blob_queue.borrow().len() >= MAX_WAITING
            || self.origin.is_opaque()
            || !self.origin.same_origin(&Origin::of(source))
            || request.method != "GET"
            || request.body.is_some()
        {
            return Err(Failure::Network);
        }
        let mut url = request.url.clone();
        url.set_fragment(None);
        let (csp, _) = self.policy.borrow().clone();
        let destination = network::destination(request.script);
        if !csp.allows_url(destination, &url, source, false) {
            if let Some(client) = &self.client {
                client.reports.denied(
                    destination,
                    &url,
                    source,
                    false,
                    csp.refused_url(destination, &url, source, false),
                )
            }
            return Err(Failure::Network);
        }
        let mode = match request.mode.as_str() {
            "cors" => RequestMode::Cors,
            "same-origin" => RequestMode::SameOrigin,
            _ => RequestMode::NoCors,
        };
        if self.resource_policy.as_ref().is_some_and(|p| {
            p.resource_request(&ResourceRequest {
                destination,
                url: url.clone(),
                document_url: source.clone(),
                initiator: self.origin.clone(),
                redirected: false,
                mode,
            }) != ResourceDecision::Allow
        }) {
            return Err(Failure::Network);
        }
        let script = matches!(
            request.script,
            Some(WorkerScript::Main | WorkerScript::Import)
        );
        self.blob_queue.borrow_mut().push_back((id, url, script));
        self.next_id.set(id + 1);
        self.hub.wake();
        Ok(id)
    }

    /// Requests that hold a slot: running, done but not delivered, and event sources.
    fn in_flight(&self) -> usize {
        self.pending.borrow().len() - self.waiting.borrow().len()
            + self
                .ready
                .borrow()
                .iter()
                .filter(|t| matches!(t, Task::Done(_)))
                .count()
            + self.sources.borrow().len()
    }

    fn reserve_id(&self) -> Result<u64, Failure> {
        let id = self.next_id.get();
        if id >= MAX_REQUESTS || self.in_flight() >= MAX_IN_FLIGHT {
            return Err(Failure::Network);
        }
        Ok(id)
    }

    /// Runs `item` on the pool. A busy pool gives it back; one that cannot run anything fails it.
    fn submit(&self, item: Waiting) -> Option<Waiting> {
        let id = item.id;
        let (tx, hub) = (self.tx.clone(), self.hub.clone());
        let cancel = item.token.clone();
        let notify = item.progress.then(|| network::Notifier {
            id,
            tx: tx.clone(),
            hub: hub.clone(),
            cancel: cancel.clone(),
        });
        let (client, req) = (item.client.clone(), item.req.clone());
        let (source, csp, preflight) = (item.source.clone(), item.csp.clone(), item.preflight);
        let place = Place::soon(&req.url);
        let held = item.held.clone();
        let job = Box::new(move || {
            let result = catch_unwind(AssertUnwindSafe(|| {
                client.fetch(req, &source, &csp, &cancel, preflight, notify)
            }))
            .unwrap_or(Err(Failure::Network));
            // The body is gone with the request.
            drop(held);
            let (result, timing) = match result {
                Ok((response, timing)) => (Ok(response), Some(timing)),
                Err(e) => (Err(e), None),
            };
            let completion = Task::Done(Completion { id, result, timing });
            if !cancel.is_cancelled() && tx.send(completion).is_ok() {
                hub.wake()
            }
        });
        let submitted = self.pool.try_submit(place, job);
        match submitted {
            Ok(()) => {}
            Err(SubmitError::Busy) => return Some(item),
            Err(_) => {
                self.pending.borrow_mut().remove(&id);
                self.ready.borrow_mut().push_back(Task::Done(Completion {
                    id,
                    result: Err(Failure::Network),
                    timing: None,
                }));
                self.hub.wake();
            }
        }
        None
    }

    /// Starts waiting requests while there are free slots. When the pool is busy, it tries again
    /// at [`ScriptFetch::retry_deadline`].
    fn fill(&self) {
        if self.retry_at.get().is_some_and(|at| Instant::now() < at) {
            return;
        }
        self.retry_at.set(None);
        while self.in_flight() < MAX_IN_FLIGHT {
            let Some(item) = self.waiting.borrow_mut().pop_front() else {
                break;
            };
            if let Some(item) = self.submit(item) {
                self.waiting.borrow_mut().push_front(item);
                self.retry_at.set(Some(Instant::now() + POOL_RETRY_DELAY));
                break;
            }
        }
    }

    /// When a pump must try the waiting requests again.
    pub(crate) fn retry_deadline(&self) -> Option<Instant> {
        self.retry_at
            .get()
            .filter(|_| !self.waiting.borrow().is_empty())
    }

    /// Build a network request with this document's policy snapshot. A
    /// reconnect repeats this step with the current policy and referrer.
    fn prepare(
        &self,
        doc: &Document,
        source: &Url,
        request: Request,
    ) -> Result<(network::Client, lode_net::FetchRequest, Arc<Csp>), Failure> {
        let mut client = self.client.clone().ok_or(Failure::Network)?;
        client.script = request.script;
        client.redirect = request.redirect;
        if oversized(&request) || !speaks_at(&client.origin, source) {
            return Err(Failure::Network);
        }
        let (csp, policy) = self.policy.borrow().clone();
        let policy = policy.unwrap_or_else(|| referrer::document_policy(doc, self.header_policy));
        let req = network::build(
            request,
            client.top_level.as_ref().unwrap_or(source),
            client.origin.clone(),
            policy,
        )?;
        Ok((client, req, csp))
    }

    pub(crate) fn cancel(&self) {
        self.waiting.borrow_mut().clear();
        let blobs: Vec<u64> = self
            .blob_queue
            .borrow_mut()
            .drain(..)
            .map(|(id, ..)| id)
            .collect();
        let mut ready = self.ready.borrow_mut();
        // Progress of a cancelled request is dropped; its completion becomes an abort.
        ready.retain(|t| matches!(t, Task::Done(_)));
        ready.extend(blobs.into_iter().map(|id| {
            Task::Done(Completion {
                id,
                result: Err(Failure::Aborted),
                timing: None,
            })
        }));
        for item in ready.iter_mut() {
            if let Task::Done(item) = item {
                item.result = Err(Failure::Aborted);
            }
        }
        for (id, (token, _)) in self.pending.borrow_mut().drain() {
            token.cancel();
            ready.push_back(Task::Done(Completion {
                id,
                result: Err(Failure::Aborted),
                timing: None,
            }));
        }
        self.sources.borrow_mut().stop();
        self.sockets.borrow_mut().stop();
        if !ready.is_empty()
            || self.sources.borrow().has_ready()
            || self.sockets.borrow().has_ready()
        {
            self.hub.wake()
        }
    }

    pub(crate) fn next(&self) -> Option<Task> {
        self.fill();
        if let Some(item) = self.ready.borrow_mut().pop_front() {
            return Some(item);
        }
        let blob = self.blob_queue.borrow_mut().pop_front();
        if let Some((id, url, script)) = blob {
            return Some(Task::Done(self.deliver_blob(id, &url, script)));
        }
        while let Ok(item) = self.rx.try_recv() {
            let live = match &item {
                Task::Done(done) => self.pending.borrow_mut().remove(&done.id).is_some(),
                // A notification of an aborted or completed request is stale.
                Task::Progress(p) => self.pending.borrow().contains_key(&p.id),
            };
            if live {
                return Some(item);
            }
        }
        None
    }

    /// Preserve a completion at the task budget boundary. Do not busy-poll
    /// inflight requests: the worker wakes the embedder on arrival.
    pub(crate) fn has_ready(&self) -> bool {
        // A queued `blob:` fetch is ready, but stays unresolved until `next` delivers it.
        if !self.ready.borrow().is_empty() || !self.blob_queue.borrow().is_empty() {
            return true;
        }
        if let Some(item) = self.next() {
            self.ready.borrow_mut().push_back(item);
            return true;
        }
        self.sources.borrow().has_ready() || self.sockets.borrow().has_ready()
    }
}

impl ScriptFetch {
    /// The page is about to be replaced. Its long polls must not hold the network threads that
    /// the next one's blocking scripts need. What changes something on a server goes on until
    /// the page is dropped.
    pub(crate) fn leave(&self) {
        for (token, safe) in self.pending.borrow().values() {
            if *safe {
                token.cancel();
            }
        }
        self.sources.borrow_mut().stop();
        self.sockets.borrow_mut().stop();
    }
}

impl Drop for ScriptFetch {
    fn drop(&mut self) {
        for (token, _) in self.pending.get_mut().values() {
            token.cancel()
        }
    }
}

fn method(name: &str) -> Result<Method, Failure> {
    Ok(match name {
        "GET" => Method::Get,
        "HEAD" => Method::Head,
        "POST" => Method::Post,
        "PATCH" => Method::Patch,
        "PUT" => Method::Put,
        "DELETE" => Method::Delete,
        _ => return Err(Failure::Network),
    })
}

/// Whether the request body is over [`MAX_REQUEST_BODY_BYTES`]. Bodies are bytes (string bodies
/// as UTF-8, `FormData` bodies with file parts as encoded by
/// [`lode_js::dom::fetch::encode_form_data`]); the host checks the cap itself, in `normalize` and
/// again in `start`, so no binding can hand the transport a larger body.
fn oversized(request: &Request) -> bool {
    request
        .body
        .as_ref()
        .is_some_and(|b| b.len() > MAX_REQUEST_BODY_BYTES)
}

fn safelisted(request: &Request) -> bool {
    request.headers.iter().all(|(k, v)| headers::safe(k, v))
}

fn validate_options(request: &Request) -> Result<(), Failure> {
    if request.url.as_str().len() > lode_js::dom::navigation::MAX_URL_BYTES
        || !request.url.username().is_empty()
        || request.url.password().is_some()
        || !matches!(request.mode.as_str(), "cors" | "same-origin" | "no-cors")
        || !matches!(
            request.credentials.as_str(),
            "include" | "same-origin" | "omit"
        )
        || !(request.referrer_policy.is_empty()
            || ReferrerPolicy::from_token(&request.referrer_policy)
                .is_some_and(|p| p.as_str() == request.referrer_policy))
        || (matches!(request.method.as_str(), "GET" | "HEAD") && request.body.is_some())
        || oversized(request)
        || (request.mode == "no-cors" && !headers::safe_method(method(&request.method)?))
    {
        return Err(Failure::Network);
    }
    Ok(())
}

/// A Request may be used solely to read its own body. No transport method,
/// connection or permission is obtained here. Use the same guards on edits.
fn normalize_local(request: &mut Request) -> Result<(), Failure> {
    if !lode_net::preflight::token(&request.method) || request.url.scheme() == "javascript" {
        return Err(Failure::Network);
    }
    let upper = request.method.to_ascii_uppercase();
    match upper.as_str() {
        "CONNECT" | "TRACE" | "TRACK" => return Err(Failure::Network),
        "DELETE" | "GET" | "HEAD" | "OPTIONS" | "POST" | "PUT" => request.method = upper,
        _ => {}
    }
    validate_options(request)?;
    request.headers = headers::local(std::mem::take(&mut request.headers))?;
    Ok(())
}

fn normalize(request: &mut Request) -> Result<(), Failure> {
    request.method.make_ascii_uppercase();
    let method = method(&request.method)?;
    // `blob:` URLs: GET without a body only. Never a redirect target.
    let blob = request.url.scheme() == "blob" && method == Method::Get && request.body.is_none();
    if !(network::valid_url(&request.url) || blob) {
        return Err(Failure::Network);
    }
    validate_options(request)?;
    request.headers = headers::request(std::mem::take(&mut request.headers))?;
    Ok(())
}

impl FetchHost for ScriptFetch {
    fn normalize_local(&self, request: &mut Request) -> Result<(), Failure> {
        normalize_local(request)
    }

    fn event_source(
        &self,
        doc: &Document,
        source: &Url,
        url: Url,
        with_credentials: bool,
    ) -> Result<u64, lode_js::dom::fetch::SourceError> {
        self.start_source(doc, source, url, with_credentials)
    }

    fn open_socket(
        &self,
        source: &Url,
        url: Url,
        protocols: Vec<String>,
    ) -> Result<u64, lode_js::dom::fetch::SourceError> {
        self.start_socket(source, url, &protocols)
    }

    fn send_socket(&self, id: u64, data: lode_js::dom::fetch::SocketData) {
        self.sockets.borrow_mut().send(id, data);
        self.wake_sockets();
    }

    fn close_socket(&self, id: u64, code: Option<(u16, String)>) {
        self.sockets.borrow_mut().close(id, code);
        self.wake_sockets();
    }

    fn fail_socket(&self, id: u64) {
        self.sockets.borrow_mut().fail(id);
        self.wake_sockets();
    }

    fn hold_socket(&self, id: u64, on: bool) {
        self.sockets.borrow_mut().hold(id, on);
        self.wake_sockets();
    }

    fn hold_source(&self, id: u64, on: bool) {
        self.sources.borrow_mut().hold(id, on);
        if !on {
            self.hub.wake();
        }
    }

    fn abort(&self, id: u64) {
        self.sources.borrow_mut().close(id);
        self.waiting.borrow_mut().retain(|v| v.id != id);
        if let Some((token, _)) = self.pending.borrow_mut().remove(&id) {
            token.cancel();
        }
        self.ready.borrow_mut().retain(|v| match v {
            Task::Done(v) => v.id != id,
            Task::Progress(v) => v.id != id,
        });
        self.blob_queue.borrow_mut().retain(|(v, ..)| *v != id);
    }

    fn create_object_url(
        &self,
        bytes: Vec<u8>,
        content_type: &str,
    ) -> Result<String, ObjectUrlError> {
        let mut store = self.blobs.lock().map_err(|_| ObjectUrlError::Security)?;
        match store.create(bytes.into(), content_type) {
            Ok(url) => Ok(url.into()),
            Err(BlobError::TooMany | BlobError::TooLarge) => Err(ObjectUrlError::Quota),
            Err(BlobError::OpaqueOrigin | BlobError::Random) => Err(ObjectUrlError::Security),
        }
    }

    fn revoke_object_url(&self, url: &str) {
        if let (Ok(url), Ok(mut store)) = (Url::parse(url), self.blobs.lock()) {
            store.revoke(&url);
        }
    }

    fn safelisted(&self, request: &Request) -> bool {
        safelisted(request)
    }
    fn normalize(&self, request: &mut Request) -> Result<(), Failure> {
        normalize(request)
    }

    fn start(&self, doc: &Document, source: &Url, mut request: Request) -> Result<u64, Failure> {
        // A caller can pass a locally validated object directly. Check it
        // before any ID, queue slot, policy callback or byte reservation.
        // The private font loader also supports bounded data URLs.
        if !(request.script == Some(WorkerScript::Font) && request.url.scheme() == "data") {
            normalize(&mut request)?;
        }
        let font = request.script == Some(WorkerScript::Font);
        if request.url.scheme() == "blob" || font && request.url.scheme() == "data" {
            return self.start_blob(source, &request);
        }
        let id = self.next_id.get();
        if id >= MAX_REQUESTS {
            return Err(Failure::Network);
        }
        let (preflight, progress) = (request.use_cors_preflight, request.progress);
        let (client, req, csp) = self.prepare(doc, source, request)?;
        let bytes = req.body.as_ref().map_or(0, |b| b.len());
        // Only this thread adds, so the sum cannot pass the cap between the check and the add.
        if self.body_bytes.load(Ordering::Acquire) + bytes > MAX_PENDING_BODY_BYTES {
            return Err(Failure::Network);
        }
        self.body_bytes.fetch_add(bytes, Ordering::AcqRel);
        let held = Arc::new(Held(self.body_bytes.clone(), bytes));
        let item = Waiting {
            id,
            client,
            req,
            source: source.clone(),
            csp,
            token: CancelToken::new(),
            preflight,
            progress,
            held,
        };
        {
            let mut waiting = self.waiting.borrow_mut();
            if waiting.len() >= MAX_WAITING {
                return Err(Failure::Network);
            }
            let safe = matches!(item.req.method, Method::Get | Method::Head);
            let entry = (item.token.clone(), safe);
            self.pending.borrow_mut().insert(id, entry);
            waiting.push_back(item);
        }
        self.fill();
        if self.retry_at.get().is_some() {
            // The pump then learns when to try again.
            self.hub.wake();
        }
        self.next_id.set(id + 1);
        Ok(id)
    }
}

#[cfg(test)]
mod tests {
    use std::time::{Duration, Instant};

    use lode_js::dom::fetch::{FormPart, encode_form_data};
    use lode_net::MockFetcher;

    use super::*;
    use crate::net::{NetState, WorkerPool};

    const PAGE: &str = "https://a.test/page";

    fn host(mock: &Arc<MockFetcher>) -> ScriptFetch {
        let net = NetState::new(Arc::new(WorkerPool::new()), Some(mock.clone()), None);
        let page = Url::parse(PAGE).unwrap();
        ScriptFetch::new(
            &net.script_net(),
            Origin::of(&page),
            ReferrerPolicy::default(),
        )
    }

    #[test]
    fn a_blob_worker_needs_no_type() {
        let creator = host(&Arc::new(MockFetcher::new()));
        let policy = Csp::parse_meta("worker-src blob:");
        for kind in ["", "text/plain"] {
            let url = creator.create_object_url(b"1".to_vec(), kind).unwrap();
            let script = lode_js::dom::workers::Script::Blob(url, false);
            let source = creator.worker_source(&Url::parse(PAGE).unwrap(), script, &policy);
            assert_eq!(source.unwrap().text, "1");
        }
    }

    #[test]
    fn worker_source_checks_exact_store_revocation_and_byte_limit() {
        let mock = Arc::new(MockFetcher::new());
        let page = Url::parse(PAGE).unwrap();
        let creator = host(&mock);
        let sibling = host(&mock);
        let policy = Csp::parse_meta("worker-src blob:");
        let script = |url: &String| lode_js::dom::workers::Script::Blob(url.clone(), false);
        let limit = MAX_RESPONSE_BYTES as usize;
        for n in [limit, limit + 1] {
            let url = creator
                .create_object_url(vec![b' '; n], "application/javascript;charset=utf-8")
                .unwrap();
            assert!(
                sibling
                    .worker_source(&page, script(&url), &policy)
                    .is_none()
            );
            assert_eq!(
                creator
                    .worker_source(&page, script(&url), &policy)
                    .is_some(),
                n == limit
            );
            creator.revoke_object_url(&url);
            assert!(
                creator
                    .worker_source(&page, script(&url), &policy)
                    .is_none()
            );
        }
    }

    fn post(body: Vec<u8>, content_type: String) -> Request {
        Request {
            url: Url::parse("https://a.test/upload").unwrap(),
            method: "post".into(),
            headers: vec![("Content-Type".into(), content_type)],
            body: Some(body),
            mode: "cors".into(),
            credentials: "same-origin".into(),
            referrer_policy: String::new(),
            use_cors_preflight: false,
            redirect: RedirectMode::Follow,
            progress: false,
            script: None,
        }
    }

    fn file(len: usize) -> FormPart {
        FormPart::File {
            name: "upload".into(),
            filename: "data.bin".into(),
            content_type: "application/x-test".into(),
            bytes: (0..len).map(|i| i as u8).collect(),
        }
    }

    #[test]
    fn sources_reserve_fetch_slots_and_each_retry_spends_an_attempt() {
        use lode_js::dom::fetch::{SourceError, SourceEvent};
        let mock = Arc::new(MockFetcher::new());
        let url = Url::parse(PAGE).unwrap();
        mock.respond(
            PAGE,
            200,
            &[("Content-Type", "text/event-stream")],
            b"retry: 250\n",
        );
        let fetch = host(&mock);
        let doc = lode_html::parse("");
        fetch.next_id.set(MAX_REQUESTS - 1);
        let id = fetch.event_source(&doc, &url, url.clone(), false).unwrap();
        assert_eq!(id, MAX_REQUESTS - 1);
        assert_eq!(fetch.in_flight(), 1);
        let now = Instant::now();
        let mut events = vec![];
        while events.len() < 2 {
            if let Some(task) = fetch.next_source(now) {
                assert_eq!(task.id, id);
                events.push(task.event);
            } else {
                assert!(now.elapsed() < Duration::from_secs(8));
                std::thread::sleep(Duration::from_millis(2));
            }
        }
        assert!(matches!(
            events.as_slice(),
            [SourceEvent::Open { .. }, SourceEvent::Reconnecting]
        ));
        assert_eq!(fetch.in_flight(), 1);
        assert!(!fetch.has_ready());
        assert_eq!(
            fetch.event_source(&doc, &url, url.clone(), false),
            Err(SourceError::Quota)
        );
        fetch.retry_sources(&doc, now + Duration::from_millis(250));
        assert!(fetch.has_ready());
        assert_eq!(fetch.next_source(now).unwrap().event, SourceEvent::Closed);
        assert_eq!(fetch.in_flight(), 0);
        assert_eq!(mock.calls().len(), 1);
        assert!(fetch.next_retry().is_none());
    }

    #[test]
    fn binary_form_bodies_reach_the_transport_unchanged() {
        let mock = Arc::new(MockFetcher::new());
        mock.respond("https://a.test/upload", 200, &[], b"ok");
        let fetch = host(&mock);
        let (body, ty) = encode_form_data(&[
            FormPart::Text {
                name: "note".into(),
                value: "hi".into(),
            },
            file(300),
        ])
        .unwrap();
        let mut request = post(body.clone(), ty.clone());
        fetch.normalize(&mut request).unwrap();
        let doc = lode_html::parse("");
        let page = Url::parse(PAGE).unwrap();
        let id = fetch.start(&doc, &page, request).unwrap();
        let deadline = Instant::now() + Duration::from_secs(10);
        let done = loop {
            if let Some(Task::Done(done)) = fetch.next() {
                break done;
            }
            assert!(Instant::now() < deadline, "no completion");
            std::thread::sleep(Duration::from_millis(1));
        };
        assert_eq!(done.id, id);
        assert_eq!(done.result.unwrap().body, b"ok");
        let calls = mock.calls();
        assert_eq!(calls.len(), 1);
        assert_eq!(calls[0].body.as_deref(), Some(&body[..]));
        assert_eq!(calls[0].content_type.as_deref(), Some(ty.as_str()));
    }

    #[test]
    fn a_document_holds_a_bounded_total_of_request_bodies() {
        let mock = Arc::new(MockFetcher::new());
        mock.respond("https://a.test/upload", 200, &[], b"ok");
        let fetch = host(&mock);
        let doc = lode_html::parse("");
        let page = Url::parse(PAGE).unwrap();
        // Nothing goes to the pool yet, so every request keeps its body.
        fetch
            .retry_at
            .set(Some(Instant::now() + Duration::from_secs(600)));
        let start = |n: usize| {
            let mut request = post(vec![0; n], "application/octet-stream".into());
            fetch.normalize(&mut request)?;
            fetch.start(&doc, &page, request)
        };
        let full = MAX_PENDING_BODY_BYTES / MAX_REQUEST_BODY_BYTES;
        let ids: Vec<u64> = (0..full)
            .map(|_| start(MAX_REQUEST_BODY_BYTES).unwrap())
            .collect();
        assert_eq!(start(1).err(), Some(Failure::Network));
        assert!(start(0).is_ok(), "an empty body costs nothing");
        fetch.abort(ids[0]);
        assert!(start(MAX_REQUEST_BODY_BYTES).is_ok());
        // Sent bodies leave the budget.
        fetch.retry_at.set(None);
        let deadline = Instant::now() + Duration::from_secs(10);
        while fetch.body_bytes.load(Ordering::Acquire) != 0 {
            fetch.next();
            assert!(Instant::now() < deadline, "bodies are still held");
            std::thread::sleep(Duration::from_millis(1));
        }
    }

    #[test]
    fn local_objects_have_no_authority_at_the_transport_boundary() {
        let mock = Arc::new(MockFetcher::new());
        let fetch = host(&mock);
        let doc = lode_html::parse("");
        let page = Url::parse(PAGE).unwrap();
        let mut local = post(b"x".to_vec(), "text/plain".into());
        local.url = Url::parse("about:blank").unwrap();
        let mut method = post(vec![], "text/plain".into());
        method.method = "LADIDA".into();
        let mut header = post(vec![], "text/plain".into());
        header.headers.push(("x-value".into(), "é".into()));
        for mut request in [local, method, header] {
            fetch.normalize_local(&mut request).unwrap();
            assert_eq!(fetch.start(&doc, &page, request), Err(Failure::Network));
        }
        assert!(fetch.waiting.borrow().is_empty());
        assert!(fetch.pending.borrow().is_empty());
        assert_eq!(fetch.body_bytes.load(Ordering::Acquire), 0);
        assert!(mock.calls().is_empty());
    }

    #[test]
    fn oversized_encoded_bodies_are_refused_before_transport() {
        let mock = Arc::new(MockFetcher::new());
        mock.respond("https://a.test/upload", 200, &[], b"ok");
        let fetch = host(&mock);
        // Raw bytes under the cap whose encoding is over it: the encoder refuses.
        assert_eq!(
            encode_form_data(&[file(MAX_REQUEST_BODY_BYTES - 8)]),
            Err(Failure::Network)
        );
        // A body over the cap handed to the host directly: refused by `normalize` and `start`.
        let big = vec![0u8; MAX_REQUEST_BODY_BYTES + 1];
        let mut request = post(big, "application/octet-stream".into());
        assert_eq!(fetch.normalize_local(&mut request), Err(Failure::Network));
        assert_eq!(fetch.normalize(&mut request), Err(Failure::Network));
        let doc = lode_html::parse("");
        let page = Url::parse(PAGE).unwrap();
        assert_eq!(
            fetch.start(&doc, &page, request).err(),
            Some(Failure::Network)
        );
        // Exactly at the cap is fine.
        let mut request = post(vec![0u8; MAX_REQUEST_BODY_BYTES], "text/plain".into());
        fetch.normalize(&mut request).unwrap();
        assert!(mock.calls().is_empty(), "nothing reached the fetcher");
    }
}
