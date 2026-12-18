//! External stylesheets (phase 6, M3.6): `<link rel=stylesheet>` and `@import`.
//!
//! The author sheets of a page are the `<style>` elements and the `<link>` elements in tree
//! order (`lode_css::author_stylesheets_with`). A usable link (HTML §4.6.7) has a `rel` with the
//! `stylesheet` token (ASCII case-insensitive) and without `alternate`, no `disabled` attribute,
//! a `type` that is empty or `text/css`, and a non-empty `href`. Its `media` attribute gates the
//! sheet like an `@media` block around it: the sheet is loaded and parsed whatever the query says
//! and the cascade evaluates the query against the current viewport, so a resize or a changed
//! window applies it without a reload.
//!
//! A loaded sheet contributes its `@import` sheets first (in rule order, each gated by the
//! media list of its import and of everything above it), then its own rules, so the cascade
//! order of a link is the order of the flattened import tree. Imports nest at most
//! [`MAX_IMPORT_DEPTH`] levels deep, a page loads at most [`MAX_SHEETS_PER_PAGE`] external sheets
//! (links and imports, each use counted), and a sheet that imports a sheet of its own import
//! chain (a cycle) is skipped at the repeat.
//!
//! Loading (M3.6, asynchronous part): `data:` and `file:` sheets are read on the embedder thread
//! during the build, as before. An `http(s)` sheet depends on the view's [`crate::LoadMode`]:
//!
//! * [`FetchMode::Async`] ([`crate::LoadMode::Deferred`], the mode of an embedder with an event
//!   loop): the sheet is fetched on the engine's worker pool (cancel token and generation as for
//!   images, at most `limits::MAX_CONCURRENT_FETCHES_PER_VIEW` at a time) and the embedder thread
//!   never waits for it. A pending sheet contributes nothing to the cascade yet. When a result
//!   arrives `View::pump` marks the sheets dirty and the page restyles: the author sheets are
//!   collected again from the document in tree order, so a sheet that arrives late sits at its
//!   document position (not at the end), and a late sheet's `@import`s are discovered at that
//!   point, load asynchronously in turn and keep their place in the import tree. Rendering waits
//!   for the sheets pending at the build, see `View::pump` and [`BLOCKING_TIMEOUT`].
//! * [`FetchMode::Inline`] ([`crate::LoadMode::Immediate`], the default, used by tests and
//!   `load_html`): deterministic, the fetches run one after the other on the calling thread
//!   inside the build with [`BLOCKING_TIMEOUT`] as the budget of all of them together. A sheet
//!   that has not been started when the budget is gone is fetched asynchronously instead (it
//!   restyles the page when it arrives); one that times out mid-fetch fails.
//!
//! A `<link>` inserted, or whose `href` changed, after the load follows the same mode.
//! Sheets are collected again on every restyle that follows a `<link>` or `<style>` change or
//! an arrival (each collection parses every sheet again: bounded by [`MAX_SHEETS_PER_PAGE`] and
//! the byte budget, and arrivals of one pump are coalesced into one collection).
//!
//! `<link rel=stylesheet crossorigin>` fetches the sheet, and what it imports, in CORS mode (see
//! [`crate::crossorigin`]); a failed CORS check fails the sheet. Results are keyed by URL and mode.
//!
//! Per URL, for destination `Style`: `lode_net::policy::check_request` (schemes, bad ports,
//! `file:` only from a `file:` document, an `http:` sheet on an `https:` page is blocked), then
//! the embedder's [`ResourcePolicy`] if any (on the embedder thread here, and once per redirect
//! hop for `http(s)`); a policy block queues [`crate::ViewEvent::ResourceBlocked`]. Then `data:`
//! (`lode_net::data_url`), `file:` (when [`crate::EngineConfig`] allows it) or, for `http(s)`,
//! the view's [`Fetcher`] through `lode_net::redirect::fetch_with_redirects`. A network response
//! must be 2xx and, if it names a type, `text/css`. Sheets are at most
//! `limits::MAX_STYLESHEET_BYTES`, and the sheets of one page at most
//! `limits::MAX_SUBRESOURCE_TOTAL_BYTES` together. The text is UTF-8 (a BOM is removed, bad
//! bytes become U+FFFD); the HTTP charset and `@charset` are not used.
//!
//! Results (text or failure) are kept per page by URL, so a restyle after a DOM mutation does
//! not fetch again. Pending fetches are cancelled when the page is dropped (a new navigation
//! committed) or by `View::stop` (they count as failed); a result of an earlier page or of a
//! cancelled fetch is dropped by its generation.

use std::collections::{HashMap, HashSet, VecDeque};
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc::Sender;
use std::time::{Duration, Instant};

use crate::referrer::NavReferrer;
use lode_css::{MediaCondition, Origin, Stylesheet};
use lode_dom::{Document, NodeId};
use lode_net::limits;
use lode_net::policy::{self, Initiator, Verdict};
use lode_net::redirect::{FetchLimits, HopDecision, PolicyContext, fetch_with_redirects};
use lode_net::{CancelToken, Destination, FetchRequest, Fetcher, ReferrerPolicy};
use url::Url;

use crate::crossorigin::CrossOrigin;
use crate::net::{
    Job, ResourceDecision, ResourcePolicy, ResourceRequest, SubmitError, WakeHub, WorkerPool,
};

/// What a sheet load is keyed by: the same URL with and without CORS are two loads.
type Key = (Url, CrossOrigin);

/// Deepest `@import` nesting loaded: a `<link>` sheet is level 0, what it imports level 1.
pub const MAX_IMPORT_DEPTH: usize = 8;
/// Most external sheets (links and imports, every use counted) applied to one page.
pub const MAX_SHEETS_PER_PAGE: usize = 256;
/// Time all inline network sheet fetches of one page build may take together
/// ([`FetchMode::Inline`]), and how long the first paint of a page waits for the sheets that
/// were pending at the build ([`FetchMode::Async`]), measured from the start of the build.
pub const BLOCKING_TIMEOUT: Duration = Duration::from_secs(2);
/// Longest text a CSSOM mutation of a `<link>` sheet may give the sheet (the CSSOM's own cap).
pub const MAX_LINK_OVERRIDE_BYTES: usize = 256 * 1024;
/// Most bytes of CSSOM replacement text held for the `<link>` sheets of one page together.
/// At most [`MAX_SHEETS_PER_PAGE`] links have replacement text.
pub const MAX_LINK_OVERRIDE_TOTAL_BYTES: usize = 4 * 1024 * 1024;

/// What loading the external stylesheets of the current page did, see
/// [`crate::View::stylesheet_stats`].
#[derive(Copy, Clone, Debug, Default, PartialEq, Eq)]
pub struct StylesheetStats {
    /// `<link>` elements that are stylesheet links (rel, type, `disabled` and `href` checked).
    pub links: usize,
    /// External sheets applied, links and imports, each use counted.
    pub applied: usize,
    /// Sheets that could not be applied: blocked by URL policy or [`ResourcePolicy`], not
    /// loadable (no fetcher, file access off), failed, too large, out of budget, cancelled or
    /// of the wrong type.
    pub failed: usize,
    /// The part of `failed` that the embedder's [`ResourcePolicy`] blocked.
    pub blocked: usize,
    /// Sheets (links or imports) not loaded because of a cycle, a depth over
    /// [`MAX_IMPORT_DEPTH`] or the [`MAX_SHEETS_PER_PAGE`] cap.
    pub imports_skipped: usize,
    /// Bytes of sheet text held.
    pub bytes: u64,
    /// Distinct sheet URLs still being fetched (or waiting for a fetch slot) on the worker
    /// pool; they are not part of the cascade until they arrive.
    pub pending: usize,
}

/// How `http(s)` sheets are fetched during one collection, see the module documentation.
#[derive(Copy, Clone, Debug)]
pub(crate) enum FetchMode {
    /// On the calling thread, one after the other, within this budget.
    Inline(Duration),
    /// On the worker pool.
    Async,
}

