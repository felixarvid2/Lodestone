//! Scripts of `<iframe>` documents: a separate script context per frame document.
//!
//! A frame document with scripting gets its own [`ScriptHost`] and so its own JavaScript
//! context, event loop, module map and loaders, created for the frame's origin (see
//! `frames::FrameDoc::origin`). The contexts of documents of one origin share an engine and reach
//! each other's objects (see `frames::shared`); the windows of others are stubs that can only be
//! posted to (see the `windows` module).
//!
//! # When frame scripts run
//!
//! A frame document is built while the page's frames are synchronised, which can happen in the
//! middle of a page script (a forced layout). A script must never run inside another one, so the
//! frame is parsed with the scripting flag on (its `noscript` content is not rendered) and the
//! parser stops at the first `script` element. (A frame without a source has nothing to parse: its
//! document and context are made when a script asks for them, see `frames::early`.) The [`crate::View::pump`]s after
//! the build go on with the parse and run them in document order (see `script_parse`): the parser
//! waits for the external scripts that block it, `defer` scripts and modules run after its end,
//! and then come `DOMContentLoaded` and, once its scripts, sheets, images and fonts settle, `load`
//! at the frame's `window`. A frame script therefore sees the part of the frame document that is
//! parsed before it, and `document.write()` writes there. What the parser adds reaches the frame's
//! layout like what a script adds. Later pumps run the frame's timers and animation frames. Scripts these (or a delivered event)
//! insert are prepared right after, as the page prepares its own
//! (`ScriptHost::schedule_inserted`). One pump spends about 16 ms on frame
//! scripts; the frames it does not reach run at the next pump, which comes at once.
//!
//! # Limits and what a frame has
//!
//! A page runs scripts in at most [`MAX_SCRIPTED_FRAMES`] frame documents (later frames render
//! without scripting). Each frame context has the per-document limits of a page (script count,
//! bytes, time, console messages), counted separately; a runaway script ends scripting for its
//! own frame only. A frame context has `console`, the DOM, events, timers, `fetch()` (for a
//! tuple origin), classic and module scripts, and a `location` and `history` that read the
//! frame's URL (`about:srcdoc`, `about:blank` or `blob:` for a document its page made). A navigation a frame script asks
//! for (`location.href = ...`, `link.click()`) is carried out at the next pump under the rules of
//! the frame's links, as without user activation; `history.back()` does nothing and a
//! `javascript:` URL throws (a link to one runs, when clicked). A form
//! submission (`form.submit()`, `requestSubmit()`) is planned in the frame and carried out by
//! the view at the next pump under the frame's `allow-forms`, CSP `form-action` and target
//! rules, as without user activation (the view only with plain `allow-top-navigation`, or from
//! an unsandboxed frame that is same-origin with the page or that the user has used; see the
//! `submit` module). Storage and
//! `document.cookie` are the page's, and only for a frame that is same-origin with the page and
//! every frame between (see `storage::PageStorage::frame`). A frame's requests carry the top-level
//! page's URL (third-party cookies are blocked for them). Pointer and key input inside a frame is
//! dispatched in the frame's own context, never the page's (see the `dom_events` module).
//!
//! # The frame's layout host
//!
//! While a frame's scripts run (the first run, later runs, `load` and delivered events) the
//! frame context's layout slot holds a [`FrameLayout`], so that the frame's script can ask
//! for the geometry, computed style and hit testing of its own document and scroll it, as the
//! page's can (see the `frames::layout_host` module). It holds nothing of the page or of
//! another frame. Outside a run the slot is empty and a query throws `InvalidStateError`.

use std::cell::RefCell;
use std::rc::Rc;
use std::time::Instant;

use lode_dom::{Document, NodeId};
use lode_js::LayoutSlot;
use lode_js::dom::{HostEvent, HostTarget};
use lode_net::{Csp, Origin, ReferrerPolicy, Url};

use crate::{
    frames::{FrameLayout, LayoutEnv},
    net::ScriptNet,
    script::{ScriptEvent, ScriptHost},
    script_fetch::ScriptFetch,
    script_loader::Loader,
    script_modules::Modules,
    script_navigation::ScriptNavigation,
    script_parse::{Paused, Pausing, Turn},
    stylesheets::SheetCache,
};

