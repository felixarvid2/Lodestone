//! Scripts of a page (decision D16 in `docs/DECISIONS.md`): off unless
//! [`EngineConfig::scripting`](crate::EngineConfig::scripting) is set.
//!
//! # What runs, and when
//!
//! A page with scripting on is parsed with the scripting flag set and a **script hook**
//! ([`lode_html::parse_document_with_script_and_preload_hook`]): the parser calls it right after it finished a
//! parser-inserted HTML `script` element, before the markup after it exists, so a script sees
//! exactly the tree up to its own end tag. The hook classifies each script ([`classify`]),
//! applies CSP and hands external sources to the bounded classic script loader.
//! It also forwards module preload links to the module loader, without running their sources.
//!
//! | Element | What happens |
//! |---|---|
//! | no `type` (or empty), a JavaScript MIME type, or no `type` and no or a JavaScript `language` | runs (inline) |
//! | the same with a `src` attribute | fetched on HTTP(S) pages with a transport, blocking unless `async` or `defer` |
//! | `type=module` | a module graph (the `script_modules` module): deferred unless `async` |
//! | `type=importmap` (inline) | merge new rules into the page's import map |
//! | `nomodule` on a classic script, any other type (a data block) | not run, silently |
//!
//! XHTML
//! documents, SVG `script` elements and scripts inside `template` contents are never run. An
//! `<iframe>` document runs its scripts in a context of its own, see the `frame_script` module.
//!
//! # The document lease
//!
//! A [`Page`](crate::Page) owns its [`Document`] by value. The script context sees a
//! `Rc<RefCell<Document>>` that holds an **empty** document except while a script runs: the host
//! swaps the real document into the cell for the duration of the run ([`Lease`], O(1)) and a
//! guard swaps it back when it drops, also when the run panics or returns early. A wrapper used
//! outside a run sees the empty document, so it throws (its node is "stale") and can never touch
//! the page's tree. Everything that unpins wrappers (the event loop's sweep after each task,
//! [`JsContext::collect_garbage`](lode_js::JsContext::collect_garbage)) therefore runs inside a
//! lease.
//!
//! # Limits
//!
//! Per script the limits of [`lode_js::Limits`] apply (source size, nesting, loop iterations,
//! recursion, value stack, 1 s deadline). Per page: [`MAX_SCRIPTS_PER_PAGE`] scripts,
//! [`MAX_SCRIPT_BYTES_PER_PAGE`] bytes of source, [`MAX_PAGE_SCRIPT_TIME`] of script time,
//! [`MAX_CONSOLE_EVENTS`] console events, and [`MAX_MESSAGE_BYTES`] per console message or
//! script error. A script that hits the loop-iteration limit or the deadline, or overflows a
//! microtask cap, ends scripting for the page ("a runaway"): every later script is skipped and
//! the page still renders. A thrown error, a syntax error, a source over the size limit and a
//! recursion or stack limit are ordinary [`ViewEvent::ScriptError`]s and the next script runs.
//!
//! # Timers and frames
//!
//! After the parse the page's [`EventLoop`] is driven by `View::pump` (see the
//! `script_loop` module): timers, `queueMicrotask`,
//! `requestAnimationFrame`, `performance.now()` and unhandled promise rejections.
//!
//! # Events
//!
//! The view dispatches trusted DOM events (clicks, keys, focus, `submit`, `reset`,
//! `DOMContentLoaded`, `load`) through [`ScriptHost::dispatch`]; see the `dom_events` module for
//! which input produces which event. A page whose scripts never ran still gets a context when its
//! markup has `on*` handler attributes, so that `<button onclick="...">` works. Listener
//! exceptions are `ScriptError`s, a handler blocked by the CSP is the page's one `ResourceBlocked`
//! for scripts. Like timers, dispatch is not counted against the parse-time budget; each listener
//! runs under the context's deadline.

use std::cell::{Cell, RefCell};
use std::collections::VecDeque;
use std::rc::Rc;
use std::task::Poll;
use std::time::{Duration, Instant};

use lode_dom::{Document, NodeData, NodeId, NodeMap};
use lode_html::ScriptStart;
use lode_js::console::{MAX_MESSAGE_BYTES, truncate_message};
use lode_js::dom::{HostEvent, HostTarget, Inserted, ScriptSource, script_source};
use lode_js::{
    ConsoleLevel, EventLoop, JsError, LayoutHost, LayoutSlot, LimitKind, Limits, Loop, LoopLimits,
    QueueError, TaskReport,
};
use lode_net::Csp;

use crate::script_parse::{Paused, Pausing, Turn};
use crate::{
    ViewEvent,
    script_loader::{Completion, Loader, Outcome},
    script_modules::{Modules, Settled},
};

/// Scripts run per page; later ones are not run.
pub(crate) const MAX_SCRIPTS_PER_PAGE: usize = 1000;
/// Bytes of script source run per page (the sum over its scripts); a script that would go over is
/// not run.
pub(crate) const MAX_SCRIPT_BYTES_PER_PAGE: usize = 4 << 20;
/// Wall-clock time the scripts of one page may use together while the page loads; once it is
/// used up, scripting is off for the page.
pub(crate) const MAX_PAGE_SCRIPT_TIME: Duration = Duration::from_secs(5);
/// External classic scripts a page may start fetching.
pub(crate) const MAX_SCRIPT_FETCHES: usize = 64;
/// The bounds on one page's scripts, set per engine with [`crate::EngineConfig::script_limits`].
///
/// The defaults suit script running in the embedder's process. A host that runs pages in a
/// renderer process it can stop may allow more ([`ScriptLimits::renderer`]): real sites written
/// for faster engines can need several seconds in one task under Boa, and ship bundles over
/// 1 MiB.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ScriptLimits {
    /// Wall-clock time one script, task or callback may run; past it, scripting is off for the
    /// page. Default 1 s.
    pub task_deadline: Duration,
    /// Wall-clock time the scripts of one page may use together while the page loads; once it is
    /// used up, scripting is off for the page. Default [`MAX_PAGE_SCRIPT_TIME`].
    pub load_time: Duration,
    /// Scripts run per page; later ones are not run. Default [`MAX_SCRIPTS_PER_PAGE`].
    pub scripts: usize,
    /// Bytes of script source run per page, classic and module; a script that would go over is
    /// not run. Default [`MAX_SCRIPT_BYTES_PER_PAGE`].
    pub script_bytes: usize,
    /// Bytes of one classic or module script's body (and of an inline script); a larger one is
    /// not run and fires `error`. Default `lode_js::Limits::max_source_bytes` (1 MiB). Worker
    /// sources keep the engine's default cap.
    pub source_bytes: usize,
    /// External classic scripts a page may start fetching; later ones fire `error`. At most 16
    /// are pending at once whatever this is. Default 64.
    pub fetches: usize,
    /// How long the parser-blocking and deferred scripts of one page may keep it waiting for the
    /// network, all together; classic and module scripts each have their own. Once it is used
    /// up, those that have not arrived fire `error`. Default 10 s. The deferred scripts of a page
    /// that is shown before them ([`View::set_subresource_mode`](crate::View::set_subresource_mode))
    /// keep nothing waiting: each has only the time limit of its own fetch.
    pub fetch_wait: Duration,
}

impl ScriptLimits {
    /// The bounds for a sandboxed renderer process that the browser can stop (D12): 10 s
    /// per task, 30 s of script time per load, 1024 classic script fetches, 16 MiB per script and
    /// 24 MiB per page, and 20 s of waiting for them, which is when the browser process stops
    /// serving a command's requests. Measured on the live corpus (docs/M6_EXIT_TEST.md): the default 1 s and
    /// 5 s stop scripting on 9 of 50 sites, 7 of which finish within these; Dropbox's sign-in
    /// page is one script of 6.9 MB and Discord's one of 13.6 MB plus some 600 small ones. In a
    /// release build of Boa 0.22 these two take 2.8 s and 450 MB, and 5.8 s and 900 MB, to
    /// parse and start. Elgiganten's front page renders all its products in one task, 7 s with the
    /// present engine: past the limit a page has no scripts at all, which is worse than a slow one,
    /// and the browser's own window goes on answering meanwhile. Denser code takes more (650 MB for 4 MiB), so a page at the total can
    /// reach the renderer's 2 GiB of address space: that ends the renderer, not the browser.
    pub fn renderer() -> Self {
        ScriptLimits {
            task_deadline: Duration::from_secs(10),
            load_time: Duration::from_secs(30),
            scripts: MAX_SCRIPTS_PER_PAGE,
            script_bytes: 24 << 20,
            source_bytes: 16 << 20,
            fetches: 1024,
            fetch_wait: Duration::from_secs(20),
        }
    }
}

impl Default for ScriptLimits {
    fn default() -> Self {
        ScriptLimits {
            task_deadline: Limits::default().deadline.unwrap_or(Duration::from_secs(1)),
            load_time: MAX_PAGE_SCRIPT_TIME,
            scripts: MAX_SCRIPTS_PER_PAGE,
            script_bytes: MAX_SCRIPT_BYTES_PER_PAGE,
            source_bytes: Limits::default().max_source_bytes,
            fetches: MAX_SCRIPT_FETCHES,
            fetch_wait: crate::script_loader::TIMEOUT,
        }
    }
}

/// `Console` events per page, not counting the one final warning that says the rest is dropped.
pub(crate) const MAX_CONSOLE_EVENTS: usize = 1000;

/// Errors per page that tasks after the parse (timers, animation frames, unhandled rejections)
/// may report; one more message says the rest is dropped.
pub(crate) const MAX_TASK_ERRORS: usize = 1000;

/// What the host reports to the view: a view event, or that a script was blocked by the CSP (the
/// view turns that into a `ResourceBlocked` event once it knows the navigation).
#[derive(Debug, PartialEq)]
pub(crate) enum ScriptEvent {
    View(ViewEvent),
    InlineBlocked,
    ExternalBlocked(lode_net::Url),
}

/// The events of a page and the counters that bound them. Shared with the `console` callback.
#[derive(Default)]
pub(crate) struct Out {
    pub(crate) events: RefCell<Vec<ScriptEvent>>,
    console: Cell<usize>,
    console_dropped: Cell<bool>,
    /// Errors reported by tasks that run after the page was built (timers, frames, rejections).
    task_errors: Cell<usize>,
}

impl Out {
    fn console(&self, level: ConsoleLevel, mut message: String) {
        let n = self.console.get();
        if n >= MAX_CONSOLE_EVENTS {
            if !self.console_dropped.replace(true) {
                self.push(ViewEvent::Console {
                    level: ConsoleLevel::Warn,
                    message: "further console messages are dropped".into(),
                });
            }
            return;
        }
        self.console.set(n + 1);
        truncate_message(&mut message, MAX_MESSAGE_BYTES);
        self.push(ViewEvent::Console { level, message });
    }

    /// An error of a task that ran after the parse, capped: a timer can fail every few
    /// milliseconds for as long as the page lives.
    pub(crate) fn task_error(&self, message: String) {
        let n = self.task_errors.get();
        if n > MAX_TASK_ERRORS {
            return;
        }
        self.task_errors.set(n + 1);
        if n == MAX_TASK_ERRORS {
            self.error("further script errors are dropped".into());
        } else {
            self.error(message);
        }
    }