/// A sheet that arrived, with the result of its fetch (see [`SheetCache::link_sheet`]).
#[derive(Debug)]
pub(crate) struct LoadedSheet {
    pub(crate) text: Arc<str>,
    /// The URL of the response after redirects (fragment removed).
    pub(crate) final_url: Url,
    /// Whether the response is CORS-same-origin with the document URL's origin: every URL of
    /// the redirect chain same-origin with it in `no-cors` mode, or a `cors`-mode fetch that
    /// passed the CORS check of every cross-origin hop, or a `data:` URL. A `file:` sheet is
    /// never clean (fail closed). Callers also require the document's real origin to be that
    /// of its URL, so a sandboxed (opaque) document has no clean sheets.
    pub(crate) clean: bool,
}

/// The outcome of fetching one URL.
#[derive(Clone, Debug)]
enum Fetched {
    Text(Arc<LoadedSheet>),
    Failed,
    Blocked,
    /// On the worker pool, not arrived yet (never stored in the results).
    Pending,
}

/// What a worker needs to fetch sheets, cloned from the view's network state.
#[derive(Clone)]
pub(crate) struct SheetNet {
    pub(crate) pool: Arc<WorkerPool>,
    pub(crate) fetcher: Option<Arc<dyn Fetcher>>,
    pub(crate) policy: Option<Arc<dyn ResourcePolicy>>,
    pub(crate) hub: Arc<WakeHub>,
    pub(crate) tx: Sender<SheetResult>,
    /// The top-level page's URL for a frame document's sheets (cookies go only with requests
    /// same-site with it); `None` for the page, whose document URL it is.
    pub(crate) top_level: Option<Url>,
}

/// A worker's answer for one sheet URL.
pub(crate) struct SheetResult {
    generation: u64,
    /// The URL as the page looked it up (before a mixed-content upgrade).
    url: Url,
    cors: CrossOrigin,
    outcome: SheetOutcome,
}

impl SheetResult {
    /// The generation of the cache that started the fetch.
    pub(crate) fn generation(&self) -> u64 {
        self.generation
    }
}

enum SheetOutcome {
    /// The body, the final URL, the origin-clean flag (see [`LoadedSheet::clean`]) and the
    /// Resource Timing of the fetch.
    Bytes(Vec<u8>, Url, bool, Box<lode_net::timing::ResourceTiming>),
    Failed,
    /// The resource policy blocked the request or a redirect hop.
    Blocked,
}

/// A fetch waiting for a free slot.
#[derive(Clone)]
struct QueuedFetch {
    url: Url,
    cors: CrossOrigin,
    fetch_url: Url,
    referrer: NavReferrer,
}

/// How long a fetch the full worker queue refused waits before it is submitted again (see
/// [`SheetCache::retry_refused`]).
pub(crate) const POOL_RETRY_DELAY: Duration = Duration::from_millis(100);

/// How long one document's queued sheets may wait for the engine's full worker queue, from
/// its first refusal until the document's queue drains: then every sheet still queued fails at
/// once (one bound per document, whatever the number of its queued sheets or refusals).
pub(crate) const MAX_POOL_WAIT: Duration = Duration::from_secs(10);

fn next_generation() -> u64 {
    static NEXT: AtomicU64 = AtomicU64::new(1);
    NEXT.fetch_add(1, Ordering::Relaxed)
}

/// Fetch results of one page by URL (fragment removed), kept across rebuilds of its sheets, and
/// the sheets still being fetched.
pub(crate) struct SheetCache {
    results: HashMap<Key, Fetched>,
    bytes: u64,
    /// Resource Timing records of fetched sheets, until the page's timeline takes them.
    pub(crate) timings: Vec<lode_js::dom::ResourceTiming>,
    /// URLs the resource policy blocked and that [`author_sheets`] has not reported yet.
    blocked: Vec<Url>,
    /// The document URL: the initiator of worker requests.
    document_url: Url,
    net: Option<SheetNet>,
    /// Identifies this page's results among those of earlier pages of the view.
    generation: u64,
    /// Cancels the running fetches; cancelled when the page is dropped.
    cancel: CancelToken,
    /// URLs queued or running (not yet in `results`).
    pending: HashSet<Key>,
    queue: VecDeque<QueuedFetch>,
    in_flight: usize,
    /// When the fetch at the front of `queue`, which the full worker queue refused, may be
    /// submitted again; `None` while nothing waits for the pool.
    retry_at: Option<Instant>,
    /// When the full worker queue first refused a fetch of this document since its queue was
    /// last empty: the queued sheets fail at this plus [`MAX_POOL_WAIT`].
    refused_since: Option<Instant>,
    /// Text that CSSOM mutations gave origin-clean `<link>` sheets, by element, with the key
    /// of the sheet it replaces: used only while the element still names that key and the
    /// fetched sheet is clean. Pruned to the links of the last collection (a removed link loses
    /// its text) and capped by [`MAX_SHEETS_PER_PAGE`] and [`MAX_LINK_OVERRIDE_TOTAL_BYTES`].
    overrides: HashMap<NodeId, (Key, Arc<str>)>,
    /// The document's `blob:` URL store and its real origin, the requester of every lookup
    /// (see `lode_net::blob`); `None`: `blob:` sheets fail.
    pub(crate) blobs: Option<(lode_net::blob::SharedBlobStore, lode_net::Origin)>,
    /// The `blob:` sheets each `<link>` used at the last collection: a link keeps the sheet of
    /// a URL revoked since, any other new use of a revoked URL fails.
    blob_uses: HashMap<NodeId, HashSet<Key>>,
}

impl std::fmt::Debug for SheetCache {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("SheetCache")
            .field("results", &self.results.len())
            .field("pending", &self.pending.len())
            .finish_non_exhaustive()
    }
}

impl Drop for SheetCache {
    fn drop(&mut self) {
        self.cancel.cancel();
    }
}

impl SheetCache {
    /// An empty cache for the document at `document_url`; `net` is `None` for a page that
    /// cannot use the worker pool (unit tests).
    pub(crate) fn new(document_url: &Url, net: Option<SheetNet>) -> SheetCache {
        SheetCache {
            results: HashMap::new(),
            bytes: 0,
            timings: Vec::new(),
            blocked: Vec::new(),
            document_url: document_url.clone(),
            net,
            generation: next_generation(),
            cancel: CancelToken::new(),
            pending: HashSet::new(),
            queue: VecDeque::new(),
            in_flight: 0,
            retry_at: None,
            refused_since: None,
            overrides: HashMap::new(),
            blobs: None,
            blob_uses: HashMap::new(),
        }
    }

    /// The live entry of a `blob:` URL in the document's own store, for the document's origin.
    fn blob_entry(&self, url: &Url) -> Option<lode_net::blob::BlobEntry> {
        let (store, origin) = self.blobs.as_ref()?;
        store.lock().ok()?.resolve(url, origin)
    }

    /// Identifies this cache's results among those of other documents (a frame's results come
    /// through the page's channel, see `frames::FrameSet::apply_sheet`).
    pub(crate) fn generation(&self) -> u64 {
        self.generation
    }

    /// Lets the cache fetch `http(s)` sheets on the worker pool (a frame document's, whose
    /// policy is known only after the cache is made).
    pub(crate) fn set_net(&mut self, net: SheetNet) {
        self.net = Some(net);
    }

    /// URLs the resource policy blocked that no [`author_sheets`] has reported yet (a frame's
    /// worker results are reported without waiting for its next collection).
    pub(crate) fn take_blocked(&mut self) -> Vec<Url> {
        std::mem::take(&mut self.blocked)
    }

    /// Distinct URLs queued or running.
    pub(crate) fn pending(&self) -> usize {
        self.pending.len()
    }

