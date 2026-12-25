//! Module scripts (`<script type=module>`) and the page's import map.
//!
//! The engine never fetches (see `lode_js::modules`). This host fetches a module graph before
//! any of it runs. It scans static imports and re-exports, resolving them with the page's
//! import maps. Dynamic imports submit a graph when Boa evaluates the expression.
//! Every fetch uses the script CORS path with MIME enforcement for the requested type.
//!
//! Workers only fetch; the scan (a parse) runs on the script thread. Graphs share one module map
//! per page, keyed by type and URL without the fragment. Preload hints share fetch limits and wait
//! outside the map until a request with matching options needs the source.

use std::{
    cell::RefCell,
    collections::{HashMap, HashSet, VecDeque},
    panic::{AssertUnwindSafe, catch_unwind},
    rc::Rc,
    sync::{
        Arc,
        mpsc::{self, Receiver, Sender},
    },
    task::Poll,
    time::{Duration, Instant},
};

use lode_dom::{Document, NodeId};
use lode_html::ScriptStart;
use lode_js::modules::{Import, ImportHost, ModuleType, PageMap, Resolver, graph_requests};
use lode_js::prepare::{CodePartition, Preparation};
use lode_net::{
    CancelToken, CredentialsMode, Csp, Destination, FetchRequest, Fetcher, Origin, ReferrerPolicy,
    RequestMode, Url,
};

use crate::{
    ResourcePolicy,
    net::{POOL_RETRY_DELAY, Place, ScriptNet, SubmitError, WakeHub, WorkerPool},
    referrer,
    script_fetch::valid_url,
    script_loader::{Outcome, Request, TIMEOUT, has_network, speaks_at},
};

/// Modules fetched per page (inline module scripts are not counted); later ones fail.
pub(crate) const MAX_MODULES_PER_PAGE: usize = lode_js::modules::MAX_MODULES;
/// The longest `data:` URL that is a module.
const MAX_DATA_URL_BYTES: usize = 1 << 20;
/// Module fetches in flight at once; the rest wait their turn.
const MAX_IN_FLIGHT: usize = 16;

/// The fetch options a graph passes down to every module it fetches (HTML, "descendant script
/// fetch options"): the root's nonce, credentials mode and referrer policy, and the CSP when the
/// root was prepared. Integrity only applies to the root.
#[derive(Clone, PartialEq, Eq)]
pub(crate) struct Options {
    pub(crate) document: Url,
    pub(crate) csp: Csp,
    pub(crate) nonce: Option<String>,
    /// See `script_loader::Request::inserted`.
    pub(crate) inserted: bool,
    pub(crate) credentials: CredentialsMode,
    pub(crate) referrer_policy: ReferrerPolicy,
}

/// Hints live outside the executable module map until a request with identical
/// security and fetch options consumes one. The page caps bound this list.
struct Preload {
    key: String,
    url: String,
    options: Options,
    hashes: Vec<String>,
    waiting: bool,
}

enum Entry {
    WaitingForPreload,
    Queued(Options, Vec<String>),
    Fetching {
        token: CancelToken,
        deadline: Instant,
        options: Options,
        /// The requested URL: the Resource Timing name.
        url: Url,
    },
    Fetched(Module),
    Failed,
}

struct Module {
    source: Rc<str>,
    /// The response URL (after redirects): `import.meta.url` and the base of its imports.
    base: String,
    /// The resolved keys of static imports. Specifiers that do not
    /// resolve are left out: the engine throws for them when it links.
    statics: Vec<String>,
    options: Options,
}

/// The network side, absent on a page without a transport (inline modules still run then).
struct Net {
    reports: crate::csp::Reports,
    pool: Arc<WorkerPool>,
    hub: Arc<WakeHub>,
    origin: Origin,
    fetcher: Arc<dyn Fetcher>,
    policy: Option<Arc<dyn ResourcePolicy>>,
    /// The page's URL for a frame's requests (see `ScriptNet::top_level`).
    top_level: Option<Url>,
    tx: Sender<(String, Outcome)>,
    rx: Receiver<(String, Outcome)>,
    /// The document's `blob:` URL store (that of its script Fetch host).
    blobs: Option<lode_net::blob::SharedBlobStore>,
    /// The body cap of one module (`ScriptLimits::source_bytes`).
    max_bytes: usize,
}

