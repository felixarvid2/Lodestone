//! `EventTarget`, listeners and event dispatch (DOM Standard §2.6 to §2.9).
//!
//! # Where listeners live
//!
//! Script reaches a node through a wrapper that can be collected and re-created, so the
//! listeners of a node are **not** stored on the wrapper: they sit in a [`Store`] keyed by the
//! node's [`NodeId`] (and one entry for `window`). The store is a traced GC object: the callbacks
//! in it stay alive as long as their entry does, whether or not any wrapper exists. An
//! `EventTarget` made with `new EventTarget()` (or a subclass) keeps its own list in its native
//! data, which dies with the object. In a document without a window, which script made and which
//! goes with the last reference into it, the wrapper does have the listeners ([`Held`]) and stays
//! as long as script can get to the node. They move with a node to another document
//! ([`take_moved`], [`put_moved`]).
//!
//! An entry is dropped when its node is freed: [`purge_stale`] (run by the wrapper sweep, so after
//! every event-loop task and in [`crate::JsContext::collect_garbage`]) removes the entries whose
//! `NodeId` is no longer live. A node that script can still reach is pinned, so it is never freed
//! while its wrapper lives; a node that is attached to the document is never freed at all. Known
//! limit (documented in `docs/design/JS_GATE.md`): a listener whose closure captures its own
//! detached target keeps the target (a wrapper reachable from the store keeps the pin) until the
//! page goes away, bounded by [`MAX_LISTENERS_PER_TARGET`] and [`MAX_LISTENERS_TOTAL`]; a
//! cycle collector across the store and the wrappers does not exist.
//!
//! # Dispatch runs in bytecode
//!
//! Every listener call must be under the context's limits and deadline (loop, recursion, stack,
//! wall clock). A native function that calls a JS function runs it on Boa's unbudgeted path, so
//! dispatch is driven from a small **JS function** (see [`DRIVER`]): it asks native `step` for the
//! next callback, calls it as an ordinary bytecode call (through a bound function, which keeps
//! `this` right without a native `call`), and reports a thrown exception with `report`. That
//! function is what `dispatchEvent` is, and what the host runs for trusted events
//! ([`crate::JsContext::dispatch_event`]). Nested dispatch (a listener calling `dispatchEvent`)
//! is just a nested call of the same function with its own [`Frame`] on a stack.
//!
//! A runaway (loop-iteration limit, deadline) unwinds past the driver without running `end`:
//! [`EventsShared::abort`] clears the frames and the events' dispatch flags at the end of every
//! evaluation.
//!
//! # Deviations from the DOM Standard
//!
//! - No activation behaviour hooks (the host implements default actions).
//!
//! # Listener exceptions
//!
//! A listener that throws is reported as HTML's "report an exception" says: a cancelable
//! `ErrorEvent` is dispatched at `window` (and `window.onerror` called) right away, then dispatch
//! goes on with the next listener. Unless a handler cancels it, the message also goes to the host
//! ([`EventReports::errors`]). Which details the page and the host see depends on the listener's
//! [`Origin`]: the location of the listener's code when it can be told, else the script location
//! recorded when the listener was registered (see `crate::origin` and
//! [`report_listener_exception`]). While such an `ErrorEvent` is being dispatched, the window is
//! in "error reporting mode": an exception thrown by an `error` listener goes only to the host,
//! so an `error` handler that throws cannot recurse.
//! - A node's path stops at its tree root; `window` is added only below a document node and
//!   not for `load`, as in the standard.
//! - `isTrusted` is a getter on the prototype (not an unforgeable own property).

use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::rc::Rc;

use boa_engine::object::ConstructorBuilder;
use boa_engine::object::builtins::JsArray;
use boa_engine::property::Attribute;
use boa_engine::{
    Context, JsData, JsError as BoaError, JsNativeError, JsObject, JsResult, JsString, JsValue,
    NativeFunction, Script, Source,
};
use boa_gc::{Finalize, Gc, GcRefCell, Trace, WeakGc};
use lode_dom::{NodeData, NodeId};

use super::event_handlers::{self, HandlerValue};
use super::event_types::{self, EventData, EventProtos};
use super::interfaces::Interface;
use super::{NodeWrapper, Shared, arg_string, illegal, read, type_error, wrap, wrap_inside};
use crate::Limits;
use crate::event_loop::ScriptLocation;

/// Most listeners one target holds; `addEventListener` and a first `on*` assignment past it throw
/// `QuotaExceededError`.
pub const MAX_LISTENERS_PER_TARGET: usize = 4096;
/// Most listeners all targets of a context hold together (a standalone `EventTarget` gives its
/// share back when it is collected).
pub const MAX_LISTENERS_TOTAL: usize = 100_000;
/// Deepest nesting of dispatches (a listener that dispatches an event whose listener dispatches
/// ...); `dispatchEvent` past it throws `QuotaExceededError`.
pub const MAX_DISPATCH_DEPTH: usize = 100;
/// Longest event type a listener can be registered for, in bytes.
pub const MAX_EVENT_TYPE_BYTES: usize = 256;
/// Most listener errors and similar reports queued for the host between two
/// [`crate::JsContext::take_event_reports`] calls; later ones are counted, not kept.
pub const MAX_PENDING_REPORTS: usize = 64;
/// Most nodes on one event path (the script tree-depth cap plus the document and `window`).
const MAX_PATH: usize = super::MAX_TREE_DEPTH * 2 + 2;

/// The key of a listener list in the [`Store`]: a node or `window`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Trace, Finalize)]
#[boa_gc(unsafe_empty_trace)]
pub(super) enum Tk {
    Node(NodeId),
    Window,
}

/// A listener list's owner: a [`Tk`] key, or a standalone `EventTarget` object.
#[derive(Clone, Trace, Finalize)]
pub(super) enum Recv {
    Key(Tk),
    Obj(JsObject),
}

/// Where a listener (or event handler value) came from: the script location in effect when it
/// was registered. `None` when no location was known (no event loop, a host-run setup script,
/// observer callbacks): such a listener's errors are muted for the page (fail closed) and reported
/// in full only to the host.
#[derive(Clone, Debug, Default, PartialEq, Eq, Trace, Finalize)]
#[boa_gc(unsafe_empty_trace)]
pub(super) struct Origin(pub Option<ScriptLocation>);

impl Origin {
    /// Whether the page may see the details of an error thrown by this listener.
    fn page_may_see(&self) -> bool {
        self.0.as_ref().is_some_and(|l| !l.muted)
    }

    /// Whether the host may see the message.
    fn host_may_see(&self) -> bool {
        self.0.as_ref().is_none_or(|l| !l.muted)
    }
}

/// What a listener calls.
#[derive(Clone, Trace, Finalize)]
pub(super) enum Cb {
    /// A callable.
    Func(JsObject),
    /// A non-callable object: `handleEvent` is looked up when the event arrives.
    Object(JsObject),
    /// An event handler (`onclick`): the value is shared with the IDL attribute.
    Handler(Gc<GcRefCell<HandlerValue>>),
}

/// One registered listener (DOM Standard "event listener").
#[derive(Clone, Trace, Finalize)]
pub(super) struct Listener {
    #[unsafe_ignore_trace]
    pub ty: Rc<str>,
    pub cb: Cb,
    pub capture: bool,
    pub once: bool,
    pub passive: bool,
    /// Set when the listener was removed, so an in-flight dispatch skips it.
    #[unsafe_ignore_trace]
    pub removed: Rc<Cell<bool>>,
    pub registration: Option<Gc<AbortRegistration>>,
    /// The script location at `addEventListener` (event handlers keep theirs with the value).
    /// Errors follow the origin of the callback's code; this stands in when it cannot be told.
    pub origin: Origin,
}

#[derive(Default, Trace, Finalize)]
pub(super) struct TargetListeners {
    pub list: Vec<Listener>,
}

/// The listeners of every node and of `window`.
#[derive(Trace, Finalize)]
pub(super) struct Store {
    map: GcRefCell<HashMap<Tk, TargetListeners>>,
}

/// The native data of a `new EventTarget()` object.
#[derive(Trace, JsData)]
pub(super) struct EventTargetData {
    #[unsafe_ignore_trace]
    pub(super) media: std::cell::OnceCell<super::media::Query>,
    listeners: GcRefCell<TargetListeners>,
    abort_steps: GcRefCell<Vec<WeakGc<AbortRegistration>>>,
    /// Listeners counted in the context's total (given back when this object is collected).
    #[unsafe_ignore_trace]
    count: Cell<usize>,
    #[unsafe_ignore_trace]
    total: Rc<Cell<usize>>,
}

/// What the host learns about script that ran listeners.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct EventReports {
    /// Messages of exceptions that listeners threw (and of handlers that did not compile), in
    /// order.
    pub errors: Vec<String>,
    /// An event handler content attribute was not compiled because the page's policy forbids
    /// inline script.
    pub handler_blocked: bool,
    /// Reports dropped because [`MAX_PENDING_REPORTS`] were already queued.
    pub dropped: usize,
}

