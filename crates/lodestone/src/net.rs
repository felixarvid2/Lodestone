//! Networking services of a view (phase 6, M3.2): the services an embedder supplies, the fixed
//! worker pool, the document fetch that runs on it and the thread-safe waker.
//!
//! Threads: everything the embedder can observe (`View`, the delegate, events, history, the
//! page) stays on the embedder thread. Workers only run a [`Fetcher`] and read its body under
//! the limits; they hold clones of `Arc`s (fetcher, cancel token, result sender, wake hub) and
//! never the view. A worker's result goes through the view's `mpsc` channel and is applied by
//! `View::pump`.

use std::fmt;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver, Sender, SyncSender, TrySendError};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use crate::referrer::NavReferrer;
use lode_net::redirect::{FetchLimits, HopDecision, PolicyContext, fetch_with_redirects};
use lode_net::sniff::{DocumentType, mime_essence, sniff_document};
use lode_net::{
    CancelToken, Destination, FetchError, FetchRequest, Fetcher, Initiator, Origin, Url,
};

use crate::{EmbedderDelegate, Encoding, LoadError, NavigationId, Waker, download};

/// What an embedder supplies for a view, see [`crate::Engine::create_view_with`].
pub struct ViewServices {
    /// Navigation decisions, on the embedder thread.
    pub delegate: Box<dyn EmbedderDelegate>,
    /// Transport for `http(s)` (one fetcher is one network context). Without one, `http(s)`
    /// navigations fail with [`LoadError::UnsupportedScheme`].
    pub fetcher: Option<Arc<dyn Fetcher>>,
    /// Decides subresource requests. `None` allows everything. Images ask it on worker threads
    /// (`http(s)`, every redirect hop) or on the embedder thread (`data:` and `file:`); external
    /// stylesheets the same ([`crate::LoadMode::Immediate`] fetches `http(s)` sheets on the
    /// embedder thread). `<iframe>` documents ask it with [`Destination::Frame`] on the embedder
    /// thread, or on a pool worker for the redirect hops of an `http(s)` frame in
    /// [`crate::LoadMode::Deferred`]. Top-level documents never go through it.
    pub policy: Option<Arc<dyn ResourcePolicy>>,
}

impl ViewServices {
    /// Services with `delegate` only: no fetcher, no resource policy.
    pub fn new(delegate: Box<dyn EmbedderDelegate>) -> ViewServices {
        ViewServices {
            delegate,
            fetcher: None,
            policy: None,
        }
    }
}

impl fmt::Debug for ViewServices {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ViewServices")
            .field("fetcher", &self.fetcher.is_some())
            .field("policy", &self.policy.is_some())
            .finish_non_exhaustive()
    }
}

/// A subresource request for [`ResourcePolicy`] (the `(url, source_url, request_type)` triple of
/// an ad blocker).
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct ResourceRequest {
    pub url: Url,
    pub destination: Destination,
    /// The URL of the document that wants the resource.
    pub document_url: Url,
    /// The origin of that document.
    pub initiator: Origin,
    /// The request is a redirect hop of an earlier one (`url` is the hop's target).
    pub redirected: bool,
    /// The Fetch request mode: [`lode_net::RequestMode::Cors`] for `@font-face` fonts and for
    /// `<img>` and `<link rel=stylesheet>` with a `crossorigin` attribute, else `NoCors`.
    pub mode: lode_net::RequestMode,
}

/// A [`ResourcePolicy`] decision.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum ResourceDecision {
    Allow,
    Block,
}

/// Decides subresource requests (the ad-block hook). Meant for worker threads (`data:`/`file:` subresources and, in
/// [`crate::LoadMode::Immediate`], `http(s)` stylesheets call it on the embedder thread), once per hop, so
/// it must be `Send + Sync` and fast, and must not call into the view or block on the embedder
/// thread. Documents are decided by [`EmbedderDelegate::navigation_request`] instead.
pub trait ResourcePolicy: Send + Sync {
    /// Opt in to brokering a direct HTTP(S) iframe outside this View, after
    /// request policy passes. The host must enforce embedding response policy
    /// in a separate frame context before presenting its surface.
    fn isolate_frame(&self, _owner: &Url, _target: &Url) -> bool {
        false
    }

    fn resource_request(&self, request: &ResourceRequest) -> ResourceDecision;
}

/// Worker threads of an engine's pool (the design's `network_threads`).
pub(crate) const NETWORK_THREADS: usize = 4;
/// Jobs that may wait for a free worker. A full queue fails the navigation ("network busy")
/// instead of growing: with at most one live navigation per view this only fills when many views
/// start loads while every worker is stuck.
pub(crate) const QUEUE_CAPACITY: usize = 16;

pub(crate) type Job = Box<dyn FnOnce() + Send>;

/// A fixed pool of named threads (`lode-net-0` ...) started on the first job, so an engine that
/// never loads over the network never spawns a thread. No async runtime. Workers exit when the
/// last handle to the pool (the engine and its views) is dropped; they are never joined, because
/// one may be blocked in a transport read.
pub(crate) struct WorkerPool {
    sender: SyncSender<Job>,
    receiver: Arc<Mutex<Receiver<Job>>>,
    started: Mutex<Option<usize>>,
}