/// The sheet state of one frame document that its scripts may reach: its own sheet cache (kept
/// from the build, never shared with the page or another frame), the document base URL and the
/// document's real origin (opaque for a sandbox without `allow-same-origin`).
pub(crate) struct FrameSheets {
    pub(crate) cache: SheetCache,
    /// The document base URL (`frames::FrameDoc::base`), which its links and author sheets
    /// resolve against, and the cache keys the CSSOM reads and replaces: updated with it when a
    /// script changes a `<base>` (as the page's), so a link's replacement text is dropped when
    /// the link comes to name another sheet (`SheetCache::prune_overrides`).
    pub(crate) base: Url,
    origin: Origin,
    /// A CSSOM mutation gave a link sheet new text: the frame collects its author sheets again
    /// (see `frames::FrameDoc::update`).
    pub(crate) dirty: bool,
}

impl FrameSheets {
    pub(crate) fn shared(cache: SheetCache, base: Url, origin: Origin) -> Rc<RefCell<Self>> {
        Rc::new(RefCell::new(FrameSheets {
            cache,
            base,
            origin,
            dirty: false,
        }))
    }

    /// The CSSOM's read of the `<link>` sheet of `node` in `doc`, the frame's own document.
    pub(crate) fn link_text(
        &mut self,
        doc: &Document,
        node: NodeId,
    ) -> Option<std::sync::Arc<str>> {
        self.cache.prune_overrides(doc, &self.base);
        self.cache
            .readable_link_text(doc, node, &self.base, &self.origin)
    }

    /// The CSSOM's replacement of that text; `false`: refused.
    pub(crate) fn set_link_text(
        &mut self,
        doc: &Document,
        node: NodeId,
        text: std::sync::Arc<str>,
    ) -> bool {
        self.cache.prune_overrides(doc, &self.base);
        let taken = self
            .cache
            .set_link_text(doc, node, (&self.base, &self.origin), text);
        self.dirty |= taken;
        taken
    }
}

/// Fills a frame context's layout slot for one run and empties it when dropped (also on a
/// panic), so the host is reachable only while the frame's own scripts run.
struct Lease(LayoutSlot);

impl Lease {
    fn new(slot: LayoutSlot, layout: &FrameLayout) -> Lease {
        let lease = Lease(slot);
        lease.fill(layout);
        lease
    }
    fn fill(&self, layout: &FrameLayout) {
        *self.0.borrow_mut() = Some(Box::new(layout.clone()));
    }
}

impl Drop for Lease {
    fn drop(&mut self) {
        *self.0.borrow_mut() = None;
    }
}

/// What came of handing a host event to a frame's context.
pub(crate) enum Delivery {
    Done {
        /// The event was not canceled.
        allowed: bool,
        mutated: bool,
        events: Vec<ScriptEvent>,
    },
    /// The frame's parsed scripts have not run yet: deliver later.
    NotReady,
    /// The window is gone, runs no scripts, or the target node is gone.
    Gone,
}

/// Whether script changed `doc`. The changes are kept in `log` (see [`FrameScript::take_log`])
/// for the frame's next refresh, which restyles what they can have changed (see
/// `frames::FrameDoc::refresh`); the inserted subtrees are noted now (see
/// `lode_css::Transitions::note_mutations`). `log` is compacted and overflows (a full restyle)
/// like the document's own log, see `Document::compact_mutations`.
fn take_mutated(
    doc: &mut Document,
    transitions: &mut lode_css::Transitions,
    log: &mut lode_dom::MutationBatch,
) -> bool {
    let mutated = doc.has_pending_mutations();
    if mutated {
        let batch = doc.take_mutations();
        transitions.note_mutations(&batch);
        if batch.overflowed {
            log.overflowed = true;
            log.records.clear();
        } else if !log.overflowed {
            log.records.extend(batch.records);
            if log.records.len() > doc.mutation_log_cap() {
                doc.compact_mutations(log);
            }
        }
    }
    mutated
}

/// Frame documents of one page (nested ones included) that run scripts.
pub const MAX_SCRIPTED_FRAMES: usize = 16;

/// Time one pump spends starting and ticking frame scripts before the rest wait for the next.
pub(crate) const FRAME_PUMP_BUDGET: std::time::Duration = std::time::Duration::from_millis(16);