/// The state of one running dispatch.
struct Frame {
    event: JsObject,
    /// The document the path is in: this context's, or one that its script made.
    doc: Rc<Shared>,
    path: Vec<Stop>,
    /// The next invocation (`0..2 * path.len()`: capture from the root down, then bubble up).
    next_inv: usize,
    /// The listeners of the running invocation, and the next to call.
    snap: Vec<Listener>,
    pos: usize,
    cur: Option<Recv>,
    current_target: JsValue,
    /// The last callback handed out was an event handler: its `false` result cancels.
    last_handler: bool,
    /// The origin of the last callback handed out (its exceptions are reported with it).
    origin: Origin,
    /// The registration origin of the last listener handed out (for a `handleEvent` object,
    /// whose function is known only once the driver looked it up).
    registered: Origin,
    /// The script location in effect when the dispatch began, restored at its end.
    outer: Option<ScriptLocation>,
    /// The type of the event while its listeners run under the [`legacy_type`].
    renamed: Option<String>,
}

/// The older name of `ty`: a trusted event goes under it to the targets that have no listener for
/// `ty` (DOM §2.9, "inner invoke").
fn legacy_type(ty: &str) -> Option<&'static str> {
    Some(match ty {
        "animationend" => "webkitAnimationEnd",
        "animationiteration" => "webkitAnimationIteration",
        "animationstart" => "webkitAnimationStart",
        "transitionend" => "webkitTransitionEnd",
        _ => return None,
    })
}

impl Frame {
    /// The stop on the path whose listeners run now.
    fn index(&self) -> usize {
        let n = self.path.len();
        match self.next_inv {
            0 => 0,
            s if s <= n => n - s,
            s => s - 1 - n,
        }
    }
}

/// Event state of a context ([`Shared::events`]).
pub(super) struct EventsShared {
    store: Gc<Store>,
    /// Listeners in all targets.
    total: Rc<Cell<usize>>,
    frames: RefCell<Vec<Frame>>,
    pending_host: RefCell<Option<(JsObject, JsObject)>>,
    reports: RefCell<EventReports>,
    inline_allowed: Cell<bool>,
    limits: Cell<Limits>,
    global: JsObject,
    /// What script has for it: `window` (see [`super::windows::names`]).
    window: JsObject,
    clock: Rc<crate::event_loop::PageClock>,
    last_live: Cell<usize>,
    /// The event loop's location cell ([`crate::event_loop::CurrentLocation`]), if any.
    location: Option<Rc<RefCell<Option<ScriptLocation>>>>,
    /// HTML's "in error reporting mode" of the window.
    reporting: Cell<bool>,
    /// The host message of the listener exception whose `ErrorEvent` is being dispatched.
    pending_report: RefCell<Option<String>>,
}

impl EventsShared {
    pub(super) fn new(ctx: &Context) -> Self {
        Self {
            store: Gc::new(Store {
                map: GcRefCell::new(HashMap::new()),
            }),
            total: ctx
                .get_data::<ListenerTotal>()
                .map(|t| t.0.clone())
                .unwrap_or_default(),
            frames: RefCell::new(Vec::new()),
            pending_host: RefCell::new(None),
            reports: RefCell::new(EventReports::default()),
            inline_allowed: Cell::new(true),
            limits: Cell::new(Limits::default()),
            global: ctx.global_object(),
            window: super::windows::names::window(ctx),
            clock: crate::event_loop::PageClock::of(ctx),
            last_live: Cell::new(usize::MAX),
            location: ctx
                .get_data::<crate::event_loop::CurrentLocation>()
                .map(|c| c.0.clone()),
            reporting: Cell::new(false),
            pending_report: RefCell::new(None),
        }
    }

    /// Lets go of the listeners and of the dispatches that a stopped script left.
    pub(super) fn close(&self) {
        let listeners = std::mem::take(&mut *self.store.map.borrow_mut());
        let frames = std::mem::take(&mut *self.frames.borrow_mut());
        let pending = self.pending_host.take();
        drop((listeners, frames, pending));
    }

    /// The script location in effect now (`None` without an event loop or outside a task).
    pub(super) fn current_location(&self) -> Option<ScriptLocation> {
        self.location
            .as_ref()
            .and_then(|c| c.try_borrow().ok().and_then(|l| l.clone()))
    }

    /// Replaces the script location in effect and returns the previous one.
    pub(super) fn swap_location(&self, new: Option<ScriptLocation>) -> Option<ScriptLocation> {
        match &self.location {
            Some(c) => c
                .try_borrow_mut()
                .map(|mut l| std::mem::replace(&mut *l, new))
                .unwrap_or_default(),
            None => None,
        }
    }

    /// Enters HTML's "error reporting mode"; `false` if the window is in it already.
    pub(super) fn enter_reporting(&self) -> bool {
        !self.reporting.replace(true)
    }

    pub(super) fn leave_reporting(&self) {
        self.reporting.set(false);
    }

    /// The listener map, for the handler module that creates entries itself.
    pub(super) fn store_map(&self) -> &GcRefCell<HashMap<Tk, TargetListeners>> {
        &self.store.map
    }

    pub(super) fn clear_for_open(&self, doc: &lode_dom::Document) -> bool {
        if self.frames.borrow().iter().any(|f| {
            f.event
                .downcast_ref::<EventData>()
                .is_some_and(|ev| matches!(ev.st.borrow().ty.as_str(), "unload" | "beforeunload"))
        }) {
            return false;
        }
        let mut removed = 0;
        self.store.map.borrow_mut().retain(|k, t| {
            if let Tk::Node(id) = k
                && doc.get(*id).is_some()
                && !doc.is_inclusive_ancestor(doc.root(), *id)
            {
                return true;
            }
            for l in &t.list {
                l.removed.set(true);
            }
            removed += t.list.len();
            false
        });
        self.total.set(self.total.get().saturating_sub(removed));
        true
    }

    pub(super) fn has_entry(&self, k: &Tk) -> bool {
        self.store.map.borrow().contains_key(k)
    }

    pub(super) fn add_total(&self, n: usize) {
        self.total.set(self.total.get() + n);
    }

    pub(super) fn set_limits(&self, l: Limits) {
        self.limits.set(l);
    }

    pub(super) fn limits(&self) -> Limits {
        self.limits.get()
    }

    pub(super) fn set_inline_allowed(&self, allowed: bool) {
        self.inline_allowed.set(allowed);
    }

    pub(super) fn inline_allowed(&self) -> bool {
        self.inline_allowed.get()
    }

    /// `window`.
    pub(super) fn window(&self) -> &JsObject {
        &self.window
    }

    /// Whether `object` is the window: what script has for it, or the global object behind that.
    pub(super) fn is_window(&self, object: &JsObject) -> bool {
        object == &self.window || object == &self.global
    }

    /// The clock of `performance.now()` and `Event.timeStamp`.
    pub(super) fn clock(&self) -> &crate::event_loop::PageClock {
        &self.clock
    }

    /// Listeners in the whole context.
    pub(super) fn total(&self) -> usize {
        self.total.get()
    }

    pub(super) fn take_reports(&self) -> EventReports {
        std::mem::take(&mut *self.reports.borrow_mut())
    }

    pub(super) fn report_error(&self, message: String) {
        if let Ok(mut r) = self.reports.try_borrow_mut() {
            if r.errors.len() >= MAX_PENDING_REPORTS {
                r.dropped += 1;
            } else {
                r.errors.push(message);
            }
        }
    }

    pub(super) fn report_blocked(&self) {
        if let Ok(mut r) = self.reports.try_borrow_mut() {
            r.handler_blocked = true;
        }
    }

    /// Ends every dispatch that is still open (a runaway unwound past the driver) and forgets a
    /// host dispatch that was prepared but never ran.
    pub(super) fn abort(&self) {
        self.pending_host.borrow_mut().take();
        let frames = match self.frames.try_borrow_mut() {
            Ok(mut f) => std::mem::take(&mut *f),
            Err(_) => return,
        };
        if let Some(first) = frames.first() {
            self.swap_location(first.outer.clone());
        }
        self.reporting.set(false);
        self.pending_report.borrow_mut().take();
        for f in frames {
            if let Some(ev) = f.event.downcast_ref::<EventData>() {
                ev.finish_dispatch();
            }
        }
    }
}

/// The host-data handle that gives native functions the shared state.
pub(super) struct SharedHandle(pub Rc<Shared>);

pub(super) fn shared_of(ctx: &Context) -> JsResult<Rc<Shared>> {
    ctx.get_data::<SharedHandle>()
        .map(|h| h.0.clone())
        .ok_or_else(|| type_error("no document is attached"))
}

fn quota(shared: &Shared, what: &str) -> BoaError {
    shared.exc("QuotaExceededError", what.to_owned())
}

// ---- listener lists ----

/// The target `obj` is, if it is an `EventTarget` of this context or of another document's: a
/// window or a node of a same-origin frame, or a node this context's script made and moved there.
/// With the bindings of the document that has its listeners.
pub(super) fn target_of(
    shared: &Rc<Shared>,
    obj: &JsObject,
    ctx: &Context,
) -> Option<(Recv, Rc<Shared>)> {
    if let Some(recv) = recv_of_object(shared, obj) {
        return Some((recv, shared.clone()));
    }
    if let Some(w) = obj.downcast_ref::<NodeWrapper>() {
        return Some((Recv::Key(Tk::Node(w.id)), w.shared.clone()));
    }
    Some((
        Recv::Key(Tk::Window),
        super::windows::names::other_window(obj, ctx)?,
    ))
}