impl fmt::Debug for WorkerPool {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("WorkerPool").finish_non_exhaustive()
    }
}

impl WorkerPool {
    pub(crate) fn new() -> WorkerPool {
        let (sender, receiver) = mpsc::sync_channel(QUEUE_CAPACITY);
        WorkerPool {
            sender,
            receiver: Arc::new(Mutex::new(receiver)),
            started: Mutex::new(None),
        }
    }

    fn ensure_started(&self) -> usize {
        let Ok(mut started) = self.started.lock() else {
            return 0;
        };
        *started.get_or_insert_with(|| {
            let mut n = 0;
            for i in 0..NETWORK_THREADS {
                let rx = Arc::clone(&self.receiver);
                let spawned = std::thread::Builder::new()
                    .name(format!("lode-net-{i}"))
                    .spawn(move || worker_loop(&rx));
                if spawned.is_ok() {
                    n += 1;
                }
            }
            n
        })
    }

    /// Queues `job`; `Err` with a message if there is no worker or the queue is full.
    pub(crate) fn submit(&self, job: Job) -> Result<(), String> {
        self.try_submit(job).map_err(|e| e.to_string())
    }

    /// Queues `job`, telling a full queue (worth trying again later) from a pool that cannot
    /// run anything.
    pub(crate) fn try_submit(&self, job: Job) -> Result<(), SubmitError> {
        if self.ensure_started() == 0 {
            return Err(SubmitError::NoWorker);
        }
        self.sender.try_send(job).map_err(|e| match e {
            TrySendError::Full(_) => SubmitError::Busy,
            TrySendError::Disconnected(_) => SubmitError::Stopped,
        })
    }
}

/// Why [`WorkerPool::try_submit`] refused a job.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub(crate) enum SubmitError {
    /// No worker thread could be started.
    NoWorker,
    /// The queue is full: every worker is busy and [`QUEUE_CAPACITY`] jobs wait.
    Busy,
    /// The workers are gone.
    Stopped,
}

impl fmt::Display for SubmitError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            SubmitError::NoWorker => "could not start a network thread",
            SubmitError::Busy => "network busy: too many queued requests",
            SubmitError::Stopped => "network workers stopped",
        })
    }
}

/// How long a fetch the full worker queue refused waits before it is submitted again (see
/// [`PoolWait`]).
pub(crate) const POOL_RETRY_DELAY: Duration = Duration::from_millis(100);

/// How long one document's queued fetches of one kind (sheets, images, fonts) may wait for the
/// engine's full worker queue, from its first refusal with no job of theirs accepted since:
/// then every one still queued fails at once (one bound per document and kind, whatever the
/// number of its queued fetches or refusals).
pub(crate) const MAX_POOL_WAIT: Duration = Duration::from_secs(10);

/// What `PoolWait::poll` asks the loader to do.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub(crate) enum PoolPoll {
    /// Nothing waits for the pool.
    Idle,
    /// The deadline passed: fail every queued fetch (the wait is over).
    Expired,
    /// Submit the queue again (the next retry is already scheduled).
    Retry,
    /// Not yet.
    Wait,
}

/// A document loader's wait for the engine's full worker queue (its sheets, its images, its
/// fonts). The loader's `dispatch` reports each submission ([`PoolWait::accepted`],
/// [`PoolWait::refused`]) and keeps refused fetches queued, in order; `View::pump` polls it
/// with its `now`. Every time here is a pump's `now` (the embedder's clock): a refusal is
/// stamped by the first poll that sees it (the first refusal wakes the hub so that poll comes,
/// also when the refusal happens in a rendering update after the pump computed its wakeup),
/// never by the real-time clock.
#[derive(Debug, Default)]
pub(crate) struct PoolWait {
    /// A refusal came after the last accepted job and fetches stay queued.
    waiting: bool,
    /// The pump time of the first poll after that refusal: the deadline is this plus
    /// [`MAX_POOL_WAIT`]. `None` until stamped (or after an accepted job, until the next poll).
    since: Option<Instant>,
    /// When to submit the queue again (`None` until stamped).
    retry_at: Option<Instant>,
}

impl PoolWait {
    /// The pool took a job: the deadline counts from the next refusal, so a slow but moving pool
    /// does not fail the fetches still queued.
    pub(crate) fn accepted(&mut self) {
        self.since = None;
    }

    /// The full queue refused a job (the loader put it back at the front of its queue). The
    /// first refusal of a wait wakes the hub, so a pump stamps it and returns the retry time;
    /// a refusal outside the spaced retries neither moves nor shortens the deadline.
    pub(crate) fn refused(&mut self, hub: &WakeHub) {
        if !self.waiting {
            self.waiting = true;
            hub.wake();
        }
    }

    /// The end of a dispatch: `refused_last` says whether its last submission was refused
    /// (`None`: it tried none), `queue_empty` whether anything stays queued. What stays queued
    /// after an accepted job waits for the document's own running fetches, not for the pool.
    pub(crate) fn settle(&mut self, refused_last: Option<bool>, queue_empty: bool) {
        if queue_empty || refused_last == Some(false) {
            *self = PoolWait::default();
        }
    }