struct Graph {
    id: NodeId,
    root: String,
    /// The root's `import.meta.url`.
    meta: String,
    asynchronous: bool,
    /// Where an inline root's text starts in the document's source (the parser's inline
    /// modules), so its positions count from there.
    start: Option<ScriptStart>,
}

/// What became of a graph.
pub(crate) enum Settled {
    /// A link fetched the root. Only a later script may evaluate it.
    Preloaded,
    /// Every module is there: add these sources (the root's key first is not required), then
    /// evaluate `root`.
    Ready {
        root: String,
        meta: String,
        /// Key, response URL and source of every module the graph reaches.
        sources: Sources,
        /// Where the root's text starts in the document's source (a parser-inserted inline
        /// module).
        start: Option<ScriptStart>,
    },
    /// A statically imported module could not be fetched (or the wait ran out).
    Failed,
}

#[derive(Default)]
struct Inbox {
    requests: Vec<Import>,
    issued: usize,
    stopped: bool,
}

type Sources = Vec<(String, String, Rc<str>)>;

/// The module graphs and the module map of one page.
pub(crate) struct Modules {
    /// Where the page's compiled scripts, classic ones too, are kept.
    pub(crate) partition: CodePartition,
    net: Option<Net>,
    /// The `Referrer-Policy` header of the document.
    referrer: ReferrerPolicy,
    map: Rc<RefCell<PageMap>>,
    inbox: Rc<RefCell<Inbox>>,
    imports: Vec<Import>,
    resume_cancelled: bool,
    entries: HashMap<String, Entry>,
    /// Internal entry key and request URL (different for preload hints).
    queue: VecDeque<(String, String)>,
    /// When to submit `queue` again after the pool was busy.
    retry_at: Option<Instant>,
    preloads: Vec<Preload>,
    preload_links: usize,
    in_flight: usize,
    fetched: usize,
    bytes: usize,
    /// Bytes of module source this page may run (the engine's [`crate::ScriptLimits`]).
    max_bytes: usize,
    /// Bytes of one module's source (`ScriptLimits::source_bytes`).
    source_bytes: usize,
    inline: usize,
    graphs: Vec<Graph>,
    ready: VecDeque<NodeId>,
    /// Entries changed since the async graphs were last checked.
    dirty: bool,
    blocked: Vec<Url>,
    wait_left: Duration,
    /// Resource Timing records of fetched modules, until the page's timeline takes them.
    pub(crate) timings: Vec<lode_js::dom::ResourceTiming>,
}

/// Resolves `specifier` from a module or document at `base` with `map`, as the engine and the
/// fetcher both must: only HTTP(S) URLs without credentials, `blob:` and `data:`, and without the
/// fragment.
fn resolve(map: &mut PageMap, specifier: &str, base: &str) -> Result<String, String> {
    let base = Url::parse(base).map_err(|_| format!("invalid base URL for {specifier:?}"))?;
    let mut url = map.resolve(specifier, &base)?;
    url.set_fragment(None);
    if !valid_url(&url) && !is_local(&url) {
        let shown: String = url.as_str().chars().take(200).collect();
        return Err(format!(
            "cannot import {shown}: only http, https, blob and data modules load"
        ));
    }
    Ok(url.into())
}

/// A `blob:` or `data:` URL of bounded length. The first resolves in the document's own store at
/// fetch, the second holds its source (see `script_loader::Request::local`): neither is ever
/// asked of the network.
fn is_local(url: &Url) -> bool {
    let max = match url.scheme() {
        "blob" => lode_js::dom::navigation::MAX_URL_BYTES,
        "data" => MAX_DATA_URL_BYTES,
        _ => return false,
    };
    url.as_str().len() <= max
}

