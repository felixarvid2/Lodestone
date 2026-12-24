//! The page's script event loop, driven by [`View::pump`](crate::View::pump) (D16, "timers and the
//! frame loop").
//!
//! # The clock
//!
//! The loop's clock is the time since the page's **time origin**, taken from the `now: Instant`
//! the embedder passes to `pump`: the origin is the `now` of the first `pump` after the page was
//! committed (like the clock of a declarative refresh), so `setTimeout(f, 100)` set by a script
//! of the page fires when a `pump` is called with `now` at or after the origin plus 100 ms. A
//! `now` earlier than the origin counts as the origin; the loop's clock never goes backwards. The
//! wall clock is read once, at the origin, for `performance.timeOrigin`.
//! `performance.now()` is that clock coarsened to 100 microseconds
//! ([`lode_js::event_loop::PERFORMANCE_RESOLUTION_US`]); before the first pump it reads 0, so a
//! script of the parse sees 0.
//!
//! # What one `pump` runs
//!
//! In order, inside the page's document lease (see the `script` module):
//!
//! 1. **Tasks and timers** that are due, oldest first, each under the usual per-task limits
//!    (loop iterations, recursion, stack, 1 s deadline, microtask caps) and followed by its
//!    microtask checkpoint. The loop stops starting tasks after [`TICK_BUDGET`] of wall-clock
//!    time or [`MAX_TASKS_PER_PUMP`] tasks; what is left waits for the next `pump`, and
//!    `PumpStatus::next_wakeup` is then `now`, so an embedder that sleeps until the wakeup calls
//!    again at once.
//! 2. **An animation frame**, if `requestAnimationFrame` callbacks are queued, no task is left
//!    over, and the last frame was at least [`FRAME_INTERVAL`] (1/60 s) of `now` ago: every
//!    callback queued before the frame runs once with the frame's `DOMHighResTimeStamp`;
//!    callbacks queued while it runs wait for the next frame (at least [`FRAME_INTERVAL`]
//!    later). A frame is cut short after [`TICK_BUDGET`] too; the callbacks left run first in
//!    the next one. While callbacks are queued `next_wakeup` is when the next frame may run;
//!    with none queued no frame is scheduled at all.
//! 3. The rendering update of `pump` (restyle, relayout, display list), which sees what 1 and 2
//!    changed. So a timer's DOM change is **painted by the same `pump`** (a `FrameInvalidated`
//!    event is queued and [`PumpStatus::wants_frame`](crate::PumpStatus::wants_frame) is true);
//!    the embedder then calls `render`.
//!
//! An embedder drives frames by calling `pump` with the current time whenever the waker fires or
//! `next_wakeup` is reached (for example on every display refresh while `next_wakeup` is set).
//! `View::render` alone never runs a callback: it only draws what `pump` prepared.
//!
//! # Errors and runaways
//!
//! An uncaught error of a task, a promise rejection nobody handled by the end of the task
//! ("Uncaught (in promise) ...") and a limit error become [`ViewEvent::ScriptError`]s, at most
//! [`MAX_TASK_ERRORS`](crate::script::MAX_TASK_ERRORS) per page (then one "dropped" message).
//! The loop-iteration limit, the deadline, a microtask cap and a poisoned context end scripting
//! for the page like a parse-time runaway ("...; scripting is disabled for this page"): nothing
//! runs afterwards, timers included. Recursion, stack and ordinary errors only fail their task.
//!
//! # Lifetime
//!
//! The loop belongs to the page ([`ScriptHost`]). Navigating away drops the page and with it
//! every timer and callback: nothing of an old page runs again. `View::stop` does **not** stop
//! timers or frames (as in browsers: it cancels loading only). A page that is not the current
//! one and a page without `EngineConfig::scripting` have no loop. An `<iframe>` document with
//! scripts has a loop of its own (the `frame_script` module), driven by the same pump.
//!
//! [`ViewEvent::ScriptError`]: crate::ViewEvent::ScriptError

use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use lode_dom::Document;
use lode_js::JsError;

use crate::script::{Lease, ScriptHost};