    /// Forgets the wait (the queue was dropped).
    pub(crate) fn clear(&mut self) {
        *self = PoolWait::default();
    }

    /// Stamps a refusal not yet stamped with `now`.
    fn stamp(&mut self, now: Instant) {
        if self.waiting {
            self.since.get_or_insert(now);
            self.retry_at.get_or_insert(now + POOL_RETRY_DELAY);
        }
    }

    /// What to do at the pump time `now`: retries are spaced by [`POOL_RETRY_DELAY`] from the
    /// pump that made them, so they stay spaced even if pumps are not.
    pub(crate) fn poll(&mut self, now: Instant) -> PoolPoll {
        if !self.waiting {
            return PoolPoll::Idle;
        }
        self.stamp(now);
        if self.since.is_some_and(|since| now >= since + MAX_POOL_WAIT) {
            self.clear();
            return PoolPoll::Expired;
        }
        if self.retry_at.is_some_and(|at| now >= at) {
            // Set first: a refusal by this retry asks for no extra pump, the wakeup covers it.
            self.retry_at = Some(now + POOL_RETRY_DELAY);
            return PoolPoll::Retry;
        }
        PoolPoll::Wait
    }

    /// When to poll again after a poll at `now` and the dispatch it led to (`None`: nothing
    /// waits). A wait the dispatch started (a job accepted, the next refused) is stamped with
    /// `now` too. While fetches stay queued the deadline is checked even if only the document's
    /// own running fetches hold them back.
    pub(crate) fn next(&mut self, now: Instant) -> Option<Instant> {
        self.stamp(now);
        let since = self.since.filter(|_| self.waiting)?;
        let deadline = since + MAX_POOL_WAIT;
        Some(self.retry_at.map_or(deadline, |at| at.min(deadline)))
    }
}

fn worker_loop(rx: &Mutex<Receiver<Job>>) {
    loop {
        // The lock is held only while waiting for a job, not while running it.
        let job = match rx.lock() {
            Ok(guard) => guard.recv(),
            Err(_) => return,
        };
        match job {
            Ok(job) => job(),
            Err(_) => return, // every sender is gone: the pool was dropped
        }
    }
}

/// The waker, shared with workers: a result is queued, then the waker is called once until the
/// next `pump()` clears the flag (coalescing).
pub(crate) struct WakeHub {
    pub(crate) workers: lode_js::dom::workers::Budget,
    /// Open WebSocket connections of the page and its frames.
    pub(crate) sockets: std::sync::atomic::AtomicUsize,
    waker: Mutex<Option<Waker>>,
    sent: AtomicBool,
}

impl WakeHub {
    pub(crate) fn new() -> WakeHub {
        WakeHub {
            workers: Default::default(),
            sockets: Default::default(),
            waker: Mutex::new(None),
            sent: AtomicBool::new(false),
        }
    }

    fn set(&self, waker: Waker) {
        if let Ok(mut w) = self.waker.lock() {
            *w = Some(waker);
        }
    }

    /// Calls the waker unless it was called since the last [`WakeHub::rearm`]. The waker runs
    /// outside the lock.
    pub(crate) fn wake(&self) {
        let waker = self.waker.lock().ok().and_then(|w| w.clone());
        if let Some(w) = waker
            && !self.sent.swap(true, Ordering::AcqRel)
        {
            w();
        }
    }

    /// `pump()` starts: the next result or edit wakes again.
    pub(crate) fn rearm(&self) {
        self.sent.store(false, Ordering::Release);
    }
}

/// A fetched document body, before decoding.
#[derive(Debug)]
pub(crate) struct FetchedDocument {
    /// Final HTTP status for passive, local CSP events.
    pub status: u16,
    /// The URL of the final response (after redirects, fragment inherited): the page URL.
    pub url: Url,
    /// What the response is, after sniffing.
    pub kind: DocumentType,
    /// The encoding named by the `charset` parameter of the response `Content-Type`, when it is
    /// a label of a supported encoding.
    pub encoding_hint: Option<Encoding>,
    pub body: Vec<u8>,
    /// The `Refresh` response header, unparsed (see the `refresh` module).
    pub refresh: Option<String>,
    pub modified: Option<i64>,
    pub document_referrer: Option<Url>,
    /// The `Referrer-Policy` response header, parsed (`Default` if absent or without a
    /// recognised token); the start of the page's policy (see the `referrer` module).
    pub referrer_policy: lode_net::ReferrerPolicy,
    /// The `Content-Security-Policy` header fields, parsed (see the `csp` module).
    pub csp: lode_net::Csp,
    /// Set when the response is a download instead of a page; `body` is then empty (it was not
    /// read).
    pub download: Option<DownloadMeta>,
}

/// What the embedder is told about a download response.
#[derive(Debug)]
pub(crate) struct DownloadMeta {
    /// The raw `Content-Disposition` header.
    pub disposition: Option<String>,
    /// The `Content-Type` essence.
    pub mime: Option<String>,
}

