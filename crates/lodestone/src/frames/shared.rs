//! Runs of script that can reach the documents of other frames.
//!
//! The documents of a page that have one origin share an engine ([`lode_js::Agent`]), and a script
//! of one uses the objects of the others as its own. So for a run in one of them all have to be
//! lent to their contexts, not only the one that runs. [`Loans`] does that for the frames: it is
//! [`FrameDoc::lend`] for several at once. Each context finds its own document in its cell and the
//! layout of its own frame in its slot; nothing is answered from another document's.
//!
//! While documents are lent the page does not synchronise its frames (`Page::frames_lent`): an
//! `iframe` that a script inserts or removes takes effect after the run, as for any script.
//!
//! The page may be one of the documents. [`View::run_in_page`](crate::View::run_in_page) and
//! [`View::run_in_shared_frame`](crate::View) lend that, and are the only entries for script that
//! may reach another document. A frame that shares with none keeps to [`FrameDoc::lend`].

use std::rc::Rc;

use lode_dom::{Document, NodeId};
use lode_js::dom::windows::WindowId;
use lode_js::{Agent, Geometry, LayoutError, LayoutHost, Pseudo, VisiblePart};
use url::Url;

use super::layout_host::{FrameLayout, LayoutEnv, Lent};
use super::{FrameDoc, FrameSet};
use crate::frame_script::FrameScript;
use crate::script::ScriptEvent;

/// Where a frame document's script runs: alone in its engine, or among others.
pub(crate) trait Site {
    fn doc(&mut self) -> Option<&mut FrameDoc>;
    /// See [`FrameDoc::lend`].
    fn lend<R>(
        &mut self,
        f: impl FnOnce(&mut FrameScript, &mut Document, &FrameLayout) -> R,
    ) -> Option<(R, bool)>;
}

/// A frame whose script reaches no other document.
pub(super) struct Alone<'a>(pub &'a mut Option<Box<FrameDoc>>, pub &'a Rc<LayoutEnv>);

impl Site for Alone<'_> {
    fn doc(&mut self) -> Option<&mut FrameDoc> {
        self.0.as_deref_mut()
    }

    fn lend<R>(
        &mut self,
        f: impl FnOnce(&mut FrameScript, &mut Document, &FrameLayout) -> R,
    ) -> Option<(R, bool)> {
        FrameDoc::lend(self.0, self.1, f)
    }
}

/// The frame with this window, whose script reaches others.
pub(crate) struct Among<'v>(pub &'v mut crate::View, pub WindowId);

impl Site for Among<'_> {
    fn doc(&mut self) -> Option<&mut FrameDoc> {
        self.0.page.as_mut()?.subframes.by_window(self.1)
    }

    fn lend<R>(
        &mut self,
        f: impl FnOnce(&mut FrameScript, &mut Document, &FrameLayout) -> R,
    ) -> Option<(R, bool)> {
        self.0.run_in_shared_frame(self.1, f)
    }
}

struct Loan {
    path: Vec<NodeId>,
    window: Option<WindowId>,
    url: Url,
    lent: Lent,
    /// What its loop waited for before the run.
    waited: (Option<u64>, usize, bool),
    /// The document is in the context's cell.
    open: bool,
}

/// The frame documents of one agent, out of their places in the page for a run.
#[derive(Default)]
pub(crate) struct Loans(Vec<Loan>);

/// What a run left in the documents that did not run.
#[derive(Default)]
pub(crate) struct Left {
    /// A frame's document or what it shows changed: the page must be painted again.
    pub changed: bool,
    /// The script of another document gave a frame something to do.
    pub work: bool,
    /// With the URLs of the documents.
    pub events: Vec<(Url, ScriptEvent)>,
}

