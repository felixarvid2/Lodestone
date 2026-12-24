//! The engine that the documents of one origin in a page share.
//!
//! Documents that may reach each other's objects (a page and its same-origin frames) have to be
//! in one engine: an object of one must be an object of the other, and a call from one into the
//! other must be able to come back. Each document keeps a [`JsContext`](crate::JsContext) of its
//! own, with its own global object, builtins, bindings, timers and limits; an [`Agent`] holds what
//! they share: the engine, the microtask queue, the location of the running script and the table
//! of script origins.
//!
//! One context has the engine at a time. A context of an agent *wakes* ([`EventLoop::wake`]) to
//! take it and lets it go when it *rests*; the guard does both. While a script of one document
//! runs, the others cannot wake: what the script reaches in them runs in the same entry.
//!
//! Documents of different origins never share an agent. That is what keeps them apart, not a check
//! at each access: an object of one engine cannot be given to another.
//!
//! The context of a removed document works on for as long as something reaches an object of it: a
//! page may take a frame's `document` or `fetch` and then remove the frame. The collector takes it
//! after that.

use std::cell::{Cell, RefCell};
use std::ops::{Deref, DerefMut};
use std::rc::Rc;

use boa_engine::context::{Engine, RealmHandle};

use crate::dom;
use crate::event_loop::{EventLoop, LoopLimits, Microtasks, ScriptLocation};
use crate::origin::Origins;

/// What the contexts of one origin in a page share (see the [module documentation](self)).
#[derive(Clone)]
pub struct Agent(pub(crate) Rc<Shared>);

pub(crate) struct Shared {
    /// The engine, while no context has it. `None` also before the first context.
    engine: RefCell<Option<Engine>>,
    /// Whether the first context was made.
    started: Cell<bool>,
    pub(crate) micro: Rc<Microtasks>,
    pub(crate) location: Rc<RefCell<Option<ScriptLocation>>>,
    pub(crate) origins: Rc<Origins>,
    /// The contexts dropped while another one had the engine.
    dropped: RefCell<Vec<RealmHandle>>,
}

impl std::fmt::Debug for Agent {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Agent")
            .field("started", &self.0.started.get())
            .field("at_rest", &self.at_rest())
            .finish_non_exhaustive()
    }
}

impl Agent {
    pub fn new(limits: &LoopLimits) -> Self {
        Self(Rc::new(Shared {
            engine: RefCell::new(None),
            started: Cell::new(false),
            micro: Rc::new(Microtasks::new(limits)),
            location: Rc::default(),
            origins: Rc::default(),
            dropped: RefCell::default(),
        }))
    }

    /// Whether a context can wake, or be made.
    pub fn at_rest(&self) -> bool {
        !self.0.started.get() || self.0.engine.borrow().is_some()
    }

    /// Whether `other` is this agent.
    pub fn is(&self, other: &Agent) -> bool {
        Rc::ptr_eq(&self.0, &other.0)
    }

    /// The engine, for a context that is made or wakes.
    pub(crate) fn take(&self) -> Option<Engine> {
        self.0.started.set(true);
        self.0.engine.take()
    }

    pub(crate) fn put(&self, mut engine: Engine) {
        // The borrow ends at once: what a context held may drop another one.
        while let Some(handle) = { self.0.dropped.borrow_mut().pop() } {
            engine.release_realm(&handle);
        }
        let before = self.0.engine.replace(Some(engine));
        debug_assert!(before.is_none(), "an agent has one engine");
    }

    /// The document of the context `handle` is gone; `engine` is what the context had.
    pub(crate) fn drop_context(&self, handle: RealmHandle, engine: Option<Engine>) {
        self.0.dropped.borrow_mut().push(handle);
        if let Some(engine) = engine.or_else(|| self.take()) {
            self.put(engine);
        }
    }
}

/// Closes a document's bindings when its context goes, which the collector decides.
pub(crate) struct Closing(pub(crate) Rc<dom::Shared>);

impl Drop for Closing {
    fn drop(&mut self) {
        self.0.close();
    }
}

/// An [`EventLoop`] that has the engine of its agent, until this is dropped.
#[derive(Debug)]
pub struct Awake<'a>(&'a mut EventLoop);

impl Deref for Awake<'_> {
    type Target = EventLoop;

    fn deref(&self) -> &EventLoop {
        self.0
    }
}

impl DerefMut for Awake<'_> {
    fn deref_mut(&mut self) -> &mut EventLoop {
        self.0
    }
}

impl Drop for Awake<'_> {
    fn drop(&mut self) {
        self.0.js_mut().rest();
    }
}

impl EventLoop {
    /// Takes the engine of the loop's agent for as long as the guard lives. Everything that may
    /// run script needs it. `None` while another context of the agent has it, which only happens
    /// inside a run of that one. A loop without an agent is always awake.
    pub fn wake(&mut self) -> Option<Awake<'_>> {
        self.js_mut().wake().then(|| Awake(self))
    }
}

#[cfg(test)]
mod tests {
    use boa_engine::property::Attribute;
    use boa_engine::{JsObject, JsString};

    use super::*;
    use crate::{JsError, Limits, Value};

    fn document(agent: &Agent, html: &str) -> EventLoop {
        let mut page = EventLoop::new_in(agent, Limits::default(), LoopLimits::default()).unwrap();
        let doc = lode_html::parse_document(html).document;
        page.js_mut()
            .attach_document(Rc::new(RefCell::new(doc)))
            .unwrap();
        page.js_mut().rest();
        page
    }