impl FrameRun {
    /// A run that starts now (the budget is counted from here, not from the pump's start: the
    /// page's own scripts ran before) as turn `turn`, where frames that last ran in turn
    /// `oldest` go first.
    pub(crate) fn new(turn: u64, oldest: u64, layout: Rc<LayoutEnv>) -> Self {
        FrameRun {
            layout,
            shared: Vec::new(),
            later: Vec::new(),
            hidden: false,
            max_touch: 0,
            online: true,
            deadline: Instant::now() + FRAME_PUMP_BUDGET,
            turn,
            oldest,
            ran_one: false,
            skipped: false,
            mutated: false,
            next_wakeup: None,
            events: Vec::new(),
        }
    }
}

/// The script side of one frame document.
pub(crate) struct FrameScript {
    pub(crate) host: ScriptHost,
    /// The frame document's sheets, for its layout host (see the module documentation).
    sheets: Rc<RefCell<FrameSheets>>,
    started: bool,
    /// A run waits for the scripts that the parser needs.
    waits: bool,
    /// The run (`FrameRun::turn`) this frame's scripts last ran in; 0 before the first.
    pub(crate) last_turn: u64,
    /// The document's changes by script since the frame's last refresh (see [`take_mutated`]).
    log: lode_dom::MutationBatch,
}

/// What one run of one frame's scripts came to.
#[derive(Default)]
pub(crate) struct OneRun {
    /// The context panicked (what a script changed is told by `frames::FrameDoc::lend`).
    pub mutated: bool,
    pub next_wakeup: Option<Instant>,
    pub events: Vec<ScriptEvent>,
}

/// What one run of the scripts of a page's frames came to.
pub(crate) struct FrameRun {
    /// What a frame's document is brought up to date with when its script asks for layout.
    pub layout: Rc<LayoutEnv>,
    /// The frames whose scripts reach other documents (see `frames::shared`): a pass only
    /// collects those that are due, in `later`, for the view to run.
    pub shared: Vec<lode_js::dom::windows::WindowId>,
    pub later: Vec<lode_js::dom::windows::WindowId>,
    pub hidden: bool,
    pub max_touch: u8,
    pub online: bool,
    /// After this, frames that have not run in this pump wait for the next one.
    pub deadline: Instant,
    /// This run's number, and the turn the frames that waited longest last ran in: those go
    /// first, so no frame starves when the budget runs out every pump.
    pub turn: u64,
    pub oldest: u64,
    /// A frame ran in this pump (the first one always may, so every pump makes progress).
    pub ran_one: bool,
    /// A frame was skipped for the deadline: the next pump must come at once.
    pub skipped: bool,
    /// The document may have changed: the frame must be styled and laid out again.
    pub mutated: bool,
    pub next_wakeup: Option<Instant>,
    /// Each frame's events with the frame document's URL (for a blocked inline script).
    pub events: Vec<(Url, ScriptEvent)>,
}

impl FrameScript {
    /// Whether a listener of the frame's context may cancel `keydown` or `keypress`
    /// ([`ScriptHost::blocks_keys`]).
    pub(crate) fn blocks_keys(&self, doc: &lode_dom::Document) -> bool {
        self.host.blocks_keys(doc)
    }

    /// Whether a listener of the frame's context may cancel a wheel
    /// ([`ScriptHost::wheel_blockers`]).
    pub(crate) fn blocks_wheel(&self, doc: &lode_dom::Document) -> bool {
        self.host
            .wheel_blockers(doc)
            .is_none_or(|nodes| !nodes.is_empty())
    }

    pub(crate) fn mouse_capture(&self) -> Option<NodeId> {
        self.host.el.as_ref()?.js().pointer_override(1)
    }

    /// What the frame's scripts asked the view for last, if anything.
    pub(crate) fn take_action(&self) -> Option<crate::script_navigation::FrameAction> {
        self.host.navigation.as_ref()?.take_action()
    }

    pub(crate) fn click_link_script(&self, doc: &lode_dom::Document, node: NodeId) -> bool {
        (self.host.navigation.as_ref()).is_some_and(|n| n.click_link_script(doc, node))
    }

    /// The URL that stands for its document, and the change of that by a fragment navigation.
    pub(crate) fn location(&self) -> Option<Url> {
        self.host.url()
    }

    pub(crate) fn moved(&self, url: &Url) -> Option<Url> {
        Some(self.host.navigation.as_ref()?.moved(url))
    }

    pub(crate) fn font_registry(&self) -> lode_js::dom::fonts::Registry {
        self.host.fonts.clone()
    }