    /// Gives up every pending fetch (`View::stop`): running ones are cancelled, queued ones
    /// dropped, and all of them count as failed. Returns whether there were any.
    pub(crate) fn cancel_pending(&mut self) -> bool {
        let any = !self.pending.is_empty();
        self.cancel.cancel();
        self.cancel = CancelToken::new();
        self.queue.clear();
        self.in_flight = 0;
        self.retry_at = None;
        self.refused_since = None;
        for key in std::mem::take(&mut self.pending) {
            self.results.insert(key, Fetched::Failed);
        }
        any
    }

    /// Applies a worker's result. Returns whether it settled a pending URL (the sheets must be
    /// collected again); a result of another page, or of a URL no longer pending, is ignored.
    pub(crate) fn apply(&mut self, result: SheetResult) -> bool {
        let key = (result.url.clone(), result.cors);
        if result.generation != self.generation || !self.pending.remove(&key) {
            return false;
        }
        self.in_flight = self.in_flight.saturating_sub(1);
        let fetched = match result.outcome {
            // The workers ran in parallel, so the page budget is checked here.
            SheetOutcome::Bytes(bytes, final_url, clean, timing)
                if self.bytes.saturating_add(bytes.len() as u64)
                    <= limits::MAX_SUBRESOURCE_TOTAL_BYTES =>
            {
                self.bytes += bytes.len() as u64;
                if self.timings.len() < 256 {
                    self.timings
                        .push(crate::net::timing_record(&result.url, "link", &timing));
                }
                loaded(&bytes, final_url, clean)
            }
            SheetOutcome::Bytes(..) | SheetOutcome::Failed => Fetched::Failed,
            SheetOutcome::Blocked => {
                self.blocked.push(result.url.clone());
                Fetched::Blocked
            }
        };
        self.results.insert(key, fetched);
        self.dispatch();
        true
    }

    /// Queues the fetch of an `http(s)` URL; `Failed` when it cannot be loaded at all.
    fn start(
        &mut self,
        (url, cors): (&Url, CrossOrigin),
        fetch_url: Url,
        referrer: &NavReferrer,
    ) -> Fetched {
        if self.net.as_ref().is_none_or(|n| n.fetcher.is_none()) {
            return Fetched::Failed;
        }
        // The resource policy runs on the worker, where it may be slow.
        self.pending.insert((url.clone(), cors));
        self.queue.push_back(QueuedFetch {
            url: url.clone(),
            cors,
            fetch_url,
            referrer: referrer.clone(),
        });
        self.dispatch();
        // A pool that cannot run anything settles the URL as failed right away (a full queue
        // leaves it pending, see `retry_refused`).
        self.results
            .get(&(url.clone(), cors))
            .cloned()
            .unwrap_or(Fetched::Pending)
    }

    /// Submits again the fetches the full worker queue refused, once [`POOL_RETRY_DELAY`] has
    /// passed since the last spaced retry, and fails every queued sheet at once when the queue
    /// has waited [`MAX_POOL_WAIT`] since the first refusal. Returns whether a URL settled
    /// (failed: the sheets must be collected again) and when to call again (`None`: nothing
    /// waits for the pool).
    pub(crate) fn retry_refused(&mut self, now: Instant) -> (bool, Option<Instant>) {
        let Some(since) = self.refused_since else {
            return (false, None);
        };
        let before = self.pending.len();
        let deadline = since + MAX_POOL_WAIT;
        if now >= deadline {
            // The pool stayed full too long for this document: its queued sheets fail
            // together (running ones still arrive).
            for q in std::mem::take(&mut self.queue) {
                self.pending.remove(&(q.url.clone(), q.cors));
                self.results.insert((q.url, q.cors), Fetched::Failed);
            }
            self.retry_at = None;
            self.refused_since = None;
            return (self.pending.len() < before, None);
        }
        if self.retry_at.is_some_and(|at| now >= at) {
            // Refused again: wait from now, so the retries are spaced even if pumps are not (set
            // first, so the refusal asks for no extra pump: the wakeup below covers it).
            self.retry_at = Some(now + POOL_RETRY_DELAY);
            self.dispatch();
        }
        // While sheets stay queued, the deadline is checked even if only this document's own
        // running fetches hold them back.
        let next = self
            .refused_since
            .map(|_| self.retry_at.map_or(deadline, |at| at.min(deadline)));
        (self.pending.len() < before, next)
    }

    /// Submits queued fetches while fewer than `MAX_CONCURRENT_FETCHES_PER_VIEW` run. A full
    /// worker queue leaves the rest queued (and pending) for [`SheetCache::retry_refused`]:
    /// other documents' hanging fetches must not make this document's sheets fail for good.
    fn dispatch(&mut self) {
        while self.in_flight < limits::MAX_CONCURRENT_FETCHES_PER_VIEW {
            let Some(net) = &self.net else {
                break;
            };
            let Some(fetcher) = net.fetcher.clone() else {
                break;
            };
            let Some(next) = self.queue.pop_front() else {
                break;
            };
            let retry = next.clone();
            let job = sheet_job(
                fetcher,
                net.policy.clone(),
                (Arc::clone(&net.hub), net.tx.clone()),
                self.cancel.clone(),
                (self.generation, net.top_level.clone()),
                (
                    self.document_url.clone(),
                    (next.url.clone(), next.cors),
                    next.fetch_url,
                    next.referrer,
                ),
            );
            match net.pool.try_submit(job) {
                Ok(()) => {
                    self.in_flight += 1;
                    // The pool took a job: the deadline counts from the next refusal, so a slow
                    // but moving pool does not fail the sheets still queued behind this one.
                    self.refused_since = None;
                }
                Err(SubmitError::Busy) => {
                    // Every worker is busy and the queue is full: try again later, in order,
                    // within the document's one deadline (a refusal outside the spaced retries
                    // neither moves nor shortens it).
                    let now = Instant::now();
                    self.queue.push_front(retry);
                    self.refused_since.get_or_insert(now);
                    if self.retry_at.is_none() {
                        self.retry_at = Some(now + POOL_RETRY_DELAY);
                        // A refusal during a rendering update (a sheet the flush starts) comes
                        // after this pump computed its wakeup: ask for another pump, which
                        // returns the retry time.
                        net.hub.wake();
                    }
                    break;
                }
                Err(_) => {
                    // The pool is gone: the sheet fails.
                    self.pending.remove(&(retry.url.clone(), retry.cors));
                    self.results
                        .insert((retry.url, retry.cors), Fetched::Failed);
                }
            }
        }
        if self.queue.is_empty() || self.refused_since.is_none() {
            // Nothing waits for the pool (what is still queued waits for this document's own
            // running fetches, and `apply` dispatches it).
            self.retry_at = None;
            self.refused_since = None;
        }
    }
}

/// What the loader may use, borrowed from the view.
pub(crate) struct SheetServices<'a> {
    /// The document's URL: the initiator of requests (policy, mixed content, `file:` rule).
    pub document_url: &'a Url,
    /// The top-level page's URL for a frame's sheets: cookies go only with requests same-site
    /// with it. `None` for the page, whose document URL it is.
    pub top_level_url: Option<&'a Url>,
    /// The document base URL (`<base href>`, see `crate::base_url`): what `<link href>`, the
    /// `@import` of `<style>` elements and the `url()` of `<style>` elements resolve against.
    pub base_url: &'a Url,
    pub allow_file: bool,
    pub fetcher: Option<&'a Arc<dyn Fetcher>>,
    pub policy: Option<&'a Arc<dyn ResourcePolicy>>,
    /// The document's Referrer Policy (a `<link referrerpolicy>` overrides it for its sheet).
    /// The referrer source of a `<link>` and of the `@import` of a `<style>` is the document;
    /// that of an `@import` inside a fetched sheet is that sheet's URL. Sheets are cached by
    /// URL, so the first request for a URL decides its referrer.
    pub referrer_policy: ReferrerPolicy,
    /// The page's Content Security Policy: filters the `<style>` elements (the URL loads are
    /// checked by `policy`, which the page wraps).
    pub csp: &'a lode_net::Csp,
}