    fn error(&self, mut message: String) {
        truncate_message(&mut message, MAX_MESSAGE_BYTES);
        self.push(ViewEvent::ScriptError { message });
    }

    fn push(&self, event: ViewEvent) {
        self.events.borrow_mut().push(ScriptEvent::View(event));
    }
}

/// A worker needs pump turns but is never a load blocker.
#[derive(Clone, Copy)]
pub(crate) enum Pending {
    Load,
    Pump,
}

/// The document of a [`Lease`]d run: the real document is in the cell while the guard lives.
pub(crate) struct Lease<'a> {
    cell: &'a RefCell<Document>,
    doc: &'a mut Document,
}

impl<'a> Lease<'a> {
    /// Swaps `doc` into `cell` (the cell's empty document comes out into `doc`).
    pub(crate) fn new(cell: &'a RefCell<Document>, doc: &'a mut Document) -> Self {
        std::mem::swap(&mut *cell.borrow_mut(), doc);
        Lease { cell, doc }
    }
}

impl Drop for Lease<'_> {
    fn drop(&mut self) {
        std::mem::swap(&mut *self.cell.borrow_mut(), self.doc);
    }
}

/// The script state of one page.
pub(crate) struct ScriptHost {
    /// Parsing has finished (`finish`): fetch policy snapshots carry the document's referrer
    /// policy from then on.
    parse_finished: bool,
    /// The page is shown before its deferred scripts ran: they and `DOMContentLoaded` are for
    /// [`ScriptHost::finish_ready`].
    pub(crate) finishing: bool,
    /// See the `script_parse` module.
    pub(crate) pausing: Pausing,
    pub(crate) paused: Option<Box<Paused>>,
    /// The script that the parser stops at.
    pub(crate) awaited: Option<NodeId>,
    /// The parse errors after a pause, once the parse is over.
    pub(crate) late_errors: Option<usize>,
    pub(crate) reports: crate::csp::Reports,
    pub(crate) document_status: u16,
    /// The fetch of the document, until the context is made.
    pub(crate) document_timing: Option<lode_js::dom::ResourceTiming>,
    pub(crate) hidden: bool,
    max_touch: u8,
    pub(crate) online: bool,
    pub(crate) modified: Option<i64>,
    pub(crate) document_referrer: Option<lode_net::Url>,
    pub(crate) window_name: String,
    ready: lode_js::dom::ReadyState,
    pub(crate) charset: &'static str,
    viewport: lode_css::Viewport,
    pub(crate) environment: lode_css::Environment,
    pub(crate) loader: Option<Loader>,
    /// Module graphs and the import map; absent only in unit tests without a page.
    pub(crate) modules: Option<Modules>,
    /// Resource Timing records of the page's image, sheet and font loaders, recorded by the
    /// next tick once the page clock has started (see `script_loop`).
    pub(crate) pending_timings: Vec<lode_js::dom::ResourceTiming>,
    /// Deferred scripts in document order: classic `defer` scripts (`false`) and parser-inserted
    /// module scripts without `async` (`true`). They run when the parse is over.
    deferred: VecDeque<(NodeId, bool)>,
    pub(crate) navigation: Option<crate::script_navigation::ScriptNavigation>,
    pub(crate) storage: Option<Rc<crate::storage::PageStorage>>,
    /// The other windows of the view (see the `windows` module).
    pub(crate) windows: Option<Rc<dyn lode_js::dom::windows::WindowsHost>>,
    /// What the context shares with those of the page's other documents of its origin.
    pub(crate) agent: Option<lode_js::Agent>,
    pub(crate) fetch: Option<Rc<crate::script_fetch::ScriptFetch>>,
    /// Created when the first script runs: a page without scripts pays nothing.
    pub(crate) el: Option<EventLoop>,
    pub(crate) fonts: lode_js::dom::fonts::Registry,
    /// The cell the context's wrappers see; empty between runs (see the module documentation).
    pub(crate) cell: Rc<RefCell<Document>>,
    pub(crate) out: Rc<Out>,
    pub(crate) modals: bool,
    pub(crate) fullscreen: bool,
    pub(crate) painted: [bool; 2],
    /// The clock and the frame pacing of the loop, see `script_loop`.
    pub(crate) timing: crate::script_loop::Timing,
    /// The page lease for geometry and computed style (see the `cssom` module): empty between
    /// runs; during the parse it holds the partial document's layout host.
    layout: LayoutSlot,
    /// The style sheets while the page parses: a script waits for those before it.
    pub(crate) parse_sheets: Option<Rc<RefCell<crate::preload::ParseSheets>>>,
    pub(crate) initial_scroll: Rc<RefCell<crate::cssom::ScrollState>>,
    pub(crate) reported_scroll: crate::cssom::ScrollState,
    /// Where everything was when the layout observers last looked.
    pub(crate) observed_place: Option<crate::transitions::Place>,
    /// The `Content-Security-Policy` header policies; `<meta>` ones are added per script.
    header_csp: Csp,
    /// The text and `src` of each parser-inserted `<script>` as the parser finished it (the
    /// spec's script text slot), until it is prepared: a script that changed since needs a
    /// trusted source under Trusted Types (`ScriptHost::trusted_parsed`).
    /// With it, where the parser saw the script's text start in the document's source.
    parsed_sources: NodeMap<(ScriptSource, Option<ScriptStart>)>,
    /// The parser of the document while it waits for a script.
    lent: Option<Rc<RefCell<lode_html::Parser>>>,
    /// See [`ScriptHost::next_step`].
    pub(crate) written: Option<lode_js::dom::ParsedScript>,
    /// The parser waits for the script it finished.
    parser_waits: bool,
    pub(crate) observed_csp: Csp,
    /// Changes whenever `observed_csp` does (see `csp::InForce`).
    pub(crate) observed_version: u64,
    gate: Rc<Gate>,
    spent: Duration,
    /// Scripting ended for this page (a runaway, the time budget, or a failed setup).
    pub(crate) disabled: bool,
    blocked_reported: bool,
    limit_noted: bool,
    /// This page's bounds (see [`ScriptLimits`]).
    pub(crate) limits: ScriptLimits,
    /// Whether the page's CSP lets event handler content attributes compile (set when the parse
    /// is over, when the whole document is known).
    inline_ok: bool,
    /// `load` was dispatched.
    pub(crate) load_fired: bool,
}

impl std::fmt::Debug for ScriptHost {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ScriptHost")
            .field("started", &self.el.is_some())
            .field("scripts", &self.gate.ran.get().0)
            .field("disabled", &self.disabled)
            .finish_non_exhaustive()
    }
}

/// How a `script` element is treated.
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum Kind {
    /// A classic script with this source.
    Inline(String),
    /// A classic script with a `src` attribute.
    External,
    /// A module script: its inline source, or `None` with a `src` attribute.
    Module(Option<String>),
    /// An import map: its inline text, or `None` with a `src` attribute (not supported).
    ImportMap(Option<String>),
    /// Not run: a classic script with `nomodule`, `speculationrules` or a data block.
    Skip,
}

/// `JavaScript MIME type essence match` (WHATWG MIME Sniffing): the essences below, ASCII
/// case-insensitively and with nothing else (no parameters).
pub(crate) fn is_javascript_type(s: &str) -> bool {
    const ESSENCES: [&str; 16] = [
        "application/ecmascript",
        "application/javascript",
        "application/x-ecmascript",
        "application/x-javascript",
        "text/ecmascript",
        "text/javascript",
        "text/javascript1.0",
        "text/javascript1.1",
        "text/javascript1.2",
        "text/javascript1.3",
        "text/javascript1.4",
        "text/javascript1.5",
        "text/jscript",
        "text/livescript",
        "text/x-ecmascript",
        "text/x-javascript",
    ];
    ESSENCES.iter().any(|e| s.eq_ignore_ascii_case(e))
}

/// Whether the script that brought this one in passes on what `'strict-dynamic'` trusts it with.
pub(crate) fn trusts(inserted: Option<Inserted>) -> bool {
    inserted.is_some_and(|by| !by.written)
}

/// "Prepare the script element", the part that decides the kind: the type string from `type` and
/// `language` (a `type` that is empty counts as absent; `language` only matters without `type`),
/// then `src`. ASCII whitespace around `type` is stripped.
pub(crate) fn classify(doc: &Document, script: NodeId) -> Kind {
    let Some(el) = doc.element(script) else {
        return Kind::Skip;
    };
    let ws = |c: char| matches!(c, ' ' | '\t' | '\n' | '\x0c' | '\r');
    let ty = el.attr("type").map(|t| t.trim_matches(ws));
    let language = el.attr("language");
    let type_string = match (ty, language) {
        (Some(t), _) if !t.is_empty() => t.to_string(),
        (Some(_), _) | (None, None | Some("")) => "text/javascript".to_string(),
        (None, Some(l)) => format!("text/{l}"),
    };
    let text = || {
        let mut source = String::new();
        for c in doc.children(script) {
            if let NodeData::Text(t) = doc.data(c) {
                source.push_str(t);
            }
        }
        source
    };
    let src = el.attr("src").is_some();
    if type_string.eq_ignore_ascii_case("module") {
        return Kind::Module((!src).then(text));
    }
    if type_string.eq_ignore_ascii_case("importmap") {
        return Kind::ImportMap((!src).then(text));
    }
    // `speculationrules` and every data block: not run. A browser with modules skips classic
    // scripts marked `nomodule`.
    if !is_javascript_type(&type_string) || el.attr("nomodule").is_some() {
        return Kind::Skip;
    }
    if src {
        return Kind::External;
    }
    Kind::Inline(text())
}

/// What the gate of inserted scripts (see [`ScriptHost::inline_gate`]) shares with the host.
#[derive(Default)]
struct Gate {
    /// How many scripts ran, and their bytes.
    ran: Cell<(usize, usize)>,
    /// The host's `observed_csp`, and what the gate observed since.
    csp: RefCell<Csp>,
    /// The gate observed something that the host has not.
    stricter: Cell<bool>,
}

/// Counts a script of `bytes` among those that `ran`, unless the page has had all it can.
fn count_script(ran: &Cell<(usize, usize)>, limits: &ScriptLimits, bytes: usize) -> bool {
    let (scripts, total) = ran.get();
    let total = total.saturating_add(bytes);
    let fits = scripts < limits.scripts && total <= limits.script_bytes;
    if fits {
        ran.set((scripts + 1, total));
    }
    fits
}

/// Whether `id` is a classic script with a `src`, which runs when it has arrived.
pub(crate) fn is_external_classic(doc: &Document, id: NodeId) -> bool {
    classify(doc, id) == Kind::External
}

/// Whether `n` is an element with one of the attributes `names`.
fn has_attr(doc: &Document, n: NodeId, names: &[&str]) -> bool {
    doc.element(n).is_some_and(|e| {
        e.attrs
            .iter()
            .any(|a| a.is_plain() && names.iter().any(|h| a.name.eq_ignore_ascii_case(h)))
    })
}

/// Whether any element of `doc` has an event handler content attribute (`onclick`, ...).
fn has_handler_attribute(doc: &Document) -> bool {
    doc.descendants(doc.root()).any(|n| {
        doc.element(n).is_some_and(|e| {
            e.attrs
                .iter()
                .any(|a| lode_js::dom::is_handler_attribute(&a.name))
        })
    })
}

