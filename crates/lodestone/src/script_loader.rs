//! Classic script requests. Workers see only a policy and a request, never
//! the DOM or the realm. The parser waits for blocking scripts and joins
//! deferred requests in tree order. Async completions use the view's pump.
//!
//! Before a page is parsed, [`Loader::preload`] requests the classic scripts that a scan of its
//! source found (see the `preload` module). The script that then asks for just the same takes
//! that request over, instead of making its own only once the scripts before it have run.

use std::{
    collections::VecDeque,
    panic::{AssertUnwindSafe, catch_unwind},
    sync::{
        Arc,
        mpsc::{self, Receiver, Sender},
    },
    task::Poll,
    time::{Duration, Instant},
};

use lode_dom::{Document, NodeId, NodeMap};
use lode_html::Encoding;
use lode_js::prepare::{CodePartition, Preparation, PreparedScript};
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
    net::{POOL_RETRY_DELAY, Place, ScriptNet, SubmitError, WakeHub, WorkerPool},
    referrer,
    script::is_javascript_type,
    script_fetch::valid_url,
    script_integrity,
};

const MAX_PENDING: usize = 16;
/// The most scripts one page has requested ahead of the parser.
const MAX_EARLY: usize = 64;
pub(crate) const TIMEOUT: Duration = Duration::from_secs(10);

pub(crate) enum Outcome {
    /// `url` is the response URL, after redirects.
    Loaded {
        source: String,
        muted: bool,
        url: Url,
        /// The Resource Timing of the fetch (none for a `blob:` URL, which is not fetched).
        timing: Option<Box<lode_net::timing::ResourceTiming>>,
        /// The source compiled ahead, to keep on the page's thread before it runs.
        prepared: Option<PreparedScript>,
    },
    Blocked(Url),
    /// The body was over the source cap of the engine (`lode_js::Limits::max_source_bytes`).
    TooLarge(Url),
    Failed,
}

pub(crate) type Completion = (NodeId, Outcome);

/// Which fetch an outcome belongs to.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Ticket {
    Element(NodeId),
    /// The index in [`Loader::early`].
    Early(usize),
}

/// A script requested ahead of the parser.
struct Early {
    /// What an element has to ask for to get it.
    request: Request,
    req: FetchRequest,
    token: CancelToken,
    state: EarlyState,
}

enum EarlyState {
    Queued,
    Running,
    Done(Box<Outcome>),
    /// This element has it now, or nobody will (`None`).
    Taken(Option<NodeId>),
}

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
    /// A script asked for it, not the parser, under a policy to which that matters
    /// (`Csp::passes_trust_on`).
    pub(crate) inserted: bool,
    pub(crate) mode: RequestMode,
    /// Only classic scripts may load without a MIME type.
    pub(crate) module: Option<lode_js::modules::ModuleType>,
    /// The fallback encoding of a classic script (the element's `charset` attribute, else the
    /// document's encoding); a module is always UTF-8.
    pub(crate) encoding: Encoding,
    /// The body cap (`ScriptLimits::source_bytes`).
    pub(crate) max_bytes: usize,
    /// How the worker compiles the script once it has it.
    pub(crate) preparation: Preparation,
    /// The parser does not wait for it.
    pub(crate) soon: bool,
}

impl Request {
    /// Where the pool fetches `req`, the request for this script.
    fn place(&self, req: &FetchRequest) -> Place {
        match self.soon {
            true => Place::soon(&req.url),
            false => Place::at(&req.url),
        }
    }