/// The target `obj` is, if it is an `EventTarget` of this context.
pub(super) fn recv_of_object(shared: &Rc<Shared>, obj: &JsObject) -> Option<Recv> {
    if shared.events.is_window(obj) {
        return Some(Recv::Key(Tk::Window));
    }
    if let Some(w) = obj.downcast_ref::<NodeWrapper>() {
        return Rc::ptr_eq(&w.shared, shared).then_some(Recv::Key(Tk::Node(w.id)));
    }
    obj.downcast_ref::<EventTargetData>()
        .is_some()
        .then(|| Recv::Obj(obj.clone()))
}

/// `this` of an `EventTarget` method: `undefined` and `null` mean `window`, as WebIDL says for
/// the global object's interface chain.
pub(super) fn this_recv(this: &JsValue, ctx: &mut Context) -> JsResult<(Recv, Rc<Shared>)> {
    let shared = shared_of(ctx)?;
    let obj = match this.as_object() {
        Some(o) => o,
        None if this.is_null_or_undefined() => shared.events.window().clone(),
        None => return Err(illegal()),
    };
    let (recv, shared) = target_of(&shared, &obj, ctx).ok_or_else(illegal)?;
    if let Recv::Key(Tk::Node(id)) = &recv {
        read(&shared, *id, |_| ())?;
    }
    Ok((recv, shared))
}

/// The listeners of a node in a document without a window. They are with its wrapper: such a
/// document goes with the last reference into it, which a listener in [`Store`] could be.
/// `Shared::reach_changed` keeps the wrapper while script can get to the node.
#[derive(Trace, Finalize)]
pub(super) struct Held {
    list: Vec<Listener>,
    #[unsafe_ignore_trace]
    counted: Counted,
}

/// How many listeners of the context's total are one holder's; given back with it.
struct Counted {
    count: usize,
    total: Rc<Cell<usize>>,
}

impl Counted {
    fn give_back(&mut self, n: usize) {
        self.count = self.count.saturating_sub(n);
        self.total.set(self.total.get().saturating_sub(n));
    }
}

impl Drop for Counted {
    fn drop(&mut self) {
        self.give_back(self.count);
    }
}

/// The wrapper of the node `recv` is, if it has one.
fn wrapper_of(shared: &Shared, recv: &Recv) -> Option<JsObject> {
    let Recv::Key(Tk::Node(id)) = recv else {
        return None;
    };
    let cell = shared.map.borrow().get(id)?.upgrade()?;
    cell.obj.borrow().clone()
}

/// Whether a wrapper has listeners with it.
pub(super) fn holds_listeners(node: &JsObject) -> bool {
    node.downcast_ref::<NodeWrapper>()
        .is_some_and(|w| w.parts.as_ref().is_some_and(|p| p.listeners.is_some()))
}

/// Reads the listeners of `recv` (an empty list when it has none; never creates an entry).
pub(super) fn read_list<R>(shared: &Shared, recv: &Recv, f: impl FnOnce(&[Listener]) -> R) -> R {
    match recv {
        Recv::Key(_) if !shared.scripting() => {
            let wrapper = wrapper_of(shared, recv);
            let wrapper = wrapper.as_ref().and_then(JsObject::downcast_ref);
            let held = (wrapper.as_ref()).and_then(|w: &boa_gc::GcRef<'_, NodeWrapper>| {
                w.parts.as_ref()?.listeners.as_ref()
            });
            f(held.map_or(&[][..], |h| &h.list))
        }
        Recv::Key(k) => {
            let m = shared.events.store.map.borrow();
            f(m.get(k).map_or(&[][..], |t| &t.list))
        }
        Recv::Obj(o) => match o.downcast_ref::<EventTargetData>() {
            Some(d) => f(&d.listeners.borrow().list),
            None => f(&[]),
        },
    }
}

/// Writes the listeners of `recv`, creating the entry (and, for a node, first materializing its
/// handler content attributes so that they keep their place in the order).
pub(super) fn write_list<R>(
    shared: &Rc<Shared>,
    recv: &Recv,
    f: impl FnOnce(&mut Vec<Listener>) -> R,
) -> R {
    if let Recv::Key(k) = recv {
        if !shared.scripting() {
            let wrapper = wrapper_of(shared, recv);
            let mut wrapper = (wrapper.as_ref()).and_then(JsObject::downcast_mut::<NodeWrapper>);
            let held = (wrapper.as_mut()).and_then(|w| w.parts.as_mut()?.listeners.as_mut());
            return match held {
                Some(held) => {
                    let before = held.list.len();
                    let out = f(&mut held.list);
                    // A removal: `push_listener` adds.
                    let gone = before.saturating_sub(held.list.len());
                    held.counted.give_back(gone);
                    out
                }
                None => f(&mut Vec::new()),
            };
        }
        let missing = !shared.events.store.map.borrow().contains_key(k);
        if missing {
            event_handlers::materialize(shared, *k);
        }
    }
    match recv {
        Recv::Key(k) => {
            let mut m = shared.events.store.map.borrow_mut();
            f(&mut m.entry(*k).or_default().list)
        }
        Recv::Obj(o) => match o.downcast_ref::<EventTargetData>() {
            Some(d) => f(&mut d.listeners.borrow_mut().list),
            None => f(&mut Vec::new()),
        },
    }
}

/// Adds `l` to the list of `recv` after the cap checks.
pub(super) fn push_listener(shared: &Rc<Shared>, recv: &Recv, l: Listener) -> JsResult<()> {
    if shared.events.total.get() >= MAX_LISTENERS_TOTAL {
        return Err(quota(shared, "too many event listeners in this document"));
    }
    let full = read_list(shared, recv, |list| list.len() >= MAX_LISTENERS_PER_TARGET);
    if full {
        return Err(quota(shared, "too many event listeners on this target"));
    }
    if let Recv::Key(_) = recv
        && !shared.scripting()
    {
        let wrapper = wrapper_of(shared, recv).ok_or_else(illegal)?;
        let mut wrapper = wrapper.downcast_mut::<NodeWrapper>().ok_or_else(illegal)?;
        let parts = wrapper.parts.get_or_insert_default();
        let held = parts.listeners.get_or_insert_with(|| Held {
            list: Vec::new(),
            counted: Counted {
                count: 0,
                total: shared.events.total.clone(),
            },
        });
        held.list.push(l);
        held.counted.count += 1;
        shared.events.total.set(shared.events.total.get() + 1);
        return Ok(());
    }
    write_list(shared, recv, |list| list.push(l));
    shared.events.total.set(shared.events.total.get() + 1);
    if let Recv::Obj(o) = recv
        && let Some(d) = o.downcast_ref::<EventTargetData>()
    {
        d.count.set(d.count.get() + 1);
    }
    Ok(())
}

/// Removes the listener whose `removed` flag is `flag` from `recv`'s list.
pub(super) fn remove_listener(shared: &Rc<Shared>, recv: &Recv, flag: &Rc<Cell<bool>>) {
    let removed = write_list(shared, recv, |list| {
        match list.iter().position(|x| Rc::ptr_eq(&x.removed, flag)) {
            Some(i) => {
                list.remove(i);
                true
            }
            None => false,
        }
    });
    flag.set(true);
    if removed && (shared.scripting() || matches!(recv, Recv::Obj(_))) {
        shared
            .events
            .total
            .set(shared.events.total.get().saturating_sub(1));
        if let Recv::Obj(o) = recv
            && let Some(d) = o.downcast_ref::<EventTargetData>()
        {
            d.count.set(d.count.get().saturating_sub(1));
        }
    }
}

/// Takes the listeners of a node that leaves the document `shared` for another one (see
/// [`put_moved`]).
pub(super) fn take_moved(shared: &Shared, node: NodeId) -> Vec<Listener> {
    let key = Tk::Node(node);
    if shared.scripting() {
        let taken = shared.events.store.map.borrow_mut().remove(&key);
        let list = taken.map(|t| t.list).unwrap_or_default();
        let left = shared.events.total.get().saturating_sub(list.len());
        shared.events.total.set(left);
        return list;
    }
    let held = wrapper_of(shared, &Recv::Key(key)).and_then(|wrapper| {
        let mut wrapper = wrapper.downcast_mut::<NodeWrapper>()?;
        wrapper.parts.as_mut()?.listeners.take()
    });
    held.map(|mut held| std::mem::take(&mut held.list))
        .unwrap_or_default()
}

/// Gives the node `node` of `shared` the listeners it had in the document it came from. A handler
/// takes the place of the content attribute, which was read before it.
pub(super) fn put_moved(
    shared: &Rc<Shared>,
    node: NodeId,
    list: Vec<Listener>,
    ctx: &mut Context,
) -> JsResult<()> {
    // Its wrapper, which has the listeners in a document without a window.
    let _wrapper = wrap_inside(shared, node, ctx)?;
    let recv = Recv::Key(Tk::Node(node));
    if shared.scripting() {
        // The content attributes first.
        write_list(shared, &recv, |_| ());
    }
    for l in list {
        if let Cb::Handler(value) = &l.cb {
            let known = read_list(shared, &recv, |list| {
                event_handlers::handler_cell(list, &l.ty)
            });
            if let Some(known) = known {
                let value = value.borrow().clone();
                *known.borrow_mut() = value;
                continue;
            }
        }
        if let Some(r) = &l.registration {
            *r.owner.borrow_mut() = Rc::downgrade(shared);
            r.node.set(Some(node));
        }
        let removed = l.removed.clone();
        if push_listener(shared, &recv, l).is_err() {
            removed.set(true);
        }
    }
    Ok(())
}