    /// The frame document's `blob:` URL store (owned by its script Fetch host), for its image
    /// loader.
    pub(crate) fn blob_store(&self) -> Option<lode_net::blob::SharedBlobStore> {
        self.host.fetch.as_ref().map(|f| f.blob_store())
    }

    /// The policy the frame's scripts observed so far (see `ScriptHost::refresh_policy`).
    pub(crate) fn observed_csp(&self) -> (&Csp, u64) {
        (&self.host.observed_csp, self.host.observed_version)
    }

    /// See [`ScriptHost::write_frames`].
    pub(crate) fn write_frames(
        &self,
        own: lode_js::dom::windows::WindowId,
        tree: &crate::windows::Tree,
    ) -> bool {
        self.host.write_frames(own, tree)
    }

    /// Takes the document's changes by script since the last call (see [`take_mutated`]).
    pub(crate) fn take_log(&mut self) -> lode_dom::MutationBatch {
        std::mem::take(&mut self.log)
    }

    /// Whether `load` or `error` events of `<link>` and `<style>` elements wait for a run.
    pub(crate) fn sheet_events_ready(&self) -> bool {
        self.started
            && !self.host.disabled
            && self
                .sheets
                .try_borrow()
                .is_ok_and(|s| s.cache.events.is_ready())
    }

    fn take_sheet_events(&self) -> Vec<(NodeId, bool)> {
        self.sheets
            .try_borrow_mut()
            .map_or_else(|_| Vec::new(), |mut s| s.cache.events.take())
    }

    /// Gives the changes back that a run lent to the frame's document (see [`take_mutated`])
    /// and takes in those of the run. Returns whether the run changed the document.
    pub(crate) fn settle(
        &mut self,
        doc: &mut Document,
        transitions: &mut lode_css::Transitions,
        log: lode_dom::MutationBatch,
    ) -> bool {
        debug_assert!(self.log.records.is_empty() && !self.log.overflowed);
        self.log = log;
        take_mutated(doc, transitions, &mut self.log) || self.sheets_dirty()
    }

    /// Whether the frame's script waits for a rendering update to show it something: an
    /// observer's target, a font or an image.
    pub(crate) fn observes_layout(&self) -> bool {
        !self.host.disabled
            && self
                .host
                .el
                .as_ref()
                .is_some_and(|el| el.js().observes_layout(true))
    }

    /// Whether a CSSOM mutation changed a link sheet since the frame last collected its sheets.
    fn sheets_dirty(&self) -> bool {
        self.sheets.try_borrow().is_ok_and(|s| s.dirty)
    }

    /// The scripts of a frame document at `url` (what stands for it in policy checks: the
    /// parent's URL for `srcdoc`, `about:blank` and `blob:`), whose `location` says `shown`, with
    /// `origin`, under the response's (or the inherited) `header_csp`. `referrer_url` is the
    /// referrer source of the form submissions its scripts start (a `blob:` URL sends none;
    /// `net`'s transport already strips the `Referer` of its fetches then).
    pub(crate) fn new(
        window: Option<&crate::windows::WindowHandle>,
        net: &ScriptNet,
        origin: Origin,
        (url, shown, referrer_url): (Url, Url, Url),
        header_csp: Csp,
        referrer: ReferrerPolicy,
        sheets: Rc<RefCell<FrameSheets>>,
    ) -> Self {
        let mut host = ScriptHost::new(header_csp);
        host.limits = net.limits;
        let fetch = std::rc::Rc::new(ScriptFetch::new(net, origin.clone(), referrer));
        // `blob:` scripts resolve in the frame document's own store.
        host.loader = Loader::new(net, origin.clone(), referrer).map(|mut loader| {
            loader.set_blobs(fetch.blob_store());
            loader
        });
        let mut modules = Modules::new(net, origin, referrer);
        modules.set_blobs(fetch.blob_store());
        host.modules = Some(modules);
        host.fetch = Some(fetch);
        let referrer_source = (referrer_url != url).then_some(referrer_url);
        host.navigation = Some(ScriptNavigation::frame(
            (url, shown),
            referrer_source,
            referrer,
        ));
        host.windows = window.map(crate::windows::WindowHandle::context);
        host.agent = window.map(crate::windows::WindowHandle::agent);
        FrameScript {
            host,
            sheets,
            started: false,
            waits: true,
            last_turn: 0,
            log: lode_dom::MutationBatch::default(),
        }
    }