/// Wall-clock time one `pump` may spend starting script tasks, and again in an animation frame.
/// A task that began inside the budget runs to its own limits, so a pump can take longer by one
/// task (at most the 1 s deadline).
pub(crate) const TICK_BUDGET: Duration = Duration::from_millis(16);
/// Wall-clock time one `pump` may spend starting deferred scripts. Longer than a task's: each
/// pump between them may lay the page out and paint it.
pub(crate) const FINISH_BUDGET: Duration = Duration::from_millis(50);
/// Tasks one `pump` starts at most, whatever the time.
pub(crate) const MAX_TASKS_PER_PUMP: usize = 100;
/// Shortest time between two animation frames of a page (60 frames per second), on the `now` the
/// embedder passes to `pump`.
pub(crate) const FRAME_INTERVAL: Duration = Duration::from_micros(16_666);

/// The clock and the frame pacing of a page's loop.
#[derive(Debug, Default)]
pub(crate) struct Timing {
    /// The `now` of the first pump after the commit: zero of the loop's clock.
    origin: Option<Instant>,
    /// The `now` of the last animation frame.
    last_frame: Option<Instant>,
    /// Let a due timer or script run between successive stream notifications.
    after_stream: bool,
}

/// What a script turn left to do.
#[derive(Debug, Default, PartialEq, Eq)]
pub(crate) struct Tick {
    /// When the loop wants a pump again (a timer, a frame, or leftover work), `None` if never.
    pub(crate) next_wakeup: Option<Instant>,
    /// A task or frame callback ran (the document may have changed).
    pub(crate) ran: bool,
}

/// What a task reported.
enum Outcome {
    Failure { error: JsError, poisoned: bool },
    Rejection(String),
}

/// The wall clock, for `performance.timeOrigin`: when the clock of the page's loop starts.
pub(crate) fn wall_clock_ms() -> f64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0.0, |d| d.as_secs_f64() * 1000.0)
}