/// Drops the entries of freed nodes. `force` skips the cheap "did anything change" check (the
/// document's live-node count) the sweep uses.
pub(super) fn purge_stale(shared: &Shared, force: bool) {
    if shared.events.store.map.borrow().is_empty() {
        return;
    }
    let Ok(doc) = shared.doc.try_borrow() else {
        return;
    };
    let live = doc.live_count();
    if !force && shared.events.last_live.get() == live {
        return;
    }
    shared.events.last_live.set(live);
    let mut m = shared.events.store.map.borrow_mut();
    let mut gone = 0usize;
    m.retain(|k, t| match k {
        Tk::Node(id) if doc.get(*id).is_none() => {
            gone += t.list.len();
            for l in &t.list {
                l.removed.set(true);
            }
            false
        }
        _ => true,
    });
    drop(m);
    shared
        .events
        .total
        .set(shared.events.total.get().saturating_sub(gone));
}

/// Entries and listeners in the store, for tests and diagnostics.
pub(super) fn store_counts(shared: &Shared) -> (usize, usize) {
    let m = shared.events.store.map.borrow();
    (m.len(), m.values().map(|t| t.list.len()).sum())
}

impl Finalize for EventTargetData {
    fn finalize(&self) {
        // Give the listeners back to the context's total (only counters are touched).
        self.total
            .set(self.total.get().saturating_sub(self.count.get()));
    }
}

// ---- EventTarget methods ----

/// The listener owns the registration. The signal has only a weak link, so
/// retaining a controller cannot pin standalone targets or their callbacks.
/// A removed listener in a dispatch snapshot is already inactive.
#[derive(Trace, Finalize)]
pub(super) struct AbortRegistration {
    target: Recv,
    /// The document of the target, and the node the target is now: one that moved to another
    /// document has another number there.
    #[unsafe_ignore_trace]
    owner: RefCell<std::rc::Weak<Shared>>,
    #[unsafe_ignore_trace]
    node: Cell<Option<NodeId>>,
    #[unsafe_ignore_trace]
    removed: Rc<Cell<bool>>,
}

fn arm(
    shared: &Rc<Shared>,
    signal: &JsObject,
    recv: &Recv,
    flag: &Rc<Cell<bool>>,
) -> JsResult<Gc<AbortRegistration>> {
    let step = Gc::new(AbortRegistration {
        target: recv.clone(),
        owner: RefCell::new(Rc::downgrade(shared)),
        node: Cell::new(None),
        removed: flag.clone(),
    });
    let weak = WeakGc::new(&step);
    let data = signal
        .downcast_ref::<EventTargetData>()
        .ok_or_else(illegal)?;
    let mut steps = data.abort_steps.borrow_mut();
    if steps.len() >= MAX_LISTENERS_PER_TARGET {
        steps.retain(|w| w.upgrade().is_some_and(|r| !r.removed.get()));
        if steps.len() >= MAX_LISTENERS_PER_TARGET {
            drop(steps);
            drop(data);
            return Err(quota(shared, "too many listeners for this signal"));
        }
    }
    steps.push(weak);
    Ok(step)
}

/// Called by the private abort algorithm. Dispatching an event named
/// "abort" cannot run this hook, and stopImmediatePropagation cannot hide it.
pub(super) fn abort_listeners(_: &JsValue, args: &[JsValue], _: &mut Context) -> JsResult<JsValue> {
    let signal = args
        .first()
        .and_then(JsValue::as_object)
        .ok_or_else(illegal)?;
    let steps = {
        let data = signal
            .downcast_ref::<EventTargetData>()
            .ok_or_else(illegal)?;
        std::mem::take(&mut *data.abort_steps.borrow_mut())
    };
    for weak in steps {
        if let Some(step) = weak.upgrade()
            && !step.removed.get()
        {
            let moved = step.node.get().map(|n| Recv::Key(Tk::Node(n)));
            let target = moved.as_ref().unwrap_or(&step.target);
            let owner = step.owner.borrow().upgrade();
            match owner {
                Some(owner) => remove_listener(&owner, target, &step.removed),
                None => step.removed.set(true),
            }
        }
    }
    Ok(JsValue::undefined())
}

#[derive(Default)]
struct AddOptions {
    capture: bool,
    once: bool,
    /// `None` when the options leave `passive` out: the "default passive value" applies.
    passive: Option<bool>,
    signal: Option<JsObject>,
}

fn add_options(v: Option<&JsValue>, ctx: &mut Context) -> JsResult<Option<AddOptions>> {
    let Some(o) = v.and_then(JsValue::as_object) else {
        return Ok(Some(AddOptions {
            capture: v.is_some_and(JsValue::to_boolean),
            ..Default::default()
        }));
    };
    let capture = o.get(boa_engine::js_string!("capture"), ctx)?.to_boolean();
    let once = o.get(boa_engine::js_string!("once"), ctx)?.to_boolean();
    let passive = o.get(boa_engine::js_string!("passive"), ctx)?;
    let passive = (!passive.is_undefined()).then(|| passive.to_boolean());
    let signal = o.get(boa_engine::js_string!("signal"), ctx)?;
    if !signal.is_undefined() && !super::fetch::listener_signal(&signal, ctx)? {
        return Ok(None);
    }
    Ok(Some(AddOptions {
        capture,
        once,
        passive,
        signal: signal.as_object(),
    }))
}

/// The DOM Standard's "default passive value": `true` for `touchstart`, `touchmove`, `wheel` and
/// `mousewheel` listeners on `window`, the document, its document element or its body, so a page
/// that leaves `passive` out does not hold scrolling back.
fn default_passive(shared: &Shared, recv: &Recv, ty: &str) -> bool {
    if !matches!(ty, "touchstart" | "touchmove" | "wheel" | "mousewheel") {
        return false;
    }
    match recv {
        Recv::Key(Tk::Window) => true,
        Recv::Key(Tk::Node(n)) => {
            let Ok(doc) = shared.doc() else {
                return false;
            };
            *n == doc.root() || Some(*n) == doc.document_element() || Some(*n) == doc.body()
        }
        Recv::Obj(_) => false,
    }
}

/// Whether a `wheel` or `mousewheel` listener of a node or `window` may cancel the event: one
/// that is not passive, or an event handler (handlers are never passive). Handlers of content
/// attributes not seen yet (`event_handlers::materialize`) are not in the store: the host checks
/// the document's `onwheel` attributes itself.
pub(super) fn blocks(shared: &Shared, types: &[&str], passive_too: bool) -> bool {
    let m = shared.events.store.map.borrow();
    m.values()
        .flat_map(|t| &t.list)
        .any(|l| hears(l, types, passive_too))
}

fn hears(l: &Listener, types: &[&str], passive_too: bool) -> bool {
    types.contains(&&*l.ty)
        && !l.removed.get()
        && match &l.cb {
            Cb::Handler(h) => !matches!(&*h.borrow(), HandlerValue::None),
            _ => passive_too || !l.passive,
        }
}

/// The nodes with a listener or handler that may cancel an event of one of `types`, as
/// [`blocks`] looks for them; `None` when `window` has one.
pub(super) fn blocking_nodes(shared: &Shared, types: &[&str]) -> Option<Vec<NodeId>> {
    let m = shared.events.store.map.borrow();
    m.iter()
        .filter(|(_, t)| t.list.iter().any(|l| hears(l, types, false)))
        .map(|(key, _)| match key {
            Tk::Node(n) => Some(*n),
            Tk::Window => None,
        })
        .collect()
}

fn remove_options(v: Option<&JsValue>, ctx: &mut Context) -> JsResult<bool> {
    let Some(v) = v else { return Ok(false) };
    if let Some(o) = v.as_object() {
        return Ok(o.get(boa_engine::js_string!("capture"), ctx)?.to_boolean());
    }
    Ok(!v.is_null_or_undefined() && v.to_boolean())
}

fn too_few(method: &str, want: usize, got: usize) -> BoaError {
    type_error(format!(
        "Failed to execute '{method}' on 'EventTarget': {want} arguments required, but only {got} present."
    ))
}

/// The callback argument: `None` for `null`/`undefined` (ignored), else the object.
fn callback_arg(v: &JsValue, method: &str) -> JsResult<Option<JsObject>> {
    if v.is_null_or_undefined() {
        return Ok(None);
    }
    v.as_object().map(Some).ok_or_else(|| {
        type_error(format!(
            "Failed to execute '{method}' on 'EventTarget': parameter 2 is not of type 'Object'."
        ))
    })
}