impl Modules {
    pub(crate) fn new(net: &ScriptNet, origin: Origin, referrer: ReferrerPolicy) -> Self {
        let limits = net.limits.script_bytes;
        let max_bytes = net.limits.source_bytes;
        let wait_left = net.limits.fetch_wait;
        let partition = crate::script_loader::code_partition(net.top_level.as_ref(), &origin);
        let net = has_network(net, &origin)
            .then(|| net.fetcher.clone())
            .flatten()
            .map(|fetcher| {
                let (tx, rx) = mpsc::channel();
                Net {
                    reports: net.reports.clone(),
                    pool: net.pool.clone(),
                    hub: net.hub.clone(),
                    origin,
                    fetcher,
                    policy: net.policy.clone(),
                    top_level: net.top_level.clone(),
                    tx,
                    rx,
                    blobs: None,
                    max_bytes,
                }
            });
        Modules {
            partition,
            net,
            referrer,
            map: Rc::default(),
            inbox: Rc::default(),
            imports: Vec::new(),
            resume_cancelled: false,
            entries: HashMap::new(),
            queue: VecDeque::new(),
            retry_at: None,
            preloads: Vec::new(),
            preload_links: 0,
            in_flight: 0,
            fetched: 0,
            bytes: 0,
            max_bytes: limits,
            source_bytes: max_bytes,
            inline: 0,
            graphs: Vec::new(),
            ready: VecDeque::new(),
            dirty: false,
            blocked: Vec::new(),
            timings: Vec::new(),
            wait_left,
        }
    }

    /// The fetch options of the module script `id` of `doc` at `document`, under `csp`. `None`
    /// when the document is not the one this page's fetches are for.
    pub(crate) fn options(
        &self,
        doc: &Document,
        id: NodeId,
        document: &Url,
        csp: &Csp,
        inserted: bool,
    ) -> Option<Options> {
        if self
            .net
            .as_ref()
            .is_some_and(|net| !speaks_at(&net.origin, document))
        {
            return None;
        }
        let el = doc.element(id)?;
        Some(Options {
            document: document.clone(),
            csp: csp.clone(),
            nonce: el.attr("nonce").map(str::to_owned),
            inserted: inserted && csp.passes_trust_on(),
            credentials: match el.attr("crossorigin") {
                Some(v) if v.eq_ignore_ascii_case("use-credentials") => CredentialsMode::Include,
                _ => CredentialsMode::SameOrigin,
            },
            referrer_policy: referrer::element_policy(
                el,
                referrer::document_policy(doc, self.referrer),
            ),
        })
    }

    /// Lets `blob:` modules resolve in the document's own store.
    pub(crate) fn set_blobs(&mut self, blobs: lode_net::blob::SharedBlobStore) {
        if let Some(net) = self.net.as_mut() {
            net.blobs = Some(blobs);
        }
    }

    /// The resolver the engine uses: the same import map and rules as the fetcher.
    pub(crate) fn resolver(&self) -> Resolver {
        let map = self.map.clone();
        Rc::new(move |base, specifier| resolve(&mut map.borrow_mut(), specifier, base))
    }

    /// The VM can submit a request, never perform a fetch or borrow the document.
    pub(crate) fn import_host(&self) -> ImportHost {
        let inbox = self.inbox.clone();
        Rc::new(move |request| {
            let mut queue = inbox.borrow_mut();
            if queue.stopped || queue.issued >= MAX_MODULES_PER_PAGE {
                return false;
            }
            queue.issued += 1;
            queue.requests.push(request);
            true
        })
    }

    pub(crate) fn submitted(&self) -> bool {
        !self.inbox.borrow().requests.is_empty()
    }

    pub(crate) fn start_imports(&mut self, doc: &Document, document: &Url, policy: &Csp) {
        let requests = std::mem::take(&mut self.inbox.borrow_mut().requests);
        for request in requests {
            let parent = request.referrer.as_ref().and_then(|k| self.entries.get(k));
            let mut options = match parent {
                Some(Entry::Fetched(m)) => m.options.clone(),
                _ => Options {
                    document: document.clone(),
                    csp: policy.clone(),
                    nonce: None,
                    inserted: true,
                    credentials: CredentialsMode::SameOrigin,
                    referrer_policy: referrer::document_policy(doc, self.referrer),
                },
            };
            // A policy added since the referring module loaded must apply too.
            options.csp = policy.clone();
            options.inserted = policy.passes_trust_on();
            options.document = document.clone();
            if self
                .net
                .as_ref()
                .is_some_and(|net| speaks_at(&net.origin, document))
            {
                self.enqueue(&request.key, &options, Vec::new());
            }
            self.imports.push(request);
        }
        self.dirty = true;
    }