impl ScriptHost {
    /// Gives the blank frames of the document, the one of the window `own`, what its scripts
    /// wrote into them. Returns whether a frame has something new to load.
    pub(crate) fn write_frames(
        &self,
        own: lode_js::dom::windows::WindowId,
        tree: &crate::windows::Tree,
    ) -> bool {
        let Some(el) = &self.el else {
            return false;
        };
        let mut changed = false;
        for w in el.js().written_frames() {
            changed |= (tree.borrow_mut()).write(own, w.iframe, w.html, w.opened);
        }
        changed
    }

    pub(crate) fn new(header_csp: Csp) -> Self {
        ScriptHost {
            reports: Default::default(),
            document_status: 0,
            document_timing: None,
            ready: lode_js::dom::ReadyState::Loading,
            charset: "UTF-8",
            viewport: lode_css::Viewport::default(),
            environment: Default::default(),
            hidden: false,
            max_touch: 0,
            online: true,
            modified: None,
            document_referrer: None,
            window_name: String::new(),
            el: None,
            fonts: lode_js::dom::fonts::Registry::new(
                crate::fonts::MAX_DECLARED_FACES,
                lode_net::limits::MAX_FONT_BYTES,
                lode_net::limits::MAX_FONTS_TOTAL_BYTES,
            ),
            loader: None,
            modules: None,
            pending_timings: Vec::new(),
            deferred: VecDeque::new(),
            navigation: None,
            storage: None,
            windows: None,
            agent: None,
            fetch: None,
            parse_finished: false,
            finishing: false,
            pausing: Pausing::Never,
            paused: None,
            awaited: None,
            late_errors: None,
            cell: Rc::new(RefCell::new(Document::new())),
            out: Rc::new(Out::default()),
            modals: true,
            fullscreen: true,
            painted: [false; 2],
            timing: crate::script_loop::Timing::default(),
            parse_sheets: None,
            initial_scroll: Default::default(),
            reported_scroll: Default::default(),
            observed_place: None,
            layout: Rc::new(RefCell::new(None)),
            observed_csp: Csp::default(),
            observed_version: 0,
            header_csp,
            parsed_sources: Default::default(),
            lent: None,
            written: None,
            parser_waits: false,
            gate: Rc::default(),
            spent: Duration::ZERO,
            disabled: false,
            blocked_reported: false,
            limit_noted: false,
            limits: ScriptLimits::default(),
            inline_ok: true,
            load_fired: false,
        }
    }

    /// The page lease slot of this host (see the `cssom` module); filled for a run, empty
    /// otherwise.
    pub(crate) fn layout_slot(&self) -> LayoutSlot {
        self.layout.clone()
    }

    /// Installs the layout host scripts that run while the page parses get; [`ScriptHost::finish`]
    /// removes it.
    pub(crate) fn set_parse_layout(&mut self, host: Box<dyn LayoutHost>) {
        *self.layout.borrow_mut() = Some(host);
    }

    /// Runs `source` as a script of the loaded page (a console or automation evaluation) with
    /// `doc` leased; false when scripting ended for the page. The caller fills the layout slot
    /// first ([`crate::View::run_in_page`]).
    pub(crate) fn run_page_script(&mut self, doc: &mut Document, source: &str) -> bool {
        if self.disabled {
            return false;
        }
        self.run(doc, source, false, None, None, None);
        true
    }

    /// Same lease, script budget, CSP and checkpoint as run_page_script.
    /// Capture only a string completion, without a page-visible console channel.
    pub(crate) fn page_script_string(
        &mut self,
        doc: &mut Document,
        source: &str,
    ) -> Option<String> {
        if self.disabled {
            return None;
        }
        let filename = self.url();
        let mut output = None;
        self.run_task(
            doc,
            false,
            filename.as_ref().map_or("", |u| u.as_str()),
            |el| {
                let report = el.run_script_now(source)?;
                if let Ok(lode_js::Value::String(s)) = &report.result {
                    output = Some(s.clone());
                }
                Ok(report)
            },
        );
        output
    }

    /// Takes the events queued since the last call.
    pub(crate) fn take_events(&self) -> Vec<ScriptEvent> {
        std::mem::take(&mut *self.out.events.borrow_mut())
    }

    /// The parser finished a script element or inserted a module preload link.
    pub(crate) fn script_ended(
        &mut self,
        doc: &mut Document,
        script: NodeId,
        start: Option<ScriptStart>,
    ) {
        // Before any other script can run (an async one, below): what the parser made.
        self.note_parsed(doc, script, start);
        self.run_async(doc, Duration::from_millis(4));
        self.at_insertion_point(doc, |host, doc| host.prepare(doc, script, None));
    }

    /// The script that the parser stopped at is there.
    pub(crate) fn script_arrived(&mut self, doc: &mut Document, done: Completion) {
        self.at_insertion_point(doc, |host, doc| host.completed(doc, done));
    }

    /// Runs what the parser waits for. Only the parser's own script has an insertion point to
    /// write at.
    fn at_insertion_point(
        &mut self,
        doc: &mut Document,
        run: impl FnOnce(&mut Self, &mut Document),
    ) {
        self.parser_waits = true;
        if let (Some(el), Some(parser)) = (self.el.as_mut(), &self.lent) {
            el.js_mut().open_insertion_point(parser.clone());
        }
        run(self, doc);
        self.parser_waits = false;
        self.written = self
            .el
            .as_mut()
            .and_then(|el| el.js_mut().close_insertion_point());
        self.schedule_inserted(doc);
    }

    /// Does `run`, for a script that `parser` stopped at: what the script writes is parsed.
    pub(crate) fn lend(
        &mut self,
        parser: &Rc<RefCell<lode_html::Parser>>,
        doc: &mut Document,
        run: impl FnOnce(&mut Self, &mut Document),
    ) {
        self.lent = Some(parser.clone());
        self.guarded(doc, run);
        self.lent = None;
        // Also after a panic.
        parser.borrow_mut().end_all_writing();
    }

    /// Where the parser is after a script: at one that it wrote, or as far as the parser gets.
    pub(crate) fn next_step(
        &mut self,
        parser: &Rc<RefCell<lode_html::Parser>>,
        doc: &mut Document,
    ) -> lode_html::Step {
        match self.written.take() {
            Some(script) => {
                if doc.is_element(script.id, "script") {
                    self.parsed_sources
                        .insert(script.id, (script.source, script.start));
                }
                lode_html::Step::Script(script.id, script.start)
            }
            None => parser.borrow_mut().run(doc),
        }
    }

    fn prepare(&mut self, doc: &mut Document, script: NodeId, inserted: Option<Inserted>) {
        // The parser prepares a script once: its snapshot goes whatever happens next.
        let parsed = match inserted {
            None => self.parsed_sources.remove(&script),
            Some(_) => None,
        };
        if self.disabled || !doc.contains(script) || doc.in_template_contents(script) {
            return;
        }
        let kind = if doc.is_element(script, "link") {
            let Some(el) = doc.element(script) else {
                return;
            };
            if !doc.ancestors(script).any(|p| p == doc.root())
                || !el.attr("rel").is_some_and(|s| {
                    s.split_ascii_whitespace()
                        .any(|t| t.eq_ignore_ascii_case("modulepreload"))
                })
                || el.attr("media").is_some_and(|s| {
                    !lode_css::MediaCondition::parse(s)
                        .matches_with_environment(self.viewport, &self.environment)
                })
                || el
                    .attr("type")
                    .is_some_and(|s| !s.is_empty() && !is_javascript_type(s.trim()))
            {
                return;
            }
            Kind::Module(None)
        } else {
            classify(doc, script)
        };
        if kind == Kind::Skip {
            return;
        }
        let policy = self.refresh_policy(doc);
        let (parsed, start) = parsed.map_or((None, None), |(s, at)| (Some(s), at));
        let Some(unchanged) = self.trusted_parsed(doc, script, parsed) else {
            return;
        };
        // Positions count from the document's source only for the text the parser saw there.
        let start = start.filter(|_| unchanged);
        let source = match kind {
            Kind::Inline(source) => source,
            Kind::Module(source) => {
                return self.prepare_module(doc, script, source, &policy, inserted, start);
            }
            Kind::ImportMap(text) => {
                return self.import_map(doc, script, text, &policy, trusts(inserted));
            }
            Kind::Skip => return,
            Kind::External => {
                let url = self.url();
                let (Some(loader), Some(url)) = (&mut self.loader, url) else {
                    self.out.console(
                        ConsoleLevel::Warn,
                        "external script needs a network document and a fetcher".into(),
                    );
                    self.script_event(doc, script, "error");
                    return;
                };
                let deferred = inserted.is_none()
                    && doc
                        .element(script)
                        .is_some_and(|e| e.attr("defer").is_some() && e.attr("async").is_none());
                let result = loader.start(doc, &url, script, &policy, inserted);
                self.log_refusal();
                match result {
                    Ok(true) => self.parser_needs(doc, script),
                    Ok(false) if deferred => self.deferred.push_back((script, false)),
                    Ok(false) => {}
                    Err(()) => self.script_event(doc, script, "error"),
                }
                return;
            }
        };
        if !self.inline_allowed(&policy, doc, script, trusts(inserted), &source) {
            return;
        }
        self.execute(doc, script, &source, false, None, start);
    }

    /// Says in the console why the loader did not load a script, if a bound was the reason.
    pub(crate) fn log_refusal(&mut self) {
        if let Some(message) = self.loader.as_mut().and_then(Loader::take_refusal) {
            self.out.console(ConsoleLevel::Warn, message);
        }
    }

    /// Which of the classic inline scripts that script inserts or writes run at once: those that
    /// [`ScriptHost::prepare`] would run. It gets the others at the end of the turn, and says
    /// what is wrong with them.
    fn inline_gate(&self) -> lode_js::dom::InlineGate {
        let (header, gate, limits) = (self.header_csp.clone(), self.gate.clone(), self.limits);
        let navigation = self.navigation.as_ref().map(|n| n.model.clone());
        Rc::new(move |doc, script, inserted| {
            let Kind::Inline(source) = classify(doc, script) else {
                return None;
            };
            let mut policy = crate::csp::csp_so_far(doc, &header);
            policy.retain_constraints(&gate.csp.borrow());
            if policy != *gate.csp.borrow() {
                gate.csp.replace(policy.clone());
                gate.stricter.set(true);
            }
            let nonce = doc.element(script).and_then(|el| el.attr("nonce"));
            if doc.in_template_contents(script)
                || !policy.trusted_types_sink_violations().is_empty()
                || crate::script_integrity::inline_refusal(&policy, nonce, inserted, &source)
                    .is_some()
            {
                return None;
            }
            let url = match &navigation {
                Some(model) => model.try_borrow().ok()?.url().to_string(),
                None => String::new(),
            };
            count_script(&gate.ran, &limits, source.len())
                .then_some(lode_js::dom::InlineScript { source, url })
        })
    }

    /// What gives the policy in force in the document as far as that goes, for its frames.
    pub(crate) fn policy_so_far(&self) -> Rc<dyn Fn(&Document) -> Csp> {
        let (header, gate) = (self.header_csp.clone(), self.gate.clone());
        Rc::new(move |doc| {
            let mut policy = crate::csp::csp_so_far(doc, &header);
            policy.retain_constraints(&gate.csp.borrow());
            policy
        })
    }

    /// Puts the document's policy in force before its context is made.
    pub(crate) fn observe_policy(&mut self, doc: &mut Document) {
        self.refresh_policy(doc);
        self.ready = lode_js::dom::ReadyState::Complete;
    }