    /// Whether the answer to `self` is the answer to `other` too.
    fn same(&self, other: &Request) -> bool {
        self.document == other.document
            && self.csp == other.csp
            && self.nonce == other.nonce
            && self.inserted == other.inserted
            && self.hashes == other.hashes
            && self.encoding == other.encoding
    }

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
        valid_url(url) && self.permitted(url, redirected) && self.style_permitted(url, redirected)
    }

    /// A CSS module is a style sheet too, so `style-src` must allow it as well.
    fn style_permitted(&self, url: &Url, redirected: bool) -> bool {
        self.module != Some(lode_js::modules::ModuleType::Css)
            || (self.csp).allows_url(Destination::Style, url, &self.document, redirected)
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
                self.inserted,
            ),
            || {
                self.csp.refused_script_url(
                    url,
                    &self.document,
                    redirected,
                    self.nonce.as_deref(),
                    &self.hashes,
                    self.inserted,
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
        let mut url = result.url.clone();
        if self.module.is_some() {
            url.set_fragment(None);
        }
        let (wanted, from) = (!token.is_cancelled(), url.clone());
        let (source, prepared) = crate::net::compute(move || {
            let source = self.source(&bytes, content_type.as_deref());
            let prepared = wanted
                .then(|| self.preparation.run(&source, from.as_str(), muted))
                .flatten();
            (source, prepared)
        });
        Outcome::Loaded {
            source,
            muted,
            url,
            prepared,
            timing: Some(Box::new(result.timing().clone())),
        }
    }

    /// A script that needs no network ([`is_local`]): the bytes of a `data:` URL, or those a
    /// `blob:` URL has now in the document's own store `blobs` for the document's
    /// origin: a URL of another document or origin, or one revoked, fails like a network
    /// error. CSP (`data:` and `blob:` only by an explicit scheme source: `'self'` and `*` do
    /// not match them), the embedder's policy, the source cap, the type rule of the network path
    /// (a classic script may have no type, a module needs its declared type) and SRI apply. The
    /// script is same-origin with the document (never muted).
    pub(crate) fn local(&self, url: &Url, blobs: Option<&SharedBlobStore>) -> Outcome {
        let mut url = url.clone();
        url.set_fragment(None);
        if !is_local(&url)
            || self.origin.is_opaque()
            || !self.origin.same_origin(&Origin::of(&self.document))
        {
            return Outcome::Failed;
        }
        if !self.permitted(&url, false) {
            return Outcome::Blocked(url);
        }
        if url.scheme() == "data" {
            let Ok(data) = lode_net::data_url::decode_data_url(&url, self.max_bytes as u64) else {
                return Outcome::Failed;
            };
            // `data:,code` has the type `text/plain`, which stands for none.
            let essence = data.mime.essence();
            let untyped = self.module.is_none() && essence == "text/plain";
            let content_type = data.mime.to_string();
            return self.loaded_here(
                shown(url),
                &data.body,
                (!untyped).then_some(content_type.as_str()),
            );
        }
        let Some(entry) = blobs
            .and_then(|store| store.lock().ok()?.resolve(&url, &self.origin))
            .filter(|e| e.bytes.len() <= self.max_bytes)
        else {
            return Outcome::Failed;
        };
        self.loaded_here(
            url,
            &entry.bytes,
            (!entry.content_type.is_empty()).then_some(entry.content_type.as_str()),
        )
    }

    fn loaded_here(&self, url: Url, bytes: &[u8], content_type: Option<&str>) -> Outcome {
        let typed = match content_type {
            None => self.module.is_none(),
            Some(t) => mime_essence(t).is_some_and(|s| self.accepts(&s)),
        };
        if !typed || !script_integrity::matches(&self.hashes, bytes) {
            return Outcome::Failed;
        }
        Outcome::Loaded {
            source: self.source(bytes, content_type),
            muted: false,
            url,
            timing: None,
            prepared: None,
        }
    }
}

/// Most bytes of the `data:` URL of a classic script. Optimizers of web sites put whole scripts
/// into such URLs.
const MAX_DATA_URL_BYTES: usize = 2 << 20;

/// Whether a script at `url` is read without the network: a `blob:` or `data:` URL of bounded
/// length.
pub(crate) fn is_local(url: &Url) -> bool {
    match url.scheme() {
        "blob" => url.as_str().len() <= lode_js::dom::navigation::MAX_URL_BYTES,
        "data" => url.as_str().len() <= MAX_DATA_URL_BYTES,
        _ => false,
    }
}