/// `addEventListener(type, callback, options)`.
fn add_event_listener(this: &JsValue, args: &[JsValue], ctx: &mut Context) -> JsResult<JsValue> {
    let (recv, shared) = this_recv(this, ctx)?;
    if args.len() < 2 {
        return Err(too_few("addEventListener", 2, args.len()));
    }
    let ty = arg_string(args, 0, ctx)?;
    let callback = callback_arg(&args[1], "addEventListener")?;
    let (
        Some(cb),
        Some(AddOptions {
            capture,
            once,
            passive,
            signal,
        }),
    ) = (callback, add_options(args.get(2), ctx)?)
    else {
        return Ok(JsValue::undefined());
    };
    if ty.len() > MAX_EVENT_TYPE_BYTES {
        return Err(quota(&shared, "the event type is too long"));
    }
    let passive = passive.unwrap_or_else(|| default_passive(&shared, &recv, &ty));
    let duplicate = read_list(&shared, &recv, |list| {
        list.iter().any(|l| {
            &*l.ty == ty.as_str()
                && l.capture == capture
                && match &l.cb {
                    Cb::Func(f) | Cb::Object(f) => JsObject::equals(f, &cb),
                    Cb::Handler(_) => false,
                }
        })
    });
    if duplicate {
        return Ok(JsValue::undefined());
    }
    if ty == "change" {
        super::media::listen(ctx, &shared, &recv)?;
    }
    let cb = if cb.is_callable() {
        Cb::Func(cb)
    } else {
        Cb::Object(cb)
    };
    let removed = Rc::new(Cell::new(false));
    let registration = signal
        .map(|s| arm(&shared, &s, &recv, &removed))
        .transpose()?;
    push_listener(
        &shared,
        &recv,
        Listener {
            ty: Rc::from(ty.as_str()),
            cb,
            capture,
            once,
            passive,
            removed: removed.clone(),
            registration,
            // The calling frame's code, not just the task's location (see `crate::origin`).
            origin: Origin(crate::origin::registration(ctx)),
        },
    )
    .inspect_err(|_| removed.set(true))?;
    Ok(JsValue::undefined())
}

/// `removeEventListener(type, callback, options)`.
fn remove_event_listener(this: &JsValue, args: &[JsValue], ctx: &mut Context) -> JsResult<JsValue> {
    let (recv, shared) = this_recv(this, ctx)?;
    if args.len() < 2 {
        return Err(too_few("removeEventListener", 2, args.len()));
    }
    let ty = arg_string(args, 0, ctx)?;
    let Some(cb) = callback_arg(&args[1], "removeEventListener")? else {
        return Ok(JsValue::undefined());
    };
    let capture = remove_options(args.get(2), ctx)?;
    let flag = read_list(&shared, &recv, |list| {
        list.iter()
            .find(|l| {
                &*l.ty == ty.as_str()
                    && l.capture == capture
                    && match &l.cb {
                        Cb::Func(f) | Cb::Object(f) => JsObject::equals(f, &cb),
                        Cb::Handler(_) => false,
                    }
            })
            .map(|l| l.removed.clone())
    });
    if let Some(flag) = flag {
        remove_listener(&shared, &recv, &flag);
    }
    Ok(JsValue::undefined())
}

/// `new EventTarget()`; `this` is the new target.
fn construct_event_target(
    new_target: &JsValue,
    _: &[JsValue],
    ctx: &mut Context,
) -> JsResult<JsValue> {
    let target = new_target
        .as_object()
        .filter(JsObject::is_constructor)
        .ok_or_else(|| {
            type_error("Failed to construct 'EventTarget': Please use the 'new' operator")
        })?;
    let shared = shared_of(ctx)?;
    let proto = match target
        .get(boa_engine::js_string!("prototype"), ctx)?
        .as_object()
    {
        Some(p) => p,
        None => shared.protos.event_target.clone(),
    };
    Ok(standalone(&shared, proto).into())
}

impl EventTargetData {
    fn new(total: Rc<Cell<usize>>) -> Self {
        Self {
            media: Default::default(),
            listeners: GcRefCell::new(TargetListeners::default()),
            abort_steps: GcRefCell::default(),
            count: Cell::new(0),
            total,
        }
    }
}

// The event loop creates performance before a document exists. Share the
// same listener budget when the document attaches, preserving object identity.
struct ListenerTotal(Rc<Cell<usize>>);

pub(crate) fn performance_object(ctx: &mut Context, proto: JsObject) -> JsObject {
    let total = Rc::new(Cell::new(0));
    ctx.insert_data(ListenerTotal(total.clone()));
    JsObject::from_proto_and_data(proto, EventTargetData::new(total))
}

pub(super) fn standalone(shared: &Shared, proto: JsObject) -> JsObject {
    JsObject::from_proto_and_data(proto, EventTargetData::new(shared.events.total.clone()))
}

// ---- the driver ----

/// The JS side of dispatch. `begin`, `step`, `end`, `report` and `takeHost` are native; the
/// returned array holds `dispatchEvent` and the entry the host runs. `begin` says whether anything
/// listens, so that an event nobody waits for takes no steps. `call(f, this, ...)` is the original
/// `Function.prototype.call`, captured here so that page script cannot replace it.
const DRIVER: &str = include_str!("events_driver.js");

/// Global name of the function the host runs for a prepared trusted event. Page script can call
/// it; it does nothing unless the host just prepared an event.
pub(crate) const HOST_ENTRY: &str = "__lodeDispatchHost";

fn native_fn(
    ctx: &Context,
    f: fn(&JsValue, &[JsValue], &mut Context) -> JsResult<JsValue>,
) -> JsValue {
    NativeFunction::from_fn_ptr(f)
        .to_js_function(ctx.realm())
        .into()
}

/// Builds the driver and returns `(dispatchEvent, host entry)`.
fn build_driver(ctx: &mut Context) -> JsResult<(JsObject, JsObject)> {
    let maker = Script::parse(Source::from_bytes(DRIVER.as_bytes()), None, ctx)?.evaluate(ctx)?;
    let maker = maker
        .as_callable()
        .ok_or_else(|| JsNativeError::typ().with_message("event driver"))?;
    let args = [
        native_fn(ctx, native_begin),
        native_fn(ctx, native_step),
        native_fn(ctx, native_end),
        native_fn(ctx, native_report),
        native_fn(ctx, native_reported),
        native_fn(ctx, native_take_host),
        native_fn(ctx, native_settle),
        native_fn(ctx, super::scripts::evaluate),
    ];
    let pair = maker.call(&JsValue::undefined(), &args, ctx)?;
    let pair = pair
        .as_object()
        .ok_or_else(|| JsNativeError::typ().with_message("event driver"))?;
    let get = |i: u32, ctx: &mut Context| -> JsResult<JsObject> {
        pair.get(i, ctx)?
            .as_object()
            .ok_or_else(|| JsNativeError::typ().with_message("event driver").into())
    };
    let inserted = get(2, ctx)?;
    ctx.insert_data(super::scripts::Runner(inserted));
    let resume = native_fn(ctx, |_, _, ctx| {
        super::written::pump(&shared_of(ctx)?, ctx)?;
        Ok(JsValue::undefined())
    });
    ctx.register_global_property(
        boa_engine::js_string!(super::written::RESUME),
        resume,
        Attribute::NON_ENUMERABLE,
    )?;
    Ok((get(0, ctx)?, get(1, ctx)?))
}

/// Defines `EventTarget`, the event interfaces, the driver and the host entry global. Returns the
/// `EventTarget` interface (the parent of `Node`) and the event prototypes.
pub(super) fn install_interfaces(ctx: &mut Context) -> JsResult<(Interface, EventProtos)> {
    let (dispatch, host_entry) = build_driver(ctx)?;
    let mut b = ConstructorBuilder::new(ctx, NativeFunction::from_fn_ptr(construct_event_target));
    b.name("EventTarget").length(0);
    super::shown_method(
        &mut b,
        NativeFunction::from_fn_ptr(add_event_listener),
        "addEventListener",
        2,
    );
    super::shown_method(
        &mut b,
        NativeFunction::from_fn_ptr(remove_event_listener),
        "removeEventListener",
        2,
    );
    b.property(
        JsString::from("dispatchEvent"),
        dispatch.clone(),
        Attribute::all(),
    );
    let c = b.build();
    let ctor: JsObject = c.constructor();
    ctx.register_global_property(
        JsString::from("EventTarget"),
        ctor.clone(),
        Attribute::WRITABLE | Attribute::CONFIGURABLE,
    )?;
    let proto = c.prototype();
    let event_target = Interface { ctor, proto };
    let protos = event_types::install(ctx, dispatch)?;
    ctx.register_global_property(
        boa_engine::js_string!(HOST_ENTRY),
        host_entry,
        Attribute::NON_ENUMERABLE,
    )?;
    Ok((event_target, protos))
}

/// Finishes installation once the shared state exists: the host-data handle, `window` as a
/// `Window` (an `EventTarget`) and the `on*` accessors of `window`.
pub(super) fn finish_install(ctx: &mut Context, shared: &Rc<Shared>) -> JsResult<()> {
    ctx.insert_data(SharedHandle(shared.clone()));
    let global = ctx.global_object();
    global.set_prototype_of(Some(shared.protos.window.clone()), ctx)?;
    event_handlers::install_window(ctx, &global)
}

// ---- dispatch ----