    pub(crate) fn update_visibility(
        &mut self,
        doc: &mut Document,
        layout: &FrameLayout,
        run: &FrameRun,
    ) {
        if self.started {
            // Runs the frame's `online`, `offline` and `visibilitychange` listeners: guarded as
            // `run` is.
            self.host.guarded(doc, |host, doc| {
                let lease = Lease::new(host.layout_slot(), layout);
                host.update_online(doc, run.online);
                host.update_visibility(doc, run.hidden, run.max_touch);
                drop(lease);
            });
        } else {
            self.host.online = run.online;
            self.host.configure_view(run.hidden, run.max_touch);
        }
    }

    pub(crate) fn with_fullscreen(mut self, allowed: bool) -> Self {
        self.host.fullscreen = allowed;
        self
    }
    pub(crate) fn set_environment(&mut self, environment: lode_css::Environment) {
        self.host.environment = environment;
    }
    /// Takes the parser that stopped at the document's first script. `pooled`: the runs do not
    /// wait for what comes over the network.
    pub(crate) fn with_parser(
        mut self,
        paused: Option<Box<Paused>>,
        doc: &Document,
        pooled: bool,
    ) -> Self {
        self.host.go_on_with(paused, doc);
        self.waits = !pooled;
        if pooled {
            self.host.pausing = Pausing::Always;
            if let Some(loader) = &mut self.host.loader {
                loader.wakes = true;
            }
        }
        self
    }

    /// Requests the scripts that the parser has not come to.
    pub(crate) fn preload(&mut self, scan: &crate::preload::Scan, url: &Url) {
        self.host
            .preload_modules(&scan.document, url, &scan.modules);
        if let Some(loader) = &mut self.host.loader {
            loader.preload(&scan.document, url, &scan.scripts);
        }
    }

    /// Whether the document's parser stopped before the end.
    pub(crate) fn parsing(&self) -> bool {
        self.host.parse_paused()
    }

    /// The encoding the frame's document was decoded with: what its `document.characterSet`
    /// reports and what its classic scripts fall back to.
    pub(crate) fn with_encoding(mut self, encoding: lode_html::Encoding) -> Self {
        self.host.charset = encoding.name();
        if let Some(loader) = self.host.loader.as_mut() {
            loader.set_encoding(encoding);
        }
        self
    }

    pub(crate) fn with_storage(mut self, storage: Option<Rc<crate::storage::PageStorage>>) -> Self {
        self.host.storage = storage;
        self
    }

    pub(crate) fn with_referrer(mut self, referrer: Option<Url>) -> Self {
        self.host.document_referrer = referrer;
        self
    }

    pub(crate) fn with_name(mut self, name: String) -> Self {
        self.host.window_name = name;
        self
    }

    pub(crate) fn window_name(&self) -> String {
        (self.host.el.as_ref())
            .map_or_else(|| self.host.window_name.clone(), |el| el.js().window_name())
    }

    pub(crate) fn with_modals(mut self, allowed: bool) -> Self {
        self.host.modals = allowed;
        self
    }