impl Loans {
    /// Takes the documents of `agent` that have a context, and that of the window `runner`.
    pub(crate) fn take(
        frames: &mut FrameSet,
        agent: &Agent,
        runner: Option<WindowId>,
        env: &Rc<LayoutEnv>,
    ) -> Loans {
        let mut loans = Loans::default();
        loans.collect(frames, agent, runner, env);
        loans
    }

    /// Those inside a frame before the frame.
    fn collect(
        &mut self,
        frames: &mut FrameSet,
        agent: &Agent,
        runner: Option<WindowId>,
        env: &Rc<LayoutEnv>,
    ) {
        for slot in frames.slots.values_mut() {
            let Some(d) = slot.doc.as_deref_mut() else {
                continue;
            };
            self.collect(&mut d.frames, agent, runner, env);
            let window = d.window_id();
            let runs = runner.is_some() && window == runner;
            let host = d.script.as_ref().map(|s| &s.host);
            if !host.is_some_and(|h| {
                (runs || h.el.is_some()) && h.agent.as_ref().is_some_and(|a| a.is(agent))
            }) {
                continue;
            }
            let (path, url) = (d.path.clone(), d.url.clone());
            if let Some(lent) = Lent::take(&mut slot.doc, env) {
                self.0.push(Loan {
                    path,
                    window,
                    url,
                    lent,
                    waited: Default::default(),
                    open: false,
                });
            }
        }
    }

    pub(crate) fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    /// Puts the documents in their contexts' cells, but for that of `runner`.
    pub(crate) fn open(&mut self, runner: Option<WindowId>) {
        for loan in &mut self.0 {
            if runner.is_some() && loan.window == runner {
                continue;
            }
            let Some(script) = &loan.lent.script else {
                continue;
            };
            let host = &script.host;
            std::mem::swap(&mut *host.cell.borrow_mut(), &mut loan.lent.document);
            *host.layout_slot().borrow_mut() = Some(Box::new(loan.lent.layout.clone()));
            loan.waited = host.waiting();
            loan.open = true;
        }
    }

    /// Runs `f` in the document of the window `runner`, with its context awake.
    pub(crate) fn run<R>(
        &mut self,
        runner: WindowId,
        f: impl FnOnce(&mut FrameScript, &mut Document, &FrameLayout) -> R,
    ) -> Option<R> {
        let mut loans = self.0.iter_mut();
        let lent = &mut loans.find(|loan| loan.window == Some(runner))?.lent;
        let script = lent.script.as_mut()?;
        // The others reach the document from its first run on, also one without scripts.
        if !script.host.disabled {
            script.host.event_loop();
            if !script.host.wake() {
                return None;
            }
        }
        let result = f(script, &mut lent.document, &lent.layout);
        script.host.rest();
        Some(result)
    }

    /// Takes the documents out of the cells again.
    pub(crate) fn close(&mut self) {
        for loan in self.0.iter_mut().filter(|loan| loan.open) {
            loan.open = false;
            if let Some(script) = &loan.lent.script {
                *script.host.layout_slot().borrow_mut() = None;
                // Script that a panic ended may hold it.
                if let Ok(mut cell) = script.host.cell.try_borrow_mut() {
                    std::mem::swap(&mut *cell, &mut loan.lent.document);
                }
            }
        }
    }

    /// Starts the scripts that another document's script inserted. For [closed](Loans::close)
    /// loans, with the engine of the agent at rest.
    pub(crate) fn start_inserted(&mut self, runner: Option<WindowId>) {
        for loan in &mut self.0 {
            let changed = loan.lent.document.has_pending_mutations();
            if !changed || runner.is_some() && loan.window == runner {
                continue;
            }
            if let Some(script) = &mut loan.lent.script {
                script.host.guarded(&mut loan.lent.document, |host, doc| {
                    if host.wake() {
                        host.schedule_inserted(doc);
                    }
                });
                script.host.rest();
            }
        }
    }