/// The author sheets of a page, in cascade order.
#[derive(Debug, Default)]
pub(crate) struct PageSheets {
    pub sheets: Vec<Stylesheet>,
    pub stats: StylesheetStats,
    /// URLs the [`ResourcePolicy`] blocked for the first time since the last collection.
    pub newly_blocked: Vec<Url>,
}

/// The `<style>` and `<link>` sheets of `document`, in tree order. Pending sheets are left out.
pub(crate) fn author_sheets(
    document: &Document,
    services: &SheetServices<'_>,
    cache: &mut SheetCache,
    mode: FetchMode,
) -> PageSheets {
    let deadline = match mode {
        FetchMode::Inline(timeout) => Some(Instant::now() + timeout),
        FetchMode::Async => None,
    };
    let loader = Loader {
        services,
        cache,
        deadline,
        stats: StylesheetStats::default(),
        pending_uses: 0,
        link_text: None,
        visited: HashSet::new(),
        holder: None,
        blob_seen: HashMap::new(),
    };
    let base = services.base_url;
    // The loader is used by both callbacks, one after the other, never at the same time.
    let loader = std::cell::RefCell::new(loader);
    let mut sheets = lode_css::author_stylesheets_gated(
        document,
        Some(base),
        |node| loader.borrow_mut().link(document, node),
        |sheet| loader.borrow_mut().style_imports(sheet),
        |node| crate::csp::style_element_allowed(services.csp, document, node),
    );
    append_constructed(&mut sheets, document, services.csp, Some(base));
    let mut loader = loader.into_inner();
    // Replacement text survives only for the links this collection saw (connected ones).
    let visited = std::mem::take(&mut loader.visited);
    loader
        .cache
        .overrides
        .retain(|node, _| visited.contains(node));
    loader.cache.blob_uses = std::mem::take(&mut loader.blob_seen);
    loader.stats.bytes = loader.cache.bytes;
    loader.stats.pending = loader.cache.pending.len();
    PageSheets {
        sheets,
        stats: loader.stats,
        newly_blocked: std::mem::take(&mut loader.cache.blocked),
    }
}

/// Constructed sheets have no nonce and no import loader. Use the same
/// policy as a nonce-less inline style, including in the partial document.
pub(crate) fn append_constructed(
    sheets: &mut Vec<Stylesheet>,
    doc: &Document,
    csp: &lode_net::Csp,
    base: Option<&Url>,
) {
    if csp.allows_inline(lode_net::InlineStyle::Element { nonce: None }) {
        sheets.extend(
            doc.adopted_styles()
                .iter()
                .chain(doc.registered_properties().iter().map(|(_, rule)| rule))
                .map(|text| lode_css::parse_stylesheet_with_base(text, Origin::Author, &[], base)),
        );
    }
}

struct Loader<'a, 'b> {
    services: &'a SheetServices<'a>,
    cache: &'b mut SheetCache,
    /// The end of the inline budget; `None` in [`FetchMode::Async`].
    deadline: Option<Instant>,
    stats: StylesheetStats,
    /// Uses (links and imports) of sheets that are pending, counted against the page cap.
    pending_uses: usize,
    /// The replacement text of the `<link>` sheet being loaded (level 0 only), see
    /// [`SheetCache::set_link_text`].
    link_text: Option<Arc<str>>,
    /// The `<link>` elements this collection looked at.
    visited: HashSet<NodeId>,
    /// The `<link>` whose sheets (and imports) are being loaded.
    holder: Option<NodeId>,
    /// The `blob:` sheets each link used in this collection (see `SheetCache::blob_uses`).
    blob_seen: HashMap<NodeId, HashSet<Key>>,
}

/// Whether the `rel` value has the `stylesheet` token and not `alternate`.
fn rel_is_stylesheet(rel: &str) -> bool {
    let mut stylesheet = false;
    for token in rel.split(|c: char| c.is_ascii_whitespace()) {
        if token.eq_ignore_ascii_case("alternate") {
            return false;
        }
        stylesheet |= token.eq_ignore_ascii_case("stylesheet");
    }
    stylesheet
}

/// Resolves a reference (surrounding ASCII white space removed) against `base`, fragment
/// removed. `None` for an empty or invalid reference.
fn resolve(base: &Url, reference: &str) -> Option<Url> {
    let reference = reference.trim_matches(|c: char| c.is_ascii_whitespace());
    if reference.is_empty() {
        return None;
    }
    let mut url = lode_net::join_url(base, reference)?;
    url.set_fragment(None);
    Some(url)
}

/// Whether `node` is in the document's tree (its ancestors reach the root).
fn connected(document: &Document, node: NodeId) -> bool {
    if document.element(node).is_none() {
        return false;
    }
    let root = document.root();
    let mut current = Some(node);
    while let Some(n) = current {
        if n == root {
            return true;
        }
        current = document.node(n).parent();
    }
    false
}

/// The cache key of a stylesheet `<link>` (`rel`, `type` and `href` checked, `disabled` not):
/// its URL resolved against `base` and its CORS mode (`<link crossorigin>`: the sheet, and what
/// it imports, is fetched in `cors` mode).
fn link_key(el: &lode_dom::ElementData, base: &Url) -> Option<Key> {
    if !el.attr("rel").is_some_and(rel_is_stylesheet) {
        return None;
    }
    if let Some(ty) = el.attr("type") {
        let ty = ty.trim_matches(|c: char| c.is_ascii_whitespace());
        if !ty.is_empty() && !ty.eq_ignore_ascii_case("text/css") {
            return None;
        }
    }
    let url = el.attr("href").and_then(|h| resolve(base, h))?;
    Some((url, CrossOrigin::from_attr(el.attr("crossorigin"))))
}

impl SheetCache {
    /// The text of the stylesheet `<link>` `node` if script in a document of origin `origin`
    /// may read it (CSSOM): the sheet has arrived, is origin-clean ([`LoadedSheet::clean`]) and
    /// `origin` is the origin of the document URL (so an opaque, sandboxed document reads none).
    pub(crate) fn readable_link_text(
        &self,
        document: &Document,
        node: NodeId,
        base: &Url,
        origin: &lode_net::Origin,
    ) -> Option<Arc<str>> {
        if origin.is_opaque() || *origin != lode_net::Origin::of(&self.document_url) {
            return None;
        }
        let el = document.element(node)?;
        if el.attr("disabled").is_some() {
            return None;
        }
        let key = link_key(el, base)?;
        self.clean_text(node, &key)
    }

    /// The text of the sheet of `key` for the link `node` when that sheet arrived and is clean:
    /// the CSSOM's replacement text if it made one for this key, else the fetched text.
    fn clean_text(&self, node: NodeId, key: &Key) -> Option<Arc<str>> {
        match self.results.get(key)? {
            Fetched::Text(sheet) if sheet.clean => Some(
                self.overrides
                    .get(&node)
                    .filter(|(k, _)| k == key)
                    .map_or_else(|| sheet.text.clone(), |(_, t)| t.clone()),
            ),
            _ => None,
        }
    }

    /// A CSSOM mutation of the `<link>` sheet of `node`: replaces its text with `text` if script
    /// in a document of origin `origin` may read it ([`SheetCache::readable_link_text`], checked
    /// again now), `node` is connected, and `text` is at most [`MAX_LINK_OVERRIDE_BYTES`] and
    /// fits the page caps on replacement text. A removed link's sheet is refused: the CSSOM
    /// keeps the sheet object, but its rules no longer apply to anything. The caller collects
    /// the sheets again. Returns whether the text was taken.
    pub(crate) fn set_link_text(
        &mut self,
        document: &Document,
        node: NodeId,
        (base, origin): (&Url, &lode_net::Origin),
        text: &str,
    ) -> bool {
        if text.len() > MAX_LINK_OVERRIDE_BYTES
            || !connected(document, node)
            || self
                .readable_link_text(document, node, base, origin)
                .is_none()
        {
            return false;
        }
        let others = self.overrides.iter().filter(|(n, _)| **n != node);
        let (count, bytes) = others.fold((0, 0), |(c, b), (_, (_, t))| (c + 1, b + t.len()));
        if count >= MAX_SHEETS_PER_PAGE || bytes + text.len() > MAX_LINK_OVERRIDE_TOTAL_BYTES {
            return false;
        }
        let Some(key) = document.element(node).and_then(|el| link_key(el, base)) else {
            return false;
        };
        self.overrides.insert(node, (key, Arc::from(text)));
        true
    }