/// A worker's answer for navigation `nav`.
pub(crate) struct NetResult {
    pub nav: NavigationId,
    pub outcome: Result<FetchedDocument, LoadError>,
}

/// A transport that sends no `Referer`: what the loaders of a document without a referrer
/// source use (a `blob:` frame document, and `srcdoc` / `about:blank` documents inside one;
/// Fetch "determine request's referrer" strips local-scheme sources to no referrer). Every
/// request it passes on, redirect hops included, has `referrer` cleared, whatever the
/// document's or an element's Referrer Policy says.
pub(crate) struct NoReferrer(pub(crate) Arc<dyn Fetcher>);

impl NoReferrer {
    /// `fetcher` behind a [`NoReferrer`].
    pub(crate) fn wrap(fetcher: Arc<dyn Fetcher>) -> Arc<dyn Fetcher> {
        Arc::new(NoReferrer(fetcher))
    }
}

impl Fetcher for NoReferrer {
    fn cookie_jar(&self) -> Option<&lode_net::CookieJar> {
        self.0.cookie_jar()
    }

    fn document_cookies(&self) -> Option<Arc<dyn lode_net::cookies::DocumentCookies>> {
        self.0.document_cookies()
    }

    fn asks_first(&self) -> bool {
        self.0.asks_first()
    }

    fn open_socket(
        &self,
        req: &FetchRequest,
        protocols: &[String],
        sink: lode_net::websocket::SocketSink,
    ) -> Option<Box<dyn lode_net::websocket::Socket>> {
        self.0.open_socket(req, protocols, sink)
    }

    fn fetch(
        &self,
        req: &FetchRequest,
        cancel: &CancelToken,
    ) -> Result<lode_net::FetchResponse, FetchError> {
        if req.referrer.is_none() {
            return self.0.fetch(req, cancel);
        }
        let mut req = req.clone();
        req.referrer = None;
        self.0.fetch(&req, cancel)
    }
}

/// The network handles of one document's script loaders: the page's, or a frame's.
#[derive(Clone)]
pub(crate) struct ScriptNet {
    pub(crate) reports: crate::csp::Reports,
    pub(crate) pool: Arc<WorkerPool>,
    pub(crate) hub: Arc<WakeHub>,
    pub(crate) fetcher: Option<Arc<dyn Fetcher>>,
    pub(crate) policy: Option<Arc<dyn ResourcePolicy>>,
    /// The URL of the top-level page, for a frame's requests: cookies are sent and stored only
    /// for a request same-site with it. `None` for the page itself, whose document URL it is.
    pub(crate) top_level: Option<Url>,
    /// The engine's script bounds, which a frame's scripts share with the page's.
    pub(crate) limits: crate::ScriptLimits,
}

/// The per-view networking state.
pub(crate) struct NetState {
    pub(crate) pool: Arc<WorkerPool>,
    pub fetcher: Option<Arc<dyn Fetcher>>,
    pub policy: Option<Arc<dyn ResourcePolicy>>,
    pub hub: Arc<WakeHub>,
    results_tx: Sender<NetResult>,
    results_rx: Receiver<NetResult>,
    image_tx: Sender<crate::images::ImageResult>,
    image_rx: Receiver<crate::images::ImageResult>,
    sheet_tx: Sender<crate::stylesheets::SheetResult>,
    sheet_rx: Receiver<crate::stylesheets::SheetResult>,
    font_tx: Sender<crate::fonts::FontResult>,
    font_rx: Receiver<crate::fonts::FontResult>,
    frame_tx: Sender<crate::frames::FrameResult>,
    frame_rx: Receiver<crate::frames::FrameResult>,
    /// Frame fetches queued or running on the pool, across the view's pages.
    frame_in_flight: Arc<std::sync::atomic::AtomicUsize>,
}

impl NetState {
    pub(crate) fn new(
        pool: Arc<WorkerPool>,
        fetcher: Option<Arc<dyn Fetcher>>,
        policy: Option<Arc<dyn ResourcePolicy>>,
    ) -> NetState {
        let (results_tx, results_rx) = mpsc::channel();
        let (image_tx, image_rx) = mpsc::channel();
        let (sheet_tx, sheet_rx) = mpsc::channel();
        let (font_tx, font_rx) = mpsc::channel();
        let (frame_tx, frame_rx) = mpsc::channel();
        NetState {
            pool,
            fetcher,
            policy,
            hub: Arc::new(WakeHub::new()),
            results_tx,
            results_rx,
            image_tx,
            image_rx,
            sheet_tx,
            sheet_rx,
            font_tx,
            font_rx,
            frame_tx,
            frame_rx,
            frame_in_flight: Arc::new(std::sync::atomic::AtomicUsize::new(0)),
        }
    }

    /// What a document's script loaders (classic, module, `fetch()`) fetch with.
    pub(crate) fn script_net(&self) -> ScriptNet {
        ScriptNet {
            reports: Default::default(),
            pool: Arc::clone(&self.pool),
            hub: Arc::clone(&self.hub),
            fetcher: self.fetcher.clone(),
            policy: self.policy.clone(),
            top_level: None,
            limits: crate::ScriptLimits::default(),
        }
    }

