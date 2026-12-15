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
//! `DOMContentLoaded` and, once its script loads are done, `load` at the frame's `window`. A
//! frame script therefore sees the whole frame document, not the part parsed before it. Later
//! pumps run the frame's timers and animation frames. One pump spends about 16 ms on frame
//! scripts; the frames it does not reach run at the next pump, which comes at once.
//!
//! # Limits and what a frame has
//!
//! A page runs scripts in at most [`MAX_SCRIPTED_FRAMES`] frame documents (later frames render
//! without scripting). Each frame context has the per-document limits of a page (script count,
//! bytes, time, console messages), counted separately; a runaway script ends scripting for its
//! own frame only. A frame context has `console`, the DOM, events, timers, `fetch()` (for a
//! tuple origin), classic and module scripts, and a `location` and `history` that read the
//! frame's URL (the parent's for `srcdoc` and `about:blank`). A navigation a frame script asks
//! for (`location.href = ...`, `history.back()`, `form.submit()`) is dropped; a `javascript:`
//! URL throws. A frame has no storage or `document.cookie`, its requests carry the top-level
//! page's URL (third-party cookies are blocked for them). Pointer and key input inside a frame is
//! dispatched in the frame's own context, never the page's (see the `dom_events` module).

use std::time::Instant;

use lode_dom::{Document, NodeId};
use lode_js::dom::{HostEvent, HostTarget};
use lode_net::{Csp, Origin, ReferrerPolicy, Url};

use crate::{
    net::ScriptNet,
    script::{ScriptEvent, ScriptHost},
    script_fetch::ScriptFetch,
    script_loader::Loader,
    script_modules::Modules,
    script_navigation::ScriptNavigation,
};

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

/// Whether script changed `doc`; the frame is then styled and laid out from scratch (the log
/// only says that it changed).
fn take_mutated(doc: &mut Document) -> bool {
    let mutated = doc.has_pending_mutations();
    if mutated {
        doc.take_mutations();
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
    host: ScriptHost,
    /// The parser-inserted `script` elements in document order, until the first run.
    parsed: Vec<NodeId>,
    started: bool,
    /// The run (`FrameRun::turn`) this frame's scripts last ran in; 0 before the first.
    pub(crate) last_turn: u64,
}

/// What one run of one frame's scripts came to.
pub(crate) struct OneRun {
    pub mutated: bool,
    /// The frame's `load` event fired in this run.
    pub loaded: bool,
    pub next_wakeup: Option<Instant>,
    pub events: Vec<ScriptEvent>,
}

/// What one run of the scripts of a page's frames came to.
pub(crate) struct FrameRun {
    pub hidden: bool,
    pub max_touch: u8,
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
    pub(crate) fn font_registry(&self) -> lode_js::dom::fonts::Registry {
        self.host.fonts.clone()
    }

    /// The scripts of a frame document at `url` (what stands for it in policy checks, also what
    /// its `location` reports: the parent's URL for `srcdoc` and `about:blank`) with
    /// `origin`, under the response's (or the inherited) `header_csp`.
    pub(crate) fn new(
        windows: Option<std::rc::Rc<dyn lode_js::dom::windows::WindowsHost>>,
        net: &ScriptNet,
        origin: Origin,
        url: Url,
        header_csp: Csp,
        referrer: ReferrerPolicy,
        parsed: Vec<NodeId>,
    ) -> Self {
        let mut host = ScriptHost::new(header_csp);
        host.loader = Loader::new(net, origin.clone(), referrer);
        host.modules = Some(Modules::new(net, origin.clone(), referrer));
        host.fetch = Some(std::rc::Rc::new(ScriptFetch::new(net, origin, referrer)));
        host.navigation = Some(ScriptNavigation::inert(url));
        host.windows = windows;
        FrameScript {
            host,
            parsed,
            started: false,
            last_turn: 0,
        }
    }

    pub(crate) fn update_visibility(&mut self, doc: &mut Document, run: &FrameRun) {
        if self.started {
            self.host.update_visibility(doc, run.hidden, run.max_touch);
        } else {
            self.host.configure_view(run.hidden, run.max_touch);
        }
    }

    pub(crate) fn with_fullscreen(mut self, allowed: bool) -> Self {
        self.host.fullscreen = allowed;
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
        now: Instant,
        viewport: lode_css::Viewport,
    ) -> OneRun {
        self.host.set_viewport(viewport);
        if !self.started {
            self.started = true;
            for id in std::mem::take(&mut self.parsed) {
                if self.host.disabled {
                    break;
                }
                self.host.script_ended(doc, id);
            }
            self.host.finish(doc);
        }
        let tick = self.host.tick(doc, now);
        if self
            .host
            .el
            .as_ref()
            .is_some_and(|el| el.js().pending_fonts())
        {
            self.host.deliver_layout(doc);
        }
        let mut loaded = false;
        if !self.host.load_fired && !self.host.disabled && self.host.pending_loads() == 0 {
            self.host.load_fired = true;
            self.host.set_ready(doc, lode_js::dom::ReadyState::Complete);
            loaded = true;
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
        }
        let mutated = take_mutated(doc);
        OneRun {
            mutated,
            loaded,
            next_wakeup: if self.host.disabled {
                None
            } else {
                tick.next_wakeup
            },
            events: self.host.take_events(),
        }
    }

    /// Dispatches a host event (a `message`, an iframe's `load`) in the frame's context.
    pub(crate) fn deliver(
        &mut self,
        doc: &mut Document,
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
        let allowed = self.host.dispatch(doc, target, event);
        Delivery::Done {
            allowed,
            mutated: take_mutated(doc),
            events: self.host.take_events(),
        }
    }

    /// Work that holds the page's `LoadFinished`: the first run, script and module loads, and
    /// the frame's `load` event.
    pub(crate) fn pending(&self) -> usize {
        let unfinished = !self.started || (!self.host.load_fired && !self.host.disabled);
        self.host.pending_loads() + usize::from(unfinished)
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