impl ScriptHost {
    /// Runs the due tasks and, if it is time, one animation frame of this page (see the module
    /// documentation) with `doc` leased to the context. Does nothing for a page whose scripting
    /// ended or that never ran a script.
    pub(crate) fn tick(&mut self, doc: &mut Document, now: Instant) -> Tick {
        let mut tick = Tick {
            ran: self.run_async(doc, TICK_BUDGET),
            next_wakeup: self.load_deadline(),
        };
        if self.disabled {
            return tick;
        }
        let cell = self.cell.clone();
        let Some(el) = self.el.as_mut() else {
            return tick;
        };
        if el.is_poisoned() {
            return tick;
        }
        let origin = *self.timing.origin.get_or_insert_with(|| {
            let zero = el.start_clock(now);
            if zero == now {
                el.set_time_origin(wall_clock_ms());
            }
            el.js_mut().set_timeline_origin(zero);
            zero
        });
        let micros = now.saturating_duration_since(origin).as_micros();
        el.set_time_micros(u64::try_from(micros).unwrap_or(u64::MAX));
        // Network times land on the clock that has just started; the flush below delivers them
        // to observers in this pump.
        let modules = self.modules.as_mut().map(|m| &mut m.timings);
        for list in [Some(&mut self.pending_timings), modules]
            .into_iter()
            .flatten()
        {
            for record in list.drain(..) {
                el.js_mut().record_resource(record);
            }
        }
        if let Some(fetch) = &self.fetch {
            fetch.retry_sources(doc, now);
        }

        let mut outcomes = Vec::new();
        let mut note = |el: &mut lode_js::EventLoop, result: Result<_, JsError>| {
            if let Err(error) = result {
                outcomes.push(Outcome::Failure {
                    error,
                    poisoned: el.is_poisoned(),
                });
            }
            outcomes.extend(
                el.take_unhandled_rejections()
                    .into_iter()
                    .map(Outcome::Rejection),
            );
        };
        let start = Instant::now();
        let mut more_now = false;
        {
            let observed = doc.has_observations() || doc.has_detail_toggles();
            let _lease = Lease::new(&cell, doc);
            if let Some(result) = el
                .js_mut()
                .flush_policy_batch(self.reports.take(), self.document_status)
            {
                tick.ran = true;
                note(el, result);
            }
            if !el.is_poisoned()
                && let Some(result) = el.js_mut().flush_cookie_changes()
            {
                tick.ran = true;
                note(el, result);
            }
            if !el.is_poisoned()
                && let Some(result) = el.js_mut().flush_timeline()
            {
                tick.ran = true;
                note(el, result);
            }
            if observed {
                let result = el.js_mut().flush_observers();
                tick.ran = true;
                note(el, result);
            }
            if !el.is_poisoned()
                && let Some(result) = el.js_mut().dispatch_viewport_changes()
            {
                tick.ran = true;
                note(el, result);
            }
            let mut started = 0usize;
            while !el.is_poisoned() {
                // At least one task per pump: the flushes above count against the budget, and
                // under load they alone can use it up, so a due timer would wait for a pump
                // that may not come.
                if started >= MAX_TASKS_PER_PUMP || (started > 0 && start.elapsed() >= TICK_BUDGET)
                {
                    // Out of budget: is there anything left that is due?
                    more_now = self.fetch.as_ref().is_some_and(|f| f.has_ready())
                        || el.queued_tasks() > 0
                        || el.next_timer_due().is_some_and(|d| d <= el.now());
                    break;
                }
                let task = match self.fetch.as_ref().and_then(|f| f.next()) {
                    Some(crate::script_fetch::Task::Progress(progress)) => {
                        el.deliver_fetch_progress(progress).ok()
                    }
                    Some(crate::script_fetch::Task::Done(done)) => {
                        let outcome = el.deliver_fetch(done).ok();
                        if !el.is_poisoned()
                            && let Some(result) = el.js_mut().flush_timeline()
                        {
                            note(el, result)
                        }
                        outcome
                    }
                    None if std::mem::take(&mut self.timing.after_stream)
                        && let Some(task) = el.run_next_task() =>
                    {
                        Some(task)
                    }
                    None => match self.fetch.as_ref().and_then(|f| f.next_source(now)) {
                        Some(task) => {
                            self.timing.after_stream = true;
                            el.deliver_event_source(task).ok()
                        }
                        None => match self.fetch.as_ref().and_then(|f| f.next_socket()) {
                            Some(task) => {
                                self.timing.after_stream = true;
                                el.deliver_socket(task).ok()
                            }
                            None => el.run_next_task(),
                        },
                    },
                };
                let Some(report) = task else { break };
                started += 1;
                tick.ran = true;
                note(el, report.result);
            }
            let frame_due = self
                .timing
                .last_frame
                .is_none_or(|last| now >= last + FRAME_INTERVAL);
            if (!more_now || el.has_scheduler_work())
                && !el.is_poisoned()
                && frame_due
                && !self.hidden
                && el.has_animation_callbacks()
            {
                self.timing.last_frame = Some(now);
                let budget = TICK_BUDGET.saturating_sub(start.elapsed());
                for report in el.run_animation_frame_within(Some(budget)) {
                    tick.ran = true;
                    note(el, report.result);
                }
            }
        }

        if !el.is_poisoned() {
            // Work that is due now (a cut-short pump), else the earliest timer and frame.
            let clock_ms = el.now();
            let timer_due = el.next_timer_due();
            if more_now || el.queued_tasks() > 0 || timer_due.is_some_and(|d| d <= clock_ms) {
                tick.next_wakeup = Some(now);
            } else if let Some(due) = timer_due {
                tick.next_wakeup = Some(origin + Duration::from_millis(due));
            }
            if let Some(due) = self.fetch.as_ref().and_then(|f| f.next_retry()) {
                tick.next_wakeup = Some(tick.next_wakeup.map_or(due, |w| w.min(due)));
            }
            if !self.hidden && el.has_animation_callbacks() {
                let frame_at = self
                    .timing
                    .last_frame
                    .map_or(now, |last| (last + FRAME_INTERVAL).max(now));
                tick.next_wakeup = Some(tick.next_wakeup.map_or(frame_at, |w| w.min(frame_at)));
            }
        }

        let reports = el.js_mut().take_event_reports();
        self.report_events(reports);
        for outcome in outcomes {
            match outcome {
                Outcome::Failure { error, poisoned } => self.report_failure(error, poisoned, true),
                Outcome::Rejection(message) => self
                    .out
                    .task_error(format!("Uncaught (in promise) {message}")),
            }
        }
        if let Some(deadline) = self.load_deadline() {
            tick.next_wakeup = Some(tick.next_wakeup.map_or(deadline, |at| at.min(deadline)));
        }
        if self.disabled {
            tick.next_wakeup = None;
        }
        tick
    }
}

