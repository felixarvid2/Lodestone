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
//! In an XHTML (XML) document, `<?xml-stylesheet?>` processing instructions before the root
//! element also contribute sheets, in document order before the `<style>` and `<link>` sheets
//! and through the same loader, limits, policy checks and cache. The pseudo-attributes are those
//! of the XML style sheet recommendation: `href` is required; `type` is advisory (absent, empty
//! or `text/css` ASCII case-insensitively; other types drop the instruction); `media` gates the
//! sheet like a `<link media>` attribute; `charset` is the environment encoding like
//! `<link charset>`; `title` is accepted but has no effect (there is no alternate style sheet
//! selection); `alternate="yes"` (case-sensitive) marks a style sheet that is not applied. A
//! malformed or duplicate pseudo-attribute drops the instruction. Instructions after the root
//! element or inside an element do not apply, and an `xml-stylesheet` sheet has no CORS mode.
//! [`StylesheetStats::links`] counts `<link>` elements only.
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
//!   images, at most [`MAX_IN_FLIGHT`] on the pool at a time) and the embedder thread
//!   never waits for it. A pending sheet contributes nothing to the cascade yet. When a result
//!   arrives `View::pump` marks the sheets dirty and the page restyles: the author sheets are
//!   collected again from the document in tree order, so a sheet that arrives late sits at its
//!   document position (not at the end), and a late sheet's `@import`s are discovered at that
//!   point, load asynchronously in turn and keep their place in the import tree. Rendering waits
//!   for the sheets pending at the build, see `View::pump` and [`BLOCKING_TIMEOUT`].
//! * [`FetchMode::Inline`] ([`crate::LoadMode::Immediate`], the default, used by tests and
//!   `load_html`): deterministic, the fetches run one after the other on the calling thread
//!   inside the build with [`BLOCKING_TIMEOUT`] as the budget of all of them together. A sheet
//!   that has not arrived when the budget is gone, started or not, is fetched asynchronously
//!   instead (it restyles the page when it arrives).
//!
//! The sheets that the source of a page with scripts names are requested before it is parsed, see
//! the `preload` module.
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
//! `limits::MAX_SUBRESOURCE_TOTAL_BYTES` together. The bytes are decoded by the CSS Syntax
//! rules (CSS Syntax 3 §3.2, see [`decode`]): a BOM, then the response's `charset` parameter (or
//! the MIME type of a `data:` URL or blob), then a `@charset "..."` rule at the very start,
//! then the environment encoding (the `charset` attribute of the `<link>`, else the referring
//! document's encoding; for an `@import`, the importing sheet's encoding), then UTF-8. Unknown
//! or malformed labels are ignored at every step.
//!
//! Results (text or failure) are kept per page by URL, so a restyle after a DOM mutation does
//! not fetch again. A collection also says which `<link>` and `<style>` elements have loaded (see
//! [`crate::sheet_events`]). Pending fetches are cancelled when the page is dropped (a new navigation
//! committed) or by `View::stop` (they count as failed); a result of an earlier page or of a
//! cancelled fetch is dropped by its generation.

use std::collections::{HashMap, HashSet, VecDeque};
use std::hash::{Hash, Hasher};
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc::{Receiver, Sender, TryRecvError};
use std::sync::{Arc, OnceLock};
use std::time::{Duration, Instant};

use crate::referrer::NavReferrer;
use lode_css::{ImportLayer, KnownSheets, MediaCondition, ParsedSheet, SheetContext, Stylesheet};
use lode_dom::{Document, NodeData, NodeId, NodeMap, NodeSet};
use lode_net::limits;
use lode_net::policy::{self, Initiator, Verdict};
use lode_net::redirect::{FetchLimits, HopDecision, PolicyContext, fetch_with_redirects};
use lode_net::{CancelToken, Destination, FetchRequest, Fetcher, ReferrerPolicy};
use url::Url;

use crate::Encoding;
use crate::crossorigin::CrossOrigin;
use crate::link_preload::{self, As, Preloads};
use crate::net::{
    Job, Place, PoolPoll, PoolWait, ResourceDecision, ResourcePolicy, ResourceRequest, SubmitError,
    WakeHub, WorkerPool,
};
use crate::sheet_events::{MAX_STYLE_PRELOADS, Seen, SheetEvents, Source};

/// What a sheet load is keyed by: the same URL with and without CORS are two loads.
type Key = (Url, CrossOrigin);

/// Deepest `@import` nesting loaded: a `<link>` sheet is level 0, what it imports level 1.
pub const MAX_IMPORT_DEPTH: usize = 8;
/// Most external sheets (links and imports, every use counted) applied to one page.
pub const MAX_SHEETS_PER_PAGE: usize = 1024;
/// Most of a document's sheet fetches that the worker pool has at a time: more than run, so that
/// the next one starts while a script keeps the page's thread.
const MAX_IN_FLIGHT: usize = 24;
/// Time all inline network sheet fetches of one page build may take together
/// ([`FetchMode::Inline`]), and how long the first paint of a page waits for the sheets that
/// were pending at the build ([`FetchMode::Async`]), measured from the start of the build.
pub const BLOCKING_TIMEOUT: Duration = Duration::from_secs(2);
/// Longest text a CSSOM mutation of a `<link>` sheet may give the sheet (the CSSOM's own cap).
pub const MAX_LINK_OVERRIDE_BYTES: usize = 2 * 1024 * 1024;
/// Most bytes of CSSOM replacement text held for the `<link>` sheets of one page together.
/// At most [`MAX_SHEETS_PER_PAGE`] links have replacement text.
pub const MAX_LINK_OVERRIDE_TOTAL_BYTES: usize = 8 * 1024 * 1024;

/// What loading the external stylesheets of the current page did, see
/// [`crate::View::stylesheet_stats`].
#[derive(Copy, Clone, Debug, Default, PartialEq, Eq)]
pub struct StylesheetStats {
    /// `<link>` elements that are stylesheet links (rel, type, `disabled` and `href` checked);
    /// `<?xml-stylesheet?>` processing instructions are not counted.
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
    /// Response policy for outgoing imports, retained across cache hits.
    import_policy: ReferrerPolicy,
    /// The response bytes, before decoding: the text depends on the environment encoding of
    /// each use (see [`LoadedSheet::text`]).
    bytes: Arc<[u8]>,
    /// The encoding the transport names: the `charset` parameter of the HTTP `Content-Type`,
    /// the MIME type of a `data:` URL or a blob's type. `None` for `file:` sheets.
    transport: Option<Encoding>,
    /// The URL of the response after redirects (fragment removed).
    pub(crate) final_url: Url,
    /// Whether the response is CORS-same-origin with the document URL's origin: every URL of
    /// the redirect chain same-origin with it in `no-cors` mode, or a `cors`-mode fetch that
    /// passed the CORS check of every cross-origin hop, or a `data:` URL. A `file:` sheet is
    /// never clean (fail closed). Callers also require the document's real origin to be that
    /// of its URL, so a sandboxed (opaque) document has no clean sheets.
    pub(crate) clean: bool,
    /// How the first use reads the sheet: later ones are nearly always the same.
    first: OnceLock<FirstRead>,
}

/// The text of a sheet in one environment encoding, and what was parsed from it.
#[derive(Debug)]
struct FirstRead {
    environment: Encoding,
    text: Arc<str>,
    encoding: Encoding,
    sheet: OnceLock<ParsedSheet>,
}

/// How the page is going to use a sheet that is not here yet: the thread that fetches it also
/// decodes and parses it, so that the page does not have to.
#[derive(Clone, Debug)]
struct ExpectedUse {
    environment: Encoding,
    gates: Vec<MediaCondition>,
    layer: Option<ImportLayer>,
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
    /// The sheet and the Resource Timing of its fetch.
    Loaded(Arc<LoadedSheet>, Box<lode_net::timing::ResourceTiming>),
    Failed,
    /// The resource policy blocked the request or a redirect hop.
    Blocked,
    /// Not a sheet: a preloaded file is in the fetcher's cache, or failed.
    Preloaded(As, bool),
}

