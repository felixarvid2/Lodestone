//! Classic script requests. Workers see only a policy and a request, never
//! the DOM or the realm. The parser waits for blocking scripts and joins
//! deferred requests in tree order. Async completions use the view's pump.

use std::{
    collections::{HashMap, VecDeque},
    panic::{AssertUnwindSafe, catch_unwind},
    sync::{
        Arc,
        mpsc::{self, Receiver, Sender},
    },
    time::{Duration, Instant},
};

use lode_dom::{Document, NodeId};
use lode_html::Encoding;
use lode_net::blob::SharedBlobStore;
use lode_net::{
    CancelToken, CredentialsMode, Csp, Destination, FetchError, FetchRequest, Fetcher, Initiator,
    Origin, ReferrerPolicy, RequestMode, Url,
    redirect::{FetchLimits, HopDecision, PolicyContext, fetch_with_redirects},
    sniff::mime_essence,
};

use crate::{
    ResourceDecision, ResourcePolicy, ResourceRequest,
    base_url::document_base,
    net::{POOL_RETRY_DELAY, ScriptNet, SubmitError, WakeHub, WorkerPool},
    referrer,
    script::is_javascript_type,
    script_fetch::valid_url,
    script_integrity,
};

const MAX_PENDING: usize = 16;
pub(crate) const TIMEOUT: Duration = Duration::from_secs(10);

pub(crate) enum Outcome {
    /// `url` is the response URL, after redirects.
    Loaded {
        source: String,
        muted: bool,
        url: Url,
        /// The Resource Timing of the fetch (none for a `blob:` URL, which is not fetched).
        timing: Option<Box<lode_net::timing::ResourceTiming>>,
    },
    Blocked(Url),
    /// The body was over the source cap of the engine (`lode_js::Limits::max_source_bytes`).
    TooLarge(Url),
    Failed,
}

pub(crate) type Completion = (NodeId, Outcome);

/// One script fetch, classic or module, as a worker runs it.
#[derive(Clone)]
pub(crate) struct Request {
    pub(crate) reports: crate::csp::Reports,
    pub(crate) document: Url,
    pub(crate) origin: Origin,
    pub(crate) fetcher: Arc<dyn Fetcher>,
    pub(crate) policy: Option<Arc<dyn ResourcePolicy>>,
    pub(crate) csp: Csp,
    pub(crate) nonce: Option<String>,
    pub(crate) hashes: Vec<String>,
    pub(crate) mode: RequestMode,
    /// Only classic scripts may load without a MIME type.
    pub(crate) module: Option<lode_js::modules::ModuleType>,
    /// The fallback encoding of a classic script (the element's `charset` attribute, else the
    /// document's encoding); a module is always UTF-8.
    pub(crate) encoding: Encoding,
    /// The body cap (`ScriptLimits::source_bytes`).
    pub(crate) max_bytes: usize,
}

impl Request {
    fn accepts(&self, ty: &str) -> bool {
        use lode_js::modules::ModuleType;
        match self.module {
            Some(ModuleType::Json) => {
                matches!(ty, "application/json" | "text/json") || ty.ends_with("+json")
            }
            Some(ModuleType::Css) => ty == "text/css",
            _ => is_javascript_type(ty),
        }
    }

    /// The source text of a script body (HTML "fetch a classic script" and "fetch a single
    /// module script"): a classic script decodes by its BOM, then the `charset` parameter of
    /// `content_type` (Encoding "legacy extract an encoding"), then [`Self::encoding`]; a
    /// module decodes as UTF-8 (a UTF-8 BOM removed).
    fn source(&self, bytes: &[u8], content_type: Option<&str>) -> String {
        if self.module.is_some() {
            let bytes = bytes.strip_prefix(b"\xef\xbb\xbf").unwrap_or(bytes);
            return String::from_utf8_lossy(bytes).into_owned();
        }
        let fallback = content_type
            .and_then(crate::net::charset_from_content_type)
            .unwrap_or(self.encoding);
        lode_html::encoding::decode_with_bom(bytes, fallback).0
    }

    fn allowed(&self, url: &Url, redirected: bool) -> bool {
        valid_url(url) && self.permitted(url, redirected)
    }