    /// Drops the replacement text of links that are no longer in `document` or name another
    /// sheet now, as a collection of the sheets would (a frame document, which collects its
    /// sheets only after a taken mutation, calls this before each CSSOM query).
    pub(crate) fn prune_overrides(&mut self, document: &Document, base: &Url) {
        self.overrides.retain(|&node, (key, _)| {
            connected(document, node)
                && document
                    .element(node)
                    .and_then(|el| link_key(el, base))
                    .is_some_and(|k| k == *key)
        });
    }

    /// The loaded sheet for `url` fetched in mode `cors` (links and imports), for tests.
    #[cfg(test)]
    pub(crate) fn loaded(&self, url: &Url, cors: CrossOrigin) -> Option<Arc<LoadedSheet>> {
        match self.results.get(&(url.clone(), cors))? {
            Fetched::Text(sheet) => Some(sheet.clone()),
            _ => None,
        }
    }
}

impl Loader<'_, '_> {
    /// The sheets of one `<link>` element (none if it is not a usable stylesheet link).
    fn link(&mut self, document: &Document, node: NodeId) -> Vec<Stylesheet> {
        let Some(el) = document.element(node) else {
            return Vec::new();
        };
        self.visited.insert(node);
        if el.attr("disabled").is_some() {
            return Vec::new();
        }
        let Some((url, cors)) = link_key(el, self.services.base_url) else {
            return Vec::new();
        };
        self.stats.links += 1;
        // A CSSOM mutation's text replaces the fetched text of a clean sheet of the same key;
        // it is dropped once the link names another sheet.
        if self
            .cache
            .overrides
            .get(&node)
            .is_some_and(|(k, _)| *k != (url.clone(), cors))
        {
            self.cache.overrides.remove(&node);
        }
        self.link_text = self
            .cache
            .overrides
            .get(&node)
            .filter(|(k, _)| *k == (url.clone(), cors))
            .and_then(|_| self.cache.clean_text(node, &(url.clone(), cors)));
        let gates = vec![MediaCondition::parse(el.attr("media").unwrap_or(""))];
        let referrer = NavReferrer {
            source: self.services.document_url.clone(),
            policy: crate::referrer::element_policy(el, self.services.referrer_policy),
        };
        let mut out = Vec::new();
        self.holder = Some(node);
        self.load_sheet(
            &url,
            &gates,
            0,
            (&mut Vec::new(), &referrer),
            cors,
            &mut out,
        );
        self.holder = None;
        self.link_text = None;
        out
    }

    /// The sheets the `@import` rules of a `<style>` sheet load, resolved against the document
    /// base URL; the imports are level 1 of the import tree (the `<style>` is level 0).
    fn style_imports(&mut self, sheet: &Stylesheet) -> Vec<Stylesheet> {
        let mut out = Vec::new();
        let mut stack = Vec::new();
        let referrer = NavReferrer {
            source: self.services.document_url.clone(),
            policy: self.services.referrer_policy,
        };
        for import in sheet.imports() {
            let Some(target) = resolve(self.services.base_url, &import.href) else {
                continue;
            };
            let gates = [import.media.clone()];
            let none = CrossOrigin::None;
            self.load_sheet(&target, &gates, 1, (&mut stack, &referrer), none, &mut out);
        }
        out
    }

    /// Loads `url`, then its imports, and appends the sheets in cascade order (imports first).
    /// `stack` holds the URLs of the import chain above, for cycle detection. A pending sheet
    /// adds nothing, and neither do its imports (they are unknown until it arrives).
    fn load_sheet(
        &mut self,
        url: &Url,
        gates: &[MediaCondition],
        depth: usize,
        (stack, referrer): (&mut Vec<Url>, &NavReferrer),
        cors: CrossOrigin,
        out: &mut Vec<Stylesheet>,
    ) {
        if stack.contains(url) || self.stats.applied + self.pending_uses >= MAX_SHEETS_PER_PAGE {
            self.stats.imports_skipped += 1;
            return;
        }
        let loaded = match self.fetch(url, cors, referrer) {
            Fetched::Text(t) => t,
            Fetched::Failed => {
                self.stats.failed += 1;
                return;
            }
            Fetched::Blocked => {
                self.stats.failed += 1;
                self.stats.blocked += 1;
                return;
            }
            Fetched::Pending => {
                self.pending_uses += 1;
                return;
            }
        };
        self.stats.applied += 1;
        // `url()` and `@import` in the sheet resolve against the sheet's location: the URL of
        // its response, after redirects (CSSOM, "location").
        let base = &loaded.final_url;
        let text = match self.link_text.take() {
            Some(t) if depth == 0 && loaded.clean => t,
            _ => loaded.text.clone(),
        };
        let sheet = lode_css::parse_stylesheet_with_base(&text, Origin::Author, gates, Some(base));
        stack.push(url.clone());
        for import in sheet.imports() {
            let Some(target) = resolve(base, &import.href) else {
                continue;
            };
            if depth >= MAX_IMPORT_DEPTH {
                self.stats.imports_skipped += 1;
                continue;
            }
            let mut nested = gates.to_vec();
            nested.push(import.media.clone());
            // The referrer of an import is the importing sheet, under the document policy.
            let from_sheet = NavReferrer {
                source: url.clone(),
                policy: self.services.referrer_policy,
            };
            // An import of a CORS-enabled sheet is fetched in the same mode.
            self.load_sheet(&target, &nested, depth + 1, (stack, &from_sheet), cors, out);
        }
        stack.pop();
        out.push(sheet);
    }

    fn fetch(&mut self, url: &Url, cors: CrossOrigin, referrer: &NavReferrer) -> Fetched {
        let key = (url.clone(), cors);
        if url.scheme() == "blob" {
            // A new use needs the URL live now; a link that used it at the last collection
            // keeps its sheet after a revocation.
            let held = self.holder.is_some_and(|n| {
                self.cache
                    .blob_uses
                    .get(&n)
                    .is_some_and(|keys| keys.contains(&key))
            });
            if !held && self.cache.blob_entry(url).is_none() {
                return Fetched::Failed;
            }
            if let Some(n) = self.holder {
                self.blob_seen.entry(n).or_default().insert(key.clone());
            }
        }
        if let Some(known) = self.cache.results.get(&key) {
            return known.clone();
        }
        if self.cache.pending.contains(&key) {
            return Fetched::Pending;
        }
        let result = self.fetch_uncached(url, cors, referrer);
        match &result {
            Fetched::Text(t) => {
                self.cache.bytes += t.text.len() as u64;
            }
            Fetched::Blocked => self.cache.blocked.push(url.clone()),
            Fetched::Failed => {}
            // Recorded in `pending`, not in the results.
            Fetched::Pending => return result,
        }
        self.cache.results.insert(key, result.clone());
        result
    }