    fn sources(&self, keys: Vec<String>) -> Sources {
        keys.into_iter()
            .filter_map(|k| match self.entries.get(&k) {
                Some(Entry::Fetched(m)) => Some((k, m.base.clone(), m.source.clone())),
                _ => None,
            })
            .collect()
    }

    /// The regular graph pump has already processed arrivals and timeouts.
    /// All waiters for the same key receive the same module instance.
    pub(crate) fn next_import(&mut self) -> Option<(Vec<Import>, Option<Sources>)> {
        if std::mem::take(&mut self.resume_cancelled) {
            return Some((Vec::new(), None));
        }
        let (key, (keys, failed)) = self
            .imports
            .iter()
            .find_map(|r| self.settle(&r.key).map(|result| (r.key.clone(), result)))?;
        let (done, rest) = std::mem::take(&mut self.imports)
            .into_iter()
            .partition(|r| r.key == key);
        self.imports = rest;
        Some((done, (!failed).then(|| self.sources(keys))))
    }

    /// Whether module scripts can be fetched on this page (a transport, and an origin that may use it).
    pub(crate) fn has_network(&self) -> bool {
        self.net.is_some()
    }

    pub(crate) fn set_import_map(&mut self, text: &str, base: &Url) -> Result<Vec<String>, String> {
        self.map.borrow_mut().register(text, base)
    }

    /// Fetch only the hinted root. Resolve dependencies when the source is used.
    pub(crate) fn preload(
        &mut self,
        id: NodeId,
        mut url: Url,
        options: Options,
        hashes: Vec<String>,
    ) -> Result<(), ()> {
        url.set_fragment(None);
        if !valid_url(&url) || self.preload_links >= MAX_MODULES_PER_PAGE {
            return Err(());
        }
        self.preload_links += 1;
        let key = self.hinted(url.into(), options, hashes);
        self.graphs.push(Graph {
            id,
            root: key,
            meta: String::new(),
            asynchronous: true,
            start: None,
        });
        self.dirty = true;
        self.pump();
        Ok(())
    }

    /// Fetches the module at `url` before the parser comes to the element that asks for it: a
    /// hint like a `modulepreload` link, but none that anything waits for.
    pub(crate) fn look_ahead(&mut self, mut url: Url, options: Options, hashes: Vec<String>) {
        url.set_fragment(None);
        if valid_url(&url) && self.preloads.len() < MAX_MODULES_PER_PAGE {
            self.hinted(url.into(), options, hashes);
            self.pump();
        }
    }

    /// The entry of the hint for this fetch, which starts if there was none.
    fn hinted(&mut self, url: String, options: Options, hashes: Vec<String>) -> String {
        if let Some(hint) = self.matching_hint(&url, &options, &hashes) {
            return hint.key.clone();
        }
        let key = format!("preload:{}", self.preloads.len() + 1);
        self.queue_fetch(&key, &url, &options, hashes.clone());
        self.preloads.push(Preload {
            key: key.clone(),
            url,
            options,
            hashes,
            waiting: false,
        });
        key
    }

    fn matching_hint(
        &mut self,
        url: &str,
        options: &Options,
        hashes: &[String],
    ) -> Option<&mut Preload> {
        self.preloads
            .iter_mut()
            .find(|p| p.url == url && &p.options == options && p.hashes == hashes)
    }

    /// Starts the graph of an external module script whose resolved URL is `url`.
    pub(crate) fn start_external(
        &mut self,
        id: NodeId,
        url: Url,
        options: Options,
        hashes: Vec<String>,
        asynchronous: bool,
    ) -> Result<(), ()> {
        let mut url = url;
        url.set_fragment(None);
        if !valid_url(&url) && !is_local(&url) {
            return Err(());
        }
        let key: String = url.into();
        self.enqueue(&key, &options, hashes);
        self.graphs.push(Graph {
            id,
            meta: key.clone(),
            root: key,
            asynchronous,
            start: None,
        });
        self.dirty = true;
        self.pump();
        Ok(())
    }