    /// The handle a page's `<iframe>` loader uses to fetch on the pool.
    pub(crate) fn frame_net(&self) -> crate::frames::FrameNet {
        crate::frames::FrameNet {
            pool: Arc::clone(&self.pool),
            hub: Arc::clone(&self.hub),
            tx: self.frame_tx.clone(),
            in_flight: Arc::clone(&self.frame_in_flight),
        }
    }

    /// The next frame document result a worker queued, if any.
    pub(crate) fn try_recv_frame(&self) -> Option<crate::frames::FrameResult> {
        self.frame_rx.try_recv().ok()
    }

    /// The handle a page's image loader uses to fetch on the pool.
    pub(crate) fn image_net(&self) -> crate::images::ImageNet {
        crate::images::ImageNet {
            pool: Arc::clone(&self.pool),
            fetcher: self.fetcher.clone(),
            policy: self.policy.clone(),
            hub: Arc::clone(&self.hub),
            tx: self.image_tx.clone(),
            top_url: None,
            blobs: None,
            origin: None,
        }
    }

    /// The handle a page's stylesheet loader uses to fetch on the pool.
    pub(crate) fn sheet_net(&self) -> crate::stylesheets::SheetNet {
        crate::stylesheets::SheetNet {
            pool: Arc::clone(&self.pool),
            fetcher: self.fetcher.clone(),
            policy: self.policy.clone(),
            hub: Arc::clone(&self.hub),
            tx: self.sheet_tx.clone(),
            top_level: None,
        }
    }

    /// The next stylesheet result a worker queued, if any.
    pub(crate) fn try_recv_sheet(&self) -> Option<crate::stylesheets::SheetResult> {
        self.sheet_rx.try_recv().ok()
    }

    /// The handle a page's font loader uses to fetch on the pool.
    pub(crate) fn font_net(&self) -> crate::fonts::FontNet {
        crate::fonts::FontNet {
            pool: Arc::clone(&self.pool),
            fetcher: self.fetcher.clone(),
            policy: self.policy.clone(),
            hub: Arc::clone(&self.hub),
            tx: self.font_tx.clone(),
            top_url: None,
            blobs: None,
            origin: None,
        }
    }

    /// The next font result a worker queued, if any.
    pub(crate) fn try_recv_font(&self) -> Option<crate::fonts::FontResult> {
        self.font_rx.try_recv().ok()
    }

    /// The next image result a worker queued, if any.
    pub(crate) fn try_recv_image(&self) -> Option<crate::images::ImageResult> {
        self.image_rx.try_recv().ok()
    }

    pub(crate) fn set_waker(&self, waker: Waker) {
        self.hub.set(waker);
    }

    /// The next result a worker queued, if any.
    pub(crate) fn try_recv(&self) -> Option<NetResult> {
        self.results_rx.try_recv().ok()
    }

    /// Runs the document fetch for `nav` on a pool worker; the result arrives through
    /// [`NetState::try_recv`] and the waker is called after it was queued.
    pub(crate) fn spawn_document_fetch(
        &self,
        nav: NavigationId,
        fetcher: Arc<dyn Fetcher>,
        request: FetchRequest,
        options: DocumentOptions,
        limit: u64,
        cancel: CancelToken,
    ) -> Result<(), LoadError> {
        let tx = self.results_tx.clone();
        let hub = Arc::clone(&self.hub);
        let job: Job = Box::new(move || {
            // A panicking fetcher must not kill the worker or leave the navigation waiting.
            let outcome = catch_unwind(AssertUnwindSafe(|| {
                fetch_document(&*fetcher, &request, options, limit, &cancel)
            }))
            .unwrap_or_else(|_| Err(LoadError::Network("the fetcher panicked".into())));
            // The view may be gone; a failed send is fine.
            if !cancel.is_cancelled() && tx.send(NetResult { nav, outcome }).is_ok() {
                hub.wake();
            }
        });
        self.pool.submit(job).map_err(LoadError::Network)
    }
}

/// Page policy travels with the fetch, including for submissions with no referrer.
pub(crate) struct DocumentOptions {
    pub referrer: Option<NavReferrer>,
    pub force_download: bool,
    pub form_policy: Option<(Arc<lode_net::Csp>, Url)>,
}