    fn fetch_uncached(&mut self, url: &Url, cors: CrossOrigin, referrer: &NavReferrer) -> Fetched {
        let doc = self.services.document_url;
        if url.scheme() == "blob" {
            return self.fetch_blob(url, cors);
        }
        let fetch_url =
            match policy::check_request(url, Destination::Style, Initiator::Document(doc)) {
                Verdict::Allow => url.clone(),
                Verdict::Upgrade(upgraded) => upgraded,
                _ => return Fetched::Failed,
            };
        let network = matches!(fetch_url.scheme(), "http" | "https");
        // Inline fetches need budget left; without it (or in async mode) the sheet goes to the
        // pool, where the resource policy is asked too.
        let inline_end = self.deadline.filter(|d| Instant::now() < *d);
        if network && inline_end.is_none() {
            return self.cache.start((url, cors), fetch_url, referrer);
        }
        let policy = self.services.policy.map(|p| &**p);
        if !policy_allows(policy, doc, &fetch_url, false, cors) {
            return Fetched::Blocked;
        }
        let (bytes, final_url, clean, timing) = match fetch_url.scheme() {
            // Fetch: a `data:` response is basic (same-origin), so the sheet is clean.
            "data" => {
                match lode_net::data_url::decode_data_url(&fetch_url, limits::MAX_STYLESHEET_BYTES)
                {
                    Ok(d) => (d.body, fetch_url.clone(), true, None),
                    Err(_) => return Fetched::Failed,
                }
            }
            // A `file:` response has no CORS headers: a CORS-enabled request for it fails.
            // `file:` origins are opaque: the sheet is never clean (fail closed).
            "file" if self.services.allow_file && !cors.is_cors() => {
                match lode_net::file::read_file(&fetch_url, limits::MAX_STYLESHEET_BYTES) {
                    Ok(b) => (b, fetch_url.clone(), false, None),
                    Err(_) => return Fetched::Failed,
                }
            }
            "http" | "https" => {
                let (Some(fetcher), Some(end)) = (self.services.fetcher, inline_end) else {
                    return Fetched::Failed;
                };
                let remaining = end.saturating_duration_since(Instant::now());
                match fetch_network_body(
                    fetcher.as_ref(),
                    policy,
                    (doc, self.services.top_level_url.unwrap_or(doc)),
                    &fetch_url,
                    Some(remaining),
                    (CancelToken::new(), referrer, cors),
                ) {
                    Ok((b, final_url, clean, timing)) => (b, final_url, clean, Some(timing)),
                    Err(true) => return Fetched::Blocked,
                    Err(false) => return Fetched::Failed,
                }
            }
            _ => return Fetched::Failed,
        };
        if self.cache.bytes.saturating_add(bytes.len() as u64) > limits::MAX_SUBRESOURCE_TOTAL_BYTES
        {
            return Fetched::Failed;
        }
        if let Some(timing) = timing
            && self.cache.timings.len() < 256
        {
            self.cache
                .timings
                .push(crate::net::timing_record(url, "link", &timing));
        }
        loaded(&bytes, final_url, clean)
    }
}

impl Loader<'_, '_> {
    /// A `blob:` sheet (refused by the URL policy for every destination): only from the
    /// document's own store, for its origin, while live; under the page's CSP (`style-src`,
    /// `blob:` only by an explicit scheme source) and the embedder's policy, the sheet size
    /// cap and the type rule of the network path (`text/css` or no type). The sheet is
    /// same-origin with the document (clean).
    fn fetch_blob(&mut self, url: &Url, cors: CrossOrigin) -> Fetched {
        let doc = self.services.document_url;
        if url.as_str().len() > lode_js::dom::navigation::MAX_URL_BYTES {
            return Fetched::Failed;
        }
        if !policy_allows(self.services.policy.map(|p| &**p), doc, url, false, cors) {
            return Fetched::Blocked;
        }
        let Some(entry) = self.cache.blob_entry(url) else {
            return Fetched::Failed;
        };
        let content_type = (!entry.content_type.is_empty()).then_some(entry.content_type.as_str());
        if entry.bytes.len() as u64 > limits::MAX_STYLESHEET_BYTES
            || !lode_net::sniff::stylesheet_allowed(content_type, false)
            || self.cache.bytes.saturating_add(entry.bytes.len() as u64)
                > limits::MAX_SUBRESOURCE_TOTAL_BYTES
        {
            return Fetched::Failed;
        }
        loaded(&entry.bytes, url.clone(), true)
    }
}

/// A [`Fetched::Text`] from the response bytes.
fn loaded(bytes: &[u8], mut final_url: Url, clean: bool) -> Fetched {
    final_url.set_fragment(None);
    Fetched::Text(Arc::new(LoadedSheet {
        text: decode(bytes),
        final_url,
        clean,
    }))
}

/// Whether the embedder's resource policy lets the page load `url`.
fn policy_allows(
    policy: Option<&dyn ResourcePolicy>,
    document_url: &Url,
    url: &Url,
    redirected: bool,
    cors: CrossOrigin,
) -> bool {
    let Some(policy) = policy else {
        return true;
    };
    let request = ResourceRequest {
        url: url.clone(),
        destination: Destination::Style,
        document_url: document_url.clone(),
        initiator: lode_net::Origin::of(document_url),
        redirected,
        mode: cors.request_mode(),
    };
    policy.resource_request(&request) == ResourceDecision::Allow
}

/// The job that fetches one sheet on a worker. `urls` is the document URL, the URL the page
/// looked up and the URL to fetch (upgraded for mixed content).
fn sheet_job(
    fetcher: Arc<dyn Fetcher>,
    policy: Option<Arc<dyn ResourcePolicy>>,
    (hub, tx): (Arc<WakeHub>, Sender<SheetResult>),
    cancel: CancelToken,
    (generation, top_level): (u64, Option<Url>),
    (document_url, (url, cors), fetch_url, referrer): (Url, Key, Url, NavReferrer),
) -> Job {
    Box::new(move || {
        // A panicking fetcher or policy must not kill the worker or leave the sheet pending.
        let outcome = catch_unwind(AssertUnwindSafe(|| {
            if !policy_allows(policy.as_deref(), &document_url, &fetch_url, false, cors) {
                return SheetOutcome::Blocked;
            }
            match fetch_network_body(
                &*fetcher,
                policy.as_deref(),
                (&document_url, top_level.as_ref().unwrap_or(&document_url)),
                &fetch_url,
                None,
                (cancel.clone(), &referrer, cors),
            ) {
                Ok((bytes, final_url, clean, timing)) => {
                    SheetOutcome::Bytes(bytes, final_url, clean, timing)
                }
                Err(true) => SheetOutcome::Blocked,
                Err(false) => SheetOutcome::Failed,
            }
        }))
        .unwrap_or(SheetOutcome::Failed);
        // The page may be gone; a failed send is fine.
        let result = SheetResult {
            generation,
            url,
            cors,
            outcome,
        };
        if !cancel.is_cancelled() && tx.send(result).is_ok() {
            hub.wake();
        }
    })
}

/// Fetches an `http(s)` sheet for the document at `doc.0` in the page at `doc.1` through
/// `fetcher` (redirects followed, `policy` asked for every hop). `timeout` replaces the default total timeout. `Err(true)` when the resource policy
/// blocked a redirect hop, `Err(false)` for any other failure (status, type, size, network).
/// On success: the body, the final URL, the origin-clean flag ([`LoadedSheet::clean`]) and
/// the Resource Timing of the fetch.
fn fetch_network_body(
    fetcher: &dyn Fetcher,
    policy: Option<&dyn ResourcePolicy>,
    (doc, top_level): (&Url, &Url),
    url: &Url,
    timeout: Option<Duration>,
    (cancel, referrer, cors): (CancelToken, &NavReferrer, CrossOrigin),
) -> Result<NetworkSheet, bool> {
    if timeout.is_some_and(|t| t.is_zero()) {
        return Err(false);
    }
    let mut request = FetchRequest::new(url.clone(), Destination::Style);
    request.referrer_policy = referrer.policy;
    request.initiator = Some(lode_net::Origin::of(doc));
    request.top_level_url = Some(top_level.clone());
    // `<link crossorigin>`: `cors` mode (after the initiator is set).
    let mut request = cors.apply(request);
    request
        .headers
        .push(("Accept".into(), "text/css,*/*;q=0.1".into()));
    let mut limits = FetchLimits::new(limits::MAX_STYLESHEET_BYTES, cancel);
    if let Some(t) = timeout {
        limits.timeout = t;
    }
    let mut ctx = PolicyContext::new(Initiator::Document(doc));
    ctx.referrer_source = Some(&referrer.source);
    let mut hop_blocked = false;
    let mut hook = |hop: &lode_net::redirect::RedirectHop<'_>| {
        if policy_allows(policy, doc, hop.to, true, cors) {
            HopDecision::Follow
        } else {
            hop_blocked = true;
            HopDecision::Deny
        }
    };
    let mut response = match fetch_with_redirects(fetcher, request, ctx, &mut hook, &limits) {
        Ok(r) => r,
        Err(_) => return Err(hop_blocked),
    };
    if !(200..300).contains(&response.response.status) {
        return Err(false);
    }
    // `text/css`, or no type at all unless `X-Content-Type-Options: nosniff` is set.
    if !lode_net::sniff::stylesheet_allowed(response.content_type(), response.nosniff()) {
        return Err(false);
    }
    // In `cors` mode the driver CORS-checked every cross-origin response (redirects included)
    // and failed the fetch otherwise. In `no-cors` mode one cross-origin URL anywhere in the
    // chain makes the response opaque, even if a later hop returns to the document's origin.
    let doc_origin = lode_net::Origin::of(doc);
    let clean = !doc_origin.is_opaque()
        && (cors.is_cors()
            || response
                .chain
                .iter()
                .chain([&response.url])
                .all(|u| lode_net::Origin::of(u) == doc_origin));
    let body = response.read_body().map_err(|_| false)?;
    let timing = Box::new(response.timing().clone());
    Ok((body, response.url, clean, timing))
}