    /// Starts the graph of an inline module script with `source`, whose imports resolve
    /// against the document's base URL `base`. `start` is where the text starts in the
    /// document's source, for one the parser inserted.
    pub(crate) fn start_inline(
        &mut self,
        id: NodeId,
        source: &str,
        base: &Url,
        options: Options,
        asynchronous: bool,
        start: Option<ScriptStart>,
    ) {
        self.inline += 1;
        let key = format!("inline:{}", self.inline);
        let module = self.scan(source.into(), base.as_str(), &options);
        self.entries.insert(key.clone(), module);
        self.graphs.push(Graph {
            id,
            root: key,
            meta: base.as_str().to_owned(),
            asynchronous,
            start,
        });
        self.dirty = true;
        self.pump();
    }

    fn scan(&mut self, source: Rc<str>, base: &str, options: &Options) -> Entry {
        let limits = lode_js::Limits {
            max_source_bytes: self.source_bytes,
            ..lode_js::Limits::default()
        };
        self.partition.enter();
        let Ok(requests) = graph_requests(&source, &limits) else {
            return Entry::Failed;
        };
        let mut statics = Vec::new();
        for (name, kind) in requests
            .statics
            .into_iter()
            .map(|s| (s, ModuleType::JavaScript))
            .chain(requests.typed)
        {
            let Ok(url) = resolve(&mut self.map.borrow_mut(), &name, base) else {
                continue;
            };
            let key = kind.key(&url);
            self.enqueue(&key, options, Vec::new());
            statics.push(key);
        }
        Entry::Fetched(Module {
            source,
            base: base.to_owned(),
            statics,
            options: options.clone(),
        })
    }

    fn enqueue(&mut self, key: &str, options: &Options, hashes: Vec<String>) {
        if self.entries.contains_key(key) {
            return;
        }
        if let Some(hint) = self.matching_hint(key, options, &hashes) {
            hint.waiting = true;
            self.entries
                .insert(key.to_owned(), Entry::WaitingForPreload);
        } else {
            self.queue_fetch(key, ModuleType::split(key).1, options, hashes);
        }
    }

    fn queue_fetch(&mut self, key: &str, url: &str, options: &Options, hashes: Vec<String>) {
        if self.fetched >= MAX_MODULES_PER_PAGE || self.net.is_none() {
            self.entries.insert(key.to_owned(), Entry::Failed);
            return;
        }
        self.fetched += 1;
        self.entries
            .insert(key.to_owned(), Entry::Queued(options.clone(), hashes));
        self.queue.push_back((key.to_owned(), url.to_owned()));
    }

    /// Takes in finished fetches, scans them, times out stuck ones and starts queued ones.
    /// Takes in the modules that have arrived, which starts the next.
    pub(crate) fn receive(&mut self) {
        self.pump();
    }

    fn pump(&mut self) {
        while let Some(done) = self.net.as_ref().and_then(|n| n.rx.try_recv().ok()) {
            self.received(done);
        }
        let now = Instant::now();
        for entry in self.entries.values_mut() {
            if let Entry::Fetching {
                token, deadline, ..
            } = entry
                && *deadline <= now
            {
                token.cancel();
                *entry = Entry::Failed;
                self.in_flight -= 1;
                self.dirty = true;
            }
        }
        if self.retry_at.is_some_and(|at| at <= now) {
            self.retry_at = None;
        }
        loop {
            while self.retry_at.is_none()
                && self.in_flight < MAX_IN_FLIGHT
                && let Some((key, url)) = self.queue.pop_front()
            {
                if !self.fetch(&key, &url) {
                    // Other loads fill the pool's queue: keep the order and try again soon.
                    self.queue.push_front((key, url));
                    self.retry_at = Some(now + POOL_RETRY_DELAY);
                }
            }
            // Scan only when consumed, using the import map at script preparation.
            // Scanning can discover other hints. Avoid recursion for cycles and long chains.
            let Some(hint) = self.preloads.iter_mut().find(|p| {
                p.waiting
                    && matches!(
                        self.entries.get(&p.key),
                        Some(Entry::Fetched(_) | Entry::Failed)
                    )
            }) else {
                break;
            };
            hint.waiting = false;
            let key = hint.url.clone();
            let entry = match self.entries.get(&hint.key) {
                Some(Entry::Fetched(m)) => {
                    let (source, base, options) =
                        (m.source.clone(), m.base.clone(), hint.options.clone());
                    self.scan(source, &base, &options)
                }
                _ => Entry::Failed,
            };
            self.entries.insert(key, entry);
            self.dirty = true;
        }
    }