    /// The CSP check of an inline script, module or import map; reports the first block.
    fn inline_allowed(
        &mut self,
        policy: &Csp,
        doc: &Document,
        script: NodeId,
        inserted: bool,
        source: &str,
    ) -> bool {
        if let Some(refusal) = crate::script_integrity::inline_refusal(
            policy,
            doc.element(script).and_then(|el| el.attr("nonce")),
            inserted,
            source,
        ) {
            self.reports
                .inline("script-src-elem", Some(refusal), source);
            if !self.blocked_reported {
                self.blocked_reported = true;
                self.out
                    .events
                    .borrow_mut()
                    .push(ScriptEvent::InlineBlocked);
            }
            return false;
        }
        true
    }

    /// The document URL (the navigation model's).
    pub(crate) fn url(&self) -> Option<lode_net::Url> {
        Some(self.navigation.as_ref()?.model.borrow().url().clone())
    }

    /// The document URL and its base URL, for module scripts and import maps.
    fn document_urls(&self, doc: &Document) -> Option<(lode_net::Url, lode_net::Url)> {
        let document = self.url()?;
        let base = crate::base_url::document_base(doc, &document);
        Some((document, base))
    }

    /// Requests the module scripts among `scripts` (elements of `ahead`, see `preload::Scan`) for
    /// the document at `document`, which is about to be parsed, each under the policy at its place.
    pub(crate) fn preload_modules(
        &mut self,
        ahead: &Document,
        document: &lode_net::Url,
        scripts: &[(NodeId, std::sync::Arc<lode_net::Csp>)],
    ) {
        let base = crate::base_url::document_base(ahead, document);
        let Some(modules) = self.modules.as_mut().filter(|m| m.has_network()) else {
            return;
        };
        for &(id, ref csp) in scripts {
            let Some(el) = ahead.element(id) else {
                continue;
            };
            let link = el.name == "link";
            let source = match link {
                true => el.attr("href").filter(|_| {
                    let rel = el.attr("rel").unwrap_or("");
                    let mut rel = rel.split_ascii_whitespace();
                    rel.any(|t| t.eq_ignore_ascii_case("modulepreload"))
                        && ["as", "type", "media"]
                            .iter()
                            .all(|a| el.attr(a).is_none_or(|v| v.is_empty() || v == "script"))
                }),
                false if classify(ahead, id) == Kind::Module(None) => el.attr("src"),
                false => None,
            };
            if let Some(source) = source.map(str::trim).filter(|s| !s.is_empty())
                && let Ok(url) = base.join(source)
                && let Some(hashes) =
                    crate::script_integrity::parse(el.attr("integrity").unwrap_or(""))
                && let Some(options) = modules.options(ahead, id, document, csp, false)
            {
                modules.look_ahead(url, options, hashes);
            }
        }
    }

    /// Starts the graph of a module script. Parser-inserted ones without `async` are deferred;
    /// the others run as soon as their graph is there. `start` is where the text of a
    /// parser-inserted inline module starts in the document's source.
    fn prepare_module(
        &mut self,
        doc: &mut Document,
        script: NodeId,
        source: Option<String>,
        policy: &Csp,
        inserted: Option<Inserted>,
        start: Option<ScriptStart>,
    ) {
        let urls = self.document_urls(doc);
        let (Some(modules), Some((document, base))) = (&mut self.modules, urls) else {
            self.out.console(
                ConsoleLevel::Warn,
                "module script needs a page document".into(),
            );
            self.script_event(doc, script, "error");
            return;
        };
        let Some(el) = doc.element(script) else {
            return;
        };
        let preload = doc.is_element(script, "link");
        if preload
            && el
                .attr("as")
                .is_some_and(|v| !v.is_empty() && !v.eq_ignore_ascii_case("script"))
        {
            self.script_event(doc, script, "error");
            return;
        }
        let asynchronous = preload || inserted.is_some() || el.attr("async").is_some();
        let Some(options) = modules.options(doc, script, &document, policy, trusts(inserted))
        else {
            self.script_event(doc, script, "error");
            return;
        };
        match source {
            Some(source) => {
                if !self.inline_allowed(policy, doc, script, trusts(inserted), &source) {
                    return;
                }
                let Some(modules) = &mut self.modules else {
                    return;
                };
                // An inline module's code is reported under its base URL: positions of the
                // document's source only make sense when that is the document's URL.
                let start = start.filter(|_| base == document);
                modules.start_inline(script, &source, &base, options, asynchronous, start);
            }
            None => {
                if !modules.has_network() {
                    self.out.console(
                        ConsoleLevel::Warn,
                        "external script needs a network document and a fetcher".into(),
                    );
                    self.script_event(doc, script, "error");
                    return;
                }
                let src = el
                    .attr(if preload { "href" } else { "src" })
                    .unwrap_or("")
                    .trim();
                let url = (!src.is_empty() && src.len() <= lode_js::dom::navigation::MAX_URL_BYTES)
                    .then(|| base.join(src).ok())
                    .flatten();
                let hashes = crate::script_integrity::parse(el.attr("integrity").unwrap_or(""));
                let started = match (url, hashes) {
                    (Some(url), Some(hashes)) if preload => {
                        modules.preload(script, url, options, hashes)
                    }
                    (Some(url), Some(hashes)) => {
                        modules.start_external(script, url, options, hashes, asynchronous)
                    }
                    _ => Err(()),
                };
                if started.is_err() {
                    self.script_event(doc, script, "error");
                    return;
                }
            }
        }
        doc.pin(script);
        if !asynchronous {
            self.deferred.push_back((script, true));
        }
    }

    /// An inline `<script type=importmap>`: the first one before any module script is the
    /// page's import map. An external one fires `error`.
    fn import_map(
        &mut self,
        doc: &mut Document,
        script: NodeId,
        text: Option<String>,
        policy: &Csp,
        inserted: bool,
    ) {
        let Some(text) = text else {
            self.out.console(
                ConsoleLevel::Warn,
                "external import maps are not supported".into(),
            );
            self.script_event(doc, script, "error");
            return;
        };
        if !self.inline_allowed(policy, doc, script, inserted, &text) {
            return;
        }
        let urls = self.document_urls(doc);
        let (Some(modules), Some((_, base))) = (&mut self.modules, urls) else {
            return;
        };
        match modules.set_import_map(&text, &base) {
            Ok(warnings) => {
                for w in warnings {
                    self.out.console(ConsoleLevel::Warn, w);
                }
            }
            Err(e) => self
                .out
                .error(format!("TypeError: invalid import map: {e}")),
        }
    }

    fn execute(
        &mut self,
        doc: &mut Document,
        id: NodeId,
        source: &str,
        muted: bool,
        url: Option<&str>,
        start: Option<ScriptStart>,
    ) {
        if !count_script(&self.gate.ran, &self.limits, source.len()) {
            if !std::mem::replace(&mut self.limit_noted, true) {
                self.note_script_limit();
            }
            return;
        }
        self.run(doc, source, muted, Some(id), url, start);
    }

    /// Dispatches `load` or `error` at an element that loads something. Without a script on the
    /// page the context may not be there yet ([`Self::end_finish`]): an `on*` attribute of the
    /// element creates it, or the event would be lost.
    pub(crate) fn script_event(&mut self, doc: &mut Document, id: NodeId, ty: &str) {
        if self.el.is_none()
            && !self.disabled
            && doc
                .element(id)
                .is_some_and(|e| e.attr(&format!("on{ty}")).is_some())
        {
            let _ = self.event_loop();
        }
        self.dispatch(doc, HostTarget::Node(id), &HostEvent::new(ty, false, false));
    }

    pub(crate) fn completed(&mut self, doc: &mut Document, (id, outcome): Completion) {
        let event = match outcome {
            Outcome::Loaded {
                source,
                muted,
                url,
                timing,
                prepared,
            } => {
                if let (Some(prepared), Some(modules)) = (prepared, &self.modules) {
                    prepared.keep(&modules.partition);
                }
                if let Some(timing) = timing
                    && let Some(base) = self.url()
                    && let Some(src) = doc.element(id).and_then(|e| e.attr("src"))
                    && let Ok(request) = crate::base_url::document_base(doc, &base).join(src)
                    && let Some(el) = self.event_loop()
                {
                    let record = crate::net::timing_record(&request, "script", &timing);
                    el.js_mut().record_resource(record);
                }
                self.execute(doc, id, &source, muted, Some(url.as_str()), None);
                "load"
            }
            Outcome::Blocked(url) => {
                self.out
                    .events
                    .borrow_mut()
                    .push(ScriptEvent::ExternalBlocked(url));
                "error"
            }
            Outcome::TooLarge(url) => {
                self.out.console(
                    ConsoleLevel::Warn,
                    format!(
                        "script not loaded: {url} is over {} bytes",
                        self.limits.source_bytes
                    ),
                );
                "error"
            }
            Outcome::Failed => "error",
        };
        self.script_event(doc, id, event);
        doc.unpin(id);
    }

    /// Keep a script that appends another script off the Rust call stack.
    /// The DOM registry and the page's normal script caps bound this loop.
    pub(crate) fn schedule_inserted(&mut self, doc: &mut Document) {
        // What a script saw stays in force, also when its `<meta>` is gone by now.
        if self.gate.stricter.get() {
            self.refresh_policy(doc);
        }
        while !self.disabled {
            let Some(el) = &self.el else { break };
            let added = el.js().take_inserted_scripts();
            if added.is_empty() && !self.go_on_with_written(doc) {
                break;
            }
            for (id, inserted) in added {
                if !self.trusted_insertion(doc, id) {
                    continue;
                }
                self.prepare(doc, id, Some(inserted));
            }
        }
        if self.disabled {
            self.cancel_loads(doc);
        }
    }

    /// Goes on with a document that script writes, if it waited for an external script that is
    /// done with, and with its load once it is at its end. Whether script ran.
    fn go_on_with_written(&mut self, doc: &mut Document) -> bool {
        let Some(el) = self.el.as_mut() else {
            return false;
        };
        let waits = el.js().written_waits();
        if let Some(id) = waits
            && !self.loader.as_ref().is_some_and(|l| l.loads(id))
        {
            let resume = el.js_mut().resume_written();
            self.run(doc, &resume, false, None, None, None);
            return true;
        }
        // A document whose own scripts did not run yet gets its events after them.
        if el.js_mut().take_written_end() && self.parse_finished {
            self.load_fired = false;
            let event = HostEvent::new("DOMContentLoaded", true, false);
            self.dispatch(doc, HostTarget::Node(doc.root()), &event);
            return true;
        }
        false
    }