/// Fetches a document through the redirect driver ([`fetch_with_redirects`]) and reads its body
/// under `limit`, the total deadline and `cancel`. Runs on a worker (deferred loads) or inline
/// (`LoadMode::Immediate`).
///
/// URL policy runs on every hop (scheme, bad ports, `file:`/`data:` gating, mixed content) with
/// destination `Document`, 20 hops at most. The delegate is `!Send`, so it cannot be asked per
/// hop on a worker: it decides the first URL before the fetch and the final URL after it (see
/// `View::finish_fetched`). The type is sniffed ([`sniff_document`]) from the final response.
pub(crate) fn fetch_document(
    fetcher: &dyn Fetcher,
    request: &FetchRequest,
    options: DocumentOptions,
    limit: u64,
    cancel: &CancelToken,
) -> Result<FetchedDocument, LoadError> {
    let limits = FetchLimits::new(limit, cancel.clone());
    // A page-caused navigation (link, form, refresh) carries the page as referrer source and
    // its policy; the embedder's own requests send none.
    let mut request = request.clone();
    let mut ctx = PolicyContext::new(Initiator::Embedder);
    if let Some(r) = &options.referrer {
        request.referrer_policy = r.policy;
        ctx.referrer_source = Some(&r.source);
    }
    let mut response = fetch_with_redirects(
        fetcher,
        request,
        ctx,
        &mut |hop| {
            if let Some((csp, source)) = &options.form_policy
                && !csp.allows_form_action(hop.to, source, true)
            {
                return HopDecision::Deny;
            }
            HopDecision::Follow
        },
        &limits,
    )
    .map_err(load_error_of_fetch)?;
    let disposition = response
        .response
        .header("content-disposition")
        .map(str::to_string);
    let mime = response.content_type().and_then(mime_essence);
    let referrer_policy = response.response.header("referrer-policy").map_or(
        lode_net::ReferrerPolicy::Default,
        lode_net::ReferrerPolicy::parse_header,
    );
    // A download is decided from the headers where possible, so its body is never read: the
    // response is dropped (the transport closes the connection) and the token stays untouched,
    // because cancelling it would also drop this result.
    let mut csp = lode_net::Csp::parse_headers(
        response
            .response
            .headers
            .iter()
            .filter(|(n, _)| n.eq_ignore_ascii_case("content-security-policy"))
            .map(|(_, v)| v.as_str()),
    );
    // Report-only policies: only their Trusted Types directives are read, and never refuse.
    csp.add_report_only_headers(
        response
            .response
            .headers
            .iter()
            .filter(|(n, _)| n.eq_ignore_ascii_case("content-security-policy-report-only"))
            .map(|(_, v)| v.as_str()),
    );
    let download_of = |mime: Option<String>| DownloadMeta {
        disposition: disposition.clone(),
        mime,
    };
    let declared_unrenderable = mime.as_deref().is_some_and(|m| {
        !matches!(m, "unknown/unknown" | "application/unknown" | "*/*")
            && matches!(
                sniff_document(response.content_type(), response.nosniff(), &[]),
                DocumentType::Other(ref o) if is_download_type(o)
            )
    });
    if options.force_download
        || disposition.as_deref().is_some_and(download::is_attachment)
        || declared_unrenderable
    {
        return Ok(FetchedDocument {
            status: response.response.status,
            url: response.url.clone(),
            kind: DocumentType::Other(mime.clone().unwrap_or_default()),
            encoding_hint: None,
            body: Vec::new(),
            refresh: None,
            modified: None,
            document_referrer: None,
            referrer_policy,
            csp: lode_net::Csp::default(),
            download: Some(download_of(mime)),
        });
    }
    let encoding_hint = response.content_type().and_then(charset_from_content_type);
    let body = response.read_body().map_err(load_error_of_fetch)?;
    let kind = sniff_document(response.content_type(), response.nosniff(), &body);
    let refresh = response.response.header("refresh").map(str::to_string);
    // A type only the body sniff found (no usable declared type) that cannot be rendered.
    if let DocumentType::Other(m) = &kind
        && (is_download_type(m) || xml_is_not_xhtml_with_hint(m, &body, encoding_hint))
    {
        return Ok(FetchedDocument {
            status: response.response.status,
            url: response.url.clone(),
            encoding_hint,
            body: Vec::new(),
            refresh: None,
            modified: None,
            document_referrer: None,
            referrer_policy,
            csp: lode_net::Csp::default(),
            download: Some(download_of(Some(m.clone()))),
            kind,
        });
    }
    Ok(FetchedDocument {
        status: response.response.status,
        url: response.url.clone(),
        kind,
        encoding_hint,
        body,
        refresh,
        document_referrer: response.referrer,
        modified: response
            .response
            .header("last-modified")
            .and_then(lode_net::cookies::parse_cookie_date),
        referrer_policy,
        csp,
        download: None,
    })
}

/// Whether a non-HTML, non-text document type becomes a download (everything the engine cannot
/// render as a document; the image types of `image_document` render).
fn is_download_type(mime: &str) -> bool {
    !is_xml_mime(mime) && !crate::image_document::decodable_mime(mime)
}

/// The types parsed as XML documents: `application/xhtml+xml` always, `application/xml` and
/// `text/xml` only when the root element is `html` in the XHTML namespace
/// ([`xml_is_not_xhtml_with_hint`] decides that once the body is read).
pub(crate) fn is_xml_mime(mime: &str) -> bool {
    matches!(
        mime,
        "application/xhtml+xml" | "application/xml" | "text/xml"
    )
}

/// The encoding named by the `charset` parameter of a `Content-Type` value (MIME Sniffing "parse
/// a MIME type", then Encoding "get an encoding"), if it is a label of a supported encoding.
/// `None` for an absent, malformed or unknown parameter.
pub(crate) fn charset_from_content_type(content_type: &str) -> Option<Encoding> {
    let mime = lode_net::data_url::parse_mime_type(content_type)?;
    Encoding::from_label(mime.parameter("charset")?)
}