    /// Starts the queued fetch of `key`. False: the worker pool is busy, it stays queued.
    fn fetch(&mut self, key: &str, url: &str) -> bool {
        let Some(Entry::Queued(options, hashes)) = self.entries.get(key) else {
            return true;
        };
        let (options, hashes) = (options.clone(), hashes.clone());
        let key = key.to_owned();
        let (Some(net), Ok(url)) = (&self.net, Url::parse(url)) else {
            self.entries.insert(key, Entry::Failed);
            return true;
        };
        let requested = url.clone();
        let mut req = FetchRequest::new(url, Destination::Script);
        req.mode = RequestMode::Cors;
        req.credentials = options.credentials;
        req.initiator = Some(net.origin.clone());
        req.top_level_url = Some(net.top_level.as_ref().unwrap_or(&options.document).clone());
        req.referrer_policy = options.referrer_policy;
        let request = Request {
            document: options.document.clone(),
            origin: net.origin.clone(),
            fetcher: net.fetcher.clone(),
            policy: net.policy.clone(),
            reports: net.reports.clone(),
            csp: options.csp.clone(),
            nonce: options.nonce.clone(),
            inserted: options.inserted,
            hashes,
            mode: RequestMode::Cors,
            module: Some(ModuleType::split(&key).0),
            encoding: lode_html::Encoding::Utf8,
            max_bytes: net.max_bytes,
            soon: true,
            preparation: Preparation::new(
                Some(ModuleType::split(&key).0),
                lode_js::Limits {
                    max_source_bytes: net.max_bytes,
                    ..lode_js::Limits::default()
                },
                &self.partition,
            ),
        };
        if is_local(&requested) {
            // Resolved now, then settled like a fetch.
            let outcome = request.local(&requested, net.blobs.as_ref());
            self.in_flight += 1;
            self.entries.insert(
                key.clone(),
                Entry::Fetching {
                    token: CancelToken::new(),
                    deadline: Instant::now() + TIMEOUT,
                    options,
                    url: requested,
                },
            );
            self.received((key, outcome));
            return true;
        }
        let token = CancelToken::new();
        let cancel = token.clone();
        let tx = net.tx.clone();
        let hub = net.hub.clone();
        let sent_key = key.clone();
        let place = Place::soon(&req.url);
        let job = Box::new(move || {
            let outcome = catch_unwind(AssertUnwindSafe(|| request.fetch(req, &cancel)))
                .unwrap_or(Outcome::Failed);
            if !cancel.is_cancelled() && tx.send((sent_key, outcome)).is_ok() {
                hub.wake();
            }
        });
        let submitted = net.pool.try_submit(place, job);
        match submitted {
            Ok(()) => {}
            Err(SubmitError::Busy) => return false,
            Err(_) => {
                self.entries.insert(key, Entry::Failed);
                self.dirty = true;
                return true;
            }
        }
        self.in_flight += 1;
        self.entries.insert(
            key,
            Entry::Fetching {
                token,
                deadline: Instant::now() + TIMEOUT,
                options,
                url: requested,
            },
        );
        true
    }

    /// When [`Modules::pump`] must run again to submit what the busy pool refused.
    fn retry_deadline(&self) -> Option<Instant> {
        self.retry_at.filter(|_| !self.queue.is_empty())
    }