    /// The page's policy as far as the document goes now (never weaker than what was observed),
    /// pushed to the context: eval, compilation reports, Trusted Types and inline handlers.
    fn refresh_policy(&mut self, doc: &mut Document) -> Csp {
        let mut policy = crate::csp::csp_so_far(doc, &self.header_csp);
        policy.retain_constraints(&self.observed_csp);
        policy.retain_constraints(&self.gate.csp.borrow());
        self.gate.stricter.set(false);
        if policy != self.observed_csp {
            self.observed_csp = policy.clone();
            self.gate.csp.replace(policy.clone());
            self.observed_version += 1;
        }
        self.inline_ok = policy.allows_inline_handler();
        // Script must not see, or build on, the declarations of a blocked `style` attribute. A
        // policy added once the page is built leaves the attributes it was built with.
        if !self.parse_finished && !doc.inline_styles_blocked() {
            crate::csp::apply_to_document(&policy, doc);
        }
        if let Some(el) = self.el.as_mut() {
            el.js_mut().set_eval_allowed(policy.allows_eval());
            el.js_mut().set_wasm_allowed(policy.allows_wasm());
            crate::csp::compilation_reports(el.js_mut(), &policy);
            crate::csp::trusted_types(el.js_mut(), &policy);
            el.js_mut().set_inline_handlers_allowed(self.inline_ok);
        }
        // `fetch()` and XHR from the script about to run use the same snapshot.
        if let Some(fetch) = &self.fetch {
            fetch.set_policy(policy.clone(), self.parse_finished.then_some(doc));
        }
        policy
    }

    /// Records what the parser made of the `<script>` `id` (once: a frame records its scripts
    /// before any of them runs, and `script_ended` again).
    pub(crate) fn note_parsed(&mut self, doc: &Document, id: NodeId, start: Option<ScriptStart>) {
        if doc.is_element(id, "script") {
            self.parsed_sources
                .entry(id)
                .or_insert_with(|| (script_source(doc, id), start));
        }
    }

    /// Trusted Types for a parser-inserted `<script>` about to be prepared: if another script
    /// changed its text or `src` since the parser finished it, the new source must be trusted
    /// (`lode_js::JsContext::inserted_script_allowed`), as for a script-inserted one. `None`
    /// when it may not run, else whether it is what the parser saw (`false` for a script the
    /// parser did not make).
    fn trusted_parsed(
        &mut self,
        doc: &Document,
        id: NodeId,
        seen: Option<ScriptSource>,
    ) -> Option<bool> {
        let Some(seen) = seen else {
            return Some(false);
        };
        let now = script_source(doc, id);
        if now == seen {
            return Some(true);
        }
        let Some(el) = self.el.as_mut() else {
            return Some(false);
        };
        el.js_mut()
            .inserted_script_allowed(&now.0, now.1.as_deref())
            .then_some(false)
    }

    /// Trusted Types for a script-inserted `<script>` (`lode_js::JsContext::inserted_script_allowed`):
    /// under an enforced `require-trusted-types-for 'script'` its URL or text must be a trusted
    /// value the page made, whatever path put it there. Data blocks and module preload links
    /// are not checked.
    fn trusted_insertion(&mut self, doc: &Document, id: NodeId) -> bool {
        if !doc.is_element(id, "script") || classify(doc, id) == Kind::Skip {
            return true;
        }
        let (text, src) = script_source(doc, id);
        let Some(js) = self.el.as_mut() else {
            return true;
        };
        // A refusal is reported to the page as a violation, like the sink checks.
        js.js_mut().inserted_script_allowed(&text, src.as_deref())
    }

    /// Gives up every script and module fetch of the page.
    pub(crate) fn cancel_loads(&mut self, doc: &mut Document) {
        self.cancel_workers();
        if let Some(loader) = &mut self.loader {
            loader.cancel(doc);
        }
        if let Some(modules) = &mut self.modules {
            for id in modules.cancel() {
                doc.unpin(id);
            }
        }
        self.deferred.clear();
    }

    /// Worker tasks keep the pump active without delaying the load event.
    pub(crate) fn pending_tasks(&self, kind: Pending) -> usize {
        self.pending_loads()
            + usize::from(self.finishing())
            + usize::from(matches!(kind, Pending::Pump) && self.worker_delay().is_some())
    }

    pub(crate) fn worker_delay(&self) -> Option<Duration> {
        if self.disabled {
            return None;
        }
        self.el.as_ref()?.js().worker_delay()
    }

    pub(crate) fn cancel_workers(&self) {
        if let Some(el) = &self.el {
            el.js().cancel_workers();
        }
    }

    /// Script and module loads that have not finished.
    pub(crate) fn pending_loads(&self) -> usize {
        self.loader.as_ref().map_or(0, Loader::pending)
            + self.modules.as_ref().map_or(0, Modules::pending)
    }

    /// When the pump must look at the loads again.
    pub(crate) fn load_deadline(&self) -> Option<Instant> {
        let a = self.loader.as_ref().and_then(Loader::deadline);
        let b = self.modules.as_ref().and_then(Modules::deadline);
        [
            a,
            b,
            self.fetch.as_ref().and_then(|f| f.retry_deadline()),
            self.worker_delay().map(|delay| Instant::now() + delay),
            (self.navigation.as_ref())
                .is_some_and(|n| n.has_link_script() && !self.disabled)
                .then(Instant::now),
        ]
        .into_iter()
        .flatten()
        .min()
    }

    fn report_blocked_modules(&mut self) {
        if let Some(modules) = &mut self.modules {
            for url in modules.take_blocked() {
                self.out
                    .events
                    .borrow_mut()
                    .push(ScriptEvent::ExternalBlocked(url));
            }
        }
    }

    /// A module graph settled: run it, or fire `error` at its script.
    fn module_settled(&mut self, doc: &mut Document, (id, settled): (NodeId, Settled)) {
        self.report_blocked_modules();
        match settled {
            Settled::Failed => self.script_event(doc, id, "error"),
            Settled::Preloaded => self.script_event(doc, id, "load"),
            Settled::Ready {
                root,
                meta,
                sources,
                start,
            } => {
                let external = !root.starts_with("inline:");
                self.execute_module(doc, &root, &meta, sources, start);
                if external {
                    self.script_event(doc, id, "load");
                }
            }
        }
        doc.unpin(id);
    }

    fn execute_module(
        &mut self,
        doc: &mut Document,
        root: &str,
        meta: &str,
        sources: Vec<(String, String, Rc<str>)>,
        start: Option<ScriptStart>,
    ) {
        if !self.install_sources(sources) {
            return;
        }
        self.run_task(doc, false, meta, |el| match start {
            Some(at) => el.run_module_at(root, meta, at.line, at.column),
            None => el.run_module_now(root, meta),
        });
    }

    /// Share the page's script count and byte budget across both entry paths.
    fn install_sources(&mut self, sources: Vec<(String, String, Rc<str>)>) -> bool {
        if self.event_loop().is_none() {
            return false;
        }
        let Some(el) = self.el.as_mut() else {
            return false;
        };
        let new: usize = sources
            .iter()
            .filter(|(k, _, _)| !el.js().has_module_source(k))
            .map(|(_, _, s)| s.len())
            .sum();
        if !count_script(&self.gate.ran, &self.limits, new) {
            if !std::mem::replace(&mut self.limit_noted, true) {
                self.note_script_limit();
            }
            return false;
        }
        for (key, url, source) in sources {
            el.js_mut().add_module_source_at(&key, &url, &source);
        }
        true
    }

    pub(crate) fn run_async(&mut self, doc: &mut Document, budget: Duration) -> bool {
        let start = Instant::now();
        let mut ran = false;
        while !self.disabled && start.elapsed() < budget {
            if self.modules.as_ref().is_some_and(Modules::submitted)
                && let Some(document) = self.url()
            {
                let policy = self.refresh_policy(doc);
                if let Some(modules) = &mut self.modules {
                    modules.start_imports(doc, &document, &policy);
                }
            }
            if let Some(done) = self.loader.as_mut().and_then(Loader::next) {
                // A `<meta>` policy parsed (or added) since the last script applies here too.
                self.refresh_policy(doc);
                self.completed(doc, done);
            } else if let Some(done) = self.modules.as_mut().and_then(Modules::next) {
                self.refresh_policy(doc);
                self.module_settled(doc, done);
            } else if let Some((requests, sources)) =
                self.modules.as_mut().and_then(Modules::next_import)
            {
                self.refresh_policy(doc);
                self.report_blocked_modules();
                let loaded = sources.is_some_and(|sources| self.install_sources(sources));
                for request in requests {
                    request.finish(loaded)
                }
                self.run_task(doc, false, "", EventLoop::resume_imports);
            } else if let Some(code) = (self.navigation.as_ref())
                .and_then(crate::script_navigation::ScriptNavigation::take_link_script)
            {
                self.run_link_script(doc, &code);
            } else if self.worker_delay().is_some() {
                use lode_js::dom::workers::Step;
                let policy = self.refresh_policy(doc);
                let Some(el) = self.el.as_ref() else { break };
                let step = el.js().poll_workers(|script| {
                    self.fetch
                        .as_ref()?
                        .worker_source(&self.url()?, script, &policy)
                });
                match step {
                    Step::Idle => break,
                    Step::Started => continue,
                    Step::Deliver => self.run_task(doc, false, "", EventLoop::deliver_worker),
                }
            } else {
                break;
            }
            self.schedule_inserted(doc);
            ran = true;
        }
        ran
    }

    /// Runs the script of a clicked `javascript:` link, in the document that holds the link: as
    /// an inline script under its policy, but without a nonce or hash to allow it. What it
    /// evaluates to is not used (HTML would show a string as a document in place of this one).
    fn run_link_script(&mut self, doc: &mut Document, code: &str) {
        let policy = self.refresh_policy(doc);
        if let Some(refusal) = policy.refused_inline_script_with(None, false, |_| false) {
            self.reports.inline("script-src-elem", Some(refusal), code);
            self.out
                .events
                .borrow_mut()
                .push(ScriptEvent::InlineBlocked);
            return;
        }
        // No Trusted Types policy vouches for a URL.
        let violations = policy.trusted_types_sink_violations();
        if violations.iter().any(|v| !v.report_only) {
            self.out.console(
                ConsoleLevel::Error,
                "a javascript: link did not run: the page requires Trusted Types".into(),
            );
            return;
        }
        if !count_script(&self.gate.ran, &self.limits, code.len()) {
            if !std::mem::replace(&mut self.limit_noted, true) {
                self.note_script_limit();
            }
            return;
        }
        self.run(doc, code, false, None, None, None);
    }

    /// Geometry is live as soon as the host resizes. Listener dispatch waits for a pump.
    pub(crate) fn configure_view(&mut self, hidden: bool, max_touch: u8) {
        self.hidden = hidden;
        self.max_touch = max_touch;
        if let Some(el) = self.el.as_mut() {
            el.configure_view(hidden, max_touch);
        }
    }

    pub(crate) fn update_online(&mut self, doc: &mut Document, online: bool) {
        if self.online == online {
            return;
        }
        self.online = online;
        if let Some(el) = self.el.as_mut() {
            el.js_mut().set_online(online);
            self.dispatch(
                doc,
                lode_js::dom::HostTarget::Window,
                &lode_js::dom::HostEvent::new(
                    if online { "online" } else { "offline" },
                    false,
                    false,
                ),
            );
        }
    }

    pub(crate) fn update_visibility(&mut self, doc: &mut Document, hidden: bool, max_touch: u8) {
        let changed = hidden != self.hidden;
        if changed || self.max_touch != max_touch {
            self.configure_view(hidden, max_touch);
        }
        if changed && self.el.is_some() {
            self.dispatch(
                doc,
                lode_js::dom::HostTarget::Node(doc.root()),
                &lode_js::dom::HostEvent::new("visibilitychange", true, false),
            );
        }
    }

    pub(crate) fn set_viewport(&mut self, viewport: lode_css::Viewport) {
        self.viewport = viewport;
        if let Some(el) = self.el.as_mut() {
            el.js_mut().set_viewport(viewport);
        }
    }