    /// Runs what is due in the frame's document `doc`: its parsed scripts the first time, then
    /// its loads, timers and animation frames.
    pub(crate) fn run(
        &mut self,
        doc: &mut Document,
        layout: &FrameLayout,
        now: Instant,
        viewport: lode_css::Viewport,
    ) -> OneRun {
        // A panic inside the frame's context ends scripting for this frame only (see
        // `ScriptHost::guarded`); the lease is given back while it unwinds.
        let run = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            self.run_unguarded(doc, layout, now, viewport)
        }));
        run.unwrap_or_else(|_| {
            self.host.poison_after_panic(doc);
            OneRun {
                mutated: true,
                next_wakeup: None,
                events: self.host.take_events(),
            }
        })
    }

    fn run_unguarded(
        &mut self,
        doc: &mut Document,
        layout: &FrameLayout,
        now: Instant,
        viewport: lode_css::Viewport,
    ) -> OneRun {
        self.host.set_viewport(viewport);
        let sheet_events = self.take_sheet_events();
        let lease = Lease::new(self.host.layout_slot(), layout);
        if !self.started {
            self.started = true;
            self.host.start_frame(doc);
        }
        let mut turn = Turn::Rest;
        if self.host.finishing() {
            if self.waits {
                self.host.finish_waiting(doc);
            } else {
                turn = self.host.finish_ready(doc, FRAME_PUMP_BUDGET);
            }
        }
        let tick = self.host.tick(doc, now);
        self.host.dispatch_sheet_events(doc, sheet_events);
        // The observers, and what else waits for a rendering update. What they are shown here
        // is sampled: a later update makes another run due.
        if self.observes_layout() {
            layout.sampled();
            self.host.deliver_layout(doc);
        }
        // Scripts a timer, a listener or a promise job inserted: prepared as the page prepares
        // its own after each run (`View::run_in_page`), under the frame's own policy.
        self.host.schedule_inserted(doc);
        drop(lease);
        // A load an inserted script started since the tick.
        let next_wakeup = match (tick.next_wakeup, self.host.load_deadline()) {
            (Some(a), Some(b)) => Some(a.min(b)),
            (a, b) => a.or(b),
        };
        OneRun {
            mutated: false,
            next_wakeup: if turn != Turn::Rest {
                Some(now)
            } else if self.host.disabled {
                None
            } else {
                next_wakeup
            },
            events: self.host.take_events(),
        }
    }

    /// Scripts have finished. The caller also checks resources after rendering changes.
    pub(crate) fn load_due(&self) -> bool {
        self.started
            && !self.host.finishing()
            && !self.host.load_fired
            && !self.host.disabled
            && self.host.pending_loads() == 0
            && !self.log.overflowed
            && self.log.records.is_empty()
            && !self.sheets_dirty()
    }

    /// Dispatches `load` and `pageshow` once the frame and its resources are ready.
    pub(crate) fn fire_load(
        &mut self,
        doc: &mut Document,
        layout: &FrameLayout,
        viewport: lode_css::Viewport,
        one: &mut OneRun,
    ) {
        debug_assert!(self.load_due());
        let fired = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            self.host.set_viewport(viewport);
            let sheet_events = self.take_sheet_events();
            let lease = Lease::new(self.host.layout_slot(), layout);
            self.host.dispatch_sheet_events(doc, sheet_events);
            self.host.load_fired = true;
            self.host.set_ready(doc, lode_js::dom::ReadyState::Complete);
            self.host.dispatch(
                doc,
                HostTarget::Window,
                &HostEvent::new("load", false, false),
            );
            self.host.dispatch(
                doc,
                HostTarget::Window,
                &HostEvent::new("pageshow", false, false),
            );
            self.host.schedule_inserted(doc);
            drop(lease);
        }));
        if fired.is_err() {
            self.host.poison_after_panic(doc);
        }
        one.mutated |= fired.is_err();
        one.next_wakeup = if self.host.disabled {
            None
        } else {
            // A load an inserted script started.
            match (one.next_wakeup, self.host.load_deadline()) {
                (Some(a), Some(b)) => Some(a.min(b)),
                (a, b) => a.or(b),
            }
        };
        one.events.extend(self.host.take_events());
    }

    /// Dispatches a host event (a `message`, an iframe's `load`) in the frame's context.
    pub(crate) fn deliver(
        &mut self,
        doc: &mut Document,
        layout: &FrameLayout,
        target: HostTarget,
        event: &HostEvent,
    ) -> Delivery {
        if self.host.disabled {
            return Delivery::Gone;
        }
        if !self.started {
            return Delivery::NotReady;
        }
        if let HostTarget::Node(id) = target
            && doc.get(id).is_none()
        {
            return Delivery::Gone;
        }
        let allowed = self.host.guarded(doc, |host, doc| {
            let lease = Lease::new(host.layout_slot(), layout);
            let allowed = host.dispatch(doc, target, event);
            host.schedule_inserted(doc);
            drop(lease);
            allowed
        });
        Delivery::Done {
            allowed: allowed.unwrap_or(true),
            mutated: false,
            events: self.host.take_events(),
        }
    }

    /// The frame's first run, script loads and load event block page load.
    /// Include worker activity only when reporting work to the embedder.
    pub(crate) fn pending(&self, kind: crate::script::Pending) -> usize {
        let unfinished = !self.started || (!self.host.load_fired && !self.host.disabled);
        self.host.pending_tasks(kind) + usize::from(unfinished)
    }

    /// The parsed scripts have not run yet: the next pump must come at once.
    pub(crate) fn unstarted(&self) -> bool {
        !self.started
    }

    /// Gives up every script load of the frame (`View::stop`).
    pub(crate) fn cancel(&mut self, doc: &mut Document) {
        self.host.cancel_loads(doc);
        self.host.guarded(doc, |host, doc| host.abandon_parse(doc));
    }
}