    fn received(&mut self, (key, outcome): (String, Outcome)) {
        // A completion that raced a timeout or a cancel finds its entry settled: ignore it.
        if !matches!(self.entries.get(&key), Some(Entry::Fetching { .. })) {
            return;
        }
        let Some(Entry::Fetching {
            options,
            url: requested,
            ..
        }) = self.entries.remove(&key)
        else {
            return;
        };
        self.in_flight -= 1;
        self.dirty = true;
        let entry = match outcome {
            Outcome::Loaded {
                source,
                mut url,
                timing,
                prepared,
                ..
            } if self.bytes.saturating_add(source.len()) <= self.max_bytes => {
                self.bytes += source.len();
                // A module graph fetch is a `script` fetch; a `modulepreload` link is a
                // `link` fetch. Both are named by the requested URL.
                if let Some(timing) = timing
                    && self.timings.len() < 256
                {
                    let kind = if key.starts_with("preload:") {
                        "link"
                    } else {
                        "script"
                    };
                    self.timings
                        .push(crate::net::timing_record(&requested, kind, &timing));
                }
                url.set_fragment(None);
                if let Some(prepared) = prepared {
                    prepared.keep(&self.partition);
                }
                if key.starts_with("preload:")
                    || ModuleType::split(&key).0 != ModuleType::JavaScript
                {
                    Entry::Fetched(Module {
                        source: source.into(),
                        base: url.into(),
                        statics: Vec::new(),
                        options,
                    })
                } else {
                    self.scan(source.into(), url.as_str(), &options)
                }
            }
            Outcome::Blocked(url) => {
                self.blocked.push(url);
                Entry::Failed
            }
            Outcome::Loaded { .. } | Outcome::TooLarge(_) | Outcome::Failed => Entry::Failed,
        };
        self.entries.insert(key, entry);
    }

    /// The modules `root` reaches through static edges when all of them have
    /// settled, with whether one it imports statically failed; `None` while one is fetching.
    fn settle(&self, root: &str) -> Option<(Vec<String>, bool)> {
        let mut seen: HashSet<&str> = HashSet::new();
        let mut order = Vec::new();
        let mut todo = vec![root];
        let mut failed = false;
        while let Some(key) = todo.pop() {
            if !seen.insert(key) {
                continue;
            }
            match self.entries.get(key) {
                Some(Entry::Fetched(m)) => {
                    order.push(key.to_owned());
                    todo.extend(m.statics.iter().map(String::as_str));
                }
                Some(Entry::Failed) | None => failed = true,
                _ => return None,
            }
        }
        Some((order, failed))
    }

    fn take(&mut self, index: usize, settled: Option<(Vec<String>, bool)>) -> (NodeId, Settled) {
        let graph = self.graphs.remove(index);
        let result = match settled {
            Some((_, false)) if graph.root.starts_with("preload:") => Settled::Preloaded,
            Some((keys, false)) => Settled::Ready {
                // An external root's `import.meta.url` is its response URL.
                meta: match self.entries.get(&graph.root) {
                    Some(Entry::Fetched(m)) if !graph.root.starts_with("inline:") => m.base.clone(),
                    _ => graph.meta,
                },
                sources: self.sources(keys),
                root: graph.root,
                start: graph.start,
            },
            _ => Settled::Failed,
        };
        (graph.id, result)
    }

    /// Waits (blocking, with one shared budget per page) for the deferred graph of `id`.
    pub(crate) fn wait(&mut self, id: NodeId) -> Option<(NodeId, Settled)> {
        let index = self.graphs.iter().position(|g| g.id == id)?;
        let start = Instant::now();
        loop {
            self.pump();
            let root = &self.graphs[index].root;
            if let Some(settled) = self.settle(root) {
                self.wait_left = self.wait_left.saturating_sub(start.elapsed());
                return Some(self.take(index, Some(settled)));
            }
            let budget = start + self.wait_left;
            let fetching = self
                .entries
                .values()
                .filter_map(|e| match e {
                    Entry::Fetching { deadline, .. } => Some(*deadline),
                    _ => None,
                })
                .chain(self.retry_deadline())
                .min();
            let now = Instant::now();
            let got = match (&self.net, fetching) {
                (Some(net), Some(deadline)) if now < budget => net
                    .rx
                    .recv_timeout(deadline.min(budget).saturating_duration_since(now))
                    .ok(),
                _ => None,
            };
            match got {
                Some(done) => self.received(done),
                // Nothing left to wait for, or the budget is spent: the graph fails.
                None if fetching.is_none() || Instant::now() >= budget => {
                    self.wait_left = self.wait_left.saturating_sub(start.elapsed());
                    return Some(self.take(index, None));
                }
                None => {}
            }
        }
    }

