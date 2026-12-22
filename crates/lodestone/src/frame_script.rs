//! Scripts of `<iframe>` documents: a separate script context per frame document.
//!
//! A frame document with scripting gets its own [`ScriptHost`] and so its own JavaScript
//! context, event loop, module map and loaders, created for the frame's origin (see
//! `frames::FrameDoc::origin`). No object crosses two contexts: a frame's script sees only its
//! own `document` and `window`, other windows are stubs that can only be posted to (see the
//! `windows` module), and there is no `contentDocument`.
//!
//! # When frame scripts run
//!
//! A frame document is built while the page's frames are synchronised, which can happen in the
//! middle of a page script (a forced layout). A script must never run inside another one, so the
//! frame is parsed with the scripting flag on (its `noscript` content is not rendered) and the
//! parser only records its `script` elements. The first [`crate::View::pump`] after the build
//! runs them in document order, each as if the parser had just reached it (parser-blocking
//! external scripts are waited for, `defer` scripts and modules run after them), then dispatches
//! `DOMContentLoaded` and, once its scripts, sheets, images and fonts settle, `load` at the frame's
//! `window`. A frame script therefore sees the whole frame document, not the part parsed before
//! it. Later pumps run the frame's timers and animation frames. Scripts these (or a delivered event)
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
//! frame's URL (the parent's for `srcdoc`, `about:blank` and `blob:`). A navigation a frame script asks
//! for (`location.href = ...`, `history.back()`) is dropped; a `javascript:` URL throws. A form
//! submission (`form.submit()`, `requestSubmit()`) is planned in the frame and carried out by
//! the view at the next pump under the frame's `allow-forms`, CSP `form-action` and target
//! rules, as without user activation (the view only with plain `allow-top-navigation`, or from
//! an unsandboxed frame same-origin with the page; see the `submit` module). A frame has no storage or `document.cookie`, its requests carry the top-level
//! page's URL (third-party cookies are blocked for them). Pointer and key input inside a frame is
//! dispatched in the frame's own context, never the page's (see the `dom_events` module).
//!
//! # The frame's layout host
//!
//! While a frame's scripts run (the first run, later runs and delivered events) the frame
//! context's layout slot holds a [`FrameLayout`]: it answers only the CSSOM reads and
//! mutations of the frame document's own `<link>` sheets, from the frame's own sheet cache
//! ([`FrameSheets`]), with the frame document's origin, under the rules of
//! `SheetCache::readable_link_text` and `SheetCache::set_link_text` (the page's). It holds
//! nothing of the page or of another frame, and the document it reads is the one the query
//! passes in, the frame context's own. Every other query (geometry, computed style, hit
//! testing, scrolling, canvas images, font rules) throws `InvalidStateError`, as without a
//! host. Outside a run the slot is empty.

use std::cell::RefCell;
use std::rc::Rc;
use std::time::Instant;

use lode_dom::{Document, NodeId};
use lode_js::dom::{HostEvent, HostTarget};
use lode_js::{LayoutError, LayoutHost, LayoutSlot, Pseudo};
use lode_net::{Csp, Origin, ReferrerPolicy, Url};

use crate::{
    net::ScriptNet,
    script::{ScriptEvent, ScriptHost},
    script_fetch::ScriptFetch,
    script_loader::Loader,
    script_modules::Modules,
    script_navigation::ScriptNavigation,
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
    /// (see `frames::FrameDoc::refresh`).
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
}

/// The layout host of a frame context while its scripts run; see the module documentation.
struct FrameLayout(Rc<RefCell<FrameSheets>>);

fn no_layout() -> LayoutError {
    LayoutError::Unavailable("layout information is only available while a script runs".into())
}