    /// The page's CSP (`script-src`, with nonce and hashes) and the embedder's policy.
    fn permitted(&self, url: &Url, redirected: bool) -> bool {
        self.reports.observe(
            Destination::Script,
            url,
            &self.document,
            redirected,
            self.csp.allows_script_url(
                url,
                &self.document,
                redirected,
                self.nonce.as_deref(),
                &self.hashes,
            ),
            || {
                self.csp.refused_script_url(
                    url,
                    &self.document,
                    redirected,
                    self.nonce.as_deref(),
                    &self.hashes,
                )
            },
        ) && self.policy.as_ref().is_none_or(|policy| {
            policy.resource_request(&ResourceRequest {
                destination: Destination::Script,
                url: url.clone(),
                document_url: self.document.clone(),
                initiator: self.origin.clone(),
                redirected,
                mode: self.mode,
            }) == ResourceDecision::Allow
        })
    }

    pub(crate) fn fetch(self, req: FetchRequest, token: &CancelToken) -> Outcome {
        if !self.allowed(&req.url, false) {
            return Outcome::Blocked(req.url);
        }
        let mut policy = PolicyContext::new(Initiator::Document(&self.document));
        policy.referrer_source = Some(&self.document);
        let mut limits = FetchLimits::new(self.max_bytes as u64, token.clone());
        limits.timeout = TIMEOUT;
        let mut blocked = None;
        let requested = req.url.clone();
        let result = fetch_with_redirects(
            &*self.fetcher,
            req,
            policy,
            &mut |hop| {
                if self.allowed(hop.to, true) {
                    HopDecision::Follow
                } else {
                    blocked = Some(hop.to.clone());
                    HopDecision::Deny
                }
            },
            &limits,
        );
        let mut result = match result {
            Ok(result) => result,
            Err(FetchError::TooLarge { .. }) if blocked.is_none() => {
                return Outcome::TooLarge(requested);
            }
            Err(_) => return blocked.map_or(Outcome::Failed, Outcome::Blocked),
        };
        let muted = self.mode == RequestMode::NoCors
            && result
                .chain
                .iter()
                .chain(std::iter::once(&result.url))
                .any(|url| Origin::of(url) != self.origin);
        // No integrity oracle on opaque responses. Accept an absent type only
        // without nosniff, and never for a module. Check the requested type before decoding any body.
        if !(200..300).contains(&result.response.status)
            || (muted && !self.hashes.is_empty())
            || match result.content_type() {
                Some(ty) => !mime_essence(ty).is_some_and(|s| self.accepts(&s)),
                None => self.module.is_some() || result.nosniff(),
            }
        {
            return Outcome::Failed;
        }
        let bytes = match result.read_body() {
            Ok(bytes) => bytes,
            Err(FetchError::TooLarge { .. }) => return Outcome::TooLarge(requested),
            Err(_) => return Outcome::Failed,
        };
        if !script_integrity::matches(&self.hashes, &bytes) {
            return Outcome::Failed;
        }
        let content_type = result.content_type().map(str::to_owned);
        Outcome::Loaded {
            source: self.source(&bytes, content_type.as_deref()),
            muted,
            url: result.url.clone(),
            timing: Some(Box::new(result.timing().clone())),
        }
    }

    /// A `blob:` script, resolved now in the document's own store `blobs` for the document's
    /// origin: a URL of another document or origin, or one revoked, fails like a network
    /// error. CSP (`blob:` only by an explicit scheme source: `'self'` and `*` do not match
    /// it), the embedder's policy, the source cap, the type rule of the network path (a
    /// classic script may have no type, a module needs its declared type) and SRI apply. The
    /// script is same-origin with the document (never muted).
    pub(crate) fn blob(&self, url: &Url, blobs: Option<&SharedBlobStore>) -> Outcome {
        let mut url = url.clone();
        url.set_fragment(None);
        if url.as_str().len() > lode_js::dom::navigation::MAX_URL_BYTES
            || self.origin.is_opaque()
            || !self.origin.same_origin(&Origin::of(&self.document))
        {
            return Outcome::Failed;
        }
        if !self.permitted(&url, false) {
            return Outcome::Blocked(url);
        }
        let Some(entry) = blobs
            .and_then(|store| store.lock().ok()?.resolve(&url, &self.origin))
            .filter(|e| e.bytes.len() <= self.max_bytes)
        else {
            return Outcome::Failed;
        };
        let typed = if entry.content_type.is_empty() {
            self.module.is_none()
        } else {
            mime_essence(&entry.content_type).is_some_and(|s| self.accepts(&s))
        };
        if !typed || !script_integrity::matches(&self.hashes, &entry.bytes) {
            return Outcome::Failed;
        }
        Outcome::Loaded {
            source: self.source(
                &entry.bytes,
                (!entry.content_type.is_empty()).then_some(entry.content_type.as_str()),
            ),
            muted: false,
            url,
            timing: None,
        }
    }
}