    /// Puts everything back in its place.
    pub(crate) fn give_back(mut self, frames: &mut FrameSet, runner: Option<WindowId>) -> Left {
        self.close();
        let mut left = Left::default();
        // Those around first: the others are in them.
        for mut loan in std::mem::take(&mut self.0).into_iter().rev() {
            let runs = runner.is_some() && loan.window == runner;
            if let (false, Some(script)) = (runs, &loan.lent.script) {
                left.work |= script.host.waiting() != loan.waited;
                let events = script.host.take_events().into_iter();
                left.events.extend(events.map(|e| (loan.url.clone(), e)));
            }
            if let Some(slot) = frames.slot_mut(&loan.path) {
                let changed = loan.lent.give_back(&mut slot.doc);
                left.changed |= changed;
                left.work |= changed && !runs;
            }
        }
        left
    }
}

impl FrameDoc {
    pub(crate) fn window_id(&self) -> Option<WindowId> {
        self.window.as_ref().map(crate::windows::WindowHandle::id)
    }
}

impl FrameSet {
    fn by_window(&mut self, window: WindowId) -> Option<&mut FrameDoc> {
        self.find_doc(&|d| d.window_id() == Some(window))
    }

    pub(crate) fn agent_of(&mut self, window: WindowId) -> Option<Agent> {
        self.by_window(window)?.script.as_ref()?.host.agent.clone()
    }

    pub(crate) fn window_at(&mut self, path: &[NodeId]) -> Option<WindowId> {
        self.slot_mut(path)?.doc.as_ref()?.window_id()
    }

    /// The frames whose scripts reach another document, `page` being the agent of the page.
    pub(crate) fn shared(&self, page: Option<&Agent>) -> Vec<WindowId> {
        let mut all = Vec::new();
        self.agents(&mut all);
        let shares = |i: usize| {
            let agent = all[i].1;
            page.is_some_and(|page| page.is(agent))
                || (all.iter().enumerate()).any(|(j, other)| i != j && other.1.is(agent))
        };
        (0..all.len())
            .filter(|&i| shares(i))
            .map(|i| all[i].0)
            .collect()
    }

    fn agents<'a>(&'a self, out: &mut Vec<(WindowId, &'a Agent)>) {
        for d in self.slots.values().filter_map(|s| s.doc.as_deref()) {
            if let (Some(window), Some(script)) = (d.window_id(), &d.script)
                && let Some(agent) = &script.host.agent
            {
                out.push((window, agent));
            }
            d.frames.agents(out);
        }
    }
}

/// The layout host of a document that its window does not show, or not yet: nothing has a box.
pub(super) struct Retired;

impl LayoutHost for Retired {
    fn bounding_rect(&mut self, _: &mut Document, _: NodeId) -> Result<[f64; 4], LayoutError> {
        Ok([0.; 4])
    }
    fn geometry(
        &mut self,
        _: &mut Document,
        _: Option<NodeId>,
        _: bool,
    ) -> Result<Geometry, LayoutError> {
        Ok(Geometry::default())
    }
    fn visible_part(
        &mut self,
        _: &mut Document,
        _: NodeId,
        _: Option<NodeId>,
    ) -> Result<VisiblePart, LayoutError> {
        Ok(VisiblePart::default())
    }
    fn computed_value(
        &mut self,
        _: &mut Document,
        _: NodeId,
        _: Pseudo,
        _: &str,
    ) -> Result<Option<String>, LayoutError> {
        Ok(None)
    }
}

/// The document of a frame that is removed or navigated stays what it was for the scripts of
/// others that hold a part of it. The collector takes it with the last of them.
impl Drop for FrameDoc {
    fn drop(&mut self) {
        if let Some(host) = self.script.as_ref().map(|s| &s.host)
            && host.el.is_some()
            && let Ok(mut cell) = host.cell.try_borrow_mut()
        {
            host.cancel_workers();
            std::mem::swap(&mut *cell, &mut self.document);
            *host.layout_slot().borrow_mut() = Some(Box::new(Retired));
        }
    }
}