    fn global(page: &mut EventLoop) -> JsObject {
        page.wake().unwrap().js_mut().ctx.global_object()
    }

    fn set(page: &mut EventLoop, name: &str, value: JsObject) {
        let mut page = page.wake().unwrap();
        let ctx = &mut page.js_mut().ctx;
        ctx.register_global_property(JsString::from(name), value, Attribute::all())
            .unwrap();
    }

    /// Two documents that have each other's global object as `other`.
    fn two() -> (Agent, EventLoop, EventLoop) {
        let agent = Agent::new(&LoopLimits::default());
        let mut a = document(&agent, "<title>A</title><p id=a>a</p><i></i>");
        let mut b = document(&agent, "<title>B</title><p id=b>b</p>");
        let (of_a, of_b) = (global(&mut a), global(&mut b));
        set(&mut a, "other", of_b);
        set(&mut b, "other", of_a);
        (agent, a, b)
    }

    #[track_caller]
    fn run(page: &mut EventLoop, source: &str) -> String {
        let mut page = page.wake().expect("no other document runs");
        let result = page.run_script_now(source).unwrap().result;
        match result.unwrap_or_else(|error| panic!("{source}: {error}")) {
            Value::String(text) => text,
            value => format!("{value:?}"),
        }
    }

    #[test]
    fn each_document_has_its_own_page_in_the_shared_engine() {
        let (agent, mut a, mut b) = two();
        let source = "[document.title, other.document.title, other.document === document,
            other.document instanceof Document, other.document instanceof other.Document,
            other.Array === Array, other.eval('document.title')].join()";
        assert_eq!(run(&mut a, source), "A,B,false,false,true,false,B");
        assert_eq!(run(&mut b, source), "B,A,false,false,true,false,A");
        // One at a time has the engine.
        assert!(agent.at_rest());
        {
            let _awake = a.wake().unwrap();
            assert!(!agent.at_rest());
            assert!(b.wake().is_none());
            assert!(EventLoop::new_in(&agent, Limits::default(), LoopLimits::default()).is_none());
        }
        assert!(b.wake().is_some());
    }

    #[test]
    fn jobs_and_timers_of_both_run_in_order_and_at_home() {
        let (_agent, mut a, mut b) = two();
        run(
            &mut a,
            "var log = []; const at = (d, n) => log.push(d.title + n);
             queueMicrotask(() => at(document, 1));
             other.queueMicrotask(other.eval('() => other.log.push(document.title + 2)'));
             Promise.resolve().then(() => at(document, 3));
             other.eval('Promise.resolve().then(() => other.log.push(document.title + 4))');
             other.setTimeout(() => at(document, 6), 0);
             setTimeout(() => at(document, 5), 0); ''",
        );
        assert_eq!(run(&mut a, "log.join()"), "A1,B2,A3,B4");
        for page in [&mut a, &mut b] {
            for report in page.wake().unwrap().run_until_idle() {
                report.result.unwrap();
            }
        }
        assert_eq!(run(&mut a, "log.join()"), "A1,B2,A3,B4,A5,A6");
    }

    #[test]
    fn one_that_is_stopped_leaves_the_other_working() {
        let (_agent, mut a, mut b) = two();
        let stopped = {
            let mut a = a.wake().unwrap();
            a.js_mut().limits.deadline = Some(std::time::Duration::from_millis(30));
            a.run_script_now("other.eval('for (;;);')").unwrap().result
        };
        assert_eq!(stopped, Err(JsError::DeadlineExceeded));
        assert!(a.is_poisoned() && !b.is_poisoned());
        assert_eq!(run(&mut b, "document.title + other.document.title"), "BA");
    }

    #[test]
    fn a_removed_document_works_while_the_page_has_something_of_it() {
        let (agent, mut a, b) = two();
        run(
            &mut a,
            "var F = other.Array, d = other.document, p = d.querySelector('p'); p.own = 1;
             d.addEventListener('x', () => { p.heard = d.title }); other = null; ''",
        );
        drop(b);
        for _ in 0..6 {
            drop(document(&agent, "<p>x"));
            a.wake().unwrap().js_mut().collect_garbage();
        }
        let source = "d.dispatchEvent(new Event('x'));
            [new F(1, 2).length, d.title, p.textContent, d.querySelector('p') === p, p.own,
             p.heard, d.createElement('b').localName, document.title].join()";
        assert_eq!(run(&mut a, source), "2,B,b,true,1,B,b,A");
    }

    #[test]
    fn documents_that_come_and_go_leave_nothing() {
        let (agent, mut a, _b) = two();
        let mut sizes = Vec::new();
        for round in 0..24 {
            let mut page = document(&agent, "<p id=x onclick='1'>x</p>");
            let window = global(&mut page);
            set(&mut a, "last", window);
            run(
                &mut a,
                "var x = last.document.getElementById('x'); x.addEventListener('click', () => x);
                 new last.MutationObserver(() => x).observe(x, { childList: true });
                 last.setTimeout(() => x, 1e6); last.keep = x; x.click(); ''",
            );
            drop(page);
            if round % 4 == 3 {
                let mut a = a.wake().unwrap();
                a.js_mut().collect_garbage();
                sizes.push(a.js_mut().ctx.heap_bytes());
            }
        }
        let (early, last) = (sizes[2], sizes[sizes.len() - 1]);
        assert!(last < early + early / 10, "{sizes:?}");
    }
}