impl crate::View {
    /// Idle callbacks run after layout observers and the rendering flush.
    pub(crate) fn idle_scripts(&mut self, end: Instant) -> bool {
        let waiting = self
            .page
            .as_ref()
            .and_then(|p| p.script.as_ref())
            .filter(|h| !h.disabled)
            .and_then(|h| h.el.as_ref())
            .is_some_and(|el| !el.is_poisoned() && el.js().pending_idle());
        if !waiting {
            return false;
        }
        self.run_in_page(|host, doc| {
            let Some(el) = host.el.as_mut() else {
                return false;
            };
            let (result, reports) = {
                let _lease = Lease::new(&host.cell, doc);
                let result = el.js_mut().deliver_idle(end);
                (result, el.js_mut().take_event_reports())
            };
            let poisoned = el.is_poisoned();
            host.report_events(reports);
            if let Err(error) = result {
                host.report_failure(error, poisoned, true);
            }
            !poisoned
        })
        .unwrap_or(false)
    }

    /// Coalesce scroll changes, keeping further batches for the next turn.
    pub(crate) fn post_layout_scripts(&mut self) -> bool {
        use lode_js::dom::{HostEvent, HostTarget};
        let Some(p) = self.page.as_mut() else {
            return false;
        };
        let place = p.place(&self.counters, self.scroll_y);
        let Some(host) = p.script.as_mut().filter(|h| !h.disabled && h.el.is_some()) else {
            return false;
        };
        let moved = host.observed_place.as_ref() != Some(&place);
        let old = &mut host.reported_scroll;
        let viewport = old.y != self.scroll_y || old.x != p.scroll_x;
        old.x = p.scroll_x;
        old.y = self.scroll_y;
        let mut changed = Vec::new();
        if old.offsets != p.offsets {
            old.offsets.retain(|id, _| p.scrollers.contains_key(id));
            for &id in &p.scroll_order {
                let current = p.offsets.get(&id).copied().unwrap_or_default();
                if old.offsets.get(&id).copied().unwrap_or_default() == current {
                    continue;
                }
                if current == (0., 0.) {
                    old.offsets.remove(&id);
                } else {
                    old.offsets.insert(id, current);
                }
                changed.push(id);
                if changed.len() == 128 {
                    break;
                }
            }
        }
        let scrolled = viewport || !changed.is_empty();
        let ends = p.smooth.events(
            viewport
                .then_some(None)
                .into_iter()
                .chain(changed.iter().copied().map(Some)),
        );
        if !scrolled
            && ends.is_empty()
            && !host
                .el
                .as_ref()
                .is_some_and(|el| el.js().observes_layout(moved))
        {
            return false;
        }
        host.observed_place = Some(place);
        self.run_in_page(|host, doc| {
            if viewport {
                host.dispatch(
                    doc,
                    HostTarget::Node(doc.root()),
                    &HostEvent::new("scroll", true, false),
                );
            }
            if viewport {
                host.dispatch(
                    doc,
                    HostTarget::VisualViewport,
                    &HostEvent::new("scroll", false, false),
                );
            }
            for node in changed {
                if doc.element(node).is_some() {
                    host.dispatch(
                        doc,
                        HostTarget::Node(node),
                        &HostEvent::new("scroll", false, false),
                    );
                }
            }
            for node in ends.iter().copied() {
                if node.is_none() {
                    host.dispatch(
                        doc,
                        HostTarget::VisualViewport,
                        &HostEvent::new("scrollend", false, false),
                    );
                }
                if node.is_none_or(|n| doc.element(n).is_some()) {
                    host.dispatch(
                        doc,
                        HostTarget::Node(node.unwrap_or_else(|| doc.root())),
                        &HostEvent::new("scrollend", node.is_none(), false),
                    );
                }
            }
            host.deliver_layout(doc) || scrolled || !ends.is_empty()
        })
        .unwrap_or(false)
    }
}

impl ScriptHost {
    pub(crate) fn deliver_layout(&mut self, doc: &mut Document) -> bool {
        let Some(el) = self
            .el
            .as_mut()
            .filter(|el| !el.is_poisoned() && el.js().observes_layout(true))
        else {
            return false;
        };
        let (result, reports) = {
            let _lease = Lease::new(&self.cell, doc);
            let result = el.js_mut().deliver_layout();
            (result, el.js_mut().take_event_reports())
        };
        let poisoned = el.is_poisoned();
        self.report_events(reports);
        match result {
            Ok(delivered) => delivered,
            Err(error) => {
                self.report_failure(error, poisoned, true);
                true
            }
        }
    }
}