struct Queued {
    id: NodeId,
    request: Request,
    req: FetchRequest,
    asynchronous: bool,
}

struct Pending {
    token: CancelToken,
    deadline: Instant,
    asynchronous: bool,
    outcome: Option<Outcome>,
}

pub(crate) struct Loader {
    reports: crate::csp::Reports,
    pool: Arc<WorkerPool>,
    hub: Arc<WakeHub>,
    origin: Origin,
    fetcher: Arc<dyn Fetcher>,
    policy: Option<Arc<dyn ResourcePolicy>>,
    /// The page's URL for a frame's requests (see `ScriptNet::top_level`).
    top_level: Option<Url>,
    referrer: ReferrerPolicy,
    tx: Sender<Completion>,
    rx: Receiver<Completion>,
    waiting: HashMap<NodeId, Pending>,
    /// Asynchronous scripts started while `MAX_PENDING` others were waiting: their fetch is
    /// submitted when one of those is taken. They count toward `ScriptLimits::fetches`.
    queued: VecDeque<Box<Queued>>,
    /// Why a script was not loaded, when a cap was the reason and nobody has asked yet.
    refusal: Option<String>,
    /// When to submit `queued` again after the pool was busy.
    retry_at: Option<Instant>,
    deferred: VecDeque<NodeId>,
    ordered: VecDeque<NodeId>,
    ready: VecDeque<NodeId>,
    started: usize,
    wait_left: Duration,
    /// The document's `blob:` URL store (that of its script Fetch host).
    blobs: Option<SharedBlobStore>,
    /// The document's encoding: the fallback of a classic script without a valid `charset`.
    encoding: Encoding,
    /// The page's bounds (`fetches` and `source_bytes` apply here).
    limits: crate::ScriptLimits,
}

impl Loader {
    pub(crate) fn new(net: &ScriptNet, origin: Origin, referrer: ReferrerPolicy) -> Option<Self> {
        if origin.is_opaque() {
            return None;
        }
        let (tx, rx) = mpsc::channel();
        Some(Self {
            reports: net.reports.clone(),
            pool: net.pool.clone(),
            hub: net.hub.clone(),
            origin,
            fetcher: net.fetcher.clone()?,
            policy: net.policy.clone(),
            top_level: net.top_level.clone(),
            referrer,
            tx,
            rx,
            waiting: HashMap::new(),
            queued: VecDeque::new(),
            refusal: None,
            retry_at: None,
            deferred: VecDeque::new(),
            ordered: VecDeque::new(),
            ready: VecDeque::new(),
            started: 0,
            wait_left: net.limits.fetch_wait,
            blobs: None,
            encoding: Encoding::Utf8,
            limits: net.limits,
        })
    }

    /// The document's encoding, which classic scripts fall back to (see `Request::source`).
    pub(crate) fn set_encoding(&mut self, encoding: Encoding) {
        self.encoding = encoding;
    }

    /// Lets `blob:` scripts resolve in the document's own store.
    pub(crate) fn set_blobs(&mut self, blobs: SharedBlobStore) {
        self.blobs = Some(blobs);
    }

    /// Why the last [`start`](Self::start) refused its script, if a cap was the reason: a page
    /// may start `ScriptLimits::fetches` script fetches in all, and wait `ScriptLimits::fetch_wait`
    /// for them, which can also end in [`deferred`](Self::deferred).
    pub(crate) fn take_refusal(&mut self) -> Option<String> {
        self.refusal.take()
    }