/// One target on an event path.
#[derive(Clone)]
pub(super) struct Stop {
    at: Recv,
    /// Its listeners run in the target phase: it is what the event is aimed at, seen from its own
    /// tree (the target, and the host of every shadow tree the event leaves).
    aimed: bool,
    /// `target` and `relatedTarget` for its listeners, when shadow trees change them.
    target: Option<NodeId>,
    related: Option<NodeId>,
    /// It is the root of a closed shadow tree.
    closed_root: bool,
    /// It is a slot in a closed shadow tree, reached from the node assigned to it.
    closed_slot: bool,
}

impl Stop {
    fn new(at: Recv, aimed: bool) -> Self {
        Self {
            at,
            aimed,
            target: None,
            related: None,
            closed_root: false,
            closed_slot: false,
        }
    }
}

/// The event path of `recv` for an event of type `ty` (target first, root last): ancestors, then
/// `window` below the page's document node (not for `load`). A node assigned to a slot goes through the
/// slot; the event leaves the shadow tree it was sent in only when it is `composed`. Empty when
/// `related` is, seen from outside its shadow tree, the target itself.
pub(super) fn build_path(
    shared: &Rc<Shared>,
    recv: &Recv,
    ty: &str,
    composed: bool,
    related: Option<NodeId>,
) -> JsResult<Vec<Stop>> {
    let mut path = vec![Stop::new(recv.clone(), true)];
    let Recv::Key(Tk::Node(id)) = recv else {
        return Ok(path);
    };
    let doc = shared.doc()?;
    if doc.get(*id).is_none() {
        return Err(shared.stale());
    }
    let shadows = doc.has_shadow_roots();
    let related = related.filter(|&r| shadows && doc.get(r).is_some());
    let closed = |n| doc.shadow_init(n).is_some_and(|i| !i.open);
    let mut target = *id;
    if shadows {
        let seen = related.map(|r| doc.retarget(r, Some(target)));
        if seen == Some(target) && related != seen {
            return Ok(Vec::new());
        }
        path[0].target = Some(target);
        path[0].related = seen;
        path[0].closed_root = closed(target);
    }
    let mut root = doc.tree_root(target);
    let first_root = root;
    let mut cur = *id;
    while path.len() < MAX_PATH {
        let slot = if shadows {
            doc.assigned_slot(cur)
        } else {
            None
        };
        let Some(p) = slot.or_else(|| doc.node(cur).parent()) else {
            break;
        };
        // The contents of a `template` are a fragment with no parent in the event path.
        if matches!(doc.data(cur), NodeData::TemplateContents) {
            return Ok(path);
        }
        if matches!(doc.data(cur), NodeData::ShadowRoot(_)) && !composed && cur == first_root {
            return Ok(path);
        }
        let mut stop = Stop::new(Recv::Key(Tk::Node(p)), false);
        if shadows {
            stop.related = related.map(|r| doc.retarget(r, Some(p)));
            if !doc.is_inclusive_ancestor(root, p) {
                if stop.related == Some(p) {
                    return Ok(path);
                }
                target = p;
                root = doc.tree_root(p);
                stop.aimed = true;
            }
            stop.target = Some(target);
            stop.closed_root = closed(p);
            stop.closed_slot = slot.is_some() && doc.containing_shadow_root(p).is_some_and(closed);
        }
        path.push(stop);
        cur = p;
    }
    if matches!(doc.data(cur), NodeData::Document) && ty != "load" && shared.scripting() {
        let mut stop = Stop::new(Recv::Key(Tk::Window), false);
        if shadows {
            stop.target = Some(target);
            stop.related = related.map(|r| doc.retarget(r, None));
        }
        path.push(stop);
    }
    Ok(path)
}

/// The JS object of a path item.
fn recv_object(shared: &Rc<Shared>, r: &Recv) -> JsResult<JsValue> {
    match r {
        Recv::Key(Tk::Node(id)) => wrap(shared, *id),
        Recv::Key(Tk::Window) => Ok(shared.events.window().clone().into()),
        Recv::Obj(o) => Ok(o.clone().into()),
    }
}

/// `dispatchEvent` step 1: validates, builds the path, opens a frame.
fn native_begin(_: &JsValue, args: &[JsValue], ctx: &mut Context) -> JsResult<JsValue> {
    let shared = shared_of(ctx)?;
    let target = args
        .first()
        .and_then(JsValue::as_object)
        .or_else(|| {
            // A call without a receiver means `window`.
            args.first()
                .filter(|v| v.is_null_or_undefined())
                .map(|_| shared.events.window().clone())
        })
        .ok_or_else(illegal)?;
    let (recv, owner) = target_of(&shared, &target, ctx).ok_or_else(illegal)?;
    // A document that script made has the prototypes of its page.
    let made_here = !owner.scripting() && Rc::ptr_eq(&owner.protos, &shared.protos);
    if !Rc::ptr_eq(&owner, &shared) && !made_here {
        // The driver of its own context does it, with that one's listeners and state.
        return Ok(owner.protos.events.dispatch.clone().into());
    }
    let event = args
        .get(1)
        .and_then(JsValue::as_object)
        .filter(|o| o.downcast_ref::<EventData>().is_some())
        .ok_or_else(|| {
            type_error(
                "Failed to execute 'dispatchEvent' on 'EventTarget': parameter 1 is not of type 'Event'.",
            )
        })?;
    let ty = {
        let ev = event.downcast_ref::<EventData>().ok_or_else(illegal)?;
        let st = ev.st.borrow();
        if st.dispatching {
            return Err(shared.exc(
                "InvalidStateError",
                "The event is already being dispatched.",
            ));
        }
        if st.uninitialized {
            return Err(shared.exc("InvalidStateError", "The event is not initialized."));
        }
        st.ty.clone()
    };
    if shared.events.frames.borrow().len() >= MAX_DISPATCH_DEPTH {
        return Err(quota(
            &shared,
            "events are dispatched from listeners too deeply",
        ));
    }
    // DOM, "dispatch": a click of a script activates as one of the user does. `layers.js` does
    // what comes before and after the listeners, and dispatches the event again in between.
    if ty == "click"
        && let Recv::Key(Tk::Node(id)) = &recv
    {
        let ev = event.downcast_ref::<EventData>().ok_or_else(illegal)?;
        let mut st = ev.st.borrow_mut();
        let script = !st.trusted
            && matches!(
                st.kind,
                event_types::Kind::Mouse | event_types::Kind::Pointer
            );
        if std::mem::take(&mut st.activating) {
        } else if script
            && super::layers::activation_target(&*owner.doc()?, *id, st.bubbles).is_some()
        {
            st.activating = true;
            drop(st);
            return ctx
                .global_object()
                .get(boa_engine::js_string!("__lodeActivate"), ctx);
        }
    }
    let path = {
        let ev = event.downcast_ref::<EventData>().ok_or_else(illegal)?;
        let related = ev
            .related
            .borrow()
            .as_ref()
            .and_then(|o| match recv_of_object(&owner, o) {
                Some(Recv::Key(Tk::Node(n))) => Some(n),
                _ => None,
            });
        build_path(&owner, &recv, &ty, ev.st.borrow().composed, related)?
    };
    {
        let ev = event.downcast_ref::<EventData>().ok_or_else(illegal)?;
        ev.st.borrow_mut().dispatching = true;
        *ev.target.borrow_mut() = Some(target);
        *ev.current.borrow_mut() = None;
    }
    let listened = any_listener(&owner, &path, &ty);
    shared.events.frames.borrow_mut().push(Frame {
        event,
        doc: owner,
        path,
        next_inv: 0,
        snap: Vec::new(),
        pos: 0,
        cur: None,
        current_target: JsValue::null(),
        last_handler: false,
        origin: Origin::default(),
        registered: Origin::default(),
        outer: shared.events.current_location(),
        renamed: None,
    });
    Ok(JsValue::from(listened))
}

/// `dispatchEvent` last step: closes the frame and returns "not canceled".
fn native_end(_: &JsValue, _: &[JsValue], ctx: &mut Context) -> JsResult<JsValue> {
    let shared = shared_of(ctx)?;
    let frame = shared.events.frames.borrow_mut().pop();
    let Some(frame) = frame else {
        return Ok(JsValue::from(true));
    };
    shared.events.swap_location(frame.outer.clone());
    let ev = frame
        .event
        .downcast_ref::<EventData>()
        .ok_or_else(illegal)?;
    let canceled = ev.st.borrow().canceled;
    // The page outside must not find a node of a shadow tree in the event it kept.
    if let Some(last) = frame.path.iter().rev().find(|s| s.aimed)
        && let Ok(doc) = frame.doc.doc()
        && [last.target, last.related]
            .into_iter()
            .flatten()
            .any(|n| doc.containing_shadow_root(n).is_some())
    {
        *ev.target.borrow_mut() = None;
        *ev.related.borrow_mut() = None;
    }
    ev.finish_dispatch();
    Ok(JsValue::from(!canceled))
}