/// A fetch waiting for a free slot.
#[derive(Clone)]
struct QueuedFetch {
    url: Url,
    cors: CrossOrigin,
    fetch_url: Url,
    referrer: NavReferrer,
    expected: ExpectedUse,
}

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
    /// The document URL: what the policy checks (CSP, mixed content) and the referrer of
    /// worker requests see.
    document_url: Url,
    /// The document's real origin (see [`SheetCache::set_origin`]), the initiator of every
    /// sheet request, inline or on a worker.
    initiator: lode_net::Origin,
    net: Option<SheetNet>,
    /// Identifies this page's results among those of earlier pages of the view.
    generation: u64,
    /// Cancels the running fetches; cancelled when the page is dropped.
    cancel: CancelToken,
    /// URLs queued or running (not yet in `results`).
    pending: HashSet<Key>,
    queue: VecDeque<QueuedFetch>,
    in_flight: usize,
    /// The wait of `queue` for the engine's full worker queue (see [`SheetCache::retry_refused`]).
    wait: PoolWait,
    /// Text that CSSOM mutations gave origin-clean `<link>` sheets, by element, with the key
    /// of the sheet it replaces: used only while the element still names that key and the
    /// fetched sheet is clean. Pruned to the links of the last collection (a removed link loses
    /// its text) and capped by [`MAX_SHEETS_PER_PAGE`] and [`MAX_LINK_OVERRIDE_TOTAL_BYTES`].
    overrides: NodeMap<(Key, Arc<str>)>,
    /// The document's `blob:` URL store and its real origin, the requester of every lookup
    /// (see `lode_net::blob`); `None`: `blob:` sheets fail.
    pub(crate) blobs: Option<(lode_net::blob::SharedBlobStore, lode_net::Origin)>,
    /// The encoding the document was decoded with: the environment encoding of its `<link>`
    /// and `<style>` `@import` sheets when the element and the importing sheet name none.
    pub(crate) encoding: Encoding,
    /// The `blob:` sheets each `<link>` used at the last collection: a link keeps the sheet of
    /// a URL revoked since, any other new use of a revoked URL fails.
    blob_uses: NodeMap<HashSet<Key>>,
    /// The `load` and `error` events of the document's `<link>` and `<style>` elements.
    pub(crate) events: SheetEvents,
    /// The part of `pending` that only a `<link rel=preload>`, or the scan of the page's source,
    /// asked for so far.
    preload_only: HashSet<Key>,
    /// The files that `<link rel=preload>` asks for, other than sheets.
    preloads: Preloads,
    /// Where the results of the fetches arrive that began before the page was built (see the
    /// `preload` module); `None` once they all have.
    early: Option<Receiver<SheetResult>>,
    /// How many sheets have arrived or failed.
    pub(crate) arrivals: usize,
    /// A sheet has settled that no collection has seen: it is not applied yet, and its imports
    /// are not requested.
    pub(crate) uncollected: bool,
    /// The parsed sheets the page uses.
    known: KnownSheets,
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
            initiator: lode_net::Origin::of(document_url),
            net,
            generation: next_generation(),
            cancel: CancelToken::new(),
            pending: HashSet::new(),
            queue: VecDeque::new(),
            in_flight: 0,
            wait: PoolWait::default(),
            overrides: Default::default(),
            blobs: None,
            encoding: Encoding::Utf8,
            blob_uses: Default::default(),
            events: SheetEvents::default(),
            preload_only: HashSet::new(),
            preloads: Preloads::default(),
            early: None,
            arrivals: 0,
            uncollected: false,
            known: KnownSheets::default(),
        }
    }

    /// Lets the cache of a document that is not parsed yet fetch on the pool, with a way of its
    /// own for the results: [`SheetCache::receive_early`] takes them.
    pub(crate) fn set_early_net(&mut self, mut net: SheetNet) {
        let (tx, rx) = std::sync::mpsc::channel();
        net.tx = tx;
        self.net = Some(net);
        self.early = Some(rx);
    }

    /// Applies what arrived for fetches begun before the page was built. Returns whether the
    /// sheets must be collected again.
    pub(crate) fn receive_early(&mut self) -> bool {
        let mut changed = false;
        while let Some(rx) = &self.early {
            match rx.try_recv() {
                Ok(result) => changed |= self.apply(result),
                Err(TryRecvError::Empty) => break,
                Err(TryRecvError::Disconnected) => self.early = None,
            }
        }
        changed
    }

    /// Gives back what a collection said was blocked, for the next one to report.
    pub(crate) fn keep_blocked(&mut self, urls: Vec<Url>) {
        self.blocked.extend(urls);
    }

    /// Waits until the `<link>` sheets of `document` have arrived or failed, at most for `most`.
    /// Returns the time it took.
    pub(crate) fn wait_for_links(
        &mut self,
        document: &Document,
        base: &Url,
        most: Duration,
    ) -> Duration {
        self.receive_early();
        if self.pending.is_empty() || self.early.is_none() {
            return Duration::ZERO;
        }
        let links: Vec<Key> = document
            .descendants(document.root())
            .filter_map(|n| document.element(n))
            .filter(|el| el.name == "link" && el.attr("disabled").is_none())
            .filter_map(|el| link_key(el, base))
            .collect();
        let start = Instant::now();
        while links.iter().any(|key| self.pending.contains(key)) {
            let left = most.saturating_sub(start.elapsed());
            if left.is_zero() {
                break;
            }
            // A full pool is asked again now and then.
            self.retry_refused(Instant::now());
            let Some(rx) = &self.early else { break };
            if let Ok(result) = rx.recv_timeout(left.min(Duration::from_millis(20))) {
                self.apply(result);
            }
        }
        start.elapsed()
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

    /// Makes `origin` (the document's real origin, opaque for a sandboxed frame without
    /// `allow-same-origin`) the initiator of the sheet requests instead of the document URL's
    /// origin: an opaque one sends `Origin: null` on `<link crossorigin>` requests, which must
    /// then pass a CORS check, and no `no-cors` sheet is origin-clean for it.
    pub(crate) fn set_origin(&mut self, origin: lode_net::Origin) {
        self.initiator = origin;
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

    /// The part of [`SheetCache::pending`] that the page applies when it arrives: what the first
    /// paint waits for. A sheet that is only preloaded does not hold it up.
    pub(crate) fn pending_applied(&self) -> usize {
        self.pending.len() - self.preload_only.len()
    }

    /// Gives up every pending fetch (`View::stop`): running ones are cancelled, queued ones
    /// dropped, and all of them count as failed. Returns whether there were any.
    pub(crate) fn cancel_pending(&mut self) -> bool {
        let any = !self.pending.is_empty();
        self.cancel.cancel();
        self.cancel = CancelToken::new();
        self.queue.clear();
        self.in_flight = 0;
        self.wait.clear();
        self.preload_only.clear();
        self.preloads.cancel();
        for key in std::mem::take(&mut self.pending) {
            self.results.insert(key, Fetched::Failed);
        }
        any
    }

    /// Applies a worker's result. Returns whether it settled a pending URL (the sheets must be
    /// collected again); a result of another page, or of a URL no longer pending, is ignored. A
    /// sheet that is only preloaded changes no style: it queues its element's event at once.
    pub(crate) fn apply(&mut self, result: SheetResult) -> bool {
        let key = (result.url.clone(), result.cors);
        if let SheetOutcome::Preloaded(kind, ok) = result.outcome {
            if result.generation == self.generation {
                let key = (key.0, key.1, kind);
                self.preloads.ended(&key, ok);
                self.events.preloaded(&Source::File(key), ok);
                self.dispatch();
            }
            return false;
        }
        if result.generation != self.generation || !self.pending.remove(&key) {
            return false;
        }
        self.in_flight = self.in_flight.saturating_sub(1);
        self.arrivals += 1;
        let fetched = match result.outcome {
            // The workers ran in parallel, so the page budget is checked here.
            SheetOutcome::Loaded(sheet, timing)
                if self.bytes.saturating_add(sheet.bytes.len() as u64)
                    <= limits::MAX_SUBRESOURCE_TOTAL_BYTES =>
            {
                self.bytes += sheet.bytes.len() as u64;
                if self.timings.len() < 256 {
                    self.timings
                        .push(crate::net::timing_record(&result.url, "link", &timing));
                }
                Fetched::Text(sheet)
            }
            SheetOutcome::Loaded(..) | SheetOutcome::Failed | SheetOutcome::Preloaded(..) => {
                Fetched::Failed
            }
            SheetOutcome::Blocked => {
                self.blocked.push(result.url.clone());
                Fetched::Blocked
            }
        };
        let preloaded = self.preload_only.remove(&key);
        if preloaded {
            let ok = matches!(fetched, Fetched::Text(_));
            let what = Source::Preload(key.0.clone(), key.1);
            self.events.preloaded(&what, ok);
        }
        self.results.insert(key, fetched);
        self.dispatch();
        self.uncollected |= !preloaded;
        !preloaded
    }

    /// Queues the fetch of an `http(s)` URL; `Failed` when it cannot be loaded at all.
    fn start(
        &mut self,
        (url, cors): (&Url, CrossOrigin),
        fetch_url: Url,
        referrer: &NavReferrer,
        expected: &ExpectedUse,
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
            expected: expected.clone(),
        });
        self.dispatch();
        // A pool that cannot run anything settles the URL as failed right away (a full queue
        // leaves it pending, see `retry_refused`).
        self.results
            .get(&(url.clone(), cors))
            .cloned()
            .unwrap_or(Fetched::Pending)
    }

    /// Submits again the fetches the full worker queue refused, once
    /// [`crate::net::POOL_RETRY_DELAY`] has passed since the last spaced retry, and fails every
    /// queued sheet at once when the queue has waited [`crate::net::MAX_POOL_WAIT`] since the
    /// first refusal. `now` is the pump's: the wait is measured on the embedder's clock only
    /// (see [`PoolWait`]). Returns whether a URL settled (failed: the sheets must be collected
    /// again) and when to call again (`None`: nothing waits for the pool).
    pub(crate) fn retry_refused(&mut self, now: Instant) -> (bool, Option<Instant>) {
        let before = self.pending.len();
        match self.wait.poll(now) {
            PoolPoll::Idle => return (false, None),
            PoolPoll::Expired => {
                // The pool stayed full too long for this document: its queued sheets fail
                // together (running ones still arrive).
                for q in std::mem::take(&mut self.queue) {
                    let key = (q.url, q.cors);
                    self.pending.remove(&key);
                    self.preload_only.remove(&key);
                    self.results.insert(key, Fetched::Failed);
                }
                for key in self.preloads.give_up() {
                    self.events.preloaded(&Source::File(key), false);
                }
                return (self.pending.len() < before, None);
            }
            PoolPoll::Retry => self.dispatch(),
            PoolPoll::Wait => {}
        }
        (self.pending.len() < before, self.wait.next(now))
    }

    /// Submits queued fetches while the pool has fewer than [`MAX_IN_FLIGHT`]. A full
    /// worker queue leaves the rest queued (and pending) for [`SheetCache::retry_refused`]:
    /// other documents' hanging fetches must not make this document's sheets fail for good.
    fn dispatch(&mut self) {
        let mut refused_last = None;
        while self.in_flight < MAX_IN_FLIGHT {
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
            // A new job for every submission: the policy checks run again on the worker.
            let job = sheet_job(
                fetcher,
                net.policy.clone(),
                (Arc::clone(&net.hub), net.tx.clone()),
                self.cancel.clone(),
                (self.generation, net.top_level.clone()),
                (
                    (self.document_url.clone(), self.initiator.clone()),
                    (next.url.clone(), next.cors),
                    next.fetch_url,
                    next.referrer,
                ),
                next.expected,
            );
            match net.pool.try_submit(Place::at(&retry.fetch_url), job) {
                Ok(()) => {
                    self.in_flight += 1;
                    self.wait.accepted();
                    refused_last = Some(false);
                }
                Err(SubmitError::Busy) => {
                    // Every worker is busy and the queue is full: try again later, in order,
                    // within the document's one deadline.
                    self.queue.push_front(retry);
                    self.wait.refused(&net.hub);
                    refused_last = Some(true);
                    break;
                }
                Err(_) => {
                    // The pool is gone: the sheet fails.
                    let key = (retry.url, retry.cors);
                    self.pending.remove(&key);
                    self.preload_only.remove(&key);
                    self.results.insert(key, Fetched::Failed);
                }
            }
        }
        if refused_last != Some(true) {
            self.dispatch_preloads(&mut refused_last);
        }
        let queue_empty = self.queue.is_empty() && self.preloads.queue_is_empty();
        self.wait.settle(refused_last, queue_empty);
    }

    /// Submits the preloads that wait, after the sheets.
    fn dispatch_preloads(&mut self, refused_last: &mut Option<bool>) {
        let Some(net) = &self.net else {
            return;
        };
        let Some(fetcher) = &net.fetcher else {
            return;
        };
        while let Some(next) = self.preloads.next() {
            let whom = (
                self.document_url.clone(),
                self.initiator.clone(),
                net.top_level.as_ref().unwrap_or(&self.document_url).clone(),
            );
            let (fetcher, policy) = (Arc::clone(fetcher), net.policy.clone());
            let (hub, tx) = (Arc::clone(&net.hub), net.tx.clone());
            let (generation, cancel) = (self.generation, self.cancel.clone());
            let (retry, place) = (next.clone(), next.place());
            let job: Job = Box::new(move || {
                let (url, cors, kind) = next.key.clone();
                let ok = next.run(&*fetcher, policy.as_ref(), &whom, &cancel);
                let result = SheetResult {
                    generation,
                    url,
                    cors,
                    outcome: SheetOutcome::Preloaded(kind, ok),
                };
                if !cancel.is_cancelled() && tx.send(result).is_ok() {
                    hub.wake();
                }
            });
            match net.pool.try_submit(place, job) {
                Ok(()) => {
                    self.preloads.began();
                    self.wait.accepted();
                    *refused_last = Some(false);
                }
                Err(SubmitError::Busy) => {
                    self.preloads.put_back(retry);
                    self.wait.refused(&net.hub);
                    *refused_last = Some(true);
                    return;
                }
                Err(_) => {
                    // The pool is gone.
                    self.preloads.cancel();
                    return;
                }
            }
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
    /// The encoding the referring document was decoded with: the environment encoding of the
    /// sheets of its `<link>` elements and `<style>` `@import` rules when nothing above it
    /// (`charset` attribute, importing sheet) applies.
    pub document_encoding: Encoding,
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
    cache.uncollected = false;
    let known = std::mem::take(&mut cache.known);
    let loader = Loader::new(services, cache, &known, deadline);
    let base = services.base_url;
    // The loader is used by both callbacks, one after the other, never at the same time.
    let loader = std::cell::RefCell::new(loader);
    // `<?xml-stylesheet?>` instructions before the root element come first in document order.
    let mut sheets = Vec::new();
    for data in xml_stylesheet_pis(document) {
        sheets.extend(loader.borrow_mut().xml_stylesheet(data));
    }
    sheets.extend(lode_css::author_stylesheets_gated(
        document,
        Some(base),
        |node| loader.borrow_mut().link(document, node),
        |sheet| loader.borrow_mut().style_imports(sheet),
        |node| {
            let allowed = crate::csp::style_element_allowed(services.csp, document, node);
            if allowed {
                loader.borrow_mut().style(document, node);
            }
            allowed
        },
        &known,
    ));
    append_constructed(&mut sheets, document, Some(base), &known);
    let mut loader = loader.into_inner();
    // Replacement text survives only for the links this collection saw (connected ones).
    let visited = std::mem::take(&mut loader.visited);
    loader
        .cache
        .overrides
        .retain(|node, _| visited.contains(node));
    loader.cache.blob_uses = std::mem::take(&mut loader.blob_seen);
    loader.preload();
    let seen = std::mem::take(&mut loader.seen);
    loader.cache.events.collected(seen);
    loader.stats.bytes = loader.cache.bytes;
    loader.stats.pending = loader.cache.pending.len();
    let Loader { cache, stats, .. } = loader;
    cache.known = known;
    PageSheets {
        sheets,
        stats,
        newly_blocked: std::mem::take(&mut cache.blocked),
    }
}

/// Starts the fetches of the `<link>` sheets (and sheet preloads) in `document`, a scan of the
/// source of the document that `cache` is for.
pub(crate) fn preload_links(
    document: &Document,
    links: &[NodeId],
    services: &SheetServices<'_>,
    cache: &mut SheetCache,
) {
    let known = KnownSheets::default();
    let asked = cache.pending.clone();
    let mut loader = Loader::new(services, cache, &known, None);
    // The scripts and images that the page has are requested as such.
    let in_page: HashSet<&str> = document
        .descendants(document.root())
        .filter_map(|n| document.element(n)?.attr("src"))
        .collect();
    for &node in links {
        let Some(el) = document.element(node) else {
            continue;
        };
        let key = link_key(el, services.base_url).or_else(|| preload_key(el, services.base_url));
        if key.is_some_and(|(url, _)| matches!(url.scheme(), "http" | "https")) {
            loader.link(document, node);
        } else if !el.attr("href").is_some_and(|href| in_page.contains(href)) {
            loader.file_preload(el, node);
        }
    }
    loader.preload();
    // The elements of the document itself are other ones, and may be long in coming.
    cache.overrides.clear();
    // A frame's document has asked for some already.
    let ahead = cache.pending.iter().filter(|key| !asked.contains(*key));
    cache.preload_only.extend(ahead.cloned());
}

/// The place of a shadow root's first adopted sheet, after every `<style>` and `<link>`.
const ADOPTED_PLACE: u32 = 1 << 31;

/// Constructed sheets have no import loader. As in browsers `style-src` does not govern them:
/// only a script that already runs makes one, and it may set any style through the CSSOM.
pub(crate) fn append_constructed(
    sheets: &mut Vec<Stylesheet>,
    doc: &Document,
    base: Option<&Url>,
    known: &KnownSheets,
) {
    sheets.extend(
        doc.adopted_styles()
            .iter()
            .chain(doc.registered_properties().iter().map(|(_, rule)| rule))
            .map(|text| known.parse(text, &[], base, None)),
    );
    // One parsed sheet for all the shadow roots that adopt it, after their own elements.
    for (text, uses) in doc.shadow_sheets_in_use() {
        let mut sheet = known.parse(text, &[], base, None);
        for (root, place) in uses {
            sheet.add_to_tree(root, ADOPTED_PLACE + place as u32);
        }
        sheets.push(sheet);
    }
}

struct Loader<'a, 'b> {
    services: &'a SheetServices<'a>,
    cache: &'b mut SheetCache,
    known: &'a KnownSheets,
    /// The end of the inline budget; `None` in [`FetchMode::Async`].
    deadline: Option<Instant>,
    stats: StylesheetStats,
    /// Uses (links and imports) of sheets that are pending, counted against the page cap.
    pending_uses: usize,
    /// The replacement text of the `<link>` sheet being loaded (level 0 only), see
    /// [`SheetCache::set_link_text`].
    link_text: Option<Arc<str>>,
    /// The `<link>` elements this collection looked at.
    visited: NodeSet,
    /// The `<link>` whose sheets (and imports) are being loaded.
    holder: Option<NodeId>,
    /// The `blob:` sheets each link used in this collection (see `SheetCache::blob_uses`).
    blob_seen: NodeMap<HashSet<Key>>,
    /// What the elements seen so far load (see [`SheetEvents`]).
    seen: Vec<Seen>,
    /// The `<link rel=preload as=style>` elements, fetched after the sheets the page applies:
    /// their place in `seen`, and what they load.
    preloads: Vec<(usize, Key, NavReferrer, ExpectedUse)>,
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

/// The cache key of a `<link rel=preload as=style>`.
fn preload_key(el: &lode_dom::ElementData, base: &Url) -> Option<Key> {
    let preload = el.attr("rel").is_some_and(|rel| {
        rel.split(|c: char| c.is_ascii_whitespace())
            .any(|t| t.eq_ignore_ascii_case("preload"))
    });
    if !preload
        || !el
            .attr("as")
            .is_some_and(|a| a.eq_ignore_ascii_case("style"))
    {
        return None;
    }
    let url = el.attr("href").and_then(|h| resolve(base, h))?;
    Some((url, CrossOrigin::from_attr(el.attr("crossorigin"))))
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

/// The data of the `xml-stylesheet` processing instructions that are children of the document
/// before its root element, in document order.
fn xml_stylesheet_pis(document: &Document) -> impl Iterator<Item = &str> + '_ {
    document
        .children(document.root())
        .take_while(|&n| document.element(n).is_none())
        .filter_map(|n| match document.data(n) {
            NodeData::ProcessingInstruction { target, data } if target == "xml-stylesheet" => {
                Some(data.as_str())
            }
            _ => None,
        })
}

/// The pseudo-attributes of an `xml-stylesheet` processing instruction (XML style sheet
/// recommendation §3), from the instruction data after the target. `href`, `type`, `media`,
/// `alternate` and `charset` are kept; `title` and other names are accepted and ignored.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
struct XmlStylesheetPi {
    href: Option<String>,
    ty: Option<String>,
    media: Option<String>,
    alternate: Option<String>,
    charset: Option<String>,
}

/// Parses the pseudo-attributes of an `xml-stylesheet` processing instruction. `None` when the
/// data does not match the `PseudoAtts` grammar (unquoted value, junk between pseudo-attributes,
/// a `<` or an unknown reference in a value, an unterminated value, no `=`): the parsing result
/// is an error and the instruction is dropped. A name that appears more than once is an error
/// too. Linear in `data`.
fn parse_xml_stylesheet(data: &str) -> Option<XmlStylesheetPi> {
    let b = data.as_bytes();
    let mut i = 0;
    let mut pi = XmlStylesheetPi::default();
    let mut names: HashSet<&str> = HashSet::new();
    loop {
        i = skip_xml_ws(b, i);
        if i >= b.len() {
            return Some(pi);
        }
        // Name ::= (letter | '_' | ':' | non-ASCII) (letter | digit | '.' | '-' | '_' | ':' |
        // non-ASCII)*
        let start = i;
        let first = b[i];
        if !(first.is_ascii_alphabetic() || matches!(first, b'_' | b':') || first >= 0x80) {
            return None;
        }
        i += 1;
        while i < b.len() {
            let c = b[i];
            if c.is_ascii_alphanumeric() || matches!(c, b'.' | b'-' | b'_' | b':') || c >= 0x80 {
                i += 1;
            } else {
                break;
            }
        }
        let name = &data[start..i];
        if !names.insert(name) {
            return None;
        }
        i = skip_xml_ws(b, i);
        if b.get(i) != Some(&b'=') {
            return None;
        }
        i = skip_xml_ws(b, i + 1);
        let quote = match b.get(i) {
            Some(&q @ (b'"' | b'\'')) => q,
            _ => return None,
        };
        i += 1;
        let mut value = String::new();
        loop {
            let Some(&c) = b.get(i) else {
                return None; // unterminated value
            };
            if c == quote {
                i += 1;
                break;
            }
            if c == b'<' {
                return None;
            }
            if c == b'&' {
                let (ch, next) = xml_reference(data, i)?;
                value.push(ch);
                i = next;
            } else {
                let ch = data[i..].chars().next()?;
                value.push(ch);
                i += ch.len_utf8();
            }
        }
        // XML whitespace separates pseudo-attributes.
        if i < b.len() && !is_xml_ws(b[i]) {
            return None;
        }
        match name {
            "href" => pi.href = Some(value),
            "type" => pi.ty = Some(value),
            "media" => pi.media = Some(value),
            "alternate" => pi.alternate = Some(value),
            "charset" => pi.charset = Some(value),
            // `title` and unknown pseudo-attributes are accepted and have no effect.
            _ => {}
        }
    }
}

fn is_xml_ws(b: u8) -> bool {
    matches!(b, b' ' | b'\t' | b'\n' | b'\r')
}

fn skip_xml_ws(b: &[u8], mut i: usize) -> usize {
    while i < b.len() && is_xml_ws(b[i]) {
        i += 1;
    }
    i
}

/// The character of the reference at `data[i..]` (which starts with `&`): a numeric character
/// reference or one of the five predefined entities, and the position after it. `None` for
/// anything else or a code point that is not an XML `Char`.
fn xml_reference(data: &str, i: usize) -> Option<(char, usize)> {
    let rest = &data[i + 1..];
    if let Some(num) = rest.strip_prefix('#') {
        let (radix, digits) = match num.strip_prefix(['x', 'X']) {
            Some(hex) => (16, hex),
            None => (10, num),
        };
        let len = digits
            .bytes()
            .take(9)
            .take_while(|b| (*b as char).is_digit(radix))
            .count();
        if len == 0 || len > 8 || digits.as_bytes().get(len) != Some(&b';') {
            return None;
        }
        let n = u32::from_str_radix(&digits[..len], radix).ok()?;
        let c = char::from_u32(n)?;
        if !is_xml_char(c) {
            return None;
        }
        let hex = usize::from(radix == 16);
        return Some((c, i + 2 + hex + len + 1));
    }
    for (name, c) in [
        ("amp;", '&'),
        ("lt;", '<'),
        ("gt;", '>'),
        ("quot;", '"'),
        ("apos;", '\''),
    ] {
        if rest.starts_with(name) {
            return Some((c, i + 1 + name.len()));
        }
    }
    None
}

/// Whether `c` is an XML 1.0 `Char` (XML 1.0 §2.2).
fn is_xml_char(c: char) -> bool {
    matches!(
        c,
        '\u{9}' | '\u{A}' | '\u{D}' | '\u{20}'..='\u{D7FF}' | '\u{E000}'..='\u{FFFD}' | '\u{10000}'..='\u{10FFFF}'
    )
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

impl LoadedSheet {
    fn new(
        bytes: &[u8],
        mut final_url: Url,
        clean: bool,
        transport: Option<Encoding>,
        import_policy: ReferrerPolicy,
    ) -> LoadedSheet {
        final_url.set_fragment(None);
        LoadedSheet {
            bytes: Arc::from(bytes),
            transport,
            import_policy,
            final_url,
            clean,
            first: OnceLock::new(),
        }
    }

    /// The first read of the sheet, which this is unless there was one before.
    fn first(&self, environment: Encoding) -> &FirstRead {
        self.first.get_or_init(|| {
            let (text, encoding) = decode(&self.bytes, self.transport, environment);
            FirstRead {
                environment,
                text,
                encoding,
                sheet: OnceLock::new(),
            }
        })
    }

    /// The sheet text decoded with the environment encoding `environment` (see [`decode`]),
    /// and the encoding that was used (the environment encoding of the sheets it imports).
    fn text(&self, environment: Encoding) -> (Arc<str>, Encoding) {
        let first = self.first(environment);
        if first.environment == environment {
            (first.text.clone(), first.encoding)
        } else {
            decode(&self.bytes, self.transport, environment)
        }
    }

    /// The sheet parsed from `text` in `context`: the one of the first read, or one of `known`
    /// for a use unlike it (or a text the page put in its place).
    fn parsed(&self, text: &Arc<str>, context: SheetContext, known: &KnownSheets) -> Stylesheet {
        if let Some(first) = self.first.get().filter(|f| Arc::ptr_eq(&f.text, text)) {
            let sheet = first
                .sheet
                .get_or_init(|| ParsedSheet::new(text.clone(), context.clone()));
            if let Some(sheet) = sheet.get(text, &context) {
                return sheet;
            }
        }
        let SheetContext { gates, base, layer } = &context;
        known.parse(text, gates, base.as_ref(), layer.as_ref())
    }

    /// Decodes and parses the sheet for the use the page is expected to make of it.
    fn prepare(&self, expected: ExpectedUse) {
        let first = self.first(expected.environment);
        let context = SheetContext {
            gates: expected.gates,
            base: Some(self.final_url.clone()),
            layer: expected.layer,
        };
        let _ = first
            .sheet
            .set(ParsedSheet::new(first.text.clone(), context));
    }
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
        let environment = link_environment(el, self.encoding);
        self.clean_text(node, &key, environment)
    }

    /// The text of the sheet of `key` for the link `node` when that sheet arrived and is clean:
    /// the CSSOM's replacement text if it made one for this key, else the fetched bytes decoded
    /// for the link's environment encoding `environment` (see [`decode`]).
    fn clean_text(&self, node: NodeId, key: &Key, environment: Encoding) -> Option<Arc<str>> {
        match self.results.get(key)? {
            Fetched::Text(sheet) if sheet.clean => Some(
                self.overrides
                    .get(&node)
                    .filter(|(k, _)| k == key)
                    .map_or_else(|| sheet.text(environment).0, |(_, t)| t.clone()),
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

impl<'a, 'b> Loader<'a, 'b> {
    fn new(
        services: &'a SheetServices<'a>,
        cache: &'b mut SheetCache,
        known: &'a KnownSheets,
        deadline: Option<Instant>,
    ) -> Self {
        Loader {
            services,
            cache,
            known,
            deadline,
            stats: StylesheetStats::default(),
            pending_uses: 0,
            link_text: None,
            visited: Default::default(),
            holder: None,
            blob_seen: Default::default(),
            seen: Vec::new(),
            preloads: Vec::new(),
        }
    }
}

impl Loader<'_, '_> {
    /// The sheets of one `xml-stylesheet` processing instruction before the root element, through
    /// the same loader as a `<link>` (no CORS mode; the `charset` pseudo-attribute is the sheet's
    /// environment encoding like `<link charset>`). None when the pseudo-attributes are malformed,
    /// `href` is missing or empty, `type` is not CSS, or it is an alternate style sheet.
    fn xml_stylesheet(&mut self, data: &str) -> Vec<Stylesheet> {
        let Some(pi) = parse_xml_stylesheet(data) else {
            return Vec::new();
        };
        if pi.ty.as_deref().is_some_and(|ty| {
            let ty = ty.trim_matches(|c: char| c.is_ascii_whitespace());
            !ty.is_empty() && !ty.eq_ignore_ascii_case("text/css")
        }) {
            return Vec::new();
        }
        // An alternate style sheet is not applied, like `<link rel="alternate stylesheet">`.
        if pi.alternate.as_deref() == Some("yes") {
            return Vec::new();
        }
        let Some(url) = pi
            .href
            .as_deref()
            .and_then(|h| resolve(self.services.base_url, h))
        else {
            return Vec::new();
        };
        let gates = vec![MediaCondition::parse(pi.media.as_deref().unwrap_or(""))];
        let referrer = NavReferrer {
            source: self.services.document_url.clone(),
            policy: self.services.referrer_policy,
        };
        let environment = pi
            .charset
            .as_deref()
            .and_then(Encoding::from_label)
            .unwrap_or(self.services.document_encoding);
        let mut out = Vec::new();
        self.load_sheet(
            &url,
            &gates,
            0,
            (&mut Vec::new(), &referrer),
            CrossOrigin::None,
            environment,
            None,
            &mut out,
        );
        out
    }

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
            if self.cache.events.enabled()
                && self.preloads.len() < MAX_STYLE_PRELOADS
                && let Some(key) = preload_key(el, self.services.base_url)
            {
                let referrer = NavReferrer {
                    source: self.services.document_url.clone(),
                    policy: crate::referrer::element_policy(el, self.services.referrer_policy),
                };
                let expected = ExpectedUse {
                    environment: link_environment(el, self.services.document_encoding),
                    gates: vec![MediaCondition::parse(el.attr("media").unwrap_or(""))],
                    layer: None,
                };
                self.preloads
                    .push((self.seen.len(), key.clone(), referrer, expected));
                self.seen.push((node, Source::Preload(key.0, key.1), None));
            } else if self.cache.events.enabled() {
                self.file_preload(el, node);
            }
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
        let environment = link_environment(el, self.services.document_encoding);
        self.link_text = self
            .cache
            .overrides
            .get(&node)
            .filter(|(k, _)| *k == (url.clone(), cors))
            .is_some()
            .then(|| {
                self.cache
                    .clean_text(node, &(url.clone(), cors), environment)
            })
            .flatten();
        let gates = vec![MediaCondition::parse(el.attr("media").unwrap_or(""))];
        let referrer = NavReferrer {
            source: self.services.document_url.clone(),
            policy: crate::referrer::element_policy(el, self.services.referrer_policy),
        };
        let mut out = Vec::new();
        let before = self.progress();
        self.holder = Some(node);
        self.load_sheet(
            &url,
            &gates,
            0,
            (&mut Vec::new(), &referrer),
            cors,
            environment,
            None,
            &mut out,
        );
        self.holder = None;
        self.link_text = None;
        let outcome = self.outcome_since(before);
        self.seen.push((node, Source::Link(url, cors), outcome));
        out
    }

    /// A `<style>` element whose sheet is used: loaded once its imports are (they come next).
    fn style(&mut self, document: &Document, node: NodeId) {
        if self.cache.events.enabled() {
            let mut hash = std::hash::DefaultHasher::new();
            document.text_content(node).hash(&mut hash);
            self.seen
                .push((node, Source::Style(hash.finish()), Some(true)));
        }
    }

    /// The font, script or image that a `<link rel=preload>` names.
    fn file_preload(&mut self, el: &lode_dom::ElementData, node: NodeId) {
        let services = self.services;
        if !services.fetcher.is_some_and(|f| f.keeps_responses()) {
            return;
        }
        let document = services.document_url;
        let urls = (document, services.base_url);
        let Some(key) = link_preload::key(el, urls, services.csp) else {
            return;
        };
        let referrer = NavReferrer {
            source: document.clone(),
            policy: crate::referrer::element_policy(el, services.referrer_policy),
        };
        if let Ok(outcome) = self.cache.preloads.ask(&key, document, referrer) {
            self.seen.push((node, Source::File(key), outcome));
        }
    }

    /// Fetches what the `<link rel=preload as=style>` elements name, on the worker pool. What
    /// the page's own sheets fetched is there already.
    fn preload(&mut self) {
        self.cache.dispatch();
        self.deadline = None;
        for (at, key, referrer, expected) in std::mem::take(&mut self.preloads) {
            let known = self.cache.pending.contains(&key);
            let outcome = match self.fetch(&key.0, key.1, &referrer, &expected) {
                Fetched::Text(_) => Some(true),
                Fetched::Failed | Fetched::Blocked => Some(false),
                Fetched::Pending => {
                    if !known {
                        self.cache.preload_only.insert(key);
                    }
                    None
                }
            };
            self.seen[at].2 = outcome;
        }
    }

    /// The counts [`Loader::outcome_since`] compares: sheets pending, failed and applied.
    fn progress(&self) -> (usize, usize, usize) {
        (self.pending_uses, self.stats.failed, self.stats.applied)
    }

    /// What became of the sheets loaded since `before`: `None` while one is pending.
    fn outcome_since(&self, before: (usize, usize, usize)) -> Option<bool> {
        let (pending, failed, applied) = self.progress();
        (pending == before.0).then_some(failed == before.1 && applied > before.2)
    }

    /// The sheets the `@import` rules of a `<style>` sheet load, resolved against the document
    /// base URL; the imports are level 1 of the import tree (the `<style>` is level 0).
    fn style_imports(&mut self, sheet: &Stylesheet) -> Vec<Stylesheet> {
        let before = self.progress();
        let mut out = Vec::new();
        let mut stack = Vec::new();
        let referrer = NavReferrer {
            source: self.services.document_url.clone(),
            policy: self.services.referrer_policy,
        };
        let environment = self.services.document_encoding;
        out.extend(sheet.import_layer_order());
        for import in sheet.imports() {
            let Some(target) = resolve(self.services.base_url, &import.href) else {
                continue;
            };
            let gates = [import.media.clone()];
            let none = CrossOrigin::None;
            self.load_sheet(
                &target,
                &gates,
                1,
                (&mut stack, &referrer),
                none,
                environment,
                import.layer.as_ref(),
                &mut out,
            );
        }
        // The `<style>` this sheet is of is the element seen last (see `Loader::style`).
        let (pending, failed, _) = self.progress();
        if let Some((_, Source::Style(_), outcome)) = self.seen.last_mut() {
            *outcome = (pending == before.0).then_some(failed == before.1);
        }
        out
    }

    /// Loads `url`, then its imports, and appends the sheets in cascade order (imports first).
    /// `stack` holds the URLs of the import chain above, for cycle detection. A pending sheet
    /// adds nothing, and neither do its imports (they are unknown until it arrives).
    /// `environment` is the sheet's environment encoding: the `charset` attribute of its
    /// `<link>` (else the referring document's encoding), or the importing sheet's encoding
    /// for an `@import`; its own imports inherit the encoding this sheet resolves to.
    /// `layer` is the cascade layer the `@import` rule places the sheet (and its imports) in:
    /// `None` for a `<link>` sheet.
    #[allow(clippy::too_many_arguments)]
    fn load_sheet(
        &mut self,
        url: &Url,
        gates: &[MediaCondition],
        depth: usize,
        (stack, referrer): (&mut Vec<Url>, &NavReferrer),
        cors: CrossOrigin,
        environment: Encoding,
        layer: Option<&ImportLayer>,
        out: &mut Vec<Stylesheet>,
    ) {
        if stack.contains(url) || self.stats.applied + self.pending_uses >= MAX_SHEETS_PER_PAGE {
            self.stats.imports_skipped += 1;
            return;
        }
        // The page applies it: a preload that is still running is no longer only that.
        self.cache.preload_only.remove(&(url.clone(), cors));
        let expected = ExpectedUse {
            environment,
            gates: gates.to_vec(),
            layer: layer.cloned(),
        };
        let loaded = match self.fetch(url, cors, referrer, &expected) {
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
        let (fetched, encoding) = loaded.text(environment);
        let text = match self.link_text.take() {
            Some(t) if depth == 0 && loaded.clean => t,
            _ => fetched,
        };
        let context = SheetContext {
            gates: expected.gates,
            base: Some(base.clone()),
            layer: expected.layer,
        };
        let sheet = loaded.parsed(&text, context, self.known);
        stack.push(url.clone());
        out.extend(sheet.import_layer_order());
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
            // A response can narrow the import's referrer but never broaden
            // the document's policy. Keep the requested sheet URL as source.
            let from_sheet = NavReferrer {
                source: url.clone(),
                policy: import_policy(self.services.referrer_policy, loaded.import_policy),
            };
            // An import of a CORS-enabled sheet is fetched in the same mode. The environment
            // encoding of an imported sheet is the encoding of the importing sheet.
            self.load_sheet(
                &target,
                &nested,
                depth + 1,
                (stack, &from_sheet),
                cors,
                encoding,
                import.layer.as_ref(),
                out,
            );
        }
        stack.pop();
        out.push(sheet);
    }

    fn fetch(
        &mut self,
        url: &Url,
        cors: CrossOrigin,
        referrer: &NavReferrer,
        expected: &ExpectedUse,
    ) -> Fetched {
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
        let result = self.fetch_uncached(url, cors, referrer, expected);
        match &result {
            Fetched::Text(t) => {
                self.cache.bytes += t.bytes.len() as u64;
            }
            Fetched::Blocked => self.cache.blocked.push(url.clone()),
            Fetched::Failed => {}
            // Recorded in `pending`, not in the results.
            Fetched::Pending => return result,
        }
        self.cache.results.insert(key, result.clone());
        result
    }

    fn fetch_uncached(
        &mut self,
        url: &Url,
        cors: CrossOrigin,
        referrer: &NavReferrer,
        expected: &ExpectedUse,
    ) -> Fetched {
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
            return self.cache.start((url, cors), fetch_url, referrer, expected);
        }
        let policy = self.services.policy.map(|p| &**p);
        let initiator = self.cache.initiator.clone();
        if !policy_allows(policy, (doc, &initiator), &fetch_url, false, cors) {
            return Fetched::Blocked;
        }
        let (bytes, final_url, clean, transport, policy_header, timing) = match fetch_url.scheme() {
            // Fetch: a `data:` response is basic (same-origin), so the sheet is clean.
            // The `charset` parameter of its MIME type is the transport encoding.
            "data" => {
                match lode_net::data_url::decode_data_url(&fetch_url, limits::MAX_STYLESHEET_BYTES)
                {
                    Ok(d) => {
                        let transport = d.mime.parameter("charset").and_then(Encoding::from_label);
                        (
                            d.body,
                            fetch_url.clone(),
                            true,
                            transport,
                            ReferrerPolicy::Default,
                            None,
                        )
                    }
                    Err(_) => return Fetched::Failed,
                }
            }
            // A `file:` response has no CORS headers: a CORS-enabled request for it fails.
            // `file:` origins are opaque: the sheet is never clean (fail closed). No header,
            // so no transport encoding either.
            "file" if self.services.allow_file && !cors.is_cors() => {
                match lode_net::file::read_file(&fetch_url, limits::MAX_STYLESHEET_BYTES) {
                    Ok(b) => (
                        b,
                        fetch_url.clone(),
                        false,
                        None,
                        ReferrerPolicy::Default,
                        None,
                    ),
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
                    (doc, &initiator, self.services.top_level_url.unwrap_or(doc)),
                    &fetch_url,
                    Some(remaining),
                    (CancelToken::new(), referrer, cors),
                ) {
                    Ok((b, final_url, clean, transport, policy_header, timing)) => {
                        (b, final_url, clean, transport, policy_header, Some(timing))
                    }
                    Err(SheetError::Blocked) => return Fetched::Blocked,
                    // The budget of the page's sheets ended during this one, which says nothing
                    // about the sheet: it starts over on the pool, as those after it do.
                    Err(SheetError::TimedOut) => {
                        return self.cache.start((url, cors), fetch_url, referrer, expected);
                    }
                    Err(SheetError::Failed) => return Fetched::Failed,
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
        loaded(&bytes, final_url, clean, transport, policy_header)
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
        let doc = (doc, &self.cache.initiator);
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
        let transport = content_type.and_then(crate::net::charset_from_content_type);
        loaded(
            &entry.bytes,
            url.clone(),
            true,
            transport,
            ReferrerPolicy::Default,
        )
    }
}

/// Intersection of the document and sheet policies, including on redirects.
/// Same-origin-only plus origin-only has no single keyword, so omit the header.
fn import_policy(document: ReferrerPolicy, sheet: ReferrerPolicy) -> ReferrerPolicy {
    use ReferrerPolicy::*;
    if sheet == Default {
        return document;
    }
    match (document.effective(), sheet) {
        (NoReferrer, _) | (_, NoReferrer) => NoReferrer,
        (UnsafeUrl, p) | (p, UnsafeUrl) => p,
        (SameOrigin, Origin | StrictOrigin) | (Origin | StrictOrigin, SameOrigin) => NoReferrer,
        (SameOrigin, _) | (_, SameOrigin) => SameOrigin,
        (StrictOrigin, _) | (_, StrictOrigin) => StrictOrigin,
        (Origin, Origin | OriginWhenCrossOrigin) | (OriginWhenCrossOrigin, Origin) => Origin,
        (Origin, _) | (_, Origin) => StrictOrigin,
        (a, b) if a == b => a,
        _ => StrictOriginWhenCrossOrigin,
    }
}

/// A [`Fetched::Text`] from the response bytes, with the encoding its transport names.
fn loaded(
    bytes: &[u8],
    final_url: Url,
    clean: bool,
    transport: Option<Encoding>,
    policy_header: ReferrerPolicy,
) -> Fetched {
    Fetched::Text(Arc::new(LoadedSheet::new(
        bytes,
        final_url,
        clean,
        transport,
        policy_header,
    )))
}

/// Whether the embedder's resource policy lets the page load `url`.
fn policy_allows(
    policy: Option<&dyn ResourcePolicy>,
    (document_url, initiator): (&Url, &lode_net::Origin),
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
        initiator: initiator.clone(),
        redirected,
        mode: cors.request_mode(),
    };
    policy.resource_request(&request) == ResourceDecision::Allow
}

/// The job that fetches one sheet on a worker and parses it for the `expected` use. `urls` is the
/// document URL with the document's real origin, the URL the page looked up and the URL to fetch
/// (upgraded for mixed content).
fn sheet_job(
    fetcher: Arc<dyn Fetcher>,
    policy: Option<Arc<dyn ResourcePolicy>>,
    (hub, tx): (Arc<WakeHub>, Sender<SheetResult>),
    cancel: CancelToken,
    (generation, top_level): (u64, Option<Url>),
    ((document_url, initiator), (url, cors), fetch_url, referrer): (
        (Url, lode_net::Origin),
        Key,
        Url,
        NavReferrer,
    ),
    expected: ExpectedUse,
) -> Job {
    Box::new(move || {
        // A panicking fetcher or policy must not kill the worker or leave the sheet pending.
        let outcome = catch_unwind(AssertUnwindSafe(|| {
            let doc = (&document_url, &initiator);
            if !policy_allows(policy.as_deref(), doc, &fetch_url, false, cors) {
                return SheetOutcome::Blocked;
            }
            match fetch_network_body(
                &*fetcher,
                policy.as_deref(),
                (
                    &document_url,
                    &initiator,
                    top_level.as_ref().unwrap_or(&document_url),
                ),
                &fetch_url,
                None,
                (cancel.clone(), &referrer, cors),
            ) {
                Ok((bytes, final_url, clean, transport, policy_header, timing)) => {
                    let wanted = !cancel.is_cancelled();
                    let sheet = crate::net::compute(move || {
                        let sheet =
                            LoadedSheet::new(&bytes, final_url, clean, transport, policy_header);
                        if wanted {
                            sheet.prepare(expected);
                        }
                        Arc::new(sheet)
                    });
                    SheetOutcome::Loaded(sheet, timing)
                }
                Err(SheetError::Blocked) => SheetOutcome::Blocked,
                Err(_) => SheetOutcome::Failed,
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

/// Why a network sheet did not load.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
enum SheetError {
    /// The resource policy blocked a redirect hop.
    Blocked,
    TimedOut,
    /// Any other failure (status, type, size, network).
    Failed,
}

impl From<lode_net::FetchError> for SheetError {
    fn from(e: lode_net::FetchError) -> SheetError {
        match e {
            lode_net::FetchError::TimedOut => SheetError::TimedOut,
            _ => SheetError::Failed,
        }
    }
}

/// Fetches an `http(s)` sheet for the document at `doc.0` with the real origin `doc.1` (the
/// initiator: opaque for a sandboxed frame) in the page at `doc.2` through
/// `fetcher` (redirects followed, `policy` asked for every hop). `timeout` replaces the default
/// total timeout.
/// On success: the body, the final URL, the origin-clean flag ([`LoadedSheet::clean`]) and
/// the Resource Timing of the fetch.
fn fetch_network_body(
    fetcher: &dyn Fetcher,
    policy: Option<&dyn ResourcePolicy>,
    (doc, initiator, top_level): (&Url, &lode_net::Origin, &Url),
    url: &Url,
    timeout: Option<Duration>,
    (cancel, referrer, cors): (CancelToken, &NavReferrer, CrossOrigin),
) -> Result<NetworkSheet, SheetError> {
    if timeout.is_some_and(|t| t.is_zero()) {
        return Err(SheetError::TimedOut);
    }
    let mut request = FetchRequest::new(url.clone(), Destination::Style);
    request.referrer_policy = referrer.policy;
    request.initiator = Some(initiator.clone());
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
        if policy_allows(policy, (doc, initiator), hop.to, true, cors) {
            HopDecision::Follow
        } else {
            hop_blocked = true;
            HopDecision::Deny
        }
    };
    let mut response = match fetch_with_redirects(fetcher, request, ctx, &mut hook, &limits) {
        Ok(r) => r,
        Err(_) if hop_blocked => return Err(SheetError::Blocked),
        Err(e) => return Err(e.into()),
    };
    if !(200..300).contains(&response.response.status) {
        return Err(SheetError::Failed);
    }
    // `text/css`, or no type at all unless `X-Content-Type-Options: nosniff` is set.
    if !lode_net::sniff::stylesheet_allowed(response.content_type(), response.nosniff()) {
        return Err(SheetError::Failed);
    }
    // In `cors` mode the driver CORS-checked every cross-origin response (redirects included)
    // and failed the fetch otherwise. In `no-cors` mode one cross-origin URL anywhere in the
    // chain makes the response opaque, even if a later hop returns to the document's origin.
    // An opaque initiator (a sandboxed frame) gets no clean sheet at all.
    let clean = !initiator.is_opaque()
        && (cors.is_cors()
            || response
                .chain
                .iter()
                .chain([&response.url])
                .all(|u| lode_net::Origin::of(u) == *initiator));
    // The `charset` parameter of the response's Content-Type is the transport encoding (CSS
    // Syntax "decode"); malformed, unknown or missing labels give none.
    let transport = response
        .content_type()
        .and_then(crate::net::charset_from_content_type);
    let policy_header = response
        .response
        .headers
        .iter()
        .rev()
        .filter(|(k, _)| k.eq_ignore_ascii_case("referrer-policy"))
        .map(|(_, v)| ReferrerPolicy::parse_header(v))
        .find(|p| *p != ReferrerPolicy::Default)
        .unwrap_or_default();
    let body = response.read_body()?;
    let timing = Box::new(response.timing().clone());
    Ok((body, response.url, clean, transport, policy_header, timing))
}

/// The body, final URL, origin-clean flag, transport encoding and Resource Timing of a
/// network sheet.
type NetworkSheet = (
    Vec<u8>,
    Url,
    bool,
    Option<Encoding>,
    ReferrerPolicy,
    Box<lode_net::timing::ResourceTiming>,
);

/// The bytes `@charset` lookahead reads (CSS Syntax "decode").
const CHARSET_SCAN_BYTES: usize = 1024;

/// The encoding a `@charset "...";` rule names at the very start of `bytes` (CSS Syntax 3
/// §3.2 "decode"): the exact bytes `@charset "` (one space, one quote, case-sensitive), an
/// ASCII label, then `";`, all within the first [`CHARSET_SCAN_BYTES`] bytes. A UTF-16 label
/// means UTF-8 (the spec treats such a stream as ASCII-compatible). `None` for anything else.
fn charset_rule(bytes: &[u8]) -> Option<Encoding> {
    let head = &bytes[..bytes.len().min(CHARSET_SCAN_BYTES)];
    let rest = head.strip_prefix(b"@charset \"")?;
    let end = rest.windows(2).position(|w| w == b"\";")?;
    // A label is ASCII; any other byte makes it invalid.
    let label = std::str::from_utf8(&rest[..end]).ok()?;
    match Encoding::from_label(label)? {
        Encoding::Utf16Le | Encoding::Utf16Be => Some(Encoding::Utf8),
        e => Some(e),
    }
}

/// Decodes sheet bytes by the CSS Syntax fallback rules (CSS Syntax 3 §3.2): a BOM (UTF-8,
/// UTF-16LE or UTF-16BE, removed from the text), then `transport` (the `charset` parameter of
/// an HTTP Content-Type, a `data:` URL's MIME type or a blob's type), then a `@charset "..."`
/// rule at the very start ([`charset_rule`]), then `environment` (the `charset` attribute of
/// the `<link>`, the importing sheet's encoding or the referring document's encoding, which is
/// UTF-8 for a document loaded from text), then UTF-8. Never fails: malformed input becomes
/// U+FFFD. Returns the text and the encoding that was used.
fn decode(
    bytes: &[u8],
    transport: Option<Encoding>,
    environment: Encoding,
) -> (Arc<str>, Encoding) {
    let (bom, bom_len) = match bytes {
        [0xEF, 0xBB, 0xBF, ..] => (Some(Encoding::Utf8), 3),
        [0xFF, 0xFE, ..] => (Some(Encoding::Utf16Le), 2),
        [0xFE, 0xFF, ..] => (Some(Encoding::Utf16Be), 2),
        _ => (None, 0),
    };
    let encoding = bom
        .or(transport)
        .or_else(|| charset_rule(bytes))
        .unwrap_or(environment);
    let text = lode_html::encoding::decode_as(&bytes[bom_len..], encoding);
    (Arc::from(text), encoding)
}

/// The environment encoding of the sheet of `<link>` element `el` when the referring document
/// was decoded with `document` (HTML: the `charset` attribute when it is a valid encoding
/// label, else the document's encoding).
fn link_environment(el: &lode_dom::ElementData, document: Encoding) -> Encoding {
    el.attr("charset")
        .and_then(Encoding::from_label)
        .unwrap_or(document)
}

#[cfg(test)]
mod tests {
    use super::*;

    use crate::net::{MAX_POOL_WAIT, POOL_RETRY_DELAY, full_pool};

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
        let expected = ExpectedUse {
            environment: Encoding::Utf8,
            gates: Vec::new(),
            layer: None,
        };
        let mut urls = Vec::new();
        for name in names {
            let url = doc.join(name).unwrap();
            let started = cache.start((&url, CrossOrigin::None), url.clone(), &referrer, &expected);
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
        // The pump clock is the embedder's: here an hour ahead of real time. The first pump
        // after the refusals stamps them with its time, so the deadline is one
        // `MAX_POOL_WAIT` from it, whatever the real time of the refusals.
        let begin = Instant::now() + Duration::from_secs(3600);
        let (settled, at) = cache.retry_refused(begin);
        assert!(!settled);
        assert_eq!(at, Some(begin + POOL_RETRY_DELAY));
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
    fn xml_stylesheet_pseudo_attributes() {
        let pi = parse_xml_stylesheet("href=\"a.css\"").unwrap();
        assert_eq!(pi.href.as_deref(), Some("a.css"));
        assert_eq!(pi.ty, None);
        let pi = parse_xml_stylesheet(
            " type = 'text/css' href=\"s.css\"  media=\"screen and (min-width: 10px)\" \
             title=\"T\" alternate=\"no\" charset=\"windows-1252\" lang=\"en\" ",
        )
        .unwrap();
        assert_eq!(pi.ty.as_deref(), Some("text/css"));
        assert_eq!(pi.href.as_deref(), Some("s.css"));
        assert_eq!(pi.media.as_deref(), Some("screen and (min-width: 10px)"));
        assert_eq!(pi.alternate.as_deref(), Some("no"));
        assert_eq!(pi.charset.as_deref(), Some("windows-1252"));
        // References in values are decoded: predefined entities and numeric character references.
        let pi = parse_xml_stylesheet("href=\"a.css?x=1&amp;y=2\" title=\"a&#x42;&#67;&#x1F600;\"")
            .unwrap();
        assert_eq!(pi.href.as_deref(), Some("a.css?x=1&y=2"));
        // Pseudo-attribute names are case-sensitive: `HREF` is another (unknown) name.
        let pi = parse_xml_stylesheet("href=\"a.css\" HREF=\"b.css\"").unwrap();
        assert_eq!(pi.href.as_deref(), Some("a.css"));
        // Empty data: no pseudo-attributes at all (the instruction is dropped for its missing href).
        assert_eq!(
            parse_xml_stylesheet("   \t\n").unwrap(),
            XmlStylesheetPi::default()
        );
    }

    #[test]
    fn xml_stylesheet_malformed_and_hostile_data() {
        for bad in [
            "href",
            "href=",
            "href=a.css",
            "href=\"a.css",
            "href='a.css\"",
            "href=\"a.css\"media=\"screen\"",
            "href=\"a.css\" junk",
            "href=\"a.css\" =\"x\"",
            "1href=\"a.css\"",
            "href=\"a.css\" href=\"b.css\"",
            "href=\"a<b.css\"",
            "href=\"a&bogus;b.css\"",
            "href=\"a&#;b.css\"",
            "href=\"a&#0;b.css\"",
            "href=\"a&#x110000;b.css\"",
            "href=\"a&#99999999;b.css\"",
            "href=\"a&notaref\"",
        ] {
            assert_eq!(parse_xml_stylesheet(bad), None, "{bad:?}");
        }
        // Bounded work on hostile input: long whitespace, names, values and repeats.
        let long = " ".repeat(1 << 20);
        assert_eq!(
            parse_xml_stylesheet(&long),
            Some(XmlStylesheetPi::default())
        );
        let value = format!("href=\"{}\"", "a".repeat(1 << 20));
        assert_eq!(
            parse_xml_stylesheet(&value).unwrap().href.map(|h| h.len()),
            Some(1 << 20)
        );
        let mut many = String::new();
        for i in 0..4096 {
            many.push_str(&format!("a{i}=\"x\" "));
        }
        many.push_str("href=\"ok.css\"");
        assert_eq!(
            parse_xml_stylesheet(&many).unwrap().href.as_deref(),
            Some("ok.css")
        );
        let unterminated = format!("href=\"{}", "&".repeat(1 << 16));
        assert_eq!(parse_xml_stylesheet(&unterminated), None);
        let long_name = format!("{}x=\"y\"", "n".repeat(1 << 16));
        assert_eq!(
            parse_xml_stylesheet(&long_name),
            Some(XmlStylesheetPi::default())
        );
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
    fn decode_follows_the_css_syntax_precedence() {
        let w = Encoding::Windows1252;
        let u = Encoding::Utf8;
        // The environment encoding applies when nothing above it does.
        let (text, enc) = decode(b"a\xE9{}", None, w);
        assert_eq!(enc, w);
        assert_eq!(&*text, "a\u{e9}{}");
        let (text, enc) = decode(b"a\xFF{}", None, u);
        assert_eq!(enc, u);
        assert_eq!(&*text, "a\u{FFFD}{}");
        // The transport encoding wins over @charset and the environment.
        let bytes = b"@charset \"utf-8\";a\xE9{}";
        assert_eq!(decode(bytes, Some(w), u).1, w);
        assert_eq!(
            &*decode(bytes, Some(w), u).0,
            "@charset \"utf-8\";a\u{e9}{}"
        );
        // @charset at the very start wins over the environment; its rule stays in the text
        // (the parser skips @charset rules).
        assert_eq!(decode(bytes, None, u).1, u);
        let bytes = b"@charset \"windows-1252\";a\xE9{}";
        let (text, enc) = decode(bytes, None, u);
        assert_eq!(enc, w);
        assert_eq!(&*text, "@charset \"windows-1252\";a\u{e9}{}");
        // A UTF-16 label in @charset means UTF-8.
        for label in ["utf-16le", "utf-16be", "utf-16", "ucs-2"] {
            let css = format!("@charset \"{label}\";caf\u{e9}{{}}");
            let (text, enc) = decode(css.as_bytes(), None, w);
            assert_eq!(enc, u, "{label}");
            assert_eq!(&*text, css, "{label}");
        }
        // A BOM wins over the transport encoding, the environment and @charset, and is removed.
        let mut utf8 = vec![0xEF, 0xBB, 0xBF];
        utf8.extend_from_slice(b"@charset \"windows-1252\";a\xC3\xA9{}");
        let (text, enc) = decode(&utf8, Some(w), w);
        assert_eq!(enc, u);
        assert_eq!(&*text, "@charset \"windows-1252\";a\u{e9}{}");
        let mut le = vec![0xFF, 0xFE];
        le.extend_from_slice(&[b'a', 0, b'{', 0, b'}', 0]);
        let (text, enc) = decode(&le, Some(w), w);
        assert_eq!(enc, Encoding::Utf16Le);
        assert_eq!(&*text, "a{}");
        let mut be = vec![0xFE, 0xFF];
        be.extend_from_slice(&[0, b'a', 0, b'{', 0, b'}']);
        let (text, enc) = decode(&be, Some(w), w);
        assert_eq!(enc, Encoding::Utf16Be);
        assert_eq!(&*text, "a{}");
    }

    #[test]
    fn charset_rule_only_matches_at_the_very_start() {
        let w = Encoding::Windows1252;
        assert_eq!(charset_rule(b"@charset \"windows-1252\";"), Some(w));
        assert_eq!(charset_rule(b"@charset \" iso-8859-1 \";"), Some(w));
        assert_eq!(charset_rule(b"@charset \"UTF-8\";"), Some(Encoding::Utf8));
        assert_eq!(
            charset_rule(b"@charset \"utf-16le\";"),
            Some(Encoding::Utf8)
        );
        assert_eq!(
            charset_rule(b"@charset \"utf-16be\";"),
            Some(Encoding::Utf8)
        );
        for bad in [
            &b" @charset \"windows-1252\";"[..],
            b"\n@charset \"windows-1252\";",
            b"/* c */@charset \"windows-1252\";",
            b"p{}@charset \"windows-1252\";",
            b"@CHARSET \"windows-1252\";",
            b"@charset  \"windows-1252\";",
            b"@charset\"windows-1252\";",
            b"@charset 'windows-1252';",
            b"@charset \"windows-1252\" ;",
            b"@charset \"windows-1252\"",
            b"@charset \"windows-1252; ",
            b"@charset \"\";",
            b"@charset \"x-bogus\";",
            b"@charset \"windows-1252\xE9\";",
            b"@charset \"0123456789012345678901234567890123456789\";",
            b"",
        ] {
            assert_eq!(
                charset_rule(bad),
                None,
                "{:?}",
                String::from_utf8_lossy(bad)
            );
        }
        // The closing `";` must be within the first 1024 bytes.
        let mut long = b"@charset \"windows-1252".to_vec();
        long.extend_from_slice(&vec![b' '; CHARSET_SCAN_BYTES]);
        long.extend_from_slice(b"\";");
        assert_eq!(charset_rule(&long), None);
        // The scan stops at the limit: a label that ends just inside it still counts.
        let mut fits = b"@charset \"windows-1252".to_vec();
        fits.extend_from_slice(&vec![b' '; CHARSET_SCAN_BYTES - 2 - fits.len()]);
        assert_eq!(fits.len(), CHARSET_SCAN_BYTES - 2);
        fits.extend_from_slice(b"\";");
        assert_eq!(fits.len(), CHARSET_SCAN_BYTES);
        assert_eq!(charset_rule(&fits), Some(w));
        // A valid rule followed by a large sheet works.
        let mut ok = b"@charset \"windows-1252\";".to_vec();
        ok.extend_from_slice(&vec![b'a'; 4000]);
        assert_eq!(charset_rule(&ok), Some(w));
    }

    #[test]
    fn charset_scan_is_bounded_on_hostile_input() {
        let rule = b"@charset \"windows-1252\";";
        for n in 0..=rule.len() {
            assert_eq!(charset_rule(&rule[..n]).is_some(), n == rule.len(), "{n}");
        }
        let mut quotes = b"@charset \"".to_vec();
        quotes.extend_from_slice(&vec![b'"'; 100_000]);
        assert_eq!(charset_rule(&quotes), None);
        let mut semi = b"@charset \"".to_vec();
        semi.extend_from_slice(&vec![b';'; 100_000]);
        assert_eq!(charset_rule(&semi), None);
        let mut spaces = b"@charset \"".to_vec();
        spaces.extend_from_slice(&vec![b' '; 100_000]);
        spaces.extend_from_slice(b"\";");
        assert_eq!(charset_rule(&spaces), None);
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
            document_encoding: Encoding::Utf8,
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
            document_encoding: Encoding::Utf8,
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
            document_encoding: Encoding::Utf8,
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