/// An `application/xml` or `text/xml` body that is not an XHTML document: not renderable, so a
/// download. (`application/xhtml+xml` always renders: a broken document gets the error page.)
/// Decoded with the HTTP charset `hint` (see [`charset_from_content_type`]).
pub(crate) fn xml_is_not_xhtml_with_hint(mime: &str, body: &[u8], hint: Option<Encoding>) -> bool {
    matches!(mime, "application/xml" | "text/xml")
        && !lode_html::is_xhtml_document(&lode_html::decode_xml_with_encoding_hint(body, hint).0)
}

/// Whether a `file:` URL names an XHTML file by its extension (`.xht`, `.xhtml`).
pub(crate) fn is_xhtml_path(url: &Url) -> bool {
    url.scheme() == "file"
        && url.path().rsplit_once('.').is_some_and(|(_, ext)| {
            ext.eq_ignore_ascii_case("xht") || ext.eq_ignore_ascii_case("xhtml")
        })
}

/// Parses a document's source: as HTML, or as XML when `xml` is set. A well-formedness error
/// does not give a partial document but the error document ([`xml_error_page`]).
pub(crate) fn parse_source(text: &str, xml: bool, url: &Url) -> lode_html::ParseOutput {
    if xml {
        match lode_html::parse_xhtml(text) {
            Ok(parsed) => return parsed,
            Err(e) => return lode_html::parse_document(&xml_error_page(&e, url)),
        }
    }
    lode_html::parse_document(text)
}

/// The "XML Parsing Error" document: the message and the position, no part of the page. Every
/// dynamic value is escaped as text.
pub(crate) fn xml_error_page(error: &lode_html::XmlError, url: &Url) -> String {
    let mut html = String::from(
        "<!DOCTYPE html><html><head><meta charset=\"utf-8\"><title>XML Parsing Error</title>\
         <style>body{font-family:sans-serif;margin:48px auto;max-width:640px;color:#333}\
         h1{font-size:24px}code{word-break:break-all}</style></head>\
         <body id=\"xml-error\"><h1>XML Parsing Error</h1><p>This page contains the following error:</p><p>",
    );
    escape_html_into(&error.message, &mut html);
    html.push_str("</p><p>Line ");
    html.push_str(&error.line.to_string());
    html.push_str(", column ");
    html.push_str(&error.column.to_string());
    html.push_str(" of <code>");
    escape_html_into(url.as_str(), &mut html);
    html.push_str("</code></p></body></html>");
    html
}

/// Whether a document of this kind is parsed as XML (see [`is_xml_mime`]).
pub(crate) fn is_xml_kind(kind: &DocumentType) -> bool {
    matches!(kind, DocumentType::Other(m) if is_xml_mime(m))
}

pub(crate) fn load_error_of_fetch(e: FetchError) -> LoadError {
    match e {
        FetchError::Cancelled => LoadError::Aborted,
        FetchError::TimedOut => LoadError::TimedOut,
        FetchError::TooLarge { limit } => LoadError::TooLarge { limit },
        FetchError::Network(m) => LoadError::Network(m),
        FetchError::Io(m) => LoadError::Io(m),
        FetchError::Blocked(r) => LoadError::Blocked(r.to_string()),
        FetchError::TooManyRedirects => LoadError::TooManyRedirects,
        FetchError::BadRedirect(m) => LoadError::Network(format!("bad redirect: {m}")),
        other => LoadError::Network(other.to_string()),
    }
}

/// Plain text as a document: `text/plain` is rendered as the HTML Standard's "plain text file"
/// does, a `<pre>` with the text. This is built as an escaped HTML string that goes through the
/// normal parser (not as a hand-built DOM), so every later step is the same as for HTML. A
/// leading line feed is doubled because the parser drops the first one after `<pre>`. Long lines
/// wrap (`pre-wrap`), as in browsers.
pub(crate) fn plain_text_document(text: &str) -> String {
    let mut html = String::with_capacity(text.len() + 256);
    html.push_str(
        "<!DOCTYPE html><html><head><meta charset=\"utf-8\">\
         <style>pre{margin:0;white-space:pre-wrap;overflow-wrap:break-word}</style></head><body><pre>",
    );
    if text.starts_with(['\n', '\r']) {
        html.push('\n');
    }
    escape_html_into(text, &mut html);
    html.push_str("</pre></body></html>");
    html
}

/// Escapes `&`, `<`, `>`, `"` and `'`.
pub(crate) fn escape_html_into(text: &str, out: &mut String) {
    for c in text.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&#39;"),
            c => out.push(c),
        }
    }
}