/// Reports the exception a listener of `event` threw (`report(e, event)` in the driver).
fn native_report(_: &JsValue, args: &[JsValue], ctx: &mut Context) -> JsResult<JsValue> {
    let shared = shared_of(ctx)?;
    let thrown = args.first().cloned().unwrap_or_default();
    if args.len() == 1 {
        return report_listener_exception(
            &shared,
            ctx,
            thrown,
            &Origin(shared.events.current_location()),
        );
    }
    // The frame of this event, not the top one: a nested dispatch whose `step` threw leaves its
    // frame on the stack until the evaluation ends.
    let origin = args
        .get(1)
        .and_then(JsValue::as_object)
        .and_then(|event| {
            shared
                .events
                .frames
                .borrow()
                .iter()
                .rev()
                .find(|f| JsObject::equals(&f.event, &event))
                .map(|f| f.origin.clone())
        })
        .unwrap_or_default();
    report_listener_exception(&shared, ctx, thrown, &origin)
}

/// `settle(f, event)` in the driver: the `handleEvent` function `f` of the listener object the
/// last `step` of `event`'s dispatch handed out runs now, under the origin of its code.
fn native_settle(_: &JsValue, args: &[JsValue], ctx: &mut Context) -> JsResult<JsValue> {
    let shared = shared_of(ctx)?;
    let (Some(f), Some(event)) = (
        args.first().and_then(JsValue::as_object),
        args.get(1).and_then(JsValue::as_object),
    ) else {
        return Ok(JsValue::undefined());
    };
    let location = {
        let frames = shared.events.frames.borrow();
        let Some(frame) = frames
            .iter()
            .rev()
            .find(|fr| JsObject::equals(&fr.event, &event))
        else {
            return Ok(JsValue::undefined());
        };
        frame.registered.0.clone()
    };
    let origin = Origin(crate::origin::resolve(ctx, &f, location));
    {
        let mut frames = shared.events.frames.borrow_mut();
        if let Some(frame) = frames
            .iter_mut()
            .rev()
            .find(|fr| JsObject::equals(&fr.event, &event))
        {
            frame.origin = origin.clone();
        }
    }
    shared.events.swap_location(origin.0);
    Ok(JsValue::undefined())
}

/// HTML "report an exception" for an exception a listener (or an event handler) threw.
///
/// - Origin known and not muted: the `ErrorEvent` has the message, the listener's script URL,
///   the position when Boa gives one, and the thrown value itself; the host gets the message.
/// - Origin muted (a cross-origin script loaded without CORS registered the listener):
///   `Script error.`, an empty filename, line and column 0 and `error` null, for the page and
///   for the host.
/// - Origin unknown: muted for the page, the full message for the host.
///
/// Returns `[window, errorEvent]` for the driver to dispatch (in bytecode, under the deadline
/// like any listener), then the driver calls `reported(notCanceled)`; or `undefined` when there
/// is nothing to dispatch and the message went to the host already. While the `ErrorEvent` is
/// dispatched the window is in error reporting mode: a nested report goes only to the host.
pub(super) fn report_listener_exception(
    shared: &Rc<Shared>,
    ctx: &mut Context,
    thrown: JsValue,
    origin: &Origin,
) -> JsResult<JsValue> {
    let error = crate::convert_error(ctx.error_of(thrown.clone()));
    let message = match &error {
        crate::JsError::Thrown(m) => m.clone(),
        other => other.to_string(),
    };
    let host_message = if origin.host_may_see() {
        message
    } else {
        MUTED_MESSAGE.to_owned()
    };
    if !shared.events.enter_reporting() {
        shared.events.report_error(host_message);
        return Ok(JsValue::undefined());
    }
    let info = if origin.page_may_see() {
        let filename = origin.0.as_ref().map(|l| &*l.filename).unwrap_or_default();
        event_types::thrown_info(&error, filename, thrown)
    } else {
        event_types::muted_info()
    };
    let event = event_types::HostEvent {
        kind: event_types::HostEventKind::Error,
        ..event_types::HostEvent::new("error", false, true)
    };
    ctx.insert_data(info);
    let prepared = prepare_host(shared, ctx, HostTarget::Window, &event);
    ctx.remove_data::<event_types::Thrown>();
    let pending = shared.events.pending_host.borrow_mut().take();
    match (prepared, pending) {
        (Ok(true), Some((target, event))) => {
            *shared.events.pending_report.borrow_mut() = Some(host_message);
            Ok(JsArray::from_iter([target.into(), event.into()], ctx).into())
        }
        _ => {
            shared.events.leave_reporting();
            shared.events.report_error(host_message);
            Ok(JsValue::undefined())
        }
    }
}

/// `reported(notCanceled)` in the driver: the `ErrorEvent` of a listener exception was
/// dispatched. Leaves error reporting mode and gives the host the message unless a handler
/// canceled the event.
fn native_reported(_: &JsValue, args: &[JsValue], ctx: &mut Context) -> JsResult<JsValue> {
    let shared = shared_of(ctx)?;
    let not_canceled = args.first().and_then(JsValue::as_boolean).unwrap_or(true);
    let message = shared.events.pending_report.borrow_mut().take();
    shared.events.leave_reporting();
    if let Some(m) = message.filter(|_| not_canceled) {
        shared.events.report_error(m);
    }
    Ok(JsValue::undefined())
}

/// The message of a muted error report.
pub(super) const MUTED_MESSAGE: &str = "Script error.";

fn native_take_host(_: &JsValue, _: &[JsValue], ctx: &mut Context) -> JsResult<JsValue> {
    let shared = shared_of(ctx)?;
    let pending = shared.events.pending_host.borrow_mut().take();
    match pending {
        Some((t, e)) => Ok(JsArray::from_iter([t.into(), e.into()], ctx).into()),
        None => Ok(JsValue::undefined()),
    }
}

/// The listeners of `recv` an invocation for `ty` and `capturing` calls (cloned: removal during
/// the dispatch does not disturb the walk, the `removed` flag says who is gone).
fn snapshot(shared: &Rc<Shared>, recv: &Recv, ty: &str, capturing: bool) -> Vec<Listener> {
    event_handlers::ensure_for_dispatch(shared, recv, ty);
    read_list(shared, recv, |list| {
        list.iter()
            .filter(|l| &*l.ty == ty && l.capture == capturing)
            .cloned()
            .collect()
    })
}

/// The next callback to call (`[callback, this, kind]`), or `undefined` when the dispatch is
/// over. `prev` is what the previous callback returned.
fn native_step(_: &JsValue, args: &[JsValue], ctx: &mut Context) -> JsResult<JsValue> {
    let shared = shared_of(ctx)?;
    let prev = args.first().cloned().unwrap_or_default();
    // The frame is taken off the stack while it works, so nothing below can reach it twice.
    let Some(mut frame) = shared.events.frames.borrow_mut().pop() else {
        return Ok(JsValue::undefined());
    };
    let doc = frame.doc.clone();
    let out = step_frame(&doc, ctx, &mut frame, &prev);
    if out.is_err() {
        // `end` will not run: the caller goes on under its own location, not the listener's.
        shared.events.swap_location(frame.outer.clone());
    }
    shared.events.frames.borrow_mut().push(frame);
    out
}