/// The body, final URL, origin-clean flag and Resource Timing of a network sheet.
type NetworkSheet = (Vec<u8>, Url, bool, Box<lode_net::timing::ResourceTiming>);

/// Sheet bytes as text: UTF-8 without a BOM, bad sequences replaced.
fn decode(bytes: &[u8]) -> Arc<str> {
    let bytes = bytes.strip_prefix(b"\xEF\xBB\xBF").unwrap_or(bytes);
    Arc::from(String::from_utf8_lossy(bytes).as_ref())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// An engine pool whose 4 workers and 16 queue slots all hold jobs that wait for `gate`.
    fn full_pool(gate: &Arc<std::sync::atomic::AtomicBool>) -> Arc<WorkerPool> {
        let pool = Arc::new(WorkerPool::new());
        let mut settled = false;
        loop {
            let gate = Arc::clone(gate);
            let job: Job = Box::new(move || {
                while !gate.load(Ordering::SeqCst) {
                    std::thread::sleep(Duration::from_millis(1));
                }
            });
            match pool.try_submit(job) {
                Ok(()) => {}
                // Full once every worker has taken its job (they start on the first one).
                Err(SubmitError::Busy) if settled => return pool,
                Err(SubmitError::Busy) => {
                    std::thread::sleep(Duration::from_millis(50));
                    settled = true;
                }
                Err(e) => panic!("{e}"),
            }
        }
    }

    /// A cache on `pool` (fetching through `mock`) with the `https://a.test/` sheets `names`
    /// started, in order.
    fn cache_on(
        pool: Arc<WorkerPool>,
        mock: Arc<lode_net::MockFetcher>,
        names: &[&str],
    ) -> (SheetCache, std::sync::mpsc::Receiver<SheetResult>, Vec<Url>) {
        let doc = Url::parse("https://a.test/").unwrap();
        let (tx, rx) = std::sync::mpsc::channel();
        let net = SheetNet {
            pool,
            fetcher: Some(mock as Arc<dyn Fetcher>),
            policy: None,
            hub: Arc::new(WakeHub::new()),
            tx,
            top_level: None,
        };
        let mut cache = SheetCache::new(&doc, Some(net));
        let referrer = NavReferrer {
            source: doc.clone(),
            policy: ReferrerPolicy::Default,
        };
        let mut urls = Vec::new();
        for name in names {
            let url = doc.join(name).unwrap();
            let started = cache.start((&url, CrossOrigin::None), url.clone(), &referrer);
            assert!(matches!(started, Fetched::Pending), "{started:?}");
            urls.push(url);
        }
        (cache, rx, urls)
    }

    #[test]
    fn sheets_the_full_pool_refuses_are_retried_and_load() {
        let gate = Arc::new(std::sync::atomic::AtomicBool::new(false));
        let mock = Arc::new(lode_net::MockFetcher::new());
        for u in ["https://a.test/a.css", "https://a.test/b.css"] {
            mock.respond(u, 200, &[("Content-Type", "text/css")], b"p{color:red}");
        }
        let (mut cache, rx, urls) = cache_on(full_pool(&gate), mock, &["a.css", "b.css"]);
        // Refused, still pending, and not retried before the delay.
        assert_eq!(cache.pending(), 2);
        let now = Instant::now();
        let (settled, at) = cache.retry_refused(now);
        assert!(!settled);
        let at = at.expect("waits for the pool");
        assert!(at > now && at <= now + POOL_RETRY_DELAY, "{at:?}");
        // The burst ends: the next retry submits them and the results apply.
        gate.store(true, Ordering::SeqCst);
        let mut later = at;
        while cache.pending() > 0 {
            while let Ok(r) = rx.try_recv() {
                assert!(cache.apply(r));
            }
            assert!(later < at + Duration::from_secs(5), "never submitted");
            later += POOL_RETRY_DELAY;
            cache.retry_refused(later);
            std::thread::sleep(Duration::from_millis(5));
        }
        for url in &urls {
            assert!(cache.loaded(url, CrossOrigin::None).is_some(), "{url}");
        }
        assert_eq!(cache.retry_refused(later + MAX_POOL_WAIT), (false, None));
    }

    #[test]
    fn a_documents_queued_sheets_fail_together_when_the_pool_stays_full() {
        let gate = Arc::new(std::sync::atomic::AtomicBool::new(false));
        let (mut cache, _rx, urls) = cache_on(
            full_pool(&gate),
            Arc::new(lode_net::MockFetcher::new()),
            &["a.css", "b.css", "c.css"],
        );
        let begin = Instant::now();
        // Every start was refused (unspaced): the bound is one deadline for the document, so
        // spaced retries up to it keep all three pending.
        let mut now = begin;
        while now + POOL_RETRY_DELAY < begin + MAX_POOL_WAIT - Duration::from_millis(50) {
            now += POOL_RETRY_DELAY;
            let (settled, at) = cache.retry_refused(now);
            assert!(!settled);
            // The next retry, or the deadline when it comes first.
            assert!(
                at.is_some_and(|at| at > now && at <= now + POOL_RETRY_DELAY),
                "{at:?}"
            );
            assert_eq!(cache.pending(), 3);
        }
        // At the deadline all of them fail at once, and nothing waits any more.
        assert_eq!(cache.retry_refused(begin + MAX_POOL_WAIT), (true, None));
        assert_eq!(cache.pending(), 0);
        for url in urls {
            assert!(matches!(
                cache.results.get(&(url, CrossOrigin::None)),
                Some(Fetched::Failed)
            ));
        }
        assert_eq!(
            cache.retry_refused(begin + MAX_POOL_WAIT * 2),
            (false, None)
        );
        gate.store(true, Ordering::SeqCst);
    }

    #[test]
    fn rel_tokens() {
        assert!(rel_is_stylesheet("stylesheet"));
        assert!(rel_is_stylesheet("  StyleSheet "));
        assert!(rel_is_stylesheet("preload STYLESHEET"));
        assert!(!rel_is_stylesheet("alternate stylesheet"));
        assert!(!rel_is_stylesheet("stylesheets"));
        assert!(!rel_is_stylesheet(""));
        assert!(!rel_is_stylesheet("icon"));
    }

    #[test]
    fn references_resolve_against_the_base() {
        let base = Url::parse("file:///a/b/page.html").unwrap();
        assert_eq!(
            resolve(&base, " s/x.css#f ").unwrap().as_str(),
            "file:///a/b/s/x.css"
        );
        assert!(resolve(&base, "  ").is_none());
    }

    #[test]
    fn decode_removes_the_bom_and_replaces_bad_bytes() {
        assert_eq!(&*decode(b"\xEF\xBB\xBFa{}"), "a{}");
        assert_eq!(&*decode(b"a\xFF{}"), "a\u{FFFD}{}");
    }

    /// A fetcher that sleeps, to test the blocking budget without a network.
    struct Slow(Duration);
    impl Fetcher for Slow {
        fn fetch(
            &self,
            _request: &FetchRequest,
            _cancel: &CancelToken,
        ) -> Result<lode_net::FetchResponse, lode_net::FetchError> {
            std::thread::sleep(self.0);
            Ok(lode_net::FetchResponse::new(
                200,
                vec![("Content-Type".into(), "text/css".into())],
                Box::new(std::io::Cursor::new(b"p{color:red}".to_vec())),
            ))
        }
    }

    #[test]
    fn the_cache_keeps_the_final_url_and_the_origin_clean_flag() {
        let mock = lode_net::MockFetcher::new();
        let css = [("Content-Type", "text/css")];
        mock.respond(
            "https://a.test/top.css",
            200,
            &css,
            b"@import '/same.css'; @import 'https://b.test/x.css'; @import '/back.css';",
        )
        .respond("https://a.test/same.css", 200, &css, b"p{}")
        .respond("https://b.test/x.css", 200, &css, b"p{}")
        // Same origin, then another origin, then back: still opaque.
        .respond(
            "https://a.test/back.css",
            302,
            &[("Location", "https://b.test/hop.css")],
            b"",
        )
        .respond(
            "https://b.test/hop.css",
            302,
            &[("Location", "https://a.test/end.css")],
            b"",
        )
        .respond("https://a.test/end.css", 200, &css, b"p{}");
        let html =
            "<link rel=stylesheet href=/top.css><link rel=stylesheet href='data:text/css,p{}'>";
        let document = lode_html::parse_document(html).document;
        let doc_url = Url::parse("https://a.test/page").unwrap();
        let fetcher: Arc<dyn Fetcher> = Arc::new(mock);
        let csp = lode_net::Csp::default();
        let services = SheetServices {
            document_url: &doc_url,
            top_level_url: None,
            base_url: &doc_url,
            allow_file: false,
            fetcher: Some(&fetcher),
            policy: None,
            referrer_policy: ReferrerPolicy::Default,
            csp: &csp,
        };
        let mut cache = SheetCache::new(&doc_url, None);
        let page = author_sheets(
            &document,
            &services,
            &mut cache,
            FetchMode::Inline(Duration::from_secs(10)),
        );
        assert_eq!(page.stats.applied, 5, "{:?}", page.stats);
        let get = |u: &str| {
            cache
                .loaded(&Url::parse(u).unwrap(), CrossOrigin::None)
                .unwrap()
        };
        assert!(get("https://a.test/top.css").clean);
        assert!(get("https://a.test/same.css").clean);
        assert!(!get("https://b.test/x.css").clean, "a cross-origin import");
        let back = get("https://a.test/back.css");
        assert!(!back.clean, "a redirect through another origin");
        assert_eq!(back.final_url.as_str(), "https://a.test/end.css");
        assert!(get("data:text/css,p{}").clean);
        // The CSSOM query: by link node, and only for the document URL's own origin.
        let links: Vec<NodeId> = document
            .descendants(document.root())
            .filter(|&n| document.is_element(n, "link"))
            .collect();
        let origin = lode_net::Origin::of(&doc_url);
        assert!(
            cache
                .readable_link_text(&document, links[0], &doc_url, &origin)
                .is_some()
        );
        assert!(
            cache
                .readable_link_text(&document, links[1], &doc_url, &origin)
                .is_some()
        );
        let opaque = lode_net::Origin::opaque();
        assert!(
            cache
                .readable_link_text(&document, links[0], &doc_url, &opaque)
                .is_none()
        );
    }

    #[test]
    fn replacement_text_is_capped_per_page() {
        let mock = lode_net::MockFetcher::new();
        mock.respond(
            "https://a.test/s.css",
            200,
            &[("Content-Type", "text/css")],
            b"p{}",
        );
        let html = "<link rel=stylesheet href=/s.css>".repeat(MAX_SHEETS_PER_PAGE + 4);
        let document = lode_html::parse_document(&html).document;
        let doc_url = Url::parse("https://a.test/page").unwrap();
        let fetcher: Arc<dyn Fetcher> = Arc::new(mock);
        let csp = lode_net::Csp::default();
        let services = SheetServices {
            document_url: &doc_url,
            top_level_url: None,
            base_url: &doc_url,
            allow_file: false,
            fetcher: Some(&fetcher),
            policy: None,
            referrer_policy: ReferrerPolicy::Default,
            csp: &csp,
        };
        let mut cache = SheetCache::new(&doc_url, None);
        author_sheets(
            &document,
            &services,
            &mut cache,
            FetchMode::Inline(Duration::from_secs(10)),
        );
        let links: Vec<NodeId> = document
            .descendants(document.root())
            .filter(|&n| document.is_element(n, "link"))
            .collect();
        let origin = lode_net::Origin::of(&doc_url);
        let big = "a".repeat(MAX_LINK_OVERRIDE_BYTES);
        let set = |cache: &mut SheetCache, n: NodeId, t: &str| {
            cache.set_link_text(&document, n, (&doc_url, &origin), t)
        };
        // The byte cap: 16 full-size texts fit in 4 MiB, the 17th does not.
        let fits = MAX_LINK_OVERRIDE_TOTAL_BYTES / MAX_LINK_OVERRIDE_BYTES;
        for &n in &links[..fits] {
            assert!(set(&mut cache, n, &big));
        }
        assert!(!set(&mut cache, links[fits], &big));
        assert!(
            !set(&mut cache, links[fits], &format!("{big}a")),
            "over the per-sheet cap"
        );
        // Replacing a link's own text does not count it twice.
        assert!(set(&mut cache, links[0], &big));
        // The entry cap: small texts up to `MAX_SHEETS_PER_PAGE` links.
        for &n in &links[..MAX_SHEETS_PER_PAGE] {
            assert!(set(&mut cache, n, "p{}"));
        }
        assert!(!set(&mut cache, links[MAX_SHEETS_PER_PAGE], "p{}"));
        // A collection that no longer sees a link drops its text.
        let empty = lode_html::parse_document("").document;
        author_sheets(
            &empty,
            &services,
            &mut cache,
            FetchMode::Inline(Duration::from_secs(10)),
        );
        assert!(cache.overrides.is_empty());
    }

    #[test]
    fn network_sheets_share_one_time_budget() {
        let html = "<link rel=stylesheet href=http://a.test/1.css>\
                    <link rel=stylesheet href=http://a.test/2.css>";
        let document = lode_html::parse_document(html).document;
        let doc_url = Url::parse("http://a.test/").unwrap();
        let fetcher: Arc<dyn Fetcher> = Arc::new(Slow(Duration::from_millis(150)));
        let csp = lode_net::Csp::default();
        let services = SheetServices {
            document_url: &doc_url,
            top_level_url: None,
            base_url: &doc_url,
            allow_file: false,
            fetcher: Some(&fetcher),
            policy: None,
            referrer_policy: ReferrerPolicy::Default,
            csp: &csp,
        };
        // The budget covers the first fetch and is gone for the second.
        let page = author_sheets(
            &document,
            &services,
            &mut SheetCache::new(&doc_url, None),
            FetchMode::Inline(Duration::from_millis(100)),
        );
        // First fetch ran (the budget was left when it started) but its sleep outlasted the
        // deadline inside the driver; either way the second must not be applied.
        assert!(page.stats.applied <= 1, "{:?}", page.stats);
        assert!(page.stats.failed >= 1, "{:?}", page.stats);
        // A roomy budget loads both.
        let page = author_sheets(
            &document,
            &services,
            &mut SheetCache::new(&doc_url, None),
            FetchMode::Inline(Duration::from_secs(10)),
        );
        assert_eq!(page.stats.applied, 2, "{:?}", page.stats);
    }
}