/// The built-in error page (decision 5): no subresources, no script, every dynamic value escaped
/// as text.
pub(crate) fn error_page_html(failed_url: &str, error: &LoadError) -> String {
    let mut html = String::from(
        "<!DOCTYPE html><html><head><meta charset=\"utf-8\"><title>Page failed to load</title>\
         <style>body{font-family:sans-serif;margin:48px auto;max-width:640px;color:#333}\
         h1{font-size:24px}code{word-break:break-all}</style></head>\
         <body><h1>This page could not be loaded</h1><p><code>",
    );
    escape_html_into(failed_url, &mut html);
    html.push_str("</code></p><p>");
    escape_html_into(&error.to_string(), &mut html);
    html.push_str("</p></body></html>");
    html
}

/// Decodes a fetched document by its sniffed type: HTML renders as is, plain text becomes a
/// `<pre>` document, everything else is `NotRenderable` (images are handled before, see
/// `image_document`; other types are downloads, see `fetch_document`, so in practice they never
/// get here). XHTML (and `application/xml` with an XHTML root) is decoded by its XML
/// declaration or the HTTP charset ([`lode_html::decode_xml_with_encoding_hint`]). HTML, plain
/// text and XHTML are decoded with the charset parameter of the response `Content-Type`, then
/// the BOM, the `<meta>` prescan (HTML) or XML declaration (XHTML), then UTF-8
/// ([`lode_html::decode_with_encoding_hint`]).
pub(crate) fn decode_document(doc: &FetchedDocument) -> Result<(String, Encoding), LoadError> {
    match &doc.kind {
        DocumentType::Html => Ok(lode_html::decode_with_encoding_hint(
            &doc.body,
            doc.encoding_hint,
        )),
        DocumentType::PlainText => {
            let (text, encoding) =
                lode_html::decode_with_encoding_hint(&doc.body, doc.encoding_hint);
            Ok((plain_text_document(&text), encoding))
        }
        DocumentType::Other(mime) if is_xml_mime(mime) => {
            if xml_is_not_xhtml_with_hint(mime, &doc.body, doc.encoding_hint) {
                return Err(LoadError::NotRenderable { mime: mime.clone() });
            }
            Ok(lode_html::decode_xml_with_encoding_hint(
                &doc.body,
                doc.encoding_hint,
            ))
        }
        DocumentType::Other(mime) => Err(LoadError::NotRenderable { mime: mime.clone() }),
        // `DocumentType` is non_exhaustive.
        _ => Err(LoadError::NotRenderable {
            mime: "unknown".into(),
        }),
    }
}

/// The Resource Timing record of a fetch for a page's timeline, filtered by the TAO result of
/// every redirect hop (see `lode_net::timing`). `name` is the URL the page requested.
pub(crate) fn timing_record(
    name: &Url,
    initiator: &'static str,
    timing: &lode_net::timing::ResourceTiming,
) -> lode_js::dom::ResourceTiming {
    let r = timing.report(std::time::Instant::now());
    lode_js::dom::ResourceTiming {
        name: name.as_str().to_owned(),
        initiator,
        start: r.start,
        end: r.end,
        phases: r.phases.map(|p| lode_js::dom::ResourcePhases {
            redirect: p.redirect,
            fetch_start: p.fetch_start,
            request_start: p.request_start,
            response_start: p.response_start,
            secure: p.secure,
        }),
        status: r.status,
        transfer_size: r.transfer_size,
        encoded_body_size: r.encoded_body_size,
        decoded_body_size: r.decoded_body_size,
    }
}

/// `record` for a page whose origin is opaque (HTML given to `View::load_html`, error pages).
/// Its image, sheet and font requests still name the document URL's origin, so the TAO result
/// was computed for the wrong origin: keep only the start and end (fail closed).
pub(crate) fn opaque_page_record(
    record: lode_js::dom::ResourceTiming,
) -> lode_js::dom::ResourceTiming {
    lode_js::dom::ResourceTiming {
        phases: None,
        status: 0,
        transfer_size: 0,
        encoded_body_size: 0,
        decoded_body_size: 0,
        ..record
    }
}

/// An engine pool whose 4 workers and 16 queue slots all hold jobs that wait for `gate` (unit
/// tests of the loaders' waits for a full pool).
#[cfg(test)]
pub(crate) fn full_pool(gate: &Arc<AtomicBool>) -> Arc<WorkerPool> {
    let pool = Arc::new(WorkerPool::new());
    let workers = pool.ensure_started();
    assert_eq!(workers, NETWORK_THREADS, "starts every worker");
    // A full pool accepts one job per worker (each blocked on the gate) plus `QUEUE_CAPACITY`
    // queued jobs before the queue refuses one. Keep submitting until every job stays: a
    // freshly started worker may not have taken its job yet, which would leave a queue slot
    // free for a loader to submit into later.
    let capacity = workers + QUEUE_CAPACITY;
    let mut accepted = 0;
    loop {
        let gate = Arc::clone(gate);
        let job: Job = Box::new(move || {
            while !gate.load(Ordering::SeqCst) {
                std::thread::sleep(Duration::from_millis(1));
            }
        });
        match pool.try_submit(job) {
            Ok(()) => accepted += 1,
            Err(SubmitError::Busy) if accepted >= capacity => return pool,
            Err(SubmitError::Busy) => std::thread::sleep(Duration::from_millis(1)),
            Err(e) => panic!("{e}"),
        }
    }
}