fn step_frame(
    shared: &Rc<Shared>,
    ctx: &mut Context,
    f: &mut Frame,
    prev: &JsValue,
) -> JsResult<JsValue> {
    let event = f.event.clone();
    let ev = event.downcast_ref::<EventData>().ok_or_else(illegal)?;
    if std::mem::take(&mut f.last_handler)
        && (prev.as_boolean() == Some(false)
            || (ev.st.borrow().ty == "beforeunload" && !prev.is_null_or_undefined()))
    {
        // An event handler returned `false`: `preventDefault()` (HTML, "event handler processing
        // algorithm"; handlers are never passive).
        ev.cancel();
    }
    ev.st.borrow_mut().in_passive = false;
    loop {
        while f.pos < f.snap.len() {
            if ev.st.borrow().stop_imm {
                f.snap.clear();
                f.pos = 0;
                break;
            }
            let l = f.snap[f.pos].clone();
            f.pos += 1;
            if l.removed.get() {
                continue;
            }
            if l.once
                && let Some(cur) = &f.cur
            {
                remove_listener(shared, cur, &l.removed);
            }
            // Errors follow the origin of the code that runs, not of the registration (see
            // `crate::origin`); the registration's location stands in for code that has none.
            f.registered = l.origin.clone();
            let (callback, this, kind): (JsValue, JsValue, i32) = match &l.cb {
                Cb::Func(c) => {
                    f.origin = Origin(crate::origin::resolve(ctx, c, l.origin.0.clone()));
                    (c.clone().into(), f.current_target.clone(), 0)
                }
                Cb::Object(o) => {
                    // Looking up `handleEvent` can run any getter or proxy trap: opaque code
                    // until `settle` learns the function.
                    f.origin = Origin(crate::origin::resolve_code(
                        ctx,
                        crate::origin::Code::Opaque,
                        l.origin.0.clone(),
                    ));
                    (o.clone().into(), o.clone().into(), 1)
                }
                Cb::Handler(cell) => {
                    match event_handlers::resolve_for_dispatch(shared, ctx, cell, &l.ty)? {
                        Ok(Some(c)) => {
                            f.origin = event_handlers::call_origin(ctx, cell, &c);
                            f.last_handler = true;
                            let special = matches!(f.cur, Some(Recv::Key(Tk::Window)))
                                && ev.st.borrow().kind == event_types::Kind::Error
                                && ev.st.borrow().ty == "error";
                            (
                                c.into(),
                                f.current_target.clone(),
                                if special { 2 } else { 0 },
                            )
                        }
                        Ok(None) => continue,
                        // A content attribute that does not compile: the driver throws the error,
                        // which is reported at `window` under the attribute's origin.
                        Err((error, origin)) => {
                            f.origin = origin;
                            (error, JsValue::undefined(), 3)
                        }
                    }
                }
            };
            ev.st.borrow_mut().in_passive = l.passive;
            // The listener runs with its own location: the timers and listeners it registers
            // inherit it, as its errors do.
            shared.events.swap_location(f.origin.0.clone());
            return Ok(JsArray::from_iter([callback, this, JsValue::from(kind)], ctx).into());
        }
        // The next invocation.
        if let Some(ty) = f.renamed.take() {
            ev.st.borrow_mut().ty = ty;
        }
        if ev.st.borrow().stop {
            return Ok(JsValue::undefined());
        }
        let n = f.path.len();
        if f.next_inv >= 2 * n {
            return Ok(JsValue::undefined());
        }
        let s = f.next_inv;
        f.next_inv += 1;
        let (idx, capturing) = if s < n {
            (n - 1 - s, true)
        } else {
            (s - n, false)
        };
        let phase = if f.path[idx].aimed {
            2
        } else if capturing {
            1
        } else if ev.st.borrow().bubbles {
            3
        } else {
            continue;
        };
        let ty = {
            let mut st = ev.st.borrow_mut();
            st.phase = phase;
            st.ty.clone()
        };
        let recv = f.path[idx].at.clone();
        f.snap = snapshot(shared, &recv, &ty, capturing);
        if f.snap.is_empty()
            && let Some(legacy) = legacy_type(&ty)
            && ev.st.borrow().trusted
        {
            f.snap = snapshot(shared, &recv, legacy, capturing);
            if !f.snap.is_empty() {
                ev.st.borrow_mut().ty = legacy.to_owned();
                f.renamed = Some(ty);
            }
        }
        f.pos = 0;
        if f.snap.is_empty() {
            f.cur = Some(recv);
            continue;
        }
        let current = recv_object(shared, &recv)?;
        *ev.current.borrow_mut() = current.as_object();
        if let Some(target) = f.path[idx].target {
            *ev.target.borrow_mut() = wrap_inside(shared, target, ctx)?.as_object();
            if let Some(related) = f.path[idx].related {
                *ev.related.borrow_mut() = wrap_inside(shared, related, ctx)?.as_object();
            }
        }
        f.current_target = current;
        f.cur = Some(recv);
    }
}

/// `window.event`: the event of the innermost dispatch whose listener runs now; `undefined`
/// outside one and for a listener inside a shadow tree.
pub(super) fn current_event(shared: &Shared) -> JsValue {
    let frames = shared.events.frames.borrow();
    let Some(f) = frames.last() else {
        return JsValue::undefined();
    };
    if let Some(Recv::Key(Tk::Node(n))) = &f.cur
        && (f.doc.doc()).is_ok_and(|d| d.containing_shadow_root(*n).is_some())
    {
        return JsValue::undefined();
    }
    f.event.clone().into()
}

/// `event.composedPath()`: the path of the dispatch the event is in, empty outside one.
pub(super) fn composed_path(
    shared: &Rc<Shared>,
    event: &JsObject,
    ctx: &mut Context,
) -> JsResult<JsValue> {
    let found = shared
        .events
        .frames
        .borrow()
        .iter()
        .rev()
        .find(|f| JsObject::equals(&f.event, event))
        .map(|f| (f.doc.clone(), f.path.clone(), f.index()));
    let Some((doc, path, at)) = found else {
        return Ok(JsArray::new(ctx)?.into());
    };
    let items = visible_path(&path, at)
        .into_iter()
        .map(|i| recv_object(&doc, &path[i].at))
        .collect::<JsResult<Vec<_>>>()?;
    Ok(JsArray::from_iter(items, ctx).into())
}

/// The stops a listener at `at` may see (DOM "composedPath"): not the inside of a closed shadow
/// tree it is outside of.
fn visible_path(path: &[Stop], at: usize) -> Vec<usize> {
    let mut level = 0i32;
    for stop in path[at + 1..].iter().rev() {
        level += i32::from(stop.closed_root) - i32::from(stop.closed_slot);
    }
    level += i32::from(path[at].closed_root);
    let mut out = Vec::with_capacity(path.len());
    let (mut hidden, mut most) = (level, level);
    for i in (0..at).rev() {
        hidden += i32::from(path[i].closed_root);
        if hidden <= most {
            out.push(i);
        }
        if path[i].closed_slot {
            hidden -= 1;
            most = most.min(hidden);
        }
    }
    out.reverse();
    out.push(at);
    (hidden, most) = (level, level);
    for (i, stop) in path.iter().enumerate().skip(at + 1) {
        hidden += i32::from(stop.closed_slot);
        if hidden <= most {
            out.push(i);
        }
        if stop.closed_root {
            hidden -= 1;
            most = most.min(hidden);
        }
    }
    out
}

// ---- the host entry ----

/// What a trusted event is dispatched at.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HostTarget {
    /// A node of the attached document (a stale one makes the dispatch an error).
    Node(NodeId),
    /// `window`.
    Window,
    VisualViewport,
}

/// Whether any item of `path` has a listener (or an `on*` content attribute) for `ty` or its
/// [`legacy_type`].
pub(super) fn any_listener(shared: &Rc<Shared>, path: &[Stop], ty: &str) -> bool {
    let hears = |ty: &str| {
        path.iter().any(|stop| {
            let r = &stop.at;
            event_handlers::ensure_for_dispatch(shared, r, ty);
            read_list(shared, r, |list| list.iter().any(|l| &*l.ty == ty))
        })
    };
    hears(ty) || legacy_type(ty).is_some_and(hears)
}

/// A trusted event that has to run script: its receiver, until [`create_host`] makes the event.
pub(crate) struct Listened(Recv);

/// Prepares a trusted event: returns whether script has to run at all (some target on the path
/// has a listener for it). If so the target and the event object are queued for
/// [`HOST_ENTRY`]. For natives, which already run on the base frame; the host uses
/// [`listened_host`] and [`create_host`].
pub(super) fn prepare_host(
    shared: &Rc<Shared>,
    ctx: &mut Context,
    target: HostTarget,
    event: &event_types::HostEvent,
) -> JsResult<bool> {
    let Some(listened) = listened_host(shared, ctx, target, event)? else {
        return Ok(false);
    };
    create_host(shared, ctx, listened, event)?;
    Ok(true)
}

/// Whether a trusted event has to run script (some target on the path has a listener for it).
/// Runs no script; [`create_host`] makes the event object.
pub(super) fn listened_host(
    shared: &Rc<Shared>,
    ctx: &mut Context,
    target: HostTarget,
    event: &event_types::HostEvent,
) -> JsResult<Option<Listened>> {
    let recv = match target {
        HostTarget::Node(id) => {
            read(shared, id, |_| ())?;
            Recv::Key(Tk::Node(id))
        }
        HostTarget::VisualViewport => {
            // An unobserved viewport cannot have handlers. A resize or a
            // scroll alone must not initialize geometry in an unused realm.
            let Some(viewport) = ctx.get_data::<super::geometry::Visual>() else {
                return Ok(None);
            };
            Recv::Obj(viewport.0.clone())
        }
        HostTarget::Window => {
            if let Some((id, _)) = event.message.as_ref().and_then(|m| m.data.route()) {
                let Some(o) = super::channels::target(ctx, id) else {
                    // The port of a worker: the message goes on to its thread.
                    if let Some(message) = &event.message {
                        super::workers::forward(shared, ctx, id, &message.data);
                    }
                    return Ok(None);
                };
                Recv::Obj(o)
            } else {
                Recv::Key(Tk::Window)
            }
        }
    };
    // As if composed: at worst an event is made that no listener gets.
    let path = build_path(shared, &recv, &event.type_, true, None)?;
    if !any_listener(shared, &path, &event.type_)
        && !(event.type_ == "submit" && any_listener(shared, &path, "formdata"))
        && !super::layers::needs_default(shared, &recv, &event.type_)?
    {
        return Ok(None);
    }
    Ok(Some(Listened(recv)))
}

/// Makes the event object of a prepared trusted event and queues it with its target for
/// [`HOST_ENTRY`]. This can call into script (a lazy binding, the touch lists, the data of a
/// message), so the host runs it on the base frame.
pub(super) fn create_host(
    shared: &Rc<Shared>,
    ctx: &mut Context,
    Listened(recv): Listened,
    event: &event_types::HostEvent,
) -> JsResult<()> {
    let target_obj = recv_object(shared, &recv)?
        .as_object()
        .ok_or_else(illegal)?;
    let event_obj = match event_types::create_host_event(shared, ctx, event) {
        Ok(e) => e,
        Err(_) if event.message.is_some() => event_types::create_host_event(
            shared,
            ctx,
            &event_types::HostEvent::new("messageerror", false, false),
        )?,
        Err(e) => return Err(e),
    };
    *shared.events.pending_host.borrow_mut() = Some((target_obj, event_obj));
    Ok(())
}