impl LayoutHost for FrameLayout {
    fn font_rules(&mut self, _: &mut Document) -> Result<Vec<lode_css::FontFaceRule>, LayoutError> {
        Err(no_layout())
    }
    fn canvas_image(
        &mut self,
        _: &mut Document,
        _: NodeId,
    ) -> Result<Option<(std::sync::Arc<lode_image::DecodedImage>, bool)>, LayoutError> {
        Err(no_layout())
    }
    fn link_sheet_text(
        &mut self,
        doc: &mut Document,
        node: NodeId,
    ) -> Result<Option<String>, LayoutError> {
        let mut s = self.0.try_borrow_mut().map_err(|_| no_layout())?;
        let FrameSheets {
            cache,
            base,
            origin,
            ..
        } = &mut *s;
        cache.prune_overrides(doc, base);
        Ok(cache
            .readable_link_text(doc, node, base, origin)
            .map(|t| t.to_string()))
    }
    fn set_link_sheet_text(
        &mut self,
        doc: &mut Document,
        node: NodeId,
        text: &str,
    ) -> Result<bool, LayoutError> {
        let mut s = self.0.try_borrow_mut().map_err(|_| no_layout())?;
        let FrameSheets {
            cache,
            base,
            origin,
            dirty,
        } = &mut *s;
        cache.prune_overrides(doc, base);
        let taken = cache.set_link_text(doc, node, (base, origin), text);
        *dirty |= taken;
        Ok(taken)
    }
    fn bounding_rect(&mut self, _: &mut Document, _: NodeId) -> Result<[f64; 4], LayoutError> {
        Err(no_layout())
    }
    fn geometry(
        &mut self,
        _: &mut Document,
        _: Option<NodeId>,
        _: bool,
    ) -> Result<lode_js::Geometry, LayoutError> {
        Err(no_layout())
    }
    fn visible_part(
        &mut self,
        _: &mut Document,
        _: NodeId,
        _: Option<NodeId>,
    ) -> Result<lode_js::VisiblePart, LayoutError> {
        Err(no_layout())
    }
    fn hits(&mut self, _: &mut Document, _: f32, _: f32) -> Result<Vec<NodeId>, LayoutError> {
        Err(no_layout())
    }
    fn text_rects(
        &mut self,
        _: &mut Document,
        _: NodeId,
        _: [usize; 2],
    ) -> Result<Vec<[f64; 4]>, LayoutError> {
        Err(no_layout())
    }
    fn client_rects(&mut self, _: &mut Document, _: NodeId) -> Result<Vec<[f64; 4]>, LayoutError> {
        Err(no_layout())
    }
    fn scroll_to(
        &mut self,
        _: &mut Document,
        _: Option<NodeId>,
        _: [f32; 2],
        _: Option<bool>,
    ) -> Result<(), LayoutError> {
        Err(no_layout())
    }
    fn computed_value(
        &mut self,
        _: &mut Document,
        _: NodeId,
        _: Pseudo,
        _: &str,
    ) -> Result<Option<String>, LayoutError> {
        Err(no_layout())
    }
}

/// Fills a frame context's layout slot for one run and empties it when dropped (also on a
/// panic), so the host is reachable only while the frame's own scripts run.
struct Lease(LayoutSlot);