    /// Dispatches `load` or `error` at the `<link>` and `<style>` elements of `events` that are
    /// still there (see `sheet_events`).
    pub(crate) fn dispatch_sheet_events(
        &mut self,
        doc: &mut Document,
        events: Vec<(NodeId, bool)>,
    ) {
        for (id, ok) in events {
            if doc.is_element(id, "link") || doc.is_element(id, "style") {
                self.script_event(doc, id, if ok { "load" } else { "error" });
            }
        }
    }

    /// The context, created (with its `console` and the document cell) on first use.
    pub(crate) fn event_loop(&mut self) -> Option<&mut EventLoop> {
        if self.el.is_none() {
            let limits = self.context_limits();
            let mut el = match &self.agent {
                Some(agent) => EventLoop::new_in(agent, limits, LoopLimits::default())?,
                None => EventLoop::new(limits, LoopLimits::default()),
            };
            if !self.set_up(&mut el) {
                return None;
            }
            self.el = Some(el);
        }
        self.el.as_mut()
    }

    /// Creates the context while a script of another document of its agent runs. Whether that
    /// worked.
    pub(crate) fn make_within(&mut self, entry: &mut lode_js::Entry<'_>) -> bool {
        let limits = self.context_limits();
        if let Some(agent) = self.agent.clone() {
            let set_up = |el: &mut Loop<'_>| self.set_up(el);
            self.el = EventLoop::new_within(entry, &agent, limits, LoopLimits::default(), set_up);
        }
        self.el.is_some()
    }

    fn context_limits(&self) -> Limits {
        Limits {
            deadline: Some(self.limits.task_deadline),
            max_source_bytes: self.limits.source_bytes,
            ..Limits::default()
        }
    }

    /// Gives a new context what the document has for its scripts. Whether that worked.
    fn set_up(&mut self, el: &mut Loop<'_>) -> bool {
        let fetched = self.document_timing.take();
        let mut origin = crate::script_loop::wall_clock_ms();
        match &fetched {
            Some(t) => {
                el.follow_time_from(t.start);
                origin -= t.start.elapsed().as_secs_f64() * 1000.;
            }
            None => el.follow_time_early(),
        }
        el.set_time_origin(origin);
        el.js_mut().set_font_registry(self.fonts.clone());
        el.js_mut().set_user_agent(lode_net::DEFAULT_USER_AGENT);
        el.configure_view(self.hidden, self.max_touch);
        el.js_mut().set_online(self.online);
        if self.loader.as_ref().is_some_and(Loader::keeps_responses) {
            el.js_mut().set_preloads();
        }
        if let Some(modules) = &self.modules {
            el.js_mut().set_code_partition(modules.partition.clone());
        }
        el.js_mut()
            .set_lifecycle(self.window_name.clone(), self.modified);
        if let Some(windows) = self.windows.clone() {
            el.js_mut().set_secure_context(windows.secure_context());
            let out = self.out.clone();
            el.js_mut().set_permission_handler(
                self.fullscreen && windows.has_permission_handler(),
                move |req| {
                    windows.permission(req.clone(), &|origin| {
                        out.push(ViewEvent::WebPermission {
                            origin,
                            request: req.clone(),
                        })
                    })
                },
            );
        }
        if self.modals
            && let Some(windows) = self.windows.clone()
        {
            let out = self.out.clone();
            el.js_mut().set_dialog_handler(
                move || windows.reserve_dialog(),
                move |kind, message, default_value| {
                    out.push(ViewEvent::SimpleDialog {
                        kind,
                        message,
                        default_value,
                    })
                },
            );
        }
        let out = self.out.clone();
        let ready = el
            .js_mut()
            .install_console(Rc::new(move |level, message| out.console(level, message)))
            .and_then(|()| match &self.windows {
                Some(host) => el.js_mut().join_windows(host.clone()),
                None => Ok(()),
            })
            .and_then(|()| el.js_mut().attach_document(self.cell.clone()))
            .and_then(|()| el.js_mut().attach_layout_slot(self.layout.clone()))
            .and_then(|()| match &self.fetch {
                Some(host) => el
                    .js_mut()
                    .attach_fetch(host.clone())
                    .and_then(|()| host.attach_workers(el.js_mut())),
                None => Ok(()),
            })
            .and_then(|()| match &self.storage {
                Some(host) => el.js_mut().attach_storage(host.clone()),
                None => Ok(()),
            })
            .and_then(|()| match &self.navigation {
                Some(nav) => el.js_mut().attach_navigation(nav.model.clone()),
                None => Ok(()),
            })
            .and_then(|()| match &self.windows {
                Some(host) => el.js_mut().attach_windows(host.clone()),
                None => Ok(()),
            });
        if let Err(e) = ready {
            self.out
                .error(format!("scripting is unavailable on this page: {e}"));
            self.disabled = true;
            return false;
        }
        if let Some(timing) = fetched {
            el.js_mut().record_navigation(timing);
        }
        el.js_mut()
            .set_eval_allowed(self.observed_csp.allows_eval());
        el.js_mut()
            .set_wasm_allowed(self.observed_csp.allows_wasm());
        crate::csp::compilation_reports(el.js_mut(), &self.observed_csp);
        crate::csp::trusted_types(el.js_mut(), &self.observed_csp);
        el.js_mut().set_inline_handlers_allowed(self.inline_ok);
        el.js_mut().init_viewport(self.viewport);
        el.js_mut().set_document_ready_state(self.ready);
        el.js_mut().set_document_charset(self.charset);
        el.js_mut()
            .set_document_referrer(self.document_referrer.as_ref());
        if let (Some(modules), Some(document)) = (&self.modules, self.url()) {
            el.js_mut()
                .set_module_resolver(document.as_str(), modules.resolver());
            el.enable_imports(modules.import_host());
        }
        el.js_mut().set_inline_gate(self.inline_gate());
        // The document's first script makes the context.
        if let Some(parser) = self.lent.as_ref().filter(|_| self.parser_waits) {
            el.js_mut().open_insertion_point(parser.clone());
        }
        true
    }

    /// Gives the context the engine of its agent (see [`lode_js::Agent`]). `false` when it is not
    /// to be had: another document runs, or a panic took it along.
    pub(crate) fn wake(&mut self) -> bool {
        self.el.as_mut().is_none_or(|el| el.js_mut().wake())
    }

    /// Leaves the engine to the other documents of the agent.
    pub(crate) fn rest(&mut self) {
        if let Some(el) = &mut self.el {
            el.js_mut().rest();
        }
    }

    /// What the context's loop waits for: two of these differ if something was added between.
    pub(crate) fn waiting(&self) -> (Option<u64>, usize, bool) {
        self.el.as_ref().map_or_else(Default::default, |el| {
            let timer = el.next_timer_due();
            (timer, el.queued_tasks(), el.has_animation_callbacks())
        })
    }

    /// Runs `source` with `doc` leased to the context and reports what came of it.
    fn run(
        &mut self,
        doc: &mut Document,
        source: &str,
        muted: bool,
        script: Option<NodeId>,
        url: Option<&str>,
        start: Option<ScriptStart>,
    ) {
        let document = self.url();
        let filename = url
            .or_else(|| document.as_ref().map(|u| u.as_str()))
            .unwrap_or_default();
        self.run_task(doc, muted, filename, |el| match (script, start) {
            (Some(id), Some(at)) => el.run_script_element_at(source, id, at.line, at.column),
            (Some(id), None) => el.run_script_element_now(source, id),
            (None, _) => el.run_script_now(source),
        });
    }

    /// Runs `task` with `doc` leased to the context and reports what came of it.
    fn run_task(
        &mut self,
        doc: &mut Document,
        muted: bool,
        filename: &str,
        task: impl FnOnce(&mut EventLoop) -> Result<TaskReport, QueueError>,
    ) {
        self.wait_for_sheets(doc);
        let base = self.document_urls(doc).map(|(_, base)| base);
        let cell = self.cell.clone();
        let eval = self.observed_csp.allows_eval();
        let wasm = self.observed_csp.allows_wasm();
        let inline = self.inline_ok;
        let Some(el) = self.event_loop() else { return };
        if let Some(base) = base {
            el.js_mut().set_module_base(base.as_str())
        }
        el.js_mut().set_eval_allowed(eval);
        el.js_mut().set_wasm_allowed(wasm);
        el.js_mut().set_inline_handlers_allowed(inline);
        let start = Instant::now();
        let report = {
            let _lease = Lease::new(&cell, doc);
            el.with_script_location(filename, muted, task)
        };
        let reports = el.js_mut().take_event_reports();
        let poisoned = el.is_poisoned();
        let rejections = el.take_unhandled_rejections();
        self.spent += start.elapsed();
        self.report_events(reports);
        let result = match report {
            Ok(TaskReport { result, .. }) => result,
            Err(QueueError::Poisoned | _) => {
                self.disabled = true;
                self.cancel_workers();
                return;
            }
        };
        if let Err(e) = result {
            self.report_script_failure(e, poisoned, false, muted, Some(filename));
        }
        for message in rejections {
            self.out.task_error(if muted {
                "Script error.".into()
            } else {
                format!("Uncaught (in promise) {message}")
            });
        }
        self.check_budget();
    }

    /// While the page parses: the sheets before the parser's place come first.
    pub(crate) fn wait_for_sheets(&self, doc: &Document) {
        if let Some(sheets) = &self.parse_sheets {
            sheets.borrow_mut().wait(doc);
        }
    }

    /// Reports the error of a task. A loop-limit or deadline runaway, a microtask cap and a
    /// poisoned context end scripting for the page; `after_parse` routes the message through the
    /// capped error channel of timers and frames.
    pub(crate) fn report_failure(&mut self, e: JsError, poisoned: bool, after_parse: bool) {
        self.report_script_failure(e, poisoned, after_parse, false, None);
    }

    /// `location` is the script that ran, named in the errors that carry no position of their
    /// own (the limits checked before parsing and the runaways).
    fn report_script_failure(
        &mut self,
        e: JsError,
        poisoned: bool,
        after_parse: bool,
        muted: bool,
        location: Option<&str>,
    ) {
        let place = location.map_or(String::new(), |l| format!(" in {l}"));
        let report = |out: &Out, m: String| {
            let m = if muted { "Script error.".into() } else { m };
            if after_parse {
                out.task_error(m);
            } else {
                out.error(m);
            }
        };
        {
            let runaway = match &e {
                JsError::DeadlineExceeded | JsError::Poisoned => Some("deadline exceeded"),
                JsError::LimitExceeded(LimitKind::LoopIteration) => {
                    Some("loop iteration limit exceeded")
                }
                JsError::LimitExceeded(LimitKind::MicrotaskQueue | LimitKind::MicrotaskCount) => {
                    Some("too many promise jobs")
                }
                _ => None,
            };
            match runaway {
                Some(why) => {
                    self.disabled = true;
                    self.cancel_workers();
                    report(
                        &self.out,
                        format!(
                            "script stopped: {why}{place}; scripting is disabled for this page"
                        ),
                    );
                }
                None if poisoned => {
                    self.disabled = true;
                    self.cancel_workers();
                    report(
                        &self.out,
                        format!("script stopped: {e}; scripting is disabled for this page"),
                    );
                }
                None if matches!(
                    e,
                    JsError::TooDeeplyNested
                        | JsError::SourceTooLarge { .. }
                        | JsError::LimitExceeded(_)
                ) =>
                {
                    report(&self.out, format!("{e}{place}"))
                }
                None => report(&self.out, e.to_string()),
            }
        }
    }