    /// [`Modules::wait`] without waiting: pending while the graph has something to fetch.
    pub(crate) fn poll(&mut self, id: NodeId) -> Poll<Option<(NodeId, Settled)>> {
        let Some(index) = self.graphs.iter().position(|g| g.id == id) else {
            return Poll::Ready(None);
        };
        self.pump();
        let settled = self.settle(&self.graphs[index].root);
        let fetching = (self.entries.values()).any(|e| matches!(e, Entry::Fetching { .. }))
            || self.retry_deadline().is_some();
        if settled.is_none() && fetching {
            return Poll::Pending;
        }
        Poll::Ready(Some(self.take(index, settled)))
    }

    /// The next asynchronous graph that settled.
    pub(crate) fn next(&mut self) -> Option<(NodeId, Settled)> {
        self.pump();
        if self.dirty {
            self.dirty = false;
            for g in &self.graphs {
                if g.asynchronous && !self.ready.contains(&g.id) && self.settle(&g.root).is_some() {
                    self.ready.push_back(g.id);
                }
            }
        }
        let id = self.ready.pop_front()?;
        let index = self.graphs.iter().position(|g| g.id == id)?;
        let settled = self.settle(&self.graphs[index].root);
        Some(self.take(index, settled))
    }

    /// URLs a CSP or the resource policy blocked since the last call.
    pub(crate) fn take_blocked(&mut self) -> Vec<Url> {
        std::mem::take(&mut self.blocked)
    }

    /// Graphs that have not run yet.
    pub(crate) fn pending(&self) -> usize {
        self.graphs.len() + self.imports.len() + self.inbox.borrow().requests.len()
    }

    /// When the pump should look again: now if something settled, else the next fetch deadline.
    pub(crate) fn deadline(&self) -> Option<Instant> {
        if self.submitted()
            || self.resume_cancelled
            || self.imports.iter().any(|r| self.settle(&r.key).is_some())
            || !self.ready.is_empty()
            || (self.dirty && self.graphs.iter().any(|g| g.asynchronous))
        {
            return Some(Instant::now());
        }
        if self.graphs.is_empty() && self.imports.is_empty() {
            return None;
        }
        self.entries
            .values()
            .filter_map(|e| match e {
                Entry::Fetching { deadline, .. } => Some(*deadline),
                _ => None,
            })
            .chain(self.retry_deadline())
            .min()
    }

    /// Gives up every graph and fetch; returns the script elements to unpin.
    pub(crate) fn cancel(&mut self) -> Vec<NodeId> {
        for entry in self.entries.values_mut() {
            if let Entry::Fetching { token, .. } = entry {
                token.cancel();
                *entry = Entry::Failed;
            }
            if matches!(entry, Entry::Queued(..) | Entry::WaitingForPreload) {
                *entry = Entry::Failed;
            }
        }
        let mut inbox = self.inbox.borrow_mut();
        inbox.stopped = true;
        for request in self.imports.drain(..).chain(inbox.requests.drain(..)) {
            self.resume_cancelled = true;
            request.finish(false);
        }
        self.preloads.clear();
        self.queue.clear();
        self.retry_at = None;
        self.in_flight = 0;
        self.ready.clear();
        if let Some(net) = &self.net {
            while net.rx.try_recv().is_ok() {}
        }
        self.graphs.drain(..).map(|g| g.id).collect()
    }
}

impl Drop for Modules {
    fn drop(&mut self) {
        for entry in self.entries.values() {
            if let Entry::Fetching { token, .. } = entry {
                token.cancel();
            }
        }
    }
}