    pub(crate) fn start(
        &mut self,
        doc: &mut Document,
        document: &Url,
        id: NodeId,
        csp: &Csp,
        inserted: Option<bool>,
    ) -> Result<Option<Completion>, ()> {
        if self.started >= self.limits.fetches {
            self.refusal = Some(format!(
                "script not loaded: a page may fetch at most {} classic scripts",
                self.limits.fetches
            ));
            return Err(());
        }
        if !self.origin.same_origin(&Origin::of(document)) || !valid_url(document) {
            return Err(());
        }
        let el = doc.element(id).ok_or(())?;
        let src = el.attr("src").ok_or(())?.trim();
        if src.is_empty() || src.len() > lode_js::dom::navigation::MAX_URL_BYTES {
            return Err(());
        }
        let mut url = document_base(doc, document).join(src).map_err(|_| ())?;
        url.set_fragment(None);
        let mut req = FetchRequest::new(url, Destination::Script);
        req.initiator = Some(self.origin.clone());
        req.top_level_url = Some(self.top_level.as_ref().unwrap_or(document).clone());
        req.referrer_policy =
            referrer::element_policy(el, referrer::document_policy(doc, self.referrer));
        if let Some(value) = el.attr("crossorigin") {
            req.mode = RequestMode::Cors;
            if !value.eq_ignore_ascii_case("use-credentials") {
                req.credentials = CredentialsMode::SameOrigin;
            }
        }
        let request = Request {
            document: document.clone(),
            origin: self.origin.clone(),
            fetcher: self.fetcher.clone(),
            policy: self.policy.clone(),
            reports: self.reports.clone(),
            csp: csp.clone(),
            nonce: el.attr("nonce").map(str::to_owned),
            hashes: script_integrity::parse(el.attr("integrity").unwrap_or("")).ok_or(())?,
            mode: req.mode,
            module: None,
            encoding: el
                .attr("charset")
                .and_then(Encoding::from_label)
                .unwrap_or(self.encoding),
            max_bytes: self.limits.source_bytes,
        };
        let asynchronous = inserted.is_some() || el.attr("async").is_some();
        let ordered = inserted == Some(false) && el.attr("async").is_none();
        let defer = el.attr("defer").is_some();
        let blob = req.url.scheme() == "blob";
        self.started += 1;
        doc.pin(id);
        if ordered {
            self.ordered.push_back(id);
        }
        if blob {
            // A `blob:` script resolves now, on this thread (the store is the document's); it
            // then waits, runs and orders like a fetched one.
            let outcome = request.blob(&req.url, self.blobs.as_ref());
            self.waiting.insert(
                id,
                Pending {
                    token: CancelToken::new(),
                    deadline: Instant::now() + TIMEOUT,
                    asynchronous,
                    outcome: None,
                },
            );
            self.received((id, outcome));
            if asynchronous {
                self.hub.wake();
            }
        } else {
            self.queued.push_back(Box::new(Queued {
                id,
                request,
                req,
                asynchronous,
            }));
            self.fill();
        }
        if !asynchronous {
            if !defer {
                return Ok(Some(self.wait(id)));
            }
            self.deferred.push_back(id);
        }
        Ok(None)
    }

    /// Fetches `queued` on the pool and waits on it. A busy pool gives it back; a pool that
    /// cannot run anything fails it like a fetch that failed.
    fn submit(&mut self, queued: Box<Queued>) -> Result<(), Box<Queued>> {
        let token = CancelToken::new();
        let (tx, hub, cancel) = (self.tx.clone(), self.hub.clone(), token.clone());
        let (id, asynchronous) = (queued.id, queued.asynchronous);
        let (request, req) = (queued.request.clone(), queued.req.clone());
        let submitted = self.pool.try_submit(Box::new(move || {
            let outcome = catch_unwind(AssertUnwindSafe(|| request.fetch(req, &cancel)))
                .unwrap_or(Outcome::Failed);
            if !cancel.is_cancelled() && tx.send((id, outcome)).is_ok() && asynchronous {
                hub.wake();
            }
        }));
        let outcome = match submitted {
            Ok(()) => None,
            Err(SubmitError::Busy) => return Err(queued),
            Err(_) => Some(Outcome::Failed),
        };
        let failed = outcome.is_some();
        self.waiting.insert(
            id,
            Pending {
                token,
                deadline: Instant::now() + TIMEOUT,
                asynchronous,
                outcome,
            },
        );
        if failed && asynchronous && !self.ordered.contains(&id) {
            self.ready.push_back(id);
        }
        Ok(())
    }

    /// Submits queued scripts while fewer than `MAX_PENDING` are waiting. When the pool is
    /// busy, it tries again after `POOL_RETRY_DELAY` (see [`Loader::deadline`]).
    fn fill(&mut self) {
        while self.waiting.len() < MAX_PENDING
            && let Some(queued) = self.queued.pop_front()
        {
            if let Err(queued) = self.submit(queued) {
                self.queued.push_front(queued);
                self.retry_at = Some(Instant::now() + POOL_RETRY_DELAY);
                break;
            }
        }
    }