/// The `data:` URL that the positions of a script name: its start when it is long, since every
/// line of a stack repeats it.
fn shown(url: Url) -> Url {
    const SHOWN: usize = 256;
    match url.as_str().get(..SHOWN) {
        Some(start) if url.as_str().len() > SHOWN => Url::parse(start).unwrap_or(url),
        _ => url,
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
    tx: Sender<(Ticket, Outcome)>,
    rx: Receiver<(Ticket, Outcome)>,
    /// See [`Loader::preload`].
    early: Vec<Early>,
    waiting: NodeMap<Pending>,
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
    partition: CodePartition,
    /// The parser does not wait here for the scripts it needs: each wakes the embedder.
    pub(crate) wakes: bool,
}

/// Where the compiled scripts of a document of `origin` are kept, on the page or in a frame of
/// the page at `top_level`.
pub(crate) fn code_partition(top_level: Option<&Url>, origin: &Origin) -> CodePartition {
    let own = origin.ascii_serialization();
    match top_level {
        Some(url) => CodePartition::new(&Origin::of(url).ascii_serialization(), &own),
        None => CodePartition::new(&own, &own),
    }
}

/// Whether the scripts of a document of `origin` may use the network at all.
pub(crate) fn has_network(net: &ScriptNet, origin: &Origin) -> bool {
    net.strangers || !origin.is_opaque()
}

/// Whether `document` is an address that a document of `origin` can have on the web. One that is
/// sandboxed has the address that it was loaded from.
pub(crate) fn speaks_at(origin: &Origin, document: &Url) -> bool {
    valid_url(document) && (origin.is_opaque() || origin.same_origin(&Origin::of(document)))
}

impl Loader {
    pub(crate) fn new(net: &ScriptNet, origin: Origin, referrer: ReferrerPolicy) -> Option<Self> {
        if !has_network(net, &origin) {
            return None;
        }
        let (tx, rx) = mpsc::channel();
        Some(Self {
            partition: code_partition(net.top_level.as_ref(), &origin),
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
            early: Vec::new(),
            waiting: Default::default(),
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
            wakes: false,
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

    ///
    /// Returns whether the parser has to have the script before it goes on: [`wait`](Self::wait)
    /// and [`poll`](Self::poll) give it.
    pub(crate) fn start(
        &mut self,
        doc: &mut Document,
        document: &Url,
        id: NodeId,
        csp: &Csp,
        inserted: Option<lode_js::dom::Inserted>,
    ) -> Result<bool, ()> {
        if self.started >= self.limits.fetches {
            self.refusal = Some(format!(
                "script not loaded: a page may fetch at most {} classic scripts",
                self.limits.fetches
            ));
            return Err(());
        }
        let (mut request, req) = self.request(doc, document, id, csp).ok_or(())?;
        request.inserted = crate::script::trusts(inserted) && csp.passes_trust_on();
        let el = doc.element(id).ok_or(())?;
        let asynchronous = inserted.is_some() || el.attr("async").is_some();
        let ordered = inserted.is_some_and(|by| !by.force_async) && el.attr("async").is_none();
        let defer = el.attr("defer").is_some();
        request.soon = asynchronous || defer;
        let local = is_local(&req.url);
        self.started += 1;
        doc.pin(id);
        if ordered {
            self.ordered.push_back(id);
        }
        if local {
            // A `blob:` script resolves now, on this thread (the store is the document's), and a
            // `data:` script as well; it then waits, runs and orders like a fetched one.
            let outcome = request.local(&req.url, self.blobs.as_ref());
            self.waiting.insert(
                id,
                Pending {
                    token: CancelToken::new(),
                    deadline: Instant::now() + TIMEOUT,
                    asynchronous,
                    outcome: None,
                },
            );
            self.received((Ticket::Element(id), outcome));
            if asynchronous {
                self.hub.wake();
            }
        } else if !self.take_early(id, &request, &req, asynchronous) {
            // Before its fetch starts: `submit` asks.
            if !asynchronous && defer {
                self.deferred.push_back(id);
            }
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
                return Ok(true);
            }
            if self.deferred.back() != Some(&id) {
                self.deferred.push_back(id);
            }
        }
        Ok(false)
    }

    /// Whether what is fetched ahead stays in the fetcher's cache.
    pub(crate) fn keeps_responses(&self) -> bool {
        self.fetcher.keeps_responses()
    }

    /// What the script element `id` asks for.
    fn request(
        &self,
        doc: &Document,
        document: &Url,
        id: NodeId,
        csp: &Csp,
    ) -> Option<(Request, FetchRequest)> {
        if !speaks_at(&self.origin, document) {
            return None;
        }
        let el = doc.element(id)?;
        let src = el.attr("src")?.trim();
        let data = src
            .get(..5)
            .is_some_and(|s| s.eq_ignore_ascii_case("data:"));
        let most = if data {
            MAX_DATA_URL_BYTES
        } else {
            lode_js::dom::navigation::MAX_URL_BYTES
        };
        if src.is_empty() || src.len() > most {
            return None;
        }
        let mut url = document_base(doc, document).join(src).ok()?;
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
            hashes: script_integrity::parse(el.attr("integrity").unwrap_or(""))?,
            inserted: false,
            mode: req.mode,
            module: None,
            encoding: el
                .attr("charset")
                .and_then(Encoding::from_label)
                .unwrap_or(self.encoding),
            max_bytes: self.limits.source_bytes,
            soon: el.attr("async").is_some() || el.attr("defer").is_some(),
            preparation: Preparation::new(
                None,
                lode_js::Limits {
                    max_source_bytes: self.limits.source_bytes,
                    ..lode_js::Limits::default()
                },
                &self.partition,
            ),
        };
        Some((request, req))
    }

    /// Requests `scripts` (elements of `doc`, a scan of the page's source) before the parser
    /// meets them, each under the policy that applies at its place. An element takes such a
    /// request over when its own is the same in every part, the policy included.
    pub(crate) fn preload(
        &mut self,
        doc: &Document,
        document: &Url,
        scripts: &[(NodeId, Arc<Csp>)],
    ) {
        for (id, csp) in scripts {
            if self.early.len() >= MAX_EARLY {
                break;
            }
            let Some((mut request, req)) = self.request(doc, document, *id, csp) else {
                continue;
            };
            if !matches!(req.url.scheme(), "http" | "https")
                || (self.early.iter()).any(|e| e.req == req && e.request.same(&request))
            {
                continue;
            }
            // What the policy refuses is reported when an element asks for it.
            request.reports = Default::default();
            self.early.push(Early {
                request,
                req,
                token: CancelToken::new(),
                state: EarlyState::Queued,
            });
        }
        self.fill();
    }

    /// Takes in the early requests that have arrived, which starts the next.
    pub(crate) fn receive_early(&mut self) {
        while let Ok(done) = self.rx.try_recv() {
            self.received(done);
        }
    }

    /// Submits the early requests that have a place. Returns at the first the pool refuses.
    fn fill_early(&mut self) {
        let mut running = self.waiting.len()
            + (self.early.iter())
                .filter(|e| matches!(e.state, EarlyState::Running))
                .count();
        // The sources that wait for their element, at most what a page may run in all.
        let held: usize = (self.early.iter())
            .map(|e| match &e.state {
                EarlyState::Done(outcome) => match &**outcome {
                    Outcome::Loaded { source, .. } => source.len(),
                    _ => 0,
                },
                _ => 0,
            })
            .sum();
        if held >= self.limits.script_bytes {
            return;
        }
        // Those that the parser waits for come first.
        let (mut order, soon): (Vec<usize>, Vec<usize>) = (0..self.early.len())
            .filter(|&i| matches!(self.early[i].state, EarlyState::Queued))
            .partition(|&i| !self.early[i].request.soon);
        order.extend(soon);
        for i in order {
            let early = &self.early[i];
            if running >= MAX_PENDING {
                return;
            }
            let place = early.request.place(&early.req);
            let job = self.job(
                Ticket::Early(i),
                early.request.clone(),
                early.req.clone(),
                early.token.clone(),
                true,
            );
            match self.pool.try_submit(place, job) {
                Ok(()) => {
                    self.early[i].state = EarlyState::Running;
                    running += 1;
                }
                Err(SubmitError::Busy) => {
                    self.retry_at = Some(Instant::now() + POOL_RETRY_DELAY);
                    return;
                }
                Err(_) => return self.early.clear(),
            }
        }
    }

    /// Gives the element `id` the early request that is the same as its own, if there is one
    /// that was started.
    fn take_early(
        &mut self,
        id: NodeId,
        request: &Request,
        req: &FetchRequest,
        asynchronous: bool,
    ) -> bool {
        self.receive_early();
        let Some(index) = self.early.iter().position(|e| {
            !matches!(e.state, EarlyState::Taken(_)) && e.req == *req && e.request.same(request)
        }) else {
            return false;
        };
        let early = &mut self.early[index];
        let old = std::mem::replace(&mut early.state, EarlyState::Taken(None));
        let outcome = match old {
            EarlyState::Running => None,
            EarlyState::Queued | EarlyState::Taken(_) => return false,
            EarlyState::Done(outcome) => Some(*outcome),
        };
        early.state = EarlyState::Taken(Some(id));
        self.waiting.insert(
            id,
            Pending {
                token: early.token.clone(),
                deadline: Instant::now() + TIMEOUT,
                asynchronous,
                outcome: None,
            },
        );
        if let Some(outcome) = outcome {
            self.received((Ticket::Early(index), outcome));
            if asynchronous {
                self.hub.wake();
            }
        }
        self.fill_early();
        true
    }

    /// Gives up the early requests that no element has taken.
    pub(crate) fn end_preload(&mut self) {
        for e in &mut self.early {
            if !matches!(e.state, EarlyState::Taken(_)) {
                e.token.cancel();
                e.state = EarlyState::Taken(None);
            }
        }
    }

    fn job(
        &self,
        ticket: Ticket,
        request: Request,
        req: FetchRequest,
        cancel: CancelToken,
        wake: bool,
    ) -> Box<dyn FnOnce() + Send> {
        let (tx, hub) = (self.tx.clone(), self.hub.clone());
        Box::new(move || {
            let outcome = catch_unwind(AssertUnwindSafe(|| request.fetch(req, &cancel)))
                .unwrap_or(Outcome::Failed);
            if !cancel.is_cancelled() && tx.send((ticket, outcome)).is_ok() && wake {
                hub.wake();
            }
        })
    }

    /// Fetches `queued` on the pool and waits on it. A busy pool gives it back; a pool that
    /// cannot run anything fails it like a fetch that failed.
    fn submit(&mut self, queued: Box<Queued>) -> Result<(), Box<Queued>> {
        let token = CancelToken::new();
        let (id, asynchronous) = (queued.id, queued.asynchronous);
        let job = self.job(
            Ticket::Element(id),
            queued.request.clone(),
            queued.req.clone(),
            token.clone(),
            asynchronous || self.wakes || self.deferred.contains(&id),
        );
        let submitted = (self.pool).try_submit(queued.request.place(&queued.req), job);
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
                return;
            }
        }
        self.fill_early();
    }

    fn received(&mut self, (ticket, outcome): (Ticket, Outcome)) {
        let id = match ticket {
            Ticket::Element(id) => id,
            Ticket::Early(i) => {
                let Some(early) = self.early.get_mut(i) else {
                    return;
                };
                match early.state {
                    EarlyState::Taken(Some(id)) => {
                        if let Outcome::Blocked(url) = &outcome {
                            // The report that the early request did not make.
                            early.request.reports = self.reports.clone();
                            early.request.allowed(url, *url != early.req.url);
                        }
                        id
                    }
                    EarlyState::Taken(None) => return,
                    _ => {
                        early.state = EarlyState::Done(Box::new(outcome));
                        self.fill_early();
                        return;
                    }
                }
            }
        };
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
    pub(crate) fn wait(&mut self, id: NodeId) -> Completion {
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

    /// [`Loader::deferred`] without waiting: pending while the script is not there. When it
    /// arrives, the embedder is woken.
    pub(crate) fn poll_deferred(&mut self) -> Poll<Option<Completion>> {
        let Some(&id) = self.deferred.front() else {
            return Poll::Ready(None);
        };
        self.poll(id).map(|done| {
            self.deferred.pop_front();
            Some(done.unwrap_or((id, Outcome::Failed)))
        })
    }

    /// The script `id`, whose turn has come, if it is there. `None` when it was given up.
    pub(crate) fn poll(&mut self, id: NodeId) -> Poll<Option<Completion>> {
        while let Ok(done) = self.rx.try_recv() {
            self.received(done);
        }
        // The places may be held by async scripts.
        if let Some(i) = self.queued.iter().position(|q| q.id == id)
            && let Some(queued) = self.queued.remove(i)
            && let Err(queued) = self.submit(queued)
        {
            self.queued.push_front(queued);
            self.retry_at = Some(Instant::now() + POOL_RETRY_DELAY);
            return Poll::Pending;
        }
        let Some(pending) = self.waiting.get(&id) else {
            return Poll::Ready(None);
        };
        if pending.outcome.is_none() && Instant::now() < pending.deadline {
            return Poll::Pending;
        }
        Poll::Ready(Some(self.take(id)))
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

    /// Whether the script `id` is still to come.
    pub(crate) fn loads(&self, id: NodeId) -> bool {
        self.waiting.contains_key(&id) || self.queued.iter().any(|q| q.id == id)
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
        self.end_preload();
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
        self.end_preload();
    }
}