    /// Runs `f`, which may enter the document's JavaScript context, and stops a panic in it from
    /// unwinding further. Boa 0.22 has engine bugs a page can reach (a stale inline-cache slot
    /// indexed out of bounds, see "Lazy bindings" in `docs/design/JS_GATE.md`); the embedder must
    /// not go down with the page. On a panic the context is poisoned the way a deadline poisons
    /// it: it is dropped and never called again, scripting ends for this document, its script
    /// and module loads are given up (as after a deadline), and an error is reported. Leases
    /// taken inside `f` (the document cell, the layout slot) are given back by their guards while
    /// the panic unwinds. `doc` is the document `f` runs against.
    pub(crate) fn guarded<R>(
        &mut self,
        doc: &mut Document,
        f: impl FnOnce(&mut Self, &mut Document) -> R,
    ) -> Option<R> {
        match std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| f(self, doc))) {
            Ok(r) => Some(r),
            Err(_) => {
                self.poison_after_panic(doc);
                None
            }
        }
    }

    /// Ends scripting after a panic inside the context: see [`ScriptHost::guarded`].
    pub(crate) fn poison_after_panic(&mut self, doc: &mut Document) {
        self.disabled = true;
        // What a deadline gives up: pending script and module loads (and the pins of their
        // elements), so the document's load can finish.
        self.cancel_loads(doc);
        if let Some(el) = self.el.take() {
            // The engine's state may be broken. A panic while dropping it is caught here; a
            // second panic while that one unwinds (another part of the context failing to drop)
            // would abort the process, as any double panic does.
            let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(move || drop(el)));
        }
        self.out.error(
            "script stopped: internal engine error; scripting is disabled for this page".into(),
        );
    }

    /// Ends scripting when the page has used up its script time.
    fn check_budget(&mut self) {
        if !self.disabled && self.spent > self.limits.load_time {
            self.disabled = true;
            self.cancel_workers();
            self.out.error(format!(
                "script stopped: the page used up its script time budget of {} s; scripting is \
                 disabled for this page",
                self.limits.load_time.as_secs_f32()
            ));
        }
    }

    fn note_script_limit(&self) {
        self.out.error(format!(
            "script not run: a page may run at most {} scripts and {} bytes of script",
            self.limits.scripts, self.limits.script_bytes
        ));
    }

    /// The parse is over: collects the wrappers script no longer reaches, so their pins on the
    /// document are released while the document is leased in. A no-op for a page whose scripts
    /// never ran.
    ///
    /// Before that: the page's CSP decides whether `on*` attributes may compile; a page that has
    /// such attributes gets its context here if no script made one; and `DOMContentLoaded` is
    /// dispatched at the document (it bubbles to `window`).
    ///
    /// This one waits for the scripts that are not there yet; [`ScriptHost::finish_later`] and
    /// [`ScriptHost::finish_ready`] do the same without waiting.
    pub(crate) fn finish(&mut self, doc: &mut Document) {
        self.begin_finish(doc);
        self.finish_waiting(doc);
    }

    /// The rest of [`ScriptHost::finish`], with that of a parse that was paused.
    pub(crate) fn finish_waiting(&mut self, doc: &mut Document) {
        while self.parse_on(doc, Duration::MAX).is_some() {}
        while !self.disabled
            && let Some((id, module)) = self.deferred.pop_front()
        {
            // A `<meta>` policy added by an earlier deferred script applies to this one.
            self.refresh_policy(doc);
            if module {
                if let Some(done) = self.modules.as_mut().and_then(|m| m.wait(id)) {
                    self.module_settled(doc, done);
                }
            } else if let Some(done) = self.loader.as_mut().and_then(Loader::deferred) {
                debug_assert_eq!(done.0, id, "classic deferred scripts keep document order");
                self.log_refusal();
                self.completed(doc, done);
            }
            self.schedule_inserted(doc);
        }
        self.end_finish(doc);
    }

    pub(crate) fn begin_finish(&mut self, doc: &mut Document) {
        // Once before the end: what it blocks is taken from the document only till then.
        self.refresh_policy(doc);
        self.parse_finished = true;
        self.refresh_policy(doc);
        self.set_ready(doc, lode_js::dom::ReadyState::Interactive);
    }

    /// The parse is over, and the page is shown before the rest of [`ScriptHost::finish`]
    /// happens, if there is anything for a script to do in it: [`ScriptHost::finish_ready`]
    /// does that.
    pub(crate) fn finish_later(&mut self, doc: &mut Document) {
        self.begin_finish(doc);
        if self.deferred.is_empty() && self.el.is_none() && !has_handler_attribute(doc) {
            self.end_finish(doc);
        } else {
            self.finishing = true;
            *self.layout.borrow_mut() = None;
        }
    }

    /// The page that is about to be built has the layout from now on.
    pub(crate) fn end_parse_layout(&mut self) {
        *self.layout.borrow_mut() = None;
    }

    /// Whether [`ScriptHost::finish_ready`] still has something to do.
    pub(crate) fn finishing(&self) -> bool {
        self.paused.is_some() || (self.finishing && !self.disabled)
    }

    /// Goes on with a parse that was paused. Then runs the deferred scripts that are there, in
    /// document order, and dispatches `DOMContentLoaded` after the last. All for about `budget`.
    pub(crate) fn finish_ready(&mut self, doc: &mut Document, budget: Duration) -> Turn {
        let start = Instant::now();
        if let Some(turn) = self.parse_on(doc, budget) {
            return turn;
        }
        if !self.finishing {
            return Turn::Rest;
        }
        while !self.disabled
            && let Some(&(id, module)) = self.deferred.front()
        {
            if start.elapsed() >= budget {
                return Turn::Again;
            }
            if module {
                let Some(done) = self.modules.as_mut().map(|m| m.poll(id)) else {
                    self.deferred.pop_front();
                    continue;
                };
                let Poll::Ready(done) = done else {
                    return Turn::Rest;
                };
                self.deferred.pop_front();
                self.refresh_policy(doc);
                if let Some(done) = done {
                    self.module_settled(doc, done);
                }
            } else {
                let Some(done) = self.loader.as_mut().map(Loader::poll_deferred) else {
                    self.deferred.pop_front();
                    continue;
                };
                let Poll::Ready(done) = done else {
                    return Turn::Rest;
                };
                self.deferred.pop_front();
                self.refresh_policy(doc);
                self.log_refusal();
                if let Some(done) = done {
                    debug_assert_eq!(done.0, id, "classic deferred scripts keep document order");
                    self.completed(doc, done);
                }
            }
            self.schedule_inserted(doc);
        }
        if !self.disabled && start.elapsed() >= budget {
            return Turn::Again;
        }
        self.end_finish(doc);
        Turn::Rest
    }

    /// `DOMContentLoaded` and what follows it, for a page whose load was stopped.
    pub(crate) fn finish_stopped(&mut self, doc: &mut Document) {
        self.abandon_parse(doc);
        if self.finishing {
            self.end_finish(doc);
        }
    }

    fn end_finish(&mut self, doc: &mut Document) {
        self.run_async(doc, Duration::from_millis(4));
        if self.el.is_none() && !self.disabled && has_handler_attribute(doc) {
            // A page with `on*` attributes and no script gets its context now.
            let _ = self.event_loop();
        }
        if self.el.as_ref().is_some_and(|el| !el.is_poisoned()) {
            // Listeners can still read the partial document's layout (the parse host).
            self.wait_for_sheets(doc);
            let event = HostEvent::new("DOMContentLoaded", true, false);
            let root = doc.root();
            self.dispatch(doc, HostTarget::Node(root), &event);
        }
        self.schedule_inserted(doc);
        // The parse is over: its layout host (the partial document's) goes. After the parse the
        // slot holds the page, which whoever lent it takes back.
        if !std::mem::take(&mut self.finishing) {
            *self.layout.borrow_mut() = None;
        }
        if let Some(loader) = &mut self.loader {
            loader.end_preload();
        }
        let cell = self.cell.clone();
        let Some(el) = self.el.as_mut() else { return };
        if el.is_poisoned() {
            return;
        }
        let _lease = Lease::new(&cell, doc);
        el.js_mut().collect_garbage_if_worthwhile();
    }

    /// Dispatches the trusted `event` at `target` of `doc` and returns whether it was **not**
    /// canceled (`true` too when nothing ran: no context, scripting ended). Listener exceptions
    /// and a blocked handler are queued as events (listener exceptions through the capped error
    /// channel of tasks after the parse); a runaway listener ends scripting like a runaway
    /// script. Like timers and frames, listeners do not count against the parse-time budget
    /// [`MAX_PAGE_SCRIPT_TIME`]: each runs under the context's deadline, and a long-lived page
    /// must not lose scripting to the sum of many short listeners.
    /// The elements of `doc`, the page's document, whose listeners may cancel a `wheel` event:
    /// those the context reports ([`lode_js::JsContext::blocking_wheel_nodes`]), or with an
    /// `onwheel` content attribute (its handler is created lazily). `None` when a listener sees
    /// every wheel (of `window`, the document, its root element or its body) or is one of a node
    /// that is no element. A context that runs nothing (none yet, disabled, poisoned) cancels
    /// nothing.
    pub(crate) fn wheel_blockers(&self, doc: &Document) -> Option<Vec<lode_dom::NodeId>> {
        let Some(el) = self.running() else {
            return Some(Vec::new());
        };
        let mut nodes = el.js().blocking_wheel_nodes()?;
        nodes.retain(|&n| n == doc.root() || doc.is_inclusive_ancestor(doc.root(), n));
        let name = ["onwheel"];
        if doc.may_have_handlers(&name) {
            nodes.extend(
                doc.descendants(doc.root())
                    .filter(|&n| has_attr(doc, n, &name)),
            );
        }
        let all = |n: &lode_dom::NodeId| {
            doc.element(*n).is_none()
                || Some(*n) == doc.document_element()
                || Some(*n) == doc.body()
        };
        (!nodes.iter().any(all)).then_some(nodes)
    }

    /// The event loop, when it can run something.
    fn running(&self) -> Option<&EventLoop> {
        self.el
            .as_ref()
            .filter(|el| !self.disabled && !el.is_poisoned())
    }

    /// Whether a listener may cancel `keydown` or `keypress` (the events that can stop a key
    /// from scrolling): one the context reports, or an event handler content attribute.
    pub(crate) fn blocks_keys(&self, doc: &Document) -> bool {
        self.blocks(doc, &["keydown", "keypress"], &["onkeydown", "onkeypress"])
    }

    /// Whether the page listens to an event that a CSS animation sends in its course.
    pub(crate) fn hears_animations(&self, doc: &Document) -> bool {
        let events = ["animationstart", "animationiteration", "animationend"];
        let attrs = events.map(|e| ["on", e].concat());
        let attrs: Vec<&str> = attrs.iter().map(String::as_str).collect();
        self.listens(doc, |js| js.has_listener(&events), &attrs)
    }

    /// A listener of `types` that may cancel the event, or an element with one of the event
    /// handler content attributes `attrs` (their handlers are created lazily).
    fn blocks(&self, doc: &Document, types: &[&str], attrs: &[&str]) -> bool {
        self.listens(doc, |js| js.has_blocking_listener(types), attrs)
    }

    fn listens(
        &self,
        doc: &Document,
        listener: impl Fn(&lode_js::JsContext) -> bool,
        attrs: &[&str],
    ) -> bool {
        self.running().is_some_and(|el| {
            listener(el.js())
                || (doc.may_have_handlers(attrs)
                    && doc.descendants(doc.root()).any(|n| has_attr(doc, n, attrs)))
        })
    }

    pub(crate) fn dispatch(
        &mut self,
        doc: &mut Document,
        target: HostTarget,
        event: &HostEvent,
    ) -> bool {
        if self.disabled {
            return true;
        }
        let cell = self.cell.clone();
        let inline_ok = self.inline_ok;
        let Some(el) = self.el.as_mut() else {
            return true;
        };
        if el.is_poisoned() {
            return true;
        }
        let (result, reports) = {
            let _lease = Lease::new(&cell, doc);
            let js = el.js_mut();
            js.set_inline_handlers_allowed(inline_ok);
            let milestone = match (&target, event.type_.as_str()) {
                (HostTarget::Window, "load") => Some(("loadEventStart", "loadEventEnd")),
                (HostTarget::Node(_), "DOMContentLoaded") => {
                    Some(("domContentLoadedEventStart", "domContentLoadedEventEnd"))
                }
                _ => None,
            };
            if let Some((start, _)) = milestone {
                js.record_timing(start, "milestone");
            }
            let result = js.dispatch_event(target, event);
            if let Some((_, end)) = milestone {
                js.record_timing(end, "milestone");
            }
            (result, js.take_event_reports())
        };
        let poisoned = el.is_poisoned();
        self.report_events(reports);
        match result {
            Ok(allowed) => allowed,
            Err(e) => {
                self.report_failure(e, poisoned, true);
                true
            }
        }
    }

    /// The selected files of `form`'s file controls for a native `multipart/form-data`
    /// submission (see `lode_js::JsContext::form_files`): read under a lease, like a dispatch,
    /// and never running page code. Empty once scripting has ended for the page.
    pub(crate) fn form_files(
        &mut self,
        doc: &mut Document,
        form: NodeId,
        submitter: Option<NodeId>,
    ) -> Result<lode_js::dom::fetch::FormFiles, lode_js::dom::fetch::FormFilesError> {
        let cell = self.cell.clone();
        let Some(el) = self
            .el
            .as_mut()
            .filter(|el| !self.disabled && !el.is_poisoned())
        else {
            return Ok(Default::default());
        };
        let _lease = Lease::new(&cell, doc);
        el.js_mut().form_files(form, submitter)
    }

    pub(crate) fn set_ready(&mut self, doc: &mut Document, ready: lode_js::dom::ReadyState) {
        self.ready = ready;
        if let Some(el) = self.el.as_mut()
            && el.js_mut().set_document_ready_state(ready)
        {
            match ready {
                lode_js::dom::ReadyState::Interactive => {
                    el.js_mut().record_timing("domInteractive", "milestone")
                }
                lode_js::dom::ReadyState::Complete => {
                    el.js_mut().record_timing("domComplete", "milestone")
                }
                lode_js::dom::ReadyState::Loading => {}
            }
            self.dispatch(
                doc,
                HostTarget::Node(doc.root()),
                &HostEvent::new("readystatechange", false, false),
            );
        }
    }

    pub(crate) fn report_events(&mut self, reports: lode_js::dom::EventReports) {
        for message in reports.errors {
            self.out.task_error(message);
        }
        if reports.handler_blocked && !std::mem::replace(&mut self.blocked_reported, true) {
            self.out
                .events
                .borrow_mut()
                .push(ScriptEvent::InlineBlocked);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn doc_with(attrs: &str) -> (Document, NodeId) {
        let html = format!("<script {attrs}>x = 1;</script>");
        let doc = lode_html::parse(&html);
        let s = doc
            .descendants(doc.root())
            .find(|&n| doc.is_element(n, "script"))
            .unwrap();
        (doc, s)
    }

    fn kind(attrs: &str) -> &'static str {
        let (doc, script) = doc_with(attrs);
        match classify(&doc, script) {
            Kind::Inline(_) => "inline",
            Kind::External => "external",
            Kind::Module(Some(_)) => "module",
            Kind::Module(None) => "external module",
            Kind::ImportMap(Some(_)) => "importmap",
            Kind::ImportMap(None) => "external importmap",
            Kind::Skip => "skip",
        }
    }

    #[test]
    fn classic_types_run() {
        for a in [
            "",
            "type=''",
            "type=' '",
            "type='text/javascript'",
            "type='TEXT/JavaScript'",
            "type=' application/javascript\n'",
            "type='application/ecmascript'",
            "type='text/jscript'",
            "type='text/livescript'",
            "type='text/javascript1.5'",
            "language=''",
            "language='javascript'",
            "language='JScript'",
            "language='javascript1.2'",
            // `language` is ignored when `type` is there and not empty... and a non-empty
            // `type` that is a JavaScript type wins over a foreign `language`.
            "type='text/javascript' language='vbscript'",
            // An empty `type` counts as absent: `language` is then not consulted either.
            "type='' language='vbscript'",
        ] {
            assert_eq!(kind(a), "inline", "{a}");
        }
    }

    #[test]
    fn modules_and_import_maps_are_their_own_kinds() {
        assert_eq!(kind("type=module"), "module");
        assert_eq!(kind("type=' MODULE '"), "module");
        // `nomodule` only concerns classic scripts; `language` is ignored with a `type`.
        assert_eq!(kind("type=module nomodule language=vbscript"), "module");
        assert_eq!(kind("type=module src=m.js"), "external module");
        assert_eq!(kind("type=ImportMap"), "importmap");
        assert_eq!(kind("type=importmap src=m.json"), "external importmap");
        assert_eq!(kind("type='module; x'"), "skip");
    }

    #[test]
    fn nomodule_classic_scripts_are_skipped() {
        assert_eq!(kind("nomodule"), "skip");
        assert_eq!(kind("nomodule src=a.js"), "skip");
        assert_eq!(kind("type=text/javascript nomodule"), "skip");
    }

    #[test]
    fn other_types_are_data_blocks_or_unknown() {
        for a in [
            "type=speculationrules",
            "type=text/plain",
            "type='application/json'",
            "type='text/javascript; charset=utf-8'",
            "type='text/typescript'",
            "type='vbscript'",
            "language='vbscript'",
            "language='x' type='text/plain'",
        ] {
            assert_eq!(kind(a), "skip", "{a}");
        }
    }

    #[test]
    fn src_makes_a_classic_script_external() {
        assert_eq!(kind("src=a.js"), "external");
        assert_eq!(kind("src=''"), "external");
        assert_eq!(kind("type=text/javascript src=a.js"), "external");
        // A data block: nothing to fetch and nothing to warn about.
        assert_eq!(kind("type=text/plain src=a.js"), "skip");
    }

    #[test]
    fn the_source_is_the_text_children() {
        let mut doc = lode_html::parse("<script>a</script>");
        let s = doc
            .descendants(doc.root())
            .find(|&n| doc.is_element(n, "script"))
            .unwrap();
        let more = doc.create_text("b");
        doc.append_child(s, more).unwrap();
        let c = doc.create_comment("not text");
        doc.append_child(s, c).unwrap();
        assert_eq!(classify(&doc, s), Kind::Inline("ab".into()));
    }

    fn run_source(host: &mut ScriptHost, doc: &mut Document, src: &str) {
        let s = doc
            .descendants(doc.root())
            .find(|&n| doc.is_element(n, "script"))
            .unwrap();
        let t = doc.create_text(src);
        doc.append_child(s, t).unwrap();
        host.script_ended(doc, s, None);
    }

    #[test]
    fn the_cell_is_empty_between_runs_and_the_document_comes_back() {
        let mut host = ScriptHost::new(Csp::default());
        let mut doc = lode_html::parse("<p id=a>x</p><script></script>");
        let before = doc.live_count();
        run_source(
            &mut host,
            &mut doc,
            "document.getElementById('a').setAttribute('k','v')",
        );
        // The real document is back in `doc` (with the script's change) and the cell is empty.
        let p = doc
            .descendants(doc.root())
            .find(|&n| doc.is_element(n, "p"))
            .unwrap();
        assert_eq!(doc.element(p).unwrap().attr("k"), Some("v"));
        assert_eq!(host.cell.borrow().live_count(), 1);
        assert!(doc.live_count() >= before);
    }

    #[test]
    fn a_wrapper_used_outside_a_run_throws_and_touches_nothing() {
        let mut host = ScriptHost::new(Csp::default());
        let mut doc = lode_html::parse("<div id=a><b id=b></b></div><script></script>");
        run_source(
            &mut host,
            &mut doc,
            "globalThis.keep = document.getElementById('b'); console.log('inside')",
        );
        let el = host.el.as_mut().unwrap();
        // Outside a lease the context sees the empty document.
        let r = el.js_mut().eval("keep.getAttribute('id')");
        assert!(matches!(r, Err(JsError::Thrown(_))), "{r:?}");
        let r = el.js_mut().eval("document.getElementById('b') === null");
        assert_eq!(r, Ok(lode_js::Value::Bool(true)));
        // The page's document is untouched.
        let b = doc
            .descendants(doc.root())
            .find(|&n| doc.is_element(n, "b"))
            .unwrap();
        assert_eq!(doc.element(b).unwrap().attr("id"), Some("b"));
    }

    #[test]
    fn the_lease_gives_the_document_back_when_the_run_panics() {
        let cell = RefCell::new(Document::new());
        let mut doc = lode_html::parse("<p>keep</p>");
        let n = doc.live_count();
        let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            let _lease = Lease::new(&cell, &mut doc);
            assert!(cell.borrow().live_count() > 1);
            panic!("script host panicked");
        }));
        assert!(result.is_err());
        assert_eq!(doc.live_count(), n);
        assert_eq!(cell.borrow().live_count(), 1);
    }

    #[test]
    fn wrappers_are_unpinned_inside_a_lease() {
        let mut host = ScriptHost::new(Csp::default());
        let mut doc = lode_html::parse("<div id=a></div><script></script>");
        run_source(
            &mut host,
            &mut doc,
            // Enough for the collection at the end to be worthwhile.
            "var e = document.getElementById('a'); e.setAttribute('x','1'); e = null;
             var all = []; for (var i = 0; i < 100000; i++) all.push({i}); all = null;",
        );
        let a = doc
            .descendants(doc.root())
            .find(|&n| doc.is_element(n, "div"))
            .unwrap();
        // The wrapper may still be pinned until the final collection.
        host.finish(&mut doc);
        assert!(!doc.is_pinned(a), "the pin is released with the wrapper");
    }

    #[test]
    fn a_global_wrapper_keeps_its_pin() {
        let mut host = ScriptHost::new(Csp::default());
        let mut doc = lode_html::parse("<div id=a></div><script></script>");
        run_source(
            &mut host,
            &mut doc,
            "globalThis.k = document.getElementById('a');",
        );
        host.finish(&mut doc);
        let a = doc
            .descendants(doc.root())
            .find(|&n| doc.is_element(n, "div"))
            .unwrap();
        assert!(doc.is_pinned(a));
    }
}
