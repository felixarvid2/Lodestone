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
use std::rc::{Rc, Weak};

use boa_engine::context::{Engine, RealmHandle};

use crate::dom;
use crate::event_loop::{EventLoop, LoopLimits, Microtasks, ScriptLocation};
use crate::origin::Origins;

/// What the contexts of one origin in a page share (see the [module documentation](self)).
#[derive(Clone)]
pub struct Agent(pub(crate) Rc<Shared>);

/// An [`Agent`] that does not keep the engine.
#[derive(Clone, Debug)]
pub struct WeakAgent(Weak<Shared>);

impl WeakAgent {
    pub fn upgrade(&self) -> Option<Agent> {
        self.0.upgrade().map(Agent)
    }
}

pub(crate) struct Shared {
    /// The engine, while no context has it. `None` also before the first context.
    engine: RefCell<Option<Engine>>,
    /// Whether the first context was made.
    started: Cell<bool>,
    pub(crate) micro: Rc<Microtasks>,
    pub(crate) location: Rc<RefCell<Option<ScriptLocation>>>,
    pub(crate) origins: Rc<Origins>,
    pub(crate) names: Rc<dom::windows::names::WindowNames>,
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
            names: Rc::default(),
            dropped: RefCell::default(),
        }))
    }

    /// Whether a context can wake, or be made.
    pub fn at_rest(&self) -> bool {
        !self.0.started.get() || self.0.engine.borrow().is_some()
    }

    pub fn downgrade(&self) -> WeakAgent {
        WeakAgent(Rc::downgrade(&self.0))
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

    use lode_dom::NodeId;

    use super::*;
    use crate::dom::windows::{Message, TargetOrigin, WindowId, WindowsHost};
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

    /// The windows of a page: 1 is the page's, with the frames in its `iframe`s as 2 and up.
    #[derive(Default)]
    struct Tree {
        /// Which document each window shows, and the iframe.
        shown: RefCell<Vec<(u64, Option<NodeId>)>>,
        posted: RefCell<Vec<(WindowId, WindowId)>>,
    }

    struct Seat {
        tree: Rc<Tree>,
        own: WindowId,
        document: u64,
    }

    impl WindowsHost for Seat {
        fn own(&self) -> WindowId {
            self.own
        }
        fn parent_of(&self, id: WindowId) -> Option<WindowId> {
            (id != 1).then_some(1)
        }
        fn top(&self) -> WindowId {
            1
        }
        fn length_of(&self, id: WindowId) -> usize {
            if id == 1 {
                self.tree.shown.borrow().len() - 1
            } else {
                0
            }
        }
        fn closed(&self, _: WindowId) -> bool {
            false
        }
        fn content_window(&self, iframe: NodeId) -> Option<WindowId> {
            let shown = self.tree.shown.borrow();
            let at = shown.iter().position(|s| s.1 == Some(iframe))?;
            Some(at as WindowId + 1)
        }
        fn is_current(&self) -> bool {
            self.tree.shown.borrow()[self.own as usize - 1].0 == self.document
        }
        fn frame_element(&self) -> Option<NodeId> {
            self.tree.shown.borrow()[self.own as usize - 1].1
        }
        fn post(&self, target: WindowId, _: TargetOrigin, _: Message) {
            self.tree.posted.borrow_mut().push((self.own, target));
        }
    }

    impl Tree {
        /// Shows `html` in the window `id`, in a context of `agent`.
        fn show(self: &Rc<Self>, agent: &Agent, id: WindowId, html: &str) -> EventLoop {
            self.show_document(agent, id, lode_html::parse_document(html).document)
        }

        /// Shows the parsed document `doc` in the window `id`, in a context of `agent`.
        fn show_document(
            self: &Rc<Self>,
            agent: &Agent,
            id: WindowId,
            doc: lode_dom::Document,
        ) -> EventLoop {
            let mut page =
                EventLoop::new_in(agent, Limits::default(), LoopLimits::default()).unwrap();
            let document = {
                let shown = &mut self.shown.borrow_mut()[id as usize - 1];
                shown.0 += 1;
                shown.0
            };
            let seat: Rc<dyn WindowsHost> = Rc::new(Seat {
                tree: self.clone(),
                own: id,
                document,
            });
            page.js_mut().join_windows(seat.clone()).unwrap();
            let doc = Rc::new(RefCell::new(doc));
            page.js_mut().attach_document(doc).unwrap();
            page.js_mut().attach_windows(seat).unwrap();
            page.js_mut().rest();
            page
        }
    }

    /// A page with the frame `f`, whose document is of the same agent, and the frame `g`, whose
    /// document is not.
    fn framed() -> (Agent, Rc<Tree>, EventLoop, EventLoop) {
        let agent = Agent::new(&LoopLimits::default());
        let tree = Rc::new(Tree::default());
        tree.shown.borrow_mut().push((0, None));
        let html = "<title>A</title><iframe id=f></iframe><iframe id=g></iframe><p id=a>a</p>";
        let mut page = tree.show(&agent, 1, html);
        {
            let dom = page.js_mut().dom.clone().unwrap();
            let doc = dom.document();
            for name in ["f", "g"] {
                let frame = doc.borrow().elements_named(doc.borrow().root(), name)[0];
                tree.shown.borrow_mut().push((0, Some(frame)));
            }
        }
        let frame = tree.show(&agent, 2, "<title>F</title><p id=p>p</p>");
        let elsewhere = tree.show(&Agent::new(&LoopLimits::default()), 3, "<title>G</title>");
        std::mem::forget(elsewhere);
        let made = "var f = document.getElementById('f'), g = document.getElementById('g'),
            w = f.contentWindow, d = f.contentDocument;
            const tryIt = f => { try { return f() } catch (e) { return e.name } }; ''";
        run(&mut page, made);
        (agent, tree, page, frame)
    }

    #[test]
    fn a_frame_and_its_page_reach_each_other() {
        let (_agent, _tree, mut page, mut frame) = framed();
        let source =
            "[d.title, w.document === d, d.defaultView === w, w === frames[0], w === window[0],
            w.parent === window, w.top === window, w.self === w, w.window === w, w.frames === w,
            w.globalThis === w, w.eval('this') === w, w.frameElement === f, w !== window,
            d instanceof w.Document, d instanceof Document, w.Array !== Array,
            Object.getPrototypeOf(w) === w.Window.prototype, w.length, parent === window].join()";
        assert_eq!(
            run(&mut page, source),
            "F,true,true,true,true,true,true,true,true,true,true,true,true,true,true,false,true,\
             true,0,true"
        );
        let source = "[parent.document.title, top === parent, parent.w === window, frameElement.id,
            parent.f.contentWindow === window, parent.f.contentDocument === document,
            parent.frames[0] === self, this === window, (() => globalThis)() === window,
            (function () { return this })() === window, window.parent.frameElement === null,
            frameElement.ownerDocument === parent.document].join()";
        assert_eq!(
            run(&mut frame, source),
            "A,true,true,f,true,true,true,true,true,true,true,true"
        );
        // Variables, both ways.
        run(
            &mut frame,
            "var mine = 1; let hidden = 2; parent.given = () => mine; ''",
        );
        run(&mut page, "w.mine++; w.fresh = 7; ''");
        assert_eq!(
            run(&mut page, "[given(), w.mine, w.hidden, 'mine' in w].join()"),
            "2,2,,true"
        );
        assert_eq!(
            run(
                &mut frame,
                "[mine, fresh, delete window.fresh, typeof fresh].join()"
            ),
            "2,7,true,undefined"
        );
    }

    #[test]
    fn another_origin_stays_a_stub() {
        let (_agent, tree, mut page, _frame) = framed();
        let source = "var c = g.contentWindow;
            [g.contentDocument, tryIt(() => c.document), tryIt(() => c.eval), c.then, c.parent === window, c === frames[1],
             c.window === c, Object.getPrototypeOf(c), tryIt(() => c.location.href),
             Object.getOwnPropertyNames(c).sort().join(' '), tryIt(() => Reflect.set(c, 'x', 1)),
             tryIt(() => c.x), tryIt(() => { c.y = 1 }), c.length,
             tryIt(() => c.frames[0]), c.postMessage(1, '*')].join()";
        assert_eq!(
            run(&mut page, source),
            ",SecurityError,SecurityError,,true,true,true,,SecurityError,\
             blur close closed focus frames length location opener parent postMessage self then top window,\
             SecurityError,SecurityError,SecurityError,0,SecurityError,"
        );
        assert_eq!(*tree.posted.borrow(), [(1, 3)]);
    }

    #[test]
    fn a_held_window_follows_the_frame_and_the_old_document_does_not() {
        let (agent, tree, mut page, frame) = framed();
        run(
            &mut page,
            "var p = d.getElementById('p'), F = w.Function, old = w.eval('() => window'); ''",
        );
        // To another origin.
        let other = Agent::new(&LoopLimits::default());
        let away = tree.show(&other, 2, "<title>secret</title>");
        drop(frame);
        let source = "[f.contentWindow === w, f.contentDocument, tryIt(() => w.document), tryIt(() => w.eval),
            tryIt(() => w.location.href), w.parent === window, d.title, p.textContent,
            d.defaultView === w, tryIt(() => d.defaultView.document), F('return document')() === d,
            old() === w, tryIt(() => old().document), F('return parent')() === window].join()";
        assert_eq!(
            run(&mut page, source),
            "true,,SecurityError,SecurityError,SecurityError,true,F,p,true,SecurityError,true,true,\
             SecurityError,true"
        );
        // And back.
        let back = tree.show(&agent, 2, "<title>B</title>");
        drop(away);
        let source = "[f.contentWindow === w, w.document.title, w.document === d, d.title,
            old() === w].join()";
        assert_eq!(run(&mut page, source), "true,B,false,F,true");
        drop(back);
    }

    #[test]
    fn events_go_to_the_document_of_their_target() {
        let (_agent, _tree, mut page, mut frame) = framed();
        run(
            &mut frame,
            "var log = []; document.body.addEventListener('x', e => log.push('body ' + e.target.id));
             addEventListener('x', function (e) { log.push('window ' + (this === window)) }); ''",
        );
        // A node made here and put there: its methods are this document's functions.
        let source = "var b = document.createElement('b'); b.id = 'b'; d.body.appendChild(b);
            var seen = []; b.addEventListener('x', e => seen.push(e.currentTarget === b));
            b.onclick = () => seen.push('click');
            b.dispatchEvent(new Event('x', { bubbles: true }));
            b.click();
            d.getElementById('p').addEventListener('x', () => seen.push('p'));
            EventTarget.prototype.dispatchEvent.call(d.getElementById('p'), new Event('x'));
            w.addEventListener('y', e => seen.push(e.target === w));
            EventTarget.prototype.addEventListener.call(w, 'y', () => seen.push('direct'));
            w.dispatchEvent(new w.Event('y')); dispatchEvent.call(w, new Event('y'));
            [b.ownerDocument === d, b instanceof HTMLElement, w.log, seen].join()";
        assert_eq!(
            run(&mut page, source),
            "true,true,body b,window true,true,click,p,true,direct,true,direct"
        );
        // A removed listener, and an exception, which is its own document's to report.
        let source =
            "var n = 0, h = () => n++; b.addEventListener('z', h); b.removeEventListener('z', h);
            b.dispatchEvent(new Event('z')); w.onerror = m => { n = m };
            w.eval('document.body.onclick = () => { throw 5 }'); b.click(); n";
        // Without a location the page hears no more of it.
        assert_eq!(run(&mut page, source), "Script error.");
    }

    #[test]
    fn a_message_is_from_whose_script_sends_it() {
        let (_agent, tree, mut page, mut frame) = framed();
        run(
            &mut page,
            "w.postMessage(1, '*'); postMessage(2, '*'); w.eval('postMessage(3)'); ''",
        );
        run(
            &mut frame,
            "parent.postMessage(1, '*'); parent.frames[1].postMessage(2, '*'); ''",
        );
        assert_eq!(
            *tree.posted.borrow(),
            [(1, 2), (1, 1), (2, 2), (2, 1), (2, 3)]
        );
    }

    #[test]
    fn observers_see_the_other_document_too() {
        let (_agent, _tree, mut page, mut frame) = framed();
        run(
            &mut page,
            "var seen = []; new MutationObserver(l => seen.push(...l.map(r => r.target.id)))
                .observe(d, { subtree: true, attributes: true, childList: true });
             w.eval(`var own = []; new MutationObserver(l => own.push(...l.map(r => r.target.id)))
                .observe(document, { subtree: true, attributes: true })`);
             d.getElementById('p').title = 'by the page'; ''",
        );
        assert_eq!(run(&mut page, "seen + '|' + w.own"), "p|p");
        run(&mut frame, "document.getElementById('p').lang = 'sv'; ''");
        assert_eq!(run(&mut page, "seen + '|' + w.own"), "p,p|p,p");
        // A document of its own that only the page watches.
        run(&mut page, "d.getElementById('p').remove(); ''");
        assert_eq!(run(&mut page, "seen.length + '|' + w.own.length"), "3|2");
    }

    #[test]
    fn a_runaway_in_the_other_document_leaves_that_usable() {
        let (_agent, _tree, mut page, mut frame) = framed();
        run(
            &mut frame,
            "document.addEventListener('x', () => { for (;;); }); ''",
        );
        let stopped = {
            let mut page = page.wake().unwrap();
            page.js_mut().limits.deadline = Some(std::time::Duration::from_millis(30));
            let source = "d.dispatchEvent(new w.Event('x'))";
            page.run_script_now(source).unwrap().result
        };
        assert_eq!(stopped, Err(JsError::DeadlineExceeded));
        let source = "let n = 0; document.addEventListener('y', () => n++);
            document.dispatchEvent(new Event('y')); n + document.title";
        assert_eq!(run(&mut frame, source), "1F");
    }

    #[test]
    fn get_svg_document_returns_a_same_origin_svg_content_document() {
        let agent = Agent::new(&LoopLimits::default());
        let tree = Rc::new(Tree::default());
        tree.shown.borrow_mut().push((0, None));
        let mut page = tree.show(
            &agent,
            1,
            "<!doctype html><iframe id=f></iframe><iframe id=g></iframe><iframe id=h></iframe>",
        );
        {
            let dom = page.js_mut().dom.clone().unwrap();
            let doc = dom.document();
            for name in ["f", "g", "h"] {
                let frame = doc.borrow().elements_named(doc.borrow().root(), name)[0];
                tree.shown.borrow_mut().push((0, Some(frame)));
            }
        }
        let svg = "<svg xmlns='http://www.w3.org/2000/svg'><g/></svg>";
        let frame = tree.show_document(&agent, 2, lode_html::parse_xhtml(svg).unwrap().document);
        let html = tree.show(&agent, 3, "<title>H</title>");
        let other = Agent::new(&LoopLimits::default());
        let foreign = tree.show_document(&other, 4, lode_html::parse_xhtml(svg).unwrap().document);
        let source = "var f = document.getElementById('f'), g = document.getElementById('g'),
            h = document.getElementById('h');
            [typeof f.getSVGDocument, f.getSVGDocument() === f.contentDocument,
             f.getSVGDocument().documentElement.namespaceURI,
             f.getSVGDocument().documentElement.localName,
             g.getSVGDocument(), h.getSVGDocument()].join()";
        assert_eq!(
            run(&mut page, source),
            "function,true,http://www.w3.org/2000/svg,svg,,"
        );
        std::mem::forget(foreign);
        drop(frame);
        drop(html);
    }
}