impl Lease {
    fn new(slot: LayoutSlot, sheets: &Rc<RefCell<FrameSheets>>) -> Lease {
        let lease = Lease(slot);
        lease.fill(sheets);
        lease
    }
    fn fill(&self, sheets: &Rc<RefCell<FrameSheets>>) {
        *self.0.borrow_mut() = Some(Box::new(FrameLayout(sheets.clone())));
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
/// `lode_css::Transitions::note_mutations`). `log` holds at most the document's mutation log cap
/// of records; past it, it overflows like the document's own log (a full restyle).
fn take_mutated(
    doc: &mut Document,
    transitions: &mut lode_css::Transitions,
    log: &mut lode_dom::MutationBatch,
) -> bool {
    let mutated = doc.has_pending_mutations();
    if mutated {
        let batch = doc.take_mutations();
        transitions.note_mutations(&batch);
        if batch.overflowed || log.records.len() + batch.records.len() > doc.mutation_log_cap() {
            log.overflowed = true;
            log.records.clear();
        } else if !log.overflowed {
            log.records.extend(batch.records);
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
    pub(crate) fn new(turn: u64, oldest: u64) -> Self {
        FrameRun {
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

/// A parser-inserted `script` element and where its text starts in the document's source.
pub(crate) type ParsedScript = (NodeId, Option<lode_html::ScriptStart>);

/// The script side of one frame document.
pub(crate) struct FrameScript {
    host: ScriptHost,
    /// The frame document's sheets, for its layout host (see the module documentation).
    sheets: Rc<RefCell<FrameSheets>>,
    /// The parser-inserted `script` elements in document order, with where their text starts,
    /// until the first run.
    parsed: Vec<ParsedScript>,
    started: bool,
    /// The run (`FrameRun::turn`) this frame's scripts last ran in; 0 before the first.
    pub(crate) last_turn: u64,
    /// The document's changes by script since the frame's last refresh (see [`take_mutated`]).
    log: lode_dom::MutationBatch,
}

/// What one run of one frame's scripts came to.
#[derive(Default)]
pub(crate) struct OneRun {
    pub mutated: bool,
    pub next_wakeup: Option<Instant>,
    pub events: Vec<ScriptEvent>,
}

/// What one run of the scripts of a page's frames came to.
pub(crate) struct FrameRun {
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

    pub(crate) fn mouse_capture(&self) -> Option<NodeId> {
        self.host.el.as_ref()?.js().pointer_override(1)
    }

    /// The form submission the frame's scripts queued, if any.
    pub(crate) fn take_submit(&self) -> Option<crate::submit::Plan> {
        self.host.navigation.as_ref()?.take_submit()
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

    /// Whether a CSSOM mutation changed a link sheet since the frame last collected its sheets.
    fn sheets_dirty(&self) -> bool {
        self.sheets.try_borrow().is_ok_and(|s| s.dirty)
    }

    /// The scripts of a frame document at `url` (what stands for it in policy checks, also what
    /// its `location` reports: the parent's URL for `srcdoc`, `about:blank` and `blob:`) with
    /// `origin`, under the response's (or the inherited) `header_csp`. `referrer_url` is the
    /// referrer source of the form submissions its scripts start (a `blob:` URL sends none;
    /// `net`'s transport already strips the `Referer` of its fetches then).
    pub(crate) fn new(
        windows: Option<std::rc::Rc<dyn lode_js::dom::windows::WindowsHost>>,
        net: &ScriptNet,
        origin: Origin,
        (url, referrer_url): (Url, Url),
        header_csp: Csp,
        referrer: ReferrerPolicy,
        (parsed, sheets): (Vec<ParsedScript>, Rc<RefCell<FrameSheets>>),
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
        host.navigation = Some(ScriptNavigation::frame(url, referrer_source, referrer));
        host.windows = windows;
        FrameScript {
            host,
            sheets,
            parsed,
            started: false,
            last_turn: 0,
            log: lode_dom::MutationBatch::default(),
        }
    }

    pub(crate) fn update_visibility(&mut self, doc: &mut Document, run: &FrameRun) {
        if self.started {
            // Runs the frame's `online`, `offline` and `visibilitychange` listeners: guarded as
            // `run` is.
            self.host.guarded(doc, |host, doc| {
                host.update_online(doc, run.online);
                host.update_visibility(doc, run.hidden, run.max_touch);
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
    /// The encoding the frame's document was decoded with: what its `document.characterSet`
    /// reports and what its classic scripts fall back to.
    pub(crate) fn with_encoding(mut self, encoding: lode_html::Encoding) -> Self {
        self.host.charset = encoding.name();
        if let Some(loader) = self.host.loader.as_mut() {
            loader.set_encoding(encoding);
        }
        self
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
        transitions: &mut lode_css::Transitions,
        now: Instant,
        viewport: lode_css::Viewport,
    ) -> OneRun {
        // A panic inside the frame's context ends scripting for this frame only (see
        // `ScriptHost::guarded`); the lease is given back while it unwinds.
        let run = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            self.run_unguarded(doc, &mut *transitions, now, viewport)
        }));
        run.unwrap_or_else(|_| {
            self.host.poison_after_panic(doc);
            take_mutated(doc, transitions, &mut self.log);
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
        transitions: &mut lode_css::Transitions,
        now: Instant,
        viewport: lode_css::Viewport,
    ) -> OneRun {
        self.host.set_viewport(viewport);
        let sheet_events = self.take_sheet_events();
        let lease = Lease::new(self.host.layout_slot(), &self.sheets);
        if !self.started {
            self.started = true;
            // What the parser made of each script, before the first of them runs.
            for &(id, start) in &self.parsed {
                self.host.note_parsed(doc, id, start);
            }
            for (id, start) in std::mem::take(&mut self.parsed) {
                if self.host.disabled {
                    break;
                }
                self.host.script_ended(doc, id, start);
            }
            self.host.finish(doc);
            // `finish` empties the slot (it ends the parse's host): fill it again.
            lease.fill(&self.sheets);
        }
        let tick = self.host.tick(doc, now);
        self.host.dispatch_sheet_events(doc, sheet_events);
        if self
            .host
            .el
            .as_ref()
            .is_some_and(|el| el.js().pending_fonts())
        {
            self.host.deliver_layout(doc);
        }
        // Scripts a timer, a listener or a promise job inserted: prepared as the page prepares
        // its own after each run (`View::run_in_page`), under the frame's own policy.
        self.host.schedule_inserted(doc);
        drop(lease);
        let mutated = take_mutated(doc, transitions, &mut self.log) || self.sheets_dirty();
        // A load an inserted script started since the tick.
        let next_wakeup = match (tick.next_wakeup, self.host.load_deadline()) {
            (Some(a), Some(b)) => Some(a.min(b)),
            (a, b) => a.or(b),
        };
        OneRun {
            mutated,
            next_wakeup: if self.host.disabled {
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
        transitions: &mut lode_css::Transitions,
        viewport: lode_css::Viewport,
        one: &mut OneRun,
    ) {
        debug_assert!(self.load_due());
        let fired = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            self.host.set_viewport(viewport);
            let sheet_events = self.take_sheet_events();
            let lease = Lease::new(self.host.layout_slot(), &self.sheets);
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
        one.mutated |=
            fired.is_err() || take_mutated(doc, transitions, &mut self.log) || self.sheets_dirty();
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
        transitions: &mut lode_css::Transitions,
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
        let sheets = &self.sheets;
        let allowed = self.host.guarded(doc, |host, doc| {
            let lease = Lease::new(host.layout_slot(), sheets);
            let allowed = host.dispatch(doc, target, event);
            host.schedule_inserted(doc);
            drop(lease);
            allowed
        });
        Delivery::Done {
            allowed: allowed.unwrap_or(true),
            mutated: take_mutated(doc, transitions, &mut self.log) || self.sheets_dirty(),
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
    }
}