    fn received(&mut self, (id, outcome): Completion) {
        if let Some(p) = self.waiting.get_mut(&id) {
            p.outcome = Some(outcome);
            if p.asynchronous && !self.ordered.contains(&id) {
                self.ready.push_back(id);
            }
        }
    }

    fn take(&mut self, id: NodeId) -> Completion {
        let Some(pending) = self.waiting.remove(&id) else {
            return (id, Outcome::Failed);
        };
        pending.token.cancel();
        self.fill();
        (id, pending.outcome.unwrap_or(Outcome::Failed))
    }

    // One shared blocking budget, even with many slow or broken fetchers.
    fn wait(&mut self, id: NodeId) -> Completion {
        let start = Instant::now();
        // A queued script the parser now waits on is submitted at once, past `MAX_PENDING` by
        // at most this one: the slots may be held by async scripts that only run later.
        if let Some(i) = self.queued.iter().position(|q| q.id == id)
            && let Some(mut queued) = self.queued.remove(i)
        {
            while let Err(back) = self.submit(queued) {
                if start.elapsed() >= self.wait_left {
                    // Out of time: `take` below fails it.
                    break;
                }
                queued = back;
                std::thread::sleep(Duration::from_millis(2));
            }
        }
        while let Some(p) = self.waiting.get(&id) {
            if p.outcome.is_some() {
                break;
            }
            let deadline = p.deadline.min(start + self.wait_left);
            let Ok(done) = self
                .rx
                .recv_timeout(deadline.saturating_duration_since(Instant::now()))
            else {
                break;
            };
            self.received(done);
        }
        let had = std::mem::take(&mut self.wait_left);
        self.wait_left = had.saturating_sub(start.elapsed());
        if !had.is_zero() && self.wait_left.is_zero() {
            self.refusal = Some(format!(
                "scripts not loaded: a page may wait at most {:?} for its scripts",
                self.limits.fetch_wait
            ));
        }
        self.take(id)
    }

    pub(crate) fn deferred(&mut self) -> Option<Completion> {
        let id = self.deferred.pop_front()?;
        Some(self.wait(id))
    }

    pub(crate) fn next(&mut self) -> Option<Completion> {
        if self.retry_at.is_some_and(|at| at <= Instant::now()) {
            self.retry_at = None;
            self.fill();
        }
        while let Ok(done) = self.rx.try_recv() {
            self.received(done);
        }
        if let Some(&id) = self.ordered.front()
            && self
                .waiting
                .get(&id)
                .is_some_and(|p| p.outcome.is_some() || p.deadline <= Instant::now())
        {
            self.ordered.pop_front();
            return Some(self.take(id));
        }
        let id = self.ready.pop_front().or_else(|| {
            self.waiting
                .iter()
                .find(|(id, p)| {
                    p.asynchronous && !self.ordered.contains(id) && p.deadline <= Instant::now()
                })
                .map(|(&id, _)| id)
        })?;
        Some(self.take(id))
    }

    pub(crate) fn pending(&self) -> usize {
        self.waiting.len() + self.queued.len()
    }

    pub(crate) fn deadline(&self) -> Option<Instant> {
        if !self.ready.is_empty()
            || self
                .ordered
                .front()
                .and_then(|id| self.waiting.get(id))
                .is_some_and(|p| p.outcome.is_some())
        {
            return Some(Instant::now());
        }
        let fetches = self.waiting.values().map(|p| p.deadline).min();
        match (fetches, self.retry_at) {
            (Some(a), Some(b)) => Some(a.min(b)),
            (a, b) => a.or(b),
        }
    }

    pub(crate) fn cancel(&mut self, doc: &mut Document) {
        for (id, pending) in self.waiting.drain() {
            pending.token.cancel();
            doc.unpin(id);
        }
        self.retry_at = None;
        for queued in self.queued.drain(..) {
            doc.unpin(queued.id);
        }
        self.deferred.clear();
        self.ordered.clear();
        self.ready.clear();
        while self.rx.try_recv().is_ok() {}
    }
}

impl Drop for Loader {
    fn drop(&mut self) {
        for p in self.waiting.values() {
            p.token.cancel();
        }
    }
}
